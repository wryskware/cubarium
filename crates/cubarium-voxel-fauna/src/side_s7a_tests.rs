//! ECS-C-TESTS-1: independent tests for ECS-S7a SIDE-COMPONENTS-1 (the rules' side maps as
//! each body's `Sides` component, `FaunaCore::side` as the frozen copy, schema 95).
//!
//! Oracles are the rules in 7b1c1da5's message and the plan's §1, and hand-worked cases:
//! - the component equals the table at every tick end (`Fauna::sides_agree`);
//! - **a bailed decision's side writes land once** (Astra R4): a decision that writes its
//!   own component in place and then bails leaves the side state of one serial application;
//! - a body's entries reach its component at the barrier, whenever they were written;
//! - a despawned body's entries are gone for every kind (also the four never pruned before),
//!   and an entry for an id with no body is dropped, while survivors keep theirs;
//! - a live `Own`'s staged reads see the table until each kind's first write, and only the
//!   written kinds are applied;
//! - the side state does not depend on the thread count (all kinds, not only the saved);
//! - save → load → step equals step, and equal states save equal bytes (per-body records);
//! - a schema-94 save is refused.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::ecs::{AnimalId, IdIndex};
use crate::own::{side, side_get, Own};
use crate::side::Sides;
use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use fixture::*;

/// Every founder awake at every hour, temperaments inert (the bailing scene's config).
fn awake_config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
        c.founders[f.index()].temperament = crate::TemperamentTable::inert();
    }
    c
}

/// Body `id`'s side component as it stands.
fn comp(fauna: &mut Fauna, id: u64) -> Sides {
    let e = fauna.ecs().resource::<IdIndex>().get(id).expect("the body has an entity");
    let world = fauna.ecs_mut();
    let mut q = world.query::<(&AnimalId, &Sides)>();
    q.get(world, e).expect("its Sides").1.clone()
}

/// Every kind's entry of `id` in the table, as text (NaN-safe, every kind).
fn row(fauna: &Fauna, id: u64) -> String {
    format!("{:?}", fauna.side().sides_of(id))
}

/// Seedporters (whose frozen decisions bail on every driven sample with the clock off:
/// ecs_rules_tests' bailing scene), a loftstrider, a lanternjaw and a Veilhound pair, all on
/// their heuristics.
fn bailing_scene(seed: u64) -> (World, Flora, Fauna, Vec<u64>) {
    let w = clock_off(seed);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(awake_config());
    let teachers = f.config.teachers;
    let mut seedporters = Vec::new();
    for (k, founder) in [Founder::Seedporter, Founder::Seedporter, Founder::Loftstrider, Founder::Seedporter, Founder::Lanternjaw]
        .into_iter()
        .enumerate()
    {
        let id = introduce(&mut f, &w, founder, StartingStores::FULL);
        place(&mut f, id, 1.0 + 2.0 * k as f64, LANE_Z, EAST);
        assert!(f.set_controller(id, crate::heuristic(founder, teachers)));
        if founder == Founder::Seedporter {
            seedporters.push(id);
        }
    }
    let den = Site { x: 30, y: SURFACE_Y, z: 6 };
    f.found_pack_sized(&w, den, Founder::Chorister, StartingStores::FULL, 0.0, 2).expect("a Veilhound pair");
    for a in f.animals().to_vec() {
        if a.founder == Some(Founder::Chorister) {
            assert!(f.set_controller(a.id, crate::heuristic(Founder::Chorister, teachers)));
        }
    }
    (w, flora, f, seedporters)
}

// ------------------------------------------------------------------ R4: bail rollback

