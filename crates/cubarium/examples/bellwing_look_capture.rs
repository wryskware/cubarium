//! BELLWING-LOOK (2026-12-06): the bellwing's new fine rig and its nectar pigment in the app's
//! fine pass, headless (never a window). Built with `--features rtx`.
//!
//! ```text
//! bellwing_look_capture sheet|film|smoke OUT --config TOML [--root DIR] [--bellwing-rig DIR] [--size WxHxD] [--gain G]
//! ```
//!
//! The fixture: the config's world founded small (160 x 160, seed 53, 11:00) with its own
//! founders, run [`WARM_S`] (four hours of its 24-hour clock, so 15:00) so the first bloomcrowns flower and
//! the bellwings wake and sip; nothing is placed or steered. The flower is where the longest sip
//! of the recorded pool happens. (A fresh world's bloomcrowns are not in flower, and a bellwing
//! spends most of the day perched: with no warm-up no bellwing is flying by a flower.)
//! The camera is the app's free camera (perspective, 35 degrees of view) at the game's
//! 45-degree pitch, in the app's default look ([`free_cam::app_look`]).
//!
//! - `sheet OUT`: stills (`OUT/stills/*.png`) for `bellwing_look_sheet.py`: today's coarse
//!   bellwing and the new one at the closest zoom and at the opening zoom (a lap across); the
//!   new one at pigment none, half and full magenta and amber (`render.fine.pigment_override`);
//!   one hovering by the flower (seen clear of crowns where one is), one sipping and one
//!   perched (each its own pigment), all framed away from the ring's seams ([`off_seam`]).
//! - `film OUT [--gain G]`: 14 s real time, 1920 x 1080 (`bellwing-move.mkv`, lossless): the
//!   first bellwing found that flies in and sips at a bloomcrown, its magenta rising, followed
//!   from a quarter of the film before its sip; after the warm-up the pigment gain is `G` times
//!   the shipped one (`fauna.founders.bellwing.pigment.gain`) so the lip turns within the film.
//! - `world5 OUT --save DIR`: a bellwing as it is in a saved world (the owner's World 5) at the
//!   opening and the closest zoom (`world5-opening.png`, `world5-closest.png`).
//! - `probe OUT [--seconds S] [--every E]`: no GPU; what the bellwings do, every `E` seconds.
//! - `smoke OUT`: both at 320 x 180, a few frames.
//!
//! BELLWING-PERCH (2026-12-06): what a landed bellwing looks like, one set of pictures per
//! option of `render.fine.bellwing_perch` (hover, folded, idle), the same bodies, ticks and
//! cameras in each:
//! - `perch OUT`: stills `OUT/stills/<option>-close.png` (a perched bellwing at the closest
//!   zoom), `-turn.png` (the same a quarter turn round), `-middle.png` (the perched bellwing
//!   with the most perched neighbours, 12 voxels across), and `-under.png` / `-wall.png` when
//!   one hangs under a roof or clings to a wall (BELLWING-WALL: with `-wall-close.png` and
//!   `-wall-turn.png`; with none clinging, one is put on a wall: [`place_on_wall`]).
//! - `perch-world5 OUT --save DIR`: `<option>-world5.png`, perched bellwings in the saved
//!   world, 7 voxels across.
//! - `perch-film OUT`: `<option>.mkv` (lossless, real time, 960 x 720): the first bellwing
//!   found that lands, rests 2 to 15 s and takes off again, from a camera fixed on its perch.
//!   A rest longer than `SHOW_REST` s plays its first and last half of that and cuts the middle;
//!   `OUT/cut.txt` then says where (film seconds) and how much, for the film's label.
#![forbid(unsafe_code)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{Offscreen, OffscreenOptions, SinkTarget, VoxelGpuSink};
use cubarium::voxel::figure::PlantDraw;
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreView};
use cubarium_voxel_fauna::{Animal, FaunaView, Founder, MobilityMode};
use cubarium_voxel_flora::{FloraView, Species};
use cubarium_voxel_sim::{Sim, SimConfig};

const FPS: u32 = 60;
const HZ: f64 = cubarium_voxel::TICK_HZ as f64;
const PITCH: f32 = 45.0;
const YAW: f32 = 25.0;
/// The warm-up before the pool is recorded, seconds of sim time: the probe (`probe`) found the
/// first bloomcrown sips about 2 minutes in, two to four bellwings sipping at once from 7, and
/// 3 to 12 bloomcrowns in flower (not 2) from 19 to 25 minutes, so sips away from the seam.
const WARM_S: f64 = 1200.0;
/// The film's framing: voxels across the picture, and how far above the body's anchor it aims.
const FILM_ACROSS: f32 = 7.0;
const FILM_LIFT: f32 = 0.9;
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

struct Fixture {
    sim: Sim,
    /// Where the pictures are centred: the sip site, once picked.
    flower: [f32; 3],
}

fn is_bellwing(a: &Animal) -> bool {
    a.founder == Some(Founder::Bellwing)
}

fn fixture(cfg: &VoxelConfig, gain: f64, warm_s: f64, run: &mut Run) -> Result<Fixture> {
    let mut params = cfg.sim.clone();
    params.world.day.start_hour = 11.0;
    if gain != 1.0 {
        let founders = params.fauna.entry("founders").or_insert_with(|| toml::Value::Table(Default::default()));
        let bw = founders.as_table_mut().context("[fauna.founders]")?.entry("bellwing").or_insert_with(|| toml::Value::Table(Default::default()));
        let pg = bw.as_table_mut().context("[fauna.founders.bellwing]")?.entry("pigment").or_insert_with(|| toml::Value::Table(Default::default()));
        pg.as_table_mut().context("pigment")?.insert("gain".into(), toml::Value::Float(GAIN * gain));
    }
    let prepared = cubarium_session::prepare_new(&params, &cubarium_session::WorldSpec { seed: Some(53), ..Default::default() })?;
    let (world, flora, fauna) = (prepared.world, prepared.flora, prepared.fauna);
    ensure!(gain == 1.0 || (fauna.config().founder(Founder::Bellwing).pigment.gain - GAIN * gain).abs() < 1e-9, "the gain did not take");
    let mut sim = Sim::ambient(world, flora, fauna, params.sim_config());
    sim.world_mut().set_water_every(1);
    let mut f = Fixture { sim, flower: [0.0; 3] };
    for _ in 0..(warm_s * HZ) as usize {
        f.sim.step();
    }
    let c = f.sim.world().config().clone();
    let fv = f.sim.flora().view();
    let blooms = fv.stands.iter().filter(|s| s.species == Species::Bloomcrown);
    let flowering = blooms.clone().filter(|s| s.crop.phase == cubarium_voxel_flora::CropPhase::Flower).count();
    run.note(format!("world {}x{}x{}, warmed {warm_s} s: {} bellwings, {flowering} of {} bloomcrowns in flower", c.width, c.height, c.depth,
        f.sim.fauna().view().animals.iter().filter(|a| is_bellwing(a)).count(), blooms.count()));
    Ok(f)
}

fn record(f: &mut Fixture, ticks: usize) -> Vec<Vec<Animal>> {
    (0..ticks).map(|_| {
        f.sim.step();
        f.sim.fauna().view().animals.to_vec()
    }).collect()
}

/// Voxels a picture's subject keeps from the ring's seams.
const SEAM_MARGIN: f32 = 8.0;

