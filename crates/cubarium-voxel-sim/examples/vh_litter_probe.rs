//! **VH-LITTER's probe**: load a save, step it, and trace one pack's den economy — each
//! member's place, state, latches, distance to the den, reserve fraction and stomach, and
//! per interval the ticks each adult spent at the den with a meal or a reserve over the
//! provisioning floor, the ledger's provisioning and nursing lines, and each pup's reserve
//! and eating latch. Headless; readouts only.
//!
//! `vh_litter_probe load=DIR SECONDS OUT [pack=ID|mother=ID] [every=S] [threads=N]`
//! Writes `OUT/members.csv` (every `every` seconds, default 60), `OUT/ledger.csv`,
//! `OUT/DONE`; the pack and nursing tables on stderr.
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{Animal, Fauna, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};

#[derive(Default, Clone, Copy)]
struct Tally {
    at_den: u64,
    at_den_meal: u64,
    at_den_over_floor: u64,
    at_den_over_regurg: u64,
    eating: u64,
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let seconds: u64 = pos.first().ok_or("SECONDS")?.parse().map_err(|e| format!("{e}"))?;
    let out = Path::new(pos.get(1).ok_or("OUT")?.as_str());
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let every: u64 = get("every=").unwrap_or("60").parse().map_err(|e| format!("{e}"))?;
    let s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    let social = cubarium_voxel_fauna::social::groups(sim.fauna());
    let pack_id: u64 = if let Some(p) = get("pack=") {
        p.parse().map_err(|e| format!("{e}"))?
    } else {
        let mother: u64 = get("mother=").unwrap_or("176").parse().map_err(|e| format!("{e}"))?;
        social.group_of(mother).ok_or("mother has no group")?
    };
    let founder = sim.fauna().view().animal(pack_id).and_then(|a| a.founder).ok_or("no such group")?;
    let mut den = sim.fauna().den_of(pack_id).ok_or("group anchor has no den")?;
    let phys = *sim.fauna().config().founder(founder);
    let t = phys.pack.ok_or("no pack table")?;
    eprintln!("PACK {pack_id} den {den:?}");
    eprintln!("TABLE {t:?}");
    eprintln!("NURSING {:?}", phys.nursing);
    eprintln!("GUT {:?}", phys.gut);
    let v = sim.world().config().voxel_m;
    let ring = f64::from(sim.world().config().width) * v;
    let (mut cx, mut cz) = cubarium_voxel_fauna::pack_centre(den, v);
    let hz = u64::from(TICK_HZ);
    let mut members = std::fs::File::create(out.join("members.csv")).map_err(|e| e.to_string())?;
    writeln!(
        members,
        "t_s,id,pup,x,y,z,den_m,state,eating,emergency,homing,body,reserve_frac,stomach,cap,at_den,at_den_meal,at_den_over_floor,at_den_over_regurg,eating_ticks,hound_target,hound_carcass"
    )
    .map_err(|e| e.to_string())?;
    let mut ledger = std::fs::File::create(out.join("ledger.csv")).map_err(|e| e.to_string())?;
    writeln!(ledger, "t_s,regurgitated,withheld_ticks,given,received,nursed_given,nursed_received,provision_by_founder").map_err(|e| e.to_string())?;
    let mut tally: std::collections::BTreeMap<u64, Tally> = Default::default();
    let led0 = led(sim.fauna(), founder.index());
    let mut last = led0;
    write_rows(sim.fauna(), pack_id, cx, cz, ring, &t, &tally, &mut members, 0)?;
    let trace_id: Option<u64> = get("trace=").map(|x| x.parse().unwrap());
    let mut tr = std::fs::File::create(out.join("trace.csv")).map_err(|e| e.to_string())?;
    writeln!(tr, "t_s,x,y,z,px,pz,heading,state,speed,eating,rest_ticks,den_m").map_err(|e| e.to_string())?;
    {
        let f = sim.fauna();
        let groups = cubarium_voxel_fauna::social::groups(f);
        let wv = sim.world().view();
        let g = f.config().walking_graph(&wv, &phys);
        let field = g.face(den).map(|k| g.distances(k, u32::MAX));
        eprintln!("START den {den:?} on graph {:?} component {:?}", g.face(den).is_some(), g.face(den).map(|k| g.components[k]));
        for a in f.view().animals.iter().filter(|a| groups.group_of(a.id) == Some(pack_id)) {
            let r = phys.body_at(a.body).footprint_radius();
            let cols = (r / v).ceil().max(0.0) as u32;
            let n = g.node_near(a.site, (a.pose.x, a.pose.z), cols);
            eprintln!(
                "  member {} pup {} site {:?} den_m {:.2} node component {:?} steps home {:?}",
                a.id, cubarium_voxel_fauna::social::dependent(f.config(), a), a.site, dist(a, cx, cz, ring), n.map(|n| g.components[n]),
                n.and_then(|n| field.as_ref().and_then(|fl| fl.get(&n).copied()))
            );
        }
    }
    let mut pups_seen = 0usize;
    let mut had_pups = false;
    for i in 0..seconds * hz {
        sim.step();
        let f = sim.fauna();
        let groups = cubarium_voxel_fauna::social::groups(f);
        let pups_now = f.view().animals.iter().filter(|a| groups.group_of(a.id) == Some(pack_id) && cubarium_voxel_fauna::social::dependent(f.config(), a)).count();
        if pups_now != pups_seen {
            eprintln!("PUPS tick {} t {:.1}s: {pups_seen} -> {pups_now}", f.tick(), (i + 1) as f64 / hz as f64);
            for a in f.view().animals.iter().filter(|a| groups.group_of(a.id) == Some(pack_id) && cubarium_voxel_fauna::social::dependent(f.config(), a)) {
                eprintln!("  pup {} site {:?} den_m {:.2}", a.id, a.site, dist(a, cx, cz, ring));
            }
            pups_seen = pups_now;
            had_pups |= pups_now > 0;
        }
        let now_den = f.den_of(pack_id);
        if now_den.is_some_and(|d| d != den) {
            let new = now_den.unwrap();
            let wv = sim.world().view();
            let g = f.config().walking_graph(&wv, &phys);
            let limit = t.den_flood_wade_fraction.max(0.0) * phys.wade_depth_m(&phys.adult_body());
            let depth = sim.world().view().water_depth_m(i64::from(den.x), den.y, den.z);
            eprintln!(
                "DEN tick {} t {:.1}s: {den:?} -> {new:?}; pups {pups_now}; old den water {depth:.3} m (flood limit {limit:.3}); old den on fresh graph {:?} component {:?}; new on graph {:?} component {:?}",
                f.tick(), (i + 1) as f64 / hz as f64,
                g.face(den).is_some(), g.face(den).map(|k| g.components[k]),
                g.face(new).is_some(), g.face(new).map(|k| g.components[k]),
            );
            for a in f.view().animals.iter().filter(|a| groups.group_of(a.id) == Some(pack_id)) {
                let r = phys.body_at(a.body).footprint_radius();
                let cols = (r / v).ceil().max(0.0) as u32;
                let n = g.node_near(a.site, (a.pose.x, a.pose.z), cols);
                eprintln!("  member {} pup {} site {:?} node component {:?}", a.id, cubarium_voxel_fauna::social::dependent(f.config(), a), a.site, n.map(|n| g.components[n]));
            }
            den = new;
            (cx, cz) = cubarium_voxel_fauna::pack_centre(den, v);
        }
        for a in f.view().animals {
            if groups.group_of(a.id) != Some(pack_id) { continue; }
            let e = tally.entry(a.id).or_default();
            if a.eating {
                e.eating += 1;
            }
            if cubarium_voxel_fauna::social::dependent(f.config(), a) || dist(a, cx, cz, ring) > t.den_radius_m {
                continue;
            }
            e.at_den += 1;
            if a.stomach.organic() > 0.0 {
                e.at_den_meal += 1;
            }
            let rf = frac(f, a);
            if rf > t.provision_reserve_fraction {
                e.at_den_over_floor += 1;
            }
            if rf >= t.regurgitate_reserve_fraction {
                e.at_den_over_regurg += 1;
            }
        }
        let n = i + 1;
        if let Some(id) = trace_id {
            if n % hz == 0 {
                if let Some(a) = f.view().animal(id) {
                    writeln!(tr, "{},{},{},{},{:.3},{:.3},{:.2},{:?},{:.3},{},{},{:.3}", n / hz, a.site.x, a.site.y, a.site.z, a.pose.x, a.pose.z, a.pose.heading_rad, a.state, a.speed_m_s, a.eating, a.rest_ticks, dist(a, cx, cz, ring)).map_err(|e| e.to_string())?;
                }
            }
        }
        if n % (every * hz) == 0 {
            let ts = n / hz;
            write_rows(f, pack_id, cx, cz, ring, &t, &tally, &mut members, ts)?;
            tally.clear();
            let now = led(f, founder.index());
            let d: Vec<String> = now.iter().zip(last.iter()).map(|(a, b)| format!("{:.4}", a - b)).collect();
            writeln!(ledger, "{ts},{}", d.join(",")).map_err(|e| e.to_string())?;
            eprintln!("t{ts} ledger {}", d.join(","));
            last = now;
            if had_pups && pups_seen == 0 {
                eprintln!("no pup left at t{ts}");
                break;
            }
        }
    }
    if let Some(a) = trace_id.and_then(|id| sim.fauna().view().animal(id).copied()) {
        let wv = sim.world().view();
        let pb = phys.body_at(a.body);
        let ab = phys.adult_body();
        eprintln!("TRACED {} body {:.2} height {:.3} wade {:.3} r {:.3}; adult height {:.3} wade {:.3} r {:.3}; step {:?}", a.id, a.body, pb.height_m, phys.wade_depth_m(&pb), pb.footprint_radius(), ab.height_m, phys.wade_depth_m(&ab), ab.footprint_radius(), phys.step_limits(v));
        let g = sim.fauna().config().walking_graph(&wv, &phys);
        let field = g.face(den).map(|k| g.distances(k, u32::MAX)).unwrap_or_default();
        // the nodes near it, with steps home
        let mut near: Vec<(u32, String)> = Vec::new();
        for (k, fc) in g.faces.iter().enumerate() {
            let dx = (i64::from(fc.x) - i64::from(a.site.x)).abs();
            let dz = (i64::from(fc.z) - i64::from(a.site.z)).abs();
            if dx <= 6 && dz <= 6 && (i64::from(fc.y) - i64::from(a.site.y)).abs() <= 6 {
                if let Some(&st) = field.get(&k) { near.push((st, format!("{}:{}:{} steps {st} water {:.3}", fc.x, fc.y, fc.z, wv.standing_depth_m(i64::from(fc.x), fc.y, fc.z)))); }
            }
        }
        near.sort();
        for (_, l) in near.iter().take(40) { eprintln!("  NODE {l}"); }
        for dz in -6i64..=6 {
            let mut row = String::new();
            for dx in -6i64..=6 {
                let x = i64::from(a.site.x) + dx;
                let z = (i64::from(a.site.z) + dz) as u32;
                let y = wv.highest_support_in(x, z, a.site.y.saturating_sub(6), a.site.y + 6);
                let w = y.map_or(0.0, |y| wv.standing_depth_m(x, y, z));
                row.push_str(&match y { Some(y) => format!(" {:>2}{}", y, if w > 0.0 { format!("~{:.0}", w * 100.0) } else { "   ".into() }), None => "  --   ".into() });
            }
            eprintln!("  ROW z{:+} {row}", dz);
        }
    }
    if let Some(dir) = get("save=") {
        cubarium_voxel_sim::saved::save(Path::new(dir), sim.world(), sim.flora(), sim.fauna(), sim.fauna().tick() / hz / 60)?;
        eprintln!("saved {dir}");
    }
    std::fs::write(out.join("DONE"), "done\n").map_err(|e| e.to_string())?;
    Ok(())
}

