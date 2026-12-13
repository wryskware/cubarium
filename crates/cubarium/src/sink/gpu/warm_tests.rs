//! WARM-TESTS: independent checks of the render core's pipeline store (RCG-WARM, WARM-LIFE):
//! `claim_core`, `build_core`, `core_for`. Oracles from the store's rules: one build per key
//! (world layout, effect switches, plant drawing) however many claim it at once; a failed
//! build is recorded as failed, never handed out and never claimed again; ready pipelines
//! go only to a renderer they fit. GPU tests skip without a device.
//!
//! The store is one per process. nextest runs each test in its own process; under `cargo
//! test` each test still keys on a world layout of its own (layouts made here directly are
//! never shared), except the renderer-keyed one, which no other test in this file builds.
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::plants::PlantMotion;
use cubarium_gpu::voxel::VoxelTextures;

/// Where the store has `layout` and `params`' core pipelines: for tests elsewhere in the
/// crate (the hosted renderer's), which cannot see the store.
pub(crate) fn stage_of(layout: &wgpu::BindGroupLayout, params: &VoxelParams) -> &'static str {
    let key = core_key(layout, params);
    let store = CORE.lock().unwrap_or_else(|e| e.into_inner());
    let ready = store.ready.iter().filter(|p| core_key_of(p) == key).count();
    let building = store.building.iter().filter(|k| **k == key).count();
    let failed = store.failed.iter().filter(|k| **k == key).count();
    match (ready, building, failed) {
        (0, 0, 0) => "missing",
        (1, 0, 0) => "ready",
        (0, 1, 0) => "building",
        (0, 0, 1) => "failed",
        _ => panic!("the store holds the key {ready} ready, {building} building, {failed} failed"),
    }
}

fn warm_name(w: &CoreWarm) -> &'static str {
    match w {
        CoreWarm::Ready(_) => "ready",
        CoreWarm::Building => "building",
        CoreWarm::Missing => "missing",
        CoreWarm::Failed => "failed",
    }
}

fn gpu() -> Option<Arc<Gpu>> {
    match shared_gpu() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device: {e:#}");
            None
        }
    }
}

/// A small lit world's parameters, as the app would make them; plants drawn as models when
/// `plants`.
fn lit(plants: bool) -> VoxelParams {
    let mut cfg = VoxelConfig { lighting: crate::voxel::Lighting::Lit, px_per_voxel: 4, ..VoxelConfig::default() };
    cfg.sim.world.width = 32;
    cfg.sim.world.height = 16;
    cfg.sim.world.depth = 12;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world).unwrap();
    let mut p = params_of(&cfg, proj, true);
    assert!(p.lit, "the fixture: the lit tier");
    p.plants = plants.then(PlantMotion::default);
    p
}

/// A world layout of this test's own (never equal to any other).
fn own_layout(gpu: &Gpu, label: &str) -> wgpu::BindGroupLayout {
    gpu.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries: &[] })
}

/// **One claim wins per key, however many race for it**, and plants drawn as models or
/// not are two keys: sixteen threads released together each claim both keys (half in each
/// order); exactly one claim of each succeeds. Later claims of either, and any claim for
/// the unlit tier (which has no core), are refused.
#[test]
fn warm_one_claim_per_key_among_racing_claimers() {
    let Some(gpu) = gpu() else { return };
    let layout = own_layout(&gpu, "warm-tests race");
    let (bare, models) = (lit(false), lit(true));
    const N: usize = 16;
    let barrier = std::sync::Barrier::new(N);
    let wins: Vec<(bool, bool)> = std::thread::scope(|s| {
        let (barrier, layout) = (&barrier, &layout);
        let racers: Vec<_> = (0..N)
            .map(|i| {
                s.spawn(move || {
                    barrier.wait();
                    if i % 2 == 0 {
                        let b = claim_core(layout, &bare);
                        (b, claim_core(layout, &models))
                    } else {
                        let m = claim_core(layout, &models);
                        (claim_core(layout, &bare), m)
                    }
                })
            })
            .collect();
        racers.into_iter().map(|t| t.join().expect("a claimer panicked")).collect()
    });
    assert_eq!(wins.iter().filter(|w| w.0).count(), 1, "claims won for the bare key: {wins:?}");
    assert_eq!(wins.iter().filter(|w| w.1).count(), 1, "claims won for the plant-model key: {wins:?}");
    assert!(!claim_core(&layout, &bare) && !claim_core(&layout, &models), "a key being built is not claimed again");
    assert_eq!((stage_of(&layout, &bare), stage_of(&layout, &models)), ("building", "building"));
    let unlit = VoxelParams { lit: false, ..bare };
    assert!(!claim_core(&own_layout(&gpu, "warm-tests unlit"), &unlit), "the unlit tier has no core to claim");
}

