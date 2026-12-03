//! Independent checks of the 2026-10-26 kill-return requirement.
//! Inputs and expected outcomes come from the brief, using pre-existing arena helpers.

use super::*;
use cubarium_voxel_flora::{Deposit, DepositKind, Taken};

fn site(x: u32) -> Site {
    Site {
        x,
        y: SURFACE_Y,
        z: D / 2,
    }
}

fn setup(n: usize) -> (World, Fauna, Flora, Vec<u64>) {
    let w = arena(7901);
    let mut cfg = config();
    let phys = &mut cfg.founders[CH.index()];
    phys.core.body_min = 1.0;
    phys.core.birth_body = 2.0;
    phys.core.birth_cost = 2.0;
    phys.core.body_max = 10.0;
    let pk = phys.pack.as_mut().unwrap();
    pk.drag_home_m = 4.0;
    pk.drag_max_body_ratio = 1.5;
    pk.drag_speed_fraction = 0.3;
    let mut f = Fauna::new(cfg);
    let ids = pack(&mut f, &w, n);
    for &id in &ids {
        animal_mut(&mut f, id).body = 10.0;
        animal_mut(&mut f, id).emergency = false;
        place(&mut f, id, 8.125, 8.125, WEST);
    }
    let flora = Flora::new(FloraConfig {
        initial_mineral: 0.0,
        carrion_decomposition: 0.2,
        ..FloraConfig::default()
    });
    (w, f, flora, ids)
}

/// REMAINS: a dead loftstrider lying on `at` alone, heading 1.234, that died holding `original`
/// organic units and holds `remaining` now: its remains id.
fn lay(f: &mut Fauna, at: Site, remaining: f64, original: f64) -> u64 {
    let c = f.lay_remains(at, LS, original, 1.234, VOXEL_M).expect("a body is laid");
    f.lane(|cx| {
        let r = crate::remains::find_mut(&mut cx.remains, c).expect("the record");
        crate::remains::take(r, original - remaining);
    });
    c
}

/// The record of dead body `c`.
fn record(f: &Fauna, c: u64) -> crate::Remains {
    f.view().remains.iter().find(|r| r.id == c).cloned().expect("the record")
}

fn judge(f: &mut Fauna, w: &World, killer: u64, c: u64) {
    let a = animal(f, killer);
    let own = a.pack.unwrap().pack;
    let den = f.pack(own).unwrap().den;
    let pk = f.config.founder(CH).pack.unwrap();
    let i = index(f, killer);
    let den_m = (
        (f64::from(den.x) + 0.5) * VOXEL_M,
        (f64::from(den.z) + 0.5) * VOXEL_M,
    );
    f.lane(|cx| judge_kill(cx, i, &w.view(), &pk, own, den_m, c, true));
}

fn holders(f: &Fauna, ids: &[u64]) -> Vec<u64> {
    ids.iter()
        .copied()
        .filter(|&id| f.hound(id).is_some_and(|m| m.drag.is_some()))
        .collect()
}

fn hold(f: &mut Fauna, id: u64, c: u64, dragging: bool) {
    f.side_mut(|s| {
        s.hounds.insert(
            id,
            Hound {
                drag: Some(c),
                carcass: Some(c),
                drag_since: 7,
                dragging,
                ..Hound::default()
            },
        );
    });
}

fn carry(f: &mut Fauna, w: &World) {
    f.lane(|cx| drag_carcasses(cx, &w.view()));
}

fn mouth_site(f: &Fauna, w: &World, id: u64) -> Site {
    let a = animal(f, id);
    let geometry = crate::body_of(&f.config, &a).unwrap();
    let (x, z) = crate::body::mouth_columns(&w.view(), &a.pose, &geometry)[0];
    Site {
        x: x.rem_euclid(i64::from(W)) as u32,
        y: SURFACE_Y,
        z,
    }
}

#[test]
fn size_limit_uses_remaining_matter_and_one_hounds_body() {
    for (remaining, expected) in [(15.0, true), (15.001, false), (8.0, true)] {
        let (w, mut f, _flora, ids) = setup(3);
        // The original body is immovable, but only the remaining stock counts.
        let at = mouth_site(&f, &w, ids[0]);
        let c = lay(&mut f, at, remaining, 200.0);
        judge(&mut f, &w, ids[0], c);
        assert_eq!(
            holders(&f, &ids),
            if expected { vec![ids[0]] } else { vec![] },
            "remaining={remaining}; three bodies must not pool their strength"
        );
    }
}

