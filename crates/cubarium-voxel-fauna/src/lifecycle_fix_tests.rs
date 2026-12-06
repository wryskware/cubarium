//! ASTRA-FIX-2: Astra's Phase C review D2 (a lift keeps the body's side state) and D3 (raw
//! insertion keeps the id allocator), `design/7_Research/astra-fauna-ecs-phase-c-review-2026-10-20.md`.
//!
//! Oracles are the stated rules, not today's output:
//! - D2: a lift → restore, a lift → set-down and a lift → restore of a copy (then save → load)
//!   give the body and its rider back at their ids with every saved side kind and every
//!   session kind that holds no place as they were lifted; only the place-bound session kinds
//!   (`edit::forget_body`'s list, the `Lifted` note) are dropped;
//! - D3: a raw body at or above the next id moves the allocator past it (`births − introduced
//!   == born` holds), the layer saves and loads, and the next introduction takes a fresh,
//!   rising id; a lifted body with an id below newer births comes back at its own id.
//!
//! The fixture plain, explicit values carrying each body's id.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::side::{LiveSide, Sides};
use crate::{Attachment, Fauna, FaunaConfig, Founder, Spot, StartingStores};
use cubarium_voxel_flora::Site;
use fixture::*;
use serde::de::DeserializeOwned;

fn json<T: DeserializeOwned>(v: serde_json::Value) -> T {
    serde_json::from_value(v).expect("fixture: the value reads")
}

/// The eight saved kinds, three session kinds that hold no place and three that do, for `id`
/// (each value carries `id`).
fn seed(t: &mut LiveSide<'_>, id: u64) {
    t.percepts.insert(id, crate::Percept { tick: id, ..Default::default() });
    t.rest_asks.insert(id, crate::RestAsk::Stay);
    t.tree_checks.insert(id, crate::treecheck::TreeChecks::default());
    t.place_memory.insert(
        id,
        json(serde_json::json!({ "homes": [{ "point": { "x": 1.0, "y_m": 0.0, "z": id as f64 }, "visited": id }, null, null, null] })),
    );
    t.brain_bouts.insert(id, 1000 + id);
    t.heard.insert(id, crate::calls::Heard { records: vec![crate::calls::CallRecord { kind: 1, tick: id, ..Default::default() }] });
    t.hounds.insert(id, crate::Hound { target: Some(id + 7), since_tick: id, ..Default::default() });
    t.groom_contacts.insert(id, json(serde_json::json!({ "rider": id, "host": id + 1, "ticks": 3 })));
    // Session, no place: kept by a lift.
    t.call_answer.insert(id, 2);
    t.mother_seen.insert(id, crate::Track { id, ..Default::default() });
    t.host_quests.insert(id, id + 3);
    // Session, of the place it stood at: dropped by a lift.
    t.steer.insert(id, crate::Steer::Flee);
    t.walk_targets.insert(id, (id, 2, 3));
    t.pressed.insert(id, id + 1);
}

/// `s` as a lift gives it back: the place-bound session kinds (the `Lifted` note's list) gone.
fn lifted_form(mut s: Sides) -> Sides {
    s.steer = None;
    s.walk_targets = None;
    s.walk_pending = None;
    s.pressed = None;
    s.walk_shun = None;
    s.route_flee = None;
    s.forage = None;
    s.rove = None;
    s.trapped = None;
    s.drop_plans = None;
    s.wading = None;
    s.flushes = None;
    s.nest_trips = None;
    s.hunt_paths = None;
    s.ambush_memo = None;
    s.place_cache = None;
    s
}

fn dbg<T: std::fmt::Debug>(v: &T) -> String {
    format!("{v:?}")
}

/// A host with a rider and a bystander, each with seeded side state; their ids.
fn scene() -> (cubarium_voxel::World, Fauna, u64, u64, u64) {
    let w = clock_off(1);
    let mut f = Fauna::new(FaunaConfig::default());
    let host = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    let rider = introduce(&mut f, &w, Founder::Blind, StartingStores::FULL);
    let other = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    f.body_mut(rider).attached = Some(Attachment { host });
    for id in [host, rider, other] {
        f.side_mut(|t| seed(t, id));
    }
    (w, f, host, rider, other)
}

fn sides(f: &Fauna, id: u64) -> String {
    dbg(&f.side().sides_of(id))
}

