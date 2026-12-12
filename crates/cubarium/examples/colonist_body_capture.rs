//! BODY-DRAW (2026-12-08): colonists drawn as their two base bodies (`render.fine.
//! colonist_bodies`), in the app's free camera, headless (never a window). Built with
//! `--features rtx`.
//!
//! ```text
//! colonist_body_capture stills|timing|smoke OUT --config TOML [--root DIR] [--size WxHxD]
//! colonist_body_capture field OUT --config TOML [--kit DIR] [--root DIR] [--size WxHxD] [--motion]
//! ```
//! Field uses the installed pair. Supply a kit directory with A and B pairs to compare two fittings.
//!
//! The fixture: the config's world founded small (128 x 128 unless `--size`, seed 53, 11:00),
//! colonists introduced on the flattest dry patch nearest the middle until two of each build
//! (by the stand-in, `cubarium::voxel::fine::stand_in`) are in; those four are kept, the rest
//! left out of the staged world. The sim is not stepped: each frame stages that world with the
//! four given a state by hand (the renderer reads the sim's bodies). One man and one woman walk
//! at the colonist's cruise (its manifest's), one from each side, past the two others, who stand
//! still facing the camera; at 1.5 s the walkers are beside them. The camera is the app's free
//! camera (perspective) at the game's 45-degree pitch, aimed at the group, in the app's default
//! look with four samples.
//!
//! Arms: `on`, the colonists' rig loaded (the switch on), and `off`, without it (the switch off:
//! today's figure). Both in one process, one world.
//! - `stills OUT`: per arm, the frame at 1.5 s at four zooms, 16, 32, 64 and 128 voxels across
//!   (2, 4, 8 and 16 m), 1280 x 720: `OUT/<arm>-<across>.png`.
//! - `timing OUT`: per arm, twice, off on off on, 240 frames of the scene at 3840 x 2160 at 64
//!   voxels across, after the scene's start held for 9 s (past layer B's release after the
//!   warm-up's level change) and 60 settling frames: the GPU frame's and the fine pass's
//!   milliseconds (median, 95th percentile), the fine pass's faces and bytes, the device's
//!   allocation by label and what changed between arms, and a frame trace of the fine pass's
//!   fading and layer B's size.
//!   And `OUT/on-close.png`: the two standing (a man and a woman, facing the camera) at the
//!   closest zoom, aimed at their chests, at 0.5 s.
//! - `smoke OUT`: the `on` stills at 320 x 180.
//!
//! `OUT/log.txt` says which colonist is which, the fine level each was drawn at, and the
//! numbers (the fine models must have loaded).
#![forbid(unsafe_code)]

#[path = "colonist_body_capture/field.rs"]
mod field;

use std::path::{Path, PathBuf};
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
const PITCH: f32 = 45.0;
const YAW: f32 = 25.0;
/// Half the side of the flat patch, voxels.
const PATCH: i64 = 8;
/// The still's moment, seconds into the scene.
const STILL_S: f64 = 1.5;
const ZOOMS: [f32; 4] = [16.0, 32.0, 64.0, 128.0];
/// The timing's zoom: voxels across.
const TIMING_ACROSS: f32 = 64.0;
const SWAP: f64 = 1.0;
/// The timing's hold before its scene, seconds (BODY-DRAW-2: past layer B's release).
const HOLD_S: f64 = 9.0;
/// The close still: its moment, and how far above the group's aim it looks (world voxels).
const CLOSE_S: f64 = 0.5;
const CLOSE_RISE: f32 = 2.0;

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

/// A colonist of the scene: its id, whether it walks, its heading and where it is at the
/// still's moment (metres).
#[derive(Clone, Copy, Debug)]
struct Cast {
    id: u64,
    walks: bool,
    heading: f64,
    at: [f64; 2],
}

struct Fixture {
    sim: Sim,
    cast: Vec<Cast>,
    /// Every body staged (the four colonists among them, as introduced).
    base: Vec<Animal>,
    centre: [f32; 3],
    cruise: f64,
}

fn dry(world: &World, x: i64, z: u32) -> Option<u32> {
    let v = world.view();
    let y = v.surface_y(x, z)?;
    (y + 2 < world.config().height && v.free_at(x, y + 1, z) <= 0.0).then_some(y)
}

