//! EXIT-JOIN: draw one tiny hardware-sun frame and return while its fallback warms.
//! Run only through labd on a ray-query device; no assets, simulation steps or windows.

use anyhow::{Result, ensure};
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{OffscreenOptions, SkyBake, VoxelGpuSink};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, SunPath};
use cubarium_voxel::{Command, Config, Material, World};

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let world_config = Config { width: 16, height: 8, depth: 8, ..Config::default() };
    let mut cfg = VoxelConfig {
        px_per_voxel: 4,
        textures: false,
        vine_tiles: false,
        lighting: Lighting::Lit,
        sim: cubarium_session::SimParams { world: world_config.clone(), ..Default::default() },
        ..VoxelConfig::default()
    };
    cfg.light.volumetric = false;
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &world_config)?;
    let options = OffscreenOptions { sky: SkyBake::Never, ..Default::default() };
    let mut sink = VoxelGpuSink::offscreen_with(&cfg, proj, None, options)?;
    ensure!(sink.renderer_parts().0.ray_queries(), "the probe needs hardware ray queries");
    let mut world = World::empty(world_config.clone());
    for z in 0..world_config.depth {
        for x in 0..world_config.width {
            world.apply(Command::SetMaterial { x: i64::from(x), y: 0, z, material: Material::Bedrock });
        }
    }
    let flora = cubarium_voxel_flora::Flora::new(Default::default());
    let fauna = cubarium_voxel_fauna::Fauna::new(Default::default());
    ensure!(sink.stage_world(&world, &flora, &fauna), "the first pack was refused");
    let size = (160, 90);
    let cam = CoreCamera::perspective([8.0, 3.0, 4.0], 20.0, 35.0, free_cam::FOV_Y_DEG, 20.0);
    let look = free_cam::app_look();
    ensure!(look.sun == SunPath::Hardware, "the probe must request the hardware sun");
    sink.free_frame(&cam.view(size), look, size, true)?;
    let fallback_threads = std::fs::read_dir("/proc/self/task")?
        .filter_map(Result::ok)
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("comm")).ok())
        .filter(|name| name.starts_with("cubarium-rtx"))
        .count();
    eprintln!("warm_exit_probe: returning after one frame; fallback_threads={fallback_threads}");
    Ok(())
}
