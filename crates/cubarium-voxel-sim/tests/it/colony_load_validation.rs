//! ASTRA-FIX-1 (implementer's checks; `design/7_Research/astra-fauna-ecs-review-2026-10-20.md`
//! D1, R1, R2): a save whose colony payload does not read or breaks the colony state's rules is
//! an `Err` on the public load path (`saved::decode_fauna` / `saved::decode`), never a panic in
//! `Sim::new`, and a refusal installs nothing; other extensions stay opaque; the colony state
//! survives every public round trip (save/load, a load still pending its codec, the owner's
//! `Clone`), and the owner's serde document is the core only, as documented.
//!
//! The malformed payloads are written through the colony save's public layout
//! (`codec::ColonySave`, its field names written by `cubarium_voxel::statecodec`); the valid one
//! is checked to read and save back byte for byte. Colony P1 (CONTRACT) adds the owner graph's
//! rules: one owner per stock id, a store and its building naming each other, the terrain
//! queue, receipts and reservations.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::codec::{BodyRecord, ColonySave};
use cubarium_voxel_colony::ops::{Op, Outcome, Receipt, Request};
use cubarium_voxel_colony::{
    BioFood, Building, BuildingKind, Buildings, Carry, Colonist, ColonyIds, ColonyLedger, ColonyState, Held, Items, Job, LooseItem, Needs, PLACEHOLDER_COLONY,
    Reservation, SAVE_NAME, Stock, Store, Stores, Target, colonist, colonists,
};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::Taken;
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig, saved};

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

// ------------------------------------------------------------------ the payload

// Colony P1 (CONTRACT): the save's layout is the public `codec::ColonySave` (every map as its
// entries in key order); the valid one is checked to read and save back byte for byte.

fn bio(food: BioFood, organic: f64) -> Stock {
    Stock::bio(food, Taken { organic, mineral: 0.0, energy: 0.0 })
}

/// Body `id`'s pose in the fixture's layer (the codec saves a colonist's pose with it).
fn pose(id: u64) -> [f64; 3] {
    let (fauna, _) = bare(&flat_world());
    fauna.view().animal(id).map_or([1.5, 0.75, 1.0], |a| [a.pose.x, a.pose.y_m, a.pose.z])
}

/// Colonist `id` carrying 1.5 of wood as stock `stock`, at its body's pose.
fn rec(id: u64, stock: u64) -> BodyRecord {
    BodyRecord {
        id,
        colonist: Colonist { colony: PLACEHOLDER_COLONY },
        job: Job::idle(),
        carry: Carry { spear: None, load: Some(Held { id: stock, stock: bio(BioFood::Wood, 1.5) }) },
        needs: Needs { hunger: 0.25, rest: 0.5, fear: 0.0 },
        at: pose(id),
        wary: Default::default(),
        practice: Default::default(),
        urge: Default::default(),
    }
}

/// A valid colony: two colonists carrying stocks 4 and 5, a loose item (stock 1), a store (3) in
/// a store building (2) holding two lots (stocks 6 and 7), the item claimed by the first
/// colonist, the next id 10.
fn valid(ids: &[u64]) -> ColonySave {
    let store = Store {
        id: 3,
        colony: PLACEHOLDER_COLONY,
        building: 2,
        at: [2.0, 0.75, 1.0],
        capacity: 40.0,
        capacity_cells: 320.0,
        lots: vec![Held { id: 6, stock: bio(BioFood::Fruit, 1.0) }, Held { id: 7, stock: bio(BioFood::Wood, 2.0) }],
    };
    ColonySave {
        schema: cubarium_voxel_colony::COLONY_SCHEMA,
        bodies: vec![rec(ids[1], 4), rec(ids[3], 5)],
        ids: ColonyIds { next: 10 },
        items: Items(vec![LooseItem { stock: Held { id: 1, stock: bio(BioFood::Fruit, 0.5) }, at: [1.0, 0.75, 1.0] }]),
        stores: Stores(vec![store]),
        buildings: Buildings(vec![Building { id: 2, colony: PLACEHOLDER_COLONY, kind: BuildingKind::Store, origin: [8, 3, 4], cells: Vec::new(), complete: true, store: Some(3), craft: Default::default(), parts: Vec::new() }]),
        claims: vec![(Target::Item(1), ids[1])],
        reservations: Vec::new(),
        designations: Vec::new(),
        ops: Vec::new(),
        receipts: Vec::new(),
        queue: Vec::new(),
        next_flush_tick: 0,
        ledger: ColonyLedger::default(),
        haul_blocked: Default::default(),
        shunned: Vec::new(),
        stations: Default::default(),
        beacons: Default::default(),
        plan: Default::default(),
        piles: Default::default(),
        pile_next_try: 93,
        ship_goods_landed: Some(true),
        goals: Default::default(),
    }
}

