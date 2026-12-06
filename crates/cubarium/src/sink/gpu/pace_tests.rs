//! PRESENT-PACE: the pacing law against a fake presenter: a virtual clock, a GPU that runs
//! frames in order (each `gpu` long), a ring of two frames in flight, a submit holding the
//! presenter `cpu`, and a handoff whose slots come free at given rings. The loop below makes
//! the calls `presenter_main` makes, in its order.
use super::*;
use std::collections::VecDeque;

const MS: Duration = Duration::from_millis(1);

fn ms(x: f64) -> Duration {
    Duration::from_secs_f64(x / 1e3)
}

#[derive(Clone)]
struct Sim {
    gpu: Duration,
    cpu: Duration,
    ring: usize,
    /// No handoff slot before this time; the bell rings at it.
    slot_at: Option<Duration>,
    /// A finished frame is handed back only this long after the GPU finished it.
    lag: Duration,
    /// Nothing to draw: every due pass is idle.
    idle: bool,
}

impl Sim {
    fn new(gpu: f64, cpu: f64) -> Sim {
        Sim { gpu: ms(gpu), cpu: ms(cpu), ring: 2, slot_at: None, lag: Duration::ZERO, idle: false }
    }
}

#[derive(Default, Debug)]
struct Out {
    starts: Vec<Duration>,
    finishes: Vec<Duration>,
    passes: usize,
    /// Each wait: when the pass ended, and the wait's deadline.
    waits: Vec<(Duration, Duration)>,
    /// Passes that began at the same instant as the one before.
    repeats: usize,
}

fn run(sim: &Sim, horizon: Duration) -> Out {
    let base = Instant::now();
    let mut pace = Pace::of_fps(60.0);
    let mut out = Out::default();
    let mut t = Duration::ZERO;
    let mut flight: VecDeque<(u64, Duration)> = VecDeque::new();
    let (mut tag, mut gpu_free) = (0u64, Duration::ZERO);
    let mut rung = false;
    let mut last_pass = None;
    while t < horizon {
        out.passes += 1;
        if last_pass == Some(t) {
            out.repeats += 1;
        }
        last_pass = Some(t);
        let at = t;
        // Frames finished (and handed back) by now, oldest first.
        while flight.front().is_some_and(|f| f.1 + sim.lag <= t) {
            flight.pop_front();
        }
        let due = pace.due(base + at);
        let room = flight.len() < sim.ring && sim.slot_at.is_none_or(|s| t >= s);
        let tried = due.then(|| match () {
            _ if sim.idle => Try::Idle,
            _ if flight.len() >= sim.ring => Try::FlightFull,
            _ if !room => Try::Refused,
            _ => {
                out.starts.push(at);
                t += sim.cpu;
                let fin = t.max(gpu_free) + sim.gpu;
                gpu_free = fin;
                out.finishes.push(fin);
                flight.push_back((tag, fin));
                tag += 1;
                Try::Began
            }
        });
        if let Some(x) = tried {
            pace.tried(base + at, x);
        }
        let w = pace.wait(base + t, tried, flight.front().map(|f| f.0));
        let until = w.until() - base;
        out.waits.push((t, until));
        match w {
            Wait::Frame { tag, until } => {
                let fin = flight.iter().find(|f| f.0 == tag).expect("the oldest in flight").1;
                if base + fin <= until {
                    t = t.max(fin);
                    pace.finished(tag);
                } else {
                    t = until - base;
                }
            }
            Wait::Bell { until } => {
                let until = until - base;
                t = match sim.slot_at {
                    // The ring is counted from before the pass: one during it wakes at once.
                    Some(s) if !rung && s <= until => {
                        rung = true;
                        t.max(s)
                    }
                    _ => until,
                };
            }
        }
    }
    out
}

fn gaps(starts: &[Duration]) -> Vec<Duration> {
    starts.windows(2).map(|w| w[1] - w[0]).collect()
}

fn period() -> Duration {
    Duration::from_secs_f64(1.0 / 60.0)
}

