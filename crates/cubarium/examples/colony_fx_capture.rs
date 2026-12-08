//! COLONY-FX captures (RENDER-FX-PLAN slice P3, 2026-10-21): the colony kinds' candidates for
//! Wrysk's §5 Q1–Q3, headless (never a window). A colony-soak save is loaded and stepped at the
//! sim's own rate; the free camera (Mesh{4}, life, water, sky) draws the same shot for each arm,
//! today | A | B | C, every arm with its own presenter (`voxel::effects::Effects`) and its own
//! particle book, at a normal and a close zoom, composed 4 x 2 under a header band naming each
//! candidate's values and piped to ffmpeg (x264 yuv444p crf 12).
//!
//! `colony_fx_capture OUT CONFIG SAVE MODE [W H]` (W x H a panel; 960 x 540 by default)
//!
//! Modes:
//! - `probe`: the world's colonies at a glance (`OUT/probe.txt`) and one frame of every mode's
//!   arms at the panel size (`OUT/probe-<mode>.png`), for a first look at 160 x 90.
//! - `trails`, `puff`, `swarm`: `OUT/colony-fx-<mode>.mp4`. Trails are the colonies' own
//!   territories; a puff's Deterred and a swarm's Bud are staged on real colonies (the nearest
//!   animal as the biter; a real neighbouring colony as the daughter), because the soak's
//!   events are rare (a puff at most ~33 an hour on the wide world) and are never saved.
//! - `trim`: `OUT/colony-fx-trim.mp4`, candidate A's trails at the normal zoom while the budget's
//!   soft share falls from 1 to 0.25 at 3 s and comes back at 8 s: trimmed trails fade, then
//!   return.
//! - `timing`: `OUT/timing.txt`, the particle pass with every colony's trails (candidate A), at
//!   1920 x 1080 from d-overview and e-far (`particle_core_capture`'s cameras), the default
//!   budget and one that admits every trail.
//!
//! The header needs `HEADER_PY` (a PIL script: `HEADER_PY LABELS.json OUT.png`).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::VoxelConfig;
use cubarium::voxel::effects::{ColonyFx, Effects, ParticleConfig};
use cubarium::voxel::project::Projection;
use cubarium_gpu::wgpu_backend::render_core::particles::colony::{PUFF_LOOKS, SWARM_LOOKS, TRAIL_LOOKS};
use cubarium_gpu::wgpu_backend::render_core::particles::{ParticleBook, ParticleLook};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreTimes, MESH_4X, RenderCore, SkyLook};
use cubarium_voxel::TICK_HZ;
use cubarium_voxel_fauna::colony::{self, ColonyEvent, Ground};
use cubarium_voxel_fauna::larva::LarvaHost;
use cubarium_voxel_fauna::{Founder, FaunaView};
use cubarium_voxel_sim::{Sim, SimConfig};

const FOV: f32 = 35.0;
const FPS: u32 = 30;
const HZ: f64 = TICK_HZ as f64;

