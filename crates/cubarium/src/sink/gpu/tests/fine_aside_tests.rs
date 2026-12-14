//! FINE-ASIDE: the fine models' static list (plants, cover bricks, buildings) made on the
//! lister, end to end through the hosted presenter, on a few fine bloomcrowns on flat ground.
//! The implementer's own tests (the independent pass is separate):
//! - at rest the lister's list draws what the picture thread's list draws;
//! - a steady slow orbit, the lister given time to answer between pictures, never waits after
//!   its first moving picture;
//! - after a cut the first picture draws a list made for its own camera;
//! - a list asked by a pass since dropped is never installed in the next one;
//! - a stalled or panicking lister is a fine fault within the bound, the lists made on the
//!   picture thread from then on;
//! - dropping the sink ends the lister's thread.
//!
//! GPU; one test a process, as the neighbours.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::fine_aside::{FineLists, Trial};
use crate::sink::gpu::voxel::lister::{JOIN, STALL, WAIT};
use cubarium_gpu::wgpu_backend::render_core::fine::aside::AsideMeter;
use std::sync::mpsc;

const PASSES: usize = 400;

/// Fine models on, the plants drawn as models, the app's four-sample look (a mapped sun),
/// constant light; the static list on the lister (`aside`) or on the picture thread.
fn driver(aside: bool) -> Driver {
    let d = driver_configured(true, false, true, true, Some(PlantDraw::Models), |cfg| {
        cfg.light.ambient_floor = 1.0;
        cfg.light.ambient_tint = 0.0;
        cfg.light.ao = 0.0;
        cfg.light.sun = [0.3, -1.0, 0.2];
        cfg.render.fit = crate::voxel::FitSchedule { strikes: 1_000_000, retry_s: 0.0, retry_max_s: 0.0, forget_s: 1e6, room_margin: 1.0 };
    });
    d.host.set_antialiasing(cubarium_voxel::registry::Antialiasing::FourSamples);
    d.host.free_set_look(CoreLook::four_samples());
    d.host.free_set_fine_lists(aside);
    d
}

/// Three bloomcrowns on the soil (its top at y 2).
fn meadow() -> Live {
    let mut live = plot(false);
    for (x, z) in [(12, 6), (15, 8), (18, 5)] {
        let _ = live.seed(x, z, cubarium_voxel_flora::Species::Bloomcrown);
    }
    live
}

fn camera() -> CoreCamera {
    CoreCamera::perspective([15.0, 4.0, 6.5], 20.0, -25.0, 45.0, 11.0)
}

/// The meadow's first picture; the fine pass takes the world's voxels as 125 mm, as the
/// plants' models are baked (as `cover_wire_indep`).
fn start(d: &mut Driver, live: &Live) -> Vec<u8> {
    first_with(d, live, camera(), |st| {
        st.sink.fine_voxel_m = 0.125;
        // The assets read ahead at the install's voxel size, read again at this one.
        st.sink.fine_assets = None;
        st.sink.fine_models = None;
    })
}

fn with_state<R>(d: &Driver, f: impl FnOnce(&mut SinkState) -> R) -> R {
    let mut guard = d.host.shared.sink.lock().unwrap();
    f(guard.as_mut().expect("an installed world"))
}

/// What the static list shows after a picture.
#[derive(Debug, Clone, Copy)]
struct Seen {
    lists: FineLists,
    meter: Option<AsideMeter>,
    out: bool,
    dropped: u32,
    drawn: usize,
    arriving: usize,
}

fn seen(d: &Driver) -> Seen {
    with_state(d, |st| {
        let link = st.sink.fine_aside_state();
        let (out, dropped) = link.map_or((false, 0), |l| {
            let l = l.lock().unwrap();
            (l.job_out(), l.dropped)
        });
        let stats = st.sink.fine_plant_stats().unwrap_or_default();
        Seen { lists: st.sink.fine_lists(), meter: st.sink.fine_aside_meter(), out, dropped, drawn: stats.drawn, arriving: stats.arriving }
    })
}

fn submitted(d: &Driver) -> u64 {
    with_state(d, |st| st.sink.frames)
}