/// Whether `p` is at least [`SEAM_MARGIN`] from the ring's seams. The fine pass picks an
/// instance's level from its first lap's place (`FinePass` `level_pick(pos)`), so a body across
/// a seam from the camera's focus is drawn at the coarsest level however near it is: the
/// pictures are framed away from the seams.
fn off_seam(f: &Fixture, p: [f32; 3]) -> bool {
    let c = f.sim.world().config();
    let inside = |v: f32, span: f32| v >= SEAM_MARGIN && v <= span - SEAM_MARGIN;
    inside(p[0], c.width as f32) && (!c.topology.wraps_z() || inside(p[2], c.depth as f32))
}

/// The longest sipping bout of any bellwing in `ticks` away from the seams: its middle tick
/// and the body.
fn longest_sip(f: &Fixture, ticks: &[Vec<Animal>]) -> Option<(usize, u64)> {
    let mut open = std::collections::HashMap::<u64, usize>::new();
    let mut best: Option<(usize, usize, u64)> = None;
    let close = |best: &mut Option<(usize, usize, u64)>, id: u64, start: usize, end: usize| {
        if best.is_none_or(|b| end - start > b.0) {
            *best = Some((end - start, start, id));
        }
    };
    for (k, animals) in ticks.iter().enumerate() {
        let now: std::collections::HashSet<u64> = animals.iter()
            .filter(|a| is_bellwing(a) && eating(a) && body_at(f, animals, a.id).is_some_and(|p| off_seam(f, p)))
            .map(|a| a.id).collect();
        for &id in &now {
            open.entry(id).or_insert(k);
        }
        let ended: Vec<(u64, usize)> = open.iter().filter(|(id, _)| !now.contains(id)).map(|(&id, &s)| (id, s)).collect();
        for (id, start) in ended {
            open.remove(&id);
            close(&mut best, id, start, k);
        }
    }
    for (id, start) in open {
        close(&mut best, id, start, ticks.len());
    }
    best.map(|(len, start, id)| (start + len / 2, id))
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

/// Whether the camera at `dist` voxels from `p` (the game's yaw and pitch) sees the body with
/// no terrain cell or plant crown between them, and no lanternberry (a light) within 6 voxels.
fn clear_view(f: &Fixture, p: [f32; 3], dist: f32) -> bool {
    clear_view_from(f, p, dist, YAW)
}

/// [`clear_view`] from the game's pitch at `yaw` degrees.
fn clear_view_from(f: &Fixture, p: [f32; 3], dist: f32, yaw: f32) -> bool {
    view_blocker(f, p, dist, yaw, 0.0, true).is_none()
}

/// What stands between the camera at `dist` voxels from `p` (the game's pitch, `yaw` degrees)
/// and `p`: a terrain cell or a plant crown on the line (the line's last `skip` voxels, the
/// body's own perch, not counted), or with `lantern` a lanternberry (a light) within 6 voxels.
/// None when nothing does.
fn view_blocker(f: &Fixture, p: [f32; 3], dist: f32, yaw: f32, skip: f32, lantern: bool) -> Option<String> {
    let eye = CoreCamera::perspective(p, yaw, PITCH, free_cam::FOV_Y_DEG, dist).eye();
    let wv = f.sim.world().view();
    let c = f.sim.world().config();
    let (w, d) = (c.width as f32, c.depth as f32);
    let fl = f.sim.flora();
    let fc = fl.config();
    let near = |a: f32, b: f32, span: f32| {
        let x = (a - b).abs() % span;
        x.min(span - x)
    };
    let steps = (dist / 0.25) as usize;
    let len = eye.iter().zip(p).map(|(e, q)| (q - e) * (q - e)).sum::<f32>().sqrt().max(1e-6);
    let line: Vec<[f32; 3]> = (0..steps)
        .map(|i| i as f32 / steps as f32)
        .filter(|t| (1.0 - t) * len >= skip)
        .map(|t| std::array::from_fn(|j| eye[j] + (p[j] - eye[j]) * t))
        .collect();
    for q in &line {
        if q[1] < 0.0 || q[1] >= c.height as f32 {
            continue;
        }
        if q[2] >= 0.0 && q[2] < d && wv.is_solid(q[0].floor() as i64, q[1].floor() as u32, q[2].floor() as u32) {
            return Some(format!("terrain at {:?}", q.map(|v| v.floor())));
        }
    }
    for st in fl.view().stands {
        let sc = fc.species(st.species);
        let (h, r) = (sc.crown_height(st.wood, c.voxel_m) as f32, sc.crown_radius(st.wood, c.voxel_m) as f32);
        let (sx, sy, sz) = (st.site.x as f32 + 0.5, st.site.y as f32, st.site.z as f32 + 0.5);
        if lantern && st.species == cubarium_voxel_flora::Species::Lanternberry && near(p[0], sx, w).hypot(near(p[2], sz, d)) < 6.0 {
            return Some(format!("a lanternberry at {:?} within 6 voxels", st.site));
        }
        if line.iter().any(|q| near(q[0], sx, w).hypot(near(q[2], sz, d)) < r + 0.75 && q[1] > sy - 1.0 && q[1] < sy + h + 1.0) {
            return Some(format!("the crown of the {:?} at {:?}", st.species, st.site));
        }
    }
    None
}

/// A tick and body: flying, not sipping, within `reach` voxels of the flower, seen clear from
/// 6 voxels (the widest close panel) — the nearest such moment to the middle of the pool.
fn pick(f: &Fixture, ticks: &[Vec<Animal>], reach: f32, clear: bool) -> Option<(usize, u64)> {
    let mut best: Option<(usize, u64, f32)> = None;
    for (k, animals) in ticks.iter().enumerate().step_by(4) {
        for a in animals.iter().filter(|a| is_bellwing(a) && a.mobility.mode == MobilityMode::Fly && !eating(a)) {
            let Some(at) = body_at(f, animals, a.id) else { continue };
            if !off_seam(f, at) {
                continue;
            }
            let p = unwrap(f, at, f.flower);
            let dist = (p[0] - f.flower[0]).hypot(p[2] - f.flower[2]);
            if dist > reach {
                continue;
            }
            let score = (k as f32 - ticks.len() as f32 / 2.0).abs() + 10.0 * dist;
            if best.is_none_or(|b| score < b.2) && (!clear || clear_view(f, at, 6.0)) {
                best = Some((k, a.id, score));
            }
        }
    }
    best.map(|b| (b.0, b.1))
}

fn sheet(cfg: &VoxelConfig, run: &mut Run, smoke: bool) -> Result<()> {
    let mut f = fixture(cfg, 1.0, if smoke { 1.0 } else { WARM_S }, run)?;
    let ticks = record(&mut f, if smoke { 40 } else { (90.0 * HZ) as usize });
    let sip = longest_sip(&f, &ticks);
    if let Some((k, id)) = sip {
        f.flower = body_at(&f, &ticks[k], id).context("the sipper")?;
    } else {
        let fv = f.sim.flora().view();
        let stand = fv.stands.iter().filter(|s| s.species == Species::Bloomcrown).max_by(|a, b| a.nectar.total_cmp(&b.nectar)).context("no bloomcrown")?;
        f.flower = [stand.site.x as f32 + 0.5, stand.site.y as f32 + 1.0, stand.site.z as f32 + 0.5];
    }
    run.note(format!("the flower (the longest sip's site): {:?}", f.flower));
    // Hovering: flying, not sipping, by the flower; else flying anywhere.
    let fly = pick(&f, &ticks, 3.0, true).or_else(|| pick(&f, &ticks, 30.0, true)).or_else(|| pick(&f, &ticks, f32::MAX, true))
        .inspect(|_| run.note("hovering: seen clear"))
        .or_else(|| pick(&f, &ticks, f32::MAX, false))
        .context("no bellwing flew in the pool")?;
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
    for a in ticks[fly.0].iter().filter(|a| is_bellwing(a)) {
        let p = unwrap(&f, at(fly.0, a.id), fly_at);
        let d = (0..3).map(|j| (p[j] - fly_at[j]).powi(2)).sum::<f32>().sqrt();
        if d < 12.0 {
            run.note(format!("  bellwing {} {d:.1} vox from the hovering one: {:?}/{:?} at {p:?}", a.id, a.mobility.mode, a.state));
        }
    }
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
    run.note(format!("hovering: fine levels drawn {:?}", sink.free_fine_picks().iter().map(|pk| pk.level).collect::<Vec<_>>()));
    // A perched one (landed bellwings hold the still hovering pose), the nearest to the hoverer.
    let perched = ticks[fly.0].iter().filter(|a| is_bellwing(a) && a.mobility.mode == MobilityMode::Perched && body_at(&f, &ticks[fly.0], a.id).is_some_and(|p| off_seam(&f, p)))
        .map(|a| (a.id, unwrap(&f, at(fly.0, a.id), fly_at)))
        .min_by(|a, b| {
            let d = |p: [f32; 3]| (p[0] - fly_at[0]).hypot(p[2] - fly_at[2]);
            d(a.1).total_cmp(&d(b.1))
        });
    if let Some((id, p)) = perched {
        run.note(format!("perched body {id} at {p:?}"));
        t = still(&mut sink, &f, &ticks, &mut last, film0, fly.0, t, &camera(p, 6.0, size), size, &dir.join("perched.png"))?;
        run.note(format!("perched: fine levels drawn {:?}", sink.free_fine_picks().iter().map(|pk| pk.level).collect::<Vec<_>>()));
    }
    if let Some((k, id)) = sip {
        let p = unwrap(&f, at(k, id), f.flower);
        let a = ticks[k].iter().find(|a| a.id == id).context("the sipper")?;
        run.note(format!("sipping body {id} at tick {k}: pigment {:?}, state {:?}", a.pigment, a.state));
        note_flowers(&f, &ticks[k], id, run);
        still(&mut sink, &f, &ticks, &mut last, film0, k, t, &camera(p, 6.0, size), size, &dir.join("sipping.png"))?;
    } else {
        run.note("no bellwing sipped in the pool: no sipping still");
    }
    Ok(())
}

/// What the bellwings do (no GPU), every `every` seconds of sim time: their modes and states,
/// how many sip, and the bloomcrowns in flower and holding nectar.
fn probe(cfg: &VoxelConfig, run: &mut Run, seconds: f64, every: f64) -> Result<()> {
    let mut f = fixture(cfg, 1.0, 0.0, run)?;
    for s in 0..((seconds / every) as usize) {
        let ticks = record(&mut f, (HZ * every) as usize);
        let animals: Vec<&Animal> = ticks.last().context("no tick")?.iter().filter(|a| is_bellwing(a)).collect();
        let mut modes = std::collections::BTreeMap::<String, usize>::new();
        for a in &animals {
            *modes.entry(format!("{:?}/{:?}", a.mobility.mode, a.state)).or_default() += 1;
        }
        let sipping_ticks: usize = ticks.iter().map(|t| t.iter().filter(|a| is_bellwing(a) && eating(a)).count()).sum();
        let fv = f.sim.flora().view();
        let blooms: Vec<_> = fv.stands.iter().filter(|s| s.species == Species::Bloomcrown).collect();
        let flowering = blooms.iter().filter(|s| s.crop.phase == cubarium_voxel_flora::CropPhase::Flower).count();
        let with = blooms.iter().filter(|s| s.nectar > 0.0).count();
        run.note(format!(
            "t {:5.0} s: {} bellwings {modes:?}; {sipping_ticks} body-ticks sipping in the window; bloomcrowns {} ({flowering} in flower, {with} holding nectar)",
            (s + 1) as f64 * every, animals.len(), blooms.len()
        ));
    }
    Ok(())
}

/// Where bellwings sip (no GPU): after `warm_s`, for `seconds`, each sipping body-tick at a
/// stand (its `last_bloom`), the body's anchor against the stand's site and crown, by species.
fn sips(cfg: &VoxelConfig, run: &mut Run, warm_s: f64, seconds: f64) -> Result<()> {
    let f = fixture(cfg, 1.0, warm_s, run)?;
    let mut f = f;
    let fc = f.sim.flora().config().clone();
    let vm = f.sim.world().config().voxel_m;
    let mut rows: std::collections::BTreeMap<String, Vec<(f32, f32, f32)>> = Default::default();
    let mut vine = 0usize;
    let mut examples = Vec::new();
    for _ in 0..(seconds * HZ) as usize {
        let animals = record(&mut f, 1).pop().context("no tick")?;
        let fv = f.sim.flora().view();
        for a in animals.iter().filter(|a| is_bellwing(a) && eating(a) && a.mobility.mode == MobilityMode::Fly) {
            match a.last_bloom {
                Some(cubarium_voxel_fauna::Bloom::Stand(site)) => {
                    let Some(st) = fv.stand_at(site) else { continue };
                    let Some(p) = body_at(&f, &animals, a.id) else { continue };
                    let q = unwrap(&f, [site.x as f32 + 0.5, site.y as f32, site.z as f32 + 0.5], p);
                    let sc = fc.species(st.species);
                    let top = site.y as f32 + sc.crown_height(st.wood, vm) as f32;
                    let across = (q[0] - p[0]).hypot(q[2] - p[2]);
                    let anchor_y = p[1] - 0.8;
                    rows.entry(format!("{:?}", st.species)).or_default().push((across, anchor_y - top, anchor_y - site.y as f32));
                    if examples.len() < 6 && (across > 3.0 || (anchor_y - top).abs() > 3.0) {
                        examples.push(format!("body {} at {p:?} sips {:?} at {site:?} (crown top y {top:.1})", a.id, st.species));
                    }
                }
                Some(cubarium_voxel_fauna::Bloom::Vine(_)) => vine += 1,
                None => {}
            }
        }
    }
    for (sp, v) in &rows {
        let mut a: Vec<f32> = v.iter().map(|r| r.0).collect();
        let mut t: Vec<f32> = v.iter().map(|r| r.1).collect();
        a.sort_by(f32::total_cmp);
        t.sort_by(f32::total_cmp);
        let q = |x: &[f32], k: f32| x[((x.len() - 1) as f32 * k) as usize];
        run.note(format!("{sp}: {} sipping body-ticks; across the site: median {:.1}, max {:.1} vox; anchor above the crown top: min {:.1}, median {:.1}, max {:.1} vox",
            v.len(), q(&a, 0.5), q(&a, 1.0), q(&t, 0.0), q(&t, 0.5), q(&t, 1.0)));
    }
    run.note(format!("vine sips: {vine} body-ticks"));
    for e in examples {
        run.note(format!("  far: {e}"));
    }
    Ok(())
}

/// A bellwing as it is in a saved world (World 5): a few seconds stepped so the bodies move,
/// one picked (sipping, else flying, else any), drawn at the opening and the closest zoom.
fn world5(cfg: &VoxelConfig, run: &mut Run, save: &Path, smoke: bool) -> Result<()> {
    let s = cubarium_session::store::load_save(save)?;
    run.note(format!("loaded {} (tick {})", save.display(), s.world.tick()));
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let mut f = Fixture { sim, flower: [0.0; 3] };
    let ticks = record(&mut f, if smoke { 4 } else { HZ as usize });
    let k = ticks.len() - 1;
    let animals = &ticks[k];
    let bw: Vec<&Animal> = animals.iter().filter(|a| is_bellwing(a)).collect();
    let open = |a: &&Animal| body_at(&f, animals, a.id).is_some_and(|p| off_seam(&f, p));
    let rank = |a: &Animal| match (a.mobility.mode == MobilityMode::Fly, eating(a)) {
        (true, true) => 0,
        (true, false) => 1,
        _ => 2,
    };
    let mut modes = std::collections::BTreeMap::<String, usize>::new();
    for a in &bw {
        *modes.entry(format!("{:?}/{:?}", a.mobility.mode, a.state)).or_default() += 1;
    }
    run.note(format!("the bellwings: {modes:?}"));
    let mut cands: Vec<&Animal> = bw.iter().copied().filter(|a| open(a)).collect();
    cands.sort_by_key(|a| rank(a));
    // The first, by rank, seen clear from 6 voxels; else the first.
    let a = *cands.iter().find(|a| body_at(&f, animals, a.id).is_some_and(|p| clear_view(&f, p, 6.0)))
        .inspect(|_| run.note("seen clear"))
        .or_else(|| cands.first())
        .context("no bellwing in the save")?;
    let c = f.sim.world().config().clone();
    run.note(format!("world {}x{}x{}: {} bellwings; drawing body {} ({:?}/{:?}, pigment {:?})", c.width, c.height, c.depth, bw.len(), a.id, a.mobility.mode, a.state, a.pigment));
    let p = body_at(&f, animals, a.id).context("the body")?;
    f.flower = p;
    let mut sink = new_sink(cfg, &f)?;
    stage(&mut sink, &f, &ticks[0], 1000)?;
    warm(&mut sink, &f, &ticks, run)?;
    let size = if smoke { (320, 180) } else { (1280, 720) };
    let dir = run.out.join("stills");
    std::fs::create_dir_all(&dir)?;
    let film0 = Instant::now();
    let mut last = None;
    let t = still(&mut sink, &f, &ticks, &mut last, film0, k, 0.0, &closest(p, size), size, &dir.join("world5-closest.png"))?;
    still(&mut sink, &f, &ticks, &mut last, film0, k, t, &camera(p, c.width as f32, size), size, &dir.join("world5-opening.png"))?;
    run.note(format!("world5: fine {:?}", sink.fine_stats()));
    Ok(())
}

/// Where body `id` sips from: the nearest bloomcrown and lanternberry stands to it, their
/// crowns' tops and the body's height (world voxels).
fn note_flowers(f: &Fixture, animals: &[Animal], id: u64, run: &mut Run) {
    let Some(p) = body_at(f, animals, id) else { return };
    let fl = f.sim.flora();
    let fc = fl.config();
    let vm = f.sim.world().config().voxel_m;
    for sp in [Species::Bloomcrown, Species::Lanternberry] {
        let near = fl.view().stands.iter().filter(|s| s.species == sp).map(|s| {
            let q = unwrap(f, [s.site.x as f32 + 0.5, s.site.y as f32, s.site.z as f32 + 0.5], p);
            ((q[0] - p[0]).hypot(q[2] - p[2]), s)
        }).min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((d, s)) = near {
            let sc = fc.species(sp);
            run.note(format!("  nearest {sp:?}: {d:.1} vox across, ground y {}, crown top y {:.1}, radius {:.1}, phase {:?}, nectar {:.4}; the body at y {:.1}",
                s.site.y, s.site.y as f64 + sc.crown_height(s.wood, vm), sc.crown_radius(s.wood, vm), s.crop.phase, s.nectar, p[1] - 0.8));
        }
    }
}

fn film(cfg: &VoxelConfig, run: &mut Run, gain: f64, smoke: bool) -> Result<()> {
    // Warmed at the shipped gain (a pigment fades over days: a sped-up warm-up would leave
    // every bellwing that has sipped already magenta); the gain sped up from the search on.
    let mut f = fixture(cfg, 1.0, if smoke { 1.0 } else { WARM_S }, run)?;
    if gain != 1.0 {
        let mut c = f.sim.fauna().config().clone();
        c.founders[Founder::Bellwing.index()].pigment.gain = GAIN * gain;
        f.sim.fauna_mut().replace_config(c).map_err(anyhow::Error::msg)?;
        ensure!((f.sim.fauna().config().founder(Founder::Bellwing).pigment.gain - GAIN * gain).abs() < 1e-9, "the gain did not take");
    }
    let film_s = if smoke { 1.0 } else { 14.0 };
    let n = (film_s * HZ) as usize;
    // The sim runs on (at most `SEARCH_S`) until a bellwing away from the seams flies in and
    // sips at a bloomcrown: its first sip a quarter to a half into the last `n` ticks, its
    // magenta up by `RISE` over them. The film is those ticks.
    const SEARCH_S: f64 = 900.0;
    const RISE: f32 = 0.25;
    let mut ring: std::collections::VecDeque<Vec<Animal>> = std::collections::VecDeque::new();
    let mut found = None;
    let limit = if smoke { 2 * n } else { (SEARCH_S * HZ) as usize };
    for step in 0..limit {
        ring.extend(record(&mut f, 1));
        if ring.len() > n + 1 {
            ring.pop_front();
        }
        if ring.len() <= n || step % 10 != 0 {
            continue;
        }
        let (first, newest) = (&ring[0], &ring[n]);
        for b in newest.iter().filter(|a| is_bellwing(a)) {
            let Some(a) = first.iter().find(|a| a.id == b.id) else { continue };
            let rise = b.pigment[0] - a.pigment[0];
            if rise < RISE || smoke {
                continue;
            }
            let sip = (0..=n).find(|&k| ring[k].iter().any(|x| x.id == b.id && eating(x)));
            let off = (0..=n).step_by(10).all(|k| body_at(&f, &ring[k], b.id).is_some_and(|p| off_seam(&f, p)));
            if off && sip.is_some_and(|k| k >= n / 4 && k <= n / 2) {
                found = Some((b.id, rise, sip.unwrap_or(0)));
                break;
            }
        }
        if found.is_some() {
            run.note(format!("found after {:.0} s of search", step as f64 / HZ));
            break;
        }
    }
    let (hero, rise, sip) = match found {
        Some(x) => x,
        None if smoke => (ring[n].iter().find(|a| is_bellwing(a)).context("no bellwing")?.id, 0.0, 0),
        None => anyhow::bail!("no bellwing sipped at a bloomcrown away from the seams in {SEARCH_S} s"),
    };
    let pool: Vec<Vec<Animal>> = ring.into_iter().collect();
    f.flower = body_at(&f, &pool[sip], hero).context("the hero")?;
    let k0 = 0;
    run.note(format!("film: body {hero}, first sip {:.1} s in, magenta rise {rise:.2}, gain x{gain} after the warm-up", sip as f64 / HZ));
    note_flowers(&f, &pool[sip], hero, run);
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
        // The drawn bell sits about a voxel above the body's anchor (the sipping pose hangs
        // from the siphon's tip), so the camera looks that much higher.
        let aim = [focus[0], focus[1] + FILM_LIFT, focus[2]];
        let fr = frame(&mut sink, &f, &ticks, &mut last, film0, k, t, &camera(aim, FILM_ACROSS, size), size, free_cam::app_look())?;
        pipe.put(&fr.rgba)?;
        if i % 60 == 0 {
            let body = ticks[k].iter().find(|x| x.id == hero);
            notes.push(format!("{t:.0}s {:?} {:?}/{:?}{}", body.map(|x| x.pigment), body.map(|x| x.mobility.mode), body.map(|x| x.state), body.map_or("", |x| if eating(x) { " sipping" } else { "" })));
        }
    }
    pipe.finish()?;
    run.note(format!("film written ({frames} frames); pigment by second: {}", notes.join("; ")));
    Ok(())
}

