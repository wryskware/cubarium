//! ECS-C-TESTS-2: independent tests for ECS-S7b SIDE-COMPONENTS-2 (the remaining 15 per-body
//! maps as `Sides` kinds, the side table as their frozen copy, schema 96).
//!
//! Oracles are the rules in 6548a7f0's message and hand-worked cases (S7a's own laws are
//! `side_s7a_tests`; these extend them to the new kinds without repeating them):
//! - the five saved kinds (place memory, brain rest bout, call records, tactical memory,
//!   grooming contact) come back with each body from a save, and save → load → step equals
//!   step with a hunt and calls in flight; the flushes and host quests are session state (a
//!   loaded world's flyers are calm, its seekers free); an id with no body saves nothing;
//! - a body that dies has no entry of any of the 15 kinds after the tick (the death prunes
//!   are gone; the barrier drops them), and a despawn leaves the survivors' entries as they were;
//! - outgrown riders' host quests resolve in id order whatever the roster places them;
//! - a decision reads another body's kinds through `Own::table()` as they stood when it began:
//!   its claims on them land after it, on a frozen base and on a live one;
//! - one thread and four leave the same side state of every kind with hunts and calls in flight;
//! - the hunters' route fields live in the side kind (per body: dropped with an id that has no
//!   body), the packs' in their own map (kept across the barrier, apart from a hunter's of the
//!   same number);
//! - a schema-95 save is refused.
//!
//! Small hand-built worlds, explicit seeds, no tuned number or hash pinned.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::own::{claim, Own};
use crate::{Activity, Fauna, FaunaConfig, FieldCache, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use fixture::*;

const VH: Founder = Founder::Chorister;
/// The arena (0.25 m voxels): 32 m around the ring, 16 m deep.
const W: u32 = 128;
const D: u32 = 64;
const RING: f64 = W as f64 * VOXEL_M;
const MID_Z: f64 = D as f64 * VOXEL_M / 2.0;

/// A flat soil arena, the day clock off.
fn arena(seed: u64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 10,
        depth: D,
        voxel_m: VOXEL_M,
        seed,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// Every founder awake at every hour, temperaments inert.
fn awake_config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
        c.founders[f.index()].temperament = crate::TemperamentTable::inert();
    }
    c
}

/// A hungry Veilhound pack of three at the west end, a loftstrider, browsers, seedporters,
/// bellwings and a lanternjaw just east of it, everyone on its heuristic, births off: within a
/// few dozen ticks the hounds hold targets, hear each other and remember kickers. Returns the
/// hounds' ids, lowest first.
fn hunt_scene(seed: u64) -> (World, Flora, Fauna, Vec<u64>) {
    let w = arena(seed);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(awake_config());
    let teachers = f.config.teachers;
    let den = Site { x: 4, y: SURFACE_Y, z: D / 2 };
    f.found_pack_sized(&w, den, VH, HUNTING, 0.0, 3).expect("a Veilhound pack");
    f.set_births_enabled(false);
    f.world_geometry = Some((RING, VOXEL_M));
    let mut hounds: Vec<u64> = f.animals().iter().filter(|a| a.founder == Some(VH)).map(|a| a.id).collect();
    hounds.sort_unstable();
    for (k, &id) in hounds.iter().enumerate() {
        assert!(f.set_controller(id, crate::heuristic(VH, teachers)));
        animal_mut(&mut f, id).eating = true;
        place(&mut f, id, 6.0 + k as f64, MID_Z + k as f64 - 1.0, EAST);
    }
    for (founder, x, z) in [
        (Founder::Loftstrider, 14.0, MID_Z),
        (Founder::Browser, 12.0, MID_Z - 3.0),
        (Founder::Browser, 13.0, MID_Z + 3.0),
        (Founder::Seedporter, 16.0, MID_Z - 4.0),
        (Founder::Seedporter, 17.0, MID_Z + 4.0),
        (Founder::Bellwing, 11.0, MID_Z + 1.0),
        (Founder::Bellwing, 10.0, MID_Z - 1.0),
        (Founder::Lanternjaw, 20.0, MID_Z),
    ] {
        let id = introduce(&mut f, &w, founder, StartingStores::FULL);
        place(&mut f, id, x, z, EAST);
        assert!(f.set_controller(id, crate::heuristic(founder, teachers)));
    }
    (w, flora, f, hounds)
}

