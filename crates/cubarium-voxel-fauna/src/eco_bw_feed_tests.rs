//! **ECO-BW, change 2: a starving layer feeds before a laying flight** (Wrysk 2026-11-30: "let
//! starving bellwings feed before taking a laying trip"; asked about a starving layer with no
//! food in reach: "no food in reach means search for food.. but if its able to lay like its
//! full of eggs and about to burst lol then i dont see the harm in it laying before eating").
//! From the rule's statement (second round, `Larva::lay_feed_first`): a layer who is starving —
//! her emergency latch on, the sim's own starving line (on at `wake_hunger`, off below
//! `emergency_clear_hunger`) — and not full of eggs (what she holds for eggs, her brood or with
//! no brood her reserve, short of her full clutch and its floor) takes no
//! flight to a host she is not at, and her own steering stands; once the latch clears, or her
//! brood is full, the flight goes as before; at a host she is already at she still lays (no
//! trip); a fed layer is unaffected; and the census counts each waiting adult once per
//! interval.
//!
//! A child of `larva_tests`, sharing its fixtures. The nest reflex is read directly
//! ([`crate::step::nest_reflex`]); the latch lines are the shipped ones, and the reserves sit
//! far from them (a twentieth of the cap above the brood against a 0.9 hunger line; half or
//! all of it against 0.6), so no tuned value decides a case.

use super::*;

const TREE_X: i64 = 20;
const ROW: u32 = 8;
/// Starving: a twentieth of her cap above her brood (hunger 0.95, over the 0.9 wake line).
const STARVING: f64 = 0.05;

/// The bellwing laying on crowns only, awake always, no upkeep (her reserve stays as set), a
/// one-tick hold, no floor, no full-clutch wait, the feed-first switch `feed_first`, a brood
/// share of `brood_share` (0: no brood, her reserve pays her clutch directly).
fn config_with(feed_first: bool, brood_share: f64) -> FaunaConfig {
    let mut cfg = with_larva(|t| {
        t.vaulttree_share = 1.0;
        t.death_per_s = 0.0;
        t.crowd_death_per_s = 0.0;
        t.lay_feed_first = feed_first;
    });
    let phys = &mut cfg.founders[BW.index()];
    phys.active = crate::Activity::Always;
    phys.flight.as_mut().expect("a flyer").nest_search_m = 6.0;
    let core = &mut phys.core;
    core.maintenance_per_s = 0.0;
    core.reproduction = crate::Reproduction {
        surplus_hold_s: DT,
        surplus_share: 1.0,
        surplus_floor: 0.0,
        brood_share,
        birth_interval_s: 1.0e6 * DT,
        incubation_s: 1.0e6 * DT,
        clutch_hold_max_s: 0.0,
        nest_radius_m: 0.0,
        litters_per_year: 0,
        ..core.reproduction
    };
    cfg
}

/// With a brood share and her brood left empty (held still, she earns nothing to fill it), so
/// never full of eggs: only her latch decides.
fn config(feed_first: bool) -> FaunaConfig {
    config_with(feed_first, 0.5)
}

fn scene() -> (World, Flora, (Site, u64)) {
    let world = world(64, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, TREE_X, ROW);
    (world, flora, tree)
}

/// A layer at `(x_m, y_m)` on the tree's row, held still by a script, her reserve `fed` of her
/// cap above a brood of `brood` of it; one tick, so her hold is met and her emergency latch
/// reads that reserve. Her id.
fn layer(fauna: &mut Fauna, world: &World, flora: &mut Flora, x_m: f64, y_m: f64, fed: f64, brood: f64) -> u64 {
    let z = (f64::from(ROW) + 0.5) * V;
    assert!(fauna.apply(world, Command::IntroduceAloft { pose: Pose { x: x_m, z, heading_rad: EAST, y_m }, founder: BW, stores: StartingStores::FULL }));
    let id = fauna.view().ledger.births - 1;
    hold(fauna, id, 0.0, 0.0);
    set_fed(fauna, id, fed, brood);
    fauna.step(world, flora);
    id
}

