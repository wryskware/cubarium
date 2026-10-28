//! **BW-OUTBREAK's probe** (2026-10-27): where the bellwing larvae sit, host by host, against
//! each host's leaf. Measurement only; nothing here is shipped.
//!
//! `bw_outbreak_probe OUT load=DIR [load=DIR ...] [step=SECONDS] [threads=N]`
//!
//! For every save: one row per larva host in `OUT/<tag>-hosts.csv` (kind, larvae, hatched,
//! mean larval body, the larvae's leaf demand now (the field's own want formula), the host's
//! standing and edible leaf, its regrowth ceiling and an income estimate) and a summary on
//! stdout. With `step=S`, the first save is also stepped S seconds and each host's leaf and
//! larvae are read again (`OUT/<tag>-step.csv`).
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_fauna::larva::{HostLarvae, LarvaHost};
use cubarium_voxel_flora::{Flora, Species};
use cubarium_voxel_sim::{Sim, SimConfig};

#[derive(Clone, Copy, Default, Debug)]
struct Row {
    larvae: f64,
    hatched: f64,
    larva_organic: f64,
    /// Leaf the larvae want per second now (organic).
    demand: f64,
    /// Leaf the larvae standing would still eat to emergence, were none to die.
    to_go: f64,
    leaf: f64,
    edible: f64,
    cap: f64,
    faces: f64,
    regrow_max: f64,
    income_day: f64,
    reserve: f64,
    dormant: bool,
    exists: bool,
}

struct Table {
    inc: f64,
    target: f64,
    r: f64,
    maint: f64,
    n: f64,
    y: f64,
}

fn table(fauna: &cubarium_voxel_fauna::Fauna) -> Table {
    let phys = *fauna.config().founder(Founder::Bellwing);
    let t = phys.larva.expect("bellwing larva table");
    let sc = phys.core;
    let body = t.emerge_body_fraction * sc.body_max;
    let target = body * (1.0 + t.emerge_reserve_fraction);
    let egg = sc.reproduction.egg_organic;
    Table {
        inc: sc.reproduction.incubation_s,
        target,
        r: (target / egg).ln() / t.period_s,
        maint: sc.maintenance_per_s,
        n: sc.n_tissue,
        y: t.foliage_yield.clamp(0.0, 1.0),
    }
}

fn leaf_for(t: &Table, g: f64, u: f64, mf: f64) -> f64 {
    let by_yield = if t.y > 0.0 { (g + u) / t.y } else { 0.0 };
    let by_mineral = if mf > 0.0 && t.n > 0.0 { g * t.n / mf } else { 0.0 };
    by_yield.max(by_mineral)
}

fn read(fauna: &cubarium_voxel_fauna::Fauna, flora: &Flora) -> BTreeMap<LarvaHost, Row> {
    let t = table(fauna);
    let fv = flora.view();
    let vc = &flora.config().latticevine;
    let vt = flora.config().species(Species::Vaulttree);
    // Every vine's faces, once.
    let mut vine_leaf: BTreeMap<u64, (f64, f64, f64)> = BTreeMap::new();
    for f in fv.cover.iter() {
        let e = vine_leaf.entry(f.owner).or_default();
        e.0 += 1.0;
        e.1 += f.leafiness * vc.leaf_mass;
        e.2 += (1.0 - f.leafiness).max(0.0);
    }
    let mut out = BTreeMap::new();
    for (key, h) in fauna.view().larvae.hosts() {
        let h: &HostLarvae = h;
        let mut row = Row { larvae: h.count(), larva_organic: h.organic(), ..Row::default() };
        let mf = match key {
            LarvaHost::Vine(id) => {
                if let Some(v) = fv.cover.vine(*id) {
                    let (faces, leaf, _gap) = vine_leaf.get(id).copied().unwrap_or_default();
                    row.exists = true;
                    row.faces = faces;
                    row.leaf = leaf;
                    row.edible = leaf;
                    row.cap = faces * vc.leaf_mass;
                    // Every face regrowing at once, paid from the reserve.
                    row.regrow_max = if v.dormant { 0.0 } else { faces * vc.regrow_rate * vc.leaf_mass };
                    // Gross at light 1, the leaf it holds, daylight 0.5 over a day.
                    row.income_day = vc.assimilation * (leaf / vc.leaf_mass) * 0.5 * 86_400.0;
                    row.reserve = v.reserve;
                    row.dormant = v.dormant;
                }
                vc.mineral_fraction
            }
            LarvaHost::Stand(id) => {
                match fv.stand_in(h.site, cubarium_voxel_flora::FaceLayer::Plant).filter(|s| s.id == *id) {
                    Some(s) => {
                        row.exists = true;
                        row.leaf = s.foliage;
                        row.edible = fv.edible_foliage(s);
                        row.cap = vt.alpha * s.wood;
                        row.regrow_max = vt.foliage_rate * s.wood;
                        let n0 = fv.ground_at(s.site).map_or(0.0, |g| g.mineral);
                        let monod = if n0 + vt.nutrient_half > 0.0 { n0 / (n0 + vt.nutrient_half) } else { 0.0 };
                        let upkeep = vt.maintenance * s.wood + (1.0 + vt.build) * vt.senescence * s.foliage;
                        row.income_day =
                            (vt.assimilation * s.light * s.foliage * 0.5 * s.moisture * monod - upkeep) * 86_400.0;
                        row.reserve = s.reserve;
                        let mat = s.material();
                        if mat > 0.0 { s.mineral / mat } else { 0.0 }
                    }
                    None => 0.0,
                }
            }
        };
        for c in &h.cohorts {
            if c.age_s >= t.inc {
                row.hatched += c.count;
                let g = (c.organic * t.r).min((c.count * t.target - c.organic).max(0.0));
                let u = c.organic * t.maint;
                row.demand += leaf_for(&t, g, u, mf);
            }
            let gap = (c.count * t.target - c.organic).max(0.0);
            let u_int = t.maint * gap / t.r.max(1e-12);
            row.to_go += leaf_for(&t, gap, u_int, mf);
        }
        out.insert(*key, row);
    }
    out
}

