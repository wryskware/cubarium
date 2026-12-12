//! FINE-PLANTS (2026-12-07): the bloomcrown, umbrellafrond, siphonreed and glowcap on the
//! app's fine pass beside their coarse models, headless (never a window). Built with
//! `--features rtx` (the app's hardware sun where the device has ray queries).
//!
//! ```text
//! fine_plants_capture films|cost|models|quads|stills|smoke OUT --config TOML [--root DIR] [--species a,b] [--until S] [--frame WxH]
//! ```
//!
//! Each world is flat and small, its volume composed on the GPU from the encoder's lists as the
//! hosted app's is (the fed path: the only one whose plants carry their fine draw). The camera is
//! the app's free camera (perspective, 35 degrees of view) at the game's 45-degree pitch, in the
//! app's default look ([`free_cam::app_look`]).
//!
//! - `films OUT`: per species one stand, scripted (not the sim): it grows through every baked
//!   size step (2.4 s each), holds, thins to a quarter of its foliage and back, fruits (the
//!   bloomcrown flowers, sets, swells and ripens; the rest fill their propagule parcel, the
//!   glowcap's lip turning), wilts and recovers. Real time, 60 fps, 1280 x 1080 a side, coarse
//!   (`render.fine.plants = []`) on the left and fine on the right, labels and the stage in a
//!   header band; x264 yuv444p crf 12 (`<species>-coarse-vs-fine.mp4`). Where a model is still
//!   being built the film's clock holds (both sides run the same script); the log says for how
//!   long.
//! - `cost OUT`: a plant-dense patch (the four species on a 3-voxel grid, sizes spread), at
//!   3840 x 2160: GPU ms (median of 30 after the models are in) with the fine plants on and off,
//!   at two zooms, and the fine pass's device bytes and plant models' bytes (`cost.txt`).
//! - `quads OUT`: no GPU; FINE-PLANTS-3: the umbrellafrond's and bloomcrown's largest models, each
//!   level's faces against the rectangles a greedy mesher would merge them into (`quads.txt`).
//! - `stills OUT`: FINE-PLANTS-3: a dense patch at 1920 x 1080, every plant handing over from its
//!   coarse cells as the camera jumps close (a still every 0.1 s), and the glowcap's candle twice.
//! - `models OUT`: no GPU; every baked model built once as the app builds it: count, bytes and
//!   build ms by species (`models.txt`).
//! - `smoke OUT`: `films` for the glowcap and `cost` at 320 x 180, a few frames.
//! - `fruit OUT`: FINE-PLANTS-4: the bloomcrown's fruit up close through the film's script from
//!   its flower on, coarse | fine side by side at the same film time, a still at each stage
//!   (`fruit-NN-<stage>.png`), each side run in real time at 60 fps.
//! - `handover OUT`: FINE-PLANTS-4: a real-time film at the game's 45-degree camera, 40 world
//!   voxels across a long patch of the four species (1920 x 1080): it holds, pans along the
//!   patch (the plants coming into view hand over from their coarse cells, those leaving hand
//!   back), pulls back to 480 voxels across (every plant hands back) and pushes in again
//!   (`handover-at-play-distance.mp4`).
//! - `candle OUT [--hour H]`: FINE-PLANTS-4: a ripe glowcap (its lip lit) up close, coarse then
//!   fine (FINE-PLANTS-6), at night (FINE-PLANTS-7; `--hour`: another hour), two stills each at
//!   the candle's brightest and dimmest of a few seconds, the lip's luma read on its cells
//!   (`glowcap-candle-coarse-bright.png`, `-coarse-dim.png`, `-fine-bright.png`, `-fine-dim.png`).
#![forbid(unsafe_code)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{FedCapture, Offscreen, OffscreenOptions, VoxelGpuSink};
use cubarium::voxel::fine_plants::{self, Key, Req, Shape, Source};
use cubarium::voxel::figure::PlantDraw;
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreView};
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command as FloraCommand, Crop, CropPhase, CrownCache, Flora, FloraConfig, FloraView, Species, Stand};

const FPS: u32 = 60;
const HZ: f64 = cubarium_voxel::TICK_HZ as f64;
const YAW: f32 = 30.0;
const PITCH: f32 = 45.0;
const FONT: &str = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf";
const BAND: u32 = 72;
/// The film's clock starts here (world ticks), so no record's moment is before zero.
const TICK0: u64 = 2000;
/// FINE-PLANTS-7: the candle's hour on the day clock (a 24-hour clock): night, where the
/// lip's light is what shows.
const CANDLE_HOUR: f64 = 23.0;
/// Seconds of the film a size step is shown for (a change plays over `foliage_fade_s`, 2 s).
const STEP_S: f64 = 2.4;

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

// --- the world ------------------------------------------------------------------------------

fn flat_world(cfg: Config) -> World {
    let (width, depth) = (cfg.width, cfg.depth);
    let mut w = World::empty(cfg);
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 0..2 {
                let material = if y == 0 { Material::Bedrock } else { Material::Soil };
                w.apply(VoxelCommand::SetMaterial { x, y, z, material });
            }
        }
    }
    w
}

/// The stand `s` at `wood`, its foliage layers at `foliage` of full, moisture `moisture`.
fn sized(mut s: Stand, fc: &FloraConfig, wood: f64, foliage: f64, moisture: f64) -> Stand {
    let sc = fc.species(s.species);
    s.wood = wood;
    s.moisture = moisture;
    s.foliage = sc.alpha * wood * foliage;
    // Each layer's capacity at this wood (`view_state::foliage_layers`).
    let caps = cubarium_session::view_state::foliage_layers(&s, sc).1;
    for (v, c) in s.layer_stock.iter_mut().zip(caps) {
        *v = c * foliage;
    }
    s.crop = Crop::default();
    s.fruit = 0.0;
    s.fruit_rest_s = 0.0;
    s.nectar = 0.0;
    s.parcel = 0.0;
    s
}

// --- the script -----------------------------------------------------------------------------

/// What the film shows at a moment: wood, foliage share, moisture and the fruit.
#[derive(Clone, Copy, Debug)]
struct Moment {
    wood: f64,
    foliage: f64,
    moisture: f64,
    /// 0 none; the bloomcrown's crop stage (1 flower, 2 swelling, 3 ripe) or the parcel's
    /// fill for the rest (`fill`).
    fruit: u8,
    fill: f64,
}

struct Script {
    species: Species,
    w1: f64,
    /// The least wood (log) at which each size step after the first is drawn, the growth's
    /// first and last wood around them: the growth spends [`STEP_S`] on each step.
    marks: Vec<f64>,
    stages: Vec<(f64, f64, String)>,
    len: f64,
}

impl Script {
    fn new(species: Species, steps: usize, fc: &FloraConfig, step_at: impl Fn(f64) -> usize) -> Script {
        let sc = fc.species(species);
        let (w0, w1) = (sc.alive_min * 1.05, sc.wood_max);
        // Each step's first wood, by bisection in log wood (the step grows with the wood).
        let mut marks = vec![w0.ln()];
        for k in 1..steps {
            let (mut lo, mut hi) = (w0.ln(), w1.ln());
            if step_at(hi.exp()) < k {
                continue;
            }
            for _ in 0..48 {
                let mid = 0.5 * (lo + hi);
                if step_at(mid.exp()) >= k { hi = mid } else { lo = mid }
            }
            marks.push(hi);
        }
        marks.push(w1.ln());
        let steps = marks.len() - 1;
        let grow = (STEP_S * steps as f64).max(6.0);
        let mut stages = Vec::new();
        let mut at = 0.0;
        let mut add = |len: f64, name: String| {
            stages.push((at, at + len, name));
            at += len;
        };
        add(grow, format!("growing ({steps} size steps)"));
        add(2.0, "grown".into());
        add(6.0, "thinning to a quarter".into());
        add(4.0, "leafing out again".into());
        if species == Species::Bloomcrown {
            add(3.0, "flower".into());
            add(5.0, "fruit set, swelling".into());
            add(3.0, "ripe".into());
        } else {
            add(8.0, "fruiting (the propagule parcel filling)".into());
        }
        add(5.0, "wilting".into());
        add(4.0, "recovering".into());
        Script { species, w1, len: at, stages, marks }
    }

    fn stage(&self, t: f64) -> (usize, f64) {
        let i = self.stages.iter().position(|s| t < s.1).unwrap_or(self.stages.len() - 1);
        let s = &self.stages[i];
        (i, ((t - s.0) / (s.1 - s.0)).clamp(0.0, 1.0))
    }

