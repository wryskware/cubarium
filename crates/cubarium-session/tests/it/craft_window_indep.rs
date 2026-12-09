//! CRAFT-SIM-TESTS (independent of the implementer's `craft_window.rs`, written without reading
//! it): the colony window's reads and edits through the session, as the contract
//! `/build/scratch/COLONY-WINDOW/interface.md` gives them:
//! - `query("colony")`'s `crafting`: absent with no crafting building; one row per grill and
//!   workbench, built or not, with its recipe and its order (`mode`, `count`, `made`,
//!   `remaining`: make, still to make; keep, how many short of N the stores are now);
//! - the edits `craft` (make N, replacing any order), `craft_keep` (keep N) and `craft_cancel`
//!   through the session's edit channel; a refused one answers with a reason and changes nothing;
//! - `query("building_at", {"cell": [x, y, z]})`: the building whose cells, or whose model's
//!   footprint (a workbench's `bench_x × bench_z`, a store's `store_x × store_z`, a grill's 5 × 5
//!   from its origin corner), hold the cell; else null.
//!
//! Paused and with no colonist, so nothing works the orders while they are read. Every knob a
//! check reads is set here.

use std::time::Duration;

use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::colony;
use colony::query::EditReply;
use colony::{BuildingKind, Stock};
use serde_json::{Value, json};

const W: u32 = 32;
const D: u32 = 12;
const V: f64 = 0.25;
const STORE: [u32; 3] = [2, 1, 2];
const BENCH: [u32; 3] = [10, 1, 4];
const GRILL: [u32; 3] = [20, 1, 4];

fn config() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    let k = &mut cfg.settlement;
    (k.dig.bench_x, k.dig.bench_z, k.dig.store_x, k.dig.store_z) = (3, 2, 2, 2);
    k.wood_meat.cook_s = 30.0;
    k.wood_meat.meal_water_m3 = 0.0008;
    k.wood_meat.spear_s = 90.0;
    cfg
}

struct Yard {
    session: Session,
    store_building: u64,
    bench: Option<u64>,
    grill: Option<u64>,
}

/// Rock at y = 0, soil at y = 1; a store at `STORE` holding one spear; with `buildings`, a built
/// workbench (no cells: a modelled one) at `BENCH` and a grill blueprint at `GRILL`.
fn yard(buildings: bool) -> Yard {
    let mut wc = Config { width: W, height: 16, depth: D, voxel_m: V, ..Default::default() };
    wc.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(wc);
    for z in 0..D {
        for x in 0..W {
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 0, z, material: Material::Rock });
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    let mut fauna = Fauna::new(config());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    let store_building = colony::place_building(&mut fauna, BuildingKind::Store, STORE, Vec::new(), 100.0).unwrap();
    let store = colony::state(&fauna).buildings.get(store_building).unwrap().store.unwrap();
    let spear = Stock::Spears(vec![colony::stock::Spear { wood: Taken { organic: 0.5, mineral: 0.05, energy: 5.0 }, stone: 1, parcels: Vec::new() }]);
    let at = colony::state(&fauna).stores.get(store).unwrap().at;
    let item = colony::place_item(&mut fauna, spear, at).unwrap();
    {
        let mut s = fauna.ecs_mut().resource_mut::<colony::ColonyState>();
        let held = s.items.take(item).unwrap().stock;
        let lots = &mut s.stores.get_mut(store).unwrap().lots;
        lots.push(held);
        lots.sort_by_key(|h| h.stock.key());
    }
    let (mut bench, mut grill) = (None, None);
    if buildings {
        bench = Some(colony::place_building(&mut fauna, BuildingKind::Workbench, BENCH, Vec::new(), 0.0).unwrap());
        let bp = colony::blueprints::plan(fauna.config(), BuildingKind::Grill, GRILL, &world.view());
        grill = Some(colony::blueprints::place(&mut fauna, bp).unwrap());
    }
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora: Flora::new(FloraConfig::default()), fauna, label: "craft-window".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    Yard { session, store_building, bench, grill }
}

