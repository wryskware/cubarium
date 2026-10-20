//! Step 7, death: drying, drowning and starvation, the anchored bodies, and the burr pass.

use super::*;

/// **Whether a body is on the ground** for the burr pass: walking on its support face, or
/// perched on a ground face; not flying, gliding, climbing a stem or a wall, perched in a
/// crown, or riding a host.
pub(crate) fn grounded(a: &Animal) -> bool {
    // COLONY C1: a colony nest is up in its host (and carries no burrs).
    if a.attached.is_some() || crate::anchored(a) {
        return false;
    }
    match a.mobility.mode {
        crate::MobilityMode::Ground => true,
        crate::MobilityMode::Perched => {
            matches!(a.mobility.perch, Some(p) if matches!(p.anchor, crate::PerchAnchor::Face(_)))
        }
        _ => false,
    }
}

/// One body as the plant layer's burr pass sees it ([`cubarium_voxel_flora::Carrier`]):
/// its face, its place, whether it is on the ground, and its lineage's coat factor (0 for a
/// body with no lineage).
pub(crate) fn burr_carrier(fauna: &FaunaCore, a: &Animal) -> cubarium_voxel_flora::Carrier {
    let coat = a.founder.map_or(0.0, |f| fauna.config.founder(f).burr_coat);
    cubarium_voxel_flora::Carrier {
        id: a.id,
        site: a.site,
        x_m: a.pose.x,
        z_m: a.pose.z,
        grounded: grounded(a),
        coat,
    }
}

/// The burr pass: every body handed to [`Flora::carry_burrs`] once a tick.
pub(super) fn burrs(fauna: &FaunaCore, world: &World, flora: &mut Flora) {
    let carriers: Vec<cubarium_voxel_flora::Carrier> =
        fauna.animals.iter().filter(|a| !crate::anchored(a)).map(|a| burr_carrier(fauna, a)).collect();
    flora.carry_burrs(world, &carriers);
}

/// The standing water over a body's feet, metres: the water on its face on the ground;
/// on a wall, the water on the lower face less the feet's height over it (up a wall from
/// a flooded foot it climbs out; down a cliff into a pool it goes under as it nears the
/// foot).
pub(super) fn water_over_feet(view: &VoxelView<'_>, a: &Animal) -> f64 {
    let depth = |s: Site| view.water_depth_m(i64::from(s.x), s.y, s.z);
    // A flyer's feet are at its base, over the support face below it (F1).
    if matches!(a.mobility.mode, crate::MobilityMode::Fly | crate::MobilityMode::Perched) {
        return depth(a.site) - (a.pose.y_m - crate::surface_m(a.site.y, view.config.voxel_m));
    }
    match a.mobility.climb {
        None => depth(a.site),
        Some(c) if c.ascending => depth(c.from) - c.progress_m,
        Some(c) => depth(c.to) - (c.rise_m - c.progress_m),
    }
}

/// **The drying clock** (AMPHIBIOUS-SNAIL, [`crate::Amphibious`]): every amphibious body's
/// retraction counts down; one allowed on land rehydrates in water (standing water
/// within its `water_margin_m`, or riding) and dries out of it at the rate its face's
/// [`body::ground_moisture`] sets, times the day factor while the sun is up (clock on,
/// daylight at or above the day line) and the rain factor while rain falls. The
/// readouts count its ticks in water and ashore, by day and by night.
pub(super) fn desiccation(fauna: &mut FaunaCore, view: &VoxelView<'_>, sky: &Sky) {
    let day = sky.clock_on && sky.daylight >= fauna.config.life.day_line;
    let raining = view.is_raining();
    if raining {
        fauna.last_rain_tick = Some(fauna.tick);
    }
    for i in 0..fauna.animals.len() {
        let a = fauna.animals[i];
        let Some(f) = a.founder else { continue };
        let phys = fauna.config.founder(f);
        let Some(amph) = phys.amphibious else { continue };
        let m = &mut fauna.animals[i].mobility;
        m.retract_ticks = m.retract_ticks.saturating_sub(1);
        if !amph.on_land {
            m.ashore = false;
            m.thirsty = false;
            continue;
        }
        let (x, y, z) = (i64::from(a.site.x), a.site.y, a.site.z);
        let in_water = a.attached.is_some() || body::water_within(view, x, y, z, phys.water_margin_m);
        if in_water {
            m.dryness = (m.dryness - amph.rehydrate_per_s * DT).max(0.0);
        } else {
            let mut rate = amph.drying_per_s(body::ground_moisture(view, x, y, z));
            if day {
                rate *= amph.day_drying_factor;
            }
            if raining {
                rate *= amph.rain_drying_factor;
            }
            if rate.is_finite() {
                m.dryness += rate * DT;
            } else {
                m.dryness = amph.lethal_fraction;
            }
        }
        m.ashore = !in_water;
        let back_at = if day && !raining { amph.day_return_fraction } else { amph.return_fraction };
        m.thirsty = m.dryness > back_at;
        fauna.ledger.amphibious_ticks[usize::from(!day)][usize::from(!in_water)] += 1;
    }
}