// --- BELLWING-PERCH -----------------------------------------------------------------------

use cubarium::voxel::BellwingPerch;
use cubarium_voxel_fauna::PerchKind;

/// How far above a landed body's anchor the perch pictures aim (the settled bell is 0.84
/// voxels tall, the hovering one stands 0.65 to 1.5 above the anchor).
const PERCH_LIFT: f32 = 0.6;

fn anchor_at(f: &Fixture, a: &Animal) -> [f32; 3] {
    let v = f.sim.world().config().voxel_m;
    [(a.pose.x / v) as f32, (a.pose.y_m / v) as f32, (a.pose.z / v) as f32]
}

fn lifted(p: [f32; 3]) -> [f32; 3] {
    [p[0], p[1] + PERCH_LIFT, p[2]]
}

fn perch_kind(a: &Animal) -> Option<PerchKind> {
    (a.mobility.mode == MobilityMode::Perched).then(|| a.mobility.perch.map(|p| p.kind)).flatten()
}

/// An adult near its full size (the fine pass draws a species' largest size bin alone).
fn grown(f: &Fixture, a: &Animal) -> bool {
    a.body >= 0.9 * f.sim.fauna().config().founder(Founder::Bellwing).core.body_max
}

/// The landed bellwings of `animals` away from the seams: (body, anchor, perch kind), and a
/// note of how many hold each kind of perch.
fn landed<'a>(f: &Fixture, animals: &'a [Animal], run: &mut Run) -> Vec<(&'a Animal, [f32; 3], PerchKind)> {
    let mut kinds = std::collections::BTreeMap::<String, usize>::new();
    let mut out = Vec::new();
    for a in animals.iter().filter(|a| is_bellwing(a)) {
        *kinds.entry(format!("{:?}/{:?}/{}", a.mobility.mode, a.state, perch_kind(a).map_or("-", PerchKind::name))).or_default() += 1;
        if let Some(kind) = perch_kind(a) {
            let p = anchor_at(f, a);
            if off_seam(f, p) && grown(f, a) {
                out.push((a, p, kind));
            }
        }
    }
    run.note(format!("the bellwings (mode/state/perch): {kinds:?}; {} landed, grown and away from the seams", out.len()));
    out
}