fn edit(s: &Session, op: Value) -> EditReply {
    serde_json::from_value(s.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

fn crafting(s: &Session) -> Option<Vec<Value>> {
    let reply = s.query("colony", &Value::Null).unwrap();
    reply.get("crafting").map(|c| c.as_array().expect("crafting is a list").clone())
}

fn row(s: &Session, id: u64) -> Value {
    crafting(s).unwrap_or_default().into_iter().find(|r| r["id"] == json!(id)).unwrap_or_else(|| panic!("no crafting row for {id}"))
}

fn building_at(s: &Session, cell: [i64; 3]) -> Value {
    s.query("building_at", &json!({ "cell": cell })).unwrap()
}

/// **`crafting` is absent with no crafting building, and lists each grill and workbench, built
/// or not.** A colony with only a store: no `crafting`. A grill blueprint and a workbench
/// placed through the edit channel: two rows, unbuilt, no order; the grill's recipe is a meal of
/// meat and wood (items) and 0.8 l of water over 0.5 game minutes, the workbench's a spear of
/// wood (items) and stone (cells).
#[test]
fn crafting_rows_are_absent_without_crafting_buildings_and_one_per_grill_or_workbench() {
    let y = yard(false);
    let s = &y.session;
    assert_eq!(crafting(s), None, "no crafting buildings: no `crafting` field");
    let g = edit(s, json!({"op": "blueprint", "kind": "grill", "at": GRILL, "face": [0, 1, 0]}));
    assert!(g.ok, "a grill blueprint: {g:?}");
    let w = edit(s, json!({"op": "blueprint", "kind": "workbench", "at": BENCH, "face": [0, 1, 0]}));
    assert!(w.ok, "a workbench blueprint: {w:?}");
    let rows = crafting(s).expect("crafting rows");
    assert_eq!(rows.len(), 2, "one row per crafting building, the store none: {rows:#?}");
    let grill = row(s, g.id.unwrap());
    assert_eq!((grill["kind"].clone(), grill["built"].clone(), grill["order"].clone()), (json!("grill"), json!(false), Value::Null));
    let meal = &grill["recipes"][0];
    assert_eq!(meal["key"], json!("meal"));
    assert!((meal["work_min"].as_f64().unwrap() - 0.5).abs() < 1e-9, "cook_s 30 is half a game minute: {meal}");
    let takes: Vec<(String, String)> = meal["takes"].as_array().unwrap().iter().map(|t| (t["item"].as_str().unwrap().into(), t["unit"].as_str().unwrap().into())).collect();
    let want: Vec<(String, String)> = [("meat", "item"), ("wood", "item"), ("water", "l")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    assert_eq!(takes, want);
    let water = meal["takes"].as_array().unwrap().iter().find(|t| t["item"] == json!("water")).unwrap();
    assert!((water["amount"].as_f64().unwrap() - 0.8).abs() < 1e-9, "0.0008 m3 is 0.8 l: {water}");
    let bench = row(s, w.id.unwrap());
    assert_eq!(bench["kind"], json!("workbench"));
    let spear = &bench["recipes"][0];
    assert_eq!(spear["key"], json!("spear"));
    let units: Vec<(&str, &str)> = spear["takes"].as_array().unwrap().iter().map(|t| (t["item"].as_str().unwrap(), t["unit"].as_str().unwrap())).collect();
    assert_eq!(units, vec![("wood", "item"), ("stone", "cell")]);
}

/// **The window's edits set, replace and cancel a building's order, and a refused one changes
/// nothing.** At a built workbench, the store holding 1 spear: make 4 (make, 4, made 0, 4 left);
/// make 2 replaces it (2 left, not 6); keep 3 (keep, 3, made 0, 2 short: the stored spear
/// counts); cancel (no order). Refused, each with a reason: a second cancel, keep 0, keep at
/// the store; the order stays as it was.
#[test]
fn the_window_edits_set_replace_and_cancel_the_order() {
    let y = yard(true);
    let (s, bench) = (&y.session, y.bench.unwrap());
    let order = |s: &Session| row(s, bench)["order"].clone();
    let shown = |mode: &str, count: u32, made: u32, remaining: u32| json!({"recipe": "spear", "mode": mode, "count": count, "made": made, "remaining": remaining});
    assert_eq!(order(s), Value::Null, "fixture: no order");
    assert!(edit(s, json!({"op": "craft", "building": bench, "count": 4})).ok);
    assert_eq!(order(s), shown("make", 4, 0, 4));
    assert!(edit(s, json!({"op": "craft", "building": bench, "count": 2})).ok);
    assert_eq!(order(s), shown("make", 2, 0, 2), "make N replaces the order");
    assert!(edit(s, json!({"op": "craft_keep", "building": bench, "count": 3})).ok);
    assert_eq!(order(s), shown("keep", 3, 0, 2), "keep 3 with one spear stored is 2 short");
    let refused = |s: &Session, op: Value| {
        let r = edit(s, op.clone());
        assert!(!r.ok && r.error.as_deref().is_some_and(|e| !e.is_empty()), "{op} is refused with a reason: {r:?}");
    };
    refused(s, json!({"op": "craft_keep", "building": bench, "count": 0}));
    refused(s, json!({"op": "craft_keep", "building": y.store_building, "count": 2}));
    assert_eq!(order(s), shown("keep", 3, 0, 2), "a refused edit changes nothing");
    assert!(edit(s, json!({"op": "craft_cancel", "building": bench})).ok);
    assert_eq!(order(s), Value::Null, "cancel clears the order");
    refused(s, json!({"op": "craft_cancel", "building": bench}));
    assert_eq!(order(s), Value::Null);
}

/// **`building_at` finds a building by its cells or its model's footprint.** A modelled workbench
/// (no cells) at (10, 1, 4), 3 × 2: its origin and far corner one course up are it, the cells
/// just past each side are not. The store at (2, 1, 2), 2 × 2: its far corner. The grill
/// blueprint at (20, 1, 4): a ring stone and the open centre (no cell of it). Open ground: null.
#[test]
fn building_at_finds_a_building_by_its_cells_or_its_models_footprint() {
    let y = yard(true);
    let (s, bench, grill) = (&y.session, y.bench.unwrap(), y.grill.unwrap());
    let is = |cell: [i64; 3], id: u64, kind: &str, crafting: bool, store: bool| {
        assert_eq!(building_at(s, cell), json!({"id": id, "kind": kind, "crafting": crafting, "store": store}), "at {cell:?}");
    };
    is([10, 2, 4], bench, "workbench", true, false);
    is([12, 2, 5], bench, "workbench", true, false);
    assert_eq!(building_at(s, [13, 2, 4]), Value::Null, "past the bench's x side");
    assert_eq!(building_at(s, [10, 2, 6]), Value::Null, "past the bench's z side");
    is([3, 2, 3], y.store_building, "store", false, true);
    is([20, 2, 4], grill, "grill", true, false);
    is([22, 2, 6], grill, "grill", true, false);
    assert_eq!(building_at(s, [28, 2, 10]), Value::Null, "open ground");
    assert!(s.query("building_at", &json!({"cell": [1, 2]})).is_err(), "a malformed cell is refused");
}
