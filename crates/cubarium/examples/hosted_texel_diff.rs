//! `hosted_texel_diff` (RF-SWITCH 4c, plan §7's diagnostic): **the GPU world's volume against
//! the CPU full pack of the same world and tick.** The saved world runs on the hosted path
//! as the app runs it ([`live`]: session, pack thread, presenter, flip, free camera), paused at
//! `--tick`; once the GPU world has settled its volume is read back
//! ([`Hosted::read_volume`]), and the paused loop's own copy of the world is packed whole on
//! the CPU by a headless fixed renderer. Both are written in `feed_capture`'s texel format:
//! `OUT/cpu.texels`, `OUT/gpu.texels`; `feed_capture --diff-files OUT/cpu.texels
//! OUT/gpu.texels` counts the differences by kind. A diagnostic, never a gate; it needs the
//! render feed (RF-SWITCH), so it builds on that side alone (main's volume is the CPU pack).
//!
//! ```text
//! cargo run --release -p cubarium --features rtx --example hosted_texel_diff -- \
//!     --gpu-target headless --gpu-capture OUT --save DIR [--config config/desktop/terrarium-wide.toml] \
//!     [--tick T] [--settle 20]
//! ```
#[path = "hosted_capture/live.rs"]
mod live;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use clap::Parser;
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::{VoxelConfig, project::Projection};
use cubarium_gpu::voxel::VoxelTexel;
use serde_json::json;

#[derive(Parser)]
struct Args {
    #[arg(long, value_parser = ["headless"], default_value = "headless")]
    gpu_target: String,
    #[arg(long)]
    gpu_capture: PathBuf,
    #[arg(long, default_value = "config/desktop/terrarium-wide.toml")]
    config: PathBuf,
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    tick: Option<u64>,
    /// Seconds of frames before the read-back (the load and compose).
    #[arg(long, default_value_t = 20.0)]
    settle: f64,
}

fn write_texels(path: &Path, dims: [u32; 3], tick: u64, source: &str, bytes: &[u8]) -> Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    serde_json::to_writer(&mut file, &json!({"format": "cubarium-rgba8uint-v1", "dimensions": dims, "tick": tick, "source": source, "order": "(z * height + y) * width + x"}))?;
    file.write_all(b"\n")?;
    file.write_all(bytes)?;
    file.flush()?;
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    let out = &args.gpu_capture;
    ensure!(!out.exists(), "capture directory already exists: {}", out.display());
    let root = std::env::current_dir()?;
    let (world, flora, fauna) = if args.save.join("world.voxel").is_file() {
        let s = cubarium_voxel_sim::saved::load(&args.save, &[]).map_err(anyhow::Error::msg)?;
        (s.world, s.flora, s.fauna)
    } else {
        let s = cubarium_session::store::load_save(&args.save)?;
        (s.world, s.flora, s.fauna)
    };
    std::fs::create_dir_all(out)?;
    let config = root.join(&args.config);
    let mut live = live::Live::open(&config, &root, (320, 180), world, flora, fauna, true)?;
    let tick = live.pause_at(args.tick, Duration::from_secs(1800))?;
    live.run_for(args.settle)?;
    let deadline = Instant::now() + Duration::from_secs(600);
    let (dims, gpu) = loop {
        live.drain();
        let read = live.host.read_volume()?.context("the hosted world is not on the GPU world")?;
        if read.2 && read.1 == Some(tick) {
            break (read.0, read.3);
        }
        ensure!(Instant::now() < deadline, "the GPU world did not settle at tick {tick} (adopted {:?}, settled {})", read.1, read.2);
        std::thread::sleep(Duration::from_millis(50));
    };
    let (w, f, a) = live.copy_world(Duration::from_secs(60))?;
    ensure!(w.tick() == tick, "the copied world is at tick {}, not {tick}", w.tick());
    let stats = live.host.stats();
    live.close();
    // The CPU full pack of the same world: a headless fixed renderer's first pack.
    let mut cfg: VoxelConfig = toml::from_str(&std::fs::read_to_string(&config)?)?;
    cfg.sim.world = w.config().clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::new(&cfg, proj, VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(&cfg), ..VoxelGpuSinkOptions::default() })?;
    ensure!(sink.stage_world(&w, &f, &a), "the fixed renderer refused its first pack");
    let cpu: &[u8] = bytemuck::cast_slice::<VoxelTexel, u8>(sink.cells());
    ensure!(cpu.len() == gpu.len(), "volume sizes differ: CPU {} GPU {}", cpu.len(), gpu.len());
    write_texels(&out.join("cpu.texels"), dims, tick, "CPU full pack (fixed renderer, the paused loop's world)", cpu)?;
    write_texels(&out.join("gpu.texels"), dims, tick, "GPU world volume read-back (hosted)", &gpu)?;
    std::fs::write(out.join("texels.json"), serde_json::to_vec_pretty(&json!({"tick": tick, "dimensions": dims, "stats": format!("{stats:?}")}))?)?;
    println!("hosted_texel_diff: tick {tick}, {:?}: {} and {}", dims, out.join("cpu.texels").display(), out.join("gpu.texels").display());
    Ok(())
}