/// What is under and over a landed body: the terrain's top in its column, and the stands
/// rooted within 1.5 voxels with their crown tops (to read a float or a sunk body against).
fn note_perch(f: &Fixture, a: &Animal, kind: PerchKind, run: &mut Run) {
    let p = anchor_at(f, a);
    let c = f.sim.world().config();
    let wv = f.sim.world().view();
    let (cx, cz) = (p[0].floor() as i64, (p[2].floor() as u32).min(c.depth - 1));
    let ground = (0..c.height).rev().find(|&y| wv.is_solid(cx, y, cz)).map_or(0.0, |y| y as f32 + 1.0);
    let fl = f.sim.flora();
    let stands: Vec<String> = fl.view().stands.iter().filter_map(|st| {
        let q = unwrap(f, [st.site.x as f32 + 0.5, st.site.y as f32, st.site.z as f32 + 0.5], p);
        let d = (q[0] - p[0]).hypot(q[2] - p[2]);
        let sc = fl.config().species(st.species);
        (d < 1.5).then(|| format!("{:?} {d:.1} vox off, rooted y {}, crown top y {:.2}", st.species, st.site.y + 1, st.site.y as f64 + 1.0 + sc.crown_height(st.wood, c.voxel_m)))
    }).collect();
    run.note(format!("  body {} {:?}/{:?} perch {} ({:?}): anchor {p:?}, heading {:.2}, terrain top in its column y {ground}, stands {stands:?}",
        a.id, a.mobility.mode, a.state, kind.name(), a.mobility.perch.map(|x| x.anchor), a.pose.heading_rad));
}

