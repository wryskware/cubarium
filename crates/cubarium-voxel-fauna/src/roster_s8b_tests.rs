//! ECS-C-TESTS-4: independent tests for ECS-S8b ROSTER-RO + CORE-SPLIT (d81abcbc).
//!
//! Oracles are the rules in S8b's messages, the plan's §1/§2/§5 and Astra's ECS review
//! (Phase C §3), and hand-worked cases; never the current output:
//! - the frozen view (`live::Roster`) is rebuilt only at sync points: inside a tick a lane's
//!   write is in the components and not in the roster (nor in what a per-body pass reads of the
//!   other bodies) until a frozen point; at the end of a tick it equals the components;
//! - the config is read only in the tick: between ticks `Fauna::config_mut` copies on write, so
//!   a clone sharing the old config keeps it;
//! - the books (`live::Books`) and the config have no `DerefMut`: a holder of the core shared (a
//!   per-body pass, the frozen view) cannot write them. Enforced by the compiler, so the test is
//!   a compile-time assertion here (the `live` module and the core's fields are crate-private, so
//!   an external `compile_fail` doctest would fail on privacy, not on the rule);
//! - `body_mut` writes back on drop and panics on a missing id; `try_body_mut` is `None`;
//!   `insert_body` with an id below the newest keeps it;
//! - lift then set-down / restore / restore_copy keep the id (below the newest), give the body an
//!   entity with its percept and place memory, and run the pack's succession after the bodies
//!   are back;
//! - side entries for an id with no entity survive an edit and only the barrier prunes them;
//! - a sync point that would despawn a body still set aside panics in a debug build;
//! - no tick-stage ordering change: 1 and 4 threads are equal, and save → load → step equals
//!   step, on a small world with births, deaths and a hunt (the colonist case is the sim crate's
//!   `ecs_s8b_busy_world`).

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::ecs::IdIndex;
use crate::edit::Spot;
use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use fixture::*;

const VH: Founder = Founder::Chorister;

fn has_entity(f: &Fauna, id: u64) -> bool {
    f.ecs().resource::<IdIndex>().get(id).is_some()
}

fn ids_of(f: &Fauna) -> Vec<u64> {
    f.animals().iter().map(|a| a.id).collect()
}

/// Body `id`'s component as it stands (not the roster's row).
fn component(f: &Fauna, id: u64) -> crate::Animal {
    let e = f.ecs().resource::<IdIndex>().get(id).expect("an entity");
    f.ecs().get::<crate::ecs::Body>(e).expect("a body component").0
}

/// Three resting bodies on the plain (ids rising), their entities made.
fn three_bodies() -> (World, Fauna, Vec<u64>) {
    let w = clock_off(3);
    let mut f = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for (k, founder) in [Founder::Browser, Founder::Loftstrider, Founder::Browser].into_iter().enumerate() {
        let id = introduce(&mut f, &w, founder, StartingStores::FULL);
        place(&mut f, id, 2.0 + 4.0 * k as f64, LANE_Z, EAST);
        ids.push(id);
    }
    f.settle();
    (w, f, ids)
}

// ------------------------------------------------------------------ the frozen view

/// **A lane's body write is in the components, not in the frozen view, until a frozen point**
/// (ROSTER-RO: only the sync rebuilds the roster). In one stage (no barrier): a lane moves the
/// lowest body 1 m east; the roster still has it where it was; a per-body pass after the lane
/// reads the other bodies from the frozen view, so every body sees the old place for it, while
/// the moved body's own pass holds its component (the new place); `to_frozen` then shows it.
/// A roster rebuilt when a lane closes (or a per-body pass reading the live components of other
/// bodies) shows the new place too early. At 1 and 4 threads.
#[test]
fn a_lanes_write_reaches_the_frozen_view_only_at_a_frozen_point() {
    for threads in [1, 4] {
        let (_w, mut f, ids) = three_bodies();
        let x0 = animal(&f, ids[0]).pose.x;
        f.with_bodies(|core, bodies| {
            bodies.lane(core, |cx| {
                let k = cx.animals.index_of(ids[0]).expect("the body");
                cx.animals[k].pose.x = x0 + 1.0;
            });
            assert_eq!(bodies.roster()[0].pose.x, x0, "the roster before a frozen point ({threads} threads)");
            let seen = bodies.each_body(&*core, threads, |fz, a, out| {
                out.push((fz.animal_by_id(ids[0]).expect("frozen row").pose.x, a.pose.x));
            });
            assert_eq!(seen.len(), 3, "every listed body ran");
            for (id, (other, own)) in seen {
                assert_eq!(other, x0, "body {id} read the moved body from the frozen view ({threads} threads)");
                if id == ids[0] {
                    assert_eq!(own, x0 + 1.0, "the moved body's own pass holds its component");
                }
            }
            bodies.to_frozen(core);
            assert_eq!(bodies.roster()[0].pose.x, x0 + 1.0, "a frozen point gathers the write");
        });
        assert!(f.bodies_agree(), "after the stage the roster is the components");
    }
}

