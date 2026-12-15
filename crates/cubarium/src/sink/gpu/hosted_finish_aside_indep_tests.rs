//! FINISH-ASIDE (independent test pass): the free camera's encoders finished on helper threads,
//! end to end through the sink's free camera (`free_submit`, `free_poll`, `free_picks`,
//! `free_frame`). Expectations come from the package's requirements, not from the code:
//! - 1 and 2: the same worlds, cameras, edits and versions give byte-equal pictures and equal
//!   picks with the helpers on and with every finish on the picture thread, picture for
//!   picture, where each cut has real work on both sides: the sun maps drawn (the first part
//!   is not empty), plants and figures, water, the GPU world's versions and uploads, a size
//!   and a look changed mid-walk; the camera (a queue write) changes on every picture;
//! - 5: `CUBARIUM_FINISH_ASIDE=0` sends nothing aside and starts no helper; unset, the core's
//!   cut parts (and an upload) go aside; the tools' one-picture path starts none;
//! - 6: the core's pass times of a picture recorded in parts are each finite and not
//!   negative and partition the frame's span, as with the switch off;
//! - 7: the walk of 1 with the sun traced in hardware (`--features rtx`, ray queries).
//!
//! Oracle: the same script on a second fresh sink with the helpers off (today's path), every
//! picture byte for byte; the timing rows' own definition (the laps partition the span); for
//! the switch, child processes of this test binary with the variable set and unset (the
//! switch is read from the process environment, which a test may not change in place).
//! Fixture checks show each cut has work on both sides: the sun map's laps, and pictures that
//! change when the water or the life passes are switched off. GPU; one test a process
//! (nextest); pictures at most 96 x 64.
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::wgpu_backend::finish_aside::{FinishMeter, HELPERS, THREAD_NAME};
use cubarium_gpu::wgpu_backend::render_core::{CoreTimes, Primary, STAMP_LAPS};
use cubarium_voxel_fauna::{Command as FaunaCommand, Founder, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, Species};
use free_cam::{ProbeAt, SurfaceHit};

/// The second size of the walk (targets rebuilt).
const SMALL: (u32, u32) = (80, 48);

/// The app's look: four samples on the meshes, the sun from its filtered map.
fn mapped() -> CoreLook {
    CoreLook::four_samples()
}

/// Threads of this process with the helpers' name (`/proc`: Linux; `None` elsewhere).
fn helper_threads() -> Option<usize> {
    let tasks = std::fs::read_dir("/proc/self/task").ok()?;
    Some(
        tasks
            .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("comm")).ok())
            .filter(|name| name.trim() == THREAD_NAME)
            .count(),
    )
}

/// A lit offscreen sink for `c` with the repository's models (figures and plants drawn as
/// models); `None` without a device.
fn model_sink(c: &Config) -> Option<VoxelGpuSink<Offscreen>> {
    let mut cfg = VoxelConfig {
        px_per_voxel: 4,
        textures: false,
        vine_tiles: false,
        lighting: Lighting::Lit,
        sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
        ..VoxelConfig::default()
    };
    cfg.light.volumetric = false;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, c).unwrap();
    let lib = crate::voxel::model::ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).expect("the baked models");
    match VoxelGpuSink::offscreen_with(&cfg, proj, Some(Arc::new(lib)), OffscreenOptions::default()) {
        Ok(s) => Some(s),
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            None
        }
    }
}

/// Stage `world` with its plants and animals, and its sky plane (staged again until the plane
/// is in), the clock held.
fn stage_all(sink: &mut VoxelGpuSink<Offscreen>, world: &World, flora: &Flora, fauna: &Fauna) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if sink.stage_world(world, flora, fauna) && !sink.light_pending() {
            sink.set_clock(0, 0.0);
            return;
        }
        assert!(Instant::now() < deadline, "the world and its sky plane were never staged");
        sink.wait_sky(Duration::from_millis(20));
    }
}

