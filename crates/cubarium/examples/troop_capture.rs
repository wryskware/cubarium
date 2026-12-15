//! MYC-DRAW (2026-12-14): glowcap troops on the app's fed path (the encoder's instances, the fine
//! pass up close and the 125 mm models far off), headless (never a window). Built with
//! `--features rtx` (the app's hardware sun where the device has ray queries).
//!
//! ```text
//! troop_capture OUT --config TOML [--root DIR] [--set KEY=VALUE]... [--only NAME,NAME]
//! ```
//!
//! Each world is small and hand-built: a flat soil floor with leaf litter on it (a forest floor)
//! or a rock overhang (a cave mouth), the glowcap's networks founded on it
//! (`Flora::found_network`) and their troops posed with the test hook `Flora::pose_troop` (no
//! world founds networks yet: package 4). The camera is the app's free camera at the game's
//! 45-degree pitch, in the app's look with `light.antialiasing = "four_samples"` at the
//! config's render scale (`light.taa_render_ratio`).
//!
//! - `health`: troops of the smallest, a middling and the healthiest size, and a network with no
//!   troop, by day and at night (`troops-day.png`, `troops-night.png`).
//! - `fading`: the healthiest troop full, then with 90 % and 60 % of its cap mass left
//!   (`troop-fading.png`, at night).
//! - `cave`: a troop under a rock overhang at night, with the lips' light and with emission off
//!   (`cave-troop-night.png`).
//! - `far`: the row of troops from far off, past the fine pass (`troops-far.png`).
//! - `flicker`: the healthiest troop at the lowest render scale a player can pick (50 %), the
//!   camera panning slowly, 3 s at 60 fps (`flicker-50pct/NNN.png`), and the frames' mean
//!   change in the log.
//!
//! Each picture's panels are plain PNGs in a folder of its own; `sheets.tsv` lists them with
//! their labels for the sheet made at home.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{FedCapture, Offscreen, OffscreenOptions, VoxelGpuSink};
use cubarium::voxel::figure::PlantDraw;
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreView};
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{CrownCache, Deposit, DepositKind, Flora, FloraConfig, FloraView, Site};

const HZ: f64 = cubarium_voxel::TICK_HZ as f64;
const YAW: f32 = 30.0;
const PITCH: f32 = 45.0;
const TICK0: u64 = 2000;
const PANEL: (u32, u32) = (1200, 900);

struct Run {
    out: PathBuf,
    log: String,
    t0: Instant,
}

impl Run {
    fn note(&mut self, s: impl AsRef<str>) {
        let line = format!("[{:7.1} s] {}", self.t0.elapsed().as_secs_f64(), s.as_ref());
        eprintln!("{line}");
        self.log.push_str(&line);
        self.log.push('\n');
        let _ = std::fs::write(self.out.join("log.txt"), &self.log);
    }
}

// --- worlds ---------------------------------------------------------------------------------

/// A world clock whose [`TICK0`] falls at `hour`.
fn world_config(size: (u32, u32, u32), voxel_m: f64, hour: f64) -> Config {
    let mut wc = Config { width: size.0, height: size.1, depth: size.2, voxel_m, soil_hold_deg: 0.0, ..Config::default() };
    let day_h = TICK0 as f64 / HZ / (wc.day.length_min * 60.0) * 24.0;
    wc.day.start_hour = (hour - day_h).rem_euclid(24.0);
    wc
}