// ------------------------------------------------------------------ CORE-SPLIT

/// `<T as AmbiguousIfDerefMut<_>>` names one impl when `T` has no `DerefMut` and two (an
/// inference error, so this test module does not compile) when it has one.
trait AmbiguousIfDerefMut<A> {
    fn checked() {}
}
impl<T: ?Sized> AmbiguousIfDerefMut<()> for T {}
#[allow(dead_code)]
struct HasDerefMut;
impl<T: ?Sized + std::ops::DerefMut> AmbiguousIfDerefMut<HasDerefMut> for T {}

/// Compiles only when the value's type has no `DerefMut`.
fn no_deref_mut<T: ?Sized + AmbiguousIfDerefMut<A>, A>(_: &T) {
    <T as AmbiguousIfDerefMut<A>>::checked();
}

/// **The config and the books cannot be written through a shared hold of the core**
/// (CORE-SPLIT, enforced by type): the config field, the ledger and the three tallies have no
/// `DerefMut`, so a per-body pass (which holds the core and the frozen view shared) has no way
/// to a `&mut` of them; it claims. A compile-time check: giving `Books` or the config's holder a
/// `DerefMut` (or an `Arc` swapped for a `Box`) makes this module fail to build.
#[test]
fn the_config_and_the_books_have_no_deref_mut() {
    let f = Fauna::new(FaunaConfig::default());
    let core = f.core();
    no_deref_mut(&core.config);
    no_deref_mut(&core.ledger);
    no_deref_mut(&core.born_by_founder);
    no_deref_mut(&core.lay_refusals_by_founder);
    no_deref_mut(&core.census_readout);
}

/// **`config_mut` between ticks copies on write**: a clone made before the write shares the
/// old config and keeps it; a write on the clone leaves the original's; each layer then reads
/// its own value. Hand-worked: drown time d; original +3, clone +7.
#[test]
fn config_mut_copies_on_write_so_a_clone_keeps_its_config() {
    let (_w, mut f, _) = three_bodies();
    let b = Founder::Browser.index();
    let d = f.config().founders[b].drown_after_s;
    let mut g = f.clone();
    g.config_mut().founders[b].drown_after_s = d + 7.0;
    assert_eq!(f.config().founders[b].drown_after_s, d, "the original keeps its config after the clone's write");
    assert_eq!(g.config().founders[b].drown_after_s, d + 7.0, "the clone reads its write");
    f.config_mut().founders[b].drown_after_s = d + 3.0;
    assert_eq!(f.config().founders[b].drown_after_s, d + 3.0);
    assert_eq!(g.config().founders[b].drown_after_s, d + 7.0, "the clone keeps its config after the original's write");
    let h = g.clone();
    g.config_mut().founders[b].drown_after_s = d;
    assert_eq!(h.config().founders[b].drown_after_s, d + 7.0, "a clone of the clone keeps the value it was made with");
}

// ------------------------------------------------------------------ the owner's body edits

/// **`body_mut` writes the body back when the guard drops**, to its component and its roster
/// row together (between ticks no sync is owed), and the other bodies are untouched.
#[test]
fn body_mut_writes_the_component_and_the_row_when_it_drops() {
    let (_w, mut f, ids) = three_bodies();
    let (x0, other) = (animal(&f, ids[1]).pose.x, animal(&f, ids[2]));
    {
        let mut b = f.body_mut(ids[1]);
        b.pose.x = x0 + 0.5;
        b.age_ticks += 9;
    }
    assert_eq!(animal(&f, ids[1]).pose.x, x0 + 0.5, "the roster row");
    assert_eq!(component(&f, ids[1]).pose.x, x0 + 0.5, "the component");
    assert_eq!(component(&f, ids[1]).age_ticks, animal(&f, ids[1]).age_ticks);
    assert!(f.bodies_agree());
    assert_eq!(animal(&f, ids[2]), other, "another body is untouched");
}