/// The frame tests' terrain (a stepped plateau, pillars, a pool) with three grown plants on the
/// floor and a frondgrazer among them.
fn living(c: &Config) -> (World, Flora, Fauna) {
    let world = terrain(c);
    let (mut flora, mut fauna) = bare();
    for (x, z, species) in [(12i64, 3u32, Species::Bloomcrown), (13, 12, Species::Umbrellafrond), (27, 7, Species::Lanternberry)] {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z, species, wood }), "fixture: a {species:?} at ({x}, {z})");
    }
    assert!(
        fauna.apply(&world, FaunaCommand::IntroduceFounder { x: 14, z: 9, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.7 }),
        "fixture: a frondgrazer placed"
    );
    (world, flora, fauna)
}

/// Water poured on dry floor and the pool topped up (an edit the next upload carries).
fn pour(world: &mut World) {
    let full = world.config().voxel_volume() * 2.0;
    for (x, z) in [(26u32, 12u32), (27, 12), (12, 4)] {
        world.apply(Command::AddWater { x: i64::from(x), y: 2, z, volume_m3: full });
    }
    for x in 17..20 {
        world.apply(Command::AddWater { x: i64::from(x), y: 3, z: 7, volume_m3: full });
    }
}

/// A cell dug from the plateau and a rock dropped in the pool.
fn dig(world: &mut World) {
    set(world, 6, 5, 9, Material::Air);
    set(world, 6, 4, 9, Material::Air);
    set(world, 19, 2, 8, Material::Rock);
}

/// The walk's `i`th camera: every picture a new pose.
fn pose(i: usize) -> CoreCamera {
    let (yaw, pitch, back) = (i as f32 * 29.0, [25.0f32, 35.0, 50.0][i % 3], if i % 2 == 0 { 26.0 } else { 20.0 });
    CoreCamera::perspective([16.0, 3.0, 8.0], yaw, pitch, free_cam::FOV_Y_DEG, back)
}

/// **The core's pass times partition the frame's span**: every lap and every named pass
/// finite and not negative; the laps and `frame()` sum to the span (last stamp less the first)
/// within rounding (each lap is a difference of two stamps: their sum telescopes, so only
/// f64 rounding separates it from the span; 1e-6 ms plus a billionth of the span covers it).
/// A stamp out of order, missed, or read from another picture shows as a lap below zero, a
/// lap of the counter's wrap (years), or a sum that is not the span.
fn assert_partition(t: &CoreTimes, what: &str) {
    let span = t.span_ms[1] - t.span_ms[0];
    assert!(span.is_finite() && (0.0..10_000.0).contains(&span), "{what}: the frame's span is {span} ms");
    for (name, lap) in STAMP_LAPS.iter().zip(t.laps) {
        assert!(lap.is_finite() && lap >= 0.0, "{what}: lap {name} is {lap} ms");
    }
    let named = [
        ("sun_map 0", t.sun_map_ms[0]), ("sun_map 1", t.sun_map_ms[1]), ("sun_map 2", t.sun_map_ms[2]), ("sun_map 3", t.sun_map_ms[3]),
        ("primary", t.primary), ("raster", t.raster), ("shade", t.shade), ("flag", t.flag), ("refine", t.refine),
        ("plants", t.plants), ("figures", t.figures), ("water", t.water), ("atmos", t.atmos), ("particles", t.particles),
        ("bloom", t.bloom), ("resolve", t.resolve),
    ];
    for (name, ms) in named {
        assert!(ms.is_finite() && ms >= 0.0, "{what}: pass {name} is {ms} ms");
    }
    // The span is the difference of two absolute GPU clock readings in ms (about 1e6 ms and
    // up), so it is only as exact as their last bits: a few of their ulps, plus the laps' own
    // rounding.
    let ulp = t.span_ms[0].abs().max(t.span_ms[1].abs()) * f64::EPSILON;
    let tol = 1e-6 + 4.0 * ulp;
    let sum: f64 = t.laps.iter().sum();
    assert!((sum - span).abs() <= tol, "{what}: the laps sum to {sum} ms, the span is {span} ms (tolerance {tol})");
    assert!((t.frame() - sum).abs() <= 1e-6, "{what}: frame() is {} ms, the laps sum to {sum} ms", t.frame());
}

