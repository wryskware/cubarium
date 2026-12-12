//! FINE-VOXEL trial capture (2026-10-23): fine voxel models drawn at a constant on-screen
//! voxel size from their level chains (`cubarium_gpu::fine`, the free camera's
//! `RenderCore::set_fine`), against today's drawing, headless (never a window). Built only with
//! `--features rtx` (the app's hardware sun where the device has ray queries).
//!
//! ```text
//! fine_voxel_capture models|smoke|run|transitions-smoke|transitions OUT --config TOML --save DIR --models DIR --fennec VOX [--n N] [--seconds S]
//! fine_voxel_capture skin-models|skin-smoke|skin|skin-perf-smoke|skin-perf OUT --config TOML --save DIR --rig DIR [--n N]
//! fine_voxel_capture rig-framing CONFIG (CPU placement diagnostic)
//! fine_voxel_capture synthetic-rig OUT
//! fine_voxel_capture app|app-smoke|app-probe OUT --config TOML [--rig DIR] [--models DIR] [--compare styles|detail]
//! fine_voxel_capture app-vram OUT --config TOML --models DIR --rig DIR --arm off|skin|live --size WIDTHxHEIGHT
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
//! - `skin OUT` (FINE-RIG trial, Arm SKIN, `cubarium_gpu::fine_skin`): the rig folder's model
//!   (FRIG1, `--rig`) as bending voxels, 4K, 60 fps, a 4 px target, in the scene's world with
//!   its plants (no other animals): `walk.mp4` (one at the close framing's focus heading +x,
//!   walking in place 6 s, the camera on its body's middle at 3 body lengths, pitch 20°, rear-left
//!   through left profile to front-left), `graze.mp4` (the graze clip once, 4 s, 2.5 lengths,
//!   left profile 30° toward the front, pitch 12°),
//!   `herd.mp4` (`N` walking at the walk clip's `speed_mps`, else a body length a second, on
//!   straight headings from the scene's
//!   frondgrazers' places, clip phases from [`HERD_SEED`], the normal framing, 6 s), `cost.txt`
//!   (GPU ms at the herd framing with 0, 1, 30 and `N` of them, the nearest the focus first) and
//!   `models.txt`. `skin-smoke` does the same at 160 x 90, three frames a shot; `skin-models`
//!   writes `models.txt` alone (no device). The shots and the cost draw whole frames in one
//!   pass (FINE-SKIN-PERF; the trial drew 4K in four guarded tiles).
//! - `skin-perf OUT` (FINE-SKIN-PERF): the herd framing's cost in whole frames at 3840 x 2160
//!   with 4 and 8 px targets and 1920 x 1080 with 4 px, for 0, 1, 30 and all asked (`cost.txt`:
//!   GPU ms by pass, the arm's own, faces, voxels, VRAM by size with its largest allocations);
//!   forced-level probes at the worst row (lit, flat fragments, and a 160 x 90 frame: lighting
//!   vs raster vs vertices); `rows.csv` (each measurement's wall-clock window) and `pid.txt` for
//!   the job's `nvidia-smi` logs; and `herd-4px-vs-8px.mp4` (6 s, 4 px beside 8 px at 4K: true
//!   pixels over the whole frame at half size). `skin-perf-smoke` runs it at a 24th the size.
//! - `app OUT` (FINE-SKIN-APP): the app's own fine pass (`[render.fine]` on, the frondgrazer
//!   by its rig, posed from the sim) on the config's founded world (seed 53, started at 11:00)
//!   with a herd of 12 adult frondgrazers on two rings round the site nearest the middle where
//!   every place they stand is dry, level, seen and inside the true-pixel crop; one ring walks
//!   round while the other crops, swapping at 5 s. `fine-skin-app-normal-vs-fine.mp4` (10 s at
//!   4K, the `normal` detail beside `fine`: true pixels over the whole frame at half size) and
//!   `cost.txt` (one-pass GPU ms at 4K and 1080: fine off, normal, fine, and both unindexed).
//!   Each film frame is checked (every herd figure drawn, its box in the crop, the fine pass
//!   posing exactly the herd in view, each walker's box changing frame to frame): a failed
//!   check fails the run after the film and timing are written. `app-smoke` runs it at
//!   160 x 90; `app-probe` (CPU only) prints the herd site and every body's 4K box.
//!   LIVE-APP, `--compare styles` (the default; `detail` is the above): the film is SKIN
//!   beside LIVE at normal detail (`live-app-skin-vs-live.mp4`, each frame also checked to be
//!   drawn in its style, LIVE's room never run out), `live-app-switch.mp4` switches SKIN to LIVE
//!   at 1 s and back at 2.5 s while running (the frames a switch fades counted), and `cost.txt`
//!   times fine off, SKIN and LIVE at normal, LIVE's own compute submission apart.
//!   LIVE-WARM: every film's frames are timed (wall, the app frame alone: staging and the free
//!   frame); the log gives each film's median and slowest frames, a frame over twice the
//!   median so far is logged as it happens on the render-timing clock
//!   (`CUBARIUM_RENDER_TIMING`, beside the cache saves and bakes), and the switch fails the run
//!   when its slowest frame is over twice its median.
//! - `synthetic-rig OUT`: the trial's synthetic rig (`cubarium_gpu::frig::bending_cylinder`) as
//!   a FRIG1 folder, for a smoke before the demo rig exists.

#[path = "fine_rig/framing.rs"]
mod rig_framing;