/// **A bailed decision's side writes land once (Astra R4)**: the seedporters' frozen
/// decisions write `pressed` in their own component (`Own::over`, in place) and then bail on
/// the catch; the serial redo decides again. Before each tick each seedporter is set up for
/// one of three cases, rotating per due sample: *increment* (table `pressed` = P0, its last
/// interval pressed: held forward, motor refused), *delete* (table P0, not pressed), *insert*
/// (no entry, pressed). One serial application gives P0 + cadence, none, and cadence; a
/// bailed pass whose in-place write survived into the redo (or was copied back) gives
/// P0 + 2·cadence, or 2·cadence. After every tick the components equal the table.
#[test]
fn a_bailed_decisions_side_writes_land_once() {
    for threads in [1, 4] {
        let (w, mut flora, mut fauna, sp) = bailing_scene(11);
        let cadence = Founder::Seedporter.manifest().cadence_ticks().max(1);
        const P0: u64 = 1000;
        fauna.start_tap();
        let mut seen = [[0usize; 3]; 3];
        for tick in 0..150 {
            let mut case = [0usize; 3];
            for (k, &id) in sp.iter().enumerate() {
                let samples = fauna.tap().unwrap().decisions(id).map_or(0, <[_]>::len);
                case[k] = (samples + k) % 3;
                let pressed = case[k] != 1;
                {
                    let mut a = animal_mut(&mut fauna, id);
                    a.founder_state.held.forward = 1.0;
                    a.founder_state.feedback.attempted_equivalent = 1.0;
                    a.founder_state.feedback.delivered_equivalent = if pressed { 0.0 } else { 1.0 };
                }
                match case[k] {
                    2 => {
                        fauna.side_mut(|s| { s.pressed.remove(&id); });
                    }
                    _ => {
                        fauna.side_mut(|s| { s.pressed.insert(id, P0); });
                    }
                }
            }
            let before: Vec<usize> = sp.iter().map(|&id| fauna.tap().unwrap().decisions(id).map_or(0, <[_]>::len)).collect();
            let ground: Vec<bool> = sp.iter().map(|&id| animal(&fauna, id).mobility.mode == crate::MobilityMode::Ground).collect();
            fauna.step_with(&w, &mut flora, threads);
            assert!(fauna.sides_agree(), "threads {threads} tick {tick}: a component differs from the table");
            for (k, &id) in sp.iter().enumerate() {
                let after = fauna.tap().unwrap().decisions(id).map_or(0, <[_]>::len);
                // (A body's first sample resets its feedback first: `first_feedback`.)
                if after == before[k] || before[k] == 0 || !ground[k] {
                    continue;
                }
                let got = fauna.side().pressed.get(&id).copied();
                let want = match case[k] {
                    0 => Some(P0 + cadence),
                    1 => None,
                    _ => Some(cadence),
                };
                assert_eq!(got, want, "threads {threads} tick {tick} seedporter {id} case {}: one serial application", case[k]);
                assert_eq!(comp(&mut fauna, id).pressed, want, "threads {threads} tick {tick}: its component too");
                seen[k][case[k]] += 1;
            }
        }
        for (k, s) in seen.iter().enumerate() {
            assert!(s.iter().all(|&n| n >= 2), "threads {threads} seedporter {k}: too few decided samples per case {s:?}");
        }
    }
}

// ------------------------------------------------------------------ the barrier

fn ex(since: u64) -> crate::roam::Excursion {
    crate::roam::Excursion { goal: crate::roam::Goal::Place, track: 0, x: 1.0, z: 2.0, y_m: 0.0, since, kin_tick: since }
}

/// One entry of every kind for body `id` (each value carries `id`, so bodies differ).
fn fill_every_kind(fauna: &mut Fauna, id: u64) {
    fauna.side_mut(|t| fill_every_kind_in(t, id));
}

