//! BUILD-MODELS-2 (round 2, 2026-11-26): the colony's building, beacon and marker model
//! **candidates** as fine voxel models with level chains (`art/buildings/`, none picked; the look
//! is Wrysk's), drawn headless (never a window) by the free camera's render core and its fine
//! pass, lit by the engine's own sun.
//!
//! ```text
//! build_models_r2_capture MODELS SHOTS FIGURE OUT
//! ```
//!
//! - `MODELS`: `art/buildings/build_r2.py`'s output: `<name>.fvx` files (FVX1, read by
//!   `cubarium::voxel::fine::read_fvx`, the loader the fine trial uses), `models.json` (their
//!   names) and `palette.json` (each material name's sRGB and whether it glows). A model's chain
//!   is the fine trial's: `log2(per_world) + 1` levels by `Grid::downsample`, drawn by the ball
//!   rule, static (no rig).
//! - `SHOTS`: what to draw (`art/buildings/shots_r2.py` writes it): stages (a flat world, its
//!   plants) each with stills and films. A shot names its instances (model, anchor in world
//!   voxels, heading in degrees), its camera, and either one level for all (`level`) or the
//!   pick's target (`target_px`: pixels a drawn voxel covers).
//! - `FIGURE`: a colonist `.vox` at 16 voxels a metre, drawn 1 m tall (`voxel::fine::fennec`);
//!   the model name `figure`.
//!
//! Writes `OUT/<shot name>` (PNG stills, MP4 films through `ffmpeg`: x264, yuv444p, crf 12),
//! `OUT/models.txt` (every model's levels: voxels, faces, device bytes) and `OUT/device.txt`
//! (which GPU ran).

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use cubarium::present::srgb_linear;
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::fine::read_fvx;
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, FineInstance, FinePlace, FineScene, RenderCore, SkyLook, SunPath};
use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};
use serde_json::Value;

const VOXEL_M: f64 = 0.125;
/// The ground's top row: bedrock at 0, soil 1..=GROUND; a model's anchor is the row above.
const GROUND: u32 = 3;

/// The FVX1 header's fields `read_fvx` keeps to itself (per_world, the material names), and
/// each cell's material index: the same bytes, read again for the palette.
struct Raw {
    per_world: u16,
    materials: Vec<String>,
    /// (x, y, z, material) per cell.
    cells: Vec<([i32; 3], u8)>,
}

fn raw_fvx(path: &Path) -> Result<Raw> {
    let b = std::fs::read(path).with_context(|| path.display().to_string())?;
    ensure!(b.get(..4) == Some(b"FVX1"), "{}: not FVX1", path.display());
    let mut at = 9usize; // magic, kind, voxel_m
    let per_world = u16::from_le_bytes([b[at], b[at + 1]]);
    at += 2;
    let n_mat = usize::from(b[at]);
    at += 1;
    let mut materials = Vec::new();
    for _ in 0..n_mat {
        let n = usize::from(b[at]);
        materials.push(String::from_utf8(b[at + 1..at + 1 + n].to_vec())?);
        at += 1 + n;
    }
    let n_bones = usize::from(b[at]);
    at += 1;
    for _ in 0..n_bones {
        at += 2 + usize::from(b[at]);
    }
    let n = u32::from_le_bytes(b[at..at + 4].try_into()?) as usize;
    at += 4;
    ensure!(b.len() == at + 9 * n, "{}: {} cells do not fill the file", path.display(), n);
    let mut cells = Vec::with_capacity(n);
    for k in 0..n {
        let o = at + 9 * k;
        let v = |i: usize| i32::from(i16::from_le_bytes([b[o + 2 * i], b[o + 2 * i + 1]]));
        cells.push(([v(0), v(1), v(2)], b[o + 6]));
    }
    Ok(Raw { per_world, materials, cells })
}

