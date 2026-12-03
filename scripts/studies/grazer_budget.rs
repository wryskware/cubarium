//! Read saved mouth-height stocks, or replay a solitary grazer's hour with tick observations.
//! Usage: grazer_budget SAVE [growth|hourly|frondgrazer|loftstrider MINUTES] threads=N
//! Hourly emits opening stocks and measured production for each complete following hour.
#![forbid(unsafe_code)]
mod grazer_growth;
use std::{collections::BTreeMap, path::Path};
use cubarium_voxel_fauna::{Animal, Founder, Pose, Seek, State, Steer, TICK_HZ, body_of, browse_mouth, mouth_columns_at};
use cubarium_voxel_flora::{GroundCover, Species, SpeciesConfig, Trophic, disc_offset, field_reach_span, stock_layers, stock_reach};
use cubarium_voxel_sim::{Sim, SimConfig, saved};

const GRAZERS: [Founder; 2] = [Founder::Browser, Founder::Loftstrider];

// Every possible growth stage, including the seedling-to-sapling transition. Height is
// monotone within a stage. These flags bound gross production without assuming new leaves
// have the same height distribution as the stock left after shedding.
fn growth_bounds(sc: &SpeciesConfig, voxel: f64, band: &std::ops::RangeInclusive<i64>) -> (bool, bool) {
    let mut low_fraction = 0.0;
    let (mut all, mut any) = (true, false);
    for profile in &sc.profile {
        let high_fraction = profile.wood_fraction_max.min(1.0);
        let low = sc.crown_height(low_fraction * sc.wood_max, voxel);
        let high = sc.crown_height(high_fraction * sc.wood_max, voxel);
        for (_, l) in profile.foliage_layers() {
            if l.share <= 0.0 { continue; }
            let lo = i64::from(disc_offset(l.band[1], low.min(high)));
            let hi = i64::from(disc_offset(l.band[1], low.max(high)));
            all &= band.contains(&lo) && band.contains(&hi);
            any |= hi >= *band.start() && lo <= *band.end();
        }
        low_fraction = high_fraction;
        if low_fraction >= 1.0 { break; }
    }
    (all && any, any)
}

fn stocks(sim: &Sim, minute: u64) {
    let fv = sim.flora().view();
    let voxel = sim.world().config().voxel_m;
    println!("minute,lineage,species,band_low_m,band_high_m,all_stock,band_stock,all_edible,band_edible,gross_built,always_in_band,possibly_in_band");
    for founder in GRAZERS {
        let body = sim.fauna().config().founder(founder).adult_body();
        let mut stock = [[0.0; 4]; Species::COUNT];
        for s in fv.stands.iter().filter(|s| fv.config.species(s.species).trophic == Trophic::Photo) {
            let band = body.mouth_layers(s.site.y, voxel);
            let row = &mut stock[s.species.index()];
            for l in fv.layers(s) {
                row[0] += l.stock;
                row[2] += l.edible();
                if band.contains(&l.cell) {
                    row[1] += l.stock;
                    row[3] += l.edible();
                }
            }
        }
        for c in fv.field.cells() {
            let band = body.mouth_layers(c.site.y, voxel);
            for s in &c.stocks {
                if fv.config.species(s.species).trophic != Trophic::Photo { continue; }
                let row = &mut stock[s.species.index()];
                row[0] += s.foliage;
                let occupied = s.cover * f64::from(c.faces);
                row[1] += occupied * stock_layers(fv.config, c.site, c.faces, s)
                    .filter(|l| band.contains(&l.cell)).map(|l| l.stock).sum::<f64>();
                row[2] += stock_reach(fv.config, c.site, c.faces, s, None).0;
                row[3] += stock_reach(fv.config, c.site, c.faces, s, Some(&band)).0;
            }
        }
        for sp in Species::ALL {
            if fv.config.species(sp).trophic != Trophic::Photo { continue; }
            let [all, within, edible, available] = stock[sp.index()];
            let (always, possible) = growth_bounds(fv.config.species(sp), voxel, &body.mouth_layers(0, voxel));
            println!("{minute},{},{},{},{},{all},{within},{edible},{available},{},{},{}",
                founder.name(), sp.name(), body.mouth_floor_m, body.mouth_ceiling_m, fv.ledger.foliage_built[sp.index()], u8::from(always), u8::from(possible));
        }
    }
}