fn cap(fauna: &Fauna, id: u64) -> f64 {
    let a = animal(fauna, id);
    crate::body::effective_config(fauna.config(), &a).reserve_of(a.body)
}

fn set_fed(fauna: &mut Fauna, id: u64, fed: f64, brood: f64) {
    let c = cap(fauna, id);
    let mut a = fauna.body_mut(id);
    a.reserve = (fed + brood) * c;
    a.reproduction.brood = brood * c;
}

fn tree_x_m() -> f64 {
    (TREE_X as f64 + 0.5) * V
}

fn reflex(fauna: &mut Fauna, id: u64, world: &World, flora: &Flora) -> Option<(Actions, f64)> {
    let i = fauna.animals().iter().position(|a| a.id == id).expect("the layer");
    crate::step::nest_reflex(fauna, i, &world.view(), flora)
}

fn ready(fauna: &Fauna, id: u64) -> bool {
    let a = animal(fauna, id);
    fauna.config().founder(BW).core.reproduction.hold_met(&a.reproduction)
}

fn starving(fauna: &Fauna, id: u64) -> bool {
    animal(fauna, id).emergency
}

/// **Starving, she takes no laying flight; fed, she does, as before.** 3 m from the only
/// crown, her hold met: starving (her latch on) she gets no flight (her own steering stands);
/// the same body with the switch off flies, so the rule is the cause. Full, she flies with the
/// switch on and off alike, the same answer.
///
/// Catches: the latch not read; read inverted; a fed layer changed by it.
#[test]
fn a_starving_layer_takes_no_laying_flight_and_a_fed_one_flies_as_before() {
    for on in [true, false] {
        let (world, mut flora, _) = scene();
        let mut fauna = Fauna::new(config(on));
        let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, STARVING, 0.0);
        assert!(ready(&fauna, id), "fixture: her hold is met");
        assert!(starving(&fauna, id), "fixture: her emergency latch is on");
        let got = reflex(&mut fauna, id, &world, &flora);
        if on {
            assert!(got.is_none(), "starving: no laying flight, got {got:?}");
        } else {
            let (go, _) = got.expect("the switch off: she flies to the crown");
            assert!(go.forward > 0.0, "flying: {go:?}");
        }
    }
    let full = |on: bool| {
        let (world, mut flora, _) = scene();
        let mut fauna = Fauna::new(config(on));
        let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, 1.0, 0.0);
        reflex(&mut fauna, id, &world, &flora)
    };
    let (on, off) = (full(true), full(false));
    assert!(on.is_some_and(|(go, _)| go.forward > 0.0), "fed: she flies to the crown: {on:?}");
    assert_eq!(on, off, "a fed layer's flight is the same with the switch on and off");
}

/// **She waits while starving, by the latch's own lines, and once it clears she sets out and
/// lays.** Starving: no flight. Fed to 0.3 of her cap (hunger 0.7, under the 0.9 wake line but
/// not under the 0.6 clear line): still starving, still no flight. Fed to half her cap (hunger
/// 0.5): the latch clears and she flies to the crown. Brought into the crown she lays there.
///
/// Catches: a wait that never ends (the latch not cleared, a shun of the crown she waited on);
/// a starving line of its own instead of the latch (one that lets her fly at 0.3).
#[test]
fn a_starving_layer_waits_until_her_latch_clears_then_flies_and_lays() {
    let (world, mut flora, tree) = scene();
    let mut fauna = Fauna::new(config(true));
    let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, STARVING, 0.0);
    for _ in 0..5 {
        assert!(reflex(&mut fauna, id, &world, &flora).is_none(), "starving: no flight");
        fauna.step(&world, &mut flora);
    }
    set_fed(&mut fauna, id, 0.3, 0.0);
    fauna.step(&world, &mut flora);
    assert!(starving(&fauna, id), "hunger 0.7: the latch holds until under its clear line");
    assert!(reflex(&mut fauna, id, &world, &flora).is_none(), "still starving: no flight");
    set_fed(&mut fauna, id, 0.5, 0.0);
    fauna.step(&world, &mut flora);
    assert!(!starving(&fauna, id), "hunger 0.5: the latch cleared");
    let (go, _) = reflex(&mut fauna, id, &world, &flora).expect("fed: the flight");
    assert!(go.forward > 0.0, "fed: she flies: {go:?}");
    let fv = flora.view();
    let (low, _) = crate::larva::crown_band(&fv, fv.stand_at(tree.0).expect("the tree")).expect("a crown");
    fauna.body_mut(id).pose = Pose { x: tree_x_m(), z: (f64::from(ROW) + 0.5) * V, y_m: low + 0.05, heading_rad: EAST };
    let before = fauna.view().ledger.clutches_by_founder[BW.index()];
    for _ in 0..5 {
        fauna.step(&world, &mut flora);
    }
    assert!(fauna.view().ledger.clutches_by_founder[BW.index()] > before, "in the crown, fed, she lays");
    assert!(fauna.view().larvae.host(LarvaHost::Stand(tree.1)).is_some_and(|h| h.count() > 0.0), "her eggs are on the tree");
}

