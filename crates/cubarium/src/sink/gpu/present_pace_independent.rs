//! The cap charges pictures. Slot ownership charges tickets. Neither charges attempts.
use super::pace::{Pace, Try, Wait};
use super::Mailbox;
use cubarium_gpu::handoff::{Bell, Show, SlotRing, SlotTicket};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PERIOD: Duration = Duration::from_nanos(16_666_667);

#[test]
fn generated_passes_charge_only_picture_starts() {
    // Check the next pass against a clock kept solely by observed starts. Input changes
    // (pause/resume, camera switch, resize) can make the pending picture obsolete or new.
    let origin = Instant::now();
    for seed in 1..=64u64 {
        let mut rng = seed;
        let mut t = origin;
        let mut last = None;
        let mut pace = Pace::of_fps(60.0);
        for _ in 0..256 {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            let bits = rng >> 32;
            let eligible = last.is_none_or(|start| t - start >= PERIOD);
            assert_eq!(pace.due(t), eligible, "seed {seed}, time {:?}", t - origin);
            let attempt = eligible.then(|| match bits % 6 {
                0 | 1 => Try::Idle,
                2 | 3 => Try::Refused,
                _ => Try::Began,
            });
            if let Some(outcome) = attempt {
                pace.tried(t, outcome);
                if outcome == Try::Began {
                    last = Some(t);
                }
            }
            let deadline = pace.wait(t, attempt, None).until();
            assert!(deadline > t && deadline <= t + PERIOD);
            if let Some(start) = last.filter(|s| *s + PERIOD > t) {
                assert_eq!(deadline, start + PERIOD, "no other events before the cap");
            }
            // External passes just before, on or after a cap, including back-to-back events.
            t += [Duration::ZERO, Duration::from_nanos(1), PERIOD - Duration::from_nanos(1),
                PERIOD, PERIOD + Duration::from_nanos(1), 9 * PERIOD][(bits as usize / 6) % 6];
        }
    }
}

#[test]
fn slot_free_with_one_stalled_frame_starts_the_second_picture_at_release() {
    let t = Instant::now();
    let mut pace = Pace::of_fps(60.0);
    pace.tried(t, Try::Began);
    let due = t + PERIOD;
    assert!(pace.due(due));
    // Two flight positions. The first is occupied indefinitely. All handoff slots
    // are owned until the app releases one 1 us after the refused pass.
    pace.tried(due, Try::Refused);
    let release = due + Duration::from_micros(1);
    let next = match pace.wait(due, Some(Try::Refused), Some(7)) {
        Wait::Bell { until } => release.min(until),
        Wait::Frame { until, .. } => until,
    };
    assert!(next >= release && next <= release + Duration::from_micros(1),
        "a free flight position and a free handoff slot at {:?}, next try at {:?}", release - t, next - t);
    assert!(pace.due(next));
}

#[test]
fn a_never_returned_ticket_costs_only_one_gpu_completion_wake() {
    let start = Instant::now();
    for finish in [Duration::ZERO, PERIOD / 2, PERIOD, PERIOD * 3, PERIOD * 20] {
        let mut pace = Pace::of_fps(60.0);
        pace.tried(start, Try::Began);
        let mut now = start;
        let mut outcome = Some(Try::Began);
        // One deadline per period, one completion, and one initial pass. This bound
        // terminates the test even if the fake device returns immediately forever.
        for _ in 0..23 {
            let wait = pace.wait(now, outcome, Some(42));
            assert!(wait.until() <= now + PERIOD);
            now = match wait {
                Wait::Frame { tag, until } if start + finish <= until => {
                    pace.finished(tag);
                    now.max(start + finish)
                }
                _ => wait.until(),
            };
            if now >= start + 21 * PERIOD { break; }
            outcome = pace.due(now).then_some(Try::Refused);
            if let Some(t) = outcome { pace.tried(now, t); }
        }
        assert!(now >= start + 21 * PERIOD, "spin after completion at {finish:?}");
    }
}

