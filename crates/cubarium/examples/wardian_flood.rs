//! WARDIAN-FLOOD repro: an app save loaded the way the app's session loads it
//! (`prepare_loaded`, `ready_sim`, `set_water_every`, `open_closed_outlet`), the water on the
//! backend named (`world.water_backend`, set after the load), stepped headless under the save's
//! own weather, the water's stocks logged every tick.
//!
//! ```text
//! wardian_flood save=DIR backend=cpu|gpu [threads=10] [ticks=700] [layers_every=25]
//!     [max_wall_s=2400] [max_tick_s=8] [max_rss_gb=10] [save_end=DIR]
//! ```
//!
//! JSONL to stdout: `start`; a `tick` row every tick (the books, standing and pooled water, the
//! atmosphere, the ledger's flows, rain mode, the tick's wall time, the process RSS, and on the
//! GPU its tick's rain / evaporation / infiltration units, the spring's placed units, the
//! unplaced, short units, a full refresh, and with `CUBARIUM_WATER_GPU_AUDIT=1` the audit's
//! per-phase changes against their books); every `layers_every` ticks a `layers` row (free water
//! per row y, m³, and the plant and animal counts); `summary`. Stops early at `max_wall_s`, at
//! five ticks in a row over `max_tick_s`, or at `max_rss_gb`. `save_end`: the world as it ended,
//! saved whole there (a flooded world to look at).

#![recursion_limit = "256"]

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Result, bail};
use cubarium_session::{SaveMeta, SimParams, create, prepare_loaded, store};
use cubarium_voxel::{WaterBackend, World};
use cubarium_voxel_sim::{GpuRan, Sim};
use serde_json::{Value, json};

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

fn rss_gb() -> f64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1).and_then(|p| p.parse::<f64>().ok()))
        .map_or(0.0, |pages| pages * 4096.0 / 1e9)
}

/// The water's stocks and flows (`gpu_water_d`'s readouts, cut down).
fn readouts(w: &World) -> Value {
    let v = w.view();
    let c = v.config;
    let plane = c.width as usize * c.depth as usize;
    let vol = c.voxel_volume();
    let (mut standing, mut wet, mut full) = (0.0, 0u64, 0u64);
    for (i, &f) in v.free.iter().enumerate() {
        if f <= 0.0 {
            continue;
        }
        wet += 1;
        full += u64::from(f >= 0.99);
        let y = i / plane;
        if y == 0 || v.material[i - plane].is_solid() || v.free[i - plane] >= c.standing_support_fill {
            standing += f * vol;
        }
    }
    let l = &v.ledger;
    json!({"total_m3": v.total_water_m3(), "residual_m3": v.total_residual(), "pooled_m3": w.pooled_m3(),
        "standing_m3": standing, "pore_m3": w.pore_m3(), "atmosphere_m3": w.atmosphere_m3(),
        "wet_cells": wet, "full_cells": full, "aquifer_head_m": w.aquifer_head_m(),
        "rain_in_m3": l.rain_in, "user_in_m3": l.user_in, "evaporation_out_m3": l.evaporation_out,
        "outlet_out_m3": l.outlet_out, "transpiration_out_m3": l.transpiration_out,
        "displaced_out_m3": l.displaced_out, "atmosphere_in_m3": l.atmosphere_in,
        "rain_mode": format!("{:?}", w.weather().mode()), "closed_budget": c.closed_water_budget})
}

/// Free water per row y, m³ (how high the world has filled).
fn layers(w: &World) -> Vec<f64> {
    let v = w.view();
    let c = v.config;
    let plane = c.width as usize * c.depth as usize;
    let mut rows = vec![0.0f64; c.height as usize];
    for (i, &f) in v.free.iter().enumerate() {
        if f > 0.0 {
            rows[i / plane] += f;
        }
    }
    rows.iter().map(|r| r * c.voxel_volume()).collect()
}