/// What one walk drew, picture for picture.
#[derive(Default)]
struct Walk {
    pictures: Vec<Vec<u8>>,
    picks: Vec<(u64, Option<SurfaceHit>)>,
    meters: Vec<FinishMeter>,
    uploaded: Vec<bool>,
    times: Vec<Option<CoreTimes>>,
    /// The sun map's laps of each picture's record (0: no map drawn).
    sun_laps: Vec<u32>,
    /// After the walk, on the march: the picture, with the water off, with the life passes
    /// off, and the picture again.
    guard: Vec<Vec<u8>>,
}

/// `view` submitted into `flight`, asked again while the sink withholds it (RB-UNTANGLE-4: the
/// GPU world's meshes are still being staged off this thread; nothing is drawn, the upload
/// goes on), for at most 30 s. The submitted picture's row.
fn submit_whole<M: Copy>(sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<M>, view: &CoreView, look: CoreLook, size: (u32, u32), upload: bool, meta: M, what: &str) -> free_cam::FreeSubmit {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut upload = upload;
    loop {
        let sub = sink.free_submit(flight, view, look, size, upload, meta).unwrap();
        if !sub.withheld || sub.submitted {
            return sub;
        }
        upload = false;
        assert!(Instant::now() < deadline, "{what}: withheld for 30 s");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One picture through `flight`, waited for: its submit row, picture, pick, times and the
/// sun map's laps.
fn picture<M: Copy>(sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<M>, cam: CoreCamera, look: CoreLook, size: (u32, u32), upload: bool, meta: M, w: &mut Walk, what: &str) {
    flight.set_probe(Some(ProbeAt { at: (size.0 / 2, size.1 / 2 + 4), radius: 0.0, cam, size }));
    let sub = submit_whole(sink, flight, &cam.view(size), look, size, upload, meta, what);
    assert!(sub.submitted && sub.probed && !sub.faulted, "{what}: {sub:?}");
    w.meters.push(sub.cpu.finish);
    w.uploaded.push(sub.uploaded);
    w.sun_laps.push(sink.core.as_ref().map_or(0, |(c, _)| c.view_counts().sun_laps));
    let mut got = Vec::new();
    sink.free_poll(flight, true, |_, rows, times, _| got.push((grab(rows), times))).unwrap();
    assert_eq!(got.len(), 1, "{what}: handed over alone");
    let (rgba, times) = got.remove(0);
    assert_eq!(rgba.len(), (size.0 * size.1 * 4) as usize, "{what}: not whole");
    w.pictures.push(rgba);
    w.times.push(times);
    sink.free_picks(flight, |tag, _, hit| w.picks.push((tag, hit))).unwrap();
}

/// The guard pictures (march sun, no state carried between them): view 0, with the water off,
/// with the life passes off, and again.
fn guard(sink: &mut VoxelGpuSink<Offscreen>, cam: CoreCamera, look: CoreLook) -> Vec<Vec<u8>> {
    let march = CoreLook { sun: cubarium_gpu::wgpu_backend::render_core::SunPath::March, ..look };
    let mut flight = FreeFlight::<()>::default();
    flight.set_finish_aside(false);
    [march, CoreLook { water: false, ..march }, CoreLook { life: false, ..march }, march]
        .into_iter()
        .map(|l| {
            assert!(submit_whole(sink, &mut flight, &cam.view(SIZE), l, SIZE, false, (), "a guard picture").submitted);
            let mut rgba = Vec::new();
            sink.free_poll(&mut flight, true, |_, rows, _, _| rgba = grab(rows)).unwrap();
            rgba
        })
        .collect()
}

/// Fourteen pictures of the living terrain through one flight, finishing aside or not, every
/// one waited for: a new pose each picture, the app's mapped look; at picture 3 water poured
/// (uploaded), pictures 6 to 8 at a smaller size, picture 8 after a dig (uploaded), pictures 10
/// and 11 on the ray primary, then the app's look again. `look_of` turns the mapped look
/// (the hardware sun's test changes the sun).
fn lit_walk(aside: bool, look_of: impl Fn(CoreLook) -> CoreLook, before: impl Fn(&mut VoxelGpuSink<Offscreen>, &mut FreeFlight<usize>)) -> Option<Walk> {
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let mut sink = model_sink(&c)?;
    let (mut world, flora, fauna) = living(&c);
    stage_all(&mut sink, &world, &flora, &fauna);
    let mut flight = FreeFlight::<usize>::default();
    flight.set_finish_aside(aside);
    before(&mut sink, &mut flight);
    let mut w = Walk::default();
    for i in 0..14 {
        if i == 3 {
            pour(&mut world);
            stage_all(&mut sink, &world, &flora, &fauna);
        }
        if i == 8 {
            dig(&mut world);
            stage_all(&mut sink, &world, &flora, &fauna);
        }
        let size = if (6..9).contains(&i) { SMALL } else { SIZE };
        let look = if (10..12).contains(&i) { CoreLook { primary: Primary::Ray, ..look_of(mapped()) } } else { look_of(mapped()) };
        let upload = matches!(i, 0 | 3 | 8);
        picture(&mut sink, &mut flight, pose(i), look, size, upload, i, &mut w, &format!("picture {i} (aside {aside})"));
    }
    w.guard = guard(&mut sink, pose(0), look_of(mapped()));
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler (aside {aside})");
    Some(w)
}

/// Pictures, picks and uploads equal picture for picture; meters as the switch says; every
/// timing row a partition.
fn assert_same_walk(off: &Walk, on: &Walk, aside_floor: u32) {
    assert_eq!(off.pictures.len(), on.pictures.len());
    let distinct = (1..off.pictures.len()).filter(|&i| off.pictures[i] != off.pictures[i - 1]).count();
    assert!(distinct + 2 >= off.pictures.len(), "fixture: consecutive pictures are the same ({distinct} of {} differ)", off.pictures.len() - 1);
    // (A withheld picture's upload goes on before it is drawn, so which picture carries it
    // can follow the off-thread staging; the pictures themselves must not.)
    assert!(on.uploaded.iter().any(|&u| u) && on.uploaded.iter().any(|&u| !u), "fixture: uploads in some pictures only: {:?}", on.uploaded);
    for (i, (a, b)) in off.pictures.iter().zip(&on.pictures).enumerate() {
        assert_eq!(differing(a, b), 0, "picture {i}: {} pixels differ with the finishes aside", differing(a, b));
        assert!(a == b, "picture {i}: the bytes differ with the finishes aside");
    }
    assert_eq!(off.picks.len(), off.pictures.len(), "every picture's pick handed over");
    assert!(off.picks.iter().any(|p| p.1.is_some()), "fixture: no pick met the world");
    // Each pick's hit, and its tag counted from the walk's first (a warm-up before the walk
    // may take a different number of tags in each arm).
    let rel = |w: &Walk| w.picks.iter().map(|(t, h)| (t - w.picks[0].0, *h)).collect::<Vec<_>>();
    assert_eq!(rel(off), rel(on), "the picks differ with the finishes aside");
    for (i, (m_off, m_on)) in off.meters.iter().zip(&on.meters).enumerate() {
        assert_eq!(m_off.aside, 0, "picture {i}: a finish went aside with the switch off: {m_off:?}");
        let floor = aside_floor + u32::from(on.uploaded[i]);
        assert!(m_on.aside >= floor, "picture {i}: on, {} finishes aside (at least {floor}): {m_on:?}", m_on.aside);
    }
    let timed = off.times.iter().chain(&on.times).filter(|t| t.is_some()).count();
    eprintln!("timing rows: {timed} of {}", 2 * off.times.len());
    for (arm, w) in [("off", off), ("on", on)] {
        for (i, t) in w.times.iter().enumerate() {
            if let Some(t) = t {
                assert_partition(t, &format!("{arm} picture {i}"));
            }
        }
    }
}

/// The guard pictures show water and life in view, on a still state.
fn assert_guard(w: &Walk) {
    assert!(w.guard[0] == w.guard[3], "fixture: the guard picture is not still ({} px differ)", differing(&w.guard[0], &w.guard[3]));
    assert!(differing(&w.guard[0], &w.guard[1]) > 20, "fixture: no water in view (the water off changes {} px)", differing(&w.guard[0], &w.guard[1]));
    assert!(differing(&w.guard[0], &w.guard[2]) > 20, "fixture: no plants or figures in view (the life passes off change {} px)", differing(&w.guard[0], &w.guard[2]));
}

/// **A walk where every cut has work on both sides draws the same pictures and picks, picture
/// for picture, with its encoders finished aside as on the picture thread, and its timing
/// rows stay a partition.** The app's look with its mapped sun (the sun map drawn: the first
/// part's own work), three plants and a frondgrazer (the second part's), the pool (the last
/// part's water), two edits each uploaded, a size change and a look change and back, a new
/// pose (a queue write) every picture. Fixture: the sun map drawn on the mapped pictures, the
/// water and the life passes each change the guard picture, the pictures change picture to
/// picture, some carry an upload. Off nothing goes aside; on, the core's two cut parts at
/// least, and the upload. Rejects a part submitted out of order or lost, a cut between the
/// water's passes, a queue write landing on one side of a cut only, targets rebuilt under a
/// part in flight, picks read ahead of what writes them, and stamps that no longer partition
/// the frame.
#[test]
fn a_walk_with_sun_maps_life_water_edits_and_a_resize_is_the_same_aside() {
    let _queues = preview_queues();
    let Some(off) = lit_walk(false, |l| l, |_, _| {}) else { return };
    let on = lit_walk(true, |l| l, |_, _| {}).expect("a device for the second walk");
    eprintln!("sun map laps: {:?}", off.sun_laps);
    for (i, laps) in off.sun_laps.iter().enumerate() {
        if !(10..12).contains(&i) {
            assert!(*laps > 0, "fixture: picture {i} drew no sun map (the first part would be empty)");
        }
    }
    assert_guard(&off);
    assert_same_walk(&off, &on, 2);
    assert_eq!(off.guard, on.guard, "the guard pictures differ with the switch");
}

/// The fed rig: a lit offscreen sink over the rig's world with a GPU world, its whole lists
/// loaded and every owed stage run; `None` without a device.
fn fed(r: &mut crate::sink::gpu::voxel::encode::tests::Rig) -> Option<VoxelGpuSink<Offscreen>> {
    let mut cfg = r.cfg().clone();
    cfg.px_per_voxel = 4;
    cfg.textures = false;
    cfg.vine_tiles = false;
    cfg.light.volumetric = false;
    let c = cfg.sim.world.clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c).unwrap();
    let mut sink = match VoxelGpuSink::offscreen_with(&cfg, proj, None, OffscreenOptions::default()) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            return None;
        }
    };
    sink.open_feed(&cfg, &c).expect("the GPU world");
    sink.stage_lists(Box::new(r.whole()));
    let mut frames = 0;
    while sink.feed_withholds() || sink.feed_world.as_ref().expect("a GPU world").owed_compose() {
        sink.feed_frame(false).expect("a load frame");
        frames += 1;
        assert!(frames < 256, "the load never settled");
    }
    Some(sink)
}