/// [`fill_every_kind`] in a lane's side state (ECS-S8b: a lane that also spawns the body).
fn fill_every_kind_in(t: &mut crate::side::LiveSide<'_>, id: u64) {
    use crate::step::jump::{DropPlan, Trapped, Wade};
    let s = Site { x: 1, y: SURFACE_Y, z: 2 };
    t.percepts.insert(id, crate::Percept { tick: id, ..Default::default() });
    t.rest_asks.insert(id, crate::RestAsk::Rest);
    t.tree_checks.insert(id, crate::treecheck::TreeChecks::default());
    t.pressed.insert(id, id + 1);
    t.steer.insert(id, crate::Steer::Flee);
    t.walk_targets.insert(id, (id, 2, 3));
    t.walk_pending.insert(id, (id, crate::Steer::Roam));
    t.walk_shun.insert(id, vec![(id, 9)]);
    t.wading.insert(id, Wade { since: Some(id), searched: None, way: None, read: None });
    t.trapped.insert(id, Trapped { since: id, site: s, checked: 0, cornered: true, aloft: None });
    t.drop_plans.insert(id, DropPlan { from: s, land: s, edge: s, at: 0 });
    t.rove.insert(id, Default::default());
    t.forage.insert(id, Default::default());
    t.ls_teach.insert(id, Default::default());
    t.call_answer.insert(id, 1);
    t.excursions.insert(id, ex(id));
    t.mother_seen.insert(id, crate::Track { id, ..Default::default() });
    t.route_flee.insert(id, id);
    t.check_walks.insert(id, Default::default());
    t.nest_trips.insert(id, crate::NestTrip { target: s, since: id });
}

/// Every kind's entry of `id`, `true` where it has one (the 20 kinds, by name).
fn kinds_held(fauna: &Fauna, id: u64) -> Vec<(&'static str, bool)> {
    let t = &fauna.side();
    vec![
        ("percepts", t.percepts.contains_key(&id)),
        ("rest_asks", t.rest_asks.contains_key(&id)),
        ("tree_checks", t.tree_checks.contains_key(&id)),
        ("pressed", t.pressed.contains_key(&id)),
        ("steer", t.steer.contains_key(&id)),
        ("walk_targets", t.walk_targets.contains_key(&id)),
        ("walk_pending", t.walk_pending.contains_key(&id)),
        ("walk_shun", t.walk_shun.contains_key(&id)),
        ("wading", t.wading.contains_key(&id)),
        ("trapped", t.trapped.contains_key(&id)),
        ("drop_plans", t.drop_plans.contains_key(&id)),
        ("rove", t.rove.contains_key(&id)),
        ("forage", t.forage.contains_key(&id)),
        ("ls_teach", t.ls_teach.contains_key(&id)),
        ("call_answer", t.call_answer.contains_key(&id)),
        ("excursions", t.excursions.contains_key(&id)),
        ("mother_seen", t.mother_seen.contains_key(&id)),
        ("route_flee", t.route_flee.contains_key(&id)),
        ("check_walks", t.check_walks.contains_key(&id)),
        ("nest_trips", t.nest_trips.contains_key(&id)),
    ]
}

/// Three resting bodies (no controllers) on a plain, their entities made.
fn three_bodies() -> (World, Fauna, Vec<u64>) {
    let w = clock_off(3);
    let mut f = Fauna::new(awake_config());
    let mut ids = Vec::new();
    for (k, founder) in [Founder::Browser, Founder::Loftstrider, Founder::Browser].into_iter().enumerate() {
        let id = introduce(&mut f, &w, founder, StartingStores::FULL);
        place(&mut f, id, 2.0 + 4.0 * k as f64, LANE_Z, EAST);
        ids.push(id);
    }
    f.settle();
    (w, f, ids)
}