#[test]
fn killer_precedes_the_lowest_eligible_packmate_at_the_carcass() {
    let (w, mut f, _flora, ids) = setup(4);
    let at = mouth_site(&f, &w, ids[1]);
    let c = lay(&mut f, at, 12.0, 100.0);
    // A capable killer wins even though it has a higher id.
    judge(&mut f, &w, ids[3], c);
    assert_eq!(holders(&f, &ids), vec![ids[3]]);
    f.side_mut(|s| {
        for &id in &ids {
            s.hounds.remove(&id);
        }
    });
    animal_mut(&mut f, ids[3]).body = 2.0;
    // The lowest id has strength but is away; the next two are both at the body.
    place(&mut f, ids[0], 2.0, 2.0, EAST);
    judge(&mut f, &w, ids[3], c);
    assert_eq!(holders(&f, &ids), vec![ids[1]]);
}

#[test]
fn pups_and_unaffiliated_young_cannot_supply_the_fallback_dragger() {
    let (w, mut f, _flora, ids) = setup(3);
    let at = mouth_site(&f, &w, ids[1]);
    let c = lay(&mut f, at, 12.0, 12.0);
    animal_mut(&mut f, ids[0]).body = 2.0;
    animal_mut(&mut f, ids[1]).pack.as_mut().unwrap().pup = true;
    animal_mut(&mut f, ids[2]).pack = None;
    animal_mut(&mut f, ids[2]).age_ticks = 1;
    judge(&mut f, &w, ids[0], c);
    assert!(holders(&f, &ids).is_empty());
}

#[test]
fn home_radius_is_den_centred_inclusive_and_wraps() {
    // Den centre is x=1.125 m; all carcasses and the den share the same z.
    for (x, radius, expected) in [
        (20, 4.0, false),
        (21, 4.0, true),
        (127, 1.25, false),
        (126, 1.25, true),
    ] {
        let (w, mut f, _flora, ids) = setup(1);
        std::sync::Arc::make_mut(&mut f.config).founders[CH.index()]
            .pack
            .as_mut()
            .unwrap()
            .drag_home_m = radius;
        // Put the killer at its kill, so distance from the hound is always zero.
        place(&mut f, ids[0], (f64::from(x) + 0.5) * VOXEL_M, 8.125, WEST);
        let c = lay(&mut f, site(x), 5.0, 5.0);
        judge(&mut f, &w, ids[0], c);
        assert_eq!(
            !holders(&f, &ids).is_empty(),
            expected,
            "x={x}, radius={radius}"
        );
        if !expected {
            let before = record(&f, c);
            carry(&mut f, &w);
            assert_eq!(record(&f, c), before);
        }
    }
}

/// REMAINS (replaces the plant layer's pool move): a drag moves the record whole, what it
/// holds and held at death, its lineage, heading and rot, with no transfer booked on either
/// layer, and it keeps rotting where it lies now.
#[test]
fn whole_record_moves_without_consumption_and_keeps_rotting() {
    for remaining in [3.0, 9.0] {
        for to in [site(31), site(33)] {
            let (w, mut f, mut flora, ids) = setup(1);
            let from = site(32);
            let c = lay(&mut f, from, remaining, 12.0);
            let before = record(&f, c);
            let rc = f.config.remains;
            place(&mut f, ids[0], (f64::from(to.x) + 0.5) * VOXEL_M, 8.125, WEST);
            hold(&mut f, ids[0], c, true);
            let flora_ledger = serde_json::to_value(flora.view().ledger).unwrap();
            let books = (f.ledger.eaten_remains_organic, f.ledger.decomposed_organic_out, f.ledger.deposited_organic_out);
            carry(&mut f, &w);
            let moved = record(&f, c);
            assert_eq!(moved.site, to, "it lies on the dragger's face");
            assert_eq!((moved.held, moved.at_death, moved.lineage, moved.rot, moved.pose.heading_rad), (before.held, before.at_death, before.lineage, before.rot, before.pose.heading_rad));
            assert_eq!(moved.collapsed(&rc), before.collapsed(&rc), "it draws as it did");
            assert_eq!(serde_json::to_value(flora.view().ledger).unwrap(), flora_ledger, "moving books nothing on the plants");
            assert_eq!(books, (f.ledger.eaten_remains_organic, f.ledger.decomposed_organic_out, f.ledger.deposited_organic_out), "nor on the animals");
            f.lane(|cx| crate::remains::decay(cx, &mut flora, 2.0));
            assert!(record(&f, c).held.organic < before.held.organic, "rot still runs where it lies now");
            assert!(flora.view().ground_at(to).is_some_and(|g| g.mineral > 0.0), "and sheds there");
        }
    }
}

