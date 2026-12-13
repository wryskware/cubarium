//! `app_tick` (APP-TICK): **the app's session, feed and presenter, headless**, to
//! find where a tick's time goes when the world runs inside the app. It builds what the Godot
//! extension builds (`crates/cubarium-godot/src/lib.rs`'s session options:
//! `worker_reserve = WORKER_RESERVE`, no view feed; `renderer.rs`'s [`Hosted`] at 60 fps on
//! `config/desktop/terrarium.toml`, the core-only free camera, the fine models on as
//! `game/main.gd`'s `FINE_DEFAULT`), loads a save through [`Session::load_blocking`] as the app
//! does, and runs it while the camera orbits (or holds still).
//!
//! What it does not do: Godot (its main and render threads, the GDScript meter) and the frame
//! handoff (the app shares frames in GPU memory; this reads them back, so the presenter copies
//! each frame to the CPU).
//!
//! ```text
//! scripts/run-study.py --slot 0 -- env CUBARIUM_GPU=5090 CUBARIUM_WATER_GPU=on \
//!     CUBARIUM_FRAME_LOG=1 CUBARIUM_PACK_LAPS=1 target/release/examples/app_tick \
//!     --save DIR [--width 2560 --height 1440] [--warm 15] [--seconds 30] [--weather clear] \
//!     [--orbit 12] [--threads N] [--reserve 4] [--no-hook] [--no-fine] [--pin PREFIX=CPUS ...]
//!     [--speed 1] [--day-seconds N [--start-hour H [--wait-for-sun-map]]]
//! ```
//!
//! Prints one `APP_TICK {json}` line for the measured window: ticks a second, the loop's time
//! by stage per tick (`Session::loop_stages`, so `step` is the step alone, as `step_ms`), the
//! hosted renderer's counters over the window (the session's post, its producer, the encoder,
//! free frames), and every thread group's CPU time and run-queue wait per wall second (from
//! `/proc/self/task/*/schedstat`; a group is a thread name with its digits dropped). With the
//! frame log on (`CUBARIUM_FRAME_LOG`), the encoder's `RENDER_METER` lines on stderr fall
//! between the window's `wall_start` and `wall_end`. Free-frame submissions carry the bound
//! solar phase and shadow projection events. Their GPU timings join by generation and tag.
//!
//! `--pin PREFIX=CPUS` (repeatable; `rest=CPUS` for every thread no prefix names) sets the
//! affinity of the threads whose name starts with `PREFIX` (`taskset -p`) after the warm-up
//! and again as the window opens, to try a core split between the sim's pool and the rest.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedOptions, HostedStats};
use cubarium_gpu::wgpu_backend::render_core::SunPath;
use cubarium_observatory::Command;
use cubarium_session::{LoopStage, Session, SessionOptions};
use serde_json::json;

