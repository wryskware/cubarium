//! `voxel_temperament_capture`: a bold and a shy seedporter meeting the same Veilhound, side by
//! side, headless, straight to an MP4 (TEMPERAMENT, `design/temperament-2026-10-18.md` §0
//! call 7: make the dial visible).
//!
//! ```text
//! cargo run -p cubarium --release --example voxel_temperament_capture -- OUT.mp4 \
//!     [--amplitude 0.8] [--px 8] [--scale 1] [--gap-m 15.5] [--lead-s 2] [--tail-s 4] [--max-s 20] \
//!     [--dry] [--trace]
//! ```
//!
//! Two identical flat arenas (a 32 m ring, 4 m deep, 0.25 m voxels, the day clock off so both
//! are awake), each with one grown seedporter and one grown Veilhound `--gap-m` from it along
//! the ring. The only difference is the seedporter's temperament: left bold +1, right bold −1,
//! its other traits 0, at the lineage's `temperament.amplitude` set to `--amplitude` (0.4
//! shipped). The bold dial moves its flight distances (`vigilance.flee_start_m`,
//! `flee_stop_m`, `calm_margin_m`).
//!
//! The threat is staged: the hound stands for `--lead-s`, then walks at its cruise straight
//! at the seedporter wherever it is (the short way round the ring), holding 1.5 m off it. Its
//! pose, speed and state are written after every tick, so its own rules never steer it and
//! the two approaches start alike. The seedporters run their own rules.
//!
//! Pass one runs both arenas without drawing and logs, per side, the hound's distance when the
//! seedporter first held it as a threat and at every flight start. The clip ends `--tail-s`
//! after the later first flight (at most `--max-s`); `--dry` stops there, and `--trace`
//! prints each seedporter's record every half second. Pass two runs them again and draws 60
//! frames a second of world time (three per 20 Hz tick), the two rasters side by side, piped
//! to ffmpeg (x264, yuv444p, crf 12, nearest-neighbour upscale) with a label band on top. The
//! GPU renderer is offscreen; no window is opened, and no frame PNG is written.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

use anyhow::{Context, Result, bail};

use cubarium::sink::gpu::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::model::ModelLibrary;
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, OrganismLook, VoxelConfig};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_fauna::perception::class;
use cubarium_voxel_fauna::temperament::Amplitude;
use cubarium_voxel_fauna::{
    Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores, State, TICK_HZ, Temperament,
};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig};

const VOXEL_M: f64 = 0.25;
const WIDTH: u32 = 128;
const DEPTH: u32 = 16;
const HEIGHT: u32 = 8;
/// The hound stops this far (centres) from the seedporter.
const HOLD_M: f64 = 1.5;
const PREY: Founder = Founder::Seedporter;
const HOUND: Founder = Founder::Chorister;

fn ring_m() -> f64 {
    f64::from(WIDTH) * VOXEL_M
}

/// The short way round the ring from `a` to `b`, metres.
fn ring_dx(a: f64, b: f64) -> f64 {
    let r = ring_m();
    let d = b - a;
    d - r * (d / r).round()
}

fn world() -> World {
    let cfg = Config {
        width: WIDTH,
        height: HEIGHT,
        depth: DEPTH,
        voxel_m: VOXEL_M,
        rain_m_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, ..Default::default() },
        ..Config::default()
    };
    let mut w = World::empty(cfg.clone());
    for z in 0..cfg.depth {
        for x in 0..i64::from(cfg.width) {
            for (y, material) in [(0, Material::Bedrock), (1, Material::Soil)] {
                w.apply(VoxelCommand::SetMaterial { x, y, z, material });
            }
        }
    }
    w
}

/// One arena: a seedporter of `bold` and a Veilhound `gap_m` behind it.
struct Arena {
    sim: Sim,
    prey: u64,
    hound: u64,
    /// The hound's walk, metres per second.
    speed: f64,
    /// The hound's distance (centres, metres) when the seedporter first held it as a threat.
    sensed: Option<(u64, f64)>,
    /// Each flight start: the tick and the hound's distance.
    flights: Vec<(u64, f64)>,
    fleeing: bool,
    tick: u64,
    /// Print the prey's record every half second (`--trace`).
    trace: bool,
}