/// **A failed build is recorded as failed, once, and never claimed or built again.** The
/// core's shader reads the world through group 0, so compiling it against an empty world
/// layout fails validation: a real failure of `CorePipelines::build`.
#[test]
fn warm_a_failed_build_is_failed_never_ready_and_not_claimed_again() {
    let Some(gpu) = gpu() else { return };
    let layout = own_layout(&gpu, "warm-tests empty world");
    let p = lit(false);
    assert!(claim_core(&layout, &p));
    build_core(&gpu, &layout, &p);
    assert_eq!(stage_of(&layout, &p), "failed", "a failed build is recorded failed (not ready, not still building)");
    assert!(!claim_core(&layout, &p), "a failed key is not claimed again (no rebuild every frame)");
    assert_eq!(stage_of(&layout, &p), "failed");
    let _ = gpu.take_errors();
}

/// LOAD-FAIL: **a failed build keeps the renderer's reason, one line, for the player**; a
/// key not built has none. Same real failure as above (an empty world layout).
#[test]
fn warm_a_failed_build_keeps_its_reason_in_one_line() {
    let Some(gpu) = gpu() else { return };
    let layout = own_layout(&gpu, "load-fail empty world");
    let p = lit(false);
    assert_eq!(core_failure_of(&layout, &p), None, "nothing built yet: no reason");
    assert!(claim_core(&layout, &p));
    assert_eq!(core_failure_of(&layout, &p), None, "claimed, not failed: no reason");
    build_core(&gpu, &layout, &p);
    let why = core_failure_of(&layout, &p).expect("a failed build has a reason");
    assert!(!why.trim().is_empty() && !why.contains('\n'), "one non-empty line: {why:?}");
    assert_eq!(core_failure_of(&layout, &lit(true)), None, "another key has no reason");
    let _ = gpu.take_errors();
}

#[test]
fn one_line_takes_the_first_non_empty_line_and_bounds_it() {
    assert_eq!(one_line("\n  shader: bad binding  \nmore"), "shader: bad binding");
    assert_eq!(one_line(""), "no reason given");
    let long = "x".repeat(1000);
    let cut = one_line(&long);
    assert!(cut.chars().count() <= 241 && cut.ends_with('…'), "bounded: {} chars", cut.chars().count());
}

/// **A renderer whose key failed is told `Failed`** (its first free frame then compiles for
/// itself), not `Building` (the free camera would wait for ever) nor `Ready`; the same
/// world drawing plants as models is another key and stays `Missing`. The failure is put
/// in the store as `build_core` records one (no renderer's own world layout makes the
/// core's build fail; the previous test shows `build_core` recording it).
#[test]
fn warm_a_failed_key_is_reported_failed_to_its_renderer_only() {
    let Some(gpu) = gpu() else { return };
    let (pb, pm) = (lit(false), lit(true));
    let bare = VoxelRenderer::new(&gpu, pb, &VoxelTextures::empty(pb.s, pb.rise)).unwrap();
    let models = VoxelRenderer::new(&gpu, pm, &VoxelTextures::empty(pm.s, pm.rise)).unwrap();
    CORE.lock().unwrap().failed.push(core_key(bare.world_layout(), &pb));
    assert_eq!(warm_name(&core_for(&bare)), "failed");
    assert_eq!(warm_name(&core_for(&models)), "missing", "plant drawing is its own key");
}