#[derive(Parser)]
#[command(about = "The app's tick rate, headless: where a tick's time goes beside the step")]
struct Args {
    #[arg(long, default_value = "config/desktop/terrarium.toml")]
    config: PathBuf,
    /// A save directory; it is copied to `--scratch` and loaded from there (the session may
    /// write into a loaded world's home).
    #[arg(long)]
    save: PathBuf,
    #[arg(long)]
    scratch: PathBuf,
    #[arg(long, default_value_t = 2560)]
    width: u32,
    #[arg(long, default_value_t = 1440)]
    height: u32,
    /// Wall seconds before the window (the encoder and the sky settle).
    #[arg(long, default_value_t = 15.0)]
    warm: f64,
    #[arg(long, default_value_t = 30.0)]
    seconds: f64,
    /// App play speed, with the same clamping as the app's speed control.
    #[arg(long, default_value_t = 1.0)]
    speed: f64,
    /// Override a saved cycle's day length, in real seconds at 1x, keeping its solar phase.
    #[arg(long)]
    day_seconds: Option<f64>,
    /// Set a common starting solar hour (0–24, exclusive of 24) and hold it during warm-up.
    #[arg(long, requires = "day_seconds", conflicts_with_all = ["start_tick", "downpour_at", "flood_at"])]
    start_hour: Option<f64>,
    /// Finish pipeline compilation and draw a timed cached-sun frame before starting `--warm`.
    #[arg(long, requires = "start_hour", conflicts_with = "no_hook")]
    wait_for_sun_map: bool,
    /// `clear` or `downpour` (the console's `weather`), given before the warm-up.
    #[arg(long, default_value = "clear")]
    weather: String,
    /// Issue the render bench's downpour command when the session reaches this tick.
    #[arg(long)]
    downpour_at: Option<u64>,
    /// Issue the render bench's single 2621.44 m³ rain pulse at this tick, before measuring.
    #[arg(long)]
    flood_at: Option<u64>,
    /// The free camera's orbit, degrees a second (the in-app bench's 12; 0 holds it still).
    #[arg(long, default_value_t = 12.0)]
    orbit: f32,
    /// Sim threads (0: the app's, `available_parallelism` less `--reserve`).
    #[arg(long, default_value_t = 0)]
    threads: usize,
    #[arg(long, default_value_t = cubarium::sink::gpu::voxel::WORKER_RESERVE)]
    reserve: usize,
    /// No renderer: the session alone, as the app's loop would run with nothing drawing.
    #[arg(long)]
    no_hook: bool,
    #[arg(long)]
    no_fine: bool,
    /// The Settings page's fine detail (`normal` or `fine`, `WorldRenderer.set_fine_detail`);
    /// unset keeps the renderer's own.
    #[arg(long)]
    fine_detail: Option<String>,
    /// The Settings page's particle level (`off`, `low`, `medium`, `high`,
    /// `WorldRenderer.set_particle_level`); unset keeps the config's `[particles]`.
    #[arg(long)]
    particles: Option<String>,
    #[arg(long)]
    pin: Vec<String>,
    /// With `--no-hook`: a hook of this harness's own that only holds what the renderer's
    /// snapshot shares with the sim (`flora`: the cover and the burrs; `fauna`: the rows,
    /// larvae, clutches and colony events; `all`), from one period to the next, as the pack
    /// thread holds a snapshot while it encodes: the sim's copy-on-write and what it
    /// invalidates, without the encoder or the presenter.
    #[arg(long)]
    hold: Option<String>,
    /// Measure by ticks instead of seconds: warm until the world's tick reaches this one
    /// (at least `--warm` seconds), then measure `--ticks` ticks, so two runs time the same
    /// stretch of the world.
    #[arg(long)]
    start_tick: Option<u64>,
    #[arg(long, default_value_t = 600)]
    ticks: u64,
    /// SUNMAP-STALE: the viewer's sun shadows (`map` or `traced`), set before the world loads.
    #[arg(long)]
    sun_shadows: Option<cubarium_voxel::registry::SunShadows>,
    /// SUNMAP-STALE: seconds into the window at which the camera stops and the stills are
    /// taken into `--stills`: `stale.png` (as drawn, the world still running), the world paused,
    /// `caught_up.png` (`--catch-up` seconds later, the map's own scheduling), `traced.png` (the
    /// traced sun) and `fresh.png` (the cached map again, built from nothing for the present
    /// sun). The window ends there.
    #[arg(long, requires = "stills")]
    still_at: Option<f64>,
    #[arg(long)]
    stills: Option<PathBuf>,
    #[arg(long, default_value_t = 3.0)]
    catch_up: f64,
    /// SUNMAP-STALE: seconds into the window at which the camera stops and the world pauses.
    #[arg(long)]
    pause_at: Option<f64>,
    /// SUNMAP-STALE: raw frames (half `--width` x `--height`, RGBA, `%06d.rgba`) at 60 a second of
    /// wall time, the latest frame repeated or skipped, from `--film-from` seconds into the
    /// window to its end, with `index.txt` (frame, window seconds, solar hour, paused).
    #[arg(long)]
    film: Option<PathBuf>,
    #[arg(long, default_value_t = 0.0)]
    film_from: f64,
    /// SUN-FLASH: every full-size free frame's mean luma (Rec. 601, 0-255, the whole picture)
    /// as one line `window_s solar_hour tick luma` in this file, from the window's start.
    #[arg(long)]
    luma: Option<PathBuf>,
    /// The free camera's antialiasing (`off`, `smooth` or `four_samples`); unset keeps the config's.
    #[arg(long)]
    antialiasing: Option<cubarium_voxel::registry::Antialiasing>,
    /// The render scale's scene reduction under every antialiasing choice, 1 (native) to 2
    /// (half size); unset keeps the config's.
    #[arg(long)]
    render_ratio: Option<f32>,
    /// AA-TIMING: the app's fixed camera (locked orthographic, the whole face) instead of the
    /// free perspective one.
    #[arg(long)]
    locked: bool,
    /// AA-TIMING: zoom the framed camera by this factor (under 1 moves in) before the warm-up.
    #[arg(long)]
    zoom: Option<f32>,
    /// AA-TIMING: the last full-size frame of the window as a PNG, to see what was timed.
    #[arg(long)]
    snap: Option<PathBuf>,
}

