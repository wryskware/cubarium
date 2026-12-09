//! VEILHOUND-FINE (2026-12-06): the Veilhound's new fine rig in the app's fine pass, headless
//! (never a window). Built with `--features rtx`.
//!
//! ```text
//! veilhound_fine_capture stills|film|smoke OUT --config TOML --arm new|today [--root DIR] [--size WxHxD] [--film walk|upright|transitions] [--heading RAD] [--pitch DEG] [--yaw DEG] [--across N] [--lift N] [--states a,b]
//! ```
//!
//! The fixture: the config's world founded small (160 x 160 unless `--size`, seed 53, 11:00),
//! one adult Veilhound introduced on the flattest dry patch nearest the middle, the sim not
//! stepped. Each picture stages that world with the hound alone given a state by hand (the
//! renderer reads the sim's bodies; nothing is simulated): resting, walking (0.5 m/s), running
//! (1.4 m/s, the sim's cruise), eating (`Cropping`), asleep (`Asleep`) and upright (holding the
//! hunt's `stalk`), VEILHOUND-CLIPS: calling its pack (still, its intent record holding a
//! `regroup_howl` for its first quarter second, a decision sample's length), young (no age)
//! or old (0.9 of its lifespan). Moving, it goes along its
//! heading over the ground. The camera is the app's free camera (perspective, 35 degrees of
//! view) at the game's 45-degree pitch following the hound, in the app's default look
//! ([`free_cam::app_look`]).
//!
//! - `--arm new`: the app's default rigs (the Veilhound's fine rig on); `--arm today`: the same
//!   without the Veilhound's entry (its coarse model, as the app drew it before).
//! - `stills OUT`: per state (and age, for `new`) a close picture (32 voxels across) after 1.5 s
//!   of the state and a play-distance one (64 across) half a second on: `OUT/stills/*.png` and
//!   `OUT/panels.txt` for `art/gen/tools/veilhound_fine_sheet.py`.
//! - `film OUT --film walk`: 10 s real time (`OUT/<arm>-walk.mkv`, lossless): rest 2 s, walk 3 s,
//!   run 3 s, rest 2 s. `--film upright`: rest 2 s, upright 4 s, rest 2 s. VEILHOUND-CLIPS'
//!   `--film transitions`: rest 2 s, asleep 4 s, rest 3 s, upright 4 s, rest 2.5 s, calling
//!   3.5 s, rest 1.5 s (the leads, the settle and the howl play from those changes); with
//!   `--keys T,T,..` the new arm also writes a still at each film second T (`OUT/keys/`).
//! - `all OUT`: both arms' stills and both films, in one process.
//! - `smoke OUT`: one still and a second of film at 320 x 180.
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
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreView};
use cubarium_voxel::World;
use cubarium_voxel_fauna::{Animal, Command as FaunaCommand, FaunaView, Founder, StartingStores, State};
use cubarium_voxel_flora::FloraView;
use cubarium_voxel_sim::Sim;

const FPS: u32 = 60;
const HZ: f64 = cubarium_voxel::TICK_HZ as f64;
/// The camera: the game's 45-degree pitch unless `--pitch DEG` (VEILHOUND-FEET: near 0 for a
/// low side view), yaw 25 degrees unless `--yaw DEG`; voxels across the close picture
/// (`--across N`, default 32) and the play-distance one (64), and how far above the hound's
/// anchor it aims (`--lift N`, default 3.5, about half its height).
struct Cam {
    pitch: f32,
    yaw: f32,
    close: f32,
    lift: f32,
}
static STATES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
/// VEILHOUND-CLIPS: `--keys T,T,..`, the film seconds the new arm writes stills at.
static KEYS: std::sync::OnceLock<Vec<f64>> = std::sync::OnceLock::new();
static CAM: std::sync::OnceLock<Cam> = std::sync::OnceLock::new();
fn cam() -> &'static Cam {
    CAM.get_or_init(|| Cam { pitch: 45.0, yaw: 25.0, close: 32.0, lift: 3.5 })
}
const PLAY: f32 = 64.0;
/// Half the side of the flat patch the hound is put on, voxels.
const PATCH: i64 = 5;

