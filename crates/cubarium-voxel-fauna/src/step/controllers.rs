//! Step 4, the controllers: every due body's observation and answer, then the write side (the override rules, the intent record and the held actions).

use super::*;

/// LEADS-PAY also binds a brain following sensed food or attempting to feed while
/// moving. It never classifies a brain's no-signal movement as heuristic search.
pub(super) fn brain_seek(manifest: &crate::Manifest, obs: &[f64], answer: crate::Resolved, teachers: &crate::TeacherConfig) -> crate::Seek {
    let taste = manifest.modules.iter().find(|m| m.name == "Taste(1)");
    if taste.is_some_and(|m| obs[m.offset + 2] > 0.5 && obs[m.offset] > teachers.feed_gate) {
        return crate::Seek::Taste;
    }
    let moving = answer.actions.forward > 0.0 || answer.body.lift != 0.0;
    let food = manifest.modules.iter().any(|m| match m.name {
        name if name.starts_with("Chem(") || name == "Scent(nectar)" || name == "Scent(carrion)" => obs[m.offset] > 0.0,
        "Cone(3, foliage/body)" => (0..3).any(|ray| obs[m.offset + ray * 6 + 2] > 0.0),
        "Fan(3, bloom/foliage/body)" => (0..3).any(|ray| obs[m.offset + ray * 8 + 2] > 0.0),
        _ => false,
    });
    if moving && (answer.actions.feed > 0.0 || food) { crate::Seek::Lead } else { crate::Seek::Unknown }
}

/// One due body's read side: its manifest, pending sense writes and resolved response.
pub(super) struct Sensed {
    manifest: crate::manifest::Manifest,
    writes: crate::senses::SenseWrites,
    actions: Actions,
    lure: f64,
    lift: f64,
    seek: crate::Seek,
    body_controlled: bool,
    driven: bool,
    /// The tap's observation sampled; `None` while the tap is off.
    tapped: Option<Vec<f64>>,
    /// Body actions are held even when no tap records.
    body: crate::controller::BodyActions,
    /// CONTRACTS: a menu brain's decision, and the decision sample's inputs (built for a
    /// menu lineage's brain, or while the tap records a menu body).
    decision: Option<crate::Decision>,
    prep: Option<crate::subjects::DecisionPrep>,
    /// BRAIN-NEXT: the observation a dry-run teacher reads beside this body ([`crate::dry`]).
    dry_obs: Option<Vec<f64>>,
}

/// The controller stage after its windows ([`controllers`]): every due body's observation
/// and its controller's answer, then the write side.
///
/// ECS-S3, **component mode** (plan §2 rows 5 and 6): the roster is made current first, so it
/// is the frozen copy both passes read. The observe pass runs over the due bodies' minds in
/// their [`crate::ecs::Brain`]s (moved in from the controller table and back after, in id
/// order); the write side runs over the due bodies' own `Body` components
/// ([`crate::own::Own::over`], [`crate::ecs::Bodies::each_lent`]), then applies, in a lane
/// over the components (ECS-S8a)
/// and in id order, every decision's side entries, then its claims (by `(id, sequence)`), then
/// the bailed bodies' serial redo.
#[allow(clippy::too_many_arguments)]
pub(super) fn observe_and_decide<'s>(
    fauna: &mut FaunaCore,
    bodies: &mut Bodies<'_, '_>,
    view: &VoxelView<'_>,
    flora: &Flora,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    mut senses: Option<&mut crate::Senses>,
    sky: &Sky,
    threads: usize,
    due: &[usize],
    full_observation: &[bool],
    fanless: &[bool],
    wants_tail: &[bool],
    clock: crate::observe_v3::Clock,
    v2_cone: &[bool; Founder::COUNT],
    blooms: Option<&crate::flight::Blooms>,
    hunters_here: bool,
    predation_occupancy: Option<crate::senses::Occ<'s>>,
    cone_occupancy: Option<crate::senses::Occ<'s>>,
    #[cfg(feature = "profile")] timer: &mut cubarium_voxel::profile::Timer,
) {
    // **Read side**: every due body's observation and its controller's answer, side by
    // side on the compute pool. An observation reads the world, the plants, the bodies
    // and the senses as they stand before this stage writes anything; a controller reads
    // its observation and its own memory. Nothing here writes shared state: the senses'
    // writes come back as [`crate::senses::SenseWrites`], and the held actions are written
    // below, serially, in body order.
    #[cfg(feature = "profile")]
    timer.next(cubarium_voxel::profile::Phase::FaunaObserve);
    if let Some(s) = senses.as_deref_mut() {
        s.index_light(view);
    }
    let ids: Vec<u64> = due.iter().map(|&i| bodies.roster()[i].id).collect();
    // CONTRACTS: a loaded brain's memory goes back to its controller before it samples (ECS-S8b:
    // a side write, in an apply over the frozen view).
    if !bodies.frozen(fauna).side.brain_memory().is_empty() {
        bodies.frozen_lane(fauna, |fauna| {
            for &id in &ids {
                if fauna.controllers.has(id) {
                    if let Some(m) = fauna.side.brain_memory.remove(&id) {
                        fauna.controllers.restore(id, &m);
                    }
                }
            }
        });
    }
    let tap = fauna.tap.is_some();
    // ECS-S3: the roster current (a component-mode stage before this one may have left the
    // components ahead): the frozen copy both passes read.
    bodies.to_frozen(fauna);
    let minds = bodies.minds_in(fauna, &ids);
    let sensed: Vec<Sensed> = {
        let senses = senses.as_deref();
        let fv = &fv;
        let read = |fauna: &crate::live::See<'_>, i: usize, slot: &mut Option<Box<dyn crate::Controller>>| -> Sensed {
            let founder = fauna.animals[i].founder.expect("a due founder");
            // YOUNG-ROAM: its resolved forward against its own cruise's reference.
            let manifest = fauna.config.body_manifest(founder, fauna.animals[i].body);
            let occupancy = if v2_cone[founder.index()] {
                cone_occupancy
            } else {
                predation_occupancy
            };
            // BRAIN-NEXT: a dry teacher reads the observation its body's brain read.
            #[cfg(feature = "profile")]
            let observe_timer = crate::act_profile::start(crate::act_profile::Stage::ObserveBody, Some(founder));
            let (obs, writes) = match fauna.dry.given(fauna.animals[i].id) {
                Some(o) => (o.to_vec(), crate::senses::SenseWrites::default()),
                None => body::observation_read(
                    fauna,
                    i,
                    view,
                    fv,
                    &manifest,
                    senses,
                    occupancy,
                    full_observation[i] || wants_tail[i],
                    // BELLWING-T1: read perched on the frozen copy too, as the
                    // observation's `Air` reads it (the windows read the roster).
                    !(fanless[i] && fauna.animals[i].mobility.mode == crate::MobilityMode::Perched),
                    blooms,
                    wants_tail[i].then_some(clock),
                ),
            };
            #[cfg(feature = "profile")]
            drop(observe_timer);
            // Reject rather than train through: an observation with a non-finite channel
            // holds rest instead of reaching the controller at all.
            // A taste-only controller encoded in full for the tap sees what it sees untapped:
            // its taste, everything else zero.
            let masked;
            let seen: &[f64] = if full_observation[i] || !wants_tail[i] {
                &obs
            } else {
                let tm = manifest.modules.iter().find(|m| m.name == "Taste(1)");
                masked = obs
                    .iter()
                    .enumerate()
                    .map(|(k, &v)| if tm.is_some_and(|m| k >= m.offset && k <= m.end()) { v } else { 0.0 })
                    .collect::<Vec<f64>>();
                &masked
            };
            // CONTRACTS: a menu lineage's brain decides with its intent mask and candidates; a
            // plain lineage (and every heuristic) is driven exactly as before.
            let menu_body = !manifest.menu.plain();
            let mut decision = None;
            let mut prep = None;
            let mut dry_obs = None;
            let (resolved, seek, body_controlled, driven) = match slot.as_deref_mut() {
                Some(c) if obs.iter().all(|v| v.is_finite()) => {
                    let brain = c.layer() == crate::Layer::Brain;
                    if fauna.dry.wants(founder, c.layer()) {
                        dry_obs = Some(obs.clone());
                    }
                    if menu_body && (brain || tap) {
                        #[cfg(feature = "profile")]
                        let _intent = cubarium_voxel::profile::start_fine(cubarium_voxel::profile::Phase::FaunaIntent);
                        prep = Some(crate::subjects::decision_prep(fauna, i, founder));
                    }
                    #[cfg(feature = "profile")]
                    let drive_timer = crate::act_profile::start(
                        if brain { crate::act_profile::Stage::DriveBrain } else { crate::act_profile::Stage::DriveHeuristic },
                        Some(founder),
                    );
                    let response = match prep.as_ref() {
                        Some(p) if brain => {
                            let (r, d) = c.decide(seen, &p.input());
                            decision = d;
                            r
                        }
                        _ => c.drive(seen),
                    };
                    #[cfg(feature = "profile")]
                    drop(drive_timer);
                    {
                        let body_controlled = match response {
                            crate::Response::Body(_, _) => true,
                            crate::Response::Logits(l) => l[3..manifest.actions.len()].iter().any(|&v| v != f64::MIN),
                            crate::Response::Bounded(_) => false,
                        };
                        let resolved = crate::controller::resolve(response, &manifest);
                        let seek = if c.layer() == crate::Layer::Heuristic {
                            c.seek()
                        } else {
                            brain_seek(&manifest, &obs, resolved, &fauna.config.teachers)
                        };
                        (resolved, seek, body_controlled, true)
                    }
                }
                _ => (crate::controller::Resolved::default(), crate::Seek::Unknown, false, false),
            };
            let tapped = tap.then_some(obs);
            Sensed { manifest, writes, actions: resolved.actions, lure: resolved.body.lure, lift: resolved.body.lift, seek, body_controlled, driven, tapped, body: resolved.body, decision, prep, dry_obs }
        };
        // ECS-S3: every due body's mind in its `Brain`, side by side on the compute pool
        // (several batches per worker: one body's observation can cost many another's, a
        // flyer's fan), the answers back in id order, which is `due`'s.
        let ids = &ids;
        let got = bodies.each_mind(fauna, threads, ids, |fz, id, slot, out| {
            let k = ids.binary_search(&id).expect("a due body's id");
            out.push(read(fz, due[k], slot));
        });
        assert_eq!(got.len(), due.len(), "every due body observed once");
        got.into_iter().map(|(_, s)| s).collect()
    };
    bodies.minds_out(fauna, minds);
    if let Some(s) = senses.as_deref_mut() {
        for got in &sensed {
            got.writes.apply(s, view);
        }
    }
    {
        let dry: Vec<(u64, Vec<f64>)> = due
            .iter()
            .zip(&sensed)
            .filter_map(|(&i, s)| s.dry_obs.clone().map(|o| (bodies.roster()[i].id, o)))
            .collect();
        if !dry.is_empty() {
            fauna.dry.capture(dry);
        }
    }

    // **Write side**, serially in body order: the reflexes and the held actions.
    #[cfg(feature = "profile")]
    timer.next(cubarium_voxel::profile::Phase::FaunaReflex);
    // FAUNA-PAR: every due body's write side decided side by side against the layer as it
    // stands now (`crate::own`), its writes applied in body order; a body whose decision
    // reached a rule or a cache that needs the live layer is decided again after, serially,
    // in body order.
    timed!(Warm, warm_rest(fauna, bodies.roster(), view, &fv, &due));
    let stage = Stage {
        view,
        fv: &fv,
        flora,
        senses: senses.as_deref(),
        sky,
        hunters_here,
        predation_occupancy,
    };
    // ECS-S3: each due body decides on its own `Body` component (`Own::over`), written in
    // place, reading the roster as the frozen copy of the others; a decision that bails puts
    // its body back as the roster has it. The pass gathers the due bodies back into the
    // roster; the applies follow in a lane.
    let decided: Vec<Result<crate::own::Writes, crate::own::Bail>> = {
        let ids = &ids;
        let sensed = &sensed;
        let stage = &stage;
        let got = bodies.each_lent(fauna, threads, ids, |fz, id, me, sides, out| {
            let k = ids.binary_search(&id).expect("a due body's id");
            let i = due[k];
            let (writes, touched) = {
                let mut o = crate::own::Own::over(*fz, i, me, sides);
                #[cfg(feature = "profile")]
                let _decide_timer = crate::act_profile::start(crate::act_profile::Stage::DecideBody, fz.animals[i].founder);
                decide(&mut o, stage, &sensed[k]);
                let touched = o.touched;
                (o.into_writes(), touched)
            };
            if writes.is_err() {
                *me = fz.animals[i];
                // ECS-S7a: its side state back as the table has it, too.
                sides.refresh(fz.side.table(), id, touched);
            }
            out.push(writes);
        });
        assert_eq!(got.len(), due.len(), "every due body decided once");
        got.into_iter().map(|(_, w)| w).collect()
    };
    // ECS-S8a: the applies in a lane over the components (no gather: the bodies are where the
    // pass wrote them): the side entries, the claims (which may write any body) and the
    // serial lane.
    #[cfg(feature = "profile")]
    let apply_at = cubarium_voxel::profile::now();
    let mut bailed = Vec::new();
    let mut writes = Vec::with_capacity(decided.len());
    for (k, d) in decided.into_iter().enumerate() {
        match d {
            Ok(w) => writes.push(w),
            Err(_) => bailed.push(k),
        }
    }
    // ECS-S7a: each decision's own side state, written in its component, into the table in id
    // order before the claims (the old order: every body's side entries, then the claims).
    let back: Vec<(u64, crate::side::Kinds)> = writes.iter().filter_map(crate::own::Writes::sides_back).collect();
    bodies.sides_back(&back);
    bodies.lane(fauna, |cx| {
        crate::own::apply_all(cx, writes);
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::Apply, apply_at, !bailed.is_empty());
        for k in bailed {
            #[cfg(feature = "profile")]
            let at = cubarium_voxel::profile::now();
            crate::own::Own::run(cx, due[k], |o| decide(o, &stage, &sensed[k]));
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::Serial, at, true);
        }
    });
}

