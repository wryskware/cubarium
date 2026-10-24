//! FINE-VOXEL trial capture (2026-10-23): fine voxel models drawn at a constant on-screen
//! voxel size from their level chains (`cubarium_gpu::fine`, the free camera's
//! `RenderCore::set_fine`), against today's drawing, headless (never a window). Built only with
//! `--features rtx` (the app's hardware sun where the device has ray queries).
//!
//! ```text
//! fine_voxel_capture models|smoke|run|transitions-smoke|transitions OUT --config TOML --save DIR --models DIR --fennec VOX [--n N] [--seconds S]
//! ```
//!
//! The scene: the save's world and plants (the founded wide world), and `N` (300) of each of
//! - adult **frondgrazers** (introduced, every frondgrazer then an adult, two in three cropping:
//!   today's figures with today's rig and clips; the trial's fine model follows each figure's
//!   anchor, axes, bones and fade: `FinePlace::Figure`);
//! - adult **bloomcrowns** with a full ripe fruit (seeded, the crop scripted ripe, as
//!   `bloomcrown_fruit_capture` scripts it; the save's own bloomcrowns left out): today's plant
//!   pass, or the trial's fine model, its fruit dressed at the fine grid
//!   (`cubarium::voxel::fruit::dress`), swaying with today's plant tip (`FinePlace::Plant`);
//! - **fennec colonists** (the TRELLIS.2 mesh voxelised at 7.8 mm, standing still): no model
//!   today, so the today arm draws its chain's world-voxel level.
//!
//! Arms: `today`, the trial at about 2 and 4 px a voxel (`LodLook::target_px`), and the trial
//! with every instance at the world's voxel (`matched`). Framings: close (24 voxels across),
//! normal (80), far (320), whole world (the cost table only), each a slow dolly (the across
//! 1.12x to 0.89x over the clip, so levels change and fade).
//!
//! - `transitions OUT`: 4K per arm, natural | level tint, 4 px target. Continuous
//!   close/far/close zoom and a mid-zoom herd pan; CSV tile-submission counts prove fades occurred.
//!   Four guarded native-pixel tiles reuse the targets to stay within a 4 GiB GPU budget.
//!   `transitions-smoke` runs these at 160 x 90 first. `--save fresh` founds the config's
//!   world at seed 53 without needing the older trial's save schema.
//! - `models OUT`: the models alone (`models.txt`), no device.
//! - `smoke OUT`: 160 x 90, three frames an arm and framing, 40 of each model: everything a
//!   run writes, small, and a PNG of each clip (the first GPU step).
//! - `run OUT`: 3840 x 2160. Per framing an MP4 (x264 yuv444p crf 12) of four 1920 x 1080 cells
//!   at true pixels (the 4K frame's centre) under big labels: today, trial 2 px, trial 4 px, and
//!   at normal the matched arm (at close and far the trial at 2 px, the whole frame at half
//!   size); a still of each; the motion clip (three frondgrazers on flat ground through a
//!   cropping bout, a walk and a rest, today | trial); the cost table (`cost.txt`: GPU ms by
//!   pass, median of 5 after 2, and VRAM, at close, normal, far and whole world, today vs
//!   trial), and every model's memory per level (`models.txt`). Writes `OUT/DONE` last.

use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::figure::PlantDraw;
use cubarium::voxel::model;
use cubarium::voxel::fine::{read_fvx, frondgrazer, bloomcrown, fennec};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::fine::{LodLook, Model};
use cubarium_gpu::wgpu_backend::mesh_core::rtx::RtxPipelines;
use cubarium_gpu::wgpu_backend::render_core::{
    CoreCamera, CoreLook, CoreTimes, CoreView, FineInstance, FinePlace, FineScene, FineStats, RenderCore, SkyLook, SunPath,
};
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_fauna::{Animal, Command as FaunaCommand, Fauna, FaunaConfig, FaunaView, Founder, StartingStores, State};
use cubarium_voxel_flora::{Crop, CropPhase, CrownCache, Flora, FloraConfig, FloraView, Species, Stand};

const FPS: u32 = 60;
const HZ: f64 = cubarium_voxel::TICK_HZ as f64;
const FOV: f32 = 35.0;
const YAW: f32 = 25.0;
const PITCH: f32 = 32.0;
const FONT: &str = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf";
/// The labels' header band over each cell, pixels.
const BAND: u32 = 84;

// --- the models ---------------------------------------------------------------------------

const FROND: usize = 0;
const BLOOM: usize = 1;
const FENNEC: usize = 2;

fn model_table(models: &[Model], files: &[(&str, f32, usize)]) -> String {
    let mut s = String::from("model memory per level (device: faces 8 B each + palette 32 B an entry; the dense grids are CPU-side only)\n");
    for (m, (src, voxel_m, cells)) in models.iter().zip(files) {
        s.push_str(&format!(
            "{}: {src}, finest {:.4} m ({} voxels set at the finest), {} levels, {} palette entries ({} B), top {:.2} world voxels\n",
            m.name,
            voxel_m,
            cells,
            m.levels.len(),
            m.palette.len(),
            m.palette.len() * 32,
            m.top
        ));
        for (k, l) in m.levels.iter().enumerate() {
            s.push_str(&format!(
                "  level {k}: voxel {:.4} m ({:.4} world voxels), box {}x{}x{}, {} voxels, {} faces, {:.1} KiB\n",
                l.size * 0.125,
                l.size,
                l.dims[0],
                l.dims[1],
                l.dims[2],
                l.voxels,
                l.faces.len(),
                l.bytes() as f64 / 1024.0
            ));
        }
        s.push_str(&format!("  all levels: {:.2} MiB\n", m.bytes() as f64 / (1024.0 * 1024.0)));
    }
    s
}

// --- the scene ----------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    /// The stands staged: the save's (its bloomcrowns left out) and the seeded adults, ripe.
    stands: Vec<Stand>,
    seeded: HashSet<u64>,
    /// The animals staged (every frondgrazer an adult), and their scripted states.
    animals: Vec<Animal>,
    /// Each fennec's anchor (world voxels) and heading.
    fennecs: Vec<([f32; 3], f32)>,
    /// Where the close and normal views look.
    hero: [f32; 3],
    /// The plants' sway exponent and whether stands are turned (`[plants]`).
    exponent: f32,
    turn: bool,
    /// A walking body's step a tick, metres (the motion clip), and which bodies walk.
    walk: Option<(f64, Vec<u64>)>,
}

