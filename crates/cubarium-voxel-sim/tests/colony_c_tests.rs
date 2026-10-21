//! ECS-C-TESTS-1: independent tests for ECS-S9 COLONY-SLOT (5fdf81ee): the colony pass's
//! slot in every schedule, the colonist's components through death, Clone, threads and
//! saves, and the colony save's refusals.
//!
//! Oracles are S9's stated rules, never today's output:
//! - one colony pass a tick on every schedule (chained, static, frozen water, overlapped) and
//!   thread count;
//! - `make_colonist` refuses a body that is not a founder lineage's (and leaves no state);
//! - a dead colonist's components go with its body: nothing is saved for it;
//! - a load keeps the colony bytes pending until the codec is installed, `Clone` carries
//!   them, a save writes them back unchanged;
//! - the codec refuses another `COLONY_SCHEMA` (and keeps the bytes pending) and drops a
//!   colonist whose body is gone (the parent's call, ASTRA-FIX-1), decoding refuses a
//!   malformed trailer;
//! - a colonist's world steps the same at one thread and several.
//!
//! Tiny flat worlds, explicit seeds. The trailer is located by its stated layout (postcard
//! `Vec<(String, Vec<u8>)>` after the envelope), checked before use.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{colonist, colonists, items, ColonyPass, Needs};
use cubarium_voxel_fauna::ecs::IdIndex;
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

/// `organic` of wood, nothing else (a test's stock; the old probe's kilograms).
fn wood(organic: f64) -> cubarium_voxel_colony::Stock {
    cubarium_voxel_colony::Stock::bio(cubarium_voxel_colony::BioFood::Wood, cubarium_voxel_flora::Taken { organic, mineral: 0.0, energy: 0.0 })
}

fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 6,
        depth: d,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Four founder bodies on a plain; `edit` may hand-edit the layer's document first.
fn layers(edit: impl FnOnce(&mut serde_json::Value, &[u64])) -> (World, Fauna, Vec<u64>) {
    let world = flat_world(24, 8);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for (k, founder) in [Founder::Blind, Founder::Browser, Founder::Blind, Founder::Browser].into_iter().enumerate() {
        let x = 3 + 5 * k as i64;
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z: 4, founder, stores: StartingStores::FULL, heading_rad: 0.0 }));
        ids.push(fauna.view().animals.iter().map(|a| a.id).max().unwrap());
    }
    let mut doc = serde_json::to_value(&fauna).expect("the layer as a document");
    // (The document carries the state, not the config: it reads back with the default one.)
    let same: Fauna = serde_json::from_value(doc.clone()).unwrap();
    assert!(same.save() == fauna.save(), "fixture: the document round trip is exact");
    edit(&mut doc, &ids);
    let mut fauna: Fauna = serde_json::from_value(doc).expect("the edited document reads");
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    (world, fauna, ids)
}

fn sim_of(world: World, fauna: Fauna, threads: usize, overlap: bool) -> Sim {
    Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads, overlap, water_every: 1 }, None)
}

fn sim(threads: usize, overlap: bool) -> (Sim, Vec<u64>) {
    let (w, f, ids) = layers(|_, _| {});
    (sim_of(w, f, threads, overlap), ids)
}

/// Set body `id`'s fields in the layer's document.
fn set_body(doc: &mut serde_json::Value, id: u64, fields: &[(&str, serde_json::Value)]) {
    let body = doc["animals"].as_array_mut().expect("the document's animals").iter_mut().find(|a| a["id"] == id).expect("the body");
    for (k, v) in fields {
        assert!(body.get(*k).is_some(), "fixture: the body has a field {k}");
        body[*k] = v.clone();
    }
}

fn pass(sim: &mut Sim) -> ColonyPass {
    *sim.ecs().resource::<ColonyPass>()
}

/// A colonist with non-default carry and needs, so a round trip is not of zeros.
fn load_up(sim: &mut Sim, id: u64) {
    sim.make_colonist(id).unwrap();
    let fauna = sim.fauna_mut();
    let e = fauna.ecs().resource::<IdIndex>().get(id).unwrap();
    fauna.ecs_mut().get_mut::<Needs>(e).unwrap().fear = 0.5;
    cubarium_voxel_colony::give_carry(fauna, id, wood(2.5)).unwrap();
    // Keep this lifecycle/save fixture in a body-driven phase: an idle carrier now
    // starts a delivery (or sets its load down), which is tested in colony_gather.
    use cubarium_voxel_colony::{Job, JobKind, Phase};
    cubarium_voxel_colony::set_job(fauna, id, Job { kind: JobKind::Haul, phase: Phase::Drinking, ..Job::default() }).unwrap();
}

