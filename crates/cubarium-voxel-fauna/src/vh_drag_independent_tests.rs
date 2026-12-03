//! Independent checks of the 2026-10-26 kill-return requirement.
//! Inputs and expected outcomes come from the brief, using pre-existing arena helpers.

use super::*;
use cubarium_voxel_flora::{Carcass, Deposit, DepositKind, Taken};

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
        carcass_remains_fraction: 0.4,
        carcass_gone_fraction: 0.001,
        ..FloraConfig::default()
    });
    (w, f, flora, ids)
}

fn lay(flora: &mut Flora, at: Site, remaining: f64, original: f64) -> Carcass {
    assert!(flora.deposit(
        at,
        Deposit {
            kind: DepositKind::Carrion,
            organic: remaining,
            mineral: 0.75,
            energy: 37.0,
        }
    ));
    let record = Carcass {
        lineage: LS.index() as u8,
        heading_rad: 1.234,
        organic: original,
    };
    assert!(flora.lay_carcass(at, record));
    record
}

fn pool(flora: &Flora, at: Site) -> Taken {
    flora
        .view()
        .ground_at(at)
        .map_or(Taken::default(), |g| Taken {
            organic: g.carrion,
            mineral: g.carrion_mineral,
            energy: g.carrion_energy,
        })
}

fn judge(f: &mut Fauna, w: &World, flora: &Flora, killer: u64, at: Site) {
    let a = animal(f, killer);
    let own = a.pack.unwrap().pack;
    let den = f.pack(own).unwrap().den;
    let pk = f.config.founder(CH).pack.unwrap();
    let i = index(f, killer);
    let den_m = (
        (f64::from(den.x) + 0.5) * VOXEL_M,
        (f64::from(den.z) + 0.5) * VOXEL_M,
    );
    f.lane(|cx| judge_kill(cx, i, &w.view(), &flora.view(), &pk, own, den_m, at, true));
}

fn holders(f: &Fauna, ids: &[u64]) -> Vec<u64> {
    ids.iter()
        .copied()
        .filter(|&id| f.hound(id).is_some_and(|m| m.drag.is_some()))
        .collect()
}

fn hold(f: &mut Fauna, id: u64, at: Site, dragging: bool) {
    f.side_mut(|s| {
        s.hounds.insert(
            id,
            Hound {
                drag: Some(at),
                carcass: Some(at),
                drag_since: 7,
                dragging,
                ..Hound::default()
            },
        );
    });
}

fn carry(f: &mut Fauna, w: &World, flora: &mut Flora) {
    f.lane(|cx| drag_carcasses(cx, &w.view(), flora));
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
        let (w, mut f, mut flora, ids) = setup(3);
        // The original body is immovable, but only the remaining stock counts.
        let at = mouth_site(&f, &w, ids[0]);
        lay(&mut flora, at, remaining, 200.0);
        judge(&mut f, &w, &flora, ids[0], at);
        assert_eq!(
            holders(&f, &ids),
            if expected { vec![ids[0]] } else { vec![] },
            "remaining={remaining}; three bodies must not pool their strength"
        );
    }
}

#[test]
fn killer_precedes_the_lowest_eligible_packmate_at_the_carcass() {
    let (w, mut f, mut flora, ids) = setup(4);
    let at = mouth_site(&f, &w, ids[1]);
    lay(&mut flora, at, 12.0, 100.0);
    // A capable killer wins even though it has a higher id.
    judge(&mut f, &w, &flora, ids[3], at);
    assert_eq!(holders(&f, &ids), vec![ids[3]]);
    f.side_mut(|s| {
        for &id in &ids {
            s.hounds.remove(&id);
        }
    });
    animal_mut(&mut f, ids[3]).body = 2.0;
    // The lowest id has strength but is away; the next two are both at the body.
    place(&mut f, ids[0], 2.0, 2.0, EAST);
    judge(&mut f, &w, &flora, ids[3], at);
    assert_eq!(holders(&f, &ids), vec![ids[1]]);
}

