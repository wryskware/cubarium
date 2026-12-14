//! VINE-ASIDE (independent test pass): the vines' copies chosen on the lister thread, end to
//! end through the hosted presenter, on the wall of `vine_cells_independent` (a vine covering
//! two faces of a rock wall, an orthographic camera at rest). Expectations come from the
//! package's requirements, not from the code:
//! - at rest the lister's path draws what the picture thread's path draws;
//! - a cut, a load of another world and a resize each make that very picture draw a pick made
//!   for it (never the earlier pick);
//! - a job out when the core is dropped comes back void and is never applied;
//! - at rest no job is sent, however many pictures are drawn;
//! - a stalled or panicking lister never hangs a picture, and a dropped sink lets the thread go.
//!
//! GPU; one test a process (the device and its hooks are the process's), as the neighbours.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::lister::{Lister, VineAside, VineJob, VinePlan, VineRun, JOIN, STALL, WAIT};
use crate::voxel::FitSchedule;
use crate::voxel::vine_fine::draw::{Counts, Picked};
use std::sync::mpsc;

/// Presenter calls a stage may take at most (each waits for its frame on the GPU; the bakes
/// run on worker threads meanwhile). A bound, not a pace.
const PASSES: usize = 400;

/// The wall's driver as `vine_fit`'s: one vine baker, a fit that never steps down, the
/// four-sample look (pictures comparable byte for byte once settled), the fine vine on, and
/// the vines chosen on the lister (`aside`) or on the picture thread.
fn driver(aside: bool) -> Driver {
    let d = driver_configured(false, false, true, true, Some(PlantDraw::Models), |cfg| {
        cfg.light.ambient_floor = 1.0;
        cfg.light.ambient_tint = 0.0;
        cfg.light.ao = 0.0;
        cfg.light.sun = [0.0, -1.0, 0.0];
        cfg.light.vine_fine_workers = 1;
        cfg.render.fit = FitSchedule { strikes: 1_000_000, retry_s: 0.0, retry_max_s: 0.0, forget_s: 1e6, room_margin: 1.0 };
    });
    d.host.set_antialiasing(cubarium_voxel::registry::Antialiasing::FourSamples);
    d.host.free_set_look(CoreLook { sun: SunPath::March, ..CoreLook::four_samples() });
    d.host.set_vine_fine(true);
    d.host.free_set_vine_lists(aside);
    d
}

/// The wall: a vine rooted below the lower face, covering the upper face too.
fn wall() -> Live {
    let mut live = plot(true);
    let id = seed(&mut live, ROOT, LOWER);
    assert!(live.flora.cover_face(&live.world, id, UPPER, 1.0));
    live
}

/// The same wall with a second vine one brick to the right (x 17, the brick 16..24), both in
/// the camera's view: one more vine copy than [`wall`].
fn two_vines() -> Live {
    let mut live = wall();
    let root = Site { x: 17, ..ROOT };
    let face = Face { x: 17, ..LOWER };
    let _ = seed(&mut live, root, face);
    live
}

/// A tight view (two voxels tall) of the wall's far end, away from the vine.
fn tight() -> CoreCamera {
    CoreCamera::orthographic([21.5, 6.5, 5.5], 0.0, 0.0, 2.0)
}

fn with_state<R>(d: &Driver, f: impl FnOnce(&mut SinkState) -> R) -> R {
    let mut guard = d.host.shared.sink.lock().unwrap();
    f(guard.as_mut().expect("an installed world"))
}

/// What the lister's side of the sink shows after a picture.
#[derive(Debug, Clone, Copy)]
struct Seen {
    aside: bool,
    in_flight: bool,
    frames: u64,
    waited: bool,
    dropped: u32,
    faults: u64,
    counts: Counts,
}

