//! **WRAP-APP-4's probe: the session loop's ticks once colonists land and dig.** Measurement only.
//!
//! [`colony_tick_probe`](colony_tick_probe.rs) steps a `Sim` on its own thread; this one drives
//! the real [`Session`] headless, CPU only, as the app does minus Godot and the renderer (no loop
//! hook): founds a world from a config (`prepare_new`), installs it paused, lands `n` colonists
//! by column `(0, zc)` and designates the same 4 × 4 top dig straddling the x seam (and on a
//! torus with `zc=0` the z seam), and with `dump=N` the same dump slices, each through
//! [`Session::edit`] as the HUD sends them; then runs the loop at `speed` and, like the WRAP-APP
//! e2e, reads the colony (`query("colony")`) every `poll_ms` and takes the view (the feed's
//! chunks and frame) as a renderer would. One JSON line a `every_s` wall seconds: ticks stepped,
//! the loop's time by stage ([`Session::loop_stages`]: commands, step, observer, vitals, feed,
//! hook, publish, status) in ms over the interval and per tick, the colony reads' latency, and
//! the dig's status. `{"event": ...}` lines mark the founding, landing, the dig done and the end.
//! Headless, stdout only.
//!
//! ```text
//! cargo run --release -p cubarium-session --example session_tick_probe -- \
//!     config=config/desktop/terrarium-512.toml seed=7 [ring=1] [zc=0] [n=3] [dump=6] \
//!     [ticks=2500] [wall_s=9000] [threads=N] [speed=64] [poll_ms=16] [every_s=2] [feed=1]
//! ```

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use cubarium_session::{LoopStage, Session, SessionOptions, WorldSpec, prepare_new};
use serde_json::{Map, Value, json};

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

fn ms(ns: f64) -> Value {
    json!((ns / 1e4).round() / 100.0)
}

