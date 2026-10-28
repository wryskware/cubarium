//! **LS-RESUME's probe**: load a save, step it, and trace one lineage's bodies (default loftstrider)
//! (state, steer, intent, latches, still reason, speed). Headless; readouts only.
//!
//! `ls_resume_probe load=DIR SECONDS stage=DIR [lineage=NAME] [win=S] [every=S] [threads=N] [dump=1]
//! [cols=X0,X1,Z0,Z1]`: `win=` runs the staged liveness verdict over back-to-back windows of
//! that many seconds (the census runs it once, over the first `check_min` after a start);
//! `cols=` prints each voxel column's solid runs in that box.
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
    let seconds: u64 = pos.first().ok_or("SECONDS")?.parse().map_err(|e| format!("{e}"))?;
    let lineage = get("lineage=").unwrap_or("loftstrider");
    let who = Founder::ALL.into_iter().find(|f| f.name() == lineage).ok_or("lineage=")?;
    let s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    if get("dump=").is_some() {
        for a in s.fauna.view().animals.iter().filter(|a| a.founder == Some(who)) {
            eprintln!("LOADED {a:#?}");
        }
    }
    if let Some(b) = get("cols=") {
        // cols=X0,X1,Z0,Z1 (voxels): each column's solid runs and the material just above its top.
        let b: Vec<i64> = b.split(',').filter_map(|v| v.parse().ok()).collect();
        let v = s.world.view();
        let h = s.world.config().height;
        for z in b[2]..=b[3] {
            for x in b[0]..=b[1] {
                let mut runs = Vec::new();
                let mut y = 0;
                while y < h {
                    if v.is_solid(x, y, z as u32) {
                        let y0 = y;
                        while y < h && v.is_solid(x, y, z as u32) { y += 1; }
                        runs.push(format!("{y0}-{}", y - 1));
                    } else { y += 1; }
                }
                let top = runs.last().and_then(|r| r.split('-').nth(1)).and_then(|t| t.parse::<u32>().ok()).unwrap_or(0);
                eprintln!("COL x {x} z {z} solid {} above {:?}/{:?}", runs.join(","), v.material_at(x, top + 1, z as u32), v.material_at(x, top + 2, z as u32));
            }
        }
    }
    if get("motor=").is_some() {
        // motor=1: each traced body's held actions, geometry and the motor's verdict on a
        // quarter-radius sub-step along 16 headings (`motor_probe`: step ok, pose clear).
        let v = s.world.view();
        for a in s.fauna.view().animals.iter().filter(|a| a.founder == Some(who)) {
            let phys = s.fauna.config().founder(who);
            let g = phys.body_at(a.body);
            let lim = phys.step_limits(v.config.voxel_m);
            let r = g.footprint_radius();
            eprintln!(
                "MOTOR id {} held {:?} fb {:?} site {:?} body {:.3} r {:.3} headroom {} height {:.3} lim {:?} retract {} hunk {} pose ({:.3},{:.3}) heading {:.3}",
                a.id, a.founder_state.held, a.founder_state.feedback, a.site, a.body, r, g.headroom_voxels(v.config.voxel_m), g.height_m, lim,
                a.mobility.retract_ticks, a.hunkered, a.pose.x, a.pose.z, a.pose.heading_rad
            );
            let mut line = String::new();
            for k in 0..16 {
                let h = k as f64 * std::f64::consts::TAU / 16.0;
                let (ok, clear) = cubarium_voxel_fauna::motor_probe(&v, a.pose.x, a.pose.z, (h.sin(), h.cos()), a.site.y, r / 4.0, &g, phys.wade_depth_m(&g), lim);
                line.push_str(&format!(" {k}:{}{}", if ok { "ok" } else { "NO" }, if clear { "" } else { "*" }));
            }
            eprintln!("MOTOR id {} headings{line}", a.id);
        }
    }
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    let hz = u64::from(TICK_HZ);
    let win: u64 = get("win=").unwrap_or("120").parse().map_err(|e| format!("{e}"))?;
    let every: u64 = get("every=").unwrap_or("1").parse().map_err(|e| format!("{e}"))?;
    let out = std::path::PathBuf::from(get("stage=").ok_or("stage= required")?);
    let cfg = StageConfig::from_args(&[format!("run={}", out.join("ls_probe_stage").display()), "check_min=3".into()])?.ok_or("cfg")?;
    let mut window = Window::open(&sim);
    let bites = |sim: &Sim| -> u64 { sim.fauna().view().ledger.bites_by_founder_food[who.index()].iter().sum() };
    let mut b0 = bites(&sim);
    for n in 1..=seconds * hz {
        sim.step();
        window.watch(&sim);
        if n % (win * hz) == 0 {
            let v = window.verdict(&sim, &cfg);
            let ls = |t: &str| t.split("; ").filter(|x| x.contains(lineage)).collect::<Vec<_>>().join("; ");
            // SEED1-STUCK's census column (`pressed_stuck_<lineage>`, a sim minute pressed and still).
            let stuck = sim.fauna().stuck_by_founder(60.0)[who.index()];
            println!("WINDOW to t {} bites {} stuck {stuck} verdict {}", n / hz, bites(&sim) - b0, match &v { Ok(t) => format!("ok: {}", ls(t)), Err(t) => format!("FAILED: {}", ls(t)) });
            window = Window::open(&sim);
            b0 = bites(&sim);
        }
        if get("den=").is_some() && n == seconds * hz {
            // den=1: DEN-REACH's readouts at the end (the route graph is built by then).
            let fauna = sim.fauna();
            for c in cubarium_voxel_fauna::den_reach_census(fauna, &sim.world().view()) {
                eprintln!("DENCENSUS {c:?}");
            }
            for line in cubarium_voxel_fauna::den_reach_components(fauna, &sim.world().view()) {
                eprintln!("DENCOMP {line}");
            }
        }
        if n % (every * hz) != 0 && n > 3 {
            continue;
        }
        {
            let fauna = sim.fauna();
            for a in fauna.view().animals.iter().filter(|a| a.founder == Some(who)) {
                println!(
                    "t {:.2} ctl {} pack {:?} age {} id {} state {:?} steer {:?} intent {} subj {:?} eat {} emerg {} still {} speed {:.3} mob {:?} reason {} rest {} bout {:?} hunk {} yield {} pose ({:.2},{:.2},{:.2}) hdg {:.3} held {:?} fb_att {:.4} fb_del {:.4}",
                    n as f64 / hz as f64,
                    fauna.has_controller(a.id),
                    a.pack,
                    a.age_ticks,
                    a.id,
                    a.state,
                    fauna.steer_of(a.id),
                    cubarium_voxel_fauna::intent::menu_of(who).name(usize::from(a.intent.held)),
                    a.intent.subject,
                    a.eating,
                    a.emergency,
                    a.still_ticks,
                    a.speed_m_s,
                    a.mobility.mode,
                    still_reason(fauna, a).unwrap_or("-"),
                    a.rest.is_some(),
                    a.bout,
                    a.hunkered,
                    a.yielding,
                    a.pose.x,
                    a.pose.y_m,
                    a.pose.z,
                    a.pose.heading_rad,
                    a.founder_state.held,
                    a.founder_state.feedback.attempted_equivalent,
                    a.founder_state.feedback.delivered_equivalent,
                );
            }
        }
    }
    Ok(())
}
