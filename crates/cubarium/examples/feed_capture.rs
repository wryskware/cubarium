//! Headless saved-world capture, using render_core_capture/rtx_app_capture's staging
//! and the app's CoreLook::four_samples(). No window, surface, or alternate renderer is created.
//! Build a copy of this example against each comparison revision.
//!
//! --texel-diff writes gpu.texels (actual rgba8uint volume readback) and a
//! diagnostic gpu-vs-cpu.json against the full CPU pack of the same world/tick.
//! --diff-files A B reports counts and the first --first differences without a GPU.
//! Differences never change the exit status; invalid inputs/I/O errors do.
//! The fixed-world staging seam here must follow any future resident-feed wiring;
//! this example does not drive the hosted simulation's asynchronous hand-over.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use clap::Parser;
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::{VoxelConfig, project::Projection};
use cubarium_gpu::voxel::VoxelTexel;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, RenderCore, SunPath};
use cubarium_voxel_sim::{Sim, SimConfig};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Parser)]
#[command(about = "Headless app-look stills/orbits and diagnostic volume texels")]
struct Args {
    #[arg(long, value_parser = ["headless"], default_value = "headless")]
    gpu_target: String,
    #[arg(long)]
    gpu_capture: Option<PathBuf>,
    #[arg(long, default_value = "config/desktop/terrarium-wide.toml")]
    config: PathBuf,
    #[arg(long)]
    save: Option<PathBuf>,
    /// Absolute world tick; defaults to the tick already in the save. No rewind.
    #[arg(long)]
    tick: Option<u64>,
    #[arg(long, value_delimiter = ',', default_value = "near,far,low,cave")]
    cameras: Vec<String>,
    /// JSON map: name -> {focus:[x,y,z], yaw_deg, pitch_deg, across,
    /// perspective:false, slice:null}. Units are voxels/degrees. A cave uses the
    /// saved day/night; supply a night save. Explicit foci select the forest/cave.
    #[arg(long)]
    camera_file: Option<PathBuf>,
    #[arg(long, default_value_t = 1280)]
    width: u32,
    #[arg(long, default_value_t = 720)]
    height: u32,
    /// Number of orbit frames; the simulation stays paused at --tick.
    #[arg(long, default_value_t = 1)]
    frames: u32,
    #[arg(long, default_value_t = 30)]
    fps: u32,
    #[arg(long, default_value_t = 120.0)]
    orbit_degrees: f32,
    #[arg(long, default_value_t = 4)]
    threads: usize,
    #[arg(long)]
    texel_diff: bool,
    #[arg(long, num_args = 2)]
    diff_files: Vec<PathBuf>,
    #[arg(long, default_value_t = 20)]
    first: usize,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Camera {
    focus: [f32; 3],
    yaw_deg: f32,
    pitch_deg: f32,
    across: f32,
    #[serde(default)]
    perspective: bool,
    #[serde(default)]
    slice: Option<i32>,
}

impl Camera {
    fn view(&self, size: (u32, u32), turn: f32) -> CoreCamera {
        let mut c = if self.perspective {
            CoreCamera::framing(
                self.focus,
                self.yaw_deg + turn,
                self.pitch_deg,
                35.0,
                self.across,
                size,
            )
        } else {
            CoreCamera::orthographic(
                self.focus,
                self.yaw_deg + turn,
                self.pitch_deg,
                self.across * size.1 as f32 / size.0 as f32,
            )
        };
        c.set_slice(self.slice);
        c
    }
}

fn cameras(args: &Args, dims: [u32; 3]) -> Result<BTreeMap<String, Camera>> {
    let [w, h, d] = dims.map(|v| v as f32);
    let focus = [w * 0.5, h * 0.25, d * 0.5];
    let near = Camera {
        focus,
        yaw_deg: 30.0,
        pitch_deg: 35.0,
        across: w.min(d).max(24.0),
        perspective: false,
        slice: None,
    };
    let mut all = BTreeMap::from([
        ("near".into(), near.clone()),
        (
            "far".into(),
            Camera {
                across: w.max(d) * 1.25,
                ..near.clone()
            },
        ),
        (
            "low".into(),
            Camera {
                pitch_deg: 10.0,
                perspective: true,
                ..near.clone()
            },
        ),
        (
            "cave".into(),
            Camera {
                focus: [focus[0], h * 0.125, focus[2]],
                across: 32.0,
                pitch_deg: 15.0,
                perspective: true,
                ..near
            },
        ),
    ]);
    if let Some(path) = &args.camera_file {
        all.extend(serde_json::from_reader::<_, BTreeMap<String, Camera>>(
            std::fs::File::open(path)?,
        )?);
    }
    let mut selected = BTreeMap::new();
    for name in &args.cameras {
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)),
            "invalid camera name {name:?}"
        );
        let c = all
            .get(name)
            .with_context(|| format!("unknown camera {name:?}"))?
            .clone();
        ensure!(
            c.across.is_finite()
                && c.across > 0.0
                && c.yaw_deg.is_finite()
                && c.pitch_deg.is_finite()
                && c.focus.iter().all(|v| v.is_finite()),
            "invalid camera {name}"
        );
        ensure!(
            selected.insert(name.clone(), c).is_none(),
            "duplicate camera {name}"
        );
    }
    ensure!(!selected.is_empty(), "no cameras selected");
    Ok(selected)
}

