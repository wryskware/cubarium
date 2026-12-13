//! Step 4's read side, first part: the controller stage's entry, the remote senses and the occupancy windows every observation reads.

use super::*;

/// Whether body `a` is sampled at its **first** controller sampling this tick, the one
/// whose prior-interval feedback is cleared: a free, awake founder whose age is its
/// manifest's cadence (so it is due: [`controllers`]' filter, without the dry-run's `only`).
fn first_sampling(config: &crate::FaunaConfig, a: &Animal) -> bool {
    let Some(founder) = a.founder else { return false };
    a.state != State::Asleep
        && a.attached.is_none()
        && a.age_ticks % founder.manifest().cadence_ticks() == 0
        && a.age_ticks == config.manifest(founder).cadence_ticks()
}

/// Step 4, before the windows: **the first sampling's feedback is zero**.
///
/// "Initial intake/loss/motion feedback is zero" (the plan's manifest rules). The ticks
/// before a body's *first* sampling are not an interval it acted in: it held nothing, so
/// there is nothing to report back about an action, and the upkeep it paid while standing
/// there is not feedback. Clear the accumulator before the first observation is built.
///
/// This was invisible until P2-C. A founder used to arrive with a full reserve, so those
/// ticks' maintenance came out of the reserve, `structural_loss` was never incremented, and
/// channel 3 read zero by accident. A hungry founder pays upkeep out of its structure from
/// tick one (P2-T finding 3).
///
/// ECS-S6, **in component mode**: each body clears its own feedback from its own state and
/// the frozen config ([`Bodies::each_body`]); nothing is handed to an apply. It runs only on a
/// tick where the roster holds such a body (a body's first sampling comes once, so most ticks
/// skip it and its mode switch). A body's feedback is read only by its own observation and
/// the rules after it, never by the windows or the field, so clearing it before them, and
/// before the dry-run teachers' copy is taken (`crate::dry::before`, which then carries it),
/// is what clearing it inside the stage was.
pub(crate) fn first_feedback(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>) {
    let config: &crate::FaunaConfig = &fauna.config;
    if !bodies.roster().iter().any(|a| first_sampling(config, a)) {
        return;
    }
    let config: &crate::FaunaConfig = &fauna.config;
    // A field reset per body: one thread does it faster than the pool's split would.
    let _: Vec<(u64, ())> = bodies.each_body(fauna, 1, |_, a, _| {
        if first_sampling(config, a) {
            a.founder_state.feedback = IntervalFeedback::default();
        }
    });
}

