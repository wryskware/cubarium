//! FREE-CAM-OOM: the free camera when its allocations fail (GPU; skip without a device).
//! Failures are injected through the device's fail hook (`Gpu::set_fail_hook`): the chosen
//! texture comes back invalid and an error is raised, as an allocation the device has no
//! memory for does. The oracle for "keeps drawing" is the synchronous path drawing the same
//! view with no failure (the fixture has no plants, so the plants' supersample does not
//! change its picture). Pictures are at most 192 x 128. Each test sets the hook on the
//! process's shared device and clears it on exit: run them one a process (nextest).
#![forbid(unsafe_code)]

use super::super::super::light::preview_queues;
use super::*;
use crate::voxel::Lighting;
use cubarium_gpu::wgpu_backend::memory::FailHook;
use cubarium_gpu::wgpu_backend::render_core::{CoreView, SunPath};
use cubarium_voxel::{Command, Config, Material};
use cubarium_voxel_fauna::FaunaConfig;
use cubarium_voxel_flora::FloraConfig;
use free_cam::{FitNotice, FitSchedule, FitStep, FreeSubmit};

const SIZE: (u32, u32) = (96, 64);

fn lit_sink(c: &Config) -> Option<VoxelGpuSink<Offscreen>> {
    let mut cfg = VoxelConfig {
        px_per_voxel: 4,
        textures: false,
        vine_tiles: false,
        lighting: Lighting::Lit,
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        ..VoxelConfig::default()
    };
    cfg.light.volumetric = false;
    // The plants' visibility supersampled, so its fallback has something to drop.
    cfg.plants.supersample = 2;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
    match VoxelGpuSink::offscreen_with(&cfg, proj, None, OffscreenOptions::default()) {
        Ok(s) => Some(s),
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            None
        }
    }
}

/// Floor, a rock step, two pillars and a pool, staged with its sky plane.
fn staged() -> Option<VoxelGpuSink<Offscreen>> {
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let mut sink = lit_sink(&c)?;
    let mut world = World::empty(c.clone());
    let set = |w: &mut World, x: u32, y: u32, z: u32, m: Material| w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: m });
    for z in 0..c.depth {
        for x in 0..c.width {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, 1, z, Material::Soil);
        }
        for x in 0..6 {
            set(&mut world, x, 2, z, Material::Rock);
        }
    }
    for (x, z) in [(20u32, 4u32), (14, 12)] {
        for y in 2..7 {
            set(&mut world, x, y, z, Material::Rock);
        }
    }
    for z in 6..10 {
        for x in 16..24 {
            world.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3: c.voxel_volume() * 2.0 });
        }
    }
    let (flora, fauna) = (Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()));
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if sink.stage_world(&world, &flora, &fauna) && !sink.light_pending() {
            sink.set_clock(0, 0.0);
            return Some(sink);
        }
        assert!(Instant::now() < deadline, "the world and its sky plane were never staged");
        sink.wait_sky(Duration::from_millis(20));
    }
}

fn look() -> CoreLook {
    CoreLook { sun: SunPath::March, ..CoreLook::four_samples() }
}

fn view(size: (u32, u32)) -> CoreView {
    CoreCamera::perspective([16.0, 3.0, 8.0], 40.0, 35.0, free_cam::FOV_Y_DEG, 30.0).view(size)
}

/// The fail hook set on the sink's device for the test's life.
struct Hook(Arc<cubarium_gpu::Gpu>);
impl Hook {
    fn set(sink: &VoxelGpuSink<Offscreen>, hook: impl Fn(&cubarium_gpu::Gpu, &str, u64) -> bool + Send + Sync + 'static) -> Hook {
        let gpu = sink.gpu.clone();
        gpu.set_fail_hook(Some(Arc::new(hook) as FailHook));
        gpu.take_errors();
        Hook(gpu)
    }
}
impl Drop for Hook {
    fn drop(&mut self) {
        self.0.set_fail_hook(None);
    }
}

/// The free camera put away after a reference was drawn through the same core: its
/// picture-sized images are freed, so the next pass makes them again inside its fault scope,
/// as the app's first free frame after today's view does. Without it a pass at the
/// reference's size allocates nothing (the core keeps targets of an unchanged size) and a
/// fail hook on them never fires.
fn put_away(sink: &mut VoxelGpuSink<Offscreen>) {
    sink.free_release(&mut FreeFlight::<()>::default()).unwrap();
}

/// One pass as the hosted presenter makes it: the fit's plan for `asked`, a frame of the
/// planned size submitted and waited for. The plan, what the submit did, and the picture.
fn pass(sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<(u32, u32)>, asked: (u32, u32)) -> (Option<FitStep>, FreeSubmit, Option<Vec<u8>>) {
    let plants = sink.free_plant_supersample();
    let gpu = sink.gpu.clone();
    let Some(step) = flight.fit.plan(asked, plants, Instant::now(), |bytes| gpu.room_for(bytes)) else { return (None, FreeSubmit::default(), None) };
    let sub = sink.free_submit(flight, &view(step.size), look(), step.size, false, step.size).unwrap();
    let mut got = None;
    sink.free_poll(flight, true, |size, rows, _, _| {
        let mut b = Vec::new();
        rows.copy_into(&mut b);
        assert_eq!(b.len(), (size.0 * size.1 * 4) as usize, "a frame handed over whole at its drawn size");
        got = Some(b);
    })
    .unwrap();
    (Some(step), sub, got)
}

/// A flight whose fit steps down at each fault and does not try back up within the test
/// (the descent's own tests).
fn descending() -> FreeFlight<(u32, u32)> {
    let mut flight = FreeFlight::<(u32, u32)>::default();
    flight.fit.set_schedule(FitSchedule { strikes: 1, retry_s: 1e6, retry_max_s: 1e6, ..FitSchedule::default() });
    flight
}