/// **A body's entries reach its component at the barrier**, whether written before it had an
/// entity (a newborn: its row is in the roster, its entity comes at the structural sync) or
/// after; and it holds exactly the table's values.
#[test]
fn a_newborn_bodys_side_entries_reach_its_component_at_the_barrier() {
    let (_w, mut fauna, _) = three_bodies();
    // ECS-S8b: an edit's lane ends at a sync point, which gives a new body its entity; a body
    // spawned in a lane is pending (no entity) for the rest of that lane, so its entries are
    // written there, before it has one.
    let born = fauna.lane(|cx| {
        let mut a = cx.animals[1];
        a.id = cx.ledger.births;
        cx.ledger_mut().births += 1;
        cx.animals.insert(a);
        fill_every_kind_in(&mut cx.side, a.id);
        a.id
    });
    assert!(fauna.ecs().resource::<IdIndex>().get(born).is_some(), "the lane's sync point gave it an entity");
    fauna.settle();
    let c = comp(&mut fauna, born);
    assert_eq!(c.excursions, Some(ex(born)));
    assert_eq!(c.call_answer, Some(1));
    assert_eq!(c.pressed, Some(born + 1));
    assert_eq!(c.percepts.map(|p| p.tick), Some(born));
    assert!(kinds_held(&fauna, born).iter().all(|k| k.1), "the newborn keeps every entry");
    assert!(fauna.sides_agree());
    // Written after the entity exists: an edit between ticks, then the barrier.
    fauna.side_mut(|s| { s.excursions.get_mut(&born).unwrap().since = 77; });
    fauna.side_mut(|s| { s.call_answer.remove(&born); });
    fauna.side_mut(|s| { s.ls_teach.insert(born, crate::intent::Teach::default()); });
    fauna.settle();
    let c = comp(&mut fauna, born);
    assert_eq!(c.excursions.map(|e| e.since), Some(77), "a changed entry reaches the component");
    assert_eq!(c.call_answer, None, "a removed entry leaves the component");
    assert!(fauna.sides_agree());
}

/// **A despawned body's entries are gone for every kind; the survivors keep theirs.** The
/// entries are written and synced well before the removal (nothing dirty at the barrier), so
/// only the despawn prune can drop them; the excursion, teach, call answer and pending walk
/// were never pruned before S7a.
#[test]
fn a_removed_bodys_entries_are_gone_for_every_kind_and_survivors_keep_theirs() {
    let (_w, mut fauna, ids) = three_bodies();
    for &id in &ids {
        fill_every_kind(&mut fauna, id);
    }
    fauna.settle();
    fauna.settle();
    let kept: Vec<String> = [ids[0], ids[2]].iter().map(|&id| row(&fauna, id)).collect();
    fauna.lane(|cx| cx.animals.retain(|a| a.id != ids[1]));
    fauna.settle();
    let left: Vec<&str> = kinds_held(&fauna, ids[1]).into_iter().filter(|k| k.1).map(|k| k.0).collect();
    assert!(left.is_empty(), "the removed body still has entries in {left:?}");
    assert_eq!(vec![row(&fauna, ids[0]), row(&fauna, ids[2])], kept, "the survivors' entries are untouched");
    assert!(fauna.sides_agree());
}

/// **A body that dies in a tick has no entry of any kind after the tick** (the death prunes
/// were removed; the barrier drops the entries), on a world stepped by the real tick.
#[test]
fn a_body_that_dies_in_a_tick_leaves_no_side_entries() {
    let (w, mut fauna, ids) = three_bodies();
    let mut flora = Flora::new(FloraConfig::default());
    for &id in &ids {
        fill_every_kind(&mut fauna, id);
    }
    fauna.step_with(&w, &mut flora, 1);
    fill_every_kind(&mut fauna, ids[1]);
    fauna.settle();
    {
        let mut a = animal_mut(&mut fauna, ids[1]);
        a.lifespan_ticks = 1;
        a.age_ticks = 5;
    }
    fauna.step_with(&w, &mut flora, 1);
    assert!(fauna.animals().iter().all(|a| a.id != ids[1]), "fixture: the aged body died");
    let left: Vec<&str> = kinds_held(&fauna, ids[1]).into_iter().filter(|k| k.1).map(|k| k.0).collect();
    assert!(left.is_empty(), "the dead body still has entries in {left:?}");
    assert!(fauna.sides_agree());
}

/// **An entry written for an id with no body is dropped at the barrier**, every kind, and
/// the bodies' entries stay.
#[test]
fn an_entry_for_an_id_with_no_body_is_dropped_at_the_barrier() {
    let (_w, mut fauna, ids) = three_bodies();
    fill_every_kind(&mut fauna, ids[0]);
    fauna.settle();
    let kept = row(&fauna, ids[0]);
    let ghost = 9_999_999;
    fill_every_kind(&mut fauna, ghost);
    fauna.settle();
    let left: Vec<&str> = kinds_held(&fauna, ghost).into_iter().filter(|k| k.1).map(|k| k.0).collect();
    assert!(left.is_empty(), "the bodiless id still has entries in {left:?}");
    assert_eq!(row(&fauna, ids[0]), kept);
    assert!(fauna.sides_agree());
}