/// **Full of eggs, a starving layer flies and lays before eating** (the owner's "full of eggs
/// and about to burst"). With a brood share, starving above her brood: her brood at its
/// target (the full clutch her cap pays for plus the floor) — she flies; one egg short of it —
/// no flight, though her whole reserve pays for the full clutch, so only the brood decides.
///
/// Catches: "full" read from the whole reserve rather than the brood; the exception missing.
#[test]
fn a_starving_layer_full_of_eggs_flies_and_one_short_of_it_does_not() {
    let fly = |short_eggs: f64| {
        let (world, mut flora, _) = scene();
        let mut fauna = Fauna::new(config_with(true, 0.5));
        let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, 1.0, 0.0);
        let a = animal(&fauna, id);
        let sc = crate::body::effective_config(fauna.config(), &a);
        let rule = sc.reproduction;
        let c = cap(&fauna, id);
        let target = rule.brood_target(&sc, a.body);
        assert!(target > 0.0 && target < 0.5 * c, "fixture: a brood target under half her cap ({target} of {c})");
        let brood = target - short_eggs * rule.egg_organic;
        assert!(rule.clutch_for(brood + STARVING * c) >= rule.full_clutch(c), "fixture: the whole reserve pays for the full clutch");
        set_fed(&mut fauna, id, STARVING, brood / c);
        fauna.step(&world, &mut flora);
        assert!(starving(&fauna, id), "fixture: starving above her brood");
        reflex(&mut fauna, id, &world, &flora)
    };
    let full = fly(0.0);
    assert!(full.is_some_and(|(go, _)| go.forward > 0.0), "full of eggs: she flies: {full:?}");
    assert!(fly(1.0).is_none(), "one egg short of full: no flight");
}

