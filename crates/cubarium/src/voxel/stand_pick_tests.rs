//! PICK-STAND: the stand a drawn cell names ([`Stands::owner_id`], what the free camera's pick
//! reads under the cursor), and the session's `jobs_at` and `paint` fed that pick's real output:
//! a crown cell from the renderer's own stand grid, above and beside its root, with its stand id.
//!
//! Oracles: the flora's own stands (ids, sites) and the brief's rules (a stand target offers
//! the jobs its filters allow: fell, then gather on a fruiting tree; bare ground offers none).
#![forbid(unsafe_code)]

use super::*;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Command as VoxelCommand, Config, Material, World};
use cubarium_voxel_fauna::{Fauna, Founder, Placed, Spot};
use cubarium_voxel_flora::{Command, Flora, FloraConfig, PlantStage, Site};
use serde_json::{Value, json};
use std::time::Duration;

const W: u32 = 32;
const H: u32 = 32;
const D: u32 = 12;

/// Soil at y = 1 (support tops), bedrock under it.
fn world() -> World {
    let mut world = World::empty(Config { width: W, height: H, depth: D, voxel_m: 0.25, ..Config::default() });
    for z in 0..D {
        for x in 0..i64::from(W) {
            world.apply(VoxelCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(VoxelCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    world
}

/// The renderer packer's grid as the hosted renderer keeps it (change-only, owners tracked).
fn drawn(world: &World, flora: &Flora) -> Stands {
    let mut s = Stands::empty(W, H, D);
    s.set_incremental(true);
    s.track_owners();
    s.rebuild(&world.view(), flora.view());
    s
}

/// Every crown cell `s` draws for stand `id`, with x, y, z.
fn crown_cells(s: &Stands, id: u64) -> Vec<(u32, u32, u32)> {
    let mut v: Vec<_> = s
        .cells()
        .filter(|&(x, y, z)| matches!(s.at(i64::from(x), i64::from(y), z), Part::Crown { .. }) && s.owner_id(i64::from(x), y, z) == Some(id))
        .collect();
    v.sort_unstable();
    v
}

/// **A drawn cell names its stand by id, not by its place in the view**: three vaulttrees,
/// the first cleared, then the grid rebuilt (change-only and full); every cell the third
/// tree draws still names the third tree's id (its index in the view moved from 2 to 1),
/// no cell names the cleared one, and terrain names none.
#[test]
fn owner_id_names_the_stand_after_an_earlier_one_is_removed() {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let wood = FloraConfig::default().species(Species::Vaulttree).wood_max;
    for x in [4i64, 14, 24] {
        assert!(flora.apply(&world, Command::Seed { x, z: 6, species: Species::Vaulttree, wood }), "fixture: seed {x}");
    }
    let ids: Vec<u64> = [4u32, 14, 24].iter().map(|&x| flora.view().stand_at(Site { x, y: 1, z: 6 }).expect("fixture: stand").id).collect();
    for incremental in [true, false] {
        let mut s = Stands::empty(W, H, D);
        s.set_incremental(incremental);
        s.track_owners();
        s.rebuild(&world.view(), flora.view());
        assert!(!crown_cells(&s, ids[2]).is_empty(), "fixture: the third tree draws crown cells");
        let mut cleared = flora.clone();
        assert!(cleared.apply(&world, Command::Clear { x: 4, z: 6 }), "fixture: clear the first");
        s.rebuild(&world.view(), cleared.view());
        let third = crown_cells(&s, ids[2]);
        assert!(!third.is_empty(), "incremental {incremental}: the third tree's crown named after the clear");
        for (x, y, z) in s.cells() {
            assert_ne!(s.owner_id(i64::from(x), y, z), Some(ids[0]), "incremental {incremental}: ({x}, {y}, {z}) names the cleared stand");
        }
        // The third tree's root column holds its trunk, above the soil.
        assert_eq!(s.owner_id(24, 2, 6), Some(ids[2]), "incremental {incremental}: the trunk above the root");
        assert_eq!(s.owner_id(30, 1, 2), None, "terrain names no stand");
    }
}

/// The colony fixture: a fruiting vaulttree on (4, 1, 4), a colonist and a store.
fn colony(world: &mut World) -> (Flora, Fauna, u64) {
    let mut cfg = FloraConfig::default();
    cfg.vaulttree.flower_s = 0.0;
    cfg.vaulttree.fruit_rest_s = 0.0;
    cfg.vaulttree.fruit_drop_s = 1000.0;
    cfg.vaulttree.fruit_per_s = 1.0;
    cfg.vaulttree.fruit_cap = 0.01;
    cfg.vaulttree.pollination_floor = 1.0;
    let mut flora = Flora::new(cfg);
    let root = Site { x: 4, y: 1, z: 4 };
    flora.place_plant(world, Species::Vaulttree, root, PlantStage::Mature).unwrap();
    flora.stagger_founder_crops(world);
    let stand = flora.view().stand_at(root).unwrap();
    assert!(stand.fruit > 0.0, "fixture: the tree fruits");
    let id = stand.id;
    let mut fauna = Fauna::new(Default::default());
    cubarium_voxel_sim::colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(cubarium_voxel_sim::colony::Geometry::new(world.config()));
    let Placed::Body { id: body, .. } = fauna.place_body(world, &flora, Founder::Colonist, Spot::Face(Site { x: 8, y: 1, z: 6 }), Default::default()).unwrap() else {
        panic!("fixture: a body")
    };
    cubarium_voxel_sim::colony::make_colonist(&mut fauna, body).unwrap();
    cubarium_voxel_sim::colony::place_store(&mut fauna, [1.625, 0.5, 1.625], world.config().voxel_m, 100.0).unwrap();
    (flora, fauna, id)
}

fn session(world: World, flora: Flora, fauna: Fauna) -> Session {
    let session = Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "pick-stand".into(), exec: SimParams { threads: 1, ..Default::default() } });
    session.command(cubarium_observatory::Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

fn edit(session: &Session, colony: Value) -> Value {
    session.edit(&json!({ "colony": colony }), Duration::from_secs(5)).unwrap()
}

/// **A crown pick reaches its tree** (the live loop's bug: a crown click answered "none").
/// The pick's real output: a crown cell the renderer's grid draws for the tree, above its
/// root and in another column, with the stand id the grid names there. `jobs_at` on it with
/// the stand offers fell then gather on the stand; without the stand (the old pick) the same
/// cell is empty air. `paint` with the stroke `at` that cell and `stands` that id makes one
/// fell order and one gather order; without `stands` it resolves nothing. Bare ground (its
/// top face) offers nothing.
#[test]
fn a_crown_pick_with_its_stand_resolves_to_that_stand_in_jobs_at_and_paint() {
    let mut world = world();
    let (flora, fauna, stand) = colony(&mut world);
    let grid = drawn(&world, &flora);
    let crown = crown_cells(&grid, stand);
    let &(x, y, z) = crown
        .iter()
        .filter(|&&(x, y, z)| y > 2 && (x, z) != (4, 4))
        .max_by_key(|&&(_, y, _)| y)
        .unwrap_or_else(|| panic!("fixture: a crown cell above and beside the root among {crown:?}"));
    assert_eq!(grid.owner_id(i64::from(x), y, z), Some(stand));
    let s = session(world, flora, fauna);
    let cell = json!([x, y, z]);
    let with = s.query("jobs_at", &json!({"cell": cell, "animal": -1, "stand": stand, "face": 1})).unwrap();
    assert_eq!(with["target"], "stand", "{with}");
    assert_eq!(with["jobs"], json!(["fell", "gather"]), "{with}");
    let without = s.query("jobs_at", &json!({"cell": cell, "animal": -1})).unwrap();
    assert_eq!((without["target"].clone(), without["jobs"].clone()), (json!("none"), json!([])), "the old pick: {without}");
    let refused = edit(&s, json!({"op": "paint", "kind": "fell", "at": [cell], "radius": 0.0, "animals": [], "instant": true}));
    assert_eq!(refused["ok"], false, "without the stand the crown's column holds no tree: {refused}");
    let fell = edit(&s, json!({"op": "paint", "kind": "fell", "at": [cell], "radius": 0.0, "animals": [], "stands": [stand], "instant": true}));
    assert_eq!((fell["ok"].clone(), fell["count"].clone()), (json!(true), json!(1)), "{fell}");
    let gather = edit(&s, json!({"op": "paint", "kind": "gather", "at": [cell], "radius": 0.0, "animals": [], "stands": [stand], "instant": true}));
    assert_eq!((gather["ok"].clone(), gather["count"].clone()), (json!(true), json!(1)), "{gather}");
    let rows = s.query("colony", &Value::Null).unwrap()["designations"].clone();
    let kinds: Vec<_> = rows.as_array().unwrap().iter().map(|r| r["kind"].clone()).collect();
    assert_eq!(kinds, vec![json!("fell"), json!("gather")], "{rows}");
    let ground = s.query("jobs_at", &json!({"cell": [24, 1, 9], "animal": -1, "stand": -1, "face": 1})).unwrap();
    assert_eq!((ground["target"].clone(), ground["jobs"].clone()), (json!("ground"), json!([])), "{ground}");
    let hunt = edit(&s, json!({"op": "paint", "kind": "hunt", "at": [], "radius": 0.0, "animals": [], "stands": [stand], "instant": true}));
    assert_eq!(hunt["ok"], false, "hunt takes no stand: {hunt}");
    s.close();
}

// Opens a device: a `gpu_` module, so nextest puts it in the `gpu` group (.config/nextest.toml).
#[path = "stand_w5_independent_tests.rs"]
mod gpu_w5_independent;
