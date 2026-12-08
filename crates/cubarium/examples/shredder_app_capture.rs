//! SHREDDER-APP (2026-11-27): the app's fine pass with **a fine rig per species**, the
//! frondgrazer and the littershredder, on a small founded fixture, headless (never a window).
//! Built with `--features rtx` (the app's hardware sun where the device has ray queries).
//!
//! ```text
//! shredder_app_capture speeds|film|close|cost|smoke|size|poses|rig-compare|taa-walk|taa-rain|saved-walk OUT --config TOML [--root DIR] [--save DIR --cameras JSON] [--size WxHxD] [--shredders N] [--species S --count N --name NAME --warm S --pool S --before-models DIR --fine-off --models DIR]
//! ```
//!
//! The fixture: the config's world founded at a small size (seed 53, 11:00), the flattest dry
//! patch near the middle carpeted with litter, `N` (48) adult littershredders, hungry, put on it
//! at random and two adult frondgrazers beside them for scale. The littershredders are awake by
//! day here (the fixture sets their activity to `always`: their leaning keeps them in by day);
//! nothing else is scripted: the real sim moves them, a warm-up first, then the recorded ticks.
//!
//! - `speeds OUT` (CPU): 60 s of the sim; the littershredders' ground speeds by state
//!   (`speeds.txt`): what the walk clip's rate mapping must cover.
//! - `film OUT`: 10 s, 1920 x 1080 a side, fine off beside fine on (`shredders-off-vs-on.mp4`).
//! - `close OUT`: 10 s on one littershredder, the camera dollying out from 2 to 70 world voxels
//!   across (the fine levels stepping down to the world voxel), fine off beside fine on
//!   (`shredder-close-levels.mp4`).
//! - `cost OUT`: 3840 x 2160 one-pass GPU ms (median of 9 after 60) and device MiB for fine
//!   off, frondgrazers' rig alone, and both rigs, at two framings of the herd (`cost.txt`).
//! - `smoke OUT`: `film` and `cost` at 160 x 90, a few frames.
//! - `size OUT --species littershredder|frondgrazer --count N --name NAME --before-models DIR
//!   [--fine-off]` (SHREDDER-SIZE-PICS, SIZE-TRUE 2026-11-30): `N` bodies of the species alone
//!   on the patch; after `--warm` (20) s, the `--pool` (90) s of the sim searched for the 14 s
//!   with the most bodies walking and cropping; one dolly out from about 1.5 body lengths to
//!   640 world voxels across over 12 s, from the body nearest the group's middle to the
//!   group's middle, held 2 s, drawn as before SIZE-TRUE (left: the coarse models in DIR, the
//!   rigs' chains rounded up) and now (right) (`NAME.mp4`), and `NAME-sheet.png`: four moments
//!   of it, before above now (`--fine-off`: the coarse figures alone, near and far).
//! - `poses OUT --name NAME [--models DIR]` (SIZE-OPTIONS 2026-11-30): one adult frondgrazer,
//!   fine off (the coarse figure, the far level of detail), followed close: 4 s of it walking,
//!   then hunkered, up, asleep and awake (`poses_film`); `NAME.mkv` for the caller to set side
//!   by side (`art/gen/runs/size-true-2026-11-30/options-films.sh`).
//! - `rig-compare OUT --species S --name NAME --before-rig DIR [--before-per-world N]
//!   [--before-levels N] [--span S]` (FINE-SIZE 2026-12-07): one body of the species standing
//!   and walking, drawn with the rig in DIR (before) and the shipped entry (after), the same
//!   ticks and poses, at the closest zoom on the body's middle and cropped to the body's box,
//!   the game's 45-degree pitch, four samples a pixel; the pictures for a sheet and the
//!   device's bytes by label per arm ([`rig_compare`]).
//!
//! Films: x264 yuv444p crf 12, 60 fps, a header band over each side with its label.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{Offscreen, OffscreenOptions, SinkTarget, VoxelGpuSink};
use cubarium::voxel::figure::PlantDraw;
use cubarium::voxel::project::Projection;
use cubarium::voxel::{FineRig, Lighting, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreTimes, CoreView};
use cubarium_voxel::World;
use cubarium_voxel_fauna::{Activity, Animal, Command as FaunaCommand, FaunaView, Founder, StartingStores, State};
use cubarium_voxel_flora::{Deposit, DepositKind, FloraView, Site};
use cubarium_voxel_sim::Sim;

const FPS: u32 = 60;
const HZ: f64 = cubarium_voxel::TICK_HZ as f64;
const YAW: f32 = 25.0;
const PITCH: f32 = 34.0;
const FONT: &str = "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf";
const BAND: u32 = 72;
/// The patch's half width (world voxels) the herd and the litter are put on.
const PATCH: i64 = 9;
const WARM_S: f64 = 8.0;
/// The films' warm-up: long enough that the first drifts are cropped out and bodies walk on.
const FILM_WARM_S: f64 = 240.0;
const FILM_S: f64 = 10.0;

struct Run {
    out: PathBuf,
    log: String,
    t0: Instant,
    log_name: String,
}

impl Run {
    fn note(&mut self, s: impl AsRef<str>) {
        let line = format!("[{:7.1} s] {}", self.t0.elapsed().as_secs_f64(), s.as_ref());
        eprintln!("{line}");
        self.log.push_str(&line);
        self.log.push('\n');
        let _ = std::fs::write(self.out.join(&self.log_name), &self.log);
    }
}

struct Fixture {
    sim: Sim,
    centre: [f64; 2],
    ground: u32,
    shredders: Vec<u64>,
    grazers: Vec<u64>,
    /// The bodies the films follow: the littershredders, or the frondgrazers where there are
    /// none (SHREDDER-SIZE-PICS' frondgrazer film).
    subjects: Vec<u64>,
}

struct Rng(u64);
impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn dry(world: &World, x: i64, z: u32) -> Option<u32> {
    let v = world.view();
    let y = v.surface_y(x, z)?;
    (y + 2 < world.config().height && v.free_at(x, y + 1, z) <= 0.0).then_some(y)
}

/// The flattest dry patch nearest the middle: every column within `PATCH` dry and within one
/// voxel of the centre's ground.
fn patch(world: &World) -> Option<([f64; 2], u32)> {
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
                let flat = (-PATCH..=PATCH).all(|oz| {
                    (-PATCH..=PATCH).all(|ox| {
                        dry(world, (cx + ox).rem_euclid(w), (cz + oz).rem_euclid(d) as u32).is_some_and(|y| y.abs_diff(g) <= 1)
                    })
                });
                if flat {
                    return Some(([cx as f64 + 0.5, cz as f64 + 0.5], g));
                }
            }
        }
    }
    None
}

fn fixture(cfg: &VoxelConfig, n: usize, run: &mut Run) -> Result<Fixture> {
    fixture_of(cfg, n, 2, 4.0, 0.06, run)
}

/// The fixture with `n` littershredders and `grazers` frondgrazers within `grazer_reach` world
/// voxels of the patch's middle, `organic` (kg) of litter on each littered face.
fn fixture_of(cfg: &VoxelConfig, n: usize, grazers: usize, grazer_reach: f64, organic: f64, run: &mut Run) -> Result<Fixture> {
    let mut params = cfg.sim.clone();
    params.world.day.start_hour = 11.0;
    // The fixture's one change to the sim: littershredders awake by day.
    let founders = params.fauna.entry("founders").or_insert_with(|| toml::Value::Table(Default::default()));
    let shredder = founders.as_table_mut().context("[fauna.founders]")?.entry("littershredder").or_insert_with(|| toml::Value::Table(Default::default()));
    shredder.as_table_mut().context("[fauna.founders.littershredder]")?.insert("active".into(), toml::Value::String("Always".into()));
    let t = Instant::now();
    let prepared = cubarium_session::prepare_new(&params, &cubarium_session::WorldSpec { seed: Some(53), ..Default::default() })?;
    let (world, mut flora, mut fauna) = (prepared.world, prepared.flora, prepared.fauna);
    let c = world.config().clone();
    run.note(format!("founded {}x{}x{} in {:.1} s", c.width, c.height, c.depth, t.elapsed().as_secs_f64()));
    ensure!(fauna.config().founders[Founder::Blind.index()].active == Activity::Always, "the littershredders are not awake by day");
    let (centre, ground) = patch(&world).context("no flat dry patch")?;
    let (w, d) = (i64::from(c.width), i64::from(c.depth));
    let mut litter = 0;
    let mut rng = Rng(0x5EED_5D2E_DDE2);
    // Litter in drifts: two faces in five, thin enough that a patch is cropped out in a minute
    // or so and the body walks on to the next (the littershredders both crop and walk).
    for oz in -PATCH..=PATCH {
        for ox in -PATCH..=PATCH {
            if rng.unit() > 0.4 {
                continue;
            }
            let x = (centre[0] as i64 + ox).rem_euclid(w);
            let z = (centre[1] as i64 + oz).rem_euclid(d) as u32;
            if let Some(y) = world.view().surface_y(x, z) {
                if flora.deposit(Site { x: x as u32, y, z }, Deposit { kind: DepositKind::Litter, organic, mineral: 0.05 * organic, energy: 2.0 * organic }) {
                    litter += 1;
                }
            }
        }
    }
    let mut put = |fauna: &mut cubarium_voxel_fauna::Fauna, founder: Founder, stores: StartingStores, reach: f64| -> Result<u64> {
        let before: std::collections::HashSet<u64> = fauna.view().animals.iter().map(|a| a.id).collect();
        let x = (centre[0] + (rng.unit() * 2.0 - 1.0) * reach).floor() as i64;
        let z = (centre[1] + (rng.unit() * 2.0 - 1.0) * reach).floor() as i64;
        let heading_rad = rng.unit() * std::f64::consts::TAU;
        ensure!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: x.rem_euclid(w), z: z.rem_euclid(d) as u32, founder, stores, heading_rad }), "{founder:?} refused");
        let id = fauna.view().animals.iter().map(|a| a.id).find(|id| !before.contains(id)).context("no new body")?;
        // Its lineage's controller (the layer's registered recipe), as the session gives one.
        fauna.install_founder_controller(id, founder);
        Ok(id)
    };
    let hungry = StartingStores { body: 1.0, reserve: 0.3 };
    let shredders = (0..n).map(|_| put(&mut fauna, Founder::Blind, hungry, PATCH as f64 - 1.0)).collect::<Result<Vec<_>>>()?;
    let grazers = (0..grazers).map(|_| put(&mut fauna, Founder::Browser, StartingStores::FULL, grazer_reach)).collect::<Result<Vec<_>>>()?;
    run.note(format!("patch at ({:.1}, {:.1}), ground {ground}; litter on {litter} faces; {} littershredders, {} frondgrazers", centre[0], centre[1], shredders.len(), grazers.len()));
    let mut sim = Sim::ambient(world, flora, fauna, params.sim_config());
    sim.world_mut().set_water_every(1);
    let subjects = if shredders.is_empty() { grazers.clone() } else { shredders.clone() };
    Ok(Fixture { sim, centre, ground, shredders, grazers, subjects })
}

/// The sim stepped `ticks`, the animals recorded after each.
fn record(f: &mut Fixture, ticks: usize) -> Vec<Vec<Animal>> {
    (0..ticks).map(|_| {
        f.sim.step();
        f.sim.fauna().view().animals.to_vec()
    }).collect()
}

