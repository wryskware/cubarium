//! CRAFT-SIM: the colony window's channel through the public `Session` API: the `crafting`
//! rows of `query("colony")`, the ship's goods in the landing's store, `query("building_at")`,
//! and the `craft`, `craft_keep` and `craft_cancel` edits.

use std::time::Duration;

use colony::query::{ColonyReply, EditReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

fn session() -> (Session, u64, u64) {
    let mut config = Config { width: 32, height: 16, depth: 12, voxel_m: 0.25, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..12 {
        for x in 0..32 {
            world.apply(cubarium_voxel::Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut fauna = Fauna::new(FaunaConfig::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    let grill = colony::place_building(&mut fauna, colony::BuildingKind::Grill, [20, 1, 4], Vec::new(), 0.0).unwrap();
    let bench = colony::place_building(&mut fauna, colony::BuildingKind::Workbench, [26, 1, 4], Vec::new(), 0.0).unwrap();
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora: Flora::new(FloraConfig::default()), fauna, label: "craft window".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    (session, grill, bench)
}

fn edit(s: &Session, op: Value) -> EditReply {
    serde_json::from_value(s.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

fn colony(s: &Session) -> ColonyReply {
    serde_json::from_value(s.query("colony", &Value::Null).unwrap()).unwrap()
}

#[test]
fn the_colony_window_reads_and_sets_orders_over_the_session() {
    let (s, grill, bench) = session();
    assert!(edit(&s, json!({"op": "spawn", "at": [2.0, 0.5, 2.0], "n": 1})).ok);
    let row = colony(&s);
    let items: Vec<_> = row.stores[0].lots.iter().map(|l| (l.item.name(), l.items)).collect();
    assert!(items.contains(&("film", 2.0)) && items.contains(&("scrap metal", 6.0)), "the landing's goods: {items:?}");
    // The raw reply names scrap metal as the window does.
    let raw = s.query("colony", &Value::Null).unwrap();
    assert!(raw["stores"][0]["lots"].as_array().unwrap().iter().any(|l| l["item"] == "scrap metal"));

    let ids: Vec<_> = row.crafting.iter().map(|r| (r.id, r.kind.as_str(), r.built)).collect();
    assert_eq!(ids, vec![(grill, "grill", true), (bench, "workbench", true)]);
    assert!(row.crafting.iter().all(|r| r.order.is_none()));
    assert!(raw["crafting"][0]["order"].is_null() && raw["crafting"][0]["making"].is_null());

    assert!(edit(&s, json!({"op": "craft", "building": bench, "count": 3})).ok);
    assert!(edit(&s, json!({"op": "craft", "building": bench, "count": 2})).ok);
    let o = colony(&s).crafting.into_iter().find(|r| r.id == bench).unwrap().order.unwrap();
    assert_eq!((o.recipe.as_str(), o.mode.as_str(), o.count, o.made, o.remaining), ("spear", "make", 2, 0, 2), "make 2 replaced make 3");

    assert!(edit(&s, json!({"op": "craft_keep", "building": grill, "count": 4})).ok);
    let r = colony(&s).crafting.into_iter().find(|r| r.id == grill).unwrap();
    let o = r.order.unwrap();
    assert_eq!((o.recipe.as_str(), o.mode.as_str(), o.count, o.remaining), ("meal", "keep", 4, 4));
    // The landing brought meat but no wood.
    assert_eq!(r.waiting.as_deref(), Some("no_wood"));

    assert!(edit(&s, json!({"op": "craft_cancel", "building": grill})).ok);
    assert!(colony(&s).crafting.into_iter().find(|r| r.id == grill).unwrap().order.is_none());
    let refused = edit(&s, json!({"op": "craft_cancel", "building": grill}));
    assert!(!refused.ok && refused.error.is_some(), "nothing left to cancel: {refused:?}");
    let refused = edit(&s, json!({"op": "craft_keep", "building": grill, "count": 0}));
    assert!(!refused.ok && refused.error.is_some());

    let at = |c: [i64; 3]| s.query("building_at", &json!({"cell": c})).unwrap();
    let hit = at([22, 1, 6]);
    assert_eq!((hit["id"].as_u64(), hit["kind"].as_str(), hit["crafting"].as_bool(), hit["store"].as_bool()), (Some(grill), Some("grill"), Some(true), Some(false)));
    assert_eq!(at([26, 1, 4])["kind"], "workbench");
    assert!(at([12, 1, 10]).is_null());
    assert!(s.query("building_at", &json!([22, 1, 6])).is_err(), "the cell comes as {{cell: [x,y,z]}}");
    s.close();
}
