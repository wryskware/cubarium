//! WARM-KEY-TESTS: **with the feed off (a test's `NO_FEED`), the warm-up warms the unfed
//! worlds' render cores.** Here, under the hosted renderer, because `NO_FEED` is its own.
//! Oracle: the store's answer for the renderers of worlds opened as live worlds open with the
//! feed off (no GPU world) and on, with the builds counted (one process a test under nextest:
//! `cargo nextest run -p cubarium --lib --features rtx -E 'test(warm_key_unfed)'`).
#![forbid(unsafe_code)]

use super::super::NO_FEED;
use crate::sink::gpu::voxel::warm::{CoreWarm, claim_core, compile_now, core_builds, core_for, quiesce, shared_gpu};
use crate::sink::gpu::voxel::{OffscreenOptions, VoxelGpuSink};
use crate::voxel::VoxelConfig;
use crate::voxel::figure::PlantDraw;
use crate::voxel::project::Projection;
use cubarium_voxel::Config;
use cubarium_voxel::config::Topology;

/// A lit config drawing plants as models (the app's) on a `w`x`h`x`d` world of `topology`.
fn config(w: u32, h: u32, d: u32, topology: Topology) -> VoxelConfig {
    let mut cfg = VoxelConfig {
        lighting: crate::voxel::Lighting::Lit,
        px_per_voxel: 4,
        textures: false,
        vine_tiles: false,
        sim: cubarium_session::SimParams { world: Config { width: w, height: h, depth: d, topology, ..Config::default() }, ..Default::default() },
        ..VoxelConfig::default()
    };
    cfg.figures.plants = PlantDraw::Models;
    cfg.light.volumetric = false;
    cfg
}

fn open(cfg: &VoxelConfig, fed: bool) -> VoxelGpuSink<crate::sink::gpu::voxel::Offscreen> {
    let w = &cfg.sim.world;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, w).unwrap();
    let mut sink = VoxelGpuSink::offscreen_with(cfg, proj, None, OffscreenOptions::default()).expect("a renderer");
    if fed {
        sink.open_feed(cfg, w).expect("the GPU world");
    }
    sink
}

fn stage(w: &CoreWarm) -> &'static str {
    match w {
        CoreWarm::Ready(_) => "ready",
        CoreWarm::Building => "building",
        CoreWarm::Missing => "missing",
        CoreWarm::Failed => "failed",
    }
}

/// The warm-up's compile on this thread with `NO_FEED` set: an unfed ring world and an unfed
/// torus world (other sizes) find their cores ready and build none; a fed world's core is
/// not among them (missing: nothing warmed the fed key). Two builds in all. Rejects a warm-up
/// that ignores the switch (the fed key warmed, the unfed worlds missing) and one that warms
/// one topology only.
#[test]
fn warm_key_unfed_with_the_feed_off_the_warm_up_builds_the_unfed_worlds_cores() {
    #[cfg(feature = "rtx")]
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    if let Err(e) = shared_gpu() {
        eprintln!("skipped: no GPU device: {e:#}");
        return;
    }
    NO_FEED.with(|c| c.set(true));
    let cores0 = core_builds();
    let warmed = compile_now(&config(16, 8, 8, Topology::Ring), (64, 48));
    NO_FEED.with(|c| c.set(false));
    warmed.expect("the warm-up");
    assert_eq!(core_builds() - cores0, 2, "the warm-up's render cores: a ring's and a torus's");
    for cfg in [config(24, 8, 12, Topology::Ring), config(16, 8, 16, Topology::Torus)] {
        let what = format!("an unfed {:?} world", cfg.sim.world.topology);
        let sink = open(&cfg, false);
        assert!(!sink.renderer.params().plants.is_some_and(|m| m.feed_life), "the fixture: {what} does not own life");
        let s = core_for(&sink.renderer);
        assert!(matches!(s, CoreWarm::Ready(_)), "{what}: its core is {}, not the warm-up's", stage(&s));
        assert!(!claim_core(sink.renderer.world_layout(), &sink.renderer.params()), "{what}: its core could be claimed again");
    }
    let fed = open(&config(24, 8, 12, Topology::Ring), true);
    assert!(fed.renderer.params().plants.is_some_and(|m| m.feed_life), "the fixture: a fed world owns life");
    let s = core_for(&fed.renderer);
    assert!(matches!(s, CoreWarm::Missing), "a fed world's core is {} after a warm-up with the feed off", stage(&s));
    assert_eq!(core_builds() - cores0, 2, "opening the worlds built a render core");
    drop(fed);
    quiesce();
}