fn speeds(cfg: &VoxelConfig, run: &mut Run, n: usize, seconds: f64) -> Result<()> {
    let mut f = fixture(cfg, n, run)?;
    let t = Instant::now();
    let warm = record(&mut f, (WARM_S * HZ) as usize);
    let ticks = record(&mut f, (seconds * HZ) as usize);
    run.note(format!("stepped {} ticks in {:.1} s", warm.len() + ticks.len(), t.elapsed().as_secs_f64()));
    let mut census: BTreeMap<String, usize> = BTreeMap::new();
    for animals in warm.iter().chain(&ticks).step_by(20) {
        for a in animals {
            let who = if f.shredders.contains(&a.id) { "fixture shredder".to_string() } else { format!("world {:?}", a.founder) };
            *census.entry(format!("{who} {:?}", a.state)).or_default() += 1;
        }
    }
    run.note(format!("states (body-samples a second): {census:?}"));
    for (k, animals) in warm.iter().chain(&ticks).enumerate().step_by(40).take(12) {
        if let Some(a) = animals.iter().find(|a| a.id == f.shredders[0]) {
            run.note(format!("tick {k}: {:?} eating {} held {:?} speed {:.3} age {} reserve {:.3} pose ({:.2}, {:.2})", a.state, a.eating, a.founder_state.held, a.speed_m_s, a.age_ticks, a.reserve, a.pose.x, a.pose.z));
        }
    }
    let v = f.sim.world().config().voxel_m;
    let (w, d) = (f64::from(f.sim.world().config().width) * v, f64::from(f.sim.world().config().depth) * v);
    let ids: std::collections::HashSet<u64> = f.shredders.iter().copied().collect();
    let mut by_state: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut ground: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    let mut prev: std::collections::HashMap<u64, (f64, f64)> = Default::default();
    // Over each second: how far each body really went (world-wrap aware), and its state then.
    let mut window: std::collections::HashMap<u64, (f64, f64, usize, usize)> = Default::default();
    let mut per_s = Vec::new();
    for (k, animals) in ticks.iter().enumerate() {
        for a in animals.iter().filter(|a| ids.contains(&a.id)) {
            by_state.entry(format!("{:?}", a.state)).or_default().push(a.speed_m_s);
            if let Some(&(px, pz)) = prev.get(&a.id) {
                let wrap = |dd: f64, span: f64| dd - span * (dd / span).round();
                let step = wrap(a.pose.x - px, w).hypot(wrap(a.pose.z - pz, d));
                ground.entry(format!("{:?}", a.state)).or_default().push(step * HZ);
                let e = window.entry(a.id).or_default();
                e.0 += step;
                e.2 += 1;
                if a.state == State::Walking {
                    e.3 += 1;
                }
            }
            prev.insert(a.id, (a.pose.x, a.pose.z));
        }
        if (k + 1) % HZ as usize == 0 {
            for (_, (dist, _, frames, walking)) in window.drain() {
                if frames > 0 && walking * 2 >= frames {
                    per_s.push(dist * HZ / frames as f64);
                }
            }
        }
    }
    let q = |v: &mut Vec<f64>, p: f64| -> f64 {
        if v.is_empty() {
            return f64::NAN;
        }
        v.sort_by(f64::total_cmp);
        v[((v.len() - 1) as f64 * p).round() as usize]
    };
    let total: usize = by_state.values().map(Vec::len).sum();
    let mut text = format!(
        "SHREDDER-APP: the fixture's {} adult littershredders over {seconds} s of the real sim (after {WARM_S} s), voxel {v} m. Speeds m/s.\n\
         state       | share | speed_m_s p10 / p50 / p90 / max | tick-to-tick ground speed p10 / p50 / p90 / max\n",
        f.shredders.len()
    );
    for (state, sp) in &mut by_state {
        let share = sp.len() as f64 / total.max(1) as f64;
        let g = ground.entry(state.clone()).or_default();
        text.push_str(&format!(
            "{state:11} | {share:5.2} | {:.3} / {:.3} / {:.3} / {:.3} | {:.3} / {:.3} / {:.3} / {:.3}\n",
            q(sp, 0.1), q(sp, 0.5), q(sp, 0.9), q(sp, 1.0), q(g, 0.1), q(g, 0.5), q(g, 0.9), q(g, 1.0)
        ));
    }
    text.push_str(&format!(
        "mean ground speed over each second a body was mostly walking ({} body-seconds): p10 {:.3} / p50 {:.3} / p90 {:.3} / max {:.3}\n",
        per_s.len(), q(&mut per_s, 0.1), q(&mut per_s, 0.5), q(&mut per_s, 0.9), q(&mut per_s, 1.0)
    ));
    run.note(&text);
    std::fs::write(run.out.join("speeds.txt"), text)?;
    Ok(())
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

/// One app frame at film time `t` of the recorded ticks.
#[allow(clippy::too_many_arguments)]
fn frame<T: SinkTarget>(
    sink: &mut VoxelGpuSink<T>, f: &Fixture, ticks: &[Vec<Animal>], last: &mut Option<usize>, film0: Instant, t: f64, view: &CoreView, size: (u32, u32),
) -> Result<free_cam::FreeFrame> {
    frame_with_look(sink, f, ticks, last, film0, t, view, size, free_cam::traced_four_samples())
}

fn frame_with_look<T: SinkTarget>(
    sink: &mut VoxelGpuSink<T>, f: &Fixture, ticks: &[Vec<Animal>], last: &mut Option<usize>, film0: Instant, t: f64,
    view: &CoreView, size: (u32,u32), look: cubarium_gpu::wgpu_backend::render_core::CoreLook,
) -> Result<free_cam::FreeFrame> {
    let k = ((t * HZ).floor() as usize).min(ticks.len() - 1);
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
    camera_yaw(focus, YAW, across, size)
}

fn camera_yaw(focus: [f32; 3], yaw: f32, across: f32, size: (u32, u32)) -> CoreView {
    CoreCamera::framing(focus, yaw, PITCH, free_cam::FOV_Y_DEG, across, size).view(size)
}

/// The turn (degrees, 15 apart) nearest `YAW` whose line of sight from the eye to `focus`
/// passes over the terrain at the most of `widths` (world voxels across): the sightline
/// sampled in 64 steps (the two nearest the focus skipped), each step under its column's
/// surface counted as hidden.
fn clear_yaw(world: &World, focus: [f32; 3], widths: &[f32], size: (u32, u32)) -> (f32, usize) {
    let turn = |yaw: f32| { let a = (yaw - YAW).rem_euclid(360.0); a.min(360.0 - a) };
    (0..24)
        .map(|i| (YAW + 15.0 * i as f32).rem_euclid(360.0))
        .map(|y| (y, clear_yaw_at(world, focus, y, widths, size)))
        .min_by(|a, b| a.1.cmp(&b.1).then(turn(a.0).total_cmp(&turn(b.0))))
        .unwrap_or((YAW, 0))
}

/// Sightline samples under the terrain at turn `yaw` (see [`clear_yaw`]).
fn clear_yaw_at(world: &World, focus: [f32; 3], yaw: f32, widths: &[f32], size: (u32, u32)) -> usize {
    let v = world.view();
    let c = world.config();
    let (w, d) = (i64::from(c.width), i64::from(c.depth));
    let mut n = 0;
    for &across in widths {
        let eye = CoreCamera::framing(focus, yaw, PITCH, free_cam::FOV_Y_DEG, across, size).eye();
        for k in 3..64 {
            let u = k as f32 / 64.0;
            let p: [f32; 3] = std::array::from_fn(|j| focus[j] + (eye[j] - focus[j]) * u);
            let (x, z) = ((p[0].floor() as i64).rem_euclid(w), (p[2].floor() as i64).rem_euclid(d) as u32);
            if v.surface_y(x, z).is_some_and(|y| y as f32 + 1.0 > p[1]) {
                n += 1;
            }
        }
    }
    n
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

/// Side by side, each under its label in a header band; x264 yuv444p crf 12.
fn compose(out: &Path, sides: &[(PathBuf, String)], dir: &Path) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-loglevel", "error"]);
    for (p, _) in sides {
        cmd.arg("-i").arg(p);
    }
    let mut graph = String::new();
    for (i, (_, label)) in sides.iter().enumerate() {
        let file = dir.join(format!("label-{i}.txt"));
        std::fs::write(&file, label)?;
        graph.push_str(&format!(
            "[{i}:v]pad=iw:ih+{BAND}:0:{BAND}:color=0x0c0a1c,drawtext=fontfile={FONT}:textfile={}:fontcolor=white:fontsize=40:x=24:y=16[c{i}];",
            file.display()
        ));
    }
    graph.push_str(&(0..sides.len()).map(|i| format!("[c{i}]")).collect::<String>());
    graph.push_str(&format!("hstack=inputs={}[v]", sides.len()));
    let ok = cmd
        .args(["-filter_complex", &graph, "-map", "[v]", "-c:v", "libx264", "-crf", "12", "-pix_fmt", "yuv444p", "-r", &FPS.to_string()])
        .arg(out)
        .status()?
        .success();
    ensure!(ok, "ffmpeg compose failed");
    Ok(())
}

fn vram<T: SinkTarget>(sink: &VoxelGpuSink<T>) -> u64 {
    let (gpu, _) = sink.renderer_parts();
    gpu.device.generate_allocator_report().map_or(0, |r| r.total_allocated_bytes)
}

/// The sink warmed: the core built and (with ray queries) the hardware sun compiled.
fn warm<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, f: &Fixture, ticks: &[Vec<Animal>], run: &mut Run) -> Result<()> {
    let tiny = (160u32, 90u32);
    let hw = cubarium_gpu::wgpu_backend::ray_queries_allowed() && sink.renderer_parts().0.ray_queries();
    let at = Instant::now();
    let view = camera(focus_of(f, &ticks[0]), 40.0, tiny);
    let mut last = None;
    for i in 0..1200 {
        frame(sink, f, ticks, &mut last, Instant::now(), 0.0, &view, tiny)?;
        if (!hw || sink.free_core_state().is_some_and(|s| s.0)) && i >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    run.note(format!("warm in {:.1} s; sun traced {:?}; fine {:?}", at.elapsed().as_secs_f64(), sink.free_core_state().map(|s| s.0), sink.fine_stats()));
    Ok(())
}

/// A fresh fine pass (levels and poses from nothing), on or off.
fn fresh<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, f: &Fixture, ticks: &[Vec<Animal>], on: bool) -> Result<()> {
    let tiny = (160u32, 90u32);
    let mut last = None;
    sink.set_fine_enabled(false);
    frame(sink, f, ticks, &mut last, Instant::now(), 0.0, &camera(focus_of(f, &ticks[0]), 40.0, tiny), tiny)?;
    sink.set_fine_enabled(on);
    Ok(())
}

/// The herd's middle (its littershredders' mean place, round the ring), at its ground.
fn focus_of(f: &Fixture, animals: &[Animal]) -> [f32; 3] {
    let v = f.sim.world().config().voxel_m;
    let ids: std::collections::HashSet<u64> = f.subjects.iter().copied().collect();
    let (w, d) = (f64::from(f.sim.world().config().width), f64::from(f.sim.world().config().depth));
    let (mut sx, mut sz, mut n) = (0.0, 0.0, 0.0);
    for a in animals.iter().filter(|a| ids.contains(&a.id)) {
        let wrap = |p: f64, c: f64, span: f64| c + (p - c) - span * ((p - c) / span).round();
        sx += wrap(a.pose.x / v, f.centre[0], w);
        sz += wrap(a.pose.z / v, f.centre[1], d);
        n += 1.0;
    }
    if n == 0.0 {
        return [f.centre[0] as f32, f.ground as f32 + 1.0, f.centre[1] as f32];
    }
    [(sx / n) as f32, f.ground as f32 + 1.0, (sz / n) as f32]
}

/// The subjects' middle by the median of each axis (round the ring), at their ground: a body
/// that wandered off does not pull it away from the group.
fn median_of(f: &Fixture, animals: &[Animal]) -> [f32; 3] {
    let v = f.sim.world().config().voxel_m;
    let (w, d) = (f64::from(f.sim.world().config().width), f64::from(f.sim.world().config().depth));
    let wrap = |p: f64, c: f64, span: f64| c + (p - c) - span * ((p - c) / span).round();
    let (mut xs, mut zs) = (Vec::new(), Vec::new());
    for a in animals.iter().filter(|a| f.subjects.contains(&a.id)) {
        xs.push(wrap(a.pose.x / v, f.centre[0], w));
        zs.push(wrap(a.pose.z / v, f.centre[1], d));
    }
    if xs.is_empty() {
        return [f.centre[0] as f32, f.ground as f32 + 1.0, f.centre[1] as f32];
    }
    [median(xs) as f32, f.ground as f32 + 1.0, median(zs) as f32]
}