/// A stand drawn ripe: full foliage and moisture, a full fruit hanging
/// (`bloomcrown_fruit_capture`'s `Look::Ripe { fill: 1 }`).
fn ripe(mut s: Stand, fc: &FloraConfig) -> Stand {
    let sc = fc.species(s.species);
    s.moisture = 1.0;
    let want = sc.alpha * s.wood;
    let k = if s.foliage > 0.0 { want / s.foliage } else { 0.0 };
    for v in &mut s.layer_stock {
        *v *= k;
    }
    s.foliage = want;
    s.crop = Crop { phase: CropPhase::Fruit, flower_left_s: 0.0, visits: 3, to_make: 0.0 };
    s.fruit = sc.fruit_cap;
    s.fruit_rest_s = 0.0;
    s.nectar = 0.0;
    s
}

/// A dry column's surface near `(x, z)` (the highest solid with no water over it), or `None`.
fn dry(world: &World, x: i64, z: u32) -> Option<u32> {
    let v = world.view();
    let y = v.surface_y(x, z)?;
    (y + 2 < world.config().height && v.free_at(x, y + 1, z) <= 0.0).then_some(y)
}

fn script_states(animals: &mut [Animal]) {
    for a in animals.iter_mut().filter(|a| a.founder == Some(Founder::Browser)) {
        // Two in three cropping, the rest resting (idles after the hold).
        a.state = if a.id % 3 == 0 { State::Resting } else { State::Cropping };
    }
}

fn build_scene(cfg: &VoxelConfig, save: &Path, n: usize) -> Result<Scene> {
    let (world, mut flora, mut fauna) = if save == Path::new("fresh") {
        // Explicit fresh founding avoids depending on an older trial's save schema.
        let prepared = cubarium_session::prepare_new(&cfg.sim, &cubarium_session::WorldSpec {
            seed: Some(53), ..Default::default()
        })?;
        (prepared.world, prepared.flora, prepared.fauna)
    } else {
        let s = cubarium_voxel_sim::saved::load(save, &[]).map_err(anyhow::Error::msg)?;
        (s.world, s.flora, s.fauna)
    };
    let (w, d) = (world.config().width, world.config().depth);
    let mut rng = Rng(0x00F1_5E70_C5E1);
    // The hero spot: the dry column nearest the world's middle.
    let (hx, hz) = {
        let mut best = None;
        'find: for r in 0..(w.max(d) as i64) {
            for dz in -r..=r {
                for dx in -r..=r {
                    let (x, z) = (i64::from(w / 2) + dx, i64::from(d / 2) + dz);
                    if z < 6 || z >= i64::from(d) - 6 {
                        continue;
                    }
                    if dry(&world, x, z as u32).is_some() {
                        best = Some((x, z as u32));
                        break 'find;
                    }
                }
            }
        }
        best.context("no dry column")?
    };
    let hy = dry(&world, hx, hz).unwrap_or(0);
    let hero = [hx as f32 + 0.5, hy as f32 + 2.0, hz as f32 + 0.5];
    let fc = flora.view().config.clone();
    let before: HashSet<u64> = flora.view().stands.iter().map(|s| s.id).collect();
    let wood = fc.species(Species::Bloomcrown).wood_max;
    // The hero's cluster first, then anywhere dry.
    let mut sites: Vec<(i64, u32)> = vec![(hx + 3, hz), (hx - 4, hz + 2)];
    let (mut placed, mut tries) = (0, 0);
    while placed < n && tries < n * 40 {
        let (x, z) = sites.pop().unwrap_or_else(|| (rng.below(u64::from(w)) as i64, 4 + rng.below(u64::from(d - 8)) as u32));
        tries += 1;
        if dry(&world, x, z).is_some() && flora.apply(&world, cubarium_voxel_flora::Command::Seed { x, z, species: Species::Bloomcrown, wood }) {
            placed += 1;
        }
    }
    let seeded: HashSet<u64> = flora.view().stands.iter().map(|s| s.id).filter(|id| !before.contains(id)).collect();
    eprintln!("seeded {} adult bloomcrowns in {tries} tries", seeded.len());
    let stands: Vec<Stand> = flora
        .view()
        .stands
        .iter()
        .filter(|s| s.species != Species::Bloomcrown || seeded.contains(&s.id))
        .map(|s| if seeded.contains(&s.id) { ripe(s.clone(), &fc) } else { s.clone() })
        .collect();
    // The frondgrazers: the hero's two, then anywhere dry.
    let mut sites: Vec<(i64, u32)> = vec![(hx - 1, hz + 1), (hx + 1, hz - 2)];
    let (mut placed, mut tries) = (0, 0);
    while placed < n && tries < n * 40 {
        let (x, z) = sites.pop().unwrap_or_else(|| (rng.below(u64::from(w)) as i64, 4 + rng.below(u64::from(d - 8)) as u32));
        tries += 1;
        let heading_rad = rng.unit() * std::f64::consts::TAU;
        if dry(&world, x, z).is_some()
            && fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad })
        {
            placed += 1;
        }
    }
    eprintln!("introduced {placed} frondgrazers in {tries} tries");
    let adult = fauna.view().config.founder(Founder::Browser).core.body_max;
    let mut animals = fauna.view().animals.to_vec();
    for a in animals.iter_mut().filter(|a| a.founder == Some(Founder::Browser)) {
        a.body = adult;
    }
    script_states(&mut animals);
    // The fennecs: the hero's two, then anywhere dry.
    let mut fennecs = Vec::new();
    let mut sites: Vec<(i64, u32)> = vec![(hx + 1, hz + 2), (hx - 2, hz - 1)];
    let mut tries = 0;
    while fennecs.len() < n && tries < n * 40 {
        let (x, z) = sites.pop().unwrap_or_else(|| (rng.below(u64::from(w)) as i64, 4 + rng.below(u64::from(d - 8)) as u32));
        tries += 1;
        if let Some(y) = dry(&world, x, z) {
            fennecs.push(([x as f32 + 0.5, y as f32 + 1.0, z as f32 + 0.5], (rng.unit() * std::f64::consts::TAU) as f32));
        }
    }
    Ok(Scene {
        world,
        flora,
        fauna,
        stands,
        seeded,
        animals,
        fennecs,
        hero,
        exponent: cfg.plants.bend_exponent as f32,
        turn: cfg.plants.turn,
        walk: None,
    })
}