/// **`body_mut` on a missing id panics** (an edit of a body that is not there is the caller's
/// mistake), naming the id.
#[test]
#[should_panic(expected = "no body 424242 to write")]
fn body_mut_on_a_missing_id_panics() {
    let (_w, mut f, _) = three_bodies();
    let _ = f.body_mut(424_242);
}

/// **`try_body_mut` on a missing id is `None`** and changes nothing; on a present one it is the
/// body.
#[test]
fn try_body_mut_on_a_missing_id_is_none_and_changes_nothing() {
    let (_w, mut f, ids) = three_bodies();
    let before = f.save();
    assert!(f.try_body_mut(424_242).is_none());
    assert_eq!(f.save(), before, "nothing changed");
    assert_eq!(f.try_body_mut(ids[0]).map(|b| b.id), Some(ids[0]));
}

/// **`insert_body` with an id below the newest keeps that id**: the middle body removed, then
/// its copy inserted back: the roster is the three ids in order, the inserted body has an
/// entity holding it, and the layer steps (a lane would refuse a body below the last id; the
/// owner's placement re-enters it at its id).
#[test]
fn insert_body_below_the_newest_keeps_its_id() {
    let (w, mut f, ids) = three_bodies();
    let copy = animal(&f, ids[1]);
    f.remove_body(ids[1]).expect("removed");
    assert_eq!(ids_of(&f), vec![ids[0], ids[2]]);
    f.insert_body(copy);
    assert_eq!(ids_of(&f), ids, "the body back at its own id, in id order");
    assert!(has_entity(&f, ids[1]), "with an entity");
    assert_eq!(component(&f, ids[1]), copy, "holding it");
    assert!(f.bodies_agree());
    let mut flora = Flora::new(FloraConfig::default());
    f.step_with(&w, &mut flora, 1);
    assert!(f.view().animal(ids[1]).is_some(), "the layer steps with it");
}

// ------------------------------------------------------------------ lift and set down

/// A pack of two (the breeder `x` and `pup`, made a pup by hand) and a browser placed after
/// them, stepped three ticks; `x` given a place memory and a percept by hand (distinct values).
fn pack_scene() -> (World, Fauna, u64, u64, u64, u64) {
    let w = clock_off(9);
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let p = f.found_pack_sized(&w, Site { x: 10, y: SURFACE_Y, z: 6 }, VH, HUNTING, 0.0, 2).expect("a pack");
    let x = f.pack(p).and_then(|r| r.breeder).expect("a breeder");
    let pup = f.animals().iter().find(|a| a.founder == Some(VH) && a.id != x).expect("a second member").id;
    {
        let mut b = f.body_mut(pup);
        let mut m = b.pack.expect("a member");
        m.pup = true;
        b.pack = Some(m);
    }
    let newest = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    place(&mut f, newest, 9.0, LANE_Z, EAST);
    f.settle();
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..3 {
        f.step_with(&w, &mut flora, 1);
    }
    let home = serde_json::json!({ "point": { "x": 1.5, "y_m": 0.0, "z": 2.0 }, "visited": 1 });
    let memory: crate::places::Memory = serde_json::from_value(serde_json::json!({ "homes": [home, null, null, null] })).expect("a place memory");
    f.side_mut(|s| {
        s.place_memory.insert(x, memory);
        s.percepts.insert(x, crate::Percept { tick: 4242, n_carcasses: 1, ..Default::default() });
    });
    f.settle();
    assert!(x < newest, "fixture: the lifted body is below the newest id");
    assert!(f.side().percepts.contains_key(&x), "fixture: it holds a percept");
    (w, f, p, x, pup, newest)
}

/// What a re-entered body must hold: its id in the roster (in id order), an entity, the
/// components the roster, its percept and place memory as they were lifted (in the projection
/// and, as the components equal it, its `Sides`), and the pack's breeder again (the succession
/// ran after it was back: with only a pup left the lift left the pack without a breeder).
fn assert_back(f: &mut Fauna, x: u64, p: u64, percept: &str, memory: &str, what: &str) {
    let ids = ids_of(f);
    assert!(ids.contains(&x), "{what}: the body is back");
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "{what}: the roster in id order: {ids:?}");
    assert!(has_entity(f, x), "{what}: the body has an entity");
    assert!(f.bodies_agree() && f.sides_agree(), "{what}: the components are the roster and its side state");
    assert_eq!(format!("{:?}", f.side().percepts.get(&x)), percept, "{what}: its percept");
    assert_eq!(format!("{:?}", f.side().place_memory.get(&x)), memory, "{what}: its place memory");
    assert_eq!(f.pack(p).and_then(|r| r.breeder), Some(x), "{what}: the succession ran with the body back");
}