/// One candidate's chain: its anchor (absolute voxel 0) at the model's origin, one model unit a
/// world voxel.
fn candidate(dir: &Path, name: &str, palette: &Value) -> Result<(Model, usize)> {
    let path = dir.join(format!("{name}.fvx"));
    // The trial's loader checks the file whole (magic, counts, no trailing bytes).
    let checked = read_fvx(&path)?;
    let raw = raw_fvx(&path)?;
    ensure!(checked.cells.len() == raw.cells.len(), "{name}: the two readers disagree");
    ensure!(raw.per_world.is_power_of_two(), "{name}: per_world {} is not a power of two", raw.per_world);
    let pal: Vec<Colour> = raw
        .materials
        .iter()
        .map(|m| {
            let e = palette.get(m).with_context(|| format!("{name}: material {m} has no colour"))?;
            let hex = e.get("srgb").and_then(Value::as_str).context("srgb")?;
            let base = srgb_linear(u32::from_str_radix(hex.trim_start_matches('#'), 16)?);
            let glows = e.get("glows").and_then(Value::as_bool).unwrap_or(false);
            Ok(Colour { base, emit: glows.then_some(base) })
        })
        .collect::<Result<_>>()?;
    let n = raw.cells.len();
    let spec = ModelSpec {
        name: name.into(),
        finest: 1.0 / f32::from(raw.per_world),
        anchor: [0.0; 3],
        levels: (u32::from(raw.per_world).ilog2() + 1) as usize,
        fill: Fill::Ball,
        rigged: false,
    };
    let grid = Grid::from_cells(raw.cells.into_iter().map(|(p, m)| (p, u16::from(m), 0u8)));
    Ok((Model::build(&spec, grid, pal).map_err(anyhow::Error::msg)?, n))
}

fn table(m: &Model, cells: usize) -> String {
    let mut s = format!(
        "{}: finest {:.4} m ({} cells in the file), {} levels, {} palette entries, top {:.2} world voxels, all levels {:.1} KiB on the device\n",
        m.name,
        f64::from(m.finest) * VOXEL_M,
        cells,
        m.levels.len(),
        m.palette.len(),
        m.top,
        m.bytes() as f64 / 1024.0
    );
    for (k, l) in m.levels.iter().enumerate() {
        s.push_str(&format!(
            "  level {k}: voxel {:.4} m, box {}x{}x{}, {} voxels drawn, {} faces, {:.1} KiB\n",
            f64::from(l.size) * VOXEL_M,
            l.dims[0],
            l.dims[1],
            l.dims[2],
            l.voxels,
            l.faces.len(),
            l.bytes() as f64 / 1024.0
        ));
    }
    s
}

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
}

fn stage(world: &World, flora: &Flora, fauna: &Fauna, models: Vec<Model>, device: &mut String) -> Result<Stage> {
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
    Ok(Stage { sink, core, look: CoreLook { sun: SunPath::March, ..free_cam::app_look() } })
}

fn f32s<const N: usize>(v: &Value, key: &str) -> Result<[f32; N]> {
    let a = v.get(key).and_then(Value::as_array).with_context(|| format!("{key}"))?;
    ensure!(a.len() == N, "{key}: {} numbers, not {N}", a.len());
    let mut out = [0.0f32; N];
    for (o, x) in out.iter_mut().zip(a) {
        *o = x.as_f64().with_context(|| format!("{key}"))? as f32;
    }
    Ok(out)
}

fn num(v: &Value, key: &str, default: f32) -> f32 {
    v.get(key).and_then(Value::as_f64).map_or(default, |x| x as f32)
}

fn instances(shot: &Value, index: &HashMap<String, usize>) -> Result<Vec<FineInstance>> {
    let list = shot.get("instances").and_then(Value::as_array).context("instances")?;
    let mut out = Vec::with_capacity(list.len());
    for (k, i) in list.iter().enumerate() {
        let name = i.get("model").and_then(Value::as_str).context("model")?;
        let model = *index.get(name).with_context(|| format!("no model {name}"))?;
        let p: [f32; 3] = f32s(i, "pos")?;
        let heading = num(i, "heading", 90.0).to_radians();
        out.push(FineInstance { key: k as u64 + 1, model, place: FinePlace::Free { pos: [p[0], (GROUND + 1) as f32 + p[1], p[2]], heading } });
    }
    Ok(out)
}

fn look_of(shot: &Value) -> (LodLook, Option<u8>) {
    let level = shot.get("level").and_then(Value::as_u64).map(|l| l as u8);
    (LodLook { target_px: num(shot, "target_px", 2.0), ..LodLook::default() }, level)
}