fn stage(sink: &mut VoxelGpuSink, sim: &Sim) -> Result<()> {
    loop {
        if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !sink.light_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    sink.set_clock(sim.world().tick(), 0.0);
    sink.render()
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

/// One column of a sheet: no particles (`today`) or a presenter config.
struct Arm {
    name: String,
    lines: Vec<String>,
    cfg: Option<ParticleConfig>,
}

fn today() -> Arm {
    Arm { name: "today".into(), lines: vec!["no colony effects".into()], cfg: None }
}

fn particles(f: impl FnOnce(&mut ParticleConfig)) -> ParticleConfig {
    let mut p = ParticleConfig { on: true, max: 16384, ..ParticleConfig::default() };
    f(&mut p);
    p
}

/// Specks a worker x kills share for a trail: `density` x the world's base rate.
fn trail_arm(letter: &str, tone: u8, size: f32, density: f32, speed: f32, ground: bool, base: f32) -> Arm {
    let per = base * density;
    let look = &TRAIL_LOOKS[usize::from(tone)];
    Arm {
        name: format!("{letter}: {}", look.name),
        lines: vec![
            format!("colour {} (glow {:.2}, cover {:.2})", look.name.split(' ').next().unwrap_or(""), look.tone.glow, look.tone.cover),
            format!("speck {size} vox, density {:.3}/worker", per),
            format!("speed {speed} vox/s, stray {} vox", look.jitter_vox),
            if ground { "crosses the ground".into() } else { "bark and vine only".into() },
        ],
        cfg: Some(particles(|p| {
            p.trail = true;
            p.colony = ColonyFx {
                trail_tone: tone,
                trail_size_vox: size,
                trail_specks_per_worker: per,
                trail_speed_vox_s: speed,
                trail_ground: ground,
                ..ColonyFx::default()
            };
        })),
    }
}

fn puff_arm(letter: &str, tone: u8, size: f32, count: u16, life: f32, follow: bool) -> Arm {
    let l = &PUFF_LOOKS[usize::from(tone)];
    Arm {
        name: format!("{letter}: {}", l.name),
        lines: vec![
            format!("{count} specks of {size} vox, grow x{:.1}", 1.0 + l.grow),
            format!("burst {} vox/s, drag {} s, rise {} vox/s", l.burst_vox_s, l.drag_s, l.rise_vox_s),
            format!("lasts {life} s, shimmer {:.2} at {} Hz", l.shimmer, l.shimmer_hz),
            if follow { "follows the mouth".into() } else { "hangs where the bite was".into() },
        ],
        cfg: Some(particles(|p| {
            p.puff = true;
            p.colony = ColonyFx { puff_tone: tone, puff_size_vox: size, puff_count: count, puff_life_s: life, puff_follow: follow, ..ColonyFx::default() };
        })),
    }
}

fn swarm_arm(letter: &str, tone: u8, size: f32, count: u16, speed: f32) -> Arm {
    let l = &SWARM_LOOKS[usize::from(tone)];
    Arm {
        name: format!("{letter}: {}", l.name),
        lines: vec![
            format!("{count} specks of {size} vox"),
            format!("cloud {} vox, arc {} vox high", l.cloud_vox, l.arc_vox),
            format!("drift {speed} vox/s, churn {} Hz", l.churn_hz),
        ],
        cfg: Some(particles(|p| {
            p.swarm = true;
            p.colony = ColonyFx { swarm_tone: tone, swarm_size_vox: size, swarm_count: count, swarm_speed_vox_s: speed, ..ColonyFx::default() };
        })),
    }
}

/// One arm's live state: its presenter and its book.
struct Live {
    fx: Option<Effects>,
    book: ParticleBook,
}

impl Live {
    fn new(arm: &Arm, fade_s: f32) -> Self {
        let mut book = ParticleBook::default();
        let fx = arm.cfg.as_ref().map(|c| {
            book.set_look(c.look());
            Effects::new(c.clone(), fade_s)
        });
        Self { fx, book }
    }
    fn observe(&mut self, sim: &Sim, extra: &[ColonyEvent]) {
        let Some(fx) = &mut self.fx else { return };
        let mut events: Vec<ColonyEvent> = sim.fauna().view().colony_events.to_vec();
        events.extend_from_slice(extra);
        let fauna = FaunaView { colony_events: &events, ..sim.fauna().view() };
        fx.observe(&sim.world().view(), sim.flora().view(), fauna, Some(1));
    }
    /// The packet at `t` into this arm's book (no picture).
    fn advance(&mut self, t: f64) {
        if let Some(fx) = &mut self.fx {
            let frame = fx.frame_world(t);
            self.book.take(&frame.packet());
        }
    }
}

/// A shot: its two cameras (normal, close) and what is staged in it.
struct Shot {
    title: String,
    cams: [(String, CoreCamera); 2],
    /// Staged events: (seconds into the clip, the event with its tick filled in then).
    staged: Vec<(f64, ColonyEvent)>,
    seconds: f64,
}

fn unwrap_near(x: f32, near: f32, w: f32) -> f32 {
    near + ((x - near + 0.5 * w).rem_euclid(w) - 0.5 * w)
}

fn vox(p: &cubarium_voxel_fauna::Pose, v: f64) -> [f32; 3] {
    [(p.x / v) as f32, (p.y_m / v) as f32, (p.z / v) as f32]
}

fn site(s: cubarium_voxel_flora::Site) -> [f32; 3] {
    [s.x as f32 + 0.5, s.y as f32 + 1.0, s.z as f32 + 0.5]
}

fn cam(focus: [f32; 3], across: f32, size: (u32, u32)) -> CoreCamera {
    CoreCamera::framing(focus, 35.0, 30.0, FOV, across, size)
}

fn trunk_radius(sim: &Sim, host: LarvaHost) -> f32 {
    let flora = sim.flora().view();
    let LarvaHost::Stand(id) = host else { return 0.0 };
    let Some(s) = flora.stands.iter().find(|s| s.id == id) else { return 0.0 };
    flora.profile_layers(s).iter().filter(|l| l.kind == cubarium_voxel_flora::LayerKind::Trunk).map(|l| l.radius_v as f32).fold(0.0, f32::max)
}

fn grounds(sim: &Sim) -> Vec<Ground> {
    colony::grounds(&sim.fauna().view(), &sim.flora().view(), &sim.world().view())
}

/// The trail shot: the colony hunting the most other hosts within reach of a shot.
fn trail_shot(sim: &Sim, size: (u32, u32)) -> Result<Shot> {
    let v = sim.world().view().config.voxel_m;
    let w = sim.world().view().config.width as f32;
    let fauna = sim.fauna().view();
    let mut best: Option<(usize, Ground, [f32; 3], [f32; 3], [f32; 3])> = None;
    for g in grounds(sim) {
        let Some(body) = fauna.animal(g.colony) else { continue };
        if !matches!(g.home, LarvaHost::Stand(_)) {
            continue;
        }
        let nest = vox(&body.pose, v);
        let others: Vec<[f32; 3]> = g
            .hosts
            .iter()
            .filter(|h| h.host != g.home && h.kills_per_h > 0.0)
            .map(|h| {
                let s = site(h.site);
                [unwrap_near(s[0], nest[0], w), s[1], s[2]]
            })
            .filter(|s| (s[0] - nest[0]).hypot(s[2] - nest[2]) < 45.0)
            .collect();
        if others.is_empty() {
            continue;
        }
        // Trees first (their trails cross the ground), then the most hosts.
        let trees = g.hosts.iter().filter(|h| h.host != g.home && matches!(h.host, LarvaHost::Stand(_))).count();
        let n = others.len() + 100 * trees;
        let first = others[0];
        let mut c = nest;
        for s in &others {
            c = [c[0] + s[0], c[1] + s[1], c[2] + s[2]];
        }
        let k = (n + 1) as f32;
        let centroid = [c[0] / k, c[1] / k, c[2] / k];
        if best.as_ref().is_none_or(|b| n > b.0) {
            best = Some((n, g, nest, centroid, first));
        }
    }
    let Some((_, g, nest, centroid, first)) = best else { bail!("no colony hunts another host") };
    let n = g.hosts.len().saturating_sub(1);
    let foot = site(g.nest)[1];
    // Close: beside the home trunk's foot, toward its first other host.
    let (dx, dz) = (first[0] - nest[0], first[2] - nest[2]);
    let l = dx.hypot(dz).max(1e-3);
    let r = trunk_radius(sim, g.home) + 3.0;
    let close = [(nest[0] + dx / l * r).rem_euclid(w), foot + 2.0, nest[2] + dz / l * r];
    Ok(Shot {
        title: format!("Q1 worker trails: colony {} ({:.0} workers, {} other hosts), sim-paced", g.colony, g.workers, n),
        cams: [
            ("normal (120 vox across)".into(), cam([centroid[0].rem_euclid(w), foot + 0.4 * (nest[1] - foot), centroid[2]], 120.0, size)),
            ("close (40 vox across), under the canopy at the home trunk's foot (pitch 8)".into(), CoreCamera::framing(close, 35.0, 8.0, FOV, 40.0, size)),
        ],
        staged: Vec::new(),
        seconds: 12.0,
    })
}

/// The puff shot: a colony on a stand and the nearest free animal, deterred three times.
fn puff_shot(sim: &Sim, size: (u32, u32)) -> Result<Shot> {
    let v = sim.world().view().config.voxel_m;
    let w = sim.world().view().config.width as f32;
    let fauna = sim.fauna().view();
    let mut best: Option<(f32, u64, u64, [f32; 3])> = None;
    for g in grounds(sim) {
        let Some(body) = fauna.animal(g.colony) else { continue };
        let nest = vox(&body.pose, v);
        for a in fauna.animals {
            if a.anchor.is_some() || a.founder == Some(Founder::Colony) || a.founder.is_none() {
                continue;
            }
            let p = vox(&a.pose, v);
            let d = (unwrap_near(p[0], nest[0], w) - nest[0]).hypot(p[2] - nest[2]);
            if best.as_ref().is_none_or(|b| d < b.0) {
                best = Some((d, g.colony, a.id, p));
            }
        }
    }
    let Some((d, colony, biter, p)) = best else { bail!("no animal near a colony") };
    let staged = [1.0, 4.0, 7.0].map(|s| (s, ColonyEvent::Deterred { tick: 0, colony, biter, factor: 0.5 })).to_vec();
    let mouth = [p[0].rem_euclid(w), p[1] + 1.0, p[2]];
    Ok(Shot {
        title: format!("Q2 deterred-bite puff: staged at colony {colony}, biter {biter} ({d:.0} vox from the nest), bites at 1, 4, 7 s"),
        cams: [("normal (60 vox across)".into(), cam(mouth, 60.0, size)), ("close (16 vox across)".into(), cam(mouth, 16.0, size))],
        staged,
        seconds: 10.0,
    })
}

/// The swarm shot: a colony and a real neighbour 12–30 voxels off as the daughter.
fn swarm_shot(sim: &Sim, size: (u32, u32)) -> Result<Shot> {
    let v = sim.world().view().config.voxel_m;
    let w = sim.world().view().config.width as f32;
    let fauna = sim.fauna().view();
    let gs = grounds(sim);
    let mut best: Option<(f32, &Ground, &Ground)> = None;
    for a in &gs {
        for b in &gs {
            if a.colony == b.colony {
                continue;
            }
            let (Some(pa), Some(pb)) = (fauna.animal(a.colony), fauna.animal(b.colony)) else { continue };
            let (pa, pb) = (vox(&pa.pose, v), vox(&pb.pose, v));
            let d = (unwrap_near(pb[0], pa[0], w) - pa[0]).hypot(pb[2] - pa[2]);
            if (12.0..=30.0).contains(&d) && best.as_ref().is_none_or(|x| (d - 20.0).abs() < (x.0 - 20.0).abs()) {
                best = Some((d, a, b));
            }
        }
    }
    let Some((d, m, dg)) = best else { bail!("no two colonies 12-30 voxels apart") };
    let (pa, pb) = (vox(&fauna.animal(m.colony).unwrap().pose, v), vox(&fauna.animal(dg.colony).unwrap().pose, v));
    let pb = [unwrap_near(pb[0], pa[0], w), pb[1], pb[2]];
    let mid = [(0.5 * (pa[0] + pb[0])).rem_euclid(w), 0.5 * (pa[1] + pb[1]) + 4.0, 0.5 * (pa[2] + pb[2])];
    let ev = ColonyEvent::Bud { tick: 0, mother: m.colony, daughter: dg.colony, from: m.home, to: dg.home };
    Ok(Shot {
        title: format!("Q3 bud swarm: staged from colony {} to colony {} ({d:.0} vox), budding at 1 s", m.colony, dg.colony),
        cams: [("normal (90 vox across)".into(), cam(mid, 90.0, size)), ("close (36 vox across)".into(), cam(mid, 36.0, size))],
        staged: vec![(1.0, ev)],
        seconds: 18.0,
    })
}

fn with_tick(e: ColonyEvent, tick: u64) -> ColonyEvent {
    match e {
        ColonyEvent::Deterred { colony, biter, factor, .. } => ColonyEvent::Deterred { tick, colony, biter, factor },
        ColonyEvent::Bud { mother, daughter, from, to, .. } => ColonyEvent::Bud { tick, mother, daughter, from, to },
    }
}

/// Renders the arms' panels for one camera into `grid` at column i, row `row`.
#[allow(clippy::too_many_arguments)]
fn render_arms(
    sink: &mut VoxelGpuSink,
    core: &mut RenderCore,
    lives: &mut [Live],
    camera: &CoreCamera,
    t: f64,
    size: (u32, u32),
    grid: &mut [u8],
    row: usize,
    cols: usize,
) -> Result<Vec<Option<CoreTimes>>> {
    let look = CoreLook { primary: MESH_4X, ..CoreLook::default() };
    let view = camera.view(size);
    core.set_sky(SkyLook::for_camera(camera));
    let mut times = Vec::new();
    for (i, live) in lives.iter_mut().enumerate() {
        std::mem::swap(sink.renderer_mut().particle_book_mut(), &mut live.book);
        if let Some(fx) = &mut live.fx {
            let frame = fx.frame_world(t);
            sink.renderer_mut().set_particles(&frame.packet());
        }
        let (gpu, renderer) = sink.renderer_parts();
        let r = core.render(gpu, renderer, &view, look, size);
        std::mem::swap(sink.renderer_mut().particle_book_mut(), &mut live.book);
        let (rgba, tm) = r?;
        times.push(tm);
        let (w, h) = (size.0 as usize, size.1 as usize);
        let stride = cols * w * 4;
        for y in 0..h {
            let dst = (row * h + y) * stride + i * w * 4;
            grid[dst..dst + w * 4].copy_from_slice(&rgba[y * w * 4..(y + 1) * w * 4]);
        }
    }
    Ok(times)
}

fn header(out: &Path, name: &str, title: &str, arms: &[Arm], rows: &[String], width: u32, extra: &str) -> Result<PathBuf> {
    let json = serde_json::json!({
        "title": title,
        "rows": rows,
        "note": extra,
        "width": width,
        "columns": arms.iter().map(|a| serde_json::json!({"name": a.name, "lines": a.lines})).collect::<Vec<_>>(),
    });
    let labels = out.join(format!("{name}-labels.json"));
    std::fs::write(&labels, serde_json::to_string_pretty(&json)?)?;
    let png = out.join(format!("{name}-header.png"));
    let script = std::env::var("HEADER_PY").context("HEADER_PY names the header script")?;
    let st = Command::new("python3").arg("-I").arg(&script).arg(&labels).arg(&png).status()?;
    if !st.success() {
        bail!("header script failed: {st}");
    }
    Ok(png)
}

fn ffmpeg(header: &Path, mp4: &Path, w: u32, h: u32) -> Result<std::process::Child> {
    Ok(Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-loop", "1", "-i"])
        .arg(header)
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &FPS.to_string(), "-i", "-"])
        .args(["-filter_complex", "[0:v][1:v]vstack=inputs=2:shortest=1,format=yuv444p", "-r", &FPS.to_string(), "-c:v", "libx264", "-preset", "medium", "-crf", "12", "-pix_fmt", "yuv444p"])
        .arg(mp4)
        .stdin(Stdio::piped())
        .spawn()?)
}

