//! **ECO-BW, second round, independent checks** (the test-author pass on the shun, the laying
//! claim and the feed gate; written from the owner's words, not from `eco_bw_2_tests.rs`).
//! Wrysk, 2026-11-30: "for bellwing crown-hosts, spread clutches to unused leafy crowns (stop
//! piling onto the nearest crown), and let starving bellwings feed before taking a laying trip";
//! on a starving layer with no food in reach: "no food in reach means search for food.. what
//! else would it do? but if its able to lay like its full of eggs and about to burst lol then i
//! dont see the harm in it laying before eating..".
//!
//! The laws held here:
//! - **spread**: no crown takes a second clutch while a leafy crown in reach is still unused,
//!   and (the first round's accepted rule, "unused, or less used per unit of leaf") every
//!   laying goes on a crown no more loaded per unit of leaf than any other in reach at that
//!   moment; every layer lays (no ping-pong); the same at 1, 2 and 8 threads. Checked for N
//!   layers over M crowns, N > M included, choosing on one tick, arriving on one tick (the
//!   losers' chain), arriving a few ticks apart, a crown of half leaf, a crown already loaded;
//! - **the shun** (STILL-REST-4, as round two reads it): a layer whose search, the shun
//!   applied, sends her to the crown she is at lays there at once, also when she lost the
//!   claim on it this tick; the only crown, shunned, takes no laying flight until the shun ends;
//! - **the gate's clock**: a flight paused while she feeds is not a failed flight (its give-up
//!   does not shun the crown she waited to reach).
//!
//! Every case is stepped on the real tick with the bellwing's own heuristic. The search, the
//! hold, the give-up and the switches are set here, so no shipped value decides a case. A child
//! of `larva_tests`, sharing its fixtures.

use super::*;

const ROW: u32 = 8;
/// 128 columns, 32 m: room for four crowns 5 m apart and a search that reaches all of them.
const WIDTH: u32 = 128;