/// Ten pictures through one flight over the GPU world, finishing aside or not: the rig's
/// script stepped before every picture (plants seeded, born and cleared, water added, a
/// carcass laid, terrain cut; the world ticks), a new version staged and carried by the
/// picture's upload on all but every fourth, a new pose every picture, the mapped sun
/// and the water on the ray primary.
fn fed_walk(aside: bool) -> Option<Walk> {
    use crate::sink::gpu::voxel::encode::tests::{Rig, config, script};
    let mut r = Rig::new(&cubarium_voxel::Config { width: 48, depth: 24, ..config(cubarium_voxel::config::Topology::Ring) });
    let mut sink = fed(&mut r)?;
    // The ray primary: on this sink the GPU world never brings the mesh primary's meshes up
    // (its first picture stays withheld: the hosted presenter stages them), so the meshes'
    // cuts are the lit walk's. The sun map is drawn for the ray primary too.
    let look = CoreLook { stamped: false, primary: Primary::Ray, ..mapped() };
    assert!(sink.stage_fed(&r.world.view()), "fixture: the renderer took the loaded pack");
    let cam = |i: usize| CoreCamera::perspective([8.0, 3.0, 6.0], 20.0 + 33.0 * i as f32, [30.0f32, 42.0][i % 2], free_cam::FOV_Y_DEG, 22.0);
    let mut first = FreeFlight::<()>::default();
    first.set_finish_aside(false);
    assert!(submit_whole(&mut sink, &mut first, &cam(0).view(SIZE), look, SIZE, true, (), "the first picture").submitted);
    sink.free_poll(&mut first, true, |_, _, _, _| {}).unwrap();
    let mut flight = FreeFlight::<usize>::default();
    flight.set_finish_aside(aside);
    let mut w = Walk::default();
    for i in 0..10 {
        script(&mut r, i as u32);
        let carried = i % 4 != 3;
        if carried {
            sink.stage_lists(Box::new(r.next_checked("a version")));
            assert!(sink.stage_fed(&r.world.view()), "fixture: picture {i}: the renderer took the version's pack");
        }
        picture(&mut sink, &mut flight, cam(i), look, SIZE, carried, i, &mut w, &format!("fed picture {i} (aside {aside})"));
    }
    w.guard = guard(&mut sink, cam(0), look);
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler (aside {aside})");
    Some(w)
}

