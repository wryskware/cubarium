//! Installed as wrap_capture.rs only inside this package's isolated build slots.
//! Exact saved app cameras, frozen simulation/presentation, headless render core.
use anyhow::{Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{VoxelConfig, cover_px_per_voxel};
use cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, RenderCore, SkyLook, SunPath};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::path::PathBuf;

#[derive(serde::Deserialize)]
struct Camera {
    name: String,
    focus: [f32; 3],
    yaw: f32,
    pitch: f32,
    zoom: f32,
    perspective: bool,
}

fn main() -> Result<()> {
    let _shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() != 6 {
        bail!("probe OUT CONFIG APP_SLOT CAMERAS WIDTH HEIGHT");
    }
    let out = PathBuf::from(&a[0]);
    std::fs::create_dir_all(&out)?;
    let slot = PathBuf::from(&a[2]);
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(slot.join("meta.json"))?)?;
    let tick = meta["tick"]
        .as_u64()
        .ok_or_else(|| anyhow::anyhow!("slot tick"))?;
    let read = |name: String| std::fs::read(slot.join(name));
    let (world, flora, fauna) = cubarium_voxel_sim::saved::decode(
        &read(format!("world-{tick}.voxel"))?,
        &read(format!("flora-{tick}.bin"))?,
        &read(format!("fauna-{tick}.bin"))?,
        &[],
    )
    .map_err(anyhow::Error::msg)?;
    let mut cfg: VoxelConfig =
        toml::Value::Table(std::fs::read_to_string(&a[1])?.parse()?).try_into()?;
    cfg.sim.world = world.config().clone();
    let size = (a[4].parse::<u32>()?, a[5].parse::<u32>()?);
    cfg.px_per_voxel =
        cover_px_per_voxel(cfg.tilt_degrees, cfg.raster_height, &cfg.sim.world, size);
    let sim = Sim::new(world, flora, fauna, SimConfig::with_threads(4), None);
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let proj = Projection::new(
        cfg.tilt_degrees,
        cfg.px_per_voxel,
        cfg.raster_height,
        &cfg.sim.world,
    )?;
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..Default::default()
        },
    )?;
    for _ in 0..2 {
        loop {
            if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
                bail!("pack refused");
            }
            if !sink.light_pending() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        sink.set_clock(sim.world().tick(), 0.0);
        sink.render()?;
    }
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    let mut look = free_cam::traced_four_samples();
    core.set_presentation_seconds(Some(0.0));
    let (gpu, renderer) = sink.renderer_parts();
    core.sync_meshes(gpu, renderer, sink.cells())?;
    if gpu.ray_queries() {
        core.set_hardware_sun(gpu, RtxPipelines::build(gpu, core.mesh_pipelines())?)?;
    } else {
        look.sun = SunPath::March;
    }
    if std::env::var_os("PLANTS4K_UNSPLIT").is_some() {
        core.set_split_plants(false);
    }
    let cameras: Vec<Camera> = serde_json::from_slice(&std::fs::read(&a[3])?)?;
    let mut log = format!(
        "slot {} tick {tick} size {size:?} S {} device {}\n",
        slot.display(),
        cfg.px_per_voxel,
        gpu.name
    );
    for c in cameras {
        let camera = if c.perspective {
            CoreCamera::perspective(c.focus, c.yaw, c.pitch, free_cam::FOV_Y_DEG, c.zoom)
        } else {
            CoreCamera::orthographic(c.focus, c.yaw, c.pitch, c.zoom)
        };
        core.set_sky(SkyLook::for_camera(&camera));
        let view = camera.view(size);
        let mut rgba = Vec::new();
        for _ in 0..3 {
            core.reset_history();
            rgba = core.render(gpu, renderer, &view, look, size)?.0;
        }
        cubarium_gpu::target::write_png(
            &out.join(format!("{}.png", c.name)),
            size.0,
            size.1,
            &rgba,
        )?;
        core.set_counting(gpu, true);
        core.reset_history();
        let (_, times) = core.render(gpu, renderer, &view, look, size)?;
        let n = core.work_counts(gpu)?;
        core.set_counting(gpu, false);
        let capacity = size.0 * size.1;
        let requested = n.plant_texels;
        let old_groups = requested.div_ceil(64);
        let groups = requested.min(capacity).div_ceil(64);
        let rows = groups.div_ceil(65535).max(1);
        let line = format!(
            "{} texel_jobs {requested} capacity {capacity} old_dispatch [{old_groups},1,1] exceeds_limit {} new_dispatch [{},{rows},1] plant_cells {} instances {} shown_pixels {} core_ms {:.3} plant_ms {:.3} plant_vis_ms {:.3}\n",
            c.name,
            old_groups > 65535,
            groups.div_ceil(rows),
            n.life.plant_cells,
            n.life.plant_instances,
            n.plant_shown,
            times.map_or(f64::NAN, |t| t.frame()),
            times.map_or(f64::NAN, |t| t.plants),
            times.map_or(f64::NAN, |t| t.plant_vis),
        );
        eprint!("{line}");
        log.push_str(&line);
    }
    std::fs::write(out.join("counts.txt"), log)?;
    Ok(())
}