/// **Lift then set down, restore, or restore a copy into a clone: the body keeps its id (below
/// the newest), gets an entity with its percept and place memory, and the pack's succession runs
/// after it is back.** Hand-worked: a pack of a breeder and a pup; lifting the breeder leaves
/// only the pup, which cannot breed, so the pack has no breeder (and keeps its record, as a
/// member is left); with the breeder back the oldest adult is the breeder again. A succession
/// run before the bodies re-enter (or not at all) leaves it without one; a re-entry by a lane
/// would refuse an id below the newest or give a new one.
#[test]
fn lift_then_set_down_restore_or_restore_copy_keeps_the_id_records_and_runs_succession() {
    for how in ["set down", "restore", "restore copy"] {
        let (w, mut f, p, x, _pup, newest) = pack_scene();
        let (percept, memory) = (format!("{:?}", f.side().percepts.get(&x)), format!("{:?}", f.side().place_memory.get(&x)));
        let lifted = f.lift_body(x).expect("lifted");
        assert!(f.view().animal(x).is_none() && !has_entity(&f, x), "{how}: the lifted body is out");
        assert!(f.side().percepts.get(&x).is_none(), "{how}: its percept went with it");
        assert_eq!(f.pack(p).map(|r| r.breeder), Some(None), "{how}: with only a pup left the pack has no breeder");
        match how {
            "set down" => {
                let spot = Spot::Face(Site { x: 20, y: SURFACE_Y, z: 6 });
                assert_eq!(f.set_down_body(&w, lifted, spot).expect("set down"), x, "set down: its id");
                assert_back(&mut f, x, p, &percept, &memory, how);
            }
            "restore" => {
                assert_eq!(f.restore(lifted), x, "restore: its id");
                assert_back(&mut f, x, p, &percept, &memory, how);
            }
            _ => {
                let mut copy = f.clone();
                copy.restore_copy(&lifted);
                assert_back(&mut copy, x, p, &percept, &memory, how);
                assert!(f.view().animal(x).is_none(), "restore copy: the original still holds it off the world");
                assert_eq!(f.pack(p).map(|r| r.breeder), Some(None), "restore copy: the original's pack is as it was");
            }
        }
        assert!(ids_of(&f).contains(&newest), "{how}: the newest body stays");
    }
}

// ------------------------------------------------------------------ side entries with no body

/// **Side entries for an id with no entity survive an edit; only the barrier prunes them**
/// (S8b: an edit no longer prunes, as between-tick writes to the side table behaved in S7).
/// An entry for a bodiless id, then a body write and a removal (each an edit with its sync
/// point): the entry is still there; `settle` drops it and keeps a body's own entry.
#[test]
fn a_bodiless_ids_side_entry_survives_edits_and_goes_at_the_barrier() {
    let (_w, mut f, ids) = three_bodies();
    let ghost = 9_999_999;
    f.side_mut(|s| {
        s.rest_asks.insert(ghost, crate::RestAsk::Stay);
        s.rest_asks.insert(ids[0], crate::RestAsk::Stay);
    });
    assert!(f.side().rest_asks.contains_key(&ghost), "after its own edit");
    f.body_mut(ids[0]).pose.x += 0.25;
    assert!(f.side().rest_asks.contains_key(&ghost), "after a body edit");
    f.remove_body(ids[1]).expect("removed");
    let _ = f.lane(|cx| cx.animals.len());
    assert!(f.side().rest_asks.contains_key(&ghost), "after a removal and the next edit's sync");
    f.settle();
    assert!(!f.side().rest_asks.contains_key(&ghost), "the barrier prunes it");
    assert!(f.side().rest_asks.contains_key(&ids[0]), "a body's own entry stays");
    assert!(f.sides_agree());
}

// ------------------------------------------------------------------ a body set aside