fn body_at(f: &Fixture, animals: &[Animal], id: u64) -> Option<[f32; 3]> {
    let v = f.sim.world().config().voxel_m;
    animals.iter().find(|a| a.id == id).map(|a| [(a.pose.x / v) as f32, (a.pose.y_m / v) as f32 + 0.3, (a.pose.z / v) as f32])
}

fn states(f: &Fixture, animals: &[Animal]) -> String {
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for a in animals.iter().filter(|a| f.subjects.contains(&a.id)) {
        *by.entry(format!("{:?}{}", a.state, if a.eating { " eating" } else { "" })).or_default() += 1;
    }
    format!("{by:?}")
}

fn films(cfg: &VoxelConfig, run: &mut Run, n: usize, close: bool, smoke: bool) -> Result<()> {
    let mut f = fixture(cfg, n, run)?;
    let t = Instant::now();
    record(&mut f, if smoke { 20 } else { (FILM_WARM_S * HZ) as usize });
    let ticks = record(&mut f, if smoke { 8 } else { (FILM_S * HZ) as usize + 2 });
    run.note(format!("recorded {} ticks in {:.1} s; states at the start {}, at the end {}", ticks.len(), t.elapsed().as_secs_f64(), states(&f, &ticks[0]), states(&f, ticks.last().unwrap())));
    let mut sink = new_sink(cfg, &f)?;
    stage(&mut sink, &f, &ticks[0], 1000)?;
    warm(&mut sink, &f, &ticks, run)?;
    let size = if smoke { (160, 90) } else { (1920, 1080) };
    let frames = if smoke { 6 } else { (FILM_S * f64::from(FPS)).round() as u32 };
    // The close film follows the littershredder nearest the herd's middle at the start.
    let hero = {
        let m = focus_of(&f, &ticks[0]);
        f.shredders.iter().copied().min_by(|a, b| {
            let d = |id| body_at(&f, &ticks[0], id).map_or(f32::MAX, |p| (p[0] - m[0]).hypot(p[2] - m[2]));
            d(*a).total_cmp(&d(*b))
        }).context("no littershredder")?
    };
    let focus0 = focus_of(&f, &ticks[0]);
    let parts = run.out.join("parts");
    std::fs::create_dir_all(&parts)?;
    let mut sides = Vec::new();
    for on in [false, true] {
        fresh(&mut sink, &f, &ticks, on)?;
        let name = format!("{}-{}", if close { "close" } else { "herd" }, if on { "on" } else { "off" });
        let path = parts.join(format!("{name}.mkv"));
        let mut pipe = Pipe::new(&path, size)?;
        let film0 = Instant::now();
        let mut last = None;
        let mut levels = Vec::new();
        for i in 0..frames {
            let t = f64::from(i) / f64::from(FPS);
            let k = ((t * HZ).floor() as usize).min(ticks.len() - 2);
            let view = if close {
                // From 2 to 70 world voxels across, evenly in the log, on the hero's body.
                let a = body_at(&f, &ticks[k], hero).unwrap_or(focus0);
                let b = body_at(&f, &ticks[k + 1], hero).unwrap_or(a);
                let w = (t * HZ).fract() as f32;
                let p: [f32; 3] = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * w);
                let s = (t / FILM_S) as f32;
                camera(p, 2.0 * 35.0f32.powf(s), size)
            } else {
                camera(focus0, 30.0, size)
            };
            let fr = frame(&mut sink, &f, &ticks, &mut last, film0, t, &view, size)?;
            if i % 60 == 30 {
                let st = sink.fine_stats().unwrap_or_default();
                levels.push(format!("t {t:.1}: {} instances, {} bone rows, levels {:?}", st.instances, st.bones, st.per_level));
            }
            if smoke && i + 1 == frames {
                cubarium_gpu::target::write_png(&run.out.join(format!("{name}.png")), size.0, size.1, &fr.rgba)?;
            }
            for s in [1.0, 5.0, 9.5] {
                if !smoke && i == (s * f64::from(FPS)) as u32 {
                    cubarium_gpu::target::write_png(&parts.join(format!("{name}-{s}s.png")), size.0, size.1, &fr.rgba)?;
                }
            }
            pipe.put(&fr.rgba)?;
        }
        pipe.finish()?;
        run.note(format!("{name}: {frames} frames in {:.1} s, device {} MiB; {}", film0.elapsed().as_secs_f64(), vram(&sink) >> 20, levels.join("; ")));
        let label = match (close, on) {
            (false, false) => "FINE OFF: today's coarse figures".to_string(),
            (false, true) => "FINE ON: littershredder and frondgrazer rigs (reading A placeholder)".to_string(),
            (true, false) => "FINE OFF: dolly out, 2 to 70 voxels across".to_string(),
            (true, true) => "FINE ON: the levels step down to the world voxel".to_string(),
        };
        sides.push((path, label));
    }
    let out = run.out.join(if close { "shredder-close-levels.mp4" } else { "shredders-off-vs-on.mp4" });
    compose(&out, &sides, &parts)?;
    run.note(format!("wrote {}", out.display()));
    Ok(())
}

// --- SHREDDER-SIZE-PICS: the fine body at its rig's size beside it at 4/3 -----------------

/// The dolly's length and the far hold after it (film seconds), and the far end's width
/// (world voxels across the frame).
const SIZE_DOLLY_S: f64 = 12.0;
const SIZE_HOLD_S: f64 = 2.0;
/// (Past about 520 across the haze of a 320-wide world hides the patch's middle.)
const SIZE_FAR: f32 = 640.0;

/// The rig's feet (bones named `*claw` or `*foot`) against the ground, world voxels (the
/// entry's offset included): each foot's lowest point in the pose held at rest, and the lowest
/// foot (the planted one) in each frame of the walk; and the middle of all of them.
fn feet(entry: &FineRig, name: &str, unit: f32) -> Result<(Vec<f32>, Vec<f32>, f32)> {
    let l = cubarium::voxel::fine::load_rig(name, entry, f64::from(unit))?;
    let nb = l.rig.bones.len();
    let mesh = &l.rig.meshes[0];
    let feet: Vec<u8> = l.rig.bones.iter().enumerate().filter(|(_, b)| b.name.ends_with("claw") || b.name.ends_with("foot")).map(|(i, _)| i as u8).collect();
    ensure!(!feet.is_empty(), "{name}: no feet");
    let lows = |rows: &[cubarium_gpu::frig::Rows]| -> Vec<f32> {
        let mut low = vec![f32::MAX; feet.len()];
        for v in 0..mesh.positions.len() {
            let w = mesh.weights[v];
            let main = (0..4).max_by_key(|&k| w[k]).unwrap_or(0);
            let Some(c) = feet.iter().position(|&b| b == mesh.joints[v][main]) else { continue };
            let p = mesh.positions[v].map(|x| x / unit);
            let y: f32 = (0..4).map(|k| f32::from(w[k]) / 255.0 * { let r = &rows[usize::from(mesh.joints[v][k])][1]; r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3] }).sum::<f32>() + l.offset[1];
            low[c] = low[c].min(y);
        }
        low
    };
    let rest_rows = match l.rig.clip(&entry.rest_clip) {
        Some(c) => c.rows_at(entry.rest_at_s, nb, unit),
        None => vec![cubarium_gpu::frig::IDENTITY; nb],
    };
    let at_rest = lows(&rest_rows);
    let walk = l.rig.clip(&entry.walk_clip).context("no walk clip")?;
    let planted: Vec<f32> = (0..walk.frames).map(|k| lows(&walk.rows_at(k as f64 / f64::from(walk.fps), nb, unit)).into_iter().fold(f32::MAX, f32::min)).collect();
    let all = at_rest.iter().chain(&planted);
    let (lo, hi) = all.fold((f32::MAX, f32::MIN), |(lo, hi), &y| (lo.min(y), hi.max(y)));
    Ok((at_rest, planted, 0.5 * (lo + hi)))
}

fn mm_range(v: &[f32], unit: f32) -> String {
    let (lo, hi) = v.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &y| (lo.min(y), hi.max(y)));
    format!("{:.2} .. {:.2} mm", lo * unit * 1000.0, hi * unit * 1000.0)
}

