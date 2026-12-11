//! ORG-RIG (2026-11-27): rigged fine models (FRIG1 folders, `cubarium_gpu::frig`) played by
//! their clips as the fine pass draws them (Arm SKIN: `cubarium_gpu::fine_skin`'s bending
//! voxels), headless (never a window), lit by the engine's own sun on flat ground. The films
//! and stills `art/gen/tools/org_rig_sheets.py` lays out for an organism's rig
//! (`art/gen/tools/org_rig.py`): several rigs side by side at one scale, each in its own
//! panel of the frame.
//!
//! ```text
//! org_rig_capture SPEC.json OUT
//! ```
//!
//! `SPEC.json`:
//! - `world`: `[width, height, depth]` of the flat world (world voxels);
//! - `rigs`: `[{ "name", "dir" (a FRIG1 folder), "per_world" (finest voxels a world voxel, a
//!   power of two), "levels" }]`: each becomes a skinned chain;
//! - `films`: `[{ "name" (an .mp4 under OUT), "seconds", "fps", "size": [w, h],
//!   "background" (a PNG of that size: the header bands and their labels), "target_px",
//!   "panels": [panel] }]`. Every frame draws each panel alone and lays it on the background
//!   at `at`; the film is x264, yuv444p, crf 12;
//! - `stills`: `[{ "name" (a .png under OUT), ...panel }]`, the panel's `size` the picture's.
//! - a panel: `{ "rig" (a name), "clip" (a clip's name; absent: the rest pose), "t0" (clip
//!   seconds at the film's start), "rate" (clip seconds a film second, 1), "speed_mps" (how
//!   fast the body travels along its heading; the camera follows), "lift" (world voxels the body
//!   stands above the ground, 0), "at": [x, y], "size": [w, h],
//!   "yaw", "pitch", "fov", "across" (world voxels the frame spans), "focus": [x, y, z] (from
//!   the body's anchor, world voxels), "target_px" (a still's own), "level" (one level for
//!   all, no pick) }`. Yaw 0 looks along +z with +x at the picture's right; the body heads +x.
//!
//! Writes `OUT/models.txt` (each rig's chain by level), `OUT/shots.txt` (each film's and
//! still's levels drawn) and `OUT/device.txt` (which GPU ran).

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::fine::{LodLook, Model};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, FineInstance, FinePlace, FineScene, RenderCore, SkyLook, SunPath};
use cubarium_gpu::{fine_skin, frig};
use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use serde_json::Value;

const VOXEL_M: f64 = 0.125;
/// The ground's top row: bedrock at 0, soil 1..=GROUND; a body's anchor is the row above.
const GROUND: u32 = 3;