// ------------------------------------------------------------------ the trailer

/// A postcard varint at `b[*at..]`.
fn varint(b: &[u8], at: &mut usize) -> usize {
    let (mut v, mut shift) = (0usize, 0);
    loop {
        let byte = b[*at];
        *at += 1;
        v |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return v;
        }
        shift += 7;
    }
}

/// `save` split as (core bytes, the colony blob), checking the trailer's stated layout: one
/// extension, named "colony", its blob running to the end.
fn split(save: &[u8], core: &[u8]) -> (Vec<u8>, Vec<u8>) {
    assert!(save.len() > core.len() && save[..core.len()] == *core, "fixture: the save is the core then a trailer");
    let t = &save[core.len()..];
    let mut at = 0;
    assert_eq!(varint(t, &mut at), 1, "fixture: one extension");
    let n = varint(t, &mut at);
    assert_eq!(&t[at..at + n], b"colony", "fixture: named colony");
    at += n;
    let len = varint(t, &mut at);
    assert_eq!(at + len, t.len(), "fixture: the blob runs to the end");
    (core.to_vec(), t[at..].to_vec())
}

fn varint_bytes(mut v: usize) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return out;
        }
        out.push(b | 0x80);
    }
}

/// `core` with a trailer holding `blob` under "colony".
fn join(core: &[u8], blob: &[u8]) -> Vec<u8> {
    let mut out = core.to_vec();
    out.extend(varint_bytes(1));
    out.extend(varint_bytes(6));
    out.extend(b"colony");
    out.extend(varint_bytes(blob.len()));
    out.extend(blob);
    out
}

/// A one-thread chained world with colonist `ids[1]`, stepped; its save and core save.
fn saved_colony() -> (Sim, Vec<u64>, Vec<u8>, Vec<u8>) {
    let (mut sim, ids) = sim(1, false);
    load_up(&mut sim, ids[1]);
    sim.step();
    let save = sim.fauna().save();
    let core = sim.fauna().save_core_only();
    (sim, ids, save, core)
}

// ------------------------------------------------------------------ the pass

/// **One colony pass a tick, reading the colonist, on every schedule and thread count**:
/// chained, static and frozen-water ticks and the overlapped tick, at 1, 2 and 4 threads.
/// Catches a pass run twice (inline and as a system) or skipped on any of them.
#[test]
fn one_colony_pass_a_tick_on_every_schedule_and_thread_count() {
    for threads in [1, 2, 4] {
        for overlap in [false, true] {
            for mode in [ScheduleMode::Live, ScheduleMode::Static, ScheduleMode::FrozenWater] {
                let (mut sim, ids) = sim(threads, overlap);
                sim.set_mode(mode);
                sim.make_colonist(ids[2]).unwrap();
                let before = pass(&mut sim).runs;
                for t in 1..=3 {
                    sim.step();
                    let now = pass(&mut sim);
                    assert_eq!(now.runs - before, t, "threads {threads} overlap {overlap} {mode:?} tick {t}: one pass a tick");
                    assert_eq!(now.colonists, 1, "threads {threads} overlap {overlap} {mode:?}: the colonist read");
                }
            }
        }
    }
}

// ------------------------------------------------------------------ make_colonist