struct Run {
    out: PathBuf,
    log: String,
    t0: Instant,
    /// The next tick staged: every play stages later ticks than the last.
    tick: u64,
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

struct Fixture {
    sim: Sim,
    hound: u64,
    base: Vec<Animal>,
}

fn dry(world: &World, x: i64, z: u32) -> Option<u32> {
    let v = world.view();
    let y = v.surface_y(x, z)?;
    (y + 2 < world.config().height && v.free_at(x, y + 1, z) <= 0.0).then_some(y)
}

/// The flattest dry patch nearest the middle: every column within `PATCH` dry and within one
/// voxel of the centre's ground.
fn patch(world: &World) -> Option<[i64; 2]> {
    let c = world.config();
    let (w, d) = (i64::from(c.width), i64::from(c.depth));
    for r in (0..(w.min(d) / 2 - PATCH - 2)).step_by(2) {
        for dz in (-r..=r).step_by(2) {
            for dx in (-r..=r).step_by(2) {
                if dx.abs() != r && dz.abs() != r {
                    continue;
                }
                let (cx, cz) = (w / 2 + dx, d / 2 + dz);
                let Some(g) = dry(world, cx, cz as u32) else { continue };
                let flat = (-PATCH..=PATCH).all(|oz| (-PATCH..=PATCH).all(|ox| dry(world, (cx + ox).rem_euclid(w), (cz + oz).rem_euclid(d) as u32).is_some_and(|y| y.abs_diff(g) <= 1)));
                if flat {
                    return Some([cx, cz]);
                }
            }
        }
    }
    None
}

fn fixture(cfg: &VoxelConfig, heading: f64, run: &mut Run) -> Result<Fixture> {
    let mut params = cfg.sim.clone();
    params.world.day.start_hour = 11.0;
    let t = Instant::now();
    let prepared = cubarium_session::prepare_new(&params, &cubarium_session::WorldSpec { seed: Some(53), ..Default::default() })?;
    let (world, flora, mut fauna) = (prepared.world, prepared.flora, prepared.fauna);
    let c = world.config().clone();
    let at = patch(&world).context("no flat dry patch")?;
    let before: std::collections::HashSet<u64> = fauna.view().animals.iter().map(|a| a.id).collect();
    ensure!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: at[0], z: at[1] as u32, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: heading }), "the Veilhound was refused");
    let hound = fauna.view().animals.iter().map(|a| a.id).find(|id| !before.contains(id)).context("no new body")?;
    let base = fauna.view().animals.to_vec();
    let others = base.iter().filter(|a| a.founder == Some(Founder::Chorister)).count() - 1;
    run.note(format!("world {}x{}x{} (seed 53) founded in {:.1} s; the Veilhound {hound} at ({}, {}); {others} other Veilhounds", c.width, c.height, c.depth, t.elapsed().as_secs_f64(), at[0], at[1]));
    let sim = Sim::ambient(world, flora, fauna, params.sim_config());
    Ok(Fixture { sim, hound, base })
}

/// What the hound does in a stretch of a scenario.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Doing {
    Rest,
    Walk,
    Run,
    Eat,
    Asleep,
    Upright,
    /// VEILHOUND-CLIPS: still, calling its pack at the stretch's start.
    Howl,
}

impl Doing {
    fn name(self) -> &'static str {
        match self {
            Doing::Rest => "rest",
            Doing::Walk => "walk",
            Doing::Run => "run",
            Doing::Eat => "eating",
            Doing::Asleep => "asleep",
            Doing::Upright => "upright",
            Doing::Howl => "calling",
        }
    }
    fn speed(self) -> f64 {
        match self {
            Doing::Walk => 0.5,
            Doing::Run => 1.4,
            _ => 0.0,
        }
    }
}

