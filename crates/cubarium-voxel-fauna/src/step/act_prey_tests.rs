//! **ACT-LANE: a hunter's capsule scan is made in the act's parallel pass** ([`super::PreyPlan`]).
//! The plan reads the others as the act began, so the world is not the serial scan's tick for
//! tick; what must hold is that the lane uses a plan only while its body is unchanged and its
//! prey is still there, that hunters and a catching glider still strike, that one prey is
//! killed once whoever struck it, and that the world does not depend on the thread count.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::PreyPlan;
use crate::step::predation_fixture::*;
use crate::{Activity, Departure, Fauna, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig};

thread_local! {
    /// Planned scans the lane used, and those it found stale, on this thread.
    static TURNS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

/// One lane turn with a prey plan: used (`true`) or stale.
pub(super) fn count(used: bool) {
    TURNS.with(|t| {
        let (a, b) = t.get();
        t.set(if used { (a + 1, b) } else { (a, b + 1) });
    });
}

fn turns() -> (u64, u64) {
    TURNS.with(|t| t.replace((0, 0)))
}

/// Two hungry lanternjaws side by side facing +x, one adult shredder (a prey one hit kills)
/// in both their capsules, at noon; their feed held on.
fn two_hunters_one_prey() -> (World, Flora, Fauna, [u64; 2], u64) {
    let world = at_hour(12.0, 3);
    let mut fauna = Fauna::new(hunting_config());
    fauna.set_births_enabled(false);
    let prey = introduce(&mut fauna, &world, Founder::Blind, StartingStores::FULL);
    place(&mut fauna, prey, STRIKER_X + IN_CAPSULE_M, LANE_Z, WEST);
    drive(&mut fauna, prey, 0.0, false);
    let mut hunters = [0; 2];
    for (k, dz) in [(0, -0.05), (1, 0.05)] {
        let lj = introduce(&mut fauna, &world, Founder::Lanternjaw, HUNTING);
        place(&mut fauna, lj, STRIKER_X, LANE_Z + dz, EAST);
        drive(&mut fauna, lj, 0.0, true).store(true, Ordering::Relaxed);
        hunters[k] = lj;
    }
    (world, Flora::new(FloraConfig::default()), fauna, hunters, prey)
}

/// **Both hunters strike the one prey from their planned scans, and it dies once.** The first
/// tick's strikes come from plans the lane used (no lane scan was needed); the prey is killed
/// by one hit and departs once, and the books close.
#[test]
fn two_hunters_strike_one_prey_from_planned_scans_and_it_dies_once() {
    let (world, mut flora, mut fauna, hunters, prey) = two_hunters_one_prey();
    turns();
    let mut struck_at = None;
    for t in 0..40 {
        fauna.step_with(&world, &mut flora, 2);
        let on: Vec<u64> = hunters.iter().filter_map(|&h| fauna.view().animal(h).and_then(|a| a.strike).map(|s| s.prey)).collect();
        if struck_at.is_none() && !on.is_empty() {
            struck_at = Some(t);
            assert!(on.iter().all(|&p| p == prey), "a strike on a body that is not the prey: {on:?}");
        }
        if fauna.view().animal(prey).is_none() {
            break;
        }
    }
    let (used, _) = turns();
    assert!(struck_at.is_some(), "no hunter struck");
    assert!(used >= 1, "the strike did not come from a planned scan");
    assert!(fauna.view().animal(prey).is_none(), "the prey was never killed");
    assert_eq!(fauna.ledger.departed_founder(Founder::Blind, Departure::Killed { by: Founder::Lanternjaw }), 1, "the prey departs once");
    assert_eq!(hits(&fauna), 1, "one hit kills it; a second hunter's lunge finds no body");
    assert_closes(&fauna, "two hunters, one prey");
}

/// **A plan is used only while its body is as planned and its prey is still in the roster.**
/// Its prey killed (gone from the roster) or its body changed since the plan: the lane scans
/// again (`None`). A plan that found nothing stands while its body does.
#[test]
fn a_prey_plan_stands_only_while_its_body_is_unchanged_and_its_prey_is_there() {
    let (_world, _flora, mut fauna, [lj, _], prey) = two_hunters_one_prey();
    fauna.lane(|cx| {
        let i = cx.animals.iter().position(|a| a.id == lj).unwrap();
        let me = cx.animals[i];
        let found = PreyPlan { me, prey: Some(prey) };
        let nothing = PreyPlan { me, prey: None };
        assert_eq!(found.fresh(cx, i), Some(Some(prey)), "unchanged: the planned prey");
        assert_eq!(nothing.fresh(cx, i), Some(None), "unchanged: the planned miss");
        // The body moved since the plan (another body's write, or its own).
        cx.animals[i].pose.x += 0.1;
        assert_eq!(found.fresh(cx, i), None, "a moved body scans again");
        assert_eq!(nothing.fresh(cx, i), None, "a moved body scans again");
        cx.animals[i] = me;
        // The prey left the roster before the hunter's turn (killed earlier in the lane).
        let j = cx.animals.iter().position(|a| a.id == prey).unwrap();
        cx.animals.remove(j);
        let i = cx.animals.iter().position(|a| a.id == lj).unwrap();
        assert_eq!(found.fresh(cx, i), None, "a prey that is gone is never struck from a plan");
        assert_eq!(nothing.fresh(cx, i), Some(None), "a miss does not depend on that prey");
    });
    turns();
}

/// A catching seedporter on its feet with a shredder in its capsule (`sp_shredder_tests`' scene
/// trimmed), two lanternjaws and a grazer between them, and a sleeping grazer out of reach.
fn mixed() -> (World, Flora, Fauna) {
    let world = at_hour(12.0, 861);
    let mut config = hunting_config();
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    let sp = &mut config.founders[Founder::Seedporter.index()];
    sp.active = Activity::Always;
    sp.catch_bellwings = true;
    sp.catch_gain_min = 0.0;
    sp.catch_ceiling_m = 0.15;
    let h = sp.hunter.as_mut().expect("the seedporter's opportunist table");
    h.strike_reach_length_fraction = 0.8;
    h.jaw_forward_length_fraction = 0.5;
    h.jaw_band_height_fraction = 4.0;
    h.windup_s = 0.1;
    h.lunge_s = 0.15;
    let mut fauna = Fauna::new(config);
    fauna.set_births_enabled(false);
    let s = introduce(&mut fauna, &world, Founder::Seedporter, StartingStores { body: 1.0, reserve: 0.0 });
    place(&mut fauna, s, 3.0, LANE_Z, EAST);
    animal_mut(&mut fauna, s).pose.y_m = SURFACE_M;
    animal_mut(&mut fauna, s).eating = true;
    drive(&mut fauna, s, 0.0, true);
    let phys = fauna.config.founder(Founder::Seedporter);
    let geometry = phys.body_at(animal(&fauna, s).body);
    let h = phys.hunter.unwrap();
    let ahead = (h.jaw_forward_length_fraction + 0.5 * h.strike_reach_length_fraction) * geometry.length_m;
    let share = 0.75 * fauna.config.founder(Founder::Blind).core.body_max.min(h.prey_max_ratio * animal(&fauna, s).body)
        / fauna.config.founder(Founder::Blind).core.body_max;
    let sh = introduce(&mut fauna, &world, Founder::Blind, StartingStores { body: share, reserve: HUNTING.reserve });
    place(&mut fauna, sh, 3.0 + ahead, LANE_Z, EAST);
    animal_mut(&mut fauna, sh).pose.y_m = SURFACE_M;
    drive(&mut fauna, sh, 0.0, false);
    let g = introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
    place(&mut fauna, g, 5.0 + IN_CAPSULE_M, LANE_Z + 1.0, WEST);
    drive(&mut fauna, g, 0.3, false);
    for dz in [0.9, 1.1] {
        let lj = introduce(&mut fauna, &world, Founder::Lanternjaw, HUNTING);
        place(&mut fauna, lj, 5.0, LANE_Z + dz, EAST);
        drive(&mut fauna, lj, 0.2, true);
    }
    (world, Flora::new(FloraConfig::default()), fauna)
}

/// **The world does not depend on the thread count**, with hunters' and a glider's scans
/// planned and used (the stale path is the case above's); and the glider's catch still lands.
#[test]
fn planned_scans_step_to_one_world_at_one_and_four_threads() {
    let run = |threads: usize| {
        let (world, mut flora, mut fauna) = mixed();
        turns();
        let mut saves = Vec::new();
        for _ in 0..50 {
            fauna.step_with(&world, &mut flora, threads);
            saves.push(fauna.save());
        }
        (saves, turns(), fauna.ledger.strikes_by_founder, fauna.ledger.hits_by_founder)
    };
    let (one, (used, stale), strikes, hits) = run(1);
    let (four, turns4, ..) = run(4);
    assert_eq!(one.len(), four.len());
    for (t, (a, b)) in one.iter().zip(&four).enumerate() {
        assert!(a == b, "tick {t}: the world at 4 threads is not the world at 1");
    }
    assert_eq!((used, stale), turns4, "the same plans were used at 1 and 4 threads");
    assert!(used > 0, "no planned scan was used (stale: {stale})");
    assert!(strikes[Founder::Seedporter.index()] > 0, "the glider's catch never struck");
    assert!(strikes[Founder::Lanternjaw.index()] > 0, "no lanternjaw struck");
    assert!(hits[Founder::Seedporter.index()] > 0, "the glider's catch never landed");
}
