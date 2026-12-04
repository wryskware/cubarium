//! ECS-B-TESTS-3: independent tests for ECS Phase B slice S3, the controller stage in
//! component mode (`design/fauna-ecs-plan-2026-10-19.md` §1, §3, §5 S3).
//!
//! Oracles are S3's stated rules and hand-worked cases, never today's output:
//! - **minds go home**: the due bodies' controllers move into their `Brain`s for the observe
//!   pass and back into the table after, in id order, as moves of the same boxes; at rest every
//!   `Brain` is `None` and every mind is in the table under its own body's id;
//! - **one answer per due sample**: a mind is driven exactly once per due sample of its body,
//!   never reset or replaced, so its private count runs 0, 1, 2, … and ends at the number of
//!   samples the tap recorded for that body;
//! - **a due body without a controller** is observed (it has tap samples) and rests (its own
//!   label is the zero action), and gains no mind;
//! - **a bailed decision leaves nothing behind**: its serial redo starts from the body as the
//!   stage found it. The decision tap's `held_before` is read from the deciding body's intent
//!   at the start of each decision, so for every body `held_before` of a sample equals the
//!   `held` its previous sample left. A redo that started from the bailed frozen pass's body
//!   would read that pass's own new `held` instead;
//! - `FounderControllers::merge_back`'s tie: an entry already in the table wins and the
//!   returning mind is dropped; `lend` takes exactly the asked ids, in id order;
//! - the world does not depend on the thread count through a stage with bailing rules.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use std::sync::{Arc, Mutex};

use crate::{Actions, Activity, Command, Controller, Fauna, FaunaConfig, Founder, Response, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use fixture::*;

/// `(tag, count)` per `drive`: which mind answered and how many answers it had given before.
type Log = Arc<Mutex<Vec<(u64, u64)>>>;

/// A mind that records every answer under its own tag (the id it was installed for) with
/// its private answer count, and walks a slow curve.
struct Rec {
    tag: u64,
    count: u64,
    log: Log,
}

impl Controller for Rec {
    fn drive(&mut self, _o: &[f64]) -> Response {
        self.log.lock().unwrap().push((self.tag, self.count));
        self.count += 1;
        Response::Bounded(Actions { forward: 0.4, turn: 0.05, feed: 0.0 })
    }
    fn reset(&mut self) {
        self.count = 0;
    }
}

/// Every founder awake at every hour, the clock off: every body is due on its cadence.
fn awake_config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
        c.founders[f.index()].temperament = crate::TemperamentTable::inert();
    }
    c
}

fn put(fauna: &mut Fauna, w: &World, founder: Founder, x: i64, z: u32) -> u64 {
    assert!(
        fauna.apply(w, Command::IntroduceFounder { x, z, founder, stores: StartingStores::FULL, heading_rad: 0.3 * x as f64 }),
        "fixture: introduce {}",
        founder.name()
    );
    fauna.animals().last().expect("introduced").id
}

/// Whether every body entity's `Brain` is empty, and how many there are.
fn brains_at_rest(fauna: &mut Fauna) -> (bool, usize) {
    let world = fauna.ecs_mut();
    let mut q = world.query::<&crate::ecs::Brain>();
    let all: Vec<bool> = q.iter(world).map(|b| b.0.is_none()).collect();
    (all.iter().all(|&n| n), all.len())
}

