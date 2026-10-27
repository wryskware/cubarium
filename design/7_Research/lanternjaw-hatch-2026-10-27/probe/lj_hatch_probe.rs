//! **LJ-HATCH's probe** (readout only, no stepping): read every checkpoint of a run's
//! `ckpt/` directory and, for every dormant lanternjaw egg, evaluate the hatch gates the
//! egg bank tick (`step/births.rs` `dormant_eggs`) applies at dusk, from the saved state:
//! footfall over the last clock-day against its threshold, the nearest adult of its lineage,
//! a host within `parasite_attach_radius_m` that bears a hatchling and has room, its viability
//! left and its organic over `body_min`. Also the ledger's egg fates per checkpoint, who
//! fills the eggs' heard slots, and how audible each prey lineage is.
//!
//! Build: copy into `crates/cubarium-voxel-sim/examples/` and `cargo build --release -p cubarium-voxel-sim --example lj_hatch_probe`.
//! `lj_hatch_probe CKPT_DIR OUT_PREFIX`
//! writes `OUT_PREFIX.eggs.csv`, `OUT_PREFIX.ledger.csv`, `OUT_PREFIX.prey.csv`.
use std::io::Write;
use std::path::Path;

use cubarium_voxel_fauna::{Founder, MobilityMode, TICK_HZ};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(args.first().ok_or("CKPT_DIR")?);
    let out = args.get(1).ok_or("OUT_PREFIX")?;
    let mut ckpts: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !p.to_string_lossy().ends_with(".partial"))
        .collect();
    ckpts.sort();
    let mk = |s: &str| std::fs::File::create(format!("{out}.{s}.csv")).map_err(|e| e.to_string());
    let (mut eggs, mut ledger, mut prey) = (mk("eggs")?, mk("ledger")?, mk("prey")?);
    writeln!(
        eggs,
        "minute,daylight,serial,age_h,threshold,footfall,heard_live,heard_gone,heard_by,nearest_adult_m,host_m,host_free_m,any_m,viable_left_h,org_over_min,site_x,site_y,site_z,vine"
    )
    .map_err(|e| e.to_string())?;
    writeln!(
        ledger,
        "minute,daylight,dormant,lj_laid,lj_hatched,lj_lost,eggs_died,shore_dead,eggs_buried,riders_attached,lj_adult,lj_young,lj_riding"
    )
    .map_err(|e| e.to_string())?;
    writeln!(prey, "minute,lineage,alive,on_foot,moving_on_foot,audible_2m,median_org,median_speed,median_audible_r_m,fly,perched,ground,glide,other")
        .map_err(|e| e.to_string())?;
    let lj = Founder::Lanternjaw;
    for ck in &ckpts {
        let s = cubarium_voxel_sim::saved::load(ck, &[])?;
        let minute = s.minute;
        let wc = s.world.config().clone();
        let daylight = s.world.life_daylight();
        let v = wc.voxel_m;
        let ring = wc.wrap_m();
        let day_ticks = cubarium_voxel::ticks_at_least_one(wc.day.length_min * 60.0);
        let fv = s.fauna.view();
        let cfg = fv.config;
        let pc = cfg.predation;
        let phys = cfg.founder(lj);
        let h = phys.active_hunter().ok_or("lanternjaw hunts")?;
        let tick = fv.tick;
        let animals: Vec<_> = fv.animals.iter().filter(|a| !cubarium_voxel_fauna::anchored(a)).collect();
        let riders = |id: u64| fv.animals.iter().filter(|a| a.attached.map(|t| t.host) == Some(id)).count();
        let l = fv.ledger;
        let dormant = fv.clutches.iter().filter(|c| c.dormancy.is_some()).count();
        let shore: u64 = Founder::ALL
            .iter()
            .map(|f| l.eggs_drowned_by_founder[f.index()] + l.eggs_dried_by_founder[f.index()])
            .sum();
        let lj_adult = animals.iter().filter(|a| a.founder == Some(lj) && a.body >= phys.core.birth_body).count();
        let lj_young = animals.iter().filter(|a| a.founder == Some(lj) && a.body < phys.core.birth_body && a.attached.is_none()).count();
        let lj_riding = animals.iter().filter(|a| a.founder == Some(lj) && a.attached.is_some()).count();
        writeln!(
            ledger,
            "{minute},{daylight:.3},{dormant},{},{},{},{},{shore},{},{},{lj_adult},{lj_young},{lj_riding}",
            l.eggs_laid_by_founder[lj.index()],
            l.eggs_hatched_by_founder[lj.index()],
            l.eggs_lost_by_founder[lj.index()],
            l.eggs_died,
            l.eggs_buried,
            l.riders_attached
        )
        .map_err(|e| e.to_string())?;
        for c in fv.clutches.iter() {
            let Some(d) = c.dormancy else { continue };
            if c.lineage != lj {
                continue;
            }
            let (ex, ez) = ((f64::from(c.site.x) + 0.5) * v, (f64::from(c.site.z) + 0.5) * v);
            let dist = |a: &cubarium_voxel_fauna::Animal| {
                let (dx, dz) = ring.delta((ex, ez), (a.pose.x, a.pose.z));
                (dx * dx + dz * dz).sqrt()
            };
            let mut nearest_adult = f64::INFINITY;
            let (mut host, mut host_free, mut any) = (f64::INFINITY, f64::INFINITY, f64::INFINITY);
            for a in &animals {
                let Some(f) = a.founder else { continue };
                let dd = dist(a);
                if f == lj {
                    if a.body >= phys.core.birth_body {
                        nearest_adult = nearest_adult.min(dd);
                    }
                    continue;
                }
                if a.attached.is_some() {
                    continue;
                }
                any = any.min(dd);
                if cubarium_voxel_fauna::host_bears(cfg, phys.core.body_min, a.body) {
                    host = host.min(dd);
                    if riders(a.id) < cfg.parasite_max_per_host as usize {
                        host_free = host_free.min(dd);
                    }
                }
            }
            let mut by = [0u32; Founder::COUNT];
            let (mut live, mut gone) = (0, 0);
            for &(key, t) in d.heard.iter() {
                if key == 0 || tick.saturating_sub(t) >= day_ticks {
                    continue;
                }
                match fv.animal(key - 1).and_then(|a| a.founder) {
                    Some(f) => {
                        by[f.index()] += 1;
                        live += 1;
                    }
                    None => gone += 1,
                }
            }
            let by_s: Vec<String> = Founder::ALL
                .iter()
                .filter(|f| by[f.index()] > 0)
                .map(|f| format!("{}:{}", f.name(), by[f.index()]))
                .collect();
            let hz = f64::from(TICK_HZ);
            writeln!(
                eggs,
                "{minute},{daylight:.3},{},{:.2},{},{},{live},{gone},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.3},{},{},{},{}",
                d.serial,
                tick.saturating_sub(c.laid_tick) as f64 / hz / 3600.0,
                d.threshold,
                d.footfall(tick, day_ticks),
                by_s.join(" "),
                nearest_adult,
                host,
                host_free,
                any,
                (d.viable_until_tick as f64 - tick as f64) / hz / 3600.0,
                c.organic / phys.core.body_min,
                c.site.x,
                c.site.y,
                c.site.z,
                c.face.is_some()
            )
            .map_err(|e| e.to_string())?;
        }
        // How audible each prey lineage is now: the tremor a body makes 2 m off, against
        // the threshold, and the radius it is heard at.
        for f in Founder::ALL {
            if !h.hunts(f) {
                continue;
            }
            let bodies: Vec<_> = animals.iter().filter(|a| a.founder == Some(f) && a.attached.is_none()).collect();
            let mut modes = [0usize; 5];
            let (mut on_foot, mut moving, mut audible) = (0, 0, 0);
            let (mut orgs, mut speeds, mut radii) = (Vec::new(), Vec::new(), Vec::new());
            for a in &bodies {
                let m = match a.mobility.mode {
                    MobilityMode::Fly => 0,
                    MobilityMode::Perched => 1,
                    MobilityMode::Ground => 2,
                    MobilityMode::Glide => 3,
                    _ => 4,
                };
                modes[m] += 1;
                orgs.push(a.organic());
                let foot = !matches!(a.mobility.mode, MobilityMode::Fly | MobilityMode::Glide);
                if foot {
                    on_foot += 1;
                    let sp = if a.speed_m_s.is_finite() { a.speed_m_s } else { 0.0 };
                    if sp > 0.0 {
                        moving += 1;
                        speeds.push(sp);
                        let r = (a.organic() * sp / pc.footfall_tremor_min).sqrt();
                        radii.push(r);
                        if cubarium_voxel_fauna::tremor_of(a, pc.footfall_radius_m, pc.tremor_near_m) >= pc.footfall_tremor_min {
                            audible += 1;
                        }
                    }
                }
            }
            let med = |v: &mut Vec<f64>| {
                if v.is_empty() {
                    return f64::NAN;
                }
                v.sort_by(|a, b| a.partial_cmp(b).unwrap());
                v[v.len() / 2]
            };
            writeln!(
                prey,
                "{minute},{},{},{on_foot},{moving},{audible},{:.4},{:.4},{:.3},{},{},{},{},{}",
                f.name(),
                bodies.len(),
                med(&mut orgs),
                med(&mut speeds),
                med(&mut radii),
                modes[0],
                modes[1],
                modes[2],
                modes[3],
                modes[4]
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
