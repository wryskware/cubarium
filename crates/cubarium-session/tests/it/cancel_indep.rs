//! REV-LEFTOVERS-TESTS (independent): `cancel` on the app's path (`colony_edit_value`, the
//! loop's own edit handling) after it moved from a cloned colony to a borrowed one: cancelling
//! an order removes that order only; cancelling a blueprint (by its own id, or by one of its
//! Build orders' ids) removes the unbuilt blueprint and its Build orders; an unknown id is
//! refused and changes nothing. (A beacon's cancel is covered by `beacons.rs` and
//! `beacons_indep.rs` through the session.)

use cubarium_session::colony_edit_value;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::colony;
use cubarium_voxel_sim::colony::query::EditReply;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};
use colony::DesignationKind;
use serde_json::{Value, json};

fn sim() -> Sim {
    let (w, d) = (32u32, 16u32);
    let world_config = VoxelConfig { width: w, height: 8, depth: d, voxel_m: 0.25, ..VoxelConfig::default() };
    let mut world = World::empty(world_config);
    for z in 0..d {
        for x in 0..w {
            world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 1, z, material: Material::Soil });
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    let mut s = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    s.set_mode(ScheduleMode::Static);
    s
}

fn edit(s: &mut Sim, op: Value) -> EditReply {
    serde_json::from_value(colony_edit_value(s, &json!({ "colony": op }))).expect("an edit reply")
}

fn dig_box(s: &mut Sim, x: [u32; 2], z: [u32; 2]) -> u64 {
    let r = edit(s, json!({"op":"designate","kind":"dig","box":{"x":x,"y":[1,1],"z":z},"layer":"top","face":[0,1,0],"instant":true}));
    assert!(r.ok && r.ids.len() == 1, "fixture: one dig order: {r:?}");
    r.ids[0]
}

fn orders(s: &Sim) -> Vec<u64> {
    colony::state(s.fauna()).designations.list.iter().map(|d| d.id).collect()
}

fn has_building(s: &Sim, id: u64) -> bool {
    colony::state(s.fauna()).buildings.get(id).is_some()
}

/// The Build orders naming blueprint `id`.
fn builds_of(s: &Sim, id: u64) -> Vec<u64> {
    colony::state(s.fauna()).designations.list.iter()
        .filter(|d| matches!(d.kind, DesignationKind::Build { blueprint } if blueprint == id)).map(|d| d.id).collect()
}

fn blueprint(s: &mut Sim, at: [i64; 3]) -> u64 {
    let r = edit(s, json!({"op":"blueprint","kind":"shelter","at":at,"face":[0,1,0]}));
    assert!(r.ok, "fixture: a blueprint: {r:?}");
    let id = r.id.unwrap();
    assert!(has_building(s, id) && !builds_of(s, id).is_empty(), "fixture: blueprint {id} with its Build orders");
    id
}

#[test]
fn cancel_removes_an_order_or_a_blueprint_and_nothing_else() {
    let mut s = sim();
    let (dig_a, dig_b) = (dig_box(&mut s, [2, 4], [2, 3]), dig_box(&mut s, [8, 10], [2, 3]));
    let (bp_1, bp_2) = (blueprint(&mut s, [16, 1, 8]), blueprint(&mut s, [26, 1, 8]));
    let bp_2_order = builds_of(&s, bp_2)[0];

    // An order: only it goes.
    assert!(edit(&mut s, json!({"op":"cancel","id":dig_a})).ok, "cancel dig A");
    let left = orders(&s);
    assert!(!left.contains(&dig_a), "dig A is gone: {left:?}");
    assert!(left.contains(&dig_b), "dig B stays: {left:?}");
    assert!(has_building(&s, bp_1) && has_building(&s, bp_2), "the blueprints stay");

    // A blueprint by its id: it and its Build orders go; the other blueprint stays.
    let r = edit(&mut s, json!({"op":"cancel","id":bp_1}));
    assert!(r.ok, "cancel blueprint 1: {r:?}");
    assert!(!has_building(&s, bp_1), "unbuilt blueprint 1 is gone");
    assert!(builds_of(&s, bp_1).is_empty(), "with its Build orders");
    assert!(has_building(&s, bp_2) && orders(&s).contains(&dig_b), "blueprint 2 and dig B stay");

    // A blueprint by one of its Build orders.
    assert!(edit(&mut s, json!({"op":"cancel","id":bp_2_order})).ok, "cancel blueprint 2 by its order");
    assert!(!has_building(&s, bp_2) && builds_of(&s, bp_2).is_empty(), "blueprint 2 and its orders are gone");
    assert_eq!(orders(&s), vec![dig_b], "only dig B is left");

    // An unknown id is refused and changes nothing.
    let r = edit(&mut s, json!({"op":"cancel","id":987_654}));
    assert!(!r.ok && r.error.is_some(), "an unknown id is refused: {r:?}");
    assert_eq!(orders(&s), vec![dig_b], "the refusal changes nothing");
}