use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{Offscreen, OffscreenOptions, SinkTarget, VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::figure::PlantDraw;
use cubarium::voxel::model;
use cubarium::voxel::fine::{read_fvx, frondgrazer, bloomcrown, fennec};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::fine::{LodLook, Model};
use cubarium_gpu::{fine_skin, frig};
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
    let fv = FloraView { stands: (&scene.stands).into(), crowns: CrownCache::none(), ..scene.flora.view() };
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
        out.push(FineInstance { key: 2 << 40 | a.id, model: FROND, place: FinePlace::Figure { id: a.id, pose: None, tint: 0 } });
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
fn vram<T: SinkTarget>(sink: &VoxelGpuSink<T>) -> (u64, u64, Option<u64>) {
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
    rig: Option<PathBuf>,
    n: usize,
    seconds: f64,
}

fn args() -> Result<Args> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let usage = "fine_voxel_capture models|smoke|run|transitions-smoke|transitions OUT --config TOML --save DIR --models DIR --fennec VOX [--n N] [--seconds S] | skin-smoke|skin|skin-perf-smoke|skin-perf OUT --config TOML --save DIR --rig DIR [--n N]";
    if a.len() < 2 {
        bail!("{usage}");
    }
    let flag = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    let need = |k: &str| flag(k).with_context(|| format!("{k}: {usage}"));
    let skin = a[0].starts_with("skin");
    let need_unless_skin = |k: &str| if skin { Ok(flag(k).unwrap_or_default()) } else { need(k) };
    Ok(Args {
        mode: a[0].clone(),
        out: PathBuf::from(&a[1]),
        config: PathBuf::from(need("--config")?),
        save: PathBuf::from(need("--save")?),
        models: PathBuf::from(need_unless_skin("--models")?),
        fennec: PathBuf::from(need_unless_skin("--fennec")?),
        rig: if skin { Some(PathBuf::from(need("--rig")?)) } else { None },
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
    tiled(core, gpu, renderer, view, look, size).map(|(rgba, stats, _)| (rgba, stats))
}

/// [`transition_render`], and the four tiles' GPU times summed (each tile draws its guard
/// band too, so the per-pixel passes come out about 1.19 times a whole 4K frame's).
fn tiled(core: &mut RenderCore, gpu: &cubarium_gpu::Gpu,
    renderer: &cubarium_gpu::voxel::VoxelRenderer, view: &CoreView, look: CoreLook,
    size: (u32, u32)) -> Result<(Vec<u8>, FineStats, Option<CoreTimes>)> {
    if size.0 <= 160 {
        let (rgba, t) = core.render(gpu, renderer, view, look, size)?;
        return Ok((rgba, core.fine_stats().unwrap_or_default(), t));
    }
    let mut times: Option<CoreTimes> = Some(CoreTimes::default());
    let guard = 64u32;
    let cell = (size.0 / 2, size.1 / 2);
    let target = (cell.0 + guard * 2, cell.1 + guard * 2);
    let mut out = vec![0; (size.0 * size.1 * 4) as usize];
    let mut stats = FineStats::default();
    for y in 0..2 {
        for x in 0..2 {
            let origin = [x as f32 * cell.0 as f32 - guard as f32, y as f32 * cell.1 as f32 - guard as f32];
            let tile = tile_view(view, size, origin, target);
            let (rgba, t) = core.render(gpu, renderer, &tile, look, target)?;
            times = match (times, t) {
                (Some(sum), Some(t)) => Some(add_times(sum, &t)),
                _ => None,
            };
            let st = core.fine_stats().unwrap_or_default();
            stats.fading += st.fading;
            stats.instances += st.instances;
            stats.faces += st.faces;
            stats.bones = stats.bones.max(st.bones);
            stats.model_bytes = st.model_bytes;
            for (out, n) in stats.per_level.iter_mut().zip(st.per_level) { *out += n; }
            for row in 0..cell.1 {
                let from = (((row + guard) * target.0 + guard) * 4) as usize;
                let to = (((y * cell.1 + row) * size.0 + x * cell.0) * 4) as usize;
                let bytes = cell.0 as usize * 4;
                out[to..to + bytes].copy_from_slice(&rgba[from..from + bytes]);
            }
        }
    }
    Ok((out, stats, times))
}

/// The passes this capture reports, summed.
fn add_times(a: CoreTimes, b: &CoreTimes) -> CoreTimes {
    CoreTimes {
        primary: a.primary + b.primary,
        raster: a.raster + b.raster,
        shade: a.shade + b.shade,
        extra: a.extra + b.extra,
        water: a.water + b.water,
        flag: a.flag + b.flag,
        refine: a.refine + b.refine,
        plants: a.plants + b.plants,
        plant_vis: a.plant_vis + b.plant_vis,
        figures: a.figures + b.figures,
        atmos: a.atmos + b.atmos,
        particles: a.particles + b.particles,
        bloom: a.bloom + b.bloom,
        resolve: a.resolve + b.resolve,
        ..CoreTimes::default()
    }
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
    // Joins the renderer's background warm-ups (the hardware sun's RTX water compile) after
    // `run`'s renderers drop: exiting under one dies in the driver (colony-sim, 2026-10-25).
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    run()
}

fn run() -> Result<()> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("synthetic-rig") {
        // The trial's synthetic rig in the engine's form: a two-bone cylinder of the
        // frondgrazer's length (750 mm, radius 120 mm), bending 90 degrees.
        let out = PathBuf::from(argv.get(1).context("synthetic-rig OUT")?);
        let rig = frig::bending_cylinder(0.12, 0.375, 0.1, std::f32::consts::FRAC_PI_2, 64, 0.01);
        frig::write(&out, &rig)?;
        eprintln!("wrote {}: {} triangles, {} bones, clips walk and graze", out.display(), rig.meshes[0].triangles.len(), rig.bones.len());
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("rig-framing") {
        let path = std::env::args().nth(2).context("rig-framing CONFIG")?;
        let cfg: VoxelConfig = toml::from_str(&std::fs::read_to_string(path)?)?;
        let mut scene = build_scene(&cfg, Path::new("fresh"), 0)?;
        let (foot, note) = rig_framing::hero(&mut scene.world)?;
        eprintln!("{note}");
        eprintln!("rig hero foot {foot:?} world voxels; metres {:?}; levelled radius 2 m; solid clearance radius 2.5 m / height 3 m; band edge >= 3.5 m", foot.map(|v| v * cfg.sim.world.voxel_m as f32));
        return Ok(());
    }
    if argv.first().is_some_and(|m| m == "app" || m == "app-smoke" || m == "app-probe" || m == "app-vram") {
        return app_main(&argv);
    }
    let a = args()?;
    let (smoke, models_only) = match a.mode.as_str() {
        "smoke" | "transitions-smoke" | "skin-smoke" | "skin-perf-smoke" => (true, false),
        "run" | "transitions" | "skin" | "skin-perf" => (false, false),
        "models" | "skin-models" => (true, true),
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
    let mut run = Run { out: a.out.clone(), size, look: free_cam::traced_four_samples(), log: String::new(), t0: Instant::now() };
    if a.mode.starts_with("skin") {
        return skin_main(&a, &cfg, &mut run, smoke);
    }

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


// --- FINE-RIG trial, Arm SKIN ---------------------------------------------------------------

/// The herd's clip phases (both arms of the trial use this seed, drawn in the scene's
/// frondgrazers' id order).
const HERD_SEED: u64 = 0x4E5D_2026_1024;
/// The rig shots keep plants this far (metres) from the hero (the scene's seeded bloomcrowns at
/// hero x + 3 and x - 4 would stand inside the 0.75 m model; both arms keep the rule).
const HERO_CLEAR_M: f32 = 1.5;
/// The fine voxel: a world voxel over this (3.9 mm at 125 mm).
const SKIN_PER_WORLD: u32 = 32;
/// The trial's on-screen voxel target, pixels.
const SKIN_TARGET_PX: f32 = 4.0;
/// The skin captures' device budget. A whole 4K frame of today's renderer allocates about
/// 5.5 GiB (about 650 B a pixel over some 0.35 GiB of world: FREE-CAM-OOM measured 5.42 GiB for
/// the free camera at 4K), which is why the trial drew 4K in four tiles under its 4 GiB budget;
/// FINE-SKIN-PERF draws whole frames and declares this to the 5090 lane instead.
const SKIN_VRAM_BUDGET: u64 = 7 << 30;

/// One skinned instance this frame: where it stands, its heading, its clip and the clip's time.
struct Walker {
    pos: [f32; 3],
    heading: f32,
    clip: usize,
    t: f64,
}

/// The posed instances and their rows for `walkers`.
fn skin_instances(rig: &frig::Rig, unit_m: f32, walkers: &[Walker]) -> (Vec<FineInstance>, Vec<[[f32; 4]; 3]>) {
    let nb = rig.bones.len();
    let mut rows = Vec::with_capacity(walkers.len() * nb);
    let mut list = Vec::with_capacity(walkers.len());
    for (i, w) in walkers.iter().enumerate() {
        let first = rows.len() as u32;
        rows.extend(rig.clips[w.clip].rows_at(w.t, nb, unit_m));
        list.push(FineInstance {
            key: i as u64,
            model: 0,
            place: FinePlace::Posed { pos: w.pos, heading: w.heading, first, count: nb as u32 },
        });
    }
    (list, rows)
}

/// The ground under world point (x, z), voxels: the top of its highest solid, or `None`.
fn ground(world: &World, x: f32, z: f32) -> Option<f32> {
    let (w, d) = (world.config().width as i64, world.config().depth as i64);
    let xi = (x.floor() as i64).rem_euclid(w);
    let zi = (z.floor() as i64).clamp(0, d - 1) as u32;
    world.view().surface_y(xi, zi).map(|y| y as f32 + 1.0)
}

/// How a skin frame picks its fine levels: the on-screen voxel target (pixels), or one level
/// for every instance (a measurement probe), and the level-colour diagnostic (flat fragments).
#[derive(Clone, Copy)]
struct SkinLod {
    target_px: f32,
    level: Option<u8>,
    flat: bool,
}

impl SkinLod {
    fn target(target_px: f32) -> SkinLod {
        SkinLod { target_px, level: None, flat: false }
    }
}

/// One frame of a skin shot at film time `t`: the world staged at its tick, the instances and
/// rows set, the whole frame at `size` in one pass (FINE-SKIN-PERF: no tiles, so each
/// instance is drawn once and every pass's time is the frame's own).
#[allow(clippy::too_many_arguments)]
fn skin_frame(
    run: &Run,
    sink: &mut VoxelGpuSink,
    core: &mut RenderCore,
    scene: &Scene,
    rig: &frig::Rig,
    unit_m: f32,
    walkers: &[Walker],
    cam: &CoreCamera,
    t: f64,
    clock: Instant,
    size: (u32, u32),
    lod: SkinLod,
) -> Result<(Vec<u8>, FineStats, Option<CoreTimes>)> {
    let tick = 1000 + (t * HZ).floor() as u64;
    sink.set_presenter_clock(Some(clock + Duration::from_secs_f64(t)));
    stage(sink, scene, tick)?;
    sink.set_clock(tick, (t * HZ).fract());
    sink.render()?;
    let (list, rows) = skin_instances(rig, unit_m, walkers);
    core.set_fine_instances(list, LodLook { target_px: lod.target_px, ..LodLook::default() }, lod.level);
    core.set_fine_debug_levels(lod.flat);
    core.set_fine_poses(rows);
    core.set_fine_clock(t);
    core.set_sky(SkyLook::for_camera(cam));
    let view = cam.view(size);
    let (gpu, renderer) = sink.renderer_parts();
    let (rgba, times) = core.render(gpu, renderer, &view, run.look, size)?;
    Ok((rgba, core.fine_stats().unwrap_or_default(), times))
}

/// An x264 yuv444p crf 12 encoder fed RGB frames.
fn encoder(path: &Path, size: (u32, u32)) -> Result<(Child, ChildStdin)> {
    let mut child = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{}x{}", size.0, size.1), "-r", &FPS.to_string(), "-i", "-",
            "-c:v", "libx264", "-threads", "4", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p"])
        .arg(path).stdin(Stdio::piped()).spawn().context("ffmpeg")?;
    let stdin = child.stdin.take().context("ffmpeg stdin")?;
    Ok((child, stdin))
}

fn rgb(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()
}

#[allow(clippy::too_many_arguments)]
fn skin_shot(
    run: &mut Run,
    sink: &mut VoxelGpuSink,
    core: &mut RenderCore,
    scene: &Scene,
    rig: &frig::Rig,
    unit_m: f32,
    name: &str,
    seconds: f64,
    smoke: bool,
    mut walkers: impl FnMut(f64) -> Vec<Walker>,
    mut camera: impl FnMut(f64) -> CoreCamera,
) -> Result<()> {
    let frames = if smoke { 3 } else { (seconds * f64::from(FPS)).round() as u32 };
    let (mut child, mut pipe) = encoder(&run.out.join(format!("{name}.mp4")), run.size)?;
    core.forget_fine_levels();
    let clock = Instant::now();
    let started = Instant::now();
    let mut last = FineStats::default();
    for f in 0..frames {
        let t = f64::from(f) / f64::from(FPS);
        let ws = walkers(t);
        let cam = camera(t);
        let (rgba, stats, _) = skin_frame(run, sink, core, scene, rig, unit_m, &ws, &cam, t, clock, run.size, SkinLod::target(SKIN_TARGET_PX))?;
        if f == 0 {
            let (allocated, reserved, smi) = vram(sink);
            run.note(format!("{name}: device allocated {allocated} B, reserved {reserved} B, process VRAM {smi:?} MiB"));
            ensure!(allocated <= SKIN_VRAM_BUDGET, "{name} exceeded its {} GiB device budget", SKIN_VRAM_BUDGET >> 30);
        }
        if smoke && f + 1 == frames {
            cubarium_gpu::target::write_png(&run.out.join(format!("{name}.png")), run.size.0, run.size.1, &rgba)?;
        }
        pipe.write_all(&rgb(&rgba))?;
        last = stats;
    }
    drop(pipe);
    ensure!(child.wait()?.success(), "ffmpeg {name} failed");
    run.note(format!(
        "{name}: {frames} frames in {:.1} s; last frame: {} instances, {} faces, by level {:?}, {} bone rows",
        started.elapsed().as_secs_f64(), last.instances, last.faces, last.per_level, last.bones
    ));
    Ok(())
}

fn skin_main(a: &Args, cfg: &VoxelConfig, run: &mut Run, smoke: bool) -> Result<()> {
    let rig_dir = a.rig.as_ref().context("--rig DIR")?;
    let rig = frig::read(rig_dir)?;
    let walk = rig.clips.iter().position(|c| c.name == "walk").context("the rig has no walk clip")?;
    let graze = rig.clips.iter().position(|c| c.name == "graze").context("the rig has no graze clip")?;
    let unit_m = cfg.sim.world.voxel_m as f32;
    let levels = (SKIN_PER_WORLD.ilog2() + 1) as usize;
    let t = Instant::now();
    let model = fine_skin::model("frondgrazer (skinned)", &rig, unit_m, SKIN_PER_WORLD, levels)?;
    let skin_records: usize = model.levels.iter().map(|l| l.skin.len()).sum();
    let table = model_table(std::slice::from_ref(&model), &[(&rig_dir.display().to_string(), unit_m / SKIN_PER_WORLD as f32, model.levels[0].voxels)]);
    std::fs::write(run.out.join("models.txt"), format!("{table}skin records (16 B each, part of the bytes above): {skin_records}\n"))?;
    run.note(format!("{table}skinned model built in {:.1} s from {} triangles, {} bones", t.elapsed().as_secs_f64(), rig.meshes[0].triangles.len(), rig.bones.len()));
    if a.mode == "skin-models" {
        return Ok(());
    }
    let length = rig.length_m / unit_m;
    // The camera's focus: the rest mesh's box middle (as the LIVE arm takes it).
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &rig.meshes[0].positions {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k] / unit_m);
            hi[k] = hi[k].max(p[k] / unit_m);
        }
    }
    let centre: [f32; 3] = std::array::from_fn(|k| 0.5 * (lo[k] + hi[k]));

    // The scene's world and plants; its frondgrazers' places become the herd's, then go.
    let mut scene = build_scene(cfg, &a.save, if smoke { a.n.min(40) } else { a.n })?;
    let mut grazers: Vec<&Animal> = scene.animals.iter().filter(|x| x.founder == Some(Founder::Browser)).collect();
    grazers.sort_by_key(|x| x.id);
    let herd0: Vec<([f32; 3], f32)> = grazers
        .iter()
        .map(|x| {
            let (px, pz) = ((x.pose.x / f64::from(unit_m)) as f32, (x.pose.z / f64::from(unit_m)) as f32);
            ([px, ground(&scene.world, px, pz).unwrap_or(scene.hero[1] - 1.0), pz], x.pose.heading_rad as f32)
        })
        .collect();
    scene.animals.clear();
    scene.fennecs.clear();
    let (hero, clear) = (scene.hero, HERO_CLEAR_M / unit_m);
    scene.stands.retain(|s| (s.site.x as f32 + 0.5 - hero[0]).hypot(s.site.z as f32 + 0.5 - hero[2]) > clear);
    let herd_stands = scene.stands.clone();
    let (at, stage_note) = rig_framing::hero(&mut scene.world)?;
    run.note(stage_note);
    scene.stands.retain(|s| (s.site.x as f32 + 0.5 - at[0]).hypot(s.site.z as f32 + 0.5 - at[2]) > clear);
    // Heading +x: the model's x along the world's.
    let east = std::f32::consts::FRAC_PI_2;
    let body = [at[0] + centre[0], at[1] + centre[1], at[2] + centre[2]];
    run.note(format!("skin: hero at {at:?}, body middle {body:?}, body {length:.1} world voxels long; {} herd places", herd0.len()));

    rig_framing::check(&scene.world, body, east, length)?;
    let mut sink = new_sink(cfg, &scene.world)?;
    sink.set_hidden_plant_species(None);
    let mut core = new_core(run, &mut sink, &mut scene, std::slice::from_ref(&model))?;
    let perf = a.mode.starts_with("skin-perf");
    if !perf {
        // 1. walk: rear-left through left profile to front-left.
        skin_shot(run, &mut sink, &mut core, &scene, &rig, unit_m, "walk", 6.0, smoke,
            |t| vec![Walker { pos: at, heading: east, clip: walk, t }],
            |t| rig_framing::camera(body, east, length, true, t))?;
        // 2. graze: once.
        skin_shot(run, &mut sink, &mut core, &scene, &rig, unit_m, "graze", 4.0, smoke,
            |t| vec![Walker { pos: at, heading: east, clip: graze, t }],
            |_| rig_framing::camera(body, east, length, false, 0.0))?;
    }
    scene.stands = herd_stands;
    // 3. herd: at the walk clip's own ground speed (a body length a second when the rig gives
    // none) along each heading, the ground under each.
    let mut rng = Rng(HERD_SEED);
    let period = rig.clips[walk].seconds();
    let speed = rig.clips[walk].speed_mps.map_or(length, |v| v / unit_m);
    run.note(format!("herd speed {speed:.2} world voxels a second ({})", if rig.clips[walk].speed_mps.is_some() { "the walk clip's speed_mps" } else { "no speed_mps: a body length a second" }));
    let phases: Vec<f64> = herd0.iter().map(|_| rng.unit() * period).collect();
    let world = &scene.world;
    // The ring's z does not wrap: one reaching the band's edge turns back as a mirror turns it.
    let (band_lo, span) = (4.0f32, (world.config().depth as f32 - 8.0).max(1.0));
    let herd_at = |t: f64, k: usize| -> Option<Walker> {
        let (p, h) = herd0.get(k)?;
        let d = speed * t as f32;
        let x = p[0] + d * h.sin();
        let u = (p[2] + d * h.cos() - band_lo).rem_euclid(2.0 * span);
        let (z, heading) = if u > span { (band_lo + 2.0 * span - u, std::f32::consts::PI - h) } else { (band_lo + u, *h) };
        let y = ground(world, x, z).unwrap_or(p[1]);
        Some(Walker { pos: [x, y, z], heading, clip: walk, t: t + phases[k] })
    };
    let herd = |t: f64, n: usize| -> Vec<Walker> {
        // The nearest the focus first, so the first k are the k the camera sees most of.
        let mut order: Vec<usize> = (0..herd0.len()).collect();
        let d2 = |k: usize| (herd0[k].0[0] - hero[0]).powi(2) + (herd0[k].0[2] - hero[2]).powi(2);
        order.sort_by(|&a, &b| d2(a).total_cmp(&d2(b)));
        order.into_iter().take(n).filter_map(|k| herd_at(t, k)).collect()
    };
    let n = herd0.len();
    if perf {
        let mut parts = SkinParts { sink: &mut sink, core: &mut core, scene: &scene, rig: &rig, unit_m, model: &model };
        return skin_perf(run, &mut parts, &herd, n, hero, smoke);
    }
    let herd_cam = CoreCamera::framing(hero, YAW, PITCH, FOV, 80.0, run.size);
    skin_shot(run, &mut sink, &mut core, &scene, &rig, unit_m, "herd", 6.0, smoke, |t| herd(t, n), |_| herd_cam)?;

    // The cost at the herd framing: 0 (the scene alone), 1, 30 and all of them.
    let mut table = format!(
        "FINE-RIG Arm SKIN cost at the herd framing ({}x{}, 4 px target, whole frames in one pass). Median of 5 frames after 2.\n\
         instances | frame ms | primary | water | plants | animals+fine | sky | bloom | arm's own (animals+fine less with 0) | vs 8 ms | instances drawn | faces drawn | voxels drawn | by level (0 finest) | bone rows\n",
        run.size.0, run.size.1
    );
    let mut base_fig = None;
    for k in [0usize, 1, 30, n] {
        let ws = herd(0.0, k);
        let mut all = Vec::new();
        let mut last = FineStats::default();
        let clock = Instant::now();
        core.forget_fine_levels();
        for i in 0..7 {
            let (_, st, t) = skin_frame(run, &mut sink, &mut core, &scene, &rig, unit_m, &ws, &herd_cam, 0.0, clock, run.size, SkinLod::target(SKIN_TARGET_PX))?;
            if let (true, Some(t)) = (i >= 2, t) {
                all.push(t);
            }
            last = st;
        }
        let med = |f: &dyn Fn(&CoreTimes) -> f64| median(all.iter().map(f).collect());
        let fig = med(&|t| t.figures);
        let base = *base_fig.get_or_insert(fig);
        let voxels: u64 = last.per_level.iter().zip(&model.levels).map(|(&c, l)| u64::from(c) * l.voxels as u64).sum();
        let frame = med(&|t| t.frame());
        table.push_str(&format!(
            "{k:9} | {frame:8.2} | {:7.2} | {:5.2} | {:6.2} | {fig:12.2} | {:3.2} | {:5.2} | {:36.2} | {:+7.2} | {:32} | {:11} | {voxels:12} | {:?} | {}\n",
            med(&|t| t.primary), med(&|t| t.water), med(&|t| t.plants), med(&|t| t.atmos), med(&|t| t.bloom),
            fig - base, frame - 8.0, last.instances, last.faces, last.per_level, last.bones
        ));
    }
    let (alloc, _, smi) = vram(&sink);
    table.push_str(&format!(
        "the arm's device buffers: {:.2} MiB (models: faces 8 B + skin 16 B each + palette, {:.2} MiB; entries and bone rows); device allocated {:.0} MiB, nvidia-smi {} MiB\n",
        core.fine_buffer_bytes().unwrap_or(0) as f64 / (1024.0 * 1024.0),
        model.bytes() as f64 / (1024.0 * 1024.0),
        alloc as f64 / (1024.0 * 1024.0),
        smi.map_or("-".to_string(), |m| m.to_string())
    ));
    run.note(table.clone());
    std::fs::write(run.out.join("cost.txt"), table)?;
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    std::fs::write(run.out.join("log.txt"), &run.log)?;
    std::fs::write(run.out.join("DONE"), "skin shots and cost written\n")?;
    Ok(())
}

// --- FINE-SKIN-PERF: the skin arm's cost in whole frames ----------------------------------

/// The skin arm's GPU side and model, for the measurement passes.
struct SkinParts<'a> {
    sink: &'a mut VoxelGpuSink,
    core: &'a mut RenderCore,
    scene: &'a Scene,
    rig: &'a frig::Rig,
    unit_m: f32,
    model: &'a Model,
}

