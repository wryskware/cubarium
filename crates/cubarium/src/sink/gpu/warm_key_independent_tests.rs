//! WARM-KEY-TESTS: independent checks of WARM-KEY in the app's stores (`warm.rs`): the app's
//! own warm-up (`start`, on its thread) for a config whose world is a torus, with live worlds
//! opening while it runs; and two hardware sun modes asked for in one frame.
//!
//! Oracles from the stores' rules: one build a key however the warm-up and a world's own
//! claim interleave, and a world opened on a key the warm-up covers finds it ready once the
//! warm-up is done (with no build of its own); one hardware sun build a mode, and every mode
//! built for a core's mesh pipelines kept in the one set the store hands out. Counts and
//! stores are one per process: nextest runs each test in its own
//! (`cargo nextest run -p cubarium --lib --features rtx -E 'test(warm_key_independent)'`).
//! Every wait is bounded by a deadline that does not depend on the machine's speed beyond it.
#![forbid(unsafe_code)]

use super::super::*;
use super::{config, world};
use cubarium_voxel::Config;
use cubarium_voxel::config::Topology;
use std::sync::mpsc;

/// Join `t`, failing after `limit`.
fn join_bounded(t: JoinHandle<()>, limit: Duration, what: &str) {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(t.join().is_ok());
    });
    match rx.recv_timeout(limit) {
        Ok(ok) => assert!(ok, "{what} panicked"),
        Err(_) => panic!("{what} did not finish within {limit:?}"),
    }
}

/// A live world's renderer on `opened` (an offscreen sink, the app's config), its GPU world
/// opened as a live world's is when `fed`.
fn open(opened: &Config, fed: bool) -> super::super::super::VoxelGpuSink<super::super::super::Offscreen> {
    let cfg = config(opened.clone());
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, opened).unwrap();
    let mut sink = super::super::super::VoxelGpuSink::offscreen_with(&cfg, proj, None, super::super::super::OffscreenOptions::default()).expect("a renderer");
    if fed {
        sink.open_feed(&cfg, opened).expect("the GPU world");
    }
    sink
}

/// A panic in the first core leaves the second topology free for a live world.
/// A private layout suffices because the panic precedes shader compilation.
#[test]
fn warm_key_independent_panic_releases_only_the_unstarted_core() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use warm_tests::stage_of;

    let gpu = match shared_gpu() {
        Ok(gpu) => gpu,
        Err(e) => { eprintln!("skipped: no GPU device: {e:#}"); return; }
    };
    let layout = gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("warm-up panic"), entries: &[],
    });
    let p = super::params(&config(world(16, 8, 8, Topology::Ring)));
    let [earlier, other] = live_core_params(&p, false, None);
    let [first, second] = live_core_params(&p, true, Some(true));
    let crash = |batch: &[VoxelParams]| {
        for key in batch {
            assert!(claim_core(&layout, key));
        }
        FAIL_CORE_BUILD.with(|flag| flag.set(true));
        let result = catch_unwind(AssertUnwindSafe(|| warm_cores(&gpu, &layout, batch, &WaterConfig::default())));
        assert!(result.is_err(), "the first build should have panicked");
    };
    crash(&[earlier]);
    assert!(claim_core(&layout, &other));
    crash(&[first, second]);

    assert_eq!(stage_of(&layout, &first), "failed");
    assert_eq!(stage_of(&layout, &second), "missing");
    assert_eq!(stage_of(&layout, &other), "building");
    assert_eq!(stage_of(&layout, &earlier), "failed");
    assert!(claim_core(&layout, &second), "a live world can start its own build");
    release_core(&layout, &second);
    release_core(&layout, &other);
}

