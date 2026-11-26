//! BUILD-MODELS round 1 (2026-11-26): the colony's building and marker model **candidates**
//! (`art/buildings/`, none picked; the look is Wrysk's) drawn headless (never a window) by the
//! free camera's render core, each on flat ground at a three-quarter view beside a
//! colonist-sized figure and a 1 m bar, then three small camp scenes among plants.
//!
//! ```text
//! build_models_capture LIB COATS SUBJECTS FIGURE OUT [W H]
//! ```
//!
//! - `LIB`: the candidates' library root (`art/buildings/build.py`'s output: `LIB/125/manifest.json`
//!   names every model as a specimen); it is read through [`ModelLibrary::load`], so every file
//!   is checked by the same loader the app uses.
//! - `COATS`: `coats.json` (per model, each palette slot's sRGB and whether it glows): the colours
//!   a model is drawn in, as a specimen's coat would give them.
//! - `SUBJECTS`: `subjects.json` (subject → letter → its models): one panel per design.
//! - `FIGURE`: a colonist `.vox` at 16 voxels a metre (the 2026-10-22 botanist), drawn at
//!   1 m tall through `voxel::fine::fennec`.
//!
//! The models are drawn by the render core's fine pass (`FinePlace::Free`, one model voxel a
//! world voxel at the desktop's 0.125 m), lit by the engine's own sun (the marched sun; the RTX
//! sun needs `--features rtx`). Writes `OUT/panels/<subject>-<letter>.png`,
//! `OUT/panels/camp-<letter>.png`, `OUT/panels.txt` and `OUT/device.txt` (which GPU ran).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cubarium::present::srgb_linear;
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::model::{self, ModelLibrary};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use cubarium_gpu::wgpu_backend::render_core::{
    CoreCamera, CoreLook, FineInstance, FinePlace, FineScene, RenderCore, SkyLook, SunPath,
};
use cubarium_voxel::{CellEdit, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species};
use serde_json::Value;

const VOXEL_M: f64 = 0.125;
/// The ground's top row: bedrock at 0, soil 1..=GROUND; a model's anchor is the row above.
const GROUND: u32 = 3;
const FOV: f32 = 30.0;
/// Heading that leaves a model's axes the world's (`FinePlace::Free`: forward is +x).
const SQUARE: f32 = std::f32::consts::FRAC_PI_2;

/// A model's colours from its coat: each palette slot its cells name → (base, glow).
fn coat_of(coats: &Value, name: &str) -> Result<Vec<(String, u32, bool)>> {
    let coat = coats.get(name).and_then(|c| c.get("coat")).and_then(Value::as_object).with_context(|| format!("no coat for {name}"))?;
    coat.iter()
        .map(|(slot, v)| {
            let hex = v.get("srgb").and_then(Value::as_str).context("srgb")?;
            let rgb = u32::from_str_radix(hex.trim_start_matches('#'), 16)?;
            Ok((slot.clone(), rgb, v.get("glows").and_then(Value::as_bool).unwrap_or(false)))
        })
        .collect()
}

/// One candidate as a fine model, one voxel a world voxel, its anchor cell's low corner at the
/// model's origin.
fn candidate(lib: &ModelLibrary, coats: &Value, name: &str) -> Result<(Model, [i32; 3], [i32; 3], usize)> {
    let cells = lib.specimen(name).and_then(|m| m.select(f64::INFINITY)).with_context(|| format!("{name} is not in the library"))?;
    let coat = coat_of(coats, name)?;
    let mut palette = Vec::new();
    let mut slot_index = std::collections::HashMap::new();
    for (slot, rgb, glows) in &coat {
        let base = srgb_linear(*rgb);
        slot_index.insert(slot.clone(), palette.len() as u16);
        palette.push(Colour { base, emit: glows.then_some(base) });
    }
    let mut grid = Vec::with_capacity(cells.len());
    let (mut lo, mut hi) = ([i32::MAX; 3], [i32::MIN; 3]);
    for c in cells {
        let slot = model::PALETTE[usize::from(c.material)].0;
        let i = *slot_index.get(slot).with_context(|| format!("{name}: slot {slot} has no coat colour"))?;
        grid.push((c.offset, i, 0u8));
        for a in 0..3 {
            lo[a] = lo[a].min(c.offset[a]);
            hi[a] = hi[a].max(c.offset[a]);
        }
    }
    let spec = ModelSpec { name: name.into(), finest: 1.0, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false };
    let m = Model::build(&spec, Grid::from_cells(grid), palette).map_err(anyhow::Error::msg)?;
    Ok((m, lo, hi, cells.len()))
}