/// What every body's write side reads beside the layer: the stage's world, plants, senses,
/// sky and occupancy (FAUNA-PAR).
#[derive(Clone, Copy)]
pub(super) struct Stage<'s, 'v> {
    view: &'s VoxelView<'v>,
    fv: &'s cubarium_voxel_flora::FloraView<'s>,
    flora: &'s Flora,
    senses: Option<&'s crate::Senses>,
    sky: &'s Sky,
    hunters_here: bool,
    predation_occupancy: Option<crate::senses::Occ<'s>>,
}

/// FAUNA-PAR: the shared caches a frozen decision reads warmed for this stage, so it finds
/// them current instead of bailing: the route graph of every walking lineage with a due body
/// (a flyer's rules read none; one that does bails to the serial lane), the beacons, a vine
/// nester's open air, a glider's roost ledges. Each is what the first reader would have
/// brought up this tick.
///
/// ANIMAL-WARM: the stage brings the route graphs, the beacons and the ripple-snail's water
/// map up earlier, before the observation pass and side by side with its other shared
/// refreshes ([`warm_beside`]), and the rest after the pass ([`warm_rest`]); this whole warm,
/// in the order the stage once ran it, is the tests'.
#[cfg(test)]
pub(super) fn warm(fauna: &mut FaunaCore, animals: &[Animal], view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, due: &[usize]) {
    let seen = founders_seen(animals, due);
    let walking: Vec<Founder> = Founder::ALL.into_iter().filter(|f| seen[f.index()] && fauna.config.founder(*f).flight.is_none()).collect();
    fauna.warm_routes(view, &walking);
    crate::light::warm_beacons(fauna, view, fv, &seen);
    if seen[Founder::RippleSnail.index()] {
        crate::maps::water::warm(fauna, view, fv);
    }
    warm_rest(fauna, animals, view, fv, due);
}

/// [`warm`] after the observation pass: what reads the roster as the pass left it (the body
/// lights) or another of these (the forage index reads the ledges). The route graphs, beacons
/// and water map are [`warm_beside`]'s, before the pass.
pub(super) fn warm_rest(fauna: &mut FaunaCore, animals: &[Animal], view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, due: &[usize]) {
    let seen = founders_seen(animals, due);
    cubarium_voxel::voxel_seq!(spots, "warm.body_lights");
    // FAUNA-MAPS M2: a frozen nectar smell reads this stage's lures too (`light::smell_nectar_own`).
    if Founder::ALL.iter().any(|&f| {
        let t = fauna.config.founder(f).senses;
        seen[f.index()] && (t.light_m > 0.0 || t.loom_m > 0.0 || (t.smell_min > 0.0 && fauna.config.maps.plant_clock))
    }) {
        fauna.light_bodies = crate::light::BodyLights::new(&fauna.config, animals, view, fauna.tick);
    }
    cubarium_voxel::voxel_seq_next!(spots, "warm.carcass");
    // REMAINS: the carcasses a meal step reads are the remains list itself; nothing to warm.
    cubarium_voxel::voxel_seq_next!(spots, "warm.open_air_ledges");
    for f in Founder::ALL {
        if !seen[f.index()] {
            continue;
        }
        let phys = *fauna.config.founder(f);
        if let Some(flight) = phys.flight.filter(|_| phys.egg_site == crate::EggSite::Vine) {
            let _ = fauna.open_air(view, &flight);
        }
        if phys.glider.is_some_and(|g| g.roost_budget_m > 0.0) {
            // FAUNA-TRIM: re-read when due, without the copy of the list `ledges_of` returns.
            if crate::old_path(crate::Trim::Maps) {
                let _ = ledges_of(fauna, view, fv);
            } else {
                crate::step::ledges_fresh(fauna, view, fv);
            }
        }
    }
    // FAUNA-MAPS: the forage index over the plants and ledges just warmed.
    cubarium_voxel::voxel_seq_next!(spots, "warm.maps");
    crate::maps::warm_forage(fauna, view, fv, &seen);
}

/// Which lineages have a body among `due` (indices into `animals`), by founder index.
pub(super) fn founders_seen(animals: &[Animal], due: &[usize]) -> [bool; Founder::COUNT] {
    let mut seen = [false; Founder::COUNT];
    for &i in due {
        if let Some(f) = animals[i].founder {
            seen[f.index()] = true;
        }
    }
    seen
}

/// Which of the stage's shared caches [`warm_beside`] brings up.
pub(super) struct Beside {
    /// The beacons `(for the observation, for the write side)`: a due tail reader's light or
    /// nectar smell, and a lineage with a due body whose write side reads them
    /// ([`crate::light::beacons_read`]).
    pub(super) beacons: (bool, bool),
    /// The flowers' heads every flyer's fan reads.
    pub(super) blooms: bool,
    /// The sight grid, with the body flavours `(flat, volume)` laid.
    pub(super) live: Option<(bool, bool)>,
    /// The walking lineages whose route graphs are warmed, in founder order.
    pub(super) walking: Vec<Founder>,
    /// The ripple-snail's water map (one is due).
    pub(super) water: bool,
}

/// **ANIMAL-WARM: the controller stage's shared caches brought up side by side** on the
/// compute pool, before the observation pass: the beacons, the flowers' heads, the sight
/// grid, and the walking lineages' route graphs followed by the ripple-snail's water map
/// (which reads the snail's graph, so the two are one job, in that order). Each job writes
/// only its own cache and reads only the frozen world and plant views, the layer's shared
/// config and the frozen roster; the beacons, blooms and grid are held apart from the layer
/// (`beacons`, `blooms`, `live`), and the route job alone holds the layer, whose route caches
/// and water map no other job touches. With one thread (or without the pool) they run one
/// after another in this order, the order the stage brought them up in before.
#[allow(clippy::too_many_arguments)]
pub(super) fn warm_beside(
    fauna: &mut FaunaCore,
    animals: &[Animal],
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    threads: usize,
    want: &Beside,
    beacons: &mut crate::light::Beacons,
    blooms: &mut crate::flight::BloomCache,
    live: &mut crate::senses::LiveGrid,
) {
    let config = std::sync::Arc::clone(&fauna.config);
    let config: &crate::FaunaConfig = &config;
    let mut jobs: Vec<crate::par::Job<'_, ()>> = Vec::with_capacity(4);
    let (tail, read) = want.beacons;
    if tail || read {
        jobs.push(Box::new(move || {
            cubarium_voxel::voxel_spot!("warm.beacons (beside)", {
                // The second is a no-op after the first (the beacons are keyed by the plants'
                // tick and the world's), as it was when it came after the observation pass.
                if tail {
                    beacons.refresh_clocked(view, fv, config.scent.nectar_full, config.maps.plant_clock);
                }
                if read {
                    crate::light::warm_beacons_in(beacons, config, view, fv);
                }
            })
        }));
    }
    if want.blooms {
        // Tests: the asking thread's switch for the kept list, carried onto the worker.
        #[cfg(test)]
        let patch_off = crate::flight::bloom_patch_off();
        jobs.push(Box::new(move || {
            cubarium_voxel::voxel_spot!("windows.blooms (beside)", {
                #[cfg(test)]
                crate::flight::with_bloom_patch_off(patch_off, || {
                    let _ = blooms.refresh(view, fv, config.maps.bloom_block_m);
                });
                #[cfg(not(test))]
                let _ = blooms.refresh(view, fv, config.maps.bloom_block_m);
            })
        }));
    }
    if let Some(laid) = want.live {
        jobs.push(Box::new(move || {
            cubarium_voxel::voxel_spot!("windows.live_refresh (beside)", {
                live.refresh_on(view, fv, config, animals, threads, laid);
            })
        }));
    }
    {
        // Run with no walking lineage too: it is what marks the layer past its startup
        // (`FaunaCore::warm_routes`), as the stage always did.
        let walking = &want.walking;
        let water = want.water;
        jobs.push(Box::new(move || {
            // PATH-EXPORT: in one batch, so the lineages a terrain change carries carry side by side.
            cubarium_voxel::voxel_spot!("warm.routes (beside)", { fauna.warm_routes(view, walking) });
            if water {
                cubarium_voxel::voxel_spot!("maps.water (beside)", { crate::maps::water::warm(fauna, view, fv) });
            }
        }));
    }
    crate::par::run(threads, jobs);
}

