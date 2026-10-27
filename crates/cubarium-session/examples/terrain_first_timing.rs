//! Wall time of terrain-first picking through a [`Session`], as the app does it: draw
//! `count` terrain candidates in parallel, then found the first ready one, printing each
//! candidate's time, every founding stage's start, the total, and the process's resident
//! memory before and after (and its peak). With `run_s`, the founded world then runs at
//! `speed` for that many wall seconds and the loop's step time per tick is printed.
//! `size` and `terrain` are the picker's spec fields over the config (the stacked square:
//! `config/desktop/terrarium-512.toml size=512,256,512 terrain=terrain-stack`).
//! Development measurement only.
//!
//! `terrain_first_timing CONFIG [count=4] [seed=N] [threads=0] [tries=3] [water=M]
//!     [size=W,H,D] [terrain=NAME] [run_s=0] [speed=64]`

use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use cubarium_session::{LoopStage, Session, SessionOptions, SimParams, WorldSpec};

fn rss_mb() -> f64 {
    proc_mb("VmRSS:")
}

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

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = args.first().expect("terrain_first_timing CONFIG [count=] [seed=] [threads=] [tries=]").clone();
    let arg = |name: &str| args.iter().find_map(|a| a.strip_prefix(&format!("{name}=")).map(str::to_string));
    let count: usize = arg("count").and_then(|v| v.parse().ok()).unwrap_or(4);
    let seed: Option<u64> = arg("seed").and_then(|v| v.parse().ok());
    let threads: usize = arg("threads").and_then(|v| v.parse().ok()).unwrap_or(0);
    let tries: usize = arg("tries").and_then(|v| v.parse().ok()).unwrap_or(3);
    let water: Option<f64> = arg("water").and_then(|v| v.parse().ok());
    let session = Session::new(SessionOptions {
        exec: SimParams { threads, ..SimParams::default() },
        feed: false,
        placement_tries: tries,
        ..SessionOptions::default()
    });
    let size = arg("size").map(|s| {
        let v: Vec<u32> = s.split(',').map(|x| x.parse().expect("size=W,H,D")).collect();
        [v[0], v[1], v[2]]
    });
    let spec = WorldSpec {
        config: Some(config.into()),
        seed,
        water_level_m: water,
        size,
        terrain: arg("terrain"),
        ..WorldSpec::default()
    };
    println!("rss at start {:.0} MB", rss_mb());
    let t0 = Instant::now();
    session.generate_candidates(&spec, count).expect("the spec parses");
    let mut done = vec![None; count];
    loop {
        let infos = session.candidates();
        for c in &infos {
            if c.state != "generating" && done[c.index].is_none() {
                done[c.index] = Some(t0.elapsed().as_secs_f64());
                println!(
                    "candidate {} {} at {:.2} s: seed {:?}, feasible {:?}, terrain {:?}{}{}",
                    c.index,
                    c.state,
                    t0.elapsed().as_secs_f64(),
                    c.seed,
                    c.feasible,
                    c.terrain,
                    c.error.as_deref().map(|e| format!(", error: {e}")).unwrap_or_default(),
                    if c.notes.is_empty() { String::new() } else { format!(", notes: {:?}", c.notes) },
                );
            }
        }
        if done.iter().all(Option::is_some) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let generated = t0.elapsed().as_secs_f64();
    println!("{count} candidates in {generated:.2} s; rss {:.0} MB", rss_mb());
    let Some(pick) = session.candidates().iter().find(|c| c.state == "ready").map(|c| c.index) else {
        println!("no candidate ready");
        return;
    };
    let terrain_before = session.candidates()[pick].terrain.clone();
    let t1 = Instant::now();
    session.promote(pick).expect("founding starts");
    let mut phase = String::new();
    let mut attempt = 0;
    let info = loop {
        let f = session.founding();
        if f.attempt != attempt || f.phase != phase {
            println!(
                "  {:7.2} s  try {}/{}  {}  (progress {:.2})",
                t1.elapsed().as_secs_f64(),
                f.attempt,
                f.attempts,
                f.phase,
                f.progress
            );
            attempt = f.attempt;
            phase = f.phase.clone();
        }
        if f.state != "founding" {
            break f;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let founded = t1.elapsed().as_secs_f64();
    println!(
        "founding {}: {founded:.2} s, label {:?}, error {:?}; terrain {:?} -> {:?}",
        info.state, info.label, info.error, terrain_before, info.terrain
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    while !session.status().running && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    println!(
        "running {}; rss {:.0} MB, peak {:.0} MB; total {:.2} s",
        session.status().running,
        rss_mb(),
        proc_mb("VmHWM:"),
        t0.elapsed().as_secs_f64()
    );
    let run_s: f64 = arg("run_s").and_then(|v| v.parse().ok()).unwrap_or(0.0);
    if run_s > 0.0 && session.status().running {
        let speed: f64 = arg("speed").and_then(|v| v.parse().ok()).unwrap_or(64.0);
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
        println!(
            "ran {:.1} s at speed {speed}: {} ticks, step {:.2} ms/tick, loop total {:.2} ms/tick; rss {:.0} MB, peak {:.0} MB",
            t2.elapsed().as_secs_f64(),
            st.tick - tick0,
            per(LoopStage::Step),
            LoopStage::ALL.into_iter().map(per).sum::<f64>(),
            rss_mb(),
            proc_mb("VmHWM:")
        );
    }
    drop(session);
    println!("rss after the session drops {:.0} MB", rss_mb());
}
