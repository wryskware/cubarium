//! **ECO-BW, change 2: a starving layer feeds before a laying flight** (Wrysk 2026-11-30: "let
//! starving bellwings feed before taking a laying trip"). From the rule's statement: a layer
//! whose fed reserve (her reserve above the brood, over her reserve cap) is under her
//! lineage's `lay_trip_fed_min` takes no flight to a host she is not at, and her own steering
//! stands; once fed to the line the flight goes as before; at a host she is already at she
//! still lays (no trip); a fed layer is unaffected; and the census counts each waiting adult
//! once per interval.
//!
//! A child of `larva_tests`, sharing its fixtures. The nest reflex is read directly
//! ([`crate::step::nest_reflex`]); the line is set here (0.25, and 0 for off) and the reserves
//! sit far from it (a tenth of the cap, half, full), so no shipped value decides a case.

use super::*;

const TREE_X: i64 = 20;
const ROW: u32 = 8;
const LINE: f64 = 0.25;

fn config(line: f64) -> FaunaConfig {
    let mut cfg = with_larva(|t| {
        t.vaulttree_share = 1.0;
        t.death_per_s = 0.0;
        t.crowd_death_per_s = 0.0;
        t.lay_trip_fed_min = line;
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

fn scene() -> (World, Flora, (Site, u64)) {
    let world = world(64, 64, 16);
    let mut flora = Flora::new(flora_config());
    let tree = vaulttree(&mut flora, &world, TREE_X, ROW);
    (world, flora, tree)
}

/// A layer 3 m west of the tree (outside its crown's laying disc, inside her 6 m search), at
/// 1.25 m, held still by a script, her reserve `fed` of her cap and no brood; one tick so her
/// surplus hold is met. Her id.
fn layer(fauna: &mut Fauna, world: &World, flora: &mut Flora, x_m: f64, y_m: f64, fed: f64, scripted: bool) -> u64 {
    let z = (f64::from(ROW) + 0.5) * V;
    assert!(fauna.apply(world, Command::IntroduceAloft { pose: Pose { x: x_m, z, heading_rad: EAST, y_m }, founder: BW, stores: StartingStores::FULL }));
    let id = fauna.view().ledger.births - 1;
    if scripted {
        hold(fauna, id, 0.0, 0.0);
    }
    set_fed(fauna, id, fed);
    fauna.step(world, flora);
    id
}

fn cap(fauna: &Fauna, id: u64) -> f64 {
    let a = animal(fauna, id);
    crate::body::effective_config(fauna.config(), &a).reserve_of(a.body)
}

fn set_fed(fauna: &mut Fauna, id: u64, fed: f64) {
    let c = cap(fauna, id);
    let mut a = fauna.body_mut(id);
    a.reserve = fed * c;
    a.reproduction.brood = 0.0;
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

/// **Starving, she takes no laying flight; fed, she does, as before.** 3 m from the only
/// crown, her hold met: with a tenth of her cap she gets no flight (her own steering stands);
/// the same body with the line off (0) flies, so the line is the cause. Full, she flies with
/// the line on and off alike, the same answer.
///
/// Catches: the line not read; read against the whole reserve (brood included) or inverted;
/// a fed layer changed by it.
#[test]
fn a_starving_layer_takes_no_laying_flight_and_a_fed_one_flies_as_before() {
    for line in [LINE, 0.0] {
        let (world, mut flora, _) = scene();
        let mut fauna = Fauna::new(config(line));
        let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, 0.1, true);
        assert!(ready(&fauna, id), "fixture: her hold is met");
        let got = reflex(&mut fauna, id, &world, &flora);
        if line > 0.0 {
            assert!(got.is_none(), "a tenth of her cap under a {line} line: no laying flight, got {got:?}");
        } else {
            let (go, _) = got.expect("the line off: she flies to the crown");
            assert!(go.forward > 0.0, "flying: {go:?}");
        }
    }
    let full = |line: f64| {
        let (world, mut flora, _) = scene();
        let mut fauna = Fauna::new(config(line));
        let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, 1.0, true);
        reflex(&mut fauna, id, &world, &flora)
    };
    let (on, off) = (full(LINE), full(0.0));
    assert!(on.is_some_and(|(go, _)| go.forward > 0.0), "fed: she flies to the crown: {on:?}");
    assert_eq!(on, off, "a fed layer's flight is the same with the line on and off");
}

/// **Once fed she sets out, and lays.** Starving (a tenth of her cap): no flight. Fed to half
/// her cap, as a meal would leave her: the flight to the crown. Brought into the crown she lays
/// there.
///
/// Catches: a wait that never ends (a latch never cleared, a shun of the crown she waited on).
#[test]
fn a_starving_layer_flies_and_lays_once_she_has_fed() {
    let (world, mut flora, tree) = scene();
    let mut fauna = Fauna::new(config(LINE));
    let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, 0.1, true);
    for _ in 0..5 {
        assert!(reflex(&mut fauna, id, &world, &flora).is_none(), "starving: no flight");
        fauna.step(&world, &mut flora);
    }
    set_fed(&mut fauna, id, 0.5);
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

/// **At a crown she is already at, a starving layer still lays** (the rule as built: a laying
/// at the host she is at is no trip). A tenth of her cap, in the crown: the reflex holds her
/// there, and she lays on it.
///
/// Catches: the line applied to laying itself rather than to the flight.
#[test]
fn a_starving_layer_at_a_crown_still_lays_there() {
    let (world, mut flora, tree) = scene();
    let fv = flora.view();
    let (low, _) = crate::larva::crown_band(&fv, fv.stand_at(tree.0).expect("the tree")).expect("a crown");
    let mut fauna = Fauna::new(config(LINE));
    let before = fauna.view().ledger.clutches_by_founder[BW.index()];
    let id = layer(&mut fauna, &world, &mut flora, tree_x_m(), low + 0.05, 0.1, true);
    let laid = fauna.view().ledger.clutches_by_founder[BW.index()] > before;
    if !laid {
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
    let mut fauna = Fauna::new(config(LINE));
    let id = layer(&mut fauna, &world, &mut flora, tree_x_m() - 3.0, 1.25, 0.1, true);
    let _ = fauna.sample_larva_laying();
    for _ in 0..2 {
        for _ in 0..5 {
            assert!(reflex(&mut fauna, id, &world, &flora).is_none(), "starving: no flight");
        }
        assert_eq!(fauna.sample_larva_laying().fed_first, 1, "one waiting adult, once");
    }
    set_fed(&mut fauna, id, 1.0);
    for _ in 0..5 {
        assert!(reflex(&mut fauna, id, &world, &flora).is_some(), "fed: the flight");
    }
    assert_eq!(fauna.sample_larva_laying().fed_first, 0, "fed: none waits");
}
