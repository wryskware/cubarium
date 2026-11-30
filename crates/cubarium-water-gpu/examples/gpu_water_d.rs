//! GPU-WATER-D agreement bench: one world stepped twice from the same state, the CPU's water
//! leg on one copy and the GPU leg on the other (the slow phases on the CPU for both), with
//! only the water running (no plants or animals), under the same weather.
//!
//! ```text
//! gpu_water_d agree world=generated|PATH.voxel [rain=save|dry|downpour] [ticks=1200]
//!     [every=100] [threads=10] [pulse_m3=2621.44] [stop_residual=M3]
//! ```
//!
//! - `world=generated`: the tests' small generated world (soil, a water table, an open outlet,
//!   prescribed rain): the selftest on any device, eidolon's included.
//! - `rain=dry`: any rain event ended before every tick; `rain=downpour`: a forced downpour,
//!   forced again when it stops, the atmosphere topped up under a closed budget (an open world
//!   that refuses gets a rain pulse a second); `rain=save`: the save's own weather.
//!
//! JSONL to stdout: `start`, a `compare` row every `every` ticks (both arms' readouts, the
//! per-column differences, the GPU's tick numbers, and whether the mirror is the device's water
//! unit for unit), and `summary` with `verdict`: the GPU arm's books close (residual within
//! 1e-9 of the total), no unit went missing (`short` 0), the mirror matched at every compare.
//! `stop_residual`: end the run at the first compare whose GPU-arm residual is past it (m³), so
//! a broken run does not hold the device for its whole length (`stopped` in the summary).
//!
//! With `CUBARIUM_WATER_GPU_AUDIT=1` (GPU-WATER-FIX) an `audit` row every tick: the device's
//! water summed after each phase (`cubarium_water_gpu::Audit`), each phase's change against what
//! its books say it should be (`excess`, units: zero for every phase when the device conserves),
//! and `world_off`, the device's water after the CPU's writes less the world's as it went up
//! (zero when the mirror and the journal are whole).

use std::time::Instant;

use anyhow::{Context, Result, ensure};
use cubarium_voxel::weather::RainMode;
use cubarium_voxel::{Command, Config, World, water};
use cubarium_water_gpu::ONE;
use cubarium_water_gpu::leg::GpuLeg;
use serde_json::{Value, json};

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

fn generated() -> World {
    let mut w = World::new(Config {
        width: 64,
        height: 32,
        depth: 6,
        seed: 5,
        initial_aquifer_head_m: 1.0,
        rain_m_per_s: 2e-5,
        evaporation_m_per_s: 1e-6,
        ..Config::default()
    });
    if !w.outlet_open() {
        w.apply(Command::SetOutlet { open: true });
    }
    w
}

fn cpu_tick(w: &mut World, threads: usize) {
    water::begin(w);
    let due = w.water_due();
    water::rain(w);
    water::evaporate(w);
    let substeps = w.config().water_substeps.max(1);
    let sub_dt = cubarium_voxel::DT / f64::from(substeps);
    for _ in 0..substeps {
        water::infiltrate(w, sub_dt, threads);
        water::fall(w, threads);
        if due {
            water::exchange(w, threads);
        }
    }
    if due {
        water::slow_phases(w, threads);
    }
    w.advance_tick();
}

#[derive(Default)]
struct GpuStats {
    ticks: u64,
    wall_ms: f64,
    wait_ms: f64,
    gpu_ms: f64,
    upload_ms: f64,
    scatter_ms: f64,
    deltas: u64,
    writes: u64,
    resyncs: u64,
    full_refresh: u64,
    short: u64,
    overflow: u64,
    cover: u64,
    tover: u64,
    pwrap: u64,
    cmax: u32,
    tmax: u32,
}

impl GpuStats {
    fn json(&self) -> Value {
        let n = self.ticks.max(1) as f64;
        json!({"ticks": self.ticks, "wall_ms": self.wall_ms / n, "wait_ms": self.wait_ms / n,
            "gpu_ms": self.gpu_ms / n, "upload_ms": self.upload_ms / n, "scatter_ms": self.scatter_ms / n,
            "deltas": self.deltas as f64 / n, "writes": self.writes as f64 / n, "resyncs": self.resyncs,
            "full_refresh": self.full_refresh, "short": self.short, "overflow": self.overflow,
            "confined_over": self.cover, "touched_over": self.tover, "proposal_wraps": self.pwrap,
            "confined_max": self.cmax, "touched_max": self.tmax})
    }
}