/// A job-buffer allocation failure keeps the full-sized, supersampled picture drawing
/// with the smaller pool. This exercises the fit's room setting through free_submit.
#[test]
fn a_failed_plant_job_allocation_keeps_drawing_with_the_halved_room() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let reference = sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap().rgba;
    let samples = sink.free_plant_supersample();
    assert!(samples > 1, "fixture supersamples its plants");
    put_away(&mut sink);
    let px = u64::from(SIZE.0) * u64::from(SIZE.1);
    let room = u64::from(samples * samples) / 2;
    let _hook = Hook::set(&sink, move |_, label, bytes| label == "core plant jobs" && bytes > 16 + 16 * px * room);
    let mut flight = descending();
    let (_, sub, frame) = pass(&mut sink, &mut flight, SIZE);
    assert!(sub.faulted && !sub.submitted && frame.is_none());
    for _ in 0..3 {
        let (step, sub, frame) = pass(&mut sink, &mut flight, SIZE);
        assert_eq!(step, Some(FitStep { size: SIZE, plant_cap: None, plant_room: Some(room) }));
        assert!(sub.submitted && !sub.faulted);
        assert_eq!(frame.as_ref(), Some(&reference));
    }
    assert_eq!(sink.core.as_ref().unwrap().0.plant_supersample(), (samples, samples));
    assert!(sink.gpu.take_errors().is_empty());
}

/// **A failed plant allocation falls back to unsupersampled plants and the camera keeps
/// drawing.** The plants' visibility image fails while it is supersampled: that frame is not
/// submitted (no error reaches the device's handler: nothing invalid was drawn with), the
/// next one still fails with the job room halved, then it draws with plants unsupersampled,
/// at the same size as the reference draws the view, and so do the frames after it. Rejects a cascade (an invalid image kept and
/// drawn with), a blank or torn frame, and a fallback that never takes.
#[test]
fn a_failed_plant_allocation_falls_back_to_unsupersampled_plants_and_keeps_drawing() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let reference = sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap().rgba;
    assert_eq!(sink.free_plant_supersample(), 2, "the fixture supersamples its plants");
    put_away(&mut sink);
    let px = u64::from(SIZE.0) * u64::from(SIZE.1);
    let _hook = Hook::set(&sink, move |_, label, bytes| label == "core plant ids" && bytes > 8 * px);
    let mut flight = descending();
    let (step, sub, frame) = pass(&mut sink, &mut flight, SIZE);
    assert_eq!(step, Some(FitStep { size: SIZE, plant_cap: None, plant_room: None }));
    assert!(sub.faulted && !sub.submitted && frame.is_none(), "the failed frame is not submitted");
    let (step, sub, frame) = pass(&mut sink, &mut flight, SIZE);
    assert_eq!(step, Some(FitStep { size: SIZE, plant_cap: None, plant_room: Some(2) }));
    assert!(sub.faulted && !sub.submitted && frame.is_none(), "halving the room cannot fix a visibility allocation failure");
    for i in 0..3 {
        let (step, sub, frame) = pass(&mut sink, &mut flight, SIZE);
        assert_eq!(step, Some(FitStep { size: SIZE, plant_cap: Some(1), plant_room: None }), "pass {i}");
        assert!(sub.submitted && !sub.faulted, "pass {i} draws");
        assert!(frame.as_ref() == Some(&reference), "pass {i}'s frame differs from the reference");
    }
    let core = &sink.core.as_ref().unwrap().0;
    assert_eq!(core.plant_supersample(), (1, 2), "drawn unsupersampled, configured at 2");
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
}

/// **A picture that does not fit is drawn smaller, and nothing made in a failed attempt is
/// drawn with.** The core's colour image fails above 96 x 64 pixels; asked for 192 x 128,
/// the fit tries full settings, halved plant room, plants unsupersampled, then 3/4, each
/// failing and none submitted, and draws at 1/2: 96 x 64, as the reference draws that view.
/// A smaller ask afterwards draws at its own size with the full settings again.
#[test]
fn a_picture_that_does_not_fit_is_drawn_smaller_as_the_reference_draws_it() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let reference = sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap().rgba;
    let small = (64, 48);
    let small_ref = sink.free_frame(&view(small), look(), small, false).unwrap().rgba;
    let limit = 8 * u64::from(SIZE.0) * u64::from(SIZE.1);
    let _hook = Hook::set(&sink, move |_, label, bytes| label == "core colour" && bytes > limit);
    let mut flight = descending();
    let big = (192, 128);
    let mut tried = vec![];
    let frame = loop {
        let (step, sub, frame) = pass(&mut sink, &mut flight, big);
        let step = step.expect("a step that fits is reached before nothing");
        tried.push(step.size);
        if sub.submitted {
            break frame.unwrap();
        }
        assert!(sub.faulted, "a frame not submitted is a fault here");
    };
    assert_eq!(tried, vec![big, big, big, (144, 96), SIZE], "the sizes tried, in order");
    assert!(frame == reference, "the fallback frame differs from the reference at its size");
    assert_eq!(flight.fit.faults(), 4);
    let (step, sub, frame) = pass(&mut sink, &mut flight, small);
    assert_eq!(step, Some(FitStep { size: small, plant_cap: None, plant_room: None }), "full settings for a size that may fit");
    assert!(sub.submitted && frame.as_ref() == Some(&small_ref));
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
}

/// **When nothing fits, nothing is drawn or allocated again until a try is due, and putting
/// the camera away starts it afresh.** Every core colour image fails: the fit tries each of
/// its seven steps once, none submitted, then plans nothing for that size; further passes
/// before the (long) wait make no texture. Put away (`free_release`) and asked again with the
/// failures gone, the same view draws as the reference.
#[test]
fn when_nothing_fits_no_frame_is_drawn_until_a_try_and_put_away_starts_afresh() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let reference = sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap().rgba;
    put_away(&mut sink);
    let hook = Hook::set(&sink, |_, label, _| label == "core colour");
    let mut flight = descending();
    let mut faults = 0;
    while let (Some(_), sub, frame) = pass(&mut sink, &mut flight, SIZE) {
        assert!(sub.faulted && !sub.submitted && frame.is_none());
        faults += 1;
        assert!(faults <= 7, "the fit never gave up");
    }
    assert_eq!(faults, 7, "full, halved room, plants unsupersampled and four smaller pictures");
    assert_eq!(flight.fit.notice(), FitNotice::Nothing);
    let made = sink.gpu.creation_counts().textures;
    for _ in 0..3 {
        assert_eq!(pass(&mut sink, &mut flight, SIZE).0, None);
    }
    assert_eq!(sink.gpu.creation_counts().textures, made, "nothing is allocated while no try is due");
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
    drop(hook);
    sink.free_release(&mut flight).unwrap();
    let (step, sub, frame) = pass(&mut sink, &mut flight, SIZE);
    assert_eq!(step, Some(FitStep { size: SIZE, plant_cap: None, plant_room: None }));
    assert!(sub.submitted && frame.as_ref() == Some(&reference), "drawn again after it was put away");
}