/// **The app's warm-up of a torus config, with a fed ring world and a fed torus world opening
/// while it runs, builds each of their render cores once, and both are ready when it is
/// done.** `start` (the app's path, its own thread) on a config whose world is a torus; once
/// its first renderer is compiled (`wait`), each world opens and does what a hosted renderer
/// does with `core_for`'s answer: nothing while it is building or ready, its own build when
/// it is missing. After the warm-up's thread ends: both worlds' cores ready and not claimable
/// again, exactly two core builds in the process (whichever side made each), and with ray
/// queries the app's hardware sun mode ready for both cores, two sets built, none started by
/// asking. Rejects a warm-up that keys only the config's own topology (the ring world's core
/// missing at the end), or the unfed renderer (both missing), one that claims a key late so
/// that a world and the warm-up both build it (three or four builds), and one whose torus core
/// gets no hardware sun.
#[test]
fn warm_key_independent_worlds_opening_during_a_torus_configs_warm_up_build_each_core_once() {
    #[cfg(feature = "rtx")]
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let gpu = match shared_gpu() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            return;
        }
    };
    let base = config(world(16, 8, 8, Topology::Torus));
    let key = "warm-key-independent-torus";
    let cores0 = core_builds();
    #[cfg(feature = "rtx")]
    let suns0 = rtx_builds();
    assert!(start(key.into(), &base, (64, 48)), "the warm-up did not start");
    let deadline = Instant::now() + Duration::from_secs(200);
    wait(key, Pipelines::All, || Instant::now() > deadline);
    assert!(Instant::now() <= deadline, "the warm-up's first renderer took over 200 s");

    let mut seen = Vec::new();
    let mut sinks = Vec::new();
    for opened in [world(24, 8, 12, Topology::Ring), world(16, 8, 16, Topology::Torus)] {
        let sink = open(&opened, true);
        assert!(sink.renderer.params().plants.is_some_and(|m| m.feed_life), "the fixture: a fed world");
        let what = match core_for(&sink.renderer) {
            CoreWarm::Ready(_) => "ready",
            CoreWarm::Building => "building: waits",
            CoreWarm::Failed => panic!("a fed {:?} world's core failed", opened.topology),
            CoreWarm::Missing => {
                let (layout, params) = (sink.renderer.world_layout().clone(), sink.renderer.params());
                if claim_core(&layout, &params) {
                    build_core(&gpu, &layout, &params);
                    "missing: built its own"
                } else {
                    "missing, then claimed by the warm-up"
                }
            }
        };
        seen.push((opened.topology, what));
        sinks.push((opened, sink));
    }
    let thread = THREAD.lock().unwrap_or_else(|e| e.into_inner()).take().expect("the warm-up's thread");
    join_bounded(thread, Duration::from_secs(200), "the warm-up");
    eprintln!("the worlds found their cores: {seen:?}");

    for (opened, sink) in &sinks {
        let what = format!("a fed {:?} world ({seen:?})", opened.topology);
        let CoreWarm::Ready(core) = core_for(&sink.renderer) else { panic!("{what}: its core is not ready after the warm-up") };
        assert!(!claim_core(sink.renderer.world_layout(), &sink.renderer.params()), "{what}: its core could be claimed again");
        #[cfg(feature = "rtx")]
        if gpu.ray_queries() {
            let mode = app_sun_mode().expect("the app traces its sun");
            let builds = rtx_builds();
            assert!(hardware_sun_for(&gpu, core.mesh(), mode, WaterPasses::Screen).is_some(), "{what}: the app's hardware sun is not ready");
            assert_eq!(rtx_builds(), builds, "{what}: asking started a hardware sun build");
        }
        #[cfg(not(feature = "rtx"))]
        let _ = core;
    }
    assert_eq!(core_builds() - cores0, 2, "render core builds for two keys ({seen:?})");
    #[cfg(feature = "rtx")]
    if gpu.ray_queries() {
        assert_eq!(rtx_builds() - suns0, 4, "hardware sun builds for two cores in both modes ({seen:?})");
    }
    drop(sinks);
    quiesce();
}