/// **Every mind back in the table after every tick, the same instance, one answer per due
/// sample; every `Brain` empty at rest; a controllerless due body observed and resting.**
/// Loftstriders and browsers on recording minds, introduced in two waves a few ticks apart
/// (so each tick's due set is a strict subset of the table and `minds_out`'s merge has
/// entries on both sides), one browser with no mind; four threads (the parallel observe
/// pass). Catches minds returned out of id order (lookups by id miss them, they stop being
/// driven), a mind left in its `Brain` (missing from the table and saves), a mind given to
/// the wrong body, driven twice or replaced, and a controllerless body skipped or given a mind.
#[test]
fn minds_return_to_the_table_as_the_same_instances_and_brains_are_empty_at_rest() {
    let w = clock_off(5);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(awake_config());
    let log: Log = Arc::default();
    let mut minded = Vec::new();
    let wave = |fauna: &mut Fauna, minded: &mut Vec<u64>, x0: i64| {
        for (k, f) in [Founder::Loftstrider, Founder::Browser, Founder::Loftstrider, Founder::Browser].into_iter().enumerate() {
            let id = put(fauna, &w, f, x0 + 9 * k as i64, 2 + 2 * k as u32);
            assert!(fauna.set_controller(id, Box::new(Rec { tag: id, count: 0, log: log.clone() })));
            minded.push(id);
        }
    };
    wave(&mut fauna, &mut minded, 4);
    let bare = put(&mut fauna, &w, Founder::Browser, 30, 9);
    // Its twin in lineage and phase, with a mind: the bare body's sample count's reference.
    let twin = put(&mut fauna, &w, Founder::Browser, 38, 9);
    assert!(fauna.set_controller(twin, Box::new(Rec { tag: twin, count: 0, log: log.clone() })));
    minded.push(twin);
    fauna.start_tap();
    for _ in 0..3 {
        fauna.step_with(&w, &mut flora, 4);
    }
    wave(&mut fauna, &mut minded, 8);
    minded.sort_unstable();
    for tick in 0..100 {
        fauna.step_with(&w, &mut flora, 4);
        let (empty, n) = brains_at_rest(&mut fauna);
        assert!(empty, "tick {tick}: a Brain holds a mind at rest");
        assert_eq!(n, fauna.animals().len(), "tick {tick}: every body entity has a Brain");
        for &id in &minded {
            assert!(fauna.has_controller(id), "tick {tick}: body {id}'s mind is not in the table");
        }
        assert!(!fauna.has_controller(bare), "tick {tick}: the bare body gained a mind");
    }
    assert_eq!(fauna.animals().len(), 10, "fixture: no body died or was born");
    let tap = fauna.take_tap().expect("the tap ran");
    let answers = std::mem::take(&mut *log.lock().unwrap());
    for &id in &minded {
        let counts: Vec<u64> = answers.iter().filter(|e| e.0 == id).map(|e| e.1).collect();
        let samples = tap.stream(id).map_or(0, <[_]>::len) as u64;
        assert!(samples > 10, "body {id}: only {samples} due samples");
        assert_eq!(counts, (0..samples).collect::<Vec<_>>(), "body {id}: its mind answered once per due sample, in order, never reset");
        // The table's mind for `id` is the instance that answered: it carries on from there.
        let mut mind = fauna.take_controller(id).expect("its mind");
        let _ = mind.drive(&[]);
    }
    let last: Vec<(u64, u64)> = std::mem::take(&mut *log.lock().unwrap());
    for (&id, &(tag, count)) in minded.iter().zip(&last) {
        let samples = tap.stream(id).map_or(0, <[_]>::len) as u64;
        assert_eq!((tag, count), (id, samples), "body {id}'s table entry is its own mind, its count at its sample count");
    }
    // The bare body: observed on every due sample its twin had, and resting on each.
    let bare_samples = tap.stream(bare).unwrap_or_default();
    assert_eq!(bare_samples.len(), tap.stream(twin).map_or(0, <[_]>::len), "the bare body is observed on its due samples");
    let rest = Actions { forward: 0.0, turn: 0.0, feed: 0.0 };
    for s in bare_samples {
        assert_eq!(s.own.actions, rest, "tick {}: the bare body's own label is rest", s.tick);
    }
}

/// The contracts' scene, all on heuristics: seedporters (whose catch reaches the live layer
/// on every driven sample with the clock off, so their frozen decisions bail), a lanternjaw
/// (its patrol bails likewise), a loftstrider and a hunting Veilhound pair (the pack tactic
/// bails).
fn bailing_scene() -> (World, Flora, Fauna, Vec<(u64, Founder)>) {
    let w = clock_off(11);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(awake_config());
    let teachers = f.config.teachers;
    let mut menu = Vec::new();
    for (k, founder) in [Founder::Seedporter, Founder::Seedporter, Founder::Loftstrider, Founder::Seedporter, Founder::Lanternjaw]
        .into_iter()
        .enumerate()
    {
        let id = introduce(&mut f, &w, founder, StartingStores::FULL);
        place(&mut f, id, 1.0 + 2.0 * k as f64, LANE_Z, EAST);
        assert!(f.set_controller(id, crate::heuristic(founder, teachers)));
        if matches!(founder, Founder::Seedporter | Founder::Lanternjaw) {
            menu.push((id, founder));
        }
    }
    let den = Site { x: 30, y: SURFACE_Y, z: 6 };
    f.found_group(&w, den, Founder::Chorister, StartingStores::FULL, 0.0, 2).first().copied().expect("a Veilhound pair");
    for a in f.animals().to_vec() {
        if a.founder == Some(Founder::Chorister) {
            assert!(f.set_controller(a.id, crate::heuristic(Founder::Chorister, teachers)));
        }
    }
    (w, flora, f, menu)
}