#[test]
fn mailbox_and_app_ownership_account_for_every_slot_and_ring() {
    let ring = Arc::new(Mutex::new(SlotRing::new(5)));
    let bell = Arc::new(Bell::default());
    ring.lock().unwrap().set_bell(Some(bell.clone()));
    let mail = Mailbox::<SlotTicket>::default();
    let mut gpu = VecDeque::<SlotTicket>::new();
    let mut app = VecDeque::<(usize, u64)>::new();
    let mut offered = false;
    let mut frees = 0;
    let mut rng = 33u32;
    for step in 0..8192 {
        rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
        match rng >> 29 {
            0..=3 => {
                let free = 5 - gpu.len() - app.len() - usize::from(offered);
                let acquired = ring.lock().unwrap().begin();
                assert_eq!(acquired.is_some(), free > 0, "step {step}");
                if let Some((slot, serial)) = acquired {
                    assert!(!gpu.iter().any(|t| t.slot == slot) && !app.iter().any(|t| t.0 == slot));
                    let ticket = SlotTicket::new(ring.clone(), 1, slot, serial, (8, 8));
                    if rng & 8 == 0 {
                        ticket.unsubmitted();
                        frees += 1;
                    } else {
                        gpu.push_back(ticket);
                    }
                }
            }
            4 | 5 => if let Some(ticket) = gpu.pop_front() {
                ticket.mark_done();
                let replaced = mail.post(ticket);
                assert_eq!(replaced.is_some(), offered);
                frees += u64::from(offered);
                offered = true;
            },
            6 => if let Some(ticket) = mail.take() {
                assert_eq!(ticket.show(), Show::Shown);
                app.push_back((ticket.slot, ticket.serial));
                offered = false;
            },
            _ => if let Some((slot, serial)) = app.pop_front() {
                let mut r = ring.lock().unwrap();
                assert!(r.release(slot, serial));
                assert!(!r.release(slot, serial), "late duplicate release");
                frees += 1;
            },
        }
        assert_eq!(bell.count(), frees, "step {step}");
    }
    assert!(frees > 100, "fixture exercised repeated reuse");
}

#[test]
fn all_rings_during_a_pass_are_visible_before_its_wait() {
    let bell = Arc::new(Bell::default());
    let seen = bell.count();
    let (tx, rx) = std::sync::mpsc::channel();
    for _ in 0..4 {
        let (bell, tx) = (bell.clone(), tx.clone());
        std::thread::spawn(move || {
            for _ in 0..64 { bell.ring(); }
            tx.send(()).unwrap();
        });
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    for _ in 0..4 { rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap(); }
    let at = Instant::now();
    assert_eq!(bell.wait_past(seen, at + Duration::from_secs(2)), seen + 256);
    assert!(at.elapsed() < Duration::from_secs(1), "lost the pre-wait rings");
}

#[test]
fn simulation_period_posts_while_the_renderer_is_stalled() {
    use super::{HookClock, LiveHook, LoopHook, Projection, SnapshotCopier};
    use super::super::encode::tests::{Rig, config};
    use cubarium_voxel::config::Topology;
    let host = empty_host();
    let shared = host.shared.clone();
    let rig = Rig::new(&config(Topology::Ring));
    let pool = rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap();
    let mut hook = LiveHook {
        shared: shared.clone(), proj: Some(Projection::new(30., 4, 0, rig.world.config()).unwrap()),
        owed: false, copier: SnapshotCopier::new(1),
        feed: super::super::feed::FieldFeed::new(Arc::new(pool)),
        generation: 1, fed: true, ran: false,
    };
    // No pack consumer: the first period must fill the slot, and a second must
    // decline it without blocking. The renderer lock stays held through both.
    let renderer = shared.sink.lock().unwrap();
    let (done, posted) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let clock = HookClock { tick: 1, stepped: 1, paused: false, speed: 1.0 };
        hook.period(&rig.world, &rig.flora, &rig.fauna, true, clock);
        assert!(!hook.owed);
        hook.period(&rig.world, &rig.flora, &rig.fauna, true, clock);
        done.send(hook.owed).unwrap();
    });
    let result = posted.recv_timeout(Duration::from_secs(1));
    drop(renderer);
    assert_eq!(result, Ok(true));
    assert_eq!(shared.stats.lock().unwrap().snapshots, 1);
    let (done, stopped) = std::sync::mpsc::channel();
    std::thread::spawn(move || { drop(host); done.send(()).unwrap(); });
    stopped.recv_timeout(Duration::from_secs(1)).expect("presenter shutdown");
}