#[test]
fn frames_the_gpu_finishes_within_a_period_start_one_period_apart() {
    let out = run(&Sim::new(10.0, 3.0), 2000 * MS);
    let g = gaps(&out.starts);
    assert!(g.len() >= 110, "{} starts in 2 s", out.starts.len());
    for (i, gap) in g.iter().enumerate() {
        assert!(*gap >= period() && *gap <= period() + Duration::from_micros(1), "gap {i}: {gap:?}");
    }
}

#[test]
fn frames_slower_than_a_period_start_as_the_oldest_finishes_never_a_period_late() {
    let sim = Sim::new(18.0, 4.0);
    let out = run(&sim, 2000 * MS);
    let g = gaps(&out.starts);
    // GPU-bound: one picture every 18 ms, not 2 periods (33.3 ms) after a refusal.
    let rate = out.starts.len() as f64 / 2.0;
    assert!(rate > 54.0 && rate <= 60.0, "{rate} pictures a second");
    for (i, gap) in g.iter().enumerate() {
        assert!(*gap < 2 * period(), "gap {i}: {gap:?}");
        assert!(*gap >= period(), "gap {i}: {gap:?}");
    }
    // Past the first two, every start comes at a frame's finish (the ring's room) or a
    // period after the last start, whichever was later: no time lost between.
    for (k, s) in out.starts.iter().enumerate().skip(2) {
        let room = out.finishes[k - 2];
        let cap = out.starts[k - 1] + period();
        assert_eq!(*s, room.max(cap), "start {k}");
    }
}

#[test]
fn the_cap_is_never_beaten() {
    for gpu in [0.0, 1.0, 5.0, 16.0, 16.7, 17.0, 30.0] {
        for cpu in [0.0, 2.0, 16.0, 20.0] {
            let out = run(&Sim::new(gpu, cpu), 1000 * MS);
            for (i, gap) in gaps(&out.starts).iter().enumerate() {
                assert!(*gap >= period(), "gpu {gpu} cpu {cpu}: gap {i} {gap:?}");
            }
            assert!(!out.starts.is_empty());
        }
    }
}

#[test]
fn nothing_spins_and_every_wait_ends_within_a_period() {
    let lagging = Sim { lag: ms(200.0), ..Sim::new(18.0, 4.0) };
    let idle = Sim { idle: true, ..Sim::new(10.0, 3.0) };
    for sim in [Sim::new(10.0, 3.0), Sim::new(18.0, 4.0), Sim::new(1.0, 0.0), lagging, idle] {
        let out = run(&sim, 1000 * MS);
        // A wake a period (deadlines), plus one a frame finished, plus one a picture begun.
        let bound = 60 + 2 * out.starts.len() + 2;
        assert!(out.passes <= bound, "{} passes a second (bound {bound}): {:?}", out.passes, sim.gpu);
        assert!(out.repeats <= out.starts.len() + 1, "{} passes at an instant already passed", out.repeats);
        for (end, until) in &out.waits {
            assert!(until.saturating_sub(*end) <= period(), "a wait from {end:?} to {until:?}");
        }
    }
}

#[test]
fn a_frame_finished_but_not_handed_back_is_not_waited_on_again() {
    // The GPU says the frame is done; it is handed back 200 ms later. The presenter must not
    // wait on that frame over and over (each such wait returns at once).
    let out = run(&Sim { lag: ms(200.0), ..Sim::new(18.0, 4.0) }, 1000 * MS);
    let instant_waits = out.waits.windows(2).filter(|w| w[1].0 == w[0].0).count();
    assert!(instant_waits <= out.starts.len() + 1, "{instant_waits} waits ended where they began");
    assert!(out.passes <= 60 + 2 * out.starts.len() + 2, "{} passes", out.passes);
}

#[test]
fn a_picture_refused_for_a_handoff_slot_begins_when_the_slot_comes_free() {
    let sim = Sim { slot_at: Some(ms(40.0)), ..Sim::new(10.0, 3.0) };
    let out = run(&sim, 200 * MS);
    assert_eq!(out.starts.first(), Some(&ms(40.0)), "the first start, at the ring");
    // Then one a period, as the cap allows.
    for gap in gaps(&out.starts) {
        assert!(gap >= period() && gap <= period() + Duration::from_micros(1), "{gap:?}");
    }
}