/// **VRAM-FIT: a burst of faults inside one frame costs one step.** Every picture-sized
/// image of the core fails in the same frame (colour, surface, plant ids, ...): one fault,
/// one step down, however many allocations failed. The core is made first (a frame drawn
/// and put away): its once-made buffers are not the frame's, and failing them would break
/// the device's queue outside any frame, not raise a burst inside one.
#[test]
fn a_burst_of_faults_in_one_frame_costs_one_step() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap();
    put_away(&mut sink);
    let failed = Arc::new(Mutex::new(0u32));
    let count = failed.clone();
    let _hook = Hook::set(&sink, move |_, label, _| {
        let hit = label.starts_with("core ") || label == "mesh visibility";
        *count.lock().unwrap() += u32::from(hit);
        hit
    });
    let mut flight = descending();
    let (_, sub, _) = pass(&mut sink, &mut flight, SIZE);
    assert!(sub.faulted && !sub.submitted);
    assert!(*failed.lock().unwrap() >= 2, "the frame raised several failures ({})", failed.lock().unwrap());
    assert_eq!((flight.fit.faults(), flight.fit.step()), (1, 1), "one fault, one step");
}

/// **VRAM-FIT: the picture comes back by itself and climbs to full quality, with no resize.**
/// Every core colour image fails until nothing is drawn; the failures stop and tries come
/// at once (the schedule's wait set to 0): with the same size asked every pass, frames draw
/// again, the smallest first, then larger, until the full-quality frame is the reference.
#[test]
fn the_picture_returns_by_itself_and_climbs_back_to_full_quality() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let reference = sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap().rgba;
    put_away(&mut sink);
    let hook = Hook::set(&sink, |_, label, _| label == "core colour");
    let mut flight = descending();
    while pass(&mut sink, &mut flight, SIZE).0.is_some() {}
    assert_eq!(flight.fit.notice(), FitNotice::Nothing);
    drop(hook);
    flight.fit.set_schedule(FitSchedule { strikes: 1, retry_s: 0.0, retry_max_s: 0.0, ..FitSchedule::default() });
    let mut drawn = vec![];
    let mut last = None;
    for _ in 0..20 {
        let (step, sub, frame) = pass(&mut sink, &mut flight, SIZE);
        let step = step.expect("a try is due every pass");
        assert!(sub.submitted && !sub.faulted, "a try at {step:?} drew");
        drawn.push(step.size.0 * step.size.1);
        last = frame;
        if flight.fit.step() == 0 {
            break;
        }
    }
    assert_eq!(flight.fit.step(), 0, "back to full quality: {drawn:?}");
    assert!(drawn.windows(2).all(|w| w[0] <= w[1]), "smallest first, never smaller again: {drawn:?}");
    assert!(drawn[0] < SIZE.0 * SIZE.1, "the first picture back is a smaller one: {drawn:?}");
    assert!(last.as_ref() == Some(&reference), "the full-quality frame is the reference");
    assert_eq!(flight.fit.notice(), FitNotice::Full);
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
}

/// **VRAM-FIT: a failure that outlives the schedule keeps being tried and never costs a
/// frame.** The colour image fails above 96 x 64 pixels and the device has no room for a
/// try (the headroom probe fails too): drawn at half of 192 x 128, every pass tries back up
/// (wait 0) and every pass still submits its frame, the reference at that size.
#[test]
fn failed_tries_never_cost_a_frame() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    if sink.gpu.allocated_bytes().is_none() {
        eprintln!("skipped: no allocator report on this backend (the bytes a pixel are not measured)");
        return;
    }
    let reference = sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap().rgba;
    put_away(&mut sink);
    let limit = 8 * u64::from(SIZE.0) * u64::from(SIZE.1);
    let _hook = Hook::set(&sink, move |_, label, bytes| (label == "core colour" && bytes > limit) || label == "fit headroom probe");
    let mut flight = descending();
    let big = (192, 128);
    loop {
        let (step, sub, _) = pass(&mut sink, &mut flight, big);
        if sub.submitted {
            assert_eq!(step.unwrap().size, SIZE);
            break;
        }
    }
    flight.fit.set_schedule(FitSchedule { strikes: 1, retry_s: 0.0, retry_max_s: 0.0, ..FitSchedule::default() });
    let tries = flight.fit.tries();
    for i in 0..6 {
        let (step, sub, frame) = pass(&mut sink, &mut flight, big);
        assert_eq!(step.map(|s| s.size), Some(SIZE), "pass {i} draws at the step earned");
        assert!(sub.submitted && !sub.faulted, "pass {i} lost its frame to a try");
        assert!(frame.as_ref() == Some(&reference), "pass {i}'s frame differs from the reference");
    }
    assert!(flight.fit.tries() >= tries + 6, "a try every pass ({} -> {})", tries, flight.fit.tries());
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
}