#[test]
fn pups_and_unaffiliated_young_cannot_supply_the_fallback_dragger() {
    let (w, mut f, mut flora, ids) = setup(3);
    let at = mouth_site(&f, &w, ids[1]);
    lay(&mut flora, at, 12.0, 12.0);
    animal_mut(&mut f, ids[0]).body = 2.0;
    animal_mut(&mut f, ids[1]).pack.as_mut().unwrap().pup = true;
    animal_mut(&mut f, ids[2]).pack = None;
    animal_mut(&mut f, ids[2]).age_ticks = 1;
    judge(&mut f, &w, &flora, ids[0], at);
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
        let (w, mut f, mut flora, ids) = setup(1);
        std::sync::Arc::make_mut(&mut f.config).founders[CH.index()]
            .pack
            .as_mut()
            .unwrap()
            .drag_home_m = radius;
        // Put the killer at its kill, so distance from the hound is always zero.
        place(&mut f, ids[0], (f64::from(x) + 0.5) * VOXEL_M, 8.125, WEST);
        lay(&mut flora, site(x), 5.0, 5.0);
        judge(&mut f, &w, &flora, ids[0], site(x));
        assert_eq!(
            !holders(&f, &ids).is_empty(),
            expected,
            "x={x}, radius={radius}"
        );
        if !expected {
            let before = cubarium_voxel_flora::snapshot::encode(&flora);
            carry(&mut f, &w, &mut flora);
            assert_eq!(cubarium_voxel_flora::snapshot::encode(&flora), before);
        }
    }
}

#[test]
fn whole_pool_record_and_remains_move_without_consumption_and_keep_rotting() {
    for remaining in [3.0, 9.0] {
        for to in [site(10), site(50)] {
            let (mut w, _f, mut flora, _ids) = setup(1);
            let from = site(32);
            let record = lay(&mut flora, from, remaining, 12.0);
            let before = pool(&flora, from);
            let ledger = serde_json::to_value(flora.view().ledger).unwrap();
            let remains = record.remains(remaining, flora.config());
            assert!(flora.move_carcass(from, to));
            assert_eq!(pool(&flora, from), Taken::default());
            assert_eq!(pool(&flora, to), before);
            assert!(flora.view().ground_at(from).unwrap().carcass.is_none());
            assert_eq!(flora.view().ground_at(to).unwrap().carcass, Some(record));
            assert_eq!(
                record.remains(pool(&flora, to).organic, flora.config()),
                remains
            );
            assert_eq!(
                serde_json::to_value(flora.view().ledger).unwrap(),
                ledger,
                "moving creates no transfer or consumption"
            );
            flora.step_with(&mut w, 1);
            assert!(
                pool(&flora, to).organic < before.organic,
                "rot must still run at the destination"
            );
            assert_eq!(flora.view().ground_at(to).unwrap().carcass, Some(record));
        }
    }
}

#[test]
fn occupied_destinations_and_missing_sources_are_atomic_refusals() {
    for record_only in [false, true] {
        let (_w, _f, mut flora, _ids) = setup(1);
        let from = site(32);
        let to = site(31);
        lay(&mut flora, from, 6.0, 60.0);
        if record_only {
            assert!(flora.deposit(
                to,
                Deposit {
                    kind: DepositKind::Litter,
                    organic: 1.0,
                    mineral: 0.0,
                    energy: 0.0
                }
            ));
            assert!(flora.lay_carcass(
                to,
                Carcass {
                    lineage: LS.index() as u8,
                    heading_rad: 0.25,
                    organic: 4.0
                }
            ));
        } else {
            // Carrion alone, without a Carcass record, must also block a move.
            assert!(flora.deposit(
                to,
                Deposit {
                    kind: DepositKind::Carrion,
                    organic: 2.0,
                    mineral: 0.5,
                    energy: 9.0
                }
            ));
        }
        let before = cubarium_voxel_flora::snapshot::encode(&flora);
        assert!(!flora.move_carcass(from, to));
        assert!(!flora.move_carcass(from, from));
        assert!(
            !flora.move_carcass(to, site(90)),
            "a source needs both organic stock and a record"
        );
        assert!(!flora.move_carcass(site(90), site(91)));
        assert_eq!(cubarium_voxel_flora::snapshot::encode(&flora), before);
    }
}

