//! WARM-KEY: **the render core the warm-up builds is the one a live world of the app opens
//! with.** A live world is fed (RENDER-FEED: its renderer's `take_feed_life` sets the plant
//! pass's `feed_life`, which the core's key carries as `FEED_LIFE`), on a ring or a torus (the
//! save's topology), of any size; the warm-up compiles on a small world of the config's own
//! topology. Oracles: the core key a world's renderer would ask for, worked here by hand from
//! the world's own parameters (`feed_life` set as RF-SWITCH 3 says); and, on a device, the
//! store's own answer for a fed world's renderer after a warm-up, with the builds counted.
//!
//! The build counts are one per process: nextest runs each test in its own
//! (`cargo nextest run -p cubarium --lib -E 'test(warm_key)'`).
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::figure::PlantDraw;
use cubarium_gpu::wgpu_backend::shader::FEED_LIFE;
use cubarium_voxel::Config;
use cubarium_voxel::config::Topology;

// WARM-KEY-TESTS: the independent pass (the app's warm-up on its thread; two modes at once).
#[path = "warm_key_independent_tests.rs"]
mod independent;

/// A lit config drawing plants as models (the app's), on `world`.
fn config(world: Config) -> VoxelConfig {
    let mut cfg = VoxelConfig {
        lighting: crate::voxel::Lighting::Lit,
        px_per_voxel: 4,
        textures: false,
        vine_tiles: false,
        sim: cubarium_session::SimParams { world, ..Default::default() },
        ..VoxelConfig::default()
    };
    cfg.figures.plants = PlantDraw::Models;
    cfg.light.volumetric = false;
    cfg
}

fn world(width: u32, height: u32, depth: u32, topology: Topology) -> Config {
    Config { width, height, depth, topology, ..Config::default() }
}

/// The parameters a renderer for `cfg`'s world is made with (before any GPU world).
fn params(cfg: &VoxelConfig) -> VoxelParams {
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world).unwrap();
    params_of(cfg, proj, true)
}

type Key = ([bool; cubarium_gpu::wgpu_backend::shader::SPEC_IDS], bool, bool);

fn key(p: &VoxelParams) -> Key {
    (CorePipelines::spec_of(p), CorePipelines::plant_models_of(p), p.wrap_z)
}

/// A fed world's key, by hand: its own parameters with the plant pass's `feed_life` set.
fn fed_key(cfg: &VoxelConfig) -> Key {
    let mut p = params(cfg);
    p.plants.as_mut().expect("the fixture draws plants as models").feed_life = true;
    key(&p)
}

/// **The warm-up's keys are a fed ring world's and a fed torus world's**, whatever their size
/// and whichever topology the config's own world has; never the bare renderer's (no
/// `FEED_LIFE`), which no live world asks for. Unfed (a test's `NO_FEED`), the same two
/// topologies without `FEED_LIFE`. Rejects the warm-up's old key (the config's renderer as it
/// is: `FEED_LIFE` off, its own topology only), which every fed world missed.
#[test]
fn warm_key_is_a_fed_worlds_on_a_ring_and_on_a_torus() {
    for own in [Topology::Ring, Topology::Torus] {
        let warm = params(&config(world(64, 32, 16, own)));
        let keys: Vec<Key> = live_core_params(&warm, true, None).iter().map(key).collect();
        assert_ne!(keys[0], keys[1], "{own:?}: one key twice");
        assert_eq!(keys[0].2, own == Topology::Torus, "{own:?}: the config's own topology first");
        for opened in [world(256, 48, 96, Topology::Ring), world(128, 40, 128, Topology::Torus), world(24, 8, 12, Topology::Ring)] {
            let want = fed_key(&config(opened.clone()));
            assert!(want.0[FEED_LIFE] && want.1, "the oracle: a fed world's key carries FEED_LIFE and plant models");
            assert!(keys.contains(&want), "{own:?} warm-up: a fed {}x{}x{} {:?} world's key is not warmed", opened.width, opened.height, opened.depth, opened.topology);
        }
        assert!(!keys.contains(&key(&warm)), "{own:?}: the bare renderer's key (no FEED_LIFE) is warmed");
        let unfed: Vec<Key> = live_core_params(&warm, false, None).iter().map(key).collect();
        assert!(unfed.iter().all(|k| !k.0[FEED_LIFE]), "{own:?}: unfed live worlds' keys carry FEED_LIFE");
        assert_eq!(unfed.iter().map(|k| k.2).collect::<Vec<_>>(), vec![own == Topology::Torus, own != Topology::Torus]);
    }
}