/// The fixture's soil plain without its rock wall (a flight across the x seam would meet it):
/// `width` columns, 64 high, 16 deep.
fn plain(width: u32) -> World {
    let mut w = World::empty(config(width, 64, 16));
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn col_m(col: i64) -> f64 {
    (col as f64 + 0.5) * V
}

fn row_m() -> f64 {
    (f64::from(ROW) + 0.5) * V
}

/// The bellwing laying on vaulttree crowns only, no larva deaths, a one-tick surplus hold, no
/// full-clutch wait, no nest brake, one clutch per body, the least-loaded rule and the feed
/// gate on, a nest search of `search_m`.
fn layer_config(search_m: f64) -> FaunaConfig {
    let mut cfg = with_larva(|t| {
        t.vaulttree_share = 1.0;
        t.death_per_s = 0.0;
        t.crowd_death_per_s = 0.0;
        t.lay_least_loaded = true;
        t.lay_feed_first = true;
    });
    let phys = &mut cfg.founders[BW.index()];
    phys.flight.as_mut().expect("a flyer").nest_search_m = search_m;
    let core = &mut phys.core;
    core.reproduction = crate::Reproduction {
        surplus_hold_s: DT,
        surplus_share: 1.0,
        brood_share: 0.0,
        birth_interval_s: 1.0e6 * DT,
        incubation_s: 1.0e6 * DT,
        clutch_hold_max_s: 0.0,
        nest_radius_m: 0.0,
        litters_per_year: 0,
        ..core.reproduction
    };
    cfg
}

/// A full bellwing aloft at `(x, z, y_m)` on her own heuristic. Her id.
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

fn searches(fauna: &Fauna) -> u64 {
    fauna.view().ledger.nest_searches_by_founder[BW.index()]
}

fn on(fauna: &Fauna, t: (Site, u64)) -> f64 {
    fauna.view().larvae.host(LarvaHost::Stand(t.1)).map_or(0.0, |h| h.count())
}

fn leaf(flora: &Flora, t: (Site, u64)) -> f64 {
    let fv = flora.view();
    fv.edible_foliage(fv.stand_at(t.0).expect("the stand"))
}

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

fn shun(fauna: &mut Fauna, id: u64, t: (Site, u64), ticks: u64) {
    let (i, key, until) = (index_of(fauna, id), crate::step::nest_stand_key(t.1), fauna.tick + ticks);
    fauna.lane(|cx| crate::own::Own::run(cx, i, |o| o.shun_target(id, key, until)));
}

fn cap_of(fauna: &Fauna, id: u64) -> f64 {
    let a = animal(fauna, id);
    crate::body::effective_config(fauna.config(), &a).reserve_of(a.body)
}

/// Her reserve set to `fed` of her cap, no brood.
fn set_fed(fauna: &mut Fauna, id: u64, fed: f64) {
    let c = cap_of(fauna, id);
    let mut a = fauna.body_mut(id);
    a.reserve = fed * c;
    a.reproduction.brood = 0.0;
}

/// The shares of her cap that matter to the gate, from the rules' own statements (not from
/// the gate's code): `egg`, the least reserve that pays for one egg and its floor; `full`, the
/// reserve that pays her full clutch ("full of eggs": the most eggs her cap pays for, at most
/// `clutch_max`) and its floor; `wake`, her fed share at her lineage's wake line, under which
/// her emergency latch (the sim's "starving") goes on.
fn shares(fauna: &Fauna, id: u64) -> (f64, f64, f64) {
    let a = animal(fauna, id);
    let sc = crate::body::effective_config(fauna.config(), &a);
    let r = sc.reproduction;
    let c = sc.reserve_of(a.body);
    assert!(r.clutch_max > 0 && r.egg_organic > 0.0, "fixture: a clutch from surplus");
    let n = (((c - r.surplus_floor) / r.egg_organic).floor()).min(f64::from(r.clutch_max));
    assert!(n >= 2.0, "fixture: her cap pays for at least two eggs ({n})");
    let egg = (r.egg_organic + r.surplus_floor) / c;
    let full = (n * r.egg_organic + r.surplus_floor) / c;
    let wake = 1.0 - fauna.config().founder(BW).wake_hunger;
    (egg, full, wake)
}

// ------------------------------------------------------------------ the spread

/// How the layers come.
#[derive(Clone, Copy, Debug)]
enum Arrive {
    /// All introduced on one tick at one point between the crowns (they choose together).
    Together(i64),
    /// All introduced on one tick in crown `k`'s disc (they arrive together).
    InCrown(usize),
    /// One every `gap` ticks at one point (they arrive a few ticks apart).
    Staggered(i64, u32),
}

#[derive(Clone, Copy, Debug)]
struct Case {
    crowns: &'static [i64],
    /// A crown stripped to half its leaf.
    half_leaf: Option<usize>,
    /// A crown loaded before the layers come, with this many eggs.
    preload: Option<(usize, f64)>,
    layers: usize,
    arrive: Arrive,
}

#[derive(Debug, PartialEq)]
struct Outcome {
    loads: Vec<f64>,
    laid_ticks: Vec<u32>,
    broken: Vec<String>,
}

/// Every crown is in reach from anywhere: a 20 m search in a 32 m by 4 m world (no point is
/// farther than 16.1 m from another).
const SEARCH_M: f64 = 20.0;
const SPREAD_TICKS: u32 = 3000;

/// Runs `case` at `threads`, checking every tick's layings against the two laws (see the
/// module's head). The crowns' larvae at the end, the tick of every clutch, every breach.
fn spread(case: Case, threads: usize) -> (Outcome, crate::larva::LarvaField) {
    let world = plain(WIDTH);
    let mut flora = Flora::new(flora_config());
    let trees: Vec<(Site, u64)> = case.crowns.iter().map(|&x| vaulttree(&mut flora, &world, x, ROW)).collect();
    if let Some(k) = case.half_leaf {
        let l = leaf(&flora, trees[k]);
        let _ = flora.take_foliage_by_insects(trees[k].0, 0.5 * l);
        let left = leaf(&flora, trees[k]);
        assert!(left > 0.4 * l && left < 0.6 * l, "fixture: crown {k} keeps half its leaf ({left} of {l})");
    }
    let mut fauna = Fauna::new(layer_config(SEARCH_M));
    fauna.set_pool_threads(threads);
    if let Some((k, n)) = case.preload {
        eggs(&mut fauna, trees[k], n);
    }
    let h = low(&flora, trees[0]) + 0.05;
    let mut introduced = 0usize;
    let mut out = Outcome { loads: Vec::new(), laid_ticks: Vec::new(), broken: Vec::new() };
    for t in 0..SPREAD_TICKS {
        let due = match case.arrive {
            Arrive::Together(_) | Arrive::InCrown(_) => if t == 0 { case.layers } else { 0 },
            Arrive::Staggered(_, gap) => usize::from(t % gap == 0 && introduced < case.layers),
        };
        for _ in 0..due {
            let (x, z) = match case.arrive {
                Arrive::Together(col) | Arrive::Staggered(col, _) => (col_m(col), row_m()),
                Arrive::InCrown(k) => (col_m(case.crowns[k]), row_m() + 0.02 * (introduced as f64 - 0.5 * case.layers as f64)),
            };
            let _ = flyer(&mut fauna, &world, x, z, h);
            introduced += 1;
        }
        let pre: Vec<f64> = trees.iter().map(|&c| on(&fauna, c)).collect();
        let lf: Vec<f64> = trees.iter().map(|&c| leaf(&flora, c)).collect();
        let n0 = clutches(&fauna);
        fauna.step(&world, &mut flora);
        let post: Vec<f64> = trees.iter().map(|&c| on(&fauna, c)).collect();
        let k_all = clutches(&fauna) - n0;
        for _ in 0..k_all {
            out.laid_ticks.push(t);
        }
        if k_all == 0 {
            continue;
        }
        let gained: f64 = pre.iter().zip(&post).map(|(a, b)| b - a).sum();
        let e = gained / k_all as f64;
        assert!(e > 0.0, "fixture: tick {t}: {k_all} clutches laid off the crowns ({pre:?} -> {post:?})");
        for c in 0..trees.len() {
            let d = post[c] - pre[c];
            if d <= 0.0 {
                continue;
            }
            let k = (d / e).round();
            assert!((d / e - k).abs() < 1e-6 && k >= 1.0, "fixture: tick {t}: crown {c} gained {d}, not whole clutches of {e}");
            // The owner's law: no second clutch on a crown while a crown in reach is unused.
            if (pre[c] > 0.0 || k >= 2.0)
                && let Some(u) = (0..trees.len()).find(|&u| post[u] == 0.0)
            {
                out.broken.push(format!("tick {t}: crown {c} took a second clutch ({} -> {}) while crown {u} stayed unused", pre[c], post[c]));
            }
            // The first round's rule: her clutch goes on a crown no more loaded per unit of
            // leaf than any other in reach when she lays (the k-th clutch on `c` this tick saw
            // the k - 1 before it; another crown's load then was at most its load after the tick).
            let mine = (pre[c] + (k - 1.0) * e) / lf[c];
            for o in 0..trees.len() {
                let theirs = post[o] / lf[o];
                if o != c && mine > theirs * (1.0 + 1e-9) + 1e-12 {
                    out.broken.push(format!("tick {t}: a clutch on crown {c} at load {mine:.4} per leaf while crown {o} held {theirs:.4}"));
                }
            }
        }
        if out.laid_ticks.len() >= case.layers {
            break;
        }
    }
    out.loads = trees.iter().map(|&c| on(&fauna, c)).collect();
    (out, fauna.view().larvae.clone())
}

/// **Clutches spread over the unused leafy crowns in reach, whatever the numbers and however
/// the layers come, and every layer lays** (the owner's "spread clutches to unused leafy crowns
/// (stop piling onto the nearest crown)"; brief cases: N layers over M crowns with N > M, layers
/// choosing on one tick, arriving on one tick so the losers of a claim fly on together to the
/// next crown, arriving a few ticks apart, a crown of half leaf, a crown already loaded).
/// Crowns 5 m apart on one row, all in every layer's 20 m search, fed layers on their own
/// heuristic, one clutch each:
/// - on no tick does a crown take a second clutch while a crown is still unused;
/// - every clutch goes on a crown no more loaded per unit of leaf than any other then;
/// - every layer lays within 150 game seconds (no ping-pong between crowns);
/// - with at least as many layers as unloaded crowns, every crown ends used;
/// - the same crowns, clutch ticks and larva field at 1, 2 and 8 threads.
///
/// Catches: the claim list not read (layers arriving together pile on one crown); the loser of
/// a claim laying anyway beside an unused crown; losers who fly on together piling at the next
/// crown; a loser who never lays (sent on for ever); a thread-dependent claim order.
#[test]
fn clutches_spread_over_unused_crowns_for_any_numbers_and_arrivals_and_every_layer_lays() {
    const TWO: &[i64] = &[50, 70];
    const THREE: &[i64] = &[50, 70, 90];
    const FOUR: &[i64] = &[50, 70, 90, 110];
    let cases = [
        ("4 layers over 2 crowns, choosing together", Case { crowns: TWO, half_leaf: None, preload: None, layers: 4, arrive: Arrive::Together(60) }),
        ("5 layers arriving together in the first of 3 crowns", Case { crowns: THREE, half_leaf: None, preload: None, layers: 5, arrive: Arrive::InCrown(0) }),
        ("6 layers arriving together in the middle of 3 crowns", Case { crowns: THREE, half_leaf: None, preload: None, layers: 6, arrive: Arrive::InCrown(1) }),
        ("4 layers arriving together in the first of 4 crowns", Case { crowns: FOUR, half_leaf: None, preload: None, layers: 4, arrive: Arrive::InCrown(0) }),
        ("3 layers 3 ticks apart over 3 crowns", Case { crowns: THREE, half_leaf: None, preload: None, layers: 3, arrive: Arrive::Staggered(60, 3) }),
        ("4 layers over 3 crowns, one of half leaf", Case { crowns: THREE, half_leaf: Some(1), preload: None, layers: 4, arrive: Arrive::Together(60) }),
        ("2 layers in a loaded crown, 2 unused in reach", Case { crowns: THREE, half_leaf: None, preload: Some((0, 10.0)), layers: 2, arrive: Arrive::InCrown(0) }),
    ];
    let mut failures = Vec::new();
    for (name, case) in cases {
        let (one, field) = spread(case, 1);
        eprintln!("{name}: larvae per crown {:?}, clutch ticks {:?}, breaches {}", one.loads, one.laid_ticks, one.broken.len());
        if !one.broken.is_empty() {
            failures.push(format!("{name}: {:?}", one.broken));
        }
        if one.laid_ticks.len() != case.layers {
            failures.push(format!("{name}: {} of {} layers laid in {SPREAD_TICKS} ticks", one.laid_ticks.len(), case.layers));
        }
        let unloaded = case.crowns.len() - usize::from(case.preload.is_some());
        if case.layers >= unloaded && one.loads.iter().any(|&c| c == 0.0) {
            failures.push(format!("{name}: a crown left unused: {:?}", one.loads));
        }
        for threads in [2, 8] {
            let (other, f) = spread(case, threads);
            if other != one || f != field {
                failures.push(format!("{name}: at {threads} threads {:?} / {:?} against {:?} / {:?}", other.loads, other.laid_ticks, one.loads, one.laid_ticks));
            }
        }
    }
    assert!(failures.is_empty(), "spread breaches:\n{}", failures.join("\n"));
}

// ------------------------------------------------------------------ the shun and the claim

/// **A layer who loses the claim on the crown her search (the shun applied) sends her to lays
/// there on the same tick.** Crowns X and Y unused, 5 m apart; two fed layers in X's disc on one
/// tick, both shunning Y (a flight to it given up). With Y shunned her search has no crown but
/// X, so the claim has nowhere else to send her: both lay on X on the same tick, as two layers
/// at the only crown in reach do; Y takes nothing. The same at 1, 2 and 8 threads.
///
/// Catches: the laying's second choice (after a lost claim) made without her shun list: it sends
/// her toward the shunned Y and her clutch waits a tick or more.
#[test]
fn a_layer_who_loses_the_claim_where_her_shun_leaves_no_other_crown_lays_there_the_same_tick() {
    let run = |threads: usize| {
        let world = plain(WIDTH);
        let mut flora = Flora::new(flora_config());
        let x = vaulttree(&mut flora, &world, 50, ROW);
        let y = vaulttree(&mut flora, &world, 70, ROW);
        let mut fauna = Fauna::new(layer_config(SEARCH_M));
        fauna.set_pool_threads(threads);
        let h = low(&flora, x) + 0.05;
        let ids: Vec<u64> = [-0.02, 0.02].iter().map(|dz| flyer(&mut fauna, &world, col_m(50), row_m() + dz, h)).collect();
        for &id in &ids {
            shun(&mut fauna, id, y, 1_000_000);
        }
        let mut laid = Vec::new();
        for t in 0..400u32 {
            let n = clutches(&fauna);
            fauna.step(&world, &mut flora);
            for _ in n..clutches(&fauna) {
                laid.push(t);
            }
            if laid.len() >= 2 {
                break;
            }
        }
        (laid, on(&fauna, x), on(&fauna, y), fauna.view().larvae.clone())
    };
    let (laid, on_x, on_y, field) = run(1);
    eprintln!("lost claim, Y shunned: clutch ticks {laid:?}, X {on_x}, Y {on_y}");
    assert_eq!(laid.len(), 2, "both laid: {laid:?}");
    assert_eq!(laid[0], laid[1], "on the same tick: {laid:?}");
    assert_eq!(on_y, 0.0, "the shunned Y took nothing");
    for threads in [2, 8] {
        let (l, a, b, f) = run(threads);
        assert_eq!((&l, a, b), (&laid, on_x, on_y), "the same at {threads} threads");
        assert!(f == field, "the larva field at {threads} threads");
    }
}

/// **The only crown in reach, shunned, takes no laying flight until the shun ends; then she
/// flies and lays on it.** One crown 5 m from a fed layer, shunned for 200 ticks: no laying
/// flight decision while it is shunned (she may drift into it and lay: a host she is at is laid
/// on); after it ends she lays on it within 60 game seconds.
///
/// Catches: the shun not read by her search; a shun that outlives its expiry (she never lays).
#[test]
fn the_only_crown_shunned_takes_no_laying_flight_until_the_shun_ends() {
    let world = plain(WIDTH);
    let mut flora = Flora::new(flora_config());
    let x = vaulttree(&mut flora, &world, 70, ROW);
    let mut fauna = Fauna::new(layer_config(SEARCH_M));
    let id = flyer(&mut fauna, &world, col_m(50), row_m(), low(&flora, x) + 0.05);
    shun(&mut fauna, id, x, 200);
    let until = fauna.tick + 200;
    let mut laid = None;
    for t in 0..1400u32 {
        let (n, before) = (searches(&fauna), fauna.tick);
        fauna.step(&world, &mut flora);
        if before + 1 < until {
            assert_eq!(searches(&fauna), n, "tick {t}: a laying flight to the shunned crown");
        }
        if t % 20 == 0 || (195..205).contains(&t) {
            let a = animal(&fauna, id);
            let i = index_of(&fauna, id);
            let g0 = crate::step::larva_goal_aimed(&mut fauna, i, &world.view(), &flora, &[]).map(|g| g.0);
            eprintln!("DIAG t {t} tick {} pose ({:.2},{:.2},{:.2}) state {:?} steer {:?} goal(no shun) {g0:?} hold {} retry {}", fauna.tick, a.pose.x, a.pose.z, a.pose.y_m, a.state, fauna.steer_of(id), a.reproduction.eligible_now, a.reproduction.retry_ticks);
        }
        if clutches(&fauna) > 0 {
            laid = Some(t);
            break;
        }
    }
    eprintln!("only crown shunned until tick {until}: laid at {laid:?}, X {}", on(&fauna, x));
    assert!(laid.is_some() && on(&fauna, x) > 0.0, "after the shun she lays on the crown");
}

// ------------------------------------------------------------------ the gate's clock

/// **A laying flight paused while she is starving is not a failed flight.** One crown 10 m off,
/// in her 20 m search, no food anywhere; her flight's give-up 15 game seconds (her flight there
/// takes about 6) and a long shun. Fed, she sets out; a few ticks in her reserve drops to
/// halfway between what pays for an egg and her wake line (starving, not full of eggs), and she
/// waits on her own steering for 45 game seconds, three times the give-up, put back where she
/// paused each tick (10 m from the crown); then she is fed to half her cap (her latch clears).
/// She takes no laying flight while she waits, gives nothing up, and lays on the crown within
/// 60 game seconds of being fed.
///
/// Catches: the flight's clock running through the wait (the give-up shuns the only crown the
/// moment she is fed, and she never lays); a flight taken while she waits.
#[test]
fn a_flight_paused_while_she_is_starving_is_not_given_up() {
    let world = plain(WIDTH);
    let mut flora = Flora::new(flora_config());
    let x = vaulttree(&mut flora, &world, 100, ROW);
    let mut cfg = layer_config(SEARCH_M);
    cfg.founders[BW.index()].core.reproduction.nest_seek_give_up_s = 15.0;
    cfg.founders[BW.index()].core.reproduction.nest_shun_s = 1.0e5;
    let mut fauna = Fauna::new(cfg);
    let id = flyer(&mut fauna, &world, col_m(60), row_m(), low(&flora, x) + 0.05);
    let (egg, full, wake) = shares(&fauna, id);
    assert!(egg < wake && wake < full, "fixture: an egg pays under the wake line, which is under full ({egg}, {wake}, {full})");
    // Fed: she sets out.
    let mut flown = 0;
    for _ in 0..40 {
        let n = searches(&fauna);
        fauna.step(&world, &mut flora);
        flown += searches(&fauna) - n;
        if flown >= 3 {
            break;
        }
    }
    assert!(flown >= 3 && clutches(&fauna) == 0, "fixture: fed, she is on her way ({flown} flying ticks)");
    let give_ups = |f: &Fauna| f.nest_seek_tally()[BW.index()].give_ups;
    let g0 = give_ups(&fauna);
    set_fed(&mut fauna, id, 0.5 * (egg + wake));
    let mut waited = 0u32;
    let paused = animal(&fauna, id).pose;
    for t in 0..900u32 {
        let n = searches(&fauna);
        fauna.body_mut(id).pose = paused;
        fauna.step(&world, &mut flora);
        let a = animal(&fauna, id);
        waited += u32::from(a.emergency);
        assert!(a.emergency || t == 0, "fixture: tick {t}: her latch is on while she waits");
        assert_eq!(searches(&fauna), n, "tick {t}: a laying flight while she waits");
    }
    assert!(waited >= 899, "fixture: she waited starving ({waited} ticks)");
    {
        let a = animal(&fauna, id);
        let wood = flora.view().stand_at(x.0).expect("the crown").wood;
        let radius = flora.config().species(Plant::Vaulttree).crown_radius_m_at(wood);
        let reach = fauna.config().founder(BW).larva.expect("larva").lay_reach_m;
        let ring = f64::from(WIDTH) * V;
        let dx = (a.pose.x - col_m(100)).rem_euclid(ring);
        let d = dx.min(ring - dx).hypot(a.pose.z - row_m());
        assert!(d > radius + reach + 1.0, "fixture: fed, she is still clear of the crown ({d} m from its trunk; disc {radius} + {reach})");
    }
    set_fed(&mut fauna, id, 0.5);
    let mut laid = None;
    for t in 0..1200u32 {
        fauna.step(&world, &mut flora);
        if clutches(&fauna) > 0 {
            laid = Some(t);
            break;
        }
    }
    let a = animal(&fauna, id);
    eprintln!("paused flight: give-ups {} -> {}, laid {laid:?} after being fed, at ({:.2}, {:.2}, {:.2})", g0, give_ups(&fauna), a.pose.x, a.pose.z, a.pose.y_m);
    assert_eq!(give_ups(&fauna), g0, "no flight given up for the wait");
    assert!(laid.is_some() && on(&fauna, x) > 0.0, "fed, she flies on and lays on the crown");
}

// ------------------------------------------------------------------ how often the gate holds

/// **A measurement for the owner, not a law: how often the gate holds in a hungry
/// population.** Sixteen bellwings on their own heuristic over four crowns and six bloomcrowns
/// (the shipped flora and the shipped bellwing but for the switches, the search and one clutch
/// each), starting at fed shares 0.02 to 0.32 of their cap, stepped for 600 game seconds with
/// the plants. Per body-tick: starving (the latch), starving and full of eggs (the exception),
/// the gate holding (`feeds_first`), the gate holding while she could pay for an egg.
#[test]
#[ignore = "a measurement for the report; run with --run-ignored"]
fn how_often_the_feed_gate_holds_in_a_hungry_population() {
    let mut world = plain(WIDTH);
    let mut flora = Flora::new(flora_config());
    let trees: Vec<(Site, u64)> = [50i64, 70, 90, 110].iter().map(|&x| vaulttree(&mut flora, &world, x, ROW)).collect();
    let wood = flora.config().species(Plant::Bloomcrown).wood_max;
    for x in [44i64, 60, 76, 84, 100, 116] {
        assert!(flora.apply(&world, FloraCommand::Seed { x, z: ROW + 4, species: Plant::Bloomcrown, wood }));
    }
    for _ in 0..200 {
        flora.step(&mut world);
    }
    let mut cfg = layer_config(6.0);
    cfg.founders[BW.index()].core.reproduction.brood_share = 0.0;
    let mut fauna = Fauna::new(cfg);
    let h = low(&flora, trees[0]) + 0.05;
    let ids: Vec<u64> = (0..16).map(|k| flyer(&mut fauna, &world, col_m(46 + 4 * k), row_m() + 0.5, h)).collect();
    for (k, &id) in ids.iter().enumerate() {
        set_fed(&mut fauna, id, 0.02 + 0.02 * k as f64);
    }
    let (egg, full, wake) = shares(&fauna, ids[0]);
    let table = fauna.config().founder(BW).larva.expect("larva");
    let (mut body_ticks, mut latched, mut latched_full, mut gated, mut gated_payable) = (0u64, 0u64, 0u64, 0u64, 0u64);
    for _ in 0..12_000u32 {
        fauna.step(&world, &mut flora);
        flora.step(&mut world);
        for &id in &ids {
            let Some(a) = fauna.view().animal(id).copied() else { continue };
            let sc = crate::body::effective_config(fauna.config(), &a);
            let fed = a.reserve / sc.reserve_of(a.body);
            body_ticks += 1;
            latched += u64::from(a.emergency);
            latched_full += u64::from(a.emergency && fed >= full);
            let g = crate::larva::feeds_first(&table, &a, &sc);
            gated += u64::from(g);
            gated_payable += u64::from(g && fed >= egg);
        }
    }
    let share = |n: u64, d: u64| if d > 0 { n as f64 / d as f64 } else { f64::NAN };
    eprintln!(
        "gate measurement: egg pays at {egg:.4}, full at {full:.4}, wake at {wake:.4} of the cap; body-ticks {body_ticks}; starving {latched} ({:.3}); starving and full {latched_full} ({:.3} of starving); gate holds {gated} ({:.3} of all, {:.3} of starving); gate holds while an egg is payable {gated_payable} ({:.3} of all); clutches {}",
        share(latched, body_ticks),
        share(latched_full, latched),
        share(gated, body_ticks),
        share(gated, latched),
        share(gated_payable, body_ticks),
        clutches(&fauna)
    );
    assert!(body_ticks > 0);
}