/// Set body `id` aside in a stage, as the anchored set-aside does (its copy in
/// `FaunaCore::anchored_aside`), and, when `put_back`, back in a later lane of the same stage.
fn aside_in_a_stage(f: &mut Fauna, id: u64, put_back: bool) {
    f.with_bodies(|core, bodies| {
        bodies.lane(core, |cx| {
            let out = cx.animals.set_aside(&|a| a.id == id);
            assert_eq!(out.len(), 1, "fixture: the body set aside");
            cx.anchored_aside = out;
        });
        if put_back {
            bodies.lane(core, |cx| {
                let back = std::mem::take(&mut cx.anchored_aside);
                cx.animals.put_back(back);
            });
        }
    });
}

/// **A sync point that would despawn a body still set aside panics in a debug build** (S8a's
/// open item): the body set aside in a stage and not put back; the barrier would drop its
/// entity.
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "a sync point despawned a body set aside")]
fn a_barrier_that_would_despawn_a_body_set_aside_panics_in_debug() {
    let (_w, mut f, ids) = three_bodies();
    aside_in_a_stage(&mut f, ids[1], false);
    f.settle();
}

/// The control: set aside and put back within the stage, the barrier keeps the body (its
/// entity, its row) and does not panic.
#[test]
fn a_body_set_aside_and_put_back_in_the_stage_passes_the_barrier() {
    let (_w, mut f, ids) = three_bodies();
    let before = animal(&f, ids[1]);
    aside_in_a_stage(&mut f, ids[1], true);
    f.settle();
    assert_eq!(ids_of(&f), ids);
    assert!(has_entity(&f, ids[1]));
    assert_eq!(animal(&f, ids[1]), before);
    assert!(f.bodies_agree());
}

// ------------------------------------------------------------------ the tick's order

/// A small plain with a Veilhound pair hunting three browsers on their heuristics, every
/// browser conceiving at once and carrying four ticks (births), one browser at the end of its
/// life (a death).
fn busy_scene() -> (World, Flora, Fauna, Vec<u64>) {
    let w = clock_off(11);
    let flora = Flora::new(FloraConfig::default());
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
        c.founders[f.index()].temperament = crate::TemperamentTable::inert();
    }
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    let r = &mut c.founders[Founder::Browser.index()].core;
    r.reserve_cap = 10.0;
    r.reproduction.surplus_hold_s = crate::DT;
    r.reproduction.surplus_share = 1.0;
    r.reproduction.gestation_s = 4.0 * crate::DT;
    let mut f = Fauna::new(c);
    let teachers = f.config.teachers;
    f.world_geometry = Some((48.0 * VOXEL_M, VOXEL_M));
    f.found_pack_sized(&w, Site { x: 4, y: SURFACE_Y, z: 6 }, VH, HUNTING, 0.0, 2).expect("a pack");
    let hounds: Vec<u64> = ids_of(&f);
    for (k, &id) in hounds.iter().enumerate() {
        assert!(f.set_controller(id, crate::heuristic(VH, teachers)));
        f.body_mut(id).eating = true;
        place(&mut f, id, 1.0 + k as f64, LANE_Z, EAST);
    }
    let mut browsers = Vec::new();
    for x in [4.0, 5.5, 7.0] {
        let id = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
        place(&mut f, id, x, LANE_Z, EAST);
        assert!(f.set_controller(id, crate::heuristic(Founder::Browser, teachers)));
        browsers.push(id);
    }
    {
        let mut old = f.body_mut(browsers[2]);
        old.lifespan_ticks = old.age_ticks + 6;
    }
    f.settle();
    (w, flora, f, hounds)
}

/// Whether a hound holds a target.
fn hunting(f: &Fauna, hounds: &[u64]) -> bool {
    hounds.iter().any(|h| f.side().hounds.get(h).is_some_and(|m| m.target.is_some()))
}

/// **One thread and four step the same, with births, a death and a hunt** (no tick-stage
/// ordering change): after every tick the roster is the components and their side state on
/// both; every 10 ticks the rosters agree; the saves are equal at the end. Non-vacuous: a
/// birth, a death and a hound holding a target happened.
#[test]
fn one_and_four_threads_agree_with_births_deaths_and_a_hunt() {
    let (w, mut flora_1, mut f1, hounds) = busy_scene();
    let (_, mut flora_4, mut f4, _) = busy_scene();
    let (born, died) = (f1.born_by_founder()[Founder::Browser.index()], f1.ledger.deaths);
    let mut hunted = false;
    for tick in 0..30 {
        f1.step_with(&w, &mut flora_1, 1);
        f4.step_with(&w, &mut flora_4, 4);
        assert!(f1.bodies_agree() && f1.sides_agree(), "tick {tick}: one thread, the roster is not the components");
        assert!(f4.bodies_agree() && f4.sides_agree(), "tick {tick}: four threads, the roster is not the components");
        hunted |= hunting(&f1, &hounds);
        if tick % 10 == 9 {
            assert_eq!(ids_of(&f1), ids_of(&f4), "tick {tick}: the rosters differ");
        }
    }
    assert!(f1.born_by_founder()[Founder::Browser.index()] > born, "fixture: a birth");
    assert!(f1.ledger.deaths > died, "fixture: a death");
    assert!(hunted, "fixture: a hound held a target");
    assert!(f1.save() == f4.save(), "the saves differ at 1 and 4 threads");
}

