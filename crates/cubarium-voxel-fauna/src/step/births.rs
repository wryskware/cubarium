//! Step 6, reproduction: gestation, laying, nests, clutches and hatching.

use super::*;

/// Step 6: **reproduction** — the gestation escrow, live birth, egg laying, incubation
/// and hatching, in that one place.
///
/// The rule the two founder lineages were given
/// (`design/handoffs/voxel-reproduction-2026-09-21.md`, and the escrow of
/// `design/evolution.md` §"Birth, mutation, and lineage"), replacing the placeholder
/// that let any adult at `birth_body` with `birth_cost` of reserve give birth every
/// tick it could:
///
/// 1. **Eligibility.** Structure at `birth_body` and a reserve at or above the
///    offspring package plus `surplus_floor`, held unbroken for `surplus_hold_s`. Any
///    tick below the floor resets the counter, and a body inside its post-offspring
///    refractory is not accumulating at all.
/// 2. **Gestation** ([`crate::BirthMode::Gestation`]). The package leaves the reserve in
///    equal instalments over `gestation_s` into an [`crate::Escrow`] on the animal,
///    mineral and energy pro rata per instalment by the same fraction rule every other
///    transfer in this world uses. The escrow pays no upkeep and the parent cannot
///    spend it. A parent that cannot pay an instalment — or that dies carrying one —
///    loses `gestation_loss_fraction` of the escrowed organic matter to respiration and
///    gets the rest back, mineral included.
/// 3. **Birth.** At term the escrow is split among its `young` newborns, and
///    `birth_interval_s` of refractory follows.
/// 4. **Laying** ([`crate::BirthMode::Eggs`]). A whole clutch is paid out of the reserve
///    in one tick and left on the face the parent stands on, which must hold litter;
///    otherwise nothing happens and nothing is paid. Then the same refractory.
/// 5. **Incubation.** Ordinary eggs pay no upkeep; dormant eggs pay [`egg_upkeep`]. A clutch whose face is gone or under water
///    deeper than the lineage's `drown_depth_m` goes to carrion where it lies; at
///    `incubation_s` the rest hatch together into `body_min` juveniles holding what
///    their egg had left.
///
/// **Paid, never free, at every step**: an offspring's organic matter, mineral and
/// energy are the parent's, an interrupted gestation's loss is booked as respiration
/// with its energy as heat, and a lost clutch is deposited. The layer's stored totals
/// count an escrow and a clutch ([`crate::FaunaView::organic`]), so none of this can
/// create or destroy matter without the residual saying so.
///
/// **A newborn or hatchling inherits no mind.** Each is given a *fresh* controller of
/// its lineage from that lineage's registered [`crate::ControllerFactory`] — never the
/// parent's instance, which would mean two bodies sharing one memory. A lineage with no
/// factory registered breeds resting bodies, which is the pre-existing behaviour.
///
/// **ECS-S5, component mode.** The parents' decisions — each eligibility clock, then each
/// layer's site query on the body as its clock left it — are one parallel pass over the body
/// components ([`crate::ecs::Bodies::each_body`]); the queries come back sorted by id. The
/// gestations and layings that pay, open escrows, draw litters, take ids and write clutches,
/// packs and the ledger stay a serial apply in id order, in a lane over the components
/// (ECS-S8a, [`apply_births`]). A newborn is a **pending spawn** at the lane's tail: it gets its
/// entity at the barrier ([`crate::ecs::settle`]), so this tick's later per-body passes (the
/// deaths' pass) do not see it, and the burrs' lane passes it by (`burrs`).
pub(super) fn reproduce(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, view: &VoxelView<'_>, flora: &mut Flora, dusk: bool) {
    if !fauna.births_enabled {
        // COLONY C2: the anchored bodies return for their own phase and the deaths. A colony
        // is a living body, so its phase (takes, brood, top-up, turnover, defence, abscond)
        // runs with births off as every body's upkeep does; only its buds wait for births
        // to be on ([`crate::colony::step`]). The larva field itself does not step.
        bodies.lane(fauna, |fauna| {
            restore_anchored(fauna);
            let mut unborn = Vec::new();
            crate::colony::step(fauna, view, flora, &mut unborn);
            debug_assert!(unborn.is_empty(), "a colony buds only with births on");
            // A dormant egg still hears, runs out of viability and dies to the litter with
            // births off; only its hatching waits for births to be on.
            let mut none = Vec::new();
            dormant_eggs(fauna, view, flora, false, &mut none);
        });
        return;
    }
    // ECS-S8a: the frozen point the births read the bodies from (the clutches' fates, the
    // parents' decisions): the bodies as the act, the kicks, the hits and grooming left them.
    cubarium_voxel::voxel_spot!("births.frozen", { bodies.to_frozen(fauna) });
    cubarium_voxel::voxel_spot!("births.clutch_shore", {
        timed!(BirthClutch, clutch_fate(&mut bodies.apply(fauna), view, flora));
        timed!(BirthShore, shore_eggs(&mut bodies.apply(fauna), view, flora));
    });
    let parents = bodies.roster().len();
    // NEST-INDEX: in the parents' loop the newborns wait in `newborns`; a laying only
    // appends a clutch.
    fauna.nest.open();
    // FAUNA-PAR, ECS-S5: every parent's eligibility clock and then its site query, one body
    // at a time in the component pass ([`decide_parents`]: each reads and writes its own
    // body only), then the gestations and layings in body order.
    let pre = cubarium_voxel::voxel_spot!("births.decide", { decide_parents(fauna, bodies, view, flora) });
    debug_assert_eq!(pre.len(), parents);
    // ECS-S8a: the applies in a lane, on the components; a newborn is a pending spawn.
    cubarium_voxel::voxel_spot!("births.apply", { bodies.lane(fauna, |fauna| apply_births(fauna, view, flora, dusk, parents, &pre)) });
}

/// [`reproduce`]'s serial applies, in a lane (ECS-S8a): the gestations and layings in body
/// order, the hatchings, the larva field, the colony phase, the dormant eggs, then the
/// newborns as pending spawns with their controllers.
fn apply_births(fauna: &mut Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora, dusk: bool, parents: usize, pre: &[Option<LaySite>]) {
    let mut newborns: Vec<Animal> = Vec::new();
    // LIFE-HISTORY: the biological year and Core dry-season clock, for seasonal breeders.
    let year = view.year();
    let dry = view.dry_season_clock();
    debug_assert_eq!(fauna.animals.len(), parents, "the lane's bodies are the frozen roster's");
    // ECO-BW-2: the crown hosts laid on so far this tick, in body order ([`lay`]).
    let mut laid_on: Vec<crate::larva::LarvaHost> = Vec::new();
    cubarium_voxel::voxel_seq!(spots, "births.parents");
    for i in 0..parents {
        let sc = body::effective_config(&fauna.config, &fauna.animals[i]);
        let rule = sc.reproduction;
        match rule.mode {
            crate::BirthMode::Gestation => {
                #[cfg(feature = "profile")]
                let (at, before) = (cubarium_voxel::profile::now(), newborns.len());
                gestate_in(fauna, i, &sc, &rule, (view.config.seed, year, dry), &mut newborns);
                #[cfg(feature = "profile")]
                cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::BirthGestate, at, newborns.len() > before);
            }
            crate::BirthMode::Eggs => timed!(BirthLay, lay(fauna, i, view, flora, &sc, &rule, pre[i], &mut laid_on)),
        }
    }
    fauna.nest.close();
    cubarium_voxel::voxel_seq_next!(spots, "births.after_parents");
    timed!(BirthHatch, hatch(fauna, view, &mut newborns));
    // BELLWING-LIFE: the nesting lineages' patches, nests and fledglings.
    cubarium_voxel::voxel_spot!("births.nesting", { crate::nesting::step(fauna, view, flora, &mut newborns) });
    // LARVA: the larva field's deaths, growth and emergence; emerged adults are born here.
    timed!(BirthLarva, crate::larva::step_field(fauna, view, flora, &mut newborns));
    // RS-SEAMS: the rimling's stocks, beside the larva field: the flying pods' motion (every
    // `rimling.pod_move_s`), the pods' ecology and the soil egg bank, each on its own phase.
    // No bodies are born of them (a counted lineage has none).
    cubarium_voxel::voxel_spot!("births.rimling", { rimling_steps(fauna, view, flora) });
    // COLONY C1: the anchored bodies return, aged a tick, for their own phase, which runs on
    // the larva field's clock right after it (colony plan §3), and for the deaths.
    timed!(BirthColony, {
        restore_anchored(fauna);
        crate::colony::step(fauna, view, flora, &mut newborns);
    });
    timed!(BirthDormant, dormant_eggs(fauna, view, flora, dusk, &mut newborns));
    #[cfg(feature = "profile")]
    let insert_at = cubarium_voxel::profile::now();
    let fresh: Vec<(u64, Founder)> = newborns
        .iter()
        .filter_map(|n| n.founder.map(|f| (n.id, f)))
        .collect();
    for mut n in newborns {
        // A newborn flyer is perched on the face it was born on (F1).
        // One hatched in the vines (VINE-C) already clings to its face.
        // An adult emerging in a vaulttree's crown (LARVA) is already flying there.
        if n.mobility.perch.is_none()
            && n.mobility.mode != crate::MobilityMode::Fly
            && n.founder.is_some_and(|f| fauna.config.founder(f).flight.is_some())
        {
            n.pose.y_m = crate::surface_m(n.site.y, view.config.voxel_m);
            let site = n.site;
            crate::flight::perch_on_face(&mut n, site);
        }
        fauna.insert(n);
    }
    for (id, founder) in fresh {
        if let Some(controller) = fauna.factories.make(founder) {
            fauna.controllers.set(id, controller);
        }
    }
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::BirthInsert, insert_at, false);
}

/// **The rimling's steps on their clocks** (RS-SEAMS; [`crate::pods::RimlingConfig`]): the flying
/// pods' motion every `pod_move_s` (unphased, like the animals' water map: a 4 Hz piece cannot
/// keep off the 10- and 20-tick pieces), the pods' ecology every `pod_step_s` on
/// [`cubarium_voxel::cadence::RIMLING`], the soil egg bank every `egg_step_s` on
/// [`cubarium_voxel::cadence::RIMLING_EGGS`]. Each hook is its own module's.
fn rimling_steps(fauna: &mut Cx<'_>, view: &VoxelView<'_>, flora: &mut Flora) {
    use cubarium_voxel::cadence;
    let r = fauna.config.rimling;
    let tick = fauna.tick;
    let every = |s: f64| cubarium_voxel::ticks_at_least_one(s.max(cubarium_voxel::DT));
    if cadence::on_phase(tick, every(r.pod_move_s), 0) {
        crate::pods::step_motion(fauna, view, flora);
    }
    if cadence::on_phase(tick, every(r.pod_step_s), cadence::RIMLING) {
        crate::pods::step_ecology(fauna, view, flora);
    }
    if cadence::on_phase(tick, every(r.egg_step_s), cadence::RIMLING_EGGS) {
        crate::rimling_eggs::step(fauna, view, flora);
    }
}

/// The refractory counts down, and the surplus counter moves: up on an eligible tick,
/// back to zero on any tick that is not. A body already gestating is not accumulating a
/// *second* offspring's hold, so its counter stands still. (Body `i` of the roster, for
/// tests; the tick runs [`eligibility_tick`] in the parents' pass, [`decide_parents`].)
#[cfg(test)]
pub(super) fn advance_eligibility(
    fauna: &mut crate::Fauna,
    i: usize,
    sc: &SpeciesConfig,
    rule: &crate::Reproduction,
) {
    let id = fauna.roster()[i].id;
    eligibility_tick(&mut fauna.body_mut(id), sc, rule);
}

/// [`advance_eligibility`] on one body: its own record only.
pub(super) fn eligibility_tick(a: &mut Animal, sc: &SpeciesConfig, rule: &crate::Reproduction) {
    a.reproduction.retry_ticks = a.reproduction.retry_ticks.saturating_sub(1);
    if a.reproduction.refractory_ticks > 0 {
        a.reproduction.refractory_ticks -= 1;
        a.reproduction.surplus_ticks = 0;
        a.reproduction.window.reset();
        return;
    }
    if a.reproduction.escrow.is_some() {
        return;
    }
    // COLONIST-BODY: a lineage that does not breed by the animal rule is never eligible.
    let eligible = rule.breeds
        && a.body >= sc.birth_body
        && a.reserve >= rule.surplus_reserve(sc)
        && rule.package_cost(sc) > 0.0;
    let hold = rule.hold_ticks();
    a.reproduction.window.tick(eligible, hold);
    a.reproduction.surplus_ticks = a.reproduction.window.count_for(hold);
    a.reproduction.eligible_now = eligible;
}

/// One gestating body's tick: open an escrow when the hold has elapsed, pay this tick's
/// instalment, and hand back the newborn at term. `None` on every other tick.
#[cfg(test)]
pub(super) fn gestate(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    sc: &SpeciesConfig,
    rule: &crate::Reproduction,
    (seed, year): (u64, Option<cubarium_voxel::weather::Year>),
    newborns: &mut Vec<Animal>,
) {
    gestate_in(
        fauna,
        i,
        sc,
        rule,
        (seed, year, cubarium_voxel::weather::DrySeasonClock::Off),
        newborns,
    );
}

