//! **WRAP-APP-3's probe: where a tick goes once colonists land and dig.** Measurement only.
//!
//! Founds a world from a config as the app does (`prepare_new`), readies its sim as the session's
//! install does, lands `n` colonists by column `(0, zc)` and designates a 4 × 4 top dig straddling
//! the x seam (and on a torus with `zc=0`, the z seam too: the WRAP-APP e2e's box), each through
//! the session's own colony edit path, then steps `ticks` ticks on this thread — no loop, no
//! pacing — and prints one JSON line a tick: its wall time, every profile phase, animal rule and
//! terrain reader that moved (ms, deltas), the colony boundary's stage times
//! (`cubarium_voxel_colony::ColonyTimes`), the route cache's counters, the dig's status and each
//! colonist's job. Headless, stdout only; a `{"event": ...}` line marks the landing and the dig
//! done.
//!
//! ```text
//! cargo run --release -p cubarium-session --features profile --example colony_tick_probe -- \
//!     config=config/desktop/terrarium-512.toml seed=7 [ring=1] [zc=0] [n=3] [ticks=2500] \
//!     [wall_s=9000] [threads=N] [hold_s=0] [size=W,H,D] [dump=N]
//! ```
//!
//! `dump=N` (WRAP-APP-4) also designates an `N` × `N` dump by the landing, as slices from two
//! cells under the landing column's top to three over it (uneven ground: each column takes its
//! loads in the slice over its own top, and a dump rises a course at a time): dug soil goes to
//! a dump designation, never a store (`jobs::dig::start_delivery`); with none, the digger sets
//! each load down and the dig waits `no_store_room` for ever. `dump_valid` in the landing line
//! counts the slices' cells a load could take now (air over solid ground).
//!
//! `hold_s` sleeps that long after the landing line, before the first tick after it, so a
//! profiler can attach to the process for that tick.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cubarium_session::{SessionOptions, WorldSpec, colony_edit_value, create, prepare_new};
use cubarium_voxel::profile::{self, Phase, Reader, rules};
use cubarium_voxel_sim::colony;
use serde_json::{Map, Value, json};

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

/// Every counter the probe differences, read now.
struct Clock {
    phases: Vec<u64>,
    rules: Vec<u64>,
    readers: Vec<u64>,
    colony: colony::ColonyTimes,
    routes: colony::RouteCounters,
}

impl Clock {
    fn read(sim: &cubarium_voxel_sim::Sim) -> Clock {
        Clock {
            phases: Phase::ALL.iter().map(|&p| profile::nanos(p)).collect(),
            rules: rules::Rule::ALL.iter().map(|&r| rules::read(r)[0]).collect(),
            readers: Reader::ALL.iter().map(|&r| profile::reader_ns(r).0).collect(),
            colony: colony::times(sim.fauna()),
            routes: colony::route_counters(sim.fauna()),
        }
    }
}

fn ms(ns: u64) -> Value {
    json!((ns as f64 / 1e4).round() / 100.0)
}

/// The named deltas over `min_ns`, ms.
fn moved<T: Copy>(names: &[T], name: impl Fn(T) -> String, a: &[u64], b: &[u64], min_ns: u64) -> Value {
    let mut m = Map::new();
    for (i, &n) in names.iter().enumerate() {
        let d = b[i].saturating_sub(a[i]);
        if d >= min_ns {
            m.insert(name(n).trim().to_string(), ms(d));
        }
    }
    Value::Object(m)
}