#[test]
fn generated_delivery_schedules_start_at_the_first_eligible_instant() {
    // A FIFO device with two flight positions. Oracle for picture i: the GPU must
    // have delivered i-2, the cap since i-1 must have elapsed, and the camera
    // must have a version to draw. The virtual CPU submits instantaneously.
    let base = Instant::now();
    for seed in 1..=32u64 {
        let mut rng = seed;
        let mut pace = Pace::of_fps(60.);
        let mut now = Duration::ZERO;
        let mut starts = Vec::<Duration>::new();
        let mut finishes = Vec::<Duration>::new();
        let mut retired = 0;
        let mut ready = Duration::ZERO;
        let mut next_input_is_quiet = false;
        for _ in 0..400 {
            while retired < finishes.len() && finishes[retired] <= now { retired += 1; }
            let i = starts.len();
            let tried = pace.due(base + now).then(|| {
                if now < ready { return Try::Idle; }
                if i - retired >= 2 { return Try::FlightFull; }
                let cap = starts.last().map_or(Duration::ZERO, |&last| last + PERIOD);
                let room = if i < 2 { Duration::ZERO } else { finishes[i-2] };
                let earliest = cap.max(room).max(ready);
                // After an idle pause, resize or switch nobody promises a control
                // wake. A deadline must discover the new picture within one period.
                let tolerance = if next_input_is_quiet { PERIOD } else { Duration::from_nanos(1) };
                assert!(now >= earliest && now - earliest <= tolerance, "seed {seed}, frame {i}, {now:?} vs {earliest:?}");
                starts.push(now);
                rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                let bits = rng >> 32;
                let cost = [Duration::ZERO, PERIOD/2, PERIOD, PERIOD*2, PERIOD*5][bits as usize % 5];
                finishes.push(now.max(finishes.last().copied().unwrap_or_default()) + cost);
                next_input_is_quiet = bits & 8 == 0;
                ready = if next_input_is_quiet { now + 7 * PERIOD + PERIOD / 3 } else { now };
                Try::Began
            });
            if let Some(t) = tried { pace.tried(base + now, t); }
            if starts.len() == 32 { break; }
            let oldest = (retired < finishes.len()).then_some(retired as u64);
            let wait = pace.wait(base + now, tried, oldest);
            let until = wait.until() - base;
            assert!(until >= now && until - now <= PERIOD);
            now = match wait {
                Wait::Frame { tag, .. } if finishes[tag as usize] <= until => {
                    pace.finished(tag);
                    now.max(finishes[tag as usize])
                }
                _ => until,
            };
        }
        // At most 8 idle deadlines + 1 cap + 1 finish + 1 initial pass per picture.
        assert_eq!(starts.len(), 32, "no progress within the event/period bound, seed {seed}");
    }
}

pub(super) struct WaitProbe {
    frame: bool,
    action: Box<dyn FnOnce(Option<&cubarium_gpu::Gpu>) + Send>,
}

pub(super) fn at_wait(shared: &super::Shared, pass: &super::Pass, wait: Wait) {
    let probe = {
        let mut p = shared.wait_probe.lock().unwrap();
        p.take_if(|p| p.frame == matches!(wait, Wait::Frame { .. }))
    };
    if let Some(p) = probe { (p.action)(pass.oldest.as_ref().map(|x| x.2.as_ref())); }
}

fn empty_host() -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
    let root = crate::manifest_dir().join("../..");
    super::Hosted::new(super::HostedOptions {
        config: root.join("config/desktop/voxel.toml"), root, screen: (64,64),
        fps: 60., highlight_mix: 0.,
    }).unwrap().into()
}

fn fixed_world() -> (super::VoxelGpuSink<super::Offscreen>, super::Projection) {
    use super::super::{OffscreenOptions, SkyBake, VoxelGpuSink};
    use super::super::encode::tests::{Rig, config};
    let rig = Rig::new(&config(cubarium_voxel::config::Topology::Ring));
    let mut cfg = rig.cfg().clone();
    cfg.px_per_voxel = 4;
    let proj = super::Projection::new(30., 4, 0, rig.world.config()).unwrap();
    let mut sink = VoxelGpuSink::offscreen_with(&cfg, proj, None,
        OffscreenOptions { sky: SkyBake::Never, ..Default::default() }).unwrap();
    assert!(sink.stage_world(&rig.world, &rig.flora, &rig.fauna));
    (sink, proj)
}

fn install_for_fixed_view(host: &super::Hosted) {
    let (sink, proj) = fixed_world();
    let ticket = host.shared.warm_progress.begin();
    host.shared.install(sink, proj, true, ticket).unwrap();
    host.shared.bell.ring();
}