    fn at(&self, t: f64) -> Moment {
        let (i, u) = self.stage(t);
        let smooth = |x: f64| x * x * (3.0 - 2.0 * x);
        let mut m = Moment { wood: self.w1, foliage: 1.0, moisture: 1.0, fruit: 0, fill: 0.0 };
        let bloom = self.species == Species::Bloomcrown;
        let fruit_end = if bloom { 7 } else { 5 };
        match i {
            0 => {
                // Step `k` from its mark to a little short of the next.
                let n = self.marks.len() - 1;
                let x = (u * n as f64).min(n as f64 - 1e-9);
                let k = x.floor() as usize;
                let (a, b) = (self.marks[k], self.marks[k + 1]);
                m.wood = (a + (b - a) * 0.9 * (x - k as f64)).exp();
            }
            1 => {}
            2 => m.foliage = 1.0 - 0.75 * smooth(u),
            3 => m.foliage = 0.25 + 0.75 * smooth(u),
            _ if i < fruit_end => {
                if bloom {
                    m.fruit = (i - 3) as u8;
                    m.fill = if i == 5 { smooth(u) } else { 1.0 };
                } else {
                    m.fruit = 1;
                    m.fill = smooth(u);
                }
            }
            _ if i == fruit_end => m.moisture = 1.0 - smooth(u),
            _ => m.moisture = smooth(u),
        }
        m
    }
}

/// `base` (the seeded stand) drawn at moment `m`.
fn scripted(base: Stand, fc: &FloraConfig, m: Moment) -> Stand {
    let mut s = sized(base, fc, m.wood, m.foliage, m.moisture);
    let sc = fc.species(s.species);
    match (s.species, m.fruit) {
        (_, 0) => {}
        (Species::Bloomcrown, 1) => {
            s.crop = Crop { phase: CropPhase::Flower, flower_left_s: 60.0, visits: 0, to_make: 0.0 };
            s.nectar = sc.nectar_cap;
        }
        (Species::Bloomcrown, 2) => {
            let cap = sc.fruit_cap;
            s.fruit = m.fill.max(0.02) * cap;
            s.crop = Crop { phase: CropPhase::Fruit, flower_left_s: 0.0, visits: 3, to_make: ((1.0 - m.fill) * cap).max(1e-9) };
        }
        (Species::Bloomcrown, _) => {
            s.fruit = sc.fruit_cap;
            s.crop = Crop { phase: CropPhase::Fruit, flower_left_s: 0.0, visits: 3, to_make: 0.0 };
        }
        _ => s.parcel = m.fill * sc.propagule_package(),
    }
    s
}

// --- drawing --------------------------------------------------------------------------------

struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    cfg: VoxelConfig,
}

fn scene(cfg: &VoxelConfig, size: (u32, u32, u32), seeds: &[(i64, u32, Species, f64)]) -> Result<Scene> {
    scene_at(cfg, size, seeds, None)
}

/// [`scene`] with its day clock at `hour` (a 24-hour clock) at [`TICK0`]; `None`: the
/// default clock's.
fn scene_at(cfg: &VoxelConfig, size: (u32, u32, u32), seeds: &[(i64, u32, Species, f64)], hour: Option<f64>) -> Result<Scene> {
    let mut wc = Config { width: size.0, height: size.1, depth: size.2, voxel_m: cfg.sim.world.voxel_m, ..Config::default() };
    if let Some(hour) = hour {
        let day_h = TICK0 as f64 / HZ / (wc.day.length_min * 60.0) * 24.0;
        wc.day.start_hour = (hour - day_h).rem_euclid(24.0);
    }
    let world = flat_world(wc);
    let fc = FloraConfig::default();
    let mut flora = Flora::new(fc.clone());
    for &(x, z, species, wood) in seeds {
        ensure!(flora.apply(&world, FloraCommand::Seed { x, z, species, wood }), "could not seed a {} at ({x}, {z})", species.name());
    }
    let mut cfg = cfg.clone();
    cfg.sim.world = world.config().clone();
    Ok(Scene { world, flora, fauna: Fauna::new(FaunaConfig::default()), cfg })
}

struct Drawn {
    sink: VoxelGpuSink<Offscreen>,
    /// The app's look with four samples (Wrysk 2026-12-05: the temporal resolve does not ship;
    /// no picture is made with it).
    look: cubarium_gpu::wgpu_backend::render_core::CoreLook,
    fed: FedCapture,
    film0: Instant,
}

fn open(s: &Scene, stands: &[Stand], fine: bool) -> Result<Drawn> {
    open_with(s, stands, fine, |_| {})
}

/// [`open`] with the scene's config changed by `edit` first.
fn open_with(s: &Scene, stands: &[Stand], fine: bool, edit: impl FnOnce(&mut VoxelConfig)) -> Result<Drawn> {
    let mut cfg = s.cfg.clone();
    edit(&mut cfg);
    if !fine {
        cfg.render.fine.plants = Vec::new();
    }
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::offscreen_with(&cfg, proj, cubarium::voxel::load_models(&cfg), OffscreenOptions::default())?;
    sink.open_gpu_world(&cfg, s.world.config())?;
    let fv = FloraView { stands: stands.into(), crowns: CrownCache::none(), ..s.flora.view() };
    sink.set_clock(TICK0, 0.0);
    let fed = sink.feed_whole(&cfg, &s.world, fv, s.fauna.view(), TICK0 as f64 / HZ)?;
    let mut look = cubarium_gpu::wgpu_backend::render_core::CoreLook::four_samples();
    cfg.light.apply_antialiasing(&mut look, cubarium_voxel::registry::Antialiasing::FourSamples, cfg.light.taa_render_ratio);
    Ok(Drawn { sink, look, fed, film0: Instant::now() })
}

impl Drawn {
    /// Tick `k` after [`TICK0`]'s lists (`stands` as they are then) staged.
    fn stage(&mut self, s: &Scene, stands: &[Stand], k: u64) -> Result<()> {
        let fv = FloraView { stands: stands.into(), crowns: CrownCache::none(), ..s.flora.view() };
        self.sink.feed_next(&mut self.fed, &s.world, fv, s.fauna.view(), (TICK0 + k) as f64 / HZ)
    }

    /// One frame at film time `t` (`upload`: a tick's lists were staged since the last).
    fn frame(&mut self, t: f64, view: &CoreView, size: (u32, u32), upload: bool) -> Result<free_cam::FreeFrame> {
        let k = (t * HZ).floor();
        self.sink.set_presenter_clock(Some(self.film0 + Duration::from_secs_f64(t)));
        self.sink.set_clock(TICK0 + k as u64, t * HZ - k);
        // A fed sink withholds frames while its core's meshes or the GPU world's version are
        // not in (the first frames): drawn again until one is shown.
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

    /// Plant models still being built (or stands waiting for their first).
    fn building(&self) -> bool {
        self.sink.fine_plant_stats().is_some_and(|s| s.pending > 0 || s.waiting > 0)
    }
}

fn camera(focus: [f32; 3], across: f32, size: (u32, u32)) -> CoreView {
    CoreCamera::framing(focus, YAW, PITCH, free_cam::FOV_Y_DEG, across, size).view(size)
}

fn rgb(rgba: &[u8]) -> Vec<u8> {
    rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()
}

struct Pipe {
    child: Child,
    stdin: Option<ChildStdin>,
}

impl Pipe {
    fn new(path: &Path, size: (u32, u32)) -> Result<Pipe> {
        let mut child = Command::new("ffmpeg")
            .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{}x{}", size.0, size.1), "-r", &FPS.to_string(), "-i", "-"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-qp", "0", "-pix_fmt", "yuv444p"])
            .arg(path)
            .stdin(Stdio::piped())
            .spawn()
            .context("ffmpeg")?;
        let stdin = child.stdin.take();
        Ok(Pipe { child, stdin })
    }
    fn put(&mut self, rgba: &[u8]) -> Result<()> {
        self.stdin.as_mut().context("closed")?.write_all(&rgb(rgba))?;
        Ok(())
    }
    fn finish(mut self) -> Result<()> {
        drop(self.stdin.take());
        ensure!(self.child.wait()?.success(), "ffmpeg failed");
        Ok(())
    }
}

