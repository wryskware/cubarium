//! Drive the app's frame input path over a real pool. Run in a nextest process
//! of its own, as the fallback queue and injected thread failure are global.
use super::{config, join_bounded, world};
use crate::sink::gpu::voxel::{mesh_frame_inputs, warm::*};
use crate::voxel::{WaterConfig, WaterLook};
use cubarium_gpu::target::Headless;
use cubarium_gpu::voxel::{PART_NONE, SLOW_PLANES, VoxelStaging, VoxelTexel, VoxelTextures, write_upload};
use cubarium_gpu::wgpu_backend::{allow_ray_queries, ray_queries_allowed};
use cubarium_gpu::wgpu_backend::mesh_core::rtx::pipelines_for;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, Primary, RenderCore, SunPath};
use cubarium_voxel::config::Topology;

fn traced(samples: u32, look: WaterLook) -> CoreLook {
    let mut frame = CoreLook {
        primary: Primary::Mesh { samples },
        sun: SunPath::HardwarePlantMarch,
        water: true,
        ..CoreLook::four_samples()
    };
    WaterConfig { look, ..Default::default() }.apply(&mut frame).unwrap();
    frame
}

#[test]
fn screen_water_survives_a_failed_single_sample_mirror_and_a_live_four_sample_switch() {
    let previous = ray_queries_allowed();
    allow_ray_queries(true);
    let opened = Gpu::open_with_cache_dir(None);
    allow_ray_queries(previous);
    let gpu = match opened {
        Ok(gpu) if gpu.ray_queries() => Arc::new(gpu),
        Ok(_) => {
            eprintln!("skipped: ray queries unavailable");
            return;
        }
        Err(e) => {
            eprintln!("skipped: no GPU device ({e:#})");
            return;
        }
    };

    let mut p = super::super::params(&config(world(16, 8, 8, Topology::Ring)));
    p.plants = None;
    p.sun = [0.6, 0.8, 0.];
    p.effects.shadows = true;
    p.effects.reflections = true;
    p.reflect_gain = 1.;
    p.reflect_cells = 8;
    let mut pool = vec![VoxelTexel::default(); (p.width * p.height * p.depth) as usize];
    for z in 0..p.depth {
        for x in 0..p.width {
            let at = |y| VoxelStaging::index(p.width, p.height, x, y, z);
            pool[at(0)] = VoxelTexel::pack(1, PART_NONE, 0., true, 0., 0);
            pool[at(1)] = VoxelTexel::pack(0, PART_NONE, 1., false, 0., 0);
        }
    }
    let staged = || {
        let mut r = VoxelRenderer::new(&gpu, p, &VoxelTextures::empty(p.s, p.rise)).unwrap();
        r.set_water_visible(true);
        assert!(r.stage([1; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(&pool, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
            st.sky.fill(255);
        }));
        Headless::new(&gpu, &r).unwrap().draw(&gpu, &mut r, ()).unwrap();
        r
    };
    let first = staged();
    let replacement = staged();
    let base = CorePipelines::build(&gpu, first.world_layout(), &p).unwrap();
    let mut core = RenderCore::with_pipelines(&gpu, &first, &base).unwrap();
    core.set_hardware_sun_first_build(0);
    core.set_counting(&gpu, true);
    let one = traced(1, WaterLook::Today);
    let four = traced(4, WaterLook::Today);
    let single = one.hardware_sun_mode().unwrap();
    let multi = four.hardware_sun_mode().unwrap();

    // Failure belongs only to this look at this sample count. Even on the
    // same mesh the 1x screen warm-up and 4x mirror request must still work.
    FAIL_FALLBACK_SPAWN.store(true, Ordering::SeqCst);
    let failed = hardware_sun_for(&gpu, base.mesh(), single, WaterPasses::Today);
    FAIL_FALLBACK_SPAWN.store(false, Ordering::SeqCst);
    assert!(failed.is_none());
    let before = rtx_builds();
    warm_sampling_modes(&gpu, base.mesh(), WaterLook::Lake);
    let initial = hardware_sun_for(&gpu, base.mesh(), single, WaterPasses::Screen).unwrap();
    assert_eq!(initial.compiles(), pipelines_for(2, 0) + 2);
    for mode in [single, multi] {
        assert!(initial.has_for_water(mode, WaterPasses::Screen));
        assert!(!initial.has_for_water(mode, WaterPasses::Today));
    }

    let size = (64, 48);
    let view = CoreCamera::orthographic([8., 2., 4.], 0., 55., 6.).view(size);
    let draw = |core: &mut RenderCore, r: &VoxelRenderer, look: CoreLook, traced: bool| {
        mesh_frame_inputs(core, &gpu, r, &pool, look).unwrap();
        core.render(&gpu, r, &view, look, size).unwrap();
        assert_eq!(core.hardware_sun_drawn(), traced, "{:?} {:?}", look.primary, look.sun);
        let errors = gpu.take_errors();
        assert!(errors.is_empty(), "{errors:?}");
    };
    draw(&mut core, &first, traced(1, WaterLook::Weather), true);
    draw(&mut core, &first, traced(4, WaterLook::Calm), true);
    draw(&mut core, &first, CoreLook { sun: SunPath::FILTERED_MAP, ..four }, false);
    draw(&mut core, &first, one, false);
    assert!(FALLBACKS.lock().unwrap().is_empty(), "map or failed look started a build");

    // The first request draws a marched frame even if the worker finishes
    // during submission. Select screen water again before collecting Today.
    draw(&mut core, &first, four, false);
    let waiting = core.work_counts(&gpu).unwrap().water;
    assert!(waiting.pixels > 0, "waiting for the mirror passes hid the pool");
    assert_eq!(waiting.tlas + waiting.x_tlas, 0, "the waiting frame must march");
    draw(&mut core, &first, traced(4, WaterLook::Lively), true);
    core.rebind(&gpu, &replacement);
    core.rebuild_bricks(&gpu).unwrap();
    drop(first);
    let threads = std::mem::take(&mut *FALLBACKS.lock().unwrap());
    assert_eq!(threads.len(), 1);
    for t in threads {
        join_bounded(t, Duration::from_secs(200), "the 4x mirror passes");
    }

    draw(&mut core, &replacement, four, true);
    let water = core.work_counts(&gpu).unwrap().water;
    assert!(water.tlas + water.x_tlas > 0, "the pool traced no mirror rays");
    draw(&mut core, &replacement, traced(1, WaterLook::Lake), true);
    draw(&mut core, &replacement, one, false);
    draw(&mut core, &replacement, traced(4, WaterLook::Weather), true);
    draw(&mut core, &replacement, four, true);
    assert_eq!(rtx_builds() - before, 3, "two screen builds and one mirror addition");
    assert!(FALLBACKS.lock().unwrap().is_empty(), "a cached or failed look was queued again");
}