/// The session state a load starts empty (every session side kind, the calls in the air, the
/// callers' cooldowns and the scent field: none is saved), emptied on a stepped layer too, so it and a load of its save step
/// from one state.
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

/// Every kind's entry of `id` in the table, as text (NaN-safe, every kind).
fn row(fauna: &Fauna, id: u64) -> String {
    format!("{:?}", fauna.side().sides_of(id))
}

/// A walking graph of the arena, every node kept (unstamped: a field is served on the same
/// `Arc` only).
fn arena_graph(f: &Fauna, w: &World) -> std::sync::Arc<crate::encounter::RouteGraph> {
    let terrain = f.config.walking_terrain(&w.view(), f.config.founder(VH));
    std::sync::Arc::new(terrain.graph(&vec![true; terrain.len()]))
}

/// Searches run so far for `which` ([`crate::FieldStats::builds`]).
fn builds(f: &Fauna, which: FieldCache) -> u64 {
    let r = f.route_stats();
    match which {
        FieldCache::Hunt => r.hunt_fields.builds,
        FieldCache::Pack => r.pack_fields.builds,
        FieldCache::Den => r.den_fields.builds,
    }
}

/// A place memory with one home remembered (its fields are the places module's own: built
/// through its serde form).
fn memory_of(id: u64) -> crate::places::Memory {
    let home = serde_json::json!({ "point": { "x": 1.5, "y_m": 0.0, "z": id as f64 }, "visited": id });
    serde_json::from_value(serde_json::json!({ "homes": [home, null, null, null] })).expect("a place memory")
}

/// A grooming contact (its fields are the groom module's own: built through its serde form).
fn contact_of(rider: u64, host: u64) -> crate::groom::Contact {
    serde_json::from_value(serde_json::json!({ "rider": rider, "host": host, "ticks": 3 })).expect("a grooming contact")
}

fn flush_of(id: u64) -> crate::flush::Flush {
    crate::flush::Flush { from: id, from_x: 1.0, from_z: 2.0, from_heading: 0.5, go: id, burst_until: id + 4, until: id + 9, heading: Some(0.25) }
}

/// One entry of each of the 15 S7b kinds for body `id` (values carry `id`, so bodies differ);
/// the hunt field through the route-field cache itself.
fn fill_s7b_kinds(fauna: &mut Fauna, g: &std::sync::Arc<crate::encounter::RouteGraph>, id: u64) {
    fauna.route_field(FieldCache::Hunt, g, id, (id as usize) % 8, 3);
    fauna.side_mut(|t| {
        t.place_memory.insert(id, memory_of(id));
        t.brain_bouts.insert(id, id + 500);
        t.heard.insert(id, crate::calls::Heard { records: vec![crate::calls::CallRecord { kind: 0, tick: id, x: 1.0, ..Default::default() }] });
        t.hounds.insert(id, crate::Hound { target: Some(id + 1), since_tick: id, ..Default::default() });
        t.groom_contacts.insert(id, contact_of(id + 1, id));
        t.place_cache.insert(id, { let mut c = crate::places::Cache::default(); c.tick = id; c });
        t.pack_hint.insert(id, "rest");
        t.brain_memory.insert(id, crate::BrainMemory { tag: 7, bytes: vec![id as u8] });
        t.forced_own.insert(id, ());
        t.lying_up.insert(id, ());
        t.hound_teach.insert(id, crate::HoundTeach { call: 1, ..Default::default() });
        t.kickers_seen.insert(id, vec![crate::Track { id: id + 2, ..Default::default() }]);
        t.flushes.insert(id, flush_of(id));
        t.host_quests.insert(id, id + 1000);
    });
}