/// **Over the GPU world, with a new version and its upload in most pictures, the pictures and
/// picks are the same, picture for picture, with the upload, the feed's first part and the
/// core's parts finished aside as on the picture thread.** The rig's scripted world (plants,
/// a grazer, water moving, terrain cut) under the mapped sun with water (ray primary); a version
/// carried by three pictures of four. Fixture: the sun map drawn, the water and life in view.
/// Rejects the upload or the feed's parts submitted after the core's, a version seen by one
/// part of a picture and not another, and a queue write on the wrong side of a cut.
#[test]
fn a_fed_walk_with_a_version_most_pictures_is_the_same_aside() {
    let _queues = preview_queues();
    let Some(off) = fed_walk(false) else { return };
    let on = fed_walk(true).expect("a device for the second walk");
    eprintln!("sun map laps: {:?}", off.sun_laps);
    assert!(off.sun_laps.iter().all(|&l| l > 0), "fixture: a picture drew no sun map: {:?}", off.sun_laps);
    assert_guard(&off);
    assert_same_walk(&off, &on, 2);
    assert_eq!(off.guard, on.guard, "the guard pictures differ with the switch");
}

/// RTX: the hardware sun's own frames: warmed until the core traces the sun, bounded.
#[cfg(feature = "rtx")]
fn traced(sink: &mut VoxelGpuSink<Offscreen>, flight: &mut FreeFlight<usize>) {
    let look = CoreLook { sun: free_cam::sun_path(cubarium_voxel::registry::SunShadows::Traced), ..mapped() };
    assert!(sink.gpu.ray_queries(), "the card this run was given has no ray queries: requirement 7 not reached");
    // The hardware sun's pipelines compile off the frame path: a picture every 50 ms until
    // the core draws with them (nothing kept), for at most 90 s; then one more, so its
    // structures are built before the walk starts.
    let deadline = Instant::now() + Duration::from_secs(90);
    let mut n = 0;
    let mut drawn = 0;
    while drawn < 2 {
        assert!(submit_whole(sink, flight, &pose(0).view(SIZE), look, SIZE, n == 0, 1000 + n, "warming the hardware sun").submitted);
        sink.free_poll(flight, true, |_, _, _, _| {}).unwrap();
        sink.free_picks(flight, |_, _, _| {}).unwrap();
        if sink.core.as_ref().is_some_and(|(c, _)| c.hardware_sun_drawn()) {
            drawn += 1;
        } else {
            assert!(Instant::now() < deadline, "the hardware sun was never drawn ({n} pictures)");
            std::thread::sleep(Duration::from_millis(50));
        }
        n += 1;
    }
}