/// **`make_colonist` refuses a body that is not a founder lineage's**, and the refusal leaves
/// no colony state (the save is the core's). A body introduced since the last tick (no entity
/// yet) is taken.
#[test]
fn make_colonist_refuses_a_non_founder_body_and_takes_a_body_placed_since_the_tick() {
    let (w, f, ids) = layers(|doc, ids| set_body(doc, ids[0], &[("founder", serde_json::Value::Null)]));
    // (Before any step: a body with no lineage does not outlive the first tick on this config.)
    let mut sim = sim_of(w, f, 1, false);
    assert!(sim.fauna().view().animals.iter().any(|a| a.id == ids[0] && a.founder.is_none()), "fixture: a body with no lineage");
    assert!(sim.make_colonist(ids[0]).is_err(), "a body with no founder lineage is refused");
    assert!(colonists(sim.fauna()).is_empty());
    assert!(sim.fauna().save() == sim.fauna().save_core_only(), "a refusal leaves nothing to save");
    // A body placed between ticks has no entity until the next sync; make_colonist gives it one.
    let placed = sim.with_layers_mut(|w, _, fa| {
        assert!(fa.apply(w, FaunaCommand::IntroduceFounder { x: 20, z: 4, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
        fa.view().animals.iter().map(|a| a.id).max().unwrap()
    });
    sim.make_colonist(placed).expect("a body placed since the last tick");
    sim.step();
    assert_eq!(colonists(sim.fauna()).iter().map(|c| c.0).collect::<Vec<_>>(), vec![placed]);
    assert_eq!(pass(&mut sim).colonists, 1);
}

// ------------------------------------------------------------------ death

/// **A colonist that dies takes its components with it**: after the tick it dies in, no
/// colonist stands, no entity holds colony components and the pass reads none. Its load stays
/// (ECS-C-TESTS-6: the items' mass is kept), set down as a loose item, the only colony state
/// left; a clone saves the same bytes.
#[test]
fn a_colonist_that_dies_leaves_no_colony_state() {
    let (w, f, ids) = layers(|doc, ids| set_body(doc, ids[3], &[("lifespan_ticks", 4.into()), ("age_ticks", 0.into())]));
    let mut sim = sim_of(w, f, 1, false);
    load_up(&mut sim, ids[3]);
    let mut died = false;
    for _ in 0..12 {
        sim.step();
        if !sim.fauna().view().animals.iter().any(|a| a.id == ids[3]) {
            died = true;
            break;
        }
    }
    assert!(died, "fixture: the colonist died of age");
    assert!(colonists(sim.fauna()).is_empty());
    assert!(colonist(sim.fauna(), ids[3]).is_none());
    let mut q = sim.fauna_mut().ecs_mut().query::<&cubarium_voxel_colony::Colonist>();
    let left = q.iter(sim.fauna().ecs()).count();
    assert_eq!(left, 0, "an entity still holds a Colonist");
    sim.step();
    assert_eq!(pass(&mut sim).colonists, 0);
    let loose: Vec<cubarium_voxel_colony::Stock> = items(sim.fauna()).iter().map(|i| i.stock.stock.clone()).collect();
    assert_eq!(loose, vec![wood(2.5)], "its load set down, mass kept");
    assert!(cubarium_voxel_colony::claims(sim.fauna()).is_empty(), "no claim left");
    assert!(sim.fauna().save() != sim.fauna().save_core_only(), "the set-down load is colony state");
    assert!(sim.fauna().clone().save() == sim.fauna().save(), "a clone saves the same");
}

// ------------------------------------------------------------------ pending bytes, refusals

/// **Unclaimed colony bytes ride a bare load's `Clone`, save back unchanged, and are read
/// when the codec is installed on the copy.**
#[test]
fn pending_colony_bytes_ride_clone_and_are_read_on_install() {
    let (sim, ids, save, _) = saved_colony();
    let bare = Fauna::load(&save).unwrap();
    let mut copy = bare.clone();
    assert!(copy.save() == save, "the clone saves the pending bytes");
    cubarium_voxel_colony::install(&mut copy).expect("the codec reads the pending bytes");
    assert_eq!(colonist(&copy, ids[1]), colonist(sim.fauna(), ids[1]));
    assert_eq!(colonist(&copy, ids[1]).unwrap().2.load.map(|h| h.stock), Some(wood(2.5)));
    assert!(copy.save() == save);
}

/// **Another `COLONY_SCHEMA` is refused** and the bytes stay pending (saved back unchanged).
/// (How `Sim::new` refuses them, a panic today, is Astra's D1 and not pinned here.)
#[test]
fn another_colony_schema_is_refused_and_kept_pending() {
    let (_sim, _ids, save, core) = saved_colony();
    let (core, mut blob) = split(&save, &core);
    assert_eq!(blob[0] as u32, cubarium_voxel_colony::COLONY_SCHEMA, "fixture: the blob leads with its schema");
    blob[0] += 1;
    let bytes = join(&core, &blob);
    let mut bare = Fauna::load(&bytes).expect("the animal layer reads; the colony bytes wait");
    assert!(cubarium_voxel_colony::install(&mut bare).is_err(), "another colony schema was read");
    assert!(!bare.has_save_ext(cubarium_voxel_colony::SAVE_NAME), "a refused codec is not installed");
    assert!(bare.save() == bytes, "the refused bytes are kept pending, unchanged");
}

/// **A colony save naming a colonist whose body is gone drops it** (the parent's call,
/// ASTRA-FIX-1: a dead colonist; this case was a refusal under S9's first rule): the colony
/// bytes of a world with colonist X after the core of the same world without X.
#[test]
fn a_colonist_without_its_body_is_dropped() {
    let (mut sim, ids, save, core) = saved_colony();
    let (_, blob) = split(&save, &core);
    sim.with_layers_mut(|w, fl, fa| cubarium_voxel_sim::edit::Edit::new(w, fl, fa).remove_animal(ids[1])).unwrap();
    sim.step();
    let without = sim.fauna().save_core_only();
    let bytes = join(&without, &blob);
    let mut bare = Fauna::load(&bytes).expect("the animal layer reads");
    assert!(cubarium_voxel_colony::install(&mut bare).is_ok(), "a colonist with no body is dropped, not refused");
    assert!(colonists(&bare).is_empty());
}

/// **A malformed trailer is refused by the load** (not a panic): garbage after the envelope,
/// a truncated trailer, bytes after a whole trailer.
#[test]
fn a_malformed_trailer_is_refused() {
    let (_sim, _ids, save, core) = saved_colony();
    let mut cases: Vec<(&str, Vec<u8>)> = Vec::new();
    cases.push(("garbage", [core.as_slice(), &[0xff, 0xff, 0xff]].concat()));
    cases.push(("truncated", save[..save.len() - 1].to_vec()));
    cases.push(("trailing", [save.as_slice(), &[0]].concat()));
    for (name, bytes) in cases {
        let got = std::panic::catch_unwind(|| Fauna::load(&bytes).is_err());
        assert_eq!(got.ok(), Some(true), "{name}: a malformed trailer was not refused (or panicked)");
    }
}

/// **Colony bytes a tool kept pending must still read after the tool stepped the world**: a
/// bare load (no colony codec) whose colonist dies, saved, then loaded with the codec. The
/// stated rules (bytes no codec claimed are saved back unchanged; a colonist whose body is
/// gone was refused; `Sim::new` panics on a refusal) together made that world unloadable.
/// Fixed in ASTRA-FIX-1: the codec drops a colonist whose body is gone.
#[test]
fn a_bare_tool_that_steps_past_a_colonists_death_saves_a_loadable_world() {
    let (w, f, ids) = layers(|doc, ids| set_body(doc, ids[3], &[("lifespan_ticks", 6.into()), ("age_ticks", 0.into())]));
    let mut sim = sim_of(w, f, 1, false);
    load_up(&mut sim, ids[3]);
    let mut bare = Fauna::load(&sim.fauna().save()).unwrap();
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut bare);
    let world = sim.world().clone();
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..12 {
        bare.step_with(&world, &mut flora, 1);
    }
    assert!(bare.view().animals.iter().all(|a| a.id != ids[3]), "fixture: the colonist died");
    let mut again = Fauna::load(&bare.save()).unwrap();
    assert!(cubarium_voxel_colony::install(&mut again).is_ok(), "the world the bare tool saved does not load with the colony layer");
}

/// **A bare load refuses to lift a body while colony bytes wait for their codec** (Astra's
/// Phase C follow-up F1: a codec installed while the body was held read it as gone, and its
/// restore came back with no colony state and no load). The refusal changes nothing; once the
/// codec is installed the same lift and restore keep the colonist and its load.
#[test]
fn a_bare_load_refuses_a_lift_until_the_colony_codec_is_installed() {
    let (_sim, ids, save, _) = saved_colony();
    let mut bare = Fauna::load(&save).unwrap();
    let refused = bare.lift_body(ids[1]).expect_err("a bare load lifted a body past pending colony bytes");
    assert!(refused.contains(cubarium_voxel_colony::SAVE_NAME), "{refused}");
    assert!(bare.save() == save, "the refused lift changed the layer");
    cubarium_voxel_colony::install(&mut bare).unwrap();
    let before = colonist(&bare, ids[1]).expect("fixture: a colonist after the install");
    let held = bare.lift_body(ids[1]).unwrap();
    bare.restore(held);
    assert_eq!(colonist(&bare, ids[1]), Some(before.clone()), "the lift lost colony state");
    assert_eq!(before.2.load.clone().map(|h| h.stock), Some(wood(2.5)), "fixture: it carries its load");
}

// ------------------------------------------------------------------ threads

/// **A colonist's world steps the same at one thread and four**, chained and overlapped: the
/// whole animal layer's save (the colony trailer included) and the colonist's components.
#[test]
fn a_colonists_world_is_the_same_at_one_thread_and_four() {
    for overlap in [false, true] {
        let (mut one, ids) = sim(1, overlap);
        let (mut four, _) = sim(4, overlap);
        load_up(&mut one, ids[0]);
        load_up(&mut four, ids[0]);
        for tick in 0..40 {
            one.step();
            four.step();
            if tick % 10 == 9 {
                assert!(one.fauna().save() == four.fauna().save(), "overlap {overlap} tick {tick}: the layers differ at 1 and 4 threads");
            }
        }
        assert!(one.fauna().save() != one.fauna().save_core_only(), "fixture: the colony state is in the save");
        assert_eq!(colonist(one.fauna(), ids[0]), colonist(four.fauna(), ids[0]));
    }
}