fn camera(shot: &Value, across: f32, size: (u32, u32)) -> Result<CoreCamera> {
    let f: [f32; 3] = f32s(shot, "focus")?;
    Ok(CoreCamera::framing([f[0], (GROUND + 1) as f32 + f[1], f[2]], num(shot, "yaw", 30.0), num(shot, "pitch", 32.0), num(shot, "fov", 30.0), across, size))
}

fn size_of(shot: &Value) -> Result<(u32, u32)> {
    let s: [f32; 2] = f32s(shot, "size")?;
    Ok((s[0] as u32, s[1] as u32))
}

fn still(st: &mut Stage, shot: &Value, index: &HashMap<String, usize>, out: &Path) -> Result<String> {
    let size = size_of(shot)?;
    let (look, level) = look_of(shot);
    st.core.set_fine_instances(instances(shot, index)?, look, level);
    st.core.forget_fine_levels();
    st.core.set_fine_clock(0.0);
    let cam = camera(shot, num(shot, "across", 32.0), size)?;
    st.core.set_sky(SkyLook::for_camera(&cam));
    let view = cam.view(size);
    let (gpu, renderer) = st.sink.renderer_parts();
    for _ in 0..3 {
        st.core.render(gpu, renderer, &view, st.look, size)?;
    }
    let (rgba, _) = st.core.render(gpu, renderer, &view, st.look, size)?;
    cubarium_gpu::target::write_png(out, size.0, size.1, &rgba).with_context(|| out.display().to_string())?;
    let stats = st.core.fine_stats().unwrap_or_default();
    Ok(format!("levels in view {:?}, faces {}", &stats.per_level[..6], stats.faces))
}