/// The flattest dry patch nearest the middle: every column within `PATCH` dry and within one
/// voxel of the centre's ground, and no plant rooted within `PATCH` + 3 (so none hides them).
fn patch(world: &World, plants: &std::collections::HashSet<(i64, i64)>) -> Option<[i64; 2]> {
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
                let r = PATCH + 3;
                if (-r..=r).any(|oz| (-r..=r).any(|ox| plants.contains(&((cx + ox).rem_euclid(w), (cz + oz).rem_euclid(d))))) {
                    continue;
                }
                let flat = (-PATCH..=PATCH).all(|oz| (-PATCH..=PATCH).all(|ox| dry(world, (cx + ox).rem_euclid(w), (cz + oz).rem_euclid(d) as u32).is_some_and(|y| y.abs_diff(g) <= 1)));
                if flat {
                    return Some([cx, cz]);
                }
            }
        }
    }
    None
}

fn fixture(cfg: &VoxelConfig, run: &mut Run, field: bool) -> Result<Fixture> {
    let mut params = cfg.sim.clone();
    params.world.day.start_hour = 11.0;
    let t = Instant::now();
    let prepared = cubarium_session::prepare_new(&params, &cubarium_session::WorldSpec { seed: Some(53), ..Default::default() })?;
    let (world, flora, mut fauna) = (prepared.world, prepared.flora, prepared.fauna);
    let c = world.config().clone();
    let v = c.voxel_m;
    let plants: std::collections::HashSet<(i64, i64)> = flora.view().stands.iter().map(|s| (i64::from(s.site.x), i64::from(s.site.z))).collect();
    let at = if field {
        field::clearing(&world, flora.view(), run).context("no open camera path to a dry clearing")?
    } else {
        patch(&world, &plants).context("no flat dry patch clear of plants")?
    };
    if field {
        ensure!(fauna.apply(&world, FaunaCommand::IntroduceFounder {
            x: at[0], z: at[1] as u32, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0,
        }), "could not stage the frondgrazer");
    }
    let before: std::collections::HashSet<u64> = fauna.view().animals.iter().map(|a| a.id).collect();
    // Colonists until two of each build are in (the stand-in's build: 0 the man, 1 the woman).
    let mut builds: [Vec<u64>; 2] = [Vec::new(), Vec::new()];
    for k in 0..40 {
        if builds.iter().all(|b| b.len() >= 2) {
            break;
        }
        let known: std::collections::HashSet<u64> = fauna.view().animals.iter().map(|a| a.id).collect();
        ensure!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x: at[0], z: at[1] as u32, founder: Founder::Colonist, stores: StartingStores::FULL, heading_rad: 0.0 }), "colonist {k} was refused");
        let id = fauna.view().animals.iter().map(|a| a.id).find(|id| !known.contains(id)).context("no new body")?;
        let b = cubarium::voxel::fine::stand_in(id, 2, 1).0 as usize;
        if builds[b].len() < 2 {
            builds[b].push(id);
        }
    }
    ensure!(builds.iter().all(|b| b.len() == 2), "two of each build in 40 colonists: {builds:?}");
    let keep: std::collections::HashSet<u64> = builds.iter().flatten().copied().collect();
    let base: Vec<Animal> = fauna.view().animals.iter().filter(|a| before.contains(&a.id) || keep.contains(&a.id)).copied().collect();
    let cruise = fauna.view().config.manifest(Founder::Colonist).cruise_m_per_s;
    for a in base.iter().filter(|a| a.founder == Some(Founder::Colonist) && !keep.contains(&a.id)) {
        let (b, tone) = cubarium::voxel::fine::stand_in(a.id, 2, 5);
        run.note(format!("the world's own colonist {} ({}, tone {tone}) at ({:.1}, {:.1}) m, {:?}", a.id, ["man", "woman"][b as usize], a.pose.x, a.pose.z, a.state));
    }
    // The camera looks along yaw 25 degrees; the standing two face it, the walkers cross in
    // front of and behind them along x.
    let (cx, cz) = ((at[0] as f64 + 0.5) * v, (at[1] as f64 + 0.5) * v);
    let face_cam = std::f64::consts::PI + f64::from(YAW).to_radians();
    let cast = vec![
        Cast { id: builds[0][0], walks: true, heading: 0.0, at: [cx - SWAP * 0.3, cz - SWAP * 0.6] },
        Cast { id: builds[1][0], walks: true, heading: std::f64::consts::PI, at: [cx + SWAP * 0.3, cz + SWAP * 0.6] },
        Cast { id: builds[0][1], walks: false, heading: face_cam, at: [cx - SWAP * 0.45, cz] },
        Cast { id: builds[1][1], walks: false, heading: face_cam, at: [cx + SWAP * 0.45, cz] },
    ];
    let ground = world.view().surface_y(at[0], at[1] as u32).unwrap_or(0);
    let centre = [(cx / v) as f32, ground as f32 + 1.0 + 3.5, (cz / v) as f32];
    // The fitting assigns its own display IDs.
    if !field {
        for (k, c) in cast.iter().enumerate() {
            let (b, tone) = cubarium::voxel::fine::stand_in(c.id, 2, 5);
            run.note(format!("colonist {} ({}): {} , tone {} of 5 (light to deep), {}", c.id, ["walker A", "walker B", "stander A", "stander B"][k], ["man", "woman"][b as usize], tone + 1, if c.walks { "walks" } else { "stands" }));
        }
    }
    run.note(format!("world {}x{}x{} (seed 53) founded in {:.1} s; the group at ({}, {}); colonist cruise {cruise:.3} m/s", c.width, c.height, c.depth, t.elapsed().as_secs_f64(), at[0], at[1]));
    let sim = Sim::ambient(world, flora, fauna, params.sim_config());
    Ok(Fixture { sim, cast, base, centre, cruise })
}

