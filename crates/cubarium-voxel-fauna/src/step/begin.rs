//! The tick's first part: the clock, step 1 (the terrain) and the maintenance pass's driver.

use super::*;

/// **The animal tick's first part**: the clock, the terrain, and maintenance — circadian
/// state, upkeep, the gut and its voiding (dung and gut seeds onto the plant layer's
/// ground), eggs, growth and the packs. Writes the animals and, through the voiding, the
/// plant layer's `ground`.
///
/// ECS-S1b: roster mode, except [`heal`] (component mode over `bodies`, split over `threads`).
pub(crate) fn begin(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, world: &World, flora: &mut Flora, threads: usize) -> TickStart {
    bodies.to_roster(fauna);
    // The tick counter moves first, so `fauna.tick` is the tick this step produces — the
    // flora layer's own rule, and the tick the keyed streams are keyed by.
    fauna.tick += 1;
    let tick = fauna.tick;
    // COLONY C1: the anchored bodies leave the shared phases until the colony phase.
    set_anchored_aside(fauna);
    let view = world.view();
    fauna.world_geometry = Some((f64::from(view.config.width) * view.config.voxel_m, view.config.voxel_m));
    let seed = view.config.seed;
    // Dusk (the egg bank's hour, predation §2.13): the tick the world's daylight first
    // falls below the day line, with the clock on.
    let clock_on = view.config.day.mode != cubarium_voxel::weather::DayMode::Off;
    let daylight = world.life_daylight();
    let dusk = clock_on
        && fauna
            .last_daylight
            .is_some_and(|before| before >= fauna.config.life.day_line)
        && daylight < fauna.config.life.day_line;
    fauna.last_daylight = Some(daylight);
    // LURE: where in the night it is, for the lineages' activity windows.
    fauna.night = if clock_on { crate::NightClock::of(&world.weather().sun()) } else { crate::NightClock::DAY };
    // RHYTHMS-CADENCE: where in the day it is, for the leanings.
    fauna.horizon = if clock_on { crate::Horizon::of(&world.weather().sun()) } else { crate::Horizon::NOON };
    // Contract v3: the day's phase, for the v3 observation's clock.
    fauna.day_phase = if clock_on { world.weather().sun().phase } else { 0.5 };
    let sky = Sky {
        downpour: view.weather.mode == cubarium_voxel::weather::RainMode::Downpour,
        rain_m_per_s: f64::from(view.weather.rain_m_per_s).max(0.0),
        clock_on,
        daylight,
    };

    cubarium_voxel::voxel_phase!(FaunaTerrain, { terrain(fauna, &view) });
    cubarium_voxel::voxel_phase!(FaunaMaintenance, {
        // WX4: who is asleep this tick is settled before anything is paid, so the
        // upkeep, the controller stage and the act all read the same answer.
        crate::pack::renew_dens(fauna, &view, flora.config().species(cubarium_voxel_flora::Species::Glowcap));
        circadian(fauna, &view, &flora.view(), clock_on, daylight);
        rain_latch(fauna, sky.rain_m_per_s);
        maintenance(fauna);
        drain_riders(fauna);
        // The minimal gut: the stomach digests into the room upkeep and the rider's
        // take just made.
        digest(fauna);
        n_pool_step(fauna);
        // ECS-S1b's template port: component mode, then back to the roster.
        heal(fauna, bodies, threads);
        bodies.to_roster(fauna);
        egg_upkeep(fauna);
        let matured = grow(fauna);
        disperse(fauna, &view, flora, &matured, crate::DispersalAt::Adult);
        drop_off_grown(fauna, &view);
        void_guts(fauna, flora);
        glider::void_gut_seeds(fauna, flora);
        // R3: calls, pups' independence, succession and provisioning.
        let pups: Vec<u64> = fauna
            .animals
            .iter()
            .filter(|a| {
                a.pack.is_some_and(|m| m.pup)
                    && a.founder.is_some_and(|f| {
                        let d = fauna.config.founder(f).dispersal;
                        d.enabled && d.at == crate::DispersalAt::Independent
                    })
            })
            .map(|a| a.id)
            .collect();
        crate::pack::upkeep(fauna, &view);
        // SP-NURSE: mothers nurse their dependent young.
        crate::nurse::nurse(fauna, &view);
        let independent: Vec<u64> = pups
            .into_iter()
            .filter(|id| {
                fauna
                    .animals
                    .iter()
                    .any(|a| a.id == *id && a.pack.is_some_and(|m| !m.pup))
            })
            .collect();
        disperse(
            fauna,
            &view,
            flora,
            &independent,
            crate::DispersalAt::Independent,
        );
    });
    TickStart { tick, seed, dusk, sky }
}

/// Step 1: an animal standing on what is no longer a support face leaves the world.
pub(super) fn terrain(fauna: &mut FaunaCore, view: &VoxelView<'_>) {
    if fauna
        .animals
        .iter()
        .all(|a| view.is_support(i64::from(a.site.x), a.site.y, a.site.z))
    {
        return;
    }
    let gone: Vec<Animal> = fauna
        .animals
        .iter()
        .filter(|a| !view.is_support(i64::from(a.site.x), a.site.y, a.site.z))
        .copied()
        .collect();
    fauna
        .animals
        .retain(|a| view.is_support(i64::from(a.site.x), a.site.y, a.site.z));
    for a in &gone {
        // As with a death: the body left the world, so its controller does too.
        fauna.controllers.take(a.id);
        fauna.trapped.remove(&a.id);
        fauna.drop_plans.remove(&a.id);
        fauna.wading.remove(&a.id);
        fauna.flushes.remove(&a.id);
        fauna.book_removed(a);
        fauna.free_riders(a, Some(view));
    }
}