/// The frame sizes and voxel targets measured: 4K at 4 and 8 px, and 1080p at 4 px (the same
/// world voxel on screen as 4K at 8 px, so the same levels and faces on a quarter of the pixels).
const PERF_ROWS: [((u32, u32), f32); 3] = [((3840, 2160), 4.0), ((3840, 2160), 8.0), ((1920, 1080), 4.0)];
/// The vertex probe's frame: the same view and forced level as the worst row, on so few
/// pixels that its fragments cost next to nothing.
const PERF_TINY: (u32, u32) = (160, 90);
/// Frames drawn before, and timed (medians), at each measurement.
const PERF_WARM: usize = 3;
const PERF_FRAMES: usize = 9;

fn unix_s() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// One measurement: the median of each pass's GPU time, the last frame's fine stats, and its
/// wall-clock window (for the contention log).
struct Measured {
    t: CoreTimes,
    st: FineStats,
    start: f64,
    end: f64,
}

fn median_times(all: &[CoreTimes]) -> CoreTimes {
    let med = |f: &dyn Fn(&CoreTimes) -> f64| median(all.iter().map(f).collect());
    CoreTimes {
        primary: med(&|t| t.primary),
        water: med(&|t| t.water),
        flag: med(&|t| t.flag),
        refine: med(&|t| t.refine),
        plants: med(&|t| t.plants),
        figures: med(&|t| t.figures),
        atmos: med(&|t| t.atmos),
        particles: med(&|t| t.particles),
        bloom: med(&|t| t.bloom),
        resolve: med(&|t| t.resolve),
        ..CoreTimes::default()
    }
}

/// `walkers` at the herd framing (t = 0, a still camera), whole frames at `size`.
fn measure(run: &Run, p: &mut SkinParts<'_>, walkers: &[Walker], hero: [f32; 3], size: (u32, u32), lod: SkinLod, frames: usize) -> Result<Measured> {
    let cam = CoreCamera::framing(hero, YAW, PITCH, FOV, 80.0, size);
    p.core.forget_fine_levels();
    let clock = Instant::now();
    let start = unix_s();
    let (mut all, mut st) = (Vec::new(), FineStats::default());
    for i in 0..PERF_WARM + frames {
        let (_, s, t) = skin_frame(run, p.sink, p.core, p.scene, p.rig, p.unit_m, walkers, &cam, 0.0, clock, size, lod)?;
        if let (true, Some(t)) = (i >= PERF_WARM, t) {
            all.push(t);
        }
        st = s;
    }
    ensure!(!all.is_empty(), "no GPU timestamps (the device offers none?)");
    Ok(Measured { t: median_times(&all), st, start, end: unix_s() })
}

fn voxels_drawn(st: &FineStats, model: &Model) -> u64 {
    st.per_level.iter().zip(&model.levels).map(|(&c, l)| u64::from(c) * l.voxels as u64).sum()
}