/// The world's ticks over `seconds`: every other body as founded, the four placed and given
/// their state (the walkers at cruise, at their still place at [`STILL_S`]).
fn ticks(f: &Fixture, seconds: f64) -> Vec<Vec<Animal>> {
    let c = f.sim.world().config();
    let v = c.voxel_m;
    let (w, d) = (f64::from(c.width) * v, f64::from(c.depth) * v);
    let wv = f.sim.world().view();
    let n = (seconds * HZ).ceil() as usize + 2;
    (0..n)
        .map(|k| {
            let t = k as f64 / HZ;
            let mut animals = f.base.clone();
            for c in &f.cast {
                let a = animals.iter_mut().find(|a| a.id == c.id).expect("a cast body");
                let along = if c.walks { (t - STILL_S) * f.cruise } else { 0.0 };
                a.pose.heading_rad = c.heading;
                let (fx, fz) = a.pose.forward();
                a.pose.x = (c.at[0] + fx * along).rem_euclid(w);
                a.pose.z = (c.at[1] + fz * along).rem_euclid(d);
                let g = wv.surface_y((a.pose.x / v).floor() as i64, (a.pose.z / v).floor() as u32).unwrap_or(0);
                a.pose.y_m = f64::from(g + 1) * v;
                // Its support face under it (the figure stands on it).
                a.site = cubarium_voxel_flora::Site { x: (a.pose.x / v).floor() as u32, y: g, z: (a.pose.z / v).floor() as u32 };
                a.speed_m_s = if c.walks { f.cruise } else { 0.0 };
                a.state = if c.walks { State::Walking } else { State::Resting };
                a.rest = None;
                a.strike = None;
            }
            animals
        })
        .collect()
}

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