// Sample the richest defended offer. browse_mouth covers stands; include the ground-cover field.
fn mouth_offer(sim: &Sim, a: &Animal, span: i64) -> (f64, f64) {
    let view = sim.world().view();
    let fv = sim.flora().view();
    let cfg = sim.fauna().config();
    let mut best = browse_mouth(&view, &fv, cfg, a).and_then(|m| {
        let stand = fv.stand_by_id_near(m.stand, Some(a.site))?;
        Some(((1.0 - stand.defence) * m.reach_edible, m.reach_edible))
    }).unwrap_or_default();
    let body = body_of(cfg, a).unwrap();
    let band = body.mouth_layers(a.site.y, view.config.voxel_m);
    let cols = mouth_columns_at(&view, &a.pose, &body);
    let wrap = view.config.wrap();
    for &(x, z) in &cols {
        for dx in -span..=span {
            let col = (x + dx).rem_euclid(i64::from(wrap.width)) as u32;
            for run in wrap.z_span(z, span as u32).runs().into_iter().filter(|r| !r.is_empty()) {
                for c in fv.field.column_window(col, run.start, run.end.saturating_sub(1)) {
                    let covers = |r: f64| cols.iter().any(|&(cx, cz)| {
                        let dx = wrap.dx(i64::from(c.site.x), cx);
                        let dz = wrap.dz(i64::from(c.site.z), i64::from(cz));
                        (dx*dx + dz*dz) as f64 <= r*r
                    });
                    let accepted = |s| fv.config.species(s).trophic == Trophic::Photo;
                    if let Some((_, stock, offer)) = GroundCover::offer_in_where(fv.config, c, &band, accepted, covers) {
                        if offer > best.0 { best = (offer, stock); }
                    }
                }
            }
        }
    }
    best
}