/// FINE-SKIN-PERF: the herd framing's cost in whole frames for 0, 1, 30 and `n` asked, at
/// [`PERF_ROWS`]; where the worst row's arm time goes (forced-level probes); VRAM by size; and
/// the herd at 4 px beside 8 px at 4K (`herd-4px-vs-8px.mp4`). `rows.csv` gives each
/// measurement's wall-clock window for the job's `nvidia-smi` logs (`pid.txt`: ours).
fn skin_perf(run: &mut Run, p: &mut SkinParts<'_>, herd: &dyn Fn(f64, usize) -> Vec<Walker>, n: usize, hero: [f32; 3], smoke: bool) -> Result<()> {
    std::fs::write(run.out.join("pid.txt"), format!("{}\n", std::process::id()))?;
    let frames = if smoke { 2 } else { PERF_FRAMES };
    let shrink = |s: (u32, u32)| if smoke { (s.0 / 24, s.1 / 24) } else { s };
    let tiny = if smoke { (32, 18) } else { PERF_TINY };
    let mut csv = String::from("label,start_unix,end_unix\n");
    let mut table = format!(
        "FINE-SKIN-PERF: Arm SKIN at the trial's herd framing (80 world voxels across, yaw {YAW}, pitch {PITCH}, fov {FOV}; seed {HERD_SEED:#x}, clip phase t = 0), \
         WHOLE frames in one pass (no tiles: each instance drawn once). GPU ms by pass (timestamps), median of {frames} after {PERF_WARM}. \
         frame = every pass but the readback resolve (shown apart). arm = animals+fine less the same size's 0 row (the scene has no other animals).\n\
         size      | px | asked | frame ms | vs 8 ms | primary | water | flag+refine | plants | animals+fine | arm ms | sky | particles | bloom | resolve | instances | fading | dropped | faces drawn | voxels drawn | by level (0 finest) | bone rows\n"
    );
    let mut rows: Vec<((u32, u32), f32, usize, Measured)> = Vec::new();
    let mut vram_notes = String::new();
    for (full, px) in PERF_ROWS {
        let size = shrink(full);
        let mut base = None;
        for k in [0usize, 1, 30, n] {
            let ws = herd(0.0, k);
            let m = measure(run, p, &ws, hero, size, SkinLod::target(px), frames)?;
            let fig0 = *base.get_or_insert(m.t.figures);
            let label = format!("{}x{} {px} px {k}", size.0, size.1);
            csv.push_str(&format!("{label},{:.3},{:.3}\n", m.start, m.end));
            let (t, st) = (&m.t, &m.st);
            table.push_str(&format!(
                "{:9} | {px:2} | {k:5} | {:8.2} | {:+7.2} | {:7.2} | {:5.2} | {:11.2} | {:6.2} | {:12.2} | {:6.2} | {:3.2} | {:9.2} | {:5.2} | {:7.2} | {:9} | {:6} | {:7} | {:11} | {:12} | {:?} | {}\n",
                format!("{}x{}", size.0, size.1), t.frame(), t.frame() - 8.0, t.primary, t.water, t.flag + t.refine, t.plants, t.figures,
                t.figures - fig0, t.atmos, t.particles, t.bloom, t.resolve, st.instances, st.fading, st.dropped, st.faces, voxels_drawn(st, p.model), st.per_level, st.bones
            ));
            run.note(format!("measured {label}: frame {:.2} ms, animals+fine {:.2} ms, {} faces", t.frame(), t.figures, st.faces));
            rows.push((size, px, k, m));
        }
        let (alloc, reserved, smi) = vram(p.sink);
        let (gpu, _) = p.sink.renderer_parts();
        let labels = gpu.memory_report().map_or_else(|| "  (no memory report)\n".to_string(), |r| r.table(12));
        vram_notes.push_str(&format!(
            "VRAM at {}x{} ({px} px rows): device allocated {:.0} MiB (reserved {:.0}), this process in nvidia-smi {} MiB; the arm's own buffers {:.2} MiB; largest allocations:\n{labels}\n",
            size.0, size.1, alloc as f64 / 1048576.0, reserved as f64 / 1048576.0, smi.map_or("-".to_string(), |m| m.to_string()),
            p.core.fine_buffer_bytes().unwrap_or(0) as f64 / 1048576.0
        ));
    }

    // Where the worst row's arm time goes: each level it draws, forced on all `n`, at its size
    // (lit as drawn), with flat fragments (the level-colour diagnostic: no lighting, the same
    // vertices, raster and occluder test), and at the tiny frame (vertices and primitive setup).
    let arm = |size: (u32, u32), px: f32, k: usize| -> f64 {
        let fig = |kk: usize| rows.iter().find(|r| r.0 == size && r.1 == px && r.2 == kk).map_or(f64::NAN, |r| r.3.t.figures);
        fig(k) - fig(0)
    };
    let worst = rows.iter().filter(|r| r.2 == n).max_by(|a, b| arm(a.0, a.1, a.2).total_cmp(&arm(b.0, b.1, b.2))).context("no rows")?;
    let (wsize, wpx) = (worst.0, worst.1);
    let levels: Vec<u8> = worst.3.st.per_level.iter().enumerate().filter(|(_, c)| **c > 0).map(|(l, _)| l as u8).take(3).collect();
    let ws = herd(0.0, n);
    let zero = herd(0.0, 0);
    let base_w = rows.iter().find(|r| r.0 == wsize && r.1 == wpx && r.2 == 0).map_or(f64::NAN, |r| r.3.t.figures);
    let base_t = measure(run, p, &zero, hero, tiny, SkinLod::target(wpx), frames)?;
    csv.push_str(&format!("probe tiny 0,{:.3},{:.3}\n", base_t.start, base_t.end));
    let mut probes = format!(
        "\nWhere the worst row's arm time goes ({}x{}, {wpx} px, {n} asked: arm {:.2} ms, {} faces, by level {:?}). Each level it draws, forced on all {n}:\n\
         level | faces drawn | lit at {}x{} | flat fragments | at {}x{} | lighting (lit - flat) | raster+occluder+writes (flat - tiny) | vertices+setup (tiny) | ns a face (tiny) | ns a face (lit)\n",
        wsize.0, wsize.1, arm(wsize, wpx, n), worst.3.st.faces, worst.3.st.per_level, wsize.0, wsize.1, tiny.0, tiny.1
    );
    for l in levels {
        let lit = measure(run, p, &ws, hero, wsize, SkinLod { target_px: wpx, level: Some(l), flat: false }, frames)?;
        let flat = measure(run, p, &ws, hero, wsize, SkinLod { target_px: wpx, level: Some(l), flat: true }, frames)?;
        let small = measure(run, p, &ws, hero, tiny, SkinLod { target_px: wpx, level: Some(l), flat: false }, frames)?;
        for (name, m) in [("lit", &lit), ("flat", &flat), ("tiny", &small)] {
            csv.push_str(&format!("probe level {l} {name},{:.3},{:.3}\n", m.start, m.end));
        }
        let (a_lit, a_flat, a_tiny) = (lit.t.figures - base_w, flat.t.figures - base_w, small.t.figures - base_t.t.figures);
        let faces = lit.st.faces.max(1) as f64;
        probes.push_str(&format!(
            "{l:5} | {:11} | {a_lit:12.2} | {a_flat:14.2} | {a_tiny:9.2} | {:21.2} | {:36.2} | {a_tiny:21.2} | {:16.3} | {:15.3}\n",
            lit.st.faces, a_lit - a_flat, a_flat - a_tiny, a_tiny * 1e6 / faces, a_lit * 1e6 / faces
        ));
        run.note(format!("probe level {l}: lit {a_lit:.2}, flat {a_flat:.2}, tiny {a_tiny:.2} ms over {} faces", lit.st.faces));
    }
    p.core.set_fine_debug_levels(false);
    table.push_str(&probes);
    table.push('\n');
    table.push_str(&vram_notes);
    std::fs::write(run.out.join("cost.txt"), &table)?;
    std::fs::write(run.out.join("rows.csv"), &csv)?;
    run.note(table);

    // The herd at 4 px beside 8 px at 4K, 6 s, true pixels (the centre) over the whole frame
    // at half size.
    let size = shrink((3840, 2160));
    let film = if smoke { 3 } else { (6.0 * f64::from(FPS)).round() as u32 };
    let (cw, ch) = (size.0 / 2, size.1 / 2);
    let mut cells = Vec::new();
    let mut wholes = Vec::new();
    for px in [4.0f32, 8.0] {
        let crop_path = run.out.join("parts").join(format!("herd-{px}px.mkv"));
        let whole_path = run.out.join("parts").join(format!("herd-{px}px-whole.mkv"));
        let (mut a, mut b) = (Pipe::new(&crop_path, cw, ch)?, Pipe::new(&whole_path, cw, ch)?);
        p.core.forget_fine_levels();
        let cam = CoreCamera::framing(hero, YAW, PITCH, FOV, 80.0, size);
        let clock = Instant::now();
        let started = Instant::now();
        for f in 0..film {
            let t = f64::from(f) / f64::from(FPS);
            let (rgba, _, _) = skin_frame(run, p.sink, p.core, p.scene, p.rig, p.unit_m, &herd(t, n), &cam, t, clock, size, SkinLod::target(px))?;
            if smoke && f + 1 == film {
                cubarium_gpu::target::write_png(&run.out.join(format!("herd-{px}px.png")), size.0, size.1, &rgba)?;
            }
            a.put(&crop(&rgba, size, cw, ch))?;
            b.put(&half(&rgba, size))?;
        }
        a.finish()?;
        b.finish()?;
        run.note(format!("film {px} px: {film} frames in {:.1} s", started.elapsed().as_secs_f64()));
        cells.push((crop_path, format!("{px} px voxels at 4K: true pixels (the frame's centre)")));
        wholes.push((whole_path, format!("{px} px voxels at 4K: the whole frame at half size")));
    }
    cells.extend(wholes);
    compose(&run.out.join("herd-4px-vs-8px.mp4"), &cells, &run.out.join("parts"))?;
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    std::fs::write(run.out.join("log.txt"), &run.log)?;
    std::fs::write(run.out.join("DONE"), "skin perf matrix, probes and film written\n")?;
    Ok(())
}


// --- FINE-SKIN-APP: the app's own fine pass on a founded world ---------------------------

/// The app mode's herd: two rings round the focus, [`APP_RING`] adult frondgrazers on each,
/// [`APP_RADII`] world voxels out. One ring walks round its circle while the other crops; they
/// swap at [`APP_SWAP_S`]. A ring walks at one speed, so its bodies keep their spacing.
const APP_RING: usize = 6;
const APP_RADII: [f64; 2] = [7.0, 14.0];
/// The film's length and when the two rings swap walking and grazing (seconds).
const APP_FILM_S: f64 = 10.0;
const APP_SWAP_S: f64 = 5.0;
/// The film's framing: world voxels across the whole frame at the focus (the true-pixel crop,
/// the frame's centre half, covers half of it).
const APP_ACROSS: f32 = 80.0;
/// The hour of the day clock the drive's world starts at: the film is shot in daylight.
const APP_HOUR: f64 = 11.0;
/// How far a herd site's ground may rise or fall from its centre (world voxels), tried in turn.
const APP_FLAT: [u32; 3] = [2, 4, 8];
/// A body's box for the screen checks: its rig length across (any heading) and this share of
/// it tall, from the anchor up.
const APP_BOX_TALL: f32 = 0.7;
/// The checks skip the film's first half second (the fresh pass's level fades, the pose
/// driver's speed smoothing).
const APP_SETTLE_S: f64 = 0.5;
/// LIVE-WARM-2: the checked frames a LIVE film may draw before LIVE's arm arrives from its
/// warm-up thread (a quarter second of film).
const APP_ARM_WAIT: u32 = 15;
/// A walker's box counts as moving between two frames when this many pixels in it changed
/// by more than [`APP_DIFF_LEVEL`] in some channel; each walker must move in this share of
/// the checked frame pairs.
const APP_DIFF_PIXELS: u32 = 64;
const APP_DIFF_LEVEL: u8 = 6;
const APP_MOVING_SHARE: f64 = 0.9;

/// The app mode's staged world: the founded world, its own animals frozen (no other
/// frondgrazer), and the scripted herd.
struct AppHerd {
    scene: Scene,
    /// The herd's ids: ring 0 (walks first), then ring 1.
    ids: Vec<u64>,
    /// The rings' centre, world voxels (x, z).
    centre: [f64; 2],
    /// Walking speed, world voxels a second, and each body's angle on its ring at the start.
    speed: f64,
    phase0: Vec<f64>,
    /// A body's length, world voxels (the rig's).
    length: f32,
}

/// Body `k`'s place at film time `s`: (x, z) world voxels, heading (radians from +z toward
/// +x) and whether it walks.
fn ring_at(phase0: &[f64], speed: f64, centre: [f64; 2], k: usize, s: f64) -> ([f64; 2], f64, bool) {
    let ring = k / APP_RING;
    let walking = (ring == 0) == (s < APP_SWAP_S);
    let walked = if ring == 0 { s.min(APP_SWAP_S) } else { (s - APP_SWAP_S).max(0.0) };
    let r = APP_RADII[ring];
    let th = phase0[k] + walked * speed / r;
    // Along the circle: d/dth (sin, cos) = (sin, cos)(th + pi/2).
    ([centre[0] + r * th.sin(), centre[1] + r * th.cos()], th + std::f64::consts::FRAC_PI_2, walking)
}

/// The world column under world point (x, z).
fn column(world: &World, p: [f64; 2]) -> (i64, u32) {
    let c = world.config();
    let x = (p[0].floor() as i64).rem_euclid(i64::from(c.width));
    let z = (p[1].floor() as i64).rem_euclid(i64::from(c.depth)) as u32;
    (x, z)
}

/// A body's screen rectangle `[x0, y0, x1, y1]` (pixels) from its anchor (world voxels):
/// the box `length` across round it and [`APP_BOX_TALL`] of that tall. `None` if any corner
/// is behind the camera.
fn body_rect(view: &CoreView, size: (u32, u32), anchor: [f32; 3], length: f32) -> Option<[f32; 4]> {
    let h = length * 0.5;
    let mut r = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for (dx, dy, dz) in [(-h, 0.0, -h), (h, 0.0, -h), (-h, 0.0, h), (h, 0.0, h)]
        .into_iter()
        .flat_map(|(x, _, z)| [(x, 0.0, z), (x, length * APP_BOX_TALL, z)])
    {
        let q = view.project([anchor[0] + dx, anchor[1] + dy, anchor[2] + dz], size)?;
        r = [r[0].min(q[0]), r[1].min(q[1]), r[2].max(q[0]), r[3].max(q[1])];
    }
    Some(r)
}

/// The true-pixel crop: the frame's centre half, `[x0, y0, x1, y1]`.
fn crop_rect(size: (u32, u32)) -> [f32; 4] {
    let (cw, ch) = (size.0 / 2, size.1 / 2);
    let (x0, y0) = ((size.0 - cw) / 2, (size.1 - ch) / 2);
    [x0 as f32, y0 as f32, (x0 + cw) as f32, (y0 + ch) as f32]
}

fn inside(r: [f32; 4], c: [f32; 4]) -> bool {
    r[0] >= c[0] && r[1] >= c[1] && r[2] <= c[2] && r[3] <= c[3]
}

