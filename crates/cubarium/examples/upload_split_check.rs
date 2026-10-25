//! UPLOAD-SPLIT check: loads a saved world into today's walk on the default device,
//! renders it (a full upload, then change-only frames after sim ticks) and writes each
//! raster as raw RGBA so two runs can be compared byte for byte.
//!
//! `upload_split_check CONFIG SAVE OUT [--segment BYTES] [--ticks N]`
//! `--segment` caps each upload buffer smaller than the device's limit, so a small world
//! takes the split path too. Headless; never opens a window.
#![forbid(unsafe_code)]
use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::project::Projection;
use cubarium_voxel_sim::{Sim, SimConfig};
use std::path::PathBuf;
use std::time::Instant;

fn stage(sink: &mut VoxelGpuSink, sim: &Sim) -> Result<()> {
    for _ in 0..2000 {
        if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !sink.light_pending() {
            sink.set_clock(sim.world().tick(), 0.0);
            return sink.render();
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    bail!("light still pending after 10 s")
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 3 {
        bail!("upload_split_check CONFIG SAVE OUT [--segment BYTES] [--ticks N]");
    }
    let flag = |name: &str| a.iter().position(|s| s == name).and_then(|i| a.get(i + 1));
    if let Some(b) = flag("--segment") {
        cubarium_gpu::wgpu_backend::voxel::set_upload_segment_cap(b.parse()?);
    }
    let ticks: u32 = flag("--ticks").map(|s| s.parse()).transpose()?.unwrap_or(3);
    let out = PathBuf::from(&a[2]);
    std::fs::create_dir_all(&out)?;
    let text = std::fs::read_to_string(&a[0]).with_context(|| a[0].clone())?;
    let cfg: VoxelConfig = toml::Value::Table(text.parse()?).try_into()?;
    let t0 = Instant::now();
    let s = cubarium_voxel_sim::saved::load(std::path::Path::new(&a[1]), &[])
        .map_err(anyhow::Error::msg)?;
    let mut sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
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
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    let p = sink.params();
    let (gpu, r) = sink.renderer_parts();
    let lim = gpu.device.limits();
    eprintln!(
        "world {}x{}x{}, raster {}x{}, device {} max_buffer_size {} MiB, upload segments {} (load {:.1} s)",
        p.width,
        p.height,
        p.depth,
        p.raster_w,
        p.raster_h,
        gpu.name,
        lim.max_buffer_size >> 20,
        r.upload_segments(),
        t0.elapsed().as_secs_f64()
    );
    for i in 0..=ticks {
        if i > 0 {
            sim.step();
        }
        stage(&mut sink, &sim)?;
        let rgba = sink.read_raster()?;
        let path = out.join(format!("walk-{i}.rgba"));
        std::fs::write(&path, &rgba)?;
        eprintln!(
            "frame {i}: tick {} -> {} ({} bytes)",
            sim.world().tick(),
            path.display(),
            rgba.len()
        );
    }
    Ok(())
}