fn floor(w: &mut World) {
    let c = w.config().clone();
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            w.apply(VoxelCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            w.apply(VoxelCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
}

fn litter(flora: &mut Flora, x0: u32, x1: u32, z0: u32, z1: u32, kg: f64) {
    for z in z0..z1 {
        for x in x0..x1 {
            let d = Deposit { kind: DepositKind::Litter, organic: kg, mineral: 0.0, energy: 0.0 };
            flora.deposit(Site { x, y: 1, z }, d);
        }
    }
}

/// A network founded at `(x, z)` on the floor and its troop posed: `peak` kg at its flush,
/// `share` of it standing (`None`: no troop). Returns the network's id and its troop's caps.
fn troop(world: &World, flora: &mut Flora, x: u32, z: u32, troop: Option<(f64, f64)>) -> Result<(u32, usize)> {
    let net = flora.found_network(world, Site { x, y: 1, z }).with_context(|| format!("no network founded at ({x}, {z})"))?;
    if let Some((peak, share)) = troop {
        ensure!(flora.pose_troop(world, net, peak, share * peak, 0.0), "no troop posed on network {net}");
    }
    let mut caps = Vec::new();
    flora.view().troop_caps(&mut caps);
    Ok((net, caps.iter().filter(|c| c.net == net).count()))
}

struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    cfg: VoxelConfig,
}

impl Scene {
    fn new(cfg: &VoxelConfig, world: World, flora: Flora) -> Scene {
        let mut cfg = cfg.clone();
        cfg.sim.world = world.config().clone();
        Scene { world, flora, fauna: Fauna::new(FaunaConfig::default()), cfg }
    }
}

// --- drawing --------------------------------------------------------------------------------

struct Drawn {
    sink: VoxelGpuSink<Offscreen>,
    look: cubarium_gpu::wgpu_backend::render_core::CoreLook,
    fed: FedCapture,
    film0: Instant,
}

fn open(s: &Scene, edit: impl FnOnce(&mut VoxelConfig)) -> Result<Drawn> {
    let mut cfg = s.cfg.clone();
    edit(&mut cfg);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::offscreen_with(&cfg, proj, cubarium::voxel::load_models(&cfg), OffscreenOptions::default())?;
    sink.open_gpu_world(&cfg, s.world.config())?;
    let fv = FloraView { crowns: CrownCache::none(), ..s.flora.view() };
    sink.set_clock(TICK0, 0.0);
    let fed = sink.feed_whole(&cfg, &s.world, fv, s.fauna.view(), TICK0 as f64 / HZ)?;
    let mut look = cubarium_gpu::wgpu_backend::render_core::CoreLook::four_samples();
    cfg.light.apply_antialiasing(&mut look, cubarium_voxel::registry::Antialiasing::FourSamples, cfg.light.taa_render_ratio);
    Ok(Drawn { sink, look, fed, film0: Instant::now() })
}

impl Drawn {
    fn frame(&mut self, t: f64, view: &CoreView, size: (u32, u32), upload: bool) -> Result<free_cam::FreeFrame> {
        let k = (t * HZ).floor();
        self.sink.set_presenter_clock(Some(self.film0 + Duration::from_secs_f64(t)));
        self.sink.set_clock(TICK0 + k as u64, t * HZ - k);
        let mut tries = 0;
        loop {
            self.sink.feed_meshes_asked(&mut self.fed);
            match self.sink.free_frame(view, self.look, size, upload && tries == 0) {
                Ok(f) => return Ok(f),
                Err(e) if tries < 400 && format!("{e:#}").contains("withheld: true") => tries += 1,
                Err(e) => return Err(e),
            }
        }
    }

    fn building(&self) -> bool {
        self.sink.fine_plant_stats().is_some_and(|s| s.pending > 0 || s.waiting > 0)
    }

    /// A settled still at `view`: frames until the fine models are in.
    fn still(&mut self, view: &CoreView, size: (u32, u32)) -> Result<Vec<u8>> {
        let mut last = None;
        for i in 0..2000 {
            let f = self.frame(1.0, view, size, i == 0)?;
            let done = i >= 30 && !self.building();
            last = Some(f.rgba);
            if done {
                break;
            }
        }
        last.context("a frame")
    }

    fn drawn_fine(&self) -> usize {
        self.sink.fine_plant_stats().map_or(0, |s| s.drawn)
    }
}

fn camera(focus: [f32; 3], across: f32, size: (u32, u32)) -> CoreView {
    CoreCamera::framing(focus, YAW, PITCH, free_cam::FOV_Y_DEG, across, size).view(size)
}

fn png(path: &Path, size: (u32, u32), rgba: &[u8]) -> Result<()> {
    cubarium_gpu::target::write_png(path, size.0, size.1, rgba)
}

impl Run {
    /// A sheet of `panels` side by side, each with its label, the caption under them: listed in
    /// `sheets.tsv` (sheet, caption, panel, label), put together at home (`sheet.py`).
    fn sheet(&mut self, name: &str, caption: &str, panels: &[(PathBuf, String)]) -> Result<()> {
        let mut rows = std::fs::read_to_string(self.out.join("sheets.tsv")).unwrap_or_default();
        for (p, label) in panels {
            let rel = p.strip_prefix(&self.out).unwrap_or(p);
            rows.push_str(&format!("{name}\t{caption}\t{}\t{label}\n", rel.display()));
        }
        std::fs::write(self.out.join("sheets.tsv"), rows)?;
        self.note(format!("  -> {name}"));
        Ok(())
    }
}

fn scale_label(cfg: &VoxelConfig) -> String {
    format!("four samples, render scale {:.0} %", 100.0 / f64::from(cfg.light.taa_render_ratio.max(1.0)))
}

// --- the row of troops ----------------------------------------------------------------------

/// The troops' x, their poses (peak share of the healthiest, standing share) and labels.
const ROW: [(u32, Option<(f64, f64)>, &str); 4] = [
    (16, Some((0.0, 1.0)), "smallest troop"),
    (44, Some((0.5, 1.0)), "middling troop"),
    (72, Some((1.0, 1.0)), "healthiest troop"),
    (100, None, "network, no troop"),
];

fn row_scene(cfg: &VoxelConfig, run: &mut Run, hour: f64) -> Result<(Scene, Vec<(u32, usize)>)> {
    let mut world = World::empty(world_config((116, 16, 32), cfg.sim.world.voxel_m, hour));
    floor(&mut world);
    let mut flora = Flora::new(FloraConfig { voxel_m: cfg.sim.world.voxel_m, ..Default::default() });
    litter(&mut flora, 0, 116, 0, 32, 0.05);
    let m = flora.config().mycelium.clone();
    let mut out = Vec::new();
    for (x, pose, label) in ROW {
        let pose = pose.map(|(k, share)| (m.troop_min_kg + k * (m.troop_max_kg - m.troop_min_kg), share));
        let (net, caps) = troop(&world, &mut flora, x, 16, pose)?;
        let sizes = pose.map(|(p, _)| cubarium_voxel_flora::cap_sizes(&m, p)).unwrap_or_default();
        run.note(format!("  {label} at ({x}, 16): network {net}, peak {:.0} g, {caps} caps drawn, sizes {sizes:?}", pose.map_or(0.0, |p| p.0 * 1e3)));
        out.push((net, caps));
    }
    Ok((Scene::new(cfg, world, flora), out))
}

fn health(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    for (name, hour) in [("day", 14.0), ("night", 23.0)] {
        let (s, _) = row_scene(cfg, run, hour)?;
        let mut d = open(&s, |_| {})?;
        let dir = run.out.join(format!("troops-{name}"));
        std::fs::create_dir_all(&dir)?;
        let mut panels = Vec::new();
        for (i, (x, _, label)) in ROW.iter().enumerate() {
            let view = camera([*x as f32 + 0.5, 2.3, 16.5], 22.0, PANEL);
            let rgba = d.still(&view, PANEL)?;
            let p = dir.join(format!("{i}.png"));
            png(&p, PANEL, &rgba)?;
            run.note(format!("  {name} {label}: {} fine plants drawn", d.drawn_fine()));
            panels.push((p, label.to_string()));
        }
        let cap = format!("{name} ({hour:.0} h), hand-built littered floor, 0.125 m voxels, 22 voxels across, 45-degree pitch, {}", scale_label(&s.cfg));
        run.sheet(&format!("troops-{name}"), &cap, &panels)?;
    }
    Ok(())
}

fn far(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let (s, _) = row_scene(cfg, run, 22.0)?;
    let mut d = open(&s, |_| {})?;
    let size = (1920, 1080);
    let view = camera([58.5, 2.0, 16.5], 130.0, size);
    let rgba = d.still(&view, size)?;
    let dir = run.out.join("troops-far");
    std::fs::create_dir_all(&dir)?;
    let p = dir.join("0.png");
    png(&p, size, &rgba)?;
    run.note(format!("  far: {} fine plants drawn", d.drawn_fine()));
    let cap = format!("22 h, the row from far off (130 voxels across): smallest, middling, healthiest, none; {}", scale_label(&s.cfg));
    run.sheet("troops-far", &cap, &[(p, "troops from far off".into())])?;
    Ok(())
}

// --- a troop fading -------------------------------------------------------------------------

fn fading(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let dir = run.out.join("troop-fading");
    std::fs::create_dir_all(&dir)?;
    let mut panels = Vec::new();
    let mut scale = String::new();
    for (i, share) in [1.0, 0.9, 0.6].into_iter().enumerate() {
        let mut world = World::empty(world_config((40, 16, 32), cfg.sim.world.voxel_m, 23.0));
        floor(&mut world);
        let mut flora = Flora::new(FloraConfig { voxel_m: cfg.sim.world.voxel_m, ..Default::default() });
        litter(&mut flora, 0, 40, 0, 32, 0.05);
        let peak = flora.config().mycelium.troop_max_kg;
        let (_, caps) = troop(&world, &mut flora, 20, 16, Some((peak, share)))?;
        let s = Scene::new(cfg, world, flora);
        scale = scale_label(&s.cfg);
        let mut d = open(&s, |_| {})?;
        let rgba = d.still(&camera([20.5, 2.3, 16.5], 22.0, PANEL), PANEL)?;
        let p = dir.join(format!("{i}.png"));
        png(&p, PANEL, &rgba)?;
        run.note(format!("  fading {:.0} %: {caps} caps", share * 100.0));
        panels.push((p, format!("{:.0} % of its cap mass left ({caps} caps)", share * 100.0)));
    }
    run.sheet("troop-fading", &format!("the healthiest troop fading from the edge inward, 23 h, hand-built littered floor, 22 voxels across, {scale}"), &panels)?;
    Ok(())
}

// --- a cave ---------------------------------------------------------------------------------

/// A rock overhang open toward the camera: a back wall, two side walls and a roof over a bare
/// floor (a cave holds no litter: its network lives on the dark).
fn cave_world(voxel_m: f64, hour: f64) -> World {
    let mut w = World::empty(world_config((48, 20, 48), voxel_m, hour));
    floor(&mut w);
    let rock = |w: &mut World, x0: i64, x1: i64, y0: u32, y1: u32, z0: u32, z1: u32| {
        for z in z0..z1 {
            for y in y0..y1 {
                for x in x0..x1 {
                    w.apply(VoxelCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
    };
    rock(&mut w, 0, 48, 2, 12, 34, 48); // the back wall
    rock(&mut w, 8, 14, 2, 9, 14, 34); // the side walls
    rock(&mut w, 34, 40, 2, 9, 14, 34);
    rock(&mut w, 8, 40, 9, 12, 18, 34); // the roof, its lip four voxels back from the walls' front
    w
}

fn cave(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let world = cave_world(cfg.sim.world.voxel_m, 23.0);
    let mut flora = Flora::new(FloraConfig { voxel_m: cfg.sim.world.voxel_m, ..Default::default() });
    let peak = flora.config().mycelium.troop_max_kg;
    let site = Site { x: 24, y: 1, z: 24 };
    let sky = world.view().sky_visibility(24, 2, 24);
    let (_, caps) = match troop(&world, &mut flora, site.x, site.z, Some((0.6 * peak, 1.0))) {
        Ok(t) => t,
        Err(e) => {
            run.note(format!("  cave: {e:#} on the bare floor (sky {sky:.2}); littering it"));
            litter(&mut flora, 14, 34, 14, 34, 0.05);
            troop(&world, &mut flora, site.x, site.z, Some((0.6 * peak, 1.0)))?
        }
    };
    run.note(format!("  cave: sky over the troop's face {sky:.2}, {caps} caps"));
    let s = Scene::new(cfg, world, flora);
    let dir = run.out.join("cave-troop-night");
    std::fs::create_dir_all(&dir)?;
    let view = camera([24.5, 3.0, 22.5], 34.0, PANEL);
    let mut panels = Vec::new();
    for (i, emission) in [true, false].into_iter().enumerate() {
        let mut d = open(&s, |c| c.light.emission = emission)?;
        let rgba = d.still(&view, PANEL)?;
        let p = dir.join(format!("{i}.png"));
        png(&p, PANEL, &rgba)?;
        panels.push((p, if emission { "cave troop at night".to_string() } else { "the same, emission off".to_string() }));
    }
    run.sheet("cave-troop-night", &format!("23 h, hand-built rock overhang (roof 1.1 m up), bare floor, 34 voxels across, {}", scale_label(&s.cfg)), &panels)?;
    Ok(())
}

// --- flicker --------------------------------------------------------------------------------

fn flicker(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let mut world = World::empty(world_config((40, 16, 32), cfg.sim.world.voxel_m, 22.0));
    floor(&mut world);
    let mut flora = Flora::new(FloraConfig { voxel_m: cfg.sim.world.voxel_m, ..Default::default() });
    litter(&mut flora, 0, 40, 0, 32, 0.05);
    let peak = flora.config().mycelium.troop_max_kg;
    troop(&world, &mut flora, 20, 16, Some((peak, 1.0)))?;
    let mut cfg = cfg.clone();
    cfg.light.taa_render_ratio = 2.0;
    let s = Scene::new(&cfg, world, flora);
    let mut d = open(&s, |_| {})?;
    let size = (1280u32, 720u32);
    d.still(&camera([20.5, 2.3, 16.5], 22.0, size), size)?;
    d.film0 = Instant::now();
    let frames = 180;
    let dir = run.out.join("flicker-50pct");
    std::fs::create_dir_all(&dir)?;
    let mut prev: Option<Vec<u8>> = None;
    let (mut diff_sum, mut worst, mut n) = (0.0f64, 0.0f64, 0usize);
    for f in 0..frames {
        let t = 1.0 + f as f64 / 60.0;
        // A slow pan: a fortieth of a voxel a frame across the troop.
        let view = camera([18.5 + 0.025 * f as f32, 2.3, 16.5], 22.0, size);
        let fr = d.frame(t, &view, size, f == 0)?;
        if let Some(p) = &prev {
            let mean: f64 = p.iter().zip(&fr.rgba).map(|(a, b)| f64::from((i16::from(*a) - i16::from(*b)).unsigned_abs())).sum::<f64>() / p.len() as f64;
            diff_sum += mean;
            worst = worst.max(mean);
            n += 1;
        }
        png(&dir.join(format!("{f:03}.png")), size, &fr.rgba)?;
        prev = Some(fr.rgba);
    }
    run.note(format!(
        "  flicker at 50 %: mean change a frame {:.2} levels (worst {worst:.2}) over {n} frames of a 0.025-voxel pan -> {}",
        diff_sum / n.max(1) as f64,
        dir.display()
    ));
    Ok(())
}

// --- main -----------------------------------------------------------------------------------

fn set_key(table: &mut toml::Table, line: &str) -> Result<()> {
    let (key, value) = line.split_once('=').context("--set KEY=VALUE")?;
    let value: toml::Value = format!("v = {}", value.trim()).parse::<toml::Table>()?.remove("v").context("a value")?;
    let parts: Vec<&str> = key.trim().split('.').collect();
    let mut t = table;
    for p in &parts[..parts.len() - 1] {
        t = t.entry(p.to_string()).or_insert_with(|| toml::Value::Table(toml::Table::new())).as_table_mut().context("a table")?;
    }
    t.insert(parts[parts.len() - 1].to_string(), value);
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let usage = "troop_capture OUT --config TOML [--root DIR] [--set KEY=VALUE]... [--only health,fading,cave,far,flicker]";
    let out = PathBuf::from(argv.first().context(usage)?);
    let flag = |k: &str| argv.iter().position(|x| x == k).and_then(|i| argv.get(i + 1)).cloned();
    std::fs::create_dir_all(&out)?;
    let mut run = Run { out: out.clone(), log: String::new(), t0: Instant::now() };
    let config = PathBuf::from(flag("--config").context(usage)?);
    let text = std::fs::read_to_string(&config).with_context(|| config.display().to_string())?;
    let mut table = text.parse::<toml::Table>()?;
    for (i, a) in argv.iter().enumerate() {
        if a == "--set" {
            set_key(&mut table, argv.get(i + 1).context("--set KEY=VALUE")?)?;
        }
    }
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    let root = PathBuf::from(flag("--root").unwrap_or_else(|| "/home/wrysk/wryskware/cubarium".into()));
    let rooted = |p: &Path| if p.is_relative() { root.join(p) } else { p.to_path_buf() };
    cfg.figures.plants = PlantDraw::Models;
    cfg.lighting = Lighting::Lit;
    cfg.render.fine.enabled = true;
    cfg.light.antialiasing = cubarium_voxel::registry::Antialiasing::FourSamples;
    cfg.render.fine.models_dir = rooted(&cfg.render.fine.models_dir);
    cfg.render.fine.plants_dir = rooted(&cfg.render.fine.plants_dir);
    cfg.models_dir = rooted(&cfg.models_dir);
    cfg.textures_dir = rooted(&cfg.textures_dir);
    let mut rigs = cfg.render.fine.rig_entries();
    for r in rigs.values_mut() {
        r.dir = rooted(&r.dir);
    }
    cfg.render.fine.rigs = rigs;
    cfg.render.fine.rig_dir = None;
    cfg.render.fine.rig_per_world = None;
    ensure!(cubarium::voxel::fine_plants::species_of(&cfg.render.fine).contains(&cubarium_voxel_flora::Species::Glowcap), "the fine pass does not draw the glowcap in this config");
    run.note(format!(
        "config {}, models from {}, fine plants from {}, voxel {} m, render ratio {}",
        config.display(),
        cfg.models_dir.display(),
        cfg.render.fine.plants_dir.display(),
        cfg.sim.world.voxel_m,
        cfg.light.taa_render_ratio
    ));
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let only: Vec<String> = flag("--only").map(|s| s.split(',').map(str::to_string).collect()).unwrap_or_default();
    let want = |n: &str| only.is_empty() || only.iter().any(|o| o == n);
    if want("health") {
        health(&cfg, &mut run)?;
    }
    if want("fading") {
        fading(&cfg, &mut run)?;
    }
    if want("cave") {
        cave(&cfg, &mut run)?;
    }
    if want("far") {
        far(&cfg, &mut run)?;
    }
    if want("flicker") {
        flicker(&cfg, &mut run)?;
    }
    run.note("done");
    Ok(())
}