impl Arena {
    fn new(bold: f64, amplitude: f64, gap_m: f64) -> Result<Arena> {
        let world = world();
        let mut cfg = FaunaConfig::default();
        cfg.founders[PREY.index()].temperament.amplitude =
            Amplitude { bold: amplitude, social: amplitude, restless: amplitude };
        let mut fauna = Fauna::new(cfg);
        let z = DEPTH / 2;
        let prey_x = i64::from(WIDTH) * 5 / 8;
        let hound_x = prey_x - (gap_m / VOXEL_M).round() as i64;
        // The seedporter faces the way the hound comes (its sight is a 180° fan), the hound it.
        let mut place = |founder: Founder, x: i64, heading_rad: f64| -> Result<u64> {
            anyhow::ensure!(
                fauna.apply(
                    &world,
                    FaunaCommand::IntroduceFounder {
                        x,
                        z,
                        founder,
                        stores: StartingStores::FULL,
                        heading_rad,
                    }
                ),
                "could not place a {} at x {x}",
                founder.name()
            );
            Ok(fauna.animals().last().context("no body")?.id)
        };
        let prey = place(PREY, prey_x, -std::f64::consts::FRAC_PI_2)?;
        let hound = place(HOUND, hound_x, std::f64::consts::FRAC_PI_2)?;
        // The seedporter runs its shipped rules (an introduced body has no controller until one
        // is set); the hound gets none, so nothing of its own steers it.
        let teachers = fauna.view().config.teachers;
        anyhow::ensure!(fauna.set_controller(prey, cubarium_voxel_fauna::heuristic(PREY, teachers)), "no seedporter");
        for (id, founder, t) in [
            (prey, PREY, Temperament { bold, ..Temperament::NEUTRAL }),
            (hound, HOUND, Temperament::NEUTRAL),
        ] {
            let adult = fauna.view().config.founder(founder).core.body_max;
            let mut a = fauna.body_mut(id);
            a.body = adult;
            a.temperament = t;
        }
        let speed = fauna.view().config.manifest(HOUND).cruise_m_per_s;
        Ok(Arena {
            // The founded worlds' assembly (the sense field settled, the live schedule).
            sim: Sim::ambient(world, Flora::new(FloraConfig::default()), fauna, SimConfig::default()),
            prey,
            hound,
            speed,
            sensed: None,
            flights: Vec::new(),
            fleeing: false,
            tick: 0,
            trace: false,
        })
    }

    fn body(&self, id: u64) -> cubarium_voxel_fauna::Animal {
        *self.sim.fauna().animals().iter().find(|a| a.id == id).expect("the body is there")
    }

    fn distance(&self) -> f64 {
        let (p, h) = (self.body(self.prey).pose, self.body(self.hound).pose);
        ring_dx(h.x, p.x).hypot(p.z - h.z)
    }

