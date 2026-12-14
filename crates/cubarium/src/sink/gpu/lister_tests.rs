//! VINE-ASIDE: the lister's thread, its epochs and its bounds, with stand-in picks (no device).
use super::*;
use cubarium_gpu::wgpu_backend::render_core::CoreCamera;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

const SIZE: (u32, u32) = (64, 48);

fn view(yaw: f32) -> CoreView {
    CoreCamera::perspective([20., 0., 24.], yaw, 45., 45., 40.).view(SIZE)
}

fn ask(at: Instant) -> Ask {
    Ask { source: None, view: view(0.), size: SIZE, lod: LodLook::default(), limits: None, now: 0., guard: Guard::default(), at }
}

fn job(epoch: u64) -> VineJob {
    VineJob { epoch, made_at: Instant::now(), source: None, view: view(0.), size: SIZE, lod: LodLook::default(), now: 0.,
        limits: None, guard: Guard::default(), uploads: None }
}

fn plan(job: &VineJob) -> VinePlan {
    VinePlan { made_at: job.made_at, picked: Some(Picked::default()), uploads: None, counts: Counts::default(), frames: 1,
        pending: false, settled: false, elapsed: Duration::ZERO }
}

/// A stand-in pick: answers at once, counting the jobs it ran.
fn answering(ran: Arc<AtomicU32>) -> impl Fn() -> VineRun + Send + 'static {
    move || -> VineRun {
        let ran = ran.clone();
        Box::new(move |job| {
            ran.fetch_add(1, Ordering::SeqCst);
            plan(&job)
        })
    }
}

/// A plan asked before the epoch moved (the core's vines forgotten) is dropped unapplied; one
/// asked after is handed over.
#[test]
fn an_old_epoch_plan_is_never_applied() {
    let ran = Arc::new(AtomicU32::new(0));
    let mut aside = VineAside::with_lister(Lister::spawn_with(answering(ran.clone())).unwrap());
    let stale = job(aside.epoch());
    assert!(aside.send(stale, ask(Instant::now())).unwrap().is_none());
    aside.bump();
    // Waiting the full bound: the stale answer arrives and is dropped, nothing is handed over.
    let got = aside.receive(Duration::from_millis(300));
    assert!(matches!(got, Ok(None)), "a plan of the old epoch handed over");
    assert_eq!(aside.meter.dropped, 1);
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert!(!aside.in_flight(), "the old job's answer ends its flight");
    let fresh = job(aside.epoch());
    aside.send(fresh, ask(Instant::now())).unwrap();
    let got = aside.receive(WAIT);
    assert!(matches!(got, Ok(Some(Ok(_)))), "a plan of the current epoch is handed over");
}

/// VINE-GUARD: once an old epoch's answer is dropped no job is out, so the wait ends then and
/// not at its bound (5 s here; the stand-in answers at once, so 1 s is a generous margin).
#[test]
fn no_wait_once_the_only_job_out_answers_for_an_old_epoch() {
    let ran = Arc::new(AtomicU32::new(0));
    let mut aside = VineAside::with_lister(Lister::spawn_with(answering(ran.clone())).unwrap());
    assert!(aside.send(job(aside.epoch()), ask(Instant::now())).unwrap().is_none());
    aside.bump();
    let t = Instant::now();
    let got = aside.receive(Duration::from_secs(5));
    let took = t.elapsed();
    assert!(matches!(got, Ok(None)), "a plan of the old epoch handed over");
    assert_eq!(aside.meter.dropped, 1, "the old answer was not the one received");
    assert!(!aside.in_flight());
    assert!(took < Duration::from_secs(1), "waited {took:?} with no job out");
    // And with no job out at all, nothing is waited for.
    let t = Instant::now();
    assert!(matches!(aside.receive(Duration::from_secs(5)), Ok(None)));
    assert!(t.elapsed() < Duration::from_secs(1), "waited {:?} with no job ever out", t.elapsed());
}

/// Dropping the lister ends its thread within the bound, idle or in the middle of a long pick
/// (then it is left to end on its own, and the drop still returns within the bound).
#[test]
fn dropping_the_lister_ends_its_thread_within_a_bound() {
    struct Ended(Arc<AtomicBool>);
    impl Drop for Ended {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }
    let ended = Arc::new(AtomicBool::new(false));
    let lister = Lister::spawn_with({
        let ended = ended.clone();
        move || -> VineRun {
            let mark = Ended(ended.clone());
            Box::new(move |job| {
                let _ = &mark;
                plan(&job)
            })
        }
    }).unwrap();
    assert!(lister.put_vines(job(0)).is_none());
    let at = Instant::now();
    drop(lister);
    assert!(at.elapsed() < JOIN, "an idle lister ended in {:?}", at.elapsed());
    assert!(ended.load(Ordering::SeqCst), "the thread ended (its books dropped)");

    // Busy with a pick far longer than the bound.
    let (started, wait_start) = mpsc::channel();
    let mut lister = Lister::spawn_with(move || -> VineRun {
        let started = started.clone();
        Box::new(move |job| {
            let _ = started.send(());
            std::thread::sleep(Duration::from_secs(4));
            plan(&job)
        })
    }).unwrap();
    lister.put_vines(job(0));
    wait_start.recv_timeout(Duration::from_secs(2)).expect("the pick started");
    let at = Instant::now();
    assert!(!lister.stop(Duration::from_millis(200)), "a busy lister is left, not waited for");
    assert!(at.elapsed() < Duration::from_millis(800), "stop returned in {:?}", at.elapsed());
}

