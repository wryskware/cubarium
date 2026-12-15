//! FINISH-ASIDE: the free camera's encoders finished on helper threads (`free_cam.rs`:
//! `FreeFlight::set_finish_aside`, `free_submit`; `render_core.rs`: `begin_cut`;
//! `wgpu_backend/finish_aside.rs`). What must hold, from the requirement: the picture and the
//! picks are those of today's path (every finish on the picture thread), byte for byte; a fault
//! raised in a helper's finish takes today's fault path, submits nothing and reaches no
//! handler; with the helpers gone the picture still completes; the hosted renderer's stop joins
//! them. Oracles: the same walk with the switch off; the synchronous path (`free_frame`, which
//! finishes on its own thread). A child of the frame tests, for their fixtures; pictures
//! 96 x 64. Sets the device's fail hook for part of its life and clears it on exit, and counts
//! the process's threads: run one a process (nextest).
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::wgpu_backend::finish_aside::FinishMeter;
use cubarium_gpu::wgpu_backend::memory::FailHook;
use free_cam::{FreeSubmit, ProbeAt, SurfaceHit};

/// The fail hook set on the sink's device until dropped.
struct Hook(Arc<cubarium_gpu::Gpu>);
impl Drop for Hook {
    fn drop(&mut self) {
        self.0.set_fail_hook(None);
    }
}

/// The fixture's world staged on a fresh sink; `None` without a device.
fn staged() -> Option<VoxelGpuSink<Offscreen>> {
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let mut sink = lit_sink(&c)?;
    stage(&mut sink, &terrain(&c));
    Some(sink)
}

/// Twelve poses around and over the fixture: every turn, three heights, two distances.
fn poses() -> Vec<CoreCamera> {
    (0..12)
        .map(|i| {
            let (yaw, pitch, back) = (i as f32 * 31.0, [20.0f32, 35.0, 55.0][i % 3], if i % 2 == 0 { 30.0 } else { 22.0 });
            CoreCamera::perspective([16.0, 3.0, 8.0], yaw, pitch, free_cam::FOV_Y_DEG, back)
        })
        .collect()
}

/// Threads of this process with the helpers' name (`/proc`: Linux; `None` elsewhere).
fn helper_threads() -> Option<usize> {
    let tasks = std::fs::read_dir("/proc/self/task").ok()?;
    Some(
        tasks
            .filter_map(|t| std::fs::read_to_string(t.ok()?.path().join("comm")).ok())
            .filter(|name| name.trim() == cubarium_gpu::wgpu_backend::finish_aside::THREAD_NAME)
            .count(),
    )
}

/// What one walk drew: each frame's picture (in order), each frame's pick under its probe,
/// and each frame's finishing.
struct Walk {
    pictures: Vec<Vec<u8>>,
    picks: Vec<(u64, Option<SurfaceHit>)>,
    meters: Vec<FinishMeter>,
}

/// The twelve poses through one flight on a fresh sink, finishing aside or not; every
/// fourth frame carries an upload, each frame a probe at (48, 32), each waited for.
fn walk(aside: bool) -> Option<Walk> {
    let mut sink = staged()?;
    let mut flight = FreeFlight::<usize>::default();
    flight.set_finish_aside(aside);
    let mut w = Walk { pictures: Vec::new(), picks: Vec::new(), meters: Vec::new() };
    for (i, cam) in poses().into_iter().enumerate() {
        flight.set_probe(Some(ProbeAt { at: (48, 32), radius: 0.0, cam, size: SIZE }));
        let sub = sink.free_submit(&mut flight, &cam.view(SIZE), look(), SIZE, i % 4 == 0, i).unwrap();
        assert!(sub.submitted && sub.probed && !sub.faulted, "frame {i} (aside {aside}): {sub:?}");
        w.meters.push(sub.cpu.finish);
        let mut got = Vec::new();
        sink.free_poll(&mut flight, true, |m, rows, _, _| got.push((m, grab(rows)))).unwrap();
        assert_eq!(got.iter().map(|g| g.0).collect::<Vec<_>>(), vec![i], "frame {i} handed over alone");
        w.pictures.push(got.remove(0).1);
        sink.free_picks(&mut flight, |tag, _, hit| w.picks.push((tag, hit))).unwrap();
    }
    if aside {
        assert_eq!(flight.finish_helpers(), cubarium_gpu::wgpu_backend::finish_aside::HELPERS, "the helpers the walk started");
    }
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new(), "errors reached the device's handler (aside {aside})");
    Some(w)
}