fn perch_options() -> [BellwingPerch; 3] {
    BellwingPerch::ALL
}

fn set_perch<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, cfg: &VoxelConfig, perch: BellwingPerch) -> Result<()> {
    sink.set_fine_bellwing_perch(perch, cfg.render.fine.bellwing_perch_fold_s, cfg.render.fine.bellwing_perch_idle_s)
}

/// The landed body with the most landed bodies within `reach` voxels across.
fn most_company<'a>(f: &Fixture, landed: &[(&'a Animal, [f32; 3], PerchKind)], reach: f32, clear: f32) -> Option<(&'a Animal, [f32; 3], usize)> {
    landed.iter().filter(|(_, p, _)| clear_view(f, lifted(*p), clear)).map(|(a, p, _)| {
        let n = landed.iter().filter(|(_, q, _)| {
            let q = unwrap(f, *q, *p);
            (q[0] - p[0]).hypot(q[2] - p[2]) <= reach
        }).count();
        (*a, *p, n)
    }).max_by_key(|x| x.2)
}

/// BELLWING-WALL: with no bellwing clinging to a wall at tick `k`, one is put on one, so the
/// wall pictures have a subject: a landed, grown body away from the seams, moved in every
/// recorded tick onto a vine-covered side face away from the seams that the pictures' camera
/// sees from in front and to one side and nothing hides, as the sim's own landing leaves a body
/// (`flight::vine_contact`): perched on the face, its anchor in the air voxel in front (half a
/// voxel off the face), its middle at the face's row, its heading kept. Said in the log.
fn place_on_wall(f: &Fixture, ticks: &mut [Vec<Animal>], k: usize, run: &mut Run) {
    use cubarium_voxel_fauna::{Perch, PerchAnchor};
    use cubarium_voxel_flora::FaceDir;
    if ticks[k].iter().any(|a| is_bellwing(a) && perch_kind(a) == Some(PerchKind::VineFace)) {
        return;
    }
    let c = f.sim.world().config();
    let v = c.voxel_m;
    let Some(body) = ticks[k].iter().find(|a| is_bellwing(a) && perch_kind(a).is_some() && grown(f, a) && off_seam(f, anchor_at(f, a))) else {
        run.note("wall: no landed bellwing to put on a wall");
        return;
    };
    let (id, h) = (body.id, f.sim.fauna().config().founder(Founder::Bellwing).body_at(body.body).height_m);
    let fl = f.sim.flora();
    let fv = fl.view();
    let at = |face: cubarium_voxel_flora::Face| {
        let (dx, dz) = match face.dir {
            FaceDir::PosX => (1.0, 0.0),
            FaceDir::NegX => (-1.0, 0.0),
            FaceDir::PosZ => (0.0, 1.0),
            _ => (0.0, -1.0),
        };
        let base = ((f64::from(face.y) + 0.5) * v - 0.5 * h).max(f64::from(face.y) * v);
        ([face.x as f32 + 0.5 + dx, (base / v) as f32, face.z as f32 + 0.5 + dz], (dx, dz))
    };
    let pick = fv.cover.iter().filter(|cf| cf.face.dir != FaceDir::Down && cf.leafiness > 0.3).find_map(|cf| {
        let (p, (dx, dz)) = at(cf.face);
        if !off_seam(f, p) || !clear_view(f, lifted(p), 5.0) || !clear_view_from(f, lifted(p), CLOSEST, YAW) {
            return None;
        }
        // The camera's side of the face: in front of it, and off to one side.
        let eye = CoreCamera::perspective(lifted(p), YAW, PITCH, free_cam::FOV_Y_DEG, 5.0).eye();
        let (ex, ez) = (eye[0] - p[0], eye[2] - p[2]);
        let facing = (ex * dx + ez * dz) / ex.hypot(ez).max(1e-6);
        (0.3..0.95).contains(&facing).then_some((cf.face, p, facing))
    });
    let Some((face, p, facing)) = pick else {
        run.note("wall: no covered face in view to put a bellwing on");
        return;
    };
    for tick in ticks.iter_mut() {
        if let Some(a) = tick.iter_mut().find(|a| a.id == id) {
            a.mobility.mode = MobilityMode::Perched;
            a.mobility.perch = Some(Perch { kind: PerchKind::VineFace, anchor: PerchAnchor::Vine(face) });
            a.pose.x = f64::from(p[0]) * v;
            a.pose.z = f64::from(p[2]) * v;
            a.pose.y_m = f64::from(p[1]) * v;
            // Resting, not feeding: an eating bellwing draws its feed pose, never its landed one.
            a.state = cubarium_voxel_fauna::State::Resting;
            a.founder_state.held.feed = 0.0;
        }
    }
    run.note(format!("wall: no bellwing clings to a wall in this run; body {id} put on the covered face {face:?} (the camera {facing:.2} in front of it), anchor {p:?}"));
}