/// **Resizes free the old picture's images before making the new ones, and leak nothing;
/// putting the camera away frees them all.** Read off the device allocator's report: each
/// time a core colour image is made, none is alive (the old size's went first); after every
/// draw exactly one is; the bytes allocated after each draw at the same size are the same
/// across a cycle of sizes; after `free_release` none of the images sized by the picture is
/// left. Skips where the backend keeps no allocator report.
#[test]
fn resizes_free_the_old_images_first_leak_nothing_and_put_away_frees_them() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    if sink.gpu.memory_report().is_none() {
        eprintln!("skipped: no allocator report on this backend");
        return;
    }
    let alive_at_make = Arc::new(Mutex::new(Vec::<u32>::new()));
    let seen = alive_at_make.clone();
    let plant_sizes = Arc::new(Mutex::new(Vec::<u64>::new()));
    let seen_plants = plant_sizes.clone();
    let _hook = Hook::set(&sink, move |gpu, label, bytes| {
        if label == "core colour" {
            seen.lock().unwrap().push(gpu.memory_report().map_or(0, |r| r.count_of("core colour")));
        }
        if label == "core plant ids" {
            seen_plants.lock().unwrap().push(bytes);
        }
        false
    });
    let mut flight = FreeFlight::<(u32, u32)>::default();
    let sizes = [SIZE, (160, 96), SIZE, (64, 48), SIZE, (160, 96), SIZE];
    let mut at_size = vec![];
    for (i, &size) in sizes.iter().chain(sizes.iter()).enumerate() {
        let (_, sub, frame) = pass(&mut sink, &mut flight, size);
        assert!(sub.submitted && frame.is_some(), "draw {i} at {size:?}");
        let r = sink.gpu.memory_report().unwrap();
        assert_eq!(r.count_of("core colour"), 1, "draw {i}: one core colour image alive");
        let aa = u64::from(sink.free_plant_supersample());
        let plant_bytes = u64::from(size.0) * u64::from(size.1) * aa * aa * 8;
        // Check the requested footprint; driver allocations can have extra padding.
        assert_eq!(plant_sizes.lock().unwrap().last(), Some(&plant_bytes), "draw {i}: the two-word visibility image follows its size");
        if size == SIZE {
            at_size.push(r.allocated);
        }
    }
    let made = alive_at_make.lock().unwrap().clone();
    assert!(made.len() >= 2 * sizes.len() - 2, "a core colour image made for every resize: {made:?}");
    assert!(made.iter().all(|&n| n == 0), "an older core colour image was alive when a new one was made: {made:?}");
    // The first draw at SIZE makes what is made once (timing slots, probes); compare after it.
    let steady = &at_size[1..];
    let (lo, hi) = (steady.iter().min().unwrap(), steady.iter().max().unwrap());
    assert!(hi - lo <= 64 * 1024, "bytes allocated at {SIZE:?} grew across resizes: {at_size:?}");
    let before = sink.gpu.memory_report().unwrap();
    let sized = ["core colour", "core surface", "mesh visibility", "core plant ids", "core animals A colour"];
    for l in sized {
        assert!(before.count_of(l) > 0, "{l} alive before the camera is put away");
    }
    sink.free_release(&mut flight).unwrap();
    let after = sink.gpu.memory_report().unwrap();
    for l in sized {
        assert_eq!(after.count_of(l), 0, "{l} left after the camera was put away");
    }
    assert!(after.allocated < before.allocated);
}

/// This process's GPU memory as `nvidia-smi` sees it, MiB (`None` without it).
fn smi_mib() -> Option<u64> {
    let out = std::process::Command::new("nvidia-smi").args(["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"]).output().ok()?;
    let me = std::process::id().to_string();
    String::from_utf8_lossy(&out.stdout).lines().find_map(|l| {
        let mut f = l.split(',').map(str::trim);
        (f.next()? == me).then(|| f.next()?.parse().ok()).flatten()
    })
}