/// **The same walk draws the same pictures and picks with its encoders finished aside as on
/// the picture thread, and the work really went aside.** Twelve poses (pairwise different
/// pictures, the fixture's check) through a flight with the switch off and one with it on,
/// on two fresh sinks of the same world: every picture byte-equal, every pick the same (tag
/// and texel). Off, no finish went to a helper; on, each frame's core went in at least its
/// two cut parts ([`render_core::CUT_AT`]) and the upload's frames one more, with the last
/// part finished here. Rejects parts submitted out of order or dropped, a cut inside a pass,
/// a timestamp or pick resolved ahead of what writes it, and a switch that changes nothing.
#[test]
fn a_walk_draws_the_same_pictures_and_picks_with_finishes_aside() {
    let _queues = preview_queues();
    let Some(off) = walk(false) else { return };
    let on = walk(true).expect("a device for the second walk");
    let distinct = (1..off.pictures.len()).filter(|&i| differing(&off.pictures[i], &off.pictures[i - 1]) > 200).count();
    assert!(distinct >= 8, "the fixture: consecutive poses draw nearly the same picture ({distinct} of 11 differ)");
    for (i, (a, b)) in off.pictures.iter().zip(&on.pictures).enumerate() {
        assert_eq!(differing(a, b), 0, "frame {i}: the picture finished aside differs in {} pixels", differing(a, b));
        assert_eq!(a, b, "frame {i}: the picture finished aside differs");
    }
    assert_eq!(off.picks.len(), poses().len(), "every frame's pick handed over");
    assert!(off.picks.iter().any(|p| p.1.is_some()), "the fixture: no probe met the world");
    assert_eq!(off.picks, on.picks, "the picks finished aside differ");
    for (i, (m_off, m_on)) in off.meters.iter().zip(&on.meters).enumerate() {
        eprintln!("frame {i}: off {} aside {} here, on {} aside {} here (waited {} us, helper finishes {:?} us)",
            m_off.aside, m_off.here, m_on.aside, m_on.here, m_on.wait_us, m_on.aside_us());
        assert_eq!(m_off.aside, 0, "frame {i}: a finish went aside with the switch off");
        assert!(m_off.here >= 1, "frame {i}: off, the core's encoder was finished here");
        let upload = u32::from(i % 4 == 0);
        assert!(m_on.aside >= 2 + upload, "frame {i}: on, {} finishes aside (the core's two parts{})", m_on.aside,
            if upload == 1 { " and the upload" } else { "" });
        assert!(m_on.here >= 1, "frame {i}: on, the core's last part is finished here");
    }
}

/// One faulted frame: the free camera put away (its picture's images are made again in the
/// frame's scope), the core's colour image made to fail. What it did, how many frames it
/// submitted, the fit's faults, what reached the device's handler; then, the hook gone, the
/// next frame of the same view.
fn faulted(aside: bool) -> Option<((bool, bool, bool, u64, usize, u64), Vec<String>, FreeSubmit, Vec<u8>)> {
    let mut sink = staged()?;
    let cam = poses()[3];
    let mut flight = FreeFlight::<usize>::default();
    flight.set_finish_aside(aside);
    assert!(sink.free_submit(&mut flight, &cam.view(SIZE), look(), SIZE, true, 0).unwrap().submitted);
    sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();
    sink.free_release(&mut flight).unwrap();
    sink.gpu.take_errors();
    let gpu = sink.gpu.clone();
    gpu.set_fail_hook(Some(Arc::new(|_: &cubarium_gpu::Gpu, label: &str, _| label == "core colour") as FailHook));
    let hook = Hook(gpu);
    let tag = flight.next_tag();
    let sub = sink.free_submit(&mut flight, &cam.view(SIZE), look(), SIZE, false, 1).unwrap();
    let seen = (sub.faulted, sub.out_of_memory, sub.submitted, flight.next_tag() - tag, flight.in_flight(), flight.fit.faults());
    let errors = sink.gpu.take_errors();
    drop(hook);
    let next = sink.free_submit(&mut flight, &cam.view(SIZE), look(), SIZE, false, 2).unwrap();
    let mut picture = Vec::new();
    sink.free_poll(&mut flight, true, |_, rows, _, _| picture = grab(rows)).unwrap();
    Some((seen, errors, next, picture))
}

/// **A fault raised while the frame's parts are finished aside takes today's fault path: the
/// frame is not submitted, the fit takes the fault, nothing reaches the device's handler, and
/// the next frame draws as today's does.** The core's colour image (drawn into by the mesh
/// raster, a helper's part) is made to fail: its making raises on the picture thread and every
/// pass using it raises again where its part is finished, the helpers' among them. With the
/// switch on and off: faulted, not out of memory, not submitted, no tag taken, nothing in
/// flight, one fault for the fit, no error left to the handler (a helper finishing outside a
/// scope of its own would leave its passes' errors there); the frame after it draws, the same
/// picture both ways. Rejects a helper's fault lost (the frame submitted with invalid parts), a
/// fault sent to the device's handler, and a fault path that differs with the switch.
#[test]
fn a_fault_in_a_helpers_finish_takes_todays_fault_path() {
    let _queues = preview_queues();
    let Some((off, off_errors, off_next, off_picture)) = faulted(false) else { return };
    let (on, on_errors, on_next, on_picture) = faulted(true).expect("a device for the second run");
    assert_eq!(off, (true, false, false, 0, 0, 1), "the fixture: today's path rejects the frame (faulted, oom, submitted, tags, in flight, fit faults)");
    assert_eq!(on, off, "finished aside, the faulted frame took another path");
    assert_eq!(off_errors, Vec::<String>::new(), "today's path left errors to the device's handler");
    assert_eq!(on_errors, Vec::<String>::new(), "a fault raised aside reached the device's handler");
    assert!(off_next.submitted && on_next.submitted, "the frame after the fault draws: off {off_next:?}, on {on_next:?}");
    assert!(on_next.cpu.finish.aside >= 2, "the frame after the fault finished aside again: {:?}", on_next.cpu.finish);
    assert_eq!(on_picture, off_picture, "the frame after the fault differs with the switch");
}