pub(super) fn gestate_in(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    sc: &SpeciesConfig,
    rule: &crate::Reproduction,
    (seed, year, dry): (
        u64,
        Option<cubarium_voxel::weather::Year>,
        cubarium_voxel::weather::DrySeasonClock,
    ),
    newborns: &mut Vec<Animal>,
) {
    let a = &fauna.animals[i];
    if a.reproduction.escrow.is_none() {
        if !rule.hold_met(&a.reproduction) || a.reproduction.retry_ticks > 0 {
            return;
        }
        if at_body_ceiling(fauna, i, rule) {
            return;
        }
        // R3: a pack lineage's litter — only its pack's breeder conceives, no sooner than
        // `litter_interval_s` after its last litter, 2 to `litter_size_max` young.
        let young = match litter_size(fauna, i, sc, rule, seed) {
            Litter::One => 1,
            Litter::Of(n) => n,
            Litter::Not => return,
        };
        // BONDS stage 1: a social lineage's carrier conceives with its mate (`pair_ready`).
        let mate = crate::bonded::pair_ready(fauna, i).and_then(|m| fauna.animals.index_of(m));
        // LIFE-HISTORY: a breeding season conceives only inside its window, and no more
        // than `litters_per_year` times a year; BONDS stage 1: counted on both partners.
        let allows = |fauna: &crate::live::Cx<'_>, k: usize| rule.season_allows_in(year, dry, season_of(fauna, k));
        if !allows(fauna, i) || mate.is_some_and(|m| !allows(fauna, m)) {
            fauna.ledger_mut().season_waits += 1;
            return;
        }
        if let Some(y) = year.filter(|_| rule.litters_per_year > 0) {
            count_season(fauna, i, y.number);
            if let Some(m) = mate {
                count_season(fauna, m, y.number);
            }
        }
        let sire = mate.map(|m| {
            let id = fauna.animals[m].id;
            (id, fauna.side.kin.get(&id).copied().unwrap_or(crate::kin::Kin::founder(id)))
        });
        fauna.animals[i].reproduction.escrow = Some(crate::Escrow {
            young,
            sire,
            ..crate::Escrow::default()
        });
        fauna.ledger_mut().gestations_opened += 1;
    }
    let n = rule.gestation_ticks();
    let (paid, young) = {
        let e = fauna.animals[i].reproduction.escrow.expect("an open escrow");
        (e.ticks, e.young.max(1))
    };
    let k = paid + 1;
    // The instalment is the distance to this tick's **cumulative target**, so the
    // instalments sum to `birth_cost` exactly however the division rounds, and the last
    // one closes whatever the earlier ones left.
    let target = rule.package_cost(sc) * f64::from(young) * (k as f64 / n as f64);
    let want = target
        - fauna.animals[i]
            .reproduction
            .escrow
            .expect("an open escrow")
            .organic;
    if want > 0.0 {
        // "If the parent's reserve hits zero mid-gestation ... the gestation fails": a
        // reserve that cannot pay this instalment in full is that condition, and a
        // reserve at zero cannot pay anything. Nothing is part-paid.
        if fauna.animals[i].reserve < want {
            fail_gestation(fauna, i, rule);
            return;
        }
        let a = &mut fauna.animals[i];
        let paid = take_from_reserve(a, want);
        if let Some(f) = a.founder {
            fauna.ledger_mut().reproduction_by_founder[f.index()] += paid.organic;
        }
        let a = &mut fauna.animals[i];
        let e = a.reproduction.escrow.as_mut().expect("an open escrow");
        e.organic += paid.organic;
        e.mineral += paid.mineral;
        e.energy += paid.energy;
    }
    let e = fauna.animals[i]
        .reproduction
        .escrow
        .as_mut()
        .expect("an open escrow");
    e.ticks = k;
    if k < n {
        return;
    }
    // Term. The escrow becomes the newborn, whole: this is the same parcel the parent
    // paid for, so nothing is clamped and nothing is rounded away.
    let e = fauna.animals[i]
        .reproduction
        .escrow
        .take()
        .expect("an open escrow");
    book_first_young(fauna, i);
    let (mut core, animals) = fauna.split();
    let a = &mut animals[i];
    a.reproduction.refractory_ticks = rule.interval_ticks();
    a.reproduction.surplus_ticks = 0;
    a.reproduction.window.reset();
    a.reproduction.given += e.organic;
    if let (Some(r), Some(f)) = (core.census_readout_mut(), a.founder) {
        r.organic_given[f.index()] += e.organic;
    }
    let (site, species, pose, founder, mother) = (a.site, a.species, a.pose, a.founder, a.id);
    let dials = a.temperament;
    // A litter's parcel is split evenly; the last young takes what division left, so the
    // parcels sum to the escrow exactly.
    let young = e.young.max(1);
    let mut left = Taken {
        organic: e.organic,
        mineral: e.mineral,
        energy: e.energy,
    };
    for k in 0..young {
        let share = if k + 1 == young {
            left
        } else {
            let f = 1.0 / f64::from(young);
            Taken {
                organic: e.organic * f,
                mineral: e.mineral * f,
                energy: e.energy * f,
            }
        };
        left.organic -= share.organic;
        left.mineral -= share.mineral;
        left.energy -= share.energy;
        let mut n = newborn(
            fauna,
            (species, founder),
            (site, pose),
            sc.body_min,
            share,
            sc.lifespan_median_s,
            Some(dials),
        );
        // SP-NURSE: the young knows its mother ([`crate::nurse`]).
        n.mother = Some(mother);
        if let Some(f) = founder {
            fauna.census_books_mut().live_born_by_founder[f.index()] += 1;
        }
        newborns.push(n);
    }
    if founder.is_some_and(|f| fauna.config.founder(f).pack.is_some()) {
        let litter: Vec<u64> = newborns[newborns.len() - young as usize..].iter().map(|n| n.id).collect();
        born_social(fauna, view_den(fauna, mother), mother, e.sire, &litter);
        fauna.ledger_mut().litters += 1;
        fauna.ledger_mut().pups_born += u64::from(young);
    }
}

/// Body `id`'s den (BONDS stage 1).
fn view_den(fauna: &crate::live::Cx<'_>, id: u64) -> Option<Site> {
    fauna.side.place_memory.get(&id).and_then(|m| m.den)
}

/// **A litter's social start** (BONDS stage 1, the bond plan §2): newborns `litter` of
/// `carrier`, whose den is `den`, sired by `sire` (its id and its pedigree at conception):
/// - each newborn's pedigree from its carrier and its sire ([`crate::kin::Kin::of_birth`]);
/// - each newborn's den is its carrier's;
/// - each newborn's odour is its carrier's (BONDS-ODOUR: the den smell, [`crate::odour`]),
///   and always one (a carrier carrying none, which no world path makes: its own key);
/// - the birth's bonds ([`crate::bonds::on_birth`]): carrier and newborns, the sire (if it is
///   still the carrier's living mate) and newborns, littermates;
/// - the carrier's and the sire's last litter is now.
///
/// A serial stage (the births lane): it writes several bodies' side tables, the newborns'
/// while they are pending spawns.
pub(crate) fn born_social(fauna: &mut crate::live::Cx<'_>, den: Option<Site>, carrier: u64, sire: Option<(u64, crate::kin::Kin)>, litter: &[u64]) {
    let now = fauna.tick;
    let Some(ci) = fauna.animals.index_of(carrier) else { return };
    let c = fauna.animals[ci];
    let Some(r) = crate::bonds::Rules::of_body(&fauna.config, &c) else { return };
    let ckin = fauna.side.kin.get(&carrier).copied();
    // The carrier's den keeps its age for the young born to it (BONDS-DENS).
    let since = fauna.side.place_memory.get(&carrier).filter(|m| m.den.is_some() && m.den == den).map_or(now, |m| m.den_since);
    let smell = fauna.side.odour.get(&carrier).copied();
    for &n in litter {
        let k = crate::kin::Kin::of_birth(n, (carrier, ckin.as_ref()), sire.as_ref().map(|(m, k)| (*m, Some(k))));
        fauna.side.kin.insert(n, k);
        fauna.side.place_memory.entry(n).or_default().adopt_den(den, since, now);
        fauna.side.odour.insert(n, smell.unwrap_or_else(|| crate::odour::arrival_odour(n)));
    }
    let mate = crate::bonded::living_mate(fauna, carrier).filter(|&m| sire.is_some_and(|s| s.0 == m));
    let care_ticks = c
        .founder
        .and_then(|f| fauna.config.founder(f).pack)
        .map_or(0, |t| (t.independence_age_s / DT).ceil().max(0.0) as u64);
    crate::bonds::on_birth(&mut fauna.side.bonds, &r, now, care_ticks, carrier, mate, litter);
    fauna.animals[ci].reproduction.last_litter_tick = Some(now);
    if let Some(m) = sire.and_then(|(m, _)| fauna.animals.index_of(m)) {
        fauna.animals[m].reproduction.last_litter_tick = Some(now);
    }
}

/// [`Fauna::whelp`] (PUP's scenario control): a litter of `young` born now to `carrier` at its
/// den, paid out of its reserve at the lineage's package per young, sired by its living mate
/// if it has one (BONDS stage 1: keyed by its carrier, not a pack).
pub(crate) fn whelp(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, carrier: u64, young: u32) -> Result<Vec<u64>, String> {
    let i = fauna.animals.index_of(carrier).ok_or_else(|| format!("no body {carrier}"))?;
    let den = view_den(fauna, carrier).ok_or("the carrier has no den")?;
    let young = young.max(1);
    let sc = body::effective_config(&fauna.config, &fauna.animals[i]);
    let rule = sc.reproduction;
    let cost = rule.package_cost(&sc) * f64::from(young);
    if !(cost > sc.body_min) || fauna.animals[i].reserve < cost {
        return Err(format!("the carrier's reserve {:.3} cannot pay {cost:.3}", fauna.animals[i].reserve));
    }
    let paid = take_from_reserve(&mut fauna.animals[i], cost);
    if let Some(f) = fauna.animals[i].founder {
        fauna.ledger_mut().reproduction_by_founder[f.index()] += paid.organic;
    }
    let mate = crate::bonded::living_mate(fauna, carrier);
    if let Some(y) = view.year().filter(|_| rule.litters_per_year > 0) {
        count_season(fauna, i, y.number);
        if let Some(m) = mate.and_then(|m| fauna.animals.index_of(m)) {
            count_season(fauna, m, y.number);
        }
    }
    let sire = mate.map(|m| (m, fauna.side.kin.get(&m).copied().unwrap_or(crate::kin::Kin::founder(m))));
    let (mut core, animals) = fauna.split();
    let a = &mut animals[i];
    a.reproduction.refractory_ticks = rule.interval_ticks();
    a.reproduction.surplus_ticks = 0;
    a.reproduction.window.reset();
    a.reproduction.given += paid.organic;
    if let (Some(r), Some(f)) = (core.census_readout_mut(), a.founder) {
        r.organic_given[f.index()] += paid.organic;
    }
    let (species, founder, mut pose, dials) = (a.species, a.founder, a.pose, a.temperament);
    let v = view.config.voxel_m;
    let (x, z) = crate::pack::centre(den, v);
    pose.x = x;
    pose.z = z;
    pose.y_m = crate::surface_m(den.y, v);
    let mut ids = Vec::new();
    let f = 1.0 / f64::from(young);
    let mut born = Vec::new();
    for _ in 0..young {
        let share = Taken { organic: paid.organic * f, mineral: paid.mineral * f, energy: paid.energy * f };
        let mut n = newborn(fauna, (species, founder), (den, pose), sc.body_min, share, sc.lifespan_median_s, Some(dials));
        n.mother = Some(carrier);
        if let Some(f) = founder {
            fauna.census_books_mut().live_born_by_founder[f.index()] += 1;
        }
        ids.push(n.id);
        born.push(n);
    }
    for n in born {
        let fd = n.founder;
        let id = n.id;
        fauna.insert(n);
        if let Some(fd) = fd {
            if let Some(c) = fauna.factories.make(fd) {
                fauna.controllers.set(id, c);
            }
        }
    }
    born_social(fauna, Some(den), carrier, sire, &ids);
    fauna.ledger_mut().litters += 1;
    fauna.ledger_mut().pups_born += u64::from(young);
    Ok(ids)
}

/// The breeding season a body's conceptions count against (LIFE-HISTORY): its own. BONDS
/// stage 1: a pair's conception counts on both partners'.
pub(super) fn season_of(fauna: &(impl crate::live::AsSee + ?Sized), i: usize) -> crate::Season {
    let fauna = &fauna.see();
    fauna.animals[i].reproduction.season
}

/// Count one conception in `year` against body `i`'s season.
pub(super) fn count_season(fauna: &mut crate::live::Cx<'_>, i: usize, year: i64) {
    fauna.animals[i].reproduction.season.count(year);
}

/// What a gestating lineage's next conception carries (roster R3).
pub(super) enum Litter {
    /// Not a pack lineage: one young, the ordinary rule.
    One,
    /// A pack breeder's litter of this many.
    Of(u32),
    /// A pack lineage that does not conceive now: not its pack's breeder, inside the
    /// litter interval, or a reserve that cannot fund the smallest litter.
    Not,
}

/// Stream key for the litter-size draw.
pub(super) const DOMAIN_LITTER: u64 = 0x11_77E2;

/// R3: a pack lineage's conception rule. BONDS stage 1: only a carrier with its living mate
/// at their shared den conceives ([`crate::bonded::pair_ready`]: one brood per den, the better
/// fed carries), no sooner than `litter_interval_s` after either partner's last litter. The litter is drawn uniform on
/// 2..=`litter_size_max` (keyed by the world seed, the breeder and the tick), and is
/// never more young than its reserve above the surplus floor funds; with too little for
/// two, it waits.
///
/// LIFE-HISTORY: the breeder conceives only with its reserve at `breed_reserve_fraction` of
/// its cap or more, and with `litter_by_condition` the litter is not drawn but follows that
/// condition, 1 to `litter_size_max` ([`Pack::litter_by_condition`]); with funds for none,
/// it waits.
pub(super) fn litter_size(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, sc: &SpeciesConfig, rule: &crate::Reproduction, seed: u64) -> Litter {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let Some(t) = a.founder.and_then(|f| fauna.config.founder(f).pack) else {
        return if rule.young_per_birth > 1 {
            Litter::Of(rule.young_per_birth)
        } else {
            Litter::One
        };
    };
    // BONDS stage 1: only a carrier with its mate, at their den, conceives ([`crate::bonded::pair_ready`]).
    let Some(mate) = crate::bonded::pair_ready(fauna, i).and_then(|m| fauna.animal_by_id(m)) else {
        return Litter::Not;
    };
    for last in [a.reproduction.last_litter_tick, mate.reproduction.last_litter_tick].into_iter().flatten() {
        if fauna.tick.saturating_sub(last) < cubarium_voxel::ticks_at_least_one(t.litter_interval_s) {
            return Litter::Not;
        }
    }
    let hi = t.litter_size_max.max(1);
    let cap = sc.reserve_of(a.body);
    let r = if cap > 0.0 { a.reserve / cap } else { 0.0 };
    let f = t.breed_reserve_fraction.clamp(0.0, 1.0);
    if f > 0.0 && r < f {
        return Litter::Not;
    }
    let (lo, drawn) = if t.litter_by_condition {
        (1, t.condition_litter(r))
    } else {
        let lo = hi.min(2);
        let mut rng = Rng::keyed(DOMAIN_LITTER, seed, a.id, fauna.tick);
        (lo, lo + (rng.unit() * f64::from(hi - lo + 1)).floor().min(f64::from(hi - lo)) as u32)
    };
    let package = rule.package_cost(sc);
    let funds = if package > 0.0 {
        ((a.reserve - rule.surplus_floor) / package).floor().max(0.0)
    } else {
        f64::from(hi)
    };
    let n = drawn.min(funds.min(f64::from(u32::MAX)) as u32);
    if n < lo {
        Litter::Not
    } else {
        Litter::Of(n)
    }
}

