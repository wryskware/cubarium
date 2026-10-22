//! ASTRA-FIX-1 (implementer's checks; `design/7_Research/astra-fauna-ecs-review-2026-10-20.md`
//! D1, R1, R2): a save whose colony payload does not read or breaks the colony state's rules is
//! an `Err` on the public load path (`saved::decode_fauna` / `saved::decode`), never a panic in
//! `Sim::new`, and a refusal installs nothing; other extensions stay opaque; the colony state
//! survives every public round trip (save/load, a load still pending its codec, the owner's
//! `Clone`), and the owner's serde document is the core only, as documented.
//!
//! The malformed payloads are written through a mirror of the colony save's layout (its field
//! names, written by `cubarium_voxel::statecodec`); the valid one is checked to read and save
//! back byte for byte, so the mirror is the codec's layout.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{
    Building, BuildingKind, Buildings, Carry, Colonist, ColonyIds, Item, Items, Job, Load, LooseItem, Needs, PLACEHOLDER_COLONY, SAVE_NAME, Target,
    colonist, colonists,
};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig, saved};
use serde::Serialize;

fn flat_world() -> World {
    let (w, d) = (24, 8);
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

/// Four founder bodies on the plain, no colony state.
fn bare(world: &World) -> (Fauna, Vec<u64>) {
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    let mut ids = Vec::new();
    for (k, founder) in [Founder::Blind, Founder::Browser, Founder::Blind, Founder::Browser].into_iter().enumerate() {
        let x = 3 + 5 * k as i64;
        assert!(fauna.apply(world, FaunaCommand::IntroduceFounder { x, z: 4, founder, stores: StartingStores::FULL, heading_rad: 0.0 }));
        ids.push(fauna.view().animals.iter().map(|a| a.id).max().unwrap());
    }
    (fauna, ids)
}

// ------------------------------------------------------------------ the payload's mirror

#[derive(Serialize, Clone)]
struct Rec {
    id: u64,
    colonist: Colonist,
    job: Job,
    carry: Carry,
    needs: Needs,
}

#[derive(Serialize, Clone)]
struct StoreW {
    id: u64,
    colony: u64,
    building: u64,
    held: Vec<(Item, f64)>,
}

#[derive(Serialize, Clone)]
struct SaveW {
    schema: u32,
    bodies: Vec<Rec>,
    ids: ColonyIds,
    items: Items,
    stores: Vec<StoreW>,
    buildings: Buildings,
    claims: Vec<(Target, u64)>,
}

fn rec(id: u64) -> Rec {
    Rec {
        id,
        colonist: Colonist { colony: PLACEHOLDER_COLONY },
        job: Job::Idle,
        carry: Carry { load: Some(Load { item: Item::Wood, kg: 1.5 }) },
        needs: Needs { hunger: 0.25, rest: 0.5, fear: 0.0 },
    }
}

/// A valid colony: two colonists, a loose item (id 1), a store (id 3) in a building (id 2),
/// the item claimed by the first colonist, the next id 10.
fn valid(ids: &[u64]) -> SaveW {
    SaveW {
        schema: cubarium_voxel_colony::COLONY_SCHEMA,
        bodies: vec![rec(ids[1]), rec(ids[3])],
        ids: ColonyIds { next: 10 },
        items: Items(vec![LooseItem { id: 1, load: Load { item: Item::Fruit, kg: 0.5 }, at: [1.0, 0.75, 1.0] }]),
        stores: vec![StoreW { id: 3, colony: PLACEHOLDER_COLONY, building: 2, held: vec![(Item::Fruit, 1.0), (Item::Wood, 2.0)] }],
        buildings: Buildings(vec![Building { id: 2, colony: PLACEHOLDER_COLONY, kind: BuildingKind::Store, at: [2.0, 0.75, 1.0] }]),
        claims: vec![(Target::Item(1), ids[1])],
    }
}

fn payload(s: &SaveW) -> Vec<u8> {
    cubarium_voxel::statecodec::encode(s)
}

/// A fauna file: the core's envelope and an extension trailer of `exts` as given.
fn file(core: &[u8], exts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = core.to_vec();
    let exts: Vec<(String, Vec<u8>)> = exts.iter().map(|(n, b)| (n.to_string(), b.clone())).collect();
    out.extend(cubarium_voxel_fauna::trailer(&exts));
    out
}

struct Fixture {
    world: World,
    core: Vec<u8>,
    ids: Vec<u64>,
}

fn fixture() -> Fixture {
    let world = flat_world();
    let (fauna, ids) = bare(&world);
    let core = fauna.save_core_only();
    Fixture { world, core, ids }
}

/// The file `bytes` is refused on the public load paths with a reason naming `needle`, and a
/// bare load that tries the colony layer gets an `Err` and installs nothing.
fn refused(fx: &Fixture, bytes: &[u8], needle: &str, case: &str) {
    let e = saved::decode_fauna(bytes).err().unwrap_or_else(|| panic!("{case}: decode_fauna accepted it"));
    let why = format!("{e:#}");
    assert!(why.contains(needle), "{case}: the reason names {needle:?}: {why}");
    let flora = cubarium_voxel_flora::snapshot::encode(&Flora::new(FloraConfig::default()));
    assert!(saved::decode(&fx.world.save(), &flora, bytes, &[]).is_err(), "{case}: saved::decode refuses it");
    let mut f = Fauna::load(bytes).unwrap_or_else(|e| panic!("{case}: the envelope itself reads: {e:#}"));
    assert!(cubarium_voxel_colony::install(&mut f).is_err(), "{case}: install refuses it");
    assert!(!f.has_save_ext(SAVE_NAME), "{case}: no codec installed");
    assert!(colonists(&f).is_empty(), "{case}: no colonist components installed");
    assert!(f.ecs().get_resource::<ColonyIds>().is_none() && f.ecs().get_resource::<Items>().is_none(), "{case}: no colony resources installed");
    assert_eq!(f.save(), bytes, "{case}: the refused bytes stay pending, saved back unchanged");
}

#[test]
fn the_mirror_is_the_codecs_layout_and_a_valid_colony_loads_into_a_sim() {
    let fx = fixture();
    let bytes = file(&fx.core, &[(SAVE_NAME, payload(&valid(&fx.ids)))]);
    let fauna = saved::decode_fauna(&bytes).expect("a valid colony loads");
    assert_eq!(fauna.save(), bytes, "it saves back byte for byte");
    assert_eq!(colonists(&fauna).iter().map(|c| c.0).collect::<Vec<_>>(), vec![fx.ids[1], fx.ids[3]]);
    let mut sim = Sim::new(fx.world.clone(), Flora::new(FloraConfig::default()), fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.step();
    assert_eq!(colonists(sim.fauna()).len(), 2);
}

#[test]
fn bad_colony_bytes_are_an_err_on_the_load_path_and_install_nothing() {
    let fx = fixture();
    let good = payload(&valid(&fx.ids));
    refused(&fx, &file(&fx.core, &[(SAVE_NAME, good[..good.len() - 3].to_vec())]), "does not read", "truncated");
    let mut s = valid(&fx.ids);
    s.schema += 1;
    refused(&fx, &file(&fx.core, &[(SAVE_NAME, payload(&s))]), "schema", "another colony schema");
}

/// The parent's call (ASTRA-FIX-1, with ECS-C-TESTS-1's repro): a colonist whose body no longer
/// stands died while no codec was installed; the load drops its record and its claims, counts
/// it, and loads the rest.
#[test]
fn a_colonist_whose_body_is_gone_is_dropped_with_its_claims() {
    let fx = fixture();
    let mut s = valid(&fx.ids);
    s.bodies.push(rec(9_999_999));
    s.claims.insert(0, (Target::Animal(fx.ids[0]), 9_999_999));
    let fauna = saved::decode_fauna(&file(&fx.core, &[(SAVE_NAME, payload(&s))])).expect("a dead colonist does not stop the load");
    assert_eq!(colonists(&fauna).iter().map(|c| c.0).collect::<Vec<_>>(), vec![fx.ids[1], fx.ids[3]], "the standing colonists load");
    assert_eq!(fauna.ecs().resource::<cubarium_voxel_colony::ColonyPass>().dropped_on_load, 1, "the dropped record is counted");
    let claims = &fauna.ecs().resource::<cubarium_voxel_colony::Claims>().0;
    assert_eq!(claims.iter().map(|(t, by)| (*t, *by)).collect::<Vec<_>>(), vec![(Target::Item(1), fx.ids[1])], "its claim went with it");
    // What it saves now loads again with nothing dropped.
    let again = saved::decode_fauna(&fauna.save()).unwrap();
    assert_eq!(again.ecs().resource::<cubarium_voxel_colony::ColonyPass>().dropped_on_load, 0);
}

#[test]
fn a_colony_state_that_breaks_its_rules_is_refused_before_anything_is_installed() {
    let fx = fixture();
    let ids = fx.ids.clone();
    type Edit = Box<dyn Fn(&mut SaveW)>;
    let cases: Vec<(&str, &str, Edit)> = vec![
        ("two records for one body", "colonists", Box::new(move |s| s.bodies = vec![rec(ids[1]), rec(ids[1])])),
        ("colonists out of order", "colonists", {
            let ids = fx.ids.clone();
            Box::new(move |s| s.bodies = vec![rec(ids[3]), rec(ids[1])])
        }),
        ("a negative carried mass", "carries", Box::new(|s| s.bodies[0].carry.load.as_mut().unwrap().kg = -1.0)),
        ("a NaN carried mass", "carries", Box::new(|s| s.bodies[0].carry.load.as_mut().unwrap().kg = f64::NAN)),
        ("a need above 1", "needs", Box::new(|s| s.bodies[1].needs.hunger = 1.5)),
        ("a need below 0", "needs", Box::new(|s| s.bodies[1].needs.fear = -0.1)),
        ("a NaN need", "needs", Box::new(|s| s.bodies[1].needs.rest = f64::NAN)),
        ("items out of order", "loose items", Box::new(|s| {
            let mut late = s.items.0[0];
            late.id = 5;
            s.items.0.insert(0, late);
        })),
        ("one item id twice", "loose items", Box::new(|s| {
            let again = s.items.0[0];
            s.items.0.push(again);
        })),
        ("a negative item mass", "item 1", Box::new(|s| s.items.0[0].load.kg = -0.5)),
        ("an item at infinity", "item 1", Box::new(|s| s.items.0[0].at[1] = f64::INFINITY)),
        ("the next id not above every id", "next id", Box::new(|s| s.ids.next = 3)),
        ("a store in no building", "building 7", Box::new(|s| s.stores[0].building = 7)),
        ("a store holding one item twice", "twice", Box::new(|s| s.stores[0].held = vec![(Item::Wood, 1.0), (Item::Wood, 2.0)])),
        ("a store's items out of order", "twice or out of order", Box::new(|s| s.stores[0].held = vec![(Item::Wood, 1.0), (Item::Fruit, 2.0)])),
        ("a negative held mass", "store 3", Box::new(|s| s.stores[0].held[1].1 = -2.0)),
        ("an item and a building sharing an id", "share an id", Box::new(|s| {
            s.buildings.0[0].id = 1;
            s.stores[0].building = 1;
        })),
        ("a claim by a body that is not a colonist", "not a colonist", {
            let ids = fx.ids.clone();
            Box::new(move |s| s.claims = vec![(Target::Item(1), ids[0])])
        }),
        ("a claim on an item that is not there", "item 4", Box::new(|s| s.claims[0].0 = Target::Item(4))),
        ("one target claimed twice", "twice or out of order", Box::new(|s| {
            let again = s.claims[0];
            s.claims.push(again);
        })),
    ];
    for (case, needle, edit) in cases {
        let mut s = valid(&fx.ids);
        edit(&mut s);
        refused(&fx, &file(&fx.core, &[(SAVE_NAME, payload(&s))]), needle, case);
    }
}

#[test]
fn two_extensions_under_one_name_are_refused_and_an_unknown_one_stays_opaque() {
    let fx = fixture();
    let good = payload(&valid(&fx.ids));
    let twice = file(&fx.core, &[(SAVE_NAME, good.clone()), (SAVE_NAME, good.clone())]);
    let e = Fauna::load(&twice).err().expect("two extensions under one name are refused");
    assert!(format!("{e:#}").contains("twice or out of order"), "{e:#}");
    assert!(saved::decode_fauna(&twice).is_err());
    // An extension no codec here knows is kept and saved back as it came.
    let other = file(&fx.core, &[(SAVE_NAME, good), ("zz-other", vec![7, 7, 7])]);
    let fauna = saved::decode_fauna(&other).expect("an unknown extension does not stop the load");
    assert!(!fauna.has_save_ext("zz-other"));
    assert_eq!(fauna.save(), other, "its bytes ride through unchanged");
    assert_eq!(colonists(&fauna).len(), 2, "and the colony beside it loads");
}

/// R1: a layer with a colonist carrying a load and colony resources keeps them through every
/// public round trip.
#[test]
fn colony_state_survives_every_public_round_trip() {
    let world = flat_world();
    let (mut fauna, ids) = bare(&world);
    cubarium_voxel_colony::make_colonist(&mut fauna, ids[2]).unwrap();
    {
        let e = fauna.ecs().resource::<cubarium_voxel_fauna::ecs::IdIndex>().get(ids[2]).unwrap();
        let w = fauna.ecs_mut();
        w.get_mut::<Carry>(e).unwrap().load = Some(Load { item: Item::Stone, kg: 3.0 });
        w.resource_mut::<ColonyIds>().next = 4;
        w.resource_mut::<Items>().0.push(LooseItem { id: 3, load: Load { item: Item::Meat, kg: 0.2 }, at: [1.0, 0.75, 1.0] });
    }
    let want = colonist(&fauna, ids[2]).unwrap();
    let items = fauna.ecs().resource::<Items>().clone();
    let saved_bytes = fauna.save();
    assert_ne!(saved_bytes, fauna.save_core_only(), "the colony state is in the save");
    let has_all = |f: &Fauna, how: &str| {
        assert_eq!(colonist(f, ids[2]), Some(want), "{how}: the colonist's components");
        assert_eq!(f.ecs().get_resource::<Items>(), Some(&items), "{how}: the colony's resources");
        assert_eq!(f.save(), saved_bytes, "{how}: the same save");
    };
    // Save → load through the sim's loader.
    has_all(&saved::decode_fauna(&saved_bytes).unwrap(), "save, decode_fauna");
    // Save → bare load (its codec not installed yet): pending, saved back, cloned, then read.
    let pending = Fauna::load(&saved_bytes).unwrap();
    assert_eq!(pending.save(), saved_bytes, "a pending extension saves back");
    let mut pending_copy = pending.clone();
    assert_eq!(pending_copy.save(), saved_bytes, "a clone keeps the pending bytes");
    cubarium_voxel_colony::install(&mut pending_copy).unwrap();
    has_all(&pending_copy, "bare load, clone, install");
    // The owner's clone.
    has_all(&fauna.clone(), "owner clone");
    // The owner's serde document is the core only, as documented: not a save.
    let doc = serde_json::to_string(&fauna).unwrap();
    let back: Fauna = serde_json::from_str(&doc).unwrap();
    assert!(colonist(&back, ids[2]).is_none(), "the serde document carries no colonist");
    assert_eq!(back.save(), back.save_core_only(), "nor any extension state to save");
}
