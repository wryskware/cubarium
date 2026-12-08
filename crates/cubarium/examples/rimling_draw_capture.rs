//! RS-DRAW (2026-12-08): the rimling's swarms as dots and the skewgaze with its rig, in the
//! app's free camera, headless (never a window). Built with `--features rtx`.
//!
//! ```text
//! rimling_draw_capture stills|smoke OUT --config TOML [--root DIR] [--size WxHxD] [--dot-vox R] [--dot-shape disc|square|cube]
//! ```
//!
//! The fixture: the config's world founded small (128 x 128, seed 61, 10:00), then rimling pods
//! on the leafiest hosts (`Fauna::found_rimlings`, settled, 40 heads each) and a skewgaze pair
//! (`skewgaze::found_pair`, aloft at its nest tree, as the founding places it). The sim runs on;
//! nothing is placed or steered after the founding. Each picture is taken the first time its
//! subject appears away from the ring's seams, at the game's 45-degree pitch in the app's free
//! camera with four samples:
//! - `swarm-on-plant.png`: the largest settled pod, 28 voxels across;
//! - `swarm-in-flight.png`: a flying pod a second or more into its flight, 12 voxels across;
//! - `skewgaze-flying.png`, `skewgaze-perched.png` (a body perched two seconds or more), 8 across;
//! - `overview.png`: the first settled pod's surroundings, 64 voxels across.
//!
//! The pods lift off their hosts after `fauna.rimling.hop_s` (252 s) at the latest, so the run
//! goes on up to [`RUN_S`] of sim time for the flight. `OUT/log.txt` says what was found and
//! the fine pass's state (the fine models must have loaded).
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use cubarium::sink::gpu::voxel::hosted::free_cam;
use cubarium::sink::gpu::voxel::{Offscreen, OffscreenOptions, VoxelGpuSink};
use cubarium::voxel::figure::PlantDraw;
use cubarium::voxel::project::Projection;
use cubarium::voxel::{Lighting, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreLook, CoreView};
use cubarium_voxel_fauna::{Founder, MobilityMode};
use cubarium_voxel_sim::Sim;

const FPS: u32 = 60;
const HZ: f64 = cubarium_voxel::TICK_HZ as f64;
const PITCH: f32 = 45.0;
const YAW: f32 = 25.0;
/// The longest the sim runs looking for the subjects, seconds.
const RUN_S: f64 = 420.0;
/// Voxels a subject keeps from the ring's seams.
const SEAM_MARGIN: f32 = 10.0;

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

fn fixture(cfg: &VoxelConfig, run: &mut Run) -> Result<Sim> {
    let mut params = cfg.sim.clone();
    params.world.day.start_hour = 10.0;
    let prepared = cubarium_session::prepare_new(&params, &cubarium_session::WorldSpec { seed: Some(61), ..Default::default() })?;
    let (world, flora, mut fauna) = (prepared.world, prepared.flora, prepared.fauna);
    let plan = cubarium_voxel_fauna::pods::RimlingFounding { near: None, require_damp_soil: false, head_limit: 0, egg_cells: 0, eggs_per_cell: 0, young_hosts: 0, young_per_host: 0.0, pods: 8, heads_per_pod: 40 };
    let founded = fauna.found_rimlings(&world, &flora, &plan);
    let c = world.config().clone();
    let (cx, cz) = (0.5 * f64::from(c.width) * c.voxel_m, 0.5 * f64::from(c.depth) * c.voxel_m);
    let pair = cubarium_voxel_fauna::skewgaze::found_pair(&mut fauna, &world, &flora, cx, cz);
    run.note(format!("world {}x{}x{}: rimlings founded {founded:?}; skewgaze pair {pair:?}", c.width, c.height, c.depth));
    ensure!(founded.pods > 0, "no rimling pod was founded");
    let mut sim = Sim::ambient(world, flora, fauna, params.sim_config());
    sim.world_mut().set_water_every(1);
    Ok(sim)
}

fn new_sink(cfg: &VoxelConfig, sim: &Sim) -> Result<VoxelGpuSink<Offscreen>> {
    let mut cfg = cfg.clone();
    cfg.sim.world = sim.world().config().clone();
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    VoxelGpuSink::offscreen_with(&cfg, proj, cubarium::voxel::load_models(&cfg), OffscreenOptions::default())
}

fn stage(sink: &mut VoxelGpuSink<Offscreen>, sim: &Sim) -> Result<()> {
    let started = Instant::now();
    loop {
        if sink.stage_view(&sim.world().view(), sim.flora().view(), sim.fauna().view()) && !sink.light_pending() {
            return Ok(());
        }
        ensure!(started.elapsed() < Duration::from_secs(60), "the sky plane never arrived");
        sink.wait_sky(Duration::from_millis(20));
    }
}

