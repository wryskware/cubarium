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
pub(crate) fn burr_carrier(fauna: &(impl crate::live::AsSee + ?Sized), a: &Animal) -> cubarium_voxel_flora::Carrier {
    let fauna = &fauna.see();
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

/// The burr pass: every body handed to [`Flora::carry_burrs`] once a tick, in id order.
///
/// ECS-S5: the bodies are the ones with an entity — a newborn of this tick is a pending
/// spawn (`pending_from`, [`crate::ecs::Bodies::pending_from`]) and carries nothing until
/// the barrier has made it a body. Read from a lane (ECS-S8a): the bodies as the deaths left
/// them.
pub(super) fn burrs(fauna: &Cx<'_>, world: &World, flora: &mut Flora, pending_from: u64) {
    let carriers: Vec<cubarium_voxel_flora::Carrier> = fauna
        .animals
        .iter()
        .take_while(|a| a.id < pending_from)
        .filter(|a| !crate::anchored(a))
        .map(|a| burr_carrier(fauna, a))
        .collect();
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
///
/// The roster-mode loop over [`dry_tick`], for tests; the tick runs the clock in the deaths'
/// component pass ([`deaths`]).
#[cfg(test)]
pub(super) fn desiccation(fauna: &mut crate::Fauna, view: &VoxelView<'_>, sky: &Sky) {
    let (day, raining) = drying_weather(fauna, view, sky);
    fauna.lane(|fauna| for i in 0..fauna.animals.len() {
        let mut a = fauna.animals[i];
        let tick = dry_tick(&fauna.config, view, day, raining, &mut a);
        fauna.animals[i] = a;
        if let Some((night, ashore)) = tick {
            fauna.ledger_mut().amphibious_ticks[night][ashore] += 1;
        }
    });
}

/// The drying clock's weather for this tick: whether it is day and whether rain falls; a
/// rain marks [`FaunaCore::last_rain_tick`] and a rain's start counts a rain episode. WAKE-SUN: the day is twice, the life sun's for
/// how fast a body dries (an amount, evaporation) and the drawn sun's for when it turns back
/// to the water (behaviour).
pub(super) fn drying_weather(fauna: &mut FaunaCore, view: &VoxelView<'_>, sky: &Sky) -> (DryDay, bool) {
    let line = fauna.config.life.day_line;
    let day = DryDay { dries: sky.clock_on && sky.life_daylight >= line, seen: sky.clock_on && sky.daylight >= line };
    let raining = view.is_raining();
    if raining {
        fauna.last_rain_tick = Some(fauna.tick);
    }
    // RS-SEAMS: the rimling's eggs count each rain that begins, so a shower between two of
    // their steps is never missed ([`crate::rimling_eggs::EggBank::note_rain`]).
    fauna.eggs.note_rain(raining);
    (day, raining)
}

/// The drying clock's day ([`drying_weather`]).
#[derive(Clone, Copy, Debug)]
pub(super) struct DryDay {
    /// The life sun is up: a body ashore dries at its day rate.
    pub dries: bool,
    /// The drawn sun is up: a body turns back at its day threshold.
    pub seen: bool,
}

/// [`desiccation`] on one body, its own record only: `Some((by night, ashore))` for the
/// readout when the body is amphibious and on land (the
/// [`crate::FaunaLedger::amphibious_ticks`] cell it counts in), else `None`.
pub(super) fn dry_tick(config: &crate::FaunaConfig, view: &VoxelView<'_>, day: DryDay, raining: bool, me: &mut Animal) -> Option<(usize, usize)> {
    let a = *me;
    let f = a.founder?;
    let phys = config.founder(f);
    let amph = phys.amphibious?;
    let m = &mut me.mobility;
    m.retract_ticks = m.retract_ticks.saturating_sub(1);
    if !amph.on_land {
        m.ashore = false;
        m.thirsty = false;
        return None;
    }
    let (x, y, z) = (i64::from(a.site.x), a.site.y, a.site.z);
    let in_water = a.attached.is_some() || body::water_within(view, x, y, z, phys.water_margin_m);
    if in_water {
        m.dryness = (m.dryness - amph.rehydrate_per_s * DT).max(0.0);
    } else {
        let mut rate = amph.drying_per_s(body::ground_moisture(view, x, y, z));
        if day.dries {
            // A near sun dries harder (SEASONS-YEAR, `WeatherView::life_heat`: 1 at a heat
            // effect of 0).
            rate *= amph.day_drying_factor * f64::from(view.weather.life_heat);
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
    let back_at = if day.seen && !raining { amph.day_return_fraction } else { amph.return_fraction };
    m.thirsty = m.dryness > back_at;
    Some((usize::from(!day.dries), usize::from(!in_water)))
}

/// **Set the anchored bodies aside** (COLONY C1, colony plan §2): every colony body leaves
/// [`Fauna::animals`] for the tick's shared phases — terrain, maintenance and the rest of
/// `begin`, the senses and the controller stage, the act, the strikes, the kicks and the
/// grooming — so none of them sees it or moves it, and none of their per-body loops needs a
/// guard of its own. [`restore_anchored`] puts them back for the colony phase and the deaths.
/// A no-op with no anchored body.
pub(crate) fn set_anchored_aside(fauna: &mut crate::live::Cx<'_>) {
    // A tick begun and never finished left them out: back first, unaged.
    merge_anchored(fauna, false);
    if !fauna.animals.iter().any(crate::anchored) {
        return;
    }
    // ECS-S8a: out of the lane's bodies (unlisted, so no pass or lane sees them), their copies
    // here until they are put back.
    let aside = fauna.animals.set_aside(&crate::anchored);
    fauna.anchored_aside = aside;
}

/// **Put the anchored bodies back** (COLONY C1), in id order, each a tick older (the age
/// `maintenance` gives every other body): their own phase follows, then the deaths, where
/// a colony departs `Aged` past its drawn lifespan or `Starved` under its floor.
pub(crate) fn restore_anchored(fauna: &mut crate::live::Cx<'_>) {
    merge_anchored(fauna, true);
}

/// The set-aside anchored bodies back into the lane's bodies in id order (ECS-S8a: their
/// copies written into their components, listed again), a tick older when `age`.
pub(super) fn merge_anchored(fauna: &mut crate::live::Cx<'_>, age: bool) {
    if fauna.anchored_aside.is_empty() {
        return;
    }
    let mut aside = std::mem::take(&mut fauna.anchored_aside);
    if age {
        for a in &mut aside {
            a.age_ticks = a.age_ticks.saturating_add(1);
        }
    }
    fauna.animals.put_back(aside);
}

/// Whether `a`'s drying clock has reached its lineage's `lethal_fraction`.
pub(super) fn desiccated(config: &crate::FaunaConfig, a: &Animal) -> bool {
    a.founder
        .and_then(|f| config.founder(f).amphibious)
        .is_some_and(|am| am.on_land && a.mobility.dryness >= am.lethal_fraction)
}

/// One body's part of the deaths' component pass, for the serial apply.
pub(super) enum Fate {
    /// A drying-clock tick ashore or in water, by day or night: the
    /// [`crate::FaunaLedger::amphibious_ticks`] cell it counts in.
    Dried(usize, usize),
    /// The body dies, of this.
    Dies(Departure),
}

/// Step 7: the drying clock, then starvation, drowning and old age, and the carrion they
/// leave.
///
/// **ECS-S5, component mode.** Every body's drying clock ([`dry_tick`]), drown count and
/// death check ([`death_check`]) read and write its own body only, so they are one parallel
/// pass over the body components; the readout ticks and the deaths come back sorted by id.
/// The departures — the failed gestations, the bodies and side tables, the corpses to the
/// plant layer, the riders freed — are a serial apply in id order in a lane over the
/// components (ECS-S8a), in the order the old loop made them ([`depart`]). The dead keep their
/// entities, unlisted, until the barrier despawns them ([`crate::ecs::settle`]).
///
/// A newborn of this tick is a pending spawn with no entity yet, so this pass does not see
/// it: its drying clock, drown count and death check start on its first full tick.
pub(super) fn deaths(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, view: &VoxelView<'_>, flora: &mut Flora, sky: &Sky) {
    let (day, raining) = drying_weather(fauna, view, sky);
    let threads = fauna.pool_threads.max(1);
    let config: &crate::FaunaConfig = &fauna.config;
    let day_s = crate::thirst::day_s(view);
    let fates = bodies.each_body(fauna, threads, |_, a, out: &mut crate::ecs::Emit<'_, Fate>| {
        if let Some((night, ashore)) = dry_tick(config, view, day, raining, a) {
            out.push(Fate::Dried(night, ashore));
        }
        // CISTERN-2: a colonist's thirst, its own record only (`crate::thirst`); THIRST-B: a
        // wild drinker's, through the same call (`crate::wild_thirst`).
        crate::thirst::tick(config, day_s, a);
        if let Some(cause) = death_check(config, view, a) {
            out.push(Fate::Dies(cause));
        }
    });
    // ECS-S8a: the departures in a lane, on the components.
    bodies.lane(fauna, |fauna| {
        let mut dying: Vec<(usize, Departure)> = Vec::new();
        let mut i = 0;
        for (id, fate) in fates {
            match fate {
                Fate::Dried(night, ashore) => fauna.ledger_mut().amphibious_ticks[night][ashore] += 1,
                Fate::Dies(cause) => {
                    while fauna.animals[i].id < id {
                        i += 1;
                    }
                    debug_assert_eq!(fauna.animals[i].id, id);
                    // THIRST-B: a wild body dead of thirst, in its lineage's books.
                    if cause == Departure::Desiccation
                        && crate::wild_thirst::lethal(&fauna.config, &fauna.animals[i])
                        && let Some(f) = fauna.animals[i].founder
                    {
                        fauna.ledger_mut().thirst.deaths[f.index()] += 1;
                    }
                    dying.push((i, cause));
                }
            }
        }
        depart(fauna, view, flora, dying);
        // REMAINS: the dead bodies rot and the spent ones end, after this tick's deaths.
        crate::remains::step(fauna, flora, view);
    });
}

/// One body's drown count and death check (its own record only): the cause it dies of
/// this tick, or `None`.
///
/// A founder drowns **by its own height and over time** (package mobility, decision 3):
/// each tick the water over its feet is deeper than its drown depth advances its count, any
/// other tick resets it, and it drowns when the count reaches the lineage's `drown_ticks`.
/// A body with no lineage keeps the instant rule on `drown_depth_m`.
///
/// The cause is read off the same clauses the rule is made of, in the order the rule reads
/// them: this is a label on an existing decision, not a second decision. A body that
/// satisfies both starvation and drowning is `Starved`, which the `else if` fixes explicitly.
pub(super) fn death_check(config: &crate::FaunaConfig, view: &VoxelView<'_>, me: &mut Animal) -> Option<Departure> {
    let a = *me;
    let sc = body::effective_config(config, &a);
    // A rider is on its host's back, above the water its host wades: its fate there
    // is its host's (parasite §2). COLONY C1: a colony nest is in its host's crown or on
    // its vine, never under water.
    let drowning = if a.attached.is_some() || crate::anchored(&a) {
        me.mobility.submerged_ticks = 0;
        false
    } else if let Some(founder) = a.founder {
        let phys = config.founder(founder);
        let geometry = phys.body_at(a.body);
        // An aquatic body (roster R2b) never drowns.
        let under = !phys.aquatic && water_over_feet(view, &a) > phys.drown_depth_m(&geometry);
        let m = &mut me.mobility;
        m.submerged_ticks = if under { m.submerged_ticks + 1 } else { 0 };
        m.submerged_ticks >= phys.drown_ticks()
    } else {
        view.water_depth_m(i64::from(a.site.x), a.site.y, a.site.z) > sc.drown_depth_m
    };
    let a = &*me;
    // PUP: a pup of a lineage whose pups live on their reserve starves when it is
    // spent and its stomach is empty.
    let pup_spent = crate::social::dependent(config, a)
        && a.founder.and_then(|f| config.founder(f).pack).is_some_and(|t| t.pup_starves_on_empty)
        && !(a.reserve > 0.0)
        && !(a.fuel > 0.0)
        && !(a.stomach.organic() > 0.0);
    if a.body < sc.body_min || pup_spent {
        Some(Departure::Starved)
    } else if drowning {
        Some(Departure::Drowned)
    } else if desiccated(config, a) || crate::thirst::lethal(config, a) {
        // CISTERN-2: a colonist dead of thirst is desiccated too: it died for want of water.
        // THIRST-B: so is a wild drinker (`crate::thirst::lethal` sends it to `wild_thirst`).
        Some(Departure::Desiccation)
    } else if a.lifespan_ticks > 0 && a.age_ticks >= a.lifespan_ticks {
        Some(Departure::Aged)
    } else if a.wound >= 1.0 {
        // DROP: a hit that wounds to 1 kills at once (`apply_hit`); a wound of 1 here
        // is a jump down's.
        Some(Departure::Fell)
    } else {
        None
    }
}

/// **The departures** of `dying` (roster index and cause, in id order), serially, on the
/// roster: the escrows lost, the rows and their side tables gone, the corpses to the plant
/// layer in id order, then each host's riders freed where it fell.
pub(super) fn depart(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, dying: Vec<(usize, Departure)>) {
    if dying.is_empty() {
        return;
    }
    // A body that dies carrying an escrow loses the gestation first: the loss fraction
    // is respired and the rest is back in the reserve before the corpse is weighed, so
    // "the rest returns to the reserve (or the corpse)" is one path and not two.
    for &(i, cause) in &dying {
        let rule = body::effective_config(&fauna.config, &fauna.animals[i]).reproduction;
        fail_gestation(fauna, i, &rule);
        // BELLWING-LIFE: her nest fails to the litter at the nest, not with her corpse.
        crate::nesting::book_death(fauna, i, cause);
        crate::nesting::lose_nest(fauna, flora, i);
    }
    let dead: Vec<(Animal, Departure)> = dying
        .iter()
        .map(|&(i, cause)| (fauna.animals[i], cause))
        .collect();
    let ids: Vec<u64> = dead.iter().map(|(a, _)| a.id).collect();
    fauna.animals.retain(|a| !ids.contains(&a.id));
    // BONDS stage 1: the survivors forget the dead (a widowed mate may pair again).
    crate::bonded::forget_dead(fauna, &ids);
    for id in &ids {
        // A dead body's controller goes with it. Ids are never reused, so a table that
        // only ever grows is a leak once the world breeds and buries.
        fauna.controllers.take(*id);
        // ECS-S7a: its side state goes at the barrier, with its entity.
    }
    for (a, cause) in &dead {
        sp_miss_depart(fauna, a, *cause);
        if crate::pack::hound(&fauna.config, a) && crate::social::dependent(&fauna.config, a) {
            if *cause == Departure::Starved {
                fauna.ledger_mut().pups_starved += 1;
            } else {
                fauna.ledger_mut().pups_lost_other += 1;
            }
        }
        // COLONY C2: an anchored body's corpse, its workers, brood and pool, goes to its host
        // site's litter: no carrion and no carcass record (colony plan §2).
        if crate::anchored(a) {
            crate::colony::bury(fauna, flora, a, *cause);
            continue;
        }
        bury_corpse(fauna, flora, a, *cause, view);
    }
    // A host's riders are freed where it fell, whatever their size (parasite §5).
    for (a, _) in &dead {
        fauna.free_riders(a, Some(view));
    }
}