/// REMAINS (replaces the pool move's refusals): dead bodies never merge. A body dragged onto a
/// face holding carrion and another body leaves that carrion and that body as they were; a
/// drag of a body that is gone changes nothing.
#[test]
fn a_drag_onto_occupied_ground_merges_nothing_and_a_gone_body_moves_nothing() {
    let (w, mut f, mut flora, ids) = setup(1);
    let (from, to) = (site(32), site(31));
    let c = lay(&mut f, from, 6.0, 60.0);
    let other = lay(&mut f, to, 4.0, 4.0);
    assert!(flora.deposit(to, Deposit { kind: DepositKind::Carrion, organic: 2.0, mineral: 0.5, energy: 9.0 }));
    let ground = flora.view().ground_at(to).map(|g| (g.carrion, g.carrion_mineral, g.carrion_energy));
    let other_before = record(&f, other);
    place(&mut f, ids[0], (f64::from(to.x) + 0.5) * VOXEL_M, 8.125, WEST);
    hold(&mut f, ids[0], c, true);
    carry(&mut f, &w);
    assert_eq!(record(&f, c).site, to, "fixture: it was dragged there");
    assert_eq!(record(&f, other), other_before, "the other body is untouched");
    assert_eq!(flora.view().ground_at(to).map(|g| (g.carrion, g.carrion_mineral, g.carrion_energy)), ground, "the ground's carrion is untouched");
    assert_eq!(f.view().remains.len(), 2, "two bodies still");
    // A body that is gone: nothing moves, the holder keeps nothing to carry.
    let (w, mut f, _flora, ids) = setup(1);
    let c = lay(&mut f, from, 6.0, 60.0);
    f.lane(|cx| cx.remains.retain(|r| r.id != c));
    place(&mut f, ids[0], (f64::from(to.x) + 0.5) * VOXEL_M, 8.125, WEST);
    hold(&mut f, ids[0], c, true);
    let before = f.save();
    carry(&mut f, &w);
    assert!(f.view().remains.is_empty());
    assert!(f.save() == before, "a drag of a gone body changes nothing");
}

#[test]
fn competing_holders_move_once_in_id_order_and_the_loser_releases() {
    let (w, mut f, flora, ids) = setup(2);
    let from = site(32);
    let c = lay(&mut f, from, 6.0, 60.0);
    let parcel: Taken = record(&f, c).held;
    let flora_ledger = serde_json::to_value(flora.view().ledger).unwrap();
    let fauna_eaten = f.ledger.eaten_carrion_by_founder;
    // Insert the larger id first, so insertion order cannot decide the winner.
    for (id, to) in [(ids[1], site(33)), (ids[0], site(31))] {
        place(&mut f, id, (f64::from(to.x) + 0.5) * VOXEL_M, 8.125, WEST);
        hold(&mut f, id, c, true);
    }
    let own = animal(&f, ids[0]).pack.unwrap().pack;
    f.pack_mut(own).unwrap().feast = Some(c);
    carry(&mut f, &w);
    let moved = record(&f, c);
    assert_eq!(moved.site, site(31), "carried by the lower id");
    assert_eq!(moved.held, parcel);
    assert_eq!(f.view().remains.len(), 1);
    assert_eq!(f.hound(ids[0]).unwrap().drag, Some(c));
    assert_eq!(f.hound(ids[1]).unwrap().drag, None);
    assert!(!f.hound(ids[1]).unwrap().dragging);
    assert_eq!(f.pack(own).unwrap().feast, Some(c));
    assert_eq!(f.ledger.hound_drag_m, VOXEL_M);
    assert_eq!(f.ledger.eaten_carrion_by_founder, fauna_eaten);
    assert_eq!(
        serde_json::to_value(flora.view().ledger).unwrap(),
        flora_ledger
    );
}