fn kind(k: &LarvaHost) -> &'static str {
    match k {
        LarvaHost::Vine(_) => "vine",
        LarvaHost::Stand(_) => "vaulttree",
    }
}

fn id(k: &LarvaHost) -> u64 {
    match k {
        LarvaHost::Vine(i) | LarvaHost::Stand(i) => *i,
    }
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn summary(tag: &str, rows: &BTreeMap<LarvaHost, Row>, fauna: &cubarium_voxel_fauna::Fauna, flora: &Flora) {
    let fv = flora.view();
    let bw = fauna.view().animals.iter().filter(|a| a.founder == Some(Founder::Bellwing)).count();
    let crowned = fv.stands.iter().filter(|s| cubarium_voxel_fauna::larva::stand_hosts(&fv, s)).count();
    let vines = {
        let mut ids: Vec<u64> = fv.cover.iter().filter(|f| f.leafiness > 0.0).map(|f| f.owner).collect();
        ids.sort_unstable();
        ids.dedup();
        ids.len()
    };
    println!("== {tag}: bellwing adults {bw}; leafy vines {vines}, crowned vaulttree hosts {crowned}");
    // Every crowned vaulttree, with larvae and without: how bare are they (browse vs larvae)?
    {
        let vt = flora.config().species(Species::Vaulttree);
        for with in [true, false] {
            let mut fr: Vec<f64> = Vec::new();
            let mut res: Vec<f64> = Vec::new();
            for s in fv.stands.iter().filter(|s| s.species == Species::Vaulttree && s.profile_stage >= 1) {
                let has = rows.contains_key(&LarvaHost::Stand(s.id));
                if has != with {
                    continue;
                }
                let cap = vt.alpha * s.wood;
                fr.push(if cap > 0.0 { fv.edible_foliage(s) / cap } else { 0.0 });
                res.push(if s.wood > 0.0 { s.reserve / (vt.reserve_cap * s.wood) } else { 0.0 });
            }
            let bare = fr.iter().filter(|x| **x <= 1e-9).count();
            println!(
                "  crowned vaulttrees {} larvae: {} (bare {bare}); edible/capacity p10 {:.2} median {:.2}; reserve/cap median {:.2}",
                if with { "with" } else { "without" },
                fr.len(),
                pct(&mut fr.clone(), 0.1),
                pct(&mut fr, 0.5),
                pct(&mut res, 0.5)
            );
        }
        let l = flora.view().ledger;
        let mut lv: Vec<f64> = Vec::new();
        let mut mo: Vec<f64> = Vec::new();
        let mut mn: Vec<f64> = Vec::new();
        let mut net: Vec<f64> = Vec::new();
        for s in fv.stands.iter().filter(|s| s.species == Species::Vaulttree && s.profile_stage >= 1) {
            let n0 = fv.ground_at(s.site).map_or(0.0, |g| g.mineral);
            let monod = n0 / (n0 + vt.nutrient_half).max(1e-12);
            lv.push(s.light);
            mo.push(s.moisture);
            mn.push(monod);
            // Net per second at daylight 1 at the stand's own foliage and at a full crown.
            let up = vt.maintenance * s.wood + (1.0 + vt.build) * vt.senescence * s.foliage;
            net.push(vt.assimilation * s.light * s.foliage * s.moisture * monod - up);
        }
        println!(
            "  crowned vaulttrees light p10/50/90 {:.2}/{:.2}/{:.2} moisture median {:.2} monod p10/50/90 {:.3}/{:.3}/{:.3} net/s at daylight 1 p10/50/90 {:.2e}/{:.2e}/{:.2e}",
            pct(&mut lv.clone(), 0.1), pct(&mut lv.clone(), 0.5), pct(&mut lv, 0.9), pct(&mut mo, 0.5),
            pct(&mut mn.clone(), 0.1), pct(&mut mn.clone(), 0.5), pct(&mut mn, 0.9),
            pct(&mut net.clone(), 0.1), pct(&mut net.clone(), 0.5), pct(&mut net, 0.9)
        );
        let ll = fauna.view().ledger.larva;
        println!(
            "  flora foliage_taken vaulttree (cumulative) {:.2}; larvae ate vaulttree {:.2} vine {:.2}; died starved {:.0} background {:.0} host {:.0}; emerged {}",
            l.foliage_taken[Species::Vaulttree.index()], ll.leaf_vaulttree, ll.leaf_vine, ll.died_starved, ll.died_background, ll.died_host, ll.emerged
        );
    }
    for k in ["vine", "vaulttree"] {
        let sel: Vec<(&LarvaHost, &Row)> = rows.iter().filter(|(h, _)| kind(h) == k).collect();
        let total: f64 = sel.iter().map(|(_, r)| r.larvae).sum();
        let mut counts: Vec<f64> = sel.iter().map(|(_, r)| r.larvae).collect();
        counts.sort_by(|a, b| b.total_cmp(a));
        let top = |n: usize| counts.iter().take(n).sum::<f64>() / total.max(1e-9);
        let demand: f64 = sel.iter().map(|(_, r)| r.demand).sum();
        let over_regrow = sel.iter().filter(|(_, r)| r.exists && r.demand > r.regrow_max).count();
        let to_go_over = sel.iter().filter(|(_, r)| r.exists && r.to_go > r.edible + r.reserve).count();
        let bare = sel.iter().filter(|(_, r)| r.exists && r.edible <= 1e-9).count();
        let dormant = sel.iter().filter(|(_, r)| r.dormant).count();
        let mut ratio: Vec<f64> =
            sel.iter().filter(|(_, r)| r.exists && r.regrow_max > 0.0).map(|(_, r)| r.demand / r.regrow_max).collect();
        let mut stock_ratio: Vec<f64> =
            sel.iter().filter(|(_, r)| r.exists && r.cap > 0.0).map(|(_, r)| r.edible / r.cap).collect();
        let mut sizes: Vec<f64> = sel.iter().filter(|(_, r)| r.exists).map(|(_, r)| if k == "vine" { r.faces } else { r.cap }).collect();
        println!(
            "  {k}: hosts {} larvae {:.0} (per host median {:.1} p90 {:.1} max {:.1}; top1 {:.0}% top5 {:.0}% top10 {:.0}%)",
            sel.len(),
            total,
            pct(&mut counts.clone(), 0.5),
            pct(&mut counts.clone(), 0.9),
            counts.first().copied().unwrap_or(0.0),
            100.0 * top(1),
            100.0 * top(5),
            100.0 * top(10)
        );
        println!(
            "    demand {:.3e}/s in all; demand/regrow-ceiling median {:.4} p90 {:.4} max {:.3}; hosts over the ceiling {over_regrow}; \
             hosts whose standing larvae would eat more than edible+reserve {to_go_over}; bare {bare}; dormant {dormant}",
            demand,
            pct(&mut ratio.clone(), 0.5),
            pct(&mut ratio.clone(), 0.9),
            pct(&mut ratio, 1.0)
        );
        println!(
            "    host size ({}) median {:.2} p90 {:.2}; edible/capacity median {:.2} p10 {:.2}",
            if k == "vine" { "faces" } else { "foliage capacity" },
            pct(&mut sizes.clone(), 0.5),
            pct(&mut sizes, 0.9),
            pct(&mut stock_ratio.clone(), 0.5),
            pct(&mut stock_ratio, 0.1)
        );
        let mut by: Vec<(&LarvaHost, &Row)> = sel.clone();
        by.sort_by(|a, b| b.1.larvae.total_cmp(&a.1.larvae));
        for (h, r) in by.iter().take(5) {
            println!(
                "    top {k} {}: larvae {:.1} hatched {:.1} body {:.4} demand {:.2e}/s ceiling {:.2e}/s to_go {:.3} leaf {:.3} edible {:.3} cap {:.3} faces {} reserve {:.3} income/day {:.2} dormant {}",
                id(h), r.larvae, r.hatched, if r.larvae > 0.0 { r.larva_organic / r.larvae } else { 0.0 },
                r.demand, r.regrow_max, r.to_go, r.leaf, r.edible, r.cap, r.faces, r.reserve, r.income_day, r.dormant
            );
        }
    }
}

fn write_rows(path: &Path, rows: &BTreeMap<LarvaHost, Row>) -> Result<(), String> {
    let mut f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    writeln!(f, "kind,id,exists,larvae,hatched,larva_organic,demand_s,to_go,leaf,edible,cap,faces,regrow_max_s,income_day,reserve,dormant")
        .map_err(|e| e.to_string())?;
    for (h, r) in rows {
        writeln!(
            f,
            "{},{},{},{:.4},{:.4},{:.6},{:.4e},{:.5},{:.5},{:.5},{:.5},{},{:.4e},{:.4},{:.5},{}",
            kind(h), id(h), r.exists, r.larvae, r.hatched, r.larva_organic, r.demand, r.to_go, r.leaf, r.edible, r.cap,
            r.faces, r.regrow_max, r.income_day, r.reserve, r.dormant
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let out = Path::new(args.iter().find(|a| !a.contains('=')).ok_or("OUT")?);
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let step: Option<f64> = args.iter().find_map(|a| a.strip_prefix("step=")).and_then(|s| s.parse().ok());
    let loads: Vec<&str> = args.iter().filter_map(|a| a.strip_prefix("load=")).collect();
    for (k, dir) in loads.iter().enumerate() {
        let p = Path::new(dir);
        let tag = format!(
            "{}-{}",
            p.ancestors().nth(3).and_then(|a| a.file_name()).map_or("x".into(), |s| s.to_string_lossy().to_string()),
            p.file_name().map_or("x".into(), |s| s.to_string_lossy().to_string())
        );
        let s = cubarium_voxel_sim::saved::load(p, &[])?;
        let rows = read(&s.fauna, &s.flora);
        summary(&tag, &rows, &s.fauna, &s.flora);
        write_rows(&out.join(format!("{tag}-hosts.csv")), &rows)?;
        if k == 0
            && let Some(secs) = step
        {
            let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
            let ticks = (secs * f64::from(cubarium_voxel_fauna::TICK_HZ)).round() as u64;
            let t0 = std::time::Instant::now();
            for _ in 0..ticks {
                sim.step();
            }
            let wall = t0.elapsed().as_secs_f64();
            let after = read(sim.fauna(), sim.flora());
            println!("== stepped {secs} s ({ticks} ticks) in {wall:.1} s wall");
            summary(&format!("{tag}+{secs}s"), &after, sim.fauna(), sim.flora());
            let mut f = std::fs::File::create(out.join(format!("{tag}-step.csv"))).map_err(|e| e.to_string())?;
            writeln!(f, "kind,id,larvae0,larvae1,demand0,edible0,edible1,leaf0,leaf1,reserve0,reserve1,regrow_max").map_err(|e| e.to_string())?;
            for (h, r0) in &rows {
                let r1 = after.get(h).copied().unwrap_or_default();
                writeln!(
                    f,
                    "{},{},{:.3},{:.3},{:.4e},{:.5},{:.5},{:.5},{:.5},{:.5},{:.5},{:.4e}",
                    kind(h), id(h), r0.larvae, r1.larvae, r0.demand, r0.edible, r1.edible, r0.leaf, r1.leaf, r0.reserve, r1.reserve, r0.regrow_max
                )
                .map_err(|e| e.to_string())?;
            }
        }
    }
    std::fs::write(out.join("DONE"), "done\n").map_err(|e| e.to_string())?;
    Ok(())
}