/// The motion clip's scene: three adult frondgrazers in a row on flat ground.
fn motion_scene(cfg: &VoxelConfig) -> Result<Scene> {
    let wcfg = Config { width: 48, height: 12, depth: 24, voxel_m: 0.125, ..Config::default() };
    let mut world = World::empty(wcfg.clone());
    for z in 0..wcfg.depth {
        for x in 0..i64::from(wcfg.width) {
            for y in 0..2 {
                let material = if y == 0 { Material::Bedrock } else { Material::Soil };
                world.apply(VoxelCommand::SetMaterial { x, y, z, material });
            }
        }
    }
    let flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (i, x) in [14i64, 22, 30].into_iter().enumerate() {
        let heading_rad = std::f64::consts::FRAC_PI_2 + 0.35 * (i as f64 - 1.0);
        ensure!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z: 12, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad }));
    }
    let adult = fauna.view().config.founder(Founder::Browser).core.body_max;
    let mut animals = fauna.view().animals.to_vec();
    for a in &mut animals {
        a.body = adult;
        a.state = State::Resting;
    }
    let ids = animals.iter().map(|a| a.id).collect();
    Ok(Scene {
        world,
        flora,
        fauna,
        stands: Vec::new(),
        seeded: HashSet::new(),
        animals,
        fennecs: Vec::new(),
        hero: [22.5, 3.0, 12.5],
        exponent: cfg.plants.bend_exponent as f32,
        turn: cfg.plants.turn,
        walk: Some((0.5 / HZ, ids)),
    })
}

/// The motion clip's script: rest, a cropping bout, rest, a walk, rest (idles after the hold).
const MOTION: [(f64, State); 5] = [(0.0, State::Resting), (1.0, State::Cropping), (6.0, State::Resting), (7.5, State::Walking), (9.5, State::Resting)];
const MOTION_S: f64 = 13.0;

fn stage(sink: &mut VoxelGpuSink, scene: &Scene, tick: u64) -> Result<()> {
    let mut wv = scene.world.view();
    wv.tick = tick;
    let fv = FloraView { stands: &scene.stands, crowns: CrownCache::none(), ..scene.flora.view() };
    let av = FaunaView { animals: &scene.animals, ..scene.fauna.view() };
    let started = Instant::now();
    loop {
        let staged = sink.stage_view(&wv, fv, av);
        sink.render()?;
        if staged && !sink.light_pending() {
            return Ok(());
        }
        if started.elapsed().as_secs() > 60 {
            bail!("the sky plane never arrived");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

// --- the arms -----------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Arm {
    Today,
    Trial(f32),
    Matched,
}

impl Arm {
    fn name(self) -> String {
        match self {
            Arm::Today => "today".into(),
            Arm::Trial(px) => format!("trial-{px:.0}px"),
            Arm::Matched => "matched".into(),
        }
    }
}

/// The fine instances `arm` draws (and its forced level), and whether the plant pass leaves
/// the bloomcrowns out.
fn instances(scene: &Scene, sink: &VoxelGpuSink, arm: Arm) -> (Vec<FineInstance>, Option<u8>, bool) {
    let mut out = Vec::new();
    for (i, &(pos, heading)) in scene.fennecs.iter().enumerate() {
        out.push(FineInstance { key: 1 << 40 | i as u64, model: FENNEC, place: FinePlace::Free { pos, heading } });
    }
    if arm == Arm::Today {
        // No fennec today: its chain's world-voxel level stands in.
        return (out, Some(u8::MAX), false);
    }
    for a in scene.animals.iter().filter(|a| a.founder == Some(Founder::Browser)) {
        out.push(FineInstance { key: 2 << 40 | a.id, model: FROND, place: FinePlace::Figure { id: a.id } });
    }
    for s in sink.plant_slots().into_iter().filter(|s| scene.seeded.contains(&s.stand)) {
        let quarter = if scene.turn { model::plant_quarter(s.stand) } else { 0 };
        out.push(FineInstance {
            key: 3 << 40 | s.stand,
            model: BLOOM,
            place: FinePlace::Plant {
                root: [s.root[0] as f32, s.root[1] as f32, s.root[2] as f32],
                quarter,
                plant: Some(s.plant),
                exponent: scene.exponent,
                top: s.top as f32,
            },
        });
    }
    (out, (arm == Arm::Matched).then_some(u8::MAX), true)
}

fn set_arm(sink: &mut VoxelGpuSink, core: &mut RenderCore, scene: &Scene, arm: Arm, tick: u64) -> Result<()> {
    // The plant list first (the slots name the plants the next list numbers).
    let hide = arm != Arm::Today;
    sink.set_hidden_plant_species(hide.then_some(Species::Bloomcrown));
    stage(sink, scene, tick)?;
    let (list, level, _) = instances(scene, sink, arm);
    let look = LodLook { target_px: if let Arm::Trial(px) = arm { px } else { 2.0 }, ..LodLook::default() };
    core.set_fine_instances(list, look, level);
    core.forget_fine_levels();
    Ok(())
}

// --- frames and video ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Framing {
    name: &'static str,
    across: f32,
}

const FRAMINGS: [Framing; 3] = [Framing { name: "close", across: 24.0 }, Framing { name: "normal", across: 80.0 }, Framing { name: "far", across: 320.0 }];

fn camera(focus: [f32; 3], across: f32, t: f64, length: f64, size: (u32, u32)) -> CoreCamera {
    // The dolly: 1.12x to 0.89x the across, eased.
    let s = (t / length.max(1e-6)).clamp(0.0, 1.0) as f32;
    let e = s * s * (3.0 - 2.0 * s);
    let k = 1.12 * (0.89f32 / 1.12).powf(e);
    CoreCamera::framing(focus, YAW, PITCH, FOV, across * k, size)
}

/// The frame's centre `cw x ch` (RGB).
fn crop(rgba: &[u8], size: (u32, u32), cw: u32, ch: u32) -> Vec<u8> {
    let (x0, y0) = ((size.0 - cw) / 2, (size.1 - ch) / 2);
    let mut out = Vec::with_capacity((cw * ch * 3) as usize);
    for y in y0..y0 + ch {
        let row = &rgba[((y * size.0 + x0) * 4) as usize..((y * size.0 + x0 + cw) * 4) as usize];
        out.extend(row.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
    }
    out
}

/// The whole frame at half size (RGB, 2 x 2 means).
fn half(rgba: &[u8], size: (u32, u32)) -> Vec<u8> {
    let (w, h) = (size.0 / 2, size.1 / 2);
    let mut out = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let at = |dx: u32, dy: u32| u32::from(rgba[(((2 * y + dy) * size.0 + 2 * x + dx) * 4 + c) as usize]);
                out.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
            }
        }
    }
    out
}