/// Whether solid ground stands between the eye and world point `p` (the last voxel and a
/// half before `p` not counted).
fn occluded(world: &World, eye: [f32; 3], p: [f32; 3]) -> bool {
    let v = world.view();
    let c = world.config();
    let d = [p[0] - eye[0], p[1] - eye[1], p[2] - eye[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let n = ((len - 1.5) / 0.25).max(0.0) as usize;
    (0..n).any(|i| {
        let t = i as f32 * 0.25 / len;
        let q = [eye[0] + d[0] * t, eye[1] + d[1] * t, eye[2] + d[2] * t];
        if q[1] < 0.0 || q[1] >= c.height as f32 {
            return false;
        }
        let (x, z) = column(world, [f64::from(q[0]), f64::from(q[2])]);
        v.is_solid(x, q[1] as u32, z)
    })
}

/// The 4K film camera on focus `f`.
fn app_camera(f: [f32; 3], size: (u32, u32)) -> CoreCamera {
    CoreCamera::framing(f, YAW, PITCH, free_cam::FOV_Y_DEG, APP_ACROSS, size)
}

/// Whether rings round `centre` hold the herd for the whole film: every place a body stands
/// is dry ground within `flat` of the centre's, its box inside the 4K true-pixel crop, and its
/// middle and top seen from the eye. Returns the ground at the centre.
fn ring_site(world: &World, phase0: &[f64], speed: f64, centre: [f64; 2], length: f32, flat: u32) -> Option<u32> {
    let size = (3840, 2160);
    let yc = dry(world, column(world, centre).0, column(world, centre).1)?;
    let focus = [centre[0] as f32, yc as f32 + 1.5, centre[1] as f32];
    let view = app_camera(focus, size).view(size);
    let crop = crop_rect(size);
    let steps = (APP_FILM_S * 4.0) as usize;
    for k in 0..phase0.len() {
        for i in 0..=steps {
            let (p, _, _) = ring_at(phase0, speed, centre, k, i as f64 * 0.25);
            let (x, z) = column(world, p);
            let y = dry(world, x, z)?;
            if y.abs_diff(yc) > flat {
                return None;
            }
            let anchor = [p[0] as f32, y as f32 + 1.0, p[1] as f32];
            if !inside(body_rect(&view, size, anchor, length)?, crop) {
                return None;
            }
            for up in [0.35, APP_BOX_TALL] {
                if occluded(world, view.eye, [anchor[0], anchor[1] + length * up, anchor[2]]) {
                    return None;
                }
            }
        }
    }
    Some(yc)
}

/// The founded `cfg` world (seed 53) and a herd site found for it: the rings' centre nearest
/// the world's middle where [`ring_site`] holds, the flattest allowance first.
fn app_herd(cfg: &VoxelConfig, walk_mps: f64, length_m: f64, run: &mut Run) -> Result<AppHerd> {
    let mut sim = cfg.sim.clone();
    sim.world.day.start_hour = APP_HOUR;
    let prepared = cubarium_session::prepare_new(&sim, &cubarium_session::WorldSpec { seed: Some(53), ..Default::default() })?;
    let (world, flora, mut fauna) = (prepared.world, prepared.flora, prepared.fauna);
    let v = world.config().voxel_m;
    let (w, d) = (world.config().width, world.config().depth);
    let speed = walk_mps / v;
    let length = (length_m / v) as f32;
    let mut rng = Rng(0x00F1_5E5C_1A99);
    // Evenly round each ring, the outer half a step turned.
    let phase0: Vec<f64> = (0..2 * APP_RING)
        .map(|k| {
            let step = std::f64::consts::TAU / APP_RING as f64;
            (k % APP_RING) as f64 * step + if k >= APP_RING { step * 0.5 } else { 0.0 } + (rng.unit() - 0.5) * 0.1
        })
        .collect();
    let searched = Instant::now();
    let mut found = None;
    'flat: for flat in APP_FLAT {
        for r in (0..(w.min(d) as i64 / 2 - 24)).step_by(2) {
            for dz in (-r..=r).step_by(2) {
                for dx in (-r..=r).step_by(2) {
                    if dx.abs() != r && dz.abs() != r {
                        continue;
                    }
                    let centre = [f64::from(w / 2) + dx as f64 + 0.5, f64::from(d / 2) + dz as f64 + 0.5];
                    if let Some(yc) = ring_site(&world, &phase0, speed, centre, length, flat) {
                        found = Some((centre, yc, flat));
                        break 'flat;
                    }
                }
            }
        }
    }
    let (centre, ground, flat) = found.context("no herd site: no rings of dry, seen ground in the crop")?;
    run.note(format!(
        "herd site: rings {APP_RADII:?} round ({:.1}, {:.1}), ground {ground}, within {flat} of it (searched {:.1} s); {:.2} world voxels a second; body {length:.1} world voxels",
        centre[0], centre[1], searched.elapsed().as_secs_f64(), speed
    ));
    let mut ids = Vec::new();
    for k in 0..phase0.len() {
        let (p, heading_rad, _) = ring_at(&phase0, speed, centre, k, 0.0);
        let (x, z) = column(&world, p);
        let before: HashSet<u64> = fauna.view().animals.iter().map(|a| a.id).collect();
        ensure!(
            fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad }),
            "frondgrazer {k} refused at ({x}, {z})"
        );
        let new: Vec<u64> = fauna.view().animals.iter().map(|a| a.id).filter(|id| !before.contains(id)).collect();
        ensure!(new.len() == 1, "frondgrazer {k}: {} bodies made", new.len());
        ids.push(new[0]);
    }
    let adult = fauna.view().config.founder(Founder::Browser).core.body_max;
    // The world's own frondgrazers go: the film's fine pass draws the herd alone.
    let herd: HashSet<u64> = ids.iter().copied().collect();
    let mut animals: Vec<Animal> = fauna.view().animals.iter().filter(|a| a.founder != Some(Founder::Browser) || herd.contains(&a.id)).cloned().collect();
    for a in animals.iter_mut().filter(|a| herd.contains(&a.id)) {
        a.body = adult;
    }
    let stands = flora.view().stands.to_vec();
    let scene = Scene {
        world,
        flora,
        fauna,
        stands,
        seeded: HashSet::new(),
        animals,
        fennecs: Vec::new(),
        hero: [centre[0] as f32, ground as f32 + 1.5, centre[1] as f32],
        exponent: cfg.plants.bend_exponent as f32,
        turn: cfg.plants.turn,
        walk: None,
    };
    let mut h = AppHerd { scene, ids, centre, speed, phase0, length };
    app_script(&mut h, 0);
    Ok(h)
}

/// The herd at film tick `k` (from 0): each body on its ring at its place for that time,
/// standing on the ground there; the walking ring walks, the other crops.
fn app_script(h: &mut AppHerd, k: u64) {
    let s = k as f64 / HZ;
    let v = h.scene.world.config().voxel_m;
    for (i, id) in h.ids.iter().enumerate() {
        let (p, heading, walking) = ring_at(&h.phase0, h.speed, h.centre, i, s);
        let (x, z) = column(&h.scene.world, p);
        let y = h.scene.world.view().surface_y(x, z);
        let Some(a) = h.scene.animals.iter_mut().find(|a| a.id == *id) else { continue };
        a.state = if walking { State::Walking } else { State::Cropping };
        a.speed_m_s = if walking { h.speed * v } else { 0.0 };
        a.pose.x = p[0] * v;
        a.pose.z = p[1] * v;
        a.pose.heading_rad = heading;
        if let Some(y) = y {
            a.site = cubarium_voxel_flora::Site { x: x as u32, y, z };
            a.pose.y_m = (f64::from(y) + 1.0) * v;
        }
    }
}

/// The herd's drawn figures in a frame: (id, anchor) from the sink's figure track.
fn herd_figures<T: SinkTarget>(sink: &VoxelGpuSink<T>, h: &AppHerd) -> Vec<(u64, [f32; 3])> {
    let pick = sink.figure_pick();
    h.ids.iter().filter_map(|id| pick.figures.iter().find(|f| f.id == *id).map(|f| (*id, f.pos))).collect()
}

/// The film's checks, frame by frame: every herd body drawn and inside the true-pixel crop,
/// the fine pass posing exactly the herd in view, and each walker's box changing between
/// consecutive frames.
/// LIVE-WARM: one film's frame wall times (the app frame alone), for its median and slowest.
/// LIVE-WARM-2: each frame's kind (a tick frame staged a new 20 Hz tick: the herd scripted and
/// the world uploaded; the frames between ticks did not) and where its wall went on the CPU.
struct FrameWalls {
    name: String,
    frames: Vec<Walled>,
}

#[derive(Clone, Copy)]
struct Walled {
    t: f64,
    ms: f64,
    tick: bool,
    cpu: free_cam::FreeCpu,
    poll_ms: f64,
    waits: u64,
}

/// The two kinds of frame, by name.
const KINDS: [(bool, &str); 2] = [(true, "tick"), (false, "between")];

impl FrameWalls {
    fn new(name: &str) -> FrameWalls {
        FrameWalls { name: name.to_string(), frames: Vec::new() }
    }

    fn median_of(ms: &mut [f64]) -> f64 {
        if ms.is_empty() {
            return 0.0;
        }
        ms.sort_by(f64::total_cmp);
        ms[ms.len() / 2]
    }

    /// Note a frame (`tick`: it staged a new tick); one over twice the median of its kind so
    /// far (after 10 of them) is logged at once, on the render-timing clock.
    fn push(&mut self, t: f64, ms: f64, tick: bool, fr: &free_cam::FreeFrame) {
        let mut kind: Vec<f64> = self.frames.iter().filter(|f| f.tick == tick).map(|f| f.ms).collect();
        if kind.len() >= 10 {
            let median = Self::median_of(&mut kind);
            if ms > 2.0 * median {
                cubarium::sink::gpu::pack_timer::render_timing(format_args!(
                    "capture {}: {} frame at t {t:.2} s took {ms:.1} ms wall (median so far {median:.1})",
                    self.name,
                    if tick { "tick" } else { "between" }
                ));
            }
        }
        self.frames.push(Walled { t, ms, tick, cpu: fr.cpu, poll_ms: fr.poll_ms, waits: fr.waits });
    }

    /// The frames after the film's first (a fresh pass's first frame builds its targets and
    /// levels: not a frame of the film's own kind), of kind `tick`.
    fn kind(&self, tick: bool) -> impl Iterator<Item = &Walled> {
        self.frames.iter().skip(1).filter(move |f| f.tick == tick)
    }

    fn median(&self) -> f64 {
        Self::median_of(&mut self.frames.iter().map(|f| f.ms).collect::<Vec<_>>())
    }

    fn kind_median(&self, tick: bool, of: impl Fn(&Walled) -> f64) -> f64 {
        Self::median_of(&mut self.kind(tick).map(of).collect::<Vec<_>>())
    }

    /// The `n` slowest frames, slowest first, as (t, ms).
    fn slowest(&self, n: usize) -> Vec<(f64, f64)> {
        let mut v: Vec<(f64, f64)> = self.frames.iter().map(|f| (f.t, f.ms)).collect();
        v.sort_by(|a, b| b.1.total_cmp(&a.1));
        v.truncate(n);
        v
    }

    /// "median M ms, slowest A ms at t T, B ms at t U, ...", then each kind's medians: the
    /// wall and its parts (LIVE-WARM-2).
    fn line(&self) -> String {
        let slow: Vec<String> = self.slowest(5).iter().map(|(t, ms)| format!("{ms:.1} ms at t {t:.2}")).collect();
        let parts: Vec<String> = KINDS.iter().map(|&(tick, name)| self.parts(tick, name)).collect();
        format!("{} frames, median {:.1} ms wall, slowest {}; {}", self.frames.len(), self.median(), slow.join(", "), parts.join("; "))
    }

    /// One kind's medians (after the first frame): the wall, the submit and its parts, the
    /// fine pass's prepare and LIVE's finish inside the recording, the wait for the frame and
    /// its read-back, and the device waits.
    fn parts(&self, tick: bool, name: &str) -> String {
        let n = self.kind(tick).count();
        let m = |of: &dyn Fn(&Walled) -> f64| self.kind_median(tick, of);
        let fine = |of: fn(&cubarium_gpu::wgpu_backend::render_core::FineCpu) -> f64| move |w: &Walled| w.cpu.fine.as_ref().map_or(0.0, of);
        format!(
            "{name} frames {n}: median wall {:.1} ms = submit {:.1} (uploads {:.1}, prepare_fine {:.1}, record {:.1} [fine prepare {:.2}, LIVE finish {:.2}], queue submit {:.1}) + wait and read-back {:.1}; device waits {:.0}",
            m(&|w| w.ms), m(&|w| w.cpu.total_ms), m(&|w| w.cpu.uploads_ms), m(&|w| w.cpu.prepare_fine_ms), m(&|w| w.cpu.record_ms),
            m(&fine(|f| f.prepare_ms)), m(&fine(|f| f.live_finish_ms)), m(&|w| w.cpu.submit_ms), m(&|w| w.poll_ms), m(&|w| w.waits as f64),
        )
    }

    /// **LIVE-WARM-2's switch verdict**: within `window` s after each switch in `switches`, no
    /// frame over twice the median of its own kind (tick frames against the tick frames'
    /// median, the frames between ticks against theirs; both over the film after its first
    /// frame). The line (both medians, each switch's worst frame of each kind) and whether it
    /// held.
    fn switch_verdict(&self, switches: &[f64], window: f64) -> (String, bool) {
        let medians = KINDS.map(|(tick, _)| self.kind_median(tick, |w| w.ms));
        let mut ok = true;
        let mut parts = vec![format!("medians: tick {:.1} ms, between {:.1} ms", medians[0], medians[1])];
        for &at in switches {
            for (k, &(tick, name)) in KINDS.iter().enumerate() {
                let worst = self.kind(tick).filter(|f| f.t >= at && f.t < at + window).max_by(|a, b| a.ms.total_cmp(&b.ms));
                match worst {
                    Some(w) => {
                        let ratio = w.ms / medians[k].max(1e-9);
                        let held = ratio <= 2.0;
                        ok &= held;
                        parts.push(format!("switch at {at:.2} s, worst {name} frame {:.1} ms at t {:.2} ({ratio:.2}x{})", w.ms, w.t, if held { "" } else { ", over 2x" }));
                    }
                    None => parts.push(format!("switch at {at:.2} s: no {name} frame")),
                }
            }
        }
        (format!("{}; {}", parts.join("; "), if ok { "PASS" } else { "FAIL" }), ok)
    }
}