/// `size OUT --species littershredder|frondgrazer --count N --name NAME --before-models DIR
/// [--fine-off]` (SIZE-TRUE): the same world, the same animals and the same dolly (close on the
/// body nearest the group's middle, out to `SIZE_FAR` across through the step to the chain's
/// world-voxel level, then held), drawn as before SIZE-TRUE (left: the coarse models in
/// `--before-models`, the bake before it; each rig's chain by the ball rule alone,
/// `true_size` false; the littershredder's entry as it shipped before SHREDDER-SIZE) beside now
/// (right: this tree's models and the shipped entries); `NAME.mp4` and `NAME-sheet.png` (four
/// moments, before above now). `--fine-off`: the coarse figures alone, the sheet near and far.
#[allow(clippy::too_many_arguments)]
fn size_film(cfg: &VoxelConfig, run: &mut Run, grazer: bool, n: usize, name: &str, warm_s: f64, pool_s: f64, litter: f64, before_models: &Path, fine_off: bool) -> Result<()> {
    let species = if grazer { "frondgrazer" } else { "littershredder" };
    let unit = cfg.sim.world.voxel_m as f32;
    let shipped = cfg.render.fine.rig_entries();
    let mut before = shipped.clone();
    for e in before.values_mut() {
        e.true_size = false;
    }
    {
        // The littershredder's entry as it shipped before SHREDDER-SIZE (9af48acad): its rig
        // half a voxel back, on the 4-voxel coarse model's middle.
        let e = before.get_mut("littershredder").context("no littershredder entry")?;
        e.scale = 1.0;
        e.offset = [-0.5, 0.016, 0.0];
        e.walk_rate = 0.28;
    }
    let (be, ne) = (before[species].clone(), shipped[species].clone());
    for (arm, e) in [("before", &be), ("now", &ne)] {
        let (rest, planted, mid) = feet(e, species, unit)?;
        run.note(format!(
            "{arm}: scale {:.4}, offset {:?}, walk_rate {:.4}, true_size {}; feet at rest {}, the walk's planted foot {}, middle {:.2} mm",
            e.scale, e.offset, e.walk_rate, e.true_size, mm_range(&rest, unit), mm_range(&planted, unit), mid * unit * 1000.0
        ));
    }
    let mut cfg_before = cfg.clone();
    cfg_before.models_dir = before_models.to_path_buf();
    // The labels name the far body: the world-voxel level's length (the coarse model's).
    let (far_before, far_now) = if grazer { ("1.0", "0.75") } else { ("0.5", "0.375") };
    let labels = if fine_off {
        [format!("BEFORE: coarse figure {far_before} m (fine off)"), format!("NOW: coarse figure {far_now} m (fine off)")]
    } else {
        [format!("BEFORE: far body {far_before} m"), format!("NOW: {far_now} m at every distance")]
    };
    let mut f = if grazer { fixture_of(cfg, 0, n, PATCH as f64 - 1.0, litter, run)? } else { fixture_of(cfg, n, 0, 0.0, litter, run)? };
    let t = Instant::now();
    record(&mut f, (warm_s * HZ) as usize);
    let pool = record(&mut f, (pool_s * HZ) as usize);
    let film_s = SIZE_DOLLY_S + SIZE_HOLD_S;
    let len = (film_s * HZ) as usize + 2;
    ensure!(pool.len() >= len, "--pool shorter than the film");
    // The window with the most bodies both walking and cropping (each counted once a body).
    let ids: std::collections::HashSet<u64> = f.subjects.iter().copied().collect();
    let mut best = (-1i64, 0usize, 0usize, 0usize);
    for start in (0..=pool.len() - len).step_by(HZ as usize) {
        let (mut walk, mut crop) = (std::collections::HashSet::new(), std::collections::HashSet::new());
        for a in pool[start..start + len].iter().flatten().filter(|a| ids.contains(&a.id)) {
            if a.state == State::Walking {
                walk.insert(a.id);
            }
            if a.state == State::Cropping || a.eating {
                crop.insert(a.id);
            }
        }
        let score = (walk.len().min(crop.len()) * 1000 + walk.len() + crop.len()) as i64;
        if score > best.0 {
            best = (score, start, walk.len(), crop.len());
        }
    }
    let ticks = pool[best.1..best.1 + len].to_vec();
    drop(pool);
    run.note(format!(
        "recorded {warm_s} s + {pool_s} s in {:.1} s; window from {:.0} s into the pool: {} of {} bodies walk in it, {} crop or eat; states at its start {}, at its end {}",
        t.elapsed().as_secs_f64(), best.1 as f64 / HZ, best.2, f.subjects.len(), best.3, states(&f, &ticks[0]), states(&f, ticks.last().unwrap())
    ));
    let size = (1920u32, 1080u32);
    let frames = (film_s * f64::from(FPS)).round() as u32;
    let m = median_of(&f, &ticks[0]);
    let hero = f.subjects.iter().copied().min_by(|a, b| {
        let d = |id| body_at(&f, &ticks[0], id).map_or(f32::MAX, |p| (p[0] - m[0]).hypot(p[2] - m[2]));
        d(*a).total_cmp(&d(*b))
    }).context("no body")?;
    // Start with about 1.5 to 2 body lengths across (the coarse model: 3 or 6 world voxels now).
    let near: f32 = if grazer { 12.0 } else { 6.0 };
    let across = |t: f64| near * (SIZE_FAR / near).powf((t.min(SIZE_DOLLY_S) / SIZE_DOLLY_S) as f32);
    // The step to the chain's last level (the world voxel) at the hero: ideal level
    // log2(target_px / (px a world voxel / per_world)) past last - 0.5 + hysteresis 0.25.
    let last = ne.levels.saturating_sub(1) as f32;
    let across_h = 2f32.powf(last - 0.25) * size.0 as f32 / (cfg.render.fine.target_px(size.1) * ne.per_world as f32);
    let t_h = SIZE_DOLLY_S * f64::from((across_h / near).ln() / (SIZE_FAR / near).ln());
    let at = |id| body_at(&f, &ticks[0], id).map(|p| format!("({:.1}, {:.1}, {:.1})", p[0], p[1], p[2])).unwrap_or_default();
    run.note(format!("group middle at the start {m:?}; bodies {}", f.subjects.iter().map(|&id| format!("{id} {}", at(id))).collect::<Vec<_>>().join(", ")));
    run.note(format!("hero {hero}; dolly {near} to {SIZE_FAR} across over {SIZE_DOLLY_S} s; the step to level {last} at about {across_h:.0} across, {t_h:.2} s"));
    run.note(format!(
        "at the far hold a world voxel at the focus is {:.2} px wide (1920 px over {SIZE_FAR}): a body {far_before} m long spans about {:.1} px, {far_now} m about {:.1} px, before the view's foreshortening (the sheet's far tiles are at 2x)",
        size.0 as f32 / SIZE_FAR,
        far_before.parse::<f32>()? / unit * size.0 as f32 / SIZE_FAR,
        far_now.parse::<f32>()? / unit * size.0 as f32 / SIZE_FAR
    ));
    // The turn whose sightline to the group clears the terrain through the dolly.
    let widths: Vec<f32> = (0..=24).map(|i| across(SIZE_DOLLY_S * f64::from(i) / 24.0)).collect();
    let (yaw, hidden) = clear_yaw(f.sim.world(), m, &widths, size);
    run.note(format!("yaw {yaw} (sightline samples under the terrain: {hidden}; at {YAW}: {})", clear_yaw_at(f.sim.world(), m, YAW, &widths, size)));
    let parts = run.out.join(format!("parts-{name}"));
    std::fs::create_dir_all(&parts)?;
    let mut sides = Vec::new();
    for (arm, arm_cfg, rigs, label) in [("before", &cfg_before, before, &labels[0]), ("now", cfg, shipped, &labels[1])] {
        // A sink an arm: each draws its own coarse models.
        let mut arm_cfg = arm_cfg.clone();
        arm_cfg.render.fine.enabled = !fine_off;
        arm_cfg.render.fine.rigs = rigs;
        let mut sink = new_sink(&arm_cfg, &f)?;
        stage(&mut sink, &f, &ticks[0], 1000)?;
        warm(&mut sink, &f, &ticks, run)?;
        fresh(&mut sink, &f, &ticks, !fine_off)?;
        let path = parts.join(format!("{arm}.mkv"));
        let mut pipe = Pipe::new(&path, size)?;
        let film0 = Instant::now();
        let mut last_k = None;
        let mut levels = Vec::new();
        for i in 0..frames {
            let t = f64::from(i) / f64::from(FPS);
            let k = ((t * HZ).floor() as usize).min(ticks.len() - 2);
            let a = body_at(&f, &ticks[k], hero).unwrap_or(m);
            let b = body_at(&f, &ticks[k + 1], hero).unwrap_or(a);
            let w = (t * HZ).fract() as f32;
            let p: [f32; 3] = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * w);
            // From the hero to the group's middle over the first six seconds (a smooth step).
            let (ga, gb) = (median_of(&f, &ticks[k]), median_of(&f, &ticks[k + 1]));
            let g: [f32; 3] = std::array::from_fn(|j| ga[j] + (gb[j] - ga[j]) * w);
            let u = (t / 6.0).clamp(0.0, 1.0) as f32;
            let u = u * u * (3.0 - 2.0 * u);
            let p: [f32; 3] = std::array::from_fn(|j| p[j] + (g[j] - p[j]) * u);
            let fr = frame(&mut sink, &f, &ticks, &mut last_k, film0, t, &camera_yaw(p, yaw, across(t), size), size)?;
            if i % 30 == 0 {
                let st = sink.fine_stats().unwrap_or_default();
                levels.push(format!("t {t:.1} ({:.0} across): {:?} fading {}", across(t), st.per_level, st.fading));
            }
            pipe.put(&fr.rgba)?;
        }
        pipe.finish()?;
        run.note(format!("{arm}: {frames} frames in {:.1} s; levels {}", film0.elapsed().as_secs_f64(), levels.join("; ")));
        sides.push((path, label.clone()));
    }
    let out = run.out.join(format!("{name}.mp4"));
    compose(&out, &sides, &parts)?;
    run.note(format!("wrote {}", out.display()));
    // The close moment's middle 1280 x 720 as drawn; the others' middle 640 x 360 at twice
    // its size (nearest pixel).
    let moments: Vec<(f64, String, u32)> = if fine_off {
        vec![(1.0, "near".to_string(), 1), (film_s - 0.5, "far (2x)".to_string(), 2)]
    } else {
        vec![
            (1.0, "close".to_string(), 1),
            (t_h - 0.3, "just before the step to the world-voxel level (2x)".to_string(), 2),
            (t_h + 0.6, "just after it (2x)".to_string(), 2),
            (film_s - 0.5, "far (2x)".to_string(), 2),
        ]
    };
    sheet(&run.out.join(format!("{name}-sheet.png")), &sides, &moments, &parts)?;
    run.note(format!("wrote {name}-sheet.png at {:?}", moments.iter().map(|m| format!("{:.2} s", m.0)).collect::<Vec<_>>()));
    Ok(())
}

/// The still sheet: a row a side (its label in a header band), each `moments` frame's middle
/// 1280 x 720 over its zoom, at 1280 x 720 (nearest pixel), under its own caption.
fn sheet(out: &Path, sides: &[(PathBuf, String)], moments: &[(f64, String, u32)], dir: &Path) -> Result<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-y", "-loglevel", "error"]);
    let mut graph = String::new();
    let mut k = 0;
    for (r, (path, label)) in sides.iter().enumerate() {
        for (c, (t, caption, zoom)) in moments.iter().enumerate() {
            cmd.arg("-ss").arg(format!("{t:.3}")).arg("-i").arg(path);
            let file = dir.join(format!("sheet-{r}-{c}.txt"));
            std::fs::write(&file, format!("{caption}, {t:.1} s"))?;
            graph.push_str(&format!(
                "[{k}:v]trim=end_frame=1,crop={}:{},scale=1280:720:flags=neighbor,pad=iw:ih+48:0:48:color=0x0c0a1c,drawtext=fontfile={FONT}:textfile={}:fontcolor=white:fontsize=30:x=16:y=9[m{k}];",
                1280 / zoom,
                720 / zoom,
                file.display()
            ));
            k += 1;
        }
        let file = dir.join(format!("sheet-{r}.txt"));
        std::fs::write(&file, label)?;
        graph.push_str(&(0..moments.len()).map(|c| format!("[m{}]", r * moments.len() + c)).collect::<String>());
        graph.push_str(&format!(
            "hstack=inputs={},pad=iw:ih+{BAND}:0:{BAND}:color=0x0c0a1c,drawtext=fontfile={FONT}:textfile={}:fontcolor=white:fontsize=44:x=24:y=14[r{r}];",
            moments.len(),
            file.display()
        ));
    }
    graph.push_str(&(0..sides.len()).map(|r| format!("[r{r}]")).collect::<String>());
    graph.push_str(&format!("vstack=inputs={}[v]", sides.len()));
    let ok = cmd.args(["-filter_complex", &graph, "-map", "[v]", "-frames:v", "1"]).arg(out).status()?.success();
    ensure!(ok, "ffmpeg sheet failed");
    Ok(())
}

// --- FINE-SIZE: one species' rig before and after, the same body, tick and pose -------------

/// The game's camera pitch (the comparison's, not the films' [`PITCH`]).
const GAME_PITCH: f32 = 45.0;
/// The closest the app's camera comes (`ZOOM_MIN`, eye to focus, world voxels).
const CLOSEST: f32 = cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN;
/// A body walking: its ground speed (m/s) at least this, not cropping or eating.
const WALKING_M_S: f64 = 0.15;
/// A body standing: its ground speed (m/s) at most this.
const STILL_M_S: f64 = 0.02;
/// Film seconds drawn before each shot's moment, the camera on the body: the pose driver
/// steps its clip and its fades, and the levels settle, as in the app.
const LEAD_S: f64 = 1.5;
/// A walk the capture gives a standing body when no body walked in the span: the ground speed
/// (m/s, the sim's walkers' median, SHREDDER-APP) and how long before the moment drawn (s).
const WALK_SCRIPT_M_S: f64 = 0.32;
const WALK_SCRIPT_S: f64 = 1.2;
/// Open ground: no plant stand within this many world voxels of the body's support face (a
/// velvetpad's cushion covered faces a voxel from its stand; a body two from one drew whole).
const OPEN_REACH: u32 = 2;

/// One moment the comparison draws: `hero` at tick `k`, why it was picked.
struct Shot {
    name: &'static str,
    hero: u64,
    k: usize,
    why: String,
}

