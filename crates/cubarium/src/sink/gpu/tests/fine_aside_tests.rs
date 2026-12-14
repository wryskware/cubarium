//! FINE-ASIDE: the fine models' static list (plants, cover bricks, buildings) made on the
//! lister, end to end through the hosted presenter, on a few fine bloomcrowns on flat ground.
//! The implementer's own tests (the independent pass is separate):
//! - at rest the lister's list draws what the picture thread's list draws;
//! - a steady slow orbit, the lister given time to answer between pictures, never waits after
//!   its first moving picture;
//! - after a cut the first picture draws a list made for its own camera;
//! - a list asked by a pass since dropped is never installed in the next one;
//! - a stalled or panicking lister is a fine fault within the bound, the lists made on the
//!   picture thread then;
//! - dropping the sink ends the lister's thread.
//!
//! ASIDE-STALL (a late list is not a fault):
//! - a picture a little past the list's guard while the books are out draws that list at
//!   once (its plants too), late, and no fault is counted;
//! - a cut while the books are out waits for them past the old 250 ms bound and draws its own
//!   exact list, no fault;
//! - a vine job held by a gate does not delay a fine job (the fine lists' own thread);
//! - a panicking list is a fault, the fine models come back in full, and the lister is tried
//!   again; three faults end on the picture thread, said in one line.
//!
//! CORE-DROP: a core dropped while a list is out, the camera moved meanwhile, comes back with
//! exact lists at once, its fine plants whole, and the presenter goes quiet.
//!
//! GPU; one test a process, as the neighbours.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::fine_aside::{FineLists, Trial, FAULTS};
use crate::sink::gpu::voxel::lister::{JOIN, Lister, STALL, VineAside, VineJob, VinePlan, VineRun, WAIT};
use crate::voxel::vine_fine::draw::{Counts, Picked};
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
    /// The fine lister's faults this session and the times it was tried again.
    faults: (u32, u32),
}

