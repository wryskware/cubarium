//! **ECO-BW, independent checks** (the test-author pass; written from the owner's decision, not
//! from `eco_bw_spread_tests.rs` or `eco_bw_feed_tests.rs`). Wrysk, 2026-11-30: "for bellwing
//! crown-hosts, spread clutches to unused leafy crowns (stop piling onto the nearest crown), and
//! let starving bellwings feed before taking a laying trip".
//!
//! The laws these tests hold the change to:
//! - a clutch goes to an unused (or less used, per unit of leaf) leafy crown in reach rather
//!   than piling onto the nearest; layers arriving one after another spread;
//! - a starving layer (second round: her emergency latch on, the sim's own starving line, and
//!   her brood short of full) does not set out on a laying flight; on her own heuristic, with a
//!   flower in reach, she feeds, then flies, then lays;
//! - a layer that reaches the crown her search sent her to lays there;
//! - the choice is the same at 1, 2 and 8 threads.
//!
//! Every case is stepped on the real tick with the bellwing's own heuristic (the hover-sip
//! teacher) unless it reads the crown choice directly at a boundary (the x wrap, a crown's leaf,
//! the switch off). The line, the search range, the nectar and the hold are set here, so no
//! shipped value decides a case. A child of `larva_tests`, sharing its fixtures.

use super::*;
use crate::step::LarvaGoal;

const ROW: u32 = 8;
/// The feed-first switch every stepped case sets (second round: the first round's 0.25 fed
/// line became the switch `lay_feed_first`, which reads the emergency latch and the brood).
const FEED_FIRST: bool = true;

fn col_m(col: i64) -> f64 {
    (col as f64 + 0.5) * V
}

fn row_m() -> f64 {
    (f64::from(ROW) + 0.5) * V
}

/// The bellwing with vaulttree crowns only, no larva deaths (loads stay as laid), a one-tick
/// surplus hold, no full-clutch wait, no nest brake, one clutch per body (a long interval),
/// the feed-first switch `feed_first` and a nest search of `search_m`.
fn layer_config(search_m: f64, feed_first: bool) -> FaunaConfig {
    let mut cfg = with_larva(|t| {
        t.vaulttree_share = 1.0;
        t.death_per_s = 0.0;
        t.crowd_death_per_s = 0.0;
        t.lay_least_loaded = true;
        t.lay_feed_first = feed_first;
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

/// A full bellwing aloft at `(x, z, y_m)` on her own heuristic (the hover-sip teacher, as the
/// seeder installs it). Her id.
fn flyer(fauna: &mut Fauna, world: &World, x: f64, z: f64, y_m: f64) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: EAST, y_m }, founder: BW, stores: StartingStores::FULL }));
    let id = fauna.view().ledger.births - 1;
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::controller::heuristic(BW, teachers)));
    id
}

fn alive(fauna: &Fauna, id: u64) -> bool {
    fauna.view().animal(id).is_some()
}

fn cap_of(fauna: &Fauna, id: u64) -> f64 {
    let a = animal(fauna, id);
    crate::body::effective_config(fauna.config(), &a).reserve_of(a.body)
}

/// Her fed share, from the decision's words: the reserve above the brood, over her cap.
fn fed(fauna: &Fauna, id: u64) -> f64 {
    let a = animal(fauna, id);
    (a.reserve - a.reproduction.brood.clamp(0.0, a.reserve)) / cap_of(fauna, id)
}

/// Her reserve set to `fed + brood` of her cap, `brood` of it held as brood.
fn set_reserve(fauna: &mut Fauna, id: u64, fed: f64, brood: f64) {
    let c = cap_of(fauna, id);
    let mut a = fauna.body_mut(id);
    a.reserve = (fed + brood) * c;
    a.reproduction.brood = brood * c;
}

/// The least fed share at which she can pay for an egg at all (eligibility: the package and
/// its floor), so a starving start can be put above it and under the line.
fn eligible_share(fauna: &Fauna, id: u64) -> f64 {
    let a = animal(fauna, id);
    let sc = crate::body::effective_config(fauna.config(), &a);
    sc.reproduction.surplus_reserve(&sc) / sc.reserve_of(a.body)
}

/// She waits to feed (second round): starving (her emergency latch, the sim's own "starving")
/// and not full of eggs. Full of eggs is computed here from the rule's statement, not by the
/// gate's own `full_of_eggs` (an oracle that called it could not catch it): what she holds for
/// eggs (her brood where her lineage keeps one, else her whole reserve) pays her full clutch
/// (the most eggs her cap pays for above the floor, at most `clutch_max`) and the floor.
fn waits(fauna: &Fauna, id: u64) -> bool {
    let a = animal(fauna, id);
    let sc = crate::body::effective_config(fauna.config(), &a);
    let r = sc.reproduction;
    assert!(r.clutch_max > 0 && r.egg_organic > 0.0, "fixture: a clutch from surplus");
    let c = sc.reserve_of(a.body);
    let n = ((c - r.surplus_floor) / r.egg_organic).floor().min(f64::from(r.clutch_max));
    let held = if r.brood_share > 0.0 { a.reproduction.brood.clamp(0.0, a.reserve) } else { a.reserve };
    let full = n >= 1.0 && held >= n * r.egg_organic + r.surplus_floor;
    a.emergency && !full
}