/// **One due body's write side** (step 3's reflexes and held actions), on `fauna`'s base:
/// the override rules in their priority order, then the intent record and the held
/// actions. Every write lands in `fauna` (own body, own side entries, claims); a rule that
/// needs the live layer bails a frozen decision ([`crate::own`]).
pub(super) fn decide(fauna: &mut crate::own::Own<'_>, stage: &Stage<'_, '_>, got: &Sensed) {
    use crate::own::side;
    let Stage { view, fv, flora, senses, sky, hunters_here, predation_occupancy } = *stage;
    let i = fauna.i;
    let id = fauna.me.id;
    let founder = fauna.me.founder.expect("a due founder");
    let Sensed { ref manifest, actions, lure, lift, driven, .. } = *got;
    let (mut actions, mut lure, mut lift) = (actions, lure, lift);
    fauna.me.drink_goal = None;
    let own = (actions, lure, lift);
    let heuristic = fauna.controllers.layer(id) == crate::Layer::Heuristic;
    let flyer = heuristic && fauna.config.founder(founder).flight.is_some();
    let prey = heuristic && !flyer && !matches!(founder, crate::Founder::Lanternjaw | crate::Founder::Chorister);
    let forager = prey || flyer;
    let patrol = heuristic && founder == crate::Founder::Lanternjaw;
    let pack = heuristic && founder == Founder::Chorister;
    // EDGE's readout: which layer sets the held actions, the last override winning.
    let mut src = if driven { crate::Steer::Heuristic } else { crate::Steer::Rest };
    // EDGE: the interval just ended pressed (held forward, its motor refused), on the
    // ground: the run of pressed ticks the reflexes below re-plan by.
    timed!(Pressed, {
        let a = &fauna.me;
        let fb = a.founder_state.feedback;
        let pressed = a.mobility.mode == crate::MobilityMode::Ground
            && a.founder_state.held.forward > 0.0
            && fb.attempted_equivalent > 1e-12
            && fb.delivered_equivalent / fb.attempted_equivalent < fauna.config.teachers.motor_refused;
        // A fruit approach can stall without asking forward (its aim coincides
        // with an unreachable wall centre). Count no displacement too, so that
        // the same target/shun clock covers this path as well as a refused walk.
        let fruit_stalled = heuristic && fauna.config.founder(founder).glider.is_some()
            && a.mobility.mode == crate::MobilityMode::Ground
            && matches!(side!(fauna, steer).get(), Some(crate::Steer::Fruit | crate::Steer::Check))
            && fb.delivered_forward <= 1e-12 && fb.delivered_turn.abs() <= 1e-12
            // ECO-INT: the stillness of a carcass meal is not a stalled walk.
            && !(crate::perception::is_day(&fauna.config, sky.clock_on, sky.daylight)
                && crate::hunt::eating_carrion_here(fauna, i, view));
        let vine_stalled = heuristic && fauna.config.founder(founder).glider.is_some()
            && matches!(a.mobility.mode, crate::MobilityMode::Climb | crate::MobilityMode::Perched)
            && a.mobility.perch.is_some_and(|p| matches!(p.anchor, crate::PerchAnchor::Vine(_)))
            && a.eating && a.strike.is_none()
            && fb.delivered_forward <= 1e-12
            && glider::glider_fruit_in_reach(view, &fv, a, fauna.config.founder(founder)).is_none();
        if pressed || fruit_stalled || vine_stalled {
            *side!(fauna, pressed).entry() += manifest.cadence_ticks().max(1);
        } else {
            side!(fauna, pressed).remove();
        }
    });
    // HUNGRY-SEARCH (`rove`): a heuristic forager wanting food, `search_patience_s`
    // after its last taste of food, ranges on straight legs away from ground it has
    // covered wherever its own answer is its no-signal search. First, so every layer
    // below still wins; a layer that overrides a leg's steering ends it (below).
    // Brains share only LEADS-PAY here: brain_seek never requests no-signal search.
    let mut searched = None;
    // CONTRACTS: the herd pull bent its walk (the intent record's label).
    let mut herded = false;
    if driven && (forager || !heuristic) {
        let seek = got.seek;
        let ring = view.config.wrap_m();
        let period_s = manifest.cadence_ticks().max(1) as f64 * DT;
        if let Some(go) = timed!(Rove, rove::search_own(fauna, actions, seek, period_s, ring)) {
            actions = go;
            src = crate::Steer::Search;
            searched = Some(go);
        }
    }
    if driven && !heuristic {
        #[cfg(feature = "profile")]
        let _at = cubarium_voxel::profile::now();
        let body = got.body;
        let top = crate::gait::sprint_forward(&fauna.config, founder);
        if fauna.me.mobility.mode == crate::MobilityMode::Ground && fauna.me.mobility.climb.is_none() {
            actions.forward *= 1.0 + body.sprint * (top - 1.0);
        }
        // A three-action diagnostic leaves a manually placed body pose alone.
        // Explicit body responses (including zero) and full brain logits own it.
        if got.body_controlled && crate::vigil::hunker_action_own(fauna, body.hunker) {
            actions = Actions::REST;
        }
        if body.retract > 0.0 {
            retract_action(fauna, i);
        }
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::BrainBody, _at, false);
    }
    // The prey heuristics' flee rule (predation §2.7): a body driven by its own
    // heuristic — not a saved policy, whose behaviour changes only through the world
    // — turns away from a seen threat within 3 m, or from tremor, and resumes after.
    // Only while a hunter is in the world: a teacher in a world with none behaves as
    // it always did.
    // A glider's fruit search (roster mechanics fix 4): hungry on the ground with no
    // fruit at its mouth, its heuristic gives way to a walk to the nearest fruiting
    // stand in reach. Flight from a threat and the roost come after it and win.
    if driven && prey && fauna.config.founder(founder).glider.is_some() {
        let day = crate::perception::is_day(&fauna.config, sky.clock_on, sky.daylight);
        if let Some((go, kind)) = timed!(GliderFruit, glider::fruit_reflex(fauna, i, view, &fv, day)) {
            actions = go;
            src = kind;
        }
    }
    // FORAGE-LEAVE: a heuristic body holding still to feed on a patch that cannot end a
    // meal gives it up and walks on (`forage`). Flight and the reflexes below still win.
    if driven && forager {
        let ring = view.config.wrap_m();
        if let Some(go) = timed!(ForageLeave, forage::leave_own(fauna, actions, ring)) {
            actions = go;
            src = crate::Steer::Leave;
        }
    }
    // HERD-PULL (`crate::herding`): a heuristic body of a herding lineage, walking on its
    // own steering, a search leg or off a spent patch, with its nearest known kin beyond
    // its comfort, leans its turn back toward them. Its pace and feeding stay its own;
    // flight and every reflex below still win. A bent search leg is still the leg.
    if driven
        && prey
        && matches!(src, crate::Steer::Heuristic | crate::Steer::Search | crate::Steer::Leave)
    {
        let ring = view.config.wrap_m();
        let seek = fauna.controllers.seek(id);
        if let Some(go) = timed!(HerdPull, crate::herding::steer(fauna, i, actions, seek, ring)) {
            actions = go;
            herded = true;
            if src == crate::Steer::Search {
                searched = Some(go);
            }
        }
    }
    // YOUNG-ROAM (`crate::roam`): a leashed young's excursion, over its own steering and the
    // herd pull; else a mother's walk to her own young's distress call. Flight, the defence
    // layer and every reflex below still win.
    if driven && prey {
        let ring = view.config.wrap_m();
        let m = fauna.me.mobility;
        let calm = matches!(src, crate::Steer::Heuristic | crate::Steer::Search | crate::Steer::Leave)
            && m.mode == crate::MobilityMode::Ground
            && m.climb.is_none();
        let period_s = manifest.cadence_ticks().max(1) as f64 * DT;
        if let Some(go) = timed!(RoamYoung, crate::roam::excursion_own(fauna, calm, period_s, view.config.seed, ring)) {
            actions = go;
            src = crate::Steer::Explore;
            herded = false;
        } else if calm {
            if let Some((go, _)) = timed!(RoamYoung, crate::roam::answer(fauna, i, ring)) {
                actions = go;
                src = crate::Steer::Answer;
                herded = false;
            }
        }
    }
    // AMPHIBIOUS-SNAIL: a body that retracts (its lineage's `retract_hold_s`) does so
    // instead of fleeing: a threat it sees or feels stops and closes it.
    let retracts = fauna.config.founder(founder).amphibious.is_some_and(|am| am.retract_hold_s > 0.0);
    if driven && hunters_here && retracts && prey {
        timed!(Retract, retract(fauna, i));
    }
    // SHREDDER-NEST: a layer the crowd refused walks to the free egg face it chose, over
    // its forager, its search and the herd; flight, deep water and thirst (below) win.
    if driven && prey {
        if let Some(go) = timed!(NestSeek, nest_seek_reflex(fauna, i, view, &fv)) {
            actions = go;
            lure = 0.0;
            lift = 0.0;
            src = crate::Steer::Nest;
        }
    }
    let mut fled = false;
    // LS-DEFEND: the defence layer's aimed kick, started below once its steering stands.
    let mut defend_kick = None;
    side!(fauna, ls_teach).remove();
    side!(fauna, call_answer).remove();
    // An ongoing flight must still run its calm-down after the last hunter leaves.
    let fleeing = fauna.percept(id).is_some_and(|p| p.vigil.fleeing);
    if driven && (hunters_here || fleeing) && !retracts && prey {
        if let Some(flee) = timed!(Flee, flee_own(fauna, i, view, &fv, predation_occupancy, actions)) {
            actions = flee;
            lure = 0.0;
            lift = 0.0;
            fled = true;
            src = crate::Steer::Flee;
        }
        // LS-DEFEND: the loftstrider's defence layer over its ground response, while it
        // holds a defence intent (watch, move off, go to adults or calf, guard).
        if crate::defend::on(&fauna.config, founder) {
            if let Some((go, kick)) = timed!(Defend, crate::defend::steer_own(fauna, view)) {
                defend_kick = kick;
                actions = go;
                lure = 0.0;
                lift = 0.0;
                fled = true;
                src = crate::Steer::Defend;
            }
        }
    }
    // CALLS-REST step 5: about to rest, a body smelling hunters walks down their scent to
    // a bed (`sleep::bed_reflex`). Flight wins.
    if driven && prey && !fled {
        if let Some(go) = timed!(Bed, crate::sleep::bed_reflex(fauna, i, view)) {
            actions = go;
            lure = 0.0;
            lift = 0.0;
            src = crate::Steer::Bed;
        }
    }
    // A glider's roost reflex (F3): at its rest hour or in a downpour, its own
    // heuristic gives way to a walk to the nearest crown it can climb.
    if driven && prey && fauna.config.founder(founder).glider.is_some() {
        if let Some(roost) = timed!(Roost, glider::roost_reflex(fauna, i, view, &fv, sky)) {
            actions = roost;
            src = crate::Steer::Roost;
        }
    }
    // SP-FOLLOW (`crate::nurse::mother_goal`): a dependent young goes to its mother as to
    // food, over its own heuristic, the fruit walk, the herd and the roost (it roosts where
    // she does), and holds still beside her to nurse; flight wins, as do the reflexes
    // below (deep water, thirst, a trapped body's way out), but not its catch. LS-NURSE: any
    // nursing lineage, a ground one (the loftstrider calf) by the ground walk alone.
    if driven && prey && !fled && fauna.config.founder(founder).nursing.on() {
        let go = timed!(Nurse, match crate::nurse::mother_goal_own(fauna, view) {
            Some(crate::nurse::MotherGoal::Hold) => Some(Actions { forward: 0.0, turn: 0.0, feed: 1.0 }),
            Some(crate::nurse::MotherGoal::Go { x, z, y_m, lift_m, site }) => glider::to_mother(fauna, i, view, &fv, x, z, y_m, lift_m, site),
            None => None,
        });
        if let Some(go) = go {
            actions = go;
            lure = 0.0;
            lift = 0.0;
            src = crate::Steer::Nurse;
        }
    }
    // Fed perching (the minimal gut's repair 3 item 8): a body whose controller rests
    // when fed (the bellwing's hover-sip teacher) and whose eating latch is off holds
    // still on its perch, or comes down onto what is below it, read from the latch.
    if driven && flyer && !fauna.me.eating {
        timed!(FedRest, true);
        actions = Actions { forward: 0.0, turn: 0.0, feed: 0.0 };
        lure = 0.0;
        src = crate::Steer::FedRest;
        lift = if fauna.me.mobility.mode == crate::MobilityMode::Perched {
            0.0
        } else {
            -1.0
        };
    }
    // The shallows reflex (roster mechanics fix 2): a body in water deeper than it wades
    // heads for the nearest face it wades, over everything its heuristic asked.
    if driven && prey {
        if let Some(out) = timed!(Shallows, shallows_reflex(fauna, i, view)) {
            actions = out;
            lure = 0.0;
            lift = 0.0;
            src = crate::Steer::Shallows;
        }
    }
    // SNAIL-FIX: the roam drive. At night and in or after rain, an amphibious body
    // that is not thirsty and not feeding where it stands walks out onto wet ground,
    // to land film where there is any.
    if driven && prey {
        if let Some((go, key)) = timed!(RoamReflex, roam_reflex(fauna, i, view, &fv, sky, actions)) {
            actions = go;
            lure = 0.0;
            lift = 0.0;
            src = crate::Steer::Roam;
            amphibious_walk_own(fauna, key, src);
        }
    }
    // SNAIL-LAND-2: the giving-up density. A grazer wanting food on a grazed face (its
    // edible film under `graze_give_up` of a site's capacity) walks to a richer face in
    // reach.
    if driven && prey {
        if let Some((go, key)) = timed!(Graze, graze_reflex(fauna, i, view, &fv, sky)) {
            actions = go;
            lure = 0.0;
            lift = 0.0;
            amphibious_walk_own(fauna, key, src);
        }
    }
    // SNAIL-LAND: a ready layer whose eggs go on the shore walks to a shore egg face
    // its drying clock can afford, and outside its roam hours one ashore that is not
    // ready goes back to the water. Thirst (below) still wins.
    if driven && prey {
        if let Some((go, key)) = timed!(Shore, shore_reflex(fauna, i, view, &fv, sky)) {
            actions = go;
            lure = 0.0;
            lift = 0.0;
            amphibious_walk_own(fauna, key, src);
        }
    }
    // AMPHIBIOUS-SNAIL: a thirsty body out of water heads for the nearest water.
    if driven && prey {
        if let Some((go, key)) = timed!(Water, water_reflex(fauna, i, view, &fv)) {
            actions = go;
            src = crate::Steer::Roam;
            amphibious_walk_own(fauna, key, src);
        }
    }
    // A retracted body is stopped and closed; a desiccated one cannot feed.
    {
        let m = fauna.me.mobility;
        if m.retract_ticks > 0 {
            actions = Actions { forward: 0.0, turn: 0.0, feed: 0.0 };
        }
        if fauna.config.founder(founder).amphibious.is_some_and(|am| am.on_land) && m.dryness >= 1.0 {
            actions.feed = 0.0;
        }
    }
    // The seedporter's catch: its carrion meal, a prey in reach, a foray. SP-FOLLOW-2: not
    // over a dependent young's walk to its mother or its nursing hold; it ran after them,
    // left the readout at Nurse, and held young eating at a carcass 20 m from their mothers.
    if driven
        && !fled
        && prey
        && src != crate::Steer::Nurse
        && founder == crate::Founder::Seedporter
        && (!sky.clock_on || sky.daylight >= fauna.config.life.day_line)
    {
        // FAUNA-MAPS stage 1: decided on the frozen view (its writes its own and claims), not
        // through the live layer, which bailed every seedporter to the serial lane.
        if let Some(go) = timed!(Catch, crate::hunt::catch_step(fauna, i, view, &fv)) {
            actions = go;
            lure = 0.0;
        }
    }
    // The detritus web D2: the lanternjaw's patrol (its heuristic only, while the
    // world's `hunt.patrol` is on). The carcass yield below still wins. PATROL-FROZEN: decided
    // on the frozen view (its writes its own and claims), not through the live layer, which
    // bailed every lanternjaw to the serial lane.
    if driven && patrol && !fauna.controllers.at_carcass(id) {
        if let Some((go, lit)) =
            timed!(Patrol, patrol_steer(fauna, i, view, &fv, predation_occupancy))
        {
            actions = go;
            src = crate::Steer::Patrol;
            // S3 (D1): the lure is lit only where it is dark — the light at its face,
            // `sky × daylight`, under the day line (at night, in caves, in deep shade).
            lure = if lit > 0.0 && sky.clock_on {
                let a = &fauna.me;
                let v = view.config.voxel_m;
                let face_sky = match a.pose.column_in(v, view.config.wrap()) {
                    Some((cx, cz)) => {
                        let wx = cx.rem_euclid(i64::from(view.config.width));
                        let y = a.sense_layer(v);
                        face_sky_own(fauna, view, wx, y, cz)
                    }
                    None => 1.0,
                };
                if fauna.config.founder(founder).lure_daylight
                    || face_sky * sky.daylight < fauna.config.life.day_line { lit } else { 0.0 }
            } else {
                lit
            };
        }
    }
    // R3: the lanternjaw's carcass yield (its heuristic only), and the chorister's
    // scripted pack tactic.
    if driven && heuristic && hunters_here {
        let at_carcass = fauna.controllers.at_carcass(id);
        if at_carcass || fauna.me.yielding {
            let ring = view.config.wrap_m();
            if let Some(away) = timed!(CarcassYield, crate::pack::carcass_yield(fauna, i, ring, at_carcass)) {
                actions = away;
                lure = 0.0;
                src = crate::Steer::Yield;
            }
        }
    }
    // LJ-HOSTSWITCH: an outgrown rider looking for a new host walks to the nearest one
    // in reach that bears it, over its patrol (its own heuristic only).
    if driven && patrol {
        if let Some(go) = timed!(HostSeek, host_seek(fauna, i, view)) {
            actions = go;
            lure = 0.0;
            src = crate::Steer::Host;
        }
    }
    if driven && pack {
        if let Some(tactic) =
            timed!(Pack, fauna.with_live(|f| crate::pack::steer(f, i, view, &fv, sky.clock_on, sky.daylight, actions, predation_occupancy)).flatten())
        {
            actions = tactic;
            lure = 0.0;
            src = if fauna.me.drink_goal.is_some() { crate::Steer::Drink } else { crate::Steer::Pack };
        }
    }
    // VINE-C: a flyer nesting in the vines, ready to lay, holds at a vine nest site or flies
    // to one it can find (over its own heuristic only, the hover-sip teacher); the light
    // below still turns it from a looming shadow and a hungry one to food.
    if driven && !fled && flyer {
        if let Some((go, up)) = timed!(VineNest, nest_reflex_own(fauna, view, flora)) {
            actions = go;
            lift = up;
            lure = 0.0;
            src = crate::Steer::Nest;
        }
    }
    // S3 LIGHT AND FLIGHT (`crate::light`): over a live lineage's heuristic with a light
    // sense — the bellwing's looming, light and nectar smell over its hover-sip (the fed
    // perching above stands but for a looming shadow), the capgnawer's cyan over its
    // forager when hungry with no fungal scent near. Flight from a threat wins. Over its
    // own heuristic only (the hover-sip teacher, which rests when fed; a forager, which
    // flees): a saved policy or a scripted body behaves only through the world.
    if driven && !fled {
        let phys = *fauna.config.founder(founder);
        let table = phys.senses;
        let light_heuristic = if phys.flight.is_some() { flyer } else { prey };
        if light_heuristic && table.live && (table.light_m > 0.0 || table.loom_m > 0.0) {
            let daylight = if sky.clock_on { sky.daylight } else { 1.0 };
            if phys.flight.is_some() {
                if let Some((go, up)) = timed!(Light, crate::light::steer_flyer_own(fauna, view, &fv, daylight, actions, lift)) {
                    actions = go;
                    lift = up;
                    lure = 0.0;
                    src = crate::Steer::Light;
                }
            } else {
                let fungal = match (senses, manifest.modules.iter().any(|m| m.name == "Chem(fungal)")) {
                    (Some(s), true) => {
                        let a = &fauna.me;
                        s.sample_fungal(view, &a.pose, a.sense_layer(view.config.voxel_m)).map(|c| {
                            let sat = manifest.tunings.chem_saturation;
                            if c + sat > 0.0 { c / (c + sat) } else { 0.0 }
                        })
                    }
                    _ => None,
                };
                if let Some(go) = timed!(Light, crate::light::steer_glow_own(fauna, view, &fv, daylight, actions, fungal)) {
                    actions = go;
                    src = crate::Steer::Light;
                }
            }
        }
    }
    // BELLWING-LIFE-FIX: the nesting life's steering, over the light (which would hold a hungry
    // body at a flower inside a patch it was driven from): a driven-off body flies out of the
    // patch, a resident flies its chase, a mother flies back to feed her nestlings, a resident
    // outside its patch flies home. A looming shadow still wins (`nesting::steer_own`).
    if driven && !fled && flyer && fauna.config.founder(founder).nest.is_some() {
        if let Some((go, up)) = crate::nesting::steer_own(fauna, view) {
            actions = go;
            lift = up;
            lure = 0.0;
            src = crate::Steer::Nest;
        }
    }
    // RS-SEAMS: the skewgaze's own steering over its heuristic (its hunting, territory and
    // nest: [`crate::skewgaze::steer_own`], the next package's); a looming threat's flight wins.
    if driven && !fled && founder == crate::Founder::Skewgaze {
        if let Some((go, up, why)) = crate::skewgaze::steer_own(fauna, view, &fv, if sky.clock_on { sky.daylight } else { 1.0 }) {
            actions = go;
            lift = up;
            lure = 0.0;
            src = why;
        }
    }
    if driven && fauna.me.drinking && !fled && !pack
        && (heuristic || crate::wild_thirst::brain_can_drink(fauna, founder, got.decision, view))
        && !matches!(src, crate::Steer::Nurse | crate::Steer::Shallows | crate::Steer::Yield)
        && let Some((goal, go)) = crate::wild_thirst::goal(fauna, &fauna.me, view)
    {
        fauna.me.drink_goal = Some(goal);
        actions = go;
        lure = 0.0;
        lift = 0.0;
        src = crate::Steer::Drink;
    }
    // The stay-on-food readout: a heuristic body holding still to feed.
    if driven && prey && actions.feed > 0.5 && actions.forward <= fauna.config.teachers.forage_stay_forward {
        fauna.claim(move |f| f.ledger_mut().feed_still_ticks_by_founder[founder.index()] += 1);
    }
    // TWO-LAYER staged scenes (`Fauna::force_own`): a forced body holds its controller's
    // own answer over every heuristic-layer override above; the physical ways out below
    // (DROP, WADE-OUT) and the shallows still win.
    let forced = driven && !fauna.table().forced_own().is_empty() && fauna.table().forced_own().contains_key(&id) && src != crate::Steer::Shallows;
    if forced {
        timed!(Forced, true);
        (actions, lure, lift) = own;
        src = crate::Steer::Heuristic;
        fled = false;
        herded = false;
        side!(fauna, ls_teach).remove();
    }
    // DROP: a body trapped off its route graph (no walking way back on, no glide) for its
    // lineage's `drop.after_s` jumps down; last, as it is the only way out.
    if driven {
        if let Some(go) = timed!(Drop, jump::reflex_own(fauna, view, &fv)) {
            actions = go;
            lure = 0.0;
            lift = 0.0;
            src = crate::Steer::Drop;
        } else if let Some(go) = timed!(Wade, jump::wade_reflex_own(fauna, view)) {
            // WADE-OUT: held in water it may not wade, or on a pocket of its graph, it
            // walks out through water short of its drown depth; as DROP, a last way out.
            actions = go;
            lure = 0.0;
            lift = 0.0;
            src = crate::Steer::Wade;
        }
    }
    if lure > 0.0 && sky.clock_on && !fauna.config.founder(founder).lure_daylight {
        #[cfg(feature = "profile")]
        let _at = cubarium_voxel::profile::now();
        let a = &fauna.me;
        let v = view.config.voxel_m;
        let face_sky = a.pose.column_in(v, view.config.wrap()).map_or(1.0, |(cx, cz)| {
            view.sky_visibility(
                cx.rem_euclid(i64::from(view.config.width)),
                a.sense_layer(v),
                cz,
            )
        });
        if face_sky * sky.daylight >= fauna.config.life.day_line {
            lure = 0.0;
        }
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::LureDay, _at, lure == 0.0);
    }
    if searched.is_some_and(|go| (go.forward, go.turn) != (actions.forward, actions.turn)) {
        rove::overridden_own(fauna);
    }
    // SP-GROOM: an available body approaches infested kin through its normal routes.
    // Flight, a strike, and emergency feeding retain priority; escape routes also win, as
    // does a dependent young's walk to its mother (SP-FOLLOW).
    if driven && !fled && !forced && !matches!(src, crate::Steer::Drop | crate::Steer::Wade | crate::Steer::Nurse | crate::Steer::Drink) {
        let day = crate::perception::is_day(&fauna.config, sky.clock_on, sky.daylight);
        if let Some(go) = timed!(Groom, crate::groom::steer(fauna, i, view, &fv, day)) {
            actions = go;
            lure = 0.0;
            lift = 0.0;
            src = crate::Steer::Groom;
        }
    }
    // RHYTHMS-CADENCE: stop and go. A walker or climber searching or foraging on its own
    // steering moves in bouts with pauses to look and listen; flight and every directed
    // reflex above keep their pace. After the search leg's check, so a pause does not end
    // the leg.
    if driven && !fled && (prey || pack) {
        let period = manifest.cadence_ticks().max(1);
        #[cfg(feature = "profile")]
        let (at, asked) = (cubarium_voxel::profile::now(), actions);
        actions = pace(fauna, i, view.config.seed, src, actions, period);
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::Pace, at, (asked.forward, asked.turn) != (actions.forward, actions.turn));
    }
    timed!(Steer, {
        if let (Some(t), crate::Steer::Defend) = (defend_kick, src) {
            crate::defend::kick_now(fauna, t);
        }
        if src != crate::Steer::Drink {
            fauna.me.drink_goal = None;
        }
        side!(fauna, steer).insert(src);
        // EDGE: a reflex walk overridden by a later layer is not the one held.
        fauna.walk_commit(id, founder, src);
    });
    // CONTRACTS: the intent record (records only; no rule reads it).
    #[cfg(feature = "profile")]
    let intent_at = cubarium_voxel::profile::now();
    if driven {
        let held_before = fauna.me.intent;
        match (got.decision, got.prep.as_ref()) {
            (Some(d), Some(prep)) => {
                // The discrete actions: a rest request for the circadian stage, and a
                // kick at the subject (or the nearest threat it senses) when ready.
                if d.rest {
                    side!(fauna, rest_asks).insert(crate::RestAsk::Rest);
                } else {
                    side!(fauna, rest_asks).remove();
                }
                let kicked = d.kick && {
                    let target = d
                        .subject
                        .and_then(|r| prep.candidates.rows.get(r))
                        .and_then(|c| c.subject.body())
                        .or_else(|| side!(fauna, percepts).get().map(|p| p.best[usize::from(crate::perception::class::THREAT)]).filter(|t| t.known).map(|t| t.id));
                    target.is_some_and(|t| crate::kick::request(fauna, i, t, crate::kick::Source::Aimed).is_ok())
                };
                // A call kind (none, or the lineage's kind `call − 1`) into the substrate.
                let called = d.call > 0 && crate::calls::emit_own(fauna, usize::from(d.call) - 1);
                let executed = crate::Executed {
                    actions,
                    kick: kicked,
                    call: if called { d.call } else { 0 },
                    rest: if d.rest { crate::RestAsk::Rest } else { crate::RestAsk::Default },
                };
                crate::intent::record_brain(fauna, i, src, &d, prep, executed);
            }
            _ => {
                #[cfg(feature = "profile")]
                let _intent = cubarium_voxel::profile::start_fine(cubarium_voxel::profile::Phase::FaunaIntent);
                let teach = if heuristic {
                    {
                        let me = *fauna.me;
                        crate::intent::teacher_label_of(fauna, &me, &crate::intent::OwnSide::own(fauna), founder, src, actions, herded, fauna.controllers.at_carcass(id))
                    }
                } else {
                    crate::intent::Teach::default()
                };
                let valid = match got.prep.as_ref() {
                    Some(p) => p.intent_mask.clone(),
                    None => crate::intent::body_mask_of(fauna, &fauna.me, fauna.percept(id), founder),
                };
                let executed = crate::Executed { actions, ..crate::Executed::default() };
                crate::intent::record_own(fauna, founder, src, teach, &valid, executed);
            }
        }
        // LS-DEFEND: the stance sight shows (§2.1): guard while the guard intent is held —
        // a brain's held intent, or its defence layer's (never read off the record).
        let guard = crate::intent::menu_of(founder).index("guard");
        let guarding = match got.decision {
            Some(_) => guard.is_some_and(|g| usize::from(fauna.me.intent.held) == g),
            None => side!(fauna, ls_teach).get().and_then(|t| t.held) == Some("guard"),
        };
        fauna.me.stance = if guarding { crate::perception::stance::GUARD } else { crate::perception::stance::NONE };
        // The decision tap: the sample's inputs, the label before the hold and what was
        // held, for cloning (§10.2, §11.3).
        if let (Some(prep), true) = (got.prep.as_ref(), fauna.tap.is_some()) {
            let rec = fauna.me.intent;
            let sample = crate::TapDecision {
                tick: fauna.tick,
                prep: prep.clone(),
                held_before: held_before.held,
                proposal: rec.proposal,
                proposal_row: prep.candidates.row_of(rec.proposal_subject),
                held: rec.held,
                held_row: prep.candidates.row_of(rec.subject),
                executed: rec.executed,
                overridden: rec.overridden,
            };
            fauna.claim(move |f| {
                if let Some(t) = f.tap.as_mut() {
                    t.push_decision(id, founder, sample);
                }
            });
        }
    }
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::Intent, intent_at, driven);
    #[cfg(feature = "profile")]
    let hold_at = cubarium_voxel::profile::now();
    let a = &mut fauna.me;
    a.founder_state.held = actions;
    a.founder_state.lure = if lure.is_finite() { lure.clamp(0.0, 1.0) } else { 0.0 };
    // The lift (F1): clamped and deadbanded as the turn is.
    a.founder_state.lift = if lift.is_finite() && lift.abs() >= manifest.deadband {
        lift.clamp(-1.0, 1.0)
    } else {
        0.0
    };
    a.founder_state.feedback = IntervalFeedback::default();
    // P0, the executed-action tap: the observation, its controller's own answer and
    // what was held, after every layer above.
    if let Some(obs) = got.tapped.clone() {
        let a = &fauna.me;
        let clean_lure = |l: f64| if l.is_finite() { l.clamp(0.0, 1.0) } else { 0.0 };
        let clean_lift = |l: f64| if l.is_finite() && l.abs() >= manifest.deadband { l.clamp(-1.0, 1.0) } else { 0.0 };
        let own = crate::Held {
            actions: own.0,
            body: crate::controller::BodyActions { lure: clean_lure(own.1), lift: clean_lift(own.2), ..got.body },
        };
        let executed = crate::Held {
            actions: a.founder_state.held,
            body: crate::controller::BodyActions {
                sprint: 0.0,
                hunker: f64::from(a.hunkered),
                retract: f64::from(a.mobility.retract_ticks > 0),
                lure: a.founder_state.lure,
                lift: a.founder_state.lift,
                ..crate::controller::BodyActions::default()
            },
        };
        let sample = crate::TapSample { tick: fauna.tick, observation: obs, own, executed, steer: src };
        fauna.claim(move |f| {
            if let Some(t) = f.tap.as_mut() {
                t.push(id, founder, sample);
            }
        });
    }
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::Hold, hold_at, false);
}

