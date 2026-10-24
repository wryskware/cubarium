//! `map_sculpt_cost`: what a terrain brush step and an undo cost the map editor at 512² (map
//! editor 3 contract §2.4), CPU only, on the real session: the editor installed as the app
//! installs it, Add water through the session, and every step sent through `map_edit` and
//! answered at the loop's command point, with the view feed on.
//!
//! Measured per step: the reply's latency (send to answer), the loop's command-point time for
//! it, and the feed's next update (what stands between the edit and the renderer's next free
//! frame; no renderer runs here). Phases:
//! - a radius-8 raise on dry ground (before Add water);
//! - a radius-8 raise on wet ground, live water;
//! - a radius-8 raise on wet ground, faded (`brush_water: fade`);
//! - one undo of a ~2 048-cell stroke (chunked at `undo_chunk_cells`).
//!
//! A timing, not a check: it never fails on a wall clock. Every wait is bounded (600 s) and a
//! timeout is recorded. No window is ever opened.
//!
//! ```text
//! cargo run --release -p cubarium --example map_sculpt_cost -- --out DIR \
//!     [--config config/desktop/terrarium-512.toml] [--seed 1] [--steps 12] [--threads N]
//! ```
//!
//! Writes `DIR/cost.json`, `DIR/summary.txt` and `DIR/DONE`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use cubarium_session::{LoopStage, Prepared, Reply, Session, SessionOptions, WorldSpec};
use cubarium_voxel::World;
use cubarium_voxel_sim::found::{self, LayerConfig, WaterInputs};

const WAIT: Duration = Duration::from_secs(600);

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn stats(v: &[f64]) -> Value {
    if v.is_empty() {
        return json!(null);
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let at = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize];
    json!({"n": s.len(), "median": at(0.5), "p95": at(0.95), "max": s[s.len() - 1],
        "mean": s.iter().sum::<f64>() / s.len() as f64})
}

/// Radius-8 discs whose columns have free water just over their ground (what a raise there
/// writes into), wettest first, no two within 17 columns of each other: up to `n` of
/// `(x, z, ground row + 1, wet columns in the disc)`. Each wet step gets a fresh disc, so a
/// fade always has water to fade.
fn lakes(world: &World, n: usize) -> Vec<(u32, u32, u32, usize)> {
    let c = world.config();
    let v = world.view();
    let wrap = c.wrap();
    let wet_over_ground = |x: u32, z: u32| {
        v.surface_y(i64::from(x), z).is_some_and(|y| {
            y + 1 < c.height && {
                let i = c.index(i64::from(x), y + 1, z);
                !v.material[i].is_solid() && v.free[i] > 0.5
            }
        })
    };
    let mut all = Vec::new();
    for z in (0..c.depth).step_by(4) {
        for x in (0..c.width).step_by(4) {
            if !wet_over_ground(x, z) {
                continue;
            }
            let mut k = 0;
            for dz in -8i64..=8 {
                for dx in -8i64..=8 {
                    if dx * dx + dz * dz <= 64
                        && let Some((nx, nz)) = wrap.col(i64::from(x) + dx, i64::from(z) + dz)
                        && wet_over_ground(nx, nz)
                    {
                        k += 1;
                    }
                }
            }
            all.push((k, x, z));
        }
    }
    all.sort_by(|a, b| b.0.cmp(&a.0));
    let mut out: Vec<(u32, u32, u32, usize)> = Vec::new();
    for (k, x, z) in all {
        if out.len() >= n {
            break;
        }
        let far = out.iter().all(|&(ox, oz, _, _)| {
            let (ddx, ddz) = (wrap.dx(i64::from(ox), i64::from(x)), wrap.dz(i64::from(oz), i64::from(z)));
            ddx.abs() >= 17 || ddz.abs() >= 17
        });
        if far {
            out.push((x, z, v.surface_y(i64::from(x), z).unwrap_or(0) + 1, k));
        }
    }
    out
}