#[cfg(test)]
thread_local! {
    /// BELLWING-T1's comparison arm: every perched flyer casts its fan, as before.
    pub(crate) static FANLESS_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn fanless_off() -> bool {
    FANLESS_OFF.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn fanless_off() -> bool {
    false
}

/// Step 4: the **controller stage** — sample every free, awake founder whose controller period is
/// due, consume its prior-interval feedback into the observation, and hold the resolved
/// actions until the next sampling.
///
/// This is the tick's one sampling point, and it is shared: it runs inside the fauna
/// tick, after maintenance and age, before any motion or feeding, and every driver —
/// the live schedule, the static arena, an ES episode harness — reaches it through
/// [`Fauna::step`]. A post-tick sampler is not this stage. Every controller of the tick
/// reads the same pre-action state.
///
/// **Read side, then write side.** The read side — the occupancy windows, every due body's
/// observation and its controller's answer — reads only and runs on the compute pool
/// with `threads`. The senses' writes follow, serially. FAUNA-PAR: the write side — the
/// reflexes, the intent records and the held actions ([`decide`]) — is decided for every due
/// body side by side on the pool too, each against the layer as it stands after the senses'
/// writes and its own body ([`crate::own`]); the decisions' writes are applied in body order;
/// a decision that reached a rule still on the live layer (the Veilhound's pack tactic, the
/// lanternjaw's patrol, the seedporter's catch) or a cold cache is thrown away and the body
/// decided again after, serially, in body order. The world does not depend on `threads`.
pub(crate) fn controllers(
    fauna: &mut FaunaCore,
    bodies: &mut Bodies<'_, '_>,
    view: &VoxelView<'_>,
    flora: &Flora,
    mut senses: Option<&mut crate::Senses>,
    sky: &Sky,
    threads: usize,
    only: Option<&[u64]>,
) {
    #[cfg(feature = "profile")]
    let mut timer = cubarium_voxel::profile::start(cubarium_voxel::profile::Phase::FaunaWindows);
    // SENSES-CORE: the live lineages' remote senses, staggered by id, before any controller
    // of the tick reads a record.
    // ECS-S8b: they read the frozen view and write side state and the books, in an apply over
    // it (`Bodies::frozen_lane`); the side writes are on the bodies when it closes.
    bodies.frozen_lane(fauna, |fauna| {
        cubarium_voxel::voxel_spot!("windows.sense_pass", { crate::perception::sense_pass(fauna, view, sky.clock_on, sky.daylight, threads) });
        // CONTRACTS: the calls emitted since the last tick, heard by their own range, asleep too.
        cubarium_voxel::voxel_spot!("windows.calls_hear", { crate::calls::hear(fauna, view) });
        cubarium_voxel::voxel_spot!("windows.places_refresh", { crate::places::refresh(fauna, view, &flora.view(), sky) });
        // VH-TEACH: the den route fields the observations' `Reach.den` reads, current with the
        // route graphs as last built (no graph is built here). BONDS stage 1: the dens are the
        // bodies' own, read from their place memory.
        cubarium_voxel::voxel_spot!("windows.den_paths", { crate::pack::warm_den_paths(fauna) });
    });
    cubarium_voxel::voxel_seq!(spots, "windows.due_and_flags");
    let animals: &[Animal] = bodies.roster();
    let seen = bodies.frozen(fauna);
    let due: Vec<usize> = animals
        .iter()
        .enumerate()
        .filter(|(_, a)| {
            let Some(founder) = a.founder else {
                return false;
            };
            // An asleep body's controller is not consulted.
            // A rider has no controller of its own while it rides (parasite §2).
            a.state != State::Asleep
                && a.attached.is_none()
                && (a.age_ticks % founder.manifest().cadence_ticks() == 0
                    || (a.drink_goal.is_some() && crate::vigil::pressing_since(&seen, a, fauna.tick, view)))
                // BRAIN-NEXT: a dry-run copy samples only its dry bodies.
                && only.is_none_or(|o| o.contains(&a.id))
        })
        .map(|(i, _)| i)
        .collect();
    if due.is_empty() {
        return;
    }
    // ECS-S6: a due body's first-sampling feedback was cleared before the stage
    // ([`first_feedback`], in component mode); nothing here writes a body.
    let fv = flora.view();
    let full_observation: Vec<bool> = animals.iter().map(|a| !fauna.controllers.taste_only(a.id)).collect();
    // Contract v3: which due bodies' v3 blocks are encoded — a controller that reads them
    // (a brain), or every body while the executed-action tap records. Encoding reads only;
    // the cache its read side borrows (the beacons) is keyed by
    // the plants' tick and the world's, so filling them here first changes nothing.
    let wants_tail: Vec<bool> = {
        let tap = fauna.tap.is_some();
        let mut w = vec![false; animals.len()];
        // SIM-SMALL: with no tail reader in the table (brains parked) no body is looked up.
        if tap || fauna.controllers.any_reads_tail() {
            for &i in &due {
                w[i] = tap || fauna.controllers.reads_tail(animals[i].id);
            }
        }
        w
    };
    // BELLWING-T1: a perched flyer whose controller never reads its fan while perched
    // (the hover-sip teacher) is observed in full but casts no fan: resting fed, rained in or
    // waiting on a take-off, it replans every tick, and every branch it can take perched
    // answers before the fan. Not for a body whose observation is recorded (the tap, a tail
    // reader, a dry teacher's copy), which keeps the whole of it. The shared occupancy and
    // bloom heads below are prepared as before (a fanless body still counts as observed in
    // full), so what the other bodies read is unchanged.
    let fanless: Vec<bool> = animals
        .iter()
        .enumerate()
        .map(|(i, a)| {
            full_observation[i]
                && !wants_tail[i]
                && a.mobility.mode == crate::MobilityMode::Perched
                && a.founder.is_some_and(|f| {
                    fauna.config.founder(f).flight.is_some()
                        && !fauna.dry.wants(f, fauna.controllers.layer(a.id))
                })
                && fauna.controllers.fanless_when_perched(a.id)
                && !fanless_off()
        })
        .collect();
    let clock = crate::observe_v3::Clock { clock_on: sky.clock_on, daylight: sky.daylight, day_phase: fauna.day_phase };
    // ANIMAL-WARM: a tail reader's beacons are brought up below, beside the stage's other
    // shared refreshes (`warm_beside`).
    let light = {
        let tailed = || due.iter().filter(|&&i| wants_tail[i]).filter_map(|&i| animals[i].founder);
        tailed().any(|f| {
            let m = fauna.config.manifest(f);
            fauna.config.founder(f).senses.light_m > 0.0 || m.modules.iter().any(|m| m.name == "Scent(nectar)")
        })
    };
    let uses_cone = |i: usize| {
        animals[i].founder.is_some_and(|f| {
            fauna.config.founder(f).flight.is_none() || full_observation[i]
        })
    };
    // The occupancies every due body's rays read: one grid of stand classes and ground
    // pools held across stages and patched where something moved (SPEED-MATURE,
    // `senses::LiveGrid`), with the bodies laid in two flavours — the v2 cone's one cell
    // per body (every sighted forager's: a cone and no hunter's table) and the predation
    // occupancy's bodies with volume (predation §2.2: the lanternjaw's own sight and a
    // heuristic prey's look for a threat). A static episode's senses hold the v2 cone
    // instead (cone-speed item 4): built once, patched from bites and deaths, bodies
    // re-indexed — the same grid either way.
    let v2_cone: [bool; Founder::COUNT] = Founder::ALL
        .map(|f| f.manifest().cone_range_m > 0.0 && fauna.config.founder(f).active_hunter().is_none());
    let observers = due
        .iter()
        .any(|&i| uses_cone(i) && animals[i].founder.is_some_and(|f| v2_cone[f.index()]));
    // Every flyer reads the same pre-action flowers. Build their heads once per stage,
    // only while a controller consumes its fan, and lend them to the parallel readers.
    // FAUNA-FLOOR: kept from the last stage and brought up by the plants' change list
    // (`flight::BloomCache`): the list a whole read would give.
    let mut kept_blooms = std::mem::take(&mut fauna.blooms);
    let blooms_due = due.iter().any(|&i| full_observation[i] && animals[i].founder
        .is_some_and(|f| fauna.config.founder(f).flight.is_some()));
    let mut held = senses.as_deref_mut().and_then(|s| s.take_cone());
    // The predation occupancy is read only while a hunter is in the world.
    let hunters_here = animals
        .iter()
        .any(|a| a.founder.is_some_and(|f| fauna.config.founder(f).active_hunter().is_some()));
    let predators = hunters_here
        && due
            .iter()
            .any(|&i| uses_cone(i) && animals[i].founder.is_some_and(|f| f.manifest().cone_range_m > 0.0));
    let mut live = std::mem::take(&mut fauna.grid_scratch);
    let flat = observers && held.is_none();
    // ANIMAL-WARM: the stage's shared caches side by side on the pool, before the observation
    // pass: the beacons, the flowers' heads and the sight grid every observation reads, and
    // the route graphs, beacons and water map the write side reads (`warm_rest`, after the pass, has
    // the rest). None reads what another writes (`super::controllers::warm_beside`), and
    // nothing between here and the write side writes what they read (the observation pass
    // writes the senses, the controllers' memories and the dry-run copy).
    cubarium_voxel::voxel_seq_next!(spots, "windows.warm_beside");
    {
        let seen = super::controllers::founders_seen(animals, &due);
        let want = super::controllers::Beside {
            beacons: (light, crate::light::beacons_read(&fauna.config, &seen)),
            blooms: blooms_due,
            live: (predators || flat).then_some((flat, predators)),
            walking: Founder::ALL.into_iter().filter(|f| seen[f.index()] && fauna.config.founder(*f).flight.is_none()).collect(),
            water: seen[Founder::RippleSnail.index()],
        };
        let mut beacons = std::mem::take(&mut fauna.beacons);
        super::controllers::warm_beside(fauna, animals, view, &fv, threads, &want, &mut beacons, &mut kept_blooms, &mut live);
        fauna.beacons = beacons;
    }
    let blooms = if blooms_due { kept_blooms.held() } else { None };
    cubarium_voxel::voxel_seq_next!(spots, "windows.observe_and_decide");
    let predation_occupancy =
        predators.then(|| crate::senses::Occ::Live(live.view(view, crate::senses::Flavour::Volume)));
    let cone_occupancy = if !observers {
        None
    } else if let Some(held) = held.as_mut() {
        Some(crate::senses::Occ::Grid(held.refresh(view, &fv, &fauna.view_of(animals))))
    } else {
        Some(crate::senses::Occ::Live(live.view(view, crate::senses::Flavour::Flat)))
    };

    observe_and_decide(
        fauna,
        bodies,
        view,
        flora,
        &fv,
        senses.as_deref_mut(),
        sky,
        threads,
        &due,
        &full_observation,
        &fanless,
        &wants_tail,
        clock,
        &v2_cone,
        blooms,
        hunters_here,
        predation_occupancy,
        cone_occupancy,
        #[cfg(feature = "profile")]
        &mut timer,
    );
    if let Some(s) = senses {
        s.return_cone(held);
    }
    fauna.grid_scratch = live;
    fauna.blooms = kept_blooms;
}