/// A lossless intermediate: RGB frames in on stdin.
struct Pipe {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Pipe {
    fn new(path: &Path, w: u32, h: u32) -> Result<Pipe> {
        let mut child = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{h}"), "-r", &FPS.to_string(), "-i", "-"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-qp", "0", "-pix_fmt", "yuv444p"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .context("ffmpeg")?;
        let stdin = child.stdin.take();
        Ok(Pipe { child, stdin })
    }
    fn put(&mut self, rgb: &[u8]) -> Result<()> {
        self.stdin.as_mut().context("closed")?.write_all(rgb)?;
        Ok(())
    }
    fn finish(mut self) -> Result<()> {
        drop(self.stdin.take());
        ensure!(self.child.wait()?.success(), "ffmpeg failed");
        Ok(())
    }
}

/// Four cells (each `cw x ch`, labelled) in a 2 x 2 grid, x264 yuv444p crf 12.
fn compose(out: &Path, cells: &[(PathBuf, String)], dir: &Path) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-loglevel", "error"]);
    for (p, _) in cells {
        cmd.arg("-i").arg(p);
    }
    let mut graph = String::new();
    for (i, (_, label)) in cells.iter().enumerate() {
        let file = dir.join(format!("label-{i}.txt"));
        std::fs::write(&file, label)?;
        graph.push_str(&format!(
            "[{i}:v]pad=iw:ih+{BAND}:0:{BAND}:color=0x0c0a1c,drawtext=fontfile={FONT}:textfile={}:fontcolor=white:fontsize=50:x=28:y=17[c{i}];",
            file.display()
        ));
    }
    let n = cells.len();
    let layout = ["0_0", "w0_0", "0_h0", "w0_h0"][..n].join("|");
    let ins: String = (0..n).map(|i| format!("[c{i}]")).collect();
    graph.push_str(&format!("{ins}xstack=inputs={n}:layout={layout}[v]"));
    let status = cmd
        .args(["-filter_complex", &graph, "-map", "[v]", "-c:v", "libx264", "-preset", "slow", "-crf", "12", "-pix_fmt", "yuv444p"])
        .arg(out)
        .status()?;
    ensure!(status.success(), "ffmpeg compose {}", out.display());
    Ok(())
}

fn still(mp4: &Path, at_s: f64, png: &Path) -> Result<()> {
    let status = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-ss", &format!("{at_s:.2}"), "-i"])
        .arg(mp4)
        .args(["-frames:v", "1"])
        .arg(png)
        .status()?;
    ensure!(status.success(), "ffmpeg still {}", png.display());
    Ok(())
}

struct Run {
    out: PathBuf,
    size: (u32, u32),
    look: CoreLook,
    log: String,
    t0: Instant,
}

impl Run {
    fn note(&mut self, s: String) {
        eprintln!("{s}");
        self.log.push_str(&s);
        self.log.push('\n');
    }
}