/// PATROL-FROZEN: the patrol of a due lanternjaw ([`crate::hunt::steer`] on its decision).
/// Under test, [`patrol_switch::LIVE`] takes the old path instead (through the live layer:
/// a frozen decision bails and the serial lane decides it), the reference the independent
/// tests compare against.
fn patrol_steer(
    fauna: &mut crate::own::Own<'_>,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    occupancy: Option<crate::senses::Occ<'_>>,
) -> Option<(Actions, f64)> {
    #[cfg(test)]
    if patrol_switch::LIVE.load(std::sync::atomic::Ordering::SeqCst) {
        return fauna.with_live(|f| crate::hunt::steer(f, i, view, fv, occupancy)).flatten();
    }
    #[cfg(test)]
    let before = fauna.bailed();
    let got = crate::hunt::steer(fauna, i, view, fv, occupancy);
    #[cfg(test)]
    if fauna.is_frozen() {
        if !fauna.bailed() {
            patrol_switch::FROZEN_KEPT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        } else if !before {
            patrol_switch::BAILED_IN_PATROL.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    got
}

/// PATROL-FROZEN-TESTS: the test switch to the old patrol path and the count of patrols
/// decided on the frozen view and not bailed (process-global: one test per process, as
/// nextest runs them).
#[cfg(test)]
pub(crate) mod patrol_switch {
    use std::sync::atomic::{AtomicBool, AtomicU64};
    pub(crate) static LIVE: AtomicBool = AtomicBool::new(false);
    pub(crate) static FROZEN_KEPT: AtomicU64 = AtomicU64::new(0);
    pub(crate) static BAILED_IN_PATROL: AtomicU64 = AtomicU64::new(0);
}

/// PATROL-FROZEN: [`FaunaCore::face_sky`] for a decision. On a live base the layer's own call;
/// on a frozen one the cached sky under this terrain version, or on a miss a fresh read
/// (the value the cache would hold), cached by a claim as the circadian stage does.
fn face_sky_own(fauna: &mut crate::own::Own<'_>, view: &VoxelView<'_>, x: i64, y: u32, z: u32) -> f64 {
    if let Some(f) = fauna.live_mut() {
        return f.face_sky(view, x, y, z);
    }
    let version = view.terrain_version;
    let key = (x, y, z);
    if fauna.face_sky.0 == Some(version) {
        if let Some(&sky) = fauna.face_sky.1.get(&key) {
            return sky;
        }
    }
    let sky = view.sky_visibility(x, y, z);
    fauna.claim(move |f| {
        if f.face_sky.0 != Some(version) {
            cubarium_voxel::voxel_reader!(FaceSky, whole);
            f.face_sky.0 = Some(version);
            f.face_sky.1.clear();
        }
        f.face_sky.1.entry(key).or_insert(sky);
    });
    sky
}

/// **The stop-and-go pace** ([`crate::Cadence`]) over a heuristic body's held `actions`,
/// counted for `period` ticks (its controller interval): only on its own steering, a search
/// leg or off a spent patch (`src`), on the ground or a wall (not in the air), and moving —
/// faster than a stay on food (the teachers' `forage_stay_forward`), so a grazer browsing on
/// the go is paced and one holding still to feed is not; paused, it stands (no step, no turn,
/// its feeding as asked), else its forward is the bout's share.
pub(crate) fn pace<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, seed: u64, src: crate::Steer, actions: Actions, period: u64) -> Actions {
    let a = &fauna.animal(i);
    let Some(founder) = a.founder else {
        return actions;
    };
    // TEMPERAMENT: a restless body pauses less.
    let cadence = crate::temperament::Dials::of(&fauna.layer().config, a).cadence(&fauna.layer().core().config.founder(founder).cadence);
    let own = matches!(src, crate::Steer::Heuristic | crate::Steer::Search | crate::Steer::Leave);
    let footed = matches!(a.mobility.mode, crate::MobilityMode::Ground | crate::MobilityMode::Wall | crate::MobilityMode::Climb);
    let moving = actions.forward > fauna.layer().config.teachers.forage_stay_forward.max(0.0);
    if !cadence.on() || !own || !footed || !moving {
        return actions;
    }
    let p = cadence.at(seed, a.id, fauna.layer().tick);
    let paused = p.paused;
    fauna.defer(move |f| {
        f.ledger_mut().paced_ticks_by_founder[founder.index()] += period;
        if paused {
            f.ledger_mut().paused_ticks_by_founder[founder.index()] += period;
        }
    });
    if p.paused {
        return Actions { forward: 0.0, turn: 0.0, feed: actions.feed };
    }
    Actions { forward: actions.forward * p.speed, ..actions }
}

/// **The flee rule** of the prey heuristics (predation §2.7), `None` when there is
/// nothing to flee, read from the body's record ([`crate::perception`]): the grazer turns
/// away from the nearest threat it sees within `flee_sight_m` ahead of it (by the interim
/// rule: [`crate::kind_of`], so a still hunter beyond 0.5 m is not one, and not hidden by
/// terrain or foliage); the blind shredder turns away from tremor above
/// [`crate::PredationConfig::flee_tremor`] (with a live record, its hunters' footfall
/// only: [`crate::vigil::threat_tremor`]). Full forward, no feeding.
///
/// **S2**: a lineage whose table is live and that has a ground response
/// ([`crate::Vigilance::mode`]) runs that instead ([`crate::vigil::respond`]), on its record
/// alone; `held` is what its heuristic asked this sample.
#[cfg(test)]
pub(super) fn flee(
    fauna: &mut crate::Fauna,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    occupancy: Option<crate::senses::Occ<'_>>,
    held: Actions,
) -> Option<Actions> {
    fauna.lane(|cx| crate::own::Own::run(cx, i, |o| flee_own(o, i, view, fv, occupancy, held)))
}

/// [`flee`] for the deciding body ([`crate::own`]).
pub(super) fn flee_own(
    fauna: &mut crate::own::Own<'_>,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    occupancy: Option<crate::senses::Occ<'_>>,
    held: Actions,
) -> Option<Actions> {
    let a = *fauna.me;
    let founder = a.founder?;
    let config = &fauna.config;
    let hunted = Founder::ALL
        .iter()
        .any(|&f| config.founder(f).active_hunter().is_some_and(|h| h.hunts(founder)));
    if !hunted {
        return None;
    }
    let phys = config.founder(founder);
    if phys.senses.live && phys.vigilance.mode != crate::VigilMode::None {
        let want = crate::perception::Want { tremor: phys.vigilance.mode == crate::VigilMode::Freeze, ..Default::default() };
        crate::perception::refresh(fauna, i, view, occupancy, want);
        return crate::vigil::respond_own(fauna, i, view, fv, held);
    }
    let away = |turn: f64| Actions {
        forward: 1.0,
        turn,
        feed: 0.0,
    };
    let blind = founder.manifest().cone_range_m <= 0.0;
    if !blind && occupancy.is_none() {
        return None;
    }
    let want = crate::perception::Want { threats: !blind, tremor: blind, ..Default::default() };
    crate::perception::refresh(fauna, i, view, occupancy, want);
    let p = *fauna.percept(a.id)?;
    let ring = view.config.wrap_m();
    if blind {
        // FROZEN-PREY: a live record counts its hunters' footfall only (the capgnawer fled a
        // grazer's step, 0.6 of its awake time); without one, the S1 reading of every step.
        let [left, right] = if fauna.config.founder(founder).senses.live {
            crate::vigil::threat_tremor(&fauna.config, &a, &p, fauna.tick, ring)
        } else {
            p.tremor
        };
        if left + right < fauna.config.predation.flee_tremor {
            return None;
        }
        return Some(away(if left > right { 1.0 } else { -1.0 }));
    }
    let (fx, fz) = a.pose.forward();
    let (rx, rz) = (fz, -fx);
    let mut nearest: Option<(f64, f64)> = None;
    for t in p.tracks().iter().filter(|t| t.class == crate::perception::class::THREAT && t.modes & crate::perception::SIGHT != 0) {
        let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (t.x, t.z));
        let d = (dx * dx + dz * dz).sqrt();
        if d > fauna.config.predation.flee_sight_m || dx * fx + dz * fz < 0.0 || nearest.is_some_and(|(n, _)| d >= n) {
            continue;
        }
        nearest = Some((d, dx * rx + dz * rz));
    }
    let (_, side) = nearest?;
    Some(away(if side > 0.0 { -1.0 } else { 1.0 }))
}