/// `rig-compare OUT --species S --name NAME --before-rig DIR [--before-per-world N]
/// [--before-levels N] [--count N] [--warm S] [--span S] [--litter KG]` (FINE-SIZE 2026-12-07,
/// FINE-SIZE-2): `N` (6) bodies of the species alone on the patch (`--litter`, 0.06 kg, on a
/// littered face), `--warm` (20) s of the sim, then `--span`
/// (30) s recorded. Two moments of one body on open ground (no plant stand within
/// [`OPEN_REACH`] voxels, no step over a voxel round it): **standing** (its ground speed under
/// [`STILL_M_S`], not eating where it can be) and **walking** (1.2 s into its longest walk of at
/// least 1 s at [`WALKING_M_S`] or more, or the walk's end); two bodies where no one body has
/// both; where no body walked at all, the standing body is walked by the capture 2 s after its
/// standing moment ([`WALK_SCRIPT_M_S`] for [`WALK_SCRIPT_S`], straight, on the first of eight
/// headings from its own whose path is open ground), so the app draws its walk clip as for a
/// sim walker. Each is drawn with the
/// species' entry pointed at the rig in DIR at its own scale (before) and as shipped (after),
/// the same ticks and presenter clock in each arm: [`LEAD_S`] of frames up to the moment with
/// the camera on the body's middle at the closest zoom ([`CLOSEST`]), the game's 45-degree
/// pitch, turned to see the body from its front quarter, 1920 x 1080, the app's look with four
/// samples a pixel (`light.antialiasing = four_samples`). Writes, under `parts-NAME/`,
/// `{before,after}-{stand,walk}.png` (the frame) and `-body.png` (the frame cropped to the
/// body's own box projected, padded, 16:9; where that is the whole frame, half the frame round
/// the box's middle), `NAME-{before,after}-memory.txt` (the device's
/// allocations by label), and logs the moments, the body's box on screen and how many pixels
/// the arms differ by. Diagnostics (not for the sheet): `{arm}-tick0-yaw25.png`, the first
/// version's view (the body nearest the group's middle at the first tick, yaw 25, the clock
/// from 0), and `{arm}-tick0-side.png`, that body from the side and low.
#[allow(clippy::too_many_arguments)]
fn rig_compare(cfg: &VoxelConfig, run: &mut Run, grazer: bool, n: usize, name: &str, warm_s: f64, span_s: f64, litter: f64, before_dir: &Path, before_per: Option<u32>, before_levels: Option<u32>) -> Result<()> {
    let species = if grazer { "frondgrazer" } else { "littershredder" };
    let shipped = cfg.render.fine.rig_entries();
    let mut before = shipped.clone();
    {
        let e = before.get_mut(species).context("no entry for the species")?;
        e.dir = before_dir.to_path_buf();
        if let Some(p) = before_per {
            e.per_world = p;
        }
        if let Some(l) = before_levels {
            e.levels = l;
        }
    }
    let (be, ae) = (&before[species], &shipped[species]);
    run.note(format!("before: {} per_world {} levels {}; after: {} per_world {} levels {}", be.dir.display(), be.per_world, be.levels, ae.dir.display(), ae.per_world, ae.levels));
    // The body's rest box (the shipped rig's mesh, metres; the offset in world voxels).
    let rig = cubarium_gpu::frig::read(&ae.dir)?;
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &rig.meshes[0].positions {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    run.note(format!("rig rest box {lo:?}..{hi:?} m, {} long", rig.length_m));
    let mut f = if grazer { fixture_of(cfg, 0, n, PATCH as f64 - 1.0, litter, run)? } else { fixture_of(cfg, n, 0, 0.0, litter, run)? };
    record(&mut f, (warm_s * HZ) as usize);
    let mut ticks = record(&mut f, ((span_s * HZ) as usize).max(2));
    let v = f.sim.world().config().voxel_m;
    for a in ticks[0].iter().filter(|a| f.subjects.contains(&a.id)) {
        let near: Vec<String> = f.sim.flora().view().stands.iter()
            .filter(|st| st.site.x.abs_diff(a.site.x) <= OPEN_REACH && st.site.z.abs_diff(a.site.z) <= OPEN_REACH)
            .map(|st| format!("{:?} at ({}, {}, {})", st.species, st.site.x, st.site.y, st.site.z)).collect();
        run.note(format!("tick 0: body {} {:?} eating {} speed {:.3} m/s at ({:.2}, {:.2}, {:.2}) heading {:.0} deg; stands within {OPEN_REACH} voxels {near:?}", a.id, a.state, a.eating, a.speed_m_s, a.pose.x / v, a.pose.y_m / v, a.pose.z / v, a.pose.heading_rad.to_degrees()));
    }
    // The shots, picked on the recorded ticks; a walk the capture scripts when no body walked.
    let mut script: Option<(u64, usize, f64)> = None;
    let mut shots = {
        let of = |k: usize, id: u64| ticks[k].iter().find(|a| a.id == id);
        // Open ground (FINE-SIZE-2): a body among plants is drawn inside them (a velvetpad mat's
        // cushion is a world voxel tall and hid all but the top of the first version's body), so
        // the shots want one with no stand within OPEN_REACH voxels of its support face (a
        // mat's cushion reaches past its own column) and no step of more than a voxel round it.
        let fv = f.sim.flora().view();
        let wv = f.sim.world().view();
        let open = |k: usize, id: u64| of(k, id).is_some_and(|a| {
            let s = a.site;
            let clear = !fv.stands.iter().any(|st| st.site.x.abs_diff(s.x) <= OPEN_REACH && st.site.z.abs_diff(s.z) <= OPEN_REACH);
            let level = (-1i64..=1).all(|dz| (-1i64..=1).all(|dx| wv.surface_y(i64::from(s.x) + dx, (i64::from(s.z) + dz) as u32).is_some_and(|y| y <= s.y + 1)));
            clear && level
        });
        let walking = |k: usize, id: u64| of(k, id).is_some_and(|a| a.speed_m_s >= WALKING_M_S && a.state != State::Cropping && !a.eating);
        let lead = (LEAD_S * HZ).ceil() as usize;
        // Each subject's walks of a second or more whose moment (1.2 s in, or the walk's end) is on
        // open ground: (body, first tick, length, moment), the longest first.
        let mut walks: Vec<(u64, usize, usize, usize)> = Vec::new();
        for &id in &f.subjects {
            let mut k = lead;
            while k < ticks.len() {
                if !walking(k, id) {
                    k += 1;
                    continue;
                }
                let k0 = k;
                while k < ticks.len() && walking(k, id) {
                    k += 1;
                }
                let len = k - k0;
                let kw = k0 + (len - 1).min((1.2 * HZ) as usize);
                if len as f64 >= HZ && open(kw, id) {
                    walks.push((id, k0, len, kw));
                }
            }
        }
        walks.sort_by(|a, b| b.2.cmp(&a.2));
        for &id in &f.subjects {
            let moving = (0..ticks.len()).filter(|&k| walking(k, id)).count();
            let top = (0..ticks.len()).filter_map(|k| of(k, id)).map(|a| a.speed_m_s).fold(0.0, f64::max);
            run.note(format!("body {id}: walking {:.1} s of {:.1} s, top speed {top:.2} m/s; walks of a second on open ground {}", moving as f64 / HZ, ticks.len() as f64 / HZ, walks.iter().filter(|w| w.0 == id).count()));
        }
        let still_at = |id: u64, fed: bool| (lead..ticks.len()).find(|&k| open(k, id) && of(k, id).is_some_and(|a| a.speed_m_s <= STILL_M_S && (fed || (!a.eating && a.state != State::Cropping))));
        // The hero: the longest walker on open ground that also stands on open ground (not
        // eating, else eating); failing that, the standing and walking bodies apart.
        let both = [false, true].into_iter().find_map(|fed| walks.iter().find_map(|&w| still_at(w.0, fed).map(|ks| (w, ks, fed))));
        let mut shots = Vec::new();
        let stand_why = |fed: bool| format!("standing on open ground{}", if fed { " (eating: no body stood without)" } else { "" });
        let walk_why = |k0: usize, len: usize, kw: usize| format!("walking on open ground, {:.2} s into a walk of {:.1} s", (kw - k0) as f64 / HZ, len as f64 / HZ);
        match both {
            Some(((id, k0, len, kw), ks, fed)) => {
                shots.push(Shot { name: "stand", hero: id, k: ks, why: stand_why(fed) });
                shots.push(Shot { name: "walk", hero: id, k: kw, why: walk_why(k0, len, kw) });
            }
            None => {
                run.note("no one body both walks and stands on open ground in the span: two bodies");
                let stand = [false, true].into_iter().find_map(|fed| f.subjects.iter().find_map(|&id| still_at(id, fed).map(|ks| (id, ks, fed))));
                let (id, ks, fed) = stand.context("no body stands on open ground in the span (a longer --span)")?;
                shots.push(Shot { name: "stand", hero: id, k: ks, why: stand_why(fed) });
                if walks.is_empty() {
                    // No body walked: the standing body is walked by the capture (below).
                    let a = of(ks, id).context("the hero")?;
                    let start = [a.pose.x / v, a.pose.z / v];
                    let reach = WALK_SCRIPT_M_S * WALK_SCRIPT_S / v + 0.5 * f64::from(rig.length_m) / v + 0.5;
                    let clear_at = |p: [f64; 2]| {
                        let (x, z) = (p[0].floor() as i64, p[1].floor() as i64);
                        wv.surface_y(x, z as u32) == Some(a.site.y)
                            && !fv.stands.iter().any(|st| i64::from(st.site.x).abs_diff(x) <= u64::from(OPEN_REACH) && i64::from(st.site.z).abs_diff(z) <= u64::from(OPEN_REACH))
                    };
                    let dir = (0..8).map(|i| a.pose.heading_rad + f64::from(i) * std::f64::consts::FRAC_PI_4).find(|&h| {
                        (0..=(reach * 4.0) as usize).all(|j| {
                            let d = j as f64 * 0.25;
                            clear_at([start[0] + h.sin() * d, start[1] + h.cos() * d])
                        })
                    });
                    let k0 = ks + (2.0 * HZ) as usize;
                    match dir {
                        Some(h) if k0 + ((WALK_SCRIPT_S + 0.5) * HZ) as usize <= ticks.len() => script = Some((id, k0, h)),
                        _ => run.note("no walking shot: no clear path, or the span ends too soon after the standing moment (a longer --span)"),
                    }
                }
                if let Some(&(wid, k0, len, kw)) = walks.first() {
                    shots.push(Shot { name: "walk", hero: wid, k: kw, why: walk_why(k0, len, kw) });
                }
            }
        }
        shots
    };
    if let Some((id, k0, h)) = script {
        let k1 = k0 + (WALK_SCRIPT_S * HZ).round() as usize;
        let a0 = ticks[k0].iter().find(|a| a.id == id).cloned().context("the hero")?;
        for (k, tick) in ticks.iter_mut().enumerate().skip(k0) {
            let Some(a) = tick.iter_mut().find(|a| a.id == id) else { continue };
            let d = WALK_SCRIPT_M_S * ((k.min(k1 + 1) - k0) as f64 / HZ);
            a.pose.x = a0.pose.x + h.sin() * d;
            a.pose.z = a0.pose.z + h.cos() * d;
            a.pose.heading_rad = h;
            a.site.x = (a.pose.x / v).floor() as u32;
            a.site.z = (a.pose.z / v).floor() as u32;
            let moving = k <= k1;
            a.speed_m_s = if moving { WALK_SCRIPT_M_S } else { 0.0 };
            a.state = if moving { State::Walking } else { State::Resting };
            a.eating = false;
        }
        shots.push(Shot { name: "walk", hero: id, k: k1, why: format!("walked by the capture at {WALK_SCRIPT_M_S} m/s for {WALK_SCRIPT_S} s from tick {k0}, heading {:.0} deg, on open ground (no body walked in the span)", h.to_degrees()) });
    }
    let ticks = ticks;
    let of = |k: usize, id: u64| ticks[k].iter().find(|a| a.id == id);
    shots.sort_by_key(|s| s.k);
    for s in &shots {
        let a = of(s.k, s.hero).context("the hero")?;
        run.note(format!("shot {}: body {} at tick {} ({:.2} s), {}; {:?} eating {} speed {:.3} m/s heading {:.0} deg", s.name, s.hero, s.k, s.k as f64 / HZ, s.why, a.state, a.eating, a.speed_m_s, a.pose.heading_rad.to_degrees()));
    }
    let size = (1920u32, 1080u32);
    // The body's middle and the corners of its box at film time `t` (between ticks).
    let lerp = |t: f64, id: u64| -> Option<([f32; 3], f32)> {
        let k = ((t * HZ).floor() as usize).min(ticks.len() - 2);
        let (a, b) = (of(k, id)?, of(k + 1, id).or(of(k, id))?);
        let w = (t * HZ - k as f64).clamp(0.0, 1.0);
        let pos = |p: &Animal| [p.pose.x / v, p.pose.y_m / v, p.pose.z / v];
        let (pa, pb) = (pos(a), pos(b));
        let mut dh = b.pose.heading_rad - a.pose.heading_rad;
        dh -= std::f64::consts::TAU * (dh / std::f64::consts::TAU).round();
        Some((std::array::from_fn(|j| (pa[j] + (pb[j] - pa[j]) * w) as f32), (a.pose.heading_rad + dh * w) as f32))
    };
    let unit = v as f32;
    let corners = |anchor: [f32; 3], h: f32| -> Vec<[f32; 3]> {
        let (fwd, side) = ([h.sin(), 0.0, h.cos()], [h.cos(), 0.0, -h.sin()]);
        let mut out = Vec::new();
        for i in 0..8 {
            let m = [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }].map(|x| x / unit);
            out.push(std::array::from_fn(|j| anchor[j] + ae.offset[j] + fwd[j] * m[0] + [0.0, 1.0, 0.0][j] * m[1] + side[j] * m[2]));
        }
        out
    };
    let middle = |anchor: [f32; 3], h: f32| -> [f32; 3] {
        let c = corners(anchor, h);
        std::array::from_fn(|j| c.iter().map(|p| p[j]).sum::<f32>() / c.len() as f32)
    };
    // The game's camera on the body's middle, from its front quarter.
    let view_at = |t: f64, id: u64, yaw: f32, dist: f32| -> Option<(CoreView, [f32; 3], f32)> {
        let (p, h) = lerp(t, id)?;
        let m = middle(p, h);
        Some((CoreCamera::perspective(m, yaw, GAME_PITCH, free_cam::FOV_Y_DEG, dist).view(size), p, h))
    };
    let shot_yaw = |s: &Shot| of(s.k, s.hero).map_or(YAW, |a| (a.pose.heading_rad.to_degrees() as f32 + 120.0).rem_euclid(360.0));
    // The first version's view: the body nearest the group's middle at tick 0.
    let m0 = median_of(&f, &ticks[0]);
    let near = |id: &u64| body_at(&f, &ticks[0], *id).map_or(f32::MAX, |p| (p[0] - m0[0]).hypot(p[2] - m0[2]));
    let old_hero = f.subjects.iter().copied().min_by(|a, b| near(a).total_cmp(&near(b))).context("no body")?;
    let old_p = body_at(&f, &ticks[0], old_hero).context("the old hero")?;
    run.note(format!("first version's body: {old_hero} at {old_p:?}"));
    let mut look = free_cam::app_look();
    cfg.light.apply_antialiasing(&mut look, cubarium_voxel::registry::Antialiasing::FourSamples, cfg.light.taa_render_ratio);
    let parts = run.out.join(format!("parts-{name}"));
    std::fs::create_dir_all(&parts)?;
    let crop = |rgba: &[u8], r: [u32; 4]| -> Vec<u8> {
        let mut out = Vec::with_capacity((r[2] * r[3] * 4) as usize);
        for y in r[1]..r[1] + r[3] {
            let o = ((y * size.0 + r[0]) * 4) as usize;
            out.extend_from_slice(&rgba[o..o + (r[2] * 4) as usize]);
        }
        out
    };
    let mut pics: Vec<Vec<Vec<u8>>> = Vec::new();
    for (arm, rigs) in [("before", before.clone()), ("after", shipped.clone())] {
        let mut arm_cfg = cfg.clone();
        arm_cfg.render.fine.rigs = rigs;
        let mut sink = new_sink(&arm_cfg, &f)?;
        stage(&mut sink, &f, &ticks[0], 1000)?;
        warm(&mut sink, &f, &ticks, run)?;
        fresh(&mut sink, &f, &ticks, true)?;
        // The first version's view, as it was drawn: 40 frames on tick 0, the clock from 0.
        {
            let view = CoreCamera::perspective(old_p, YAW, GAME_PITCH, free_cam::FOV_Y_DEG, CLOSEST).view(size);
            let film0 = Instant::now();
            let (mut last, mut fr) = (None, None);
            for i in 0..40 {
                fr = Some(frame_with_look(&mut sink, &f, &ticks[..1], &mut last, film0, f64::from(i) / f64::from(FPS), &view, size, look)?);
            }
            let mut fr = fr.context("no frame")?;
            run.note(format!("{arm} tick0-yaw25: fine {:?}", sink.fine_stats().map(|s| s.per_level)));
            cubarium_gpu::target::write_png(&parts.join(format!("{arm}-tick0-yaw25.png")), size.0, size.1, &fr.rgba)?;
            // The same body from the side and low (12 degrees), 6 voxels off: where it stands.
            let side = CoreCamera::perspective(old_p, YAW + 90.0, 12.0, free_cam::FOV_Y_DEG, 6.0).view(size);
            for i in 40..60 {
                fr = frame_with_look(&mut sink, &f, &ticks[..1], &mut last, film0, f64::from(i) / f64::from(FPS), &side, size, look)?;
            }
            cubarium_gpu::target::write_png(&parts.join(format!("{arm}-tick0-side.png")), size.0, size.1, &fr.rgba)?;
        }
        // The shots, in time order on one presenter clock.
        let film0 = Instant::now();
        let mut last = None;
        let mut shots_rgba = Vec::new();
        for s in &shots {
            let yaw = shot_yaw(s);
            let t1 = s.k as f64 / HZ;
            let t0 = (t1 - LEAD_S).max(0.0);
            let steps = ((t1 - t0) * f64::from(FPS)).round() as usize;
            let mut fr = None;
            for i in 0..=steps {
                let t = t0 + (t1 - t0) * i as f64 / steps.max(1) as f64;
                let (view, _, _) = view_at(t, s.hero, yaw, CLOSEST).context("the hero")?;
                fr = Some(frame_with_look(&mut sink, &f, &ticks, &mut last, film0, t, &view, size, look)?);
            }
            let fr = fr.context("no frame")?;
            let (view, p, h) = view_at(t1, s.hero, yaw, CLOSEST).context("the hero")?;
            // The body's box on screen, padded by a quarter of its size each side, widened to 16:9.
            let q: Vec<[f32; 3]> = corners(p, h).into_iter().filter_map(|c| view.project(c, size)).collect();
            ensure!(q.len() == 8, "the body's box is not all in front of the eye");
            let (x0, x1) = (q.iter().map(|c| c[0]).fold(f32::MAX, f32::min), q.iter().map(|c| c[0]).fold(f32::MIN, f32::max));
            let (y0, y1) = (q.iter().map(|c| c[1]).fold(f32::MAX, f32::min), q.iter().map(|c| c[1]).fold(f32::MIN, f32::max));
            let (cx, cy) = (0.5 * (x0 + x1), 0.5 * (y0 + y1));
            let (mut w, mut hgt) = (1.5 * (x1 - x0), 1.5 * (y1 - y0));
            if w < hgt * 16.0 / 9.0 { w = hgt * 16.0 / 9.0 } else { hgt = w * 9.0 / 16.0 }
            let (mut w, mut hgt) = (w.min(size.0 as f32), hgt.min(size.1 as f32));
            // A body that fills the frame (at the closest zoom it does): half the frame each
            // way round the body's middle, so the panel enlarges it 2x.
            if w >= 0.9 * size.0 as f32 {
                (w, hgt) = (0.5 * size.0 as f32, 0.5 * size.1 as f32);
            }
            let r = [
                (cx - 0.5 * w).clamp(0.0, size.0 as f32 - w) as u32,
                (cy - 0.5 * hgt).clamp(0.0, size.1 as f32 - hgt) as u32,
                w as u32,
                hgt as u32,
            ];
            run.note(format!("{arm} {}: fine {:?}; the body's box on screen x {x0:.0}..{x1:.0} y {y0:.0}..{y1:.0} px (middle {cx:.0}, {cy:.0}); crop {r:?}", s.name, sink.fine_stats().map(|s| s.per_level)));
            cubarium_gpu::target::write_png(&parts.join(format!("{arm}-{}.png", s.name)), size.0, size.1, &fr.rgba)?;
            cubarium_gpu::target::write_png(&parts.join(format!("{arm}-{}-body.png", s.name)), r[2], r[3], &crop(&fr.rgba, r))?;
            shots_rgba.push(fr.rgba);
        }
        let report = sink.renderer_parts().0.memory_report();
        let text = report.as_ref().map_or_else(|| "(no memory report)\n".to_string(), |r| format!("allocated {} bytes, reserved {}\n{}", r.allocated, r.reserved, r.table(60)));
        std::fs::write(run.out.join(format!("{name}-{arm}-memory.txt")), &text)?;
        run.note(format!("{arm}: device allocated {:?} bytes; the fine labels:\n{}", report.as_ref().map(|r| r.allocated), text.lines().filter(|l| l.contains("fine") || l.contains("live")).collect::<Vec<_>>().join("\n")));
        pics.push(shots_rgba);
    }
    for (i, s) in shots.iter().enumerate() {
        let (a, b) = (&pics[0][i], &pics[1][i]);
        let differ = a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(x, y)| x[..3] != y[..3]).count();
        run.note(format!("{}: {differ} of {} pixels differ between before and after", s.name, a.len() / 4));
    }
    Ok(())
}