/// Each S7b kind's entry of `id`, `true` where it has one (the 15 kinds, by name).
fn s7b_held(fauna: &Fauna, id: u64) -> Vec<(&'static str, bool)> {
    let t = &fauna.side();
    vec![
        ("place_memory", t.place_memory.contains_key(&id)),
        ("brain_bouts", t.brain_bouts.contains_key(&id)),
        ("heard", t.heard.contains_key(&id)),
        ("hounds", t.hounds.contains_key(&id)),
        ("groom_contacts", t.groom_contacts.contains_key(&id)),
        ("place_cache", t.place_cache.contains_key(&id)),
        ("pack_hint", t.pack_hint.contains_key(&id)),
        ("brain_memory", t.brain_memory.contains_key(&id)),
        ("forced_own", t.forced_own.contains_key(&id)),
        ("lying_up", t.lying_up.contains_key(&id)),
        ("hound_teach", t.hound_teach.contains_key(&id)),
        ("kickers_seen", t.kickers_seen.contains_key(&id)),
        ("flushes", t.flushes.contains_key(&id)),
        ("host_quests", t.host_quests.contains_key(&id)),
        ("hunt_paths", t.hunt_paths.contains_key(&id)),
    ]
}

fn left(fauna: &Fauna, id: u64) -> Vec<&'static str> {
    s7b_held(fauna, id).into_iter().filter(|k| k.1).map(|k| k.0).collect()
}

/// The five saved S7b kinds of `id`, as text.
fn saved5(fauna: &Fauna, id: u64) -> [String; 5] {
    let t = &fauna.side();
    [
        format!("{:?}", t.place_memory.get(&id)),
        format!("{:?}", t.brain_bouts.get(&id)),
        format!("{:?}", t.heard.get(&id)),
        format!("{:?}", t.hounds.get(&id)),
        format!("{:?}", t.groom_contacts.get(&id)),
    ]
}

// ------------------------------------------------------------------ saves