/// Side by side, each under its label in a header band, the stage named at the band's right
/// over its span; x264 yuv444p crf 12.
fn compose(out: &Path, sides: &[(PathBuf, String)], stages: &[(f64, f64, String)], dir: &Path) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-loglevel", "error"]);
    for (p, _) in sides {
        cmd.arg("-i").arg(p);
    }
    let mut graph = String::new();
    for (i, (_, label)) in sides.iter().enumerate() {
        let file = dir.join(format!("label-{i}.txt"));
        std::fs::write(&file, label)?;
        graph.push_str(&format!("[{i}:v]pad=iw:ih+{BAND}:0:{BAND}:color=0x0c0a1c,drawtext=fontfile={FONT}:textfile={}:fontcolor=white:fontsize=30:x=20:y=6", file.display()));
        for (k, (a, b, name)) in stages.iter().enumerate() {
            let f = dir.join(format!("stage-{k}.txt"));
            std::fs::write(&f, name)?;
            graph.push_str(&format!(",drawtext=fontfile={FONT}:textfile={}:fontcolor=0xb8b0ff:fontsize=24:x=20:y=42:enable='between(t,{a:.3},{b:.3})'", f.display()));
        }
        graph.push_str(&format!("[c{i}];"));
    }
    graph.push_str(&(0..sides.len()).map(|i| format!("[c{i}]")).collect::<String>());
    // ffmpeg's hstack takes two or more; one film passes through.
    graph.push_str(&if sides.len() > 1 { format!("hstack=inputs={}[v]", sides.len()) } else { "null[v]".into() });
    let ok = cmd
        .args(["-filter_complex", &graph, "-map", "[v]", "-c:v", "libx264", "-crf", "12", "-pix_fmt", "yuv444p", "-r", &FPS.to_string()])
        .arg(out)
        .status()?
        .success();
    ensure!(ok, "ffmpeg compose failed");
    Ok(())
}

fn vram(sink: &VoxelGpuSink<Offscreen>) -> u64 {
    let (gpu, _) = sink.renderer_parts();
    gpu.device.generate_allocator_report().map_or(0, |r| r.total_allocated_bytes)
}

/// Baked size steps of `species` (its model file's).
fn steps_of(dir: &Path, species: Species) -> Result<usize> {
    let models = Source::new(dir, 0.0, false).models(species)?;
    let n = models.iter().map(|m| usize::from(m.0) + 1).max().unwrap_or(0);
    ensure!(n > 0, "no baked steps for {} in {}", species.name(), dir.display());
    Ok(n)
}

// --- films ----------------------------------------------------------------------------------