/// The world's ticks for `segments` (what it does, seconds), the hound `old` or young: every
/// other body as founded, the hound given the state and moved along its heading.
fn ticks(f: &Fixture, segments: &[(Doing, f64)], old: bool) -> Vec<Vec<Animal>> {
    let c = f.sim.world().config();
    let v = c.voxel_m;
    let (w, d) = (f64::from(c.width) * v, f64::from(c.depth) * v);
    let start = *f.base.iter().find(|a| a.id == f.hound).expect("the hound");
    let (fx, fz) = start.pose.forward();
    let wv = f.sim.world().view();
    let ground0 = wv.surface_y((start.pose.x / v).floor() as i64, (start.pose.z / v).floor() as u32).unwrap_or(0);
    let lift = start.pose.y_m - f64::from(ground0) * v;
    let stalk = cubarium_voxel_fauna::intent::menu_of(Founder::Chorister).index("stalk").unwrap_or(0) as u8;
    let total: f64 = segments.iter().map(|s| s.1).sum();
    let n = (total * HZ).ceil() as usize + 2;
    let mut dist = 0.0;
    // VEILHOUND-CLIPS: where each stretch begins (seconds), for a call at a stretch's start.
    let begins: Vec<f64> = segments.iter().scan(0.0, |acc, s| {
        let at = *acc;
        *acc += s.1;
        Some(at)
    }).collect();
    let regroup = cubarium_voxel_fauna::calls::kinds_of(Founder::Chorister).iter().position(|k| *k == "regroup_howl").map_or(0, |k| k as u8 + 1);
    (0..n)
        .map(|k| {
            let t = k as f64 / HZ;
            let mut acc = 0.0;
            let at = segments.iter().position(|s| {
                acc += s.1;
                t < acc
            }).unwrap_or(segments.len() - 1);
            let doing = segments[at].0;
            if k > 0 {
                dist += doing.speed() / HZ;
            }
            let mut animals = f.base.clone();
            let a = animals.iter_mut().find(|a| a.id == f.hound).unwrap();
            a.pose.x = (start.pose.x + fx * dist).rem_euclid(w);
            a.pose.z = (start.pose.z + fz * dist).rem_euclid(d);
            let g = wv.surface_y((a.pose.x / v).floor() as i64, (a.pose.z / v).floor() as u32).unwrap_or(ground0);
            a.pose.y_m = f64::from(g) * v + lift;
            a.speed_m_s = doing.speed();
            a.strike = None;
            a.alert_ticks = 0;
            a.founder_state.held.feed = 0.0;
            a.rest = None;
            a.state = match doing {
                Doing::Walk | Doing::Run => State::Walking,
                Doing::Eat => State::Cropping,
                Doing::Asleep => State::Asleep,
                Doing::Rest | Doing::Upright | Doing::Howl => State::Resting,
            };
            if doing == Doing::Asleep {
                a.rest = Some(cubarium_voxel_fauna::Rest::Sleep);
            }
            a.intent.held = if doing == Doing::Upright { stalk } else { 0 };
            // The call: its record's executed call for a decision sample's length (the sim's
            // 0.25 s controller period); `stage` dates the sample at the tick it stages.
            a.intent.executed.call = if doing == Doing::Howl && t - begins[at] < 0.25 { regroup } else { 0 };
            (a.age_ticks, a.lifespan_ticks, a.arrival_age_ticks) = if old { (900_000, 1_000_000, 0) } else { (0, 1_000_000, 0) };
            animals
        })
        .collect()
}

