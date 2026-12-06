//! BELLWING-LOOK (2026-12-06): the bellwing's new fine rig and its nectar pigment in the app's
//! fine pass, headless (never a window). Built with `--features rtx`.
//!
//! ```text
//! bellwing_look_capture sheet|film|smoke OUT --config TOML [--root DIR] [--bellwing-rig DIR] [--size WxHxD] [--gain G]
//! ```
//!
//! The fixture: the config's world founded small (160 x 160, seed 53, 11:00), `BELLWINGS`
//! adult bellwings put round the bloomcrown holding the most nectar; the real sim moves them.
//! The camera is the app's free camera (perspective, 35 degrees of view) at the game's
//! 45-degree pitch, in the app's default look ([`free_cam::app_look`]).
//!
//! - `sheet OUT`: stills (`OUT/stills/*.png`) for `bellwing_look_sheet.py`: today's coarse
//!   bellwing and the new one at the closest zoom and at the opening zoom (a lap across); the
//!   new one at pigment none, half and full magenta and amber (`render.fine.pigment_override`);
//!   one hovering by a flower and one sipping (each its own pigment: none, fresh).
//! - `film OUT [--gain G]`: 14 s real time, 1920 x 1080 (`bellwing-move.mkv`, lossless): the
//!   bellwing whose magenta rises most over a sip, followed from before it reaches the flower,
//!   the pigment gain `G` times the shipped one (`fauna.founders.bellwing.pigment.gain`) so the
//!   lip turns within the film.
//! - `smoke OUT`: both at 320 x 180, a few frames.
#![forbid(unsafe_code)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{Offscreen, OffscreenOptions, SinkTarget, VoxelGpuSink};
use cubarium::voxel::figure::PlantDraw;
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreView};
use cubarium_voxel_fauna::{Animal, Command as FaunaCommand, FaunaView, Founder, MobilityMode, StartingStores};
use cubarium_voxel_flora::{FloraView, Species};
use cubarium_voxel_sim::Sim;

const FPS: u32 = 60;
const HZ: f64 = cubarium_voxel::TICK_HZ as f64;
const PITCH: f32 = 45.0;
const YAW: f32 = 25.0;
const BELLWINGS: usize = 10;
/// The closest the app's camera comes (`ZOOM_MIN`, eye to focus, world voxels).
const CLOSEST: f32 = cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN;
/// The shipped gain (`cubarium_voxel_fauna::pigment::BELLWING_PIGMENT_GAIN`).
const GAIN: f64 = cubarium_voxel_fauna::pigment::BELLWING_PIGMENT_GAIN;

struct Run {
    out: PathBuf,
    log: String,
    t0: Instant,
}

impl Run {
    fn note(&mut self, s: impl AsRef<str>) {
        let line = format!("[{:7.1} s] {}", self.t0.elapsed().as_secs_f64(), s.as_ref());
        println!("{line}");
        self.log.push_str(&line);
        self.log.push('\n');
        let _ = std::fs::write(self.out.join("log.txt"), &self.log);
    }
}

struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

struct Fixture {
    sim: Sim,
    flower: [f32; 3],
    bellwings: Vec<u64>,
}