fn film(cfg: &VoxelConfig, run: &mut Run, species: Species, size: (u32, u32), smoke: bool, until: Option<f64>) -> Result<()> {
    let fc = FloraConfig::default();
    let sc = fc.species(species);
    let vm = cfg.sim.world.voxel_m;
    let steps = steps_of(&cfg.render.fine.plants_dir, species)?;
    let lib = cubarium::voxel::load_models(cfg).context("the plant models")?;
    let model = lib.plant(species).context("the species' coarse model")?;
    let script = Script::new(species, steps, &fc, |w| model.pick_sized(sc.crown_height_m_at(w), sc.crown_radius_m_at(w), 0).map_or(0, |p| p.0));
    let h = (sc.crown_height_m_at(sc.wood_max) / vm) as f32;
    let r = (sc.crown_radius_m_at(sc.wood_max) / vm) as f32;
    let side = 96u32;
    let height = (h.ceil() as u32 + 12).max(24);
    let s = scene(cfg, (side, height, side), &[(i64::from(side / 2), side / 2, species, sc.wood_max)])?;
    let base = *s.flora.view().stands.first().context("the seeded stand")?;
    let ground = base.site.y as f32 + 1.0;
    let focus = [side as f32 / 2.0 + 0.5, ground + 0.45 * h.max(1.0), side as f32 / 2.0 + 0.5];
    let across = (2.4 * h.max(2.0 * r)).max(6.0);
    let view = camera(focus, across, size);
    let len = if smoke { 1.0 } else { until.map_or(script.len, |u| u.min(script.len)) };
    let frames = (len * f64::from(FPS)).round() as usize;
    run.note(format!("{}: {} steps, adult {h:.1} voxels tall, radius {r:.1}; film {len:.1} s, {frames} frames, framing {across:.1} voxels across", species.name(), steps));
    let dir = run.out.join(format!("parts-{}", species.name()));
    std::fs::create_dir_all(&dir)?;
    let mut sides = Vec::new();
    for fine in [false, true] {
        let at = |t: f64| vec![scripted(base, &fc, script.at(t))];
        let mut d = open(&s, &at(0.0), fine)?;
        // Warm: the core and pipelines up, the first models in.
        let warm = Instant::now();
        for i in 0..2000 {
            d.frame(0.0, &view, size, i == 0)?;
            if i >= 8 && !d.building() {
                break;
            }
        }
        run.note(format!("  {}: warm {:.1} s", if fine { "fine" } else { "coarse" }, warm.elapsed().as_secs_f64()));
        d.film0 = Instant::now();
        let path = dir.join(format!("{}.mkv", if fine { "fine" } else { "coarse" }));
        let mut pipe = Pipe::new(&path, size)?;
        let mut last_tick = 0u64;
        let (mut held, mut holds) = (Duration::ZERO, 0u32);
        let mut changes = 0usize;
        // FINE-PLANTS-2: the plants' share of the frame thread (step, puts, instances), the
        // most and in all, and the most bytes put in one frame.
        let (mut plants_max, mut plants_sum, mut put_max) = (0.0f64, 0.0f64, 0usize);
        for f in 0..frames {
            let t = f as f64 / f64::from(FPS);
            let k = (t * HZ).floor() as u64;
            let mut upload = false;
            if k != last_tick || f == 0 {
                d.stage(&s, &at(k as f64 / HZ), k)?;
                last_tick = k;
                upload = true;
            }
            let mut frame = d.frame(t, &view, size, upload)?;
            // A model still being built: the clock holds (both sides run one script).
            if fine && d.building() {
                let since = Instant::now();
                holds += 1;
                while d.building() && since.elapsed() < Duration::from_secs(60) {
                    std::thread::sleep(Duration::from_millis(5));
                    frame = d.frame(t, &view, size, false)?;
                }
                held += since.elapsed();
                d.film0 += since.elapsed();
            }
            if let Some(p) = d.sink.fine_plant_stats() {
                changes = changes.max(p.changing);
                put_max = put_max.max(p.put_bytes);
            }
            plants_max = plants_max.max(d.sink.fine_laps.plants_ms);
            plants_sum += d.sink.fine_laps.plants_ms;
            pipe.put(&frame.rgba)?;
        }
        pipe.finish()?;
        if fine {
            let p = d.sink.fine_plant_stats().unwrap_or_default();
            let arena = d.sink.fine_stats().map_or(0, |s| s.arena_bytes);
            run.note(format!(
                "  fine: held {holds} times, {:.2} s in all; models built {}, failed {}, in slots {} ({:.1} MiB), kept {:.1} MiB; device model buffers {:.1} MiB",
                held.as_secs_f64(), p.built, p.failed, p.slots, p.slot_bytes as f64 / 1048576.0, p.kept_bytes as f64 / 1048576.0, arena as f64 / 1048576.0
            ));
            run.note(format!(
                "  fine: the plants on the frame thread {:.2} ms at most, {:.3} ms a frame on average; at most {:.2} MiB put in a frame",
                plants_max, plants_sum / frames.max(1) as f64, put_max as f64 / 1048576.0
            ));
            ensure!(p.failed == 0, "{} plant models failed to build", p.failed);
        }
        sides.push((path, format!("{} {}", species.name(), if fine { "fine" } else { "coarse" })));
    }
    let out = run.out.join(format!("{}-coarse-vs-fine.mp4", species.name()));
    compose(&out, &sides, &script.stages, &dir)?;
    run.note(format!("  -> {}", out.display()));
    if !smoke {
        std::fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

// --- cost -----------------------------------------------------------------------------------

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn cost(cfg: &VoxelConfig, run: &mut Run, size: (u32, u32), smoke: bool) -> Result<()> {
    let fc = FloraConfig::default();
    let side = if smoke { 24u32 } else { 72 };
    let kinds = [Species::Bloomcrown, Species::Umbrellafrond, Species::Siphonreed, Species::Glowcap];
    let mut seeds = Vec::new();
    let mut n = 0usize;
    for z in (2..side - 2).step_by(3) {
        for x in (2..side - 2).step_by(3) {
            let sp = kinds[n % kinds.len()];
            let sc = fc.species(sp);
            let u = ((n * 7919) % 97) as f64 / 96.0;
            seeds.push((i64::from(x), z, sp, sc.alive_min * 1.05 * (sc.wood_max / (sc.alive_min * 1.05)).powf(u)));
            n += 1;
        }
    }
    let s = scene(cfg, (side, 32, side), &seeds)?;
    let stands: Vec<Stand> = s.flora.view().stands.to_vec();
    run.note(format!("cost: {} stands on {side} x {side}, {}x{}", stands.len(), size.0, size.1));
    let mid = side as f32 / 2.0;
    let mut text = format!("FINE-PLANTS cost: {} stands (bloomcrown, umbrellafrond, siphonreed, glowcap on a 3-voxel grid, sizes spread), {}x{}, app look\n", stands.len(), size.0, size.1);
    let mut reports = Vec::new();
    for fine in [false, true] {
        let mut d = open(&s, &stands, fine)?;
        let before = vram(&d.sink);
        for (name, across) in [("far (512 voxels across)", 512.0f32), ("mid (192 voxels across)", 192.0), ("wide (64 voxels across)", 64.0), ("close (20 voxels across)", 20.0)] {
            let view = camera([mid, 6.0, mid], across, size);
            let warm = Instant::now();
            let mut first_plants_ms = 0.0f64;
            for i in 0..4000 {
                d.frame(0.0, &view, size, i == 0)?;
                if i == 0 {
                    first_plants_ms = d.sink.fine_laps.plants_ms;
                }
                if (i >= 30 && !d.building()) || warm.elapsed() > Duration::from_secs(120) {
                    break;
                }
            }
            if fine && name.starts_with("far") {
                let p = d.sink.fine_plant_stats().unwrap_or_default();
                let line = format!(
                    "fine plants on: the first list's {} models built on every core in {:.0} ms before its first frame; that frame's plants on the frame thread {:.1} ms",
                    p.first_built, p.first_build_ms, first_plants_ms
                );
                run.note(&line);
                text.push_str(&line);
                text.push('\n');
            }
            let samples = if smoke { 3 } else { 30 };
            let mut ms = Vec::new();
            let mut fig = Vec::new();
            for _ in 0..samples {
                let f = d.frame(0.0, &view, size, false)?;
                if let Some(t) = f.times {
                    ms.push(t.frame());
                    fig.push(t.figures);
                }
            }
            let st = d.sink.fine_stats();
            let line = format!(
                "fine plants {:3} {name}: frame {:.2} ms GPU (figures {:.2} ms), fine instances {} in view (plants drawn fine {} of {}), faces {}; device {:.1} MiB, model buffers {:.1} MiB",
                if fine { "on" } else { "off" }, median(ms), median(fig), st.map_or(0, |s| s.instances),
                d.sink.fine_plant_stats().map_or(0, |p| p.drawn), stands.len(), st.map_or(0, |s| s.faces),
                vram(&d.sink) as f64 / 1048576.0, st.map_or(0, |s| s.arena_bytes) as f64 / 1048576.0
            );
            run.note(&line);
            text.push_str(&line);
            text.push('\n');
        }
        let p = d.sink.fine_plant_stats().unwrap_or_default();
        let line = format!(
            "fine plants {:3}: device {:.1} MiB in all ({:+.1} MiB after the first frame), fine pass buffers {:.1} MiB (model buffers {:.1} MiB); plant models in slots {} ({:.1} MiB), built and kept {} ({:.1} MiB), failed {}",
            if fine { "on" } else { "off" }, vram(&d.sink) as f64 / 1048576.0, (vram(&d.sink) as f64 - before as f64) / 1048576.0,
            d.sink.fine_buffer_bytes().unwrap_or(0) as f64 / 1048576.0, d.sink.fine_stats().map_or(0, |s| s.arena_bytes) as f64 / 1048576.0,
            p.slots, p.slot_bytes as f64 / 1048576.0, p.built, p.kept_bytes as f64 / 1048576.0, p.failed
        );
        run.note(&line);
        text.push_str(&line);
        text.push('\n');
        reports.push(d.sink.renderer_parts().0.memory_report().unwrap_or_default());
    }
    // Where the device bytes the fine plants add are: every label whose bytes differ, largest first.
    if let [off, on] = &reports[..] {
        let mut labels: Vec<&str> = off.labels.iter().chain(&on.labels).map(|l| l.label.as_str()).collect();
        labels.sort_unstable();
        labels.dedup();
        let mut rows: Vec<(i64, String)> = labels
            .into_iter()
            .map(|l| {
                let d = on.bytes_of(l) as i64 - off.bytes_of(l) as i64;
                (d, format!("{:>+9.1} MiB  {:>8.1} -> {:>8.1} MiB  {:>4} -> {:>4}x  {l}", d as f64 / 1048576.0, off.bytes_of(l) as f64 / 1048576.0, on.bytes_of(l) as f64 / 1048576.0, off.count_of(l), on.count_of(l)))
            })
            .filter(|r| r.0 != 0)
            .collect();
        rows.sort_by_key(|r| -r.0.abs());
        text.push_str(&format!(
            "by label, on less off (allocated {:+.1} MiB, reserved in blocks {:+.1} MiB):\n",
            (on.allocated as f64 - off.allocated as f64) / 1048576.0,
            (on.reserved as f64 - off.reserved as f64) / 1048576.0
        ));
        for (_, r) in rows.iter().take(40) {
            text.push_str(r);
            text.push('\n');
        }
    }
    std::fs::write(run.out.join("cost.txt"), text)?;
    Ok(())
}

// --- every model ----------------------------------------------------------------------------

fn models(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let fc = FloraConfig::default();
    let lib = cubarium::voxel::load_models(cfg).context("the plant models")?;
    let source = Source::new(&cfg.render.fine.plants_dir, cfg.sim.world.voxel_m, cfg.light.emission);
    let mut text = String::from("FINE-PLANTS: every baked model built as the app builds it (no fruit)\n");
    let mut total = (0usize, 0usize);
    for species in fine_plants::species_of(&cfg.render.fine) {
        let thins = lib.plant(species).is_some_and(|m| m.state_count() < 2);
        let straw = fc.species(species).cured_srgb;
        let files = source.models(species)?;
        let (mut bytes, mut ms, mut faces, mut biggest) = (0usize, 0f64, 0usize, 0usize);
        for &(step, variant, state) in &files {
            let at = Instant::now();
            let b = source.build(&Key::One(Req { shape: Shape { species, step, variant, state, fruit: None, under: None }, straw, thins }))?;
            ms += at.elapsed().as_secs_f64() * 1e3;
            bytes += b.bytes();
            biggest = biggest.max(b.bytes());
            faces += b.model.levels.iter().map(|l| l.faces.len()).sum::<usize>();
        }
        let line = format!(
            "{}: {} models, {:.1} MiB ({faces} faces, the largest {:.2} MiB), built in {:.0} ms ({:.1} ms each)",
            species.name(), files.len(), bytes as f64 / 1048576.0, biggest as f64 / 1048576.0, ms, ms / files.len().max(1) as f64
        );
        run.note(&line);
        text.push_str(&line);
        text.push('\n');
        total.0 += files.len();
        total.1 += bytes;
    }
    let line = format!("all: {} models, {:.1} MiB", total.0, total.1 as f64 / 1048576.0);
    run.note(&line);
    text.push_str(&line);
    text.push('\n');
    std::fs::write(run.out.join("models.txt"), text)?;
    Ok(())
}

// --- FINE-PLANTS-3: what merged quads would save (measured, not built) -----------------------

/// Rectangles a greedy mesher makes of `faces` (a level's face words): faces of one direction
/// in one plane, side by side, merged into rectangles; `colour` splits them where the colour pair
/// changes (else colour is taken to come from a texture).
fn merged_quads(faces: &[[u32; 2]], colour: bool) -> usize {
    use std::collections::{BTreeMap, BTreeSet};
    let mut planes: BTreeMap<(u32, u32), BTreeMap<(u32, u32), u32>> = BTreeMap::new();
    for f in faces {
        let p = [f[0] & 511, (f[0] >> 9) & 511, (f[0] >> 18) & 511];
        let dir = (f[0] >> 27) & 7;
        let a = (dir / 2) as usize;
        let (u, v) = ([1, 0, 0][a], [2, 2, 1][a]);
        planes.entry((dir, p[a])).or_default().insert((p[v], p[u]), if colour { f[1] & 4095 } else { 0 });
    }
    let mut n = 0;
    for cells in planes.values() {
        let mut done: BTreeSet<(u32, u32)> = BTreeSet::new();
        for (&(v, u), &k) in cells {
            if done.contains(&(v, u)) {
                continue;
            }
            let same = |done: &BTreeSet<(u32, u32)>, vv: u32, uu: u32| cells.get(&(vv, uu)) == Some(&k) && !done.contains(&(vv, uu));
            let mut w = 1;
            while same(&done, v, u + w) {
                w += 1;
            }
            let mut h = 1;
            while (0..w).all(|i| same(&done, v + h, u + i)) {
                h += 1;
            }
            for dv in 0..h {
                for du in 0..w {
                    done.insert((v + dv, u + du));
                }
            }
            n += 1;
        }
    }
    n
}

fn quads(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let fc = FloraConfig::default();
    let lib = cubarium::voxel::load_models(cfg).context("the plant models")?;
    let source = Source::new(&cfg.render.fine.plants_dir, cfg.sim.world.voxel_m, cfg.light.emission);
    let mut text = String::from("FINE-PLANTS-3: merged quads against today's faces, each species' largest model (most faces), per level (0 finest)\n");
    for species in [Species::Umbrellafrond, Species::Bloomcrown] {
        let thins = lib.plant(species).is_some_and(|m| m.state_count() < 2);
        let straw = fc.species(species).cured_srgb;
        let mut best: Option<(usize, String, fine_plants::Built)> = None;
        for (step, variant, state) in source.models(species)? {
            let stem = format!("s{step:02}-v{variant}-k{state}");
            let b = source.build(&Key::One(Req { shape: Shape { species, step, variant, state, fruit: None, under: None }, straw, thins }))?;
            let n = b.model.levels.iter().map(|l| l.faces.len()).sum::<usize>();
            if best.as_ref().is_none_or(|x| n > x.0) {
                best = Some((n, stem.to_string(), b));
            }
        }
        let (_, name, b) = best.context("no models")?;
        text.push_str(&format!("{} {name}:\n  level     faces   quads, split by colour   quads, colour from a texture\n", species.name()));
        for (k, l) in b.model.levels.iter().enumerate() {
            let (c, t) = (merged_quads(&l.faces, true), merged_quads(&l.faces, false));
            let f = l.faces.len().max(1) as f64;
            text.push_str(&format!("  {k}  {:>12}  {c:>12} ({:>3.0}%)  {t:>12} ({:>3.0}%)\n", l.faces.len(), 100.0 * c as f64 / f, 100.0 * t as f64 / f));
        }
    }
    run.note(&text);
    std::fs::write(run.out.join("quads.txt"), text)?;
    Ok(())
}

// --- FINE-PLANTS-3: stills of the hand-over and the candle -------------------------------------

fn png(path: &Path, size: (u32, u32), rgba: &[u8]) -> Result<()> {
    let ok = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", size.0, size.1), "-i", "-"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            c.stdin.take().context("stdin").map_err(std::io::Error::other)?.write_all(rgba)?;
            c.wait()
        })?
        .success();
    ensure!(ok, "ffmpeg png failed");
    Ok(())
}

