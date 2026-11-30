//! **ECO-BW, second round** (Wrysk 2026-11-30: "for bellwing crown-hosts, spread clutches to
//! unused leafy crowns (stop piling onto the nearest crown), and let starving bellwings feed
//! before taking a laying trip"). From the rules' own statements, stepped on the real tick with
//! the bellwing's own heuristic (the hover-sip teacher) unless a case reads the crown choice
//! directly, at 1, 2 and 8 threads:
//! - a layer at the crown her search (the shun included) sends her to lays there; a host she is
//!   at that is her best before the shun is laid on, shunned or not; a crown she is at that is
//!   neither is not;
//! - laying is a claim on the crown, resolved in body order: layers who reach one unused crown
//!   on one tick lay one clutch there and the others go on to the unused crowns in reach; with
//!   no other crown in reach they all lay where they are;
//! - a layer who is starving (her emergency latch) and not full of eggs (her brood short of its
//!   target) takes no laying flight: with no food in reach she searches; with food she feeds
//!   until her latch clears, then flies and lays; full of eggs she flies and lays before eating;
//!
//! A child of `larva_tests`, sharing its fixtures. The search, the hold and the loads are set
//! here, so no shipped value decides a case.

use super::*;
use crate::step::LarvaGoal;

const ROW: u32 = 8;

fn col_m(col: i64) -> f64 {
    (col as f64 + 0.5) * V
}

fn row_m(row: u32) -> f64 {
    (f64::from(row) + 0.5) * V
}

/// The bellwing laying on vaulttree crowns only, no larva deaths (loads stay as laid), a
/// one-tick surplus hold, no full-clutch wait, no nest brake, one clutch per body (a long
/// interval), a nest search of `search_m`.
fn layer_config(search_m: f64) -> FaunaConfig {
    let mut cfg = with_larva(|t| {
        t.vaulttree_share = 1.0;
        t.death_per_s = 0.0;
        t.crowd_death_per_s = 0.0;
        t.lay_least_loaded = true;
    });
    let phys = &mut cfg.founders[BW.index()];
    phys.flight.as_mut().expect("a flyer").nest_search_m = search_m;
    let core = &mut phys.core;
    core.reproduction = crate::Reproduction {
        surplus_hold_s: DT,
        surplus_share: 1.0,
        birth_interval_s: 1.0e6 * DT,
        incubation_s: 1.0e6 * DT,
        clutch_hold_max_s: 0.0,
        nest_radius_m: 0.0,
        litters_per_year: 0,
        ..core.reproduction
    };
    cfg
}

/// A full bellwing aloft at `(x, z, y_m)` on her own heuristic, as the seeder installs it. Her
/// id.
fn flyer(fauna: &mut Fauna, world: &World, x: f64, z: f64, y_m: f64) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: EAST, y_m }, founder: BW, stores: StartingStores::FULL }));
    let id = fauna.view().ledger.births - 1;
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::controller::heuristic(BW, teachers)));
    id
}

fn clutches(fauna: &Fauna) -> u64 {
    fauna.view().ledger.clutches_by_founder[BW.index()]
}

fn on(fauna: &Fauna, t: (Site, u64)) -> f64 {
    fauna.view().larvae.host(LarvaHost::Stand(t.1)).map_or(0.0, |h| h.count())
}

/// `n` eggs (age 0) put on tree `t`: other layers' clutches.
fn eggs(fauna: &mut Fauna, t: (Site, u64), n: f64) {
    let egg = fauna.config().founder(BW).core.reproduction.egg_organic;
    put(fauna, LarvaHost::Stand(t.1), t.0, None, (n, egg, 0.0));
}

fn low(flora: &Flora, t: (Site, u64)) -> f64 {
    let fv = flora.view();
    crate::larva::crown_band(&fv, fv.stand_at(t.0).expect("the stand")).expect("a crown").0
}

fn index_of(fauna: &Fauna, id: u64) -> usize {
    fauna.animals().iter().position(|a| a.id == id).expect("the layer")
}

fn shun(fauna: &mut Fauna, id: u64, t: (Site, u64)) {
    let (i, key, until) = (index_of(fauna, id), crate::step::nest_stand_key(t.1), fauna.tick + 1_000_000);
    fauna.lane(|cx| crate::own::Own::run(cx, i, |o| o.shun_target(id, key, until)));
}