/// **D2: a lift and its three returns keep the body's and its rider's side state** (every
/// saved kind, the session kinds that hold no place), at their ids, and leave the bystander's
/// alone. Without the fix the six saved kinds besides percepts and place memory, and every
/// session kind, came back absent.
#[test]
fn a_lift_and_its_returns_keep_the_side_state() {
    let (w, mut f, host, rider, other) = scene();
    let want: Vec<(u64, String)> = [host, rider].iter().map(|&id| (id, dbg(&lifted_form(f.side().sides_of(id))))).collect();
    let bystander = sides(&f, other);
    let check = |f: &mut Fauna, how: &str| {
        for (id, s) in &want {
            assert_eq!(&sides(f, *id), s, "{how}: body {id}'s side state");
        }
        assert_eq!(sides(f, other), bystander, "{how}: the bystander's side state");
        assert!(f.sides_agree(), "{how}: components and projection agree");
        assert!(f.bodies_agree(), "{how}: bodies agree");
        let ids: Vec<u64> = f.view().animals.iter().map(|a| a.id).collect();
        assert_eq!(ids, vec![host, rider, other], "{how}: the ids kept");
        assert_eq!(f.view().animal(rider).unwrap().attached, Some(Attachment { host }), "{how}: the rider still rides");
    };

    // Lift, then restore at once.
    let lifted = f.lift_body(host).unwrap();
    assert!(f.side().sides_of(host).percepts.is_none() && f.side().sides_of(rider).brain_bouts.is_none(), "held: no side state in the layer");
    assert_eq!(f.restore(lifted), host);
    check(&mut f, "restore");

    // Lift, then set down two metres east.
    let lifted = f.lift_body(host).unwrap();
    let at = lifted.from_site();
    let spot = Spot::Face(Site { x: at.x + 8, ..at });
    assert_eq!(f.set_down_body(&w, lifted, spot).map_err(|e| e.1).unwrap(), host);
    check(&mut f, "set down");

    // Lift, a copy restored into a clone (a save while held), saved and loaded.
    let lifted = f.lift_body(host).unwrap();
    let mut copy = f.clone();
    copy.restore_copy(&lifted);
    check(&mut copy, "restore copy");
    // LOAD-EQUAL: the kinds a lift drops (they hold a place) are saved kinds now too, so the
    // load keeps what the restored copy holds, kind by kind.
    let saved: Vec<(u64, String)> = [host, rider].iter().map(|&id| (id, dbg(&copy.side().saved_of(id)))).collect();
    let loaded = Fauna::load(&copy.save()).expect("the copy's save loads");
    for (id, s) in &saved {
        assert_eq!(&dbg(&loaded.side().saved_of(*id)), s, "restore copy → load: body {id}'s saved kinds");
    }
    f.restore(lifted);
    check(&mut f, "restore after the copy");
}

// ------------------------------------------------------------------ D3

fn ids(f: &Fauna) -> Vec<u64> {
    f.view().animals.iter().map(|a| a.id).collect()
}

/// **D3: a raw body at the next id, and one past a gap, move the allocator**: the books hold,
/// the save loads, and the next introduction takes a fresh id above them. Without the fix the
/// save was refused (an id not below `births`) and the next introduction took the raw body's id.
#[test]
fn a_raw_body_at_or_above_the_next_id_moves_the_allocator() {
    let w = clock_off(1);
    let mut f = Fauna::new(FaunaConfig::default());
    let first = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    let tpl = animal(&f, first);
    let n = f.ledger.births;
    let organic_in = f.ledger.introduced_organic_in;
    let mut a = tpl;
    a.id = n;
    f.insert_body(a);
    assert_eq!(f.ledger.births, n + 1, "the allocator is past the raw body");
    let mut b = tpl;
    b.id = n + 5;
    f.insert_body(b);
    assert_eq!(f.ledger.births, n + 6, "and past one beyond a gap");
    assert_eq!(f.ledger.births - f.ledger.introduced, f.ledger.born, "births − introduced == born");
    let added = 2.0 * tpl.stored_organic();
    assert!((f.ledger.introduced_organic_in - organic_in - added).abs() <= 1e-9 * added, "the raw bodies' stores booked introduced");
    Fauna::load(&f.save()).expect("the save with raw bodies loads");
    let next = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    assert_eq!(next, n + 6, "the next introduction takes the next fresh id");
    assert_eq!(ids(&f), vec![first, n, n + 5, n + 6], "unique rising ids");
    Fauna::load(&f.save()).expect("the save after the next introduction loads");
}

/// **D3: a lifted body below newer births comes back at its own id** (trusted re-entry, not a
/// new placement): no new id taken, the allocator unmoved, the save loads.
#[test]
fn a_lifted_body_below_newer_births_keeps_its_id() {
    let w = clock_off(1);
    let mut f = Fauna::new(FaunaConfig::default());
    let low = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    let lifted = f.lift_body(low).unwrap();
    let b = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    let c = introduce(&mut f, &w, Founder::Blind, StartingStores::FULL);
    let births = f.ledger.births;
    assert_eq!(f.restore(lifted), low);
    assert_eq!(ids(&f), vec![low, b, c]);
    assert_eq!(f.ledger.births, births, "a re-entry takes no id");
    Fauna::load(&f.save()).expect("the save loads");
    let d = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    assert_eq!(ids(&f), vec![low, b, c, d]);
}

/// **D3: the last id is refused**: the allocator has no id past it.
#[test]
#[should_panic(expected = "no next id")]
fn a_raw_body_at_the_last_id_is_refused() {
    let w = clock_off(1);
    let mut f = Fauna::new(FaunaConfig::default());
    let first = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    let mut a = animal(&f, first);
    a.id = u64::MAX;
    f.insert_body(a);
}