/// A newer job takes the place of one the lister has not started; one started is not taken back.
#[test]
fn the_newest_job_takes_the_place_of_one_not_started() {
    let (started, wait_start) = mpsc::channel();
    let (release, wait_release) = mpsc::channel::<()>();
    let wait_release = Arc::new(Mutex::new(wait_release));
    let lister = Lister::spawn_with(move || -> VineRun {
        let (started, wait_release) = (started.clone(), wait_release.clone());
        Box::new(move |job| {
            let _ = started.send(job.epoch);
            let _ = wait_release.lock().unwrap().recv_timeout(Duration::from_secs(5));
            plan(&job)
        })
    }).unwrap();
    assert!(lister.put_vines(job(1)).is_none());
    assert_eq!(wait_start.recv_timeout(Duration::from_secs(2)), Ok(1));
    assert!(lister.put_vines(job(2)).is_none(), "the started job is the lister's");
    let back = lister.put_vines(job(3)).expect("the job not started is handed back");
    assert_eq!(back.epoch, 2);
    assert_eq!(lister.take_vines().map(|j| j.epoch), Some(3));
    release.send(()).unwrap();
    let Ok(Some(Done::Vines { epoch, plan })) = lister.wait_done(Duration::from_secs(2)) else { panic!("no answer") };
    assert_eq!(epoch, 1);
    assert!(plan.is_ok());
}

/// A pick that panics answers with a fault (a vine fault for the picture, never a hang), and
/// the lister goes on with a presenter made afresh.
#[test]
fn a_panicking_pick_answers_with_a_fault_and_the_lister_goes_on() {
    let made = Arc::new(AtomicU32::new(0));
    let lister = Lister::spawn_with({
        let made = made.clone();
        move || -> VineRun {
            let first = made.fetch_add(1, Ordering::SeqCst) == 0;
            Box::new(move |job| {
                if first {
                    panic!("a test's pick fails");
                }
                plan(&job)
            })
        }
    }).unwrap();
    let mut aside = VineAside::with_lister(lister);
    aside.send(job(0), ask(Instant::now())).unwrap();
    match aside.receive(WAIT) {
        Ok(Some(Err(why))) => assert!(why.contains("a test's pick fails"), "{why}"),
        _ => panic!("the panic was not answered as a fault"),
    }
    aside.send(job(0), ask(Instant::now())).unwrap();
    assert!(matches!(aside.receive(WAIT), Ok(Some(Ok(_)))), "the lister goes on");
    assert_eq!(made.load(Ordering::SeqCst), 2, "its books made afresh");
}

/// A lister whose thread ended is gone, and one that answers no job for [`STALL`] is stalled:
/// both are told at once, never waited on.
#[test]
fn a_dead_or_stalled_lister_is_told_not_waited_for() {
    // Its books cannot be made again after a panic: the thread ends.
    let made = Arc::new(AtomicU32::new(0));
    let lister = Lister::spawn_with({
        let made = made.clone();
        move || -> VineRun {
            assert!(made.fetch_add(1, Ordering::SeqCst) == 0, "a test's books fail");
            Box::new(|_| panic!("a test's pick fails"))
        }
    }).unwrap();
    let mut aside = VineAside::with_lister(lister);
    aside.send(job(0), ask(Instant::now())).unwrap();
    let at = Instant::now();
    let mut gone = false;
    while at.elapsed() < Duration::from_secs(2) {
        match aside.receive(Duration::from_millis(50)) {
            Err(Failed::Gone) => {
                gone = true;
                break;
            }
            Err(Failed::Stalled) => panic!("a dead lister told as stalled"),
            Ok(_) => {}
        }
    }
    assert!(gone, "the dead lister is told");

    let lister = Lister::spawn_with(|| -> VineRun {
        Box::new(|job| {
            std::thread::sleep(Duration::from_secs(4));
            plan(&job)
        })
    }).unwrap();
    let mut aside = VineAside::with_lister(lister);
    let long_ago = Instant::now().checked_sub(STALL).expect("a clock past the stall bound");
    aside.send(job(0), ask(long_ago)).unwrap();
    let at = Instant::now();
    assert!(matches!(aside.receive(Duration::from_millis(20)), Err(Failed::Stalled)));
    assert!(at.elapsed() < Duration::from_millis(500));
    aside.give_up();
}