/// One arm's clip at one framing: its frames' centre crops (and, `whole`, the frame at half
/// size) into lossless intermediates, and (`smoke`) its last frame as a PNG.
#[allow(clippy::too_many_arguments)]
fn clip(
    run: &mut Run,
    sink: &mut VoxelGpuSink,
    core: &mut RenderCore,
    scene: &mut Scene,
    focus: [f32; 3],
    across: f32,
    arm: Arm,
    length: f64,
    name: &str,
    whole: bool,
    smoke: bool,
) -> Result<()> {
    let size = run.size;
    let base = 1000u64;
    set_arm(sink, core, scene, arm, base)?;
    let frames = if smoke { 3 } else { (length * f64::from(FPS)).round() as u32 };
    let (cw, ch) = (size.0 / 2, size.1 / 2);
    let mut crop_pipe = Some(Pipe::new(&run.out.join("parts").join(format!("{name}-{}.mkv", arm.name())), cw, ch)?);
    let mut half_pipe = if whole { Some(Pipe::new(&run.out.join("parts").join(format!("{name}-{}-whole.mkv", arm.name())), cw, ch)?) } else { None };
    let film0 = Instant::now();
    let mut last_tick = None;
    let started = Instant::now();
    let original: Vec<Animal> = scene.animals.clone();
    for f in 0..frames {
        let t = f64::from(f) / f64::from(FPS);
        let tick = base + (t * HZ).floor() as u64;
        if last_tick != Some(tick) {
            if let Some((step, ids)) = &scene.walk {
                // The motion clip's script, and a walking body's step along its heading.
                let s = (tick - base) as f64 / HZ;
                let &(_, state) = MOTION.iter().rev().find(|m| s >= m.0).unwrap_or(&MOTION[0]);
                for a in scene.animals.iter_mut().filter(|a| ids.contains(&a.id)) {
                    a.state = state;
                    if state == State::Walking && last_tick.is_some() {
                        let (sh, chh) = a.pose.heading_rad.sin_cos();
                        a.pose.x += step * sh;
                        a.pose.z += step * chh;
                    }
                }
            }
            stage(sink, scene, tick)?;
            last_tick = Some(tick);
        }
        sink.set_presenter_clock(Some(film0 + Duration::from_secs_f64(t)));
        sink.set_clock(tick, (t * HZ).fract());
        sink.render()?;
        core.set_fine_clock(t);
        let cam = camera(focus, across, t, length, size);
        core.set_sky(SkyLook::for_camera(&cam));
        let view = cam.view(size);
        let (gpu, renderer) = sink.renderer_parts();
        let warm = if f == 0 { 4 } else { 0 };
        for _ in 0..warm {
            core.render(gpu, renderer, &view, run.look, size)?;
        }
        let (rgba, _) = core.render(gpu, renderer, &view, run.look, size)?;
        if smoke && f + 1 == frames {
            cubarium_gpu::target::write_png(&run.out.join(format!("{name}-{}.png", arm.name())), size.0, size.1, &rgba)?;
        }
        if let Some(p) = &mut crop_pipe {
            p.put(&crop(&rgba, size, cw, ch))?;
        }
        if let Some(p) = &mut half_pipe {
            p.put(&half(&rgba, size))?;
        }
    }
    if let Some(p) = crop_pipe {
        p.finish()?;
    }
    if let Some(p) = half_pipe {
        p.finish()?;
    }
    scene.animals = original;
    let st = core.fine_stats().unwrap_or_default();
    run.note(format!(
        "  {name} {}: {frames} frames in {:.1} s; fine: {} instances, {} entries, {} draws, {} faces, by level {:?}, {} fading, {} dropped",
        arm.name(),
        started.elapsed().as_secs_f64(),
        st.instances,
        st.entries,
        st.draws,
        st.faces,
        st.per_level,
        st.fading,
        st.dropped
    ));
    Ok(())
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// The median GPU times of 5 frames after 2, at a still camera.
fn steady(core: &mut RenderCore, sink: &VoxelGpuSink, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Result<CoreTimes> {
    let (gpu, renderer) = sink.renderer_parts();
    let mut all = Vec::new();
    for i in 0..7 {
        let (_, t) = core.render(gpu, renderer, view, look, size)?;
        if let (true, Some(t)) = (i >= 2, t) {
            all.push(t);
        }
    }
    let med = |f: &dyn Fn(&CoreTimes) -> f64| median(all.iter().map(f).collect());
    Ok(CoreTimes {
        primary: med(&|t| t.primary),
        raster: med(&|t| t.raster),
        shade: med(&|t| t.shade),
        extra: med(&|t| t.extra),
        water: med(&|t| t.water),
        plants: med(&|t| t.plants),
        plant_vis: med(&|t| t.plant_vis),
        figures: med(&|t| t.figures),
        atmos: med(&|t| t.atmos),
        bloom: med(&|t| t.bloom),
        resolve: med(&|t| t.resolve),
        ..CoreTimes::default()
    })
}

/// The device's allocations (wgpu's allocator report), and the process's memory on the GPU as
/// `nvidia-smi` sees it (MiB), when it lists it.
fn vram(sink: &VoxelGpuSink) -> (u64, u64, Option<u64>) {
    let (gpu, _) = sink.renderer_parts();
    let (a, r) = gpu.device.generate_allocator_report().map_or((0, 0), |r| (r.total_allocated_bytes, r.total_reserved_bytes));
    let pid = std::process::id().to_string();
    let smi = Command::new("nvidia-smi")
        .args(["--query-compute-apps=pid,used_memory", "--format=csv,noheader,nounits"])
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout).lines().find_map(|l| {
                let mut it = l.split(',').map(str::trim);
                (it.next() == Some(pid.as_str())).then(|| it.next().and_then(|m| m.parse().ok())).flatten()
            })
        });
    (a, r, smi)
}

fn cost(run: &mut Run, sink: &mut VoxelGpuSink, core: &mut RenderCore, scene: &Scene) -> Result<()> {
    let size = run.size;
    let p = sink.params();
    let whole_focus = [p.width as f32 * 0.5, scene.hero[1], p.depth as f32 * 0.5];
    let framings = [("close", scene.hero, 24.0), ("normal", scene.hero, 80.0), ("far", scene.hero, 320.0), ("whole world", whole_focus, p.width as f32 * 1.05)];
    let mut table = String::from(
        "framing      | arm        | frame ms | primary | water | plants | animals+fine | sky | bloom | fine instances | faces drawn | levels in view (0 finest) | device alloc MiB | nvidia-smi MiB\n",
    );
    for (name, focus, across) in framings {
        for arm in [Arm::Today, Arm::Trial(2.0), Arm::Trial(4.0)] {
            set_arm(sink, core, scene, arm, 1000)?;
            sink.set_clock(1000, 0.0);
            sink.render()?;
            let cam = CoreCamera::framing(focus, YAW, PITCH, FOV, across, size);
            core.set_sky(SkyLook::for_camera(&cam));
            let view = cam.view(size);
            core.set_fine_clock(0.0);
            let t = steady(core, sink, &view, run.look, size)?;
            let st = core.fine_stats().unwrap_or_default();
            let (alloc, _, smi) = vram(sink);
            table.push_str(&format!(
                "{name:12} | {:10} | {:8.2} | {:7.2} | {:5.2} | {:6.2} | {:12.2} | {:3.2} | {:5.2} | {:14} | {:11} | {:?} | {:16.0} | {}\n",
                arm.name(),
                t.frame(),
                t.primary,
                t.water,
                t.plants,
                t.figures,
                t.atmos,
                t.bloom,
                st.instances,
                st.faces,
                st.per_level,
                alloc as f64 / (1024.0 * 1024.0),
                smi.map_or("-".to_string(), |m| m.to_string())
            ));
        }
    }
    let st = core.fine_stats().unwrap_or_default();
    table.push_str(&format!("the fine pass's model buffers (every model, every level): {:.2} MiB\n", st.model_bytes as f64 / (1024.0 * 1024.0)));
    run.note(table.clone());
    std::fs::write(run.out.join("cost.txt"), table)?;
    Ok(())
}

// --- main ---------------------------------------------------------------------------------

struct Args {
    mode: String,
    out: PathBuf,
    config: PathBuf,
    save: PathBuf,
    models: PathBuf,
    fennec: PathBuf,
    n: usize,
    seconds: f64,
}