/// **Requirement 1 with the sun traced in hardware** (`--features rtx`, a card with ray
/// queries): the lit walk with the traced sun, after both arms have warmed until the core
/// draws it, the same pictures and picks aside. Skips where the device cannot trace.
#[cfg(feature = "rtx")]
#[test]
fn a_walk_with_the_hardware_sun_is_the_same_aside() {
    let _queues = preview_queues();
    // As the app does: devices opened from now on ask for ray queries where the card has them.
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    if !cubarium_gpu::wgpu_backend::ray_queries_allowed() {
        eprintln!("skipped: ray queries are refused here (CUBARIUM_RTX=0)");
        return;
    }
    let sun = |l: CoreLook| CoreLook { sun: free_cam::sun_path(cubarium_voxel::registry::SunShadows::Traced), ..l };
    let Some(off) = lit_walk(false, sun, traced) else { return };
    let on = lit_walk(true, sun, traced).expect("a device for the second walk");
    assert_guard(&off);
    assert_same_walk(&off, &on, 2);
    assert_eq!(off.guard, on.guard, "the guard pictures differ with the switch");
}

/// The line a switch child prints its findings on.
const CHILD_TAG: &str = "FINISH-ASIDE-SWITCH-CHILD";
/// Set in a switch child's environment (only then does [`switch_child`] draw).
const CHILD_ENV: &str = "CUBARIUM_FINISH_ASIDE_INDEP_CHILD";

