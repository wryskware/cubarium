//! ASTRA-RENDER-TESTS-1: independent checks of ASTRA-RENDER-FIX-1's R1, the hardware sun's
//! fallback warm-up owned by `warm::stop` (`warm.rs`: `spawn_fallback`, `stop_then`,
//! `hardware_sun_for`). Oracles from the shutdown contract: stop joins every fallback it
//! admitted before the stores are cleared and admits none after; a fallback that cannot start
//! (no thread, or stop has begun) leaves its claim failed, never building, and is not tried
//! again, and the sun stays marched (`hardware_sun_for` gives nothing).
//!
//! Stop racing an admission mid-way is not covered: a bounded race of admitters against stop
//! did not catch a mutant that reads `STOPPING` outside the list's lock (the window is a few
//! instructions), so it was dropped; pinning it needs a hook between the check and the spawn.
//!
//! `STOPPING`, `FALLBACKS` and the stores are one per process: nextest runs each test in its
//! own process (`cargo nextest run -p cubarium --features rtx warm_tests::astra_tests`). The GPU tests need
//! the `rtx` feature and a device with ray queries, and skip without them.
#![forbid(unsafe_code)]

#[cfg(feature = "rtx")]
mod hardware {
    use super::super::super::*;

    /// `(building, failed, ready)` entries the store holds for `mesh` on `gpu`.
    fn rtx_stage(gpu: &Gpu, mesh: &MeshPipelines) -> (usize, usize, usize) {
        let store = RTX.lock().unwrap_or_else(|e| e.into_inner());
        let fits = |k: &RtxKey| k.0 == gpu.id() && k.1.same(mesh);
        (store.building.iter().filter(|k| fits(k)).count(), store.failed.iter().filter(|(k, _)| fits(k)).count(),
            store.ready.iter().filter(|p| p.fits(gpu, mesh)).count())
    }

    /// A device with ray queries and the mesh pipelines of a render core on it, made by a
    /// small lit offscreen sink's first free frame (the sun marched: nothing asks for the
    /// hardware sun's pipelines here). `None`: skip.
    fn rig() -> Option<(Arc<Gpu>, MeshPipelines, impl Sized)> {
        use crate::sink::gpu::voxel::hosted::free_cam;
        use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, SunPath};
        use cubarium_voxel::{Command, Config, Material, World};
        cubarium_gpu::wgpu_backend::allow_ray_queries(true);
        let queues = crate::sink::gpu::light::preview_queues();
        let c = Config { width: 16, height: 8, depth: 8, ..Config::default() };
        let mut cfg = VoxelConfig {
            px_per_voxel: 4,
            textures: false,
            vine_tiles: false,
            lighting: crate::voxel::Lighting::Lit,
            sim: cubarium_session::SimParams { world: c.clone(), ..Default::default() },
            ..VoxelConfig::default()
        };
        cfg.light.volumetric = false;
        let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &c).unwrap();
        let mut sink = match crate::sink::gpu::voxel::VoxelGpuSink::offscreen_with(&cfg, proj, None, crate::sink::gpu::voxel::OffscreenOptions::default()) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("skipped: no GPU device: {e:#}");
                return None;
            }
        };
        if !sink.gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return None;
        }
        let mut world = World::empty(c.clone());
        for z in 0..c.depth {
            for x in 0..c.width {
                world.apply(Command::SetMaterial { x: i64::from(x), y: 0, z, material: Material::Bedrock });
            }
        }
        let (flora, fauna) = (cubarium_voxel_flora::Flora::new(Default::default()), cubarium_voxel_fauna::Fauna::new(Default::default()));
        let deadline = Instant::now() + Duration::from_secs(60);
        while !(sink.stage_world(&world, &flora, &fauna) && !sink.light_pending()) {
            assert!(Instant::now() < deadline, "the world was never staged");
            sink.wait_sky(Duration::from_millis(20));
        }
        let look = CoreLook { sun: SunPath::March, ..CoreLook::four_samples() };
        let cam = CoreCamera::perspective([8.0, 3.0, 4.0], 20.0, 35.0, free_cam::FOV_Y_DEG, 20.0);
        sink.free_frame(&cam.view((32, 24)), look, (32, 24), true).expect("a free frame");
        let mesh = sink.core.as_ref().expect("the free frame's core").0.mesh_pipelines().clone();
        Some((sink.gpu.clone(), mesh, (sink, queues)))
    }

    /// **A fallback whose thread cannot start leaves its claim failed, not building, and is
    /// not tried again; the sun stays marched.** With thread starts failing, the first ask
    /// gives no pipelines and leaves the key failed (one entry, none building). With threads
    /// starting again, three more asks give nothing, start no thread and add no entry. Rejects
    /// a claim left building forever, and one released (not failed) so every frame retries.
    #[test]
    fn a_fallback_whose_thread_cannot_start_leaves_its_claim_failed_and_is_not_tried_again() {
        let Some((gpu, mesh, _keep)) = rig() else { return };
        assert_eq!(rtx_stage(&gpu, &mesh), (0, 0, 0), "the fixture: a key nobody has built");
        FAIL_FALLBACK_SPAWN.store(true, Ordering::SeqCst);
        assert!(hardware_sun_for(&gpu, &mesh, app_sun_mode().unwrap(), WaterPasses::Screen).is_none(), "no thread, yet pipelines");
        FAIL_FALLBACK_SPAWN.store(false, Ordering::SeqCst);
        assert_eq!(rtx_stage(&gpu, &mesh), (0, 1, 0), "after a failed start: (building, failed, ready)");
        for frame in 0..3 {
            assert!(hardware_sun_for(&gpu, &mesh, app_sun_mode().unwrap(), WaterPasses::Screen).is_none(), "frame {frame}: pipelines after a failed start");
            assert!(FALLBACKS.lock().unwrap().is_empty(), "frame {frame}: a failed start was tried again");
        }
        assert_eq!(rtx_stage(&gpu, &mesh), (0, 1, 0), "the failed key changed when asked again");
    }

    /// **A fallback asked for after stop is refused: its claim is failed, no thread runs, and
    /// asking again changes nothing.** Rejects admission after stop (a thread refilling the
    /// stores stop just cleared) and a refusal that leaves the key building.
    #[test]
    fn a_fallback_asked_for_after_stop_is_refused_and_leaves_its_claim_failed() {
        let Some((gpu, mesh, _keep)) = rig() else { return };
        stop();
        assert_eq!(rtx_stage(&gpu, &mesh), (0, 0, 0), "the fixture: the stores cleared");
        for frame in 0..3 {
            assert!(hardware_sun_for(&gpu, &mesh, app_sun_mode().unwrap(), WaterPasses::Screen).is_none(), "frame {frame}: pipelines after stop");
            assert!(FALLBACKS.lock().unwrap().is_empty(), "frame {frame}: a fallback admitted after stop");
            assert_eq!(rtx_stage(&gpu, &mesh), (0, 1, 0), "frame {frame}: after stop the key is failed once, never building");
        }
        STOPPING.store(false, Ordering::SeqCst);
    }
}