// --- SIZE-OPTIONS: one frondgrazer walking, hunkered and asleep at the far level -------------

/// The poses film's script, film seconds each: walking as the sim moves it, then held where it
/// stopped: hunkered, standing up again, asleep, awake.
const POSES: [(&str, f64); 5] = [("walking", 4.0), ("hunkered", 5.0), ("standing", 1.5), ("asleep", 6.0), ("awake", 1.5)];
/// The poses film's frame, world voxels across at the body.
const POSES_ACROSS: f32 = 30.0;

/// `poses OUT --name NAME [--models DIR] [--warm S] [--pool S]` (SIZE-OPTIONS): one frondgrazer
/// on the patch, drawn adult, fine off (the coarse figure: the far level of detail, the model
/// the cube display, picks and shadows read), the camera following it at `POSES_ACROSS` world
/// voxels across. After `--warm` (20) s, the 4 s of the `--pool` (60) s in which it walks most,
/// then [`POSES`]: hunkered (`hunkered` set), up, asleep (`State::Asleep`), awake. Only the drawn
/// copies of the animal change (its body, state and hunker); the sim runs untouched, so the
/// sleep and hunker weights ease as the app's do. `--models DIR`: another bake's coarse models
/// (the BEFORE arm). Writes `NAME.mkv` (lossless, 1280 x 720, 60 fps) for the caller to set side
/// by side.
fn poses_film(cfg: &VoxelConfig, run: &mut Run, name: &str, models: Option<&Path>, warm_s: f64, pool_s: f64) -> Result<()> {
    let mut cfg = cfg.clone();
    if let Some(m) = models {
        cfg.models_dir = m.to_path_buf();
    }
    cfg.render.fine.enabled = false;
    let mut f = fixture_of(&cfg, 0, 1, 4.0, 0.06, run)?;
    record(&mut f, (warm_s * HZ) as usize);
    let pool = record(&mut f, (pool_s * HZ) as usize);
    let hero = *f.grazers.first().context("no frondgrazer")?;
    let walk = (POSES[0].1 * HZ) as usize;
    ensure!(pool.len() > walk, "--pool shorter than the walk");
    let walking: Vec<usize> = pool.iter().map(|t| usize::from(t.iter().any(|a| a.id == hero && a.state == State::Walking))).collect();
    let start = (0..pool.len() - walk).max_by_key(|&s| (walking[s..s + walk].iter().sum::<usize>(), std::cmp::Reverse(s))).unwrap_or(0);
    let body_max = f.sim.fauna().view().config.founder(Founder::Browser).core.body_max;
    let grown = |a: &Animal| Animal { body: if a.id == hero { body_max } else { a.body }, ..*a };
    let mut ticks: Vec<Vec<Animal>> = pool[start..start + walk].iter().map(|t| t.iter().map(grown).collect()).collect();
    drop(pool);
    let held = ticks.last().context("no ticks")?.clone();
    for &(what, s) in &POSES[1..] {
        let posed: Vec<Animal> = held
            .iter()
            .map(|a| if a.id != hero { *a } else {
                Animal { hunkered: what == "hunkered", state: if what == "asleep" { State::Asleep } else { State::Resting }, eating: false, ..*a }
            })
            .collect();
        ticks.extend(std::iter::repeat_n(posed, (s * HZ) as usize));
    }
    run.note(format!(
        "hero {hero}: walking in {} of the {walk} ticks from {:.1} s into the pool; then {:?}",
        walking.get(start..start + walk).map_or(0, |w| w.iter().sum::<usize>()), start as f64 / HZ, &POSES[1..]
    ));
    let size = (1280u32, 720u32);
    let film_s: f64 = POSES.iter().map(|p| p.1).sum();
    let frames = (film_s * f64::from(FPS)).round() as u32;
    let p0 = body_at(&f, &ticks[0], hero).context("no hero")?;
    let (yaw, hidden) = clear_yaw(f.sim.world(), p0, &[POSES_ACROSS], size);
    run.note(format!("yaw {yaw} (sightline samples under the terrain {hidden}); {POSES_ACROSS} across; models {}", cfg.models_dir.display()));
    let mut sink = new_sink(&cfg, &f)?;
    stage(&mut sink, &f, &ticks[0], 1000)?;
    warm(&mut sink, &f, &ticks, run)?;
    fresh(&mut sink, &f, &ticks, false)?;
    let path = run.out.join(format!("{name}.mkv"));
    let mut pipe = Pipe::new(&path, size)?;
    let film0 = Instant::now();
    let mut last_k = None;
    for i in 0..frames {
        let t = f64::from(i) / f64::from(FPS);
        let k = ((t * HZ).floor() as usize).min(ticks.len() - 2);
        let a = body_at(&f, &ticks[k], hero).unwrap_or(p0);
        let b = body_at(&f, &ticks[k + 1], hero).unwrap_or(a);
        let w = (t * HZ).fract() as f32;
        let p: [f32; 3] = std::array::from_fn(|j| a[j] + (b[j] - a[j]) * w);
        let fr = frame(&mut sink, &f, &ticks, &mut last_k, film0, t, &camera_yaw(p, yaw, POSES_ACROSS, size), size)?;
        pipe.put(&fr.rgba)?;
    }
    pipe.finish()?;
    run.note(format!("wrote {} ({frames} frames in {:.1} s)", path.display(), film0.elapsed().as_secs_f64()));
    Ok(())
}