fn main() -> anyhow::Result<()> {
    // FAUNA-TRIM: this tool reads the fine clocks (spots, rules, act stages), which are opt-in.
    cubarium_voxel::profile::set_fine(true);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ring = arg(&args, "ring").is_some_and(|v| v == "1");
    let ticks: u64 = arg(&args, "ticks").map_or(2500, |s| s.parse().unwrap());
    let wall_s: f64 = arg(&args, "wall_s").map_or(9000.0, |s| s.parse().unwrap());
    let n: u32 = arg(&args, "n").map_or(3, |s| s.parse().unwrap());
    let hold_s: f64 = arg(&args, "hold_s").map_or(0.0, |s| s.parse().unwrap());
    let spec = WorldSpec {
        config: arg(&args, "config").map(PathBuf::from),
        size: arg(&args, "size").map(|s| {
            let v: Vec<u32> = s.split(',').map(|x| x.parse().unwrap()).collect();
            [v[0], v[1], v[2]]
        }),
        seed: Some(arg(&args, "seed").map_or(7, |s| s.parse().unwrap())),
        topology: Some(if ring { cubarium_voxel::Topology::Ring } else { cubarium_voxel::Topology::Torus }),
        ..WorldSpec::default()
    };
    let mut params = spec.sim_params()?;
    if let Some(t) = arg(&args, "threads") {
        params.threads = t.parse()?;
    }
    let at = Instant::now();
    let prepared = prepare_new(&params, &spec)?;
    let c = prepared.world.config().clone();
    let founded_s = at.elapsed().as_secs_f64();
    let zc: u32 = arg(&args, "zc").map_or(if ring { c.depth / 2 } else { 0 }, |s| s.parse().unwrap());
    let v = c.voxel_m;
    let top = |x: i64, z: u32| prepared.world.view().surface_y(x, z).unwrap_or(1);
    let corner_y = top(0, zc);
    let land_y = top(3, zc + 3);
    // As `Loop::install_at` readies a world.
    let exec = prepared.exec.clone();
    let mut sim = create::ready_sim(prepared.world, prepared.flora, prepared.fauna, exec.sim_config_with_reserve(SessionOptions::default().worker_reserve));
    create::set_water_every(&mut sim, exec.water_every);
    create::open_closed_outlet(&mut sim);
    println!(
        "{}",
        json!({"event": "founded", "size": [c.width, c.height, c.depth], "topology": format!("{:?}", c.topology), "founded_s": founded_s,
               "tick": sim.world().tick(), "threads": sim.config().threads, "water_every": exec.water_every, "zc": zc, "corner_y": corner_y})
    );
    let spawn = json!({"colony": {"op": "spawn", "at": [3.5 * v, (f64::from(land_y) + 1.0) * v, (f64::from(zc) + 3.5) * v], "n": n}});
    let e = Instant::now();
    let landed = colony_edit_value(&mut sim, &spawn);
    let land_ms = e.elapsed().as_secs_f64() * 1e3;
    let (w, d) = (i64::from(c.width), i64::from(c.depth));
    let z0 = (i64::from(zc) - 2).rem_euclid(d);
    let dig = json!({"colony": {"op": "designate", "kind": "dig", "box": {"x": [w - 2, 4], "y": [corner_y, corner_y], "z": [z0, 4]}, "layer": "top", "face": [0, 1, 0], "instant": true}});
    let e = Instant::now();
    let dug = colony_edit_value(&mut sim, &dig);
    let dig_ms = e.elapsed().as_secs_f64() * 1e3;
    let dump_n: i64 = arg(&args, "dump").map_or(0, |s| s.parse().unwrap());
    let mut dumps = Vec::new();
    let mut dump_valid = 0u32;
    if dump_n > 0 {
        let (x0, dz0) = (7i64, (i64::from(zc) + 7).rem_euclid(d));
        for y in land_y.saturating_sub(2).max(1)..=land_y + 3 {
            let cmd = json!({"colony": {"op": "designate", "kind": "dump", "box": {"x": [x0, dump_n], "y": [y, y], "z": [dz0, dump_n]}, "layer": "slice", "face": [0, 1, 0], "instant": true}});
            let reply = colony_edit_value(&mut sim, &cmd);
            dumps.push(json!({"cmd": cmd, "reply": reply}));
        }
        let view = sim.world().view();
        for x in x0..x0 + dump_n {
            for k in 0..dump_n {
                let z = (dz0 + k).rem_euclid(d) as u32;
                for y in land_y.saturating_sub(2).max(1)..=land_y + 3 {
                    if !view.material_at(x, y, z).is_solid() && view.material_at(x, y - 1, z).is_solid() {
                        dump_valid += 1;
                    }
                }
            }
        }
    }
    let ids: Vec<u64> = dug.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    let colonist_ids: Vec<u64> = colony::colonists(sim.fauna()).into_iter().map(|(id, _)| id).collect();
    println!("{}", json!({"event": "landed", "tick": sim.world().tick(), "spawn": spawn, "spawn_reply": landed, "spawn_ms": land_ms,
                          "dig": dig, "dig_reply": dug, "dig_ms": dig_ms, "dumps": dumps, "dump_valid": dump_valid, "colonists": colonist_ids, "pid": std::process::id()}));
    if hold_s > 0.0 {
        std::thread::sleep(Duration::from_secs_f64(hold_s));
    }
    let t0 = Instant::now();
    let mut done_at: Option<u64> = None;
    let mut before = Clock::read(&sim);
    for i in 0..ticks {
        let at = Instant::now();
        sim.step();
        let wall = at.elapsed();
        let now = Clock::read(&sim);
        let fauna = sim.fauna();
        let state = colony::state(fauna);
        let rows: Vec<Value> = state
            .designations
            .list
            .iter()
            .filter(|d| ids.contains(&d.id))
            .map(|d| {
                let status = match d.status {
                    colony::Status::Open => "open".to_string(),
                    colony::Status::Claimed(by) => format!("claimed:{by}"),
                    colony::Status::Done => "done".to_string(),
                };
                let cells = match &d.kind {
                    colony::DesignationKind::Dig { cells } => cells.len(),
                    _ => 0,
                };
                json!({"id": d.id, "status": status, "cells": cells, "blocked": d.blocked.map(|b| b.name())})
            })
            .collect();
        let all_done = !ids.is_empty() && rows.len() == ids.len() && rows.iter().all(|r| r["status"] == "done");
        let jobs: Vec<Value> = colonist_ids
            .iter()
            .map(|&id| match colony::colonist(fauna, id) {
                Some((_, job, carry, _)) => json!([id, format!("{:?}", job.kind), format!("{:?}", job.phase), job.blocked.map(|b| b.name()), job.count, carry.load.is_some()]),
                None => json!([id, "gone"]),
            })
            .collect();
        let (a, b) = (&before.colony, &now.colony);
        let r = &now.routes;
        let rb = &before.routes;
        println!(
            "{}",
            json!({
                "i": i, "tick": sim.world().tick(), "wall_ms": ms(wall.as_nanos() as u64),
                "phases": moved(&Phase::ALL, |p| p.name().to_string(), &before.phases, &now.phases, 100_000),
                "rules": moved(rules::Rule::ALL, |r| r.name().to_string(), &before.rules, &now.rules, 100_000),
                "readers": moved(&Reader::ALL, |r| r.name().to_string(), &before.readers, &now.readers, 100_000),
                "colony": {"runs": b.runs - a.runs, "seats": ms(b.seats_ns - a.seats_ns), "routes": ms(b.routes_ns - a.routes_ns),
                           "scavenge": ms(b.scavenge_ns - a.scavenge_ns), "assign": ms(b.assign_ns - a.assign_ns),
                           "goals": ms(b.goals_ns - a.goals_ns), "plans": ms(b.plans_ns - a.plans_ns), "apply": ms(b.apply_ns - a.apply_ns)},
                "route": {"nodes": r.nodes, "edges": r.edges, "fields": r.fields, "field_mb": (r.field_bytes as f64 / 1e5).round() / 10.0,
                          "builds": r.field_builds - rb.field_builds, "evict": r.evictions - rb.evictions,
                          "inval": r.invalidations - rb.invalidations, "approach": r.approaches - rb.approaches},
                "dig": rows, "jobs": jobs, "animals": fauna.view().animals.len(),
            })
        );
        if all_done && done_at.is_none() {
            done_at = Some(sim.world().tick());
            println!("{}", json!({"event": "dig_done", "tick": sim.world().tick(), "after_ticks": i + 1, "after_s": t0.elapsed().as_secs_f64()}));
        }
        before = now;
        if t0.elapsed().as_secs_f64() > wall_s {
            println!("{}", json!({"event": "wall_cap", "after_ticks": i + 1}));
            break;
        }
    }
    println!("{}", json!({"event": "end", "tick": sim.world().tick(), "dig_done_tick": done_at, "ticks_s": t0.elapsed().as_secs_f64()}));
    Ok(())
}