/// Same bounded lighting/staging path as the existing headless capture examples.
fn stage(sink: &mut VoxelGpuSink, sim: &Sim) -> Result<()> {
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        ensure!(
            sink.stage_world(sim.world(), sim.flora(), sim.fauna()),
            "renderer refused a pack"
        );
        if !sink.light_pending() {
            break;
        }
        ensure!(
            std::time::Instant::now() < deadline,
            "capture lighting did not finish in 120 seconds"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    sink.set_clock(sim.world().tick(), 0.0);
    sink.render()
}

/// The existing GPU tests' read_raw, specialised to the rgba8uint voxel volume.
fn read_volume(sink: &VoxelGpuSink) -> Result<Vec<u8>> {
    let (gpu, renderer) = sink.renderer_parts();
    let texture = renderer.volume_view().texture();
    let size = texture.size();
    ensure!(
        texture.format() == wgpu::TextureFormat::Rgba8Uint,
        "expected rgba8uint volume"
    );
    let row = (size.width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("feed capture texels"),
        size: u64::from(row) * u64::from(size.height) * u64::from(size.depth_or_array_layers),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("feed capture texels");
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(size.height),
            },
        },
        size,
    );
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    let (tx, rx) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = tx.send(result);
    });
    gpu.device.poll(wgpu::PollType::Wait {
        submission_index: Some(submission),
        timeout: Some(Duration::from_secs(30)),
    })?;
    rx.recv_timeout(Duration::from_secs(1))??;
    let bytes = slice.get_mapped_range()?;
    let mut out = Vec::with_capacity(
        size.width as usize * size.height as usize * size.depth_or_array_layers as usize * 4,
    );
    for padded in bytes.chunks_exact(row as usize) {
        out.extend_from_slice(&padded[..size.width as usize * 4]);
    }
    drop(bytes);
    buffer.unmap();
    Ok(out)
}

fn write_texels(path: &Path, dims: [u32; 3], tick: u64, source: &str, bytes: &[u8]) -> Result<()> {
    let mut file = BufWriter::new(std::fs::File::create(path)?);
    serde_json::to_writer(
        &mut file,
        &json!({"format":"cubarium-rgba8uint-v1", "dimensions":dims,
                                          "tick":tick, "source":source, "order":"(z * height + y) * width + x"}),
    )?;
    file.write_all(b"\n")?;
    file.write_all(bytes)?;
    file.flush()?;
    Ok(())
}