/// The rows of the colony read for designations `ids`: `(id, status, blocked)`.
fn rows(colony: &Value, ids: &[u64]) -> Vec<Value> {
    colony["designations"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|d| d["id"].as_u64().is_some_and(|id| ids.contains(&id)))
                .map(|d| json!({"id": d["id"], "status": d["status"], "blocked": d["blocked"]}))
                .collect()
        })
        .unwrap_or_default()
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |k: &str, d: f64| arg(&args, k).map_or(d, |s| s.parse().unwrap());
    let ring = arg(&args, "ring").is_some_and(|v| v == "1");
    let ticks = get("ticks", 2500.0) as u64;
    let wall_s = get("wall_s", 9000.0);
    let n = get("n", 3.0) as u32;
    let dump_n = get("dump", 0.0) as i64;
    let speed = get("speed", 64.0);
    let poll = Duration::from_secs_f64(get("poll_ms", 16.0) / 1e3);
    let every = Duration::from_secs_f64(get("every_s", 2.0));
    let feed = get("feed", 1.0) != 0.0;
    let spec = WorldSpec {
        config: arg(&args, "config").map(PathBuf::from),
        size: arg(&args, "size").map(|s| {
            let v: Vec<u32> = s.split(',').map(|x| x.parse().unwrap()).collect();
            [v[0], v[1], v[2]]
        }),
        seed: Some(get("seed", 7.0) as u64),
        topology: Some(if ring { cubarium_voxel::Topology::Ring } else { cubarium_voxel::Topology::Torus }),
        ..WorldSpec::default()
    };
    let mut params = spec.sim_params()?;
    if let Some(t) = arg(&args, "threads") {
        params.threads = t.parse()?;
    }
    let at = Instant::now();
    let prepared = prepare_new(&params, &spec)?;
    let founded_s = at.elapsed().as_secs_f64();
    let c = prepared.world.config().clone();
    let zc: u32 = arg(&args, "zc").map_or(if ring { c.depth / 2 } else { 0 }, |s| s.parse().unwrap());
    let top = |x: i64, z: u32| prepared.world.view().surface_y(x, z).unwrap_or(1);
    let (corner_y, land_y) = (top(0, zc), top(3, zc + 3));
    let session = Session::new(SessionOptions { feed, exec: params.clone(), speed, ..SessionOptions::default() });
    session.install(prepared);
    session.command(Command::Pause);
    // A FIFO barrier after the install and the pause.
    session.query("colony", &Value::Null).map_err(anyhow::Error::msg)?;
    let st = session.status();
    println!(
        "{}",
        json!({"event": "founded", "size": [c.width, c.height, c.depth], "topology": format!("{:?}", c.topology), "founded_s": founded_s,
               "tick": st.tick, "threads": params.threads, "zc": zc, "corner_y": corner_y, "feed": feed, "speed": speed})
    );
    let v = c.voxel_m;
    let edit = |cmd: &Value| -> (Value, f64) {
        let e = Instant::now();
        let reply = session.edit(cmd, Duration::from_secs(600)).unwrap_or_else(|e| json!({"ok": false, "error": e}));
        (reply, e.elapsed().as_secs_f64() * 1e3)
    };
    let spawn = json!({"colony": {"op": "spawn", "at": [3.5 * v, (f64::from(land_y) + 1.0) * v, (f64::from(zc) + 3.5) * v], "n": n}});
    let (landed, land_ms) = edit(&spawn);
    let (w, d) = (i64::from(c.width), i64::from(c.depth));
    let mut dumps = Vec::new();
    if dump_n > 0 {
        let (x0, dz0) = (7i64, (i64::from(zc) + 7).rem_euclid(d));
        for y in land_y.saturating_sub(2).max(1)..=land_y + 3 {
            let cmd = json!({"colony": {"op": "designate", "kind": "dump", "box": {"x": [x0, dump_n], "y": [y, y], "z": [dz0, dump_n]}, "layer": "slice", "face": [0, 1, 0], "instant": true}});
            let (reply, _) = edit(&cmd);
            dumps.push(json!({"cmd": cmd, "reply": reply}));
        }
    }
    let z0 = (i64::from(zc) - 2).rem_euclid(d);
    let dig = json!({"colony": {"op": "designate", "kind": "dig", "box": {"x": [w - 2, 4], "y": [corner_y, corner_y], "z": [z0, 4]}, "layer": "top", "face": [0, 1, 0], "instant": true}});
    let (dug, dig_ms) = edit(&dig);
    let ids: Vec<u64> = dug["ids"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
    println!("{}", json!({"event": "landed", "tick": session.status().tick, "spawn": spawn, "spawn_reply": landed, "spawn_ms": land_ms,
                          "dumps": dumps, "dig": dig, "dig_reply": dug, "dig_ms": dig_ms, "pid": std::process::id()}));
    let start_tick = session.status().tick;
    session.command(Command::SetSpeed(speed));
    session.command(Command::Resume);
    let t0 = Instant::now();
    let (mut last_t, mut last_tick, mut last_stages) = (t0, start_tick, session.loop_stages());
    let (mut q_n, mut q_ns, mut q_max, mut q_err) = (0u64, 0f64, 0f64, 0u64);
    let mut done_at: Option<u64> = None;
    let mut last_rows = Vec::new();
    loop {
        let e = Instant::now();
        match session.query("colony", &Value::Null) {
            Ok(colony) => {
                last_rows = rows(&colony, &ids);
                let all_done = !ids.is_empty() && last_rows.len() == ids.len() && last_rows.iter().all(|r| r["status"] == "done");
                if all_done && done_at.is_none() {
                    let tick = session.status().tick;
                    done_at = Some(tick);
                    println!("{}", json!({"event": "dig_done", "tick": tick, "after_ticks": tick - start_tick, "after_s": t0.elapsed().as_secs_f64()}));
                }
            }
            Err(_) => q_err += 1,
        }
        let q = e.elapsed().as_nanos() as f64;
        q_n += 1;
        q_ns += q;
        q_max = q_max.max(q);
        let _ = session.take_view();
        let _ = session.take_events();
        let _ = session.take_notices();
        let now = Instant::now();
        if now - last_t >= every {
            let st = session.status();
            let stages = session.loop_stages();
            let dt = st.tick.saturating_sub(last_tick);
            let mut total = Map::new();
            let mut per_tick = Map::new();
            for s in LoopStage::ALL {
                let ns = stages.get(s).saturating_sub(last_stages.get(s)) as f64;
                total.insert(s.name().into(), ms(ns));
                per_tick.insert(s.name().into(), ms(ns / dt.max(1) as f64));
            }
            println!(
                "{}",
                json!({"t_s": (now - t0).as_secs_f64(), "wall_s": (now - last_t).as_secs_f64(), "tick": st.tick, "ticks": dt,
                       "stages_ms": total, "per_tick_ms": per_tick,
                       "query": {"n": q_n, "mean_ms": ms(q_ns / q_n.max(1) as f64), "max_ms": ms(q_max), "errors": q_err},
                       "status": {"step_ms": st.step_ms, "feed_ms": st.feed_ms, "feed_updates": st.feed_updates, "vitals_ms": st.vitals_ms, "saving": st.saving},
                       "dig": last_rows})
            );
            (last_t, last_tick, last_stages) = (now, st.tick, stages);
            (q_n, q_ns, q_max, q_err) = (0, 0.0, 0.0, 0);
            if st.tick.saturating_sub(start_tick) >= ticks {
                break;
            }
        }
        if t0.elapsed().as_secs_f64() > wall_s {
            println!("{}", json!({"event": "wall_cap", "tick": session.status().tick}));
            break;
        }
        std::thread::sleep(poll.saturating_sub(e.elapsed()));
    }
    let st = session.status();
    println!("{}", json!({"event": "end", "tick": st.tick, "ticks": st.tick - start_tick, "dig_done_tick": done_at, "ticks_s": t0.elapsed().as_secs_f64()}));
    session.stopper().shutdown();
    Ok(())
}