/// A newborn out of a paid `parcel`: a `body_min` juvenile with the rest of the parcel's
/// organic matter as its reserve and all of its mineral and energy, booked born. The one
/// construction a gestation's term and an egg's hatching share.
pub(crate) fn newborn(
    fauna: &mut crate::live::Cx<'_>,
    (species, founder): (crate::Species, Option<crate::Founder>),
    (site, pose): (Site, crate::Pose),
    body_min: f64,
    parcel: Taken,
    lifespan_median_s: f64,
    mother: Option<crate::Temperament>,
) -> Animal {
    let id = fauna.ledger.births;
    // TEMPERAMENT: its mother's dials (or its clutch's) with a nudge, or fresh blood.
    let salt = crate::lifespan_salt(site, fauna.tick);
    let temperament = match founder {
        Some(f) => crate::temperament::at_birth(&fauna.config.founder(f).temperament, mother, id, salt),
        None => crate::Temperament::NEUTRAL,
    };
    fauna.ledger_mut().births += 1;
    fauna.ledger_mut().born += 1;
    if let Some(f) = founder {
        fauna.born_by_founder_mut()[f.index()] += 1;
    }
    Animal {
        id,
        species,
        site,
        pose,
        founder,
        founder_state: crate::FounderState::default(),
        reproduction: crate::ReproductionState {
            native: true,
            ..crate::ReproductionState::default()
        },
        body: body_min,
        reserve: parcel.organic - body_min,
        fuel: 0.0,
        fuel_energy: 0.0,
        mineral: parcel.mineral,
        energy: parcel.energy,
        age_ticks: 0,
        lifespan_ticks: crate::draw_lifespan_ticks(
            &fauna.config.life,
            lifespan_median_s,
            id,
            crate::lifespan_salt(site, fauna.tick),
            false,
        ),
        // Born here: its age is its time here.
        arrival_age_ticks: 0,
        gut: Taken::default(),
        n_pool: 0.0,
        bowel: Taken::default(),
        bowel_since: 0,
        thirst_m3: 0.0,
        drinking: false,
        drink_goal: None,
        state: State::Resting,
        mobility: crate::Mobility::default(),
        wound: 0.0,
        strike: None,
        rest: None,
        still_ticks: fauna.config.predation.still_after_ticks(),
        speed_m_s: 0.0,
        alert_ticks: 0,
        attached: None,
        last_bloom: None,
        gut_seeds: crate::GutSeedLots::default(),
        homing_ticks: 0,
        rest_ticks: 0,
        doze: crate::sleep::Doze::default(),
        yielding: false,
        hunkered: false,
        // A newborn starts with an empty stomach and its eating latch off (repair 2
        // item 3).
        stomach: crate::Stomach::default(),
        eating: false,
        emergency: false,
        bout: None,
        hunt: crate::HuntMemory::default(),
        mother: None,
        temperament,
        intent: crate::IntentRecord::default(),
        kick: crate::kick::KickState::default(),
        stance: 0,
        bite: crate::LastBite::default(),
        anchor: None,
        colony: crate::colony::ColonyStores::default(),
        // BELLWING-PIGMENT (Wrysk 2026-12-04, "diet only"): no colour from its parents.
        pigment: Default::default(),
        nesting: Default::default(),
        dose: 0.0,
    }
}

#[cfg(test)]
mod birth_accounting_tests {
    use super::*;

    #[test]
    fn paid_creation_is_counted_even_without_a_surviving_body() {
        let mut fauna = Fauna::new(crate::FaunaConfig::default());
        let founder = crate::Founder::Blind;
        let site = Site { x: 1, y: 1, z: 1 };
        let a = fauna.lane(|cx| newborn(cx, (crate::Species::Frondgrazer, Some(founder)),
            (site, crate::Pose::at_site(site, 0.25)), 0.01,
            Taken { organic: 0.02, mineral: 0.001, energy: 0.1 }, 100.0, None));
        assert_eq!(a.founder, Some(founder));
        assert!(fauna.view().animals.is_empty(), "creation counter is independent of survivors");
        assert_eq!(fauna.born_by_founder()[founder.index()], 1);
        assert_eq!(fauna.view().ledger.born, 1);
    }
}

/// An interrupted gestation: the loss fraction of the escrowed organic matter is
/// respired with the energy that was in it, the mineral it held is shed to the parent's
/// gut by the same fraction, and everything else — organic matter, mineral, the rest of
/// the energy — goes back to the parent.
pub(super) fn fail_gestation(fauna: &mut crate::live::Cx<'_>, i: usize, rule: &crate::Reproduction) {
    let Some(e) = fauna.animals[i].reproduction.escrow.take() else {
        return;
    };
    fauna.ledger_mut().gestations_failed += 1;
    let lost = (e.organic * rule.gestation_loss_fraction).clamp(0.0, e.organic);
    let heat = pro_rata(e.energy, lost, e.organic);
    // The lost share's mineral is shed to the gut, as every respiration sheds it.
    let shed = pro_rata(e.mineral, lost, e.organic);
    let a = &mut fauna.animals[i];
    a.reserve += e.organic - lost;
    a.mineral += e.mineral - shed;
    a.gut.mineral += shed;
    a.energy += e.energy - heat;
    if lost > 0.0 || heat > 0.0 {
        book_respired(fauna.ledger_mut(), lost, Respiration::Gestation);
        fauna.ledger_mut().heat_out += heat;
    }
}

/// One egg-laying body's tick: a whole clutch, paid out of the reserve in one tick and
/// left on the face the body stands on.
///
/// The face has to hold litter — the littershredder lays in the litter it lives in — or,
/// for a lineage whose [`crate::EggSite`] is film, film; a vine nester's clutch goes on a
/// latticevine face instead ([`vine_egg_site`], VINE-C); and a laying that has nowhere to go **costs nothing**: no escrow, no partial payment,
/// no refractory, and the surplus keeps standing for the next tick.
/// SHREDDER-NEST: a walk off a crowded nest ends without a clutch — given up — when its
/// [`crate::Reproduction::nest_seek_give_up_s`] has run out, or when the body stands on its
/// face and the face no longer holds its egg-site rule (the litter eaten or washed off). The
/// body then waits out its retry, as a refused layer does; at its next laying the crowd
/// refuses it again and it looks again.
pub(super) fn end_nest_trip(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, flora: &Flora, rule: &crate::Reproduction) {
    let a = &fauna.animals[i];
    let Some(trip) = fauna.side.nest_trips.get(&a.id).copied() else { return };
    let Some(lineage) = a.founder else { return };
    let late = fauna.tick.saturating_sub(trip.since) >= rule.nest_seek_give_up_ticks();
    let arrived = (a.site.x, a.site.z) == (trip.target.x, trip.target.z);
    if late || (arrived && !egg_site_fits(fauna, lineage, view, flora, a.site, rule)) {
        give_up_nest_trip(fauna, i, lineage, rule);
    }
}

/// A walk off a crowded nest given up: the trip ends without a clutch, booked as given up,
/// and body `i` of `lineage` waits out its retry, as a refused layer does.
pub(super) fn give_up_nest_trip(fauna: &mut crate::live::Cx<'_>, i: usize, lineage: Founder, rule: &crate::Reproduction) {
    let id = fauna.animals[i].id;
    fauna.side.nest_trips.remove(&id);
    fauna.nest_seek_tally[lineage.index()].give_ups += 1;
    fauna.animals[i].reproduction.retry_ticks = rule.retry_ticks();
}

/// Whether `site` holds lineage `lineage`'s egg-site rule for a clutch on the ground
/// ([`crate::EggSite`]): litter over `litter_min`, film under standing water, a fungus within
/// `egg_fungus_radius_m`, a shore egg face. A vine nester's clutch never goes on the ground.
pub(super) fn egg_site_fits(fauna: &(impl crate::live::AsSee + ?Sized), lineage: Founder, view: &VoxelView<'_>, flora: &Flora, site: Site, rule: &crate::Reproduction) -> bool {
    let fauna = &fauna.see();
    let ground = flora.view().ground_at(site);
    match fauna.config.founder(lineage).egg_site {
        crate::EggSite::Litter => ground.is_some_and(|g| g.litter > rule.litter_min),
        // Under water (SNAIL-FIX): land film is grazed, not laid on; laying above
        // the waterline is not decided.
        crate::EggSite::Film => {
            ground.is_some_and(|g| g.film > 0.0) && view.standing_depth_m(i64::from(site.x), site.y, site.z) > 0.0
        }
        crate::EggSite::Fungus => fungus_near(view, flora, site, rule.egg_fungus_radius_m),
        crate::EggSite::Shore => fauna
            .config
            .founder(lineage)
            .amphibious
            .is_some_and(|am| shore_egg_site(view, &am, site)),
        // Found above, or not at all: never the ground, never a bloomcrown.
        crate::EggSite::Vine => false,
    }
}

/// **Where a refused layer walks to** (SHREDDER-NEST, [`crate::Reproduction::nest_seek`]): the
/// nearest support face within `nest_seek_m` (level distance around the ring and across,
/// faces within one `step_up_m` of its own height, so the walk is not up or down a wall) that
/// holds its egg-site rule ([`egg_site_fits`]) and whose nest is not crowded
/// ([`nest_crowded_at`], the laying's own test). Its own face is never the target. Empty
/// for a vine nester or a shore layer (each has its own trip), or with no such face. A
/// heuristic world query, as the shore trip's is.
///
/// SHRED-NEST: up to `limit` such faces, nearest first; the layer sets out for the first it
/// can walk to ([`nest_seek_target`]).
pub(super) fn nest_seek_faces(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, flora: &Flora, rule: &crate::Reproduction, limit: usize) -> Vec<Site> {
    let fauna = &fauna.see();
    let a = &fauna.animals[i];
    let Some(founder) = a.founder else { return Vec::new() };
    let phys = fauna.config.founder(founder);
    if matches!(phys.egg_site, crate::EggSite::Vine | crate::EggSite::Shore) {
        return Vec::new();
    }
    let c = view.config;
    let v = c.voxel_m;
    let reach = rule.nest_seek_m.max(0.0);
    if !(reach > 0.0) {
        return Vec::new();
    }
    let k = (reach / v).ceil() as i64;
    let step = (phys.step_up_m.max(0.0) / v).floor() as u32;
    let top = (a.site.y + step).min(c.height.saturating_sub(1));
    let low = a.site.y.saturating_sub(step);
    let (hx, hz) = (i64::from(a.site.x), i64::from(a.site.z));
    let ring = c.wrap_m();
    // The faces in reach that pass the cheap tests, nearest first; the first whose nest is
    // not crowded is the target.
    let mut near: Vec<(f64, Site)> = Vec::new();
    for canonical_z in c.wrap().z_span(hz as u32, k as u32).iter() {
        let dz = c.wrap().dz(hz, i64::from(canonical_z));
        let z = hz + dz;
        let Some(z) = c.wrap().z(z) else { continue; };
        for dx in -k..=k {
            let x = (hx + dx).rem_euclid(i64::from(c.width));
            let (tx, tz) = ((x as f64 + 0.5) * v, (z as f64 + 0.5) * v);
            let (ddx, ddz) = ring.delta((a.pose.x, a.pose.z), (tx, tz));
            let d = (ddx * ddx + ddz * ddz).sqrt();
            if !(d <= reach) {
                continue;
            }
            let Some(y) = view.highest_support_in(x, z as u32, 0, top) else {
                continue;
            };
            let s = Site { x: x as u32, y, z: z as u32 };
            if y < low || (s.x, s.z) == (a.site.x, a.site.z) || !egg_site_fits(fauna, founder, view, flora, s, rule) {
                continue;
            }
            near.push((d, s));
        }
    }
    near.sort_by(|p, q| p.0.total_cmp(&q.0));
    near.into_iter()
        .filter(|&(_, s)| !nest_crowded_at(fauna, a.id, founder, (f64::from(s.x) + 0.5) * v, (f64::from(s.z) + 0.5) * v, view, rule))
        .map(|(_, s)| s)
        .take(limit)
        .collect()
}

/// **SHRED-NEST: where a refused layer sets out for**: of [`nest_seek_faces`], nearest first,
/// the first it can walk to on its lineage's route graph ([`glider::walk_target`], as every
/// reflex walk goes). `None` when it can walk to none of them: it is refused, as with no free
/// face. It took the nearest free face before, wherever it was, and steered straight at it:
/// a face over a wall it could not climb or across a trench held it pressing at the barrier,
/// turning on the spot, until its give-up time.
pub(super) fn nest_seek_target(fauna: &mut crate::live::Cx<'_>, i: usize, view: &VoxelView<'_>, flora: &Flora, rule: &crate::Reproduction) -> Option<Site> {
    let faces = nest_seek_faces(fauna, i, view, flora, rule, FACE_TRIES);
    let cands: Vec<(f64, u64, Site)> = faces.iter().map(|&s| (0.0, FaunaCore::walk_key_face(s), s)).collect();
    let fv = flora.view();
    let (_, k) = glider::walk_target(fauna, i, view, &fv, &cands, rule.nest_seek_m, 0.0)?;
    Some(cands[k].2)
}