fn read_texels(path: &Path) -> Result<(Value, Vec<u8>)> {
    let mut file = BufReader::new(std::fs::File::open(path)?);
    let mut line = String::new();
    file.read_line(&mut line)?;
    let meta: Value = serde_json::from_str(&line)?;
    ensure!(
        meta["format"] == "cubarium-rgba8uint-v1",
        "unknown texel format"
    );
    let dims: [u32; 3] = serde_json::from_value(meta["dimensions"].clone())?;
    let count = dims
        .iter()
        .try_fold(4usize, |n, &d| n.checked_mul(d as usize))
        .context("volume too large")?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() == count,
        "texel length does not match dimensions in {}",
        path.display()
    );
    Ok((meta, bytes))
}

fn kinds(t: &[u8]) -> [[u8; 4]; 4] {
    let part = (t[0] >> 2) & 7;
    [
        [t[0] & 3, if part == 0 { t[3] } else { 0 }, 0, 0],
        [t[1], t[2], 0, 0],
        if (1..=4).contains(&part) {
            [t[0] & 0xfc, t[3], 0, 0]
        } else {
            [0; 4]
        },
        if part == 7 {
            [t[0], t[3], 0, 0]
        } else {
            [0; 4]
        },
    ]
}

fn diff(dims: [u32; 3], a: &[u8], b: &[u8], first: usize) -> Value {
    let names = ["terrain", "water", "plant", "mark"];
    let mut counts = [0u64; 4];
    let mut differing = 0u64;
    let mut cells = Vec::new();
    for (i, (a, b)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
        if a == b {
            continue;
        }
        differing += 1;
        let (ka, kb) = (kinds(a), kinds(b));
        let mut changed = Vec::new();
        for k in 0..4 {
            if ka[k] != kb[k] {
                counts[k] += 1;
                changed.push(names[k]);
            }
        }
        if cells.len() < first {
            let x = i % dims[0] as usize;
            let y = (i / dims[0] as usize) % dims[1] as usize;
            let z = i / (dims[0] as usize * dims[1] as usize);
            cells.push(json!({"cell":[x,y,z], "old":a, "new":b, "kinds":changed}));
        }
    }
    json!({"diagnostic_only":true, "dimensions":dims, "cells":a.len()/4,
           "differing_cells":differing,
           "by_kind":names.into_iter().zip(counts).collect::<BTreeMap<_, _>>(),
           "first_differences":cells,
           "kind_scope":"terrain material/built style; free/pore water; plant parts 1..4/style; floor mark part 7. Counts may overlap; fauna is included only in differing_cells."})
}