fn hound_at(f: &Fixture, animals: &[Animal]) -> [f32; 3] {
    let v = f.sim.world().config().voxel_m;
    let a = animals.iter().find(|a| a.id == f.hound).expect("the hound");
    [(a.pose.x / v) as f32, (a.pose.y_m / v) as f32 + cam().lift, (a.pose.z / v) as f32]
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
    // VEILHOUND-CLIPS: a body's call is of the sample at the tick staged.
    let dated: Vec<Animal>;
    let animals = if animals.iter().any(|a| a.intent.executed.call != 0) {
        dated = animals.iter().map(|a| {
            let mut a = *a;
            if a.intent.executed.call != 0 {
                a.intent.sample_tick = tick;
            }
            a
        }).collect();
        &dated[..]
    } else {
        animals
    };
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

/// Plays `ticks` from presenter time `*t` for `seconds`, the camera following the hound
/// (`across` voxels), calling `each` with every frame; the tick base `tick0` keeps ticks
/// increasing across plays.
#[allow(clippy::too_many_arguments)]
fn play<T: SinkTarget>(
    sink: &mut VoxelGpuSink<T>, f: &Fixture, ticks: &[Vec<Animal>], from_s: f64, seconds: f64, across: f32, size: (u32, u32), film0: Instant, clock: &mut (f64, u64, Option<u64>), mut each: impl FnMut(&free_cam::FreeFrame) -> Result<()>,
) -> Result<free_cam::FreeFrame> {
    let frames = (seconds * f64::from(FPS)).round().max(1.0) as usize;
    let mut last = None;
    for i in 0..frames {
        let local = from_s + i as f64 / f64::from(FPS);
        let k = ((local * HZ).floor() as usize).min(ticks.len() - 2);
        let w = (local * HZ).fract() as f32;
        let tick = clock.1 + k as u64;
        let mut upload = false;
        if clock.2 != Some(tick) {
            stage(sink, f, &ticks[k], tick)?;
            clock.2 = Some(tick);
            upload = true;
        }
        clock.0 += 1.0 / f64::from(FPS);
        sink.set_presenter_clock(Some(film0 + Duration::from_secs_f64(clock.0)));
        sink.set_clock(tick, f64::from(w));
        let (a, b) = (hound_at(f, &ticks[k]), hound_at(f, &ticks[k + 1]));
        let focus: [f32; 3] = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * w);
        let view: CoreView = CoreCamera::framing(focus, cam().yaw, cam().pitch, free_cam::FOV_Y_DEG, across, size).view(size);
        let fr = sink.free_frame(&view, free_cam::app_look(), size, upload)?;
        each(&fr)?;
        last = Some(fr);
    }
    last.context("no frame")
}

fn warm<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, f: &Fixture, run: &mut Run) -> Result<()> {
    let tiny = (160u32, 90u32);
    let at = hound_at(f, &f.base);
    let view = CoreCamera::framing(at, cam().yaw, cam().pitch, free_cam::FOV_Y_DEG, 40.0, tiny).view(tiny);
    stage(sink, f, &f.base, run.tick)?;
    run.tick += 10;
    let t = Instant::now();
    for i in 0..400 {
        sink.free_frame(&view, free_cam::app_look(), tiny, i == 0)?;
        if sink.free_core_state().is_some_and(|s| s.0) && i >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    run.note(format!("warm in {:.1} s; fine {:?}", t.elapsed().as_secs_f64(), sink.fine_stats()));
    Ok(())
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

/// The level the fine pass drew the hound at (`None`: not drawn fine).
fn hound_level<T: SinkTarget>(sink: &VoxelGpuSink<T>, f: &Fixture) -> Option<u8> {
    sink.free_fine_picks().iter().find(|p| p.key == f.hound).map(|p| p.level)
}

fn set_arm<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, cfg: &VoxelConfig, arm: &str) -> Result<()> {
    let mut rigs = cfg.render.fine.rigs.clone();
    if arm == "today" {
        rigs.remove("chorister");
    } else {
        ensure!(rigs.contains_key("chorister"), "the config has no Veilhound rig entry");
    }
    sink.set_fine_rigs(rigs)
}

fn stills(cfg: &VoxelConfig, arm: &str, heading: f64, run: &mut Run, smoke: bool) -> Result<()> {
    let f = fixture(cfg, heading, run)?;
    let mut sink = new_sink(cfg, &f)?;
    set_arm(&mut sink, cfg, arm)?;
    warm(&mut sink, &f, run)?;
    let mut panels = String::new();
    stills_on(&mut sink, &f, arm, run, smoke, &mut panels)?;
    std::fs::write(run.out.join("panels.txt"), panels)?;
    Ok(())
}

/// `stills` on a sink already warm with `arm`'s rigs, the panels appended to `panels`.
fn stills_on<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, f: &Fixture, arm: &str, run: &mut Run, smoke: bool, panels: &mut String) -> Result<()> {
    let size = if smoke { (320, 180) } else { (640, 360) };
    let dir = run.out.join("stills");
    std::fs::create_dir_all(&dir)?;
    let film0 = Instant::now();
    let mut clock = (0.0, run.tick, None);
    let mut states = if smoke { vec![Doing::Walk] } else { vec![Doing::Rest, Doing::Walk, Doing::Run, Doing::Eat, Doing::Asleep, Doing::Upright] };
    if let Some(only) = STATES.get() {
        states.retain(|d| only.iter().any(|o| o == d.name()));
    }
    let ages: &[bool] = if arm == "new" && !smoke { &[false, true] } else { &[false] };
    for &old in ages {
        for &doing in &states {
            let ticks = ticks(f, &[(doing, 2.5)], old);
            let age = if old { "old" } else { "young" };
            let close = play(sink, f, &ticks, 0.0, 1.5, cam().close, size, film0, &mut clock, |_| Ok(()))?;
            let lc = hound_level(sink, f);
            let far = play(sink, f, &ticks, 1.5, 0.5, PLAY, size, film0, &mut clock, |_| Ok(()))?;
            let lf = hound_level(sink, f);
            clock.1 += ticks.len() as u64 + 10;
            for (dist, fr) in [("close", &close), ("play", &far)] {
                let name = format!("{arm}-{age}-{}-{dist}.png", doing.name());
                cubarium_gpu::target::write_png(&dir.join(&name), size.0, size.1, &fr.rgba)?;
                let col = match (arm, old) {
                    ("today", _) => "today's coarse model",
                    (_, false) => "new, young",
                    (_, true) => "new, old (mane)",
                };
                panels.push_str(&format!("{name}\t{dist}\t{}\t{col}\n", doing.name()));
            }
            run.note(format!("{arm} {age} {}: fine level close {lc:?}, play {lf:?}", doing.name()));
        }
    }
    run.tick = clock.1 + 100;
    run.note(format!("fine {:?}", sink.fine_stats()));
    Ok(())
}

