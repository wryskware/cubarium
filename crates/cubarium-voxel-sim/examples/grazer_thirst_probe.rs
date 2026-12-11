//! **GRAZER-THIRST's probe**: load a save, step it, and trace every frondgrazer's thirst and
//! its way to water. Headless; readouts only.
//!
//! `grazer_thirst_probe load=DIR MINUTES OUT [sample_s=10]`
//!
//! Writes `OUT/trace.csv` (each grazer every `sample_s` simulated seconds: thirst days, the
//! drinking latch, state, steer, site, the drinking field's distance at its face or why there
//! is none, its walking component and whether that component holds a bank, the straight-line
//! distance to the nearest bank) and `OUT/field.txt` (the frondgrazer's drinking field each
//! minute: nodes, banks, reached nodes, components with and without a bank).
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{Founder, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let minutes: f64 = pos.first().ok_or("MINUTES")?.parse().map_err(|e| format!("{e}"))?;
    let out = Path::new(pos.get(1).ok_or("OUT")?.as_str());
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let sample_s: u64 = get("sample_s=").unwrap_or("10").parse().map_err(|e| format!("{e}"))?;
    let s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    let start_min = s.minute;
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    let hz = u64::from(TICK_HZ);
    let f = Founder::Browser;
    {
        let cfg = sim.fauna().config();
        let phys = cfg.founder(f);
        let adult = phys.adult_body();
        eprintln!(
            "start minute {start_min}; voxel_m {}; frondgrazer need {} m3/day body_max {}; wild_thirst {:?}; wade {} min_drink_depth {} drink_days_per_s {}",
            sim.world().config().voxel_m, phys.water_need_m3_per_day, phys.core.body_max, cfg.wild_thirst,
            phys.wade_depth_m(&adult), cfg.maps.min_drink_depth_m, phys.drink_days_per_s
        );
    }
    let mut trace = std::fs::File::create(out.join("trace.csv")).map_err(|e| e.to_string())?;
    let mut fieldf = std::fs::File::create(out.join("field.txt")).map_err(|e| e.to_string())?;
    writeln!(
        trace,
        "t_s,day_phase,daylight,id,dependent,body,thirst_days,drinking,state,rest,steer,goal,intent,x,y,z,mode,water_m,field,comp_n,comp_banks,bank_xz_m,bank_y,alert,emergency,speed,group,hunkered,v_fleeing,since_close_s,vh_d,vh_n5,vh_state,vh_steer,vh_id,threats,riders_on_me"
    )
    .map_err(|e| e.to_string())?;
    let total = (minutes * 60.0 * hz as f64).round() as u64;
    // The banks (distance-0 faces) and per component the bank count, refreshed each minute.
    let mut banks: Vec<cubarium_voxel_flora::Site> = Vec::new();
    let mut comp_banks: BTreeMap<String, usize> = BTreeMap::new();
    for n in 0..=total {
        if n > 0 {
            sim.step();
        }
        let fauna = sim.fauna();
        let wv = sim.world().view();
        let vm = wv.config.voxel_m;
        let ring = wv.config.wrap_m();
        if n % (60 * hz) == 0 || banks.is_empty() {
            if let Some(field) = fauna.drinking_field(f) {
                let g = field.graph();
                banks.clear();
                comp_banks.clear();
                let mut reached = 0usize;
                let mut comp_nodes: BTreeMap<String, (usize, usize)> = BTreeMap::new();
                for (i, face) in g.faces.iter().enumerate() {
                    if !g.is_node(i) {
                        continue;
                    }
                    let c = format!("{:?}", g.components.get(i));
                    let d = field.distance(*face);
                    let e = comp_nodes.entry(c.clone()).or_default();
                    e.0 += 1;
                    if d.is_some() {
                        reached += 1;
                        e.1 += 1;
                    }
                    if d == Some(0) {
                        banks.push(*face);
                        *comp_banks.entry(c).or_default() += 1;
                    }
                }
                let mut big: Vec<(&String, &(usize, usize))> = comp_nodes.iter().collect();
                big.sort_by_key(|(_, v)| std::cmp::Reverse(v.0));
                writeln!(
                    fieldf,
                    "t_s {} updating {} nodes {} reached {} banks {} components {} with_bank {}",
                    n / hz, fauna.drinking_field_updating(f), g.node_count(), reached, banks.len(), comp_nodes.len(), comp_banks.len()
                )
                .map_err(|e| e.to_string())?;
                for (c, (nodes, r)) in big.iter().take(25) {
                    writeln!(fieldf, "  comp {c} nodes {nodes} reached {r} banks {}", comp_banks.get(*c).copied().unwrap_or(0))
                        .map_err(|e| e.to_string())?;
                }
            } else if n % (60 * hz) == 0 {
                writeln!(fieldf, "t_s {} no field yet", n / hz).map_err(|e| e.to_string())?;
            }
        }
        if n % (sample_s * hz) != 0 {
            continue;
        }
        let cfg = fauna.config();
        let v = fauna.view();
        let t = v.tick as f64 / hz as f64;
        let field = fauna.drinking_field(f);
        for a in v.animals.iter().filter(|a| a.founder == Some(f)) {
            let (fd, comp_n, cb) = match field {
                None => ("nofield".to_string(), 0, 0),
                Some(field) => {
                    let g = field.graph();
                    match g.face(a.site) {
                        None => ("noface".to_string(), 0, 0),
                        Some(i) => {
                            let c = format!("{:?}", g.components.get(i));
                            let d = field.distance(a.site).map_or("unreached".to_string(), |d| d.to_string());
                            (d, g.component_len(i), comp_banks.get(&c).copied().unwrap_or(0))
                        }
                    }
                }
            };
            let near = banks.iter().map(|b| {
                let (dx, dz) = ring.delta(
                    (a.pose.x, a.pose.z),
                    ((f64::from(b.x) + 0.5) * vm, (f64::from(b.z) + 0.5) * vm),
                );
                ((dx * dx + dz * dz).sqrt(), b.y)
            }).min_by(|p, q| p.0.total_cmp(&q.0));
            let goal = match a.drink_goal {
                None => "-",
                Some(cubarium_voxel_fauna::maps::drinking::DrinkRoute::Walk { .. }) => "walk",
                Some(cubarium_voxel_fauna::maps::drinking::DrinkRoute::Drink { .. }) => "drink",
            };
            let menu = cubarium_voxel_fauna::intent::menu_of(f);
            let vig = fauna.percept(a.id).map(|p| p.vigil);
            // Its THREAT tracks: lineage, distance m, modes (sight 1 hearing 2 tremor 4 as the
            // perception bits), moving, age in ticks.
            let threats: Vec<String> = fauna.percept(a.id).map(|p| p.tracks().iter()
                .filter(|t| t.class == cubarium_voxel_fauna::perception::class::THREAT)
                .map(|t| {
                    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (t.x, t.z));
                    let on = v.animals.iter().find(|o| o.id == t.id).map_or("gone".to_string(), |o| match o.attached {
                        Some(h) if h.host == a.id => "rider-on-me".to_string(),
                        Some(h) => format!("rider-on-{}", h.host),
                        None => format!("free-{:?}", o.state),
                    });
                    format!("{}#{}:{:.1}:m{}:{}:{}:{on}", Founder::ALL.get(usize::from(t.lineage)).map_or("?", |f| f.name()), t.id,
                        (dx * dx + dz * dz).sqrt(), t.modes, u8::from(t.moving), v.tick.saturating_sub(t.tick))
                }).collect()).unwrap_or_default();
            let mut vh: Option<(f64, &cubarium_voxel_fauna::Animal)> = None;
            let mut vh_n5 = 0;
            for o in v.animals.iter().filter(|o| o.founder == Some(Founder::Chorister)) {
                let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
                let d = (dx * dx + dz * dz).sqrt();
                if d <= 5.0 {
                    vh_n5 += 1;
                }
                if vh.is_none_or(|(n, _)| d < n) {
                    vh = Some((d, o));
                }
            }
            writeln!(
                trace,
                "{t:.0},{:.4},{:.3},{},{},{:.3},{:.3},{},{:?},{:?},{:?},{goal},{},{},{},{},{:?},{:.3},{fd},{comp_n},{cb},{:.1},{},{},{},{:.3},{},{},{},{:.0},{:.2},{vh_n5},{},{},{},{},{}",
                sim.world().day_phase(),
                sim.world().life_daylight(),
                a.id,
                u8::from(cubarium_voxel_fauna::social::dependent(cfg, a)),
                a.body,
                cubarium_voxel_fauna::wild_thirst::days(cfg, a),
                u8::from(a.drinking),
                a.state,
                a.rest,
                fauna.steer_of(a.id),
                menu.name(usize::from(a.intent.held)),
                a.site.x,
                a.site.y,
                a.site.z,
                a.mobility.mode,
                wv.water_depth_m(i64::from(a.site.x), a.site.y, a.site.z),
                near.map_or(-1.0, |p| p.0),
                near.map_or(-1, |p| i64::from(p.1)),
                a.alert_ticks,
                u8::from(a.emergency),
                a.speed_m_s,
                cubarium_voxel_fauna::social::group_of(fauna, a.id).unwrap_or(0),
                u8::from(a.hunkered),
                vig.map_or(9, |g| u8::from(g.fleeing)),
                vig.map_or(-1.0, |g| (v.tick.saturating_sub(g.hunker_close)) as f64 / hz as f64),
                vh.map_or(-1.0, |p| p.0),
                vh.map_or("-".to_string(), |p| format!("{:?}", p.1.state)),
                vh.map_or("-".to_string(), |p| format!("{:?}", fauna.steer_of(p.1.id))),
                vh.map_or(0, |p| p.1.id),
                threats.join(";"),
                v.animals.iter().filter(|o| o.attached.is_some_and(|h| h.host == a.id)).count(),
            )
            .map_err(|e| e.to_string())?;
        }
    }
    std::fs::write(out.join("DONE"), "ok\n").map_err(|e| e.to_string())?;
    Ok(())
}