// ------------------------------------------------------------------ the live Own

/// **A live `Own`'s staged reads see the table until each kind's first write**, the first
/// write starts from the table's value, and finishing applies the written kinds only (an
/// untouched kind's entry is not deleted). Hand-worked: table excursion since 5, call answer 1,
/// pressed 9; the decision bumps the excursion's `since` to 6 in place, removes `pressed` and
/// leaves the call answer alone; after it, excursion since 6 (its other fields the table's),
/// no pressed, call answer 1.
#[test]
fn a_live_owns_staged_reads_see_the_table_until_its_first_write() {
    let (_w, mut fauna, ids) = three_bodies();
    let id = ids[1];
    fauna.side_mut(|s| { s.excursions.insert(id, crate::roam::Excursion { track: 42, ..ex(5) }); });
    fauna.side_mut(|s| { s.call_answer.insert(id, 1); });
    fauna.side_mut(|s| { s.pressed.insert(id, 9); });
    fauna.settle();
    let i = fauna.animals().iter().position(|a| a.id == id).unwrap();
    fauna.lane(|cx| Own::run(cx, i, |o| {
        assert_eq!(side_get!(o, excursions).map(|e| e.since), Some(5), "an untouched kind reads the table");
        side!(o, excursions).get_mut().expect("the table's excursion").since = 6;
        assert_eq!(side_get!(o, excursions).map(|e| (e.since, e.track)), Some((6, 42)), "its write, over the table's value");
        assert_eq!(o.base.side().excursions().get(&id).map(|e| e.since), Some(5), "the table is not written before the finish");
        assert_eq!(side!(o, pressed).remove(), Some(9), "a first remove takes the table's value");
        assert_eq!(side_get!(o, pressed), None);
        assert_eq!(side_get!(o, call_answer), Some(&1), "still the table's, after other kinds were written");
    }));
    assert_eq!(fauna.side().excursions.get(&id).map(|e| (e.since, e.track)), Some((6, 42)));
    assert_eq!(fauna.side().pressed.get(&id), None);
    assert_eq!(fauna.side().call_answer.get(&id), Some(&1), "an untouched kind is not deleted by the finish");
    fauna.settle();
    assert!(fauna.sides_agree());
    assert_eq!(comp(&mut fauna, id).excursions.map(|e| e.since), Some(6));
}

// ------------------------------------------------------------------ threads, saves

/// **One thread and four leave the same side state, every kind** (the saves carry only the
/// three saved kinds, so a session kind written in thread order would pass a save compare),
/// and the components equal the table at every tick end. Non-vacuous: the rules write several
/// kinds over the run.
#[test]
fn one_and_four_threads_leave_the_same_side_state_of_every_kind() {
    let (w, mut flora_1, mut fauna_1, _) = bailing_scene(5);
    let (_, mut flora_4, mut fauna_4, _) = bailing_scene(5);
    let mut written = std::collections::BTreeSet::new();
    for tick in 0..200 {
        fauna_1.step_with(&w, &mut flora_1, 1);
        fauna_4.step_with(&w, &mut flora_4, 4);
        assert!(fauna_1.sides_agree() && fauna_4.sides_agree(), "tick {tick}: a component differs from the table");
        if tick % 10 == 9 {
            let ids: Vec<u64> = fauna_1.animals().iter().map(|a| a.id).collect();
            assert_eq!(ids, fauna_4.animals().iter().map(|a| a.id).collect::<Vec<_>>(), "tick {tick}: the rosters differ");
            for &id in &ids {
                assert_eq!(row(&fauna_1, id), row(&fauna_4, id), "tick {tick} body {id}: the side state differs at 1 and 4 threads");
                for (k, held) in kinds_held(&fauna_1, id) {
                    if held {
                        written.insert(k);
                    }
                }
            }
        }
    }
    assert!(written.len() >= 5, "only {written:?} were written: the law was barely exercised");
}