/// Her fed share at her lineage's wake line, where her emergency latch goes on.
fn wake_share(fauna: &Fauna) -> f64 {
    1.0 - fauna.config().founder(BW).wake_hunger
}

fn searches(fauna: &Fauna) -> u64 {
    fauna.view().ledger.nest_searches_by_founder[BW.index()]
}

fn clutches(fauna: &Fauna) -> u64 {
    fauna.view().ledger.clutches_by_founder[BW.index()]
}

fn on(fauna: &Fauna, t: (Site, u64)) -> f64 {
    fauna.view().larvae.host(LarvaHost::Stand(t.1)).map_or(0.0, |h| h.count())
}

/// `n` eggs (age 0) put on tree `t`: another layer's clutch.
fn eggs(fauna: &mut Fauna, t: (Site, u64), n: f64) {
    let egg = fauna.config().founder(BW).core.reproduction.egg_organic;
    put(fauna, LarvaHost::Stand(t.1), t.0, None, (n, egg, 0.0));
}

fn band(flora: &Flora, site: Site) -> (f64, f64) {
    let fv = flora.view();
    crate::larva::crown_band(&fv, fv.stand_at(site).expect("the stand")).expect("a crown")
}

fn index_of(fauna: &Fauna, id: u64) -> usize {
    fauna.animals().iter().position(|a| a.id == id).expect("the layer")
}

fn flies_to(g: LarvaGoal, t: Site) -> bool {
    matches!(g, LarvaGoal::Fly(p) if (p.x - col_m(i64::from(t.x))).abs() < 1e-9 && (p.z - (f64::from(t.z) + 0.5) * V).abs() < 1e-9)
}

fn here_on(g: LarvaGoal, t: (Site, u64)) -> bool {
    matches!(g, LarvaGoal::Here(at) if at.key == LarvaHost::Stand(t.1))
}

// ------------------------------------------------------------------ feed before the trip

/// What the starving layer's chain did: ticks of her first sip, of the first tick she no longer
/// waits (her latch cleared or she is full of eggs), of her first laying flight and of her clutch,
/// her fed share just before the clutch, and the census's waiting count over the first second.
#[derive(Debug, PartialEq)]
struct Chain {
    first_sip: Option<u32>,
    ready: Option<u32>,
    set_out: Option<u32>,
    laid: Option<u32>,
    fed_at_lay: Option<f64>,
    fed_first: u64,
}

/// One game hour of ticks: the horizon a starving layer with food in reach is given to lay.
const HOUR: u32 = 72_000;