fn led(f: &Fauna, k: usize) -> [f64; 7] {
    let l = f.view().ledger;
    [
        l.regurgitated.organic,
        l.provision_withheld_ticks as f64,
        l.provision_given_organic,
        l.provision_received_organic,
        l.nursed_given_by_founder[k],
        l.nursed_received_by_founder[k],
        l.provision_by_founder[k],
    ]
}

fn dist(a: &Animal, x: f64, z: f64, ring: f64) -> f64 {
    let mut dx = (x - a.pose.x).rem_euclid(ring);
    if dx > ring / 2.0 {
        dx -= ring;
    }
    dx.hypot(z - a.pose.z)
}

fn frac(f: &Fauna, a: &Animal) -> f64 {
    let cap = cubarium_voxel_fauna::effective_config(f.config(), a).reserve_of(a.body);
    if cap > 0.0 { a.reserve / cap } else { 0.0 }
}

#[allow(clippy::too_many_arguments)]
fn write_rows(
    f: &Fauna,
    pack_id: u64,
    cx: f64,
    cz: f64,
    ring: f64,
    _t: &cubarium_voxel_fauna::Pack,
    tally: &std::collections::BTreeMap<u64, Tally>,
    w: &mut std::fs::File,
    ts: u64,
) -> Result<(), String> {
    let groups = cubarium_voxel_fauna::social::groups(f);
    for a in f.view().animals {
        if groups.group_of(a.id) != Some(pack_id) { continue; }
        let cap = a.founder.map_or(0.0, |fo| f.config().founder(fo).gut.capacity(a.body));
        let e = tally.get(&a.id).copied().unwrap_or_default();
        let h = f.hound(a.id);
        writeln!(
            w,
            "{ts},{},{},{},{},{},{:.2},{:?},{},{},{},{:.4},{:.5},{:.4},{:.4},{},{},{},{},{},{:?},{:?}",
            a.id,
            cubarium_voxel_fauna::social::dependent(f.config(), a),
            a.site.x,
            a.site.y,
            a.site.z,
            dist(a, cx, cz, ring),
            a.state,
            a.eating,
            a.emergency,
            a.homing_ticks,
            a.body,
            frac(f, a),
            a.stomach.organic(),
            cap,
            e.at_den,
            e.at_den_meal,
            e.at_den_over_floor,
            e.at_den_over_regurg,
            e.eating,
            h.and_then(|h| h.target),
            h.and_then(|h| h.carcass),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}
