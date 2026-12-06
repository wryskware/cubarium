//! BLANK-START (independent pass), through a hosted renderer: a world waiting on a render
//! core build gets the build set back from the lowered priority, its pictures once the build
//! ends, and the app's log (the notes `Hosted::take_fit_notes` hands the app) says the build's
//! start and end, or its failure with the reason, exactly once each. With no world waiting on
//! it, a lowered build stays lowered.
//!
//! The warm-up's build is stood in by the real one: the core claimed (the store says
//! `Building`, as the warm-up's claim does) and `warm::build_core` run on a thread lowered
//! as the warm-up lowers its own. Waits are bounded and on state (the thread's nice, the
//! build's channel, frames), never on guessed time. GPU tests skip without a device.
#![forbid(unsafe_code)]

use super::*;
use super::super::super::warm;

/// The render core build lines among `notes`.
fn build_lines(notes: &[String]) -> Vec<&str> {
    notes.iter().map(String::as_str).filter(|l| l.starts_with("render core build for")).collect()
}

/// A thread lowered to nice 19 as the warm-up's are, that runs `warm::build_core` for the
/// given inputs once told to (`go`); `done` hears when the build has returned.
#[cfg(target_os = "linux")]
#[allow(clippy::type_complexity)]
fn lowered_builder(
    name: &str,
    inputs: (Arc<cubarium_gpu::Gpu>, wgpu::BindGroupLayout, cubarium_gpu::voxel::VoxelParams),
) -> (rustix::process::Pid, std::sync::mpsc::Sender<bool>, std::sync::mpsc::Receiver<()>, std::thread::JoinHandle<()>) {
    let (tid_tx, tid_rx) = std::sync::mpsc::channel();
    let (go, go_rx) = std::sync::mpsc::channel::<bool>();
    let (done_tx, done) = std::sync::mpsc::channel();
    let handle = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let me = rustix::thread::gettid();
            rustix::process::setpriority_process(Some(me), 19).expect("lowering is always allowed");
            tid_tx.send(me).unwrap();
            if go_rx.recv() == Ok(true) {
                let (gpu, layout, params) = inputs;
                warm::build_core(&gpu, &layout, &params);
                let _ = done_tx.send(());
            }
        })
        .unwrap();
    (tid_rx.recv().unwrap(), go, done, handle)
}

/// **A world waiting on a lowered render core build gets it set back, its pictures once it
/// ends, and one start and one finish line in the app's log.** A still world drawn; its core
/// claimed; a real build thread lowered to nice 19, held before it starts. V asks the free
/// camera for that core: within 20 s of the presenter's passes the build thread is back at
/// the process's nice. The build then runs (bounded at 240 s: a cold driver cache) and the
/// store says ready; a free frame, drawn, follows within 60 s. The notes since the claim hold
/// exactly one "started" line for that build (on its thread, at the process's nice, not 19)
/// and one "finished" line, no failure, panic or discard; after more free frames no further
/// build line. Rejects a presenter that leaves the build it waits on lowered (the blank
/// start), a world never drawn after the build, and build lines missing or repeated a frame.
#[cfg(target_os = "linux")]
#[test]
fn blank_start_indep_a_world_waiting_on_a_lowered_build_gets_it_raised_drawn_and_noted_once() {
    use rustix::process::{getpid, getpriority_process};
    let _queues = preview_queues();
    if !gpu_here() {
        return;
    }
    let base = getpriority_process(Some(getpid())).expect("the process's nice");
    // Under the agents' and labd's test runner (run-gentle) the whole process runs at nice 19:
    // nothing can be raised, so that part is skipped (said) and the rest still runs.
    let can_raise = base < 19;
    if !can_raise {
        eprintln!("skipped in part: the test process already runs at nice {base}; the priority is not checked");
    }
    let host = host("indep-lowered");
    host.show_still(move || Some(candidate(24, 711)), 0, false);
    frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
    let (gpu, layout, params) = core_inputs(&host);
    let _ = host.take_fit_notes();
    assert!(warm::claim_core(&layout, &params), "nobody else has claimed the core");
    let (tid, go, done, builder) = lowered_builder("indep-core-build", (gpu, layout.clone(), params));
    assert_eq!(getpriority_process(Some(tid)), Ok(19), "the stand-in warm-up build runs lowered");

    host.set_free(true);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut nice = getpriority_process(Some(tid));
    while nice == Ok(19) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        nice = getpriority_process(Some(tid));
    }
    let raised = nice == Ok(base) || !can_raise;
    go.send(raised).unwrap();
    if !raised {
        builder.join().unwrap();
        warm::release_core(&layout, &params);
        panic!("the build the world waits on stayed at nice {nice:?} (the process runs at {base})");
    }
    done.recv_timeout(Duration::from_secs(240)).expect("the render core build did not end within 240 s");
    builder.join().unwrap();
    assert_eq!(stage_of(&layout, &params), "ready", "the build did not publish its core");
    let after = frames_until(&host, Duration::from_secs(60), |f| f.iter().any(|f| f.free));
    assert!(drawn(after.iter().find(|f| f.free).unwrap()), "the first free frame after the build is blank");

    let notes = host.take_fit_notes();
    let lines = build_lines(&notes);
    let started: Vec<_> = lines.iter().filter(|l| l.contains(" started on ")).collect();
    assert_eq!(started.len(), 1, "build start lines: {lines:?}");
    assert!(started[0].contains("started on indep-core-build"), "the start line names another thread: {started:?}");
    assert!(started[0].ends_with(&format!("(nice {base})")), "the build started lowered although the world waited: {started:?}");
    assert_eq!(lines.iter().filter(|l| l.contains(" finished in ")).count(), 1, "build finish lines: {lines:?}");
    assert!(lines.iter().all(|l| !l.contains("FAILED") && !l.contains("panicked") && !l.contains("discarded")), "{lines:?}");

    // More free frames: no build line again.
    host.free_orbit(25.0, 10.0);
    frames_until(&host, Duration::from_secs(30), |f| f.iter().any(|f| f.free));
    host.free_zoom(1.3);
    frames_until(&host, Duration::from_secs(30), |f| f.iter().any(|f| f.free));
    let later = host.take_fit_notes();
    assert!(build_lines(&later).is_empty(), "build lines again after the build: {later:?}");
    host.set_free(false);
}