#[test]
fn an_idle_presenter_looks_again_within_a_period_and_begins_at_once_when_due() {
    // Nothing to draw: one pass a period, never more.
    let out = run(&Sim { idle: true, ..Sim::new(10.0, 3.0) }, 1000 * MS);
    assert!(out.starts.is_empty());
    assert!(out.passes >= 59 && out.passes <= 61, "{} passes", out.passes);
    // A picture refused and then idle keeps no stale start: the law starts from the last
    // picture begun.
    let mut pace = Pace::of_fps(60.0);
    let t0 = Instant::now();
    pace.tried(t0, Try::Began);
    assert!(!pace.due(t0 + 16 * MS));
    assert!(pace.due(t0 + period()));
    pace.tried(t0 + period(), Try::Refused);
    pace.tried(t0 + period() + 2 * MS, Try::Idle);
    assert!(pace.due(t0 + period() + 3 * MS), "still due after a refusal and an idle pass");
    assert_eq!(pace.wait(t0 + 5 * MS, None, None), Wait::Bell { until: t0 + period() });
    assert_eq!(pace.wait(t0 + 20 * MS, None, Some(3)), Wait::Frame { tag: 3, until: t0 + 20 * MS });
}

#[test]
fn replacing_a_world_or_switching_cameras_without_an_empty_pass_rearms_the_tag() {
    let at = Instant::now();
    let mut pace = Pace::of_fps(60.);
    for camera in [(1, false), (1, true), (2, true)] {
        pace.set_camera(Some(camera));
        assert!(matches!(pace.wait(at, None, Some(0)), Wait::Frame { tag: 0, .. }));
        pace.finished(0);
        pace.set_camera(Some(camera));
        assert!(matches!(pace.wait(at, None, Some(0)), Wait::Bell { .. }));
    }
}

#[test]
fn every_handoff_release_wakes_a_refusal_with_a_flight_still_pending() {
    use cubarium_gpu::handoff::{Bell, Show, SlotRing, SlotTicket};
    use std::sync::{Arc, Mutex};

    let at = Instant::now();
    let mut pace = Pace::of_fps(60.);
    let bell = Arc::new(Bell::default());
    let ring = Arc::new(Mutex::new(SlotRing::new(1)));
    ring.lock().unwrap().set_bell(Some(bell.clone()));
    for release in ["app", "unseen", "unsubmitted"] {
        let (slot, serial) = ring.lock().unwrap().begin().unwrap();
        let ticket = SlotTicket::new(ring.clone(), 1, slot, serial, (1, 1));
        let seen = bell.count();
        let Wait::Bell { until } = pace.wait(at, Some(Try::Refused), Some(1)) else {
            panic!("{release} cannot interrupt a device wait");
        };
        match release {
            "app" => {
                ticket.mark_done();
                assert_eq!(ticket.show(), Show::Shown);
                assert!(ring.lock().unwrap().release(slot, serial));
            }
            "unseen" => { ticket.mark_done(); drop(ticket); }
            _ => ticket.unsubmitted(),
        }
        assert_ne!(bell.wait_past(seen, until), seen);
        assert!(ring.lock().unwrap().has_free());
    }
}

/// DEV-ROWS: a new cap changes the period from the last start on, clamped as `of_fps`.
#[test]
fn set_fps_changes_the_period_from_the_last_start() {
    let t0 = Instant::now();
    let mut pace = Pace::of_fps(60.0);
    pace.tried(t0, Try::Began);
    assert!(pace.due(t0 + 17 * MS), "60 a second: due after a 16.7 ms period");
    pace.set_fps(10.0);
    assert!(!pace.due(t0 + 17 * MS) && !pace.due(t0 + 99 * MS), "10 a second: not before 100 ms");
    assert!(pace.due(t0 + 100 * MS));
    pace.set_fps(0.0);
    assert!(!pace.due(t0 + 999 * MS) && pace.due(t0 + 1000 * MS), "clamped to one a second");
}