fn seen(d: &Driver) -> Seen {
    with_state(d, |st| {
        let link = st.sink.fine_aside_state();
        let (out, dropped) = link.map_or((false, 0), |l| {
            let l = l.lock().unwrap();
            (l.job_out(), l.dropped)
        });
        let stats = st.sink.fine_plant_stats().unwrap_or_default();
        Seen { lists: st.sink.fine_lists(), meter: st.sink.fine_aside_meter(), out, dropped, drawn: stats.drawn, arriving: stats.arriving, faults: st.sink.fine_aside_faults() }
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

/// The process's threads named `name`.
fn threads(name: &str) -> usize {
    std::fs::read_dir("/proc/self/task").map_or(0, |dir| {
        dir.filter_map(Result::ok)
            .filter(|t| std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim() == name))
            .count()
    })
}

/// The process's fine lister threads (ASIDE-STALL: the fine lists' own, `fine-lister`).
fn listers() -> usize {
    threads("fine-lister")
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
/// ASIDE-STALL: the bound is [`STALL`] from when the job was asked (it was [`WAIT`], and a
/// longer wait was a fault; now a list may take as long as it needs up to a stall).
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
    let bound = STALL + Duration::from_secs(2);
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
    assert_eq!(listers(), 1, "fixture: one fine lister thread");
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

// --- ASIDE-STALL ---------------------------------------------------------------------------

/// The link's job out held until `release` drops (the books stay out).
fn hold_next_job(d: &Driver) -> (mpsc::Sender<()>, Arc<Mutex<LinkState>>) {
    let (release, held) = mpsc::channel::<()>();
    let state = with_state(d, |st| st.sink.fine_aside_state()).expect("the lister's link");
    state.lock().unwrap().trial = Trial { hold: Some(Arc::new(Mutex::new(held))), ..Trial::default() };
    (release, state)
}

use crate::sink::gpu::voxel::fine_aside::LinkState;

/// **A late list is not a fault**: the meadow settled, the next job held (the books out); the
/// camera turned a quarter of a degree (well inside "a little": [`SLACK_FLOOR`] for a list at
/// rest). That picture draws the list it has at once (late, not its own, not waited for),
/// its plants still drawn, and no fault is counted; once the job is let go the newer lists
/// come in and the meadow settles with no fault.
///
/// [`SLACK_FLOOR`]: cubarium_gpu::wgpu_backend::render_core::fine::aside::SLACK_FLOOR
#[test]
fn a_late_list_after_a_small_move_is_drawn_and_no_fault() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let _ = settle(&d, "the lister's meadow");
    let (release, state) = hold_next_job(&d);
    force_picture(&d);
    let (s, _, _) = next_picture(&d, "a picture leaving a job out");
    assert!(s.out, "fixture: a job is out");
    state.lock().unwrap().trial = Trial::default();
    let mut cam = camera();
    cam.orbit(0.25, 0.0);
    d.host.free_place(cam);
    let (s, picture, _) = next_picture(&d, "a picture a little past the list");
    let m = s.meter.expect("an aside meter");
    assert!(m.stale && !m.sync && !m.waited, "the picture drew the list it had, late, without waiting: {m:?}");
    assert!(s.out, "the job is still out: the picture did not wait for it: {s:?}");
    assert!(m.instances > 0 && picture.is_some(), "the late list's plants are drawn, not the animals alone: {m:?}");
    assert_eq!(s.faults, (0, 0), "a late list is no fault: {s:?}");
    assert_eq!(s.lists, FineLists::Aside);
    drop(release);
    // The camera stays: the late picture owes one, so the presenter draws on unforced until
    // the exact list for this camera is drawn.
    let (_, pictures) = settle(&d, "the meadow after the late list");
    let s = seen(&d);
    assert!(pictures > 0, "the late list was left on screen: no picture followed it: {s:?}");
    let m = s.meter.expect("an aside meter");
    assert!(!m.stale && m.guard == [0.0, 0.0], "at rest the exact list is drawn: {m:?}");
    assert_eq!((s.lists, s.faults), (FineLists::Aside, (0, 0)), "the lister kept, no fault: {s:?}");
    assert!(gpu(&d).take_errors().is_empty());
}

/// **A cut while the books are out waits for them and draws its own exact list**: the job
/// held, a cut half way round; the job let go only once the picture waits, and a little past
/// the old bound ([`WAIT`], 250 ms, past which a wait was a fault). The picture waited that
/// long, drew a list made for its own camera (exact), and no fault is counted.
#[test]
fn a_cut_while_the_books_are_out_waits_and_draws_its_own_list() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let _ = settle(&d, "the lister's meadow");
    let (release, state) = hold_next_job(&d);
    force_picture(&d);
    let (s, _, _) = next_picture(&d, "a picture leaving a job out");
    assert!(s.out, "fixture: a job is out");
    let (waiting, picture_waits) = mpsc::channel::<()>();
    {
        let mut st = state.lock().unwrap();
        st.trial = Trial::default();
        st.waiting = Some(waiting);
    }
    let late = WAIT + Duration::from_millis(100);
    let opener = std::thread::spawn(move || {
        if picture_waits.recv_timeout(Duration::from_secs(60)).is_ok() {
            std::thread::sleep(late);
        }
        drop(release);
    });
    d.host.free_place(CoreCamera::perspective([15.0, 4.0, 6.5], 200.0, -30.0, 45.0, 9.0));
    let (s, _, _) = next_picture(&d, "the cut's first picture");
    opener.join().unwrap();
    state.lock().unwrap().waiting = None;
    let m = s.meter.expect("an aside meter");
    assert!(m.sync && m.waited && !m.stale, "the cut waited for the books and made its own list: {m:?}");
    assert!(m.wait_ms >= late.as_secs_f64() * 1e3, "fixture: the picture waited past the old bound: {m:?}");
    assert_eq!(m.guard, [0.0, 0.0], "the cut's own list is exact: {m:?}");
    assert!(m.instances > 0, "fixture: the cut sees fine plants: {m:?}");
    assert_eq!((s.lists, s.faults), (FineLists::Aside, (0, 0)), "a long list is no fault: {s:?}");
    assert!(gpu(&d).take_errors().is_empty());
}

fn empty_plan(job: VineJob) -> VinePlan {
    VinePlan { made_at: job.made_at, picked: Some(Picked::default()), uploads: job.uploads, counts: Counts::default(),
        frames: 1, pending: false, settled: true, elapsed: Duration::ZERO }
}

/// **A vine job held by a gate does not delay a fine job**: the vines chosen on the lister,
/// its pick held (it has begun and holds its thread); a fine job asked meanwhile begins at
/// once, on the fine lists' own thread. (On one shared thread it would wait for the gate.)
#[test]
fn a_held_vine_job_does_not_delay_a_fine_job() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    d.host.free_set_vine_lists(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    // (The vines' lister keeps asking, so the presenter never settles: a few pictures.)
    for _ in 0..4 {
        force_picture(&d);
        let _ = next_picture(&d, "the lister's meadow");
        answered();
    }
    let (vine_release, vine_held) = mpsc::channel::<()>();
    let vine_held = Arc::new(Mutex::new(vine_held));
    let (vine_began, vine_started) = mpsc::channel::<()>();
    let lister = Lister::spawn_with(move || -> VineRun {
        let (held, began) = (vine_held.clone(), vine_began.clone());
        Box::new(move |job| {
            let _ = began.send(());
            let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(60));
            empty_plan(job)
        })
    }).unwrap();
    with_state(&d, |st| st.sink.vine_aside = Some(VineAside::with_lister(lister)));
    force_picture(&d);
    let _ = next_picture(&d, "a picture asking a vine pick");
    vine_started.recv_timeout(Duration::from_secs(30)).expect("fixture: the vine pick began and is held");
    let (fine_began, fine_started) = mpsc::channel::<()>();
    let state = with_state(&d, |st| st.sink.fine_aside_state()).expect("the lister's link");
    state.lock().unwrap().trial = Trial { started: Some(fine_began), ..Trial::default() };
    let mut began = false;
    for _ in 0..8 {
        force_picture(&d);
        let _ = next_picture(&d, "a picture asking a fine list");
        if fine_started.recv_timeout(Duration::from_secs(1)).is_ok() {
            began = true;
            break;
        }
    }
    assert!(began, "no fine list began while a vine pick was held");
    assert_eq!((threads("lister"), threads("fine-lister")), (1, 1), "the vines' lister and the fine lists' own");
    assert_eq!(seen(&d).faults, (0, 0));
    state.lock().unwrap().trial = Trial::default();
    drop(vine_release);
    assert!(gpu(&d).take_errors().is_empty());
}