/// **A failed render core build is said once, with its reason.** A build for parameters the
/// core refuses (the unlit tier: "the render core draws the lit tier") gives exactly one
/// "started" and one "FAILED" line naming the reason, no "finished" line, and the store says
/// failed; nothing more afterwards. Rejects a failure that reaches the log without its reason,
/// twice, or as a finish.
#[test]
fn blank_start_indep_a_failed_core_build_is_noted_once_with_its_reason() {
    let _queues = preview_queues();
    if !gpu_here() {
        return;
    }
    let host = host("indep-failed");
    host.show_still(move || Some(candidate(24, 712)), 0, false);
    frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
    let (gpu, layout, params) = core_inputs(&host);
    let unlit = cubarium_gpu::voxel::VoxelParams { lit: false, ..params };
    let _ = host.take_fit_notes();
    warm::build_core(&gpu, &layout, &unlit);
    let notes = host.take_fit_notes();
    let lines = build_lines(&notes);
    assert_eq!(lines.iter().filter(|l| l.contains(" started on ")).count(), 1, "start lines: {lines:?}");
    let failed: Vec<_> = lines.iter().filter(|l| l.contains("FAILED")).collect();
    assert_eq!(failed.len(), 1, "failure lines: {lines:?}");
    assert!(failed[0].contains("lit tier"), "the failure line lacks its reason: {failed:?}");
    assert!(lines.iter().all(|l| !l.contains(" finished in ")), "a failed build said it finished: {lines:?}");
    assert_eq!(stage_of(&layout, &unlit), "failed");
    assert!(build_lines(&host.take_fit_notes()).is_empty(), "the failure was said again");
}

/// **With no world waiting on it, a lowered build stays lowered.** A still world drawn with
/// the free camera never asked; its core claimed and a thread at nice 19 holding the claim
/// (the warm-up's build, stood in). Over a stream of still frames (the view moved, each frame
/// asked for) the thread stays at nice 19. Rejects a presenter that hurries every build it
/// knows of rather than the one a world waits on.
#[cfg(target_os = "linux")]
#[test]
fn blank_start_indep_with_no_world_waiting_a_lowered_build_stays_lowered() {
    use rustix::process::{getpid, getpriority_process};
    let _queues = preview_queues();
    if !gpu_here() {
        return;
    }
    let base = getpriority_process(Some(getpid())).expect("the process's nice");
    if base >= 19 {
        eprintln!("skipped: the test process already runs at nice {base}: a lowered thread is no different");
        return;
    }
    let host = host("indep-not-waiting");
    host.show_still(move || Some(candidate(24, 713)), 0, false);
    frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
    let (gpu, layout, params) = core_inputs(&host);
    assert!(warm::claim_core(&layout, &params), "nobody else has claimed the core");
    let (tid, go, _done, builder) = lowered_builder("indep-core-held", (gpu, layout.clone(), params));
    for x in [3, 7, 11, 5] {
        host.set_view_x(x);
        frames_until(&host, Duration::from_secs(30), |f| f.iter().any(|f| f.view_x == x));
    }
    let nice = getpriority_process(Some(tid));
    go.send(false).unwrap();
    builder.join().unwrap();
    warm::release_core(&layout, &params);
    assert_eq!(nice, Ok(19), "a build no world waits on was set back from the lowered priority");
}