/// A film: the camera's `across` (eased in log space) and focus move through `keys` while each
/// instance picks its level on the frame clock, so a change of level cross-fades.
fn film(st: &mut Stage, shot: &Value, index: &HashMap<String, usize>, out: &Path) -> Result<String> {
    let size = size_of(shot)?;
    let fps = num(shot, "fps", 60.0);
    // [seconds, across] or [seconds, across, focus x, y, z] (the shot's focus where a key names none)
    let rest: [f32; 3] = f32s(shot, "focus")?;
    let keys: Vec<[f32; 5]> = shot
        .get("keys")
        .and_then(Value::as_array)
        .context("keys")?
        .iter()
        .map(|k| {
            let n = |i: usize, default: Option<f32>| k.get(i).and_then(Value::as_f64).map(|x| x as f32).or(default).context("key");
            Ok([n(0, None)?, n(1, None)?, n(2, Some(rest[0]))?, n(3, Some(rest[1]))?, n(4, Some(rest[2]))?])
        })
        .collect::<Result<_>>()?;
    ensure!(keys.len() >= 2, "a film needs two keys");
    let (look, level) = look_of(shot);
    st.core.set_fine_instances(instances(shot, index)?, look, level);
    st.core.forget_fine_levels();
    let mut child = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{}x{}", size.0, size.1), "-r", &fps.to_string(), "-i", "-"])
        .args(["-c:v", "libx264", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p"])
        .arg(out)
        .stdin(Stdio::piped())
        .spawn()
        .context("ffmpeg")?;
    let mut stdin = child.stdin.take().context("ffmpeg stdin")?;
    let length = keys[keys.len() - 1][0];
    let frames = (length * fps).round() as u32;
    let mut levels_seen = [0u32; 8];
    let mut fading = 0u32;
    for n in 0..frames {
        let t = n as f32 / fps;
        let k = keys.windows(2).position(|w| t < w[1][0]).unwrap_or(keys.len() - 2);
        let (a, b) = (keys[k], keys[k + 1]);
        let u = ((t - a[0]) / (b[0] - a[0]).max(1e-6)).clamp(0.0, 1.0);
        let e = u * u * (3.0 - 2.0 * u);
        let across = (a[1].ln() + (b[1].ln() - a[1].ln()) * e).exp();
        st.core.set_fine_clock(f64::from(t));
        let f = [2, 3, 4].map(|i| a[i] + (b[i] - a[i]) * e);
        let cam = CoreCamera::framing([f[0], (GROUND + 1) as f32 + f[1], f[2]], num(shot, "yaw", 30.0), num(shot, "pitch", 32.0), num(shot, "fov", 30.0), across, size);
        st.core.set_sky(SkyLook::for_camera(&cam));
        let view = cam.view(size);
        let (gpu, renderer) = st.sink.renderer_parts();
        let (rgba, _) = st.core.render(gpu, renderer, &view, st.look, size)?;
        let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        stdin.write_all(&rgb)?;
        if let Some(s) = st.core.fine_stats() {
            for (seen, n) in levels_seen.iter_mut().zip(s.per_level) {
                *seen += n;
            }
            fading += u32::from(s.fading > 0);
        }
    }
    drop(stdin);
    ensure!(child.wait()?.success(), "ffmpeg failed");
    Ok(format!("{frames} frames at {fps} fps; instance-frames by level {:?}; frames with a cross-fade {fading}", &levels_seen[..6]))
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        bail!("build_models_r2_capture MODELS SHOTS FIGURE OUT");
    }
    let (dir, shots_p, figure_p, out) = (PathBuf::from(&a[0]), PathBuf::from(&a[1]), PathBuf::from(&a[2]), PathBuf::from(&a[3]));
    std::fs::create_dir_all(&out)?;
    let names: Vec<String> = serde_json::from_str(&std::fs::read_to_string(dir.join("models.json"))?)?;
    let palette: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("palette.json"))?)?;
    let shots: Value = serde_json::from_str(&std::fs::read_to_string(&shots_p)?)?;

    let mut models = Vec::new();
    let mut index = HashMap::new();
    let mut list = String::new();
    for n in &names {
        let (m, cells) = candidate(&dir, n, &palette)?;
        list.push_str(&table(&m, cells));
        index.insert(n.clone(), models.len());
        models.push(m);
    }
    index.insert("figure".to_string(), models.len());
    let figure = cubarium::voxel::fine::fennec(&figure_p, 2)?;
    list.push_str(&format!("figure: {} at 2 voxels a world voxel, top {:.2} world voxels ({:.3} m)\n", figure_p.display(), figure.top, f64::from(figure.top) * VOXEL_M));
    models.push(figure);
    std::fs::write(out.join("models.txt"), &list)?;
    eprintln!("{} models", models.len());

    let mut device = String::new();
    let mut log = String::new();
    for st_v in shots.get("stages").and_then(Value::as_array).context("stages")? {
        let w: [f32; 3] = f32s(st_v, "world")?;
        let config = Config { width: w[0] as u32, height: w[1] as u32, depth: w[2] as u32, voxel_m: VOXEL_M, ..Config::default() };
        let world = flat_world(&config);
        let fc = FloraConfig::default();
        let mut flora = Flora::new(fc.clone());
        for p in st_v.get("plants").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
            let sp: Species = serde_json::from_value(p.get(0).cloned().context("species")?)?;
            let f = p.get(1).and_then(Value::as_f64).context("size")?;
            let (x, z) = (p.get(2).and_then(Value::as_i64).context("x")?, p.get(3).and_then(Value::as_u64).context("z")? as u32);
            if !flora.apply(&world, FloraCommand::Seed { x, z, species: sp, wood: fc.species(sp).wood_max * f }) {
                eprintln!("could not seed {sp:?} at {x},{z}");
            }
        }
        let fauna = Fauna::new(FaunaConfig::default());
        let mut st = stage(&world, &flora, &fauna, models.clone(), &mut device)?;
        for shot in st_v.get("shots").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
            let name = shot.get("name").and_then(Value::as_str).context("name")?;
            let path = out.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let t0 = Instant::now();
            let note = if shot.get("keys").is_some() { film(&mut st, shot, &index, &path)? } else { still(&mut st, shot, &index, &path)? };
            eprintln!("{name}: {note} ({:.1} s)", t0.elapsed().as_secs_f64());
            log.push_str(&format!("{name}\t{note}\n"));
        }
    }
    std::fs::write(out.join("shots.txt"), log)?;
    std::fs::write(out.join("device.txt"), device)?;
    Ok(())
}