/// **The arboreal refuge** (S2, [`crate::vigil`]): a grounded glider's walk to the nearest
/// stand it can climb within `search_m` that it can walk to (EDGE), walking into the stem
/// climbs it.
pub(crate) fn refuge_step<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    search_m: f64,
) -> Option<Actions> {
    glider::refuge_step(fauna, i, view, fv, search_m)
}

/// **The retraction** (AMPHIBIOUS-SNAIL, senses review §1): a body whose record holds a
/// threat it sensed by sight (a looming shadow within its short sight) or tremor at its
/// latest sensing stops and closes for its lineage's `retract_hold_s`
/// ([`crate::Amphibious`]), renewed while the threat stays. Reads the live record
/// ([`crate::perception`]); a lineage whose table is not live has no tracks and never
/// retracts.
pub(super) fn retract<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize) {
    let a = fauna.animal(i);
    let window = fauna.layer().config.perception.stagger_ticks();
    let now = fauna.layer().tick;
    let Some(p) = fauna.percept_now(a.id) else { return };
    let threat = p.tracks().iter().any(|t| {
        t.class == crate::perception::class::THREAT
            && t.modes & (crate::perception::SIGHT | crate::perception::TREMOR) != 0
            && now.saturating_sub(t.tick) <= window
    });
    if !threat {
        return;
    }
    retract_action(fauna, i);
}

/// Enter/renew retraction for its minimum hold, independently of the policy layer.
pub(super) fn retract_action<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize) {
    let Some(founder) = fauna.animal(i).founder else { return };
    let Some(am) = fauna.layer().core().config.founder(founder).amphibious else { return };
    if am.retract_hold_s <= 0.0 {
        return;
    }
    if fauna.animal(i).mobility.retract_ticks == 0 {
        fauna.defer(|f| f.ledger_mut().retracts += 1);
    }
    let m = &mut fauna.me_mut(i).mobility;
    m.retract_ticks = m.retract_ticks.max(crate::Hunter::ticks(am.retract_hold_s));
}

/// **The water reflex** (AMPHIBIOUS-SNAIL): a thirsty amphibious body out of water
/// ([`crate::Mobility::thirsty`], [`crate::Mobility::ashore`]) walks to the nearest support
/// face with standing water within its lineage's `water_search_m`, at most its step up
/// above its own face. A heuristic world query, not a sense (as the shallows reflex is).
/// With no reachable water it holds a random walking leg, if enabled.
pub(super) fn water_reflex<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>) -> Option<(Actions, Option<u64>)> {
    if !fauna.animal(i).mobility.thirsty {
        fauna.me_mut(i).mobility.water_wander_goal = None;
        return None;
    }
    if let Some(go) = to_water(fauna, i, view, fv) {
        fauna.me_mut(i).mobility.water_wander_goal = None;
        return Some(go);
    }
    water_wander(fauna, i, view, fv)
}

/// Plain water-search wander: a seeded random bearing to a held support face, using
/// the same route walker and press/shun bookkeeping as every amphibious reflex.
fn water_wander<L: crate::own::Rules + ?Sized>(
    fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>,
) -> Option<(Actions, Option<u64>)> {
    let a = fauna.animal(i);
    let phys = *fauna.layer().config.founder(a.founder?);
    let am = phys.amphibious.filter(|am| am.on_land)?;
    let leg = am.water_wander_leg_m;
    if !(leg > 0.0) || !a.mobility.ashore || !a.mobility.thirsty
        || a.mobility.mode != crate::MobilityMode::Ground || a.attached.is_some()
        || a.mobility.retract_ticks > 0 || a.state == State::Asleep
    {
        fauna.me_mut(i).mobility.water_wander_goal = None;
        return None;
    }
    if let Some(goal) = a.mobility.water_wander_goal.filter(|&s| s != a.site) {
        if let Some(go) = walk_to_face(fauna, i, view, fv, &[goal], leg, 0.0) {
            return Some(go);
        }
    }
    fauna.me_mut(i).mobility.water_wander_goal = None;
    let mut rng = cubarium_voxel::KeyedRng::keyed(
        u64::from_le_bytes(*b"waterleg"), view.config.seed, a.id, fauna.layer().tick,
    );
    // FACE_TRIES is the existing route-query budget, not an ecological parameter.
    for _ in 0..FACE_TRIES {
        let heading = rng.unit() * std::f64::consts::TAU;
        let Some(goal) = crate::flight::support_below(view,
            a.pose.x + leg * heading.sin(), a.pose.z + leg * heading.cos(),
            a.pose.y_m + phys.step_up_m,
        ) else { continue };
        if goal == a.site { continue }
        if let Some(go) = walk_to_face(fauna, i, view, fv, &[goal], leg, 0.0) {
            fauna.me_mut(i).mobility.water_wander_goal = Some(goal);
            return Some(go);
        }
    }
    None
}

