//! GPU-WATER-D timing probe: per-phase ms/tick of an app save loaded the way the app loads it
//! (`prepare_loaded`, `ready_sim`, outlet opened under a closed budget), stepped headless with
//! the water on the CPU or the GPU backend (`world.water_backend`, set after the load). WATER-CPU's
//! `water_awake_probe` (branch water-cpu-probe-base, never merged), cut down to the timing arms,
//! with the GPU leg's numbers: the readback wait, GPU time, upload and scatter, and per kernel
//! with `CUBARIUM_WATER_GPU_PROFILE=1`.
//!
//! ```text
//! gpu_water_probe save=DIR arm=NAME backend=cpu|gpu [threads=10] [rain=dry|steady|none]
//!     [warm_ticks=600] [ticks=2400] [window=300] [max_wall_s=180] [pulse_m3=2621.44]
//!     [save_out=DIR] [per_tick=0|1] [fine=0|1] [timeline=FILE] [set=KNOB=VALUE ...]
//! ```
//!
//! PROFILE-1204: `timeline=FILE` writes the measured ticks' timeline to FILE as JSONL
//! (`profile::timeline`): a `base` record (the clock's zero as `CLOCK_MONOTONIC` seconds, the
//! clock `perf record -k mono` stamps samples with), one `tick` record per measured tick and
//! one `mark` per phase and (with `fine=1`) named spot the tick's own thread ran, in ns from
//! the base. Lined up with `perf` samples it shows what ran on one thread while the pool idled.
//!
//! FAUNA-TRIM: `fine=1` turns on the fine clocks (`profile::set_fine`: the named spots, the
//! write-side rules, the animal act's stages and the per-body phases), off by default as in
//! play; the coarse phases, the `gpu.*` spots and the tick's wall time are there either way.
//!
//! JSONL to stdout: `start`, one `window` per `window` ticks, `summary`. SIM-BENCH: each
//! `window` and the `summary` carry `tick_ms` (one tick's wall time: p50, p95, p99, max, by
//! nearest rank over the measured ticks) and the summary `ticks_per_s` and `phase_order` (every
//! phase in tick order, with whether it is a total that contains others), and `warmed` the first
//! three ticks after the load (`first_ticks_ms`) and the warm ticks' `warm_tick_ms`; the bench
//! (`scripts/sim-bench/`) reads these. FIRST-TICK: `warmed` also carries the first tick's own
//! phases (`first_tick_phases_ms`) and its write-side rules (`first_tick_rules`: ms, bodies
//! run for, taken over), and `save_out` writes the stepped world whole at the end. TICK-TAIL:
//! `per_tick=1` adds one `tick` record per measured tick (off by default): the world's tick at
//! the step's start, its wall ms, and every phase and named spot that ran in it with its ms
//! and write-side rule that ran in it with its ms, and the untimed spots' counts (phases nest as in `phase_order`; a spot or
//! rule timed across a pool's tasks can exceed the wall).
//! To stage the render bench's windows on a private save, `start_weather=clear|downpour`
//! applies the console's weather command once and `start_pulse_m3=N` applies its `r N`
//! once, before warm-up. Use `rain=none` to let the event continue under ordinary rules.

#![recursion_limit = "256"]

mod bench_knobs;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Result, ensure};
use cubarium_session::{SimParams, create, prepare_loaded};
use cubarium_voxel::profile::{self, Phase};
use cubarium_voxel::weather::RainMode;
use cubarium_voxel::{Command, WaterBackend};
use cubarium_voxel_fauna::TICK_HZ;
use cubarium_voxel_sim::{GpuRan, Sim};
use serde_json::{Value, json};

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

fn keep_raining(sim: &mut Sim, pulse_m3: f64) {
    let world = sim.world_mut();
    if world.weather().mode() != RainMode::Clear {
        return;
    }
    if world.config().closed_water_budget && world.atmosphere_m3() < 50.0 {
        world.apply(Command::AddAtmosphere { volume_m3: 500.0 });
    }
    if !world.force_rain(RainMode::Downpour) && world.tick() % u64::from(TICK_HZ) == 0 {
        world.apply(Command::RainPulse { volume_m3: pulse_m3 / 60.0 });
    }
}

fn keep_dry(sim: &mut Sim) {
    let world = sim.world_mut();
    if world.weather().mode() != RainMode::Clear {
        world.force_rain(RainMode::Clear);
    }
}