/// The GPU arm's tick; with `check`, the mirror compared with the device's water right after the
/// readback (before the slow phases write), returning the cells that differ.
fn gpu_tick(leg: &mut GpuLeg, w: &mut World, threads: usize, s: &mut GpuStats, check: bool) -> Result<Option<usize>> {
    water::begin(w);
    let due = w.water_due();
    let t = leg.step(w)?;
    if std::env::var_os("CUBARIUM_WATER_GPU_GLOB").is_some() {
        println!("{}", json!({"kind": "glob", "tick": w.tick(), "glob": t.glob}));
    }
    if let Some(a) = t.audit {
        let placed: u64 = t.placed.iter().sum();
        let unplaced = t.unplaced.iter().map(|&(_, u)| u).sum::<u64>() + t.unplaced_rest;
        let i = |v: u64| v as i64;
        // What each phase's books say it changed the device's water by (writes: unknown here).
        let want = [None, Some(i(t.rain_units)), Some(-i(t.evap_units)), Some(-i(t.infil_units)), Some(0), Some(i(placed)), None, None];
        let excess: Vec<Value> = (0..8).map(|k| want[k].map_or(Value::Null, |w| json!(a.phases[k] - w))).collect();
        let moved = a.phases[6] + a.phases[7] + i(unplaced);
        let world_off = a.world.map(|wu| i(a.start.wrapping_add_signed(a.phases[0])) - i(wu));
        println!(
            "{}",
            json!({"kind": "audit", "tick": w.tick(), "start": a.start, "end": a.end(),
                "phases": cubarium_water_gpu::Audit::PHASES.iter().zip(a.phases).map(|(n, d)| json!([n, d])).collect::<Vec<_>>(),
                "excess": excess, "pipes_and_local_excess": moved, "unplaced": unplaced,
                "rain_units": t.rain_units, "world_off": world_off})
        );
    }
    s.ticks += 1;
    s.wall_ms += t.wall_ms;
    s.wait_ms += t.wait_ms;
    s.gpu_ms += t.gpu_ms;
    s.upload_ms += t.upload_ms;
    s.scatter_ms += t.scatter_ms;
    s.deltas += u64::from(t.deltas);
    s.writes += u64::from(t.writes);
    s.resyncs += u64::from(t.resyncs);
    s.full_refresh += u64::from(t.full_refresh);
    s.short += t.short;
    s.overflow += u64::from(t.overflow);
    s.cover += u64::from(t.cover);
    s.tover += u64::from(t.tover);
    s.pwrap += u64::from(t.pwrap);
    s.cmax = s.cmax.max(t.cmax);
    s.tmax = s.tmax.max(t.tmax);
    let mut bad = None;
    if check {
        let dev = leg.water().context("a device state")?.read_free(leg.gpu())?;
        let free = &w.view().free;
        bad = Some(dev.iter().zip(free.iter()).filter(|&(&d, &f)| d != (f * f64::from(ONE)).round() as u32).count());
    }
    if due {
        water::slow_phases(w, threads);
    }
    w.advance_tick();
    Ok(bad)
}

/// Per column: the water it holds (cells) and its top wet cell's surface (row + fill), NaN dry.
fn columns(w: &World) -> (Vec<f64>, Vec<f64>) {
    let v = w.view();
    let c = v.config;
    let plane = c.width as usize * c.depth as usize;
    let (mut sum, mut top) = (vec![0.0f64; plane], vec![f64::NAN; plane]);
    for (i, &f) in v.free.iter().enumerate() {
        if f > 0.0 {
            let (col, y) = (i % plane, i / plane);
            sum[col] += f;
            top[col] = y as f64 + f;
        }
    }
    (sum, top)
}