/// **The walk off a crowded nest** (SHREDDER-NEST): a body on a [`crate::NestTrip`], on the
/// ground, free and awake, still ready to lay ([`trip_ready`]: a body whose reserve no longer
/// pays for its clutch goes back to feeding) walks to the trip's face, and holds still on
/// it. Committed: nothing but the trip's own end ([`end_nest_trip`], or a clutch) takes the
/// goal away, so it never turns back to the huddle between samples. Flight from a threat,
/// deep water and sleep still win (the step's chain); `None` otherwise.
///
/// SHRED-NEST: it walks by its lineage's route graph ([`glider::walk_target`]): straight at
/// the face when the line is walkable, else along the route. A walk it presses against for
/// `teachers.press_replan_s` ([`Fauna::walk_shunned`]), or a face it can no longer reach, is
/// given up ([`give_up_nest_trip`]) and its heuristic steers: it forages through its retry.
pub(super) fn nest_seek_reflex(fauna: &mut crate::own::Own<'_>, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>) -> Option<Actions> {
    let a = *fauna.me;
    let trip = *crate::own::side!(fauna, nest_trips).get()?;
    if a.state == State::Asleep || a.attached.is_some() || a.mobility.mode != crate::MobilityMode::Ground {
        return None;
    }
    let sc = body::effective_config(&fauna.config, &a);
    if !trip_ready(&sc.reproduction, &a.reproduction, a.reserve, sc.reserve_of(a.body)) {
        return None;
    }
    if (a.site.x, a.site.z) == (trip.target.x, trip.target.z) {
        return Some(Actions { forward: 0.0, turn: 0.0, feed: 0.0 });
    }
    let key = FaunaCore::walk_key_face(trip.target);
    let cands = [(0.0, key, trip.target)];
    match glider::walk_target(fauna, i, view, fv, &cands, sc.reproduction.nest_seek_m, 0.0) {
        Some((go, _)) => {
            fauna.walking_to(a.id, key, crate::Steer::Nest);
            Some(go)
        }
        None => {
            if let Some(lineage) = a.founder {
                // [`give_up_nest_trip`] on the deciding body's own entries.
                crate::own::side!(fauna, nest_trips).delete();
                let retry = sc.reproduction.retry_ticks();
                fauna.claim(move |f| f.nest_seek_tally[lineage.index()].give_ups += 1);
                fauna.me.reproduction.retry_ticks = retry;
            }
            None
        }
    }
}

/// [`crate::LAY_GATES`]' indices.
pub(super) const LAY_SURPLUS: usize = 0;
pub(super) const LAY_INTERVAL: usize = 1;
pub(super) const LAY_CLUTCH_WAIT: usize = 2;
pub(super) const LAY_WALL: usize = 3;
pub(super) const LAY_SITE: usize = 4;
pub(super) const LAY_CROWDED: usize = 5;
pub(super) const LAY_SEEKING: usize = 6;

/// ROLES5: one body-tick held at `gate`, for a founder body of breeding size (a juvenile
/// is not yet held by any gate). Instrumentation only.
pub(super) fn lay_held(fauna: &mut crate::live::Cx<'_>, i: usize, sc: &SpeciesConfig, gate: usize) {
    let a = &fauna.animals[i];
    if let Some(f) = a.founder
        && a.body >= sc.birth_body
    {
        fauna.lay_refusals_mut()[f.index()][gate] += 1;
    }
}

/// FAUNA-PAR: what [`lay`] asks of the plants and the layer about where a clutch goes, before
/// it writes anything: a larva lineage's goal ([`larva_goal_aimed`]), a vine nester's egg site
/// ([`vine_egg_site`]). Neither reads anything another parent's laying writes (a larva
/// clutch goes into the larva field, not the clutches a crowd counts).
#[derive(Clone, Copy, Debug)]
pub(super) enum LaySite {
    Larva(Option<LarvaGoal>),
    Vine(Option<(cubarium_voxel_flora::Face, Site)>),
    /// BIRTH-QUERY: no query was made, because [`lay`] holds this parent at a gate before it
    /// reads her site ([`held_before_site`]).
    Held,
}

/// BIRTH-QUERY: the gate that holds an eligible layer before [`lay`] reads where her clutch
/// goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum HeldAt {
    /// LIFE-HISTORY: her breeding season is shut, or the year's clutches are laid.
    Season,
    /// **A full clutch first**: her reserve does not yet pay for the full clutch and her wait
    /// for it has not run out.
    ClutchWait,
}

/// The gate, if any, that holds layer `a` between her hold being met and [`lay`] reading
/// her site: the breeding season, then the wait for a full clutch, in [`lay`]'s order. One
/// rule for [`lay`], which acts on it, and for [`lay_query`], which makes no query for a
/// parent it holds.
///
/// It reads her own body, her lineage's rule and the world's year only. Between the parents'
/// pass and her own laying nothing writes what it reads but the year's count of her own
/// clutches, which only grows: a parent held in the pass is still held in her laying.
pub(super) fn held_before_site(
    rule: &crate::Reproduction,
    sc: &SpeciesConfig,
    a: &Animal,
    year: Option<cubarium_voxel::weather::Year>,
    dry: cubarium_voxel::weather::DrySeasonClock,
) -> Option<HeldAt> {
    if !rule.season_allows_in(year, dry, a.reproduction.season) {
        return Some(HeldAt::Season);
    }
    if rule.clutch_max > 0 {
        let wait = rule.clutch_hold_max_ticks();
        // Full: what this body's own reserve cap can pay for, at most `clutch_max` (D1b).
        let full = rule.full_clutch(sc.reserve_of(a.body));
        if wait > 0 && rule.clutch_for(a.reserve) < full && a.reproduction.clutch_wait_ticks < wait {
            return Some(HeldAt::ClutchWait);
        }
    }
    None
}

/// The query [`lay`] would make for parent `i`, on the layer as it stands; `None` for a
/// parent that does not make one (or would not reach it: a retry, a hold not met, a wall),
/// and for a query a cold cache refused (it is made in [`lay`] then); [`LaySite::Held`] for
/// a parent of a querying lineage that [`lay`] holds before her site ([`held_before_site`]).
///
/// ECS-S5: `me` is body `i` as the parents' pass holds it (its eligibility clock just
/// advanced); every other body is read from the roster as at the stage's start. The query
/// reads other bodies' places and ids only, never the reproduction counters the clocks write.
pub(super) fn lay_query(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, me: &Animal, view: &VoxelView<'_>, flora: &Flora) -> Option<LaySite> {
    let fauna = &fauna.see();
    let a = me;
    let lineage = a.founder?;
    let sc = body::effective_config(&fauna.config, a);
    let rule = sc.reproduction;
    if rule.mode != crate::BirthMode::Eggs || rule.dormant || a.reproduction.retry_ticks > 0 || !rule.hold_met(&a.reproduction) || a.mobility.climb.is_some() {
        return None;
    }
    let phys = fauna.config.founder(lineage);
    let larva = phys.larva.is_some();
    if !larva && phys.egg_site != crate::EggSite::Vine {
        return None;
    }
    // BIRTH-QUERY: a parent `lay` holds before it reads her site (her season, the wait for a
    // full clutch) makes no query: a mother saving for a full clutch searched for a host on
    // every tick of her wait, and the answer was dropped.
    if held_before_site(&rule, &sc, a, view.year(), view.dry_season_clock()).is_some() {
        return Some(LaySite::Held);
    }
    let mut o = crate::own::Own::frozen(*fauna, i);
    *o.me = *me;
    let got = if larva {
        // ECO-BW-2: the hosts her flights gave up, as her nest reflex reads them.
        let shunned = shunned_now(crate::own::side_get!(o, walk_shun), o.tick);
        LaySite::Larva(larva_goal_aimed(&mut o, i, view, flora, &shunned).map(|(g, _)| g))
    } else {
        LaySite::Vine(vine_egg_site(&mut o, i, view, flora, sc.body_min))
    };
    (!o.bailed()).then_some(got)
}

/// **The parents' decisions** (ECS-S5, component mode): for every body in the roster, its
/// eligibility clock ([`eligibility_tick`]) and then, on the body as that left it, its site
/// query ([`lay_query`]), one body at a time in the component pass on the compute pool
/// (`threads` from [`FaunaCore::pool_threads`]). The clocks write only their own bodies and
/// the queries read nothing a clock writes on another body, so this is the old two loops'
/// result. The queries come back in roster order (`None` for a parent that made none), for
/// the serial gestations and layings (a lane, ECS-S8a).
pub(super) fn decide_parents(fauna: &mut FaunaCore, bodies: &mut Bodies<'_, '_>, view: &VoxelView<'_>, flora: &Flora) -> Vec<Option<LaySite>> {
    // The open air the vine and larva queries read, current before they run.
    let mut seen = [false; Founder::COUNT];
    for a in bodies.roster() {
        if let Some(f) = a.founder {
            seen[f.index()] = true;
        }
    }
    for f in Founder::ALL {
        let phys = *fauna.config.founder(f);
        if seen[f.index()] && (phys.larva.is_some() || phys.egg_site == crate::EggSite::Vine) {
            if let Some(flight) = phys.flight {
                let _ = fauna.open_air(view, &flight);
            }
        }
    }
    let threads = fauna.pool_threads.max(1);
    let made = bodies.each_body_balanced(fauna, threads, |fz, a, out: &mut crate::ecs::Emit<'_, LaySite>| {
        let sc = body::effective_config(&fz.config, a);
        let rule = sc.reproduction;
        timed!(BirthEligibility, eligibility_tick(a, &sc, &rule));
        // The body's row in the frozen roster: every listed body has one (rows are the
        // listed bodies until the barrier).
        let Ok(i) = fz.animals.binary_search_by_key(&a.id, |r| r.id) else {
            debug_assert!(false, "a listed body without a roster row");
            return;
        };
        if let Some(site) = timed!(BirthQuery, lay_query(fz, i, a, view, flora)) {
            out.push(site);
        }
    });
    // Into roster order: both are id-sorted (the roster is the frozen one the pass read).
    let roster = bodies.roster();
    let mut pre: Vec<Option<LaySite>> = vec![None; roster.len()];
    let mut i = 0;
    for (id, site) in made {
        while roster[i].id < id {
            i += 1;
        }
        debug_assert_eq!(roster[i].id, id);
        pre[i] = Some(site);
    }
    pre
}