fn film(cfg: &VoxelConfig, arm: &str, which: &str, heading: f64, run: &mut Run, smoke: bool) -> Result<()> {
    let f = fixture(cfg, heading, run)?;
    let mut sink = new_sink(cfg, &f)?;
    set_arm(&mut sink, cfg, arm)?;
    warm(&mut sink, &f, run)?;
    film_on(&mut sink, &f, arm, which, run, smoke)
}

/// `film` on a sink already warm with `arm`'s rigs.
fn film_on<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, f: &Fixture, arm: &str, which: &str, run: &mut Run, smoke: bool) -> Result<()> {
    let size = if smoke { (320, 180) } else { (960, 540) };
    let segments: Vec<(Doing, f64)> = match which {
        "walk" => vec![(Doing::Rest, 2.0), (Doing::Walk, 3.0), (Doing::Run, 3.0), (Doing::Rest, 2.0)],
        "upright" => vec![(Doing::Rest, 2.0), (Doing::Upright, 4.0), (Doing::Rest, 2.0)],
        "transitions" => vec![(Doing::Rest, 2.0), (Doing::Asleep, 4.0), (Doing::Rest, 3.0), (Doing::Upright, 4.0), (Doing::Rest, 2.5), (Doing::Howl, 3.5), (Doing::Rest, 1.5)],
        _ => anyhow::bail!("--film walk|upright|transitions"),
    };
    let seconds: f64 = if smoke { 1.0 } else { segments.iter().map(|s| s.1).sum() };
    let ticks = ticks(f, &segments, false);
    let path = run.out.join(format!("{arm}-{which}.mkv"));
    let mut pipe = Pipe::new(&path, size)?;
    let mut clock = (0.0, run.tick, None);
    let mut n = 0usize;
    // A second of the first state before the film, so the pass and the pose have settled.
    play(sink, f, &ticks, 0.0, 1.0, cam().close, size, Instant::now(), &mut clock, |_| Ok(()))?;
    clock.1 += ticks.len() as u64 + 10;
    let film0 = Instant::now();
    // VEILHOUND-CLIPS: the key frames (film seconds) the new arm writes as stills.
    let keys: Vec<usize> = if arm == "new" { KEYS.get().map_or(Vec::new(), |k| k.iter().map(|t| (t * f64::from(FPS)).round() as usize).collect()) } else { Vec::new() };
    let key_dir = run.out.join("keys");
    if !keys.is_empty() {
        std::fs::create_dir_all(&key_dir)?;
    }
    play(sink, f, &ticks, 0.0, seconds, cam().close, size, film0, &mut clock, |fr| {
        if keys.contains(&n) {
            cubarium_gpu::target::write_png(&key_dir.join(format!("{which}-{:05.2}.png", n as f64 / f64::from(FPS))), size.0, size.1, &fr.rgba)?;
        }
        n += 1;
        pipe.put(&fr.rgba)
    })?;
    let level = hound_level(sink, f);
    run.tick = clock.1 + ticks.len() as u64 + 100;
    pipe.finish()?;
    run.note(format!("{arm} {which}: {n} frames to {}; fine level at the end {level:?}", path.display()));
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let usage = "veilhound_fine_capture stills|film|all|smoke OUT --config TOML [--arm new|today] [--root DIR] [--size WxHxD] [--film walk|upright|transitions] [--keys T,T] [--heading RAD] [--pitch DEG] [--yaw DEG] [--across N] [--lift N] [--states a,b]";
    let mode = argv.first().context(usage)?.clone();
    let out = PathBuf::from(argv.get(1).context(usage)?);
    let flag = |k: &str| argv.iter().position(|x| x == k).and_then(|i| argv.get(i + 1)).cloned();
    std::fs::create_dir_all(&out)?;
    let mut run = Run { out: out.clone(), log: String::new(), t0: Instant::now(), tick: 1000 };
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
    let arm = flag("--arm").unwrap_or_else(|| "new".into());
    ensure!(arm == "new" || arm == "today", "{usage}");
    let heading: f64 = flag("--heading").map_or(Ok(2.0), |s| s.parse())?;
    let num = |k: &str, d: f32| -> Result<f32> { Ok(flag(k).map_or(Ok(d), |s| s.parse())?) };
    let _ = CAM.set(Cam { pitch: num("--pitch", 45.0)?, yaw: num("--yaw", 25.0)?, close: num("--across", 32.0)?, lift: num("--lift", 3.5)? });
    // `--states rest,walk,...`: only those states' stills (default every state).
    if let Some(s) = flag("--states") {
        let _ = STATES.set(s.split(',').map(str::to_owned).collect());
    }
    if let Some(s) = flag("--keys") {
        let _ = KEYS.set(s.split(',').map(str::parse).collect::<Result<_, _>>()?);
    }
    // The rig folders' paths are relative to a checkout (the tracked `assets/` folders):
    // `--root` (default the main checkout) roots them, as the other capture examples do.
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
        for st in &mut r.age_stages {
            st.dir = rooted(&st.dir);
        }
    }
    cfg.render.fine.rigs = rigs;
    cfg.render.fine.rig_dir = None;
    cfg.render.fine.rig_per_world = None;
    run.note(format!("{mode} {arm}: config {}, world {}x{}x{}, root {}, Veilhound entry {:?}", config.display(), cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth, root.display(), cfg.render.fine.rigs.get("chorister")));
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    match mode.as_str() {
        "stills" => stills(&cfg, &arm, heading, &mut run, false)?,
        "film" => film(&cfg, &arm, &flag("--film").context(usage)?, heading, &mut run, false)?,
        // Every still and film of both arms in one process (one world, one sink).
        "all" => {
            let f = fixture(&cfg, heading, &mut run)?;
            let mut sink = new_sink(&cfg, &f)?;
            let mut panels = String::new();
            for arm in ["new", "today"] {
                set_arm(&mut sink, &cfg, arm)?;
                warm(&mut sink, &f, &mut run)?;
                stills_on(&mut sink, &f, arm, &mut run, false, &mut panels)?;
                for which in ["walk", "upright"] {
                    film_on(&mut sink, &f, arm, which, &mut run, false)?;
                }
            }
            std::fs::write(run.out.join("panels.txt"), panels)?;
        }
        "smoke" => {
            stills(&cfg, &arm, heading, &mut run, true)?;
            film(&cfg, &arm, "walk", heading, &mut run, true)?;
        }
        _ => anyhow::bail!("{usage}"),
    }
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    Ok(())
}