fn phase_ms(ticks: u64) -> BTreeMap<String, f64> {
    Phase::ALL
        .into_iter()
        .filter(|&p| profile::nanos(p) > 0)
        .map(|p| (format!("{p:?}"), profile::nanos(p) as f64 / 1e6 / ticks as f64))
        .chain(profile::spot::read().into_iter().filter(|(name, _, _)| name.starts_with("gpu."))
            .map(|(name, ns, _)| (name.to_owned(), ns as f64 / 1e6 / ticks as f64)))
        .collect()
}

/// Every phase clock, named spot and write-side rule's clock as it stands: what a tick's record
/// is the difference of.
type Clocks = (Vec<u64>, BTreeMap<&'static str, (u64, u64)>, Vec<u64>);

fn clocks() -> Clocks {
    (
        Phase::ALL.into_iter().map(profile::nanos).collect(),
        profile::spot::read().into_iter().map(|(n, ns, calls)| (n, (ns, calls))).collect(),
        profile::rules::Rule::ALL.iter().map(|&r| profile::rules::read(r)[0]).collect(),
    )
}

/// One tick's record (`per_tick=1`): the phases, spots and rules that moved since `before`, in ms.
fn tick_record(arm: &str, tick: u64, ms: f64, before: &Clocks) -> Value {
    let (phases, spots, rules) = clocks();
    let phase: BTreeMap<String, f64> = Phase::ALL
        .into_iter()
        .zip(phases.iter().zip(&before.0))
        .filter(|(_, (a, b))| a > b)
        .map(|(p, (a, b))| (format!("{p:?}"), (a - b) as f64 / 1e6))
        .collect();
    let moved = |n: &&str, (ns, calls): (u64, u64)| {
        let (b_ns, b_calls) = before.1.get(n).copied().unwrap_or((0, 0));
        (ns.saturating_sub(b_ns), calls.saturating_sub(b_calls))
    };
    let spot: BTreeMap<&str, f64> = spots
        .iter()
        .map(|(n, &v)| (*n, moved(n, v).0))
        .filter(|(_, d)| *d > 0)
        .map(|(n, d)| (n, d as f64 / 1e6))
        .collect();
    // Spots that count work untimed (`spot::count`): their calls are the count.
    let counted: BTreeMap<&str, u64> = spots
        .iter()
        .map(|(n, &v)| (*n, moved(n, v)))
        .filter(|(_, (ns, calls))| *ns == 0 && *calls > 0)
        .map(|(n, (_, calls))| (n, calls))
        .collect();
    let rule: BTreeMap<String, f64> = profile::rules::Rule::ALL
        .iter()
        .zip(rules.iter().zip(&before.2))
        .filter(|(_, (a, b))| a > b)
        .map(|(r, (a, b))| (r.name().to_string(), (a - b) as f64 / 1e6))
        .collect();
    json!({"kind": "tick", "arm": arm, "tick": tick, "ms": ms, "phases_ms": phase, "spots_ms": spot, "counts": counted, "rules_ms": rule})
}

/// One tick's wall time over `ms` (unsorted): p50, p95, p99 and max by nearest rank
/// (the smallest value with at least that share of the ticks at or below it).
fn tick_stats(ms: &[f64]) -> Value {
    if ms.is_empty() {
        return json!({"n": 0});
    }
    let mut sorted = ms.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = |q: f64| sorted[((q * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len()) - 1];
    json!({"n": sorted.len(), "p50": rank(0.50), "p95": rank(0.95), "p99": rank(0.99), "max": sorted[sorted.len() - 1]})
}

/// The GPU leg's numbers summed over a window.
#[derive(Default)]
struct Gpu {
    ticks: u64,
    not_gpu: u64,
    wall_ms: f64,
    wait_ms: f64,
    gpu_ms: f64,
    upload_ms: f64,
    scatter_ms: f64,
    deltas: u64,
    writes: u64,
    bytes: u64,
    scattered_cells: u64,
    saved_fills: u64,
    infiltration_columns: u64,
    room_entries: u64,
    discharge_bytes: u64,
    overlapped_reads: u64,
    resyncs: u64,
    full_refresh: u64,
    short: u64,
    kernels: Vec<f64>,
}

impl Gpu {
    fn add(&mut self, sim: &Sim) {
        let b = sim.water_backend();
        let Some(t) = b.last.as_ref().filter(|_| b.ran == GpuRan::Yes) else {
            self.not_gpu += 1;
            return;
        };
        self.ticks += 1;
        self.wall_ms += t.wall_ms;
        self.wait_ms += t.wait_ms;
        self.gpu_ms += t.gpu_ms;
        self.upload_ms += t.upload_ms;
        self.scatter_ms += t.scatter_ms;
        self.deltas += u64::from(t.deltas);
        self.writes += u64::from(t.writes);
        self.bytes += t.bytes;
        self.scattered_cells += t.scattered_cells as u64;
        self.saved_fills += t.saved_fills as u64;
        self.room_entries += t.room_entries as u64;
        self.infiltration_columns += t.infiltration_columns as u64;
        self.discharge_bytes += t.discharge_readback_bytes;
        self.overlapped_reads += u64::from(t.overlapped_read);
        self.resyncs += u64::from(t.resyncs);
        self.full_refresh += u64::from(t.full_refresh);
        self.short += t.short;
        if self.kernels.len() < t.kernels.len() {
            self.kernels.resize(t.kernels.len(), 0.0);
        }
        for (k, v) in self.kernels.iter_mut().zip(&t.kernels) {
            *k += v;
        }
    }

    fn json(&self) -> Value {
        let n = self.ticks.max(1) as f64;
        let names = cubarium_voxel_sim::water_gpu::GpuWater::kernel_names();
        let kernels: BTreeMap<&str, f64> = names.iter().copied().zip(self.kernels.iter().map(|v| v / n)).filter(|(_, v)| *v > 0.0).collect();
        json!({"gpu_ticks": self.ticks, "cpu_ticks": self.not_gpu, "leg_wall_ms": self.wall_ms / n,
            "readback_wait_ms": self.wait_ms / n, "gpu_ms": self.gpu_ms / n, "upload_ms": self.upload_ms / n,
            "scatter_ms": self.scatter_ms / n, "deltas": self.deltas as f64 / n, "writes": self.writes as f64 / n,
            "scattered_cells": self.scattered_cells as f64 / n, "saved_fills": self.saved_fills as f64 / n,
            "infiltration_columns": self.infiltration_columns as f64 / n, "room_entries": self.room_entries as f64 / n, "discharge_readback_bytes": self.discharge_bytes as f64 / n,
            "overlapped_reads": self.overlapped_reads, "readback_bytes": self.bytes as f64 / n, "resyncs": self.resyncs, "full_refresh": self.full_refresh,
            "short_units": self.short, "kernel_ms": kernels})
    }
}

/// PROFILE-1204: the measured ticks' timeline as JSONL (`timeline=FILE`, see the module doc).
/// `Instant`'s `Debug` on Linux is its `CLOCK_MONOTONIC` time (`tv_sec`, `tv_nsec`): the base.
fn write_timeline(path: &std::path::Path, base: Instant, ticks: &[(u64, Instant, Instant)],
    marks: Vec<profile::timeline::Entry>) -> Result<()> {
    use std::io::Write;
    let ns = |t: Instant| t.saturating_duration_since(base).as_nanos() as u64;
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(out, "{}", json!({"kind": "base", "instant": format!("{base:?}"), "thread": profile::timeline::thread()}))?;
    for &(tick, a, b) in ticks {
        writeln!(out, "{}", json!({"kind": "tick", "tick": tick, "start": ns(a), "end": ns(b)}))?;
    }
    for (what, thread, a, b) in marks {
        let name = match what {
            profile::timeline::Mark::Phase(p) => format!("{p:?}"),
            profile::timeline::Mark::Spot(s) => s.to_string(),
        };
        writeln!(out, "{}", json!({"kind": "mark", "name": name, "thread": thread, "start": ns(a), "end": ns(b)}))?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let save = PathBuf::from(arg(&args, "save").expect("save=DIR"));
    let arm = arg(&args, "arm").unwrap_or_else(|| "arm".into());
    let backend = match arg(&args, "backend").as_deref() {
        Some("gpu") => WaterBackend::Gpu,
        Some("cpu") | None => WaterBackend::Cpu,
        Some(other) => anyhow::bail!("backend={other}: cpu|gpu"),
    };
    let get = |k: &str, d: f64| arg(&args, k).map_or(d, |s| s.parse::<f64>().expect(k));
    let threads = get("threads", 10.0) as usize;
    let warm = get("warm_ticks", 600.0) as u64;
    let ticks = get("ticks", 2400.0) as u64;
    let window = (get("window", 300.0) as u64).max(1);
    let max_wall_s = get("max_wall_s", 180.0);
    let pulse_m3 = get("pulse_m3", 2621.44);
    let rain = arg(&args, "rain").unwrap_or_else(|| "dry".into());
    let per_tick = get("per_tick", 0.0) != 0.0;
    let fine = get("fine", 0.0) != 0.0;
    profile::set_fine(fine);
    ensure!(matches!(rain.as_str(), "none" | "dry" | "steady"), "rain=none|dry|steady");

    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let exec = SimParams { threads, ..SimParams::default() };
    let t_load = Instant::now();
    let mut prepared = prepare_loaded(&exec, &save).map_err(anyhow::Error::msg)?;
    let load_s = t_load.elapsed().as_secs_f64();
    // SIM-BENCH preparation checks for this capability before staging an arm with sets.
    const BENCH_PROBE_SET_V1: &str = "overrides";
    let overrides = bench_knobs::apply(&mut prepared, &args)?;
    let mut sim = create::ready_sim(prepared.world, prepared.flora, prepared.fauna, exec.sim_config());
    create::set_water_every(&mut sim, exec.water_every);
    create::open_closed_outlet(&mut sim);
    if !sim.world().config().water_sleep.enabled {
        let mut s = sim.world().config().water_sleep;
        s.enabled = true;
        sim.world_mut().set_water_sleep(s);
    }
    sim.world_mut().set_water_backend(backend);
    if let Some(weather) = arg(&args, "start_weather") {
        let mode = match weather.as_str() {
            "clear" => RainMode::Clear,
            "downpour" => RainMode::Downpour,
            _ => anyhow::bail!("start_weather=clear|downpour"),
        };
        let changed = sim.world_mut().force_rain(mode);
        println!("{}", json!({"kind":"weather", "weather":weather, "changed":changed, "tick":sim.world().tick()}));
    }
    if let Some(pulse) = arg(&args, "start_pulse_m3") {
        let volume_m3: f64 = pulse.parse()?;
        ensure!(volume_m3.is_finite() && volume_m3 > 0.0, "start_pulse_m3 must be finite and positive");
        let accepted = sim.world_mut().apply(Command::RainPulse { volume_m3 });
        println!("{}", json!({"kind":"pulse", "volume_m3":volume_m3, "accepted_m3":accepted, "tick":sim.world().tick()}));
    }
    let c = sim.world().config().clone();
    println!(
        "{}",
        json!({"kind": "start", "arm": arm, "backend": format!("{backend:?}"), "save": save, "threads": threads, "fine": fine,
            "sim_threads": sim.config().threads, "overlap": sim.config().overlap,
            "size": [c.width, c.height, c.depth], "tick": sim.world().tick(), "load_s": load_s, "rain": rain,
            "substeps": c.water_substeps, "slow_water_every": c.slow_water_every,
            (BENCH_PROBE_SET_V1): overrides, "profile_kernels": std::env::var("CUBARIUM_WATER_GPU_PROFILE").ok()})
    );
    let step = |sim: &mut Sim| {
        match rain.as_str() {
            "steady" => keep_raining(sim, pulse_m3),
            "dry" => keep_dry(sim),
            _ => {}
        }
        sim.step();
    };
    let t_warm = Instant::now();
    let mut warm_tick_ms = Vec::with_capacity(warm as usize);
    // The first tick's own phases, apart from the warm ticks after it.
    let mut first_phases = BTreeMap::new();
    let mut first_rules: BTreeMap<String, Value> = BTreeMap::new();
    profile::reset();
    for i in 0..warm {
        let t_tick = Instant::now();
        step(&mut sim);
        warm_tick_ms.push(t_tick.elapsed().as_secs_f64() * 1e3);
        if i == 0 {
            first_phases = phase_ms(1);
            first_rules = profile::rules::Rule::ALL
                .iter()
                .map(|&r| (r.name(), profile::rules::read(r)))
                .filter(|(_, v)| v[0] > 0)
                .map(|(n, v)| (n.to_string(), json!({"ms": v[0] as f64 / 1e6, "ran": v[1], "took": v[2]})))
                .collect();
        }
    }
    let warm_s = t_warm.elapsed().as_secs_f64();
    // The first ticks after a load build what the save does not hold; they are not the steady tick.
    let first: Vec<f64> = warm_tick_ms.iter().copied().take(3).collect();
    println!(
        "{}",
        json!({"kind": "warmed", "arm": arm, "warm_s": warm_s, "warm_ms_per_tick": warm_s * 1e3 / warm.max(1) as f64,
            "first_ticks_ms": first, "first_tick_phases_ms": first_phases, "first_tick_rules": first_rules, "warm_tick_ms": tick_stats(&warm_tick_ms),
            "device": sim.water_backend().device(), "gpu_off": sim.water_backend().is_off()})
    );
    let mut total_ns: BTreeMap<String, f64> = BTreeMap::new();
    let (mut measured, mut wall) = (0u64, 0f64);
    let mut all = Gpu::default();
    let mut all_tick_ms: Vec<f64> = Vec::with_capacity(ticks as usize);
    let mut index = 0;
    // SPEED-45: with `fine=1`, the animal act's stages over the measured ticks, on stderr as
    // `fauna-act:` lines (ms and calls per tick), as `sim_scope_counts` prints them.
    let mut act = fine.then(cubarium_voxel_fauna::act_profile::Window::default);
    let timeline = arg(&args, "timeline").map(PathBuf::from);
    let base = Instant::now();
    let mut tick_spans: Vec<(u64, Instant, Instant)> = Vec::new();
    if timeline.is_some() {
        profile::timeline::set(true);
    }
    while measured < ticks {
        let n = window.min(ticks - measured);
        profile::reset();
        let mut gpu = Gpu::default();
        let mut tick_ms = Vec::with_capacity(n as usize);
        let t = Instant::now();
        for _ in 0..n {
            let before = per_tick.then(clocks);
            let at = sim.world().tick();
            let t_tick = Instant::now();
            step(&mut sim);
            let t_end = Instant::now();
            let ms = t_end.duration_since(t_tick).as_secs_f64() * 1e3;
            tick_ms.push(ms);
            if timeline.is_some() {
                tick_spans.push((at, t_tick, t_end));
            }
            if let Some(before) = &before {
                println!("{}", tick_record(&arm, at, ms, before));
            }
            gpu.add(&sim);
            all.add(&sim);
        }
        let w = t.elapsed().as_secs_f64();
        all_tick_ms.extend_from_slice(&tick_ms);
        let phases = phase_ms(n);
        for (k, v) in &phases {
            *total_ns.entry(k.clone()).or_default() += v * n as f64;
        }
        measured += n;
        wall += w;
        println!(
            "{}",
            json!({"kind": "window", "arm": arm, "window": index, "tick_end": sim.world().tick(), "ticks": n,
                "wall_s": w, "ms_per_tick": w * 1e3 / n as f64, "tick_ms": tick_stats(&tick_ms), "rain_mode": format!("{:?}", sim.world().weather().mode()),
                "phases_ms_per_tick": phases, "gpu": gpu.json(), "wet_cells": sim.world().wet_cells(),
                "total_water_m3": sim.world().view().total_water_m3(), "water_residual_m3": sim.world().view().water_residual()})
        );
        index += 1;
        if wall > max_wall_s {
            break;
        }
    }
    if let Some(act) = &mut act {
        act.report(0, measured.max(1));
    }
    if let Some(path) = &timeline {
        profile::timeline::set(false);
        write_timeline(path, base, &tick_spans, profile::timeline::take())?;
    }
    let per: BTreeMap<String, f64> = total_ns.iter().map(|(k, v)| (k.clone(), v / measured as f64)).collect();
    let p = |k: &str| per.get(k).copied().unwrap_or(0.0);
    let phase_order: Vec<Value> = Phase::ALL.into_iter().map(|ph| json!([format!("{ph:?}"), ph.is_total()])).collect();
    println!(
        "{}",
        json!({"kind": "summary", "arm": arm, "backend": format!("{backend:?}"), "rain": rain,
            "ms_per_tick": wall * 1e3 / measured.max(1) as f64, "ticks_per_s": measured as f64 / wall.max(1e-9),
            "tick_ms": tick_stats(&all_tick_ms), "phase_order": phase_order, "threads": threads, "water_leg": p("WaterLeg"), "fauna": p("FaunaStep"),
            "flora": p("FloraStep"), "measured_ticks": measured, "wall_s": wall, "load_s": load_s, "warm_s": warm_s,
            "phases_ms_per_tick": per, "gpu": all.json(), "gpu_off": sim.water_backend().is_off(),
            "device": sim.water_backend().device(), (BENCH_PROBE_SET_V1): overrides})
    );
    // FIRST-TICK: the stepped world written whole, to compare the saved state of two builds.
    if let Some(out) = arg(&args, "save_out") {
        cubarium_session::store::save_whole(std::path::Path::new(&out), sim.world(), sim.flora(), sim.fauna())?;
    }
    Ok(())
}