fn flat_world(c: &Config) -> World {
    let mut world = World::empty(c.clone());
    let mut edits = Vec::new();
    for z in 0..c.depth {
        for x in 0..c.width {
            edits.push(CellEdit { x: i64::from(x), y: 0, z, material: Material::Bedrock });
            for y in 1..=GROUND {
                edits.push(CellEdit { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world.apply_batch(&edits);
    world
}

struct Stage {
    sink: VoxelGpuSink,
    core: RenderCore,
    look: CoreLook,
    rigs: Vec<frig::Rig>,
    index: HashMap<String, usize>,
    /// Where every body stands at rest (world voxels): the world's middle, on the ground.
    home: [f32; 3],
}

fn stage(world: &World, models: Vec<Model>, device: &mut String) -> Result<(VoxelGpuSink, RenderCore, CoreLook)> {
    let flora = Flora::new(FloraConfig::default());
    let fauna = Fauna::new(FaunaConfig::default());
    let mut cfg = VoxelConfig { px_per_voxel: 4, textures: false, vine_tiles: false, lighting: Lighting::Lit, ..VoxelConfig::default() };
    cfg.sim.world = world.config().clone();
    cfg.render.fine.enabled = false; // this harness owns its fine scene
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(&cfg), ..VoxelGpuSinkOptions::default() },
    )?;
    let started = Instant::now();
    loop {
        let staged = sink.stage_view(&world.view(), flora.view(), fauna.view());
        sink.render()?;
        if staged && !sink.light_pending() {
            break;
        }
        if started.elapsed() > Duration::from_secs(60) {
            bail!("the scene and its sky plane were never staged");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    sink.set_clock(0, 0.0);
    let (gpu, renderer) = sink.renderer_parts();
    let mut core = RenderCore::new(gpu, renderer)?;
    core.sync_meshes(gpu, renderer, sink.cells())?;
    core.set_fine(gpu, renderer, Some(FineScene { models, ..FineScene::default() }))?;
    *device = format!("device: {} (ray queries {}); sun: marched\n", gpu.name, gpu.ray_queries());
    eprint!("{device}");
    Ok((sink, core, CoreLook { sun: SunPath::March, ..CoreLook::four_samples() }))
}

fn num(v: &Value, key: &str, default: f32) -> f32 {
    v.get(key).and_then(Value::as_f64).map_or(default, |x| x as f32)
}

fn pair(v: &Value, key: &str) -> Result<(u32, u32)> {
    let a = v.get(key).and_then(Value::as_array).with_context(|| key.to_string())?;
    ensure!(a.len() == 2, "{key}: two numbers");
    Ok((a[0].as_u64().context("number")? as u32, a[1].as_u64().context("number")? as u32))
}

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v.get(key).and_then(Value::as_str).with_context(|| key.to_string())
}

/// One panel at film time `t`: its rig posed by its clip, alone in the scene, drawn at the
/// panel's size. Returns the picture (RGBA) and the levels in view.
fn panel(st: &mut Stage, p: &Value, t: f64, target_px: f32) -> Result<(Vec<u8>, (u32, u32), [u32; 8])> {
    let size = pair(p, "size")?;
    let k = *st.index.get(text(p, "rig")?).with_context(|| format!("no rig {}", text(p, "rig").unwrap_or("?")))?;
    let rig = &st.rigs[k];
    let nb = rig.bones.len();
    let rows = match p.get("clip").and_then(Value::as_str) {
        Some(name) => {
            let clip = rig.clip(name).with_context(|| format!("rig {k} has no clip {name}"))?;
            clip.rows_at(f64::from(num(p, "t0", 0.0)) + t * f64::from(num(p, "rate", 1.0)), nb, VOXEL_M as f32)
        }
        None => vec![frig::IDENTITY; nb],
    };
    let travel = num(p, "speed_mps", 0.0) * t as f32 / VOXEL_M as f32;
    let pos = [st.home[0] + travel, st.home[1] + num(p, "lift", 0.0), st.home[2]];
    let level = p.get("level").and_then(Value::as_u64).map(|l| l as u8);
    let look = LodLook { target_px: num(p, "target_px", target_px), ..LodLook::default() };
    st.core.set_fine_instances(
        vec![FineInstance { key: k as u64 + 1, model: k, place: FinePlace::Posed { pos, heading: 90f32.to_radians(), first: 0, count: nb as u32 } }],
        look,
        level,
    );
    st.core.set_fine_poses(rows);
    st.core.set_fine_clock(t);
    let f = p.get("focus").and_then(Value::as_array).map_or([0.0; 3], |a| [0, 1, 2].map(|i| a.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32));
    let cam = CoreCamera::framing([pos[0] + f[0], pos[1] + f[1], pos[2] + f[2]], num(p, "yaw", 235.0), num(p, "pitch", 20.0), num(p, "fov", 30.0), num(p, "across", 5.0), size);
    st.core.set_sky(SkyLook::for_camera(&cam));
    let view = cam.view(size);
    let (gpu, renderer) = st.sink.renderer_parts();
    let (rgba, _) = st.core.render(gpu, renderer, &view, st.look, size)?;
    let stats = st.core.fine_stats().unwrap_or_default();
    Ok((rgba, size, stats.per_level))
}

fn still(st: &mut Stage, shot: &Value, out: &Path) -> Result<String> {
    let t = f64::from(num(shot, "t", 0.0));
    st.core.forget_fine_levels();
    // The same frame a few times: the level pick settles (no fade left in the picture).
    for i in 0..4 {
        panel(st, shot, t + f64::from(i) * 10.0 * 0.0, num(shot, "target_px", 2.0))?;
        st.core.forget_fine_levels();
    }
    let (rgba, size, levels) = panel(st, shot, t, num(shot, "target_px", 2.0))?;
    cubarium_gpu::target::write_png(out, size.0, size.1, &rgba).with_context(|| out.display().to_string())?;
    Ok(format!("levels in view {:?}", &levels[..7]))
}

fn film(st: &mut Stage, shot: &Value, out: &Path) -> Result<String> {
    let size = pair(shot, "size")?;
    let fps = num(shot, "fps", 60.0);
    let frames = (num(shot, "seconds", 4.0) * fps).round() as u32;
    let target_px = num(shot, "target_px", 2.0);
    let panels = shot.get("panels").and_then(Value::as_array).context("panels")?;
    ensure!(!panels.is_empty(), "a film needs a panel");
    // The panels go to ffmpeg stacked in one raw frame; it crops each out and lays it on the
    // background (the header bands and labels) at the panel's place.
    let sizes: Vec<(u32, u32)> = panels.iter().map(|p| pair(p, "size")).collect::<Result<_>>()?;
    let width = sizes.iter().map(|s| s.0).max().unwrap_or(0);
    let height: u32 = sizes.iter().map(|s| s.1).sum();
    let mut filter = String::new();
    let (mut y, mut last) = (0u32, "0:v".to_string());
    for (i, (p, s)) in panels.iter().zip(&sizes).enumerate() {
        let at = pair(p, "at")?;
        filter.push_str(&format!("[1:v]crop={}:{}:0:{y}[p{i}];[{last}][p{i}]overlay={}:{}:shortest=1[o{i}];", s.0, s.1, at.0, at.1));
        last = format!("o{i}");
        y += s.1;
    }
    filter.pop();
    let mut child = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-loop", "1", "-r", &fps.to_string(), "-i", text(shot, "background")?])
        .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{width}x{height}"), "-r", &fps.to_string(), "-i", "-"])
        .args(["-filter_complex", &filter, "-map", &format!("[{last}]"), "-frames:v", &frames.to_string()])
        .args(["-c:v", "libx264", "-threads", "4", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p", "-s", &format!("{}x{}", size.0, size.1)])
        .arg(out)
        .stdin(Stdio::piped())
        .spawn()
        .context("ffmpeg")?;
    let mut stdin = child.stdin.take().context("ffmpeg stdin")?;
    st.core.forget_fine_levels();
    let mut seen = [0u32; 8];
    let mut frame = vec![0u8; (width * height * 3) as usize];
    for n in 0..frames {
        let t = f64::from(n) / f64::from(fps);
        let mut y = 0u32;
        for p in panels {
            let (rgba, s, levels) = panel(st, p, t, target_px)?;
            for (a, b) in seen.iter_mut().zip(levels) {
                *a += b;
            }
            for row in 0..s.1 {
                let from = (row * s.0 * 4) as usize;
                let to = (((y + row) * width) * 3) as usize;
                for x in 0..s.0 as usize {
                    frame[to + 3 * x..to + 3 * x + 3].copy_from_slice(&rgba[from + 4 * x..from + 4 * x + 3]);
                }
            }
            y += s.1;
        }
        stdin.write_all(&frame)?;
    }
    drop(stdin);
    ensure!(child.wait()?.success(), "ffmpeg failed");
    Ok(format!("{frames} frames at {fps} fps, {} panels; panel-frames by level {:?}", panels.len(), &seen[..7]))
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() != 2 {
        bail!("org_rig_capture SPEC.json OUT");
    }
    let out = PathBuf::from(&a[1]);
    std::fs::create_dir_all(&out)?;
    let spec: Value = serde_json::from_str(&std::fs::read_to_string(&a[0]).with_context(|| a[0].clone())?)?;

    let (mut rigs, mut models, mut index, mut list) = (Vec::new(), Vec::new(), HashMap::new(), String::new());
    for r in spec.get("rigs").and_then(Value::as_array).context("rigs")? {
        let (name, dir) = (text(r, "name")?, PathBuf::from(text(r, "dir")?));
        let per = r.get("per_world").and_then(Value::as_u64).context("per_world")? as u32;
        ensure!(per.is_power_of_two(), "{name}: per_world {per} is not a power of two");
        let levels = r.get("levels").and_then(Value::as_u64).map_or((per.ilog2() + 1) as usize, |l| l as usize);
        let rig = frig::read(&dir).with_context(|| dir.display().to_string())?;
        ensure!(rig.bones.len() <= usize::from(cubarium_gpu::fine::MAX_BONES), "{name}: {} bones, over the fine pass's {}", rig.bones.len(), cubarium_gpu::fine::MAX_BONES);
        let t0 = Instant::now();
        let m = fine_skin::model(name, &rig, VOXEL_M as f32, per, levels)?;
        list.push_str(&format!(
            "{name}: {} bones, clips {:?}, {} levels, top {:.2} world voxels, {:.1} KiB on the device, chain built in {:.1} s\n",
            rig.bones.len(),
            rig.clips.iter().map(|c| format!("{} {:.3} s", c.name, c.seconds())).collect::<Vec<_>>(),
            m.levels.len(),
            m.top,
            m.bytes() as f64 / 1024.0,
            t0.elapsed().as_secs_f64()
        ));
        for (k, l) in m.levels.iter().enumerate() {
            list.push_str(&format!("  level {k}: voxel {:.5} m, box {}x{}x{}, {} voxels drawn, {} faces\n", f64::from(l.size) * VOXEL_M, l.dims[0], l.dims[1], l.dims[2], l.voxels, l.faces.len()));
        }
        index.insert(name.to_string(), models.len());
        models.push(m);
        rigs.push(rig);
    }
    std::fs::write(out.join("models.txt"), &list)?;
    eprint!("{list}");
    if spec.get("films").is_none() && spec.get("stills").is_none() {
        return Ok(());
    }

    let w = spec.get("world").and_then(Value::as_array).context("world")?;
    let dim = |i: usize| w.get(i).and_then(Value::as_u64).map(|v| v as u32).context("world");
    let config = Config { width: dim(0)?, height: dim(1)?, depth: dim(2)?, voxel_m: VOXEL_M, ..Config::default() };
    let world = flat_world(&config);
    let mut device = String::new();
    let (sink, core, look) = stage(&world, models, &mut device)?;
    let home = [config.width as f32 * 0.5, (GROUND + 1) as f32, config.depth as f32 * 0.5];
    let mut st = Stage { sink, core, look, rigs, index, home };
    let mut log = String::new();
    for (key, is_film) in [("stills", false), ("films", true)] {
        for shot in spec.get(key).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
            let name = text(shot, "name")?;
            let path = out.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let t0 = Instant::now();
            let note = if is_film { film(&mut st, shot, &path)? } else { still(&mut st, shot, &path)? };
            eprintln!("{name}: {note} ({:.1} s)", t0.elapsed().as_secs_f64());
            log.push_str(&format!("{name}\t{note}\n"));
        }
    }
    std::fs::write(out.join("shots.txt"), log)?;
    std::fs::write(out.join("device.txt"), device)?;
    Ok(())
}