/// The driest high column: (x, z), for the dry steps and the undo stroke.
fn dry_spot(world: &World) -> (u32, u32) {
    let c = world.config();
    let v = world.view();
    let mut best = (0, 0, 0);
    for z in (16..c.depth.saturating_sub(16)).step_by(8) {
        for x in (16..c.width.saturating_sub(16)).step_by(8) {
            let top = v.surface_y(i64::from(x), z).unwrap_or(0);
            if top > best.2 && top + 16 < c.height {
                best = (x, z, top);
            }
        }
    }
    (best.0, best.1)
}

/// Block (bounded) on a ticket's answer.
fn answer(s: &Session, ticket: u64) -> Result<Value, String> {
    let t0 = Instant::now();
    loop {
        match s.take_reply(ticket) {
            Reply::Ready(r) => return r,
            Reply::Lost(l) => return Err(format!("lost: {l:?}")),
            Reply::Pending => {}
        }
        if t0.elapsed() > WAIT {
            return Err("timeout: no answer in 600 s".into());
        }
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// One `map_edit` step: (reply ms, its command-point ms, the next feed update's ms, the reply).
fn step(s: &Session, cmd: &Value) -> Result<(f64, f64, f64, Value)> {
    let stages0 = s.loop_stages();
    let t0 = Instant::now();
    let reply = answer(s, s.map_edit(cmd)).map_err(|e| anyhow::anyhow!("{cmd}: {e}"))?;
    let latency = ms(t0.elapsed());
    let commands = (s.loop_stages().get(LoopStage::Commands) - stages0.get(LoopStage::Commands)) as f64 / 1e6;
    // The feed's next update after the edit (the loop's period follows its command point).
    let feed0 = s.loop_stages().get(LoopStage::Feed);
    let t1 = Instant::now();
    let mut feed = f64::NAN;
    while t1.elapsed() < WAIT {
        let now = s.loop_stages().get(LoopStage::Feed);
        if now != feed0 {
            feed = (now - feed0) as f64 / 1e6;
            break;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    Ok((latency, commands, feed, reply))
}

fn raise(stroke: i64, x: u32, z: u32, y: u32, strength: f64, end: bool) -> Value {
    json!({"op": "sculpt", "kind": "raise", "stroke": stroke, "samples": [[x, y, z]], "radius": 8,
        "strength": strength, "dt_s": 0.25, "falloff": "flat", "end": end})
}

fn phase(s: &Session, name: &str, steps: usize, cmd: impl Fn(usize) -> Value) -> Result<Value> {
    let (mut lat, mut cmdp, mut feed, mut cells, mut wet, mut faded) = (vec![], vec![], vec![], vec![], vec![], vec![]);
    for k in 0..steps {
        let (l, c, f, r) = step(s, &cmd(k))?;
        lat.push(l);
        cmdp.push(c);
        feed.push(f);
        cells.push(r["changed"]["cells"].as_f64().unwrap_or(0.0));
        wet.push(r["water"]["wet_cells"].as_f64().unwrap_or(0.0));
        faded.push(r["water"]["faded_m3"].as_f64().unwrap_or(0.0));
    }
    let end_to_end: Vec<f64> = lat.iter().zip(&feed).map(|(l, f)| l + f).collect();
    eprintln!("map_sculpt_cost: {name}: reply {:?}", stats(&lat)["median"]);
    Ok(json!({"reply_ms": stats(&lat), "command_point_ms": stats(&cmdp), "feed_ms": stats(&feed),
        "edit_plus_feed_ms": stats(&end_to_end), "cells": stats(&cells), "wet_cells": stats(&wet),
        "faded_m3": stats(&faded), "samples": lat.iter().zip(&cmdp).zip(&feed).map(|((l, c), f)| [*l, *c, *f]).collect::<Vec<_>>()}))
}

fn main() -> Result<()> {
    let (mut config, mut seed, mut steps, mut threads, mut out) =
        (PathBuf::from("config/desktop/terrarium-512.toml"), 1u64, 12usize, None::<usize>, None::<PathBuf>);
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().with_context(|| format!("{k} needs a value"));
        match k.as_str() {
            "--config" => config = PathBuf::from(v()?),
            "--seed" => seed = v()?.parse()?,
            "--steps" => steps = v()?.parse()?,
            "--threads" => threads = Some(v()?.parse()?),
            "--out" => out = Some(PathBuf::from(v()?)),
            _ => bail!("unexpected argument {k}"),
        }
    }
    let out = out.context("--out DIR")?;
    std::fs::create_dir_all(&out)?;
    let root = std::env::current_dir()?;
    let say = |s: &str| eprintln!("map_sculpt_cost: {s}");

    // T as the editor makes it, and W on a copy to find where the session's water will stand.
    let spec = WorldSpec { config: Some(root.join(&config)), seed: Some(seed), ..Default::default() };
    let mut exec = spec.sim_params()?;
    if let Some(n) = threads {
        exec.threads = n;
    }
    let params = exec.resolve_sets(&[])?;
    let dry = found::draw_dry_terrain(&params.world, seed, &|| true).map_err(|e| anyhow::anyhow!("dry terrain: {e:?}"))?;
    let c = dry.config().clone();
    say(&format!("dry terrain {}x{}x{}", c.width, c.height, c.depth));
    let mut wet_copy = dry.clone();
    found::prepare_water(&mut wet_copy, &WaterInputs::default(), &()).map_err(|e| anyhow::anyhow!("W: {e}"))?;
    let discs = lakes(&wet_copy, 2 * steps);
    anyhow::ensure!(!discs.is_empty(), "no standing water to measure on");
    drop(wet_copy);
    let (dx, dz) = dry_spot(&dry);
    let dtop = dry.view().surface_y(i64::from(dx), dz).unwrap_or(0);

    let s = Session::new(SessionOptions { feed: true, exec: exec.clone(), ..Default::default() });
    let (flora, fauna) = LayerConfig::new(&params, c.voxel_m).layers();
    answer(&s, s.install_editor(Prepared { world: dry, flora, fauna, label: "sculpt cost".into(), exec: exec.clone() }))
        .map_err(|e| anyhow::anyhow!("install: {e}"))?;

    let mut report = serde_json::Map::new();
    // 1. Dry ground: one cell a column a step (strength 4 cells/s × 0.25 s).
    report.insert("dry".into(), phase(&s, "dry", steps, |k| raise(1, dx, dz, dtop + 1, 4.0, k + 1 == steps))?);
    answer(&s, s.map_edit(&json!({"op": "undo"}))).map_err(|e| anyhow::anyhow!("undo dry: {e}"))?;

    // 2. Add water through the session.
    let t = Instant::now();
    answer(&s, s.map_add_water(&json!({}))).map_err(|e| anyhow::anyhow!("add water: {e}"))?;
    let add_water_ms = ms(t.elapsed());
    say(&format!("add water in {add_water_ms:.0} ms; {} wet discs, the wettest {:?}", discs.len(), discs[0]));

    // 3. Wet ground, live: a one-step stroke on a fresh wet disc each time.
    let disc = |k: usize| discs[k % discs.len()];
    let live = phase(&s, "wet live", steps, |k| {
        let (x, z, y, _) = disc(k);
        raise(10 + k as i64, x, z, y, 4.0, true)
    })?;
    report.insert("wet_live".into(), live);
    let books_live = s.map_state()["water"]["books"].clone();

    // 4. Wet ground, faded.
    answer(&s, s.map_edit(&json!({"op": "brush_water", "mode": "fade"}))).map_err(|e| anyhow::anyhow!("{e}"))?;
    let fade = phase(&s, "wet fade", steps, |k| {
        let (x, z, y, _) = disc(steps + k);
        raise(100 + k as i64, x, z, y, 4.0, true)
    })?;
    report.insert("wet_fade".into(), fade);
    let books_fade = s.map_state()["water"]["books"].clone();
    answer(&s, s.map_edit(&json!({"op": "brush_water", "mode": "live"}))).map_err(|e| anyhow::anyhow!("{e}"))?;

    // 5. One undo of a ~2 048-cell stroke on dry high ground: one step, 197 columns × 11 cells
    //    (strength 44 cells/s × 0.25 s).
    let (_, _, _, big) = step(&s, &raise(1000, dx, dz, dtop + 1, 44.0, true))?;
    let big_cells = big["changed"]["cells"].as_u64().unwrap_or(0);
    let chunk = s.map_state()["sculpt"]["limits"].clone();
    let stages0 = s.loop_stages();
    let t = Instant::now();
    let undo = answer(&s, s.map_edit(&json!({"op": "undo"}))).map_err(|e| anyhow::anyhow!("undo: {e}"))?;
    let undo_ms = ms(t.elapsed());
    let undo_cmd_ms = (s.loop_stages().get(LoopStage::Commands) - stages0.get(LoopStage::Commands)) as f64 / 1e6;
    say(&format!("undo of {big_cells} cells: {undo_ms:.1} ms"));

    let p = |k: &str, f: &str| report[k][f]["median"].as_f64().unwrap_or(f64::NAN);
    let summary = format!(
        "map_sculpt_cost at {}x{}x{} ({} threads), {steps} steps a phase, radius 8 (flat); medians, ms\n\
         dry:      reply {:.2}, command point {:.2}, feed {:.2}, edit+feed {:.2} ({} cells a step)\n\
         wet live: reply {:.2}, command point {:.2}, feed {:.2}, edit+feed {:.2} (wet cells {})\n\
         wet fade: reply {:.2}, command point {:.2}, feed {:.2}, edit+feed {:.2} (faded {:.3} m³ a step)\n\
         undo of {big_cells} cells: {undo_ms:.1} to its reply ({undo_cmd_ms:.1} at command points)\n\
         Add water {add_water_ms:.0}; books closed after live {} and after fade {}\n\
         bar (parent checks): a wet stroke <= 50 ms end to end (no renderer here: edit + feed)\n",
        c.width, c.height, c.depth, exec.threads,
        p("dry", "reply_ms"), p("dry", "command_point_ms"), p("dry", "feed_ms"), p("dry", "edit_plus_feed_ms"), p("dry", "cells"),
        p("wet_live", "reply_ms"), p("wet_live", "command_point_ms"), p("wet_live", "feed_ms"), p("wet_live", "edit_plus_feed_ms"),
        p("wet_live", "wet_cells"),
        p("wet_fade", "reply_ms"), p("wet_fade", "command_point_ms"), p("wet_fade", "feed_ms"), p("wet_fade", "edit_plus_feed_ms"),
        p("wet_fade", "faded_m3"),
        books_live["last"]["closed"], books_fade["last"]["closed"],
    );
    let full = json!({"config": config, "seed": seed, "steps": steps, "dims": [c.width, c.height, c.depth],
        "threads": exec.threads, "wet_discs": discs, "dry_spot": [dx, dz, dtop], "phases": report,
        "add_water_ms": add_water_ms, "undo": {"cells": big_cells, "reply_ms": undo_ms, "command_point_ms": undo_cmd_ms,
        "reply": undo, "limits": chunk}, "books_after_live": books_live, "books_after_fade": books_fade,
        "bar": {"wet_stroke_ms": 50.0}});
    std::fs::write(out.join("cost.json"), serde_json::to_vec_pretty(&full)?)?;
    std::fs::write(out.join("summary.txt"), &summary)?;
    print!("{summary}");
    drop(s);
    std::fs::write(out.join("DONE"), "")?;
    Ok(())
}