/// **With no brood, full of eggs is her reserve paying her full clutch.** No brood share and no
/// floor (her full clutch costs five eggs, 0.0625 of her cap), starving (her latch on): at 0.07
/// of her cap she pays for it, so she flies; one egg short (0.0575) she does not; at 0.05 she
/// does not.
///
/// Catches: "full" read only from a brood (the bellwing keeps none, so her exception never
/// comes); "full" granted short of the full clutch.
#[test]
fn with_no_brood_a_starving_layer_whose_reserve_pays_her_full_clutch_flies() {
    let fly = |fed: f64| {
        let (world, mut flora, _) = scene();
        let mut fauna = Fauna::new(config_with(true, 0.0));
        let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, fed, 0.0);
        // Inside the emergency hysteresis band [0.15, 0.40], latch starving on as eco_bw_2 does.
        fauna.body_mut(id).emergency = true;
        let a = animal(&fauna, id);
        let sc = crate::body::effective_config(fauna.config(), &a);
        let c = cap(&fauna, id);
        let need = f64::from(sc.reproduction.full_clutch(c)) * sc.reproduction.egg_organic + sc.reproduction.surplus_floor;
        assert!(need > 0.0 && need < c, "fixture: her full clutch fits inside her cap ({} / {c})", need);
        assert!(starving(&fauna, id), "fixture: starving at {fed}");
        reflex(&mut fauna, id, &world, &flora)
    };
    let (world_p, mut flora_p, _) = scene();
    let mut probe = Fauna::new(config_with(true, 0.0));
    let pid = layer(&mut probe, &world_p, &mut flora_p, tree_x_m() - 3.0, 1.25, STARVING, 0.0);
    let psc = crate::body::effective_config(probe.config(), &animal(&probe, pid));
    let pc = cap(&probe, pid);
    let full_share = (f64::from(psc.reproduction.full_clutch(pc)) * psc.reproduction.egg_organic + psc.reproduction.surplus_floor) / pc;
    let one_egg = psc.reproduction.egg_organic / pc;
    let full = fly(full_share + 0.01);
    assert!(full.is_some_and(|(go, _)| go.forward > 0.0), "her reserve pays her full clutch: she flies: {full:?}");
    assert!(fly(full_share - 0.5 * one_egg).is_none(), "one egg short: no flight");
    assert!(fly(STARVING).is_none(), "starving, short of it: no flight");
}

/// **At a crown she is already at, a starving layer still lays** (a laying at the host she is
/// at is no trip). Starving, in the crown: the reflex holds her there, and she lays on it.
///
/// Catches: the rule applied to laying itself rather than to the flight.
#[test]
fn a_starving_layer_at_a_crown_still_lays_there() {
    let (world, mut flora, tree) = scene();
    let fv = flora.view();
    let (low, _) = crate::larva::crown_band(&fv, fv.stand_at(tree.0).expect("the tree")).expect("a crown");
    let mut fauna = Fauna::new(config(true));
    let before = fauna.view().ledger.clutches_by_founder[BW.index()];
    let id = layer(&mut fauna, &world, &mut flora, tree_x_m(), low + 0.05, STARVING, 0.0);
    let laid = fauna.view().ledger.clutches_by_founder[BW.index()] > before;
    if !laid {
        assert!(starving(&fauna, id), "fixture: starving");
        let (go, lift) = reflex(&mut fauna, id, &world, &flora).expect("at her host: a hold");
        assert_eq!((go.forward, go.turn, lift), (0.0, 0.0, 0.0), "held still at the crown");
        for _ in 0..5 {
            fauna.step(&world, &mut flora);
        }
    }
    assert!(fauna.view().ledger.clutches_by_founder[BW.index()] > before, "starving, at the crown, she lays");
    assert!(fauna.view().larvae.host(LarvaHost::Stand(tree.1)).is_some_and(|h| h.count() > 0.0), "on that tree");
}

/// **The census counts each waiting adult once per interval.** A starving layer 3 m from the
/// crown, her nest reflex asked five times an interval (each answer's claims applied, as a
/// tick's are): every interval books her once; fed, none.
///
/// Catches: a count per decision rather than per adult; a set not cleared at the sample.
#[test]
fn the_census_counts_a_waiting_adult_once_per_interval() {
    let (world, mut flora, _) = scene();
    let mut fauna = Fauna::new(config(true));
    let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, STARVING, 0.0);
    let _ = fauna.sample_larva_laying();
    for _ in 0..2 {
        for _ in 0..5 {
            assert!(reflex(&mut fauna, id, &world, &flora).is_none(), "starving: no flight");
        }
        assert_eq!(fauna.sample_larva_laying().fed_first, 1, "one waiting adult, once");
    }
    set_fed(&mut fauna, id, 1.0, 0.0);
    fauna.step(&world, &mut flora);
    for _ in 0..5 {
        assert!(reflex(&mut fauna, id, &world, &flora).is_some(), "fed: the flight");
    }
    assert_eq!(fauna.sample_larva_laying().fed_first, 0, "fed: none waits");
}
