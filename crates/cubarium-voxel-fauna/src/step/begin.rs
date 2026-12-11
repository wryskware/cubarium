//! The tick's first part: the clock, step 1 (the terrain) and the maintenance pass's driver.

use super::*;

/// **The animal tick's first part**: the clock, the terrain, and maintenance — circadian
/// state, upkeep, the gut and its voiding (dung and gut seeds onto the plant layer's
/// ground), eggs, growth and the packs. Writes the animals and, through the voiding, the
/// plant layer's `ground`.
///
/// ECS-S2: the per-body stages run in **component mode**, each over `bodies` (split over
/// `threads`) with its shared writes applied in id order after: the circadian state, the rain
/// latch, upkeep, the riders' take, digestion, the N pool, healing, growth, the gut's and the
/// gut seeds' voids and nursing. ECS-S8a: the stages that add or remove bodies or reach across
/// a pack run in **lanes** (`crate::live`), on the components too: the anchored set-aside, the
/// terrain and the dens in one before the passes, then dispersal, the drop-offs and host
/// seeks and the pack upkeep in one after nursing. The passes read the other bodies from the
/// roster gathered after the first lane (the frozen point the old scatter was).
pub(crate) fn begin(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, world: &World, flora: &mut Flora, threads: usize) -> TickStart {
    // The tick counter moves first, so `fauna.tick` is the tick this step produces — the
    // flora layer's own rule, and the tick the keyed streams are keyed by.
    fauna.tick += 1;
    let tick = fauna.tick;
    // LOAD-EQUAL: the calls past every cooldown forgotten (no answer reads them again).
    crate::calls::forget_cooled(fauna);
    let view = world.view();
    // LOAD-EQUAL: a loaded scent field not yet on its terrain (a layer that skipped
    // `Fauna::prepare_routes`) takes its levels now, when the terrain is still the save's.
    if fauna.scent.has_loaded() {
        fauna.scent.adopt_loaded(&view);
    }
    fauna.world_geometry = Some((f64::from(view.config.width) * view.config.voxel_m, view.config.voxel_m));
    fauna.world_wrap = Some(view.config.wrap_m());
    let seed = view.config.seed;
    // WAKE-SUN (Wrysk 2026-12-07): the animals live by the sun in the sky, the season's
    // drawn sun ([`World::drawn_sun`]): their waking, sleeping, windows, lure and dusk, and
    // what they see of the light. Only the drying (an amount, evaporation) keeps the life
    // sun, as the plants do.
    let clock_on = view.config.day.mode != cubarium_voxel::weather::DayMode::Off;
    let sun = world.drawn_sun();
    let daylight = if clock_on { sun.daylight } else { 1.0 };
    // Dusk (the egg bank's hour, predation §2.13): the tick the drawn daylight first falls
    // below the day line, with the clock on.
    let dusk = clock_on
        && fauna
            .last_daylight
            .is_some_and(|before| before >= fauna.config.life.day_line)
        && daylight < fauna.config.life.day_line;
    fauna.last_daylight = Some(daylight);
    // LURE: where in the night it is, for the lineages' activity windows.
    fauna.night = if clock_on { crate::NightClock::of(&sun) } else { crate::NightClock::DAY };
    // RHYTHMS-CADENCE: where in the day it is, for the leanings.
    fauna.horizon = if clock_on { crate::Horizon::of(&sun) } else { crate::Horizon::NOON };
    // Contract v3: the day's phase, for the v3 observation's clock.
    fauna.day_phase = if clock_on { sun.phase } else { 0.5 };
    let game_second_s = crate::flight::sim_seconds_per_game_second(&view.config.day);
    let sky = Sky {
        downpour: view.weather.mode == cubarium_voxel::weather::RainMode::Downpour,
        rain_m_per_s: f64::from(view.weather.rain_m_per_s).max(0.0) * game_second_s,
        clock_on,
        daylight,
        life_daylight: world.life_daylight(),
    };

    let glowcap = flora.config().species(cubarium_voxel_flora::Species::Glowcap);
    bodies.lane(fauna, |cx| {
        // COLONY C1: the anchored bodies leave the shared phases until the colony phase.
        set_anchored_aside(cx);
        cubarium_voxel::voxel_phase!(FaunaTerrain, {
            terrain(cx, &view);
            // REMAINS: the dead bodies on the ground as it is now, before any mouth reads them.
            crate::remains::settle(cx, &view);
        });
        cubarium_voxel::voxel_phase!(FaunaMaintenance, { crate::pack::renew_dens(cx, &view, glowcap) });
    });
    cubarium_voxel::voxel_phase!(FaunaMaintenance, {
        // ECS-S8a: the frozen point the passes read the other bodies from (after the
        // terrain and the dens, as the old scatter was).
        cubarium_voxel::voxel_seq!(spots, "maint.frozen");
        bodies.to_frozen(fauna);
        // WX4: who is asleep this tick is settled before anything is paid, so the
        // upkeep, the controller stage and the act all read the same answer.
        cubarium_voxel::voxel_seq_next!(spots, "maint.circadian");
        circadian(fauna, bodies, &view, &flora.view(), clock_on, daylight, threads);
        cubarium_voxel::voxel_seq_next!(spots, "maint.passes");
        rain_latch(fauna, bodies, sky.rain_m_per_s, game_second_s, threads);
        maintenance(fauna, bodies, threads);
        drain_riders(fauna, bodies, threads);
        // The minimal gut: the stomach digests into the room upkeep and the rider's
        // take just made.
        digest(fauna, bodies, threads);
        n_pool_step(fauna, bodies, threads);
        heal(fauna, bodies, threads);
        // The dormant eggs are the clutches', not bodies: either mode.
        egg_upkeep(&mut bodies.apply(fauna));
        let matured = grow(fauna, bodies, threads);
        // ECS-S2: the voids and nursing before dispersal and the drop-offs (they were after
        // them), so they share the component-mode run.
        cubarium_voxel::voxel_seq_next!(spots, "maint.voids_nurse");
        void_guts(fauna, bodies, flora, threads);
        glider::void_gut_seeds(fauna, bodies, flora, threads);
        // SP-NURSE: mothers nurse their dependent young.
        crate::nurse::nurse(fauna, bodies, &view, threads);
        cubarium_voxel::voxel_seq_next!(spots, "maint.lane");
        // A lane from here (ECS-S8a): bodies leave, riders step off, packs change.
        bodies.lane(fauna, |fauna| {
            disperse(fauna, &view, flora, &matured, crate::DispersalAt::Adult);
            drop_off_grown(fauna, &view);
            // R3 (BONDS stage 1): mate choice, the dens and provisioning; the young that come of
            // age this tick disperse where their lineage disperses then.
            let independent: Vec<u64> = fauna
                .animals
                .iter()
                .filter(|a| {
                    crate::pack::came_of_age(&fauna.config, a)
                        && a.founder.is_some_and(|f| {
                            let d = fauna.config.founder(f).dispersal;
                            d.enabled && d.at == crate::DispersalAt::Independent
                        })
                })
                .map(|a| a.id)
                .collect();
            crate::pack::upkeep(fauna, &view);
            disperse(
                fauna,
                &view,
                flora,
                &independent,
                crate::DispersalAt::Independent,
            );
        });
    });
    // ECS-S8a: the frozen point the read side reads (gathered here, so a split tick's caller
    // reads the roster between the parts).
    bodies.to_frozen(fauna);
    TickStart { tick, seed, dusk, sky }
}

