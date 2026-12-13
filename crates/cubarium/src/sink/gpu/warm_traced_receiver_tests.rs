//! The first traced picture must already have shaders for the bodies that receive the sun.
//! Use the app's warm worker and a private device so other renderers cannot change the counts.
use std::sync::Arc;

use super::lit;
use super::super::{WaterLook, WaterPasses, build_hardware_sun, claim_hardware_sun, hardware_sun_for, warm_sampling_modes};
use cubarium_gpu::Gpu;
use cubarium_gpu::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
use cubarium_gpu::fine::{FineStyle, LodLook};
use cubarium_gpu::frig::{IDENTITY, bending_cylinder};
use cubarium_gpu::target::Headless;
use cubarium_gpu::voxel::{SLOW_PLANES, VoxelParams, VoxelRenderer, VoxelStaging, VoxelTexel, VoxelTextures, write_upload};
use cubarium_gpu::wgpu_backend::{allow_ray_queries, ray_queries_allowed};
use cubarium_gpu::wgpu_backend::render_core::{
    CoreCamera, CoreLook, CorePipelines, FigureSun, FineInstance, FineLive, FinePlace, FineScene, FineSun,
    LiveArm, LivePipelines, Primary, RenderCore, SunPath,
};

/// An open floor and a one-cube animal, clear of the posed fine model beside it.
fn staged(gpu: &Gpu, p: VoxelParams, floor: &[VoxelTexel]) -> VoxelRenderer {
    let mut r = VoxelRenderer::new(gpu, p, &VoxelTextures::empty(p.s, p.rise)).unwrap();
    assert!(r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    let a = FigureTile {
        first: 0, count: 1, pos: [18.5, 1., 6.5], palette: 0, pose: [0.; 4], bones: None,
        axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]], centre: [0., 0.5, 0.], radius: 1.,
    };
    r.set_figures(FigureFrame {
        figures: vec![FigureInstance { id: 7, a, b: None, weight_b: 0., alpha: 1., highlight: 0. }],
        palette: vec![PaletteEntry { base: [0.8; 3], emit: None }],
        ..Default::default()
    });
    assert!(r.stage([1; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(floor, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.sky.fill(255);
    }));
    Headless::new(gpu, &r).unwrap().draw(gpu, &mut r, ()).unwrap();
    r
}

/// The normal LIVE pipelines and rig upload finish before the traced switch.
fn attach_rig(gpu: &Gpu, r: &VoxelRenderer, core: &mut RenderCore) {
    let unit_m = 0.125;
    let rig = Arc::new(bending_cylinder(0.12, 0.25, 0.06, std::f32::consts::FRAC_PI_2, 24, 0.02));
    let model = cubarium_gpu::fine_skin::model("body", &rig, unit_m, 8, 1).unwrap();
    let pipes = LivePipelines::build(gpu, r.world_layout(), &r.params()).unwrap();
    let arm = LiveArm::build(gpu, &pipes, rig.clone(), unit_m).unwrap();
    let place = FinePlace::Posed { pos: [11., 1., 6.], heading: std::f32::consts::FRAC_PI_2, first: 0, count: 2 };
    core.set_fine(gpu, r, Some(FineScene {
        models: vec![model],
        instances: vec![FineInstance { key: 1, model: 0, place }],
        look: LodLook { fade_s: 0., ..Default::default() },
        level: Some(0),
        live: Some(FineLive { model: 0, rig, unit_m }),
    })).unwrap();
    core.set_fine_poses(vec![IDENTITY; 2]);
    core.set_fine_live_arm(Some(arm));
    core.set_fine_style(FineStyle::Skin);
}