fn goal(fauna: &mut Fauna, id: u64, world: &World, flora: &Flora, shunned: &[(Site, u64)]) -> LarvaGoal {
    let i = index_of(fauna, id);
    let keys: Vec<u64> = shunned.iter().map(|t| crate::step::nest_stand_key(t.1)).collect();
    crate::step::larva_goal_aimed(fauna, i, &world.view(), flora, &keys).expect("a crown in range").0
}

fn here_on(g: LarvaGoal, t: (Site, u64)) -> bool {
    matches!(g, LarvaGoal::Here(at) if at.key == LarvaHost::Stand(t.1))
}

fn flies_to(g: LarvaGoal, t: (Site, u64)) -> bool {
    matches!(g, LarvaGoal::Fly(p) if (p.x - col_m(i64::from(t.0.x))).abs() < 1e-9 && (p.z - row_m(t.0.z)).abs() < 1e-9)
}

// ------------------------------------------------------------------ A: the shun and "here"

/// **A layer in the crown the shun sends her to lays there, at any thread count.** A holds 40
/// eggs and she is in it; B, unused, 5 m off in her 6 m search, is shunned (a flight to it given
/// up, STILL-REST-4) for the whole run. Her best unshunned crown is A, the one she is at, so she
/// lays on A on her own heuristic within 200 ticks (10 game seconds, well inside her give-up);
/// B takes nothing; the field is the same at 1, 2 and 8 threads.
///
/// Catches: "lays here" judged only against the best crown before the shun (she hovers at A's
/// trunk and lays nothing); the laying (the site query, [`crate::step::lay`]) reading the crown
/// choice without her shun list, so the reflex holds her at A and the laying waits for B.
#[test]
fn a_layer_in_the_crown_the_shun_sends_her_to_lays_there_at_any_thread_count() {
    let run = |threads: usize| {
        let world = world(64, 64, 16);
        let mut flora = Flora::new(flora_config());
        let a = vaulttree(&mut flora, &world, 8, ROW);
        let b = vaulttree(&mut flora, &world, 28, ROW);
        let mut fauna = Fauna::new(layer_config(6.0));
        fauna.set_pool_threads(threads);
        eggs(&mut fauna, a, 40.0);
        let id = flyer(&mut fauna, &world, col_m(8), row_m(ROW), low(&flora, a) + 0.05);
        shun(&mut fauna, id, b);
        let mut laid_at = None;
        for t in 0..200u32 {
            fauna.step(&world, &mut flora);
            if clutches(&fauna) > 0 {
                laid_at = Some(t);
                break;
            }
        }
        (laid_at, on(&fauna, a), on(&fauna, b), fauna.view().larvae.clone())
    };
    let (laid_at, on_a, on_b, field) = run(1);
    assert!(laid_at.is_some(), "she laid within 200 ticks");
    assert!(on_a > 40.0, "her clutch is on A, the crown she is at: {on_a}");
    assert_eq!(on_b, 0.0, "B, shunned, takes nothing");
    for threads in [2, 8] {
        let (t, a, b, f) = run(threads);
        assert_eq!((t, a, b), (laid_at, on_a, on_b), "the same at {threads} threads");
        assert!(f == field, "the larva field at {threads} threads");
    }
}

/// **"Here" is the crown she goes for, the shun applied, or the best before it — no other.**
/// Read directly from the crown choice, three crowns in a row, B 5 m east of A and C 5 m west
/// across the x seam, all in her 6 m search from A, A holding 40 eggs, B and C unused, B shunned:
/// - in A, C unshunned and unused in reach: she flies to C (A is neither her best nor where the
///   shun sends her);
/// - in A with C holding 80 eggs: A is where the shun sends her, and she lays there;
/// - in B, the best crown before the shun: a host she is at is laid on, shunned or not.
///
/// Catches: a "here" widened to any crown she is at (the spread lost); the shunned best she is
/// at no longer laid on.
#[test]
fn here_is_the_crown_she_goes_for_or_her_best_before_the_shun_and_no_other() {
    for (c_load, at_b) in [(0.0, false), (80.0, false), (0.0, true)] {
        let world = world(64, 64, 16);
        let mut flora = Flora::new(flora_config());
        let a = vaulttree(&mut flora, &world, 8, ROW);
        let b = vaulttree(&mut flora, &world, 28, ROW);
        let c = vaulttree(&mut flora, &world, 52, ROW);
        let mut fauna = Fauna::new(layer_config(6.0));
        eggs(&mut fauna, a, 40.0);
        eggs(&mut fauna, c, c_load);
        let at = if at_b { b } else { a };
        let id = flyer(&mut fauna, &world, col_m(i64::from(at.0.x)), row_m(ROW), low(&flora, at) + 0.05);
        let g = goal(&mut fauna, id, &world, &flora, &[b]);
        match (c_load > 0.0, at_b) {
            (false, false) => assert!(flies_to(g, c), "in A, C unused and unshunned: she flies to C: {g:?}"),
            (true, false) => assert!(here_on(g, a), "in A, C loaded more, B shunned: she lays on A: {g:?}"),
            (_, true) => assert!(here_on(g, b), "in B, her best, shunned: she lays on B: {g:?}"),
        }
    }
}