fn force_picture(d: &Driver) {
    with_state(d, |st| st.free_drawn = None);
}

/// One presenter call: whether it submitted a picture, the free frame handed over, its wall.
fn pass(d: &Driver) -> (bool, Option<HostedFrame>, Duration) {
    let before = submitted(d);
    let at = Instant::now();
    let frame = d.frame();
    (submitted(d) > before, frame.filter(|f| f.free), at.elapsed())
}

/// Present until the plants owe nothing and two calls in a row hand over no frame, the lister
/// given time to answer; the newest free picture and how many were handed over.
fn settle(d: &Driver, what: &str) -> (Option<Vec<u8>>, usize) {
    let (mut picture, mut pictures, mut quiet) = (None, 0, 0);
    for _ in 0..PASSES {
        let (_, frame, _) = pass(d);
        let s = seen(d);
        match frame {
            Some(f) => {
                quiet = 0;
                picture = Some(f.rgba);
                pictures += 1;
            }
            None if s.arriving == 0 => {
                quiet += 1;
                if quiet >= 2 {
                    return (picture, pictures);
                }
            }
            None => quiet = 0,
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("{what}: never settled in {PASSES} presenter calls: {:?}", seen(d));
}

/// Present until a call submits a picture (at most a few).
fn next_picture(d: &Driver, what: &str) -> (Seen, Option<Vec<u8>>, Duration) {
    for _ in 0..8 {
        let (drew, frame, took) = pass(d);
        if drew {
            return (seen(d), frame.map(|f| f.rgba), took);
        }
    }
    panic!("{what}: no picture submitted in eight presenter calls");
}

/// Time for the lister to answer the job out (its answer waits in the channel for the next
/// picture; these few plants' list takes well under a millisecond).
fn answered() {
    std::thread::sleep(Duration::from_millis(40));
}

/// The process's threads named `lister`.
fn listers() -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, |dir| {
        dir.filter_map(Result::ok)
            .filter(|t| std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim() == "lister"))
            .count()
    })
}

fn gpu(d: &Driver) -> Arc<cubarium_gpu::Gpu> {
    d.host.shared.sink.lock().unwrap().as_ref().unwrap().sink.gpu.clone()
}

/// **At rest the lister's list draws what the picture thread's list draws**, byte for byte,
/// with the fine plants drawn (the fixture checks the lister's list was installed, not made
/// on the picture thread, and holds instances).
#[test]
fn at_rest_the_lister_draws_what_the_picture_thread_draws() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let _ = settle(&d, "the lister's meadow");
    force_picture(&d);
    let (_, _, _) = next_picture(&d, "a picture at rest");
    answered();
    force_picture(&d);
    let (s, aside_picture, _) = next_picture(&d, "a picture at rest");
    let aside_picture = aside_picture.expect("a free picture");
    assert_eq!(s.lists, FineLists::Aside, "fixture: the list is made on the lister");
    let m = s.meter.expect("an aside meter");
    assert!(!m.sync && !m.waited, "at rest the lister's list was drawn: {m:?}");
    assert!(m.instances > 0 && s.drawn > 0, "fixture: the meadow shows fine plants: {s:?}");
    assert_eq!(m.guard, [0.0, 0.0], "at rest the list is exact: {m:?}");

    d.host.free_set_fine_lists(false);
    force_picture(&d);
    let (sync_picture, pictures) = settle(&d, "the picture thread's meadow");
    assert!(pictures > 0, "a picture was drawn after the switch");
    let s = seen(&d);
    assert_eq!(s.lists, FineLists::Sync, "fixture: the list is made on the picture thread now");
    assert!(s.meter.is_none());
    same(&aside_picture, &sync_picture.expect("a picture"), "the lister's meadow against the picture thread's");
    assert!(gpu(&d).take_errors().is_empty());
}