/// The 1 m bar: eight voxels, banded every 0.25 m.
fn ruler() -> Result<Model> {
    let palette = vec![
        Colour { base: srgb_linear(0xE8E6F4), emit: None },
        Colour { base: srgb_linear(0x24204A), emit: None },
    ];
    let cells: Vec<_> = (0..8).map(|y| ([0, y, 0], ((y / 2) % 2) as u16, 0u8)).collect();
    let spec = ModelSpec { name: "ruler".into(), finest: 1.0, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false };
    Model::build(&spec, Grid::from_cells(cells), palette).map_err(anyhow::Error::msg)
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

fn shot(st: &mut Stage, instances: Vec<FineInstance>, focus: [f32; 3], yaw: f32, pitch: f32, across: f32, size: (u32, u32), out: &Path) -> Result<()> {
    st.core.set_fine_instances(instances, LodLook::default(), Some(0));
    st.core.forget_fine_levels();
    st.core.set_fine_clock(0.0);
    let cam = CoreCamera::framing(focus, yaw, pitch, FOV, across, size);
    st.core.set_sky(SkyLook::for_camera(&cam));
    let view = cam.view(size);
    let (gpu, renderer) = st.sink.renderer_parts();
    for _ in 0..3 {
        st.core.render(gpu, renderer, &view, st.look, size)?;
    }
    let (rgba, _) = st.core.render(gpu, renderer, &view, st.look, size)?;
    cubarium_gpu::target::write_png(out, size.0, size.1, &rgba).with_context(|| out.display().to_string())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 5 {
        bail!("build_models_capture LIB COATS SUBJECTS FIGURE OUT [W H]");
    }
    let (lib_root, coats_p, subjects_p, figure_p, out) =
        (PathBuf::from(&a[0]), PathBuf::from(&a[1]), PathBuf::from(&a[2]), PathBuf::from(&a[3]), PathBuf::from(&a[4]));
    let size = match (a.get(5), a.get(6)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (960u32, 720u32),
    };
    let camp_size = (size.0 * 2, size.1 * 5 / 4);
    std::fs::create_dir_all(out.join("panels"))?;
    let lib = ModelLibrary::load(&lib_root, VOXEL_M)?;
    // The 0.25 m set must load too (it is drawn by nothing here).
    let coarse = ModelLibrary::load(&lib_root, 0.25)?;
    eprintln!("library: {} models at 0.125 m, {} at 0.25 m", lib.specimen_names().count(), coarse.specimen_names().count());
    let coats: Value = serde_json::from_str(&std::fs::read_to_string(&coats_p)?)?;
    let subjects: Value = serde_json::from_str(&std::fs::read_to_string(&subjects_p)?)?;

    // Every model once: the candidates, then the figure and the bar.
    let mut names: Vec<String> = lib.specimen_names().map(str::to_string).collect();
    names.sort();
    let mut models = Vec::new();
    let mut extent = std::collections::HashMap::new();
    let mut list = String::new();
    for n in &names {
        let (m, lo, hi, count) = candidate(&lib, &coats, n)?;
        list.push_str(&format!("model\t{n}\tlo {lo:?}\thi {hi:?}\tvoxels {count}\n"));
        extent.insert(n.clone(), (models.len(), lo, hi));
        models.push(m);
    }
    let figure = models.len();
    models.push(cubarium::voxel::fine::fennec(&figure_p, 2)?);
    let bar = models.len();
    models.push(ruler()?);
    let figure_top = models[figure].top;
    list.push_str(&format!("figure\t{}\ttop {:.2} world voxels ({:.3} m)\n", figure_p.display(), figure_top, f64::from(figure_top) * VOXEL_M));

    let ground = (GROUND + 1) as f32;
    let mut key = 0u64;
    let mut put = |model: usize, x: f32, z: f32, heading: f32| {
        key += 1;
        FineInstance { key, model, place: FinePlace::Free { pos: [x, ground, z], heading } }
    };

    // --- the panels: each design on flat ground with the figure and the bar -------------
    let pc = Config { width: 96, height: 32, depth: 96, voxel_m: VOXEL_M, ..Config::default() };
    let world = flat_world(&pc);
    let (flora, fauna) = (Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()));
    let mut device = String::new();
    let mut st = stage(&world, &flora, &fauna, models.clone(), &mut device)?;
    let (cx, cz) = (48.0f32, 30.0f32);
    let subj = subjects.as_object().context("subjects.json")?;
    for (key_s, s) in subj {
        let designs = s.get("designs").and_then(Value::as_object).context("designs")?;
        for (letter, d) in designs {
            let ms: Vec<String> = d.get("models").and_then(Value::as_array).context("models")?.iter().filter_map(|v| v.as_str().map(str::to_string)).collect();
            let mut inst = Vec::new();
            // Lay the design's models left to right, two cells apart.
            let widths: Vec<(usize, [i32; 3], [i32; 3])> = ms.iter().map(|n| extent[n]).collect();
            let total: i32 = widths.iter().map(|(_, lo, hi)| hi[0] - lo[0] + 1).sum::<i32>() + 3 * (widths.len() as i32 - 1);
            let mut x = cx - total as f32 / 2.0;
            let (mut zlo, mut zhi, mut top) = (i32::MAX, i32::MIN, 0);
            let first_x = x;
            for (m, lo, hi) in &widths {
                let ax = (x - lo[0] as f32).round();
                inst.push(put(*m, ax, cz, SQUARE));
                x += (hi[0] - lo[0] + 1 + 3) as f32;
                zlo = zlo.min(lo[2]);
                zhi = zhi.max(hi[2]);
                top = top.max(hi[1] + 1);
            }
            let right = x - 3.0;
            // The figure to the right facing the camera's side, the bar to the left.
            let fz = cz + zlo as f32 + 0.5;
            inst.push(put(figure, (right + 3.0).round() + 0.5, fz, std::f32::consts::PI));
            inst.push(put(bar, (first_x - 3.0).round(), cz + zlo as f32, SQUARE));
            let span = (right + 5.0) - (first_x - 4.0);
            let height = top.max(8) as f32;
            let focus = [(first_x - 4.0 + right + 5.0) * 0.5, ground + height * 0.4, cz + (zlo + zhi) as f32 * 0.5];
            let across = (span * 1.35).max(height * 1.9).max(16.0);
            let name = format!("{key_s}-{letter}.png");
            shot(&mut st, inst, focus, 30.0, 32.0, across, size, &out.join("panels").join(&name))?;
            list.push_str(&format!("panel\t{name}\t{}\n", ms.join(",")));
            eprintln!("{name}: {}", ms.join(", "));
        }
    }
    drop(st);

    // --- the camps: one design of each subject (all A, all B, all C) among plants -------
    let cc = Config { width: 128, height: 48, depth: 112, voxel_m: VOXEL_M, ..Config::default() };
    let world = flat_world(&cc);
    let fc = FloraConfig::default();
    let mut flora = Flora::new(fc.clone());
    let plants: [(Species, f64, i64, u32); 17] = [
        (Species::Vaulttree, 0.8, 24, 74),
        (Species::Bloomcrown, 1.0, 39, 61),
        (Species::Bloomcrown, 0.7, 70, 62),
        (Species::Umbrellafrond, 1.0, 32, 52),
        (Species::Umbrellafrond, 0.6, 84, 54),
        (Species::Lanternberry, 1.0, 50, 62),
        (Species::Glowcap, 1.0, 44, 58),
        (Species::Velvetpad, 1.0, 76, 56),
        (Species::Stonecushion, 1.0, 30, 40),
        (Species::Springturf, 1.0, 36, 46),
        (Species::Springturf, 1.0, 38, 48),
        (Species::Springturf, 1.0, 62, 54),
        (Species::Springturf, 1.0, 64, 52),
        (Species::Springturf, 1.0, 84, 38),
        (Species::Siphonreed, 1.0, 88, 46),
        (Species::Bloomcrown, 0.4, 28, 32),
        (Species::Umbrellafrond, 0.8, 86, 28),
    ];
    for &(sp, f, x, z) in &plants {
        let wood = fc.species(sp).wood_max * f;
        if !flora.apply(&world, FloraCommand::Seed { x, z, species: sp, wood }) {
            eprintln!("could not seed {sp:?} at {x},{z}");
        }
    }
    let fauna = Fauna::new(FaunaConfig::default());
    let mut st = stage(&world, &flora, &fauna, models.clone(), &mut String::new())?;
    for letter in ["a", "b", "c"] {
        let pick = |s: &str, i: usize| -> Option<(usize, [i32; 3], [i32; 3])> {
            let n = subj.get(s)?.get("designs")?.get(letter)?.get("models")?.as_array()?.get(i)?.as_str()?;
            extent.get(n).copied()
        };
        let mut inst = Vec::new();
        // (subject, model index in the design, anchor x, anchor z)
        let layout: [(&str, usize, f32, f32); 8] = [
            ("store", 0, 44.0, 36.0),
            ("bench", 0, 56.0, 37.0),
            ("rack", 0, 66.0, 40.0),
            ("latrine", 0, 78.0, 32.0),
            ("beacon", 0, 42.0, 52.0),
            ("marks", 0, 54.0, 47.0),
            ("marks", 1, 34.0, 49.0),
            ("marks", 2, 49.0, 57.0),
        ];
        for &(s, i, x, z) in &layout {
            if let Some((m, _, _)) = pick(s, i) {
                inst.push(put(m, x, z, SQUARE));
            }
        }
        // three colonists: one at the bench, one on the rack's face, one walking out
        for &(x, z, h) in &[(58.5f32, 35.5f32, std::f32::consts::PI), (66.5, 40.5, 2.7), (49.5, 44.5, 2.2)] {
            inst.push(put(figure, x, z, h));
        }
        inst.push(put(bar, 38.0, 34.0, SQUARE));
        let name = format!("camp-{letter}.png");
        shot(&mut st, inst, [58.0, ground + 2.0, 46.0], 30.0, 36.0, 60.0, camp_size, &out.join("panels").join(&name))?;
        list.push_str(&format!("panel\t{name}\tcamp, every subject's design {letter}\n"));
        eprintln!("{name}");
    }
    std::fs::write(out.join("panels.txt"), list)?;
    std::fs::write(out.join("device.txt"), device)?;
    Ok(())
}