/// The guard: none for a still camera (the exact pick), at least the floors while it moves,
/// a floor times a power of two, up at once and down only after [`LOWER`], and none again once
/// the camera has been still for [`STILL`].
#[test]
fn the_guard_follows_the_cameras_speed_and_is_none_at_rest() {
    let mut g = GuardTrack::default();
    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);
    assert!(g.observe(&view(0.), SIZE, ms(0)).is_zero(), "a first picture");
    assert!(g.observe(&view(0.), SIZE, ms(16)).is_zero(), "a still camera");
    let moving = g.observe(&view(0.5), SIZE, ms(33));
    assert!(moving.travel >= FLOOR.0 as f32 && moving.turn >= FLOOR.1 as f32, "{moving:?}");
    let steps = |v: f32, floor: f64| (f64::from(v) / floor).log2();
    let n = steps(moving.turn, FLOOR.1);
    assert!((n - n.round()).abs() < 1e-4, "{moving:?} is a floor times a power of two");
    // Faster: up at once.
    let fast = g.observe(&view(4.5), SIZE, ms(50));
    assert!(fast.turn > moving.turn, "{fast:?} after {moving:?}");
    // Slower again: held for a while.
    let mut t = 50;
    let mut yaw = 4.5;
    for _ in 0..10 {
        t += 16;
        yaw += 0.05;
        assert_eq!(g.observe(&view(yaw), SIZE, ms(t)), fast, "held at {t} ms");
    }
    for _ in 0..60 {
        t += 16;
        yaw += 0.05;
        g.observe(&view(yaw), SIZE, ms(t));
    }
    let slow = g.current();
    assert!(slow.turn < fast.turn && !slow.is_zero(), "lowered to {slow:?} after a second of a slow turn");
    // Still: none once it has been still for long enough.
    t += 16;
    assert!(!g.observe(&view(yaw), SIZE, ms(t)).is_zero(), "just stopped");
    t += STILL.as_millis() as u64 + 16;
    assert!(g.observe(&view(yaw), SIZE, ms(t)).is_zero(), "still for {STILL:?}");
}

/// CORE-DROP: after a restart (the core made again) the camera's travel across the gap is no
/// motion: a camera moved while nothing was drawn and still since asks the exact pick from
/// its first picture on, not after [`STILL`]; one that moves again is guarded at once. Without
/// the restart the same pictures are guarded (the case it rejects).
#[test]
fn after_a_restart_a_still_camera_is_exact_at_once() {
    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);
    let moved = |g: &mut GuardTrack| {
        g.observe(&view(0.), SIZE, ms(0));
        let moving = g.observe(&view(1.), SIZE, ms(16));
        assert!(!moving.is_zero(), "fixture: a turning camera is guarded: {moving:?}");
    };
    // Without a restart: the jump back across a 50 ms gap is a motion.
    let mut kept = GuardTrack::default();
    moved(&mut kept);
    assert!(!kept.observe(&view(0.), SIZE, ms(66)).is_zero(), "fixture: a jump is a motion without a restart");
    assert!(!kept.observe(&view(0.), SIZE, ms(82)).is_zero(), "fixture: and stays guarded until still for {STILL:?}");
    let mut g = GuardTrack::default();
    moved(&mut g);
    g.restart();
    assert!(g.current().is_zero(), "a restart starts at none");
    assert!(g.observe(&view(0.), SIZE, ms(66)).is_zero(), "the first picture after a restart");
    assert!(g.observe(&view(0.), SIZE, ms(82)).is_zero(), "a still camera after a restart");
    assert!(!g.observe(&view(0.5), SIZE, ms(98)).is_zero(), "a camera moving after a restart is guarded at once");
}

/// A drawn pick fits a picture whose camera is within its guard and of the same size, look,
/// caps and world; a zero guard fits only its own camera.
#[test]
fn a_pick_fits_the_cameras_within_its_guard_only() {
    let at = Instant::now();
    let guarded = Ask { guard: Guard { travel: 4.0, turn: 3f32.to_radians() }, ..ask(at) };
    let near = Ask { view: view(2.), ..ask(at) };
    let far = Ask { view: view(6.), ..ask(at) };
    assert!(guarded.fits(&ask(at)));
    assert!(guarded.fits(&near), "2 degrees round a 40 voxel orbit is within 4 voxels and 3 degrees");
    assert!(!guarded.fits(&far));
    assert!(!guarded.fits(&Ask { size: (SIZE.0 * 2, SIZE.1 * 2), view: CoreCamera::perspective([20., 0., 24.], 0., 45., 45., 40.).view((SIZE.0 * 2, SIZE.1 * 2)), ..ask(at) }));
    assert!(!guarded.fits(&Ask { limits: Some((1, 1)), ..ask(at) }));
    let exact = ask(at);
    assert!(exact.fits(&ask(at)));
    assert!(!exact.fits(&near));
}