/// The three bodies stepped a few ticks, with saved-kind entries a rule may not have made.
fn saved_state() -> (World, Flora, Fauna, Vec<u64>) {
    let (w, mut fauna, ids) = three_bodies();
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..5 {
        fauna.step_with(&w, &mut flora, 1);
    }
    fauna.side_mut(|s| { s.rest_asks.insert(ids[0], crate::RestAsk::Stay); });
    fauna.side_mut(|s| { s.tree_checks.insert(ids[2], crate::treecheck::TreeChecks::default()); });
    fauna.settle();
    (w, flora, fauna, ids)
}

/// **Save → load → step equals step, with saved side state present**: the loaded layer has
/// every body's saved kinds as they were, its components equal its table, and stepping both
/// gives the same state (bodies and every kind of side state) and the same save.
#[test]
fn save_load_step_equals_step_with_saved_side_state() {
    let (w, mut flora, mut fauna, ids) = saved_state();
    assert!(ids.iter().all(|id| fauna.side().percepts.contains_key(id)), "fixture: the senses wrote percepts");
    let mut loaded = Fauna::load(&fauna.save()).expect("the save loads");
    let mut flora_l = flora.clone();
    assert!(loaded.sides_agree(), "a loaded layer's components are its table");
    for &id in &ids {
        let saved = |f: &Fauna| format!("{:?}", f.side().saved_of(id));
        assert_eq!(saved(&loaded), saved(&fauna), "body {id}: its saved kinds come back");
    }
    for _ in 0..20 {
        fauna.step_with(&w, &mut flora, 1);
        loaded.step_with(&w, &mut flora_l, 1);
    }
    assert_eq!(fauna.animals().len(), loaded.animals().len());
    for a in fauna.animals() {
        assert_eq!(row(&loaded, a.id), row(&fauna, a.id), "body {}: side state after stepping", a.id);
    }
    assert!(loaded.save() == fauna.save(), "the loaded world stepped to another state");
}

/// **Equal states save equal bytes** (schema 95's per-body records, in id order): a layer
/// whose percept map was rebuilt with another history (grown past many other ids, then
/// re-inserted in reverse id order) saves the bytes of the original, and a load saves the
/// bytes it read.
#[test]
fn equal_side_states_save_equal_bytes_whatever_the_map_history() {
    let (_w, _flora, fauna, _ids) = saved_state();
    let bytes = fauna.save();
    let mut other = fauna.clone();
    let mut held: Vec<(u64, crate::Percept)> = other.side().percepts.iter().map(|(&k, &v)| (k, v)).collect();
    held.sort_by_key(|e| std::cmp::Reverse(e.0));
    for &(k, _) in &held {
        other.side_mut(|s| { s.percepts.remove(&k); });
    }
    for junk in 1_000_000..1_002_000 {
        other.side_mut(|s| { s.percepts.insert(junk, crate::Percept::default()); });
    }
    for (k, v) in held {
        other.side_mut(|s| { s.percepts.insert(k, v); });
    }
    for junk in 1_000_000..1_002_000 {
        other.side_mut(|s| { s.percepts.remove(&junk); });
    }
    other.settle();
    assert!(other.save() == bytes, "the same state saved other bytes");
    assert!(Fauna::load(&bytes).unwrap().save() == bytes, "a load saves the bytes it read");
}

/// **A schema-94 save is refused** (always fresh: the per-body records are a new layout).
#[test]
fn a_schema_94_save_is_refused() {
    let (_w, _flora, fauna, _ids) = saved_state();
    let mut bytes = fauna.save();
    assert_eq!(bytes[0], crate::snapshot::SCHEMA as u8, "fixture: the tag is the leading varint byte");
    bytes[0] = 94;
    assert!(Fauna::load(&bytes).is_err(), "a schema-94 save loaded");
}