fn seen(d: &Driver) -> Seen {
    with_state(d, |st| {
        let (_, counts, _) = st.sink.vine_state();
        match st.sink.vine_aside.as_ref() {
            Some(a) => Seen { aside: true, in_flight: a.in_flight(), frames: a.frames, waited: a.meter.waited,
                dropped: a.meter.dropped, faults: a.faults, counts },
            None => Seen { aside: false, in_flight: false, frames: 0, waited: false, dropped: 0, faults: 0, counts },
        }
    })
}

fn submitted(d: &Driver) -> u64 {
    with_state(d, |st| st.sink.frames)
}

/// One presenter call; whether it submitted a picture, the frame handed over, and its wall time.
fn pass(d: &Driver) -> (bool, Option<HostedFrame>, Duration) {
    let before = submitted(d);
    let at = Instant::now();
    let frame = d.frame();
    (submitted(d) > before, frame, at.elapsed())
}

/// Ask for a picture although nothing changed (as a particle or a clock would).
fn force_picture(d: &Driver) {
    with_state(d, |st| st.free_drawn = None);
}

/// Present until two calls in a row hand over no frame with the vines owing nothing (no bake
/// waiting, no fade, no pick out); the newest free picture handed over, and how many were.
fn settle(d: &Driver, what: &str) -> (Option<Vec<u8>>, usize) {
    let (mut picture, mut pictures, mut quiet) = (None, 0, 0);
    for _ in 0..PASSES {
        let frame = d.frame();
        let idle = with_state(d, |st| {
            let (_, c, owed) = st.sink.vine_state();
            c.waiting == 0 && c.fading == 0 && !owed
        });
        match frame {
            Some(f) => {
                quiet = 0;
                if f.free {
                    picture = Some(f.rgba);
                    pictures += 1;
                }
            }
            None if idle => {
                quiet += 1;
                if quiet >= 2 {
                    return (picture, pictures);
                }
            }
            None => quiet = 0,
        }
    }
    panic!("{what}: never settled in {PASSES} presenter calls: {:?}", seen(d));
}

/// What two pictures of the vines at rest must agree on: the copies at each level, the quads
/// submitted, the packed bytes, the copies demoted, and the core's own record of the vine cells
/// it submitted at each level.
fn accounting(d: &Driver) -> ([u32; 4], u64, u64, u32, [[u64; 16]; 3]) {
    with_state(d, |st| {
        let (_, c, _) = st.sink.vine_state();
        let cells = st.sink.core.as_ref().expect("a core").0.submitted_vine_cells();
        (c.copies_by_level, c.submitted_quads, c.resident_bytes, c.demoted, cells)
    })
}

fn gpu(d: &Driver) -> Arc<cubarium_gpu::Gpu> {
    d.host.shared.sink.lock().unwrap().as_ref().unwrap().sink.gpu.clone()
}

/// Present until a call submits a picture (at most a few); what the vines show after it.
fn next_picture(d: &Driver, what: &str) -> (Seen, Duration) {
    for _ in 0..8 {
        let (drew, _, took) = pass(d);
        if drew {
            return (seen(d), took);
        }
    }
    panic!("{what}: no picture submitted in eight presenter calls");
}