/// The clutch the reserve can pay for, whether or not a host is available.
fn affordable_clutch(rule: &crate::Reproduction, sc: &SpeciesConfig, reserve: f64) -> Option<(u32, f64)> {
    let eggs = rule.clutch_for(reserve);
    let cost = if rule.clutch_max > 0 {
        f64::from(eggs) * rule.egg_organic
    } else {
        rule.package_cost(sc)
    };
    if eggs == 0 || !(cost > 0.0) || reserve < cost {
        return None;
    }
    Some((eggs, cost))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn lay(
    fauna: &mut crate::live::Cx<'_>,
    i: usize,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    sc: &SpeciesConfig,
    rule: &crate::Reproduction,
    pre: Option<LaySite>,
    laid_on: &mut Vec<crate::larva::LarvaHost>,
) {
    let seed = view.config.seed;
    end_nest_trip(fauna, i, view, flora, rule);
    // ROLES5: which gate held a breeding-size body back, counted per tick (`LAY_GATES`).
    if fauna.animals[i].reproduction.retry_ticks > 0 {
        lay_held(fauna, i, sc, LAY_CROWDED);
        return;
    }
    if !rule.hold_met(&fauna.animals[i].reproduction) {
        let gate = if fauna.animals[i].reproduction.refractory_ticks > 0 { LAY_INTERVAL } else { LAY_SURPLUS };
        lay_held(fauna, i, sc, gate);
        return;
    }
    // LIFE-HISTORY: a layer with a breeding season lays only inside its window. Gated before
    // the clutch wait (FINDINGS-FIX-2), so the wait is not spent while the window is shut.
    let year = view.year();
    let dry = view.dry_season_clock();
    // **A full clutch first** (the capgnawer package): with a clutch from surplus and a
    // wait, a body short of `clutch_max` eggs keeps feeding and lays when its reserve pays
    // for the full clutch, or what it can at the end of the wait.
    match held_before_site(rule, sc, &fauna.animals[i], year, dry) {
        Some(HeldAt::Season) => {
            fauna.ledger_mut().season_waits += 1;
            return;
        }
        Some(HeldAt::ClutchWait) => {
            fauna.animals[i].reproduction.clutch_wait_ticks += 1;
            lay_held(fauna, i, sc, LAY_CLUTCH_WAIT);
            return;
        }
        None => {}
    }
    // BIRTH-QUERY: the parents' pass made no query for a parent it saw held at one of those
    // gates, and she is held here too (`held_before_site`). Were she not, the query below
    // would be made now, on the layer as this lane has left it, not as the pass read it.
    debug_assert!(
        !matches!(pre, Some(LaySite::Held)),
        "BIRTH-QUERY: parent {} was held before her site in the parents' pass and is not held in her laying",
        fauna.animals[i].id
    );
    // Not on a wall: a clutch goes on the litter the body is standing in.
    if fauna.animals[i].mobility.climb.is_some() {
        lay_held(fauna, i, sc, LAY_WALL);
        return;
    }
    let Some(lineage) = fauna.animals[i].founder else {
        return;
    };
    let mut site = fauna.animals[i].site;
    // LARVA: a larva lineage's clutch goes into the larva field, on the host it is at (the
    // vine face it touches or the vaulttree crown it is in); with none here it keeps it.
    let larva_at = if fauna.config.founder(lineage).larva.is_some() && !rule.dormant {
        // ECO-BW-2: the hosts her flights gave up, as her nest reflex reads them, so the crown
        // a shun sent her to is laid on when she is at it.
        let shunned = shunned_now(fauna.side.walk_shun.get(&fauna.animals[i].id), fauna.tick);
        let goal = match pre {
            Some(LaySite::Larva(g)) => g,
            _ => larva_goal_aimed(fauna, i, view, flora, &shunned).map(|(g, _)| g),
        };
        // ECO-BW-2: **a laying is a claim on its crown**, resolved here in body order (this
        // lane). The site query read the frozen field, so layers who reached one unused crown
        // together each read it as hers and all laid there, two unused crowns in reach left
        // empty. On a crown an earlier layer laid on this tick she chooses again on the live
        // field, which holds that clutch: the first lays; the others take the next best crown
        // in their search, flying to it from the next tick's frozen view. With every crown in
        // reach as loaded she still lays where she is (no cap).
        let goal = match goal {
            Some(LarvaGoal::Here(at)) if matches!(at.key, crate::larva::LarvaHost::Stand(_)) && laid_on.contains(&at.key) => {
                larva_goal_aimed(fauna, i, view, flora, &shunned).map(|(g, _)| g)
            }
            g => g,
        };
        match goal {
            Some(LarvaGoal::Here(at)) => Some(at),
            _ => {
                let (mut core, animals) = fauna.split();
                let a = &animals[i];
                if goal.is_none()
                    && let Some(census) = &mut core.larva_laying
                    && a.body >= sc.birth_body
                    && affordable_clutch(rule, sc, a.reserve).is_some()
                {
                    census.sample.held += u64::from(census.held_by.insert(a.id));
                }
                lay_held(fauna, i, sc, LAY_SITE);
                return;
            }
        }
    } else {
        None
    };
    // VINE-C: a vine nester's clutch goes on a vine face it clings to or touches, with room
    // for its hatchling to cling there; `site` becomes the support face below it.
    let egg_site = fauna.config.founder(lineage).egg_site;
    let vine = if egg_site == crate::EggSite::Vine && !rule.dormant && larva_at.is_none() {
        let found = match pre {
            Some(LaySite::Vine(found)) => found,
            _ => vine_egg_site(fauna, i, view, flora, sc.body_min),
        };
        if found.is_none() {
            lay_held(fauna, i, sc, LAY_SITE);
            return;
        }
        found
    } else {
        None
    };
    if let Some((_, under)) = vine {
        site = under;
    }
    // A dormant egg is buried in soil or litter (predation §2.13); the shredder lays in
    // the litter it lives in, the ripple-snail on the film it grazes (roster R2b,
    // [`crate::EggSite`]).
    if !rule.dormant && vine.is_none() && larva_at.is_none() {
        let fits = egg_site_fits(fauna, lineage, view, flora, site, rule);
        if !fits {
            lay_held(fauna, i, sc, LAY_SITE);
            return;
        }
    }
    // A flyer's egg needs room to fly from (bellwing3 item 2): its hatchling appears in
    // the air on this face, so the face needs `egg_headroom_m` clear over the hatchling's
    // body, and its air must reach the open air.
    if let Some(flight) = fauna.config.founder(lineage).flight.filter(|_| vine.is_none() && larva_at.is_none()) {
        let phys = *fauna.config.founder(lineage);
        let shape = crate::flight::Shape::of(&phys, &flight, sc.body_min);
        let v = view.config.voxel_m;
        let (x, z) = ((f64::from(site.x) + 0.5) * v, (f64::from(site.z) + 0.5) * v);
        let room = crate::flight::overhead_clear(view, shape, x, z, crate::surface_m(site.y, v), flight.egg_headroom_m);
        if room + crate::flight::EPS < flight.egg_headroom_m {
            lay_held(fauna, i, sc, LAY_SITE);
            return;
        }
        if !fauna.open_air(view, &flight).over_face_is_open(site) {
            lay_held(fauna, i, sc, LAY_SITE);
            return;
        }
    }
    // The clutch the reserve pays for: the fixed clutch, or with a clutch from surplus
    // the eggs above the floor (§3.1C). None affordable is not a laying, and costs nothing.
    let Some((eggs, cost)) = affordable_clutch(rule, sc, fauna.animals[i].reserve) else { return };
    // The compute guard, then the nest site: either refuses a clutch that would have
    // been paid for, at no cost, and the body tries again later.
    if at_body_ceiling(fauna, i, rule) {
        return;
    }
    if !rule.dormant && nest_crowded(fauna, i, view, rule) {
        // SHREDDER-NEST: on its way off a crowded nest, the crowd where it stands holds it
        // (no refusal booked, no retry) until it reaches the free face; a face crowded on
        // arrival ends the walk as a refusal.
        let id = fauna.animals[i].id;
        if let Some(trip) = fauna.side.nest_trips.get(&id).copied() {
            let here = fauna.animals[i].site;
            if (here.x, here.z) != (trip.target.x, trip.target.z) {
                lay_held(fauna, i, sc, LAY_SEEKING);
                return;
            }
            fauna.side.nest_trips.remove(&id);
            fauna.nest_seek_tally[lineage.index()].give_ups += 1;
        } else if rule.nest_seek
            && let Some(target) = nest_seek_target(fauna, i, view, flora, rule)
        {
            // Refused here, it sets out for the nearest free egg face instead of waiting.
            let since = fauna.tick;
            fauna.side.nest_trips.insert(id, crate::NestTrip { target, since });
            fauna.nest_seek_tally[lineage.index()].walk_offs += 1;
            fauna.ledger_mut().nest_refusals_by_founder[lineage.index()] += 1;
            lay_held(fauna, i, sc, LAY_CROWDED);
            return;
        }
        fauna.animals[i].reproduction.retry_ticks = rule.retry_ticks();
        fauna.ledger_mut().nest_refusals_by_founder[lineage.index()] += 1;
        lay_held(fauna, i, sc, LAY_CROWDED);
        return;
    }
    let id = fauna.animals[i].id;
    if fauna.side.nest_trips.remove(&id).is_some() {
        fauna.nest_seek_tally[lineage.index()].walk_lays += 1;
    }
    // LIFE-HISTORY: no more than `litters_per_year` clutches a year (the window is gated
    // above).
    if let Some(y) = year.filter(|_| rule.litters_per_year > 0) {
        count_season(fauna, i, y.number);
    }
    book_first_young(fauna, i);
    let (mut core, animals) = fauna.split();
    let a = &mut animals[i];
    let Taken {
        organic: paid,
        mineral,
        energy,
    } = take_from_reserve(a, cost);
    // The clutch is paid out of the brood first (D1b).
    a.reproduction.brood = (a.reproduction.brood - paid).max(0.0).min(a.reserve);
    a.reproduction.given += paid;
    if let (Some(r), Some(f)) = (core.census_readout_mut(), a.founder) {
        r.organic_given[f.index()] += paid;
    }
    a.reproduction.refractory_ticks = rule.interval_ticks();
    a.reproduction.surplus_ticks = 0;
    a.reproduction.window.reset();
    a.reproduction.clutch_wait_ticks = 0;
    let dials = Some(a.temperament);
    let laid_tick = core.tick;
    if let Some(at) = larva_at {
        if let Some(census) = &mut core.larva_laying {
            let v = view.config.voxel_m;
            let (x, z) = at.anchor.map_or(
                (f64::from(at.site.x) + 0.5, f64::from(at.site.z) + 0.5),
                |face| {
                    let (dx, _, dz) = face.dir.offset();
                    (f64::from(face.x) + 0.5 + dx as f64 * 0.5,
                     f64::from(face.z) + 0.5 + dz as f64 * 0.5)
                },
            );
            let (dx, dz) = view.config.wrap_m().delta((a.pose.x, a.pose.z), (x * v, z * v));
            census.sample.distance_m += dx.hypot(dz);
            census.sample.clutches += 1;
            // An adult that waited and then laid within one interval was not held in it.
            if census.held_by.remove(&a.id) {
                census.sample.held = census.sample.held.saturating_sub(1);
            }
        }
        crate::larva::lay_eggs(fauna, flora, lineage, at.key, at.site, at.anchor, eggs, Taken { organic: paid, mineral, energy }, dials);
        laid_on.push(at.key);
        fauna.ledger_mut().eggs_laid += u64::from(eggs);
    } else if rule.dormant {
        // One clutch per egg, each with its own dormancy; the last egg takes the
        // remainder so the three currencies add back up to what was paid.
        let n = eggs.max(1);
        let (mut left_o, mut left_m, mut left_e) = (cost, mineral, energy);
        for k in 0..n {
            let last = k + 1 == n;
            let share = 1.0 / f64::from(n);
            let (o, m, e) = if last {
                (left_o, left_m, left_e)
            } else {
                (cost * share, mineral * share, energy * share)
            };
            left_o -= o;
            left_m -= m;
            left_e -= e;
            let serial = fauna.ledger.eggs_laid + fauna.ledger.eggs_buried;
            let dormancy = Some(crate::Dormancy::draw(&fauna.config.predation, seed, serial, laid_tick));
            fauna.clutches.push(crate::Clutch {
                site,
                count: 1,
                organic: o,
                mineral: m,
                energy: e,
                laid_tick,
                lineage,
                dormancy,
                wet_ticks: 0,
                dry_ticks: 0,
                face: None,
                temperament: dials,
            });
            fauna.ledger_mut().eggs_laid += 1;
        }
    } else {
        fauna.clutches.push(crate::Clutch {
            site,
            count: eggs,
            organic: cost,
            mineral,
            energy,
            laid_tick,
            lineage,
            dormancy: None,
            wet_ticks: 0,
            dry_ticks: 0,
            face: vine.map(|(f, _)| f),
            temperament: dials,
        });
        fauna.ledger_mut().eggs_laid += u64::from(eggs);
    }
    fauna.ledger_mut().clutches_laid += 1;
    fauna.ledger_mut().clutches_by_founder[lineage.index()] += 1;
    if vine.is_some() {
        fauna.ledger_mut().vine_clutches_by_founder[lineage.index()] += 1;
    }
    fauna.ledger_mut().eggs_laid_by_founder[lineage.index()] += u64::from(eggs);
    fauna.ledger_mut().reproduction_by_founder[lineage.index()] += cost;
}

/// **Looking for a nest in the vines** (VINE-C, [`crate::EggSite::Vine`]). For a flyer whose
/// lineage nests in the vines, awake, free and ready to lay ([`trip_ready`]): at a vine egg
/// site ([`vine_egg_site`]) whose nest is not crowded it holds still to lay (a hover, or its
/// cling); otherwise it flies to the nearest covered wall face within
/// [`crate::Flight::nest_search_m`] (level distance, rows within its band of where it is)
/// that would take its clutch and whose nest is not crowded, toward the pose it would cling
/// to it at. With none, `None`: its own steering goes on and it keeps its clutch. Never a
/// bloomcrown. `(actions, lift)`.
#[cfg(test)]
pub(crate) fn nest_reflex(fauna: &mut crate::Fauna, i: usize, view: &VoxelView<'_>, flora: &Flora) -> Option<(Actions, f64)> {
    fauna.lane(|cx| crate::own::Own::run(cx, i, |o| nest_reflex_own(o, view, flora)))
}

/// [`nest_reflex`] for the deciding body ([`crate::own`]).
pub(super) fn nest_reflex_own(fauna: &mut crate::own::Own<'_>, view: &VoxelView<'_>, flora: &Flora) -> Option<(Actions, f64)> {
    use crate::own::claim;
    let i = fauna.i;
    let a = *fauna.me;
    let founder = a.founder?;
    let phys = *fauna.config.founder(founder);
    if phys.egg_site != crate::EggSite::Vine || a.attached.is_some() || a.state == State::Asleep {
        return None;
    }
    let flight = phys.flight?;
    let sc = body::effective_config(&fauna.config, &a);
    let rule = sc.reproduction;
    // STILL-REST-3: the flight's clock runs only while it flies to a nest; any other answer
    // ends it.
    let not_flying = |fauna: &mut crate::own::Own<'_>| {
        if crate::own::side!(fauna, nest_flights).contains() {
            crate::own::side!(fauna, nest_flights).delete();
        }
    };
    if !trip_ready(&rule, &a.reproduction, a.reserve, sc.reserve_of(a.body)) {
        not_flying(fauna);
        return None;
    }
    // STILL-REST-4: the nest goals its flights gave up, passed over while they are shunned
    // (the walk's shun list, `teachers.press_shun_s`'s for a pressed walk).
    let shunned: Vec<u64> = {
        let now = fauna.tick;
        shunned_now(crate::own::side!(fauna, walk_shun).get(), now)
    };
    // LARVA: to the host its clutch's draw names (else the other kind), and hold there.
    let (t, goal_key) = if phys.larva.is_some() {
        match larva_goal_aimed(fauna, i, view, flora, &shunned) {
            Some((LarvaGoal::Here(_), _)) => {
                not_flying(fauna);
                claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().nest_holds_by_founder[founder.index()] += 1);
                return Some((Actions { forward: 0.0, turn: 0.0, feed: 0.0 }, 0.0));
            }
            Some((LarvaGoal::Fly(t), key)) => {
                // ECO-BW (Wrysk 2026-11-30: "let starving bellwings feed before taking a laying
                // trip"): starving (her emergency latch on) and not full of eggs, she sets out
                // for no host; her own steering, which feeds her or searches for food, goes on,
                // the flight's clock stops, and the flight waits until the latch clears or she is
                // full of eggs ("full of eggs and about to burst": she may lay before eating).
                // A host she is at she still lays on (above).
                if let Some(table) = phys.larva
                    && crate::larva::feeds_first(&table, &a, &sc)
                {
                    not_flying(fauna);
                    let id = fauna.id;
                    claim!(fauna, move |f: &mut crate::live::Cx<'_>| {
                        if let Some(c) = &mut f.larva_laying {
                            c.sample.fed_first += u64::from(c.fed_first_by.insert(id));
                        }
                    });
                    return None;
                }
                (t, key)
            }
            None => {
                not_flying(fauna);
                return None;
            }
        }
    } else {
        if vine_egg_site(fauna, i, view, flora, sc.body_min).is_some() && !nest_crowded(fauna, i, view, &rule) {
            not_flying(fauna);
            claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().nest_holds_by_founder[founder.index()] += 1);
            return Some((Actions { forward: 0.0, turn: 0.0, feed: 0.0 }, 0.0));
        }
        let open = |f: cubarium_voxel_flora::Face| !shunned.contains(&nest_face_key(view, f));
        match nest_target_face_where(fauna, i, view, &flora.view(), flight.nest_search_m.max(0.0), open, |_| true) {
            Some((t, face)) => (t, Some(nest_face_key(view, face))),
            None => {
                not_flying(fauna);
                return None;
            }
        }
    };
    // STILL-REST-3: a flight to a nest not ended by a clutch (or a hold at a nest site)
    // within its lineage's `nest_seek_give_up_s` is given up, as a walk off a crowded nest
    // is: it waits out its retry, its own steering feeding it. A starving bellwing flying at a
    // vine face behind a wall, or out of its band's reach, pressed there (or hung at a flower
    // the light held it to, its sip held off by this reflex) until it died.
    let tick = fauna.tick;
    let since = *crate::own::side!(fauna, nest_flights).entry_with(|| tick);
    if tick.saturating_sub(since) >= rule.nest_seek_give_up_ticks() {
        not_flying(fauna);
        fauna.me.reproduction.retry_ticks = rule.retry_ticks();
        fauna.claim(move |f| f.nest_seek_tally[founder.index()].give_ups += 1);
        // STILL-REST-4: the goal it gave up stays given up for its lineage's `nest_shun_s`,
        // so after its retry its search takes the next fitting goal, or none. It took the
        // nearest again, the same face it could not reach, retry after retry (seed 4, m791:
        // body 813).
        let shun = rule.nest_shun_ticks();
        if let Some(key) = goal_key
            && shun > 0
        {
            let id = fauna.id;
            fauna.shun_target(id, key, tick.saturating_add(shun));
        }
        return None;
    }
    let _v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    claim!(fauna, move |f: &mut crate::live::Cx<'_>| f.ledger_mut().nest_searches_by_founder[founder.index()] += 1);
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (t.x, t.z));
    let cfg = fauna.config.light;
    let lift = (cfg.lift_per_m * (t.y_m - a.pose.y_m)).clamp(-1.0, 1.0);
    let dh = (dx * dx + dz * dz).sqrt();
    let forward = if dh <= cfg.near_m { cfg.near_forward } else { 1.0 };
    let want = if dh > 0.0 { dx.atan2(dz) } else { t.heading_rad };
    Some((crate::hunt::head(a.pose.heading_rad, want, forward, 1.0), lift))
}