// ------------------------------------------------------------------ B: one crown, one tick

/// Two fed layers put in crown X's disc on the same tick, X and Y unused (Y 5 m off in their
/// 6 m search; `with_y` false: no Y), stepped on their own heuristic until both have laid or
/// 1200 ticks pass. The larvae on X and Y, the tick of each laying, the field.
fn two_at_one_crown(threads: usize, with_y: bool) -> (f64, f64, Vec<u32>, crate::larva::LarvaField) {
    let world = world(64, 64, 16);
    let mut flora = Flora::new(flora_config());
    let x = vaulttree(&mut flora, &world, 8, ROW);
    let y = with_y.then(|| vaulttree(&mut flora, &world, 28, ROW));
    let mut fauna = Fauna::new(layer_config(6.0));
    fauna.set_pool_threads(threads);
    let h = low(&flora, x) + 0.05;
    for dz in [-0.05, 0.05] {
        let _ = flyer(&mut fauna, &world, col_m(8), row_m(ROW) + dz, h);
    }
    let mut laid = Vec::new();
    for t in 0..1200u32 {
        let before = clutches(&fauna);
        fauna.step(&world, &mut flora);
        for _ in before..clutches(&fauna) {
            laid.push(t);
        }
        if laid.len() >= 2 {
            break;
        }
    }
    (on(&fauna, x), y.map_or(0.0, |y| on(&fauna, y)), laid, fauna.view().larvae.clone())
}

/// **Two layers at one unused crown on one tick: the first lays, the other lays on the unused
/// crown in reach** (the decision's "spread clutches to unused leafy crowns", the arrival case:
/// layers that set out together arrive together). Both read X as unused from the same frozen
/// field; laying is a claim on X resolved in body order, so one clutch goes on X and the other
/// layer, seeing X loaded and Y unused, flies to Y and lays there, later. The same at 1, 2 and
/// 8 threads.
///
/// Catches: both clutches on X (the frozen read trusted at laying); the second layer held off
/// X for good (no clutch at all).
#[test]
fn two_layers_at_one_unused_crown_on_one_tick_spread_to_the_unused_one_in_reach() {
    let (x, y, laid, field) = two_at_one_crown(1, true);
    eprintln!("two at X, Y in reach: X {x}, Y {y}, laid at ticks {laid:?}");
    assert_eq!(laid.len(), 2, "both laid within 1200 ticks: {laid:?}");
    assert!(x > 0.0 && y > 0.0, "one clutch on each crown: X {x}, Y {y}");
    assert!(laid[1] > laid[0], "the second laid later, after her flight to Y: {laid:?}");
    for threads in [2, 8] {
        let (x2, y2, l2, f2) = two_at_one_crown(threads, true);
        assert_eq!((x2, y2, &l2), (x, y, &laid), "the same at {threads} threads");
        assert!(f2 == field, "the larva field at {threads} threads");
    }
}

/// **With no other crown in reach, both lay on the one they are at, on the same tick** (no cap:
/// the claim only sends a layer on when a less loaded crown is in her search).
///
/// Catches: a claim that holds the second layer off a crown she has no alternative to.
#[test]
fn two_layers_at_the_only_crown_in_reach_both_lay_there_on_the_same_tick() {
    let (x, _, laid, field) = two_at_one_crown(1, false);
    assert_eq!(laid.len(), 2, "both laid: {laid:?}");
    assert_eq!(laid[0], laid[1], "on the same tick: {laid:?}");
    assert!(x > 0.0);
    for threads in [2, 8] {
        let (x2, _, l2, f2) = two_at_one_crown(threads, false);
        assert_eq!((x2, &l2), (x, &laid), "the same at {threads} threads");
        assert!(f2 == field, "the larva field at {threads} threads");
    }
}