fn fixture(cfg: &VoxelConfig, gain: f64, run: &mut Run) -> Result<Fixture> {
    let mut params = cfg.sim.clone();
    params.world.day.start_hour = 11.0;
    if gain != 1.0 {
        let founders = params.fauna.entry("founders").or_insert_with(|| toml::Value::Table(Default::default()));
        let bw = founders.as_table_mut().context("[fauna.founders]")?.entry("bellwing").or_insert_with(|| toml::Value::Table(Default::default()));
        let pg = bw.as_table_mut().context("[fauna.founders.bellwing]")?.entry("pigment").or_insert_with(|| toml::Value::Table(Default::default()));
        pg.as_table_mut().context("pigment")?.insert("gain".into(), toml::Value::Float(GAIN * gain));
    }
    let prepared = cubarium_session::prepare_new(&params, &cubarium_session::WorldSpec { seed: Some(53), ..Default::default() })?;
    let (world, flora, mut fauna) = (prepared.world, prepared.flora, prepared.fauna);
    ensure!(gain == 1.0 || (fauna.config().founder(Founder::Bellwing).pigment.gain - GAIN * gain).abs() < 1e-9, "the gain did not take");
    let c = world.config().clone();
    let (w, d) = (i64::from(c.width), i64::from(c.depth));
    let fv = flora.view();
    let stand = fv.stands.iter().filter(|s| s.species == Species::Bloomcrown).max_by(|a, b| a.nectar.total_cmp(&b.nectar)).context("no bloomcrown")?;
    let site = stand.site;
    run.note(format!("world {}x{}x{}; the bloomcrown at {:?} holds {:.4} nectar; {} bloomcrowns", c.width, c.height, c.depth, site, stand.nectar,
        fv.stands.iter().filter(|s| s.species == Species::Bloomcrown).count()));
    let mut rng = Rng(0xBE11_3146);
    let mut bellwings = Vec::new();
    for _ in 0..BELLWINGS {
        let before: std::collections::HashSet<u64> = fauna.view().animals.iter().map(|a| a.id).collect();
        let x = (i64::from(site.x) + (rng.unit() * 8.0 - 4.0).round() as i64).rem_euclid(w);
        let z = (i64::from(site.z) + (rng.unit() * 8.0 - 4.0).round() as i64).rem_euclid(d) as u32;
        let heading_rad = rng.unit() * std::f64::consts::TAU;
        if !fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z, founder: Founder::Bellwing, stores: StartingStores { body: 1.0, reserve: 0.3 }, heading_rad }) {
            continue;
        }
        let id = fauna.view().animals.iter().map(|a| a.id).find(|id| !before.contains(id)).context("no new body")?;
        fauna.install_founder_controller(id, Founder::Bellwing);
        bellwings.push(id);
    }
    ensure!(!bellwings.is_empty(), "no bellwing placed");
    let flower = [site.x as f32 + 0.5, site.y as f32 + 1.0, site.z as f32 + 0.5];
    let mut sim = Sim::ambient(world, flora, fauna, params.sim_config());
    sim.world_mut().set_water_every(1);
    Ok(Fixture { sim, flower, bellwings })
}

fn record(f: &mut Fixture, ticks: usize) -> Vec<Vec<Animal>> {
    (0..ticks).map(|_| {
        f.sim.step();
        f.sim.fauna().view().animals.to_vec()
    }).collect()
}

fn body_at(f: &Fixture, animals: &[Animal], id: u64) -> Option<[f32; 3]> {
    let v = f.sim.world().config().voxel_m;
    animals.iter().find(|a| a.id == id).map(|a| [(a.pose.x / v) as f32, (a.pose.y_m / v) as f32 + 0.8, (a.pose.z / v) as f32])
}

/// Where `p` is nearest `near` round the ring.
fn unwrap(f: &Fixture, p: [f32; 3], near: [f32; 3]) -> [f32; 3] {
    let c = f.sim.world().config();
    let (w, d) = (c.width as f32, c.depth as f32);
    [p[0] - w * ((p[0] - near[0]) / w).round(), p[1], p[2] - d * ((p[2] - near[2]) / d).round()]
}

fn eating(a: &Animal) -> bool {
    a.state == cubarium_voxel_fauna::State::Cropping || a.founder_state.held.feed > 0.0
}

// --- drawing ----------------------------------------------------------------------------

fn new_sink(cfg: &VoxelConfig, f: &Fixture) -> Result<VoxelGpuSink<Offscreen>> {
    let mut cfg = cfg.clone();
    cfg.sim.world = f.sim.world().config().clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    VoxelGpuSink::offscreen_with(&cfg, proj, cubarium::voxel::load_models(&cfg), OffscreenOptions::default())
}

fn stage<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, f: &Fixture, animals: &[Animal], tick: u64) -> Result<()> {
    let mut wv = f.sim.world().view();
    wv.tick = tick;
    let fv: FloraView<'_> = f.sim.flora().view();
    let av = FaunaView { animals, ..f.sim.fauna().view() };
    let started = Instant::now();
    loop {
        if sink.stage_view(&wv, fv, av) && !sink.light_pending() {
            return Ok(());
        }
        ensure!(started.elapsed() < Duration::from_secs(60), "the sky plane never arrived");
        sink.wait_sky(Duration::from_millis(20));
    }
}