/// **FREE-CAM-OOM study: what the free camera and today's view hold, by picture size.** A
/// 256 x 128 x 48 world (the app's default shape: floor, a step, a pool). The free camera at
/// 1920x1080, 2560x1440 and 3840x2160: the allocator's bytes over the camera put away, by
/// label, with bytes a pixel; resize cycles (the bytes after each draw); the time the first
/// 4K frame takes after the camera was put away. Today's view at the fitted scales 7, 10 and
/// 15 (raster about 1080p, 1440p and 4K wide). `nvidia-smi`'s figure for the process beside
/// each. Prints only; nothing asserted.
#[test]
#[ignore = "study: run by name (FREE-CAM-OOM)"]
fn vram_by_picture_size_study() {
    let _queues = preview_queues();
    let c = Config { width: 256, height: 128, depth: 48, ..Config::default() };
    let world = || {
        let mut w = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..c.width {
                w.apply(Command::SetMaterial { x: i64::from(x), y: 0, z, material: Material::Bedrock });
                w.apply(Command::SetMaterial { x: i64::from(x), y: 1, z, material: Material::Soil });
                if x < 40 {
                    w.apply(Command::SetMaterial { x: i64::from(x), y: 2, z, material: Material::Rock });
                }
            }
        }
        for z in 10..20 {
            for x in 100..140 {
                w.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3: c.voxel_volume() * 2.0 });
            }
        }
        w
    };
    let mib = |b: u64| b as f64 / (1024.0 * 1024.0);
    let stage = |sink: &mut VoxelGpuSink<Offscreen>| {
        let (flora, fauna) = (Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()));
        let w = world();
        let deadline = Instant::now() + Duration::from_secs(120);
        while !(sink.stage_world(&w, &flora, &fauna) && !sink.light_pending()) {
            assert!(Instant::now() < deadline, "never staged");
            sink.wait_sky(Duration::from_millis(20));
        }
        sink.set_clock(0, 0.0);
    };
    let sink_at = |s: u32| {
        let mut cfg = VoxelConfig {
            px_per_voxel: s,
            textures: false,
            vine_tiles: false,
            lighting: Lighting::Lit,
            sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
            ..VoxelConfig::default()
        };
        cfg.light.volumetric = false;
        let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c).unwrap();
        VoxelGpuSink::offscreen_with(&cfg, proj, None, OffscreenOptions::default())
    };
    let Ok(mut sink) = sink_at(7) else {
        eprintln!("skipped: no GPU device");
        return;
    };
    if sink.gpu.memory_report().is_none() {
        eprintln!("skipped: no allocator report");
        return;
    }
    stage(&mut sink);
    println!("STUDY device: {}", sink.gpu.name);
    let report = |sink: &VoxelGpuSink<Offscreen>| sink.gpu.memory_report().unwrap();
    // The free camera: one frame to build the core, then put away for the base.
    let mut flight = FreeFlight::<(u32, u32)>::default();
    pass(&mut sink, &mut flight, (64, 64));
    sink.free_release(&mut flight).unwrap();
    let base = report(&sink);
    println!("STUDY free base (core built, camera put away): {:.1} MiB allocated; nvidia-smi {:?} MiB", mib(base.allocated), smi_mib());
    print!("{}", base.table(25));
    for size in [(1920u32, 1080u32), (2560, 1440), (3840, 2160)] {
        let at = Instant::now();
        let (_, sub, frame) = pass(&mut sink, &mut flight, size);
        let ms = at.elapsed().as_secs_f64() * 1e3;
        assert!(sub.submitted && frame.is_some(), "the free camera drew at {size:?}");
        let r = report(&sink);
        let px = f64::from(size.0) * f64::from(size.1);
        println!(
            "STUDY free {}x{}: {:.1} MiB over the base ({:.0} B/px), {:.1} MiB allocated; nvidia-smi {:?} MiB; first frame {ms:.0} ms",
            size.0,
            size.1,
            mib(r.allocated - base.allocated),
            (r.allocated - base.allocated) as f64 / px,
            mib(r.allocated),
            smi_mib()
        );
        for l in &r.labels {
            let d = l.bytes.saturating_sub(base.bytes_of(&l.label));
            if d as f64 >= 0.5 * px {
                println!("STUDY   {:>8.1} MiB {:>6.1} B/px {:>3}x  {}", mib(d), d as f64 / px, l.count, l.label);
            }
        }
        sink.free_release(&mut flight).unwrap();
    }
    // Resize cycles at the free camera.
    let cycle = [(1920u32, 1080u32), (3840, 2160), (2560, 1440), (1920, 1080), (3840, 2160), (2560, 1440), (1920, 1080), (3840, 2160), (1920, 1080)];
    let mut line = String::from("STUDY resizes (MiB after each draw):");
    for size in cycle {
        let (_, sub, _) = pass(&mut sink, &mut flight, size);
        assert!(sub.submitted);
        line.push_str(&format!(" {}x{}={:.1}", size.0, size.1, mib(report(&sink).allocated)));
    }
    println!("{line}");
    sink.free_release(&mut flight).unwrap();
    let at = Instant::now();
    pass(&mut sink, &mut flight, (3840, 2160));
    println!("STUDY 4K frame after the camera was put away: {:.0} ms", at.elapsed().as_secs_f64() * 1e3);
    sink.free_release(&mut flight).unwrap();
    drop(flight);
    drop(sink);
    // Today's view at three fitted scales.
    for s in [7u32, 10, 15] {
        let Ok(mut sink) = sink_at(s) else { continue };
        stage(&mut sink);
        let raster = sink.renderer.raster_size();
        let mut ring = ReadbackRing::new(&sink.gpu.clone(), raster, RING).unwrap();
        let gpu = sink.gpu.clone();
        for tag in 0..2 {
            ring.submit_source(&gpu, &mut sink.renderer, (), tag).unwrap();
            ring.drain_source(&gpu, &mut sink.renderer, |_, _| {}).unwrap();
        }
        let r = report(&sink);
        let px = f64::from(raster.0) * f64::from(raster.1);
        println!("STUDY fixed s={s} raster {}x{}: {:.1} MiB allocated; nvidia-smi {:?} MiB", raster.0, raster.1, mib(r.allocated), smi_mib());
        for l in r.labels.iter().filter(|l| l.bytes as f64 >= 0.5 * px) {
            println!("STUDY   {:>8.1} MiB {:>6.1} B/px {:>3}x  {}", mib(l.bytes), l.bytes as f64 / px, l.count, l.label);
        }
    }
}

// --- VRAM-FIT-TESTS: the independent pass ---------------------------------------------------

/// [`pass`], with the submit's error handed back instead of unwrapped: a renderer error is
/// what the test looks at.
fn try_pass(sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<(u32, u32)>, asked: (u32, u32)) -> Result<(Option<FitStep>, FreeSubmit, Option<Vec<u8>>)> {
    let plants = sink.free_plant_supersample();
    let gpu = sink.gpu.clone();
    let Some(step) = flight.fit.plan(asked, plants, Instant::now(), |bytes| gpu.room_for(bytes)) else { return Ok((None, FreeSubmit::default(), None)) };
    let sub = sink.free_submit(flight, &view(step.size), look(), step.size, false, step.size)?;
    let mut got = None;
    sink.free_poll(flight, true, |_, rows, _, _| {
        let mut b = Vec::new();
        rows.copy_into(&mut b);
        got = Some(b);
    })?;
    Ok((Some(step), sub, got))
}

/// **VRAM-FIT-TESTS: a render core first made while video memory is short ends in the full
/// picture, not a dead renderer.** The free camera's first frame in a world makes its render
/// core; here every allocation of the core fails (labels `core ...`: its once-made buffers
/// and its picture's images alike) for a while, as on a card already full. Requirement 1 (no
/// dead picture while the game can draw anything) and 4 (the player is told): while it
/// fails, nothing invalid is drawn, no pass ends in a renderer error (the presenter would
/// report it and the app has no picture), and the fit leaves full quality (its notice is
/// what the player reads). Once the allocations succeed again, with the same size asked
/// every pass and tries due at once, the full-quality frame comes back and is the reference
/// (the same view drawn before the core was dropped). Rejects a core kept with invalid
/// buffers (frames that fault for ever after memory frees), and a core failure that reaches
/// the presenter as an error with no step and no notice.
#[test]
fn a_core_first_made_while_memory_is_short_ends_in_the_full_picture() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let reference = sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap().rgba;
    put_away(&mut sink);
    // As before the free camera's first frame in this world: no core yet.
    sink.core = None;
    let failing = Arc::new(AtomicBool::new(true));
    let fails = failing.clone();
    let hook = Hook::set(&sink, move |_, label, _| fails.load(Ordering::SeqCst) && label.starts_with("core "));
    let mut flight = FreeFlight::<(u32, u32)>::default();
    flight.fit.set_schedule(FitSchedule { strikes: 1, retry_s: 0.0, retry_max_s: 0.0, forget_s: 1e6, room_margin: 1.0 });
    let mut errors = Vec::new();
    let mut notices = Vec::new();
    // Seven steps down and two tries from nothing.
    for i in 0..9 {
        match try_pass(&mut sink, &mut flight, SIZE) {
            Ok((_, sub, frame)) => assert!(!sub.submitted && frame.is_none(), "pass {i}: a frame drawn while every core allocation fails"),
            Err(e) => errors.push(format!("pass {i}: {e:#}")),
        }
        notices.push(flight.fit.notice());
    }
    let device_errors = sink.gpu.take_errors();
    failing.store(false, Ordering::SeqCst);
    let full = FitStep { size: SIZE, plant_cap: None, plant_room: None };
    let mut back = None;
    for i in 0..40 {
        match try_pass(&mut sink, &mut flight, SIZE) {
            Ok((Some(step), sub, frame)) if sub.submitted && step == full && flight.fit.step() == 0 => {
                back = frame;
                break;
            }
            Ok(_) => {}
            Err(e) => errors.push(format!("after the failures, pass {i}: {e:#}")),
        }
    }
    drop(hook);
    let summary = format!("renderer errors {errors:?}; notices while failing {notices:?}; errors at the device's handler {}", device_errors.len());
    assert!(back.is_some(), "the full picture never came back once memory freed; {summary}");
    assert!(back.as_ref() == Some(&reference), "the full picture back differs from the reference; {summary}");
    assert!(errors.is_empty(), "a core that could not be made ended in renderer errors, not a step down; {summary}");
    assert!(notices.iter().any(|&n| n != FitNotice::Full), "nothing could be drawn and the player was not told; {summary}");
}