// ------------------------------------------------------------------ the gate: feed first

fn cap_of(fauna: &Fauna, id: u64) -> f64 {
    let a = *fauna.view().animal(id).expect("alive");
    crate::body::effective_config(fauna.config(), &a).reserve_of(a.body)
}

/// Her reserve: `fed` of her cap above a brood of `brood` of it.
fn set_reserve(fauna: &mut Fauna, id: u64, fed: f64, brood: f64) {
    let c = cap_of(fauna, id);
    let mut a = fauna.body_mut(id);
    a.reserve = (fed + brood) * c;
    a.reproduction.brood = brood * c;
}

/// She waits to feed: starving (her emergency latch) and not full of eggs.
fn waits(fauna: &Fauna, id: u64) -> bool {
    let a = *fauna.view().animal(id).expect("alive");
    let sc = crate::body::effective_config(fauna.config(), &a);
    a.emergency && !crate::larva::full_of_eggs(&a, &sc)
}

fn searches(fauna: &Fauna) -> u64 {
    fauna.view().ledger.nest_searches_by_founder[BW.index()]
}

/// Her reserve, as a share of her cap, at which she pays for her full clutch (the most she
/// lays at once) and its floor: with no brood, full of eggs from here.
fn full_share(fauna: &Fauna, id: u64) -> f64 {
    let a = *fauna.view().animal(id).expect("alive");
    let sc = crate::body::effective_config(fauna.config(), &a);
    let r = sc.reproduction;
    let c = sc.reserve_of(a.body);
    (f64::from(r.full_clutch(c)) * r.egg_organic + r.surplus_floor) / c
}

/// Starving: her fed share halfway between what pays for an egg and her wake line.
fn starving_share(fauna: &Fauna, id: u64) -> f64 {
    let a = *fauna.view().animal(id).expect("alive");
    let sc = crate::body::effective_config(fauna.config(), &a);
    let egg = sc.reproduction.surplus_reserve(&sc) / sc.reserve_of(a.body);
    let wake = 1.0 - fauna.config().founder(BW).wake_hunger;
    assert!(egg < wake, "fixture: an egg is affordable under the wake line ({egg}, {wake})");
    0.5 * (egg + wake)
}

/// **Starving with no food in reach, she searches** (the owner: "no food in reach means search
/// for food"). No flower anywhere, a crown 5 m off in her 6 m search, the bellwing's own
/// reproduction (no brood: full of eggs only when her reserve pays her full clutch), her fed
/// share over her wake line and her stomach empty, on her own heuristic for 60 game seconds:
/// - she takes no laying flight while she waits;
/// - she wants food (her eating latch on) and her steering is her heuristic's search (its own
///   answer or the hungry search's legs), not a fed rest, a nest flight or no steering, on at
///   least nine ticks in ten;
/// - she moves: at least 10 m flown in the minute (her wander is about 1 m/s at cruise);
/// - the same at 1, 2 and 8 threads.
///
/// Catches: a starving layer resting in place (a fed rest held on her, no controller), a gate
/// that sends her to the crown, a thread-dependent result.
#[test]
fn starving_with_no_food_in_reach_she_searches_and_takes_no_laying_flight() {
    let run = |threads: usize| {
        let world = world(64, 64, 16);
        let mut flora = Flora::new(flora_config());
        let tree = vaulttree(&mut flora, &world, 34, ROW);
        let mut fauna = Fauna::new(layer_config(6.0));
        fauna.set_pool_threads(threads);
        let id = flyer(&mut fauna, &world, col_m(14), row_m(ROW), low(&flora, tree) + 0.05);
        let start = starving_share(&fauna, id);
        assert!(start < full_share(&fauna, id), "fixture: not full of eggs");
        set_reserve(&mut fauna, id, start, 0.0);
        // Starving with no food in reach: nothing left in her stomach either.
        fauna.body_mut(id).stomach = crate::Stomach::default();
        let (mut path, mut searching, mut steps, mut latched) = (0.0, 0u32, 0u32, 0u32);
        let mut p = fauna.view().animal(id).expect("alive").pose;
        for t in 0..1200u32 {
            let (n, pre) = (searches(&fauna), waits(&fauna, id));
            fauna.step(&world, &mut flora);
            let a = *fauna.view().animal(id).expect("she lives the minute");
            assert!(searches(&fauna) == n || !pre || !waits(&fauna, id), "tick {t}: a laying flight while she waits");
            path += (a.pose.x - p.x).hypot(a.pose.z - p.z);
            p = a.pose;
            steps += 1;
            searching += u32::from(matches!(fauna.steer_of(id), Some(crate::Steer::Heuristic | crate::Steer::Search)));
            latched += u32::from(a.eating);
        }
        (path, searching, steps, latched, clutches(&fauna))
    };
    let one = run(1);
    let (path, searching, steps, latched, laid) = one;
    eprintln!("no food, starving: flown {path:.2} m in {steps} ticks, searching on {searching}, eating latch on {latched}, clutches {laid}");
    assert!(10 * searching >= 9 * steps, "her steering is her search on nine ticks in ten: {searching} of {steps}");
    assert!(10 * latched >= 9 * steps, "she wants food: {latched} of {steps}");
    assert!(path >= 10.0, "she flies about searching: {path} m");
    for threads in [2, 8] {
        assert_eq!(run(threads), one, "the same at {threads} threads");
    }
}