#[test]
fn healthy_dragging_scales_pace_and_defers_food_until_home() {
    let (w, mut f, flora, ids) = setup(1);
    let id = ids[0];
    let at = mouth_site(&f, &w, id);
    let c = lay(&mut f, at, 6.0, 60.0);
    hold(&mut f, id, c, false);
    let slow = decide(&mut f, &w, &flora, id);
    assert!(slow.forward > 0.0);
    assert_eq!(slow.feed, 0.0, "a healthy holder must drag before eating");
    assert!(f.hound(id).unwrap().dragging);
    std::sync::Arc::make_mut(&mut f.config).founders[CH.index()]
        .pack
        .as_mut()
        .unwrap()
        .drag_speed_fraction = 1.0;
    let full = decide(&mut f, &w, &flora, id);
    assert!((slow.forward - 0.3 * full.forward).abs() < 1e-12);
    animal_mut(&mut f, id).emergency = true;
    let urgent = decide(&mut f, &w, &flora, id);
    assert!(
        urgent.feed > 0.0,
        "emergency permits eating before delivery"
    );
    assert!(!f.hound(id).unwrap().dragging);
    assert_eq!(f.hound(id).unwrap().drag, Some(c));
    animal_mut(&mut f, id).emergency = false;
    let own = animal(&f, id).pack.unwrap().pack;
    // Bring the den to the carcass, independently of the hound's own location.
    f.pack_mut(own).unwrap().den = at;
    let home = decide(&mut f, &w, &flora, id);
    assert_eq!(f.hound(id).unwrap().drag, None);
    assert!(home.feed > 0.0, "the delivered meal can now be eaten");
}

#[test]
fn vanished_carcass_cancels_dragging() {
    let (w, mut f, flora, ids) = setup(1);
    let at = site(32);
    let c = lay(&mut f, at, 6.0, 60.0);
    hold(&mut f, ids[0], c, true);
    f.lane(|cx| crate::remains::find_mut(&mut cx.remains, c).map(|r| crate::remains::take(r, 100.0))).unwrap();
    decide(&mut f, &w, &flora, ids[0]);
    assert_eq!(f.hound(ids[0]).unwrap().drag, None);
    assert!(!f.hound(ids[0]).unwrap().dragging);
}

#[test]
fn first_decision_recognising_a_kill_drags_before_eating() {
    let (w, mut f, flora, ids) = setup(1);
    let id = ids[0];
    let at = mouth_site(&f, &w, id);
    let c = lay(&mut f, at, 6.0, 60.0);
    // REMAINS: a kill's record keeps the dead animal's id, and a hound knows its kill by it.
    let killed = c;
    let focus = Track {
        known: true,
        id: killed,
        lineage: LS.index() as u8,
        x: (f64::from(at.x) + 0.5) * VOXEL_M,
        z: (f64::from(at.z) + 0.5) * VOXEL_M,
        tick: f.tick,
        ..Track::default()
    };
    f.side_mut(|s| {
        let mut p = Percept {
            tick: 0,
            focus,
            n_carcasses: 1,
            ..Percept::default()
        };
        p.carcasses[0] = c;
        s.percepts.insert(id, p);
        s.hounds.insert(
            id,
            Hound {
                target: Some(killed),
                committed: true,
                ..Hound::default()
            },
        );
    });
    let act = decide(&mut f, &w, &flora, id);
    assert_eq!(
        f.hound(id).unwrap().drag,
        Some(c),
        "fixture: the kill was recognised and judged movable"
    );
    assert_eq!(
        act.feed, 0.0,
        "the decision recognising the kill must not eat at the kill site"
    );
}

#[test]
fn named_save_keeps_drag_and_old_save_without_fields_loads_idle() {
    let (_w, mut f, _flora, ids) = setup(1);
    hold(&mut f, ids[0], 32, true);
    let loaded = Fauna::load(&f.save()).unwrap();
    let m = loaded.hound(ids[0]).unwrap();
    assert_eq!(m.drag, Some(32));
    assert_eq!(m.drag_since, 7);
    assert!(m.dragging, "REMAINS-FIX: the carry decision is saved, so a load carries on");

    fn strip(v: &mut ciborium::Value) -> usize {
        match v {
            ciborium::Value::Map(fields) => {
                let n = fields.len();
                fields.retain(|(k, _)| !matches!(k, ciborium::Value::Text(s) if s == "drag_id" || s == "drag_since" || s == "dragging"));
                n - fields.len() + fields.iter_mut().map(|(_, v)| strip(v)).sum::<usize>()
            }
            ciborium::Value::Array(items) => items.iter_mut().map(strip).sum(),
            _ => 0,
        }
    }
    let mut old: ciborium::Value = cubarium_voxel::statecodec::decode(&f.save_core_only()).unwrap();
    assert_eq!(
        strip(&mut old),
        3,
        "fixture: only the new saved Hound fields were removed"
    );
    let old_bytes = cubarium_voxel::statecodec::encode(&old);
    let loaded = Fauna::load(&old_bytes).expect("a named save predating drag fields still loads");
    let m = loaded.hound(ids[0]).unwrap();
    assert_eq!(m.drag, None);
    assert_eq!(m.drag_since, 0);
    assert!(!m.dragging);
    assert_eq!(m.carcass, Some(32), "unrelated old memory survives");
}