#[test]
fn warm_key_a_waiting_world_changes_only_the_order_of_the_same_two_cores() {
    for own in [Topology::Ring, Topology::Torus] {
        let warm = params(&config(world(64, 32, 16, own)));
        for fed in [false, true] {
            let [first, second] = live_core_params(&warm, fed, None).each_ref().map(key);
            for requested in [false, true] {
                let ordered = live_core_params(&warm, fed, Some(requested)).each_ref().map(key);
                assert_eq!(ordered, if requested == own.wraps_z() { [first, second] } else { [second, first] });
            }
        }
    }
}

/// **A fed world opened after the warm-up builds no render core, and (with ray queries) no
/// hardware sun**: after the warm-up's compile (`compile_now`, the app's `start` on the
/// calling thread), a ring and a torus world of other sizes, each opened as a live world is
/// (an offscreen renderer, then its GPU world: `open_feed`), find their core ready in the
/// store, and the hardware sun's pipelines for the app's mode ready for that core; no build
/// is started by asking. The warm-up itself built exactly two cores (ring and torus) and one
/// hardware sun set each. Rejects a warm-up keyed on the bare renderer (the fed world's core
/// missing), one of the config's topology only (the torus missing), and a hardware sun
/// compiled for a mode the app does not draw only.
#[test]
fn warm_key_a_fed_world_after_the_warm_up_builds_nothing() {
    #[cfg(feature = "rtx")]
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let gpu = match shared_gpu() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            return;
        }
    };
    let base = config(world(16, 8, 8, Topology::Ring));
    let (cores0, at) = (core_builds(), Instant::now());
    #[cfg(feature = "rtx")]
    let suns0 = rtx_builds();
    compile_now(&base, (64, 48)).expect("the warm-up");
    eprintln!("warm-up compiled in {:.0} ms", at.elapsed().as_secs_f64() * 1e3);
    let cores = core_builds();
    assert_eq!(cores - cores0, 2, "the warm-up's render cores: a ring's and a torus's");
    #[cfg(feature = "rtx")]
    let suns = rtx_builds();
    #[cfg(feature = "rtx")]
    if gpu.ray_queries() {
        assert_eq!(suns - suns0, 4, "both sample counts for each of two cores");
    }
    for opened in [world(24, 8, 12, Topology::Ring), world(16, 8, 16, Topology::Torus)] {
        let cfg = config(opened.clone());
        let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &opened).unwrap();
        let mut sink = super::super::VoxelGpuSink::offscreen_with(&cfg, proj, None, super::super::OffscreenOptions::default()).expect("a renderer");
        assert!(Arc::ptr_eq(&sink.gpu, &gpu), "the fixture: the warm-up's device");
        sink.open_feed(&cfg, &opened).expect("the GPU world");
        let what = format!("a fed {:?} world", opened.topology);
        assert!(sink.renderer.params().plants.is_some_and(|m| m.feed_life), "the fixture: {what} owns life");
        let CoreWarm::Ready(core) = core_for(&sink.renderer) else {
            panic!("{what}: its render core is not the warm-up's ({})", match core_for(&sink.renderer) {
                CoreWarm::Building => "building",
                CoreWarm::Missing => "missing",
                CoreWarm::Failed => "failed",
                CoreWarm::Ready(_) => unreachable!(),
            });
        };
        assert!(!claim_core(sink.renderer.world_layout(), &sink.renderer.params()), "{what}: its core could be claimed again");
        #[cfg(feature = "rtx")]
        if gpu.ray_queries() {
            let mode = app_sun_mode().expect("the app traces its sun");
            let p = hardware_sun_for(&gpu, core.mesh(), mode, WaterPasses::Screen).unwrap_or_else(|| panic!("{what}: the app's hardware sun is not the warm-up's"));
            for multisampled in [false, true] {
                let m = RtxMode { multisampled, ..mode };
                assert!(p.has_for_water(m, WaterPasses::Screen));
                assert!(!p.has_for_water(m, WaterPasses::Today), "{what}: compiled unused mirror water");
            }
            assert_eq!(p.compiles(), cubarium_gpu::wgpu_backend::mesh_core::rtx::pipelines_for(2, 0) + 2);
            assert_eq!(rtx_builds(), suns, "{what}: asking started a hardware sun build");
        }
        #[cfg(not(feature = "rtx"))]
        let _ = core;
        assert_eq!(core_builds(), cores, "{what}: a render core build started");
    }
    quiesce();
}