/// **A steady slow orbit never waits after its first moving picture**: 12 degrees a second
/// at 60 pictures a second (0.2 degrees a picture), the lister given time to answer between
/// pictures as a paced app gives it. The guard settles above zero and is reported.
#[test]
fn a_steady_slow_orbit_never_waits_after_its_first_picture() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let _ = settle(&d, "the lister's meadow");
    let mut cam = camera();
    let (mut waits, mut syncs, mut guard, mut sizes) = (0, 0, [0.0f32; 2], (0, 0));
    for i in 0..90 {
        cam.orbit(0.2, 0.0);
        d.host.free_place(cam);
        let at = Instant::now();
        let (s, _, _) = next_picture(&d, "an orbit picture");
        let m = s.meter.expect("an aside meter");
        if i > 0 {
            waits += usize::from(m.waited);
            syncs += usize::from(m.sync);
        }
        guard = m.guard;
        sizes = (m.instances, m.entries);
        // Paced at 60 pictures a second.
        if let Some(left) = Duration::from_micros(16_667).checked_sub(at.elapsed()) {
            std::thread::sleep(left);
        }
    }
    eprintln!("orbit at 12 deg/s: guard {guard:?} (voxels, degrees), list {sizes:?} (instances, entries), {syncs} own lists");
    assert_eq!(waits, 0, "a steady orbit waited after its first picture");
    assert!(syncs <= 2, "a steady orbit made {syncs} of its own lists after its first picture");
    assert!(guard[1] > 0.0, "a moving camera's list has a guard: {guard:?}");
    assert!(gpu(&d).take_errors().is_empty());
}

/// **After a cut the first picture draws a list made for its own camera**: the meadow settled,
/// a cut half way round: that picture's list is its own (made on the picture thread, exact),
/// and it equals the picture thread's picture of that camera once settled.
#[test]
fn after_a_cut_the_first_picture_draws_its_own_list() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let _ = settle(&d, "the lister's meadow");
    let cut = CoreCamera::perspective([15.0, 4.0, 6.5], 200.0, -30.0, 45.0, 9.0);
    d.host.free_place(cut);
    let (s, _, _) = next_picture(&d, "the cut's first picture");
    let m = s.meter.expect("an aside meter");
    assert!(m.sync, "the cut's first picture drew a list made for another camera: {m:?}");
    assert_eq!(m.guard, [0.0, 0.0], "the cut's own list is exact: {m:?}");
    assert!(m.instances > 0, "fixture: the cut sees fine plants: {m:?}");
    assert!(gpu(&d).take_errors().is_empty());
}

/// **A list asked by a pass since dropped is never installed**: a picture leaves a job out,
/// the fine pass is dropped (as a fault drops it); the next pass's first picture drops that
/// answer (counted), makes its own, and the meadow settles to its picture of before.
#[test]
fn a_list_of_a_dropped_pass_is_never_installed() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let (before, _) = settle(&d, "the lister's meadow");
    let (release, held) = mpsc::channel::<()>();
    let state = with_state(&d, |st| st.sink.fine_aside_state()).expect("the lister's link");
    state.lock().unwrap().trial = Trial { hold: Some(Arc::new(Mutex::new(held))), ..Trial::default() };
    force_picture(&d);
    let (s, _, _) = next_picture(&d, "a picture leaving a job out");
    assert!(s.out, "fixture: a job is out");
    state.lock().unwrap().trial = Trial::default();
    with_state(&d, |st| {
        let (core, _) = st.sink.core.as_mut().expect("a core");
        core.set_fine(&st.sink.gpu, &st.sink.renderer, None).expect("the fine pass dropped");
    });
    drop(release);
    force_picture(&d);
    let (s, _, _) = next_picture(&d, "the new pass's first picture");
    assert!(s.dropped >= 1, "the dropped pass's answer was not dropped: {s:?}");
    assert_eq!(s.lists, FineLists::Aside, "the lister is kept: {s:?}");
    let m = s.meter.expect("an aside meter");
    assert!(m.sync && m.faults == 0, "the new pass made its own list: {m:?}");
    let (after, _) = settle(&d, "the meadow after the pass's drop");
    if let (Some(a), Some(b)) = (after, before) {
        same(&a, &b, "the meadow after the pass's drop");
    }
    assert!(gpu(&d).take_errors().is_empty());
}

