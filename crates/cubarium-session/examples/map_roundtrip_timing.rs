//! **A map made in the Map Editor, saved, listed, loaded and founded through New world on a
//! saved map**, through the public [`Session`] calls the Godot binding makes (`map_generate`,
//! `map_save`, `map_list`, `map_load`, `found_map_into`), timing each step and printing the
//! process's resident memory and its peak. With `run_s`, the founded world then runs at `speed`
//! for that many wall seconds and the loop's step time per tick is printed. Development
//! measurement only; exits non-zero when a step fails.
//!
//! ```text
//! map_roundtrip_timing ROOT [size=w512] [preset=terrain-stack] [seed=1]
//!     [config=config/desktop/terrarium.toml] [run_s=0] [speed=64] [threads=0]
//! ```
//! `ROOT` is a scratch directory: the map goes to `ROOT/maps/<preset>`, the world's home to
//! `ROOT/saves/<preset> world`. `config` is the ecology New world founds a saved map with.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use cubarium_session::{LoopStage, Reply, Session, SessionOptions, SimParams, WorldSpec};
use serde_json::{Value, json};

fn proc_mb(field: &str) -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with(field))
                .and_then(|l| l.split_whitespace().nth(1).and_then(|k| k.parse::<f64>().ok()))
        })
        .map_or(0.0, |kb| kb / 1024.0)
}

fn mem() -> String {
    format!("rss {:.0} MB, peak {:.0} MB", proc_mb("VmRSS:"), proc_mb("VmHWM:"))
}

/// Take ticket's reply, waiting up to `bound`.
fn reply(s: &Session, ticket: u64, bound: Duration) -> Result<Value, String> {
    let end = Instant::now() + bound;
    loop {
        match s.take_reply(ticket) {
            Reply::Pending if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            Reply::Pending => return Err("timed out".into()),
            Reply::Ready(r) => return r,
            Reply::Lost(why) => return Err(format!("lost: {}", why.name())),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let root = PathBuf::from(args.first().expect("map_roundtrip_timing ROOT [size=] [preset=] [seed=] ..."));
    let arg = |name: &str| args.iter().find_map(|a| a.strip_prefix(&format!("{name}=")).map(str::to_string));
    let size = arg("size").unwrap_or_else(|| "w512".into());
    let preset = arg("preset").unwrap_or_else(|| "terrain-stack".into());
    let seed: u64 = arg("seed").and_then(|v| v.parse().ok()).unwrap_or(1);
    let threads: usize = arg("threads").and_then(|v| v.parse().ok()).unwrap_or(0);
    let config = arg("config").unwrap_or_else(|| "config/desktop/terrarium.toml".into());
    let config = std::fs::canonicalize(&config).expect("the ecology config exists");
    let maps = root.join("maps");
    let dir = maps.join(&preset);
    let home = root.join("saves").join(format!("{preset} world"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&maps).unwrap();
    std::fs::create_dir_all(root.join("saves")).unwrap();
    let session = Session::new(SessionOptions {
        exec: SimParams { threads, ..SimParams::default() },
        feed: false,
        ..SessionOptions::default()
    });
    let fail = |what: &str, e: String| -> ! {
        println!("FAIL {what}: {e}");
        std::process::exit(1)
    };
    println!("start: {}", mem());

    let t = Instant::now();
    let made = reply(&session, session.map_generate(&json!({"size": size, "preset": preset, "seed": seed})),
        Duration::from_secs(1800)).unwrap_or_else(|e| fail("map_generate", e));
    let map = &made["map"];
    println!("generate {size}/{preset} seed {seed}: {:.2} s, {}x{}x{} {}, {}", t.elapsed().as_secs_f64(),
        map["width"], map["height"], map["depth"], map["topology"], mem());

    let t = Instant::now();
    let saved = reply(&session, session.map_save(&dir, "Stacked specimen", b"no thumbnail"), Duration::from_secs(600))
        .unwrap_or_else(|e| fail("map_save", e));
    let bytes: u64 = std::fs::read_dir(&dir).map(|d| d.flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum())
        .unwrap_or(0);
    println!("save: {:.2} s, {:.1} MB on disk, info {}", t.elapsed().as_secs_f64(), bytes as f64 / 1e6, saved["info"]);

    let rows = session.map_list(&maps);
    let listed = rows.iter().any(|r| r["dir"].as_str() == Some(&dir.to_string_lossy()));
    println!("list: {} rows, this map listed {listed}", rows.len());
    if !listed {
        fail("map_list", format!("{rows:?}"));
    }

    let t = Instant::now();
    let loaded = reply(&session, session.map_load(&dir), Duration::from_secs(600)).unwrap_or_else(|e| fail("map_load", e));
    println!("load: {:.2} s, map {}, {}", t.elapsed().as_secs_f64(), loaded["map"], mem());

    let t = Instant::now();
    let generation = session.status().generation;
    let spec = WorldSpec { config: Some(config), ..WorldSpec::default() };
    session.found_map_into(&dir, &spec, Some(home.clone())).unwrap_or_else(|e| fail("found_map_into", e));
    let mut phase = String::new();
    let info = loop {
        let f = session.founding();
        if f.phase != phase {
            println!("  {:7.2} s  {}", t.elapsed().as_secs_f64(), f.phase);
            phase = f.phase.clone();
        }
        if f.state != "founding" {
            break f;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    println!("found on the saved map {}: {:.2} s, label {:?}, error {:?}, {}", info.state, t.elapsed().as_secs_f64(),
        info.label, info.error, mem());
    if info.state != "done" {
        fail("founding", format!("{info:?}"));
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    while !(session.status().running && session.status().generation > generation) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    let st = session.status();
    println!("running {}, paused {} (generation {} -> {}), home {:?}",
        st.running, st.paused, generation, st.generation, session.home());
    if !st.running || st.generation <= generation {
        fail("install", format!("{st:?}"));
    }

    let run_s: f64 = arg("run_s").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    if run_s > 0.0 {
        let speed: f64 = arg("speed").and_then(|v| v.parse().ok()).unwrap_or(64.0);
        // Generate/Load installed a paused editor world in this same session. Installing
        // gameplay preserves that pause; the app's on_founded resumes explicitly too.
        session.command(Command::Resume);
        session.command(Command::SetSpeed(speed));
        let (tick0, stages0, t2) = (session.status().tick, session.loop_stages(), Instant::now());
        while t2.elapsed().as_secs_f64() < run_s {
            std::thread::sleep(Duration::from_millis(50));
            let _ = session.take_events();
            let _ = session.take_notices();
        }
        let (st, stages) = (session.status(), session.loop_stages());
        let ticks = st.tick.saturating_sub(tick0).max(1) as f64;
        let per = |s: LoopStage| stages.get(s).saturating_sub(stages0.get(s)) as f64 / 1e6 / ticks;
        println!("ran {:.1} s at speed {speed}: {} ticks, step {:.2} ms/tick, loop total {:.2} ms/tick; {}",
            t2.elapsed().as_secs_f64(), st.tick - tick0, per(LoopStage::Step),
            LoopStage::ALL.into_iter().map(per).sum::<f64>(), mem());
        if st.paused || st.tick <= tick0 {
            fail("advance", format!("the founded world did not advance unpaused: {st:?}"));
        }
    }
    drop(session);
    println!("OK");
}
