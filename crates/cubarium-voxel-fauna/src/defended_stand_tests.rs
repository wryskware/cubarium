//! **CAPGNAWER-STAGE: the giving-up offer counts the stand's induced defence**
//! (`teachers.give_up_defence_weight`, `step::act::founder_feed`). A stand that has raised its
//! grazing defence `d` gives each bite `(1 − d)` of the ask, so a forager weighing the patch by
//! its stock alone sat at a defended cap for life. Hand-built inputs, every number read from
//! the config the case sets: no default, ratio or population is asserted.
//!
//! - A hungry capgnawer holding still at a cap whose defence takes all but a sliver of each
//!   bite gives the patch up after its least stay.
//! - At the same cap undefended it is not pushed off.
//! - With the weight 0 (the stock-only offer) it is not pushed off the defended cap either:
//!   the defence in the offer is what moves it.

use super::predation_fixture::*;
use crate::{Fauna, FaunaConfig, Food, Founder, StartingStores, Steer};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Command as FloraCommand, FaceLayer, Flora, FloraConfig, Site, Species};

const GNAWER: Founder = Founder::Capgnawer;

fn config(weight: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[GNAWER.index()].senses.live = false;
    let t = &mut c.teachers;
    t.give_up_fraction = 0.5;
    t.give_up_min_s = 1.0;
    t.give_up_window_s = 0.25;
    t.give_up_shun_s = 30.0;
    t.give_up_defence_weight = weight;
    c
}

fn ticks(s: f64) -> u64 {
    cubarium_voxel::ticks_at_least_one(s)
}

/// A hungry adult capgnawer on its heuristic beside a full-grown glowcap, its mouth over the
/// cap from the next column (not the fungus's own face, where a bite tops up from the
/// mycelium), and the glowcap's site.
fn beside_a_cap(cfg: FaunaConfig) -> (Fauna, World, Flora, u64, Site) {
    let world = clock_off(53);
    let mut flora = Flora::new(FloraConfig::default());
    let wood = flora.config().species(Species::Glowcap).wood_max;
    let (gx, gz) = (8i64, 6u32);
    assert!(flora.apply(&world, FloraCommand::Seed { x: gx, z: gz, species: Species::Glowcap, wood }));
    let cap = Site { x: gx as u32, y: SURFACE_Y, z: gz };
    assert!(flora.view().fungus_at(cap).expect("a glowcap").foliage > 0.0, "fixture: caps");
    let mut fauna = Fauna::new(cfg);
    let s = introduce(&mut fauna, &world, GNAWER, StartingStores { body: 1.0, reserve: 0.3 });
    // Facing east from the column west of the glowcap: step the body east until its mouth
    // reaches the cap while it still stands on the next column.
    let mut placed = false;
    for k in 0..40 {
        let x_m = (gx as f64 - 1.0) * VOXEL_M + 0.02 * f64::from(k);
        place(&mut fauna, s, x_m, (f64::from(gz) + 0.5) * VOXEL_M, EAST);
        let a = animal(&fauna, s);
        if a.site == cap {
            break;
        }
        let shape = crate::body_of(fauna.config(), &a).expect("a body");
        let cols = crate::body::mouth_columns(&world.view(), &a.pose, &shape);
        let meal = crate::body::mouth_meal(&flora.view(), &world.view(), &cols, a.site.y, &shape, crate::Diet::only(Food::CapTissue));
        if matches!(meal, Some((crate::body::Meal::Stand { root, .. }, _, _)) if root == cap) {
            placed = true;
            break;
        }
    }
    assert!(placed, "fixture: no placement beside the glowcap reaches its cap");
    animal_mut(&mut fauna, s).eating = true;
    let teachers = fauna.config.teachers;
    fauna.controllers.set(s, crate::controller::heuristic(GNAWER, teachers));
    (fauna, world, flora, s, cap)
}

/// Raise the cap's induced defence through the plant layer's own bites (each that takes
/// anything moves it `defence_per_bite` of the way to 1) until a bite there yields under a
/// quarter of the give-up line: `(1 − d) · offer < give_up_fraction / 4`, the offer the
/// body's own gut makes of the undefended stock.
fn defend(fauna: &Fauna, flora: &mut Flora, s: u64, cap: Site) -> f64 {
    let a = animal(fauna, s);
    let phys = fauna.config.founder(GNAWER);
    let period = GNAWER.manifest().controller_period_s;
    let stock = flora.view().edible_foliage(flora.view().fungus_at(cap).unwrap());
    let full = super::forage::offer(&a, phys, Food::CapTissue, period, 1.0, stock);
    let line = 0.25 * fauna.config.teachers.give_up_fraction;
    assert!(full > 2.0 * fauna.config.teachers.give_up_fraction, "fixture: the undefended cap is rich ({full})");
    let tiny = 1e-6 * stock;
    let mut d = flora.view().fungus_at(cap).unwrap().defence;
    let mut n = 0;
    while (1.0 - d) * full >= line {
        flora.take_foliage_of(cap, FaceLayer::Fungus, tiny, &(i64::MIN..=i64::MAX)).expect("a bite of the cap");
        d = flora.view().fungus_at(cap).unwrap().defence;
        n += 1;
        assert!(n < 1_000_000, "the defence does not rise");
    }
    d
}

/// Steps `span` ticks; the tick of the first sample the give-up layer walked the body off.
fn first_leave(fauna: &mut Fauna, world: &World, flora: &mut Flora, s: u64, span: u64) -> Option<u64> {
    let mut first = None;
    for t in 0..span {
        fauna.step_with(world, flora, 1);
        if first.is_none() && fauna.steer_of(s) == Some(Steer::Leave) {
            first = Some(t + 1);
        }
    }
    first
}

#[test]
fn a_forager_leaves_a_cap_that_defends_itself_and_keeps_one_that_does_not() {
    let probe = |weight: f64, defended: bool| -> (Option<u64>, u64, FaunaConfig) {
        let cfg = config(weight);
        let (mut fauna, world, mut flora, s, cap) = beside_a_cap(cfg.clone());
        if defended {
            defend(&fauna, &mut flora, s, cap);
        }
        let period = GNAWER.manifest().cadence_ticks();
        for _ in 0..(3 * period) {
            fauna.step_with(&world, &mut flora, 1);
        }
        // The precondition: it tastes the cap as food worth stopping for, and holds still.
        let held = animal(&fauna, s).founder_state.held;
        assert_eq!(held.feed, 1.0, "weight {weight} defended {defended}: it feeds at the cap: {held:?}");
        assert_eq!(held.forward, cfg.teachers.forage_stay_forward, "and holds still on it");
        let tc = cfg.teachers;
        let span = ticks(tc.give_up_min_s) + ticks(8.0 * tc.give_up_window_s) + 4 * period;
        let left = first_leave(&mut fauna, &world, &mut flora, s, span).map(|t| t + 3 * period);
        assert_closes(&fauna, "after the stay");
        (left, fauna.forage_tally()[GNAWER.index()].give_ups, cfg)
    };

    let (left, give_ups, cfg) = probe(1.0, true);
    let left = left.expect("it gave the defended cap up");
    assert!(left >= ticks(cfg.teachers.give_up_min_s), "not before its least stay: tick {left}");
    assert!(give_ups >= 1);

    let (left, give_ups, _) = probe(1.0, false);
    assert_eq!(left, None, "the undefended cap is kept");
    assert_eq!(give_ups, 0);

    let (left, give_ups, _) = probe(0.0, true);
    assert_eq!(left, None, "weight 0: the stock-only offer keeps the defended cap");
    assert_eq!(give_ups, 0);
}
