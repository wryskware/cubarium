//! WARM-TESTS: the hosted renderer's free camera around the render core's background build
//! (RCG-WARM). Oracles from the contract: until the core's pipelines are ready the free
//! camera keeps today's frames (never a free frame compiled on the frame path, never a blank
//! one, inputs harmless), and turns free once they are; a shutdown joins a build in flight
//! and leaves no thread of the renderer. State is read from the store
//! ([`super::super::warm::warm_tests::stage_of`]), never guessed from time. GPU tests skip
//! without a device.
#![forbid(unsafe_code)]

use super::super::super::light::preview_queues;
use super::super::fast_preview_tests::sheltered;
use super::super::warm::warm_tests::stage_of;
use super::*;

fn gpu_here() -> bool {
    match crate::sink::gpu::open_device() {
        Ok(_) => true,
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            false
        }
    }
}

/// A hosted renderer on a small lit presentation config of its own.
fn host(name: &str) -> crate::sink::gpu::voxel::hosted::hosted_frame_tests::TestHost {
    let dir = std::env::temp_dir().join(format!("cubarium-warm-tests-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("still.toml");
    std::fs::write(
        &config,
        "tilt_degrees = 30.0\npx_per_voxel = 4\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n\n[light]\nsky_fade_s = 0.2\n",
    )
    .unwrap();
    let root = crate::manifest_dir().join("../..");
    let host = Hosted::new(HostedOptions { config, root, screen: (256, 128), fps: 120.0, highlight_mix: 0.4 });
    let _ = std::fs::remove_dir_all(&dir);
    host.expect("a hosted renderer").into()
}

fn candidate(width: u32, mark: u32) -> Arc<Prepared> {
    let c = cubarium_voxel::Config { width, height: 10, depth: 6, ..Default::default() };
    Arc::new(Prepared {
        world: sheltered(&c, mark),
        flora: Flora::new(cubarium_voxel_flora::FloraConfig::default()),
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::default()),
        label: String::new(),
        exec: cubarium_session::SimParams::default(),
    })
}

/// Take frames until `done` says so (bounded by `within`); every frame taken, oldest first.
fn frames_until(host: &Hosted, within: Duration, mut done: impl FnMut(&[HostedFrame]) -> bool) -> Vec<HostedFrame> {
    let deadline = Instant::now() + within;
    let mut seen = Vec::new();
    loop {
        while let Some(f) = host.take_frame() {
            seen.push(f);
        }
        if let Some(e) = host.error() {
            panic!("the renderer failed: {e}");
        }
        if done(&seen) {
            return seen;
        }
        let brief: Vec<_> = seen.iter().map(|f| (f.generation, f.free, f.width, f.height)).collect();
        assert!(Instant::now() < deadline, "not within {within:?}: frames (generation, free, width, height) {brief:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A frame with something in it: not every pixel one colour, not all transparent black.
fn drawn(f: &HostedFrame) -> bool {
    let px = f.rgba.chunks_exact(4);
    f.rgba.len() == (f.width * f.height * 4) as usize
        && f.rgba.len() >= 4
        && px.clone().any(|p| p != &f.rgba[0..4])
        && px.clone().any(|p| p != [0, 0, 0, 0])
}

/// The installed world's device, world layout and parameters.
fn core_inputs(host: &Hosted) -> (Arc<cubarium_gpu::Gpu>, wgpu::BindGroupLayout, cubarium_gpu::voxel::VoxelParams) {
    let guard = host.shared.sink.lock().unwrap();
    let st = guard.as_ref().expect("a world installed");
    (st.sink.gpu.clone(), st.sink.renderer.world_layout().clone(), st.sink.renderer.params())
}

/// **While the core's pipelines are being built the free camera keeps today's frames, and
/// turns free once they are ready.** The build is claimed here (the store then says
/// `Building` and nothing else builds it), so the presenter cannot have them: V and every
/// free-camera input are harmless, and each frame asked for (today's view moved, so it must
/// draw again) arrives as today's, drawn. Once this test builds them the next frames are the
/// free camera's.
#[test]
fn warm_free_camera_keeps_todays_frames_while_the_core_builds_then_turns_free() {
    let _queues = preview_queues();
    if !gpu_here() {
        return;
    }
    let host = host("building");
    host.show_still(move || Some(candidate(24, 700)), 0, false);
    let first = frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
    assert!(first.iter().all(|f| !f.free && drawn(f)), "today's first frames are drawn");
    let (gpu, layout, params) = core_inputs(&host);
    assert_eq!(stage_of(&layout, &params), "missing", "a still world before V claims no core");
    assert!(super::super::warm::claim_core(&layout, &params), "nobody else has claimed it");

    host.set_free(true);
    host.free_orbit(40.0, 15.0);
    host.free_zoom(1.7);
    host.free_pan_pixels(12.0, -5.0);
    host.free_set_pointer(Some((30, 20)), 3.0);
    let _ = host.free_step_slice(-1);
    host.free_set_perspective(false);
    host.free_follow(Some(7));
    assert!(host.free_pick().is_none(), "nothing picked without a free frame");
    let mut seen = Vec::new();
    for x in [3, 7, 11] {
        host.set_view_x(x);
        let n = seen.len();
        seen.extend(frames_until(&host, Duration::from_secs(30), |f| f.iter().any(|f| f.view_x == x || f.free)));
        assert!(seen[n..].iter().all(|f| !f.free), "a free frame while the core is still building");
        assert!(seen[n..].iter().all(drawn), "a blank frame while the core is still building");
    }
    assert_eq!(stage_of(&layout, &params), "building", "the presenter neither built nor dropped the claim");

    super::super::warm::build_core(&gpu, &layout, &params);
    assert_eq!(stage_of(&layout, &params), "ready");
    let after = frames_until(&host, Duration::from_secs(60), |f| f.iter().any(|f| f.free));
    let free = after.iter().find(|f| f.free).unwrap();
    assert!(drawn(free), "the first free frame is drawn");
    host.set_free(false);
}

/// **A shutdown while the core's pipelines are being built joins the build and leaves no
/// thread.** V on a still world makes the presenter claim the build and start it on a
/// thread of its own; the renderer is shut down as soon as that thread is seen running. By
/// the time shutdown returns the build has published (the store no longer says `Building`:
/// it was joined, not left to finish later) and none of the renderer's threads still runs.
#[test]
fn warm_shutdown_during_the_core_build_joins_it_and_leaves_no_thread() {
    let _queues = preview_queues();
    if !gpu_here() {
        return;
    }
    let host = host("shutdown");
    host.show_still(move || Some(candidate(26, 701)), 0, false);
    frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
    let (_gpu, layout, params) = core_inputs(&host);
    assert_eq!(stage_of(&layout, &params), "missing");
    host.set_free(true);
    let deadline = Instant::now() + Duration::from_secs(30);
    let running = loop {
        let state = {
            let threads = host.shared.threads.lock().unwrap();
            threads.iter().find(|t| t.thread().name() == Some("cubarium-hosted-core")).map(|t| !t.is_finished())
        };
        if let Some(running) = state {
            break running;
        }
        assert!(Instant::now() < deadline, "no core build thread within 30 s of V");
        std::thread::yield_now();
    };
    assert!(host.stopper().shutdown(), "the renderer was alive");
    if !running {
        eprintln!("note: the build had finished before shutdown; the join was not exercised");
    }
    let stage = stage_of(&layout, &params);
    assert!(stage == "ready" || stage == "failed", "after shutdown the build is {stage}: it was not joined");
    // Every thread of the renderer holds the shared state until its work returns (the
    // presenter's and each `spawn_on` closure's clone), so one holder left (this `Hosted`)
    // means none of them still runs; and none is left unjoined in the list. (Thread names in
    // /proc are no oracle: the driver's own threads inherit the name of the thread that
    // started them and outlive it.)
    assert_eq!(Arc::strong_count(&host.shared), 1, "a thread of the renderer still holds it after shutdown");
    assert!(host.shared.threads.lock().unwrap().is_empty(), "threads left in the list after shutdown");
    drop(host);
}

/// Was a DEFECT (WARM-TESTS, 2026-10-20; fixed in APP-FRAME: a claim whose build never
/// starts is released, `warm::release_core`): a core build claimed as the renderer shuts
/// down was left `Building` for the rest of the process. `Shared::present` claims the build
/// (`warm::claim_core`) without looking at `quit`, and `presenter_main` hands the job to
/// `spawn_on`, which refuses it once `quit` is set; nothing then builds the key or drops the
/// claim. Every later renderer of that world layout, effect set and plant drawing in the
/// process sees `Building`, so its free camera keeps today's view for ever (V does
/// nothing). Reachable when a shutdown lands during the `present` that claims (a live
/// world's first drawn frame, or V). Here the interleaving is made exact: `quit` is set,
/// then the claim and the job are posted as `present` posts them.
#[test]
fn warm_a_core_claimed_as_the_renderer_shuts_down_is_not_left_building() {
    let _queues = preview_queues();
    if !gpu_here() {
        return;
    }
    let host = host("claim-at-quit");
    host.show_still(move || Some(candidate(28, 702)), 0, false);
    frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
    let (gpu, layout, params) = core_inputs(&host);
    host.shared.quit.store(true, Ordering::SeqCst);
    {
        let _sink = host.shared.sink.lock().unwrap();
        assert!(super::super::warm::claim_core(&layout, &params));
        *host.shared.core_job.lock().unwrap() = Some((gpu, layout.clone(), params));
    }
    host.stopper().shutdown();
    assert_ne!(stage_of(&layout, &params), "building", "the claim outlived the renderer that made it");
}

/// BLANK-START (vesper, 2026-12-05: a world blank past five minutes after a new build, its
/// render core compiling on a cold driver cache): **a world waiting on a render core build that
/// runs at the warm-up's lowered priority sets that build back to the app's priority.** The
/// warm-up lowers its compile threads to nice 19 and its core builds inherit it; the world's
/// presenter then waits on them while the sim's workers fill the CPUs at the app's priority,
/// where a nice-19 thread gets about 1.5 % of a CPU. Here the warm-up's build is stood in for
/// exactly: the core claimed (the store says `Building`, as the warm-up's claim does) and a
/// thread at nice 19 holding it. Once V asks the free camera for that core, the thread is back
/// at the process's own nice within a few seconds. Rejects a presenter that waits on a lowered
/// build as it is (the cause of the blank start) and one that raises only threads it started.
#[cfg(target_os = "linux")]
#[test]
fn warm_a_world_waiting_on_a_lowered_core_build_sets_it_back_to_the_apps_priority() {
    use rustix::process::{getpid, getpriority_process};
    let _queues = preview_queues();
    if !gpu_here() {
        return;
    }
    let base = getpriority_process(Some(getpid())).expect("the process's nice");
    if base >= 19 {
        eprintln!("skipped: the test process already runs at nice {base}");
        return;
    }
    let host = host("lowered");
    host.show_still(move || Some(candidate(24, 703)), 0, false);
    frames_until(&host, Duration::from_secs(60), |f| !f.is_empty());
    let (_gpu, layout, params) = core_inputs(&host);
    assert!(super::super::warm::claim_core(&layout, &params), "nobody else has claimed it");

    let (tid_tx, tid_rx) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let builder = std::thread::Builder::new()
        .name("stand-in-core-warm".into())
        .spawn(move || {
            let me = rustix::thread::gettid();
            rustix::process::setpriority_process(Some(me), 19).expect("lowering is always allowed");
            tid_tx.send(me).unwrap();
            let _ = held.recv();
        })
        .unwrap();
    let tid = tid_rx.recv().unwrap();
    assert_eq!(getpriority_process(Some(tid)), Ok(19), "the stand-in build runs lowered");

    host.set_free(true);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut nice = getpriority_process(Some(tid));
    while nice == Ok(19) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
        nice = getpriority_process(Some(tid));
    }
    release.send(()).unwrap();
    builder.join().unwrap();
    super::super::warm::release_core(&layout, &params);
    host.set_free(false);
    assert_eq!(nice, Ok(base), "the build the world waits on was left at nice 19 (the process runs at {base})");
}

// BLANK-START (independent pass): a waited-on build raised, drawn and noted once; a failure
// noted once with its reason; a build no world waits on left lowered.
#[path = "hosted_warm_indep_tests.rs"]
mod indep;

// LOAD-FAIL and DEV-ROWS (independent pass): the presenter's graphics state while a core
// builds; options set from another thread while free pictures are drawn (GPU).
#[path = "hosted_graphics_indep_tests.rs"]
mod graphics_indep;
