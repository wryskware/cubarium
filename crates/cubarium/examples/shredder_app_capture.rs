//! SHREDDER-APP (2026-11-27): the app's fine pass with **a fine rig per species**, the
//! frondgrazer and the littershredder, on a small founded fixture, headless (never a window).
//! Built with `--features rtx` (the app's hardware sun where the device has ray queries).
//!
//! ```text
//! shredder_app_capture speeds|film|close|cost|smoke|taa-walk|taa-rain OUT --config TOML [--root DIR] [--size WxHxD] [--shredders N]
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

struct Fixture {
    sim: Sim,
    centre: [f64; 2],
    ground: u32,
    shredders: Vec<u64>,
    grazers: Vec<u64>,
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
                let organic = 0.06;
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
    let grazers = (0..2).map(|_| put(&mut fauna, Founder::Browser, StartingStores::FULL, 4.0)).collect::<Result<Vec<_>>>()?;
    run.note(format!("patch at ({:.1}, {:.1}), ground {ground}; litter on {litter} faces; {} littershredders, {} frondgrazers", centre[0], centre[1], shredders.len(), grazers.len()));
    let mut sim = Sim::ambient(world, flora, fauna, params.sim_config());
    sim.world_mut().set_water_every(1);
    Ok(Fixture { sim, centre, ground, shredders, grazers })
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
    frame_with_look(sink, f, ticks, last, film0, t, view, size, free_cam::app_look())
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
    let ids: std::collections::HashSet<u64> = f.shredders.iter().copied().collect();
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

fn body_at(f: &Fixture, animals: &[Animal], id: u64) -> Option<[f32; 3]> {
    let v = f.sim.world().config().voxel_m;
    animals.iter().find(|a| a.id == id).map(|a| [(a.pose.x / v) as f32, (a.pose.y_m / v) as f32 + 0.3, (a.pose.z / v) as f32])
}

fn states(f: &Fixture, animals: &[Animal]) -> String {
    let mut by: BTreeMap<String, usize> = BTreeMap::new();
    for a in animals.iter().filter(|a| f.shredders.contains(&a.id)) {
        *by.entry(format!("{:?}", a.state)).or_default() += 1;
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
    let mut look = free_cam::app_look();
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

fn main() -> Result<()> {
    // Stops the background pipeline builds and lets the shared device go before the process
    // exits (without it the driver was still compiling at exit: SIGSEGV / double free).
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let usage = "shredder_app_capture speeds|film|close|cost|smoke|taa-walk|taa-rain OUT --config TOML [--root DIR] [--size WxHxD] [--shredders N]";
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
        "taa-walk" | "taa-rain" => temporal_walk(&cfg, &mut run, n, flag("--resolve").as_deref().unwrap_or("off"), mode == "taa-rain")?,
        "speeds" => speeds(&cfg, &mut run, n, flag("--seconds").map_or(Ok(60.0), |s| s.parse())?)?,
        "film" => films(&cfg, &mut run, n, false, false)?,
        "close" => films(&cfg, &mut run, n, true, false)?,
        "cost" => cost(&cfg, &mut run, n, false)?,
        "smoke" => {
            films(&cfg, &mut run, n, false, true)?;
            cost(&cfg, &mut run, n, true)?;
        }
        _ => anyhow::bail!("{usage}"),
    }
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    Ok(())
}