/// A layer over a bloomcrown full of nectar, a crown 3 m east in her 6 m search, on her own
/// heuristic, the plants stepping every tick; no brood and a clutch of up to 40 eggs, so her
/// full clutch costs more than the latch's clear line and only the latch ends her wait. She
/// starts starving on the way back up: her latch on, her reserve just under its clear line.
/// Stepped until she lays or 30 game minutes pass. The ticks her wait ended, she first set out
/// and she laid; whether she set out while waiting; the field.
fn feed_then_lay(threads: usize) -> ((Option<u32>, Option<u32>, Option<u32>, bool), crate::larva::LarvaField) {
    let mut world = world(64, 64, 16);
    let mut fc = flora_config();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 1e-2;
    let mut flora = Flora::new(fc);
    let tree = vaulttree(&mut flora, &world, 26, ROW);
    let wood = flora.config().species(Plant::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 14, z: ROW, species: Plant::Bloomcrown, wood }));
    for _ in 0..200 {
        flora.step(&mut world);
    }
    let flower = flora.view().stands.iter().find(|s| s.species == Plant::Bloomcrown).expect("the flower").site;
    let top = {
        let fv = flora.view();
        crate::larva::crown_band(&fv, fv.stand_at(flower).expect("the flower")).expect("a crown").1
    };
    let mut cfg = layer_config(6.0);
    let r = &mut cfg.founders[BW.index()].core.reproduction;
    r.brood_share = 0.0;
    r.clutch_max = 40;
    let clear = cfg.founders[BW.index()].emergency_clear_hunger;
    let mut fauna = Fauna::new(cfg);
    fauna.set_pool_threads(threads);
    let id = flyer(&mut fauna, &world, col_m(14), row_m(ROW), top + 0.05);
    let start = 1.0 - clear - 0.01;
    assert!(full_share(&fauna, id) > 1.0 - clear + 0.05, "fixture: her full clutch costs more than the clear line");
    set_reserve(&mut fauna, id, start, 0.0);
    fauna.body_mut(id).emergency = true;
    let (mut ready, mut set_out, mut laid, mut early) = (None, None, None, false);
    for t in 0..36_000u32 {
        let (n, pre) = (searches(&fauna), waits(&fauna, id));
        fauna.step(&world, &mut flora);
        flora.step(&mut world);
        if fauna.view().animal(id).is_none() {
            break;
        }
        let post = waits(&fauna, id);
        if ready.is_none() && !post {
            ready = Some(t);
        }
        if searches(&fauna) > n {
            early |= pre && post;
            set_out.get_or_insert(t);
        }
        if clutches(&fauna) > 0 {
            assert!(on(&fauna, tree) > 0.0, "her clutch is on the tree");
            laid = Some(t);
            break;
        }
    }
    ((ready, set_out, laid, early), fauna.view().larvae.clone())
}