/// The water reflex's walk: an amphibious body allowed on land, ashore on the ground and
/// free. M5's ripple-snail reads its nearest standing water by bounded walk distance;
/// an off-graph body retains the recovery walk ([`walk_to_face`]; SNAIL-STUCK).
pub(crate) fn to_water<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>) -> Option<(Actions, Option<u64>)> {
    let a = &fauna.animal(i);
    let founder = a.founder?;
    let phys = fauna.layer().core().config.founder(founder);
    let am = phys.amphibious.filter(|am| am.on_land)?;
    if !a.mobility.ashore || a.mobility.mode != crate::MobilityMode::Ground || a.attached.is_some() {
        return None;
    }
    if let Some(go) = field_walk(fauna, i, view, fv, am.water_search_m, false) {
        // Before a thirsty wander, try the recovery walk too. Other shore walks and
        // the disabled-wander arm retain the field's authoritative empty answer.
        if go.is_some() || !a.mobility.thirsty || !(am.water_wander_leg_m > 0.0) {
            return go;
        }
    }
    let faces = water_faces(&fauna.layer(), i, view, am.water_search_m, |_| true, FACE_TRIES);
    walk_to_face(fauna, i, view, fv, &faces, am.water_search_m, 0.0)
}

/// M5's frozen field walk. Outer None means no prepared field or an off-graph
/// body: keep the existing recovery walk. Inner None means no resource in reach.
fn field_walk<L: crate::own::Rules + ?Sized>(
    fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>,
    reach: f64, land: bool,
) -> Option<Option<(Actions, Option<u64>)>> {
    let a = fauna.animal(i);
    let founder = a.founder?;
    if founder != Founder::RippleSnail || !fauna.layer().config.maps.water_fields { return None }
    let field = fauna.layer().maps.water.0.clone().filter(|f| f.current(view))?;
    let graph = fauna.routes(view, founder);
    if !field.on_graph(&graph) { return None }
    let phys = *fauna.layer().config.founder(founder);
    let body = phys.body_at(a.body);
    let v = view.config.voxel_m;
    let r = body.footprint_radius();
    let from = graph.node_under(view, a.site, (a.pose.x, a.pose.z), r, body.headroom_voxels(v),
        phys.step_limits(v), phys.wade_depth_m(&body), (r / v).ceil().max(0.0) as u32)?;
    let bound = crate::maps::water::steps(fauna.layer().config.teachers.route_detour, reach, v);
    let shunned = fauna.walk_shunned(a.id, founder);
    let path = field.path_avoiding(from, land, bound, &shunned);
    #[cfg(feature = "profile")]
    if !land && cubarium_voxel::profile::oracle::on() {
        let faces = water_faces(&fauna.layer(), i, view, reach, |_| true, FACE_TRIES);
        let cands: Vec<_> = faces.iter().map(|&s| (0.0, FaunaCore::walk_key_face(s), s)).collect();
        let old = glider::walk_target(fauna, i, view, fv, &cands, reach, 0.0).map(|(_, k)| cands[k].2);
        let new = path.as_ref().and_then(|p| p.last()).map(|&j| graph.faces[j]);
        let old_steps = old.and_then(|s| graph.face(s)).and_then(|j| graph.path(from, j, bound)).map(|p| (p.len() - 1) as u32);
        let new_steps = path.as_ref().map(|p| (p.len() - 1) as u32);
        cubarium_voxel::profile::oracle::water_choice(old == new, old_steps, new_steps);
        // ORACLE-CHECK: the walk the snail reads against a search from it alone.
        let rebuilt = field.rebuilt_steps(from, land, bound, &shunned);
        cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::WaterWalk, rebuilt == new_steps);
    }
    #[cfg(not(feature = "profile"))]
    let _ = fv;
    let Some(path) = path else { return Some(None) };
    let goal = *path.last().expect("a path includes its start");
    let key = FaunaCore::walk_key_face(graph.faces[goal]);
    let aim = graph.waypoint(&path, (a.pose.x, a.pose.z), glider::ROUTE_LOOKAHEAD);
    Some(aim.map(|(x,z)| {
        let (dx,dz) = view.config.wrap_m().delta((a.pose.x, a.pose.z), (x,z));
        (glider::walk_toward(&a, dx, dz, 0.0), Some(key))
    }))
}

/// **SNAIL-STUCK: an amphibious body's walk to a face**, for its own reflexes (the water
/// reflex, the giving-up density, the trip ashore, the roam): of `faces`, best first, the
/// first it can walk to on its lineage's route graph, and the actions that walk it there —
/// straight at the face when the line is walkable, else along the route — as every other
/// reflex walk goes ([`glider::walk_target`], EDGE). A walk it presses against for
/// `teachers.press_replan_s` is given up for `teachers.press_shun_s` and the next taken.
/// With the walk, the key its target goes by, which the caller hands to
/// [`Fauna::walking_to`] under the layer that holds it. `None` when it can walk to none of
/// them: its heuristic steers.
///
/// It steered straight at the face's centre before, wherever the face was: a shelf's top
/// over its own column, a few millimetres away across the plane, turned it round its own
/// centre for hours; a face across a trench or up a wall it could not take held it
/// pressing and turning back.
pub(super) fn walk_to_face<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    faces: &[Site],
    search_m: f64,
    feed: f64,
) -> Option<(Actions, Option<u64>)> {
    let cands: Vec<(f64, u64, Site)> = faces.iter().take(FACE_TRIES).map(|&s| (0.0, FaunaCore::walk_key_face(s), s)).collect();
    let (go, k) = glider::walk_target(fauna, i, view, fv, &cands, search_m, feed)?;
    Some((go, Some(cands[k].1)))
}

/// The faces an amphibious reflex's walk tries, best first ([`walk_to_face`]): a cost bound
/// on the route searches, not a knob.
pub(super) const FACE_TRIES: usize = 16;

/// An amphibious reflex took body `id`'s held actions under layer `held`: its walk to the
/// face `key` starts or continues the pressed-walk clock (EDGE, [`Fauna::walking_to`]); a
/// hold that walks nowhere ends any walk an earlier layer of the sample put down.
pub(super) fn amphibious_walk_own(fauna: &mut crate::own::Own<'_>, key: Option<u64>, held: crate::Steer) {
    match key {
        Some(key) => fauna.walking_to(fauna.id, key, held),
        None => crate::own::side!(fauna, walk_pending).delete(),
    }
}

pub(crate) fn walk_to_place(a: &Animal, view: &VoxelView<'_>, site: Site, feed: f64) -> Actions {
    let v = view.config.voxel_m;
    let (x, z) = crate::pack::centre(site, v);
    let (dx, dz) = view.config.wrap_m().delta((a.pose.x, a.pose.z), (x, z));
    glider::walk_toward(a, dx, dz, feed)
}

/// The water reflex's search, without its thirst/ashore trigger or any writes.
pub(crate) fn water_target(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, reach: f64, keep: impl Fn(Site) -> bool) -> Option<Site> {
    let fauna = &fauna.see();
    water_faces(fauna, i, view, reach, keep, 1).into_iter().next()
}

/// The water reflex's faces, nearest first, up to `limit` of them that pass `keep`: every
/// support face with standing water within `reach` of body `i`, at most its step up above
/// its own face, not in its own column (a face over or under where it stands is no walk).
pub(crate) fn water_faces(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, reach: f64, keep: impl Fn(Site) -> bool, limit: usize) -> Vec<Site> {
    let fauna = &fauna.see();
    let Some(founder) = fauna.animals[i].founder else { return Vec::new() };
    let a = &fauna.animals[i];
    let phys = fauna.config.founder(founder);
    let c = view.config;
    let v = c.voxel_m;
    let reach = reach.max(0.0);
    let k = (reach / v).ceil() as i64;
    let up = (phys.step_up_m / v).floor().max(0.0) as u32;
    let (hx, hz) = (i64::from(a.site.x), i64::from(a.site.z));
    let ring = c.wrap_m();
    let top = (a.site.y + up).min(c.height.saturating_sub(1));
    // In range, nearest first (ties in scan order); the terrain and `keep` only after.
    let mut near: Vec<(f64, i64, u32)> = Vec::new();
    for canonical_z in c.wrap().z_span(hz as u32, k as u32).iter() {
        let dz = c.wrap().dz(hz, i64::from(canonical_z));
        let z = hz + dz;
        let Some(z) = c.wrap().z(z) else { continue; };
        for dx in -k..=k {
            if dx == 0 && dz == 0 {
                continue;
            }
            let x = (hx + dx).rem_euclid(i64::from(c.width));
            let (tx, tz) = ((x as f64 + 0.5) * v, (z as f64 + 0.5) * v);
            let (ddx, ddz) = ring.delta((a.pose.x, a.pose.z), (tx, tz));
            let d = (ddx * ddx + ddz * ddz).sqrt();
            if d <= reach {
                near.push((d, x, z as u32));
            }
        }
    }
    near.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut out = Vec::new();
    for (_, x, z) in near {
        if out.len() >= limit {
            break;
        }
        let Some(y) = view.highest_support_in(x, z, 0, top) else {
            continue;
        };
        if !(view.standing_depth_m(x, y, z) > 0.0) {
            continue;
        }
        let site = Site { x: x as u32, y, z };
        if keep(site) {
            out.push(site);
        }
    }
    out
}

/// **Ready for the trip ashore** (SNAIL-LAND-2): the laying's own test ([`lay`]) — an
/// egg-layer, not dormant, its hold met, no retry pending, a clutch its reserve pays for —
/// and not saving: with a clutch from surplus and a wait (`clutch_hold_max_s`), a reserve
/// short of the full clutch the reserve cap `cap` pays for waits out the wait first,
/// feeding where it is.
pub(crate) fn trip_ready(rule: &crate::Reproduction, st: &crate::ReproductionState, reserve: f64, cap: f64) -> bool {
    if rule.mode != crate::BirthMode::Eggs
        || rule.dormant
        || !rule.hold_met(st)
        || st.retry_ticks > 0
        || rule.clutch_for(reserve) == 0
    {
        return false;
    }
    let wait = rule.clutch_hold_max_ticks();
    let saving = rule.clutch_max > 0 && wait > 0 && rule.clutch_for(reserve) < rule.full_clutch(cap) && st.clutch_wait_ticks < wait;
    !saving
}

/// **The giving-up density** (SNAIL-LAND-2, [`crate::Amphibious::graze_give_up`]): an
/// amphibious grazer driven by its own heuristic, on the ground, awake, free, not
/// retracted and not thirsty, wanting food (its eating latch on), on a face whose edible
/// film (above the grazing refuge, TASTE) is under `graze_give_up` of one site's
/// underwater capacity, walks to the face
/// [`graze_target`] picks, feeding as it goes. `None` otherwise (its heuristic stays on
/// the film it tastes). A heuristic world query over the plant layer, as the roam is.
pub(super) fn graze_reflex<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    sky: &Sky,
) -> Option<(Actions, Option<u64>)> {
    let a = &fauna.animal(i);
    let founder = a.founder?;
    let phys = fauna.layer().core().config.founder(founder);
    let am = phys.amphibious.filter(|am| am.graze_give_up > 0.0 && am.graze_search_m > 0.0)?;
    let m = &a.mobility;
    if !a.eating
        || m.thirsty
        || m.retract_ticks > 0
        || m.mode != crate::MobilityMode::Ground
        || a.attached.is_some()
        || a.state == State::Asleep
    {
        return None;
    }
    let v = view.config.voxel_m;
    let k_site = fv.config.film_capacity_per_m2 * v * v;
    // TASTE: the edible film, above the grazing refuge, as its mouth tastes it.
    if !(k_site > 0.0) || fv.edible_film_at(a.site) >= am.graze_give_up * k_site {
        return None;
    }
    let roam = am.on_land && roam_hours(&fauna.layer(), &am, view, sky);
    let others: Vec<Site> = fauna
        .layer()
        .animals
        .iter()
        .filter(|b| b.id != a.id && b.founder == Some(founder))
        .map(|b| b.site)
        .collect();
    // SNAIL-STUCK: the richest faces first, to the first it can walk to.
    let faces = film_faces(view, &am, a, roam, k_site, &|s| fv.edible_film_at(s), &others, |_| true, FACE_TRIES);
    walk_to_face(fauna, i, view, fv, &faces, am.graze_search_m, 1.0)
}