fn payload(s: &ColonySave) -> Vec<u8> {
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
    assert!(f.ecs().get_resource::<ColonyState>().is_none(), "{case}: no colony resources installed");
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

/// The assignment pass sends a carried load home with a claim on the load's own stock id (its
/// resume claim): a save holding such a claim, by the colonist whose hands hold that stock,
/// loads and saves back byte for byte.
#[test]
fn a_claim_on_the_load_in_its_claimants_hands_loads() {
    let fx = fixture();
    let mut s = valid(&fx.ids);
    // ids[1] carries stock 4.
    s.claims = vec![(Target::Item(1), fx.ids[3]), (Target::Item(4), fx.ids[1])];
    let bytes = file(&fx.core, &[(SAVE_NAME, payload(&s))]);
    let fauna = saved::decode_fauna(&bytes).expect("a claim on the claimant's own load loads");
    assert_eq!(fauna.save(), bytes, "it saves back byte for byte");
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
/// it, and loads the rest. Colony P1 (Astra 11): its carry is set down loose at its saved pose,
/// under its own stock id, and counted.
#[test]
fn a_colonist_whose_body_is_gone_is_dropped_with_its_claims() {
    let fx = fixture();
    let mut s = valid(&fx.ids);
    s.bodies.push(rec(9_999_999, 8));
    s.claims.insert(0, (Target::Animal(fx.ids[0]), 9_999_999));
    let fauna = saved::decode_fauna(&file(&fx.core, &[(SAVE_NAME, payload(&s))])).expect("a dead colonist does not stop the load");
    assert_eq!(colonists(&fauna).iter().map(|c| c.0).collect::<Vec<_>>(), vec![fx.ids[1], fx.ids[3]], "the standing colonists load");
    let pass = cubarium_voxel_colony::pass(&fauna);
    assert_eq!((pass.dropped_on_load, pass.orphans_on_load), (1, 1), "the dropped record and its set-down carry are counted");
    let state = cubarium_voxel_colony::state(&fauna);
    assert_eq!(state.claims.0.iter().map(|(t, by)| (*t, *by)).collect::<Vec<_>>(), vec![(Target::Item(1), fx.ids[1])], "its claim went with it");
    let orphan = state.items.get(8).expect("its carry lies loose");
    assert_eq!((orphan.stock.stock.clone(), orphan.at), (bio(BioFood::Wood, 1.5), pose(9_999_999)), "where it was saved, whole");
    // What it saves now loads again with nothing dropped.
    let again = saved::decode_fauna(&fauna.save()).unwrap();
    assert_eq!(again.ecs().resource::<cubarium_voxel_colony::ColonyPass>().dropped_on_load, 0);
}

#[test]
fn a_colony_state_that_breaks_its_rules_is_refused_before_anything_is_installed() {
    let fx = fixture();
    let ids = fx.ids.clone();
    type Edit = Box<dyn Fn(&mut ColonySave)>;
    let carried = |s: &mut ColonySave, organic: f64| s.bodies[0].carry.load.as_mut().unwrap().stock = bio(BioFood::Wood, organic);
    let cases: Vec<(&str, &str, Edit)> = vec![
        ("two records for one body", "colonists", Box::new(move |s| s.bodies = vec![rec(ids[1], 4), rec(ids[1], 5)])),
        ("colonists out of order", "colonists", {
            let ids = fx.ids.clone();
            Box::new(move |s| s.bodies = vec![rec(ids[3], 4), rec(ids[1], 5)])
        }),
        ("a negative carried stock", "carry", Box::new(move |s| carried(s, -1.0))),
        ("a NaN carried stock", "carry", Box::new(move |s| carried(s, f64::NAN))),
        ("a need above 1", "needs", Box::new(|s| s.bodies[1].needs.hunger = 1.5)),
        ("a need below 0", "needs", Box::new(|s| s.bodies[1].needs.fear = -0.1)),
        ("a NaN need", "needs", Box::new(|s| s.bodies[1].needs.rest = f64::NAN)),
        ("items out of order", "loose items", Box::new(|s| {
            let mut late = s.items.0[0].clone();
            late.stock.id = 9;
            s.items.0.insert(0, late);
        })),
        ("one item id twice", "loose items", Box::new(|s| {
            let again = s.items.0[0].clone();
            s.items.0.push(again);
        })),
        ("a negative item stock", "a loose item", Box::new(|s| s.items.0[0].stock.stock = bio(BioFood::Fruit, -0.5))),
        ("an item at infinity", "item 1", Box::new(|s| s.items.0[0].at[1] = f64::INFINITY)),
        ("the next id not above every id", "next id", Box::new(|s| s.ids.next = 7)),
        ("a store in no building", "store 3", Box::new(|s| s.stores.0[0].building = 7)),
        ("a store holding one key twice", "key order", Box::new(|s| s.stores.0[0].lots[0].stock = bio(BioFood::Wood, 1.0))),
        ("a store's lots out of order", "key order", Box::new(|s| s.stores.0[0].lots.swap(0, 1))),
        ("a negative lot", "store 3", Box::new(|s| s.stores.0[0].lots[1].stock = bio(BioFood::Wood, -2.0))),
        ("an item and a building sharing an id", "id 1 is both", Box::new(|s| {
            s.buildings.0[0].id = 1;
            s.stores.0[0].building = 1;
        })),
        ("one stock in two owners", "id 6 is both", Box::new(|s| s.bodies[0].carry.load.as_mut().unwrap().id = 6)),
        ("a store building with no store", "has no store", Box::new(|s| {
            s.buildings.0[0].store = None;
            s.stores.0.clear();
        })),
        ("a claim by a body that is not a colonist", "not a colonist", {
            let ids = fx.ids.clone();
            Box::new(move |s| s.claims = vec![(Target::Item(1), ids[0])])
        }),
        // Stock 5 is in another colonist's hands (the claimant, ids[1], carries stock 4).
        ("a claim on an item that is neither loose nor in its claimant's hands", "item 5", Box::new(|s| s.claims[0].0 = Target::Item(5))),
        ("one target claimed twice", "claimed twice", Box::new(|s| {
            let again = s.claims[0];
            s.claims.push(again);
        })),
        ("a reservation by a body that is not a colonist", "not a colonist", {
            let ids = fx.ids.clone();
            Box::new(move |s| s.reservations = vec![(ids[0], Reservation { qty: 1.0, store: Some(3), room: 1.0, measure: Default::default(), cistern: None })])
        }),
        ("a reservation in a store that is not one", "store 8", {
            let ids = fx.ids.clone();
            Box::new(move |s| s.reservations = vec![(ids[1], Reservation { qty: 1.0, store: Some(8), room: 1.0, measure: Default::default(), cistern: None })])
        }),
        ("a queued op that is not pending", "not pending", Box::new(|s| s.queue = vec![8])),
        ("a pending terrain op not queued", "not queued", Box::new(|s| {
            let cell = Request::Cell { cell: [3, 2, 4], expect: Material::Soil, to: Material::Air };
            s.ops = vec![Op { id: 8, colonist: None, generation: 0, request: cell, at: [1.0, 0.75, 1.0], stock: None, tick: 0, deferred_since: None }];
        })),
        ("a receipt of an op not yet made", "not yet made", Box::new(|s| {
            s.receipts = vec![Receipt { op: 12, colonist: None, tick: 0, outcome: Outcome::Rejected(cubarium_voxel_colony::Reject::Cancelled) }];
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
    cubarium_voxel_colony::give_carry(&mut fauna, ids[2], bio(BioFood::Wood, 3.0)).unwrap();
    cubarium_voxel_colony::place_item(&mut fauna, bio(BioFood::Meat, 0.2), [1.0, 0.75, 1.0]).unwrap();
    let want = colonist(&fauna, ids[2]).unwrap();
    let items = cubarium_voxel_colony::state(&fauna);
    let saved_bytes = fauna.save();
    assert_ne!(saved_bytes, fauna.save_core_only(), "the colony state is in the save");
    let has_all = |f: &Fauna, how: &str| {
        assert_eq!(colonist(f, ids[2]), Some(want.clone()), "{how}: the colonist's components");
        assert_eq!(f.ecs().get_resource::<ColonyState>(), Some(&items), "{how}: the colony's resources");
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