fn args() -> Result<Args> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let usage = "fine_voxel_capture models|smoke|run|transitions-smoke|transitions OUT --config TOML --save DIR --models DIR --fennec VOX [--n N] [--seconds S]";
    if a.len() < 2 {
        bail!("{usage}");
    }
    let flag = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    let need = |k: &str| flag(k).with_context(|| format!("{k}: {usage}"));
    Ok(Args {
        mode: a[0].clone(),
        out: PathBuf::from(&a[1]),
        config: PathBuf::from(need("--config")?),
        save: PathBuf::from(need("--save")?),
        models: PathBuf::from(need("--models")?),
        fennec: PathBuf::from(need("--fennec")?),
        n: flag("--n").map(|s| s.parse()).transpose()?.unwrap_or(300),
        seconds: flag("--seconds").map(|s| s.parse()).transpose()?.unwrap_or(6.0),
    })
}

fn new_sink(cfg: &VoxelConfig, world: &World) -> Result<VoxelGpuSink> {
    let mut cfg = cfg.clone();
    cfg.sim.world = world.config().clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(&cfg), ..VoxelGpuSinkOptions::default() },
    )?;
    Ok(sink)
}

fn new_core(run: &mut Run, sink: &mut VoxelGpuSink, scene: &mut Scene, models: &[Model]) -> Result<RenderCore> {
    stage(sink, scene, 1000)?;
    let (gpu, renderer) = sink.renderer_parts();
    let mut core = RenderCore::new(gpu, renderer)?;
    core.sync_meshes(gpu, renderer, sink.cells())?;
    if gpu.ray_queries() {
        let pipes = RtxPipelines::build(gpu, core.mesh_pipelines())?;
        core.set_hardware_sun(gpu, pipes)?;
    } else {
        run.look.sun = SunPath::March;
    }
    core.set_fine(gpu, renderer, Some(FineScene { models: models.to_vec(), ..FineScene::default() }))?;
    // Warm at the bounded first-step size; full frames are allocated by the caller.
    let warm_size = (160, 90);
    let first = CoreCamera::framing(scene.hero, YAW, PITCH, FOV, 80.0, warm_size).view(warm_size);
    core.render(gpu, renderer, &first, run.look, warm_size)?;
    run.note(format!(
        "device {} (ray queries {}, hardware sun drawn {}); world {}x{}x{}; {} animals, {} stands staged",
        gpu.name,
        gpu.ray_queries(),
        core.hardware_sun_drawn(),
        renderer.params().width,
        renderer.params().height,
        renderer.params().depth,
        scene.animals.len(),
        scene.stands.len()
    ));
    Ok(core)
}

/// A continuous camera path; a full close/far/close cycle or a translation across
/// the founded herd. Fine-instance keys and the LoD book persist for the entire clip.
fn transition_camera(focus: [f32; 3], mode: &str, phase: f32, size: (u32, u32)) -> CoreCamera {
    if mode == "zoom" {
        let ease = 0.5 - 0.5 * (std::f32::consts::TAU * phase).cos();
        let across = 16.0 * (512.0f32 / 16.0).powf(ease);
        CoreCamera::framing(focus, YAW, PITCH, FOV, across, size)
    } else {
        let ease = phase * phase * (3.0 - 2.0 * phase);
        let p = [focus[0] - 120.0 + 240.0 * ease, focus[1], focus[2]];
        CoreCamera::framing(p, YAW, PITCH, FOV, 80.0, size)
    }
}

/// A subfrustum at the original pixel pitch. The rays' per-pixel derivatives do
/// not change; the clip transform maps the requested rectangle onto the tile target.
fn tile_view(view: &CoreView, full: (u32, u32), origin: [f32; 2], size: (u32, u32)) -> CoreView {
    let mut tile = *view;
    for k in 0..3 {
        tile.rays.origin[k] += view.rays.origin_x[k] * origin[0] + view.rays.origin_y[k] * origin[1];
        tile.rays.dir[k] += view.rays.dir_x[k] * origin[0] + view.rays.dir_y[k] * origin[1];
    }
    let sx = full.0 as f32 / size.0 as f32;
    let sy = full.1 as f32 / size.1 as f32;
    for (col, old) in tile.view_proj.iter_mut().zip(view.view_proj) {
        col[0] = sx * old[0] + (sx - 2.0 * origin[0] / size.0 as f32 - 1.0) * old[3];
        col[1] = sy * old[1] + (1.0 - sy + 2.0 * origin[1] / size.1 as f32) * old[3];
    }
    tile
}

/// Render 4K at its native pixel pitch in four guarded tiles, reusing one GPU
/// target set. The trial's older full-frame allocation was over 5 GiB; tiles keep
/// this capture within the requested 4 GiB lane budget. Guard pixels carry bloom
/// and screen-neighbour water across the joins; only the interior is copied.
fn transition_render(core: &mut RenderCore, gpu: &cubarium_gpu::Gpu,
    renderer: &cubarium_gpu::voxel::VoxelRenderer, view: &CoreView, look: CoreLook,
    size: (u32, u32)) -> Result<(Vec<u8>, FineStats)> {
    if size.0 <= 160 {
        let (rgba, _) = core.render(gpu, renderer, view, look, size)?;
        return Ok((rgba, core.fine_stats().unwrap_or_default()));
    }
    let guard = 64u32;
    let cell = (size.0 / 2, size.1 / 2);
    let target = (cell.0 + guard * 2, cell.1 + guard * 2);
    let mut out = vec![0; (size.0 * size.1 * 4) as usize];
    let mut stats = FineStats::default();
    for y in 0..2 {
        for x in 0..2 {
            let origin = [x as f32 * cell.0 as f32 - guard as f32, y as f32 * cell.1 as f32 - guard as f32];
            let tile = tile_view(view, size, origin, target);
            let (rgba, _) = core.render(gpu, renderer, &tile, look, target)?;
            let st = core.fine_stats().unwrap_or_default();
            stats.fading += st.fading;
            for (out, n) in stats.per_level.iter_mut().zip(st.per_level) { *out += n; }
            for row in 0..cell.1 {
                let from = (((row + guard) * target.0 + guard) * 4) as usize;
                let to = (((y * cell.1 + row) * size.0 + x * cell.0) * 4) as usize;
                let bytes = cell.0 as usize * 4;
                out[to..to + bytes].copy_from_slice(&rgba[from..from + bytes]);
            }
        }
    }
    Ok((out, stats))
}