/// **Where a grazer goes** ([`graze_reflex`]): over the support faces within
/// `graze_search_m` of body `a` (each column's highest at most `roam_search_m` above its
/// own face, as the roam's search), not in its own column, under standing water — or, with `roam`
/// (its roam hours, on land allowed), out of it on ground of `step_moisture_min` or more —
/// the face whose `film` per snail on it (itself counted; `others` are the lineage's other
/// bodies' faces) is at least `graze_worth · k_site` and beats its own face's film by the
/// most per metre. The offset `(dx, dz)` to its centre, metres (`x` wraps); `None` when no
/// face is worth the walk. The reflex walks to the first of [`film_faces`] it can reach
/// (SNAIL-STUCK); this is the first of them, for the tests of the choice.
#[cfg(test)]
pub(crate) fn graze_target<F: Fn(Site) -> f64>(
    view: &VoxelView<'_>,
    am: &crate::Amphibious,
    a: &Animal,
    roam: bool,
    k_site: f64,
    film: &F,
    others: &[Site],
) -> Option<(f64, f64)> {
    let site = film_target(view, am, a, roam, k_site, film, others, |_| true)?;
    let v = view.config.voxel_m;
    let (x, z) = crate::pack::centre(site, v);
    Some(view.config.wrap_m().delta((a.pose.x, a.pose.z), (x, z)))
}

/// The film reflex's scored search, with an additional sensory eligibility test.
pub(crate) fn film_target<F: Fn(Site) -> f64>(view: &VoxelView<'_>, am: &crate::Amphibious, a: &Animal, roam: bool, k_site: f64, film: &F, others: &[Site], keep: impl Fn(Site) -> bool) -> Option<Site> {
    film_faces(view, am, a, roam, k_site, film, others, keep, 1).into_iter().next()
}

/// [`graze_target`]'s faces, best first (ties in scan order), up to `limit` of them that
/// pass `keep`. Not in its own column (SNAIL-STUCK): a shelf's top over where it stands is
/// a different face a few millimetres off across the plane, and its film per metre beat
/// every other face's.
#[allow(clippy::too_many_arguments)]
pub(crate) fn film_faces<F: Fn(Site) -> f64>(
    view: &VoxelView<'_>,
    am: &crate::Amphibious,
    a: &Animal,
    roam: bool,
    k_site: f64,
    film: &F,
    others: &[Site],
    keep: impl Fn(Site) -> bool,
    limit: usize,
) -> Vec<Site> {
    let c = view.config;
    let v = c.voxel_m;
    let reach = am.graze_search_m;
    if !(reach > 0.0) || !(v > 0.0) {
        return Vec::new();
    }
    let here = film(a.site);
    let worth = am.graze_worth * k_site;
    let k = (reach / v).ceil() as i64;
    let rise = (am.roam_search_m.max(0.0) / v).ceil() as u32;
    let top = (a.site.y + rise).min(c.height.saturating_sub(1));
    let (hx, hz) = (i64::from(a.site.x), i64::from(a.site.z));
    let ring = c.wrap_m();
    // FAUNA-GROW: only the others standing in the scan's square can stand on a face it
    // scores, so each face's crowd is counted over those (the same count; the whole list
    // per face cost a scan of the lineage per face).
    let w = i64::from(c.width);
    let others_near: Vec<Site> = others
        .iter()
        .copied()
        .filter(|o| {
            let ddx = (i64::from(o.x) - hx).rem_euclid(w.max(1));
            c.wrap().dz(hz, i64::from(o.z)).abs() <= k && (ddx <= k || ddx >= w - k)
        })
        .collect();
    let mut scored: Vec<(f64, Site)> = Vec::new();
    for canonical_z in c.wrap().z_span(hz as u32, k as u32).iter() {
        let dz = c.wrap().dz(hz, i64::from(canonical_z));
        let z = hz + dz;
        let Some(z) = c.wrap().z(z) else { continue; };
        for dx in -k..=k {
            if dx == 0 && dz == 0 {
                continue;
            }
            let x = (hx + dx).rem_euclid(i64::from(c.width));
            let (tx, tz) = ((x as f64 + 0.5) * v, (z as f64 + 0.5) * v);
            let (ddx, ddz) = ring.delta((a.pose.x, a.pose.z), (tx, tz));
            let d = (ddx * ddx + ddz * ddz).sqrt();
            if d > reach || !(d > 0.0) {
                continue;
            }
            let Some(y) = view.highest_support_in(x, z as u32, 0, top) else {
                continue;
            };
            let s = Site { x: x as u32, y, z: z as u32 };
            let wet = view.standing_depth_m(x, y, s.z) > 0.0;
            if !wet && !(roam && body::ground_moisture(view, x, y, s.z) >= am.step_moisture_min) {
                continue;
            }
            let crowd = 1 + others_near.iter().filter(|&&o| o == s).count();
            #[cfg(feature = "profile")]
            if cubarium_voxel::profile::oracle::on() {
                let all = 1 + others.iter().filter(|&&o| o == s).count();
                cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::GrazeCrowd, all == crowd);
            }
            let per = film(s) / crowd as f64;
            if per < worth || per <= here {
                continue;
            }
            scored.push(((per - here) / d, s));
        }
    }
    // Best first; a ray (`keep`) only for faces taken in that order.
    scored.sort_by(|p, q| q.0.total_cmp(&p.0));
    scored.into_iter().map(|(_, s)| s).filter(|&s| keep(s)).take(limit).collect()
}

/// **The trip ashore to lay** (SNAIL-LAND, [`crate::EggSite::Shore`]). For an amphibious
/// body allowed on land whose lineage lays on the shore, on the ground, free, awake, not
/// retracted and not thirsty:
/// - **ready to lay** ([`trip_ready`]: its hold met, no retry pending, a clutch its reserve pays for,
///   not saving through its clutch wait): on a
///   shore egg face ([`shore_egg_site`]) whose nest is not crowded it holds still to lay;
///   otherwise it walks to the nearest such face within `egg_search_m` (SNAIL-LAND-2; it
///   was `roam_search_m`) whose round trip its drying clock can afford — the clock now plus twice the walk at cruise, at the drying rate of the
///   target's ground (times the day factor by day), stays under the line it turns back
///   at — and with none, its heuristic steers;
/// - **not ready**, ashore and outside its roam hours: back to the water ([`to_water`]):
///   after a laying, and a hatchling on the bank.
pub(super) fn shore_reflex<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, sky: &Sky) -> Option<(Actions, Option<u64>)> {
    let a = &fauna.animal(i);
    let founder = a.founder?;
    let phys = fauna.layer().core().config.founder(founder);
    if phys.egg_site != crate::EggSite::Shore {
        return None;
    }
    let am = phys.amphibious.filter(|am| am.on_land)?;
    let m = &a.mobility;
    if m.thirsty
        || m.retract_ticks > 0
        || m.mode != crate::MobilityMode::Ground
        || a.attached.is_some()
        || a.state == State::Asleep
    {
        return None;
    }
    let sc = body::effective_config(&fauna.layer().config, a);
    let rule = sc.reproduction;
    // SNAIL-LAND-2: ready by the laying's own rule — a layer saving for its full clutch
    // keeps feeding through its wait instead of holding still ashore.
    let ready = trip_ready(&rule, &a.reproduction, a.reserve, sc.reserve_of(a.body));
    if !ready {
        return if m.ashore && !roam_hours(&fauna.layer(), &am, view, sky) { to_water(fauna, i, view, fv) } else { None };
    }
    // It holds to lay on a shore face whose nest is not crowded (the laying's own test).
    if shore_egg_site(view, &am, a.site) && !nest_crowded(&fauna.layer(), i, view, &rule) {
        return Some((Actions { forward: 0.0, turn: 0.0, feed: 0.0 }, None));
    }
    // SNAIL-STUCK: the nearest it can walk to.
    let faces = shore_faces(&fauna.layer(), i, view, sky, am.egg_search_m, |_| true, FACE_TRIES);
    walk_to_face(fauna, i, view, fv, &faces, am.egg_search_m, 0.0)
}

/// The shore-egg reflex's nearest affordable, uncrowded egg face.
pub(crate) fn shore_target(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, sky: &Sky, reach: f64, keep: impl Fn(Site) -> bool) -> Option<Site> {
    let fauna = &fauna.see();
    shore_faces(fauna, i, view, sky, reach, keep, 1).into_iter().next()
}

/// [`shore_target`]'s faces, nearest first, up to `limit` of them that pass `keep`; not in
/// its own column (SNAIL-STUCK: a face over or under where it stands is no walk).
pub(crate) fn shore_faces(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, sky: &Sky, reach: f64, keep: impl Fn(Site) -> bool, limit: usize) -> Vec<Site> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let Some(founder) = a.founder else { return Vec::new() };
    let phys = fauna.config.founder(founder);
    let Some(am) = phys.amphibious else { return Vec::new() };
    let m = &a.mobility;
    let rule = body::effective_config(&fauna.config, a).reproduction;
    let c = view.config;
    let v = c.voxel_m;
    let day = sky.clock_on && sky.daylight >= fauna.config.life.day_line;
    let raining = view.is_raining();
    let back_at = if day && !raining { am.day_return_fraction } else { am.return_fraction };
    let speed = crate::body_of(&fauna.config, a).map_or(0.0, |b| b.length_m) * phys.cruise_body_lengths_per_s;
    if !(speed > 0.0) {
        return Vec::new();
    }
    // SNAIL-LAND-2: its own reach for the trip (it was `roam_search_m`).
    let reach = reach.max(0.0);
    let k = (reach / v).ceil() as i64;
    let (hx, hz) = (i64::from(a.site.x), i64::from(a.site.z));
    let ring = c.wrap_m();
    // A pond's bank stands above the bed: faces up to `roam_search_m` above its own.
    let rise = (am.roam_search_m.max(0.0) / v).ceil() as u32;
    let top = (a.site.y + rise).min(c.height.saturating_sub(1));
    // The faces in reach that pass the cheap tests, nearest first; the first that is a
    // shore egg face whose round trip the clock affords and whose nest is not crowded
    // (SNAIL-LAND-2) is the target.
    let mut near: Vec<(f64, f64, f64, Site)> = Vec::new();
    for canonical_z in c.wrap().z_span(hz as u32, k as u32).iter() {
        let dz = c.wrap().dz(hz, i64::from(canonical_z));
        let z = hz + dz;
        let Some(z) = c.wrap().z(z) else { continue; };
        for dx in -k..=k {
            if dx == 0 && dz == 0 {
                continue;
            }
            let x = (hx + dx).rem_euclid(i64::from(c.width));
            let Some(y) = view.highest_support_in(x, z as u32, 0, top) else {
                continue;
            };
            let z = z as u32;
            if view.standing_depth_m(x, y, z) > 0.0 || body::ground_moisture(view, x, y, z) < am.egg_moisture_min {
                continue;
            }
            let (tx, tz) = ((x as f64 + 0.5) * v, (f64::from(z) + 0.5) * v);
            let (ddx, ddz) = ring.delta((a.pose.x, a.pose.z), (tx, tz));
            let d = (ddx * ddx + ddz * ddz).sqrt();
            if d <= reach {
                near.push((d, ddx, ddz, Site { x: x as u32, y, z }));
            }
        }
    }
    near.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut out = Vec::new();
    for (d, _, _, s) in near {
        if out.len() >= limit {
            break;
        }
        // The clock's check: the round trip at the target's drying rate.
        let mut rate = am.drying_per_s(body::ground_moisture(view, i64::from(s.x), s.y, s.z));
        if day {
            rate *= am.day_drying_factor;
        }
        if raining {
            rate *= am.rain_drying_factor;
        }
        if !(m.dryness + rate * 2.0 * d / speed < back_at) || !shore_egg_site(view, &am, s) {
            continue;
        }
        let (fx, fz) = ((f64::from(s.x) + 0.5) * v, (f64::from(s.z) + 0.5) * v);
        // Sorted in the original distance/tie order. Reject unsuitable nests
        // before tracing a ray, then take the first perceptible one.
        if nest_crowded_at(fauna, a.id, founder, fx, fz, view, &rule) || !keep(s) {
            continue;
        }
        out.push(s);
    }
    out
}

/// Whether `sky` and the rain record make this an amphibious body's **roam hours**
/// (SNAIL-FIX): night (the clock on and daylight under the day line, or the clock off, as
/// the drying clock reads it), rain falling, or within its `roam_after_rain_s` of the last
/// rain.
pub(crate) fn roam_hours(fauna: &(impl crate::live::AsSee + ?Sized), am: &crate::Amphibious, view: &VoxelView<'_>, sky: &Sky) -> bool {
    let fauna = &fauna.see();
    let day = sky.clock_on && sky.daylight >= fauna.config.life.day_line;
    if !day || view.is_raining() {
        return true;
    }
    let after = (am.roam_after_rain_s.max(0.0) / DT).round() as u64;
    fauna
        .last_rain_tick
        .is_some_and(|t| fauna.tick.saturating_sub(t) <= after)
}