#[test]
fn shutdown_at_the_bell_boundary_is_counted() {
    let host = empty_host();
    let (entered, at_wait) = std::sync::mpsc::channel();
    let (release, go) = std::sync::mpsc::channel();
    *host.shared.wait_probe.lock().unwrap() = Some(WaitProbe {
        frame: false, action: Box::new(move |_| {
            entered.send(()).unwrap();
            let _ = go.recv_timeout(Duration::from_secs(2));
        }),
    });
    host.shared.bell.ring();
    at_wait.recv_timeout(Duration::from_secs(2)).unwrap();
    shutdown_at_checkpoint(host, release);
}

fn shutdown_at_checkpoint(host: crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost, release: std::sync::mpsc::Sender<()>) {
    let seen = host.shared.bell.count();
    let stop = host.stopper();
    let (done, stopped) = std::sync::mpsc::channel();
    std::thread::spawn(move || { done.send(stop.shutdown()).unwrap(); });
    let deadline = Instant::now() + Duration::from_secs(1);
    let ring = host.shared.bell.wait_past(seen, deadline);
    release.send(()).unwrap();
    assert_ne!(ring, seen, "shutdown did not signal the presenter");
    assert_eq!(stopped.recv_timeout(Duration::from_secs(2)), Ok(true));
}

#[test]
fn shutdown_during_a_device_wait_joins_the_presenter() {
    let host = empty_host();
    let (entered, at_wait) = std::sync::mpsc::channel();
    let (release, go) = std::sync::mpsc::channel();
    *host.shared.wait_probe.lock().unwrap() = Some(WaitProbe {
        frame: true, action: Box::new(move |gpu| {
            gpu.unwrap().queue.on_submitted_work_done(move || {
                entered.send(()).unwrap();
                let _ = go.recv_timeout(Duration::from_secs(3));
            });
        }),
    });
    install_for_fixed_view(&host);
    at_wait.recv_timeout(Duration::from_secs(5)).expect("actual wait callback");
    shutdown_at_checkpoint(host, release);
}

#[test]
fn shutdown_mid_submit_joins_after_the_submit_is_released() {
    use cubarium_gpu::handoff::{FrameHandoff, HandedCopy};
    struct StopInSubmit {
        entered: std::sync::mpsc::Sender<()>,
        go: Mutex<std::sync::mpsc::Receiver<()>>,
    }
    impl FrameHandoff for StopInSubmit {
        fn has_room(&self, _: (u32,u32)) -> bool { true }
        fn begin(&self, _: &cubarium_gpu::Gpu, _: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> {
            self.entered.send(()).unwrap();
            let _ = self.go.lock().unwrap().recv_timeout(Duration::from_secs(3));
            None
        }
        fn also_read_back(&self) -> bool { true }
    }
    let host = empty_host();
    let (entered, submitting) = std::sync::mpsc::channel();
    let (release, go) = std::sync::mpsc::channel();
    host.set_handoff(Some(Arc::new(StopInSubmit { entered, go: Mutex::new(go) })));
    install_for_fixed_view(&host);
    submitting.recv_timeout(Duration::from_secs(5)).expect("inside submit");
    shutdown_at_checkpoint(host, release);
}

#[test]
fn a_fixed_camera_refused_its_first_slot_keeps_its_picture_due() {
    use cubarium_gpu::handoff::{FrameHandoff, HandedCopy};
    struct Full;
    impl FrameHandoff for Full {
        fn has_room(&self, _: (u32,u32)) -> bool { false }
        fn begin(&self, _: &cubarium_gpu::Gpu, _: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> {
            panic!("submit to a full handoff")
        }
        fn also_read_back(&self) -> bool { false }
    }
    let host = empty_host();
    host.set_handoff(Some(Arc::new(Full)));
    install_for_fixed_view(&host);
    let pass = host.shared.present(true).unwrap();
    assert!(pass.oldest.is_none());
    let at = Instant::now();
    let mut pace = Pace::of_fps(60.);
    pace.tried(at, pass.tried.expect("ready fixed world"));
    assert!(pace.due(at + Duration::from_micros(1)), "charged a period for a refused fixed picture");
}

#[test]
fn close_replace_and_stop_during_presentation_with_a_revision_away() {
    use super::super::feed_world::tests::present_plant_independent::world_with_revision_away;
    for operation in ["close", "replace", "shutdown"] {
        let host = empty_host();
        let next = (operation == "replace").then(fixed_world);
        let (sink, proj, finish_tick) = world_with_revision_away();
        let (entered, waiting) = std::sync::mpsc::channel();
        let (release, resume) = std::sync::mpsc::channel();
        // A world can be replaced during loading. The frame worker already owns its
        // revision, while the presenter has no drawable frame and waits on the bell.
        host.shared.install(sink, proj, false, host.shared.warm_progress.begin()).unwrap();
        *host.shared.wait_probe.lock().unwrap() = Some(WaitProbe {
            frame: false, action: Box::new(move |_| {
                entered.send(()).unwrap();
                let _ = resume.recv_timeout(Duration::from_secs(3));
            }),
        });
        host.shared.bell.ring();
        waiting.recv_timeout(Duration::from_secs(3)).expect("presenter at bell wait");
        let (called, calling) = std::sync::mpsc::channel();
        let (done, completed) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            called.send(()).unwrap();
            match next {
                Some((sink, proj)) => {
                    host.shared.install(sink, proj, true, host.shared.warm_progress.begin()).unwrap();
                }
                None if operation == "close" => host.hook().closed(),
                None => { host.stopper().shutdown(); }
            }
            drop(host);
            done.send(()).unwrap();
        });
        calling.recv_timeout(Duration::from_secs(1)).unwrap();
        release.send(()).unwrap();
        finish_tick();
        completed.recv_timeout(Duration::from_secs(3)).expect(operation);
    }
}