/// A starving layer over a bloomcrown full of nectar (her food in reach), a crowned vaulttree
/// `tree_col` columns east inside her 6 m search, her hold met, her fed share halfway between
/// what pays for an egg and her wake line (so her emergency latch goes on); the plants step
/// every tick, as in a world. Stepped for up to `HOUR` ticks or until she lays. Panics on any
/// laying flight taken while she waits (starving and not full of eggs).
fn chain(threads: usize, tree_col: i64) -> (Chain, crate::larva::LarvaField) {
    let mut world = world(64, 64, 16);
    let mut fc = flora_config();
    // Scale the fixture's generous flower to the 1 kg-dry bellwing (0.003 kg, 10× smaller
    // than pre-C1 x30) so the stand's C1 reserve easily sustains it and ratios stay matched.
    fc.bloomcrown.nectar_per_s = 1e-4;
    fc.bloomcrown.nectar_cap = 1e-3;
    let mut flora = Flora::new(fc);
    let tree = vaulttree(&mut flora, &world, tree_col, ROW);
    let wood = flora.config().species(Plant::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: 14, z: ROW, species: Plant::Bloomcrown, wood }));
    let flower = flora.view().stands.iter().find(|s| s.species == Plant::Bloomcrown).expect("the flower").site;
    for _ in 0..200 {
        flora.step(&mut world);
    }
    assert!(flora.view().stand_at(flower).expect("the flower").nectar > 0.0, "fixture: the flower holds nectar");
    let (_, top) = band(&flora, flower);
    let mut fauna = Fauna::new(layer_config(6.0, FEED_FIRST));
    fauna.set_pool_threads(threads);
    let _ = fauna.sample_larva_laying();
    let id = flyer(&mut fauna, &world, col_m(14), row_m(), top + 0.05);
    let elig = eligible_share(&fauna, id);
    let wake = wake_share(&fauna);
    assert!(elig < wake - 0.01, "fixture: an egg is affordable under the wake line ({elig}, {wake})");
    let start = 0.5 * (elig + wake);
    set_reserve(&mut fauna, id, start, 0.0);
    let mut chain = Chain { first_sip: None, ready: None, set_out: None, laid: None, fed_at_lay: None, fed_first: 0 };
    let mut rested = 0u32;
    for t in 0..HOUR {
        let (pre, n, pre_waits) = (fed(&fauna, id), searches(&fauna), waits(&fauna, id));
        fauna.step(&world, &mut flora);
        flora.step(&mut world);
        if t == 20 {
            chain.fed_first = fauna.sample_larva_laying().fed_first;
        }
        if !alive(&fauna, id) {
            break;
        }
        let (post, post_waits) = (fed(&fauna, id), waits(&fauna, id));
        if fauna.steer_of(id) == Some(crate::Steer::FedRest) && post_waits {
            rested += 1;
        }
        if threads == 1 && t % 6000 == 0 {
            let a = animal(&fauna, id);
            eprintln!(
                "  tree {tree_col} t {t}: fed {post:.3} steer {:?} state {:?} at ({:.2}, {:.2}, {:.2}) stomach {:.2e}",
                fauna.steer_of(id),
                a.state,
                a.pose.x,
                a.pose.z,
                a.pose.y_m,
                a.stomach.pools[Food::Nectar.index()].organic
            );
        }
        if chain.first_sip.is_none() && fauna.view().ledger.bites > 0 {
            chain.first_sip = Some(t);
        }
        if chain.ready.is_none() && !post_waits {
            chain.ready = Some(t);
        }
        if searches(&fauna) > n {
            assert!(!pre_waits || !post_waits, "tree {tree_col}, tick {t}: a laying flight while she waits (fed {pre} -> {post})");
            chain.set_out.get_or_insert(t);
        }
        if clutches(&fauna) > 0 {
            chain.laid = Some(t);
            chain.fed_at_lay = Some(pre);
            assert!(on(&fauna, tree) > 0.0, "her clutch is on the tree");
            break;
        }
    }
    let a = fauna.view().animal(id).copied();
    eprintln!(
        "chain tree {tree_col} at {threads} threads: start fed {start:.3} (egg pays at {elig:.3}); {chain:?}; ticks fed-resting while waiting {rested}; alive {}; pose at end {:?}",
        a.is_some(),
        a.map(|a| (a.pose.x, a.pose.z, a.pose.y_m))
    );
    (chain, fauna.view().larvae.clone())
}

/// **A starving layer on her own heuristic, food in reach: no laying flight while she waits,
/// and she does lay** (the decision's "let starving bellwings feed before taking a laying
/// trip", the whole chain on the real tick), with the crown 3 m and 5 m from her flower.
///
/// - no laying flight (the nest reflex's booked search) on any tick she waits (starving, not
///   full of eggs);
/// - she sips;
/// - the census books her waiting (the gate firing in a stepped run);
/// - she lays, on the tree, within one game hour;
/// - the same chain and the same larva field at 1, 2 and 8 threads.
///
/// Printed (the brief asks how long, and in what order): her first sip, the end of her wait,
/// her first laying flight, her clutch and her fed share then.
///
/// Catches: a gate that lets her fly starving, a gate that also holds her off the crown she is
/// at (she never lays), a census that a real tick never reaches, a thread-dependent result.
/// (Test pass 2: in this layout she has not stopped waiting when she lays: her wait would end
/// at her full clutch, 0.125 of her cap, and she drifts into the crown at about 0.106 and lays
/// there, so no laying flight is taken; the case no longer shows "feed, then fly".)
#[test]
fn a_starving_layer_on_her_own_heuristic_takes_no_laying_flight_while_she_waits_and_lays() {
    for tree_col in [26, 34] {
        let (one, field) = chain(1, tree_col);
        assert!(one.fed_first >= 1, "tree {tree_col}: the census booked her waiting in a stepped tick: {one:?}");
        assert!(one.first_sip.is_some(), "tree {tree_col}: she sips at the flower under her: {one:?}");
        assert!(one.laid.is_some(), "tree {tree_col}: a starving layer with food in reach never laid within a game hour: {one:?}");
        for threads in [2, 8] {
            let (other, f) = chain(threads, tree_col);
            assert_eq!(other, one, "tree {tree_col}: the chain at {threads} threads");
            assert!(f == field, "tree {tree_col}: the larva field at {threads} threads");
        }
    }
}