/// **With its helpers gone the free camera still draws every picture, all finished on the
/// picture thread, as today's path draws them.** A flight finishing aside draws once (its two
/// helpers started), then its helpers are stopped and joined: the three frames after are each
/// submitted, none finished aside, each byte-equal to the synchronous path's picture of its
/// view. Rejects a picture lost, or a wait that never ends, once the helpers are gone.
#[test]
fn with_its_helpers_gone_the_picture_still_completes() {
    let _queues = preview_queues();
    let Some(mut sink) = staged() else { return };
    let cams = poses();
    let refs: Vec<Vec<u8>> = cams[..4].iter().map(|c| sink.free_frame(&c.view(SIZE), look(), SIZE, false).unwrap().rgba).collect();
    let mut flight = FreeFlight::<usize>::default();
    flight.set_finish_aside(true);
    let sub = sink.free_submit(&mut flight, &cams[0].view(SIZE), look(), SIZE, false, 0).unwrap();
    assert!(sub.submitted && sub.cpu.finish.aside >= 2, "the first frame went aside: {sub:?}");
    sink.free_poll(&mut flight, true, |_, _, _, _| {}).unwrap();
    assert_eq!(flight.finish_helpers(), cubarium_gpu::wgpu_backend::finish_aside::HELPERS);
    flight.stop_finish_helpers();
    assert_eq!(flight.finish_helpers(), 0, "a helper outlived its stop");
    for (i, cam) in cams.iter().enumerate().take(4).skip(1) {
        let sub = sink.free_submit(&mut flight, &cam.view(SIZE), look(), SIZE, false, i).unwrap();
        assert!(sub.submitted, "frame {i} with the helpers gone: {sub:?}");
        assert_eq!(sub.cpu.finish.aside, 0, "frame {i}: a finish went to a helper that is gone");
        assert!(sub.cpu.finish.here >= 3, "frame {i}: its three core parts finished here: {:?}", sub.cpu.finish);
        let mut picture = Vec::new();
        sink.free_poll(&mut flight, true, |_, rows, _, _| picture = grab(rows)).unwrap();
        assert_eq!(picture, refs[i], "frame {i} with the helpers gone differs from today's");
    }
    assert_eq!(sink.gpu.take_errors(), Vec::<String>::new());
}

/// **Stopping the hosted renderer joins its finish helpers, within a bound.** A hosted renderer
/// draws a still world through the free camera (its presenter's flight starts two helpers
/// with its first picture, as the switch is on by default), the camera moved for a few frames;
/// dropped just after another move, it is gone within 30 s with no helper thread left in the
/// process. Rejects helpers left running
/// (a leak), or a stop that waits on a helper that never answers.
#[test]
fn stopping_the_hosted_renderer_joins_its_finish_helpers() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    let Some(before) = helper_threads() else {
        eprintln!("skipped: no /proc to count threads");
        return;
    };
    assert_eq!(before, 0, "one test a process: helpers already running");
    if !cubarium_gpu::wgpu_backend::finish_aside::switched_on() {
        eprintln!("skipped: CUBARIUM_FINISH_ASIDE=0 in the environment");
        return;
    }
    let host = host("finish-aside-stop");
    let c = Config { width: 32, height: 12, depth: 16, ..Config::default() };
    let (flora, fauna) = bare();
    let prepared = Arc::new(Prepared { world: terrain(&c), flora, fauna, label: String::new(), exec: cubarium_session::SimParams::default() });
    host.show_still(move || Some(prepared), 0, false);
    until(&host, Duration::from_secs(60), "today's first frame", || host.take_frame().map(|_| ()));
    host.set_free(true);
    until(&host, Duration::from_secs(60), "a free frame drawn and its helpers started", || {
        while host.take_frame().is_some() {}
        (helper_threads() == Some(cubarium_gpu::wgpu_backend::finish_aside::HELPERS)).then_some(())
    });
    // The camera moved for each of a few frames, the last one asked just before the stop: the
    // presenter is likely mid-picture when it is told to quit.
    let cams = poses();
    let ask = |cam: CoreCamera| host.shared.controls.lock().unwrap().free.as_mut().unwrap().rig = Some(FreeRig::new(cam));
    for cam in &cams[..4] {
        ask(*cam);
        until(&host, Duration::from_secs(60), "a free frame of the moved camera", || host.take_frame().map(|_| ()));
    }
    ask(cams[4]);
    let at = Instant::now();
    drop(host);
    let took = at.elapsed();
    assert!(took < Duration::from_secs(30), "the renderer took {took:?} to stop");
    assert_eq!(helper_threads(), Some(0), "finish helpers left running after the renderer stopped");
}