/// The water readouts (`water_awake_probe`'s, WATER-CPU's): books, standing water, pools and the
/// lake level, film area.
fn readouts(w: &World) -> Value {
    let v = w.view();
    let c = v.config;
    let plane = c.width as usize * c.depth as usize;
    let vol = c.voxel_volume();
    let film = 2.0 * (c.film_retention_rock_m.max(c.film_retention_soil_m) + c.film_hold_m) / c.voxel_m;
    let (mut standing, mut wet) = (0.0, 0u64);
    let (mut sum, mut full, mut top) = (vec![0.0f64; plane], vec![false; plane], vec![0.0f64; plane]);
    for (i, &f) in v.free.iter().enumerate() {
        if f <= 0.0 {
            continue;
        }
        wet += 1;
        let (col, y) = (i % plane, i / plane);
        sum[col] += f;
        full[col] |= f >= 0.99;
        top[col] = top[col].max(y as f64 + f);
        if y == 0 || v.material[i - plane].is_solid() || v.free[i - plane] >= c.standing_support_fill {
            standing += f * vol;
        }
    }
    let pools: Vec<usize> = (0..plane).filter(|&k| full[k]).collect();
    let lake_m = if pools.is_empty() { 0.0 } else { pools.iter().map(|&k| top[k]).sum::<f64>() / pools.len() as f64 * c.voxel_m };
    let films = (0..plane).filter(|&k| sum[k] > 0.0 && sum[k] < film).count();
    let l = &v.ledger;
    json!({"residual_m3": v.total_residual(), "total_m3": v.total_water_m3(), "wet_cells": wet,
        "standing_m3": standing, "pooled_m3": w.pooled_m3(), "pore_m3": w.pore_m3(),
        "pool_columns": pools.len(), "lake_level_m": lake_m, "film_columns": films,
        "film_area_m2": films as f64 * c.cell_area(), "aquifer_head_m": w.aquifer_head_m(),
        "atmosphere_m3": w.atmosphere_m3(), "rain_in_m3": l.rain_in, "evaporation_out_m3": l.evaporation_out,
        "outlet_out_m3": l.outlet_out, "displaced_out_m3": l.displaced_out,
        "rain_mode": format!("{:?}", w.weather().mode())})
}

fn quantiles(mut d: Vec<f64>) -> Value {
    if d.is_empty() {
        return json!({"n": 0});
    }
    d.sort_by(f64::total_cmp);
    let q = |p: f64| d[((d.len() - 1) as f64 * p).round() as usize];
    let mean = d.iter().sum::<f64>() / d.len() as f64;
    json!({"n": d.len(), "mean": mean, "p50": q(0.5), "p99": q(0.99), "max": q(1.0),
        "over_0_1": d.iter().filter(|&&x| x > 0.1).count(), "over_0_5": d.iter().filter(|&&x| x > 0.5).count()})
}

/// The per-column differences: water held (cells) over the columns wet in either arm, the top
/// surface (cells) over the columns wet in both.
fn differences(cpu: &World, gpu: &World) -> Value {
    let ((sa, ta), (sb, tb)) = (columns(cpu), columns(gpu));
    let held: Vec<f64> = sa.iter().zip(&sb).filter(|(a, b)| **a > 0.0 || **b > 0.0).map(|(a, b)| (a - b).abs()).collect();
    let head: Vec<f64> = ta.iter().zip(&tb).filter(|(a, b)| a.is_finite() && b.is_finite()).map(|(a, b)| (a - b).abs()).collect();
    let dry_wet = ta.iter().zip(&tb).filter(|(a, b)| a.is_finite() != b.is_finite()).count();
    json!({"column_water_cells": quantiles(held), "surface_cells": quantiles(head), "wet_in_one_arm_only": dry_wet})
}

#[derive(Default)]
struct Forcing {
    forced: u64,
    ended: u64,
    pulses: u64,
    topped_m3: f64,
}