/// Still frames of the coarse model, all at the same site, heading and camera distance.
fn poses_stills(cfg: &VoxelConfig, run: &mut Run, models: Option<&Path>) -> Result<()> {
    let mut cfg = cfg.clone();
    if let Some(models) = models {
        cfg.models_dir = models.to_path_buf();
    }
    cfg.render.fine.enabled = false;
    let f = fixture_of(&cfg, 0, 1, 0.0, 0.0, run)?;
    let fauna = f.sim.fauna().view();
    let hero = *f.grazers.first().context("no frondgrazer")?;
    let mut animal = *fauna.animal(hero).context("missing frondgrazer")?;
    animal.pose.heading_rad = std::f64::consts::FRAC_PI_2;
    animal.eating = false;
    let phys = fauna.config.founder(Founder::Browser);
    let adult = phys.core.body_max;
    // Match the penultimate bake bin (three rows standing), where a young shield can lower.
    let lib = cubarium::voxel::model::ModelLibrary::load(&cfg.models_dir, f.sim.world().config().voxel_m)?;
    let model = lib.animal(Founder::Browser).context("no baked frondgrazer model")?;
    let [.., young_bin, _] = model.bins.as_slice() else { anyhow::bail!("no young frondgrazer bin"); };
    let young_length = young_bin.length_m;
    let young = adult * (young_length / phys.adult_length_m).powi(3);
    let size = (1024, 576);
    let focus = body_at(&f, &[animal], animal.id).context("no frondgrazer position")?;
    let (yaw, hidden) = clear_yaw(f.sim.world(), focus, &[POSES_ACROSS], size);
    let view = camera_yaw(focus, yaw, POSES_ACROSS, size);
    run.note(format!("yaw {yaw}, {hidden} terrain occlusions, {POSES_ACROSS} across; young {young_length:.3} m; models {}", cfg.models_dir.display()));
    let mut sink = new_sink(&cfg, &f)?;
    let mut tick = 1000;
    let step = (4.0 * HZ) as u64;
    for (age, body) in [("adult", adult), ("young", young)] {
        animal.body = body;
        for (pose, state, down) in [
            ("standing", State::Resting, false),
            ("hunkered", State::Resting, true),
            ("asleep", State::Asleep, false),
        ] {
            animal.state = state;
            animal.hunkered = down;
            stage(&mut sink, &f, &[animal], tick)?;
            tick += step;
            stage(&mut sink, &f, &[animal], tick)?;
            // The figure track presents one staged interval behind the frame clock.
            tick += step;
            sink.set_clock(tick, 0.0);
            let frame = sink.free_frame(&view, free_cam::traced_four_samples(), size, true)?;
            cubarium_gpu::target::write_png(&run.out.join(format!("{age}-{pose}.png")), size.0, size.1, &frame.rgba)?;
        }
    }
    Ok(())
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

fn cost(cfg: &VoxelConfig, run: &mut Run, n: usize, smoke: bool) -> Result<()> {
    let mut f = fixture(cfg, n, run)?;
    record(&mut f, if smoke { 20 } else { (FILM_WARM_S * HZ) as usize });
    let ticks = record(&mut f, if smoke { 4 } else { 8 });
    let mut sink = new_sink(cfg, &f)?;
    stage(&mut sink, &f, &ticks[0], 1000)?;
    warm(&mut sink, &f, &ticks, run)?;
    let size = if smoke { (160, 90) } else { (3840, 2160) };
    let focus = focus_of(&f, &ticks[0]);
    let all = cfg.render.fine.rig_entries();
    let grazer_only: BTreeMap<String, FineRig> = all.iter().filter(|(k, _)| *k == "frondgrazer").map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut table = format!(
        "SHREDDER-APP one-pass timing: the app's free-camera frame (sink.free_frame, the app look), {}x{}, {} adult littershredders and {} frondgrazers on the patch; yaw {YAW}, pitch {PITCH}. \
         GPU ms, median of 9 after 60. figures+fine is the figure pass with the fine models in it. alloc: the device's allocated MiB.\n\
         fine cpu ms: the fine pass's prepare on the CPU (poses included).\n\
         framing        | arm                     | frame ms | figures+fine | over off | fine cpu ms | fine instances | faces    | bone rows | by level (0 finest)     | alloc MiB\n",
        size.0, size.1, f.shredders.len(), f.grazers.len()
    );
    let warm_n = if smoke { 2 } else { 60 };
    for (framing, across) in [("herd close, 16", 16.0f32), ("herd, 30", 30.0)] {
        let view = camera(focus, across, size);
        let mut off = f64::NAN;
        for (arm, on, rigs) in [("off", false, all.clone()), ("frondgrazer rig only", true, grazer_only.clone()), ("both rigs", true, all.clone())] {
            sink.set_fine_rigs(rigs)?;
            fresh(&mut sink, &f, &ticks, on)?;
            let mut last = None;
            let clock = Instant::now();
            let mut times: Vec<CoreTimes> = Vec::new();
            let mut cpu = Vec::new();
            for i in 0..warm_n + 9 {
                let t = f64::from(i as u32) / f64::from(FPS);
                let fr = frame(&mut sink, &f, &ticks, &mut last, clock, t.min(0.35), &view, size)?;
                if i >= warm_n {
                    cpu.push(fr.cpu.fine.as_ref().map_or(0.0, |c| c.prepare_ms));
                }
                if let (true, Some(t)) = (i >= warm_n, fr.times) {
                    times.push(t);
                }
            }
            let cpu = median(cpu);
            ensure!(!times.is_empty(), "no GPU timestamps");
            let ms = median(times.iter().map(CoreTimes::frame).collect());
            let fig = median(times.iter().map(|t| t.figures).collect());
            if !on {
                off = ms;
            }
            let st = if on { sink.fine_stats().unwrap_or_default() } else { Default::default() };
            table.push_str(&format!(
                "{framing:14} | {arm:23} | {ms:8.2} | {fig:12.2} | {:+8.2} | {cpu:11.2} | {:14} | {:8} | {:9} | {:23} | {:9}\n",
                ms - off, st.instances, st.faces, st.bones, format!("{:?}", st.per_level), vram(&sink) >> 20
            ));
        }
    }
    sink.set_fine_rigs(all)?;
    run.note(&table);
    std::fs::write(run.out.join("cost.txt"), &table)?;
    Ok(())
}

/// Replay a walking animal at exactly 60 presentation samples per simulation second.
fn temporal_walk(cfg: &VoxelConfig, run: &mut Run, n: usize, resolve: &str, rain: bool) -> Result<()> {
    let mut f = fixture(cfg,n,run)?;
    let mut ticks = Vec::new();
    let mut walker = None;
    for _ in 0..20 {
        ticks = record(&mut f, (3.0*HZ) as usize + 2);
        let end = ticks.last().unwrap();
        walker = f.shredders.iter().chain(&f.grazers).filter_map(|&id| {
            let a = body_at(&f,&ticks[0],id)?;
            let b = body_at(&f,end,id)?;
            Some((id,(a[0]-b[0]).hypot(a[2]-b[2]),a))
        }).max_by(|a,b| a.1.total_cmp(&b.1));
        if walker.is_some_and(|(_,distance,_)| distance > 0.5) { break; }
    }
    let (id,distance,start) = walker.context("no walker")?;
    ensure!(distance > 0.5, "fixture produced no walk");
    // The flat walking fixture has bare ground. Stage a small stand beside the recorded
    // track, so its animated silhouette and the walking body's share a close frame.
    let planted = f.sim.with_layers_mut(|world, flora, _| {
        use cubarium_voxel_flora::{Species, PlantStage};
        let mut planted = 0;
        for (dx,dz) in [(-4,2),(3,3),(-2,4),(4,1),(1,5),(-5,0)] {
            let (x,z) = (start[0] as i64 + dx, (start[2] as i32 + dz) as u32);
            if let Some(y) = world.view().surface_y(x,z) {
                let site = Site { x:x as u32,y,z };
                if flora.place_plant(world,Species::Bloomcrown,site,PlantStage::Mature).is_ok() { planted += 1; }
            }
        }
        planted
    });
    ensure!(planted > 0, "no bloomcrown in the walking shot");
    run.note(format!("placed {planted} mature bloomcrowns beside the track"));
    run.note(format!("tracked animal {id} moves {distance:.3} voxels from {start:?}"));
    let mut sink = new_sink(cfg,&f)?;
    stage(&mut sink,&f,&ticks[0],1000)?;
    warm(&mut sink,&f,&ticks,run)?;
    sink.set_fine_enabled(true);
    let mut look = free_cam::traced_four_samples();
    match resolve {
        "on" => cfg.light.apply_temporal(&mut look),
        "one" => {
            use cubarium_gpu::wgpu_backend::render_core::{Antialias, Primary};
            look.primary = Primary::Mesh { samples: 1 };
            look.aa = Antialias::None;
        }
        "off" => {}
        _ => anyhow::bail!("--resolve must be off, one or on"),
    }
    look.image_aa = cubarium_gpu::wgpu_backend::render_core::image_aa::ImageAa::from_mode(cfg.light.image_aa);
    let size = (960, 540);
    let (view, frames, film) = if rain {
        // A dry bank next to a wet column keeps the moving surface and its edge in view.
        let world = f.sim.world();
        let c = world.config();
        let v = world.view();
        let mut bank = None;
        let mut best = f32::INFINITY;
        for z in 3..c.depth-3 {
            for x in 3..i64::from(c.width)-3 {
                let Some(y) = v.surface_y(x,z) else { continue };
                if y+1 >= c.height || v.free_at(x,y+1,z) < 0.5 || dry(world,x+1,z).is_none() { continue; }
                let distance = (x as f32-start[0]).hypot(z as f32-start[2]);
                if distance < best {
                    best = distance;
                    let top = (y+1..c.height).take_while(|&h| v.free_at(x,h,z) > 0.).last().unwrap_or(y+1);
                    bank = Some([x as f32+0.5,top as f32+0.5,z as f32+0.5]);
                }
            }
        }
        let shore = bank.context("fixture has no wet shore")?;
        run.note(format!("shower over wet shore at {shore:?}"));
        sink.set_force_rain(true);
        sink.set_weather_preview(Some("fixed:0.32,0.8,shower,0".parse()?));
        // Let the renderer ease into its shower before the first recorded tick.
        sink.set_clock(0, 0.);
        sink.set_clock(1000, 0.);
        (camera(shore, 40., size), 90, "rain")
    } else {
        (camera(start, 19., size), 180, "walk")
    };
    let mut pipe = Pipe::new(&run.out.join(format!("{film}.mkv")),size)?;
    let mut last = None;
    let clock = Instant::now();
    for i in 0..frames {
        let t = f64::from(i)/60.;
        let fr = frame_with_look(&mut sink,&f,&ticks,&mut last,clock,t,&view,size,look)?;
        pipe.put(&fr.rgba)?;
    }
    pipe.finish()?;
    if rain {
        let weights = sink.look().0.rain;
        run.note(format!("drawn rain layer weights {weights:?}"));
        ensure!(weights.iter().any(|w| *w > 0.), "shower never reached the renderer");
    }
    Ok(())
}

// Deterministic 60 Hz replay of a saved herd at a fixed camera. All arms advance the
// same saved world, including its controllers, at its ordinary tick rate.
fn saved_walk(cfg: &VoxelConfig, save: &Path, cameras: &Path, run: &mut Run) -> Result<()> {
    #[derive(serde::Deserialize)]
    struct Pose { focus: [f32; 3], yaw: f32, pitch: f32, fov: f32, zoom: f32 }
    let poses: BTreeMap<String, Pose> = serde_json::from_slice(&std::fs::read(cameras)?)?;
    let pose = poses.get("mid").context("missing mid camera")?;
    let size = (1920, 1080);
    let view = CoreCamera::perspective(pose.focus, pose.yaw, pose.pitch, pose.fov, pose.zoom).view(size);
    let mut saved = cubarium_session::store::load_save(save)?;
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut saved.fauna);
    let sim = Sim::ambient(saved.world, saved.flora, saved.fauna, cfg.sim.sim_config());
    let start = sim.world().tick();
    let mut f = Fixture {
        sim, centre: [pose.focus[0] as f64, pose.focus[2] as f64], ground: pose.focus[1] as u32,
        shredders: vec![], grazers: vec![], subjects: vec![],
    };
    let mut sink = new_sink(cfg, &f)?;
    let mut look = free_cam::traced_four_samples();
    cfg.light.apply_temporal(&mut look);
    let initial = f.sim.fauna().view().animals.to_vec();
    stage(&mut sink, &f, &initial, start)?;
    sink.set_fine_enabled(true);
    let film0 = Instant::now();
    sink.set_presenter_clock(Some(film0));
    sink.set_clock(start, 0.);
    let deadline = Instant::now() + Duration::from_secs(60);
    sink.free_frame(&view, look, size, true)?;
    while !sink.free_core_state().is_some_and(|s| s.0) || sink.fine_stats().is_none() {
        ensure!(Instant::now() < deadline, "saved walk needs the hardware sun and fine models");
        sink.free_frame(&view, look, size, false)?;
    }
    look.camera_epoch += 1;
    for _ in 0..2 * look.temporal.context("saved-walk requires temporal resolve")?.phases() {
        sink.free_frame(&view, look, size, false)?;
    }
    let mut pipe = Pipe::new(&run.out.join("walk.mkv"), size)?;
    let mut tick = start;
    let mut candidates = BTreeMap::new();
    let mut best = (0., 0, [0.; 2], [0.; 2]);
    for i in 0..120 {
        let t = f64::from(i) / f64::from(FPS);
        let next = start + (t * HZ).floor() as u64;
        let upload = next != tick;
        if upload {
            f.sim.step();
            tick = f.sim.world().tick();
            ensure!(tick == next, "tick {tick}, expected {next}");
            stage(&mut sink, &f, f.sim.fauna().view().animals, tick)?;
        }
        sink.set_presenter_clock(Some(film0 + Duration::from_secs_f64(t)));
        sink.set_clock(tick, (t * HZ).fract());
        let frame = sink.free_frame(&view, look, size, upload)?;
        if i % 20 == 0 || i == 119 {
            let picks = sink.figure_pick();
            let animals = f.sim.fauna().view().animals;
            for figure in &picks.figures {
                let Some(animal) = animals.iter().find(|a| a.id == figure.id) else { continue };
                if !matches!(animal.founder, Some(Founder::Blind | Founder::Browser)) { continue; }
                let Some([x,y,_]) = view.project(figure.pos, size) else { continue };
                if x < 12. || y < 12. || x >= size.0 as f32 - 12. || y >= size.1 as f32 - 12. { continue; }
                let shown = [-4, 0, 4].into_iter().any(|dy| [-4, 0, 4].into_iter().any(|dx| {
                    sink.free_surface_at((x as i32 + dx) as u32, (y as i32 + dy) as u32)
                        .ok().flatten().and_then(|h| h.figure())
                        .and_then(|k| picks.figures.get(k).map(|f| f.id)) == Some(figure.id)
                }));
                if shown {
                    let (start, walked) = candidates.entry(figure.id).or_insert(([x,y], false));
                    *walked |= animal.state == State::Walking;
                    let distance = (x-start[0]).hypot(y-start[1]);
                    if *walked && distance > best.0 { best = (distance, figure.id, *start, [x,y]); }
                }
            }
        }
        pipe.put(&frame.rgba)?;
    }
    pipe.finish()?;
    run.note(format!("saved walk from tick {start} through {tick}: visible animal {} moves {:.1} px from {:?} to {:?}", best.1, best.0, best.2, best.3));
    ensure!(best.0 > 2., "no verified walking animal in view");
    Ok(())
}