/// **Starving reads the reserve above the brood** (the decision's "starving": hunger, which
/// ignores the brood, through the emergency latch). A layer on her own heuristic, no flower
/// anywhere, a crowned vaulttree 3 m off in her 6 m search, her hold met. With 0.15 of her cap
/// in reserve of which 0.1 is brood (fed 0.05, over the 0.9 wake line; the brood short of its
/// 0.125 target, so not full of eggs) she takes no laying flight in 200 ticks and the census
/// books her waiting; the same reserve with no brood (fed 0.15, hunger 0.85) sets out within
/// those ticks. (First round: 0.6 of which 0.5 brood against the 0.25 line; a 0.5 brood is
/// now full of eggs, which flies by the owner's exception.)
///
/// Catches: starving read against the whole reserve, brood included; full of eggs read from the
/// whole reserve (0.15 of the cap pays for the full clutch).
#[test]
fn a_brooding_layer_starving_above_her_brood_takes_no_laying_flight() {
    let flights = |brood: f64| {
        let world = world(48, 64, 16);
        let mut flora = Flora::new(flora_config());
        let tree = vaulttree(&mut flora, &world, 26, ROW);
        let mut cfg = layer_config(6.0, FEED_FIRST);
        cfg.founders[BW.index()].core.reproduction.brood_share = 0.5;
        let mut fauna = Fauna::new(cfg);
        let _ = fauna.sample_larva_laying();
        let (low, _) = band(&flora, tree.0);
        let id = flyer(&mut fauna, &world, col_m(14), row_m(), low + 0.05);
        set_reserve(&mut fauna, id, 0.15 - brood, brood);
        {
            let a = animal(&fauna, id);
            let sc = crate::body::effective_config(fauna.config(), &a);
            assert!(brood * cap_of(&fauna, id) < sc.reproduction.brood_target(&sc, a.body), "fixture: the brood short of its target");
        }
        let mut got = 0;
        let mut waited = 0;
        for t in 0..200 {
            let n = searches(&fauna);
            fauna.step(&world, &mut flora);
            got += searches(&fauna) - n;
            if t % 20 == 19 {
                waited += fauna.sample_larva_laying().fed_first;
            }
        }
        (got, waited)
    };
    let (starving, waited) = flights(0.1);
    assert_eq!(starving, 0, "fed 0.05 above a 0.1 brood: no laying flight");
    assert!(waited >= 1, "the census booked her waiting");
    let (fed_one, _) = flights(0.0);
    assert!(fed_one > 0, "the same reserve with no brood (fed 0.15) sets out");
}

/// **With no food in reach a starving layer never sets out** (the open design point: what she
/// does then is the owner's call; this records it and holds only the decided part). No flower,
/// a crowned vaulttree 5 m off in her 6 m search, her fed share 0.02 of her cap over what pays
/// for an egg, over her wake line (starving), no brood, on her own heuristic, for up to 30 000
/// ticks (1500 game seconds, past the point her reserve stops paying for an egg at the shipped
/// upkeep).
///
/// Holds: no laying flight while she waits (starving, not full of eggs). Records (printed): whether she laid
/// (only at a crown she drifted into), when she stopped being able to pay for an egg, whether
/// she lived, the census's waiting count.
#[test]
fn with_no_food_in_reach_a_starving_layer_never_sets_out() {
    let world = world(48, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, 34, ROW);
    let mut fauna = Fauna::new(layer_config(6.0, FEED_FIRST));
    let _ = fauna.sample_larva_laying();
    let (low, _) = band(&flora, tree.0);
    let id = flyer(&mut fauna, &world, col_m(14), row_m(), low + 0.05);
    let elig = eligible_share(&fauna, id);
    set_reserve(&mut fauna, id, elig + 0.02, 0.0);
    let (mut unready_at, mut waited, mut died_at) = (None, 0, None);
    let mut laid_at = None;
    for t in 0..30_000u32 {
        let (pre, n, pre_waits) = (fed(&fauna, id), searches(&fauna), waits(&fauna, id));
        fauna.step(&world, &mut flora);
        if laid_at.is_none() && clutches(&fauna) > 0 {
            let p = fauna.view().animal(id).map(|a| (a.pose.x, a.pose.z, a.pose.y_m));
            laid_at = Some((t, pre, p));
        }
        if !alive(&fauna, id) {
            died_at = Some(t);
            break;
        }
        let post = fed(&fauna, id);
        // Second round (test pass 2): she starts under her wake line and short of a full
        // clutch with nothing to eat, so she waits on every tick (her latch on from her first
        // maintenance); without this the line below held vacuously whenever she did not wait.
        assert!(t == 0 || waits(&fauna, id), "fixture: tick {t}: starving and not full of eggs, she waits (fed {post})");
        assert!(searches(&fauna) == n || !pre_waits || !waits(&fauna, id), "tick {t}: a laying flight while she waits (fed {pre} -> {post})");
        if unready_at.is_none() && post < eligible_share(&fauna, id) {
            unready_at = Some(t);
        }
        if t % 1000 == 999 {
            waited += fauna.sample_larva_laying().fed_first;
        }
    }
    let a = fauna.view().animal(id).copied();
    eprintln!(
        "no food: clutches {} (on the tree {}, laid at tick, fed before, pose {laid_at:?}), egg unaffordable from tick {unready_at:?}, died {died_at:?}, alive {}, fed at end {:?}, waited intervals {waited}, steer {:?}, pose {:?}",
        clutches(&fauna),
        on(&fauna, tree),
        a.is_some(),
        a.map(|_| fed(&fauna, id)),
        fauna.steer_of(id),
        a.map(|a| (a.pose.x, a.pose.z, a.pose.y_m))
    );
}