/// **Set the anchored bodies aside** (COLONY C1, colony plan §2): every colony body leaves
/// [`Fauna::animals`] for the tick's shared phases — terrain, maintenance and the rest of
/// `begin`, the senses and the controller stage, the act, the strikes, the kicks and the
/// grooming — so none of them sees it or moves it, and none of their per-body loops needs a
/// guard of its own. [`restore_anchored`] puts them back for the colony phase and the deaths.
/// A no-op with no anchored body.
pub(crate) fn set_anchored_aside(fauna: &mut FaunaCore) {
    // A tick begun and never finished left them out: back first, unaged.
    merge_anchored(fauna, false);
    if !fauna.animals.iter().any(crate::anchored) {
        return;
    }
    let (aside, rest): (Vec<Animal>, Vec<Animal>) = std::mem::take(&mut fauna.animals).into_iter().partition(crate::anchored);
    fauna.animals = rest;
    fauna.anchored_aside = aside;
}

/// **Put the anchored bodies back** (COLONY C1), in id order, each a tick older (the age
/// `maintenance` gives every other body): their own phase follows, then the deaths, where
/// a colony departs `Aged` past its drawn lifespan or `Starved` under its floor.
pub(crate) fn restore_anchored(fauna: &mut FaunaCore) {
    merge_anchored(fauna, true);
}

/// The set-aside anchored bodies back into [`Fauna::animals`] in id order, a tick older when
/// `age`.
pub(super) fn merge_anchored(fauna: &mut FaunaCore, age: bool) {
    if fauna.anchored_aside.is_empty() {
        return;
    }
    let mut aside = std::mem::take(&mut fauna.anchored_aside);
    if age {
        for a in &mut aside {
            a.age_ticks = a.age_ticks.saturating_add(1);
        }
    }
    let rest = std::mem::take(&mut fauna.animals);
    let mut merged = Vec::with_capacity(rest.len() + aside.len());
    let (mut r, mut s) = (rest.into_iter().peekable(), aside.into_iter().peekable());
    loop {
        let next = match (r.peek(), s.peek()) {
            (Some(x), Some(y)) => if x.id < y.id { r.next() } else { s.next() },
            (Some(_), None) => r.next(),
            (None, Some(_)) => s.next(),
            (None, None) => break,
        };
        merged.extend(next);
    }
    fauna.animals = merged;
}

/// Whether `a`'s drying clock has reached its lineage's `lethal_fraction`.
pub(super) fn desiccated(config: &crate::FaunaConfig, a: &Animal) -> bool {
    a.founder
        .and_then(|f| config.founder(f).amphibious)
        .is_some_and(|am| am.on_land && a.mobility.dryness >= am.lethal_fraction)
}