fn main() -> Result<()> {
    // Stops the background pipeline builds and lets the shared device go before the process
    // exits (without it the driver was still compiling at exit: SIGSEGV / double free).
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let usage = "shredder_app_capture speeds|film|close|cost|smoke|size|poses|rig-compare|taa-walk|taa-rain|saved-walk OUT --config TOML [--root DIR] [--save DIR --cameras JSON] [--size WxHxD] [--shredders N] [--species S --count N --name NAME --warm S --pool S --before-models DIR --fine-off --models DIR --stills --before-rig DIR --before-per-world N --before-levels N]";
    let mode = argv.first().context(usage)?.clone();
    let out = PathBuf::from(argv.get(1).context(usage)?);
    let flag = |k: &str| argv.iter().position(|x| x == k).and_then(|i| argv.get(i + 1)).cloned();
    std::fs::create_dir_all(&out)?;
    let log_name = flag("--name").map_or_else(|| "log.txt".to_string(), |n| format!("log-{n}.txt"));
    let mut run = Run { out: out.clone(), log: String::new(), t0: Instant::now(), log_name };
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
    let n: usize = flag("--shredders").map_or(Ok(48), |s| s.parse())?;
    // The art lives in the main checkout's ignored art/gen/runs/: relative paths from `--root`.
    let root = PathBuf::from(flag("--root").unwrap_or_else(|| "/home/wrysk/wryskware/cubarium".into()));
    let rooted = |p: &Path| if p.is_relative() { root.join(p) } else { p.to_path_buf() };
    cfg.figures.plants = PlantDraw::Models;
    cfg.lighting = Lighting::Lit;
    cfg.render.fine.enabled = true;
    cfg.render.fine.detail = cubarium::voxel::FineDetail::Normal;
    cfg.render.fine.models_dir = rooted(&cfg.render.fine.models_dir);
    cfg.models_dir = rooted(&cfg.models_dir);
    cfg.textures_dir = rooted(&cfg.textures_dir);
    let mut rigs = cfg.render.fine.rig_entries();
    for r in rigs.values_mut() {
        r.dir = rooted(&r.dir);
    }
    cfg.render.fine.rigs = rigs;
    cfg.render.fine.rig_dir = None;
    cfg.render.fine.rig_per_world = None;
    run.note(format!("{mode}: config {}, world {}x{}x{}, rigs {:?}", config.display(), cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth, cfg.render.fine.rigs));
    if mode != "speeds" {
        cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    }
    match mode.as_str() {
        "saved-walk" => saved_walk(&cfg, Path::new(&flag("--save").context("--save directory")?),
            Path::new(&flag("--cameras").context("--cameras file")?), &mut run)?,
        "taa-walk" | "taa-rain" => temporal_walk(&cfg, &mut run, n, flag("--resolve").as_deref().unwrap_or("off"), mode == "taa-rain")?,
        "speeds" => speeds(&cfg, &mut run, n, flag("--seconds").map_or(Ok(60.0), |s| s.parse())?)?,
        "film" => films(&cfg, &mut run, n, false, false)?,
        "close" => films(&cfg, &mut run, n, true, false)?,
        "cost" => cost(&cfg, &mut run, n, false)?,
        "size" => {
            let species = flag("--species").unwrap_or_else(|| "littershredder".into());
            ensure!(species == "littershredder" || species == "frondgrazer", "--species littershredder|frondgrazer");
            let name = flag("--name").context("--name NAME")?;
            let warm_s = flag("--warm").map_or(Ok(20.0), |s| s.parse())?;
            let pool_s = flag("--pool").map_or(Ok(90.0), |s| s.parse())?;
            let before = rooted(Path::new(&flag("--before-models").context("--before-models DIR (the coarse models before SIZE-TRUE)")?));
            let fine_off = argv.iter().any(|a| a == "--fine-off");
            size_film(&cfg, &mut run, species == "frondgrazer", flag("--count").map_or(Ok(8), |s| s.parse())?, &name, warm_s, pool_s, flag("--litter").map_or(Ok(0.06), |s| s.parse())?, &before, fine_off)?
        }
        "rig-compare" => {
            let species = flag("--species").unwrap_or_else(|| "littershredder".into());
            ensure!(species == "littershredder" || species == "frondgrazer", "--species littershredder|frondgrazer");
            let name = flag("--name").context("--name NAME")?;
            let before = rooted(Path::new(&flag("--before-rig").context("--before-rig DIR (the rig before)")?));
            let per = flag("--before-per-world").map(|s| s.parse()).transpose()?;
            let levels = flag("--before-levels").map(|s| s.parse()).transpose()?;
            let warm_s = flag("--warm").map_or(Ok(20.0), |s| s.parse())?;
            let span_s = flag("--span").map_or(Ok(30.0), |s| s.parse())?;
            let litter = flag("--litter").map_or(Ok(0.06), |s| s.parse())?;
            rig_compare(&cfg, &mut run, species == "frondgrazer", flag("--count").map_or(Ok(6), |s| s.parse())?, &name, warm_s, span_s, litter, &before, per, levels)?
        }
        "poses" => {
            let models = flag("--models").map(|m| rooted(Path::new(&m)));
            if argv.iter().any(|a| a == "--stills") {
                poses_stills(&cfg, &mut run, models.as_deref())?;
            } else {
                let name = flag("--name").context("--name NAME")?;
                let warm_s = flag("--warm").map_or(Ok(20.0), |s| s.parse())?;
                let pool_s = flag("--pool").map_or(Ok(60.0), |s| s.parse())?;
                poses_film(&cfg, &mut run, &name, models.as_deref(), warm_s, pool_s)?;
            }
        }
        "smoke" => {
            films(&cfg, &mut run, n, false, true)?;
            cost(&cfg, &mut run, n, true)?;
        }
        _ => anyhow::bail!("{usage}"),
    }
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    Ok(())
}