/// The cost run's patch at 1920 x 1080: (1) the camera jumps from bare ground far from the
/// plants (every plant coarse) to them, 40 voxels across (every plant near): each hands over from its coarse cells to its fine
/// model, plants standing in front of and behind one another; a still every 0.1 s over the
/// hand-over. (2) Two stills 0.5 s apart of the glowcaps up close (the candle's flicker), and
/// how many pixels differ between them.
fn stills(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let fc = FloraConfig::default();
    let size = (1920u32, 1080u32);
    let side = 36u32;
    let kinds = [Species::Bloomcrown, Species::Umbrellafrond, Species::Siphonreed, Species::Glowcap];
    let mut seeds = Vec::new();
    let mut n = 0usize;
    for z in (2..side - 2).step_by(3) {
        for x in (2..side - 2).step_by(3) {
            let sp = kinds[n % kinds.len()];
            let sc = fc.species(sp);
            let u = ((n * 7919) % 97) as f64 / 96.0;
            seeds.push((i64::from(x), z, sp, sc.alive_min * 1.05 * (sc.wood_max / (sc.alive_min * 1.05)).powf(0.5 + 0.5 * u)));
            n += 1;
        }
    }
    // A wide world, the plants in its corner: the camera first looks at bare ground far from
    // them (every plant coarse), then at them.
    let s = scene(cfg, (256, 32, 256), &seeds)?;
    let stands: Vec<Stand> = s.flora.view().stands.to_vec();
    let mid = side as f32 / 2.0;
    let near = camera([mid, 3.0, mid], 40.0, size);
    // The same view drawn coarse, for reference.
    {
        let mut c = open(&s, &stands, false)?;
        let mut f = c.frame(0.0, &near, size, true)?;
        for _ in 0..30 {
            f = c.frame(0.0, &near, size, false)?;
        }
        png(&run.out.join("handover-coarse-reference.png"), size, &f.rgba)?;
    }
    let mut d = open(&s, &stands, true)?;
    let far = camera([180.0, 3.0, 180.0], 40.0, size);
    for i in 0..400 {
        d.frame(0.0, &far, size, i == 0)?;
        if i >= 30 && !d.building() {
            break;
        }
    }
    let mut t = 0.0f64;
    let step = 1.0 / f64::from(FPS);
    let mut next = 0.0f64;
    let mut k = 0;
    while t <= 1.0 + 1e-9 {
        let f = d.frame(t, &near, size, false)?;
        if t + 1e-9 >= next {
            let path = run.out.join(format!("handover-{k:02}-{:03}ms.png", (t * 1e3).round() as u32));
            png(&path, size, &f.rgba)?;
            let p = d.sink.fine_plant_stats().unwrap_or_default();
            run.note(format!("  handover t {:.2} s: drawn fine {}, waiting {} -> {}", t, p.drawn, p.waiting, path.display()));
            next += 0.1;
            k += 1;
        }
        t += step;
    }
    // The candle: the glowcaps up close, two moments 0.5 s apart.
    let cap = stands.iter().find(|st| st.species == Species::Glowcap).context("a glowcap")?;
    let focus = [cap.site.x as f32 + 0.5, cap.site.y as f32 + 1.0, cap.site.z as f32 + 0.5];
    let close = camera(focus, 8.0, size);
    let mut shots = Vec::new();
    for (i, at) in [2.0f64, 2.5].into_iter().enumerate() {
        let mut f = d.frame(at - 0.2, &close, size, false)?;
        for j in 1..=12 {
            f = d.frame(at - 0.2 + 0.2 * f64::from(j) / 12.0, &close, size, false)?;
        }
        let path = run.out.join(format!("glowcap-candle-{i}.png"));
        png(&path, size, &f.rgba)?;
        shots.push(f.rgba);
    }
    let differ = shots[0].chunks_exact(4).zip(shots[1].chunks_exact(4)).filter(|(a, b)| a.iter().zip(b.iter()).take(3).any(|(x, y)| x.abs_diff(*y) > 2)).count();
    run.note(format!("  glowcap candle: {differ} of {} pixels differ by more than 2 levels between the two stills", size.0 * size.1));
    Ok(())
}

// --- FINE-PLANTS-4: the fruit's stages, the hand-over at play distance, the candle ------------

/// Two stills side by side under a header band each (its label, and `stage` under it).
fn side_by_side(out: &Path, sides: &[(PathBuf, String)], stage: &str, dir: &Path) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-loglevel", "error"]);
    for (p, _) in sides {
        cmd.arg("-i").arg(p);
    }
    let stage_file = dir.join("stage.txt");
    std::fs::write(&stage_file, stage)?;
    let mut graph = String::new();
    for (i, (_, label)) in sides.iter().enumerate() {
        let file = dir.join(format!("label-{i}.txt"));
        std::fs::write(&file, label)?;
        graph.push_str(&format!(
            "[{i}:v]pad=iw:ih+{BAND}:0:{BAND}:color=0x0c0a1c,drawtext=fontfile={FONT}:textfile={}:fontcolor=white:fontsize=30:x=20:y=6,drawtext=fontfile={FONT}:textfile={}:fontcolor=0xb8b0ff:fontsize=24:x=20:y=42[c{i}];",
            file.display(),
            stage_file.display()
        ));
    }
    graph.push_str(&(0..sides.len()).map(|i| format!("[c{i}]")).collect::<String>());
    graph.push_str(&format!("hstack=inputs={}[v]", sides.len()));
    let ok = cmd.args(["-filter_complex", &graph, "-map", "[v]", "-frames:v", "1"]).arg(out).status()?.success();
    ensure!(ok, "ffmpeg side by side failed");
    Ok(())
}