/// **VRAM-FIT-3: the fine pass made while video memory is short.** The core is made; the
/// fine pass (the animals' and buildings' models, its instance lists) is made by the frame's
/// preparation, before the frame's own fault scope. Every allocation labelled `core fine`
/// fails for a while: no pass ends in a renderer error, nothing reaches the device's
/// uncaptured handler, nothing invalid is drawn, the fit leaves full quality (the player is
/// told); once the allocations succeed, the full-quality frame comes back by itself and is
/// the reference drawn with the fine pass before. Rejects a fine pass kept with buffers that
/// never were (every later frame faults), and a fault that escapes to the handler or to the
/// presenter as an error.
#[test]
fn a_fine_pass_made_while_memory_is_short_ends_in_the_full_picture() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    sink.set_fine_enabled(true);
    let reference = sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap().rgba;
    assert!(sink.fine_stats().is_some(), "the fixture draws with a fine pass");
    put_away(&mut sink);
    // As when the fine pass is first asked for: the core made, the fine pass not yet.
    let (core, _) = sink.core.as_mut().unwrap();
    core.set_fine(&sink.gpu, &sink.renderer, None).unwrap();
    let failing = Arc::new(AtomicBool::new(true));
    let fails = failing.clone();
    let hook = Hook::set(&sink, move |_, label, _| fails.load(Ordering::SeqCst) && label.starts_with("core fine"));
    let mut flight = FreeFlight::<(u32, u32)>::default();
    // No try back up while it fails (a try's fault is the try's, not the step's: tried every
    // pass, the fit would stay a step down); tries due at once after.
    let schedule = |retry_s| FitSchedule { strikes: 1, retry_s, retry_max_s: retry_s, forget_s: 1e6, room_margin: 1.0 };
    flight.fit.set_schedule(schedule(1e6));
    let mut errors = Vec::new();
    let mut notices = Vec::new();
    for i in 0..9 {
        match try_pass(&mut sink, &mut flight, SIZE) {
            Ok((_, sub, frame)) => assert!(!sub.submitted && frame.is_none(), "pass {i}: a frame drawn while the fine pass cannot be made"),
            Err(e) => errors.push(format!("pass {i}: {e:#}")),
        }
        notices.push(flight.fit.notice());
    }
    let device_errors = sink.gpu.take_errors();
    failing.store(false, Ordering::SeqCst);
    flight.fit.set_schedule(schedule(0.0));
    let full = FitStep { size: SIZE, plant_cap: None, plant_room: None };
    let mut back = None;
    for i in 0..40 {
        match try_pass(&mut sink, &mut flight, SIZE) {
            Ok((Some(step), sub, frame)) if sub.submitted && step == full && flight.fit.step() == 0 => {
                back = frame;
                break;
            }
            Ok(_) => {}
            Err(e) => errors.push(format!("after the failures, pass {i}: {e:#}")),
        }
    }
    drop(hook);
    let summary = format!("renderer errors {errors:?}; notices while failing {notices:?}; errors at the device's handler {device_errors:?}");
    assert!(errors.is_empty(), "a fine pass that could not be made ended in renderer errors; {summary}");
    assert!(device_errors.is_empty(), "the fine pass's failures reached the device's handler; {summary}");
    assert!(notices.iter().any(|&n| n != FitNotice::Full), "nothing could be drawn and the player was not told; {summary}");
    assert!(back.is_some(), "the full picture never came back once memory freed; {summary}");
    assert!(sink.fine_stats().is_some(), "the fine pass was made again");
    assert!(back.as_ref() == Some(&reference), "the full picture back differs from the reference; {summary}");
}

// RESOLVE-FIT: a change of sampling (the antialiasing choice or the render scale) starts the
// fit afresh; under single-sample plants the two plant steps are passed over both ways.

/// "Smooth" at `ratio`, as the app's Settings make it.
fn smooth(ratio: f32) -> CoreLook {
    let mut l = look();
    VoxelConfig::default().light.apply_antialiasing(&mut l, cubarium_voxel::registry::Antialiasing::Smooth, ratio);
    l
}