/// The nest reflex's nearest fitting vine face (bounded by NEST_CANDIDATES).
pub(crate) fn nest_target<L: crate::own::Layer + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, reach: f64, keep: impl Fn(crate::Pose) -> bool) -> Option<crate::Pose> {
    nest_target_where(fauna, i, view, fv, reach, |_| true, keep)
}

/// [`nest_target`] over the vine faces `face_ok` accepts (LARVA: leafy ones).
pub(crate) fn nest_target_where<L: crate::own::Layer + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    reach: f64,
    face_ok: impl Fn(cubarium_voxel_flora::Face) -> bool,
    keep: impl Fn(crate::Pose) -> bool,
) -> Option<crate::Pose> {
    nest_target_face_where(fauna, i, view, fv, reach, face_ok, keep).map(|(pose, _)| pose)
}

/// **The shun key of a nest flight's vine face** (STILL-REST-4, the walk's shun list): its
/// own range, apart from a stand id, a face walk's ([`FaunaCore::walk_key_face`]) and a
/// vine fruit walk's.
pub(crate) fn nest_face_key(view: &VoxelView<'_>, face: cubarium_voxel_flora::Face) -> u64 {
    use cubarium_voxel_flora::FaceDir;
    let dir = match face.dir { FaceDir::PosX => 0, FaceDir::NegX => 1, FaceDir::PosZ => 2, FaceDir::NegZ => 3, FaceDir::Down => 4 };
    (1 << 63) | (1 << 62) | (1 << 61) | ((view.config.index(i64::from(face.x), face.y, face.z) as u64) << 3) | dir
}

/// **The nest goals a body still shuns at `now`** (STILL-REST-4): the keys of its walk shun
/// list (`side.walk_shun`, its own entry) not yet expired. The nest reflex, the parents' site
/// query and the laying read it alike (ECO-BW-2), so the host a shun sends a layer to is the
/// host she lays on when she reaches it.
pub(crate) fn shunned_now(list: Option<&Vec<(u64, u64)>>, now: u64) -> Vec<u64> {
    list.map_or(Vec::new(), |l| l.iter().filter(|&&(_, u)| now < u).map(|&(k, _)| k).collect())
}

/// **The shun key of a larva flight's crown host** (STILL-REST-4): stand `id` in a range of
/// its own.
pub(crate) fn nest_stand_key(id: u64) -> u64 {
    (1 << 63) | (1 << 61) | (id & ((1 << 40) - 1))
}

/// [`nest_target_where`] with the face the pose clings to.
pub(crate) fn nest_target_face_where<L: crate::own::Layer + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    reach: f64,
    face_ok: impl Fn(cubarium_voxel_flora::Face) -> bool,
    keep: impl Fn(crate::Pose) -> bool,
) -> Option<(crate::Pose, cubarium_voxel_flora::Face)> {
    let a = fauna.animal(i);
    let founder = a.founder?;
    let phys = *fauna.layer().core().config.founder(founder);
    let flight = phys.flight?;
    let sc = body::effective_config(&fauna.layer().config, &a);
    let rule = sc.reproduction;
    let c = view.config;
    let (lo, hi) = (a.pose.y_m - flight.band_max_m, a.pose.y_m + flight.band_max_m);
    #[cfg(feature = "profile")]
    let scan_at = cubarium_voxel::profile::now();
    // FAUNA-GROW: the nearest few read cell by cell (`crate::near`), as the scan over every
    // x column in reach found them.
    let near = crate::near::nearest_wall_faces(&c, fv, a.pose.x, a.pose.z, lo, hi, reach, NEST_CANDIDATES);
    #[cfg(feature = "profile")]
    cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::NestScan, scan_at, false);
    let air = fauna.open_air(view, &flight);
    let mut target = None;
    // The nearest few that would take the clutch; a scan past them would cost a tick.
    for (_, face) in near.into_iter().filter(|(_, f)| face_ok(*f)).take(NEST_CANDIDATES) {
        if vine_nest_fits(view, &air, &phys, &flight, sc.body_min, face).is_none() {
            continue;
        }
        let Some((pose, _)) = crate::flight::vine_cling(view, &phys, &flight, a.body, face) else {
            continue;
        };
        if !keep(pose) { continue; }
        if nest_crowded_at(&fauna.layer(), a.id, founder, pose.x, pose.z, view, &rule) {
            continue;
        }
        target = Some((pose, face));
        break;
    }
    target
}

/// **Where a larva lineage's clutch goes** (LARVA, `design/larva-nuts-plan-2026-10-12.md`
/// §3): the host it is at and lays on now, with its litter site and (a vine) the face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LarvaAt {
    pub key: crate::larva::LarvaHost,
    pub site: Site,
    pub anchor: Option<cubarium_voxel_flora::Face>,
}

/// A larva layer's goal: lay here, or fly toward this pose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LarvaGoal {
    Here(LarvaAt),
    Fly(crate::Pose),
}

/// **A larva layer's host** (LARVA §3): a keyed draw per clutch picks the kind, a crowned
/// vaulttree with chance `vaulttree_share`, else a latticevine; the nearest host of that kind
/// with leaves within its nest search ([`crate::Flight::nest_search_m`]) is the goal, and
/// with none in range the nearest of the other kind. A share of exactly 0 or 1 is that one
/// kind only, with no fall back to the other (BW-CROWNS, Wrysk 2026-10-27: "crowns only for
/// now"): with none in range the clutch is held. At it (a leafy vine face within its
/// mouth's reach, or within `lay_reach_m` of a crown's disc and band) it lays there.
/// `None`: no host in range.
#[cfg(test)]
pub(crate) fn larva_goal<L: crate::own::Layer + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, flora: &Flora) -> Option<LarvaGoal> {
    larva_goal_aimed(fauna, i, view, flora, &[]).map(|(g, _)| g)
}

/// [`larva_goal`] passing over the flight goals whose shun keys are in `shunned`
/// ([`nest_face_key`], [`nest_stand_key`]; STILL-REST-4), with a flight's goal key. A
/// host it is at is still `Here`, shunned or not.
pub(crate) fn larva_goal_aimed<L: crate::own::Layer + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, flora: &Flora, shunned: &[u64]) -> Option<(LarvaGoal, Option<u64>)> {
    let a = fauna.animal(i);
    let lineage = a.founder?;
    let phys = *fauna.layer().core().config.founder(lineage);
    let t = phys.larva?;
    let flight = phys.flight?;
    let stand_first = crate::larva::draws_vaulttree(&fauna.layer(), i, view.config.seed, t.vaulttree_share);
    let either = t.vaulttree_share > 0.0 && t.vaulttree_share < 1.0;
    for stand in [Some(stand_first), either.then_some(!stand_first)].into_iter().flatten() {
        let goal = if stand {
            timed!(LarvaStand, larva_stand_goal(&fauna.layer(), &a, view, flora, &phys, &flight, &t, shunned))
        } else {
            timed!(LarvaVine, larva_vine_goal(fauna, i, view, flora, &flight, shunned))
        };
        if goal.is_some() {
            return goal;
        }
    }
    None
}

pub(super) fn larva_vine_goal<L: crate::own::Layer + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, flora: &Flora, flight: &crate::Flight, shunned: &[u64]) -> Option<(LarvaGoal, Option<u64>)> {
    let me = fauna.animal(i);
    let lineage = me.founder?;
    let body = crate::larva::emerge_size(&fauna.layer(), lineage).map_or(me.body, |(b, _)| b);
    if let Some((face, _)) = timed!(VineEgg, vine_egg_site_where(fauna, i, view, flora, body, |c| c.leafiness > 0.0)) {
        let fv = flora.view();
        let owner = fv.cover.face(face)?.owner;
        let root = fv.cover.vine(owner)?.root;
        return Some((LarvaGoal::Here(LarvaAt { key: crate::larva::LarvaHost::Vine(owner), site: root, anchor: Some(face) }), None));
    }
    let fv = flora.view();
    let leafy = |f: cubarium_voxel_flora::Face| fv.cover.face(f).is_some_and(|c| c.leafiness > 0.0) && !shunned.contains(&nest_face_key(view, f));
    timed!(NestTarget, nest_target_face_where(fauna, i, view, &fv, flight.nest_search_m.max(0.0), leafy, |_| true))
        .map(|(pose, face)| (LarvaGoal::Fly(pose), Some(nest_face_key(view, face))))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn larva_stand_goal(
    fauna: &(impl crate::live::AsSee + ?Sized),
    a: &Animal,
    view: &VoxelView<'_>,
    flora: &Flora,
    phys: &crate::FounderPhysiology,
    flight: &crate::Flight,
    t: &crate::larva::Larva,
    shunned: &[u64],
) -> Option<(LarvaGoal, Option<u64>)> {
    let fauna = &fauna.see();
    let a = *a;
    let fv = flora.view();
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let reach = flight.nest_search_m.max(0.0);
    let h = phys.body_at(a.body).height_m;
    // ECO-BW: with `lay_least_loaded` she reads each crown's load in her search (its larvae,
    // eggs included, per unit of its edible leaf); without it every crown reads 0 and the
    // nearest wins, the rule before.
    let larvae: Option<&crate::larva::LarvaField> = t.lay_least_loaded.then_some(&fauna.larvae);
    let at = (a.pose.x, a.pose.z);
    // FAUNA-GROW: only the stands in the x band the reach spans (`crate::near`), in their
    // order; every stand outside it lies past the reach.
    debug_assert!(crate::near::x_sorted(fv.stands), "the flora view's stands in site order");
    let [r0, r1] = crate::near::stands_in_x_band(view, fv.stands, a.pose.x, reach);
    let none = |_: u64| false;
    let candidates = fv.stands.range(r0).chain(fv.stands.range(r1));
    let best = pick(candidates.clone(), &fv, larvae, at, v, ring, reach, flight.band_max_m, &none);
    #[cfg(feature = "profile")]
    if cubarium_voxel::profile::oracle::on() {
        let key = |b: Option<Picked<'_>>| b.map(|p| (p.load.to_bits(), p.d.to_bits(), p.stand.id, p.low.to_bits(), p.high.to_bits(), p.radius.to_bits()));
        let scan = pick(fv.stands.iter(), &fv, larvae, at, v, ring, reach, flight.band_max_m, &none);
        cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::LarvaStand, key(scan) == key(best));
    }
    let best = best?;
    let r = t.lay_reach_m.max(0.0);
    let y = a.pose.y_m;
    // At a crown: within `lay_reach_m` of its disc and its band.
    let here = |p: &Picked<'_>| p.d <= p.radius + r && y + h >= p.low - r && y <= p.high + r;
    let lay_here = |s: &cubarium_voxel_flora::Stand| Some((LarvaGoal::Here(LarvaAt { key: crate::larva::LarvaHost::Stand(s.id), site: s.site, anchor: None }), None));
    if here(&best) {
        return lay_here(best.stand);
    }
    // STILL-REST-4: a crown whose flight it gave up is passed over while shunned, for the
    // next best other (it lays on one it is at all the same).
    let shun = |id: u64| shunned.contains(&nest_stand_key(id));
    let goal = if shun(best.stand.id) {
        pick(candidates, &fv, larvae, at, v, ring, reach, flight.band_max_m, &shun)?
    } else {
        best
    };
    // ECO-BW-2: at the crown the shun sends her to, she lays there. Judged only against the
    // best crown before the shun, a layer in her next best (a loaded crown, an unused one
    // shunned) hovered at its trunk and laid nothing until she gave the flight up.
    if here(&goal) {
        return lay_here(goal.stand);
    }
    let (s, low) = (goal.stand, goal.low);
    let (sx, sz) = ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v);
    let ground = crate::surface_m(s.site.y, v);
    let ty = low.min(ground + flight.band_max_m - h).max(ground);
    let (dx, dz) = ring.delta((a.pose.x, a.pose.z), (sx, sz));
    Some((LarvaGoal::Fly(crate::Pose { x: sx, z: sz, y_m: ty, heading_rad: dx.atan2(dz) }), Some(nest_stand_key(s.id))))
}

/// A larva layer's crown choice ([`pick`]).
#[derive(Clone, Copy)]
struct Picked<'s> {
    /// Larvae per unit of edible leaf ([`crate::larva::crown_load`]); 0 for every crown when
    /// she does not read loads.
    load: f64,
    /// Level metres from her to the trunk.
    d: f64,
    stand: &'s cubarium_voxel_flora::Stand,
    /// The crown's laying band and its radius.
    low: f64,
    high: f64,
    radius: f64,
}

/// **Which crown a larva layer takes** (LARVA §3, ECO-BW): of the leafy crowns within `reach`
/// whose band fits under her ceiling and that `skip` does not pass over, the least loaded
/// (with `larvae`; every crown 0 without), then the nearest of those, then the first in the
/// stands' order. Every comparison reads the frozen field and the flora view only, so the
/// choice is the same at any thread count.
#[allow(clippy::too_many_arguments)]
fn pick<'s>(
    stands: impl Iterator<Item = &'s cubarium_voxel_flora::Stand>,
    fv: &cubarium_voxel_flora::FloraView<'_>,
    larvae: Option<&crate::larva::LarvaField>,
    (px, pz): (f64, f64),
    v: f64,
    ring: impl Into<cubarium_voxel::WrapM> + Copy,
    reach: f64,
    band_max_m: f64,
    skip: &dyn Fn(u64) -> bool,
) -> Option<Picked<'s>> {
    let ring = ring.into();
    let mut best: Option<Picked<'s>> = None;
    for s in stands.filter(|s| s.species == crate::larva::STAND_HOST && s.profile_stage >= 1 && !skip(s.id)) {
        let (sx, sz) = ((f64::from(s.site.x) + 0.5) * v, (f64::from(s.site.z) + 0.5) * v);
        let (dx, dz) = ring.delta((px, pz), (sx, sz));
        let d = dx.hypot(dz);
        if d > reach {
            continue;
        }
        let load = match larvae {
            Some(field) => match crate::larva::crown_load(fv, field, s) {
                Some(l) => l,
                None => continue,
            },
            None => 0.0,
        };
        // Strictly better only: an equal load and distance keeps the first in the stands'
        // order.
        if best.is_some_and(|b| load > b.load || (load == b.load && d >= b.d)) {
            continue;
        }
        let Some((low, high)) = crate::larva::laying_crown_band(fv, s, v, band_max_m) else { continue };
        let radius = fv.config.species(s.species).crown_radius_m_at(s.wood);
        best = Some(Picked { load, d, stand: s, low, high, radius });
    }
    best
}