/// **Save → load → step equals step, with the five new saved kinds present** (schema 96: each
/// body's record carries them). The hunt has run 60 ticks (targets, call records, tactical
/// memory written by the rules); a place memory, a brain bout and a grooming contact are
/// added by hand. The loaded layer has every body's five kinds as they were, kind by kind (a
/// kind left off the record, or saved as session state, fails here); a flush and a host quest
/// (session state) do not come back; an id with no body saves nothing. Stepping both 30 ticks
/// with the hunt going gives the same bodies, side state and save.
#[test]
fn save_load_step_equals_step_with_the_new_saved_kinds_in_a_hunt() {
    let (w, mut flora, mut fauna, hounds) = hunt_scene(5);
    for _ in 0..60 {
        fauna.step_with(&w, &mut flora, 1);
    }
    let ids: Vec<u64> = fauna.animals().iter().map(|a| a.id).collect();
    let (a, b) = (ids[ids.len() - 1], ids[ids.len() - 2]);
    fauna.side_mut(|s| { s.place_memory.insert(a, memory_of(a)); });
    let now = fauna.tick;
    fauna.side_mut(|s| { s.brain_bouts.insert(b, now + 10_000); });
    fauna.side_mut(|s| { s.groom_contacts.insert(hounds[0], contact_of(b, a)); });
    fauna.side_mut(|s| { s.flushes.insert(a, flush_of(a)); });
    fauna.side_mut(|s| { s.host_quests.insert(b, now + 10_000); });
    let ghost = 9_999_999;
    fauna.side_mut(|s| { s.hounds.insert(ghost, crate::Hound { target: Some(a), ..Default::default() }); });
    fauna.side_mut(|s| { s.heard.insert(ghost, Default::default()); });
    fauna.settle();
    let t = &fauna.side();
    assert!(hounds.iter().any(|h| t.hounds.get(h).is_some_and(|m| m.target.is_some())), "fixture: a hound holds a target");
    assert!(ids.iter().any(|id| t.heard.get(id).is_some_and(|h| !h.records.is_empty())), "fixture: a body holds call records");
    let bytes = fauna.save();
    let mut loaded = Fauna::load(&bytes).expect("the save loads");
    assert!(loaded.sides_agree(), "a loaded layer's components are its table");
    for &id in &ids {
        assert_eq!(saved5(&loaded, id), saved5(&fauna, id), "body {id}: [place memory, brain bout, heard, hound, groom contact] come back");
    }
    assert!(loaded.side().flushes.is_empty(), "a loaded world's flyers are calm (flushes are session state)");
    assert!(loaded.side().host_quests.is_empty(), "a loaded world's seekers are free juveniles (host quests are session state)");
    assert_eq!(saved5(&loaded, ghost), saved5(&Fauna::new(awake_config()), ghost), "an id with no body saves nothing");
    let mut flora_l = flora.clone();
    // What a load does not carry (the minds: a driver installs them again; the flushes and
    // quests: session state), made the same on both, so both step from one state.
    reset_session(&mut fauna);
    assert!(loaded.side().lying_up.is_empty(), "fixture: no hound wounded, so a load seeds no lying up");
    fresh_minds(&mut fauna);
    fresh_minds(&mut loaded);
    for tick in 0..30 {
        fauna.step_with(&w, &mut flora, 1);
        loaded.step_with(&w, &mut flora_l, 1);
        assert_eq!(
            fauna.animals().iter().map(|x| x.id).collect::<Vec<_>>(),
            loaded.animals().iter().map(|x| x.id).collect::<Vec<_>>(),
            "tick {tick}: the rosters differ"
        );
    }
    for x in fauna.animals() {
        assert_eq!(saved5(&loaded, x.id), saved5(&fauna, x.id), "body {}: saved kinds after stepping", x.id);
    }
    assert!(loaded.save() == fauna.save(), "the loaded world stepped to another state");
}

/// **A schema-95 save is refused** (always fresh: schema 96 changed each body's record).
#[test]
fn a_schema_95_save_is_refused() {
    let (_w, _flora, fauna, _hounds) = hunt_scene(2);
    let bytes = fauna.save();
    assert_ne!(crate::snapshot::SCHEMA, 95, "fixture: the schema moved past 95");
    assert!(Fauna::load(&bytes).is_ok(), "fixture: the save loads as written");
    let bytes = cubarium_voxel::statecodec::retag(&bytes, 95).expect("fixture: a named envelope");
    assert!(Fauna::load(&bytes).is_err(), "a schema-95 save loaded");
}

// ------------------------------------------------------------------ the barrier

/// **A hound that dies in a tick has no entry of any of the 15 S7b kinds after it**: its
/// tactical memory, lying-up flag, kickers, flush, host quest, hunt field, call records, … (the
/// death prunes were removed; several kinds were never pruned before). The entries are written
/// and synced a tick before, so only the barrier can drop them. Its packmates keep theirs.
#[test]
fn a_hound_that_dies_in_a_tick_leaves_no_entry_of_the_new_kinds() {
    let (w, mut flora, mut fauna, hounds) = hunt_scene(3);
    let g = arena_graph(&fauna, &w);
    for _ in 0..20 {
        fauna.step_with(&w, &mut flora, 1);
    }
    let dead = hounds[1];
    fill_s7b_kinds(&mut fauna, &g, dead);
    fauna.settle();
    assert!(left(&fauna, dead).len() == 15, "fixture: every kind held, {:?}", left(&fauna, dead));
    {
        let mut a = animal_mut(&mut fauna, dead);
        a.lifespan_ticks = 1;
        a.age_ticks = 5;
    }
    fauna.step_with(&w, &mut flora, 1);
    assert!(fauna.animals().iter().all(|a| a.id != dead), "fixture: the aged hound died");
    assert!(left(&fauna, dead).is_empty(), "the dead hound still has entries in {:?}", left(&fauna, dead));
    for &h in [hounds[0], hounds[2]].iter() {
        assert!(fauna.side().hounds.contains_key(&h), "packmate {h} keeps its tactical memory");
    }
    assert!(fauna.sides_agree());
}