/// SUN-FLASH: the mean Rec. 601 luma of an RGBA picture, 0-255.
fn mean_luma(rgba: &[u8]) -> f64 {
    let mut sum = 0u64;
    for p in rgba.chunks_exact(4) {
        sum += 299 * u64::from(p[0]) + 587 * u64::from(p[1]) + 114 * u64::from(p[2]);
    }
    sum as f64 / 1000.0 / (rgba.len() / 4).max(1) as f64
}

/// SUNMAP-STALE: the free camera's latest full-size picture, and the film being written.
struct Film {
    dir: PathBuf,
    start: Instant,
    from: f64,
    n: u64,
    index: String,
}

/// A 2 x 2 box average of an RGBA picture (the film's frames, half the window's size).
fn half_size(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (hw, hh) = (w / 2, h / 2);
    let mut out = vec![0u8; hw * hh * 4];
    for y in 0..hh {
        for x in 0..hw {
            for c in 0..4 {
                let at = |dx: usize, dy: usize| u32::from(rgba[((2 * y + dy) * w + 2 * x + dx) * 4 + c]);
                out[(y * hw + x) * 4 + c] = ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
            }
        }
    }
    out
}

fn write_png(path: &Path, f: &cubarium::sink::gpu::voxel::hosted::HostedFrame) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), f.width, f.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(&f.rgba)?;
    Ok(())
}

fn now_s() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs_f64()
}

/// One thread: its name and its schedstat (ns on a CPU, ns waiting on a run queue).
fn threads() -> BTreeMap<u32, (String, u64, u64)> {
    let mut out = BTreeMap::new();
    let Ok(dir) = std::fs::read_dir("/proc/self/task") else { return out };
    for e in dir.flatten() {
        let Some(tid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
        let comm = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default().trim().to_string();
        let sched = std::fs::read_to_string(e.path().join("schedstat")).unwrap_or_default();
        let mut it = sched.split_whitespace().map(|v| v.parse::<u64>().unwrap_or(0));
        let (run, wait) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
        out.insert(tid, (comm, run, wait));
    }
    out
}

/// The CPUs this process may run on (`Cpus_allowed_list`).
fn allowed_cpus() -> Vec<usize> {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let list = status.lines().find_map(|l| l.strip_prefix("Cpus_allowed_list:")).unwrap_or("").trim().to_string();
    let mut out = Vec::new();
    for part in list.split(',').filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => out.extend(a.parse::<usize>().unwrap_or(0)..=b.parse::<usize>().unwrap_or(0)),
            None => out.extend(part.parse::<usize>().ok()),
        }
    }
    out
}

/// Busy and total jiffies of each CPU (`/proc/stat`), by CPU number.
fn cpu_jiffies() -> BTreeMap<usize, (u64, u64)> {
    let mut out = BTreeMap::new();
    for l in std::fs::read_to_string("/proc/stat").unwrap_or_default().lines() {
        let mut it = l.split_whitespace();
        let Some(n) = it.next().and_then(|c| c.strip_prefix("cpu")).and_then(|c| c.parse::<usize>().ok()) else { continue };
        let v: Vec<u64> = it.map(|x| x.parse().unwrap_or(0)).collect();
        let total: u64 = v.iter().take(8).sum();
        let idle = v.get(3).copied().unwrap_or(0) + v.get(4).copied().unwrap_or(0);
        out.insert(n, (total - idle, total));
    }
    out
}

fn group(comm: &str) -> String {
    let g: String = comm.chars().filter(|c| !c.is_ascii_digit()).collect();
    g.trim_end_matches(['-', ' ', '(', ')', '_']).to_string()
}

/// Per thread group over a window of `wall` seconds: threads seen, CPU-seconds a second and
/// run-queue seconds a second.
fn thread_groups(a: &BTreeMap<u32, (String, u64, u64)>, b: &BTreeMap<u32, (String, u64, u64)>, wall: f64) -> serde_json::Value {
    let mut g: BTreeMap<String, (u64, f64, f64)> = BTreeMap::new();
    for (tid, (comm, run, wait)) in b {
        let (r0, w0) = a.get(tid).map_or((0, 0), |t| (t.1, t.2));
        let e = g.entry(group(comm)).or_default();
        e.0 += 1;
        e.1 += (run - r0.min(*run)) as f64 / 1e9 / wall;
        e.2 += (wait - w0.min(*wait)) as f64 / 1e9 / wall;
    }
    let mut rows: Vec<_> = g.into_iter().collect();
    rows.sort_by(|x, y| y.1.1.total_cmp(&x.1.1));
    serde_json::Value::Array(
        rows.into_iter()
            .map(|(name, (n, cpu, wait))| json!({"group": name, "threads": n, "cpu": cpu, "runq": wait}))
            .collect(),
    )
}