/// **Requirement 1: at rest the lister's pick draws what the picture thread's pick draws.**
/// The wall settled with the vines chosen on the lister, then the same world and still camera
/// settled with them chosen on the picture thread: the same picture byte for byte, the same
/// copies at the same levels (counts and the core's submitted cells), the same quads and bytes.
/// Rejects a guard left on a still camera (more copies or other sides), a pick of another
/// size or level look, and an aside path that never applied a pick (the switch checked, a pick
/// applied, the fine vine drawn).
#[test]
fn at_rest_the_lister_draws_what_the_picture_thread_draws() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = wall();
    let _ = first(&mut d, &live, camera());
    let (aside_picture, _) = settle(&d, "the lister's wall");
    let aside_picture = aside_picture.expect("a picture of the lister's wall");
    let aside = seen(&d);
    assert!(aside.aside, "fixture: the vines are chosen on the lister");
    assert!(aside.frames > 0 && aside.faults == 0, "fixture: the lister's picks were applied, no fault: {aside:?}");
    let aside_counts = accounting(&d);
    assert!(aside_counts.1 > 0, "fixture: the lister's wall shows fine vine quads: {aside_counts:?}");

    d.host.free_set_vine_lists(false);
    force_picture(&d);
    let (sync_picture, pictures) = settle(&d, "the picture thread's wall");
    assert!(pictures > 0, "a picture was drawn after the switch");
    assert!(!seen(&d).aside, "fixture: the vines are chosen on the picture thread now");
    let sync_counts = accounting(&d);
    assert_eq!(aside_counts, sync_counts, "(copies by level, quads, bytes, demoted, submitted cells): lister against picture thread");
    same(&aside_picture, &sync_picture.expect("a picture"), "the lister's wall against the picture thread's");
    assert!(gpu(&d).take_errors().is_empty());
}

/// **Requirement 2: a cut, a load of another world and a resize each make that very picture
/// draw a pick made for it.** The wall settled (its copies counted), then a cut to a tight view
/// of the wall's far end (fewer copies), settled; cut back to the wall: the first picture
/// waited, and the pick drawn holds at least the wall's copies (a pick made for the wall's
/// camera, perhaps with a guard; the earlier pick has fewer). The world loaded again with a
/// second vine in view: the first picture of it waited and draws the new world's copies. A
/// resize: the first picture of the new size waited and drew a pick that tested every brick
/// again (a pick of the new size; at rest before it nothing was tested). Rejects drawing the
/// earlier pick in that picture (its copies, or no pick applied at all) and asking for the new
/// pick only after the picture.
#[test]
fn a_cut_a_load_and_a_resize_each_draw_their_own_pick_at_once() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = wall();
    let _ = first(&mut d, &live, camera());
    let _ = settle(&d, "at the wall");
    let wall_active = seen(&d).counts.active;
    assert!(wall_active > 0, "fixture: the wall's copies in view");
    d.host.free_place(tight());
    let _ = settle(&d, "the wall's far end");
    let rest = seen(&d);
    assert!(rest.aside && !rest.in_flight, "fixture: the lister's path at rest: {rest:?}");
    assert!(rest.counts.active < wall_active, "fixture: fewer copies in the tight view ({} against {wall_active})", rest.counts.active);

    // The cut back to the wall.
    d.host.free_place(camera());
    let (cut, took) = next_picture(&d, "the cut");
    let guard = with_state(&d, |st| st.sink.vine_aside_meter().map(|m| m.1));
    eprintln!("the cut's picture: {took:?}, guard {guard:?}, {cut:?}");
    assert!(cut.waited, "the cut's picture waited for a pick of its own camera: {cut:?}");
    assert!(cut.counts.active >= wall_active,
        "the cut's picture drew a pick of its own camera ({wall_active} copies at least; the earlier pick had {}): {cut:?}",
        rest.counts.active);
    let _ = settle(&d, "at the wall again");

    // Another world: the wall with a second vine.
    let other = two_vines();
    let _ = d.host.take_frame();
    d.install(&other);
    d.host.shared.pose_worker.lock().unwrap().take();
    d.at(seconds(&other));
    d.host.shared.present(false).unwrap();
    if let Some((gpu, layout, params)) = d.host.shared.core_job.lock().unwrap().take() {
        warm::build_core(&gpu, &layout, &params);
    }
    d.host.with_free(|f| {
        f.rig = Some(FreeRig::new(camera()));
        f.locked = false;
        f.perspective = false;
        f.collide = Collide::Off;
    });
    let generation = d.hook.generation;
    let mut loaded = None;
    for _ in 0..12 {
        let (drew, _, took) = pass(&d);
        if drew && with_state(&d, |st| st.generation == generation) {
            loaded = Some((seen(&d), took));
            break;
        }
    }
    let (load, took) = loaded.expect("a picture of the loaded world in twelve presenter calls");
    eprintln!("the load's picture: {took:?}, {load:?}");
    let _ = settle(&d, "the loaded world");
    let loaded_active = seen(&d).counts.active;
    assert!(loaded_active > wall_active, "fixture: the loaded world shows more copies ({loaded_active} against {wall_active})");
    assert!(load.waited, "the loaded world's first picture waited for a pick of its own: {load:?}");
    assert_eq!(load.counts.active, loaded_active,
        "the loaded world's first picture drew a pick of that world (the earlier one had {wall_active} copies): {load:?}");

    // A resize, at rest: before it the picks are kept (nothing tested).
    let rest = seen(&d);
    assert_eq!((rest.counts.full, rest.in_flight), (0, false), "fixture: at rest nothing is tested or out: {rest:?}");
    d.host.free_set_size((2 * SIZE.0, 2 * SIZE.1));
    let (resized, took) = next_picture(&d, "the resize");
    eprintln!("the resize's picture: {took:?}, {resized:?}");
    assert!(resized.waited, "the resized picture waited for a pick of its own size: {resized:?}");
    assert!(resized.counts.full != 0,
        "the resized picture drew a pick that tested everything again (another size): {resized:?}");
    assert!(gpu(&d).take_errors().is_empty());
}