fn transition(run: &mut Run, sink: &mut VoxelGpuSink, core: &mut RenderCore, scene: &Scene,
    mode: &str, seconds: f64, smoke: bool) -> Result<()> {
    let size = run.size;
    set_arm(sink, core, scene, Arm::Trial(4.0), 1000)?;
    let frames = if smoke { 3 } else { (seconds * f64::from(FPS)).round().max(2.0) as u32 };
    let mp4 = run.out.join(format!("fine-lod-{mode}.mp4"));
    // Stream the pair directly into the final codec; no raw or lossless film on disk.
    let labels = format!("pad=iw:ih+{BAND}:0:{BAND}:color=0x0c0a1c,drawtext=fontfile={FONT}:text='{mode} - 4 px - natural':fontcolor=white:fontsize=32:x=20:y=18,drawtext=fontfile={FONT}:text='level tint - finest red then green blue yellow magenta cyan orange grey':fontcolor=white:fontsize=32:x={}:y=18", size.0 + 20);
    let mut child = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{}x{}", size.0 * 2, size.1), "-r", &FPS.to_string(), "-i", "-", "-vf", &labels,
            "-c:v", "libx264", "-threads", "4", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p"])
        .arg(&mp4).stdin(Stdio::piped()).spawn().context("ffmpeg transition")?;
    let mut pipe = child.stdin.take().context("ffmpeg stdin")?;
    let mut log = std::fs::File::create(run.out.join(format!("{mode}-levels.csv")))?;
    writeln!(log, "frame,seconds,level0,level1,level2,level3,level4,level5,level6,level7,fading")?;
    let clock = Instant::now();
    let mut observed_fades = 0u64;
    for f in 0..frames {
        let t = f64::from(f) / f64::from(FPS);
        let tick = 1000 + (t * HZ).floor() as u64;
        sink.set_presenter_clock(Some(clock + Duration::from_secs_f64(t)));
        stage(sink, scene, tick)?;
        sink.set_clock(tick, (t * HZ).fract());
        sink.render()?;
        core.set_fine_clock(t);
        let cam = transition_camera(scene.hero, mode, f as f32 / (frames - 1) as f32, size);
        core.set_sky(SkyLook::for_camera(&cam));
        let view = cam.view(size);
        let (gpu, renderer) = sink.renderer_parts();
        core.set_fine_debug_levels(false);
        let (natural, stats) = transition_render(core, gpu, renderer, &view, run.look, size)?;
        if f == 0 {
            let (allocated, reserved, smi) = vram(sink);
            run.note(format!("{mode}: device allocated {allocated} B, reserved {reserved} B, process VRAM {smi:?} MiB"));
            ensure!(allocated <= 4 * 1024 * 1024 * 1024, "transition capture exceeded its 4 GiB device budget");
            ensure!(smi.is_none_or(|mib| mib <= 4096), "transition capture exceeded its 4 GiB process budget");
        }
        observed_fades += u64::from(stats.fading);
        writeln!(log, "{f},{t:.6},{},{},{},{},{},{},{},{},{}",
            stats.per_level[0], stats.per_level[1], stats.per_level[2], stats.per_level[3],
            stats.per_level[4], stats.per_level[5], stats.per_level[6], stats.per_level[7], stats.fading)?;
        core.set_fine_debug_levels(true);
        let (tinted, _) = transition_render(core, gpu, renderer, &view, run.look, size)?;
        let row = size.0 as usize * 4;
        let mut pair = Vec::with_capacity((size.0 * size.1 * 6) as usize);
        for y in 0..size.1 as usize {
            for image in [&natural, &tinted] {
                pair.extend(image[y * row..(y + 1) * row].chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]));
            }
        }
        pipe.write_all(&pair)?;
    }
    drop(pipe);
    ensure!(child.wait()?.success(), "ffmpeg transition failed");
    ensure!(smoke || observed_fades > 0, "{mode} showed no LoD fades; inspect camera framing and level log");
    core.set_fine_debug_levels(false);
    run.note(format!("wrote {}: {frames} frames, {observed_fades} fading instance-frames", mp4.display()));
    Ok(())
}