    /// One tick, then the hound's scripted walk (from `walk_from` on) and the log.
    fn step(&mut self, walk_from: u64) {
        self.sim.step();
        self.tick += 1;
        let p = self.body(self.prey).pose;
        let start = self.body(self.hound);
        let (dx, dz) = (ring_dx(start.pose.x, p.x), p.z - start.pose.z);
        let d = dx.hypot(dz);
        let go = if self.tick >= walk_from { (self.speed / f64::from(TICK_HZ)).min((d - HOLD_M).max(0.0)) } else { 0.0 };
        {
            let ring = ring_m();
            let mut a = self.sim.fauna_mut().body_mut(self.hound);
            a.pose = start.pose;
            a.site = start.site;
            if d > 1e-9 {
                a.pose.heading_rad = dx.atan2(dz);
            }
            if go > 0.0 {
                a.pose.x = (a.pose.x + go * dx / d).rem_euclid(ring);
                a.pose.z += go * dz / d;
                a.site.x = ((a.pose.x / VOXEL_M) as u32).min(WIDTH - 1);
                a.site.z = ((a.pose.z / VOXEL_M) as u32).min(DEPTH - 1);
                a.still_ticks = 0;
            } else {
                a.still_ticks = a.still_ticks.saturating_add(1);
            }
            a.speed_m_s = go * f64::from(TICK_HZ);
            a.state = if go > 0.0 { State::Walking } else { State::Resting };
            a.strike = None;
        }
        let d = self.distance();
        if let Some(rec) = self.sim.fauna().percept(self.prey) {
            if self.sensed.is_none() && rec.tracks().iter().any(|t| t.class == class::THREAT && t.known) {
                self.sensed = Some((self.tick, d));
            }
            if rec.vigil.fleeing && !self.fleeing {
                self.flights.push((self.tick, d));
            }
            self.fleeing = rec.vigil.fleeing;
            if self.trace && self.tick % 10 == 0 {
                let a = self.body(self.prey);
                let th: Vec<String> = rec
                    .tracks()
                    .iter()
                    .filter(|t| t.class == class::THREAT)
                    .map(|t| format!("threat modes {:#x} moving {} posture {} age {}", t.modes, t.moving, t.posture, self.tick.saturating_sub(t.tick)))
                    .collect();
                let fv = self.sim.fauna().view();
                let readout = cubarium_voxel_fauna::vigil::threat_readout(fv.config, &a, rec, self.tick, self.sim.world().config().wrap_m(), VOXEL_M);
                eprintln!(
                    "    readout {readout:?} flees {} sample {} executed {:?} speed {:.2} alert {}",
                    fv.ledger.vigil.flees[PREY.index()],
                    a.intent.sample_tick,
                    a.intent.executed,
                    a.speed_m_s,
                    a.alert_ticks
                );
                eprintln!(
                    "  t {:.1} s d {d:.2} prey {:?} {:?} fleeing {} refuge {} calm_walk {} [{}]",
                    self.tick as f64 / f64::from(TICK_HZ),
                    a.state,
                    a.mobility.mode,
                    rec.vigil.fleeing,
                    rec.vigil.refuge,
                    rec.vigil.calm_walk,
                    th.join("; ")
                );
            }
        }
    }

