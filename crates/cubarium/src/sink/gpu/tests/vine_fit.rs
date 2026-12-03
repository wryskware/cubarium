//! VINE-VRAM: the fine latticevine under the free camera's video-memory fit, end to end
//! through the hosted presenter (the app's renderer): the wall of `vine_cells_independent`
//! (two covered faces on a rock wall, an orthographic camera), allocations refused through the
//! device's fail hook. Each test sets the hook on the process's device and clears it on exit:
//! run them one a process (nextest). GPU; panics without a device like its neighbours.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::FitSchedule;
use crate::voxel::vine_fine::draw::Counts;
use cubarium_gpu::wgpu_backend::memory::{FailHook, GpuFault};
use std::sync::atomic::{AtomicBool, AtomicU32};

/// Passes a test waits through at most for one stage (each a presenter call that waits for
/// its frame on the GPU; the bakes run on worker threads meanwhile). A bound, not a pace.
const PASSES: usize = 400;

/// The hook on the device, cleared on drop (a failed test too).
struct Unhook(Arc<cubarium_gpu::Gpu>);
impl Drop for Unhook {
    fn drop(&mut self) {
        self.0.set_fail_hook(None);
    }
}

/// The wall's driver: `mesh`'s light, one vine baker (`light.vine_fine_workers`), an optional
/// packed-byte cap (`light.vine_fine_bytes`), and the fit's schedule (`[render.fit]`).
fn fitted(bytes: Option<u32>, fit: FitSchedule) -> Driver {
    let d = driver_configured(false, false, true, true, Some(PlantDraw::Models), |cfg| {
        cfg.light.ambient_floor = 1.0;
        cfg.light.ambient_tint = 0.0;
        cfg.light.ao = 0.0;
        cfg.light.sun = [0.0, -1.0, 0.0];
        cfg.light.vine_fine_workers = 1;
        if let Some(b) = bytes {
            cfg.light.vine_fine_bytes = b;
        }
        cfg.render.fit = fit;
    });
    // VINE-VRAM's pictures are compared byte for byte, settled when the presenter stops
    // drawing: the four-sample path's, asked for by name (Smooth keeps resolving a still view).
    d.host.set_antialiasing(cubarium_voxel::registry::Antialiasing::FourSamples);
    d.host.free_set_look(CoreLook { sun: SunPath::March, ..CoreLook::four_samples() });
    d
}

/// A schedule that steps down only after very many faults, tries due at once: every picture
/// is drawn at the asked size, comparable with the references.
fn patient() -> FitSchedule {
    FitSchedule { strikes: 1_000_000, retry_s: 0.0, retry_max_s: 0.0, forget_s: 1e6, room_margin: 1.0 }
}

/// The wall: a vine rooted below the lower face, covering the upper face too.
fn wall() -> Live {
    let mut live = plot(true);
    let id = seed(&mut live, ROOT, LOWER);
    assert!(live.flora.cover_face(&live.world, id, UPPER, 1.0));
    live
}

fn gpu(d: &Driver) -> Arc<cubarium_gpu::Gpu> {
    d.host.shared.sink.lock().unwrap().as_ref().unwrap().sink.gpu.clone()
}

fn counts(d: &Driver) -> Counts {
    d.host.vine_counts().expect("an installed world").1
}

/// What a fresh build and a rebuilt one must agree on: the copies at each level, the quads
/// submitted, the packed bytes charged, the copies demoted by the caps.
fn accounting(c: &Counts) -> ([u32; 4], u64, u64, u32) {
    (c.copies_by_level, c.submitted_quads, c.resident_bytes, c.demoted)
}

/// The device's live packed vine meshes: bytes and buffers.
fn packed(d: &Driver) -> Option<(u64, u32)> {
    gpu(d).memory_report().map(|r| (r.bytes_of("vine packed quads"), r.count_of("vine packed quads")))
}

/// Present until two passes in a row hand over no frame with the vine presenter owing nothing
/// after them (no bake waiting, no fade; a frame is handed over on the pass after its own),
/// and the newest free picture.
fn still(d: &Driver, mut picture: Vec<u8>) -> Vec<u8> {
    let mut quiet = 0;
    for _ in 0..PASSES {
        let frame = d.frame();
        let idle = d.host.vine_counts().is_none_or(|(_, c)| c.waiting == 0 && c.fading == 0);
        match frame {
            Some(f) => {
                quiet = 0;
                if f.free {
                    picture = f.rgba;
                }
            }
            None if idle => {
                quiet += 1;
                if quiet >= 2 {
                    return picture;
                }
            }
            None => quiet = 0,
        }
    }
    panic!("the picture never settled in {PASSES} passes");
}