/// **Two hardware sun modes asked for in the same frame are both kept, each compiled once.**
/// A render core's mesh pipelines that no warm-up covered; the app's mode and the same sun at
/// the other sample count asked for one after the other (each starts a fallback build), and
/// the first asked again (no third build). Once both fallbacks are joined: two builds, and
/// the store hands out, for either mode, one set that holds both. Rejects a store that keeps
/// whichever build finished last (one mode lost, then asked and built again), and a claim keyed
/// without the mode (the second mode never built, or built twice).
#[cfg(feature = "rtx")]
#[test]
fn warm_key_independent_two_modes_asked_in_one_frame_are_both_kept_and_built_once() {
    use cubarium_gpu::wgpu_backend::mesh_core::rtx::MeshSun;
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let gpu = match shared_gpu() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            return;
        }
    };
    if !gpu.ray_queries() {
        eprintln!("skipped: the device has no ray queries");
        return;
    }
    let sink = open(&world(16, 8, 8, Topology::Ring), false);
    let core = CorePipelines::build(&gpu, sink.renderer.world_layout(), &sink.renderer.params()).expect("a render core");
    let mesh = core.mesh().clone();
    let a = app_sun_mode().expect("the app traces its sun");
    let b = RtxMode { multisampled: !a.multisampled, ..a };
    assert!(a.sun != MeshSun::March, "the fixture: the app's mode is traced");
    let builds0 = rtx_builds();
    assert!(hardware_sun_for(&gpu, &mesh, a, WaterPasses::Screen).is_none(), "pipelines before any build");
    assert!(hardware_sun_for(&gpu, &mesh, b, WaterPasses::Screen).is_none(), "the second mode's pipelines before its build");
    let _ = hardware_sun_for(&gpu, &mesh, a, WaterPasses::Screen);
    let threads = std::mem::take(&mut *FALLBACKS.lock().unwrap_or_else(|e| e.into_inner()));
    assert_eq!(threads.len(), 2, "fallback builds started for two modes");
    for t in threads {
        join_bounded(t, Duration::from_secs(200), "a hardware sun fallback");
    }
    assert_eq!(rtx_builds() - builds0, 2, "builds for two modes");
    for asked in [a, b] {
        let p = hardware_sun_for(&gpu, &mesh, asked, WaterPasses::Screen).unwrap_or_else(|| panic!("{asked:?}: no pipelines once both builds are done"));
        assert!(p.has(a) && p.has(b), "{asked:?}: the set handed out holds {:?}, not both modes", p.modes());
    }
    assert_eq!(rtx_builds() - builds0, 2, "asking once both were done started a build");
    assert!(FALLBACKS.lock().unwrap_or_else(|e| e.into_inner()).is_empty(), "asking once both were done started a fallback");
    // A live switch to Today adds just that sample count's two passes.
    let screen = hardware_sun_for(&gpu, &mesh, a, WaterPasses::Screen).unwrap();
    assert!(hardware_sun_for(&gpu, &mesh, a, WaterPasses::Today).is_none());
    assert!(hardware_sun_for(&gpu, &mesh, a, WaterPasses::Screen).is_some(), "screen still ready during a switch");
    let threads = std::mem::take(&mut *FALLBACKS.lock().unwrap_or_else(|e| e.into_inner()));
    assert_eq!(threads.len(), 1, "one background build for the new look");
    for t in threads {
        join_bounded(t, Duration::from_secs(200), "a water fallback");
    }
    let both = hardware_sun_for(&gpu, &mesh, a, WaterPasses::Today).unwrap();
    assert_ne!(screen.serial(), both.serial());
    assert_eq!(both.compiles(), screen.compiles() + 2);
    assert!(both.has_for_water(a, WaterPasses::Both));
    assert!(both.has_for_water(b, WaterPasses::Screen));
    assert!(!both.has_for_water(b, WaterPasses::Today));
    assert_eq!(rtx_builds() - builds0, 3);
    drop(sink);
    quiesce();
}

#[cfg(feature = "rtx")]
#[path = "warm_water_independent_tests.rs"]
mod water;