/// One pass as the hosted presenter makes it with `look`: the sampling handed to the flight
/// first (`free_resample`), the plants' supersample as the presenter hands it (1 under the
/// resolve), the plan, a frame submitted and waited for. The plan's step index rides along.
fn pass_as(sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<(u32, u32)>, asked: (u32, u32), look: CoreLook) -> (Option<FitStep>, usize, FreeSubmit, Option<Vec<u8>>) {
    let choice = look.temporal.map_or(free_cam::FitSampling::new(cubarium_voxel::registry::Antialiasing::FourSamples, 1.0),
        |t| free_cam::FitSampling::new(cubarium_voxel::registry::Antialiasing::Smooth, t.render_ratio));
    sink.free_resample(flight, choice).unwrap();
    let plants = if look.temporal.is_some() { 1 } else { sink.free_plant_supersample() };
    let gpu = sink.gpu.clone();
    let plan = flight.fit.plan(asked, plants, Instant::now(), |bytes| gpu.room_for(bytes));
    let drawing = flight.fit.drawing();
    let Some(step) = plan else { return (None, drawing, FreeSubmit::default(), None) };
    let sub = sink.free_submit(flight, &view(step.size), look, step.size, false, step.size).unwrap();
    let mut got = None;
    sink.free_poll(flight, true, |size, rows, _, _| {
        let mut b = Vec::new();
        rows.copy_into(&mut b);
        assert_eq!(b.len(), (size.0 * size.1 * 4) as usize, "a frame handed over whole at its drawn size");
        got = Some(b);
    })
    .unwrap();
    (Some(step), drawing, sub, got)
}

/// The fixture: a core made with plants supersampled (2), then put away, and a fail hook on
/// every core colour image while `failing` is set.
fn failing_colour(sink: &mut VoxelGpuSink<Offscreen>) -> (Hook, Arc<AtomicBool>) {
    sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap();
    assert_eq!(sink.free_plant_supersample(), 2, "the fixture supersamples its plants");
    put_away(sink);
    let failing = Arc::new(AtomicBool::new(true));
    let on = failing.clone();
    (Hook::set(sink, move |_, label, _| label == "core colour" && on.load(Ordering::SeqCst)), failing)
}

/// **RESOLVE-FIT: a change of antialiasing or render scale while stepped down starts afresh:
/// the next frame draws at full quality with no notice, when memory allows.** Every colour
/// image fails until the fit has stepped down (four samples: faults at the full settings, the
/// halved room, the plants unsupersampled, to the 3/4 picture; Smooth: one fault; strikes 1). With the
/// failures gone and no try due (waits of 10^6 s), "Smooth" at 2/3 is chosen: that pass
/// plans step 0 at the asked size, draws, and the notice is "full". The same for a change of
/// the render scale alone (Smooth 2/3 stepped down, then Smooth 1/2). Rejects a fit that
/// keeps a step learned under another sampling until a retry much later.
#[test]
fn a_sampling_change_while_stepped_down_starts_afresh_at_full_quality() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let (_hook, failing) = failing_colour(&mut sink);
    for (before, after, what) in [(look(), smooth(1.5), "four samples, then Smooth"), (smooth(1.5), smooth(2.0), "Smooth 2/3, then Smooth 1/2")] {
        failing.store(true, Ordering::SeqCst);
        let mut flight = descending();
        // Four samples: three faults to the 3/4 picture. Smooth: one fault, after which the
        // plan passes over the plant steps to the 3/4 picture.
        let deep = if before.temporal.is_some() { 1 } else { 3 };
        for i in 0..deep {
            let (_, _, sub, _) = pass_as(&mut sink, &mut flight, SIZE, before);
            assert!(sub.faulted && !sub.submitted, "{what}: pass {i} faults while every colour image fails");
        }
        assert_eq!(flight.fit.step(), deep, "{what}: fixture: stepped down");
        failing.store(false, Ordering::SeqCst);
        flight.fit.take_notes();
        let (step, drawing, sub, frame) = pass_as(&mut sink, &mut flight, SIZE, after);
        assert_eq!(drawing, 0, "{what}: the first frame after the change is at full quality");
        assert_eq!(step.map(|s| s.size), Some(SIZE), "{what}: the asked picture");
        assert_eq!(step.and_then(|s| s.plant_cap), None, "{what}: the plants as configured");
        assert!(sub.submitted && !sub.faulted && frame.is_some(), "{what}: drawn");
        assert_eq!((flight.fit.step(), flight.fit.notice()), (0, FitNotice::Full), "{what}: no notice");
        let notes = flight.fit.take_notes();
        assert!(notes.iter().any(|n| n.contains("starts again at full quality")), "{what}: the fresh start is logged: {notes:?}");
        put_away(&mut sink);
    }
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
}

/// **RESOLVE-FIT: the same change while memory is still short steps down again by the
/// ordinary rule: a new episode, one first-fault line, never a renderer error.** Stepped
/// down to the 3/4 picture under four samples with every colour image failing; "Smooth" is
/// chosen with the failures still on: the first frame tries the full picture (a fresh start)
/// and faults, logged as a new episode's first fault; the fit then steps down past the
/// pointless plant steps (single-sample plants) to the 3/4 picture and on down, one step a
/// fault (strikes 1), each frame planned smaller than the last. One first-fault line in all.
#[test]
fn a_sampling_change_while_memory_is_still_short_steps_down_again_as_a_new_episode() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let (_hook, _failing) = failing_colour(&mut sink);
    let mut flight = descending();
    while flight.fit.step() < 3 {
        let (_, _, sub, _) = pass_as(&mut sink, &mut flight, SIZE, look());
        assert!(sub.faulted, "fixture: four samples faults while every colour image fails");
    }
    flight.fit.take_notes();
    let mut steps = vec![];
    let mut notes = vec![];
    for _ in 0..4 {
        let (step, drawing, sub, _) = pass_as(&mut sink, &mut flight, SIZE, smooth(1.5));
        assert!(step.is_some() && sub.faulted && !sub.submitted, "every colour image still fails");
        steps.push(drawing);
        notes.extend(flight.fit.take_notes());
    }
    assert_eq!(steps, vec![0, 3, 4, 5], "a fresh start, then the ordinary descent without the plant steps: {notes:?}");
    let first = notes.iter().filter(|n| n.contains("free-camera frame at") && n.contains("failed")).count();
    assert_eq!(first, 1, "one first-fault line for the new episode: {notes:?}");
    assert!(notes.iter().position(|n| n.contains("starts again at full quality"))
        < notes.iter().position(|n| n.contains("free-camera frame at")), "the fresh start is logged before the new episode: {notes:?}");
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
}

