//! Attribute new leaves to their growing layer in a short plant-only replay. The public
//! ledger gives exact construction by species. It has no layer dimension. Reconstruct
//! gross additions to surviving sources over one plant update, before shed and rebinning.
use std::collections::HashMap;
use cubarium_voxel_fauna::{Founder, TICK_HZ};
use cubarium_voxel_flora::{Site, Species, StandLayer, Trophic, stock_layers};
use cubarium_voxel_sim::Sim;
use super::{GRAZERS, growth_bounds};

#[derive(Hash, PartialEq, Eq)]
enum Source { Stand(u64), Cover(Site, Species) }

struct Leaf {
    species: Species,
    mass: f64,
    limit: f64,
    // Bottom-up rooms and the two height tests before growth at the old wood.
    layers: Vec<(f64, [bool; 2])>,
}

fn census(sim: &Sim, dt: f64) -> HashMap<Source, Leaf> {
    let fv = sim.flora().view();
    let voxel = sim.world().config().voxel_m;
    let bands = GRAZERS.map(|f| sim.fauna().config().founder(f).adult_body().mouth_layers(0, voxel));
    let mut leaves = HashMap::new();
    let mut add = |id: Source, site: Site, sp: Species, wood: f64, mass: f64, area: f64, layers: &mut dyn Iterator<Item=StandLayer>| {
        let sc = fv.config.species(sp);
        if sc.trophic != Trophic::Photo { return; }
        let limit = (sc.alpha * wood - mass).max(0.0).min(sc.foliage_rate * fv.config.productivity_scale * wood * dt);
        let layers = layers.filter(|l| l.kind.bears_foliage()).map(|l| {
            let offset = l.cell - i64::from(site.y);
            ((l.capacity - l.stock).max(0.0) * area, [bands[0].contains(&offset), bands[1].contains(&offset)])
        }).collect();
        leaves.insert(id, Leaf { species: sp, mass, limit, layers });
    };
    for s in fv.stands {
        add(Source::Stand(s.id), s.site, s.species, s.wood, s.foliage, 1.0, &mut fv.layers(s));
    }
    for c in fv.field.cells() {
        for s in &c.stocks {
            let occupied = s.cover * f64::from(c.faces);
            add(Source::Cover(c.site, s.species), c.site, s.species, s.wood, s.foliage, occupied,
                &mut stock_layers(fv.config, c.site, c.faces, s));
        }
    }
    leaves
}

pub fn measure(sim: &mut Sim, minutes: u64) {
    sim.edit(|edit| { for f in Founder::ALL { edit.thin(f, 0, 1); } });
    assert_eq!(sim.fauna().view().animals.len(), 0);
    let stride = u64::from(sim.flora().config().step_every.max(1));
    let hz = u64::from(TICK_HZ);
    let dt = stride as f64 / hz as f64;
    let ticks = minutes * 60 * hz;
    assert!(ticks > 0 && ticks % stride == 0);
    let mut before = census(sim, dt);
    let mut gross = sim.flora().view().ledger.foliage_built;
    let voxel = sim.world().config().voxel_m;
    let bounds = GRAZERS.map(|f| {
        let band = sim.fauna().config().founder(f).adult_body().mouth_layers(0, voxel);
        Species::ALL.map(|sp| growth_bounds(sim.flora().config().species(sp), voxel, &band))
    });
    let mut total = 0.0;
    let mut band_mass = [0.0; 2];
    let mut guaranteed = [0.0; 2];
    let mut possible = [0.0; 2];
    let mut residual = [0.0; 2];
    let mut unallocated = [0.0; 2];
    for _ in 0..ticks/stride {
        let night0 = sim.world().plant_night_scale();
        for _ in 0..stride { sim.step(); }
        let after = census(sim, dt);
        let night = (night0 + sim.world().plant_night_scale()) * 0.5;
        let fv = sim.flora().view();
        let mut attributed = [[0.0; 3]; Species::COUNT];
        for (id, leaf) in &before {
            let Some(next) = after.get(id) else { continue; };
            if next.mass == leaf.mass || leaf.limit <= 0.0 { continue; }
            // Invert the plant step's proportional senescence, and cap by opening leaf
            // demand. Newly established plants and shoots carry biomass into the snapshot.
            let survival = 1.0 - fv.config.species(leaf.species).senescence * night * dt;
            if survival <= 0.0 { continue; }
            let built = (next.mass/survival - leaf.mass).clamp(0.0, leaf.limit);
            let row = &mut attributed[leaf.species.index()];
            row[0] += built;
            let mut left = built;
            for (i, (room, bands)) in leaf.layers.iter().enumerate() {
                let part = if i+1 == leaf.layers.len() { left } else { left.min(*room) };
                for (k, inside) in bands.iter().enumerate() {
                    if *inside { row[1+k] += part; }
                }
                left -= part;
            }
        }
        for sp in Species::ALL {
            if fv.config.species(sp).trophic != Trophic::Photo { continue; }
            let k = sp.index();
            let actual = fv.ledger.foliage_built[k] - gross[k];
            let measured = attributed[k];
            total += actual;
            for b in 0..2 {
                let (all, any) = bounds[b][k];
                if any { possible[b] += actual; }
                if all {
                    guaranteed[b] += actual;
                    band_mass[b] += actual;
                } else if any {
                    // Use the measured split, normalised to this species' actual production.
                    residual[b] += (actual - measured[0]).abs();
                    if measured[0] > 0.0 {
                        band_mass[b] += actual * measured[b+1] / measured[0];
                    } else {
                        unallocated[b] += actual;
                    }
                }
            }
        }
        gross = fv.ledger.foliage_built;
        before = after;
    }
    println!("minutes,gross_kg,frondgrazer_band_kg,loftstrider_band_kg,frondgrazer_mixed_residual,loftstrider_mixed_residual,frondgrazer_unallocated,loftstrider_unallocated,frondgrazer_lower,frondgrazer_upper,loftstrider_lower,loftstrider_upper");
    println!("{minutes},{total},{},{},{},{},{},{},{},{},{},{}", band_mass[0], band_mass[1], residual[0], residual[1], unallocated[0], unallocated[1], guaranteed[0], possible[0], guaranteed[1], possible[1]);
}