// ------------------------------------------------------------------ spread over the crowns

/// **Loads crossed during her flight turn her, and she lays on the less loaded.** Two crowns
/// 6 m apart, she 2.75 m from B and 3.25 m from A, fed, on her own heuristic, both unused:
/// three times, each after she has flown at least half a metre toward her goal, another
/// layer's eggs land on that goal so the other crown is now the less loaded (20 more each
/// time). Then the loads stay. She lays, within 120 game seconds, on the crown that was the
/// less loaded when she laid.
///
/// Catches: a load that ignores eggs (the loads never cross, she lays on her first goal); a
/// goal fixed at set-out; a flight that never ends while the loads move (ping-pong).
#[test]
fn loads_crossed_during_her_flight_turn_her_and_she_lays_on_the_less_loaded() {
    let world = world(64, 64, 16);
    let mut flora = Flora::new(flora_config());
    let a = vaulttree(&mut flora, &world, 12, ROW);
    let b = vaulttree(&mut flora, &world, 36, ROW);
    let mut fauna = Fauna::new(layer_config(6.0, FEED_FIRST));
    let (low, _) = band(&flora, a.0);
    let start = col_m(12) + 3.25;
    let id = flyer(&mut fauna, &world, start, row_m(), low + 0.05);
    let mut crossings = 0;
    let mut since = (start, row_m());
    let mut last_crossing = 0;
    let mut laid_on = None;
    for t in 0..2400u32 {
        if crossings < 3 {
            let i = index_of(&fauna, id);
            let p = animal(&fauna, id).pose;
            let moved = (p.x - since.0).hypot(p.z - since.1);
            if let Some(g) = crate::step::larva_goal(&mut fauna, i, &world.view(), &flora)
                && moved >= 0.5
            {
                let (goal, other) = if flies_to(g, a.0) {
                    (Some(a), b)
                } else if flies_to(g, b.0) {
                    (Some(b), a)
                } else {
                    (None, a)
                };
                if let Some(goal) = goal {
                    let more = on(&fauna, other) + 20.0 - on(&fauna, goal);
                    eggs(&mut fauna, goal, more);
                    crossings += 1;
                    since = (p.x, p.z);
                    last_crossing = t;
                }
            }
        }
        let before = (on(&fauna, a), on(&fauna, b));
        fauna.step(&world, &mut flora);
        let after = (on(&fauna, a), on(&fauna, b));
        if clutches(&fauna) > 0 {
            laid_on = Some((t, before, after));
            break;
        }
    }
    assert_eq!(crossings, 3, "fixture: the loads crossed three times during her flight");
    let (t, before, after) = laid_on.unwrap_or_else(|| panic!("she never laid; last crossing at tick {last_crossing}"));
    eprintln!("ping-pong: laid at tick {t}, {} ticks after the last crossing; loads (A, B) {before:?} -> {after:?}", t - last_crossing);
    if after.0 > before.0 {
        assert!(before.0 < before.1, "she laid on A, the more loaded: {before:?}");
    } else {
        assert!(after.1 > before.1 && before.1 < before.0, "she laid on B, the less loaded: {before:?} -> {after:?}");
    }
}