/// **Starving with food in reach: she feeds, her latch clears, then she flies, then she lays**
/// (the decision's "let starving bellwings feed before taking a laying trip", the whole chain
/// on the real tick, with nothing but her latch to end the wait). No laying flight while she
/// waits; her wait ends (she feeds her reserve past the latch's clear line); she sets out after
/// that and lays on the tree within 30 game minutes; the same at 1, 2 and 8 threads.
///
/// Catches: a wait that never ends; a gate that lets her fly starving; a thread-dependent
/// result.
#[test]
fn starving_with_food_in_reach_she_feeds_until_her_latch_clears_then_flies_and_lays() {
    let (one, field) = feed_then_lay(1);
    let (ready, set_out, laid, early) = one;
    eprintln!("feed then lay: wait ended at tick {ready:?}, set out {set_out:?}, laid {laid:?}");
    assert!(!early, "no laying flight while she waits");
    let r = ready.expect("her latch cleared: she fed");
    let s = set_out.expect("she set out");
    assert!(s >= r, "her flight came after her wait ended ({s} < {r})");
    assert!(laid.is_some(), "she laid on the tree within 30 game minutes");
    for threads in [2, 8] {
        let (other, f) = feed_then_lay(threads);
        assert_eq!(other, one, "the chain at {threads} threads");
        assert!(f == field, "the larva field at {threads} threads");
    }
}

/// **Full of eggs, a starving layer flies and lays before eating** (the owner: "if its able to
/// lay like its full of eggs and about to burst ... i dont see the harm in it laying before
/// eating"). The bellwing's own reproduction: no brood, so she is full of eggs when her reserve
/// pays her full clutch and its floor. No flower anywhere, a crown 3 m off in her 6 m search,
/// on her own heuristic, starving (her latch on, hunger between its lines): with her reserve a
/// hundredth of her cap over her full clutch she sets out and lays on the tree within 60 game
/// seconds; one egg short of it she takes no laying flight in that time. The same at 1, 2 and
/// 8 threads.
///
/// Catches: the exception missing (a bursting layer held); the exception granted short of a
/// full clutch; a thread-dependent result.
#[test]
fn a_starving_layer_full_of_eggs_flies_and_lays_before_eating() {
    let run = |threads: usize, short_eggs: f64| {
        let world = world(64, 64, 16);
        let mut flora = Flora::new(flora_config());
        let tree = vaulttree(&mut flora, &world, 26, ROW);
        let mut fauna = Fauna::new(layer_config(6.0));
        fauna.set_pool_threads(threads);
        let id = flyer(&mut fauna, &world, col_m(14), row_m(ROW), low(&flora, tree) + 0.05);
        let a = *fauna.view().animal(id).expect("alive");
        let sc = crate::body::effective_config(fauna.config(), &a);
        assert!(!(sc.reproduction.brood_share > 0.0), "fixture: the bellwing keeps no brood");
        let c = sc.reserve_of(a.body);
        let share = full_share(&fauna, id) + 0.01 - short_eggs * sc.reproduction.egg_organic / c;
        let clear = 1.0 - fauna.config().founder(BW).emergency_clear_hunger;
        assert!(share < clear, "fixture: starving, under the latch's clear line ({share}, {clear})");
        set_reserve(&mut fauna, id, share, 0.0);
        fauna.body_mut(id).emergency = true;
        let (mut set_out, mut laid) = (None, None);
        for t in 0..1200u32 {
            let n = searches(&fauna);
            fauna.step(&world, &mut flora);
            if searches(&fauna) > n {
                set_out.get_or_insert(t);
            }
            if clutches(&fauna) > 0 {
                laid = Some(t);
                break;
            }
        }
        (set_out, laid, on(&fauna, tree), fauna.view().larvae.clone())
    };
    let (set_out, laid, eggs_on, field) = run(1, 0.0);
    eprintln!("full of eggs, starving: set out {set_out:?}, laid {laid:?}");
    assert!(set_out.is_some(), "full of eggs: she sets out");
    assert!(laid.is_some() && eggs_on > 0.0, "and lays on the tree");
    for threads in [2, 8] {
        let (s, l, e, f) = run(threads, 0.0);
        assert_eq!((s, l, e), (set_out, laid, eggs_on), "the same at {threads} threads");
        assert!(f == field, "the larva field at {threads} threads");
    }
    let (short_out, _, _, _) = run(1, 1.0);
    assert!(short_out.is_none(), "one egg short of full: no laying flight: {short_out:?}");
}