/// How many of the nearest covered wall faces [`nest_reflex`] tries as a nest.
pub(super) const NEST_CANDIDATES: usize = 24;

/// **A vine egg site** (VINE-C, [`crate::EggSite::Vine`]) for body `i`: the
/// latticevine-covered wall face it clings to, else the nearest one within its mouth's reach
/// (its radius plus its mouth reach, from its middle) that it is in front of, on which a
/// hatchling of `body_min` clings ([`crate::flight::vine_cling`]) with
/// [`crate::Flight::egg_headroom_m`] clear over it in the open air. `(the face, the support face
/// below the hatchling)`; `None` for a body that does not fly or no such face. A bloomcrown is
/// never one.
pub(crate) fn vine_egg_site<L: crate::own::Layer + ?Sized>(fauna: &mut L, i: usize, view: &VoxelView<'_>, flora: &Flora, body_min: f64) -> Option<(cubarium_voxel_flora::Face, Site)> {
    vine_egg_site_where(fauna, i, view, flora, body_min, |_| true)
}

/// [`vine_egg_site`] over the covered faces `face_ok` accepts (LARVA: leafy ones).
pub(crate) fn vine_egg_site_where<L: crate::own::Layer + ?Sized>(
    fauna: &mut L,
    i: usize,
    view: &VoxelView<'_>,
    flora: &Flora,
    body_min: f64,
    face_ok: impl Fn(&cubarium_voxel_flora::CoveredFace) -> bool,
) -> Option<(cubarium_voxel_flora::Face, Site)> {
    let a = fauna.animal(i);
    let phys = *fauna.layer().core().config.founder(a.founder?);
    let flight = phys.flight?;
    let fv = flora.view();
    let mut faces: Vec<cubarium_voxel_flora::Face> = Vec::new();
    if let Some(crate::Perch { anchor: crate::PerchAnchor::Vine(face), .. }) = a.mobility.perch {
        faces.push(face);
    }
    let shape = crate::flight::Shape::of(&phys, &flight, a.body);
    let p = crate::flight::mouth_point(&a, shape);
    let reach = shape.r + phys.body_at(a.body).mouth_reach_m;
    let mut near = crate::flight::vine_faces_within(view, &fv, p, p, reach, |_| Some(0.0));
    near.sort_by(|x, y| x.d.total_cmp(&y.d));
    faces.extend(near.into_iter().map(|r| r.face));
    let air = fauna.open_air(view, &flight);
    faces.into_iter().find_map(|face| {
        let cf = fv.cover.face(face)?;
        if !face_ok(cf) {
            return None;
        }
        vine_nest_fits(view, &air, &phys, &flight, body_min, face).map(|under| (face, under))
    })
}

/// Whether a hatchling of `body_min` clings to vine face `face` with
/// [`crate::Flight::egg_headroom_m`] clear over it and its cell in the open air: the support
/// face below it when it does.
pub(crate) fn vine_nest_fits(
    view: &VoxelView<'_>,
    air: &crate::flight::OpenAir,
    phys: &crate::FounderPhysiology,
    flight: &crate::Flight,
    body_min: f64,
    face: cubarium_voxel_flora::Face,
) -> Option<Site> {
    let (pose, under) = crate::flight::vine_cling(view, phys, flight, body_min, face)?;
    let shape = crate::flight::Shape::of(phys, flight, body_min);
    let room = crate::flight::overhead_clear(view, shape, pose.x, pose.z, pose.y_m, flight.egg_headroom_m);
    if room + crate::flight::EPS < flight.egg_headroom_m {
        return None;
    }
    let v = view.config.voxel_m;
    let (cx, cz) = pose.column_in(v, view.config.wrap())?;
    let cy = ((pose.y_m + 0.5 * shape.h) / v).floor();
    if cy < 0.0 {
        return None;
    }
    air.cell_is_open(cx.rem_euclid(i64::from(view.config.width)) as u32, cy as u32, cz as u32)
        .then_some(under)
}

/// **A shore egg site** (SNAIL-LAND, [`crate::EggSite::Shore`]): `site` has no standing
/// water over it, its ground moisture ([`body::ground_moisture`]) is at least
/// `egg_moisture_min`, and a column within `egg_water_max_m` (horizontal, centre to centre;
/// `x` wraps) has its highest support face at or below `site` under standing water whose
/// surface is at most `egg_climb_max_m` below `site`'s top.
pub fn shore_egg_site(view: &VoxelView<'_>, am: &crate::Amphibious, site: Site) -> bool {
    let (x, y, z) = (i64::from(site.x), site.y, site.z);
    if view.standing_depth_m(x, y, z) > 0.0 || body::ground_moisture(view, x, y, z) < am.egg_moisture_min {
        return false;
    }
    let c = view.config;
    let v = c.voxel_m;
    let reach = am.egg_water_max_m;
    if !(reach >= 0.0) || !(v > 0.0) {
        return false;
    }
    let top = crate::surface_m(y, v);
    let r = reach / v;
    let k = (r + 1e-9).floor() as i64;
    for dz in -k..=k {
        let zz = i64::from(z) + dz;
        let Some(zz) = c.wrap().z(zz) else { continue; };
        for dx in -k..=k {
            if ((dx * dx + dz * dz) as f64) > r * r + 1e-9 {
                continue;
            }
            let xx = (x + dx).rem_euclid(i64::from(c.width));
            let Some(wy) = view.highest_support_in(xx, zz as u32, 0, y) else {
                continue;
            };
            let depth = view.standing_depth_m(xx, wy, zz as u32);
            if depth > 0.0 && top - (crate::surface_m(wy, v) + depth) <= am.egg_climb_max_m + 1e-9 {
                return true;
            }
        }
    }
    false
}

/// **A shore egg's risks** (SNAIL-LAND): every clutch of a lineage laying on the shore
/// ([`crate::EggSite::Shore`]) with an amphibious table counts its ticks in a row under
/// standing water and on ground drier than `egg_dry_moisture`; past `egg_drown_s` or
/// `egg_dry_s` the clutch dies, its material to the litter of its face, booked drowned or
/// dried.
pub(super) fn shore_eggs(fauna: &mut crate::live::Apply<'_>, view: &VoxelView<'_>, flora: &mut Flora) {
    let mut k = 0;
    while k < fauna.clutches.len() {
        let c = fauna.clutches[k];
        let phys = fauna.config.founder(c.lineage);
        let am = match (phys.egg_site, phys.amphibious) {
            (crate::EggSite::Shore, Some(am)) if c.dormancy.is_none() => am,
            _ => {
                k += 1;
                continue;
            }
        };
        let (x, y, z) = (i64::from(c.site.x), c.site.y, c.site.z);
        let under = view.standing_depth_m(x, y, z) > 0.0;
        let dry = !under && body::ground_moisture(view, x, y, z) < am.egg_dry_moisture;
        let e = &mut fauna.clutches[k];
        e.wet_ticks = if under { e.wet_ticks.saturating_add(1) } else { 0 };
        e.dry_ticks = if dry { e.dry_ticks.saturating_add(1) } else { 0 };
        let past = |ticks: u32, s: f64| f64::from(ticks) * DT > s;
        let drowned = past(e.wet_ticks, am.egg_drown_s);
        let dried = past(e.dry_ticks, am.egg_dry_s);
        if !(drowned || dried) {
            k += 1;
            continue;
        }
        let c = fauna.clutches.remove(k);
        let n = u64::from(c.count);
        fauna.ledger_mut().eggs_died += n;
        if drowned {
            fauna.ledger_mut().eggs_drowned_by_founder[c.lineage.index()] += n;
        } else {
            fauna.ledger_mut().eggs_dried_by_founder[c.lineage.index()] += n;
        }
        fauna.ledger_mut().book_deposit(
            flora,
            c.site,
            DepositKind::Litter,
            Taken {
                organic: c.organic,
                mineral: c.mineral,
                energy: c.energy,
            },
        );
    }
}

/// **A fungal egg site** ([`crate::EggSite::Fungus`]): whether a fungus holding cap tissue
/// stands on a support face within `radius_m` of `site` — around the ring, across the
/// strip, and on `site`'s own row or one up or down.
pub(crate) fn fungus_near(view: &VoxelView<'_>, flora: &Flora, site: Site, radius_m: f64) -> bool {
    let fv = flora.view();
    let v = view.config.voxel_m;
    let r = if radius_m.is_finite() && radius_m > 0.0 { radius_m } else { 0.0 };
    let reach = (r / v).floor() as i64;
    let (width, _depth, height) = (i64::from(view.config.width), i64::from(view.config.depth), i64::from(view.config.height));
    for dz in -reach..=reach {
        let z = i64::from(site.z) + dz;
        let Some(z) = view.config.wrap().z(z) else { continue };
        for dx in -reach..=reach {
            let (fx, fz) = (dx as f64 * v, dz as f64 * v);
            if fx * fx + fz * fz > r * r + 1e-12 {
                continue;
            }
            let x = (i64::from(site.x) + dx).rem_euclid(width);
            for dy in -1..=1i64 {
                let y = i64::from(site.y) + dy;
                if y < 0 || y >= height {
                    continue;
                }
                let s = Site { x: x as u32, y: y as u32, z: z as u32 };
                if fv.fungus_at(s).is_some_and(|f| f.foliage > 0.0) {
                    return true;
                }
            }
        }
    }
    false
}

/// **Replacement** (the detritus web's readout): a body born in the world laying its first
/// clutch or bearing its first young is booked with its age then. Call before the
/// package is booked as given.
pub(super) fn book_first_young(fauna: &mut crate::live::Cx<'_>, i: usize) {
    let a = &fauna.animals[i].clone();
    let Some(f) = a.founder else { return };
    if a.reproduction.native && !(a.reproduction.given > 0.0) {
        fauna.ledger_mut().first_clutches_by_founder[f.index()] += 1;
        fauna.ledger_mut().first_clutch_age_ticks_by_founder[f.index()] += a.age_ticks;
    }
}

/// **The body ceiling** ([`crate::FaunaConfig::lineage_body_ceiling`]), a compute guard and
/// not ecology: true when body `i`'s lineage already holds the ceiling's living bodies, in
/// which case the refusal is booked and logged, and the body waits
/// [`crate::Reproduction::nest_retry_s`] before it tries again.
pub(super) fn at_body_ceiling(fauna: &mut crate::live::Cx<'_>, i: usize, rule: &crate::Reproduction) -> bool {
    let ceiling = fauna.config.lineage_body_ceiling;
    let Some(f) = fauna.animals[i].founder else {
        return false;
    };
    if ceiling == 0 {
        return false;
    }
    let living = fauna.animals.iter().filter(|a| a.founder == Some(f)).count();
    if living < ceiling as usize {
        return false;
    }
    fauna.animals[i].reproduction.retry_ticks = rule.retry_ticks();
    fauna.ledger_mut().ceiling_refusals_by_founder[f.index()] += 1;
    eprintln!(
        "fauna compute guard: {} holds {living} bodies, at its ceiling of {ceiling}; a breeding was refused at tick {} (the ecological brakes failed)",
        f.name(),
        fauna.tick,
    );
    true
}

/// **The nest-site brake** (§3.1D): whether more of body `i`'s own lineage than
/// [`crate::Reproduction::nest_crowd_max`] — living bodies of any age, itself not counted,
/// and eggs waiting to hatch — stand within [`crate::Reproduction::nest_radius_m`] of it.
/// Off (false) at a radius of 0.
pub(super) fn nest_crowded(fauna: &(impl crate::live::AsSee + ?Sized), i: usize, view: &VoxelView<'_>, rule: &crate::Reproduction) -> bool {
    let fauna = &fauna.see();
    let me = &fauna.animals[i];
    let Some(f) = me.founder else { return false };
    nest_crowded_at(fauna, me.id, f, me.pose.x, me.pose.z, view, rule)
}

/// [`nest_crowded`] for a body `me` of lineage `f` at the point `(px, pz)`, metres: the
/// lineage's other living bodies and waiting eggs within `nest_radius_m` of it, more than
/// `nest_crowd_max` (SNAIL-LAND-2: the trip asks it of a target face before walking there).
pub(super) fn nest_crowded_at(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, f: Founder, px: f64, pz: f64, view: &VoxelView<'_>, rule: &crate::Reproduction) -> bool {
    let fauna = &fauna.see();
    let r = rule.nest_radius_m;
    if !(r > 0.0) {
        return false;
    }
    // NEST-INDEX: the lineage's bucket grid inside the tick's windows, else the scan.
    crate::nest_index::count(fauna, me, f, px, pz, r, view) > u64::from(rule.nest_crowd_max)
}

/// A clutch whose face the terrain took away, or that standing water has covered deeper
/// than its lineage drowns in, is **lost to carrion where it lies** — the same deposit
/// path a death uses, so the material goes back to the plant layer's pools and the
/// ledger books it.
pub(super) fn clutch_fate(fauna: &mut crate::live::Apply<'_>, view: &VoxelView<'_>, flora: &mut Flora) {
    if fauna.clutches.is_empty() {
        return;
    }
    let lost: Vec<crate::Clutch> = fauna
        .clutches
        .iter()
        .filter(|c| !clutch_holds(fauna, view, c))
        .copied()
        .collect();
    if lost.is_empty() {
        return;
    }
    let kept: Vec<bool> = fauna.clutches.iter().map(|c| clutch_holds(fauna, view, c)).collect();
    let mut keep = kept.into_iter();
    fauna.clutches.retain(|_| keep.next().unwrap_or(true));
    for c in lost {
        fauna.ledger_mut().eggs_lost += u64::from(c.count);
        fauna.ledger_mut().eggs_lost_by_founder[c.lineage.index()] += u64::from(c.count);
        fauna.ledger_mut().book_deposit(
            flora,
            c.site,
            DepositKind::Carrion,
            Taken {
                organic: c.organic,
                mineral: c.mineral,
                energy: c.energy,
            },
        );
    }
}