/// **A layer at the crown her search sent her to lays there.** A in her crown holding 40 eggs,
/// B unused 5 m off inside her 6 m search, B shunned (a flight to it given up: STILL-REST-4).
/// Read directly, her goal with B shunned is to lay where she is, on A (her next best, and she
/// is at it). Stepped on her own heuristic, fed, B shunned for the whole run, she lays on A
/// within 200 ticks (10 game seconds, well inside her give-up).
///
/// Catches: "lays here" judged only against the least-loaded crown before the shun is applied,
/// so the crown the shun sends her to can never be laid on: she hovers at its trunk until her
/// flight is given up.
#[test]
fn at_the_crown_her_search_sent_her_to_she_lays_there() {
    let world = world(64, 64, 16);
    let mut flora = Flora::new(flora_config());
    let a = vaulttree(&mut flora, &world, 8, ROW);
    let b = vaulttree(&mut flora, &world, 28, ROW);
    let mut fauna = Fauna::new(layer_config(6.0, FEED_FIRST));
    eggs(&mut fauna, a, 40.0);
    let (low, _) = band(&flora, a.0);
    let id = flyer(&mut fauna, &world, col_m(8), row_m(), low + 0.05);
    let kb = crate::step::nest_stand_key(b.1);
    let i = index_of(&fauna, id);
    let (g, _) = crate::step::larva_goal_aimed(&mut fauna, i, &world.view(), &flora, &[kb]).expect("A is in range");
    let direct_ok = here_on(g, a);

    let until = fauna.tick + 1_000_000;
    fauna.lane(|cx| {
        crate::own::Own::run(cx, i, |o| {
            let me = o.id;
            o.shun_target(me, kb, until);
        })
    });
    let mut laid_at = None;
    for t in 0..200u32 {
        fauna.step(&world, &mut flora);
        if clutches(&fauna) > 0 {
            laid_at = Some(t);
            break;
        }
    }
    let p = animal(&fauna, id).pose;
    eprintln!(
        "shun: direct goal {g:?}; laid {laid_at:?}; on A {}, on B {}; at ({:.3}, {:.3}, {:.3}), A's trunk ({:.3}, {:.3}); steer {:?}",
        on(&fauna, a),
        on(&fauna, b),
        p.x,
        p.z,
        p.y_m,
        col_m(8),
        row_m(),
        fauna.steer_of(id)
    );
    assert!(direct_ok, "at A with B shunned, her goal is to lay on A: {g:?}");
    assert!(laid_at.is_some() && on(&fauna, a) > 40.0, "she lays on A, the crown her search sent her to");
}

/// What the spread run left: the larvae on each crown, the clutches, and the field.
type Spread = (Vec<f64>, u64, crate::larva::LarvaField);

/// `n` fed layers on their own heuristic choosing among three unused crowns in reach (5 m
/// apart on a row, the layers' start 2.5 m from two and 7.5 m from the third, an 8 m search):
/// all introduced on the same tick at the same point (`together`), or each introduced only
/// after the one before has laid.
fn spread(threads: usize, n: usize, together: bool) -> Spread {
    let world = world(64, 64, 16);
    let mut flora = Flora::new(flora_config());
    let trees: Vec<(Site, u64)> = [8i64, 28, 48].iter().map(|&x| vaulttree(&mut flora, &world, x, ROW)).collect();
    let mut fauna = Fauna::new(layer_config(8.0, FEED_FIRST));
    fauna.set_pool_threads(threads);
    let (low, _) = band(&flora, trees[0].0);
    let start = col_m(18);
    let mut introduced = 0;
    for _ in 0..4000u32 {
        let laid = clutches(&fauna) as usize;
        if introduced < n && (together || laid == introduced) {
            let k = if together { n } else { introduced + 1 };
            while introduced < k {
                let _ = flyer(&mut fauna, &world, start, row_m(), low + 0.05);
                introduced += 1;
            }
        }
        if laid >= n {
            break;
        }
        fauna.step(&world, &mut flora);
    }
    (trees.iter().map(|t| on(&fauna, *t)).collect(), clutches(&fauna), fauna.view().larvae.clone())
}

/// **Layers spread over the unused crowns in reach** (the decision's "spread clutches to
/// unused leafy crowns", measured as the brief asks: N layers over M empty crowns). Three
/// crowns, three layers:
/// - arriving one after another, every crown takes one clutch (each layer reads the clutches
///   before hers);
/// - all three choosing on the same tick from the same point, from the same frozen field: the
///   crowns used are printed, and the law asks that no crown takes a second clutch while
///   another in reach is unused; and the result is the same at 1, 2 and 8 threads.
///
/// Catches: the nearest crown still taken (the first two piling on the nearer); the load read
/// from a stale field; a same-tick pile onto one crown; a thread-dependent result.
#[test]
fn layers_spread_over_the_unused_crowns_in_reach() {
    let (one_by_one, laid, _) = spread(1, 3, false);
    eprintln!("spread one after another: larvae per crown {one_by_one:?}, clutches {laid}");
    assert_eq!(laid, 3, "fixture: every layer laid");
    assert!(one_by_one.iter().all(|&c| c > 0.0), "one after another: every crown takes a clutch: {one_by_one:?}");

    let (together, laid, field) = spread(1, 3, true);
    eprintln!("spread same tick: larvae per crown {together:?}, clutches {laid}");
    for threads in [2, 8] {
        let (t, l, f) = spread(threads, 3, true);
        assert_eq!((&t, l), (&together, laid), "the same at {threads} threads");
        assert!(f == field, "the larva field at {threads} threads");
    }
    assert_eq!(laid, 3, "fixture: every layer laid");
    assert!(together.iter().all(|&c| c > 0.0), "three layers choosing on the same tick piled clutches while a crown in reach stayed unused: {together:?}");
}