/// **Ready pipelines go only to a renderer they fit, and plants drawn as models or not
/// are separate keys.** Two renderers of one world on one device (so one world layout),
/// one drawing plants as models: claiming and building the bare one's makes it `Building`
/// then `Ready` (with pipelines that fit it), while the other stays `Missing` throughout
/// and can still be claimed; a third with another effect set is `Missing` too.
#[test]
fn warm_ready_pipelines_go_only_to_the_renderers_they_fit() {
    let Some(gpu) = gpu() else { return };
    let (pb, pm) = (lit(false), lit(true));
    let pe = VoxelParams { effects: cubarium_gpu::sunvis::Effects { shadows: !pb.effects.shadows, ..pb.effects }, ..pb };
    let made = |p: VoxelParams| VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).unwrap();
    let (bare, models, effects) = (made(pb), made(pm), made(pe));
    assert!(bare.world_layout() == models.world_layout(), "the fixture: one world layout on the device");
    let names = || [&bare, &models, &effects].map(|r| warm_name(&core_for(r)));
    assert_eq!(names(), ["missing"; 3]);

    assert!(claim_core(bare.world_layout(), &pb));
    assert_eq!(names(), ["building", "missing", "missing"]);
    build_core(&gpu, bare.world_layout(), &pb);
    match core_for(&bare) {
        CoreWarm::Ready(p) => assert!(p.fits(&bare) && !p.plant_models(), "the ready pipelines fit the bare renderer"),
        other => panic!("the bare renderer's core is {}", warm_name(&other)),
    }
    assert_eq!(names()[1..], ["missing", "missing"], "ready pipelines are handed to no renderer they do not fit");
    assert!(claim_core(models.world_layout(), &pm), "the plant-model key is still free to claim");
    assert!(!claim_core(bare.world_layout(), &pb), "a ready key is not claimed again");
    let errors = gpu.take_errors();
    assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
}

// ASTRA-RENDER-TESTS-1: R1, the fallback warm-ups owned by stop (independent pass).
#[path = "warm_astra_tests.rs"]
mod astra_tests;

#[cfg(all(feature = "rtx", feature = "gpu-counters"))]
#[path = "warm_traced_receiver_tests.rs"]
mod traced_receivers;

#[cfg(feature = "rtx")]
#[test]
fn configured_water_matches_the_traced_frame_for_every_look() {
    use cubarium_gpu::wgpu_backend::render_core::CoreLook;
    for look in [WaterLook::Today, WaterLook::Weather, WaterLook::Calm, WaterLook::Lake, WaterLook::Lively] {
        let mut frame = CoreLook::four_samples();
        crate::voxel::WaterConfig { look, ..Default::default() }.apply(&mut frame).unwrap();
        assert_eq!(water_passes(look), frame.water_passes(), "{look:?}");
        if look == WaterLook::Weather {
            frame.water_screen = None;
            assert_eq!(frame.water_passes(), WaterPasses::Screen, "weather alone selects the screen pass");
        }
    }
}

// Publish the same base pipelines the worker hands off, with both sun builds
// held between frames. The caller advances each build explicitly.
#[cfg(feature = "rtx")]
pub(crate) fn with_suns_pending<'a>(gpu: &'a Gpu, renderer: &VoxelRenderer) -> (CorePipelines, impl FnOnce() + use<'a>) {
    let base = CorePipelines::build_base(gpu, renderer.world_layout(), &renderer.params()).unwrap();
    let mode = app_sun_mode().unwrap();
    assert!(claim_hardware_sun(gpu, base.mesh(), mode, WaterPasses::Screen));
    CORE.lock().unwrap().ready.push(base.clone());
    let mesh = base.mesh().clone();
    (base, move || build_hardware_sun(gpu, &mesh, mode, WaterPasses::Screen))
}