/// Present until `done` holds for what is seen (at most `n` pictures); what was seen.
fn until(d: &Driver, n: usize, what: &str, done: impl Fn(&Seen) -> bool) -> Seen {
    for _ in 0..n {
        force_picture(d);
        let (s, _, _) = next_picture(d, what);
        if done(&s) {
            return s;
        }
    }
    panic!("{what}: not seen in {n} pictures: {:?}", seen(d));
}

/// **A panicking list is a fault; the fine models come back in full; the lister is tried
/// again**: the meadow settled, the cool-down made nought (the lister tried again at the next
/// picture), the next job panics. The fault is counted once, the lists go to the picture
/// thread and come back to the lister, and the meadow settles to its picture of before.
#[test]
fn a_panicking_list_is_a_fault_and_the_lister_is_tried_again() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let (before, _) = settle(&d, "the lister's meadow");
    with_state(&d, |st| st.sink.fine_aside.cool = Duration::ZERO);
    let state = with_state(&d, |st| st.sink.fine_aside_state()).expect("the lister's link");
    state.lock().unwrap().trial = Trial { panic: true, ..Trial::default() };
    drop(state);
    let s = until(&d, 20, "the panic's fault", |s| s.faults.0 > 0);
    assert_eq!(s.faults, (1, 0), "one fault: {s:?}");
    let s = until(&d, 20, "the lister tried again", |s| s.faults.1 > 0 && s.lists == FineLists::Aside);
    assert_eq!(s.faults, (1, 1), "one fault, tried again once: {s:?}");
    let (after, _) = settle(&d, "the meadow after the fault");
    let s = seen(&d);
    assert_eq!((s.lists, s.faults), (FineLists::Aside, (1, 1)), "on the lister again, no further fault: {s:?}");
    let m = s.meter.expect("an aside meter");
    assert!(m.instances > 0 && s.drawn > 0, "the fine plants are drawn again: {s:?}");
    if let (Some(a), Some(b)) = (after, before) {
        same(&a, &b, "the meadow after the fault");
    }
    assert!(gpu(&d).take_errors().is_empty());
}