/// **A bailed decision's serial redo starts from the body as the stage found it**: on every
/// menu body (the seedporters and the lanternjaw, whose frozen decisions bail), each decision
/// sample's `held_before` is the `held` its previous sample left. Non-vacuous: some seedporter
/// changes its held intent between samples (where a redo from the bailed pass's own body would
/// read the new intent as the one held before).
#[test]
fn a_bailed_decisions_redo_starts_from_the_body_the_stage_found() {
    let (w, mut flora, mut fauna, menu) = bailing_scene();
    fauna.start_tap();
    for _ in 0..300 {
        fauna.step_with(&w, &mut flora, 4);
    }
    let tap = fauna.take_tap().expect("the tap ran");
    let mut changed_on_a_bailing_body = 0;
    for &(id, founder) in &menu {
        let d = tap.decisions(id).unwrap_or_default();
        assert!(d.len() > 5, "{} {id}: only {} decision samples", founder.name(), d.len());
        for k in 1..d.len() {
            assert_eq!(
                d[k].held_before,
                d[k - 1].held,
                "{} {id} tick {}: the intent held before this sample is not what the last one left",
                founder.name(),
                d[k].tick
            );
            if founder == Founder::Seedporter && d[k].held != d[k - 1].held {
                changed_on_a_bailing_body += 1;
            }
        }
    }
    assert!(changed_on_a_bailing_body > 0, "no seedporter changed its held intent: the law was not exercised");
}

/// **One thread and four step to the same bytes through a stage with bailing rules**, over a
/// few hundred ticks (the observe pass over the minds on the pool, the rules over the bodies'
/// own components, the bailed bodies' serial lane): the animal layer's save is equal every
/// 25 ticks and the plant layer at the end.
#[test]
fn one_and_four_threads_step_to_the_same_bytes_with_bailing_rules() {
    let (w, mut flora_1, mut fauna_1, _) = bailing_scene();
    let (_, mut flora_4, mut fauna_4, _) = bailing_scene();
    assert!(fauna_1.save() == fauna_4.save(), "fixture: twins");
    for tick in 0..300 {
        fauna_1.step_with(&w, &mut flora_1, 1);
        fauna_4.step_with(&w, &mut flora_4, 4);
        if tick % 25 == 24 {
            assert!(fauna_1.save() == fauna_4.save(), "tick {tick}: the animal layers differ at 1 and 4 threads");
        }
    }
    assert!(
        cubarium_voxel_flora::snapshot::encode(&flora_1) == cubarium_voxel_flora::snapshot::encode(&flora_4),
        "the plant layers differ at 1 and 4 threads"
    );
    assert_eq!(fauna_1.animals().len(), fauna_4.animals().len());
}

/// **`merge_back`'s tie: an entry already in the table wins, the returning mind is dropped**;
/// the others merge in id order. And **`lend` takes exactly the asked ids that have a mind,
/// in id order**, leaving the rest. Hand-worked: table {1:a, 3:b, 7:c}; lend [3, 5, 7] gives
/// [3:b, 7:c] and leaves {1:a}; a new mind x is installed for 3 meanwhile; merge_back
/// [2:d, 3:b, 7:c] leaves {1:a, 2:d, 3:x, 7:c} and drops b.
#[test]
fn merge_back_keeps_the_table_entry_on_a_tie_and_lend_takes_only_the_asked_ids() {
    let log: Log = Arc::default();
    let mind = |tag: u64| -> Box<dyn Controller> { Box::new(Rec { tag, count: 0, log: log.clone() }) };
    let mut table = crate::FounderControllers::default();
    table.set(1, mind(101));
    table.set(3, mind(103));
    table.set(7, mind(107));
    let lent = table.lend(&[3, 5, 7]);
    assert_eq!(lent.iter().map(|e| e.0).collect::<Vec<_>>(), vec![3, 7], "lent: the asked ids with a mind, in id order");
    assert!(table.has(1) && !table.has(3) && !table.has(7), "the lent minds left the table, the rest stayed");
    table.set(3, mind(903));
    let mut back = vec![(2, mind(102))];
    back.extend(lent);
    table.merge_back(back);
    assert_eq!(table.len(), 4);
    // Who answers for each id (each mind logs its own tag).
    for id in [1, 2, 3, 7] {
        assert!(table.drive(id, &[]).is_some(), "id {id} has a mind");
    }
    let tags: Vec<u64> = log.lock().unwrap().iter().map(|e| e.0).collect();
    assert_eq!(tags, vec![101, 102, 903, 107], "1, 2 and 7 their own; 3 keeps the table's entry, the returning one dropped");
}