/// The bloomcrown's fruit through the film's script from just before its flower, coarse and
/// fine, each run in real time; a still of each side at each stage's moments, put side by side.
fn fruit(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let species = Species::Bloomcrown;
    let fc = FloraConfig::default();
    let sc = fc.species(species);
    let vm = cfg.sim.world.voxel_m;
    let steps = steps_of(&cfg.render.fine.plants_dir, species)?;
    let lib = cubarium::voxel::load_models(cfg).context("the plant models")?;
    let model = lib.plant(species).context("the species' coarse model")?;
    let script = Script::new(species, steps, &fc, |w| model.pick_sized(sc.crown_height_m_at(w), sc.crown_radius_m_at(w), 0).map_or(0, |p| p.0));
    let h = (sc.crown_height_m_at(sc.wood_max) / vm) as f32;
    let side = 48u32;
    let height = (h.ceil() as u32 + 12).max(24);
    let s = scene(cfg, (side, height, side), &[(i64::from(side / 2), side / 2, species, sc.wood_max)])?;
    let base = *s.flora.view().stands.first().context("the seeded stand")?;
    let ground = base.site.y as f32 + 1.0;
    // The fruit stands at about four fifths of the plant's height.
    let focus = [side as f32 / 2.0 + 0.5, ground + 0.8 * h.max(1.0), side as f32 / 2.0 + 0.5];
    let size = (960u32, 960u32);
    let view = camera(focus, 6.0, size);
    // Each stage from the flower on: two moments (part way, and just before it ends).
    let first = script.stages.iter().position(|st| st.2 == "flower").context("a flower stage")?;
    let mut shots: Vec<(f64, String)> = Vec::new();
    for st in &script.stages[first..] {
        for (k, u) in [0.5f64, 0.95].into_iter().enumerate() {
            shots.push((st.0 + u * (st.1 - st.0), format!("{} ({})", st.2, if k == 0 { "half way" } else { "at its end" })));
        }
    }
    let t_start = script.stages[first].0 - 1.0;
    let t_end = shots.last().map_or(t_start, |x| x.0);
    run.note(format!("fruit: {} stills from {t_start:.1} s to {t_end:.1} s, {size:?} a side, 6 voxels across", shots.len()));
    let dir = run.out.join("parts-fruit");
    std::fs::create_dir_all(&dir)?;
    for fine in [false, true] {
        let at = |t: f64| vec![scripted(base, &fc, script.at(t))];
        let k0 = (t_start * HZ).floor() as u64;
        let mut d = open(&s, &at(t_start), fine)?;
        d.stage(&s, &at(t_start), k0)?;
        for i in 0..2000 {
            d.frame(t_start, &view, size, i == 0)?;
            if i >= 8 && !d.building() {
                break;
            }
        }
        d.film0 = Instant::now() - Duration::from_secs_f64(t_start);
        let mut last_tick = k0;
        let mut next = 0usize;
        let mut f = (t_start * f64::from(FPS)).ceil() as usize;
        while next < shots.len() {
            let t = f as f64 / f64::from(FPS);
            let k = (t * HZ).floor() as u64;
            let mut upload = false;
            if k != last_tick {
                d.stage(&s, &at(k as f64 / HZ), k)?;
                last_tick = k;
                upload = true;
            }
            let mut frame = d.frame(t, &view, size, upload)?;
            if fine && d.building() {
                let since = Instant::now();
                while d.building() && since.elapsed() < Duration::from_secs(60) {
                    std::thread::sleep(Duration::from_millis(5));
                    frame = d.frame(t, &view, size, false)?;
                }
                d.film0 += since.elapsed();
            }
            while next < shots.len() && t + 0.5 / f64::from(FPS) >= shots[next].0 {
                png(&dir.join(format!("{}-{next:02}.png", if fine { "fine" } else { "coarse" })), size, &frame.rgba)?;
                next += 1;
            }
            f += 1;
        }
        run.note(format!("  {}: done", if fine { "fine" } else { "coarse" }));
    }
    for (i, (t, name)) in shots.iter().enumerate() {
        let slug: String = name.split(' ').next().unwrap_or("stage").chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let out = run.out.join(format!("fruit-{i:02}-{slug}-{}.png", if name.contains("half") { "half-way" } else { "end" }));
        side_by_side(
            &out,
            &[(dir.join(format!("coarse-{i:02}.png")), "bloomcrown coarse".into()), (dir.join(format!("fine-{i:02}.png")), "bloomcrown fine".into())],
            &format!("{name}, film time {t:.2} s"),
            &dir,
        )?;
        run.note(format!("  -> {}", out.display()));
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A long patch of the four species, sizes spread, every `gap` voxels over `w` x `d` voxels
/// from (`x0`, `z0`).
fn patch(fc: &FloraConfig, x0: u32, z0: u32, w: u32, d: u32, gap: usize) -> Vec<(i64, u32, Species, f64)> {
    let kinds = [Species::Bloomcrown, Species::Umbrellafrond, Species::Siphonreed, Species::Glowcap];
    let mut seeds = Vec::new();
    let mut n = 0usize;
    for z in (z0..z0 + d).step_by(gap) {
        for x in (x0..x0 + w).step_by(gap) {
            let sp = kinds[n % kinds.len()];
            let sc = fc.species(sp);
            let u = ((n * 7919) % 97) as f64 / 96.0;
            seeds.push((i64::from(x), z, sp, sc.alive_min * 1.05 * (sc.wood_max / (sc.alive_min * 1.05)).powf(0.5 + 0.5 * u)));
            n += 1;
        }
    }
    seeds
}

/// The hand-over at play distance: a real-time film over a long patch at 40 voxels across
/// (holding, panning along it, pulling back to 480 across and pushing in again).
fn handover(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let fc = FloraConfig::default();
    let size = (1920u32, 1080u32);
    let seeds = patch(&fc, 8, 8, 120, 30, 3);
    let s = scene(cfg, (256, 32, 256), &seeds)?;
    let stands: Vec<Stand> = s.flora.view().stands.to_vec();
    let mut d = open(&s, &stands, true)?;
    let smooth = |x: f64| x * x * (3.0 - 2.0 * x);
    // (seconds, focus x, across): a hold, a pan of 60 voxels, a hold, a pull back, a hold, a
    // push in, a hold.
    let keys: [(f64, f32, f32); 8] = [(0.0, 30.0, 40.0), (2.0, 30.0, 40.0), (8.0, 90.0, 40.0), (9.0, 90.0, 40.0), (12.0, 90.0, 480.0), (13.5, 90.0, 480.0), (16.5, 70.0, 40.0), (19.0, 70.0, 40.0)];
    let at = |t: f64| -> (f32, f32) {
        let i = keys.windows(2).position(|w| t < w[1].0).unwrap_or(keys.len() - 2);
        let (a, b) = (keys[i], keys[i + 1]);
        let u = smooth(((t - a.0) / (b.0 - a.0)).clamp(0.0, 1.0)) as f32;
        // The zoom eases in log space (a steady feel of pulling back).
        (a.1 + (b.1 - a.1) * u, (a.2.ln() + (b.2.ln() - a.2.ln()) * u).exp())
    };
    let view_at = |t: f64| {
        let (x, across) = at(t);
        camera([x + 8.0, 3.0, 23.0], across, size)
    };
    let warm = Instant::now();
    for i in 0..2000 {
        d.frame(0.0, &view_at(0.0), size, i == 0)?;
        if i >= 30 && !d.building() {
            break;
        }
    }
    run.note(format!("handover: {} plants, warm {:.1} s", stands.len(), warm.elapsed().as_secs_f64()));
    d.film0 = Instant::now();
    let len = keys[keys.len() - 1].0;
    let frames = (len * f64::from(FPS)).round() as usize;
    let dir = run.out.join("parts-handover");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("fine.mkv");
    let mut pipe = Pipe::new(&path, size)?;
    let (mut most_fine, mut least_fine, mut waiting_max) = (0usize, usize::MAX, 0usize);
    for f in 0..frames {
        let t = f as f64 / f64::from(FPS);
        let frame = d.frame(t, &view_at(t), size, false)?;
        if let Some(p) = d.sink.fine_plant_stats() {
            most_fine = most_fine.max(p.drawn);
            least_fine = least_fine.min(p.drawn);
            waiting_max = waiting_max.max(p.waiting);
        }
        pipe.put(&frame.rgba)?;
    }
    pipe.finish()?;
    run.note(format!("  drawn fine: {least_fine} to {most_fine} stands; at most {waiting_max} waiting for a model"));
    let stages: Vec<(f64, f64, String)> = vec![
        (0.0, 2.0, "holding, 40 voxels across".into()),
        (2.0, 8.0, "panning 60 voxels along the patch".into()),
        (8.0, 9.0, "holding".into()),
        (9.0, 12.0, "pulling back to 480 voxels across (the plants hand back to coarse)".into()),
        (12.0, 13.5, "holding, 480 across".into()),
        (13.5, 16.5, "pushing in to 40 across (the plants hand over to fine)".into()),
        (16.5, 19.0, "holding".into()),
    ];
    let out = run.out.join("handover-at-play-distance.mp4");
    compose(&out, &[(path, "fine plants at play distance, the game's 45-degree camera".into())], &stages, &dir)?;
    std::fs::remove_dir_all(&dir)?;
    run.note(format!("  -> {}", out.display()));
    Ok(())
}

/// A ripe glowcap (its lip lit) up close, coarse then fine, at `hour` of the day clock
/// (FINE-PLANTS-7: night by default, where the lip's light is what shows): the frames of a
/// few seconds staged tick by tick, and the stills at the candle's brightest and dimmest
/// moment of them (`cubarium::voxel::candle`, the stand's own curve). The lip is masked by
/// its cells: a second sink draws the same scene with `[light] emission` off, where the lip's
/// cells are the cap's only cyan (the bake's `p2`, all lip), and the lip's luma is read
/// there in both pictures. Each side also reports what the lip adds over the unlit picture.
fn candle(cfg: &VoxelConfig, run: &mut Run, hour: f64, across: f32) -> Result<()> {
    let species = Species::Glowcap;
    let fc = FloraConfig::default();
    let sc = fc.species(species);
    let vm = cfg.sim.world.voxel_m;
    let h = (sc.crown_height_m_at(sc.wood_max) / vm) as f32;
    let side = 32u32;
    let s = scene_at(cfg, (side, 24, side), &[(i64::from(side / 2), side / 2, species, sc.wood_max)], Some(hour))?;
    let base = *s.flora.view().stands.first().context("the seeded stand")?;
    let ripe = scripted(base, &fc, Moment { wood: sc.wood_max, foliage: 1.0, moisture: 1.0, fruit: 1, fill: 1.0 });
    let ground = base.site.y as f32 + 1.0;
    let size = (1280u32, 1080u32);
    let view = camera([side as f32 / 2.0 + 0.5, ground + 0.6 * h.max(1.0), side as f32 / 2.0 + 0.5], across, size);
    let luma = |p: &[u8]| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]);
    // The lip's cells in the unlit picture: green and blue both well above red (the cap's
    // violet and the ground's purple have red above green).
    let lip_cell = |p: &[u8]| i32::from(p[1]) > i32::from(p[0]) + 40 && i32::from(p[2]) > i32::from(p[0]) + 40;
    let frames = 4 * FPS as usize;
    let curve = cubarium::voxel::candle::Candle::of(&cfg.light);
    let at = |f: usize| 1.0 + f as f64 / f64::from(FPS);
    let wants: Vec<f32> = (0..frames).map(|f| curve.brightness(base.id, TICK0 as f64 / HZ + at(f))).collect();
    let pick = |hi: bool| (0..frames).max_by(|&a, &b| if hi { wants[a].total_cmp(&wants[b]) } else { wants[b].total_cmp(&wants[a]) }).unwrap_or(0);
    let (f_hi, f_lo) = (pick(true), pick(false));
    run.note(format!(
        "  candle at {hour:.1} h: the stand's curve over these frames {:.2} .. {:.2} (candle_min {}, period {} s); brightest at {:.2} s, dimmest at {:.2} s",
        wants[f_lo], wants[f_hi], cfg.light.candle_min, cfg.light.candle_period_s, at(f_hi), at(f_lo)
    ));
    run.note(format!("  camera {across} voxels across, {}x{}; bloom {}", size.0, size.1, cfg.light.bloom));
    // FINE-GLOW: each side's kept frames (bright, dim: lit and unlit) for the pool below.
    let mut sides: Vec<[(Vec<u8>, Vec<u8>); 2]> = Vec::new();
    for fine in [false, true] {
        let name = if fine { "fine" } else { "coarse" };
        let mut lit = open(&s, &[ripe], fine)?;
        let mut unlit = open_with(&s, &[ripe], fine, |c| c.light.emission = false)?;
        for d in [&mut lit, &mut unlit] {
            for i in 0..2000 {
                d.frame(0.0, &view, size, i == 0)?;
                if i >= 30 && !d.building() {
                    break;
                }
            }
            d.film0 = Instant::now();
        }
        let mut kept: [Option<(Vec<u8>, Vec<u8>)>; 2] = [None, None];
        // Each tick staged as the game stages it (the candle's light follows at the tick).
        let mut last_tick = u64::MAX;
        for f in 0..=f_hi.max(f_lo) {
            let t = at(f);
            let k = (t * HZ).floor() as u64;
            let upload = k != last_tick;
            if upload {
                lit.stage(&s, &[ripe], k)?;
                unlit.stage(&s, &[ripe], k)?;
                last_tick = k;
            }
            let a = lit.frame(t, &view, size, upload)?;
            let b = unlit.frame(t, &view, size, upload)?;
            for (slot, want) in [(0, f_hi), (1, f_lo)] {
                if f == want {
                    kept[slot] = Some((a.rgba.clone(), b.rgba.clone()));
                }
            }
        }
        for (slot, which, f) in [(0, "bright", f_hi), (1, "dim", f_lo)] {
            let (on, off) = kept[slot].as_ref().context("a kept frame")?;
            let (mut n, mut sum_on, mut sum_off) = (0usize, 0.0, 0.0);
            for (p, q) in on.chunks_exact(4).zip(off.chunks_exact(4)) {
                if lip_cell(q) {
                    n += 1;
                    sum_on += luma(p);
                    sum_off += luma(q);
                }
            }
            ensure!(n > 0, "{name} {which}: no lip pixels");
            let (m_on, m_off) = (sum_on / n as f64, sum_off / n as f64);
            let path = run.out.join(format!("glowcap-candle-{name}-{which}.png"));
            png(&path, size, on)?;
            png(&run.out.join(format!("glowcap-candle-{name}-{which}-emission-off.png")), size, off)?;
            run.note(format!(
                "  candle {name} {which}: the lip's mean luma {m_on:.1} (with emission off {m_off:.1}) at {:.2} s ({n} lip pixels; the candle {:.2}) -> {}",
                at(f),
                wants[f],
                path.display()
            ));
        }
        let [a, b] = kept;
        sides.push([a.context("a kept frame")?, b.context("a kept frame")?]);
    }
    // FINE-GLOW: the pool of light, read on the ground both sides show (pixels whose unlit luma
    // the two sides agree on within 6 levels, neither side's lip): what the lip adds there (lit
    // less unlit, the glow's light and its bloom), in total and by distance from the plants'
    // middle (the middle of the pixels the sides do not share), with the radius holding half
    // of it.
    let (w, _) = (size.0 as usize, size.1 as usize);
    for (slot, which) in [(0, "bright"), (1, "dim")] {
        let (c_off, f_off) = (&sides[0][slot].1, &sides[1][slot].1);
        let px = c_off.len() / 4;
        let shared: Vec<bool> = (0..px)
            .map(|i| {
                let (p, q) = (&c_off[4 * i..4 * i + 4], &f_off[4 * i..4 * i + 4]);
                (luma(p) - luma(q)).abs() < 6.0 && !lip_cell(p) && !lip_cell(q)
            })
            .collect();
        let (mut cx, mut cy, mut cn) = (0.0f64, 0.0f64, 0.0f64);
        for (i, &sh) in shared.iter().enumerate() {
            if !sh {
                cx += (i % w) as f64;
                cy += (i / w) as f64;
                cn += 1.0;
            }
        }
        let (cx, cy) = (cx / cn.max(1.0), cy / cn.max(1.0));
        for (k, name) in [(0usize, "coarse"), (1, "fine")] {
            let (on, off) = &sides[k][slot];
            let mut added: Vec<(f64, f64)> = Vec::new();
            let mut rings = [0.0f64; 6];
            let mut ring_n = [0usize; 6];
            for i in 0..px {
                if !shared[i] {
                    continue;
                }
                let a = (luma(&on[4 * i..4 * i + 4]) - luma(&off[4 * i..4 * i + 4])).max(0.0);
                let r = (((i % w) as f64 - cx).powi(2) + ((i / w) as f64 - cy).powi(2)).sqrt();
                added.push((r, a));
                let ring = ((r / 100.0) as usize).min(5);
                rings[ring] += a;
                ring_n[ring] += 1;
            }
            let total: f64 = added.iter().map(|x| x.1).sum();
            added.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut acc = 0.0;
            let r50 = added.iter().find(|x| {
                acc += x.1;
                acc >= 0.5 * total
            });
            let means: Vec<String> = rings.iter().zip(ring_n).map(|(s, n)| format!("{:.1}", s / n.max(1) as f64)).collect();
            run.note(format!(
                "  pool {name} {which}: the lip adds {:.0} luma over {} shared ground pixels (mean {:.2}); half of it within {:.0} px of the plants' middle; by 100 px ring: {}",
                total,
                added.len(),
                total / added.len().max(1) as f64,
                r50.map_or(f64::NAN, |x| x.0),
                means.join(" ")
            ));
        }
    }
    let dir = run.out.join("parts-candle");
    std::fs::create_dir_all(&dir)?;
    for which in ["bright", "dim"] {
        let out = run.out.join(format!("glowcap-lip-near-vs-far-{which}.png"));
        side_by_side(
            &out,
            &[
                (run.out.join(format!("glowcap-candle-coarse-{which}.png")), "glowcap far model (125 mm)".into()),
                (run.out.join(format!("glowcap-candle-fine-{which}.png")), "glowcap fine model".into()),
            ],
            &format!("candle {which}, {hour:.0} h, {across} voxels across, four samples"),
            &dir,
        )?;
        run.note(format!("  -> {}", out.display()));
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// FINE-GLOW (2026-12-08): a bloomcrown's fruit turning ripe, coarse then fine: the stand held
/// swelling with its fruit full until [`FADE_T0`], ripe from the next tick, each side drawn at
/// 60 fps in real time over [`FADE_LEN`] seconds. The fruit is masked on each side by the pixels
/// the ripening brightens (more than 12 levels of luma between the last frame and the one before
/// the switch), and each frame's mean luma there is read: `fruit-fade.csv` has both curves (raw,
/// and from 0 at the switch to 1 at the end), and the log the moments each reaches 10, 50, 90
/// and 98 % of its rise. Stills: `fruit-fade-{coarse,fine}-{before,1s,2s,3s,end}.png`.
const FADE_T0: f64 = 1.0;
const FADE_LEN: f64 = 6.0;

fn fruit_fade(cfg: &VoxelConfig, run: &mut Run, hour: f64) -> Result<()> {
    let species = Species::Bloomcrown;
    let fc = FloraConfig::default();
    let sc = fc.species(species);
    let vm = cfg.sim.world.voxel_m;
    let h = (sc.crown_height_m_at(sc.wood_max) / vm) as f32;
    let side = 48u32;
    let height = (h.ceil() as u32 + 12).max(24);
    let s = scene_at(cfg, (side, height, side), &[(i64::from(side / 2), side / 2, species, sc.wood_max)], Some(hour))?;
    let base = *s.flora.view().stands.first().context("the seeded stand")?;
    let moment = |fruit| Moment { wood: sc.wood_max, foliage: 1.0, moisture: 1.0, fruit, fill: 1.0 };
    let swelling = scripted(base, &fc, moment(2));
    let ripe = scripted(base, &fc, moment(3));
    let ground = base.site.y as f32 + 1.0;
    let focus = [side as f32 / 2.0 + 0.5, ground + 0.8 * h.max(1.0), side as f32 / 2.0 + 0.5];
    let size = (720u32, 720u32);
    let view = camera(focus, 6.0, size);
    let luma = |p: &[u8]| (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) as u8;
    let frames = (FADE_LEN * f64::from(FPS)).round() as usize;
    let t_of = |f: usize| f as f64 / f64::from(FPS);
    let k0 = (FADE_T0 * HZ).round() as u64;
    run.note(format!(
        "fruit-fade at {hour:.1} h: swelling (fruit full) until {FADE_T0} s, ripe from tick {k0}; {frames} frames at {FPS} fps; colour_fade_s {}, emit_fade_s {}",
        cfg.light.colour_fade_s, cfg.light.emit_fade_s
    ));
    let mut curves: Vec<(String, Vec<f64>, Vec<f64>)> = Vec::new();
    for fine in [false, true] {
        let name = if fine { "fine" } else { "coarse" };
        let stands_at = |k: u64| if k >= k0 { ripe } else { swelling };
        let mut d = open(&s, &[swelling], fine)?;
        for i in 0..2000 {
            d.frame(0.0, &view, size, i == 0)?;
            if i >= 30 && !d.building() {
                break;
            }
        }
        d.film0 = Instant::now();
        let mut lumas: Vec<Vec<u8>> = Vec::with_capacity(frames + 1);
        let mut last_tick = u64::MAX;
        for f in 0..=frames {
            let t = t_of(f);
            let k = (t * HZ).floor() as u64;
            let upload = k != last_tick;
            if upload {
                d.stage(&s, &[stands_at(k)], k)?;
                last_tick = k;
            }
            let mut frame = d.frame(t, &view, size, upload)?;
            if fine && d.building() {
                // The ripe model is built off the frame: the clock holds until it is in.
                let since = Instant::now();
                while d.building() && since.elapsed() < Duration::from_secs(60) {
                    std::thread::sleep(Duration::from_millis(5));
                    frame = d.frame(t, &view, size, false)?;
                }
                d.film0 += since.elapsed();
                run.note(format!("  {name}: held {:.2} s at {t:.2} s for a model", since.elapsed().as_secs_f64()));
            }
            for (at, tag) in [(FADE_T0 - 1.0 / f64::from(FPS), "before"), (FADE_T0 + 1.0, "1s"), (FADE_T0 + 2.0, "2s"), (FADE_T0 + 3.0, "3s"), (FADE_LEN, "end")] {
                if (t - at).abs() < 0.5 / f64::from(FPS) + 1e-9 {
                    png(&run.out.join(format!("fruit-fade-{name}-{tag}.png")), size, &frame.rgba)?;
                }
            }
            lumas.push(frame.rgba.chunks_exact(4).map(luma).collect());
        }
        let before = (FADE_T0 * f64::from(FPS)).floor() as usize - 1;
        let last = lumas.len() - 1;
        let mask: Vec<usize> = (0..lumas[0].len()).filter(|&i| i32::from(lumas[last][i]) - i32::from(lumas[before][i]) > 12).collect();
        ensure!(!mask.is_empty(), "{name}: the ripening brightens no pixel");
        let raw: Vec<f64> = lumas.iter().map(|l| mask.iter().map(|&i| f64::from(l[i])).sum::<f64>() / mask.len() as f64).collect();
        let (a, b) = (raw[before], raw[last]);
        let norm: Vec<f64> = raw.iter().map(|&v| (v - a) / (b - a).max(1e-6)).collect();
        let reach = |q: f64| (before..=last).find(|&f| norm[f] >= q).map_or(f64::NAN, |f| t_of(f) - FADE_T0);
        let low = (before..=last).map(|f| norm[f]).fold(f64::INFINITY, f64::min);
        run.note(format!(
            "  {name}: {} fruit pixels, mean luma {a:.1} -> {b:.1}; from the switch it reaches 10 % at {:.3} s, 50 % at {:.3} s, 90 % at {:.3} s, 98 % at {:.3} s (lowest {low:.3})",
            mask.len(),
            reach(0.1),
            reach(0.5),
            reach(0.9),
            reach(0.98)
        ));
        curves.push((name.into(), raw, norm));
    }
    let mut csv = String::from("t_from_switch_s,coarse_luma,fine_luma,coarse_share,fine_share\n");
    for f in 0..=frames {
        csv.push_str(&format!("{:.4},{:.2},{:.2},{:.4},{:.4}\n", t_of(f) - FADE_T0, curves[0].1[f], curves[1].1[f], curves[0].2[f], curves[1].2[f]));
    }
    let path = run.out.join("fruit-fade.csv");
    std::fs::write(&path, csv)?;
    let gap = (0..=frames).map(|f| (curves[0].2[f] - curves[1].2[f]).abs()).fold(0.0f64, f64::max);
    run.note(format!("  the largest gap between the two shares: {gap:.3}; -> {}", path.display()));
    Ok(())
}

/// `--set KEY=VALUE` lines (a dotted key, a TOML value) applied to the config's table.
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
    let usage = "fine_plants_capture films|cost|models|quads|stills|smoke|fruit|handover|candle|fruit-fade OUT --config TOML [--root DIR] [--species a,b] [--until S] [--frame WxH] [--hour H] [--across VOXELS] [--set KEY=VALUE]...";
    let mode = argv.first().context(usage)?.clone();
    let out = PathBuf::from(argv.get(1).context(usage)?);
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
    // The game files are tracked under the checkout's assets/: relative paths from `--root`.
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
    run.note(format!("{mode}: config {}, plants from {}", config.display(), cfg.render.fine.plants_dir.display()));
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let species: Vec<Species> = match flag("--species") {
        Some(list) => list.split(',').map(|n| Species::ALL.iter().copied().find(|s| s.name() == n).with_context(|| format!("no species {n}"))).collect::<Result<_>>()?,
        None => fine_plants::species_of(&cfg.render.fine),
    };
    match mode.as_str() {
        "films" => {
            let until = flag("--until").map(|s| s.parse()).transpose()?;
            let size = match flag("--frame") {
                Some(s) => {
                    let d: Vec<u32> = s.split('x').map(str::parse).collect::<Result<_, _>>()?;
                    (d[0], d[1])
                }
                None => (1280, 1080),
            };
            for &sp in &species {
                film(&cfg, &mut run, sp, size, false, until)?;
            }
        }
        "cost" => cost(&cfg, &mut run, (3840, 2160), false)?,
        "models" => models(&cfg, &mut run)?,
        "quads" => quads(&cfg, &mut run)?,
        "stills" => stills(&cfg, &mut run)?,
        "fruit" => fruit(&cfg, &mut run)?,
        "handover" => handover(&cfg, &mut run)?,
        "candle" => candle(&cfg, &mut run, flag("--hour").map(|h| h.parse()).transpose()?.unwrap_or(CANDLE_HOUR), flag("--across").map(|h| h.parse()).transpose()?.unwrap_or(5.0))?,
        "fruit-fade" => fruit_fade(&cfg, &mut run, flag("--hour").map(|h| h.parse()).transpose()?.unwrap_or(CANDLE_HOUR))?,
        "smoke" => {
            film(&cfg, &mut run, Species::Glowcap, (320, 270), true, None)?;
            cost(&cfg, &mut run, (320, 180), true)?;
        }
        _ => anyhow::bail!("{usage}"),
    }
    run.note("done");
    Ok(())
}