/// **(a) The vine's allocations failing for a while with a settled wall on screen.** The wall
/// is drawn plain (the switch off: the reference for "plain marks") and then fine, settled
/// (the reference for the end). Every allocation labelled `vine ...` (packed meshes, the copy
/// table) then fails, and the vine is made again (the switch off and on, as the player's
/// switch does). While it fails: no renderer error (a presenter error would panic the pass),
/// nothing at the device's handler, the fit charged (faults in the stats), and every frame
/// drawn equals the plain picture (plain marks where fine detail is gone: no hole, no stale
/// or invalid mesh), at least one of them after a fault. The failures stop with nothing else
/// asked: the fine wall returns by itself and equals the settled reference, with the same
/// accounting. Rejects a vine fault that reaches the presenter as an error or the device's
/// handler, a fault that leaves a broken mesh drawn, and a vine that never comes back.
#[test]
fn vine_allocations_failing_for_a_while_show_plain_marks_then_the_settled_wall() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = fitted(None, patient());
    let live = wall();
    d.host.set_vine_fine(false);
    let plain = first(&mut d, &live, camera());
    let plain = still(&d, plain);
    d.host.set_vine_fine(true);
    let fine = fine_settled(&d, plain.clone());
    let settled = counts(&d);
    assert!(changed(&fine, &plain) > 0, "fixture: the wall shows fine detail");
    let gpu = gpu(&d);
    let _ = gpu.take_errors();
    let failing = Arc::new(AtomicBool::new(true));
    let fails = failing.clone();
    gpu.set_fail_hook(Some(Arc::new(move |_: &cubarium_gpu::Gpu, label: &str, _| {
        fails.load(Ordering::SeqCst) && label.starts_with("vine ")
    }) as FailHook));
    let _hook = Unhook(gpu.clone());
    let faults_before = d.host.stats().free_faults;
    d.host.set_vine_fine(false);
    let off = still(&d, plain.clone());
    same(&off, &plain, "the switch off while the vine's allocations fail");
    d.host.set_vine_fine(true);
    let (mut drawn, mut after_fault) = (0, 0);
    let mut faults = 0;
    for _ in 0..PASSES {
        let frame = d.frame().filter(|f| f.free);
        let now = d.host.stats().free_faults - faults_before;
        if let Some(f) = frame {
            same(&f.rgba, &plain, "a frame drawn while the vine's allocations fail");
            drawn += 1;
            after_fault += usize::from(faults > 0);
        }
        faults = now;
        if faults >= 2 && after_fault >= 1 {
            break;
        }
    }
    let device_errors = gpu.take_errors();
    assert!(faults >= 2, "the vine's refused allocations never charged the fit: {faults} faults, {drawn} frames drawn");
    assert!(after_fault >= 1, "no frame was drawn after a vine fault: {faults} faults, {drawn} frames drawn");
    assert!(device_errors.is_empty(), "the vine's faults reached the device's handler: {device_errors:?}");
    assert_eq!(d.host.stats().free_fit_step, 0, "fixture: the patient schedule kept the asked size");

    failing.store(false, Ordering::SeqCst);
    let back = fine_settled(&d, plain.clone());
    same(&back, &fine, "the fine wall once the allocations succeed again");
    assert_eq!(accounting(&counts(&d)), accounting(&settled), "the vine's accounting after the failures");
    assert!(gpu.take_errors().is_empty());
}