/// Plays `ticks` from scene time `from_s` for `seconds` at `across` voxels, the camera on
/// `centre` (world voxels), calling `each` with every frame; `clock` is (presenter seconds, tick base, last
/// tick staged), so ticks keep increasing across plays.
#[allow(clippy::too_many_arguments)]
fn play<T: SinkTarget>(
    sink: &mut VoxelGpuSink<T>, f: &Fixture, ticks: &[Vec<Animal>], from_s: f64, seconds: f64, across: f32, centre: [f32; 3], size: (u32, u32), film0: Instant,
    clock: &mut (f64, u64, Option<u64>), mut each: impl FnMut(&free_cam::FreeFrame, &VoxelGpuSink<T>),
) -> Result<free_cam::FreeFrame> {
    let frames = (seconds * f64::from(FPS)).round().max(1.0) as usize;
    let view: CoreView = CoreCamera::framing(centre, YAW, PITCH, free_cam::FOV_Y_DEG, across, size).view(size);
    let mut last = None;
    for i in 0..frames {
        let local = from_s + i as f64 / f64::from(FPS);
        let k = ((local * HZ).floor() as usize).min(ticks.len() - 2);
        let w = (local * HZ).fract();
        let tick = clock.1 + k as u64;
        let mut upload = false;
        if clock.2 != Some(tick) {
            stage(sink, f, &ticks[k], tick)?;
            clock.2 = Some(tick);
            upload = true;
        }
        clock.0 += 1.0 / f64::from(FPS);
        sink.set_presenter_clock(Some(film0 + Duration::from_secs_f64(clock.0)));
        sink.set_clock(tick, w);
        let fr = sink.free_frame(&view, free_cam::app_look(), size, upload)?;
        each(&fr, sink);
        last = Some(fr);
    }
    last.context("no frame")
}