#[derive(Default)]
struct AppChecks {
    frames: u32,
    /// Frames missing a herd figure, frames with a body's box outside the crop (and the first
    /// such box), frames whose posed fine figures differ from the herd in view.
    missing: u32,
    outside: u32,
    first_outside: Option<String>,
    posed_off: u32,
    posed_seen: std::collections::BTreeSet<u32>,
    /// Per body: (frame pairs it walked through, of those the pairs its box changed in).
    moved: std::collections::BTreeMap<usize, (u32, u32)>,
    /// LIVE-APP: the style the film asks for (`None`: a switch, not checked), frames whose fine
    /// instances are not all drawn in it (LIVE: every one LIVE, its jobs all made; SKIN: none
    /// LIVE), and frames a style switch was fading.
    style: Option<cubarium::voxel::FineAnimalDraw>,
    style_off: u32,
    style_fading: u32,
    /// LIVE-WARM-2: frames of a LIVE film drawn before LIVE's arm arrived from its warm-up
    /// thread (SKIN, by design); at most [`APP_ARM_WAIT`] of them.
    arm_wait: u32,
}

impl AppChecks {
    #[allow(clippy::too_many_arguments)]
    fn frame<T: SinkTarget>(&mut self, sink: &VoxelGpuSink<T>, h: &AppHerd, view: &CoreView, size: (u32, u32), rgba: &[u8], prev: Option<&[u8]>, t: f64, smoke: bool, bones: usize) {
        if t < APP_SETTLE_S && !smoke {
            return;
        }
        self.frames += 1;
        let figs = herd_figures(sink, h);
        if figs.len() != h.ids.len() {
            self.missing += 1;
        }
        let crop = crop_rect(size);
        let frame = [0.0, 0.0, size.0 as f32, size.1 as f32];
        let mut in_view = 0;
        let mut out = false;
        for (k, id) in h.ids.iter().enumerate() {
            let Some(&(_, pos)) = figs.iter().find(|f| f.0 == *id) else { continue };
            let Some(r) = body_rect(view, size, pos, h.length) else {
                out = true;
                continue;
            };
            if r[2] > frame[0] && r[0] < frame[2] && r[3] > frame[1] && r[1] < frame[3] {
                in_view += 1;
            }
            if !inside(r, crop) {
                out = true;
                if self.first_outside.is_none() {
                    self.first_outside = Some(format!("t {t:.2} body {k} box [{:.0}, {:.0}, {:.0}, {:.0}] crop {crop:?}", r[0], r[1], r[2], r[3]));
                }
            }
            // A walker through this pair of frames: its box changed?
            let dt = 1.0 / f64::from(FPS);
            let walks = ring_at(&h.phase0, h.speed, h.centre, k, t).2 && ring_at(&h.phase0, h.speed, h.centre, k, t - dt).2;
            if let (Some(prev), true, false) = (prev, walks, smoke) {
                let (x0, y0) = (r[0].max(0.0) as u32, r[1].max(0.0) as u32);
                let (x1, y1) = (r[2].min(size.0 as f32) as u32, r[3].min(size.1 as f32) as u32);
                let mut changed = 0u32;
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = ((y * size.0 + x) * 4) as usize;
                        if (0..3).any(|c| rgba[i + c].abs_diff(prev[i + c]) > APP_DIFF_LEVEL) {
                            changed += 1;
                        }
                    }
                }
                let e = self.moved.entry(k).or_default();
                e.0 += 1;
                e.1 += u32::from(changed >= APP_DIFF_PIXELS);
            }
        }
        if out {
            self.outside += 1;
        }
        let st = sink.fine_stats().unwrap_or_default();
        let posed = st.bones / bones.max(1) as u32;
        self.posed_seen.insert(posed);
        if posed != in_view {
            self.posed_off += 1;
        }
        self.style_fading += u32::from(st.style_fading > 0);
        let live_ok = |live: &cubarium_gpu::wgpu_backend::render_core::LiveStats| live.dropped == 0 && live.jobs >= st.live;
        let ok = match self.style {
            Some(cubarium::voxel::FineAnimalDraw::Live) => st.live == in_view && sink.fine_live_stats().is_some_and(|l| live_ok(&l)),
            Some(cubarium::voxel::FineAnimalDraw::Skin) => st.live == 0,
            None => sink.fine_live_stats().is_none_or(|l| live_ok(&l)),
        };
        let waiting = self.style == Some(cubarium::voxel::FineAnimalDraw::Live) && sink.fine_live_stats().is_none();
        self.arm_wait += u32::from(waiting);
        self.style_off += u32::from(!ok && !waiting);
    }

    /// One line, and whether every check held.
    fn verdict(&self, h: &AppHerd) -> (String, bool) {
        let moving: Vec<String> = self.moved.iter().map(|(k, (n, m))| format!("{k}: {m}/{n}")).collect();
        let slow = self.moved.values().filter(|(n, m)| f64::from(*m) < APP_MOVING_SHARE * f64::from(*n)).count();
        let walkers_seen = self.moved.len();
        let ok = self.frames > 0 && self.missing == 0 && self.outside == 0 && self.posed_off == 0 && slow == 0 && self.style_off == 0 && self.arm_wait <= APP_ARM_WAIT;
        (
            format!(
                "{} frames checked; herd {} bodies; frames missing a figure {}; frames with a box outside the crop {}{}; frames whose posed fine figures differ from the herd in view {} (posed counts seen {:?}); walkers' boxes changed (pairs moved / walked) {} [{} below {:.0}%]; style {:?}: frames not drawn in it {}, frames a switch faded {}, frames before LIVE's arm arrived {} (at most {APP_ARM_WAIT}); {}",
                self.frames,
                h.ids.len(),
                self.missing,
                self.outside,
                self.first_outside.as_ref().map(|s| format!(" (first: {s})")).unwrap_or_default(),
                self.posed_off,
                self.posed_seen,
                if walkers_seen == 0 { "none checked".to_string() } else { moving.join(", ") },
                slow,
                APP_MOVING_SHARE * 100.0,
                self.style.map(|s| s.name()),
                self.style_off,
                self.style_fading,
                self.arm_wait,
                if ok { "PASS" } else { "FAIL" }
            ),
            ok,
        )
    }
}

// Hosted staging waits for the sky plane; free_frame uploads the staged volume itself.
fn app_stage<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, scene: &Scene, tick: u64) -> Result<()> {
    let mut wv = scene.world.view();
    wv.tick = tick;
    let fv = FloraView { stands: (&scene.stands).into(), crowns: CrownCache::none(), ..scene.flora.view() };
    let av = FaunaView { animals: &scene.animals, ..scene.fauna.view() };
    let started = Instant::now();
    loop {
        if sink.stage_view(&wv, fv, av) && !sink.light_pending() {
            return Ok(());
        }
        ensure!(started.elapsed() < Duration::from_secs(60), "the sky plane never arrived");
        sink.wait_sky(Duration::from_millis(20));
    }
}

/// One app frame at film time `t`: the herd staged at its tick, the free camera's frame drawn
/// by the sink's own render core (the app's fine pass: its detail, its rigged poses).
fn app_frame<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, h: &mut AppHerd, last_tick: &mut Option<u64>, film0: Instant, t: f64, view: &CoreView, size: (u32, u32)) -> Result<free_cam::FreeFrame> {
    let k = (t * HZ).floor() as u64;
    let mut upload = false;
    if *last_tick != Some(k) {
        app_script(h, k);
        app_stage(sink, &h.scene, 1000 + k)?;
        *last_tick = Some(k);
        upload = true;
    }
    sink.set_presenter_clock(Some(film0 + Duration::from_secs_f64(t)));
    sink.set_clock(1000 + k, (t * HZ).fract());
    sink.free_frame(view, free_cam::traced_four_samples(), size, upload)
}

// LIVE-VRAM: exact bytes for every allocation, including block membership, rather than a
// truncated list of the largest labels. Each invocation owns exactly one arm and size.
fn app_allocations<T: SinkTarget>(sink: &VoxelGpuSink<T>, out: &Path, phase: &str, arm: &str, size: (u32, u32)) -> Result<()> {
    let (gpu, _) = sink.renderer_parts();
    let report = gpu.device.generate_allocator_report().context("no allocator report")?;
    let allocations: Vec<_> = report.allocations.iter().enumerate().map(|(index, a)| {
        serde_json::json!({ "index": index, "label": a.name, "bytes": a.size, "offset": a.offset })
    }).collect();
    let blocks: Vec<_> = report.blocks.iter().map(|b| {
        serde_json::json!({ "bytes": b.size, "first_allocation": b.allocations.start, "end_allocation": b.allocations.end })
    }).collect();
    let fine = sink.fine_stats().map(|s| serde_json::json!({
        "instances": s.instances, "entries": s.entries, "draws": s.draws,
        "per_level": s.per_level, "fading": s.fading, "faces": s.faces,
        "dropped": s.dropped, "model_bytes": s.model_bytes, "bones": s.bones,
        "live": s.live, "style_fading": s.style_fading,
    }));
    let live = sink.fine_live_stats().map(|s| serde_json::json!({
        "jobs": s.jobs, "dropped": s.dropped, "vertices": s.vertices,
        "triangles": s.triangles, "words": s.words, "rows": s.rows,
        "buffer_bytes": s.buffer_bytes, "off_frame": s.off_frame,
    }));
    let data = serde_json::json!({
        "phase": phase, "pid": std::process::id(), "arm": arm, "size": [size.0, size.1],
        "allocated_bytes": report.total_allocated_bytes, "reserved_bytes": report.total_reserved_bytes,
        "nvidia_smi_mib": vram(sink).2,
        "fine": fine, "live": live,
        "allocations": allocations, "blocks": blocks,
    });
    std::fs::write(out.join(format!("{phase}-allocations.json")), serde_json::to_vec_pretty(&data)?)?;
    Ok(())
}

fn app_vram<T: SinkTarget>(run: &mut Run, sink: &mut VoxelGpuSink<T>, herd: &mut AppHerd, arm: &str) -> Result<()> {
    let size = run.size;
    app_allocations(sink, &run.out, "bounded-warm", arm, (160, 90))?;
    let camera = if std::env::var_os("LAYER_A_FAR").is_some() {
        CoreCamera::framing(herd.scene.hero, YAW, PITCH, free_cam::FOV_Y_DEG, 320.0, size)
    } else { app_camera(herd.scene.hero, size) };
    let view = camera.view(size);
    let clock = Instant::now();
    let mut last = None;
    // Match the old table's script and warm-up, without comparing arms or sizes in this
    // process, collecting timings, or writing films. Frames are read back as in the app probe.
    let frames = if std::env::var_os("LAYER_A_SETTLE").is_some() { 481 } else { 159 };
    for f in 0..frames {
        // Freeze after the original script's last frame while the rect's quiet windows elapse.
        let fr = app_frame(sink, herd, &mut last, clock, f64::from(f.min(158)) / f64::from(FPS), &view, size)?;
        if std::env::var_os("LAYER_A_SETTLE").is_some() && matches!(f, 158 | 480) {
            let phase = if f == 158 { "before-quiet" } else { "after-quiet" };
            app_allocations(sink, &run.out, phase, arm, size)?;
            cubarium_gpu::target::write_png(&run.out.join(format!("{phase}.png")), size.0, size.1, &fr.rgba)?;
        }
    }
    let fine = sink.fine_stats();
    match arm {
        "off" => ensure!(fine.is_none(), "off still holds a fine pass"),
        "skin" => ensure!(fine.is_some_and(|s| s.instances == herd.ids.len() as u32 && s.live == 0 && s.dropped == 0), "SKIN herd not drawn: {fine:?}"),
        "live" => ensure!(fine.is_some_and(|s| s.instances == herd.ids.len() as u32 && s.live == s.instances && s.style_fading == 0 && s.dropped == 0), "LIVE herd not ready: {fine:?}"),
        _ => unreachable!(),
    }
    ensure!(arm == "live" || sink.fine_live_stats().is_none(), "{arm} still holds LIVE's arm");
    app_allocations(sink, &run.out, "drawn", arm, size)?;
    // Separate live resources from destruction deferred until submitted work completes.
    let (gpu, _) = sink.renderer_parts();
    gpu.wait_off_frame(None, Duration::from_secs(30))?;
    app_allocations(sink, &run.out, "settled", arm, size)?;
    if arm == "live" {
        let counts = sink.fine_live_counts()?.context("no LIVE counts")?;
        run.note(format!("LIVE counts: {counts:?}"));
        std::fs::write(run.out.join("live-counts.json"), serde_json::to_vec_pretty(&serde_json::json!({
            "voxels": counts.voxels, "faces": counts.faces,
            "voxels_past_room": counts.voxels_past_room, "faces_past_room": counts.faces_past_room,
            "triangles_skipped": counts.triangles_skipped,
        }))?)?;
        ensure!(counts.voxels > 0 && counts.faces > 0, "LIVE produced no geometry: {counts:?}");
        ensure!(counts.voxels_past_room == 0 && counts.faces_past_room == 0 && counts.triangles_skipped == 0 && sink.fine_live_stats().is_some_and(|s| s.dropped == 0), "LIVE ran out of room: {counts:?}");
    }
    run.note(format!("VRAM {arm} {}x{}: fine {fine:?}, LIVE {:?}", size.0, size.1, sink.fine_live_stats()));
    std::fs::write(run.out.join("log.txt"), &run.log)?;
    std::fs::write(run.out.join("DONE"), "fresh-process app VRAM allocations written\n")?;
    Ok(())
}