/// **A crown that loses its leaf between her choice and her arrival takes no clutch.** A
/// holds 10 eggs, B unused, 7 m apart; she starts 3.5 m from both (clear of either laying disc), fed, on her own heuristic, and sets
/// out for B. Once she has flown half a metre, B's leaf is stripped to nothing. She lays on A
/// within 1200 ticks and B never takes a larva.
///
/// Catches: a goal kept after its crown stopped being leafy; a load that reads a leafless
/// crown as unused (0 larvae) and so the best.
#[test]
fn a_crown_that_loses_its_leaf_before_she_arrives_takes_no_clutch() {
    let world = world(64, 64, 16);
    let mut flora = Flora::new(flora_config());
    let a = vaulttree(&mut flora, &world, 12, ROW);
    let b = vaulttree(&mut flora, &world, 40, ROW);
    let mut fauna = Fauna::new(layer_config(6.0, FEED_FIRST));
    eggs(&mut fauna, a, 10.0);
    let (low, _) = band(&flora, a.0);
    let start = col_m(26);
    let id = flyer(&mut fauna, &world, start, row_m(), low + 0.05);
    let i = index_of(&fauna, id);
    let g = crate::step::larva_goal(&mut fauna, i, &world.view(), &flora).expect("a crown in range");
    assert!(flies_to(g, b.0), "fixture: the unused B is her goal: {g:?}");
    let mut stripped = false;
    let mut laid = false;
    for _ in 0..1200u32 {
        if !stripped && (animal(&fauna, id).pose.x - start).abs() >= 0.5 {
            let _ = flora.take_foliage_by_insects(b.0, 1.0e9);
            let fv = flora.view();
            assert!(!crate::larva::stand_hosts(&fv, fv.stand_at(b.0).expect("B")), "fixture: B has no edible leaf");
            stripped = true;
        }
        fauna.step(&world, &mut flora);
        if clutches(&fauna) > 0 {
            laid = true;
            break;
        }
    }
    let p = animal(&fauna, id).pose;
    eprintln!("leaf loss: stripped {stripped}, laid {laid}, on A {}, on B {}, at ({:.2}, {:.2}, {:.2}) from x {start:.2}", on(&fauna, a), on(&fauna, b), p.x, p.z, p.y_m);
    assert!(stripped, "fixture: she set out");
    assert_eq!(on(&fauna, b), 0.0, "the leafless B took nothing");
    assert!(laid && on(&fauna, a) > 10.0, "she laid on A");
}

// ------------------------------------------------------------------ boundaries of the choice