/// Step 7: starvation, drowning and old age, and the carrion they leave.
pub(super) fn deaths(fauna: &mut FaunaCore, view: &VoxelView<'_>, flora: &mut Flora) {
    // A founder drowns **by its own height and over time** (package mobility, decision
    // 3): each tick the water over its feet is deeper than its drown depth advances its
    // count, any other tick resets it, and it drowns when the count reaches the lineage's
    // `drown_ticks`. A body with no lineage keeps the instant rule on `drown_depth_m`.
    let mut drowning: Vec<bool> = Vec::with_capacity(fauna.animals.len());
    for i in 0..fauna.animals.len() {
        let a = fauna.animals[i];
        let sc = body::effective_config(&fauna.config, &a);
        // A rider is on its host's back, above the water its host wades: its fate there
        // is its host's (parasite §2). COLONY C1: a colony nest is in its host's crown or on
        // its vine, never under water.
        if a.attached.is_some() || crate::anchored(&a) {
            fauna.animals[i].mobility.submerged_ticks = 0;
            drowning.push(false);
            continue;
        }
        let Some(founder) = a.founder else {
            drowning.push(
                view.water_depth_m(i64::from(a.site.x), a.site.y, a.site.z) > sc.drown_depth_m,
            );
            continue;
        };
        let phys = fauna.config.founder(founder);
        let geometry = phys.body_at(a.body);
        // An aquatic body (roster R2b) never drowns.
        let under = !phys.aquatic && water_over_feet(view, &a) > phys.drown_depth_m(&geometry);
        let m = &mut fauna.animals[i].mobility;
        m.submerged_ticks = if under { m.submerged_ticks + 1 } else { 0 };
        drowning.push(m.submerged_ticks >= phys.drown_ticks());
    }
    // The cause is read off the same two clauses the rule is made of, in the order the
    // rule reads them: this is a label on an existing decision, not a second decision.
    // A body that satisfies both is `Starved`, which the `else if` fixes explicitly.
    let dying: Vec<(usize, Departure)> = fauna
        .animals
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let sc = body::effective_config(&fauna.config, a);
            // PUP: a pup of a lineage whose pups live on their reserve starves when it is
            // spent and its stomach is empty.
            let pup_spent = a.pack.is_some_and(|m| m.pup)
                && a.founder.and_then(|f| fauna.config.founder(f).pack).is_some_and(|t| t.pup_starves_on_empty)
                && !(a.reserve > 0.0)
                && !(a.fuel > 0.0)
                && !(a.stomach.organic() > 0.0);
            if a.body < sc.body_min || pup_spent {
                Some((i, Departure::Starved))
            } else if drowning[i] {
                Some((i, Departure::Drowned))
            } else if desiccated(&fauna.config, a) {
                Some((i, Departure::Desiccation))
            } else if a.lifespan_ticks > 0 && a.age_ticks >= a.lifespan_ticks {
                Some((i, Departure::Aged))
            } else if a.wound >= 1.0 {
                // DROP: a hit that wounds to 1 kills at once (`apply_hit`); a wound of 1 here
                // is a jump down's.
                Some((i, Departure::Fell))
            } else {
                None
            }
        })
        .collect();
    if dying.is_empty() {
        return;
    }
    // A body that dies carrying an escrow loses the gestation first: the loss fraction
    // is respired and the rest is back in the reserve before the corpse is weighed, so
    // "the rest returns to the reserve (or the corpse)" is one path and not two.
    for &(i, _) in &dying {
        let rule = body::effective_config(&fauna.config, &fauna.animals[i]).reproduction;
        fail_gestation(fauna, i, &rule);
    }
    let dead: Vec<(Animal, Departure)> = dying
        .iter()
        .map(|&(i, cause)| (fauna.animals[i], cause))
        .collect();
    let ids: Vec<u64> = dead.iter().map(|(a, _)| a.id).collect();
    fauna.animals.retain(|a| !ids.contains(&a.id));
    for id in &ids {
        // A dead body's controller goes with it. Ids are never reused, so a table that
        // only ever grows is a leak once the world breeds and buries.
        fauna.controllers.take(*id);
        fauna.trapped.remove(id);
        fauna.drop_plans.remove(id);
        fauna.wading.remove(id);
        fauna.flushes.remove(id);
        fauna.forage.remove(id);
        fauna.rove.remove(id);
        fauna.nest_trips.remove(id);
    }
    for (a, cause) in &dead {
        sp_miss_depart(fauna, a, *cause);
        if a.pack.is_some_and(|m| m.pup) {
            if *cause == Departure::Starved {
                fauna.ledger.pups_starved += 1;
            } else {
                fauna.ledger.pups_lost_other += 1;
            }
        }
        // COLONY C2: an anchored body's corpse, its workers, brood and pool, goes to its host
        // site's litter: no carrion and no carcass record (colony plan §2).
        if crate::anchored(a) {
            crate::colony::bury(fauna, flora, a, *cause);
            continue;
        }
        bury_corpse(fauna, flora, a, *cause);
    }
    // A host's riders are freed where it fell, whatever their size (parasite §5).
    for (a, _) in &dead {
        fauna.free_riders(a, Some(view));
    }
}