fn app_main(argv: &[String]) -> Result<()> {
    let usage = "fine_voxel_capture app|app-smoke|app-probe|app-vram OUT --config TOML [--rig DIR] [--models DIR] [--only films|timing] [--arm off|skin|live --size WIDTHxHEIGHT]";
    let smoke = argv.first().map(String::as_str) == Some("app-smoke");
    let probe = argv.first().map(String::as_str) == Some("app-probe");
    let vram_only = argv.first().map(String::as_str) == Some("app-vram");
    let out = PathBuf::from(argv.get(1).context(usage)?);
    let flag = |k: &str| argv.iter().position(|x| x == k).and_then(|i| argv.get(i + 1)).cloned();
    let config = PathBuf::from(flag("--config").context(usage)?);
    // LIVE-WARM-2: `--only films` (the films and the switch: a GPU shared with others) or
    // `--only timing` (the one-pass timing rows alone: the GPU to itself), into one folder:
    // the films' log.txt and FILMS-DONE, the timing's timing-log.txt, cost.txt, rows.csv and
    // DONE. Without it, both, as before.
    let only = flag("--only");
    ensure!(matches!(only.as_deref(), None | Some("films") | Some("timing")), "{usage}");
    let (do_films, do_timing) = (only.as_deref() != Some("timing"), only.as_deref() != Some("films"));
    std::fs::create_dir_all(if vram_only { out.clone() } else { out.join("parts") })?;
    let text = std::fs::read_to_string(&config).with_context(|| config.display().to_string())?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse::<toml::Table>()?).try_into()?;
    cfg.figures.plants = PlantDraw::Models;
    cfg.lighting = Lighting::Lit;
    cfg.render.fine.enabled = true;
    if let Some(r) = flag("--rig") { cfg.render.fine.rig_dir = Some(r.into()); }
    if let Some(m) = flag("--models") { cfg.render.fine.models_dir = m.into(); }
    let vram_arm = if vram_only {
        let arm = flag("--arm").context(usage)?;
        ensure!(matches!(arm.as_str(), "off" | "skin" | "live"), "{usage}");
        // Select before constructing the sink: off never loads fine models, SKIN never
        // creates LIVE's arm, and LIVE never inherits a different arm's resources.
        cfg.render.fine.enabled = arm != "off";
        cfg.render.fine.detail = cubarium::voxel::FineDetail::Normal;
        cfg.render.fine.animal_draw = if arm == "live" { cubarium::voxel::FineAnimalDraw::Live } else { cubarium::voxel::FineAnimalDraw::Skin };
        Some(arm)
    } else { None };
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let mut run = Run { out: out.clone(), size: if smoke { (160, 90) } else { (3840, 2160) }, look: free_cam::traced_four_samples(), log: String::new(), t0: Instant::now() };
    if vram_only {
        let size = flag("--size").context(usage)?;
        let (w, h) = size.split_once('x').context(usage)?;
        run.size = (w.parse()?, h.parse()?);
        ensure!(run.size.0 > 0 && run.size.1 > 0, "{usage}");
    }
    // SHREDDER-APP: this film's checks are about the frondgrazer herd alone.
    cfg.render.fine.rigs.retain(|name, _| name == "frondgrazer");
    let rig_dir = cfg.render.fine.rig_entries().get("frondgrazer").map(|r| r.dir.clone()).context("no frondgrazer rig")?;
    let rig = frig::read(&rig_dir)?;
    let walk_mps = f64::from(rig.clip("walk").and_then(|c| c.speed_mps).unwrap_or(rig.length_m));
    run.note(format!("config {}; rig {} ({} bones, walk {walk_mps:.3} m/s); fine {:?}", config.display(), rig_dir.display(), rig.bones.len(), cfg.render.fine));
    let mut herd = app_herd(&cfg, walk_mps, f64::from(rig.length_m), &mut run)?;
    if std::env::var_os("LAYER_A_FAR").is_some() {
        // The normal app fixture also keeps every non-herd species from the founded world.
        // This arm measures the named herd alone, rather than their screen-spanning union.
        herd.scene.animals.retain(|a| herd.ids.contains(&a.id));
    }
    let day = herd.scene.world.view().weather;
    run.note(format!(
        "day: phase {:.3} (0.5 noon), daylight {:.2}, sun elevation {:.1} deg",
        day.day_phase, day.daylight, day.sun_elevation.to_degrees()
    ));
    ensure!(day.daylight >= 0.9, "the film is not in daylight ({:.2})", day.daylight);
    let hero = herd.scene.hero;
    let cam = |size: (u32, u32)| app_camera(hero, size);
    if probe {
        // CPU only: the herd's boxes at every quarter second in the 4K frame.
        let size = (3840, 2160);
        let view = cam(size).view(size);
        let crop = crop_rect(size);
        for i in 0..=40 {
            let s = i as f64 * 0.25;
            app_script(&mut herd, (s * HZ).round() as u64);
            let mut line = format!("t {s:5.2}:");
            for id in &herd.ids {
                let a = herd.scene.animals.iter().find(|a| a.id == *id).context("herd body")?;
                let v = herd.scene.world.config().voxel_m;
                let anchor = [(a.pose.x / v) as f32, (a.pose.y_m / v) as f32, (a.pose.z / v) as f32];
                let r = body_rect(&view, size, anchor, herd.length).context("behind the camera")?;
                line.push_str(&format!(" [{:.0},{:.0} {:.0},{:.0}{}]", r[0], r[1], r[2], r[3], if inside(r, crop) { "" } else { " OUT" }));
            }
            run.note(line);
        }
        std::fs::write(run.out.join("log.txt"), &run.log)?;
        return Ok(());
    }
    // Use the hosted app's construction path: torus worlds defer the unused strip targets.
    cfg.sim.world = herd.scene.world.config().clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::offscreen_with(&cfg, proj, cubarium::voxel::load_models(&cfg), OffscreenOptions::default())?;
    app_stage(&mut sink, &herd.scene, 1000)?;
    let p = sink.params();
    run.note(format!("world {}x{}x{}, wrap_z {}; herd of {} at {:?} (one ring walking, one cropping; swap at {APP_SWAP_S} s)", p.width, p.height, p.depth, p.wrap_z, herd.ids.len(), herd.scene.hero));
    // Warm at the bounded size: the core built and the hardware sun compiled (bounded).
    let tiny = (160u32, 90u32);
    let film0 = Instant::now();
    let mut last = None;
    let hw = cubarium_gpu::wgpu_backend::ray_queries_allowed() && sink.renderer_parts().0.ray_queries();
    let warm_at = Instant::now();
    for i in 0..600 {
        app_frame(&mut sink, &mut herd, &mut last, film0, 0.0, &cam(tiny).view(tiny), tiny)?;
        let arm_ready = vram_arm.as_deref() != Some("live") || sink.fine_live_stats().is_some();
        if (!hw || sink.free_core_state().is_some_and(|s| s.0)) && arm_ready && i >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    run.note(format!("warm in {:.1} s; sun traced {:?}; fine {:?}", warm_at.elapsed().as_secs_f64(), sink.free_core_state().map(|s| s.0), sink.fine_stats()));
    if let Some(arm) = vram_arm {
        ensure!(!hw || sink.free_core_state().is_some_and(|s| s.0), "hardware sun did not warm up");
        ensure!(arm != "live" || sink.fine_live_stats().is_some(), "LIVE's arm did not warm up");
        return app_vram(&mut run, &mut sink, &mut herd, &arm);
    }

    // The film: two arms, the same 10 s each from a fresh start of the same script. LIVE-APP
    // (`--compare styles`, the default): SKIN beside LIVE at normal detail; FINE-SKIN-APP's
    // (`--compare detail`): normal beside fine, both SKIN.
    use cubarium::voxel::{FineAnimalDraw, FineDetail};
    let by_style = flag("--compare").as_deref() != Some("detail");
    let arms: [(FineDetail, FineAnimalDraw); 2] = if by_style {
        [(FineDetail::Normal, FineAnimalDraw::Skin), (FineDetail::Normal, FineAnimalDraw::Live)]
    } else {
        [(FineDetail::Normal, FineAnimalDraw::Skin), (FineDetail::Fine, FineAnimalDraw::Skin)]
    };
    let arm_name = |detail: FineDetail, draw: FineAnimalDraw| if by_style { draw.name().to_string() } else { detail.name().to_string() };
    let size = run.size;
    let frames = if smoke { 6 } else { (APP_FILM_S * f64::from(FPS)).round() as u32 };
    let view = cam(size).view(size);
    let (cw, ch) = (size.0 / 2, size.1 / 2);
    let start = herd.scene.animals.clone();
    let mut cells = Vec::new();
    let mut wholes = Vec::new();
    let mut failed: Vec<String> = Vec::new();
    // A fresh fine pass (levels, styles and poses from nothing) in `draw` at `detail`.
    let fresh = |sink: &mut VoxelGpuSink<Offscreen>, herd: &mut AppHerd, detail: FineDetail, draw: FineAnimalDraw| -> Result<()> {
        herd.scene.animals = start.clone();
        let mut last = None;
        sink.set_fine_enabled(false);
        app_frame(sink, herd, &mut last, film0, 0.0, &cam(tiny).view(tiny), tiny)?;
        sink.set_fine_enabled(true);
        sink.set_fine_detail(detail);
        sink.set_fine_animal_draw(draw);
        Ok(())
    };
    for (detail, draw) in arms.into_iter().filter(|_| do_films) {
        fresh(&mut sink, &mut herd, detail, draw)?;
        let mut last = None;
        let name = arm_name(detail, draw);
        let crop_path = run.out.join("parts").join(format!("{name}.mkv"));
        let whole_path = run.out.join("parts").join(format!("{name}-whole.mkv"));
        let (mut a, mut b) = (Pipe::new(&crop_path, cw, ch)?, Pipe::new(&whole_path, cw, ch)?);
        let film = Instant::now();
        let mut acts = std::collections::BTreeMap::<String, u32>::new();
        let mut checks = AppChecks { style: Some(draw), ..AppChecks::default() };
        let mut prev: Option<Vec<u8>> = None;
        let mut walls = FrameWalls::new(&name);
        let mut live_at: Option<f64> = None;
        for f in 0..frames {
            let t = f64::from(f) / f64::from(FPS);
            let wall = Instant::now();
            let before = last;
            let fr = app_frame(&mut sink, &mut herd, &mut last, film, t, &view, size)?;
            walls.push(t, wall.elapsed().as_secs_f64() * 1e3, last != before, &fr);
            if live_at.is_none() && sink.fine_live_stats().is_some() {
                live_at = Some(t);
            }
            checks.frame(&sink, &herd, &view, size, &fr.rgba, prev.as_deref(), t, smoke, rig.bones.len());
            prev = Some(fr.rgba.clone());
            if f == 0 {
                let (alloc, _, smi) = vram(&sink);
                let live = sink.fine_live_stats();
                run.note(format!(
                    "{name}: device allocated {:.0} MiB, nvidia-smi {smi:?} MiB; LIVE built in {:?} ms, its buffers {:?} MiB",
                    alloc as f64 / 1048576.0, live.map(|l| (l.build_ms * 10.0).round() / 10.0), live.map(|l| l.buffer_bytes >> 20)
                ));
                ensure!(alloc <= SKIN_VRAM_BUDGET, "{name} exceeded its {} GiB device budget", SKIN_VRAM_BUDGET >> 30);
            }
            if f % 60 == 30 {
                let st = sink.fine_stats().unwrap_or_default();
                let live = sink.fine_live_stats().map(|l| format!(", LIVE {} jobs {} vertices {} words, buffers {} MiB", l.jobs, l.vertices, l.words, l.buffer_bytes >> 20)).unwrap_or_default();
                *acts.entry(format!("t {t:.1}: {} instances ({} LIVE), levels {:?}, {} fading{live}", st.instances, st.live, st.per_level, st.fading)).or_default() += 1;
            }
            if smoke && f + 1 == frames {
                cubarium_gpu::target::write_png(&run.out.join(format!("{name}.png")), size.0, size.1, &fr.rgba)?;
            }
            a.put(&crop(&fr.rgba, size, cw, ch))?;
            b.put(&half(&fr.rgba, size))?;
        }
        a.finish()?;
        b.finish()?;
        if let Some(c) = sink.fine_live_counts()? {
            run.note(format!("film {name}: LIVE's last frame on the device: {c:?}"));
            if c.voxels_past_room + c.faces_past_room + c.triangles_skipped > 0 {
                failed.push(format!("{name}: LIVE ran out of room ({c:?})"));
            }
        }
        run.note(format!("film {name}: {frames} frames in {:.1} s; {}", film.elapsed().as_secs_f64(), acts.keys().cloned().collect::<Vec<_>>().join("; ")));
        run.note(format!("film {name} frame walls: {}", walls.line()));
        if let Some(l) = sink.fine_live_stats() {
            run.note(format!(
                "film {name}: LIVE's arm drawn from t {live_at:?} s, made in {:.1} ms {}",
                l.build_ms,
                if l.off_frame { "off the frame (a warm-up thread)" } else { "on the frame" }
            ));
        }
        let (line, ok) = checks.verdict(&herd);
        run.note(format!("film {name} checks: {line}"));
        if !ok {
            failed.push(format!("{name}: {line}"));
        }
        let px = cubarium::voxel::FineConfig { detail, ..cfg.render.fine.clone() };
        let how = |d: FineAnimalDraw| match d {
            FineAnimalDraw::Skin => "SKIN (bending voxels)",
            FineAnimalDraw::Live => "LIVE (mesh voxelised each frame)",
        };
        let label = if by_style {
            format!("{}, {} detail: {:.0} px a voxel at 4K, true pixels", how(draw), detail.name().to_uppercase(), px.target_px(2160))
        } else {
            format!("{} detail: {:.0} px a fine voxel at 4K ({:.0} at 1080), true pixels", detail.name().to_uppercase(), px.target_px(2160), px.target_px(1080))
        };
        cells.push((crop_path, label));
        wholes.push((whole_path, format!("{}: the whole 4K frame at half size", name.to_uppercase())));
    }
    cells.extend(wholes);
    let film_name = if by_style { "live-app-skin-vs-live.mp4" } else { "fine-skin-app-normal-vs-fine.mp4" };
    if do_films {
        compose(&run.out.join(film_name), &cells, &run.out.join("parts"))?;
    }

    // LIVE-APP: a switch while running, SKIN to LIVE at 1 s and back at 2.5 s (each animal in
    // view cross-fades over the levels' fade), 4 s, the crop and the whole frame.
    if by_style && do_films {
        fresh(&mut sink, &mut herd, FineDetail::Normal, FineAnimalDraw::Skin)?;
        let mut last = None;
        let crop_path = run.out.join("parts").join("switch.mkv");
        let whole_path = run.out.join("parts").join("switch-whole.mkv");
        let (mut a, mut b) = (Pipe::new(&crop_path, cw, ch)?, Pipe::new(&whole_path, cw, ch)?);
        let mut checks = AppChecks::default();
        let mut prev: Option<Vec<u8>> = None;
        let n = if smoke { 6 } else { 4 * FPS };
        // Each frame's wall time (LIVE-WARM: the first switch to LIVE must not stall one).
        let mut walls = FrameWalls::new("switch");
        let mut built_at: Option<f64> = None;
        for f in 0..n {
            let t = f64::from(f) / f64::from(FPS);
            let s = if smoke { t * 10.0 } else { t };
            sink.set_fine_animal_draw(if (1.0..2.5).contains(&s) { FineAnimalDraw::Live } else { FineAnimalDraw::Skin });
            let wall = Instant::now();
            let before = last;
            let fr = app_frame(&mut sink, &mut herd, &mut last, film0, t, &view, size)?;
            walls.push(t, wall.elapsed().as_secs_f64() * 1e3, last != before, &fr);
            if built_at.is_none() && sink.fine_live_stats().is_some() {
                built_at = Some(t);
            }
            checks.frame(&sink, &herd, &view, size, &fr.rgba, prev.as_deref(), t, smoke, rig.bones.len());
            prev = Some(fr.rgba.clone());
            a.put(&crop(&fr.rgba, size, cw, ch))?;
            b.put(&half(&fr.rgba, size))?;
        }
        a.finish()?;
        b.finish()?;
        let (line, ok) = checks.verdict(&herd);
        // LIVE-WARM-2: like with like after each switch (tick frames against theirs, the frames
        // between against theirs), the film's first frame left out.
        let switches = if smoke { [0.1, 0.25] } else { [1.0, 2.5] };
        let (stall, stall_ok) = walls.switch_verdict(&switches, 0.5);
        let live = sink.fine_live_stats();
        run.note(format!(
            "switch: within 0.5 s of each switch no frame over 2x its kind's median: {stall}; LIVE built at t {built_at:?} in {:?} ms {}; frame walls: {}; checks: {line}",
            live.map(|l| (l.build_ms * 10.0).round() / 10.0),
            if live.is_some_and(|l| l.off_frame) { "off the frame (a warm-up thread)" } else { "on the frame" },
            walls.line()
        ));
        if !ok || (!smoke && checks.style_fading == 0) {
            failed.push(format!("switch: {line}"));
        }
        if !smoke && !stall_ok {
            failed.push(format!("switch: {stall}"));
        }
        compose(&run.out.join("live-app-switch.mp4"), &[
            (crop_path, "SKIN, LIVE at 1 s, SKIN again at 2.5 s (each fades over 0.4 s), true pixels".to_string()),
            (whole_path, "the switch: the whole 4K frame at half size".to_string()),
        ], &run.out.join("parts"))?;
    }

    // One-pass timing: the same view at 4K and 1080, fine off and each arm's (by style: SKIN and
    // LIVE at normal; by detail: normal, fine, and both unindexed), median of 9 after 150, the
    // herd mid-script (walkers walking, grazers grazing). LIVE's own compute is a submission
    // of its own (its passes timestamped apart): `live ms` and `frame + live`.
    let sizes: [(u32, u32); 2] = if smoke { [(160, 90), (96, 54)] } else { [(3840, 2160), (1920, 1080)] };
    std::fs::write(run.out.join("pid.txt"), format!("{}\n", std::process::id()))?;
    let mut csv = String::from("label,start_unix,end_unix\n");
    let mut table = format!(
        "LIVE-APP one-pass timing: the app's free-camera frame (sink.free_frame, the app look) of the herd ({} frondgrazers, half walking, half grazing), \
         {APP_ACROSS} world voxels across, yaw {YAW}, pitch {PITCH}. GPU ms by pass, median of 9 after 150. animals+fine is the figure pass with the fine models in it; \
         live ms is LIVE's own compute submission (skin, bits, list, colour, faces), not in frame ms.\n\
         wall ms is the median wall of the timed frames on the calling thread (submit, wait, read-back); fine cpu ms the fine pass's prepare inside it (LIVE-WARM-2).\n\
         size      | arm                  | wall ms | fine cpu ms | frame ms | live ms | frame + live | vs 8 ms | primary | water | plants | animals+fine | fine over off | sky | bloom | fine instances | LIVE | SKIN faces | by level (0 finest) | bone rows | LIVE vertices | alloc MiB\n",
        herd.ids.len()
    );
    type TimingArm = (&'static str, bool, FineDetail, FineAnimalDraw, bool);
    let timing_arms: Vec<TimingArm> = if by_style {
        vec![
            ("off", false, FineDetail::Normal, FineAnimalDraw::Skin, true),
            ("skin, normal", true, FineDetail::Normal, FineAnimalDraw::Skin, true),
            ("live, normal", true, FineDetail::Normal, FineAnimalDraw::Live, true),
        ]
    } else {
        vec![
            ("off", false, FineDetail::Normal, FineAnimalDraw::Skin, true),
            ("normal", true, FineDetail::Normal, FineAnimalDraw::Skin, true),
            ("fine", true, FineDetail::Fine, FineAnimalDraw::Skin, true),
            ("normal, six vertices", true, FineDetail::Normal, FineAnimalDraw::Skin, false),
            ("fine, six vertices", true, FineDetail::Fine, FineAnimalDraw::Skin, false),
        ]
    };
    for sz in sizes.into_iter().filter(|_| do_timing) {
        let view = cam(sz).view(sz);
        let mut off_fig = f64::NAN;
        for &(label, on, detail, draw, indexed) in &timing_arms {
            herd.scene.animals = start.clone();
            let mut last = None;
            sink.set_fine_enabled(on);
            sink.set_fine_detail(detail);
            sink.set_fine_animal_draw(draw);
            let clock = Instant::now();
            let mut all = Vec::new();
            let mut live_ms = Vec::new();
            let (mut walls_ms, mut fine_ms) = (Vec::new(), Vec::new());
            let mut began = None;
            // Through the first 2.5 s of the script (past the level fades), then the timed frames.
            let warm = if smoke { 3 } else { 150 };
            for f in 0..warm + 9 {
                let t = f64::from(f as u32) / f64::from(FPS);
                sink.set_fine_indexed(indexed);
                if f == warm {
                    began = Some(unix_s());
                }
                let fr = app_frame(&mut sink, &mut herd, &mut last, clock, t, &view, sz)?;
                if f >= warm {
                    walls_ms.push(fr.wall_ms);
                    fine_ms.push(fr.cpu.fine.map_or(0.0, |c| c.prepare_ms));
                }
                if let (true, Some(t)) = (f >= warm, fr.times) {
                    all.push(t);
                    if let Some(lt) = sink.fine_live_stats().filter(|_| on && draw == FineAnimalDraw::Live).and_then(|l| l.times) {
                        live_ms.push(lt.total());
                    }
                }
            }
            ensure!(!all.is_empty(), "no GPU timestamps");
            // The label quoted: "normal, six vertices" holds a comma.
            csv.push_str(&format!("\"{}x{} {label}\",{:.3},{:.3}\n", sz.0, sz.1, began.unwrap_or(0.0), unix_s()));
            let t = median_times(&all);
            if !on {
                off_fig = t.figures;
            }
            let live = if live_ms.is_empty() { 0.0 } else { median(live_ms) };
            let st = if on { sink.fine_stats().unwrap_or_default() } else { FineStats::default() };
            let lv = sink.fine_live_stats().filter(|_| on && draw == FineAnimalDraw::Live).map_or(0, |l| l.vertices);
            let (alloc, _, _) = vram(&sink);
            table.push_str(&format!(
                "{:9} | {label:20} | {:7.2} | {:11.2} | {:8.2} | {:7.2} | {:12.2} | {:+7.2} | {:7.2} | {:5.2} | {:6.2} | {:12.2} | {:13.2} | {:3.2} | {:5.2} | {:14} | {:4} | {:10} | {:?} | {:9} | {:13} | {:9.0}\n",
                format!("{}x{}", sz.0, sz.1), median(walls_ms), median(fine_ms), t.frame(), live, t.frame() + live, t.frame() + live - 8.0, t.primary, t.water, t.plants, t.figures, t.figures - off_fig,
                t.atmos, t.bloom, st.instances, st.live, st.faces, st.per_level, st.bones, lv, alloc as f64 / 1048576.0
            ));
        }
    }
    sink.set_fine_indexed(true);
    if do_timing {
        run.note(table.clone());
        std::fs::write(run.out.join("cost.txt"), &table)?;
        std::fs::write(run.out.join("rows.csv"), &csv)?;
    }
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    std::fs::write(run.out.join(if do_films { "log.txt" } else { "timing-log.txt" }), &run.log)?;
    ensure!(failed.is_empty(), "the film's checks failed: {}", failed.join("; "));
    match only.as_deref() {
        Some("films") => std::fs::write(run.out.join("FILMS-DONE"), "app films and switch written\n")?,
        _ => std::fs::write(run.out.join("DONE"), "app film and timing written\n")?,
    }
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