fn perch(cfg: &VoxelConfig, run: &mut Run, warm_s: f64) -> Result<()> {
    let mut f = fixture(cfg, 1.0, warm_s, run)?;
    let mut ticks = record(&mut f, 2 * HZ as usize);
    let k = ticks.len() - 1;
    place_on_wall(&f, &mut ticks, k, run);
    let list = landed(&f, &ticks[k], run);
    // The hero: on top of something (a face or a crown), seen clear from both angles.
    let on_top = |kind: PerchKind| matches!(kind, PerchKind::Face | PerchKind::CrownTop);
    let seen = |p: [f32; 3]| clear_view_from(&f, lifted(p), CLOSEST, YAW) && clear_view_from(&f, lifted(p), CLOSEST, YAW + 90.0);
    let hero = list.iter().find(|(_, p, kind)| on_top(*kind) && seen(*p)).or_else(|| list.iter().find(|(_, _, kind)| on_top(*kind)))
        // With none on top (a sparse world), any landed body, so the wall stills still get made.
        .or_else(|| list.first()).context("no bellwing is landed anywhere")?;
    run.note(format!("the hero (seen clear from both angles: {}):", seen(hero.1)));
    note_perch(&f, hero.0, hero.2, run);
    let crowd = most_company(&f, &list, 5.0, 12.0);
    if let Some((a, _, n)) = crowd {
        run.note(format!("the middle picture: round body {} with {n} landed within 5 voxels", a.id));
    }
    let extra: Vec<(&str, &(&Animal, [f32; 3], PerchKind))> = [("under", PerchKind::Underside), ("wall", PerchKind::VineFace)].into_iter()
        .filter_map(|(name, kind)| Some((name, list.iter().find(|x| x.2 == kind && clear_view(&f, lifted(x.1), 5.0)).or_else(|| list.iter().find(|x| x.2 == kind))?))).collect();
    for (name, x) in &extra {
        run.note(format!("{name}:"));
        note_perch(&f, x.0, x.2, run);
    }
    f.flower = hero.1;
    let mut sink = new_sink(cfg, &f)?;
    stage(&mut sink, &f, &ticks[0], 1000)?;
    warm(&mut sink, &f, &ticks, run)?;
    let size = (1280, 720);
    let dir = run.out.join("stills");
    std::fs::create_dir_all(&dir)?;
    let film0 = Instant::now();
    let (mut t, mut last) = (0.0, None);
    let turn = |focus: [f32; 3], yaw: f32| CoreCamera::perspective(focus, yaw, PITCH, free_cam::FOV_Y_DEG, CLOSEST).view(size);
    for option in perch_options() {
        set_perch(&mut sink, cfg, option)?;
        let name = option.name();
        t = still(&mut sink, &f, &ticks, &mut last, film0, k, t, &turn(lifted(hero.1), YAW), size, &dir.join(format!("{name}-close.png")))?;
        run.note(format!("{name}: close, fine levels drawn {:?}", sink.free_fine_picks().iter().map(|pk| pk.level).collect::<Vec<_>>()));
        t = still(&mut sink, &f, &ticks, &mut last, film0, k, t, &turn(lifted(hero.1), YAW + 90.0), size, &dir.join(format!("{name}-turn.png")))?;
        if let Some((_, p, _)) = crowd {
            t = still(&mut sink, &f, &ticks, &mut last, film0, k, t, &camera(lifted(p), 12.0, size), size, &dir.join(format!("{name}-middle.png")))?;
        }
        for (extra, x) in &extra {
            t = still(&mut sink, &f, &ticks, &mut last, film0, k, t, &camera(lifted(x.1), 5.0, size), size, &dir.join(format!("{name}-{extra}.png")))?;
            // BELLWING-WALL: the wall's body close, from the front and a quarter turn round.
            if *extra == "wall" {
                t = still(&mut sink, &f, &ticks, &mut last, film0, k, t, &turn(lifted(x.1), YAW), size, &dir.join(format!("{name}-wall-close.png")))?;
                t = still(&mut sink, &f, &ticks, &mut last, film0, k, t, &turn(lifted(x.1), YAW + 90.0), size, &dir.join(format!("{name}-wall-turn.png")))?;
            }
        }
    }
    Ok(())
}

fn perch_world5(cfg: &VoxelConfig, run: &mut Run, save: &Path) -> Result<()> {
    let s = cubarium_session::store::load_save(save)?;
    run.note(format!("loaded {} (tick {})", save.display(), s.world.tick()));
    let sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let mut f = Fixture { sim, flower: [0.0; 3] };
    let ticks = record(&mut f, HZ as usize);
    let k = ticks.len() - 1;
    let c = f.sim.world().config().clone();
    run.note(format!("world {}x{}x{}", c.width, c.height, c.depth));
    let list = landed(&f, &ticks[k], run);
    let (hero, p, n) = most_company(&f, &list, 3.0, 7.0).or_else(|| list.first().map(|x| (x.0, x.1, 1))).context("no bellwing is landed in the save")?;
    run.note(format!("the picture: round body {} with {n} landed within 3 voxels", hero.id));
    for x in list.iter().filter(|x| {
        let q = unwrap(&f, x.1, p);
        (q[0] - p[0]).hypot(q[2] - p[2]) <= 3.0
    }) {
        note_perch(&f, x.0, x.2, run);
    }
    f.flower = p;
    let mut sink = new_sink(cfg, &f)?;
    stage(&mut sink, &f, &ticks[0], 1000)?;
    warm(&mut sink, &f, &ticks, run)?;
    let size = (1280, 720);
    let dir = run.out.join("stills");
    std::fs::create_dir_all(&dir)?;
    let film0 = Instant::now();
    let (mut t, mut last) = (0.0, None);
    for option in perch_options() {
        set_perch(&mut sink, cfg, option)?;
        t = still(&mut sink, &f, &ticks, &mut last, film0, k, t, &camera(lifted(p), 7.0, size), size, &dir.join(format!("{}-world5.png", option.name())))?;
        t = still(&mut sink, &f, &ticks, &mut last, film0, k, t, &CoreCamera::perspective(lifted(p), YAW, PITCH, free_cam::FOV_Y_DEG, CLOSEST).view(size), size, &dir.join(format!("{}-world5-close.png", option.name())))?;
    }
    Ok(())
}