/// **Requirement 5: at rest the lister is asked nothing.** The wall settled on the lister's
/// path (the presenter stops drawing by itself); then thirty pictures asked of a still camera
/// over an unchanged world: after each, no job is out and no pick was applied (the presenter's
/// frame count as of the last pick applied stands), and the picture did not wait. Rejects a
/// pick asked every picture (a settled pick not recognised as the same: a clock, a guard or a
/// time stamp in the comparison).
#[test]
fn at_rest_no_job_is_sent_however_many_pictures_are_drawn() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = wall();
    let _ = first(&mut d, &live, camera());
    let _ = settle(&d, "the lister's wall");
    let rest = seen(&d);
    assert!(rest.aside && rest.counts.active > 0, "fixture: the lister's wall in view: {rest:?}");
    for i in 0..30 {
        force_picture(&d);
        let (drew, _, _) = pass(&d);
        assert!(drew, "fixture: picture {i} was drawn");
        let now = seen(&d);
        assert!(!now.in_flight, "picture {i} at rest sent a job: {now:?}");
        assert_eq!(now.frames, rest.frames, "picture {i} at rest applied a pick: {now:?}");
        assert!(!now.waited, "picture {i} at rest waited: {now:?}");
    }
    // And nothing more is drawn unasked.
    let (_, pictures) = settle(&d, "at rest again");
    assert!(pictures <= 1, "{pictures} pictures drawn unasked at rest");
}