/// One app frame of tick `k` at presenter time `t` (seconds from `film0`).
#[allow(clippy::too_many_arguments)]
fn frame<T: SinkTarget>(
    sink: &mut VoxelGpuSink<T>, f: &Fixture, ticks: &[Vec<Animal>], last: &mut Option<usize>, film0: Instant, k: usize, t: f64, view: &CoreView, size: (u32, u32), look: CoreLook,
) -> Result<free_cam::FreeFrame> {
    let k = k.min(ticks.len() - 1);
    let mut upload = false;
    if *last != Some(k) {
        stage(sink, f, &ticks[k], 1000 + k as u64)?;
        *last = Some(k);
        upload = true;
    }
    sink.set_presenter_clock(Some(film0 + Duration::from_secs_f64(t)));
    sink.set_clock(1000 + k as u64, (t * HZ).fract());
    sink.free_frame(view, look, size, upload)
}

fn camera(focus: [f32; 3], across: f32, size: (u32, u32)) -> CoreView {
    CoreCamera::framing(focus, YAW, PITCH, free_cam::FOV_Y_DEG, across, size).view(size)
}

fn closest(focus: [f32; 3], size: (u32, u32)) -> CoreView {
    CoreCamera::perspective(focus, YAW, PITCH, free_cam::FOV_Y_DEG, CLOSEST).view(size)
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

/// Settle the level picks and pose fades on one tick: `n` frames, half a second.
#[allow(clippy::too_many_arguments)]
fn still<T: SinkTarget>(
    sink: &mut VoxelGpuSink<T>, f: &Fixture, ticks: &[Vec<Animal>], last: &mut Option<usize>, film0: Instant, k: usize, t0: f64, view: &CoreView, size: (u32, u32), path: &Path,
) -> Result<f64> {
    let mut t = t0;
    let mut fr = None;
    for _ in 0..40 {
        t += 1.0 / f64::from(FPS);
        fr = Some(frame(sink, f, ticks, last, film0, k, t, view, size, free_cam::app_look())?);
    }
    let fr = fr.unwrap();
    cubarium_gpu::target::write_png(path, size.0, size.1, &fr.rgba)?;
    Ok(t)
}

fn warm<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, f: &Fixture, ticks: &[Vec<Animal>], run: &mut Run) -> Result<()> {
    let tiny = (160u32, 90u32);
    let view = camera(f.flower, 40.0, tiny);
    let mut last = None;
    let at = Instant::now();
    for i in 0..400 {
        frame(sink, f, ticks, &mut last, Instant::now(), 0, 0.0, &view, tiny, free_cam::app_look())?;
        if sink.free_core_state().is_some_and(|s| s.0) && i >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    run.note(format!("warm in {:.1} s; fine {:?}", at.elapsed().as_secs_f64(), sink.fine_stats()));
    Ok(())
}

/// A tick and body: flying, not eating, within `reach` voxels of the flower (the nearest such
/// moment to the middle of the pool), or eating (the longest bout's middle).
fn pick(f: &Fixture, ticks: &[Vec<Animal>], want_eating: bool, reach: f32) -> Option<(usize, u64)> {
    let mut best: Option<(usize, u64, f32)> = None;
    for (k, animals) in ticks.iter().enumerate() {
        for a in animals.iter().filter(|a| f.bellwings.contains(&a.id) && a.mobility.mode == MobilityMode::Fly) {
            if eating(a) != want_eating {
                continue;
            }
            let p = unwrap(f, body_at(f, animals, a.id)?, f.flower);
            let dist = (p[0] - f.flower[0]).hypot(p[2] - f.flower[2]);
            if dist > reach {
                continue;
            }
            let score = (k as f32 - ticks.len() as f32 / 2.0).abs() + 10.0 * dist;
            if best.is_none_or(|b| score < b.2) {
                best = Some((k, a.id, score));
            }
        }
    }
    best.map(|b| (b.0, b.1))
}

fn sheet(cfg: &VoxelConfig, run: &mut Run, smoke: bool) -> Result<()> {
    let mut f = fixture(cfg, 1.0, run)?;
    record(&mut f, if smoke { 20 } else { (20.0 * HZ) as usize });
    let ticks = record(&mut f, if smoke { 40 } else { (60.0 * HZ) as usize });
    let fly = pick(&f, &ticks, false, 3.0).or_else(|| pick(&f, &ticks, false, 30.0)).context("no bellwing flying")?;
    let sip = pick(&f, &ticks, true, 30.0);
    run.note(format!("flying: tick {} body {}; sipping: {sip:?}", fly.0, fly.1));
    let mut sink = new_sink(cfg, &f)?;
    stage(&mut sink, &f, &ticks[0], 1000)?;
    warm(&mut sink, &f, &ticks, run)?;
    let size = if smoke { (320, 180) } else { (1280, 720) };
    let dir = run.out.join("stills");
    std::fs::create_dir_all(&dir)?;
    let rigs = cfg.render.fine.rigs.clone();
    let mut today = rigs.clone();
    today.remove("bellwing");
    let film0 = Instant::now();
    let mut t = 0.0;
    let mut last = None;
    let at = |k: usize, id: u64| body_at(&f, &ticks[k], id).unwrap_or(f.flower);
    let fly_at = unwrap(&f, at(fly.0, fly.1), f.flower);
    let width = f.sim.world().config().width as f32;
    for (name, set) in [("today", &today), ("new", &rigs)] {
        sink.set_fine_rigs(set.clone())?;
        sink.set_fine_pigment_override(None);
        t = still(&mut sink, &f, &ticks, &mut last, film0, fly.0, t, &closest(fly_at, size), size, &dir.join(format!("{name}-closest.png")))?;
        t = still(&mut sink, &f, &ticks, &mut last, film0, fly.0, t, &camera(fly_at, width, size), size, &dir.join(format!("{name}-opening.png")))?;
        run.note(format!("{name}: fine {:?}", sink.fine_stats()));
    }
    for (label, amounts) in [("none", [0.0, 0.0]), ("magenta-half", [0.5, 0.0]), ("magenta-full", [1.0, 0.0]), ("amber-half", [0.0, 0.5]), ("amber-full", [0.0, 1.0]), ("mix-full", [1.0, 1.0])] {
        sink.set_fine_pigment_override(Some(amounts));
        t = still(&mut sink, &f, &ticks, &mut last, film0, fly.0, t, &camera(fly_at, 3.0, size), size, &dir.join(format!("pigment-{label}.png")))?;
    }
    sink.set_fine_pigment_override(None);
    t = still(&mut sink, &f, &ticks, &mut last, film0, fly.0, t, &camera(fly_at, 6.0, size), size, &dir.join("hovering.png"))?;
    if let Some((k, id)) = sip {
        let p = unwrap(&f, at(k, id), f.flower);
        let a = ticks[k].iter().find(|a| a.id == id).context("the sipper")?;
        run.note(format!("sipping body {id} at tick {k}: pigment {:?}, state {:?}", a.pigment, a.state));
        still(&mut sink, &f, &ticks, &mut last, film0, k, t, &camera(p, 6.0, size), size, &dir.join("sipping.png"))?;
    } else {
        run.note("no bellwing sipped in the pool: no sipping still");
    }
    Ok(())
}

fn film(cfg: &VoxelConfig, run: &mut Run, gain: f64, smoke: bool) -> Result<()> {
    let mut f = fixture(cfg, gain, run)?;
    record(&mut f, if smoke { 20 } else { (10.0 * HZ) as usize });
    let pool = record(&mut f, if smoke { 60 } else { (120.0 * HZ) as usize });
    let film_s = if smoke { 1.0 } else { 14.0 };
    let n = (film_s * HZ) as usize;
    // The body and window with the largest magenta rise over a sip, starting a quarter of the
    // film before its first sipping tick in the window.
    let mut best: Option<(usize, u64, f32)> = None;
    for &id in &f.bellwings {
        let m = |k: usize| pool[k].iter().find(|a| a.id == id).map(|a| a.pigment[0]);
        for k in (0..pool.len().saturating_sub(n)).step_by(10) {
            let (Some(a), Some(b)) = (m(k), m(k + n - 1)) else { continue };
            if best.is_none_or(|x| b - a > x.2) {
                best = Some((k, id, b - a));
            }
        }
    }
    let (k0, hero, rise) = best.context("no bellwing")?;
    let first_sip = (k0..k0 + n).find(|&k| pool[k].iter().any(|a| a.id == hero && eating(a))).unwrap_or(k0);
    let k0 = first_sip.saturating_sub(n / 4).min(pool.len() - n);
    run.note(format!("film: body {hero}, ticks {k0}..{}, magenta rise {rise:.2}, gain x{gain}", k0 + n));
    let ticks: Vec<Vec<Animal>> = pool[k0..k0 + n + 1].to_vec();
    let mut sink = new_sink(cfg, &f)?;
    stage(&mut sink, &f, &ticks[0], 1000)?;
    warm(&mut sink, &f, &ticks, run)?;
    let size = if smoke { (320, 180) } else { (1920, 1080) };
    let path = run.out.join("bellwing-move.mkv");
    let mut pipe = Pipe::new(&path, size)?;
    let film0 = Instant::now();
    let mut last = None;
    let start = body_at(&f, &ticks[0], hero).unwrap_or(f.flower);
    let mut focus = unwrap(&f, start, f.flower);
    let frames = (film_s * f64::from(FPS)) as u32;
    let mut notes = Vec::new();
    for i in 0..frames {
        let t = f64::from(i) / f64::from(FPS);
        let k = ((t * HZ).floor() as usize).min(ticks.len() - 2);
        let a = body_at(&f, &ticks[k], hero).unwrap_or(focus);
        let b = body_at(&f, &ticks[k + 1], hero).unwrap_or(a);
        let w = (t * HZ).fract() as f32;
        let p = unwrap(&f, std::array::from_fn(|j| a[j] + (b[j] - a[j]) * w), focus);
        // A camera that eases after the body (a quarter second).
        let e = 1.0 - (-1.0 / (0.25 * FPS as f32)).exp();
        focus = std::array::from_fn(|j| focus[j] + (p[j] - focus[j]) * e);
        let fr = frame(&mut sink, &f, &ticks, &mut last, film0, k, t, &camera(focus, 5.0, size), size, free_cam::app_look())?;
        pipe.put(&fr.rgba)?;
        if i % 60 == 0 {
            let body = ticks[k].iter().find(|x| x.id == hero);
            notes.push(format!("{t:.0}s {:?} {}", body.map(|x| x.pigment), body.map_or("", |x| if eating(x) { "sipping" } else { "" })));
        }
    }
    pipe.finish()?;
    run.note(format!("film written ({frames} frames); pigment by second: {}", notes.join("; ")));
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let usage = "bellwing_look_capture sheet|film|smoke OUT --config TOML [--root DIR] [--bellwing-rig DIR] [--size WxHxD] [--gain G]";
    let mode = argv.first().context(usage)?.clone();
    let out = PathBuf::from(argv.get(1).context(usage)?);
    let flag = |k: &str| argv.iter().position(|x| x == k).and_then(|i| argv.get(i + 1)).cloned();
    std::fs::create_dir_all(&out)?;
    let mut run = Run { out: out.clone(), log: String::new(), t0: Instant::now() };
    let config = PathBuf::from(flag("--config").context(usage)?);
    let text = std::fs::read_to_string(&config).with_context(|| config.display().to_string())?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse::<toml::Table>()?).try_into()?;
    if let Some(s) = flag("--size") {
        let d: Vec<u32> = s.split('x').map(str::parse).collect::<Result<_, _>>()?;
        ensure!(d.len() == 3, "{usage}");
        (cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth) = (d[0], d[1], d[2]);
    } else {
        (cfg.sim.world.width, cfg.sim.world.depth) = (160, 160);
    }
    let root = PathBuf::from(flag("--root").unwrap_or_else(|| "/home/wrysk/wryskware/cubarium".into()));
    let rooted = |p: &Path| if p.is_relative() { root.join(p) } else { p.to_path_buf() };
    // The app's defaults: models, lit, the fine pass on at its normal detail.
    cfg.figures.plants = PlantDraw::Models;
    cfg.lighting = Lighting::Lit;
    cfg.render.fine.enabled = true;
    cfg.render.fine.models_dir = rooted(&cfg.render.fine.models_dir);
    cfg.models_dir = rooted(&cfg.models_dir);
    cfg.textures_dir = rooted(&cfg.textures_dir);
    let mut rigs = cfg.render.fine.rig_entries();
    for r in rigs.values_mut() {
        r.dir = rooted(&r.dir);
    }
    // The bellwing's rig where it was built (`--bellwing-rig DIR`; default under the root).
    if let (Some(dir), Some(r)) = (flag("--bellwing-rig"), rigs.get_mut("bellwing")) {
        r.dir = PathBuf::from(dir);
    }
    cfg.render.fine.rigs = rigs;
    cfg.render.fine.rig_dir = None;
    cfg.render.fine.rig_per_world = None;
    run.note(format!("{mode}: config {}, world {}x{}x{}, root {}", config.display(), cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth, root.display()));
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let gain: f64 = flag("--gain").map_or(Ok(400.0), |s| s.parse())?;
    match mode.as_str() {
        "sheet" => sheet(&cfg, &mut run, false)?,
        "film" => film(&cfg, &mut run, gain, false)?,
        "smoke" => {
            sheet(&cfg, &mut run, true)?;
            film(&cfg, &mut run, gain, true)?;
        }
        _ => anyhow::bail!("{usage}"),
    }
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    Ok(())
}