/// A landing seen in the search: where and on what, how long the body flew before it, and the
/// film's opening (`PRE` s before it to `SHOW / 2` s after), kept once that much has passed.
struct Landing {
    at: usize,
    flew: usize,
    p: [f32; 3],
    kind: Option<PerchKind>,
    grown: bool,
    clip: Option<Vec<Rc<Vec<Animal>>>>,
}

/// Why a rest cannot be filmed, or the camera's yaw from which it is not hidden. `whole` is a
/// rest that has ended (else one still going at the search's end).
fn judge(f: &Fixture, l: &Landing, rest: usize, whole: bool, fly_min: usize, rest_min: usize, run: &mut Run, id: u64) -> Option<f32> {
    let mut why = Vec::new();
    if l.flew < fly_min {
        why.push(format!("flew only {:.1} s before landing (needs {:.1})", l.flew as f64 / HZ, fly_min as f64 / HZ));
    }
    if rest < rest_min {
        why.push(format!("rest under {:.1} s", rest_min as f64 / HZ));
    }
    if !off_seam(f, l.p) {
        why.push("by a seam".into());
    }
    if !l.grown {
        why.push("not grown".into());
    }
    if l.kind.is_none() {
        why.push("perched with no perch kind".into());
    }
    if l.clip.is_none() && rest > PERCH_SHOW {
        why.push("its landing left the record".into());
    }
    let mut yaw = None;
    let mut sides = Vec::new();
    if why.is_empty() {
        let aim = film_aim(l.p);
        let dist = film_distance();
        // The game's yaw first, then round the body by eighths.
        for k in 0..8 {
            let y = YAW + 45.0 * k as f32;
            match view_blocker(f, aim, dist, y, 1.0, false) {
                None => {
                    yaw = Some(y);
                    break;
                }
                Some(b) => sides.push(format!("yaw {y:.0}: {b}")),
            }
        }
        if yaw.is_none() {
            why.push(format!("hidden from every side ({})", sides.join("; ")));
        }
    }
    run.note(format!("  candidate body {id}: {} {:.1} s on {} at {:?}, flew {:.1} s before: {}",
        if whole { "rested" } else { "resting (still at the end)" }, rest as f64 / HZ, l.kind.map_or("-", PerchKind::name), l.p.map(|v| (v * 10.0).round() / 10.0), l.flew as f64 / HZ,
        if why.is_empty() { format!("taken, camera yaw {:.0}{}", yaw.unwrap_or(YAW), if sides.is_empty() { String::new() } else { format!(" (hidden at {})", sides.join("; ")) }) } else { format!("rejected: {}", why.join(", ")) }));
    if why.is_empty() { yaw } else { None }
}

/// The film's camera: aimed this far above the perch's anchor, `PERCH_ACROSS` voxels across.
fn film_aim(p: [f32; 3]) -> [f32; 3] {
    [p[0], p[1] + 0.9, p[2]]
}
const PERCH_ACROSS: f32 = 5.0;
const PERCH_SIZE: (u32, u32) = (960, 720);
/// Seconds of a long rest the film shows: its first and last half.
const PERCH_SHOW: usize = 6 * HZ as usize;

fn film_distance() -> f32 {
    let c = CoreCamera::framing([0.0; 3], YAW, PITCH, free_cam::FOV_Y_DEG, PERCH_ACROSS, PERCH_SIZE);
    c.eye().iter().map(|v| v * v).sum::<f32>().sqrt()
}