fn look(cfg: &VoxelConfig) -> CoreLook {
    let mut look = CoreLook::four_samples();
    cfg.light.apply_antialiasing(&mut look, cubarium_voxel::registry::Antialiasing::FourSamples, cfg.light.taa_render_ratio);
    look
}

fn camera(focus: [f32; 3], across: f32, size: (u32, u32)) -> CoreView {
    CoreCamera::framing(focus, YAW, PITCH, free_cam::FOV_Y_DEG, across, size).view(size)
}

/// A still of the sim's current tick through `view`: 40 frames (two thirds of a second of the
/// presenter's clock, the pose and level fades settled), the last written to `path`.
fn still(sink: &mut VoxelGpuSink<Offscreen>, sim: &Sim, clock: &mut f64, view: &CoreView, size: (u32, u32), look: CoreLook, path: &Path) -> Result<()> {
    stage(sink, sim)?;
    let tick = sim.world().tick();
    let film0 = Instant::now();
    let mut fr = None;
    for i in 0..40 {
        *clock += 1.0 / f64::from(FPS);
        sink.set_presenter_clock(Some(film0 + Duration::from_secs_f64(*clock)));
        sink.set_clock(tick, 0.0);
        fr = Some(sink.free_frame(view, look, size, i == 0)?);
    }
    let fr = fr.context("no frame")?;
    cubarium_gpu::target::write_png(path, size.0, size.1, &fr.rgba)?;
    Ok(())
}

fn off_seam(sim: &Sim, p: [f32; 3]) -> bool {
    let c = sim.world().config();
    let inside = |v: f32, span: f32| v >= SEAM_MARGIN && v <= span - SEAM_MARGIN;
    // Off the x seam, and off the z seam or the world's z edge alike.
    inside(p[0], c.width as f32) && inside(p[2], c.depth as f32)
}

