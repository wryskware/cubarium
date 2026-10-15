//! **LJ-FROZEN's probe**: load a save, step it, and trace every lanternjaw once a second
//! (place, state, steer, hunt mode and patch, still reason, latches, intent, speed), time
//! every tick, and run the staged liveness window over the first `check=` minutes.
//! Headless; readouts only. Writes `OUT/lj.csv` (1 Hz trace), `OUT/ticks.csv` (ms per tick by
//! minute), `OUT/verdict.txt`, `OUT/DONE`; on stderr each lanternjaw's steer over the first
//! second, every 10 s the hunt ledger and each patrolling lanternjaw's prey tracks, and with
//! `box=X0,X1,Z0,Z1` (voxel columns) every body in that box once a second.
//!
//! `lj_frozen_probe load=DIR MINUTES OUT [threads=N] [water_every=N] [check=3] [box=..]`
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{Founder, TICK_HZ, still_reason};
use cubarium_voxel_sim::{
    Sim, SimConfig,
    staged::{StageConfig, Window},
};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let minutes: u64 = pos.first().ok_or("MINUTES")?.parse().map_err(|e| format!("{e}"))?;
    let out = Path::new(pos.get(1).ok_or("OUT")?.as_str());
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let check: u64 = get("check=").unwrap_or("3").parse().map_err(|e| format!("{e}"))?;
    let s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    let start_min = s.minute;
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    let hz = u64::from(TICK_HZ);
    let per_min = 60 * hz;
    let stage_dir = out.join("stage");
    let cfg = StageConfig::from_args(&[format!("run={}", stage_dir.display()), format!("check_min={check}")])?.ok_or("cfg")?;
    let mut window = Some(Window::open(&sim));
    let mut trace = std::fs::File::create(out.join("lj.csv")).map_err(|e| e.to_string())?;
    writeln!(
        trace,
        "t_s,id,x,y,z,hd,state,steer,hunt,patch_x,patch_z,reason,eating,emergency,still_ticks,speed,mobility,attached,body,age_h,intent,subject,rest,wound"
    )
    .map_err(|e| e.to_string())?;
    let mut times = std::fs::File::create(out.join("ticks.csv")).map_err(|e| e.to_string())?;
    writeln!(times, "minute,ms_mean,ms_max,ms_p99").map_err(|e| e.to_string())?;
    let mut ms: Vec<f64> = Vec::with_capacity(per_min as usize);
    for i in 0..minutes * per_min {
        let t0 = std::time::Instant::now();
        sim.step();
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
        if let Some(w) = window.as_mut() {
            w.watch(&sim);
        }
        let n = i + 1;
        if n <= hz {
            // The first second after the load, every tick: which lanternjaws have a steer yet.
            let fauna = sim.fauna();
            for a in fauna.view().animals.iter().filter(|a| a.founder == Some(Founder::Lanternjaw)) {
                eprintln!(
                    "tick {n} lj {} age%5 {} steer {:?} hunt {:?} reason {}",
                    a.id,
                    a.age_ticks % 5,
                    fauna.steer_of(a.id),
                    a.hunt.mode,
                    still_reason(fauna, a).unwrap_or("-")
                );
            }
        }
        if n % hz == 0
            && let Some(b) = get("box=")
        {
            let b: Vec<u32> = b.split(',').filter_map(|v| v.parse().ok()).collect();
            let fauna = sim.fauna();
            for a in fauna.view().animals.iter().filter(|a| a.site.x >= b[0] && a.site.x <= b[1] && a.site.z >= b[2] && a.site.z <= b[3]) {
                eprintln!(
                    "BOX t {} id {} {:?} site {:?} state {:?} steer {:?} attached {} mob {:?} speed {:.2}",
                    n / hz,
                    a.id,
                    a.founder,
                    a.site,
                    a.state,
                    fauna.steer_of(a.id),
                    a.attached.is_some(),
                    a.mobility.mode,
                    a.speed_m_s
                );
            }
        }
        if n % (10 * hz) == 1 {
            // What each patrolling lanternjaw senses: its prey tracks, and whether it takes them.
            let fauna = sim.fauna();
            let v = fauna.view();
            let l = v.ledger;
            eprintln!(
                "HUNT t {} ledger wait {} engaged {} fruitless {} patch_wait_s {} sight_m {}",
                v.tick / hz,
                l.hunt_wait_samples,
                l.hunt_engaged_samples,
                l.hunt_fruitless,
                fauna.config().hunt.patch_wait_s,
                fauna.config().hunt.sight_m
            );
            for a in v.animals.iter().filter(|a| a.founder == Some(Founder::Lanternjaw) && a.attached.is_none()) {
                let tracks = fauna.percept(a.id).map(|p| p.tracks().to_vec()).unwrap_or_default();
                for t in tracks.iter().filter(|t| t.class == cubarium_voxel_fauna::perception::class::PREY) {
                    let o = v.animal(t.id).copied();
                    let d = ((t.x - a.pose.x).powi(2) + (t.z - a.pose.z).powi(2)).sqrt();
                    eprintln!(
                        "TRACK t {} lj {} sees {} {:?} d {:.2} modes {} felt {:.3} prey {} accepts {} other_y {:.2} own_y {:.2} attached {}",
                        v.tick / hz,
                        a.id,
                        t.id,
                        o.and_then(|o| o.founder),
                        d,
                        t.modes,
                        t.felt,
                        o.is_some_and(|o| cubarium_voxel_fauna::is_prey_of(fauna.config(), a, &o)),
                        o.is_some_and(|o| cubarium_voxel_fauna::accepts(fauna.config(), a, &o, v.tick)),
                        o.map_or(0.0, |o| o.pose.y_m),
                        a.pose.y_m,
                        o.is_some_and(|o| o.attached.is_some()),
                    );
                }
            }
        }
        if n % hz == 0 {
            let fauna = sim.fauna();
            let v = fauna.view();
            let t = v.tick as f64 / hz as f64;
            for a in v.animals.iter().filter(|a| a.founder == Some(Founder::Lanternjaw)) {
                writeln!(
                    trace,
                    "{t:.0},{},{:.3},{:.3},{:.3},{:.0},{:?},{:?},{:?},{:.2},{:.2},{},{},{},{},{:.3},{:?},{},{:.4},{:.2},{},{:?},{},{:.2}",
                    a.id,
                    a.pose.x,
                    a.pose.y_m,
                    a.pose.z,
                    a.pose.heading_rad.to_degrees(),
                    a.state,
                    fauna.steer_of(a.id),
                    a.hunt.mode,
                    a.hunt.patch.0,
                    a.hunt.patch.1,
                    still_reason(fauna, a).unwrap_or("-"),
                    a.eating,
                    a.emergency,
                    a.still_ticks,
                    a.speed_m_s,
                    a.mobility.mode,
                    a.attached.is_some(),
                    a.body,
                    a.age_ticks as f64 / (3600.0 * hz as f64),
                    cubarium_voxel_fauna::intent::menu_of(Founder::Lanternjaw).name(usize::from(a.intent.held)),
                    a.intent.subject,
                    a.rest.is_some(),
                    a.wound,
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if n % per_min == 0 {
            let minute = start_min + n / per_min;
            let mut sorted = ms.clone();
            sorted.sort_by(f64::total_cmp);
            let mean = ms.iter().sum::<f64>() / ms.len() as f64;
            writeln!(times, "{minute},{mean:.2},{:.2},{:.2}", sorted[sorted.len() - 1], sorted[sorted.len() * 99 / 100]).map_err(|e| e.to_string())?;
            eprintln!("m{minute} ms/tick {mean:.2}");
            ms.clear();
            if minute == start_min + check
                && let Some(w) = window.take()
            {
                let verdict = w.verdict(&sim, &cfg);
                let line = match &verdict {
                    Ok(ok) => format!("check m{start_min}-{minute} ok: {ok}"),
                    Err(why) => format!("check m{start_min}-{minute} FAILED: {why}"),
                };
                eprintln!("{line}");
                std::fs::write(out.join("verdict.txt"), line + "\n").map_err(|e| e.to_string())?;
            }
        }
    }
    std::fs::write(out.join("DONE"), "done\n").map_err(|e| e.to_string())?;
    Ok(())
}