/// The switch child: a tools picture, then three pictures through a flight made with the
/// switch as the process environment sets it (the second uploading); prints the helper
/// threads after the tools picture and after the flight, the flight's helpers, and each
/// picture's finishes (the tools picture's first). Draws nothing unless run by
/// [`the_switch_decides_what_goes_aside_and_the_tools_path_starts_no_helpers`].
#[test]
fn switch_child() {
    if std::env::var_os(CHILD_ENV).is_none() {
        eprintln!("skipped: the switch test runs this in a child process");
        return;
    }
    let _queues = preview_queues();
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let Some(mut sink) = lit_sink(&c) else {
        println!("{CHILD_TAG} no-device");
        return;
    };
    stage(&mut sink, &terrain(&c));
    let tools = sink.free_frame(&pose(0).view(SIZE), look(), SIZE, true).unwrap();
    let tools_threads = helper_threads();
    let mut flight = FreeFlight::<usize>::default();
    let mut rows = vec![(tools.cpu.finish.aside, tools.cpu.finish.here, tools.uploaded)];
    for i in 1..4 {
        let sub = sink.free_submit(&mut flight, &pose(i).view(SIZE), look(), SIZE, i == 2, i).unwrap();
        assert!(sub.submitted && !sub.faulted, "picture {i}: {sub:?}");
        rows.push((sub.cpu.finish.aside, sub.cpu.finish.here, sub.uploaded));
        let mut n = 0;
        sink.free_poll(&mut flight, true, |_, _, _, _| n += 1).unwrap();
        assert_eq!(n, 1, "picture {i} handed over");
    }
    let flight_helpers = flight.finish_helpers();
    let threads = helper_threads();
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new());
    let fmt = |o: Option<usize>| o.map_or("none".to_string(), |n| n.to_string());
    let rows: Vec<String> = rows.iter().map(|(a, h, u)| format!("{a}/{h}/{}", u8::from(*u))).collect();
    println!("{CHILD_TAG} tools_threads={} flight_helpers={flight_helpers} threads={} pictures={}", fmt(tools_threads), fmt(threads), rows.join(","));
}