    fn report(&self, side: &str) -> String {
        let hz = f64::from(TICK_HZ);
        let fmt = |(t, d): (u64, f64)| format!("{d:.2} m at {:.2} s", t as f64 / hz);
        let flights: Vec<String> = self.flights.iter().map(|&f| fmt(f)).collect();
        format!(
            "{side}: hound first held as a threat {}; flight starts [{}]; now {:.2} m apart, prey {:?}",
            self.sensed.map_or("never".into(), fmt),
            flights.join(", "),
            self.distance(),
            self.body(self.prey).state
        )
    }
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let mut out = None;
    let (mut amplitude, mut px, mut scale) = (0.8f64, 8u32, 1u32);
    let (mut gap_m, mut lead_s, mut tail_s, mut max_s) = (15.5f64, 2.0f64, 4.0f64, 20.0f64);
    let (mut trace, mut dry) = (false, false);
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = |k: &str| args.next().with_context(|| format!("{k} VALUE"));
        match a.as_str() {
            "--amplitude" => amplitude = val("--amplitude")?.parse()?,
            "--px" => px = val("--px")?.parse()?,
            "--scale" => scale = val("--scale")?.parse()?,
            "--gap-m" => gap_m = val("--gap-m")?.parse()?,
            "--lead-s" => lead_s = val("--lead-s")?.parse()?,
            "--tail-s" => tail_s = val("--tail-s")?.parse()?,
            "--max-s" => max_s = val("--max-s")?.parse()?,
            "--trace" => trace = true,
            "--dry" => dry = true,
            _ if out.is_none() => out = Some(PathBuf::from(a)),
            _ => bail!("unexpected argument {a}"),
        }
    }
    let out = out.context("usage: voxel_temperament_capture OUT.mp4 [--amplitude A] [options]")?;
    anyhow::ensure!(gap_m < ring_m() / 2.0, "--gap-m must be under half the {} m ring", ring_m());
    cubarium_voxel::set_thread_override(1);
    let hz = f64::from(TICK_HZ);
    let walk_from = (lead_s * hz).round() as u64;
    let cap = (max_s * hz).round() as u64;
    let arenas = || -> Result<[Arena; 2]> { Ok([Arena::new(1.0, amplitude, gap_m)?, Arena::new(-1.0, amplitude, gap_m)?]) };

    // Pass one: when each first runs.
    let mut sides = arenas()?;
    for s in &mut sides {
        s.trace = trace;
    }
    let mut t = 0u64;
    while t < cap {
        t += 1;
        for s in &mut sides {
            s.step(walk_from);
        }
        if sides.iter().all(|s| s.flights.first().is_some_and(|&(f, _)| t >= f + (tail_s * hz) as u64)) {
            break;
        }
    }
    let last = t;
    eprintln!("amplitude {amplitude}, hound at {:.2} m/s, gap {gap_m} m, walking from {lead_s} s", sides[0].speed);
    eprintln!("{}", sides[0].report("bold +1"));
    eprintln!("{}", sides[1].report("shy -1"));
    if dry {
        return Ok(());
    }

    // Pass two: draw.
    let mut sides = arenas()?;
    let world_cfg = sides[0].sim.world().config().clone();
    let cfg = VoxelConfig {
        sim: cubarium_session::SimParams { world: world_cfg.clone(), ..Default::default() },
        raster_height: 0,
        px_per_voxel: px,
        lighting: Lighting::Flat,
        organisms: OrganismLook::Models,
        ..VoxelConfig::default()
    };
    let models = Arc::new(ModelLibrary::load(&cfg.models_dir, VOXEL_M).context("the baked models")?);
    let proj = Projection::new(cfg.tilt_degrees, px, 0, &world_cfg)?;
    let mut sinks = [
        VoxelGpuSink::new(&cfg, proj, VoxelGpuSinkOptions { models: Some(models.clone()), ..Default::default() })?,
        VoxelGpuSink::new(&cfg, proj, VoxelGpuSinkOptions { models: Some(models), ..Default::default() })?,
    ];
    let (rw, rh) = (u32::from(proj.raster_w), u32::from(proj.raster_h));
    // A 2 px seam between the two arenas.
    let seam = 2u32;
    let fw = 2 * rw + seam;
    let half = (rw + seam / 2) * scale;
    let band = 72u32;
    let label = |text: &str, x: String, size: u32| {
        format!("drawtext=text='{text}':x={x}:y=({band}-th)/2:fontsize={size}:fontcolor=white")
    };
    let vf = [
        format!("scale=iw*{scale}:ih*{scale}:flags=neighbor"),
        format!("pad=iw:ih+{band}:0:{band}:color=black"),
        label("bold", format!("({half}-tw)/2"), 44),
        label("shy", format!("{half}+({half}-tw)/2"), 44),
        label(&format!("amplitude {amplitude}"), "(w-tw)/2".into(), 28),
    ]
    .join(",");
    let mut ff = Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24"])
        .args(["-s", &format!("{fw}x{rh}"), "-framerate", "60", "-i", "-"])
        .args(["-vf", &vf])
        .args(["-c:v", "libx264", "-preset", "slow", "-crf", "12", "-pix_fmt", "yuv444p"])
        .arg(&out)
        .stdin(Stdio::piped())
        .spawn()
        .context("ffmpeg")?;
    let mut pipe = ff.stdin.take().context("ffmpeg stdin")?;
    let mut frames = 0u32;
    let mut frame = vec![0u8; (fw * rh * 3) as usize];
    for t in 1..=last {
        for s in &mut sides {
            s.step(walk_from);
        }
        for k in 0..3 {
            for (j, (s, sink)) in sides.iter().zip(sinks.iter_mut()).enumerate() {
                if k == 0 {
                    anyhow::ensure!(
                        sink.stage_view(&s.sim.world().view(), s.sim.flora().view(), s.sim.fauna().view()),
                        "no staging buffer"
                    );
                }
                sink.set_clock(t, f64::from(k) / 3.0);
                sink.render()?;
                let rgba = sink.read_raster()?;
                let x0 = j as u32 * (rw + seam);
                for (y, row) in rgba.chunks_exact((rw * 4) as usize).enumerate() {
                    let at = ((y as u32 * fw + x0) * 3) as usize;
                    for (i, p) in row.chunks_exact(4).enumerate() {
                        frame[at + 3 * i..at + 3 * i + 3].copy_from_slice(&p[..3]);
                    }
                }
            }
            pipe.write_all(&frame)?;
            frames += 1;
        }
    }
    drop(pipe);
    anyhow::ensure!(ff.wait()?.success(), "ffmpeg failed");
    eprintln!("pass two: {}", sides[0].report("bold +1"));
    eprintln!("pass two: {}", sides[1].report("shy -1"));
    println!("{frames} frames, {fw}x{rh} x{scale} (+{band} band), {:.1} s: {}", f64::from(frames) / 60.0, out.display());
    Ok(())
}