fn warm<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, f: &Fixture, tick: u64, run: &mut Run) -> Result<()> {
    let tiny = (160u32, 90u32);
    let view = CoreCamera::framing(f.centre, YAW, PITCH, free_cam::FOV_Y_DEG, 40.0, tiny).view(tiny);
    stage(sink, f, &f.base, tick)?;
    let t = Instant::now();
    for i in 0..400 {
        sink.free_frame(&view, free_cam::app_look(), tiny, i == 0)?;
        if sink.free_core_state().is_some_and(|s| s.0) && i >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    run.note(format!("warm in {:.1} s; fine {:?}", t.elapsed().as_secs_f64(), sink.fine_stats().map(|s| (s.instances, s.model_bytes))));
    Ok(())
}

/// The cast's fine levels in the last frame (`None`: not drawn fine).
fn levels<T: SinkTarget>(sink: &VoxelGpuSink<T>, f: &Fixture) -> Vec<Option<u8>> {
    let picks = sink.free_fine_picks();
    f.cast.iter().map(|c| picks.iter().find(|p| p.key == c.id).map(|p| p.level)).collect()
}

fn set_arm<T: SinkTarget>(sink: &mut VoxelGpuSink<T>, cfg: &VoxelConfig, arm: &str) -> Result<()> {
    let mut rigs = cfg.render.fine.rigs.clone();
    if arm == "off" {
        rigs.remove("colonist");
    } else {
        ensure!(rigs.contains_key("colonist"), "the config has no colonist rig entry");
    }
    sink.set_fine_rigs(rigs)
}

fn stills(sink: &mut VoxelGpuSink<Offscreen>, f: &Fixture, cfg: &VoxelConfig, arms: &[&str], size: (u32, u32), run: &mut Run) -> Result<()> {
    let ticks = ticks(f, STILL_S + 0.5);
    let mut base = 1000u64;
    for &arm in arms {
        set_arm(sink, cfg, arm)?;
        warm(sink, f, base, run)?;
        base += 100;
        for across in ZOOMS {
            let mut clock = (0.0, base, None);
            let fr = play(sink, f, &ticks, 0.0, STILL_S, across, f.centre, size, Instant::now(), &mut clock, |_, _| {})?;
            base += ticks.len() as u64 + 10;
            let name = format!("{arm}-{across:.0}.png");
            cubarium_gpu::target::write_png(&run.out.join(&name), size.0, size.1, &fr.rgba)?;
            run.note(format!("{name}: fine levels (walker A, walker B, stander A, stander B) {:?}; fine instances {:?}", levels(sink, f), sink.fine_stats().map(|s| s.instances)));
        }
        // The two standing (a man and a woman) facing the camera, close: the closest zoom on
        // them at chest height, at 0.5 s (the walkers still well off to the sides).
        if arm == "on" {
            let mut clock = (0.0, base, None);
            let at = [f.centre[0], f.centre[1] + CLOSE_RISE, f.centre[2]];
            let fr = play(sink, f, &ticks, 0.0, CLOSE_S, ZOOMS[0], at, size, Instant::now(), &mut clock, |_, _| {})?;
            base += ticks.len() as u64 + 10;
            let name = format!("{arm}-close.png");
            cubarium_gpu::target::write_png(&run.out.join(&name), size.0, size.1, &fr.rgba)?;
            run.note(format!("{name}: {} across on the standers, fine levels (walker A, walker B, stander A, stander B) {:?}", ZOOMS[0], levels(sink, f)));
        }
    }
    Ok(())
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn timing(sink: &mut VoxelGpuSink<Offscreen>, f: &Fixture, cfg: &VoxelConfig, run: &mut Run) -> Result<()> {
    let size = (3840u32, 2160u32);
    // The walkers cross the view: 5 s of scene, looped by the clock.
    let ticks = ticks(f, 5.0);
    let mut base = 100_000u64;
    let mut last: Option<(String, cubarium_gpu::wgpu_backend::memory::MemoryReport)> = None;
    for arm in ["off", "on", "off", "on"] {
        set_arm(sink, cfg, arm)?;
        warm(sink, f, base, run)?;
        base += 100;
        let mut clock = (0.0, base, None);
        // Frame by frame: the fine pass's fading instances and layer B's size, logged where
        // either changes.
        let mut trace: Vec<String> = Vec::new();
        let mut frame_no = 0u32;
        let mut was: Option<(u32, u32, [u32; 8], Option<(u32, u32)>)> = None;
        let mut watch = |s: &VoxelGpuSink<Offscreen>| {
            let st = s.fine_stats();
            let now = (st.map_or(0, |s| s.fading), st.map_or(0, |s| s.style_fading), st.map_or([0; 8], |s| s.per_level), s.layer_b().map(|b| b.1));
            if was != Some(now) {
                trace.push(format!("frame {frame_no}: fading {} (style {}), per level {:?}, layer B {:?}", now.0, now.1, now.2, now.3));
                was = Some(now);
            }
            frame_no += 1;
        };
        // BODY-DRAW-2: first the scene held at its start for `HOLD_S` at the timing's size: the
        // jump from the warm-up's tiny view makes the fine bodies change level, and that
        // cross-fade takes the animals' layer B at full screen (the planner's rect covers the
        // fading bodies' spheres with a 2 m margin), which the planner keeps for two quiet
        // windows (2 x 240 frames). Held past that, the memory read is the steady state's.
        play(sink, f, &ticks[..2], 0.0, HOLD_S, TIMING_ACROSS, f.centre, size, Instant::now(), &mut clock, |_, s| watch(s))?;
        play(sink, f, &ticks, 0.0, 1.0, TIMING_ACROSS, f.centre, size, Instant::now(), &mut clock, |_, s| watch(s))?;
        let (mut gpu, mut figures, mut faces, mut wall) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        play(sink, f, &ticks, 1.0, 4.0, TIMING_ACROSS, f.centre, size, Instant::now(), &mut clock, |fr, s| {
            watch(s);
            if let Some(t) = fr.times {
                gpu.push(t.frame());
                figures.push(t.figures);
            }
            wall.push(fr.wall_ms);
            faces.push(s.fine_stats().map_or(0.0, |st| st.faces as f64));
        })?;
        base += ticks.len() as u64 + 10;
        let st = sink.fine_stats();
        ensure!(!gpu.is_empty(), "no GPU times");
        run.note(format!(
            "timing {arm}: {} frames at {}x{}, {TIMING_ACROSS} across: GPU frame median {:.3} ms, p95 {:.3}; figures pass (fine models in it) median {:.3} ms; wall median {:.2} ms; \
             fine instances {:?}, faces median {:.0}, model bytes {:?}, fine buffers {:?} B; device allocated/reserved {:?} B; levels {:?}",
            gpu.len(), size.0, size.1, pct(&mut gpu.clone(), 0.5), pct(&mut gpu, 0.95), pct(&mut figures, 0.5), pct(&mut wall, 0.5),
            st.map(|s| s.instances), pct(&mut faces, 0.5), st.map(|s| s.model_bytes), sink.fine_buffer_bytes(), sink.device_bytes(), levels(sink, f)
        ));
        run.note(format!("trace {arm} ({:.0} frames held, 60 settling, then the timed 240):\n{}", HOLD_S * f64::from(FPS), trace.join("\n")));
        // What the device holds, by label, and what changed from the arm before (over 1 MiB).
        if let Some(now) = sink.memory_report() {
            run.note(format!("memory {arm}:\n{}", now.table(12)));
            if let Some((was_arm, was)) = &last {
                let mut labels: Vec<&str> = now.labels.iter().chain(&was.labels).map(|l| l.label.as_str()).collect();
                labels.sort_unstable();
                labels.dedup();
                let mut rows: Vec<(i64, String)> = labels
                    .iter()
                    .map(|&l| (now.bytes_of(l) as i64 - was.bytes_of(l) as i64, format!("{l} ({}x, was {}x)", now.count_of(l), was.count_of(l))))
                    .filter(|(d, _)| d.unsigned_abs() > 1 << 20)
                    .collect();
                rows.sort_by_key(|r| -r.0.abs());
                let lines: Vec<String> = rows.iter().map(|(d, l)| format!("{:>+10.1} MiB  {l}", *d as f64 / 1048576.0)).collect();
                run.note(format!("memory {was_arm} -> {arm}: {:+.1} MiB allocated\n{}", (now.allocated as i64 - was.allocated as i64) as f64 / 1048576.0, lines.join("\n")));
            }
            last = Some((arm.to_string(), now));
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let usage = "colonist_body_capture stills|timing|smoke|field OUT --config TOML [--root DIR] [--size WxHxD] [--kit DIR] [--motion]";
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
        (cfg.sim.world.width, cfg.sim.world.depth) = (128, 128);
    }
    // The rig folders' paths are relative to a checkout (the tracked `assets/` folders):
    // `--root` (default the main checkout) roots them.
    let root = PathBuf::from(flag("--root").unwrap_or_else(|| "/home/wrysk/wryskware/cubarium".into()));
    let rooted = |p: &Path| if p.is_relative() { root.join(p) } else { p.to_path_buf() };
    // The app's defaults: models, lit, the fine pass on at its normal detail, and the
    // colonists' switch on (the `off` arm leaves their entry out, as the switch does).
    cfg.figures.plants = PlantDraw::Models;
    cfg.lighting = Lighting::Lit;
    cfg.render.fine.enabled = true;
    cfg.render.fine.colonist_bodies = true;
    cfg.render.fine.models_dir = rooted(&cfg.render.fine.models_dir);
    cfg.render.fine.plants_dir = rooted(&cfg.render.fine.plants_dir);
    cfg.models_dir = rooted(&cfg.models_dir);
    cfg.textures_dir = rooted(&cfg.textures_dir);
    let mut rigs = cfg.render.fine.rig_entries();
    for r in rigs.values_mut() {
        r.dir = rooted(&r.dir);
        for st in &mut r.age_stages {
            st.dir = rooted(&st.dir);
        }
        r.bodies = r.bodies.iter().map(|d| rooted(d)).collect();
        if !r.perched_dir.as_os_str().is_empty() {
            r.perched_dir = rooted(&r.perched_dir);
        }
    }
    cfg.render.fine.rigs = rigs;
    cfg.render.fine.rig_dir = None;
    cfg.render.fine.rig_per_world = None;
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let compare = mode == "field" && argv.iter().any(|a| a == "--kit");
    if compare {
        let kit = PathBuf::from(flag("--kit").context("field needs --kit DIR")?);
        field::load(&mut cfg, &kit)?;
    }
    run.note(format!("{mode}: config {}, world {}x{}x{}, root {}, colonist entry {:?}", config.display(), cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth, root.display(), cfg.render.fine.rigs.get("colonist")));
    let f = fixture(&cfg, &mut run, mode == "field")?;
    let mut sink = new_sink(&cfg, &f)?;
    match mode.as_str() {
        "field" => field::capture(&mut sink, f, &mut run, compare, argv.iter().any(|a| a == "--motion"))?,
        "stills" => stills(&mut sink, &f, &cfg, &["on", "off"], (1280, 720), &mut run)?,
        "timing" => timing(&mut sink, &f, &cfg, &mut run)?,
        "smoke" => stills(&mut sink, &f, &cfg, &["on"], (320, 180), &mut run)?,
        _ => anyhow::bail!("{usage}"),
    }
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    Ok(())
}