/// What a switch child found: helper threads after the tools picture, the flight's helpers,
/// helper threads after the flight, each picture's (aside, here, uploaded), the tools picture
/// first. `None`: no device in the child.
#[allow(clippy::type_complexity)]
fn run_child(switch: Option<&str>) -> Option<(Option<usize>, usize, Option<usize>, Vec<(u32, u32, bool)>)> {
    let exe = std::env::current_exe().expect("this test binary");
    let name = format!("{}::switch_child", module_path!().split_once("::").expect("a crate path").1);
    let mut cmd = std::process::Command::new(exe);
    cmd.args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"]).env(CHILD_ENV, "1");
    match switch {
        Some(v) => cmd.env("CUBARIUM_FINISH_ASIDE", v),
        None => cmd.env_remove("CUBARIUM_FINISH_ASIDE"),
    };
    cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let child = cmd.spawn().expect("the switch child started");
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    let out = match rx.recv_timeout(Duration::from_secs(150)) {
        Ok(out) => out.expect("the switch child's output"),
        Err(_) => {
            let _ = std::process::Command::new("kill").arg(pid.to_string()).status();
            panic!("the switch child (CUBARIUM_FINISH_ASIDE={switch:?}) did not finish within 150 s");
        }
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "the switch child (CUBARIUM_FINISH_ASIDE={switch:?}) failed: {}\n{stdout}\n{}", out.status, String::from_utf8_lossy(&out.stderr));
    // libtest prints the test's name on the same line, before what the test prints.
    let line = stdout.lines().find_map(|l| l.find(CHILD_TAG).map(|at| &l[at..])).unwrap_or_else(|| panic!("the switch child printed no findings:\n{stdout}"));
    if line.contains("no-device") {
        return None;
    }
    let field = |key: &str| line.split_whitespace().find_map(|f| f.strip_prefix(&format!("{key}="))).unwrap_or_else(|| panic!("no {key} in {line}")).to_string();
    let count = |s: String| (s != "none").then(|| s.parse::<usize>().unwrap());
    let pictures = field("pictures")
        .split(',')
        .map(|p| {
            let v: Vec<u32> = p.split('/').map(|n| n.parse().unwrap()).collect();
            (v[0], v[1], v[2] == 1)
        })
        .collect();
    Some((count(field("tools_threads")), field("flight_helpers").parse().unwrap(), count(field("threads")), pictures))
}

/// **`CUBARIUM_FINISH_ASIDE=0` sends nothing aside and starts no helper; unset, the core's cut
/// parts and an upload go aside on helpers the flight started; the tools' one-picture path
/// (`free_frame`) starts none and finishes everything itself, either way.** Each setting in
/// a child process of this binary (the switch is the process's environment). Set to 0: every
/// picture's finishes on the picture thread, no helper thread in the process, none in the
/// flight. Unset: the tools picture first, no helper thread after it and nothing of it aside;
/// then each flight picture at least its two cut parts aside (three with its upload), the
/// flight's two helpers running, two helper threads in the process. Rejects a switch that is
/// not read, a flight that ignores it, and a tools path that starts helpers.
#[test]
fn the_switch_decides_what_goes_aside_and_the_tools_path_starts_no_helpers() {
    if std::env::var_os(CHILD_ENV).is_some() {
        return;
    }
    let Some((tools_threads, flight_helpers, threads, pictures)) = run_child(Some("0")) else {
        eprintln!("skipped: no GPU device in the child");
        return;
    };
    eprintln!("set to 0: tools threads {tools_threads:?}, flight helpers {flight_helpers}, threads {threads:?}, pictures {pictures:?}");
    assert_eq!(flight_helpers, 0, "set to 0: the flight runs helpers");
    if let Some(t) = threads {
        assert_eq!((tools_threads, t), (Some(0), 0), "set to 0: helper threads in the process");
    }
    for (i, (a, h, _)) in pictures.iter().enumerate() {
        assert_eq!(*a, 0, "set to 0: picture {i} finished {a} encoders aside");
        assert!(*h >= 1, "set to 0: picture {i} finished nothing here");
    }

    let (tools_threads, flight_helpers, threads, pictures) = run_child(None).expect("a device for the second child");
    eprintln!("unset: tools threads {tools_threads:?}, flight helpers {flight_helpers}, threads {threads:?}, pictures {pictures:?}");
    if let Some(t) = tools_threads {
        assert_eq!(t, 0, "unset: the tools picture started helper threads");
    }
    assert_eq!(pictures[0].0, 0, "unset: the tools picture finished encoders aside");
    assert_eq!(flight_helpers, HELPERS, "unset: the flight's helpers");
    if let Some(t) = threads {
        assert_eq!(t, HELPERS, "unset: helper threads in the process");
    }
    assert!(pictures[2].2, "fixture: the second flight picture carried no upload");
    for (i, (a, h, uploaded)) in pictures.iter().enumerate().skip(1) {
        let floor = 2 + u32::from(*uploaded);
        assert!(*a >= floor, "unset: picture {i} finished {a} encoders aside (at least {floor})");
        assert!(*h >= 1, "unset: picture {i}'s last part was not finished here");
    }
}