/// **A despawn drops every S7b kind of the body and leaves the others' entries as they were**
/// (no tick runs: only the barrier acts), and an entry written for an id with no body is
/// dropped there too, every kind.
#[test]
fn a_despawn_drops_the_new_kinds_and_leaves_the_survivors_entries() {
    let (w, _flora, mut fauna, hounds) = hunt_scene(4);
    let g = arena_graph(&fauna, &w);
    for &h in &hounds {
        fill_s7b_kinds(&mut fauna, &g, h);
    }
    fauna.settle();
    fauna.settle();
    let kept: Vec<String> = [hounds[0], hounds[2]].iter().map(|&id| row(&fauna, id)).collect();
    fauna.lane(|cx| cx.animals.retain(|a| a.id != hounds[1]));
    let ghost = 9_999_999;
    fill_s7b_kinds(&mut fauna, &g, ghost);
    fauna.settle();
    assert!(left(&fauna, hounds[1]).is_empty(), "the removed hound still has entries in {:?}", left(&fauna, hounds[1]));
    assert!(left(&fauna, ghost).is_empty(), "the bodiless id still has entries in {:?}", left(&fauna, ghost));
    assert_eq!(vec![row(&fauna, hounds[0]), row(&fauna, hounds[2])], kept, "the survivors' entries are untouched");
    assert!(fauna.sides_agree());
}

// ------------------------------------------------------------------ host quests

/// Two free lanternjaws looking for a host (host quests), the one introduced first at
/// `first_x`, the other at `second_x`, a browser between them within both's contact radius,
/// one rider per host. Returns the fauna after one tick and the two riders' ids (first, second).
fn two_seekers(first_x: f64, second_x: f64, host_x: f64) -> (Fauna, u64, u64, u64) {
    let w = clock_off(9);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = awake_config();
    c.parasite_switch = true;
    c.parasite_max_per_host = 1;
    // Any host bears any rider; no rider is at its detach size.
    c.parasite_host_bear_per_day = 1e9;
    c.parasite_detach_body_fraction = 1.0;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let host = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    place(&mut f, host, host_x, LANE_Z, EAST);
    let r1 = introduce(&mut f, &w, Founder::Lanternjaw, StartingStores::FULL);
    place(&mut f, r1, first_x, LANE_Z, EAST);
    let r2 = introduce(&mut f, &w, Founder::Lanternjaw, StartingStores::FULL);
    place(&mut f, r2, second_x, LANE_Z, EAST);
    let radius = f.config.parasite_attach_radius_m;
    for r in [r1, r2] {
        let max = crate::body::effective_config(&f.config, &animal(&f, r)).body_max;
        animal_mut(&mut f, r).body = 0.5 * max;
        let a = animal(&f, r);
        assert!((a.pose.x - host_x).abs() < radius, "fixture: rider {r} within contact radius {radius} of the host");
        assert!(a.attached.is_none() && a.body < crate::body::effective_config(&f.config, &a).body_max, "fixture: a free rider under its detach size");
        let now = f.tick;
        f.side_mut(|s| { s.host_quests.insert(r, now + 100_000); });
    }
    f.settle();
    f.step_with(&w, &mut flora, 1);
    (f, host, r1, r2)
}