/// A picture that needs the books a held job has: the bound, then the lists on this thread.
fn faulting(trial: impl FnOnce(&mut Trial), what: &str) {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let _ = settle(&d, "the lister's meadow");
    let state = with_state(&d, |st| st.sink.fine_aside_state()).expect("the lister's link");
    trial(&mut state.lock().unwrap().trial);
    force_picture(&d);
    let _ = next_picture(&d, "a picture posting the failing job");
    // A cut: the list does not fit, so the picture needs the books.
    d.host.free_place(CoreCamera::perspective([15.0, 4.0, 6.5], 200.0, -30.0, 45.0, 9.0));
    let bound = WAIT + Duration::from_secs(2);
    let start = Instant::now();
    let mut given_up = false;
    for i in 0..20 {
        force_picture(&d);
        let (_, _, took) = next_picture(&d, "a picture after the failing job");
        // The picture that meets the fault waits at most the bound; the next makes the fine
        // pass afresh (its models read again: the plant tracker went with the books), as a
        // first picture does, which a debug build takes seconds over.
        let bound = if i == 0 { bound } else { Duration::from_secs(30) };
        assert!(took < bound, "{what}: picture {i} took {took:?} (bound {bound:?})");
        eprintln!("{what}: picture {i} took {took:?}");
        if seen(&d).lists == FineLists::Sync {
            given_up = true;
            break;
        }
        assert!(start.elapsed() < STALL + Duration::from_secs(5), "{what}: not given up in {:?}", start.elapsed());
    }
    assert!(given_up, "{what}: the lister was never given up");
    let (back, pictures) = settle(&d, "the meadow on the picture thread");
    assert!(pictures > 0 && back.is_some());
    let s = seen(&d);
    assert!(s.drawn > 0, "{what}: the fine plants are drawn again: {s:?}");
    assert!(gpu(&d).take_errors().is_empty());
}

#[test]
fn a_stalled_lister_is_a_fine_fault_within_the_bound() {
    let (release, held) = mpsc::channel::<()>();
    faulting(|t| t.hold = Some(Arc::new(Mutex::new(held))), "stalled");
    drop(release);
}

#[test]
fn a_panicking_list_is_a_fine_fault_within_the_bound() {
    faulting(|t| t.panic = true, "panicking");
}

/// **Dropping the sink ends the lister's thread** (shared by the vines and the fine lists):
/// idle, the thread has ended when the drop returns; busy in a list, the drop returns within
/// [`JOIN`] and a margin.
fn dropping_the_sink_lets_the_lister_go(busy: bool) {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let _ = settle(&d, "the lister's meadow");
    let state = with_state(&d, |st| st.sink.fine_aside_state()).expect("the lister's link");
    let (started, wait_start) = mpsc::channel::<()>();
    let (release, held) = mpsc::channel::<()>();
    state.lock().unwrap().trial = Trial {
        hold: busy.then(|| Arc::new(Mutex::new(held))), started: Some(started), ..Trial::default()
    };
    force_picture(&d);
    let _ = next_picture(&d, "a picture posting a job");
    wait_start.recv_timeout(Duration::from_secs(5)).expect("fixture: the lister started a list");
    assert_eq!(listers(), 1, "fixture: one lister thread, shared");
    drop(state);
    let taken = d.host.shared.sink.lock().unwrap().take();
    let at = Instant::now();
    drop(taken);
    let took = at.elapsed();
    let bound = JOIN + WAIT + Duration::from_secs(2);
    assert!(took < bound, "busy {busy}: dropping the sink took {took:?} (bound {bound:?})");
    if !busy {
        assert_eq!(listers(), 0, "the idle lister's thread had not ended when the sink's drop returned");
    }
    drop(release);
    let at = Instant::now();
    while listers() > 0 && at.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(listers(), 0, "busy {busy}: the lister's thread never ended once its list returned");
}

#[test]
fn dropping_the_sink_lets_an_idle_lister_go() {
    dropping_the_sink_lets_the_lister_go(false);
}

#[test]
fn dropping_the_sink_lets_a_busy_lister_go() {
    dropping_the_sink_lets_the_lister_go(true);
}