/// REMAINS-FIX: a hound's whole memory comes back from a save, its carry decision and its
/// carrion trail's clock included, so a load between two decisions steps as the running world.
#[test]
fn a_saved_hound_keeps_its_carry_decision_and_its_trail() {
    let (_w, mut f, _flora, ids) = setup(1);
    hold(&mut f, ids[0], 32, true);
    f.side_mut(|s| s.hounds.get_mut(&ids[0]).unwrap().trail = [5, 9]);
    let loaded = Fauna::load(&f.save()).unwrap();
    assert_eq!(loaded.hound(ids[0]), f.hound(ids[0]));
    assert_eq!(loaded.hound(ids[0]).unwrap().trail, [5, 9]);
}

#[test]
fn ecs_delivery_has_identical_state_at_one_and_four_threads() {
    let (w, mut one, mut flora_one, ids) = setup(2);
    std::sync::Arc::make_mut(&mut one.config).founders[CH.index()]
        .pack
        .as_mut()
        .unwrap()
        .drag_home_m = 4.75;
    let from = site(24); // 5 m from the den, one voxel beyond the delivery radius.
    let c = lay(&mut one, from, 6.0, 60.0);
    place(&mut one, ids[0], 6.125, 8.125, WEST);
    place(&mut one, ids[1], 11.125, 8.125, WEST);
    hold(&mut one, ids[0], c, false);
    let mut four = Fauna::load(&one.save()).unwrap();
    let mut flora_four =
        cubarium_voxel_flora::snapshot::decode(&cubarium_voxel_flora::snapshot::encode(&flora_one))
            .unwrap();
    // Both arms start from the same serialized state, including reset session caches.
    one = Fauna::load(&one.save()).unwrap();
    flora_one =
        cubarium_voxel_flora::snapshot::decode(&cubarium_voxel_flora::snapshot::encode(&flora_one))
            .unwrap();
    // Controllers are session state: reinstall the fixture's heuristic after loading.
    for arm in [&mut one, &mut four] {
        let teachers = arm.config.teachers;
        for &id in &ids {
            arm.controllers
                .set(id, crate::controller::heuristic(CH, teachers));
            assert!(arm.has_controller(id));
        }
    }
    let eaten_before = one.ledger.eaten_carrion_by_founder[CH.index()];
    for tick in 0..96 {
        one.step_with(&w, &mut flora_one, 1);
        four.step_with(&w, &mut flora_four, 4);
        assert_eq!(one.save(), four.save(), "fauna differs at tick {tick}");
        assert_eq!(
            cubarium_voxel_flora::snapshot::encode(&flora_one),
            cubarium_voxel_flora::snapshot::encode(&flora_four),
            "flora differs at tick {tick}"
        );
        if one.ledger.hound_drags_home > 0 {
            assert!(
                one.ledger.hound_drag_m > 0.0,
                "exercise the act-stage transfer"
            );
            return;
        }
        assert_eq!(
            one.ledger.eaten_carrion_by_founder[CH.index()],
            eaten_before,
            "no meal before delivery"
        );
    }
    let a = animal(&one, ids[0]);
    let manifest = one.config.manifest(CH);
    panic!(
        "the nearby movable carcass was not delivered in 96 ticks: pose={:?}, site={:?}, memory={:?}, dragged_m={}, pace={}, decision_period_s={}",
        a.pose,
        a.site,
        one.hound(ids[0]),
        one.ledger.hound_drag_m,
        manifest.cruise_m_per_s,
        manifest.controller_period_s
    );
}