#[test]
fn warmed_traced_receivers_reuse_pipelines_on_first_frame_switch_and_rebind() {
    let previous = ray_queries_allowed();
    allow_ray_queries(true);
    let allowed = ray_queries_allowed();
    let opened = Gpu::open_with_cache_dir(None);
    allow_ray_queries(previous);
    let gpu = match opened {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e:#})");
            return;
        }
    };
    if !allowed || !gpu.adapter.features().contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
        eprintln!("skipped: ray queries disabled or unsupported");
        return;
    }
    assert!(gpu.ray_queries(), "the device did not enable the adapter's ray queries");
    let gpu = Arc::new(gpu);
    let mut p = lit(false);
    p.effects.shadows = true;
    p.sun = [0.6, 0.8, 0.];
    let mut floor = vec![VoxelTexel::default(); (p.width * p.height * p.depth) as usize];
    for z in 0..p.depth {
        for x in 0..p.width {
            floor[VoxelStaging::index(p.width, p.height, x, 0, z)] = VoxelTexel::pack(1, 0, 0., true, 0., 0);
        }
    }
    let first = staged(&gpu, p, &floor);
    let replacement = staged(&gpu, p, &floor);
    let base = CorePipelines::build(&gpu, first.world_layout(), &p).unwrap();
    let mut core = RenderCore::with_pipelines(&gpu, &first, &base).unwrap();
    core.sync_meshes(&gpu, &first, &floor).unwrap();
    core.set_hardware_sun_first_build(0);
    attach_rig(&gpu, &first, &mut core);
    let four = CoreLook {
        sun: SunPath::HardwarePlantMarch, fine_sun: FineSun::Hardware,
        figure_sun: FigureSun::March, life: true, ..CoreLook::four_samples()
    };
    let one = CoreLook { primary: Primary::Mesh { samples: 1 }, ..four };
    let map = CoreLook { sun: SunPath::FILTERED_MAP, ..one };
    let cubes = CoreLook { figure_sun: FigureSun::PerCube, ..one };
    let size = (96, 64);
    let view = CoreCamera::orthographic([15., 1., 6.], 0., 90., 10.).view(size);

    let mode = one.hardware_sun_mode().unwrap();
    // A racing 4x request cannot take the 1x worker's receivers. Only
    // finishing the owner releases them for takeover after a failed build.
    {
        let mut store = super::super::RTX.lock().unwrap();
        let other = four.hardware_sun_mode().unwrap();
        assert!(store.claim_receivers(gpu.id(), base.mesh(), mode));
        assert!(!store.claim_receivers(gpu.id(), base.mesh(), other));
        store.finish(gpu.id(), base.mesh(), other);
        assert!(!store.claim_receivers(gpu.id(), base.mesh(), other));
        store.finish(gpu.id(), base.mesh(), mode);
        assert!(store.claim_receivers(gpu.id(), base.mesh(), other));
        store.finish(gpu.id(), base.mesh(), other);
    }
    warm_sampling_modes(&gpu, base.mesh(), WaterLook::Today);
    let pipelines = hardware_sun_for(&gpu, base.mesh(), mode, one.water_passes()).expect("warmed 1x sun");
    assert_eq!(pipelines.compiles(), cubarium_gpu::wgpu_backend::mesh_core::rtx::pipelines_for(2, 0) + 4);
    assert!(pipelines.has(four.hardware_sun_mode().unwrap()), "warm worker lost the 4x sun");
    let counts = || {
        let c = gpu.device.get_internal_counters().hal;
        (c.render_pipelines.read(), c.compute_pipelines.read(), c.shader_modules.read())
    };
    let warm = counts();
    assert!(warm.0 > 0 && warm.1 > 0, "pipeline counters disabled");
    core.set_hardware_sun(&gpu, pipelines).unwrap();
    let frame = |core: &mut RenderCore, r: &VoxelRenderer, look: CoreLook, expected, when: &str| {
        assert_eq!(core.ready_look(look).sun, look.sun, "{when}: fallback");
        core.render(&gpu, r, &view, look, size).unwrap();
        assert_eq!(core.hardware_sun_drawn(), look.sun == SunPath::HardwarePlantMarch, "{when}: trace");
        assert_eq!(counts(), expected, "{when}: unexpected live (render, compute, shader module) counts");
        let errors = gpu.take_errors();
        assert!(errors.is_empty(), "{when}: {errors:?}");
    };
    frame(&mut core, &first, one, warm, "first traced picture");
    assert!(core.fine_stats().unwrap().entries > 0, "the fine body must draw");
    frame(&mut core, &first, map, warm, "switch to map");
    core.set_fine_style(FineStyle::Live);
    frame(&mut core, &first, four, warm, "return to tracing at 4x");
    assert!(core.fine_stats().unwrap().live > 0, "the LIVE body must draw");

    core.rebind(&gpu, &replacement);
    core.rebuild_bricks(&gpu).unwrap();
    core.sync_meshes(&gpu, &replacement, &floor).unwrap();
    frame(&mut core, &replacement, cubes, warm, "rebind");

    // Hold the screen-water build across one frame. The whole frame marches,
    // then the new passes land without rebuilding the receivers or losing Today.
    let mut screen = one;
    crate::voxel::WaterConfig { look: WaterLook::Weather, ..Default::default() }.apply(&mut screen).unwrap();
    assert_eq!(core.hardware_sun_missing(&screen), Some(mode));
    assert!(claim_hardware_sun(&gpu, base.mesh(), mode, WaterPasses::Screen));
    assert!(hardware_sun_for(&gpu, base.mesh(), mode, screen.water_passes()).is_none());
    core.render(&gpu, &replacement, &view, screen, size).unwrap();
    assert!(!core.hardware_sun_drawn());
    assert_eq!(counts(), warm, "pipeline built on the waiting frame");
    build_hardware_sun(&gpu, base.mesh(), mode, WaterPasses::Screen);
    let grown = hardware_sun_for(&gpu, base.mesh(), mode, screen.water_passes()).unwrap();
    assert!(grown.has_for_water(mode, WaterPasses::Both));
    let after = counts();
    assert_eq!((after.0, after.1), (warm.0, warm.1 + 1), "only one new screen pass");
    core.set_hardware_sun(&gpu, grown).unwrap();
    for look in [screen, one, four] {
        assert_eq!(core.hardware_sun_missing(&look), None);
        core.render(&gpu, &replacement, &view, look, size).unwrap();
        assert!(core.hardware_sun_drawn());
        assert_eq!(counts(), after);
    }

    // Profiling adds one render pipeline per requested figure path. A second
    // sample count, water look or rebind can use those same three pipelines.
    let measured = |extra: isize| (after.0 + extra, after.1, after.2);
    core.set_counting(&gpu, true);
    assert_eq!(counts(), after);
    frame(&mut core, &replacement, four, measured(1), "first counted trace");
    assert!(core.work_counts(&gpu).unwrap().figure_suns > 0, "the animal must query per fragment");
    frame(&mut core, &replacement, screen, measured(1), "counted trace at 1x");
    frame(&mut core, &replacement, cubes, measured(2), "first counted per cube");
    assert!(core.work_counts(&gpu).unwrap().figure_cube_suns > 0, "the animal must query per cube");
    frame(&mut core, &replacement, map, measured(3), "first counted map");
    assert!(core.work_counts(&gpu).unwrap().figure_frags > 0);
    core.rebind(&gpu, &first);
    core.rebuild_bricks(&gpu).unwrap();
    core.sync_meshes(&gpu, &first, &floor).unwrap();
    for look in [one, cubes, map] {
        frame(&mut core, &first, look, measured(3), "counted after rebind");
        assert!(core.work_counts(&gpu).unwrap().figure_frags > 0);
    }
    core.set_counting(&gpu, false);
    for look in [map, cubes, four] {
        frame(&mut core, &first, look, measured(3), "return to ordinary draws");
    }
    assert!(gpu.take_errors().is_empty());
}