/// **(b) The core dropped by a fault that is not the vine's, while the vine is resident.** The
/// fine wall settled from a fresh install (its accounting and the device's packed vine meshes
/// recorded), then the free camera's core dropped as every core guard drops it
/// (`free_core_fault` with an out-of-memory fault of a core allocation). With nothing else
/// asked (no resize, no camera move, the presenter's state left as the fault left it), the
/// core is made again,
/// the vine is asked for and drawn again: the settled picture equals the one before, the
/// presenter's accounting equals the fresh build's, and the device holds the same packed
/// meshes (the dropped core's were freed with it, none charged twice). Rejects a presenter
/// that keeps the dropped core's meshes as resident (charged, or drawn from), one that never
/// asks for them again, and meshes leaked across the drop.
#[test]
fn vine_resident_through_a_core_drop_is_drawn_again_with_a_fresh_builds_accounting() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = fitted(None, patient());
    d.host.set_vine_fine(true);
    let live = wall();
    let first_picture = first(&mut d, &live, camera());
    let fine = fine_settled(&d, first_picture);
    let fresh = counts(&d);
    let fresh_packed = packed(&d);
    assert!(fresh.submitted_quads > 0 && fresh.resident_bytes > 0, "fixture: the fine vine is resident: {fresh:?}");
    let epoch = {
        let mut guard = d.host.shared.sink.lock().unwrap();
        let st = guard.as_mut().unwrap();
        let epoch = st.sink.vine_epoch;
        assert!(epoch.is_some(), "fixture: the core holds the vine's meshes");
        let fault = GpuFault::OutOfMemory("Out of Memory: a core allocation refused (label = 'core test')".into());
        let sub = st.sink.free_core_fault(&mut st.free_flight, SIZE, fault, Instant::now());
        assert!(sub.faulted && st.sink.core.is_none(), "fixture: the core was dropped");
        epoch
    };
    let mut remade = false;
    for _ in 0..PASSES {
        d.frame();
        let guard = d.host.shared.sink.lock().unwrap();
        let sink = &guard.as_ref().unwrap().sink;
        if sink.core.is_some() && sink.vine_epoch.is_some() && sink.vine_epoch != epoch {
            remade = true;
            break;
        }
    }
    assert!(remade, "the core and its vine meshes were never made again");
    let back = fine_settled(&d, fine.clone());
    same(&back, &fine, "the fine wall after the core was made again");
    assert_eq!(accounting(&counts(&d)), accounting(&fresh), "the vine's accounting after the core drop");
    assert_eq!(packed(&d), fresh_packed, "the device's packed vine meshes after the core drop (bytes, buffers)");
    assert!(gpu(&d).take_errors().is_empty());
}

/// **(c) A vine refused by its own cap charges nothing to the fit.** The packed-byte cap
/// (`light.vine_fine_bytes`) set to one quad, so every visible copy is refused, with a fit that
/// steps down at the first fault. With the vine on: no fault in the stats, the fit at full
/// quality with no log line, no packed vine mesh ever asked of the device, copies demoted, and
/// the picture is the plain one. Rejects a cap refusal counted as a memory shortage.
#[test]
fn vine_refused_by_its_own_cap_charges_nothing_to_the_fit() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let strict = FitSchedule { strikes: 1, retry_s: 1e6, retry_max_s: 1e6, forget_s: 1e6, room_margin: 1.0 };
    let mut d = fitted(Some(8), strict);
    let live = wall();
    d.host.set_vine_fine(false);
    let plain = first(&mut d, &live, camera());
    let plain = still(&d, plain);
    let gpu = gpu(&d);
    let asked = Arc::new(AtomicU32::new(0));
    let count = asked.clone();
    gpu.set_fail_hook(Some(Arc::new(move |_: &cubarium_gpu::Gpu, label: &str, _| {
        if label == "vine packed quads" {
            count.fetch_add(1, Ordering::SeqCst);
        }
        false
    }) as FailHook));
    let _hook = Unhook(gpu.clone());
    let _ = d.host.take_fit_notes();
    let faults_before = d.host.stats().free_faults;
    d.host.set_vine_fine(true);
    let capped = still(&d, plain.clone());
    let c = counts(&d);
    assert!(c.demoted > 0 && c.submitted_quads == 0, "fixture: the cap refused every copy: {c:?}");
    assert_eq!(d.host.stats().free_faults - faults_before, 0, "a cap refusal was charged to the fit");
    assert_eq!(d.host.stats().free_fit_step, 0, "the fit stepped down for a cap refusal");
    assert_eq!(d.host.take_fit_notes(), Vec::<String>::new(), "the fit logged a cap refusal");
    assert_eq!(asked.load(Ordering::SeqCst), 0, "a refused copy asked the device for a packed mesh");
    same(&capped, &plain, "the wall with every copy refused by the cap");
    assert!(gpu.take_errors().is_empty());
}