/// **Host quests resolve in id order** (a `BTreeMap`'s pass before S7b, sorted now): two
/// seekers in reach of one host that takes one rider; the lower id takes it, the other is
/// still looking. Swapping which position holds the lower id moves the host to it (the
/// outcome follows the id, not the place or the map's order).
#[test]
fn host_quests_resolve_in_id_order() {
    let host_x = 6.0;
    for (first_x, second_x) in [(host_x - 0.2, host_x + 0.2), (host_x + 0.2, host_x - 0.2)] {
        let (f, host, r1, r2) = two_seekers(first_x, second_x, host_x);
        assert!(r1 < r2, "fixture: ids rise with introduction");
        let (low, high) = (animal(&f, r1), animal(&f, r2));
        assert_eq!(low.attached, Some(crate::Attachment { host }), "riders at {first_x}/{second_x}: the lower id takes the host");
        assert_eq!(high.attached, None, "the higher id finds the host full");
        assert!(f.side().host_quests.contains_key(&r2) && !f.side().host_quests.contains_key(&r1), "the higher id is still looking, the lower's quest ended");
        assert_eq!(f.host_switches().made, 1);
    }
}

// ------------------------------------------------------------------ Own::table

/// **A decision reads another body's S7b kinds through `Own::table()` as they stood when it
/// began**: its claim rewriting the other hound's tactical memory and call records is not seen
/// by its own later reads and lands after it, on a frozen base (applied with the pass's
/// writes) and on a live one ([`Own::run`]: claims are deferred on either base, so the two
/// read the same things).
#[test]
fn a_decision_reads_other_bodies_new_kinds_as_they_stood_when_it_began() {
    let (_w, _flora, mut fauna, hounds) = hunt_scene(6);
    let (me, other) = (hounds[0], hounds[1]);
    let start = crate::Hound { target: Some(41), ..Default::default() };
    let rec = |tick: u64| crate::calls::Heard { records: vec![crate::calls::CallRecord { kind: 1, tick, ..Default::default() }] };
    fauna.side_mut(|s| { s.hounds.insert(other, start); });
    fauna.side_mut(|s| { s.heard.insert(other, rec(5)); });
    fauna.settle();
    let i = fauna.animals().iter().position(|a| a.id == me).unwrap();
    // A frozen base.
    let writes = {
        let mut o = Own::frozen(fauna.see(), i);
        assert_eq!(o.table().hounds().get(&other).and_then(|h| h.target), Some(41));
        claim!(o, move |f: &mut crate::live::Cx<'_>| {
            f.side.hounds.entry(other).or_default().target = Some(42);
            f.side.heard.insert(other, crate::calls::Heard { records: vec![crate::calls::CallRecord { kind: 1, tick: 6, ..Default::default() }] });
        });
        assert_eq!(o.table().hounds().get(&other).and_then(|h| h.target), Some(41), "a frozen decision's claim is not read back before the pass ends");
        assert_eq!(o.table().heard().get(&other), Some(&rec(5)));
        o.into_writes().ok().expect("not bailed")
    };
    assert_eq!(fauna.side().hounds.get(&other).and_then(|h| h.target), Some(41), "nothing lands before the applies");
    fauna.lane(|cx| crate::own::apply_all(cx, vec![writes]));
    assert_eq!(fauna.side().hounds.get(&other).and_then(|h| h.target), Some(42), "the claim lands with the applies");
    assert_eq!(fauna.side().heard.get(&other), Some(&rec(6)));
    fauna.settle();
    assert!(fauna.sides_agree(), "the other hound's component follows at the barrier");
    // A live base.
    fauna.lane(|cx| Own::run(cx, i, |o| {
        assert_eq!(o.table().hounds().get(&other).and_then(|h| h.target), Some(42));
        claim!(o, move |f: &mut crate::live::Cx<'_>| {
            f.side.hounds.entry(other).or_default().target = Some(43);
        });
        assert_eq!(o.table().hounds().get(&other).and_then(|h| h.target), Some(42), "a live decision's claim is deferred too");
    }));
    assert_eq!(fauna.side().hounds.get(&other).and_then(|h| h.target), Some(43), "and lands when it finishes");
    fauna.settle();
    assert!(fauna.sides_agree());
}

// ------------------------------------------------------------------ threads