/// **RESOLVE-FIT: under "Smooth" one fault from full quality lands on the first step that
/// changes the picture, and the climb back returns to full quality without a pointless
/// step.** Smooth at 2/3 (single-sample plants: the halved job room and the unsupersampled
/// plants change nothing); the first colour image fails, the rest succeed; strikes 1. The
/// frames drawn are at steps 0 (faults), 3 (the 3/4 picture, drawn), then, a try due every
/// pass, 0 again: never 1 or 2. No notice of a plant step is ever shown.
#[test]
fn under_smooth_a_fault_and_the_climb_back_pass_over_the_plant_steps() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let (_hook, failing) = failing_colour(&mut sink);
    let mut flight = descending();
    let mut drawn = vec![];
    let mut notices = vec![];
    let (_, d, sub, _) = pass_as(&mut sink, &mut flight, SIZE, smooth(1.5));
    assert!(sub.faulted, "fixture: the first colour image fails");
    drawn.push(d);
    failing.store(false, Ordering::SeqCst);
    let (step, d, sub, _) = pass_as(&mut sink, &mut flight, SIZE, smooth(1.5));
    assert!(sub.submitted, "the 3/4 picture draws");
    assert_eq!(step.map(|s| s.size), Some((72, 48)), "one fault, one move to the 3/4 picture");
    drawn.push(d);
    notices.push(flight.fit.notice());
    flight.fit.set_schedule(FitSchedule { strikes: 1, retry_s: 0.0, retry_max_s: 0.0, ..FitSchedule::default() });
    for _ in 0..3 {
        let (_, d, sub, _) = pass_as(&mut sink, &mut flight, SIZE, smooth(1.5));
        assert!(sub.submitted && !sub.faulted);
        drawn.push(d);
        notices.push(flight.fit.notice());
        if flight.fit.step() == 0 {
            break;
        }
    }
    assert_eq!(drawn, vec![0, 3, 0], "the steps drawn");
    assert_eq!(notices, vec![FitNotice::LowerResolution, FitNotice::Full], "the notices after each frame");
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
}

/// **RESOLVE-TESTS-2: a change of sampling while stepped down frees the old picture before the
/// new one is made, in the order a fault frees it.** The parent's R1 (2026-12-02): the change
/// starts the fit afresh, and the old choice's targets are released and the frames in flight
/// finished before the new choice's are made. Four samples stepped down by two faults to the
/// plants unsupersampled (step 2: still the full 96 x 64 picture, so the readback ring keeps
/// its size and does not itself wait for the frames in flight); a frame at that step is
/// submitted and left in flight. Before the change: one frame in flight and the core colour
/// image alive (the fixture). `free_resample` to Smooth 67 %: it reports a fresh start, and
/// when it returns no frame is in flight and no core colour image is left on the device's
/// allocator (released, and its last user finished, so the memory is really free). The next
/// frame, Smooth at the full picture, makes its core colour image with none other alive (the
/// fail hook's record at the moment of creation) and draws. Skips where the backend keeps no
/// allocator report.
#[test]
fn a_sampling_change_while_stepped_down_frees_the_old_picture_before_making_the_new() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    if sink.gpu.memory_report().is_none() {
        eprintln!("skipped: no allocator report on this backend");
        return;
    }
    sink.free_frame(&view(SIZE), look(), SIZE, true).unwrap();
    assert_eq!(sink.free_plant_supersample(), 2, "the fixture supersamples its plants");
    put_away(&mut sink);
    let failing = Arc::new(AtomicBool::new(true));
    let alive_at_make = Arc::new(Mutex::new(Vec::<u32>::new()));
    let (on, seen) = (failing.clone(), alive_at_make.clone());
    let _hook = Hook::set(&sink, move |gpu, label, _| {
        if label != "core colour" {
            return false;
        }
        seen.lock().unwrap().push(gpu.memory_report().map_or(u32::MAX, |r| r.count_of("core colour")));
        on.load(Ordering::SeqCst)
    });
    let mut flight = descending();
    for i in 0..2 {
        let (_, _, sub, _) = pass_as(&mut sink, &mut flight, SIZE, look());
        assert!(sub.faulted, "fixture: four samples pass {i} faults");
    }
    assert_eq!(flight.fit.step(), 2, "fixture: the plants unsupersampled");
    failing.store(false, Ordering::SeqCst);
    // A frame at step 2, left in flight.
    let four = free_cam::FitSampling::new(cubarium_voxel::registry::Antialiasing::FourSamples, 1.0);
    assert!(!sink.free_resample(&mut flight, four).unwrap(), "fixture: no change yet");
    let gpu = sink.gpu.clone();
    let step = flight.fit.plan(SIZE, sink.free_plant_supersample(), Instant::now(), |b| gpu.room_for(b)).expect("step 2 draws");
    assert_eq!(step.size, SIZE, "fixture: step 2 is the full picture");
    let sub = sink.free_submit(&mut flight, &view(SIZE), look(), SIZE, false, SIZE).unwrap();
    assert!(sub.submitted, "fixture: the frame at step 2 went to the GPU");
    assert_eq!(flight.in_flight(), 1, "fixture: one frame in flight");
    assert_eq!(sink.gpu.memory_report().unwrap().count_of("core colour"), 1, "fixture: the old picture alive");
    alive_at_make.lock().unwrap().clear();

    let smooth_choice = free_cam::FitSampling::new(cubarium_voxel::registry::Antialiasing::Smooth, 1.5);
    assert!(sink.free_resample(&mut flight, smooth_choice).unwrap(), "a change while stepped down starts afresh");
    assert_eq!(flight.in_flight(), 0, "the frames in flight finished before anything new is made");
    let r = sink.gpu.memory_report().unwrap();
    assert_eq!(r.count_of("core colour"), 0, "the old picture's colour image freed before anything new is made");
    assert!(alive_at_make.lock().unwrap().is_empty(), "nothing made by the change itself");
    let (step, drawing, sub, frame) = pass_as(&mut sink, &mut flight, SIZE, smooth(1.5));
    assert_eq!((drawing, step.map(|s| s.size)), (0, Some(SIZE)), "afresh: the full picture");
    assert!(sub.submitted && frame.is_some(), "the new choice draws");
    let made = alive_at_make.lock().unwrap().clone();
    assert_eq!(made, vec![0], "the new core colour image made with no other alive");
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler");
}