/// **Three faults end on the picture thread, said in one line**: every list panics, the
/// cool-down nought. After [`FAULTS`] faults (tried again twice between) the lists stay on
/// the picture thread whatever is asked, the last fault's line says so, and the meadow's
/// fine plants are drawn there.
#[test]
fn three_faults_end_on_the_picture_thread_with_a_line() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let _ = settle(&d, "the lister's meadow");
    let state = with_state(&d, |st| {
        st.sink.fine_aside.cool = Duration::ZERO;
        st.sink.fine_aside.trial = Trial { panic: true, ..Trial::default() };
        st.sink.fine_aside_state()
    }).expect("the lister's link");
    state.lock().unwrap().trial = Trial { panic: true, ..Trial::default() };
    drop(state);
    let s = until(&d, 80, "three faults", |s| s.faults.0 >= FAULTS);
    assert_eq!(s.faults, (FAULTS, FAULTS - 1), "three faults, tried again twice: {s:?}");
    for _ in 0..6 {
        force_picture(&d);
        let (s, _, _) = next_picture(&d, "a picture after the third fault");
        assert_eq!((s.lists, s.faults), (FineLists::Sync, (FAULTS, FAULTS - 1)), "never tried again: {s:?}");
    }
    let said = with_state(&d, |st| std::mem::take(&mut st.sink.fine_aside.said));
    assert_eq!(said.len(), FAULTS as usize, "a line a fault: {said:?}");
    let session: Vec<_> = said.iter().filter(|l| l.contains("for the rest of the session")).collect();
    assert_eq!(session.len(), 1, "one line says the lists stay on the picture thread: {said:?}");
    assert!(said.last().unwrap().contains("for the rest of the session"), "the last fault says it: {said:?}");
    let (back, _) = settle(&d, "the meadow on the picture thread");
    assert!(back.is_some() && seen(&d).drawn > 0, "the fine plants are drawn on the picture thread");
    assert!(gpu(&d).take_errors().is_empty());
}

// --- CORE-DROP ---------------------------------------------------------------------------------

/// **A core dropped while a list is out, the camera moved meanwhile, comes back whole and
/// quiet**: the meadow settled; a small turn leaves a job out (held); the render core dropped
/// as a core fault drops it, the job let go, the camera put back where it was. Once the core is
/// made again, every picture draws an exact list (guard none: the camera's travel across the
/// gap, when nothing was drawn, is no motion), the held job's answer is dropped as void, the
/// meadow settles (the presenter goes quiet) to its picture and its fine plants of before,
/// nothing faults and nothing is owed. Rejects a guard carried over the core's drop (the
/// presenter then draws on until the camera has been still for the lister's `STILL`).
#[test]
fn a_core_dropped_while_a_list_is_out_comes_back_whole_and_quiet() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = meadow();
    let _ = start(&mut d, &live);
    let (before, _) = settle(&d, "the lister's meadow");
    let before = before.expect("a picture of the meadow");
    let rest = seen(&d);
    let rest_meter = rest.meter.expect("an aside meter");
    assert!(rest_meter.instances > 0 && rest.drawn > 0, "fixture: the meadow shows fine plants: {rest:?}");
    let (release, state) = hold_next_job(&d);
    let mut turned = camera();
    turned.orbit(1.0, 0.0);
    d.host.free_place(turned);
    let (s, _, _) = next_picture(&d, "a picture after a small turn");
    assert!(s.out, "fixture: the turned picture left a job out: {s:?}");
    state.lock().unwrap().trial = Trial::default();
    with_state(&d, |st| {
        let fault = cubarium_gpu::wgpu_backend::memory::GpuFault::OutOfMemory("Out of Memory: a core allocation refused (label = 'core drop test')".into());
        let sub = st.sink.free_core_fault(&mut st.free_flight, SIZE, fault, Instant::now());
        assert!(sub.faulted && st.sink.core.is_none(), "fixture: the core was dropped");
    });
    drop(release);
    d.host.free_place(camera());
    let mut remade = false;
    for _ in 0..12 {
        let _ = pass(&d);
        if with_state(&d, |st| st.sink.core.is_some()) {
            remade = true;
            break;
        }
    }
    assert!(remade, "the core was made again within twelve presenter calls");
    // A few pictures on, the lister given time to answer each: each draws an exact list.
    for i in 0..4 {
        answered();
        force_picture(&d);
        let (s, _, _) = next_picture(&d, "a picture of the new core");
        let m = s.meter.expect("an aside meter");
        assert!(m.guard == [0.0, 0.0] && !m.stale, "picture {i} of the new core drew a guarded or late list for a still camera: {m:?}");
        assert_eq!((s.lists, s.faults), (FineLists::Aside, (0, 0)), "the lister kept, no fault: {s:?}");
    }
    let (back, _) = settle(&d, "the meadow after the core's drop");
    let s = seen(&d);
    assert!(s.dropped >= 1, "the held job's answer was not dropped as void: {s:?}");
    assert!(!with_state(&d, |st| st.sink.fine_aside_owed()), "a picture is still owed at rest: {s:?}");
    let m = s.meter.expect("an aside meter");
    assert_eq!((m.instances, s.drawn), (rest_meter.instances, rest.drawn), "the fine models after the core's drop: {s:?}");
    if let Some(back) = back {
        same(&back, &before, "the meadow after the core's drop");
    }
    assert!(gpu(&d).take_errors().is_empty());
}