/// Whether a clutch keeps its place: its face is still a support face and, unless its
/// lineage is aquatic (roster R2b: the ripple-snail lays under water by design), no
/// standing water over it is deeper than its lineage drowns in.
///
/// A clutch in the vines (VINE-C) is on its wall face, not the ground: it holds while the
/// face's cell stays solid and the air in front of it under no deeper water than its lineage
/// drowns in, the support face below playing no part.
pub(super) fn clutch_holds(fauna: &FaunaCore, view: &VoxelView<'_>, c: &crate::Clutch) -> bool {
    let phys = fauna.config.founder(c.lineage);
    if let Some(face) = c.face {
        if !view.is_solid(i64::from(face.x), face.y, face.z) {
            return false;
        }
        let Some((fx, fy, fz)) = face.front(view) else {
            return false;
        };
        // The water standing in the eggs' row and up, in the cell in front of them.
        let depth = if fy == 0 { 0.0 } else { view.water_depth_m(i64::from(fx), fy - 1, fz) };
        return phys.aquatic || depth <= phys.core.drown_depth_m;
    }
    let (x, y, z) = (i64::from(c.site.x), c.site.y, c.site.z);
    if !view.is_support(x, y, z) {
        return false;
    }
    phys.aquatic || view.water_depth_m(x, y, z) <= phys.core.drown_depth_m
}

/// Clutches at term hatch together: `count` `body_min` juveniles at the clutch's site,
/// each holding one egg's share of what the clutch was paid, and each carrying the
/// lineage that laid it.
pub(super) fn hatch(fauna: &mut crate::live::Cx<'_>, view: &VoxelView<'_>, newborns: &mut Vec<Animal>) {
    if fauna.clutches.is_empty() {
        return;
    }
    let tick = fauna.tick;
    let at_term = |fauna: &FaunaCore, c: &crate::Clutch| {
        let rule = fauna.config.founder(c.lineage).core.reproduction;
        c.dormancy.is_none() && tick.saturating_sub(c.laid_tick) >= rule.incubation_ticks()
    };
    let due: Vec<crate::Clutch> = fauna
        .clutches
        .iter()
        .filter(|c| at_term(fauna, c))
        .copied()
        .collect();
    if due.is_empty() {
        return;
    }
    let keep: Vec<bool> = fauna.clutches.iter().map(|c| !at_term(fauna, c)).collect();
    let mut k = 0;
    fauna.clutches.retain(|_| {
        k += 1;
        keep[k - 1]
    });
    for c in due {
        let sc = fauna.config.founder(c.lineage).core;
        // The last hatchling takes the remainder, so the clutch is divided exactly: the
        // three currencies of `count` eggs add back up to what the parent paid.
        let (mut left_o, mut left_m, mut left_e) = (c.organic, c.mineral, c.energy);
        for k in 0..c.count {
            let egg = c.egg();
            let last = k + 1 == c.count;
            let (o, m, e) = if last {
                (left_o, left_m, left_e)
            } else {
                (egg.organic, egg.mineral, egg.energy)
            };
            left_o -= o;
            left_m -= m;
            left_e -= e;
            let young = hatchling(fauna, &c, sc.body_min, o, m, e, view);
            newborns.push(young);
        }
    }
}

/// One hatchling out of an egg holding `(o, m, e)`: a `body_min` juvenile of the clutch's
/// lineage with the rest as its reserve, booked born and hatched.
pub(super) fn hatchling(
    fauna: &mut crate::live::Cx<'_>,
    c: &crate::Clutch,
    body_min: f64,
    o: f64,
    m: f64,
    e: f64,
    view: &VoxelView<'_>,
) -> Animal {
    let voxel_m = view.config.voxel_m;
    let lifespan_median_s = fauna.config.founder(c.lineage).core.lifespan_median_s;
    fauna.ledger_mut().hatched += 1;
    fauna.ledger_mut().eggs_hatched_by_founder[c.lineage.index()] += 1;
    let parcel = Taken {
        organic: o,
        mineral: m,
        energy: e,
    };
    // VINE-C: a clutch in the vines hatches clinging to its face, where it can.
    let phys = *fauna.config.founder(c.lineage);
    let cling = match (c.face, phys.flight) {
        (Some(face), Some(flight)) => crate::flight::vine_cling(view, &phys, &flight, body_min, face).map(|p| (face, p)),
        _ => None,
    };
    let (site, pose) = match cling {
        Some((_, (pose, under))) => (under, pose),
        None => (c.site, crate::Pose::at_site(c.site, voxel_m)),
    };
    let mut young = newborn(
        fauna,
        (crate::Species::Frondgrazer, Some(c.lineage)),
        (site, pose),
        body_min,
        parcel,
        lifespan_median_s,
        c.temperament,
    );
    if let Some((face, _)) = cling {
        young.mobility.mode = crate::MobilityMode::Perched;
        young.mobility.perch = Some(crate::Perch {
            kind: crate::PerchKind::VineFace,
            anchor: crate::PerchAnchor::Vine(face),
        });
    }
    young
}

/// **The dormant egg bank's tick** (predation §2.13): each dormant egg hears the prey of
/// its lineage that pass within 2 m loudly enough ([`crate::PredationConfig::footfall_tremor_min`], the
/// tremor rule); an egg whose viability has run out, or whose upkeep has taken it below a
/// hatchling, dies to the litter of its face; and at **dusk** an egg whose footfall over
/// the last clock-day has reached its threshold hatches, unless the adult-nearby block
/// holds it ([`crate::egg_hatches`], off by default since LJ-QUEST). A hatchling takes a
/// host in contact; with none and `hatch_quest` on it hatches free and looks for one
/// (LJ-QUEST, [`super::maintenance::seek_hosts`]).
pub(super) fn dormant_eggs(
    fauna: &mut crate::live::Cx<'_>,
    view: &VoxelView<'_>,
    flora: &mut Flora,
    dusk: bool,
    newborns: &mut Vec<Animal>,
) {
    if !fauna.clutches.iter().any(|c| c.dormancy.is_some()) {
        return;
    }
    let tick = fauna.tick;
    let v = view.config.voxel_m;
    let ring = view.config.wrap_m();
    let day_ticks = cubarium_voxel::ticks_at_least_one(view.config.day.length_min * 60.0);
    let pc = fauna.config.predation;
    let give_up = cubarium_voxel::ticks_at_least_one(fauna.config.parasite_switch_give_up_s);
    // The adults of each egg's lineage within the block's radius (LJ-QUEST: counted, for the
    // block's max-of-N); one buffer for the bank.
    let mut adults_near: Vec<f64> = Vec::new();
    // SIM-SMALL: the bodies that can count, binned once for the bank (a body farther than
    // both radii neither blocks nor is heard), each egg reading the bins in reach in body
    // order — the scan's bodies and order, without every body for every egg.
    let reach = pc.hatch_suppress_m.max(pc.footfall_radius_m);
    let mut bins: Option<crate::body_bins::BodyBins> = None;
    let mut near: Vec<u32> = Vec::new();
    let mut k = 0;
    while k < fauna.clutches.len() {
        let c = fauna.clutches[k];
        let Some(mut d) = c.dormancy else {
            k += 1;
            continue;
        };
        let phys = *fauna.config.founder(c.lineage);
        if tick >= d.viable_until_tick || c.organic < phys.core.body_min {
            fauna.clutches.remove(k);
            fauna.ledger_mut().eggs_died += 1;
            fauna.ledger_mut().book_deposit(
                flora,
                c.site,
                DepositKind::Litter,
                Taken {
                    organic: c.organic,
                    mineral: c.mineral,
                    energy: c.energy,
                },
            );
            continue;
        }
        let (ex, ez) = ((f64::from(c.site.x) + 0.5) * v, (f64::from(c.site.z) + 0.5) * v);
        adults_near.clear();
        let bins = bins.get_or_insert_with(|| {
            let points = fauna.animals.iter().enumerate().filter(|(_, a)| a.founder.is_some() && !crate::anchored(a));
            crate::body_bins::BodyBins::build(ring, reach, points.map(|(i, a)| (i as u32, a.pose.x, a.pose.z)))
        });
        bins.around(ex, ez, reach, &mut near);
        for &ai in &near {
            let a = &fauna.animals[ai as usize];
            let Some(f) = a.founder else { continue };
            // COLONY C1: a colony makes no footfall and is no lanternjaw.
            if crate::anchored(a) {
                continue;
            }
            let (dx, dz) = ring.delta((ex, ez), (a.pose.x, a.pose.z));
            let dist = (dx * dx + dz * dz).sqrt();
            if f == c.lineage && a.body >= phys.core.birth_body && dist <= pc.hatch_suppress_m {
                adults_near.push(dist);
            }
            let prey = phys.active_hunter().is_some_and(|h| h.hunts(f));
            // Footfall is feet on the ground: a flyer aloft or a glider in the air makes none.
            let on_foot = !matches!(a.mobility.mode, crate::MobilityMode::Fly | crate::MobilityMode::Glide);
            if prey
                && on_foot
                && dist <= pc.footfall_radius_m
                && crate::tremor_of(a, dist, pc.tremor_near_m) >= pc.footfall_tremor_min
            {
                d.hear(a.id, tick);
            }
        }
        fauna.clutches[k].dormancy = Some(d);
        // The threshold gate, then the per-dusk draw (bet-hedging across dusks).
        if dusk
            && crate::egg_hatches(&pc, d.threshold, d.footfall(tick, day_ticks), dusk, adults_near.iter().copied())
            && crate::hatch_draw(
                fauna.config.hatch_chance_per_dusk,
                view.config.seed,
                d.serial,
                tick,
            )
        {
            // A hatchling takes a host in contact (parasite §1).
            if let Some(host) = host_for(fauna, newborns, &c, (ex, ez), ring) {
                fauna.clutches.remove(k);
                let (o, m, e) = (c.organic, c.mineral, c.energy);
                let mut young = hatchling(fauna, &c, phys.core.body_min, o, m, e, view);
                young.attached = Some(crate::Attachment { host: host.id });
                young.site = host.site;
                young.pose = host.pose;
                fauna.ledger_mut().riders_attached += 1;
                newborns.push(young);
                continue;
            }
            // LJ-QUEST (Wrysk 2026-10-27, "yes do A"): with none in contact it hatches anyway,
            // on its egg's face, and looks for a host that bears it by LJ-HOSTSWITCH's rule —
            // the walk to the nearest within `parasite_switch_radius_m`, sensed by the tremor it
            // heard footfall with, taken on contact, a free juvenile after
            // `parasite_switch_give_up_s` ([`super::maintenance::seek_hosts`]). Off, the egg
            // stays in the bank, its viability and footfall running on, and tries a later dusk.
            if fauna.config.hatch_quest {
                fauna.clutches.remove(k);
                let (o, m, e) = (c.organic, c.mineral, c.energy);
                let young = hatchling(fauna, &c, phys.core.body_min, o, m, e, view);
                // A pending spawn's side entries go with it into its entity at the barrier.
                fauna.side.host_quests.insert(young.id, tick + give_up);
                fauna.side.hatch_quests.insert(young.id, crate::side::On);
                fauna.hatch_quest_tally.set_out += 1;
                newborns.push(young);
                continue;
            }
        }
        k += 1;
    }
}

/// **A hatching egg's host** (parasite §1): [`bearing_host`] for a `body_min` hatchling of
/// the egg's lineage within `parasite_attach_radius_m` of the egg's column centre.
pub(super) fn host_for(
    fauna: &(impl crate::live::AsSee + ?Sized),
    newborns: &[Animal],
    c: &crate::Clutch,
    at: (f64, f64),
    ring: impl Into<cubarium_voxel::WrapM> + Copy,
) -> Option<Animal> {
    let ring = ring.into();
    let fauna = &fauna.see();
    let body = fauna.config.founder(c.lineage).core.body_min;
    bearing_host(fauna, newborns, c.lineage, body, at, fauna.config.parasite_attach_radius_m, ring)
}

/// **The nearest host that bears a rider** (parasite §1; the one rule both a hatching egg
/// and an outgrown rider looking for a new host, LJ-HOSTSWITCH, take a host by): the
/// nearest living animal not of the rider's `lineage`, and not itself riding, within
/// `radius` of `(x, z)` (wrapped on the ring, horizontal), carrying fewer than
/// `parasite_max_per_host` riders — `newborns` counted — and able to bear a rider of
/// `rider_body` on its current body ([`crate::host_bears`], LANTERNJAW-LIFE). A tie goes
/// to the lower id.
pub(crate) fn bearing_host(
    fauna: &(impl crate::live::AsSee + ?Sized),
    newborns: &[Animal],
    lineage: crate::Founder,
    rider_body: f64,
    (x, z): (f64, f64),
    radius: f64,
    ring: impl Into<cubarium_voxel::WrapM> + Copy,
) -> Option<Animal> {
    let ring = ring.into();
    let fauna = &fauna.see();
    let most = fauna.config.parasite_max_per_host;
    // SIM-SMALL: every host's riders counted in one pass, the first time a candidate needs
    // its count (a pass over every body per candidate before).
    let mut counts: Option<rustc_hash::FxHashMap<u64, usize>> = None;
    let mut riders = |id: u64| {
        let counts = counts.get_or_insert_with(|| {
            let mut m = rustc_hash::FxHashMap::default();
            for a in fauna.animals.iter().chain(newborns) {
                if let Some(at) = a.attached {
                    *m.entry(at.host).or_insert(0) += 1;
                }
            }
            m
        });
        counts.get(&id).copied().unwrap_or(0)
    };
    let mut best: Option<(f64, Animal)> = None;
    for a in &fauna.animals {
        // COLONY C1: a colony is no host (colony plan §6).
        if a.founder == Some(lineage) || a.attached.is_some() || crate::anchored(a) {
            continue;
        }
        let (dx, dz) = ring.delta((x, z), (a.pose.x, a.pose.z));
        let d = (dx * dx + dz * dz).sqrt();
        if d > radius || best.is_some_and(|(b, _)| d >= b) {
            continue;
        }
        // LANTERNJAW-LIFE: a host that cannot bear the rider is no host.
        if !crate::host_bears(&fauna.config, rider_body, a.body) {
            continue;
        }
        if riders(a.id) >= most as usize {
            continue;
        }
        best = Some((d, *a));
    }
    best.map(|(_, a)| a)
}