/// **The roam drive** (SNAIL-FIX, [`crate::Amphibious::roam_search_m`]): in its roam hours
/// ([`roam_hours`]) an amphibious body allowed on land, on the ground, awake, not thirsty,
/// not retracted, and not feeding where it stands (its eating latch on and its heuristic
/// tasting food) walks to the support face within `roam_search_m` that is out of water
/// and wet enough to step on (`step_moisture_min`) and holds the most film per metre of
/// distance (the plant layer's land film); in water with no such film in reach, to the
/// nearest such face. Its own face is never the target, so a sated body moves on from a
/// grazed patch. `None` otherwise: ashore with no land film in reach, its heuristic
/// (film chemistry, or its wander) steers. A heuristic world query, not a sense, as the
/// water reflex is.
pub(super) fn roam_reflex<L: crate::own::Rules + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    sky: &Sky,
    asked: Actions,
) -> Option<(Actions, Option<u64>)> {
    let a = &fauna.animal(i);
    let founder = a.founder?;
    let phys = fauna.layer().core().config.founder(founder);
    let am = phys.amphibious.filter(|am| am.on_land && am.roam_search_m > 0.0)?;
    let m = &a.mobility;
    if m.thirsty
        || m.retract_ticks > 0
        || m.mode != crate::MobilityMode::Ground
        || a.attached.is_some()
        || a.state == State::Asleep
        || (a.eating && asked.feed > 0.5)
        || !roam_hours(&fauna.layer(), &am, view, sky)
    {
        return None;
    }
    let reach = am.roam_search_m;
    let water_margin = phys.water_margin_m;
    let ashore = m.ashore;
    #[cfg(feature = "profile")]
    let _roam_scope = crate::act_profile::Context::enter(Some(founder));
    let field = fauna.layer().maps.water.0.clone().filter(|f|
        founder == Founder::RippleSnail && fauna.layer().config.maps.water_fields && f.current(view));
    let (mut film_faces, mut near) = super::reflex_scan::RoamFilm::with_field(view, fv, field.as_deref())
        .candidates(view, a, &am, water_margin, !ashore && field.is_none());
    #[cfg(feature = "profile")]
    if field.is_none() && cubarium_voxel::profile::oracle::on() {
        let old = roam_faces(view, fv, a, &am, water_margin, false);
        cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::RoamFaces,
            old.0 == film_faces && (ashore || old.1 == near));
    }
    // SNAIL-STUCK: to the first of them it can walk to (best first, ties in scan order); in
    // water with no land film it can walk to, to the nearest wet land it can.
    film_faces.sort_by(|p, q| q.0.total_cmp(&p.0));
    let film: Vec<Site> = film_faces.into_iter().map(|(_, s)| s).collect();
    if let Some(go) = walk_to_face(fauna, i, view, fv, &film, reach, 0.0) {
        return Some(go);
    }
    if ashore {
        return None;
    }
    if let Some(go) = field_walk(fauna, i, view, fv, reach, true) {
        return go;
    }
    // A cache unavailable to an off-graph body still uses the recovery scan.
    if field.is_some() {
        near = super::reflex_scan::RoamFilm::new(view, fv).candidates(view, a, &am, water_margin, true).1;
    }
    near.sort_by(|p, q| p.0.total_cmp(&q.0));
    let near: Vec<Site> = near.into_iter().map(|(_, s)| s).collect();
    walk_to_face(fauna, i, view, fv, &near, reach, 0.0)
}

/// **The faces the roam reflex scores** ([`roam_reflex`]), in its scan order: `(film per
/// metre, face)` for the land faces with edible film and `(distance, face)` for every wet
/// land face within `am.roam_search_m` of the body's pose. The scan walks the square of
/// columns round its site; a column counts when it has a support face, no water within
/// `water_margin_m`, enough moisture, and lies within the reach.
///
/// FAUNA-GROW-4: with `reach_first` the distance test (pose and column only) runs before the
/// column's support, water and moisture reads, so the square's corners outside the reach cost
/// nothing; every test is a pure read, so the order changes only the work, not the answer.
/// `false` is the old order, kept for the `CUB_ORACLE` check.
#[cfg(any(test, feature = "profile"))]
pub(crate) fn roam_faces(
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    a: &crate::Animal,
    am: &crate::body::Amphibious,
    water_margin_m: f64,
    reach_first: bool,
) -> (Vec<(f64, Site)>, Vec<(f64, Site)>) {
    let c = view.config;
    let v = c.voxel_m;
    let reach = am.roam_search_m;
    let k = (reach / v).ceil() as i64;
    let (hx, hz) = (i64::from(a.site.x), i64::from(a.site.z));
    let ring = c.wrap_m();
    // A pond's bank stands above the bed it grazes: faces up to the search reach above
    // its own (a slope it walks up in strides; the step rule refuses what it cannot).
    let top = (a.site.y + k.max(0) as u32).min(c.height.saturating_sub(1));
    // (score, face): the most film per metre; (distance, face): the nearest wet faces.
    let mut film_faces: Vec<(f64, Site)> = Vec::new();
    let mut near: Vec<(f64, Site)> = Vec::new();
    let within = |x: i64, z: u32| {
        let (tx, tz) = ((x as f64 + 0.5) * v, (f64::from(z) + 0.5) * v);
        let (ddx, ddz) = ring.delta((a.pose.x, a.pose.z), (tx, tz));
        let d = (ddx * ddx + ddz * ddz).sqrt();
        (d <= reach && d > 0.0).then_some(d)
    };
    for canonical_z in c.wrap().z_span(hz as u32, k as u32).iter() {
        let dz = c.wrap().dz(hz, i64::from(canonical_z));
        let z = hz + dz;
        let Some(z) = c.wrap().z(z) else { continue; };
        for dx in -k..=k {
            if dx == 0 && dz == 0 {
                continue;
            }
            let x = (hx + dx).rem_euclid(i64::from(c.width));
            let early = if reach_first {
                match within(x, z as u32) {
                    Some(d) => Some(d),
                    None => continue,
                }
            } else {
                None
            };
            let Some(y) = view.highest_support_in(x, z as u32, 0, top) else {
                continue;
            };
            let z = z as u32;
            if body::water_within(view, x, y, z, water_margin_m)
                || body::ground_moisture(view, x, y, z) < am.step_moisture_min
            {
                continue;
            }
            let Some(d) = early.or_else(|| within(x, z)) else { continue };
            // TASTE: the edible film, above the grazing refuge.
            let s = Site { x: x as u32, y, z };
            let film = fv.edible_film_at(s);
            if film > 0.0 {
                film_faces.push((film / d, s));
            }
            near.push((d, s));
        }
    }
    (film_faces, near)
}

/// **The shallows reflex** (roster mechanics fix 2): a walker on the ground (not aquatic)
/// standing in water deeper than it wades — put down in it, the water rose round it, or a
/// starving body shrank under the water it stood in — walks to the nearest support face
/// within [`crate::LifeConfig::shallows_search_m`] (horizontally, `x` wrapped) whose water
/// it wades, at most its step up above its own face, where its whole disc stands clear
/// and its centre is inside the strip's `z` ends. A heuristic world query, not a sense:
/// read by this reflex only, never an observation. `None` when it is not in too-deep water
/// or no such face is in reach.
pub(super) fn shallows_reflex<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>) -> Option<Actions> {
    let a = fauna.animal(i);
    let founder = a.founder?;
    let phys = *fauna.layer().core().config.founder(founder);
    if phys.aquatic || a.mobility.mode != crate::MobilityMode::Ground || a.attached.is_some() {
        return None;
    }
    let geometry = phys.body_at(a.body);
    let wade = phys.wade_depth_m(&geometry);
    let here = view.water_depth_m(i64::from(a.site.x), a.site.y, a.site.z);
    if here <= wade {
        return None;
    }
    let face = shallows_target(fauna, i, view, fauna.layer().config.life.shallows_search_m, |_| true)?;
    fauna.walking_to(a.id, FaunaCore::walk_key_face(face), crate::Steer::Shallows);
    Some(walk_to_place(&a, view, face, 0.0))
}

/// The shallows reflex's own way-on/standable-face query, without steering writes.
pub(crate) fn shallows_target<L: crate::own::Rules + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, reach: f64, keep: impl Fn(Site) -> bool) -> Option<Site> {
    let a = fauna.animal(i);
    let founder = a.founder?;
    let open = crate::passage_view(view, founder.passes_doors());
    let view = &open;
    let phys = *fauna.layer().core().config.founder(founder);
    let geometry = phys.body_at(a.body);
    let wade = phys.wade_depth_m(&geometry);
    let c = view.config;
    let v = c.voxel_m;
    let r = geometry.footprint_radius();
    let depth_m = f64::from(c.depth) * v;
    let limits = phys.step_limits(v);
    let k = (reach / v).ceil() as i64;
    let up = (phys.step_up_m / v).floor().max(0.0) as u32;
    let (hx, hz) = (i64::from(a.site.x), i64::from(a.site.z));
    let ring = c.wrap_m();
    let top = (a.site.y + up).min(c.height.saturating_sub(1));
    // EDGE: a face it pressed toward without a break is given up (`teachers.press_replan_s`).
    let shunned = fauna.walk_shunned(a.id, founder);
    // EDGE: off its lineage's route graph (whose faces are all within the adult's wade), its
    // own body's way back onto it (`RouteGraph::way_on`: its disc, its step, water no deeper
    // than it stands in) is the way out of the water, where one is within reach.
    {
        let graph = fauna.routes(view, founder);
        let own = (r / v).ceil().max(0.0) as u32;
        if graph.node_near(a.site, (a.pose.x, a.pose.z), own).is_none() {
            let cols = if reach.is_finite() && reach > 0.0 { (reach / v).ceil() as u32 } else { 0 };
            let way = graph.way_on(view, a.site, (a.pose.x, a.pose.z), r, geometry.headroom_voxels(v), limits, wade, own, cols);
            if let Some(f) = way.filter(|f| !shunned.contains(&FaunaCore::walk_key_face(*f)) && keep(*f)) {
                return Some(f);
            }
        }
    }
    // Seed the nearest search locally, then bound the rescan by that candidate.
    // Rank ties by the original z/dx scan, including its first occurrence when
    // the search square wraps around x more than once. `keep` is a pure predicate.
    let width = i64::from(c.width);
    let order = |s: Site| (s.z, (i64::from(s.x) - hx + k).rem_euclid(width) - k);
    let choose = |x: i64, z: i64, best: &mut Option<(f64, f64, f64, Site)>| {
        let Some(z) = c.wrap().z(z) else { return };
        let z = i64::from(z);
        if c.wrap().dz(hz, z).abs() > k { return; }
        let x = x.rem_euclid(width);
        let first_dx = (x - hx + k).rem_euclid(width) - k;
        if first_dx > k {
            return; // This column was outside the original search square.
        }
        let tx = (x as f64 + 0.5) * v;
        let tz = (z as f64 + 0.5) * v;
        let (ddx, ddz) = ring.delta((a.pose.x, a.pose.z), (tx, tz));
        let d = (ddx * ddx + ddz * ddz).sqrt();
        if !(d <= reach && best.is_none_or(|(b, _, _, s)| d < b || (d == b && (z as u32, first_dx) < order(s)))) {
            return;
        }
        let Some(y) = view.highest_support_in(x, z as u32, 0, top) else {
            return;
        };
        if view.water_depth_m(x, y, z as u32) > wade {
            return;
        }
        // Only where the body itself can stand: its centre inside the strip's z
        // ends, its disc clear over the face. Sight rejects range/FOV cheaply.
        if tz < r || tz > depth_m - r {
            return;
        }
        let face = Site { x: x as u32, y, z: z as u32 };
        if shunned.contains(&FaunaCore::walk_key_face(face)) || !keep(face) || !body::disc_clear_on_face(view, &geometry, face, limits) {
            return;
        }
        *best = Some((d, ddx, ddz, face));
    };
    let mut best = None;
    // A nearby face commonly wins on dry ground. This only seeds a bound; it
    // neither returns early nor replaces the original search if nothing is seen.
    let local = k.clamp(0, 1);
    for dz in -local..=local {
        for dx in -local..=local {
            choose(hx + dx, hz + dz, &mut best);
        }
    }
    if let Some((d, _, _, _)) = best {
        // A winning face lies inside this square about the actual pose. Pad by
        // one column so rounding at its boundary cannot exclude an equal tie.
        let span = (d / v).ceil() as i64 + 1;
        let cx = (a.pose.x / v).floor() as i64;
        let cz = (a.pose.z / v).floor() as i64;
        let zs = if c.topology.wraps_z() {
            c.wrap().z_span(c.wrap().z(cz).unwrap(), span as u32)
        } else {
            let Some(zs) = cubarium_voxel::Span::clipped((cz - span).max(hz - k), (cz + span).min(hz + k), c.depth) else { return best.map(|(_, _, _, face)| face) };
            zs
        };
        for z in zs.iter().map(i64::from) {
            for x in cx - span..=cx + span {
                choose(x, z, &mut best);
            }
        }
    } else {
        for dz in -k..=k {
            for dx in -k..=k {
                choose(hx + dx, hz + dz, &mut best);
            }
        }
    }
    best.map(|(_, _, _, face)| face)
}

#[cfg(test)]
#[path = "reflex_independent_tests.rs"]
mod reflex_independent_tests;

#[cfg(test)]
#[path = "water_fields_indep_tests.rs"]
mod water_fields_indep_tests;

#[cfg(test)]
#[path = "snail_wander_indep_tests.rs"]
mod snail_wander_indep_tests;

#[cfg(test)]
#[path = "patrol_frozen_tests.rs"]
mod patrol_frozen_tests;

#[cfg(test)]
#[path = "patrol_frozen_indep_tests.rs"]
mod patrol_frozen_indep_tests;