/// `taskset -p -c CPUS TID` for every thread `--pin` names.
fn pin(rules: &[(String, String)]) -> Result<usize> {
    if rules.is_empty() {
        return Ok(0);
    }
    let rest = rules.iter().find(|r| r.0 == "rest").map(|r| r.1.clone());
    let mut n = 0;
    for (tid, (comm, ..)) in threads() {
        let cpus = rules.iter().find(|r| r.0 != "rest" && comm.starts_with(&r.0)).map(|r| r.1.clone()).or_else(|| rest.clone());
        if let Some(cpus) = cpus {
            let ok = std::process::Command::new("taskset").args(["-p", "-c", &cpus, &tid.to_string()]).stdout(std::process::Stdio::null()).status()?;
            ensure!(ok.success(), "taskset {cpus} {tid} ({comm}) failed");
            n += 1;
        }
    }
    Ok(n)
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.file_type()?.is_file() {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

/// `--hold`: keeps the sim's published values referenced between periods.
struct Holder {
    flora: bool,
    fauna: bool,
    cover: cubarium_voxel_flora::RenderCover,
    held: Vec<Box<dyn std::any::Any + Send>>,
}

impl cubarium_session::LoopHook for Holder {
    fn installed(&mut self, _: &cubarium_voxel::World, _: &cubarium_voxel_flora::Flora, _: &cubarium_voxel_fauna::Fauna, _: cubarium_session::HookClock) {
        self.held.clear();
        self.cover = Default::default();
    }

    fn period(&mut self, _: &cubarium_voxel::World, flora: &cubarium_voxel_flora::Flora, fauna: &cubarium_voxel_fauna::Fauna, moved: bool, _: cubarium_session::HookClock) {
        if !moved {
            return;
        }
        self.held.clear();
        if self.flora {
            self.held.push(Box::new(self.cover.read(flora)));
            self.held.push(Box::new(flora.shared_burrs()));
        }
        if self.fauna {
            let r = fauna.render_inputs();
            self.held.push(Box::new((r.animals, r.larvae, r.clutches, r.events)));
        }
    }
}

struct Drawn {
    frames: u64,
    cached_sun: bool,
    last: Option<cubarium::sink::gpu::voxel::hosted::HostedFrame>,
    film: Option<Film>,
    paused: bool,
    /// SUN-FLASH: the luma log and the window's start, once the window opens.
    luma: Option<(String, Instant)>,
}

fn is_cached_sun_frame(frame: &cubarium::sink::gpu::voxel::hosted::HostedFrame, size: (u32, u32)) -> bool {
    frame.free && (frame.width, frame.height) == size
        && matches!(frame.capture_view, Some((_, SunPath::Cached { .. })))
}

/// The sim's phase clocks and named spots (`cubarium_voxel::profile`, process-global), as
/// the bench's probe reads them.
type Clocks = (Vec<u64>, BTreeMap<&'static str, (u64, u64)>);

fn clocks() -> Clocks {
    use cubarium_voxel::profile::{self, Phase};
    (Phase::ALL.into_iter().map(profile::nanos).collect(), profile::spot::read().into_iter().map(|(n, ns, calls)| (n, (ns, calls))).collect())
}

/// Each phase's and spot's ms per tick over the window (the ones over 0.05).
fn phases_delta(a: &Clocks, b: &Clocks, ticks: u64) -> serde_json::Value {
    use cubarium_voxel::profile::Phase;
    let mut m = serde_json::Map::new();
    for (i, p) in Phase::ALL.into_iter().enumerate() {
        let ms = b.0[i].saturating_sub(a.0[i]) as f64 / 1e6 / ticks as f64;
        if ms > 0.05 {
            m.insert(format!("{p:?}"), json!(ms));
        }
    }
    for (n, (ns, _)) in &b.1 {
        let ms = ns.saturating_sub(a.1.get(n).map_or(0, |x| x.0)) as f64 / 1e6 / ticks as f64;
        if ms > 0.05 {
            m.insert((*n).to_string(), json!(ms));
        }
    }
    serde_json::Value::Object(m)
}

fn stats_delta(a: &HostedStats, b: &HostedStats, wall: f64) -> serde_json::Value {
    let per = |ms: f64, n: u64| if n > 0 { ms / n as f64 } else { 0.0 };
    json!({
        "posts_s": (b.snapshots - a.snapshots) as f64 / wall,
        "post_ms": per(b.snapshot_ms - a.snapshot_ms, b.snapshots - a.snapshots),
        "producer_ms": per(b.producer_ms - a.producer_ms, b.producers - a.producers),
        "encodes_s": (b.encodes - a.encodes) as f64 / wall,
        "encode_ms": per(b.encode_ms - a.encode_ms, b.encodes - a.encodes),
        "free_frames_s": (b.free_frames - a.free_frames) as f64 / wall,
        "free_gpu_ms": per(b.free_gpu_ms - a.free_gpu_ms, b.free_frames - a.free_frames),
        "adoptions_s": (b.adoptions - a.adoptions) as f64 / wall,
        // APP-POST: the hook's period by part, ms (or count) per post, with the laps on.
        "post_parts": serde_json::Value::Object(b.post_laps.iter().map(|(name, v)| {
            let was = a.post_laps.iter().find(|p| p.0 == name).map_or(0.0, |p| p.1);
            (name.to_string(), json!(per(v - was, b.snapshots - a.snapshots)))
        }).collect()),
    })
}

fn main() -> Result<()> {
    // FAUNA-TRIM: this tool reads the fine clocks (spots, rules, act stages), which are opt-in.
    cubarium_voxel::profile::set_fine(true);
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let args = Args::parse();
    let rules: Vec<(String, String)> = args
        .pin
        .iter()
        .map(|p| p.split_once('=').map(|(a, b)| (a.to_string(), b.to_string())).context("--pin takes PREFIX=CPUS"))
        .collect::<Result<_>>()?;
    ensure!(matches!(args.weather.as_str(), "clear" | "downpour"), "--weather takes clear or downpour");
    ensure!(args.speed.is_finite() && args.speed > 0.0, "--speed must be finite and positive");
    if let Some(hour) = args.start_hour {
        ensure!((0.0..24.0).contains(&hour), "--start-hour must be in [0, 24)");
    }
    if let (Some(rain), Some(flood)) = (args.downpour_at, args.flood_at) {
        ensure!(rain < flood, "--downpour-at must precede --flood-at");
    }
    let root = std::env::current_dir()?;
    let save = args.scratch.join("save");
    if save.exists() {
        std::fs::remove_dir_all(&save)?;
    }
    copy_dir(&args.save, &save)?;
    let size = (args.width, args.height);
    let avail = std::thread::available_parallelism().map_or(1, |n| n.get());
    if args.threads > 0 {
        // The session's `SimParams` from a load carry no count: the override is how a count
        // other than the app's reaches `sim_config_with_reserve`.
        cubarium_voxel::set_thread_override(args.threads);
    }
    let placement = cubarium_session::HostedCpus::current(args.reserve);
    let session = Session::with_placement(SessionOptions { worker_reserve: args.reserve, feed: false, paused: args.start_hour.is_some(),
        ..SessionOptions::default() }, placement.clone());
    let t0 = Instant::now();
    let host = if args.no_hook {
        if let Some(h) = &args.hold {
            ensure!(matches!(h.as_str(), "flora" | "fauna" | "all"), "--hold takes flora, fauna or all");
            session.set_hook(Some(Box::new(Holder { flora: h != "fauna", fauna: h != "flora", cover: Default::default(), held: Vec::new() })));
        }
        None
    } else {
        cubarium_gpu::wgpu_backend::allow_ray_queries(cfg!(feature = "rtx"));
        let config = root.join(&args.config);
        if args.wait_for_sun_map {
            let cfg = cubarium::voxel::load_config(&config)?;
            cubarium::sink::gpu::voxel::warm::compile_now(&cfg, size)?;
        }
        let host = Hosted::with_placement(HostedOptions { config, root: root.clone(), screen: size, fps: 60.0, highlight_mix: 0.4 }, placement)?;
        if !args.wait_for_sun_map {
            host.warm_pipelines();
        }
        host.set_core_only(true);
        host.free_set_size(size);
        host.free_set_locked(args.locked);
        if !args.no_fine {
            host.set_fine_enabled(true);
        }
        if let Some(choice) = args.sun_shadows {
            host.set_sun_shadows(choice);
        }
        if let Some(mode) = args.antialiasing {
            host.set_antialiasing(mode);
        }
        if let Some(ratio) = args.render_ratio {
            ensure!((1.0..=2.0).contains(&ratio), "--render-ratio must be between 1 and 2");
            host.set_render_ratio(ratio);
        }
        if let Some(name) = &args.fine_detail {
            host.set_fine_detail(cubarium::voxel::FineDetail::from_name(name).context("--fine-detail takes normal or fine")?);
        }
        if let Some(name) = &args.particles {
            host.set_particle_level(cubarium::voxel::effects::ParticleLevel::parse(name).context("--particles takes off, low, medium or high")?);
        }
        session.set_hook(Some(host.hook()));
        Some(host)
    };
    let load_timeout = Duration::from_secs(120);
    match args.day_seconds {
        Some(seconds) => {
            let phase = args.start_hour.map(|h| h / 24.0);
            session.load_blocking_edited(&save, load_timeout, move |world| {
                world.set_loaded_cycle(seconds, phase)?;
                eprintln!("APP_TICK_CLOCK {}", json!({
                    "tick": world.tick(), "day_seconds": world.config().day.day_s(), "phase": world.day_phase(),
                }));
                Ok(())
            })
        }
        None => session.load_blocking(&save, load_timeout),
    }.map_err(anyhow::Error::msg)?;
    eprintln!("app_tick: loaded after {:.1} s", t0.elapsed().as_secs_f64());
    session.console(&format!("weather {}", args.weather));
    session.command(Command::SetSpeed(args.speed));
    if args.start_hour.is_none() {
        session.console("p off");
    }
    let mut drawn = Drawn { frames: 0, cached_sun: false, last: None, film: None, paused: false, luma: None };
    let orbiting = std::cell::Cell::new(true);
    let check = |host: &Option<Hosted>| -> Result<()> {
        if let Some(e) = host.as_ref().and_then(|h| h.error()) {
            bail!("the renderer failed: {e}");
        }
        Ok(())
    };
    // Until `secs` have passed and the world's tick has reached `tick`.
    let run = |secs: f64, tick: u64, drawn: &mut Drawn| -> Result<()> {
        let (start, mut last) = (Instant::now(), Instant::now());
        while start.elapsed().as_secs_f64() < secs || session.status().tick < tick {
            check(&host)?;
            if let Some(h) = &host {
                while let Some(frame) = h.take_frame() {
                    drawn.frames += u64::from(frame.free);
                    drawn.cached_sun |= is_cached_sun_frame(&frame, size);
                    if frame.free && (frame.width, frame.height) == size && !frame.rgba.is_empty() {
                        if let Some((log, at)) = &mut drawn.luma {
                            let hour = h.rendered_solar_hour().unwrap_or(-1.0);
                            *log += &format!("{:.4} {hour:.5} {} {:.4}\n", at.elapsed().as_secs_f64(), frame.tick, mean_luma(&frame.rgba));
                        }
                        drawn.last = Some(frame);
                    }
                }
                if let (Some(f), Some(frame)) = (&mut drawn.film, &drawn.last) {
                    let hour = h.rendered_solar_hour().unwrap_or(-1.0);
                    let mut half = Vec::new();
                    while f.start.elapsed().as_secs_f64() >= f.n as f64 / 60.0 {
                        if half.is_empty() {
                            half = half_size(&frame.rgba, frame.width as usize, frame.height as usize);
                        }
                        std::fs::write(f.dir.join(format!("{:06}.rgba", f.n)), &half)?;
                        f.index += &format!("{} {:.3} {hour:.4} {}\n", f.n, f.from + f.n as f64 / 60.0, u8::from(drawn.paused));
                        f.n += 1;
                    }
                }
                let dt = last.elapsed().as_secs_f32();
                last = Instant::now();
                if args.orbit != 0.0 && orbiting.get() {
                    h.free_orbit(args.orbit * dt, 0.0);
                }
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        Ok(())
    };
    for (tick, command) in [(args.downpour_at, "weather downpour"), (args.flood_at, "r 2621.44")] {
        if let Some(tick) = tick {
            run(0.0, tick, &mut drawn)?;
            eprintln!("app_tick: {command} at session tick {}", session.status().tick);
            session.console(command);
        }
    }
    if args.wait_for_sun_map {
        let host = host.as_ref().context("sun map warm-up requires the renderer")?;
        let deadline = Instant::now() + Duration::from_secs(120);
        while !drawn.cached_sun || host.stats().pass_free_n == 0 || host.shadow_map_pending() {
            ensure!(Instant::now() < deadline, "the full-size cached sun map did not warm and settle");
            run(0.05, 0, &mut drawn)?;
        }
        eprintln!("APP_TICK_SUN_MAP_READY");
    }
    if let (Some(factor), Some(h)) = (args.zoom, &host) {
        // The rig exists once a free frame was framed: wait for one, then zoom.
        let deadline = Instant::now() + Duration::from_secs(60);
        while drawn.frames == 0 {
            ensure!(Instant::now() < deadline, "no free frame to zoom");
            run(0.05, 0, &mut drawn)?;
        }
        ensure!(factor.is_finite() && factor > 0.0, "--zoom takes a positive factor");
        h.free_zoom(factor);
    }
    run(args.warm, args.start_tick.unwrap_or(0).saturating_sub(30), &mut drawn)?;
    let pinned = pin(&rules)?;
    run(1.0, args.start_tick.unwrap_or(0), &mut drawn)?;
    let pinned2 = pin(&rules)?;
    let (st0, stages0, th0, hs0, frames0, ph0) = (session.status(), session.loop_stages(), threads(), host.as_ref().map(|h| h.stats()), drawn.frames, clocks());
    let (cpus, jf0) = (allowed_cpus(), cpu_jiffies());
    let solar_hour_start = host.as_ref().and_then(Hosted::rendered_solar_hour);
    let (wall_start, at) = (now_s(), Instant::now());
    eprintln!("APP_TICK_WINDOW start {wall_start}");
    if args.luma.is_some() {
        drawn.luma = Some((String::new(), at));
    }
    if args.start_hour.is_some() {
        session.command(Command::Resume);
    }
    // SUNMAP-STALE: run on to `t` seconds into the window.
    let until = |t: f64, drawn: &mut Drawn| run((t - at.elapsed().as_secs_f64()).max(0.0), 0, drawn);
    let mut stills = serde_json::Map::new();
    match args.start_tick {
        Some(t) => run(0.0, t.max(st0.tick) + args.ticks, &mut drawn)?,
        None => {
            if let Some(dir) = &args.film {
                std::fs::create_dir_all(dir)?;
                until(args.film_from, &mut drawn)?;
                drawn.film = Some(Film { dir: dir.clone(), start: Instant::now(), from: args.film_from, n: 0, index: String::new() });
            }
            if let Some(p) = args.pause_at {
                until(p, &mut drawn)?;
                orbiting.set(false);
                session.command(Command::Pause);
                drawn.paused = true;
                eprintln!("APP_TICK_PAUSE {}", json!({"window_s": at.elapsed().as_secs_f64(), "solar_hour": host.as_ref().and_then(Hosted::rendered_solar_hour)}));
            }
            match (args.still_at, &args.stills, &host) {
                (Some(t), Some(dir), Some(h)) => {
                    std::fs::create_dir_all(dir)?;
                    until(t - 0.4, &mut drawn)?;
                    orbiting.set(false);
                    run(0.4, 0, &mut drawn)?;
                    let mut save = |name: &str, drawn: &mut Drawn| -> Result<()> {
                        let f = drawn.last.take().context("no full-size frame to save")?;
                        write_png(&dir.join(format!("{name}.png")), &f)?;
                        let row = json!({"window_s": at.elapsed().as_secs_f64(), "solar_hour": h.rendered_solar_hour(), "tick": f.tick, "pending": h.shadow_map_pending()});
                        eprintln!("APP_TICK_STILL {name} {row}");
                        stills.insert(name.into(), row);
                        Ok(())
                    };
                    save("stale", &mut drawn)?;
                    session.command(Command::Pause);
                    drawn.paused = true;
                    run(args.catch_up, 0, &mut drawn)?;
                    save("caught_up", &mut drawn)?;
                    let map = h.sun_shadows();
                    h.set_sun_shadows(cubarium_voxel::registry::SunShadows::Traced);
                    run(1.5, 0, &mut drawn)?;
                    save("traced", &mut drawn)?;
                    h.set_sun_shadows(map);
                    let from = Instant::now();
                    run(0.3, 0, &mut drawn)?;
                    while h.shadow_map_pending() {
                        ensure!(from.elapsed().as_secs_f64() < 20.0, "the fresh map did not settle");
                        run(0.05, 0, &mut drawn)?;
                    }
                    run(0.5, 0, &mut drawn)?;
                    save("fresh", &mut drawn)?;
                }
                (Some(_), _, _) => bail!("--still-at needs --stills and the renderer"),
                _ => run((args.seconds - at.elapsed().as_secs_f64()).max(0.0), 0, &mut drawn)?,
            }
        }
    }
    if let Some(f) = &drawn.film {
        std::fs::write(f.dir.join("index.txt"), &f.index)?;
    }
    if let (Some(path), Some(frame)) = (&args.snap, &drawn.last) {
        write_png(path, frame)?;
    }
    if let (Some(path), Some((log, _))) = (&args.luma, &drawn.luma) {
        std::fs::write(path, log)?;
    }
    let wall = at.elapsed().as_secs_f64();
    let wall_end = now_s();
    let solar_hour_end = host.as_ref().and_then(Hosted::rendered_solar_hour);
    let (st1, stages1, th1, hs1, ph1) = (session.status(), session.loop_stages(), threads(), host.as_ref().map(|h| h.stats()), clocks());
    eprintln!("APP_TICK_WINDOW end {wall_end}");
    let jf1 = cpu_jiffies();
    // CPUs busy on the allowed set, everyone's, as CPU-seconds a second (`/proc/stat`'s
    // jiffies are 1/100 s); the process's own is the thread groups' sum.
    let busy: f64 = cpus.iter().filter_map(|c| Some((jf1.get(c)?.0 - jf0.get(c)?.0) as f64 / 100.0 / wall)).sum();
    let own: f64 = th1.iter().map(|(tid, t)| t.1.saturating_sub(th0.get(tid).map_or(0, |a| a.1)) as f64 / 1e9 / wall).sum();
    let ticks = st1.stepped - st0.stepped;
    ensure!(ticks > 0, "no ticks in the window");
    let mut stages = serde_json::Map::new();
    let mut sum = 0.0;
    for s in LoopStage::ALL {
        let ms = (stages1.0[s as usize] - stages0.0[s as usize]) as f64 / 1e6 / ticks as f64;
        sum += ms;
        stages.insert(s.name().into(), json!(ms));
    }
    let tick_wall_ms = wall * 1e3 / ticks as f64;
    stages.insert("outside_stages".into(), json!(tick_wall_ms - sum));
    let out = json!({
        "save": args.save, "size": [size.0, size.1], "weather": args.weather, "downpour_at": args.downpour_at, "flood_at": args.flood_at, "orbit": args.orbit, "hook": !args.no_hook, "hold": args.hold,
        "fine": !args.no_fine, "fine_detail": host.as_ref().map(|h| h.fine_detail().name()), "particles": host.as_ref().map(|h| h.particle_level().name()), "available_parallelism": avail, "threads_asked": args.threads, "reserve": args.reserve,
        "pin": args.pin, "pinned_threads": [pinned, pinned2],
        "speed": st1.speed, "day_seconds_override": args.day_seconds, "start_hour": args.start_hour,
        "solar_hour_start": solar_hour_start, "solar_hour_end": solar_hour_end, "stills": stills,
        "wall_start": wall_start, "wall_end": wall_end, "seconds": wall, "tick_start": st0.tick, "tick_end": st1.tick,
        "ticks_s": ticks as f64 / wall, "tick_hz_at_1x": cubarium_voxel::TICK_HZ,
        "tick_wall_ms": tick_wall_ms, "loop_ms_per_tick": stages,
        "frames_taken_s": (drawn.frames - frames0) as f64 / wall,
        "hosted": match (&hs0, &hs1) { (Some(a), Some(b)) => stats_delta(a, b, wall), _ => json!(null) },
        "allowed_cpus": cpus.len(), "allowed_busy": busy, "own_cpu": own, "loadavg": std::fs::read_to_string("/proc/loadavg").unwrap_or_default().trim(),
        "thread_groups": thread_groups(&th0, &th1, wall),
        "phases_ms_per_tick": phases_delta(&ph0, &ph1, ticks),
        "spot_calls": ph1.1.iter().filter_map(|(&name, &(_, calls))| {
            let delta = calls - ph0.1.get(name).map_or(0, |x| x.1);
            (delta > 0).then_some((name, delta))
        }).collect::<BTreeMap<_, _>>(),
    });
    println!("APP_TICK {out}");
    session.console("p on");
    session.set_hook(None);
    session.close();
    drop(host);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium::sink::gpu::voxel::hosted::HostedFrame;
    use cubarium_gpu::wgpu_backend::render_core::CoreCamera;

    #[test]
    fn only_a_full_size_cached_sun_camera_frame_qualifies() {
        let size = (64, 48);
        let cam = CoreCamera::framing([0.0; 3], 0.0, 30.0, 60.0, 100.0, size);
        let mut frame = HostedFrame {
            free: true,
            width: size.0,
            height: size.1,
            capture_view: Some((cam, SunPath::HardwarePlantMarch)),
            ..Default::default()
        };
        assert!(!is_cached_sun_frame(&frame, size));
        frame.capture_view = Some((cam, SunPath::FILTERED_MAP));
        assert!(!is_cached_sun_frame(&frame, (32, 48)));
        assert!(is_cached_sun_frame(&frame, size));
    }
}