/// **Requirement 3: a job out when the render core is dropped comes back void.** The wall
/// settled; a small move, and pictures until one leaves a job out (its plan not yet taken); the
/// core dropped as every core guard drops it. When the core is made
/// again, the plan that job returns is dropped unapplied (counted), and the wall settles to the
/// picture, accounting and device memory of before (nothing of the dropped core's records
/// written into the new one). Rejects an epoch not moved by the core's drop.
#[test]
fn a_job_out_when_the_core_is_dropped_is_never_applied() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = wall();
    let _ = first(&mut d, &live, camera());
    let (fine, _) = settle(&d, "the lister's wall");
    let fine = fine.expect("a picture");
    let fresh = accounting(&d);
    let packed = |d: &Driver| gpu(d).memory_report().map(|r| (r.bytes_of("vine packed quads"), r.count_of("vine packed quads")));
    let fresh_packed = packed(&d);
    let moved = CoreCamera::orthographic([13.0, 4.5, 5.5], 0.0, 0.0, 14.0);
    d.host.free_place(moved);
    // A camera that has just stopped is drawn with a guard until it has been still a while,
    // then asks for its exact pick: present until a picture leaves a job out.
    let mut out = None;
    for _ in 0..PASSES {
        let (drew, _, _) = pass(&d);
        let s = seen(&d);
        if drew && s.in_flight {
            out = Some(s);
            break;
        }
    }
    assert!(out.is_some(), "fixture: no picture after the move left a job out in {PASSES} presenter calls: {:?}", seen(&d));
    with_state(&d, |st| {
        let fault = cubarium_gpu::wgpu_backend::memory::GpuFault::OutOfMemory("Out of Memory: a core allocation refused (label = 'core test')".into());
        let sub = st.sink.free_core_fault(&mut st.free_flight, SIZE, fault, Instant::now());
        assert!(sub.faulted && st.sink.core.is_none(), "fixture: the core was dropped");
    });
    d.host.free_place(camera());
    let mut dropped = 0;
    let mut remade = false;
    for _ in 0..PASSES {
        let (drew, _, _) = pass(&d);
        if drew {
            let s = seen(&d);
            dropped += s.dropped;
            if with_state(&d, |st| st.sink.core.is_some()) && !s.in_flight {
                remade = true;
                break;
            }
        }
    }
    assert!(remade, "the core was never made again with no job out");
    assert!(dropped >= 1, "the plan of the job out at the core's drop was not dropped as void ({dropped})");
    let (back, _) = settle(&d, "the wall after the core's drop");
    if let Some(back) = back {
        same(&back, &fine, "the wall after the core's drop");
    }
    assert_eq!(accounting(&d), fresh, "the vines' accounting after the core's drop");
    assert_eq!(packed(&d), fresh_packed, "the device's packed vine meshes after the core's drop (bytes, buffers)");
    assert!(gpu(&d).take_errors().is_empty());
}

/// A plan for `job` that sets nothing, with its lent records handed back.
fn empty_plan(job: VineJob) -> VinePlan {
    VinePlan { made_at: job.made_at, picked: Some(Picked::default()), uploads: job.uploads, counts: Counts::default(),
        frames: 1, pending: false, settled: true, elapsed: Duration::ZERO }
}

/// **Requirement 6: a stalled lister never hangs a picture.** The wall settled; the sink's
/// lister replaced by one whose pick never answers (blocked until the test lets it go). Every
/// picture returns within twice [`WAIT`] and a frame's allowance; within [`STALL`] and a margin
/// the lister is given up (the vines chosen on the picture thread from then on), and the wall
/// settles to its picture of before. The blocked thread is let go at the end.
#[test]
fn a_stalled_lister_is_given_up_and_never_hangs_a_picture() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = wall();
    let _ = first(&mut d, &live, camera());
    let (fine, _) = settle(&d, "the lister's wall");
    let fine = fine.expect("a picture");
    let (release, held) = mpsc::channel::<()>();
    let held = Arc::new(Mutex::new(held));
    let lister = Lister::spawn_with(move || -> VineRun {
        let held = held.clone();
        Box::new(move |job| {
            let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(30));
            empty_plan(job)
        })
    }).unwrap();
    with_state(&d, |st| st.sink.vine_aside = Some(VineAside::with_lister(lister)));
    let start = Instant::now();
    let bound = 2 * WAIT + Duration::from_secs(2);
    let mut given_up = false;
    for i in 0..PASSES {
        force_picture(&d);
        let (_, _, took) = pass(&d);
        assert!(took < bound, "picture {i} took {took:?} with a stalled lister (bound {bound:?})");
        if !seen(&d).aside {
            given_up = true;
            break;
        }
        assert!(start.elapsed() < STALL + Duration::from_secs(5), "the stalled lister was not given up in {:?}", start.elapsed());
    }
    assert!(given_up, "the stalled lister was never given up");
    eprintln!("given up after {:?}", start.elapsed());
    let (back, _) = settle(&d, "the wall chosen on the picture thread");
    same(&back.expect("a picture"), &fine, "the wall after the lister was given up");
    assert!(gpu(&d).take_errors().is_empty());
    drop(release);
}