fn main() -> Result<()> {
    let a = args()?;
    let (smoke, models_only) = match a.mode.as_str() {
        "smoke" | "transitions-smoke" => (true, false),
        "run" | "transitions" => (false, false),
        "models" => (true, true),
        m => bail!("mode {m}: models, smoke or run"),
    };
    std::fs::create_dir_all(a.out.join("parts"))?;
    let size = if smoke { (160u32, 90u32) } else { (3840u32, 2160u32) };
    let text = std::fs::read_to_string(&a.config).with_context(|| a.config.display().to_string())?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse::<toml::Table>()?).try_into()?;
    cfg.figures.plants = PlantDraw::Models;
    cfg.render.fine.enabled = false; // this harness owns its explicit fine scene
    cfg.lighting = Lighting::Lit;
    // `px_per_voxel` stays the config's: the free camera's life passes take their face texels
    // from it (today's figures' and plants' look in the app).
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let mut run = Run { out: a.out.clone(), size, look: free_cam::app_look(), log: String::new(), t0: Instant::now() };

    // The models.
    let t = Instant::now();
    let fz = read_fvx(&a.models.join("frondgrazer.fvx"))?;
    let bc = read_fvx(&a.models.join("bloomcrown.fvx"))?;
    ensure!(fz.bones.len() <= usize::from(cubarium_gpu::fine::MAX_BONES), "too many bones");
    let models = vec![frondgrazer(&fz)?, bloomcrown(&bc, cfg.light.emission)?, fennec(&a.fennec, 16)?];
    let fennec_cells = models[FENNEC].levels[0].voxels;
    let table = model_table(
        &models,
        &[
            ("frondgrazer.fvx (today's Blender source, bake_fine_models.py)", fz.voxel_m, fz.cells.len()),
            ("bloomcrown.fvx (today's Blender source, bake_fine_models.py; ripe fruit dressed at the fine grid)", bc.voxel_m, bc.cells.len()),
            ("fennec .vox (TRELLIS.2 seed 1, voxel_from_mesh.py)", 0.125 / 16.0, fennec_cells),
        ],
    );
    std::fs::write(a.out.join("models.txt"), &table)?;
    run.note(format!("{table}models built in {:.1} s", t.elapsed().as_secs_f64()));
    if models_only {
        return Ok(());
    }

    // The scene.
    let mut scene = build_scene(&cfg, &a.save, if smoke { a.n.min(40) } else { a.n })?;
    run.note(format!(
        "scene: {} frondgrazers, {} seeded bloomcrowns, {} fennecs; hero at {:?}",
        scene.animals.iter().filter(|x| x.founder == Some(Founder::Browser)).count(),
        scene.seeded.len(),
        scene.fennecs.len(),
        scene.hero
    ));
    let mut sink = new_sink(&cfg, &scene.world)?;
    let mut core = new_core(&mut run, &mut sink, &mut scene, &models)?;

    if a.mode.starts_with("transitions") {
        for mode in ["zoom", "pan"] {
            transition(&mut run, &mut sink, &mut core, &scene, mode, a.seconds, smoke)?;
        }
        std::fs::write(a.out.join("log.txt"), &run.log)?;
        std::fs::write(a.out.join("DONE"), "zoom and pan transition pairs encoded\n")?;
        return Ok(());
    }

    let length = if smoke { 0.05 } else { a.seconds };
    for fr in FRAMINGS {
        let mut arms = vec![Arm::Today, Arm::Trial(2.0), Arm::Trial(4.0)];
        if fr.name == "normal" {
            arms.push(Arm::Matched);
        }
        for arm in arms {
            let whole = arm == Arm::Trial(2.0) && fr.name != "normal";
            let focus = scene.hero;
            clip(&mut run, &mut sink, &mut core, &mut scene, focus, fr.across, arm, length, fr.name, whole, smoke)?;
        }
        std::fs::write(a.out.join("log.txt"), &run.log)?;
    }
    cost(&mut run, &mut sink, &mut core, &scene)?;

    // The motion clip: its own world and sink.
    let mut motion = motion_scene(&cfg)?;
    let mut msink = new_sink(&cfg, &motion.world)?;
    let mut mcore = new_core(&mut run, &mut msink, &mut motion, &models)?;
    let mlength = if smoke { 0.05 } else { MOTION_S };
    for arm in [Arm::Today, Arm::Trial(2.0)] {
        let focus = motion.hero;
        clip(&mut run, &mut msink, &mut mcore, &mut motion, focus, 22.0, arm, mlength, "motion", false, smoke)?;
    }
    std::fs::write(a.out.join("log.txt"), &run.log)?;

    {
        let parts = a.out.join("parts");
        let p = |n: &str| parts.join(n);
        let cm = 125;
        for fr in FRAMINGS {
            let n = fr.name;
            let up = n.to_uppercase();
            let mut cells = vec![
                (p(&format!("{n}-today.mkv")), format!("{up}  TODAY ({cm} mm voxels; fennec: its world-voxel level)")),
                (p(&format!("{n}-trial-2px.mkv")), format!("{up}  TRIAL  voxels about 2 px")),
                (p(&format!("{n}-trial-4px.mkv")), format!("{up}  TRIAL  voxels about 4 px")),
            ];
            if n == "normal" {
                cells.push((p(&format!("{n}-matched.mkv")), format!("{up}  TRIAL at today's {cm} mm voxel (matched)")));
            } else {
                cells.push((p(&format!("{n}-trial-2px-whole.mkv")), format!("{up}  TRIAL 2 px  whole frame, half size")));
            }
            let mp4 = a.out.join(format!("fine-voxel-{n}.mp4"));
            compose(&mp4, &cells, &parts)?;
            still(&mp4, length * 0.5, &a.out.join(format!("fine-voxel-{n}.png")))?;
            run.note(format!("wrote {}", mp4.display()));
        }
        let cells = vec![
            (p("motion-today.mkv"), "MOTION  TODAY (rest, crop, rest, walk, rest)".to_string()),
            (p("motion-trial-2px.mkv"), "MOTION  TRIAL  fine parts on today's bones".to_string()),
        ];
        let mp4 = a.out.join("fine-voxel-motion.mp4");
        compose(&mp4, &cells, &parts)?;
        still(&mp4, (mlength * 0.27).min(3.5), &a.out.join("fine-voxel-motion-cropping.png"))?;
        run.note(format!("wrote {}", mp4.display()));
    }
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    std::fs::write(a.out.join("log.txt"), &run.log)?;
    std::fs::write(a.out.join("DONE"), "fine-voxel captures written\n")?;
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transition_tiles_keep_the_full_frames_rays_and_pixel_pitch() {
        let full = (3840, 2160);
        let size = (2048, 1208);
        let offset = [1856.0, 1016.0];
        let v = CoreCamera::framing([40.0, 12.0, 16.0], YAW, PITCH, FOV, 80.0, full).view(full);
        let tile = tile_view(&v, full, offset, size);
        for q in [[64.0, 64.0], [1000.0, 500.0], [1983.0, 1143.0]] {
            let (a, da) = v.rays.at([q[0] + offset[0], q[1] + offset[1]]);
            let (b, db) = tile.rays.at(q);
            for k in 0..3 { assert!((a[k] - b[k]).abs() < 1e-3); assert!((da[k] - db[k]).abs() < 1e-5); }
            let point = [0, 1, 2].map(|k| a[k] + 100.0 * da[k]);
            let projected = tile.project(point, size).unwrap();
            assert!((projected[0] - q[0]).abs() < 0.01);
            assert!((projected[1] - q[1]).abs() < 0.01);
        }
        let p = [40.0, 12.0, 16.0];
        assert!((cubarium_gpu::wgpu_backend::render_core::fine::px_per_voxel(&v, full, p)
            - cubarium_gpu::wgpu_backend::render_core::fine::px_per_voxel(&tile, size, p)).abs() < 0.001);
    }
}