/// The session state a load starts empty (side_s7b_tests' list: every session side kind, the
/// calls in the air, the callers' cooldowns, the scent field), emptied on a stepped layer so it
/// and a load of its save step from one state.
fn reset_session(f: &mut Fauna) {
    f.side_mut(|t| {
        t.pressed.clear();
        t.steer.clear();
        t.walk_targets.clear();
        t.walk_pending.clear();
        t.walk_shun.clear();
        t.wading.clear();
        t.trapped.clear();
        t.drop_plans.clear();
        t.rove.clear();
        t.forage.clear();
        t.ls_teach.clear();
        t.call_answer.clear();
        t.excursions.clear();
        t.mother_seen.clear();
        t.route_flee.clear();
        t.check_walks.clear();
        t.nest_trips.clear();
        t.place_cache.clear();
        t.pack_hint.clear();
        t.brain_memory.clear();
        t.forced_own.clear();
        t.lying_up.clear();
        t.hound_teach.clear();
        t.kickers_seen.clear();
        t.flushes.clear();
        t.host_quests.clear();
        t.hatch_quests.clear();
        t.hunt_paths.clear();
    });
    f.calls.clear();
    f.last_call.clear();
    f.scent = Default::default();
    f.settle();
}

/// Every body's heuristic installed afresh (a load brings back no controllers).
fn fresh_minds(f: &mut Fauna) {
    let teachers = f.config.teachers;
    let bodies: Vec<(u64, Founder)> = f.animals().iter().filter_map(|a| Some((a.id, a.founder?))).collect();
    for (id, founder) in bodies {
        assert!(f.set_controller(id, crate::heuristic(founder, teachers)));
    }
}

/// **Save → load → step equals step, with births, a death and a hunt in the window** (no
/// tick-stage ordering change): the busy scene stepped 2 ticks (gestations open, the old
/// browser alive), saved and loaded; what a load does not carry made the same on both; both
/// stepped 28 ticks give the same rosters each tick and the same save. Non-vacuous: births and
/// a death fall after the save.
#[test]
fn save_load_step_equals_step_with_births_deaths_and_a_hunt() {
    let (w, mut flora, mut f, hounds) = busy_scene();
    let mut hunted = false;
    for _ in 0..2 {
        f.step_with(&w, &mut flora, 1);
        hunted |= hunting(&f, &hounds);
    }
    let mut loaded = Fauna::load(&f.save()).expect("the save loads");
    let mut flora_l = flora.clone();
    assert!(loaded.bodies_agree() && loaded.sides_agree(), "a loaded layer's components are its roster");
    reset_session(&mut f);
    fresh_minds(&mut f);
    fresh_minds(&mut loaded);
    let (born, died) = (f.born_by_founder()[Founder::Browser.index()], f.ledger.deaths);
    let (born_l, died_l) = (loaded.born_by_founder()[Founder::Browser.index()], loaded.ledger.deaths);
    for tick in 0..28 {
        f.step_with(&w, &mut flora, 1);
        loaded.step_with(&w, &mut flora_l, 1);
        hunted |= hunting(&f, &hounds);
        assert_eq!(ids_of(&f), ids_of(&loaded), "tick {tick}: the rosters differ");
    }
    assert!(f.born_by_founder()[Founder::Browser.index()] > born, "fixture: a birth after the save");
    assert!(f.ledger.deaths > died, "fixture: a death after the save");
    assert_eq!(loaded.born_by_founder()[Founder::Browser.index()] - born_l, f.born_by_founder()[Founder::Browser.index()] - born);
    assert_eq!(loaded.ledger.deaths - died_l, f.ledger.deaths - died);
    assert!(hunted, "fixture: a hound held a target");
    assert!(loaded.save() == f.save(), "the loaded world stepped to another state");
}
