//! **BW-YOUNG-STARVE's probe**: load a save, apply `set=` lines over its own configs, step
//! it, and trace the bellwings: every body's starvation (the tick its id leaves while the
//! lineage's starved count rises), and for the named `ids=` every 10 s their body, reserve,
//! cap, the hunger the controller reads, stomach, latches, state, steer, intent and the
//! stomach organic each gained since the last row. Headless; readouts only.
//!
//! `bw_young_probe load=DIR MINUTES OUT [ids=1,2] [set=PATH=VALUE ...] [threads=N] [save=DIR] [trace=ID]`
//!
//! `trace=ID [trace_ticks=N]` prints that body's stocks every tick for its first N ticks.
//! `save=DIR` writes the world at the end, so a long trace runs as short segments.
//!
//! Writes `OUT/ids.csv`, `OUT/minutes.csv` (per minute: bellwings, under birth_body,
//! emergency, eating, starved so far), `OUT/starved.csv` (id, minute, last body, last
//! reserve, its gains over the run, age h) and `OUT/DONE`.
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{Departure, Founder, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let minutes: u64 = pos.first().ok_or("MINUTES")?.parse().map_err(|e| format!("{e}"))?;
    let out = Path::new(pos.get(1).ok_or("OUT")?.as_str());
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let ids: Vec<u64> = get("ids=").map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
    let trace: Option<u64> = get("trace=").and_then(|v| v.parse().ok());
    let trace_ticks: u64 = get("trace_ticks=").and_then(|v| v.parse().ok()).unwrap_or(100);
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    let start_min = s.minute;
    let (world, mut flora, mut fauna) = (s.world, s.flora, s.fauna);
    {
        let bw = fauna.config().founder(Founder::Bellwing);
        eprintln!(
            "saved bellwing: floor {} exponent {} birth_body {} body_max {} reserve_cap {}",
            bw.core.growth_reserve_floor, bw.gut.mass_exponent, bw.core.birth_body, bw.core.body_max, bw.core.reserve_cap
        );
    }
    if !sets.is_empty() {
        let loaded = cubarium_voxel_sim::params::Params::over_loaded(world.config().clone(), flora.config(), fauna.config().clone(), &sets)?;
        flora.replace_config(loaded.flora.clone())?;
        fauna.replace_config(loaded.params.fauna.clone())?;
    }
    {
        let bw = fauna.config().founder(Founder::Bellwing);
        eprintln!("run bellwing: floor {} exponent {}", bw.core.growth_reserve_floor, bw.gut.mass_exponent);
    }
    eprintln!("world {}x{}x{} voxels of {} m", world.config().width, world.config().height, world.config().depth, world.config().voxel_m);
    let mut sim = Sim::ambient(world, flora, fauna, SimConfig::experiment());
    let hz = u64::from(TICK_HZ);
    let per_min = 60 * hz;
    let mut idf = std::fs::File::create(out.join("ids.csv")).map_err(|e| e.to_string())?;
    writeln!(idf, "minute,id,body,size,reserve,cap,fullness,hunger,stomach,eating,emergency,state,steer,intent,rest,mode,y_m,gained,age_h").map_err(|e| e.to_string())?;
    let mut mf = std::fs::File::create(out.join("minutes.csv")).map_err(|e| e.to_string())?;
    writeln!(mf, "minute,bellwings,young,emergency,eating,starved,trapped,size_mean").map_err(|e| e.to_string())?;
    let mut sf = std::fs::File::create(out.join("starved.csv")).map_err(|e| e.to_string())?;
    writeln!(sf, "id,minute,body,size,reserve,gained_total,age_h").map_err(|e| e.to_string())?;
    let starved_of = |sim: &Sim| sim.fauna().view().ledger.departed_founder(Founder::Bellwing, Departure::Starved);
    let base_starved = starved_of(&sim);
    // Per bellwing: last body, reserve, stomach organic, total gain, gain since the last row, age.
    let mut last: BTreeMap<u64, (f64, f64, f64, f64, f64, u64)> = BTreeMap::new();
    let mut starved_ids = 0u64;
    // Per bellwing, this minute: Perched->Fly flips, its pose at the minute's start, last mode.
    let mut flips: BTreeMap<u64, (u32, (f64, f64), bool)> = BTreeMap::new();
    let mut tf = std::fs::File::create(out.join("trapped.csv")).map_err(|e| e.to_string())?;
    writeln!(tf, "minute,id,size,flips,moved_m,reserve,eating").map_err(|e| e.to_string())?;
    for i in 0..minutes * per_min {
        let before = starved_of(&sim);
        sim.step();
        let n = i + 1;
        let fauna = sim.fauna();
        let v = fauna.view();
        let minute = start_min as f64 + n as f64 / per_min as f64;
        let now = starved_of(&sim);
        let mut seen: Vec<u64> = Vec::new();
        for a in v.animals.iter().filter(|a| a.founder == Some(Founder::Bellwing)) {
            seen.push(a.id);
            let s_now = a.stomach.organic();
            let e = last.entry(a.id).or_insert((a.body, a.reserve, s_now, 0.0, 0.0, a.age_ticks));
            if s_now > e.2 {
                e.3 += s_now - e.2;
                e.4 += s_now - e.2;
            }
            *e = (a.body, a.reserve, s_now, e.3, e.4, a.age_ticks);
            let perched = a.mobility.mode == cubarium_voxel_fauna::MobilityMode::Perched;
            let f = flips.entry(a.id).or_insert((0, (a.pose.x, a.pose.z), perched));
            if f.2 && !perched {
                f.0 += 1;
            }
            f.2 = perched;
        }
        if let Some(t) = trace {
            if n <= trace_ticks {
                if let Some(a) = v.animals.iter().find(|a| a.id == t) {
                    eprintln!(
                        "TICK {n} body {:.8} reserve {:.8} fuel {:.8} mineral {:.8} n_pool {:.8} stomach {:.8} wound {:.4} brood {:.8} escrow {} state {:?} mode {:?} eating {}",
                        a.body, a.reserve, a.fuel, a.mineral, a.n_pool, a.stomach.organic(), a.wound, a.reproduction.brood,
                        a.reproduction.escrow.is_some(), a.state, a.mobility.mode, u8::from(a.eating)
                    );
                    eprintln!(
                        "POSE {n} x {:.4} y {:.4} z {:.4} speed {:.3} held {:?} steer {:?} perch {:?} lift {:?} heading {:.4} site {:?}",
                        a.pose.x, a.pose.y_m, a.pose.z, a.speed_m_s, a.founder_state.held, fauna.steer_of(a.id), a.mobility.perch, a.founder_state.lift,
                        a.pose.heading_rad, a.site
                    );
                    // The stands on a stand perch's site, each foliage layer's index, cell and stock.
                    if let Some(cubarium_voxel_fauna::Perch { anchor: cubarium_voxel_fauna::PerchAnchor::Stand { site, .. }, .. }) = a.mobility.perch {
                        let fv = sim.flora().view();
                        for s in fv.stands_on(site) {
                            let layers: Vec<String> = fv
                                .profile_layers(s)
                                .iter()
                                .filter_map(|l| l.foliage_index.map(|f| format!("f{f}@{}:{:.5}", l.cell, l.stock)))
                                .collect();
                            eprintln!("STAND {n} heading {:.4} {:?} {:?} {}", a.pose.heading_rad, s.species, s.place, layers.join(" "));
                        }
                    }
                }
            }
        }
        if now > before {
            let gone: Vec<u64> = last.keys().copied().filter(|k| seen.binary_search(k).is_err()).collect();
            for k in gone {
                let (b, r, _, g, _, age) = last[&k];
                let bmax = fauna.config().founder(Founder::Bellwing).core.body_max;
                // Only a body near its body_min starved; the rest left another way.
                if b < 1.2 * fauna.config().founder(Founder::Bellwing).core.body_min {
                    starved_ids += 1;
                    writeln!(sf, "{k},{minute:.2},{b:.6},{:.3},{r:.6},{g:.6},{:.2}", b / bmax, age as f64 / (3600.0 * hz as f64))
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        last.retain(|k, _| seen.binary_search(k).is_ok());
        if n % (10 * hz) == 0 {
            let phys = fauna.config().founder(Founder::Bellwing);
            let sc = phys.core;
            for a in v.animals.iter().filter(|a| ids.contains(&a.id)) {
                let cap = sc.reserve_of(a.body);
                let mut held = a.reproduction.brood_held(a.reserve);
                if a.body < sc.birth_body && a.body < sc.body_max {
                    held = held.max(sc.growth_reserve_floor.clamp(0.0, 1.0) * cap);
                }
                let hunger = if cap > 0.0 { (1.0 - (a.reserve - held.min(a.reserve)) / cap).clamp(0.0, 1.0) } else { 0.0 };
                let e = last.get_mut(&a.id).expect("tracked");
                let gained = e.4;
                e.4 = 0.0;
                let menu = cubarium_voxel_fauna::intent::menu_of(Founder::Bellwing);
                writeln!(
                    idf,
                    "{minute:.3},{},{:.6},{:.3},{:.6},{:.6},{:.3},{:.3},{:.6},{},{},{:?},{:?},{},{},{:?},{:.2},{:.6},{:.2}",
                    a.id,
                    a.body,
                    a.body / sc.body_max,
                    a.reserve,
                    cap,
                    if cap > 0.0 { a.reserve / cap } else { 0.0 },
                    hunger,
                    a.stomach.organic(),
                    u8::from(a.eating),
                    u8::from(a.emergency),
                    a.state,
                    fauna.steer_of(a.id),
                    menu.name(usize::from(a.intent.held)),
                    u8::from(a.rest.is_some()),
                    a.mobility.mode,
                    a.pose.y_m,
                    gained,
                    a.age_ticks as f64 / (3600.0 * hz as f64),
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if n % per_min == 0 {
            let bmax = fauna.config().founder(Founder::Bellwing).core.body_max;
            let mut trapped = 0;
            for a in v.animals.iter().filter(|a| a.founder == Some(Founder::Bellwing)) {
                if let Some(f) = flips.get(&a.id) {
                    let moved = ((a.pose.x - f.1.0).powi(2) + (a.pose.z - f.1.1).powi(2)).sqrt();
                    // A loop of paid takeoffs in place: many flips, no ground covered.
                    if f.0 >= 20 && moved < 0.5 {
                        trapped += 1;
                        writeln!(tf, "{minute:.0},{},{:.3},{},{moved:.3},{:.6},{}", a.id, a.body / bmax, f.0, a.reserve, u8::from(a.eating)).map_err(|e| e.to_string())?;
                    }
                }
            }
            eprintln!("minute {minute:.0}: trapped {trapped}");
            let trapped: u32 = trapped;
            flips.clear();
            let sc = fauna.config().founder(Founder::Bellwing).core;
            let bw: Vec<_> = v.animals.iter().filter(|a| a.founder == Some(Founder::Bellwing)).collect();
            writeln!(
                mf,
                "{minute:.0},{},{},{},{},{},{trapped},{:.4}",
                bw.len(),
                bw.iter().filter(|a| a.body < sc.birth_body).count(),
                bw.iter().filter(|a| a.emergency).count(),
                bw.iter().filter(|a| a.eating).count(),
                now - base_starved,
                bw.iter().map(|a| a.body / sc.body_max).sum::<f64>() / bw.len().max(1) as f64
            )
            .map_err(|e| e.to_string())?;
        }
    }
    if let Some(dir) = get("save=") {
        let minute = start_min + minutes;
        cubarium_voxel_sim::saved::save(Path::new(dir), sim.world(), sim.flora(), sim.fauna(), minute)?;
    }
    let total = starved_of(&sim) - base_starved;
    std::fs::write(out.join("DONE"), format!("starved {total} (by id {starved_ids}) over {minutes} min from m{start_min}\n")).map_err(|e| e.to_string())?;
    eprintln!("starved {total} (by id {starved_ids}) over {minutes} min from m{start_min}");
    Ok(())
}