/// Step 1: **an animal whose support face was dug away falls** to the floor below it in its
/// column (colony P1 J-DIG-BUILD; the parent's call, 2026-10-21: a body never vanishes when its
/// ground is dug), each body reading the terrain as its own lineage does (DOOR-ROUTE): a walker
/// lands there through DROP's landing (`jump.rs`: the drop's wound beyond its step down,
/// softened by water deeper than it wades, booked as a drop; a wound of 1 is `Fell`), a perched
/// flyer goes over to flight's falling motion. An animal still standing on what is no longer a
/// support face — its face covered, or nothing below it — leaves the world, as before.
pub(super) fn terrain(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>) {
    // DOOR-ROUTE: a body stands on a support face as its own lineage reads the terrain
    // (`crate::passage_view`): the floor under a doorway holds the colonist, whose motor
    // walks it, and no one else.
    let open = view.doors_open();
    let view_of = |a: &Animal| if a.founder.is_some_and(crate::Founder::passes_doors) { &open } else { view };
    // Flight owns its height and landing; the remembered ground face is not support.
    let in_air = |a: &Animal| matches!(a.mobility.mode, crate::MobilityMode::Fly | crate::MobilityMode::Glide) || a.mobility.falling;
    let supported = |a: &Animal| in_air(a) || view_of(a).is_support(i64::from(a.site.x), a.site.y, a.site.z);
    if fauna.animals.iter().all(supported) {
        return;
    }
    let config = fauna.config.clone();
    let v = view.config.voxel_m;
    let mut dropped: Vec<(u64, usize, f64, f64)> = Vec::new();
    for a in fauna.animals.iter_mut() {
        let own = view_of(a);
        let (x, y, z) = (i64::from(a.site.x), a.site.y, a.site.z);
        if in_air(a) || own.is_support(x, y, z) || own.is_solid(x, y, z) {
            continue;
        }
        let Some(land) = (0..y).rev().find(|&ly| own.is_support(x, ly, z)) else { continue };
        let land = Site { x: a.site.x, y: land, z: a.site.z };
        if a.mobility.mode == crate::MobilityMode::Perched {
            a.mobility.mode = crate::MobilityMode::Fly;
            a.mobility.perch = None;
            a.mobility.falling = true;
            a.site = land;
            continue;
        }
        let (k, w, drop_m) = match a.founder {
            Some(f) => {
                let phys = config.founder(f);
                let depth = own.water_depth_m(x, land.y, land.z);
                let drop_m = if depth > phys.wade_depth_m(&phys.body_at(a.body)) {
                    (crate::surface_m(y, v) - (crate::surface_m(land.y, v) + depth)).max(0.0)
                } else {
                    f64::from(y - land.y) * v
                };
                (Some(f.index()), phys.drop.wound(phys, drop_m), drop_m)
            }
            None => (None, 0.0, f64::from(y - land.y) * v),
        };
        a.site = land;
        a.pose.y_m = crate::surface_m(land.y, v);
        a.wound += w;
        if let Some(k) = k {
            dropped.push((a.id, k, drop_m, w));
        }
    }
    for (id, k, drop_m, w) in dropped {
        fauna.side.drop_plans.remove(&id);
        fauna.side.trapped.remove(&id);
        let l = fauna.ledger_mut();
        l.drops_by_founder[k] += 1;
        l.drop_m_by_founder[k] += drop_m;
        l.drop_wound_by_founder[k] += w;
    }
    if fauna.animals.iter().all(supported) {
        return;
    }
    let gone: Vec<Animal> = fauna.animals.iter().filter(|a| !supported(a)).copied().collect();
    fauna.animals.retain(supported);
    for a in &gone {
        // As with a death: the body left the world, so its controller does too.
        fauna.controllers.take(a.id);
        fauna.side.trapped.remove(&a.id);
        fauna.side.drop_plans.remove(&a.id);
        fauna.side.wading.remove(&a.id);
        fauna.side.flushes.remove(&a.id);
        fauna.ledger_mut().book_removed(a);
        fauna.free_riders(a, Some(view));
    }
}