fn force(w: &mut World, rain: &str, f: &mut Forcing, pulse_m3: f64) {
    match rain {
        "dry" => {
            if w.weather().mode() != RainMode::Clear {
                w.force_rain(RainMode::Clear);
                f.ended += 1;
            }
        }
        "downpour" => {
            if w.weather().mode() != RainMode::Clear {
                return;
            }
            if w.config().closed_water_budget && w.atmosphere_m3() < 50.0 {
                f.topped_m3 += w.apply(Command::AddAtmosphere { volume_m3: 500.0 });
            }
            if w.force_rain(RainMode::Downpour) {
                f.forced += 1;
            } else if w.tick() % 60 == 0 {
                f.pulses += 1;
                w.apply(Command::RainPulse { volume_m3: pulse_m3 / 60.0 });
            }
        }
        _ => {}
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    ensure!(args.first().map(String::as_str) == Some("agree"), "usage: gpu_water_d agree world=generated|PATH.voxel ...");
    let world = arg(&args, "world").unwrap_or_else(|| "generated".into());
    let rain = arg(&args, "rain").unwrap_or_else(|| "save".into());
    ensure!(matches!(rain.as_str(), "save" | "dry" | "downpour"), "rain=save|dry|downpour");
    let num = |k: &str, d: f64| arg(&args, k).map_or(Ok(d), |s| s.parse::<f64>().with_context(|| k.to_string()));
    let ticks = num("ticks", 1200.0)? as u64;
    let every = (num("every", 100.0)? as u64).max(1);
    let threads = num("threads", 10.0)? as usize;
    let pulse_m3 = num("pulse_m3", 2621.44)?;
    let stop_residual = num("stop_residual", f64::INFINITY)?;
    let mut stopped = None;
    cubarium_voxel::set_thread_override(threads);

    let t0 = Instant::now();
    let mut gpu = if world == "generated" {
        generated()
    } else {
        World::load(&std::fs::read(&world).with_context(|| world.clone())?).with_context(|| world.clone())?
    };
    let load_s = t0.elapsed().as_secs_f64();
    let mut cpu = gpu.clone();
    let mut leg = GpuLeg::open()?;
    let c = gpu.config().clone();
    println!(
        "{}",
        json!({"kind": "start", "world": world, "rain": rain, "ticks": ticks, "every": every, "threads": threads,
            "size": [c.width, c.height, c.depth], "tick": gpu.tick(), "load_s": load_s,
            "device": leg.gpu().name, "driver": leg.gpu().driver, "substeps": c.water_substeps,
            "pipes": c.pipes.enabled, "sleep": c.water_sleep.enabled, "closed_budget": c.closed_water_budget,
            "slow_water_every": c.slow_water_every, "cpu": readouts(&cpu)})
    );
    let (mut fc, mut fg) = (Forcing::default(), Forcing::default());
    let mut stats = GpuStats::default();
    let (mut cpu_ms, mut gpu_ms) = (0.0, 0.0);
    let (mut mirror_bad, mut worst_residual) = (0usize, 0.0f64);
    let mut window = GpuStats::default();
    for t in 1..=ticks {
        force(&mut cpu, &rain, &mut fc, pulse_m3);
        force(&mut gpu, &rain, &mut fg, pulse_m3);
        let a = Instant::now();
        cpu_tick(&mut cpu, threads);
        cpu_ms += a.elapsed().as_secs_f64() * 1e3;
        let b = Instant::now();
        let check = t % every == 0;
        let bad = gpu_tick(&mut leg, &mut gpu, threads, &mut window, check)?;
        gpu_ms += b.elapsed().as_secs_f64() * 1e3;
        let r = gpu.view().total_residual().abs() / gpu.view().total_water_m3().max(1.0);
        worst_residual = worst_residual.max(r);
        if let Some(bad) = bad {
            mirror_bad += bad;
            println!(
                "{}",
                json!({"kind": "compare", "tick": t, "cpu": readouts(&cpu), "gpu": readouts(&gpu),
                    "differences": differences(&cpu, &gpu), "gpu_tick": window.json(), "mirror_cells_off": bad,
                    "cpu_leg_ms": cpu_ms / t as f64, "gpu_leg_ms": gpu_ms / t as f64,
                    "uploads": leg.uploads})
            );
            stats.ticks += window.ticks;
            stats.short += window.short;
            stats.wait_ms += window.wait_ms;
            stats.gpu_ms += window.gpu_ms;
            stats.full_refresh += window.full_refresh;
            window = GpuStats::default();
            if gpu.view().total_residual().abs() > stop_residual {
                stopped = Some(t);
                break;
            }
        }
    }
    stats.short += window.short;
    let verdict = json!({"books_close": worst_residual <= 1e-9, "no_short_units": stats.short == 0,
        "mirror_is_device": mirror_bad == 0});
    println!(
        "{}",
        json!({"kind": "summary", "ticks": ticks, "stopped": stopped, "worst_relative_residual": worst_residual,
            "mirror_cells_off": mirror_bad, "short_units": stats.short, "full_refreshes": stats.full_refresh,
            "cpu_leg_ms": cpu_ms / ticks.max(1) as f64, "gpu_leg_ms": gpu_ms / ticks.max(1) as f64,
            "gpu_wait_ms": stats.wait_ms / stats.ticks.max(1) as f64, "gpu_ms": stats.gpu_ms / stats.ticks.max(1) as f64,
            "uploads": leg.uploads, "vram_bytes": leg.water().map(|g| g.vram_bytes()),
            "forcing": {"cpu": [fc.forced, fc.ended, fc.pulses, fc.topped_m3], "gpu": [fg.forced, fg.ended, fg.pulses, fg.topped_m3]},
            "cpu": readouts(&cpu), "gpu": readouts(&gpu), "differences": differences(&cpu, &gpu), "verdict": verdict})
    );
    Ok(())
}