/// A bellwing that lands, rests and takes off again, filmed once per option from a camera
/// fixed on its perch: the ticks from `PRE` s before it lands to `POST` s after it takes off.
/// Any perch kind is taken (the header names it); the camera takes the first yaw from the
/// game's round the body by eighths that does not hide it. A rest longer than `PERCH_SHOW`
/// is shown as its first and last half of that, the middle cut. With no rest ended in the
/// search, the longest still going at its end is filmed from its landing, take-off not shown.
/// Every rest that ends is logged with what rejected it.
fn perch_film(cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    const PRE: usize = 2 * HZ as usize;
    const POST: usize = 5 * HZ as usize / 2;
    const REST_MIN: usize = 2 * HZ as usize;
    const FLY_MIN: usize = HZ as usize;
    const SEARCH_S: f64 = 900.0;
    let show = PERCH_SHOW;
    let mut f = fixture(cfg, 1.0, WARM_S, run)?;
    // Enough for a whole rest of up to `show` with its `PRE` and `POST`.
    let keep = PRE + show + POST + 1;
    let mut ring: std::collections::VecDeque<Rc<Vec<Animal>>> = std::collections::VecDeque::new();
    // The tick number of `ring[0]`.
    let mut base = 0usize;
    let mut was = std::collections::HashMap::<u64, MobilityMode>::new();
    let mut flying_since = std::collections::HashMap::<u64, usize>::new();
    let mut landed = std::collections::HashMap::<u64, Landing>::new();
    // Take-offs waiting out their `POST` (body, landing, take-off tick).
    let mut leaving: Vec<(u64, Landing, usize)> = Vec::new();
    let mut rests = Vec::new();
    let mut found: Option<(u64, Vec<Rc<Vec<Animal>>>, usize, Option<usize>, usize, Landing, f32)> = None;
    let steps = (SEARCH_S * HZ) as usize;
    for s in 0..steps {
        ring.extend(record(&mut f, 1).into_iter().map(Rc::new));
        if ring.len() > keep {
            ring.pop_front();
            base += 1;
        }
        let now = ring.back().unwrap().clone();
        for b in now.iter().filter(|a| is_bellwing(a)) {
            let mode = b.mobility.mode;
            let before = was.insert(b.id, mode);
            if before == Some(mode) {
                continue;
            }
            if mode == MobilityMode::Fly {
                flying_since.insert(b.id, s);
            }
            match (before, mode) {
                (Some(MobilityMode::Fly), MobilityMode::Perched) => {
                    let flew = s - flying_since.get(&b.id).copied().unwrap_or(0);
                    landed.insert(b.id, Landing { at: s, flew, p: anchor_at(&f, b), kind: perch_kind(b), grown: grown(&f, b), clip: None });
                }
                (Some(MobilityMode::Perched), MobilityMode::Fly) => {
                    if let Some(l) = landed.remove(&b.id) {
                        leaving.push((b.id, l, s));
                    }
                }
                (Some(MobilityMode::Perched), other) => {
                    if let Some(l) = landed.remove(&b.id) {
                        run.note(format!("  body {}: left its perch after {:.1} s by {other:?}, not by flight", b.id, (s - l.at) as f64 / HZ));
                    }
                }
                _ => {}
            }
        }
        // Keep each landing's opening once it is whole (shared ticks, not copies).
        for l in landed.values_mut().filter(|l| l.clip.is_none() && s == l.at + show / 2 && l.at >= base + PRE) {
            l.clip = Some(ring.range(l.at - PRE - base..=s - base).cloned().collect());
        }
        let mut i = 0;
        while i < leaving.len() {
            let (id, _, off) = &leaving[i];
            let (id, off) = (*id, *off);
            let still_flying = now.iter().find(|a| a.id == id).is_some_and(|a| a.mobility.mode == MobilityMode::Fly);
            if !still_flying || s == off + POST {
                let (_, l, _) = leaving.swap_remove(i);
                let rest = off - l.at;
                rests.push(rest as f64 / HZ);
                if !still_flying {
                    run.note(format!("  candidate body {id}: rested {:.1} s, rejected: landed again within {:.1} s of take-off", rest as f64 / HZ, POST as f64 / HZ));
                    continue;
                }
                if let Some(yaw) = judge(&f, &l, rest, true, FLY_MIN, REST_MIN, run, id) {
                    // The ticks: whole if the rest fits, else the opening, a cut, and the close.
                    let (ticks, cut) = if rest <= show {
                        (ring.range(l.at.saturating_sub(PRE).max(base) - base..=s - base).cloned().collect::<Vec<_>>(), None)
                    } else {
                        let mut t = l.clip.clone().unwrap_or_default();
                        let at = t.len();
                        t.extend(ring.range(off - show / 2 - base..=s - base).cloned());
                        (t, Some(at))
                    };
                    let gone = rest.saturating_sub(show);
                    found = Some((id, ticks, rest, cut, gone, l, yaw));
                    break;
                }
                continue;
            }
            i += 1;
        }
        if found.is_some() {
            run.note(format!("found after {:.0} s of search", s as f64 / HZ));
            break;
        }
    }
    rests.sort_by(f64::total_cmp);
    run.note(format!("rests that ended in the search (s): {} of them, {:?}", rests.len(), rests.iter().map(|r| (r * 10.0).round() / 10.0).collect::<Vec<_>>()));
    let mut open_rest = false;
    if found.is_none() {
        // The last resort: the longest rest still going, landing and rest, take-off not shown.
        let end = base + ring.len() - 1;
        let mut open: Vec<(u64, Landing)> = landed.drain().collect();
        open.sort_by_key(|(_, l)| l.at);
        run.note(format!("no rest that ended was taken: {} still going at the end", open.len()));
        for (id, l) in open {
            let rest = end - l.at;
            let Some(yaw) = judge(&f, &l, rest, false, FLY_MIN, REST_MIN, run, id) else { continue };
            let (ticks, cut) = if rest <= show {
                (ring.range(l.at.saturating_sub(PRE).max(base) - base..).cloned().collect::<Vec<_>>(), None)
            } else {
                let mut t = l.clip.clone().unwrap_or_default();
                let at = t.len();
                t.extend(ring.range(ring.len() - show / 2..).cloned());
                (t, Some(at))
            };
            let gone = rest.saturating_sub(show);
            found = Some((id, ticks, rest, cut, gone, l, yaw));
            open_rest = true;
            break;
        }
    }
    let (hero, ticks, rest, cut, gone, l, yaw) = found.with_context(|| format!("no bellwing landed, rested at least {:.0} s and was filmable in {SEARCH_S} s (the reasons are above)", REST_MIN as f64 / HZ))?;
    let ticks: Vec<Vec<Animal>> = ticks.iter().map(|t| t.as_ref().clone()).collect();
    let kind = l.kind.map_or("-", PerchKind::name);
    run.note(format!("film: body {hero} lands {:.1} s in on {kind}, rests {:.1} s{}, {} ticks, camera yaw {yaw:.0}", PRE as f64 / HZ, rest as f64 / HZ, if open_rest { " (still resting at the end)" } else { "" }, ticks.len()));
    if let Some(a) = ticks[PRE.min(ticks.len() - 1)].iter().find(|a| a.id == hero) {
        note_perch(&f, a, l.kind.unwrap_or(PerchKind::Face), run);
    }
    let p = l.p;
    f.flower = p;
    let mut header = format!("perched on {}, rest {:.1} s", kind.replace('_', " "), rest as f64 / HZ);
    if (yaw - YAW).abs() > 0.5 {
        header.push_str(&format!(", camera turned {:.0} degrees from the game's", yaw - YAW));
    }
    if open_rest {
        header.push_str("  (take-off not shown)");
    }
    std::fs::write(run.out.join("header.txt"), &header)?;
    let mut sink = new_sink(cfg, &f)?;
    stage(&mut sink, &f, &ticks[0], 1000)?;
    warm(&mut sink, &f, &ticks, run)?;
    let size = PERCH_SIZE;
    let view = CoreCamera::framing(film_aim(p), yaw, PITCH, free_cam::FOV_Y_DEG, PERCH_ACROSS, size).view(size);
    // The cut: film time runs on unbroken over it (the tick's fraction and the presenter's clock).
    if let Some(at) = cut {
        let (at_s, gone_s) = (at as f64 / HZ, gone as f64 / HZ);
        run.note(format!("the rest is {:.1} s: {gone_s:.1} s of it cut at {at_s:.1} s of film", rest as f64 / HZ));
        std::fs::write(run.out.join("cut.txt"), format!("{at_s:.3} {gone_s:.1} {:.1}\n", rest as f64 / HZ))?;
    } else {
        let _ = std::fs::remove_file(run.out.join("cut.txt"));
    }
    let frames = ((ticks.len() - 1) as f64 / HZ * f64::from(FPS)) as u32;
    for option in perch_options() {
        set_perch(&mut sink, cfg, option)?;
        let mut pipe = Pipe::new(&run.out.join(format!("{}.mkv", option.name())), size)?;
        let film0 = Instant::now();
        let mut last = None;
        // A second on the first tick, so the levels and the first pose are settled.
        for i in 0..60 {
            frame(&mut sink, &f, &ticks, &mut last, film0, 0, f64::from(i) / f64::from(FPS), &view, size, free_cam::app_look())?;
        }
        let film0 = film0 + Duration::from_secs(1);
        for i in 0..frames {
            let t = f64::from(i) / f64::from(FPS);
            let k = ((t * HZ).floor() as usize).min(ticks.len() - 2);
            let fr = frame(&mut sink, &f, &ticks, &mut last, film0, k, t, &view, size, free_cam::app_look())?;
            pipe.put(&fr.rgba)?;
        }
        pipe.finish()?;
        run.note(format!("{}: {frames} frames", option.name()));
    }
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let usage = "bellwing_look_capture sheet|film|world5|probe|smoke OUT --config TOML [--root DIR] [--bellwing-rig DIR] [--size WxHxD] [--gain G] [--save DIR]";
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
        "world5" => world5(&cfg, &mut run, Path::new(&flag("--save").context("world5 needs --save DIR")?), false)?,
        "sips" => sips(&cfg, &mut run, flag("--warm").map_or(Ok(600.0), |s| s.parse())?, flag("--seconds").map_or(Ok(300.0), |s| s.parse())?)?,
        "perch" => perch(&cfg, &mut run, flag("--warm").map_or(Ok(WARM_S), |s| s.parse())?)?,
        "perch-world5" => perch_world5(&cfg, &mut run, Path::new(&flag("--save").context("perch-world5 needs --save DIR")?))?,
        "perch-film" => perch_film(&cfg, &mut run)?,
        "probe" => probe(&cfg, &mut run, flag("--seconds").map_or(Ok(80.0), |s| s.parse())?, flag("--every").map_or(Ok(1.0), |s| s.parse())?)?,
        "smoke" => {
            sheet(&cfg, &mut run, true)?;
            film(&cfg, &mut run, gain, true)?;
        }
        _ => anyhow::bail!("{usage}"),
    }
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    Ok(())
}
