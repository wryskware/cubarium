//! **LJ-YOUNG's probe** (readouts only): load a save, step it, and trace every lanternjaw —
//! what it eats, where its food is, its host while it rides, its reserve against the laying
//! gate, and what kills it — and the egg bank around every dusk. Headless.
//!
//! `lj_young_probe load=DIR MINUTES OUT [every=5] [save=M1,M2,..] [threads=N]`
//!
//! Writes into OUT:
//! - `lj.csv`: every `every` seconds, one row per lanternjaw: stage (r rider, j juvenile, a
//!   adult), host and its condition, body, reserve, fuel, fullness, brood, the laying gate
//!   (`gate` = reserve over package + surplus floor), hunt mode, intent, eating, strike,
//!   cumulative carrion into the stomach and strikes begun, prey it could take within 3 m
//!   (and the nearest), bellwings within 3 m by mode, the nearest carcass and the nearest
//!   adult lanternjaw and Veilhound.
//! - `deaths.csv`: each lanternjaw that leaves, with its cause (the ledger's departure delta).
//! - `eggs.csv`: every minute, each lanternjaw clutch: age, threshold, footfall, heard
//!   slots, nearest adult, nearest bearing host, viability left.
//! - `dusk.csv`: each dusk, each dormant egg as it stood the tick before, and whether it
//!   hatched at that dusk.
//! - `births.csv`: each lanternjaw born (hatchling) with its host at birth.
//! - `ticks.csv`, `DONE`; saves at the `save=` minutes into `OUT/save-mNNN/`.
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{Animal, Departure, Food, Founder, MobilityMode, TICK_HZ};
use cubarium_voxel_sim::{Sim, SimConfig};