#[test]
fn a_new_world_reusing_the_last_frame_tag_delivers_its_own_completion() {
    let start = Instant::now();
    let mut pace = Pace::of_fps(60.);
    pace.tried(start, Try::Began);
    let first = pace.wait(start, Some(Try::Began), Some(0));
    assert!(matches!(first, Wait::Frame { tag: 0, .. }));
    pace.finished(0);
    // The old world's only frame is delivered. There is a pass with an empty ring.
    let _ = pace.wait(start + Duration::from_millis(1), None, None);
    // Install another world: its FreeFlight's first frame also has tag zero, but
    // a different queue submission. Its finished picture is owed to the mailbox.
    let next = start + PERIOD;
    assert!(pace.due(next));
    pace.tried(next, Try::Began);
    let finished = next + Duration::from_millis(1);
    let delivery = match pace.wait(next, Some(Try::Began), Some(0)) {
        Wait::Frame { until, .. } => finished.min(until),
        Wait::Bell { until } => until,
    };
    assert_eq!(delivery, finished, "another world's completion suppressed the new frame's wake");
}

#[test]
fn release_before_on_or_after_the_cap_survives_back_to_back_refusals() {
    // First, both flight positions are occupied. Once the oldest completes, the
    // simulated app can still own every handoff image. No actual start is chargeable
    // until both resources and the cap permit it.
    let base = Instant::now();
    let us = Duration::from_micros(1);
    for complete in [2*PERIOD-us, 2*PERIOD, 2*PERIOD+us] {
        for release in [2*PERIOD-us, 2*PERIOD, 2*PERIOD+us, 2*PERIOD+2*us] {
            let mut pace = Pace::of_fps(60.);
            pace.tried(base, Try::Began);
            pace.tried(base+PERIOD, Try::Began);
            let mut t = 2*PERIOD;
            let mut started = None;
            for _ in 0..4 {
                if pace.due(base+t) && t >= complete && t >= release {
                    started = Some(t);
                    break;
                }
                assert!(pace.due(base+t), "a refusal spent another period");
                let refused = if t < complete { Try::FlightFull } else { Try::Refused };
                pace.tried(base+t, refused);
                // Both flights complete as a burst. Their slots can remain with the app.
                let oldest = (t < complete).then_some(0);
                let wait = pace.wait(base+t, Some(refused), oldest);
                let end = wait.until()-base;
                assert!(end > t && end <= t+PERIOD);
                t = match wait {
                    Wait::Frame { tag, .. } if complete <= end => { pace.finished(tag); complete }
                    Wait::Bell { .. } if t < release && release <= end => release,
                    _ => end,
                };
            }
            assert_eq!(started, Some((2*PERIOD).max(complete).max(release)));
        }
    }
}