fn main() -> Result<()> {
    let args = Args::parse();
    if !args.diff_files.is_empty() {
        let (a_meta, a) = read_texels(&args.diff_files[0])?;
        let (b_meta, b) = read_texels(&args.diff_files[1])?;
        ensure!(
            a_meta["dimensions"] == b_meta["dimensions"] && a_meta["tick"] == b_meta["tick"],
            "texel dimensions/ticks differ"
        );
        let dims = serde_json::from_value(a_meta["dimensions"].clone())?;
        println!(
            "{}",
            serde_json::to_string_pretty(&diff(dims, &a, &b, args.first))?
        );
        return Ok(());
    }
    ensure!(
        args.width > 0
            && args.height > 0
            && args.frames > 0
            && args.fps > 0
            && args.threads > 0
            && args.orbit_degrees.is_finite(),
        "invalid capture size/frame count/fps/threads/orbit"
    );
    let out = args
        .gpu_capture
        .as_ref()
        .context("--gpu-capture DIR is required")?;
    ensure!(
        !out.exists(),
        "capture directory already exists: {}",
        out.display()
    );
    let save = args.save.as_ref().context("--save DIR is required")?;
    let mut cfg: VoxelConfig = toml::from_str(&std::fs::read_to_string(&args.config)?)?;
    // App slots have versioned world/layer files; study saves use world.voxel or world.bin
    // (`cubarium_voxel_sim::saved::save`).
    let (world, flora, fauna) = if save.join("world.voxel").is_file() || save.join("world.bin").is_file() {
        let saved = cubarium_voxel_sim::saved::load(save, &[]).map_err(anyhow::Error::msg)?;
        (saved.world, saved.flora, saved.fauna)
    } else {
        let saved = cubarium_session::store::load_save(save)?;
        (saved.world, saved.flora, saved.fauna)
    };
    cfg.sim.world = world.config().clone();
    let tick = args.tick.unwrap_or(world.tick());
    ensure!(
        tick >= world.tick(),
        "requested tick precedes saved tick {}",
        world.tick()
    );
    let threads = args
        .threads
        .min(std::thread::available_parallelism()?.get());
    let mut sim = Sim::new(world, flora, fauna, SimConfig::with_threads(threads), None);
    while sim.world().tick() < tick {
        sim.step();
    }
    let _shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
    // A headless target exercises the same --gpu-capture path as the CLI.
    let proj = Projection::new(
        cfg.tilt_degrees,
        cfg.px_per_voxel,
        cfg.raster_height,
        &cfg.sim.world,
    )?;
    std::fs::create_dir_all(out)?;
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            capture: Some(out.join("fixed")),
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    stage(&mut sink, &sim)?;
    let p = sink.params();
    let dims = [p.width, p.height, p.depth];
    let selected = cameras(&args, dims)?;
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        RenderCore::new(gpu, renderer)?
    };
    {
        let (gpu, renderer) = sink.renderer_parts();
        core.sync_meshes(gpu, renderer, sink.cells())?;
        #[cfg(feature = "rtx")]
        if gpu.ray_queries() {
            let pipes = cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines::build(
                gpu,
                core.mesh_pipelines(),
            )?;
            core.set_hardware_sun(gpu, pipes)?;
        }
    }
    if args.texel_diff {
        let gpu = read_volume(&sink)?;
        let cpu: &[u8] = bytemuck::cast_slice::<VoxelTexel, u8>(sink.cells());
        ensure!(gpu.len() == cpu.len(), "GPU/CPU volume sizes differ");
        write_texels(
            &out.join("gpu.texels"),
            dims,
            tick,
            "GPU volume readback",
            &gpu,
        )?;
        std::fs::write(
            out.join("gpu-vs-cpu.json"),
            serde_json::to_vec_pretty(&diff(dims, cpu, &gpu, args.first))?,
        )?;
    }
    let size = (args.width, args.height);
    for (name, camera) in &selected {
        let dir = out.join(name);
        std::fs::create_dir_all(&dir)?;
        for frame in 0..args.frames {
            core.reset_history();
            // Deterministic presentation time; loading/compilation wall time never enters a still.
            core.set_presentation_seconds(Some(frame as f64 / args.fps as f64));
            let turn = if args.frames > 1 {
                args.orbit_degrees * frame as f32 / (args.frames - 1) as f32
            } else {
                0.0
            };
            let view = camera.view(size, turn).view(size);
            let (gpu, renderer) = sink.renderer_parts();
            let look = CoreLook { sun: SunPath::HardwarePlantMarch, ..CoreLook::four_samples() };
            let (rgba, _) = core.render(gpu, renderer, &view, look, size)?;
            cubarium_gpu::target::write_png(
                &dir.join(format!("{frame:06}.png")),
                size.0,
                size.1,
                &rgba,
            )?;
        }
    }
    std::fs::write(
        out.join("capture.json"),
        serde_json::to_vec_pretty(&json!({
            "tick":tick, "dimensions":dims, "cameras":selected, "frames":args.frames, "fps":args.fps,
            "look":"traced app look", "ray_queries":sink.renderer_parts().0.ray_queries(),
            "staging":"fixed-world capture example; not the hosted asynchronous hand-over",
        }))?,
    )?;
    Ok(())
}