/// **Requirement 6: a lister whose pick panics never hangs a picture.** The sink's lister
/// replaced by one whose every pick panics: each picture returns within the bound, the vines
/// are reported as faulted (the sink's fault count rises), and no device error follows.
#[test]
fn a_panicking_pick_is_a_vine_fault_and_never_hangs_a_picture() {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let mut d = driver(true);
    let live = wall();
    let _ = first(&mut d, &live, camera());
    let _ = settle(&d, "the lister's wall");
    let lister = Lister::spawn_with(|| -> VineRun { Box::new(|_| panic!("VINE-ASIDE independent test: a pick fails")) }).unwrap();
    with_state(&d, |st| st.sink.vine_aside = Some(VineAside::with_lister(lister)));
    let bound = 2 * WAIT + Duration::from_secs(2);
    let mut faults = 0;
    for i in 0..6 {
        force_picture(&d);
        let (_, _, took) = pass(&d);
        assert!(took < bound, "picture {i} took {took:?} with a panicking lister (bound {bound:?})");
        let s = seen(&d);
        faults = faults.max(s.faults);
    }
    assert!(faults >= 1, "a panicking pick was never reported as a vine fault");
    assert!(gpu(&d).take_errors().is_empty());
}

/// **Requirement 6: dropping the sink ends the lister's thread within its bound**: idle (the
/// thread ends, its books dropped, within [`JOIN`] and a margin), or busy in a pick (the drop
/// still returns within that bound, and the thread ends once its pick returns).
fn dropping_the_sink_lets_the_lister_go(busy: bool) {
    let _queues = crate::sink::gpu::light::preview_queues();
    let _device = crate::sink::gpu::GpuShutdownGuard;
    struct Ended(mpsc::Sender<()>);
    impl Drop for Ended {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let mut d = driver(true);
    let live = wall();
    let _ = first(&mut d, &live, camera());
    let _ = settle(&d, "the lister's wall");
    let (ended, wait_end) = mpsc::channel::<()>();
    let (started, wait_start) = mpsc::channel::<()>();
    let (release, held) = mpsc::channel::<()>();
    let held = Arc::new(Mutex::new(held));
    let lister = Lister::spawn_with(move || -> VineRun {
        let (mark, started, held) = (Ended(ended.clone()), started.clone(), held.clone());
        Box::new(move |job| {
            let _ = &mark;
            let _ = started.send(());
            if busy {
                let _ = held.lock().unwrap().recv_timeout(Duration::from_secs(30));
            }
            empty_plan(job)
        })
    }).unwrap();
    with_state(&d, |st| st.sink.vine_aside = Some(VineAside::with_lister(lister)));
    force_picture(&d);
    let _ = pass(&d);
    wait_start.recv_timeout(Duration::from_secs(5)).expect("fixture: the lister started a pick");
    let state = d.host.shared.sink.lock().unwrap().take();
    let at = Instant::now();
    drop(state);
    let took = at.elapsed();
    // A join that waited for the busy pick would take its 30 s.
    let bound = JOIN + Duration::from_secs(2);
    assert!(took < bound, "busy {busy}: dropping the sink took {took:?} (bound {bound:?})");
    if !busy {
        assert!(wait_end.recv_timeout(Duration::from_millis(100)).is_ok(), "the idle lister's thread had not ended when the sink's drop returned");
    }
    drop(release);
    assert!(wait_end.recv_timeout(Duration::from_secs(5)).is_ok() || !busy, "the busy lister's thread never ended once its pick returned");
}

#[test]
fn dropping_the_sink_lets_an_idle_lister_go() {
    dropping_the_sink_lets_the_lister_go(false);
}

#[test]
fn dropping_the_sink_lets_a_busy_lister_go() {
    dropping_the_sink_lets_the_lister_go(true);
}