#[allow(clippy::too_many_arguments)]
fn clip(
    out: &Path,
    name: &str,
    sim: &mut Sim,
    sink: &mut VoxelGpuSink,
    core: &mut RenderCore,
    shot: &Shot,
    arms: &[Arm],
    size: (u32, u32),
    fade_s: f32,
    note: &str,
    mut soft_share: impl FnMut(f64) -> Option<f32>,
    rows: usize,
) -> Result<String> {
    let cols = arms.len();
    let (gw, gh) = (cols as u32 * size.0, rows as u32 * size.1);
    let row_names: Vec<String> = shot.cams.iter().take(rows).map(|c| c.0.clone()).collect();
    let png = header(out, name, &shot.title, arms, &row_names, gw, note)?;
    let mp4 = out.join(format!("colony-fx-{name}.mp4"));
    let mut lives: Vec<Live> = arms.iter().map(|a| Live::new(a, fade_s)).collect();
    // A pre-roll of 4 s: streams and the budget ease in before the clip.
    let pre = 4.0;
    let t0 = sim.world().tick() as f64 / HZ;
    let mut staged: Vec<(f64, ColonyEvent, bool)> = shot.staged.iter().map(|(s, e)| (t0 + pre + s, *e, false)).collect();
    let mut extra: Vec<ColonyEvent> = Vec::new();
    let step = |sim: &mut Sim, sink: &mut VoxelGpuSink, lives: &mut [Live], extra: &mut Vec<ColonyEvent>, staged: &mut Vec<(f64, ColonyEvent, bool)>| -> Result<()> {
        sim.step();
        stage(sink, sim)?;
        let now = sim.world().tick() as f64 / HZ;
        // A colony event carries the fauna layer's tick, which the presenter's cursor reads.
        let tick = sim.fauna().view().tick;
        for s in staged.iter_mut() {
            if !s.2 && s.0 <= now {
                s.2 = true;
                extra.push(with_tick(s.1, tick));
            }
        }
        for l in lives.iter_mut() {
            l.observe(sim, extra);
        }
        if std::env::var_os("COLONY_FX_DEBUG").is_some() && !extra.is_empty() {
            let n: Vec<usize> = lives.iter_mut().map(|l| l.fx.as_mut().map_or(0, |fx| fx.frame_world(now).packet().emitters.len())).collect();
            eprintln!("debug: world tick {} fauna tick {} extra {:?} emitters {n:?}", sim.world().tick(), tick, extra.last());
        }
        Ok(())
    };
    for l in lives.iter_mut() {
        l.observe(sim, &extra);
    }
    let pre_ticks = (pre * HZ) as u64;
    for _ in 0..pre_ticks {
        step(sim, sink, &mut lives, &mut extra, &mut staged)?;
        let t = sim.world().tick() as f64 / HZ;
        for l in lives.iter_mut() {
            l.advance(t);
        }
    }
    if std::env::var_os("COLONY_FX_DEBUG").is_some() {
        for (_, c) in &shot.cams {
            eprintln!("debug cam focus {:?}", c.focus);
        }
        if let Some(fx) = lives.get_mut(1).and_then(|l| l.fx.as_mut()) {
            let t = sim.world().tick() as f64 / HZ;
            let frame = fx.frame_world(t);
            let p = frame.packet();
            for e in p.emitters.iter().take(40) {
                let path = e.path.and_then(|id| p.paths.iter().find(|(i, _)| *i == id)).map(|(_, pts)| *pts).unwrap_or(&[]);
                let last = path.last().map(|q| [e.anchor[0] + q[0], e.anchor[1] + q[1], e.anchor[2] + q[2]]);
                eprintln!("debug emitter {:?} {:?} anchor {:?} count {} weight {:.2} pts {} last {:?} to {:?}", e.id, e.kind, e.anchor, e.count, e.weight, path.len(), last, e.to);
            }
        }
    }
    if std::env::var_os("COLONY_FX_DEBUG").is_some() {
        let t = sim.world().tick() as f64 / HZ;
        if let (Some((list, _)), Some((_, c))) = (sink.plant_drawn(), shot.cams.get(1)) {
            let f = c.focus;
            let mut by: std::collections::BTreeMap<u32, (u32, [u32; 2], [u32; 2], [u32; 2])> = Default::default();
            for cell in &list.cells {
                let ([x, y, z], plant, ..) = cubarium_gpu::plants::unpack_cell(*cell);
                let _ = f;
                if (358..=371).contains(&x) && (16..=29).contains(&z) && (17..=26).contains(&y) {
                    let e = by.entry(plant).or_insert((0, [u32::MAX, 0], [u32::MAX, 0], [u32::MAX, 0]));
                    e.0 += 1;
                    e.1 = [e.1[0].min(x), e.1[1].max(x)];
                    e.2 = [e.2[0].min(y), e.2[1].max(y)];
                    e.3 = [e.3[0].min(z), e.3[1].max(z)];
                }
            }
            let mut v: Vec<_> = by.iter().collect();
            v.sort_by_key(|(_, e)| std::cmp::Reverse(e.0));
            for (plant, (n, xs, ys, zs)) in v.into_iter().take(8) {
                let rec = list.plants.get(*plant as usize);
                eprintln!("debug plant {plant} (rec x {:?}): {n} cells x {xs:?} y {ys:?} z {zs:?}", rec.map(|r| r.x));
            }
        }
        if let Some(l) = lives.get_mut(1) {
            if let Some(fx) = &mut l.fx {
                let frame = fx.frame_world(t);
                l.book.take(&frame.packet());
            }
            let p = sink.params();
            for (name, c) in &shot.cams {
                let mut out = Vec::new();
                let counts = cubarium_gpu::wgpu_backend::render_core::particles::evaluate(&l.book, &c.view(size), [p.width as f32, p.height as f32, p.depth as f32], &mut out);
                eprintln!("debug {name}: {counts:?}");
                for i in out.iter().take(12) {
                    eprintln!("debug   inst {:?} slot {} pos {:?} r {:.2} a {:.2} depth {:.1}", i.id, i.slot, i.p.pos, i.p.radius, i.p.alpha.max(i.p.rgb[2]), i.depth);
                }
            }
        }
    }
    let mut ff = ffmpeg(&png, &mp4, gw, gh)?;
    // Each arm's peak base slots and submitted instances over the clip.
    let mut peak = vec![(0u32, 0u32); cols];
    let mut grid = vec![0u8; (gw * gh * 4) as usize];
    let frames = (shot.seconds * f64::from(FPS)) as u64;
    let start = sim.world().tick() as f64 / HZ;
    let started = Instant::now();
    for f in 0..frames {
        let t = start + f as f64 / f64::from(FPS);
        while (sim.world().tick() + 1) as f64 / HZ <= t {
            step(sim, sink, &mut lives, &mut extra, &mut staged)?;
        }
        if let Some(s) = soft_share(t - start) {
            for l in lives.iter_mut() {
                let look = l.book.look();
                if look.soft_share != s {
                    l.book.set_look(ParticleLook { soft_share: s, ..look });
                }
            }
        }
        let tick = sim.world().tick();
        sink.set_clock(tick, (t * HZ - tick as f64).clamp(0.0, 1.0));
        for (row, (_, camera)) in shot.cams.iter().take(rows).enumerate() {
            core.reset_history();
            let tm = render_arms(sink, core, &mut lives, camera, t, size, &mut grid, row, cols)?;
            for (i, t) in tm.iter().enumerate() {
                if let Some(t) = t {
                    peak[i] = (peak[i].0.max(t.particle_base), peak[i].1.max(t.particle_submitted));
                }
            }
        }
        ff.stdin.as_mut().unwrap().write_all(&grid)?;
    }
    drop(ff.stdin.take());
    let st = ff.wait()?;
    if !st.success() {
        bail!("ffmpeg failed: {st}");
    }
    let peaks: Vec<String> = arms.iter().zip(&peak).map(|(a, p)| format!("{} base {} submitted {}", a.name, p.0, p.1)).collect();
    Ok(format!("{name}: {} frames in {:.1} s -> {}; peaks: {}", frames, started.elapsed().as_secs_f64(), mp4.display(), peaks.join("; ")))
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        bail!("colony_fx_capture OUT CONFIG SAVE probe|trails|puff|swarm|trim|timing [W H]");
    }
    let out = PathBuf::from(&a[0]);
    let mode = a[3].as_str();
    let size: (u32, u32) = match (a.get(4), a.get(5)) {
        (Some(w), Some(h)) => (w.parse()?, h.parse()?),
        _ => (960, 540),
    };
    let text = std::fs::read_to_string(&a[1]).with_context(|| a[1].clone())?;
    let mut cfg: VoxelConfig = toml::Value::Table(text.parse::<toml::Table>()?).try_into()?;
    cfg.figures.plants = cubarium::voxel::figure::PlantDraw::Models;
    std::fs::create_dir_all(&out)?;
    let t0 = Instant::now();
    let mut log = String::new();
    let note = |log: &mut String, s: String| {
        eprintln!("{s}");
        log.push_str(&s);
        log.push('\n');
    };
    let s = cubarium_voxel_sim::saved::load(Path::new(&a[2]), &[]).map_err(anyhow::Error::msg)?;
    let mut sim = Sim::new(s.world, s.flora, s.fauna, SimConfig::with_threads(8), None);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions { target: GpuTargetKind::Headless, models: cubarium::voxel::load_models(&cfg), ..VoxelGpuSinkOptions::default() },
    )?;
    stage(&mut sink, &sim)?;
    stage(&mut sink, &sim)?;
    let p = sink.params();
    let fade_s = cfg.light.emit_fade_s;
    let mut core = {
        let (gpu, renderer) = sink.renderer_parts();
        let mut core = RenderCore::new(gpu, renderer)?;
        core.sync_meshes(gpu, renderer, sink.cells())?;
        core
    };
    note(&mut log, format!("world {}x{}x{}, tick {}, panel {}x{}, device {}, loaded in {:.1} s", p.width, p.height, p.depth, sim.world().tick(), size.0, size.1, sink.renderer_parts().0.name, t0.elapsed().as_secs_f64()));

    // The colonies at a glance.
    let gs = grounds(&sim);
    let mut workers: Vec<f64> = gs.iter().map(|g| g.workers).collect();
    workers.sort_by(f64::total_cmp);
    let med = workers.get(workers.len() / 2).copied().unwrap_or(0.0);
    let hosts: usize = gs.iter().map(|g| g.hosts.len()).sum();
    let kills: f64 = gs.iter().flat_map(|g| g.hosts.iter()).map(|h| h.kills_per_h).sum();
    note(
        &mut log,
        format!(
            "colonies {}, workers min {:.0} median {med:.0} max {:.0}, hunted hosts {hosts}, kills {kills:.1}/h; events in the ring {}",
            gs.len(),
            workers.first().copied().unwrap_or(0.0),
            workers.last().copied().unwrap_or(0.0),
            sim.fauna().view().colony_events.len()
        ),
    );
    // Specks a worker, times the host's share of the kills: candidate A's density.
    let base = 1.0;
    let trail_arms = || {
        vec![
            today(),
            trail_arm("A", 0, 0.3, 1.0, 1.5, true, base),
            trail_arm("B", 1, 0.45, 2.0, 0.6, false, base),
            trail_arm("C", 2, 0.25, 0.5, 3.0, true, base),
        ]
    };
    let puff_arms = || vec![today(), puff_arm("A", 0, 0.35, 24, 1.2, false), puff_arm("B", 1, 0.6, 40, 2.5, true), puff_arm("C", 2, 0.3, 16, 0.7, false)];
    let swarm_arms = || vec![today(), swarm_arm("A", 0, 0.3, 48, 3.0), swarm_arm("B", 1, 0.4, 96, 1.5), swarm_arm("C", 2, 0.25, 32, 6.0)];
    let budget = "every trail admitted ([particles] max 16384 here; the default 1024 trims world-wide)";
    match mode {
        "probe" => {
            for g in gs.iter().take(12) {
                let d: Vec<String> = g.hosts.iter().map(|h| format!("{:?} {:.2}/h", h.host, h.kills_per_h)).collect();
                note(&mut log, format!("colony {} home {:?} (trunk radius {:.2} vox) nest {:?} workers {:.1}: {}", g.colony, g.home, trunk_radius(&sim, g.home), g.nest, g.workers, d.join(", ")));
            }
            for (name, shot, arms) in [
                ("trails", trail_shot(&sim, size), trail_arms()),
                ("puff", puff_shot(&sim, size), puff_arms()),
                ("swarm", swarm_shot(&sim, size), swarm_arms()),
            ] {
                let shot = match shot {
                    Ok(s) => s,
                    Err(e) => {
                        note(&mut log, format!("{name}: {e}"));
                        continue;
                    }
                };
                note(&mut log, format!("{name}: {}", shot.title));
                let short = Shot { seconds: 3.0, ..shot };
                let note_s = if name == "trails" { budget } else { "" };
                let r = clip(&out, &format!("probe-{name}"), &mut sim, &mut sink, &mut core, &short, &arms, size, fade_s, note_s, |_| None, 2)?;
                note(&mut log, r);
            }
        }
        "trails" => {
            let shot = trail_shot(&sim, size)?;
            note(&mut log, clip(&out, "trails", &mut sim, &mut sink, &mut core, &shot, &trail_arms(), size, fade_s, budget, |_| None, 2)?);
        }
        "puff" => {
            let shot = puff_shot(&sim, size)?;
            note(&mut log, clip(&out, "puff", &mut sim, &mut sink, &mut core, &shot, &puff_arms(), size, fade_s, "", |_| None, 2)?);
        }
        "swarm" => {
            let shot = swarm_shot(&sim, size)?;
            note(&mut log, clip(&out, "swarm", &mut sim, &mut sink, &mut core, &shot, &swarm_arms(), size, fade_s, "", |_| None, 2)?);
        }
        "trim" => {
            let mut shot = trail_shot(&sim, size)?;
            shot.title = "Budget trim: candidate A's trails; the soft share falls 1 -> 0.25 at 3 s and returns at 8 s".into();
            shot.seconds = 12.0;
            let arms = vec![trail_arm("A", 0, 0.3, 1.0, 1.5, true, base)];
            let share = |s: f64| Some(if (3.0..8.0).contains(&s) { 0.25 } else { 1.0 });
            note(&mut log, clip(&out, "trim", &mut sim, &mut sink, &mut core, &shot, &arms, size, fade_s, "trimmed emitters ease out over fade_s (2 s), never cut", share, 1)?);
        }
        "timing" => {
            // ~150 colonies: the soak's 151 grew over 24 sim hours and no save of it loads under
            // today's schema. So colonies of median workers are introduced on vaulttrees and vines
            // no colony calls home, up to 150 in all, and every host without larvae gets a
            // bellwing cohort so the territories hunt (a synthetic load for the timing only).
            let homes: std::collections::BTreeSet<LarvaHost> = gs.iter().map(|g| g.home).collect();
            let flora = sim.flora().view();
            let mut hosts: Vec<(LarvaHost, cubarium_voxel_flora::Site)> = flora
                .stands
                .iter()
                .filter(|s| s.species == cubarium_voxel_flora::Species::Vaulttree)
                .map(|s| (LarvaHost::Stand(s.id), s.site))
                .collect();
            hosts.extend(flora.cover.vines().iter().map(|v| (LarvaHost::Vine(v.id), v.root)));
            let (w, f) = (sim.world().clone(), sim.flora().clone());
            let mut added = 0;
            let mut fed = 0;
            for (h, site) in hosts {
                if sim.fauna().view().larvae.host(h).is_none() {
                    let cohort = cubarium_voxel_fauna::larva::Cohort { count: 20.0, organic: 1.0, mineral: 0.01, energy: 1.0, age_s: 1.0, unfed_s: 0.0, mother: None, dose: 0.0 };
                    sim.fauna_mut().introduce_larvae_on(&f, Founder::Bellwing, h, site, None, cohort);
                    fed += 1;
                }
                if homes.contains(&h) || gs.len() + added >= 150 {
                    continue;
                }
                let start = colony::ColonyStart { workers: med.max(1.0), pool_workers: 0.0 };
                if sim.fauna_mut().introduce_colony(&w, &f, h, start).is_some() {
                    added += 1;
                }
            }
            drop((w, f));
            note(&mut log, format!("timing world: larvae introduced on {fed} hosts"));
            stage(&mut sink, &sim)?;
            let gs = grounds(&sim);
            let trails: usize = gs.iter().map(|g| g.hosts.iter().filter(|h| h.kills_per_h > 0.0).count()).sum();
            note(&mut log, format!("timing world: {} colonies ({added} introduced), {trails} hunted hosts with kills", gs.len()));
            let (wf, df) = (p.width as f32, p.depth as f32);
            let focus = [wf * 0.18, 30.0, df * 0.5];
            let size = if a.len() > 4 { size } else { (1920u32, 1080u32) };
            let views = [
                ("d-overview", CoreCamera::framing(focus, 20.0, 55.0, FOV, 240.0, size)),
                ("e-far", CoreCamera::framing(focus, 20.0, 45.0, FOV, 640.0, size)),
            ];
            let arm = trail_arm("A", 0, 0.3, 1.0, 1.5, true, base);
            let mk = |max: usize| ParticleConfig { max, ..arm.cfg.clone().unwrap() };
            // The soak's 151 colonies held 9,410 workers at 24 h (s2's census): candidate A's
            // density puts about that many specks on their trails. This world's trails at
            // density 1, then the density that gives that load.
            let specks_at_1 = {
                let mut fx = Effects::new(mk(16384), fade_s);
                fx.observe(&sim.world().view(), sim.flora().view(), sim.fauna().view(), Some(1));
                let t = sim.fauna().view().tick as f64 / HZ;
                fx.frame(t).packet().emitters.iter().map(|e| u32::from(e.count)).sum::<u32>()
            };
            let scale = if specks_at_1 > 0 { 9410.0 / specks_at_1 as f32 } else { 1.0 };
            let mut soak = mk(16384);
            soak.colony.trail_specks_per_worker *= scale;
            soak.colony.trail_specks_max = u16::MAX;
            note(&mut log, format!("timing: {specks_at_1} specks on this world's trails at density 1; the soak's load at density {scale:.2}"));
            let arms = [("off", None), ("A max 1024", Some(mk(1024))), ("A max 16384", Some(mk(16384))), ("A at the soak's 9410-speck load, max 16384", Some(soak))];
            let mut lives: Vec<Live> = arms
                .iter()
                .map(|(n, c)| Live::new(&Arm { name: n.to_string(), lines: vec![], cfg: c.clone() }, fade_s))
                .collect();
            // Ease every arm in on the frozen world: the budget and the weights over 5 s.
            for l in lives.iter_mut() {
                l.observe(&sim, &[]);
            }
            let tick = sim.world().tick();
            let t_end = tick as f64 / HZ + 5.0;
            for k in 0..=50 {
                let t = tick as f64 / HZ + 0.1 * f64::from(k);
                for l in lives.iter_mut() {
                    l.advance(t);
                }
            }
            sink.set_clock(tick, 0.0);
            for (name, camera) in &views {
                let mut times: Vec<Vec<CoreTimes>> = vec![Vec::new(); arms.len()];
                let mut grid = vec![0u8; (size.0 * size.1 * 4) as usize * arms.len()];
                for rep in 0..7 {
                    core.reset_history();
                    let tm = render_arms(&mut sink, &mut core, &mut lives, camera, t_end, size, &mut grid, 0, arms.len())?;
                    if rep >= 2 {
                        for (i, t) in tm.into_iter().enumerate() {
                            if let Some(t) = t {
                                times[i].push(t);
                            }
                        }
                    }
                }
                for (i, (arm, _)) in arms.iter().enumerate() {
                    let t = &times[i];
                    let m = |f: &dyn Fn(&CoreTimes) -> f64| median(t.iter().map(f).collect());
                    let (b, sub) = t.first().map_or((0, 0), |t| (t.particle_base, t.particle_submitted));
                    note(
                        &mut log,
                        format!(
                            "{name} {arm}: frame {:.2} ms, particles GPU {:.3} ms; base {b}, submitted {sub}; CPU prep {:.3} ms, upload {:.3} ms; emitters held {}",
                            m(&|t| t.frame()),
                            m(&|t| t.particles),
                            m(&|t| t.particle_prep),
                            m(&|t| t.particle_upload),
                            lives[i].book.len()
                        ),
                    );
                }
            }
            // The presenter's own cost at the tick: observe with trails on, 20 ticks.
            let mut fx = Effects::new(mk(16384), fade_s);
            let mut spent = Vec::new();
            for _ in 0..20 {
                sim.step();
                let started = Instant::now();
                fx.observe(&sim.world().view(), sim.flora().view(), sim.fauna().view(), Some(1));
                spent.push(started.elapsed().as_secs_f64() * 1e3);
            }
            let first = spent[0];
            note(&mut log, format!("presenter observe with trails on: first tick {first:.2} ms (routes built), then median {:.3} ms a tick", median(spent[1..].to_vec())));
            let started = Instant::now();
            for _ in 0..20 {
                let _ = grounds(&sim);
            }
            note(&mut log, format!("grounds alone: {:.3} ms a call", started.elapsed().as_secs_f64() * 1e3 / 20.0));
            std::fs::write(out.join("timing.txt"), &log)?;
        }
        _ => bail!("mode {mode}"),
    }
    note(&mut log, format!("done in {:.1} s", t0.elapsed().as_secs_f64()));
    std::fs::write(out.join(format!("{mode}.txt")), &log)?;
    std::fs::write(out.join(format!("{mode}.DONE")), "done\n")?;
    Ok(())
}