#[derive(Default, Clone, Copy)]
struct Acc {
    carrion_in: f64,
    bites: u64,
    strikes: u64,
    last_stomach: f64,
    striking: bool,
    rider_in: f64,
    last_mass: f64,
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let pos: Vec<&String> = args.iter().filter(|a| !a.contains('=')).collect();
    let minutes: u64 = pos.first().ok_or("MINUTES")?.parse().map_err(|e| format!("{e}"))?;
    let out = Path::new(pos.get(1).ok_or("OUT")?.as_str()).to_path_buf();
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let every: u64 = get("every=").unwrap_or("5").parse().map_err(|e| format!("{e}"))?;
    let saves: BTreeSet<u64> = get("save=").map(|s| s.split(',').filter_map(|v| v.parse().ok()).collect()).unwrap_or_default();
    let s = cubarium_voxel_sim::saved::load(Path::new(get("load=").ok_or("load= required")?), &[])?;
    let start_min = s.minute;
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    let hz = u64::from(TICK_HZ);
    let per_min = 60 * hz;
    let lj = Founder::Lanternjaw;
    let mk = |n: &str| std::fs::File::create(out.join(n)).map_err(|e| e.to_string());
    let (mut trace, mut deaths, mut eggs, mut dusks, mut births, mut times) =
        (mk("lj.csv")?, mk("deaths.csv")?, mk("eggs.csv")?, mk("dusk.csv")?, mk("births.csv")?, mk("ticks.csv")?);
    writeln!(
        trace,
        "t_s,minute,id,stage,age_h,x,y,z,mode,state,hunt,intent,eating,strike,body,reserve,fuel,cap,fullness,brood,gate,eligible,surplus_ticks,host,host_lin,host_body_rel,host_fuel_rel,host_full,carrion_in,bites,strikes,rider_in,prey3,prey_d,prey_lin,bw3_rest,bw3_fly,carc_d,carc_org,adult_d,vh_d,wound"
    )
    .map_err(|e| e.to_string())?;
    writeln!(deaths, "t_s,minute,id,stage,age_h,body,reserve,fullness,cause,x,z").map_err(|e| e.to_string())?;
    writeln!(eggs, "minute,serial,age_h,dormant,threshold,footfall,heard_live,heard_by,adult_m,host3_m,host3_n,viable_left_h,org_over_min,x,y,z")
        .map_err(|e| e.to_string())?;
    writeln!(dusks, "t_s,minute,serial,age_h,threshold,footfall,adult_m,host_m,host3_n,hatched").map_err(|e| e.to_string())?;
    writeln!(births, "t_s,minute,id,host,host_lin,x,z").map_err(|e| e.to_string())?;
    writeln!(times, "minute,ms_mean,ms_max").map_err(|e| e.to_string())?;
    let mut acc: BTreeMap<u64, Acc> = BTreeMap::new();
    let mut known: BTreeMap<u64, Animal> = BTreeMap::new();
    let causes: Vec<Departure> = Departure::ALL.to_vec();
    let count_causes = |sim: &Sim| -> Vec<u64> { causes.iter().map(|&c| sim.fauna().view().ledger.departed_founder(lj, c)).collect() };
    let mut last_causes = count_causes(&sim);
    let day_line = sim.fauna().config().life.day_line;
    let mut last_daylight = sim.world().life_daylight();
    // The egg bank as it stood after the last tick near the day line (the dusk tick's input).
    let mut pre_dusk: Vec<(u64, f64, u32, u32, f64, f64, usize)> = Vec::new();
    let mut ms: Vec<f64> = Vec::with_capacity(per_min as usize);
    for i in 0..minutes * per_min {
        let t0 = std::time::Instant::now();
        sim.step();
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
        let n = i + 1;
        let t_s = n as f64 / hz as f64;
        let minute_f = start_min as f64 + t_s / 60.0;
        let daylight = sim.world().life_daylight();
        let dusk_now = last_daylight >= day_line && daylight < day_line;
        last_daylight = daylight;
        let wc = sim.world().config().clone();
        let v = wc.voxel_m;
        let ring = wc.wrap_m();
        let day_ticks = cubarium_voxel::ticks_at_least_one(wc.day.length_min * 60.0);
        let fauna = sim.fauna();
        let fv = fauna.view();
        let cfg = fauna.config();
        let phys = cfg.founder(lj);
        let tick = fv.tick;
        // Every tick: intake, strikes, births and deaths of the lanternjaws.
        let mut alive = BTreeSet::new();
        for a in fv.animals.iter().filter(|a| a.founder == Some(lj)) {
            alive.insert(a.id);
            let st = a.stomach.pools[Food::Carrion.index()].organic;
            let mass = a.reserve + a.fuel;
            let e = acc.entry(a.id).or_insert_with(|| {
                let host = a.attached.map(|h| h.host);
                let host_lin = host.and_then(|h| fv.animal(h)).and_then(|h| h.founder).map_or("-", |f| f.name());
                let _ = writeln!(births, "{t_s:.1},{minute_f:.2},{},{},{host_lin},{:.2},{:.2}", a.id, host.map_or(-1, |h| h as i64), a.pose.x, a.pose.z);
                Acc { last_stomach: st, last_mass: mass, ..Acc::default() }
            });
            if st > e.last_stomach {
                e.carrion_in += st - e.last_stomach;
                e.bites += 1;
            }
            e.last_stomach = st;
            if a.attached.is_some() && mass > e.last_mass {
                e.rider_in += mass - e.last_mass;
            }
            e.last_mass = mass;
            let striking = a.strike.is_some();
            if striking && !e.striking {
                e.strikes += 1;
            }
            e.striking = striking;
            known.insert(a.id, *a);
        }
        let now_causes = count_causes(&sim);
        let gone: Vec<u64> = known.keys().copied().filter(|id| !alive.contains(id)).collect();
        if !gone.is_empty() {
            let mut why: Vec<&str> = Vec::new();
            for (k, c) in causes.iter().enumerate() {
                for _ in last_causes[k]..now_causes[k] {
                    why.push(c.name());
                }
            }
            for (j, id) in gone.iter().enumerate() {
                let a = known.remove(id).ok_or("known")?;
                let cap = phys.core.reserve_of(a.body);
                let stage = if a.attached.is_some() { "r" } else if a.body >= phys.core.birth_body { "a" } else { "j" };
                writeln!(
                    deaths,
                    "{t_s:.1},{minute_f:.2},{id},{stage},{:.2},{:.4},{:.4},{:.3},{},{:.2},{:.2}",
                    a.age_ticks as f64 / (3600.0 * hz as f64),
                    a.body,
                    a.reserve,
                    if cap > 0.0 { a.reserve / cap } else { 0.0 },
                    why.get(j).copied().unwrap_or("unknown"),
                    a.pose.x,
                    a.pose.z
                )
                .map_err(|e| e.to_string())?;
                acc.remove(id);
            }
        }
        last_causes = now_causes;
        // The egg bank: the tick before a dusk, then which of those eggs the dusk hatched.
        let egg_rows = |with_rows: bool| -> Vec<(u64, f64, u32, u32, f64, f64, usize)> {
            let mut rows = Vec::new();
            if !with_rows {
                return rows;
            }
            for c in fv.clutches.iter().filter(|c| c.lineage == lj) {
                let Some(d) = c.dormancy else { continue };
                let (ex, ez) = ((f64::from(c.site.x) + 0.5) * v, (f64::from(c.site.z) + 0.5) * v);
                let (mut adult, mut host, mut host3) = (f64::INFINITY, f64::INFINITY, 0usize);
                for a in fv.animals.iter() {
                    let Some(f) = a.founder else { continue };
                    if cubarium_voxel_fauna::anchored(a) {
                        continue;
                    }
                    let (dx, dz) = ring.delta((ex, ez), (a.pose.x, a.pose.z));
                    let dd = (dx * dx + dz * dz).sqrt();
                    if f == lj {
                        if a.body >= phys.core.birth_body {
                            adult = adult.min(dd);
                        }
                        continue;
                    }
                    if a.attached.is_none() && cubarium_voxel_fauna::host_bears(cfg, phys.core.body_min, a.body) {
                        host = host.min(dd);
                        if dd <= cfg.parasite_switch_radius_m {
                            host3 += 1;
                        }
                    }
                }
                rows.push((
                    d.serial,
                    tick.saturating_sub(c.laid_tick) as f64 / hz as f64 / 3600.0,
                    d.threshold,
                    d.footfall(tick, day_ticks),
                    adult,
                    host,
                    host3,
                ));
            }
            rows
        };
        if dusk_now {
            let still: BTreeSet<u64> = fv.clutches.iter().filter_map(|c| c.dormancy.map(|d| d.serial)).collect();
            for &(serial, age, thr, ff, adult, host, host3) in &pre_dusk {
                writeln!(
                    dusks,
                    "{t_s:.1},{minute_f:.2},{serial},{age:.2},{thr},{ff},{adult:.2},{host:.2},{host3},{}",
                    !still.contains(&serial)
                )
                .map_err(|e| e.to_string())?;
            }
        }
        pre_dusk = egg_rows(daylight >= day_line && daylight < day_line + 0.03);
        if n % per_min == 0 {
            let minute = start_min + n / per_min;
            for c in fv.clutches.iter().filter(|c| c.lineage == lj) {
                let (ex, ez) = ((f64::from(c.site.x) + 0.5) * v, (f64::from(c.site.z) + 0.5) * v);
                let (mut adult, mut host, mut host3) = (f64::INFINITY, f64::INFINITY, 0usize);
                for a in fv.animals.iter() {
                    let Some(f) = a.founder else { continue };
                    if cubarium_voxel_fauna::anchored(a) {
                        continue;
                    }
                    let (dx, dz) = ring.delta((ex, ez), (a.pose.x, a.pose.z));
                    let dd = (dx * dx + dz * dz).sqrt();
                    if f == lj {
                        if a.body >= phys.core.birth_body {
                            adult = adult.min(dd);
                        }
                        continue;
                    }
                    if a.attached.is_none() && cubarium_voxel_fauna::host_bears(cfg, phys.core.body_min, a.body) {
                        host = host.min(dd);
                        if dd <= cfg.parasite_switch_radius_m {
                            host3 += 1;
                        }
                    }
                }
                let (mut thr, mut ff, mut live, mut serial, mut viable) = (0, 0, 0, 0, f64::NAN);
                let mut by = [0u32; Founder::COUNT];
                if let Some(d) = c.dormancy {
                    thr = d.threshold;
                    ff = d.footfall(tick, day_ticks);
                    serial = d.serial;
                    viable = (d.viable_until_tick as f64 - tick as f64) / hz as f64 / 3600.0;
                    for &(key, t) in d.heard.iter() {
                        if key == 0 || tick.saturating_sub(t) >= day_ticks {
                            continue;
                        }
                        if let Some(f) = fv.animal(key - 1).and_then(|a| a.founder) {
                            by[f.index()] += 1;
                            live += 1;
                        }
                    }
                }
                let by_s: Vec<String> =
                    Founder::ALL.iter().filter(|f| by[f.index()] > 0).map(|f| format!("{}:{}", f.name(), by[f.index()])).collect();
                writeln!(
                    eggs,
                    "{minute},{serial},{:.2},{},{thr},{ff},{live},{},{adult:.2},{host:.2},{host3},{viable:.2},{:.3},{},{},{}",
                    tick.saturating_sub(c.laid_tick) as f64 / hz as f64 / 3600.0,
                    c.dormancy.is_some(),
                    by_s.join(" "),
                    c.organic / phys.core.body_min,
                    c.site.x,
                    c.site.y,
                    c.site.z
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if n % (every * hz) == 0 {
            let carcasses: Vec<(f64, f64, f64)> = sim
                .flora()
                .view()
                .ground
                .iter()
                .filter(|g| g.carrion > 1e-3)
                .map(|g| ((f64::from(g.site.x) + 0.5) * v, (f64::from(g.site.z) + 0.5) * v, g.carrion))
                .collect();
            let gate = phys.core.reproduction.surplus_reserve(&phys.core);
            for a in fv.animals.iter().filter(|a| a.founder == Some(lj)) {
                let sc = cubarium_voxel_fauna::effective_config(cfg, a);
                let cap = sc.reserve_of(a.body);
                let stage = if a.attached.is_some() { "r" } else if a.body >= sc.birth_body { "a" } else { "j" };
                let d_to = |o: &Animal| {
                    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (o.pose.x, o.pose.z));
                    (dx * dx + dz * dz).sqrt()
                };
                let (mut prey3, mut prey_d, mut prey_lin) = (0usize, f64::INFINITY, "-");
                let (mut bw_rest, mut bw_fly) = (0usize, 0usize);
                let (mut adult_d, mut vh_d) = (f64::INFINITY, f64::INFINITY);
                for o in fv.animals.iter() {
                    if o.id == a.id {
                        continue;
                    }
                    let Some(f) = o.founder else { continue };
                    let dd = d_to(o);
                    if f == lj && o.body >= sc.birth_body {
                        adult_d = adult_d.min(dd);
                    }
                    if f == Founder::Chorister {
                        vh_d = vh_d.min(dd);
                    }
                    if dd > 3.0 {
                        continue;
                    }
                    if f == Founder::Bellwing {
                        if matches!(o.mobility.mode, MobilityMode::Fly) {
                            bw_fly += 1;
                        } else {
                            bw_rest += 1;
                        }
                    }
                    if cubarium_voxel_fauna::is_prey_of(cfg, a, o) {
                        prey3 += 1;
                        if dd < prey_d {
                            prey_d = dd;
                            prey_lin = f.name();
                        }
                    }
                }
                let (mut carc_d, mut carc_org) = (f64::INFINITY, 0.0);
                for &(x, z, c) in &carcasses {
                    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (x, z));
                    let dd = (dx * dx + dz * dz).sqrt();
                    if dd < carc_d {
                        carc_d = dd;
                        carc_org = c;
                    }
                }
                let host = a.attached.and_then(|h| fv.animal(h.host));
                let (host_lin, host_body_rel, host_fuel_rel, host_full) = match host {
                    Some(h) => {
                        let hc = cubarium_voxel_fauna::effective_config(cfg, h);
                        let hcap = hc.reserve_of(h.body);
                        (
                            h.founder.map_or("-", |f| f.name()),
                            h.body / hc.body_max,
                            h.fuel / h.body.max(1e-12),
                            if hcap > 0.0 { h.reserve / hcap } else { 0.0 },
                        )
                    }
                    None => ("-", f64::NAN, f64::NAN, f64::NAN),
                };
                let e = acc.get(&a.id).copied().unwrap_or_default();
                writeln!(
                    trace,
                    "{t_s:.0},{minute_f:.2},{},{stage},{:.3},{:.2},{:.2},{:.2},{:?},{:?},{:?},{},{},{},{:.4},{:.4},{:.4},{:.4},{:.3},{:.4},{:.3},{},{},{},{host_lin},{host_body_rel:.3},{host_fuel_rel:.4},{host_full:.3},{:.4},{},{},{:.4},{prey3},{prey_d:.2},{prey_lin},{bw_rest},{bw_fly},{carc_d:.2},{carc_org:.4},{adult_d:.2},{vh_d:.2},{:.2}",
                    a.id,
                    a.age_ticks as f64 / (3600.0 * hz as f64),
                    a.pose.x,
                    a.pose.y_m,
                    a.pose.z,
                    a.mobility.mode,
                    a.state,
                    a.hunt.mode,
                    cubarium_voxel_fauna::intent::menu_of(lj).name(usize::from(a.intent.held)),
                    a.eating,
                    a.strike.is_some(),
                    a.body,
                    a.reserve,
                    a.fuel,
                    cap,
                    if cap > 0.0 { a.reserve / cap } else { 0.0 },
                    a.reproduction.brood,
                    a.reserve / gate,
                    a.reproduction.eligible_now,
                    a.reproduction.surplus_ticks,
                    a.attached.map_or(-1, |h| h.host as i64),
                    e.carrion_in,
                    e.bites,
                    e.strikes,
                    e.rider_in,
                    a.wound,
                )
                .map_err(|e| e.to_string())?;
            }
        }
        if n % per_min == 0 {
            let minute = start_min + n / per_min;
            let mean = ms.iter().sum::<f64>() / ms.len() as f64;
            let max = ms.iter().copied().fold(0.0, f64::max);
            writeln!(times, "{minute},{mean:.2},{max:.2}").map_err(|e| e.to_string())?;
            eprintln!("m{minute} ms/tick {mean:.2} lj {}", alive.len());
            ms.clear();
            for f in [&mut trace, &mut deaths, &mut eggs, &mut dusks, &mut births, &mut times] {
                f.flush().map_err(|e| e.to_string())?;
            }
            if saves.contains(&minute) {
                let (w, fl, fa) = sim.layers();
                cubarium_voxel_sim::saved::save(&out.join(format!("save-m{minute:03}")), w, fl, fa, minute)?;
            }
        }
    }
    std::fs::write(out.join("DONE"), "done\n").map_err(|e| e.to_string())?;
    Ok(())
}