fn stills(cfg: &VoxelConfig, run: &mut Run, smoke: bool) -> Result<()> {
    let mut sim = fixture(cfg, run)?;
    let v = sim.world().config().voxel_m;
    let mut sink = new_sink(cfg, &sim)?;
    let size = if smoke { (960, 540) } else { (1920, 1080) };
    let look = look(cfg);
    let mut clock = 0.0;
    // Warm: the pipelines and the fine models, on a tiny picture.
    let first = sim.fauna().pods().pods().iter().max_by_key(|p| p.count).map(|p| p.pos.map(|x| (x / v) as f32)).context("no pod")?;
    let at = Instant::now();
    for i in 0..400 {
        stage(&mut sink, &sim)?;
        sink.set_clock(sim.world().tick(), 0.0);
        sink.free_frame(&camera(first, 40.0, (160, 90)), look, (160, 90), true)?;
        if sink.free_core_state().is_some_and(|s| s.0) && i >= 3 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    run.note(format!("warm in {:.1} s; fine {:?}", at.elapsed().as_secs_f64(), sink.fine_stats()));
    let dir = run.out.clone();
    let mut todo: Vec<&str> = vec!["swarm-on-plant", "overview", "swarm-in-flight", "skewgaze-flying", "skewgaze-perched"];
    let mut flying_since: std::collections::HashMap<u64, u64> = Default::default();
    let mut perched_since: std::collections::HashMap<u64, u64> = Default::default();
    let ticks = if smoke { 40 } else { (RUN_S * HZ) as u64 };
    for k in 0..=ticks {
        if k > 0 {
            sim.step();
        }
        if todo.is_empty() {
            break;
        }
        let tick = sim.world().tick();
        let pods = sim.fauna().pods().pods().to_vec();
        let birds: Vec<_> = sim.fauna().view().animals.iter().filter(|a| a.founder == Some(Founder::Skewgaze)).copied().collect();
        let vox = |p: [f64; 3]| p.map(|x| (x / v) as f32);
        for p in &pods {
            if p.flying() {
                flying_since.entry(p.id).or_insert(tick);
            } else {
                flying_since.remove(&p.id);
            }
        }
        for b in &birds {
            if b.mobility.mode == MobilityMode::Perched {
                perched_since.entry(b.id).or_insert(tick);
            } else {
                perched_since.remove(&b.id);
            }
        }
        let mut shots: Vec<(&str, [f32; 3], f32, String)> = Vec::new();
        if todo.contains(&"swarm-on-plant")
            && let Some(p) = pods.iter().filter(|p| !p.flying() && off_seam(&sim, vox(p.pos))).max_by_key(|p| p.count)
        {
            shots.push(("swarm-on-plant", vox(p.pos), 28.0, format!("pod {} settled, {} heads", p.id, p.count)));
            shots.push(("overview", vox(p.pos), 64.0, format!("round pod {} ({} pods, {} birds)", p.id, pods.len(), birds.len())));
        }
        if todo.contains(&"swarm-in-flight")
            && let Some(p) = pods.iter().filter(|p| p.flying() && off_seam(&sim, vox(p.pos)) && flying_since.get(&p.id).is_some_and(|&t| tick - t >= HZ as u64)).max_by_key(|p| p.count)
        {
            shots.push(("swarm-in-flight", vox(p.pos), 12.0, format!("pod {} flying, {} heads, from {:?} to {:?}", p.id, p.count, vox(p.prev_pos), vox(p.pos))));
        }
        let bird_at = |b: &cubarium_voxel_fauna::Animal| [(b.pose.x / v) as f32, (b.pose.y_m / v) as f32 + 1.0, (b.pose.z / v) as f32];
        if todo.contains(&"skewgaze-flying")
            && let Some(b) = birds.iter().find(|b| b.mobility.mode == MobilityMode::Fly && off_seam(&sim, bird_at(b)))
        {
            shots.push(("skewgaze-flying", bird_at(b), 8.0, format!("skewgaze {} flying, y {:.2} m", b.id, b.pose.y_m)));
        }
        if todo.contains(&"skewgaze-perched")
            && let Some(b) = birds.iter().find(|b| perched_since.get(&b.id).is_some_and(|&t| tick - t >= 2 * HZ as u64) && off_seam(&sim, bird_at(b)))
        {
            shots.push(("skewgaze-perched", bird_at(b), 8.0, format!("skewgaze {} perched, y {:.2} m", b.id, b.pose.y_m)));
        }
        for (name, focus, across, what) in shots {
            if !todo.contains(&name) {
                continue;
            }
            todo.retain(|n| *n != name);
            let path = dir.join(format!("{name}.png"));
            still(&mut sink, &sim, &mut clock, &camera(focus, across, size), size, look, &path)?;
            let parts = sink.particle_stats().map(|p| p.pods);
            let mb = sink.device_bytes().map(|(a, r)| (a >> 20, r >> 20));
            run.note(format!("{name}: tick {tick} ({:.0} s), {what}, at {focus:?}; pods held {}, dots {parts:?}; device MiB (allocated, reserved) {mb:?}; fine {:?}", k as f64 / HZ, sink.pods_held(), sink.fine_stats()));
        }
    }
    for name in todo {
        run.note(format!("{name}: not seen within {} s", ticks as f64 / HZ));
    }
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let usage = "rimling_draw_capture stills|smoke OUT --config TOML [--root DIR] [--size WxHxD] [--dot-vox R] [--dot-shape disc|square|cube]";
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
    // The tree the capture runs in (the checkout by default): its game files under `assets/`.
    let root = PathBuf::from(flag("--root").unwrap_or_else(|| ".".into()));
    let rooted = |p: &Path| if p.is_relative() { root.join(p) } else { p.to_path_buf() };
    // The app's defaults: models, lit, the fine pass on at its normal detail.
    cfg.figures.plants = PlantDraw::Models;
    cfg.lighting = Lighting::Lit;
    cfg.render.fine.enabled = true;
    cfg.render.fine.models_dir = rooted(&cfg.render.fine.models_dir);
    cfg.render.fine.plants_dir = rooted(&cfg.render.fine.plants_dir);
    cfg.models_dir = rooted(&cfg.models_dir);
    cfg.textures_dir = rooted(&cfg.textures_dir);
    let mut rigs = cfg.render.fine.rig_entries();
    for r in rigs.values_mut() {
        r.dir = rooted(&r.dir);
        if !r.old_dir.as_os_str().is_empty() {
            r.old_dir = rooted(&r.old_dir);
        }
        if !r.perched_dir.as_os_str().is_empty() {
            r.perched_dir = rooted(&r.perched_dir);
        }
    }
    cfg.render.fine.rigs = rigs;
    // A dot size or shape other than the shipped one (`[particles.rimling]`), for comparisons.
    if let Some(d) = flag("--dot-vox") {
        cfg.particles.rimling.dot_vox = d.parse()?;
    }
    if let Some(s) = flag("--dot-shape") {
        cfg.particles.rimling.shape = s.parse()?;
    }
    cfg.render.fine.rig_dir = None;
    cfg.render.fine.rig_per_world = None;
    run.note(format!("{mode}: config {}, world {}x{}x{}, root {}; rimling dots {:?}", config.display(), cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth, root.display(), cfg.particles.rimling));
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    match mode.as_str() {
        "stills" => stills(&cfg, &mut run, false)?,
        "smoke" => stills(&cfg, &mut run, true)?,
        _ => anyhow::bail!("{usage}"),
    }
    run.note(format!("done in {:.1} s", run.t0.elapsed().as_secs_f64()));
    Ok(())
}