fn access(sim: &mut Sim, founder: Founder, minutes: u64) {
    let span = field_reach_span(sim.flora().config());
    let cadence = founder.manifest().cadence_ticks();
    let mut counts = [0_u64; 6]; // crop, translate, blocked forward, rotate only, idle, asleep
    let mut translated_lead = 0;
    let mut translated_search = 0;
    let mut due = 0;
    let mut still_due_food = 0;
    let mut still_misses = 0;
    let mut unfed_ready = 0;
    let mut idle_feeding = 0;
    let mut bite_stocks = Vec::new();
    let mut skipped: BTreeMap<(&str, bool), (u64, f64)> = BTreeMap::new();
    let mut previous: BTreeMap<u64, (Pose, (f64, f64))> = BTreeMap::new();
    println!("minute,body_ticks,crop,translate,blocked,turn_only,idle,asleep,due_feed,still_due_food,still_misses,foliage_bites,swallowed,prestock_n,prestock_mean,prestock_median,still_due_food_no_command,idle_feed_held,translated_lead,translated_search");
    let hz = u64::from(TICK_HZ);
    let meals = |s: &Sim| {
        let ledger = s.fauna().view().ledger;
        (ledger.foliage_bites_by_founder_plant[founder.index()].iter().sum::<u64>(),
         ledger.swallowed_by_founder[founder.index()])
    };
    let base = meals(sim);
    for tick in 1..=minutes*60*hz {
        previous.clear();
        for a in sim.fauna().view().animals {
            if a.founder == Some(founder) {
                let stock = if (a.age_ticks + 1) % cadence == 0 { mouth_offer(sim, a, span) } else { (0.0, 0.0) };
                previous.insert(a.id, (a.pose, stock));
            }
        }
        sim.step();
        for a in sim.fauna().view().animals {
            let Some(&(p, (offer, stock))) = previous.get(&a.id) else { continue; };
            let walked = a.pose.x != p.x || a.pose.z != p.z || a.pose.y_m != p.y_m;
            let turned = a.pose.heading_rad != p.heading_rad;
            let action = a.founder_state.held;
            let cropped = a.state == State::Cropping;
            let k = if a.state == State::Asleep { 5 } else if cropped { 0 } else if walked { 1 }
                else if action.forward > 0.0 { 2 } else if turned { 3 } else { 4 };
            counts[k] += 1;
            if k == 1 {
                let source = sim.fauna().steer_of(a.id);
                let seek = sim.fauna().seek_of(a.id);
                if source == Some(Steer::Heuristic) && seek == Seek::Lead {
                    translated_lead += 1;
                } else if source == Some(Steer::Search) || (source == Some(Steer::Heuristic) && seek == Seek::Search) {
                    translated_search += 1;
                }
            }
            if a.eating && a.age_ticks % cadence == 0 && action.feed > 0.0 {
                due += 1;
                if !walked && !turned && stock > 0.0 {
                    still_due_food += 1;
                    if !cropped { still_misses += 1; }
                }
            }
            if a.eating && a.age_ticks % cadence == 0 && !walked && !turned && stock > 0.0 && action.feed <= 0.0 {
                unfed_ready += 1;
                let cfg = sim.fauna().config();
                let phys = cfg.founder(founder);
                let ref_stock = phys.taste_reference_on(cfg.cue.emit_reference, sim.world().config().voxel_m, sim.flora().config());
                let c = (offer / ref_stock).min(1.0);
                let above_gate = c / (c + founder.manifest().tunings.chem_saturation) > cfg.teachers.feed_gate;
                let steer = sim.fauna().steer_of(a.id).map_or("unknown", |s| s.name());
                let count = skipped.entry((steer, above_gate)).or_default();
                count.0 += 1;
                count.1 += stock;
            }
            if k == 4 && action.feed > 0.0 { idle_feeding += 1; }
            if cropped { bite_stocks.push(stock); }
        }
        if tick % (60*hz) == 0 {
            let (bites, swallowed) = meals(sim);
            bite_stocks.sort_unstable_by(f64::total_cmp);
            let n = bite_stocks.len();
            let mean = bite_stocks.iter().sum::<f64>() / n.max(1) as f64;
            println!("{},{},{},{},{},{},{},{},{due},{still_due_food},{still_misses},{},{},{n},{mean},{},{unfed_ready},{idle_feeding},{translated_lead},{translated_search}",
                tick/(60*hz), counts.iter().sum::<u64>(), counts[0], counts[1], counts[2], counts[3],
                counts[4], counts[5], bites-base.0, swallowed-base.1, bite_stocks.get(n/2).unwrap_or(&0.0));
        }
    }
    for ((steer, above_gate), (n, stock)) in skipped {
        eprintln!("unchanged hungry mouth, no bite command: {steer} above_gate={above_gate} samples={n} mean_stock_kg={}", stock / n as f64);
    }
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel_sim::experiment_args(&args);
    let pos: Vec<_> = args.iter().filter(|a| !a.contains('=')).collect();
    if pos.len() != 1 && pos.len() != 3 {
        return Err("expected SAVE, or SAVE growth|hourly|frondgrazer|loftstrider MINUTES".into());
    }
    let dir = pos[0];
    let s = saved::load(Path::new(dir), &[])?;
    let mut sim = Sim::ambient(s.world, s.flora, s.fauna, SimConfig::experiment());
    if pos.len() == 1 { stocks(&sim, s.minute); return Ok(()); }
    let minutes = pos[2].parse().map_err(|_| "bad duration")?;
    if !(1..=300).contains(&minutes) { return Err("minutes must be in 1..=300".into()); }
    if pos[1] == "hourly" {
        if minutes % 60 != 0 { return Err("hourly requires complete hours".into()); }
        for offset in (0..minutes).step_by(60) {
            stocks(&sim, s.minute + offset);
            grazer_growth::measure(&mut sim, 60);
        }
        stocks(&sim, s.minute + minutes);
        return Ok(());
    }
    if pos[1] == "growth" { grazer_growth::measure(&mut sim, minutes); return Ok(()); }
    let founder = GRAZERS.into_iter().find(|f| f.name() == pos[1]).ok_or("unknown grazer")?;
    sim.edit(|e| {
        for other in Founder::ALL {
            if other != founder { e.thin(other, 0, 1); }
        }
    });
    access(&mut sim, founder, minutes);
    Ok(())
}