#[test]
fn a_fault_during_the_presenters_wait_reaches_hosted_error() {
    use super::super::encode::tests::{Rig, config};
    use super::super::{Offscreen, VoxelGpuSink, VoxelGpuSinkOptions};
    let host = empty_host();
    let rig = Rig::new(&config(cubarium_voxel::config::Topology::Ring));
    let mut cfg = rig.cfg().clone();
    cfg.lighting = crate::voxel::Lighting::Flat;
    cfg.px_per_voxel = 4;
    let proj = super::Projection::new(30., 4, 0, rig.world.config()).unwrap();
    // Fault a private logical device; other hosts in this process can keep drawing.
    let device = Arc::new(crate::sink::gpu::open_device().unwrap());
    let options = VoxelGpuSinkOptions { target: crate::sink::gpu::GpuTargetKind::Headless, ..Default::default() };
    let mut sink = VoxelGpuSink::build(&cfg, proj, options, Some(device.clone()), false, |_, _| Ok(Offscreen)).unwrap();
    assert!(sink.stage_world(&rig.world, &rig.flora, &rig.fauna));
    let shared = Arc::downgrade(&host.shared);
    let lost = device.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    // HOSTED-FLAKES: the fault lands when the frame's work is done, in whichever poll sees
    // that: the frame wait's, or (the wait ended at its deadline under load) a later pass's
    // non-blocking poll, after that pass's own check; that pass can then reach its wait with
    // the error not yet published. What the presenter promises is that the next pass
    // publishes it: so the presenter's waits are followed until one sees the device faulted,
    // and the error must be in by the wait after that one.
    let watched = device.clone();
    *host.shared.wait_probe.lock().unwrap() = Some(WaitProbe {
        frame: true, action: Box::new(move |gpu| {
            let shared = shared.upgrade().unwrap();
            *shared.wait_probe.lock().unwrap() = Some(after_the_fault(Arc::downgrade(&shared), watched, tx));
            gpu.unwrap().queue.on_submitted_work_done(move || lost.fault("test frame loss"));
        }),
    });
    host.shared.install(sink, proj, true, host.shared.warm_progress.begin()).unwrap();
    host.shared.bell.ring();
    rx.recv_timeout(Duration::from_secs(3)).expect("presenter left its faulted wait");
    let expected = device.check_alive().unwrap_err().to_string();
    assert!(host.error().is_some_and(|e| e.contains(&expected)), "missing {expected:?} in host error a pass after the fault");
}

/// A probe for the presenter's next wait off the frame: while `device` is not yet faulted it
/// arms itself again; at the first such wait that finds it faulted, it arms one that rings
/// `done` at the wait after (a whole pass begun after the fault has run between).
fn after_the_fault(shared: std::sync::Weak<super::Shared>, device: Arc<cubarium_gpu::Gpu>, done: std::sync::mpsc::Sender<()>) -> WaitProbe {
    WaitProbe {
        frame: false, action: Box::new(move |_| {
            let Some(s) = shared.upgrade() else { return };
            let next = if device.check_alive().is_err() {
                WaitProbe { frame: false, action: Box::new(move |_| { let _ = done.send(()); }) }
            } else {
                after_the_fault(shared, device, done)
            };
            *s.wait_probe.lock().unwrap() = Some(next);
        }),
    }
}

#[test]
fn a_new_fixed_ring_observes_the_handoff_and_detaching_it_wakes_the_presenter() {
    use cubarium_gpu::handoff::{FrameHandoff, HandedCopy};
    struct Full;
    impl FrameHandoff for Full {
        fn has_room(&self, _: (u32, u32)) -> bool { false }
        fn begin(&self, _: &cubarium_gpu::Gpu, _: &wgpu::Texture) -> Option<(HandedCopy, Arc<SlotTicket>)> {
            panic!("fixed ring began a refused picture")
        }
        fn also_read_back(&self) -> bool { false }
    }
    let host = empty_host();
    host.set_handoff(Some(Arc::new(Full)));
    install_for_fixed_view(&host);
    host.shared.sink.lock().unwrap().as_mut().unwrap().ring = None;
    assert_eq!(host.shared.present(true).unwrap().tried, Some(Try::Refused));
    assert_eq!(host.shared.sink.lock().unwrap().as_ref().unwrap().sink.frames, 0);
    let seen = host.shared.bell.count();
    host.set_handoff(None);
    assert_ne!(host.shared.bell.count(), seen, "CPU readback now has room");
}