/// **One thread and four leave the same state with hunts and calls in flight** (eleven bodies,
/// enough to split): every 10 ticks the rosters and every body's side state of every kind
/// agree, the components equal the table, and the saves are equal at the end. Non-vacuous: the
/// hounds held targets, call records and kicker memories over the run.
#[test]
fn one_and_four_threads_agree_with_hunts_and_calls_in_flight() {
    let (w, mut flora_1, mut fauna_1, hounds) = hunt_scene(5);
    let (_, mut flora_4, mut fauna_4, _) = hunt_scene(5);
    let (mut targets, mut records, mut teach) = (false, false, false);
    for tick in 0..100 {
        fauna_1.step_with(&w, &mut flora_1, 1);
        fauna_4.step_with(&w, &mut flora_4, 4);
        assert!(fauna_1.sides_agree() && fauna_4.sides_agree(), "tick {tick}: a component differs from the table");
        let t = &fauna_1.side();
        targets |= hounds.iter().any(|h| t.hounds.get(h).is_some_and(|m| m.target.is_some()));
        records |= t.heard.values().any(|h| !h.records.is_empty());
        teach |= !t.hound_teach.is_empty() && !t.pack_hint.is_empty();
        if tick % 10 == 9 {
            let ids: Vec<u64> = fauna_1.animals().iter().map(|a| a.id).collect();
            assert_eq!(ids, fauna_4.animals().iter().map(|a| a.id).collect::<Vec<_>>(), "tick {tick}: the rosters differ");
            for &id in &ids {
                assert_eq!(row(&fauna_1, id), row(&fauna_4, id), "tick {tick} body {id}: the side state differs at 1 and 4 threads");
            }
        }
    }
    assert!(targets && records && teach, "fixture: hunts {targets}, call records {records}, teach labels {teach}");
    assert!(fauna_1.save() == fauna_4.save(), "the saves differ at 1 and 4 threads");
}

// ------------------------------------------------------------------ route fields

/// **The hunters' route fields are side state, the packs' are not**: a hunter's field and a
/// pack's of the same number are cached apart (asking one never replaces the other); across
/// the barrier the pack field of a pack id with no body of that number is kept, while a
/// hunter's field for an id with no body is dropped (searched again), and a live hunter's is
/// kept and lives in its side kind.
#[test]
fn hunters_route_fields_live_in_the_side_kind_and_the_packs_in_their_map() {
    let (w, _flora, mut fauna, hounds) = hunt_scene(8);
    let g = arena_graph(&fauna, &w);
    let hunter = hounds[0];
    let ghost = 9_999_999;
    let ask = |f: &mut Fauna, which: FieldCache, id: u64, goal: usize| {
        let before = builds(f, which);
        f.route_field(which, &g, id, goal, 4);
        builds(f, which) > before
    };
    assert!(ask(&mut fauna, FieldCache::Hunt, hunter, 1), "a hunter's first ask searches");
    assert!(fauna.side().hunt_paths.contains_key(&hunter), "the hunter's field is in its side kind");
    assert!(ask(&mut fauna, FieldCache::Pack, hunter, 2), "a pack of the same number searches its own");
    assert!(!ask(&mut fauna, FieldCache::Hunt, hunter, 1), "the pack's field did not replace the hunter's");
    assert!(!ask(&mut fauna, FieldCache::Pack, hunter, 2), "nor the hunter's the pack's");
    assert!(ask(&mut fauna, FieldCache::Pack, ghost, 3));
    assert!(ask(&mut fauna, FieldCache::Hunt, ghost, 3));
    fauna.settle();
    assert!(!fauna.side().hunt_paths.contains_key(&ghost), "a hunt field of an id with no body is dropped at the barrier");
    assert!(ask(&mut fauna, FieldCache::Hunt, ghost, 3), "and searched again");
    assert!(!ask(&mut fauna, FieldCache::Pack, ghost, 3), "a pack's field is kept across the barrier (keyed by pack, not body)");
    assert!(!ask(&mut fauna, FieldCache::Hunt, hunter, 1), "a live hunter's field is kept across the barrier");
    fauna.settle();
    assert!(fauna.sides_agree());
}