/// Present (Smooth draws on every pass, so no pass without a frame is waited for) until the
/// vine presenter has nothing waiting or fading and `done` holds, three passes in a row.
fn vine_idle(d: &Driver, done: impl Fn(&Counts) -> bool, what: &str) -> Counts {
    let mut calm = 0;
    for _ in 0..PASSES {
        let _ = d.frame();
        let c = counts(d);
        calm = if c.waiting == 0 && c.fading == 0 && done(&c) { calm + 1 } else { 0 };
        if calm >= 3 {
            return c;
        }
    }
    panic!("{what}: never idle in {PASSES} passes: {:?}", counts(d));
}

/// **RESOLVE-DEFAULT: the render scale changes no vine level.** The fine vine picks each
/// visible copy's level from the pixels a voxel spans at it, and that size must be the OUTPUT
/// picture's at every render scale, as the fine models' (RESOLVE-LEVELS): a smaller render
/// target changes sharpness, never which mesh is drawn. The wall seen orthographically, 14
/// voxels over 112 output rows: a voxel spans 8 output pixels, a 1/8-voxel vine cube 1.
/// `render.fine.normal_px` is set so the ideal level at the output is 1.25 (hand worked:
/// ideal = log2(target_px / (px * 1/8)), target_px = normal_px * 112 / 1080): every copy draws
/// level 1. Picked by the render target instead, 67 % asks 1.25 + log2 1.5 = 1.83 and 50 %
/// 2.25, level 2 both, so the expectation tells the two picks apart. Each arm starts the vine
/// afresh (the switch off and on: no level kept by hysteresis from the arm before). Four
/// samples, Smooth 100 %, 67 % and 50 % submit the same copies at the same levels, the same
/// quads and bytes, with the same copies demoted by the caps (none here).
#[test]
fn the_render_scale_changes_no_vine_level() {
    use cubarium_voxel::registry::Antialiasing;
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let px = cubarium_gpu::wgpu_backend::render_core::fine::px_per_voxel(&camera().view(SIZE), SIZE, [10.5, 4.0, 6.0]);
    assert!((px - 8.0).abs() < 1e-3, "fixture: a voxel spans {px} output pixels (8 asked)");
    let normal_px = px * 0.125 * 1.25f32.exp2() * cubarium_voxel::registry::FINE_REFERENCE_ROWS / SIZE.1 as f32;
    let mut d = driver_configured(false, false, true, true, Some(PlantDraw::Models), |cfg| {
        cfg.light.ambient_floor = 1.0;
        cfg.light.ambient_tint = 0.0;
        cfg.light.ao = 0.0;
        cfg.light.sun = [0.0, -1.0, 0.0];
        cfg.light.vine_fine_workers = 1;
        cfg.render.fit = patient();
        cfg.render.fine.normal_px = normal_px;
        cfg.render.fine.detail = crate::voxel::FineDetail::Normal;
    });
    d.host.free_set_look(CoreLook { sun: SunPath::March, ..free_cam::app_look() });
    let live = wall();
    d.host.set_vine_fine(false);
    let _ = first(&mut d, &live, camera());
    let arms = [
        ("four samples", Antialiasing::FourSamples, 1.0),
        ("smooth 100 %", Antialiasing::Smooth, 1.0),
        ("smooth 67 %", Antialiasing::Smooth, 1.5),
        ("smooth 50 %", Antialiasing::Smooth, 2.0),
    ];
    let mut seen = Vec::new();
    for (name, mode, ratio) in arms {
        d.host.set_antialiasing(mode);
        d.host.set_render_ratio(ratio);
        d.host.set_vine_fine(false);
        vine_idle(&d, |c| c.copies_by_level == [0; 4], &format!("{name}: the switch off clears the vine"));
        d.host.set_vine_fine(true);
        let c = vine_idle(&d, |c| c.submitted_quads > 0, &format!("{name}: the fine wall settles"));
        eprintln!("{name}: copies by level {:?}, quads {}, bytes {}, demoted {}",
            c.copies_by_level, c.submitted_quads, c.resident_bytes, c.demoted);
        let copies = c.copies_by_level[1];
        assert!(copies > 0 && c.copies_by_level == [0, copies, 0, 0],
            "{name}: every copy draws level 1: {:?}", c.copies_by_level);
        seen.push((name, accounting(&c)));
    }
    for (name, a) in &seen[1..] {
        assert_eq!(*a, seen[0].1, "{name} against four samples: (copies by level, quads, bytes, demoted)");
    }
    assert!(gpu(&d).take_errors().is_empty());
}