/// The GPU's tick: its books and, with the audit, each phase's change less what its books say.
fn gpu_row(sim: &Sim) -> Value {
    let b = sim.water_backend();
    let ran = format!("{:?}", b.ran);
    let Some(t) = b.last.as_ref().filter(|_| b.ran == GpuRan::Yes) else {
        return json!({"ran": ran, "off": b.is_off()});
    };
    let placed: u64 = t.placed.iter().sum();
    let unplaced = t.unplaced.iter().map(|&(_, u)| u).sum::<u64>() + t.unplaced_rest;
    let audit = t.audit.map(|a| {
        let i = |v: u64| v as i64;
        let want = [None, Some(i(t.rain_units)), Some(-i(t.evap_units)), Some(-i(t.infil_units)), Some(0), Some(i(placed)), None, None];
        let excess: Vec<Value> = (0..8).map(|k| want[k].map_or(Value::Null, |w| json!(a.phases[k] - w))).collect();
        let world_off = a.world.map(|wu| i(a.start.wrapping_add_signed(a.phases[0])) - i(wu));
        json!({"start": a.start, "end": a.end(), "phases": a.phases, "excess": excess,
            "pipes_and_local_excess": a.phases[6] + a.phases[7] + i(unplaced), "world_off": world_off})
    });
    json!({"ran": ran, "rain_units": t.rain_units, "evap_units": t.evap_units, "infil_units": t.infil_units,
        "placed": placed, "sources": t.placed.len(), "unplaced": unplaced, "unplaced_cols": t.unplaced.len(),
        "short": t.short, "full_refresh": t.full_refresh, "deltas": t.deltas, "writes": t.writes,
        "resyncs": t.resyncs, "overflow": t.overflow, "cover": t.cover, "tover": t.tover, "pwrap": t.pwrap,
        "lr_moved": t.lr_moved, "steps": t.steps, "wall_ms": t.wall_ms, "gpu_ms": t.gpu_ms, "audit": audit})
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let save = PathBuf::from(arg(&args, "save").expect("save=DIR"));
    let backend = match arg(&args, "backend").as_deref() {
        Some("gpu") => WaterBackend::Gpu,
        Some("cpu") => WaterBackend::Cpu,
        other => bail!("backend={other:?}: cpu|gpu"),
    };
    let get = |k: &str, d: f64| arg(&args, k).map_or(d, |s| s.parse::<f64>().expect(k));
    let threads = get("threads", 10.0) as usize;
    let ticks = get("ticks", 700.0) as u64;
    let layers_every = (get("layers_every", 25.0) as u64).max(1);
    let max_wall_s = get("max_wall_s", 2400.0);
    let max_tick_s = get("max_tick_s", 8.0);
    let max_rss_gb = get("max_rss_gb", 10.0);

    cubarium_voxel::set_thread_override(threads);
    cubarium_voxel_sim::prepare_compute_pool(threads);
    let exec = SimParams { threads, ..SimParams::default() };
    let t_load = Instant::now();
    let prepared = prepare_loaded(&exec, &save).map_err(anyhow::Error::msg)?;
    let load_s = t_load.elapsed().as_secs_f64();
    let saved_backend = format!("{:?}", prepared.world.config().water_backend);
    let mut sim = create::ready_sim(prepared.world, prepared.flora, prepared.fauna, exec.sim_config());
    create::set_water_every(&mut sim, exec.water_every);
    create::open_closed_outlet(&mut sim);
    sim.world_mut().set_water_backend(backend);
    let c = sim.world().config().clone();
    let meta = SaveMeta::of(sim.world(), sim.flora(), sim.fauna());
    println!(
        "{}",
        json!({"kind": "start", "backend": format!("{backend:?}"), "saved_backend": saved_backend, "save": save,
            "threads": threads, "sim_threads": sim.config().threads, "size": [c.width, c.height, c.depth],
            "tick": sim.world().tick(), "load_s": load_s, "climate": meta.climate, "landform": meta.landform,
            "substeps": c.water_substeps, "slow_water_every": c.slow_water_every, "water_every": sim.world().water_every(),
            "pipes": c.pipes.enabled, "sleep": c.water_sleep.enabled, "closed_budget": c.closed_water_budget,
            "audit": std::env::var("CUBARIUM_WATER_GPU_AUDIT").ok(), "water": readouts(sim.world()),
            "layers_m3": layers(sim.world()), "plants": meta.plants, "animals": meta.animals})
    );
    let t0 = Instant::now();
    let (mut slow_run, mut stopped) = (0u32, None::<String>);
    let mut done = 0u64;
    for k in 1..=ticks {
        let t = Instant::now();
        sim.step();
        let tick_s = t.elapsed().as_secs_f64();
        done = k;
        let rss = rss_gb();
        println!(
            "{}",
            json!({"kind": "tick", "tick": sim.world().tick(), "tick_s": tick_s, "rss_gb": rss,
                "water": readouts(sim.world()), "gpu": gpu_row(&sim)})
        );
        if k % layers_every == 0 {
            let m = SaveMeta::of(sim.world(), sim.flora(), sim.fauna());
            println!(
                "{}",
                json!({"kind": "layers", "tick": sim.world().tick(), "layers_m3": layers(sim.world()),
                    "plants": m.plants, "animals": m.animals})
            );
        }
        slow_run = if tick_s > max_tick_s { slow_run + 1 } else { 0 };
        if slow_run >= 5 {
            stopped = Some(format!("5 ticks over {max_tick_s} s"));
        } else if rss > max_rss_gb {
            stopped = Some(format!("rss {rss:.1} GB over {max_rss_gb}"));
        } else if t0.elapsed().as_secs_f64() > max_wall_s {
            stopped = Some(format!("wall over {max_wall_s} s"));
        }
        if stopped.is_some() {
            break;
        }
    }
    let wall = t0.elapsed().as_secs_f64();
    let m = SaveMeta::of(sim.world(), sim.flora(), sim.fauna());
    println!(
        "{}",
        json!({"kind": "summary", "backend": format!("{backend:?}"), "ticks": done, "tick": sim.world().tick(),
            "stopped": stopped, "wall_s": wall, "ms_per_tick": wall * 1e3 / done.max(1) as f64,
            "gpu_off": sim.water_backend().is_off(), "device": sim.water_backend().device(),
            "water": readouts(sim.world()), "layers_m3": layers(sim.world()), "plants": m.plants, "animals": m.animals})
    );
    if let Some(dir) = arg(&args, "save_end") {
        let (world, flora, fauna) = sim.layers();
        store::save_whole(&PathBuf::from(dir), world, flora, fauna)?;
    }
    Ok(())
}