/// **Loads compare across the x wrap, per unit of leaf, and the switch off is the nearest
/// crown.** Read directly from the crown choice.
/// - Two crowns at columns 9 and 54 of a 64-column world, she at x = 0 (2.375 m from each, only
///   across the seam for 54): the loaded one is passed for the other, either
///   way round.
/// - A crown with a thousandth of its leaf holding 2 eggs and a full crown holding 20, both in
///   reach: per unit of leaf the full one is the less loaded, and her goal.
/// - `lay_least_loaded` false: in a crown holding 40 eggs with an unused one 5 m off in reach,
///   she lays where she is (the nearest, the rule before).
///
/// Catches: a straight-line distance at the seam (54 out of reach); a load by count, not per
/// leaf; the switch not read.
#[test]
fn loads_compare_across_the_wrap_and_per_unit_of_leaf_and_the_switch_off_is_the_nearest() {
    // The wrap.
    for loaded_first in [true, false] {
        let world = world(64, 64, 16);
        let mut flora = Flora::new(flora_config());
        let a = vaulttree(&mut flora, &world, 9, ROW);
        let b = vaulttree(&mut flora, &world, 54, ROW);
        let radius = flora.config().species(Plant::Vaulttree).crown_radius_m_at(flora.view().stand_at(a.0).expect("a").wood);
        let mut fauna = Fauna::new(layer_config(6.0, FEED_FIRST));
        let reach = fauna.config().founder(BW).larva.expect("larva").lay_reach_m;
        assert!(radius + reach < 2.375, "fixture: at x = 0 she is in neither crown's laying disc ({radius} + {reach})");
        eggs(&mut fauna, if loaded_first { a } else { b }, 10.0);
        let (low, _) = band(&flora, a.0);
        let id = flyer(&mut fauna, &world, 0.0, row_m(), low + 0.05);
        let i = index_of(&fauna, id);
        let g = crate::step::larva_goal(&mut fauna, i, &world.view(), &flora).expect("both crowns in range");
        let want = if loaded_first { b.0 } else { a.0 };
        assert!(flies_to(g, want), "across the seam, the unloaded crown ({want:?}): {g:?}");
    }
    // Per unit of leaf.
    {
        let world = world(64, 64, 16);
        let mut flora = Flora::new(flora_config());
        let thin = vaulttree(&mut flora, &world, 8, ROW);
        let full = vaulttree(&mut flora, &world, 28, ROW);
        let leaf = flora.view().edible_foliage(flora.view().stand_at(thin.0).expect("thin"));
        let _ = flora.take_foliage_by_insects(thin.0, 0.999 * leaf);
        {
            let fv = flora.view();
            let left = fv.edible_foliage(fv.stand_at(thin.0).expect("thin"));
            assert!(left > 0.0 && left < 0.01 * leaf, "fixture: the thin crown keeps a sliver of leaf ({left} of {leaf})");
            assert!(crate::larva::stand_hosts(&fv, fv.stand_at(thin.0).expect("thin")), "fixture: still a host");
        }
        let mut fauna = Fauna::new(layer_config(6.0, FEED_FIRST));
        eggs(&mut fauna, thin, 2.0);
        eggs(&mut fauna, full, 20.0);
        let (low, _) = band(&flora, full.0);
        let id = flyer(&mut fauna, &world, col_m(18), row_m(), low + 0.05);
        let i = index_of(&fauna, id);
        let g = crate::step::larva_goal(&mut fauna, i, &world.view(), &flora).expect("both in range");
        assert!(flies_to(g, full.0), "2 eggs on a sliver of leaf outweigh 20 on a full crown: {g:?}");
    }
    // The switch off.
    for loaded_here in [true, false] {
        let world = world(64, 64, 16);
        let mut flora = Flora::new(flora_config());
        let a = vaulttree(&mut flora, &world, 8, ROW);
        let b = vaulttree(&mut flora, &world, 28, ROW);
        let mut cfg = layer_config(6.0, FEED_FIRST);
        cfg.founders[BW.index()].larva.as_mut().expect("larva").lay_least_loaded = false;
        let mut fauna = Fauna::new(cfg);
        eggs(&mut fauna, if loaded_here { a } else { b }, 40.0);
        let (low, _) = band(&flora, a.0);
        let id = flyer(&mut fauna, &world, col_m(8), row_m(), low + 0.05);
        let i = index_of(&fauna, id);
        let g = crate::step::larva_goal(&mut fauna, i, &world.view(), &flora).expect("a crown");
        assert!(here_on(g, a), "the switch off: she lays where she is, loads unread (A loaded: {loaded_here}): {g:?}");
    }
}

/// **The two knobs round-trip by name, and a table saved before them loads with the
/// shipped behaviour** (the project's save rule: state by field name, old saves load).
/// Serialized, the bellwing's larva table carries `lay_least_loaded` and `lay_feed_first` (the
/// first round's `lay_trip_fed_min`, second round) by those names with the values set; read
/// back it is equal. With both names removed (a table saved before ECO-BW) it loads with both
/// switches on, and is otherwise equal.
///
/// Catches: a renamed or unsaved knob; an old table refused or loaded with the switch off.
#[test]
fn the_two_knobs_round_trip_by_name_and_an_old_table_loads() {
    let shipped = FaunaConfig::default().founders[BW.index()].larva.expect("the bellwing's larva table");
    let mut t = shipped;
    t.lay_least_loaded = !shipped.lay_least_loaded;
    t.lay_feed_first = !shipped.lay_feed_first;
    let v = serde_json::to_value(t).expect("serializes");
    assert_eq!(v["lay_least_loaded"], serde_json::json!(!shipped.lay_least_loaded));
    assert_eq!(v["lay_feed_first"], serde_json::json!(!shipped.lay_feed_first));
    let back: crate::larva::Larva = serde_json::from_value(v).expect("reads back");
    assert_eq!(back.lay_least_loaded, t.lay_least_loaded);
    assert_eq!(back.lay_feed_first, t.lay_feed_first);

    let mut old = serde_json::to_value(shipped).expect("serializes");
    let m = old.as_object_mut().expect("a table");
    assert!(m.remove("lay_least_loaded").is_some() && m.remove("lay_feed_first").is_some());
    let loaded: crate::larva::Larva = serde_json::from_value(old).expect("an old table loads");
    assert!(loaded.lay_least_loaded, "an old table spreads (the shipped switch)");
    assert!(loaded.lay_feed_first, "an old table feeds first (the shipped switch)");
    assert_eq!(serde_json::to_value(loaded).unwrap(), serde_json::to_value(shipped).unwrap(), "otherwise the same table");
}