#[test]
fn competing_holders_move_once_in_id_order_and_the_loser_releases() {
    let (w, mut f, mut flora, ids) = setup(2);
    let from = site(32);
    let record = lay(&mut flora, from, 6.0, 60.0);
    let parcel = pool(&flora, from);
    let flora_ledger = serde_json::to_value(flora.view().ledger).unwrap();
    let fauna_eaten = f.ledger.eaten_carrion_by_founder;
    // Insert the larger id first, so insertion order cannot decide the winner.
    for (id, to) in [(ids[1], site(33)), (ids[0], site(31))] {
        place(&mut f, id, (f64::from(to.x) + 0.5) * VOXEL_M, 8.125, WEST);
        hold(&mut f, id, from, true);
    }
    let own = animal(&f, ids[0]).pack.unwrap().pack;
    f.pack_mut(own).unwrap().feast = Some(from);
    carry(&mut f, &w, &mut flora);
    assert_eq!(pool(&flora, site(31)), parcel);
    assert_eq!(
        flora.view().ground_at(site(31)).unwrap().carcass,
        Some(record)
    );
    assert_eq!(pool(&flora, from), Taken::default());
    assert_eq!(pool(&flora, site(33)), Taken::default());
    assert_eq!(f.hound(ids[0]).unwrap().drag, Some(site(31)));
    assert_eq!(f.hound(ids[1]).unwrap().drag, None);
    assert!(!f.hound(ids[1]).unwrap().dragging);
    assert_eq!(f.pack(own).unwrap().feast, Some(site(31)));
    assert_eq!(f.ledger.hound_drag_m, VOXEL_M);
    assert_eq!(f.ledger.eaten_carrion_by_founder, fauna_eaten);
    assert_eq!(
        serde_json::to_value(flora.view().ledger).unwrap(),
        flora_ledger
    );
}

#[test]
fn healthy_dragging_scales_pace_and_defers_food_until_home() {
    let (w, mut f, mut flora, ids) = setup(1);
    let id = ids[0];
    let at = mouth_site(&f, &w, id);
    lay(&mut flora, at, 6.0, 60.0);
    hold(&mut f, id, at, false);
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
    assert_eq!(f.hound(id).unwrap().drag, Some(at));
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
    let (w, mut f, mut flora, ids) = setup(1);
    let at = site(32);
    lay(&mut flora, at, 6.0, 60.0);
    hold(&mut f, ids[0], at, true);
    flora.take_carrion(at, 100.0).unwrap();
    decide(&mut f, &w, &flora, ids[0]);
    assert_eq!(f.hound(ids[0]).unwrap().drag, None);
    assert!(!f.hound(ids[0]).unwrap().dragging);
}

#[test]
fn first_decision_recognising_a_kill_drags_before_eating() {
    let (w, mut f, mut flora, ids) = setup(1);
    let id = ids[0];
    let at = mouth_site(&f, &w, id);
    lay(&mut flora, at, 6.0, 60.0);
    let killed = 9001;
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
        p.carcasses[0] = (at.x, at.y, at.z);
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
        Some(at),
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
    hold(&mut f, ids[0], site(32), true);
    let loaded = Fauna::load(&f.save()).unwrap();
    let m = loaded.hound(ids[0]).unwrap();
    assert_eq!(m.drag, Some(site(32)));
    assert_eq!(m.drag_since, 7);
    assert!(!m.dragging);

    fn strip(v: &mut ciborium::Value) -> usize {
        match v {
            ciborium::Value::Map(fields) => {
                let n = fields.len();
                fields.retain(|(k, _)| !matches!(k, ciborium::Value::Text(s) if s == "drag" || s == "drag_since"));
                n - fields.len() + fields.iter_mut().map(|(_, v)| strip(v)).sum::<usize>()
            }
            ciborium::Value::Array(items) => items.iter_mut().map(strip).sum(),
            _ => 0,
        }
    }
    let mut old: ciborium::Value = cubarium_voxel::statecodec::decode(&f.save_core_only()).unwrap();
    assert_eq!(
        strip(&mut old),
        2,
        "fixture: only the new saved Hound fields were removed"
    );
    let old_bytes = cubarium_voxel::statecodec::encode(&old);
    let loaded = Fauna::load(&old_bytes).expect("a named save predating drag fields still loads");
    let m = loaded.hound(ids[0]).unwrap();
    assert_eq!(m.drag, None);
    assert_eq!(m.drag_since, 0);
    assert!(!m.dragging);
    assert_eq!(m.carcass, Some(site(32)), "unrelated old memory survives");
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
    lay(&mut flora_one, from, 6.0, 60.0);
    place(&mut one, ids[0], 6.125, 8.125, WEST);
    place(&mut one, ids[1], 11.125, 8.125, WEST);
    hold(&mut one, ids[0], from, false);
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
