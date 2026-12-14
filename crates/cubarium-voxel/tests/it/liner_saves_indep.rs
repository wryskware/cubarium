//! CISTERN-3, the independent pass: **the liner makes no save unloadable** (Wrysk, 2026-12-08:
//! the cistern is lined with the ship's plastic film, a new material). Saves, maps and configs
//! written before the liner existed name no `[world.materials.liner]` row and hold only the
//! material codes 0..=8; each must load as before, the missing row taking the liner's current
//! row (so a lined pit dug in an old world is as sealed as in a new one).
//!
//! - a world save whose config has no liner row (a save main writes today, cut to the rows it
//!   had) loads, its terrain and water as saved;
//! - the map fixture written by an older build (`cubarium-session/tests/data/map-9187b737`,
//!   never regenerated) loads, and it names no liner row;
//! - a `[world]` table that sets other material rows but not the liner's reads.

use cubarium_voxel::{Command, Config, Material, World, map, snapshot, statecodec, world_config_from_table};
use ciborium::Value;

fn row_default() -> cubarium_voxel::MaterialProps {
    Config::default().materials.liner
}

fn field<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    let Value::Map(m) = v else { panic!("not a map") };
    &mut m.iter_mut().find(|(k, _)| k.as_text() == Some(name)).unwrap_or_else(|| panic!("no {name}")).1
}

/// A world with every pre-liner material code in it (0..=8) and some water.
fn old_codes_world() -> World {
    let pre_liner = [
        Material::Air,
        Material::Bedrock,
        Material::Rock,
        Material::Soil,
        Material::StoneWall,
        Material::Door,
        Material::TimberWall,
        Material::EarthWall,
        Material::DirtPile,
    ];
    let config = Config { width: pre_liner.len() as u32, height: 3, depth: 1, ..Config::default() };
    let mut w = World::empty(config);
    for (x, m) in pre_liner.iter().enumerate() {
        w.apply(Command::SetMaterial { x: x as i64, y: 0, z: 0, material: *m });
    }
    w.apply(Command::AddWater { x: 0, y: 1, z: 0, volume_m3: 1e-3 });
    w
}

#[test]
fn a_world_save_without_a_liner_row_loads_with_the_liners_current_row() {
    let world = old_codes_world();
    let mut env: Value = statecodec::decode(&snapshot::encode(&world)).expect("the save is a map");
    let blob = field(&mut env, "config");
    let mut doc: Value = ciborium::from_reader(blob.as_bytes().expect("the config is a byte document").as_slice()).unwrap();
    let mats = field(&mut doc, "materials");
    let Value::Map(rows) = mats else { panic!("materials is a map") };
    let before = rows.len();
    rows.retain(|(k, _)| k.as_text() != Some("liner"));
    assert_eq!(rows.len(), before - 1, "fixture: the save named a liner row to cut");
    let mut bytes = Vec::new();
    ciborium::into_writer(&doc, &mut bytes).unwrap();
    *blob = Value::Bytes(bytes);
    let old = statecodec::encode(&env);

    let back = snapshot::decode(&old).expect("a save without a liner row loads");
    assert_eq!(back.config().materials.liner, row_default(), "the missing row takes the liner's current row");
    let (v0, v1) = (world.view(), back.view());
    for x in 0..i64::from(world.config().width) {
        assert_eq!(v1.material_at(x, 0, 0), v0.material_at(x, 0, 0), "material code at x {x}");
    }
    assert_eq!(v1.free_at(0, 1, 0), v0.free_at(0, 1, 0), "its water as saved");
}

#[test]
fn a_map_saved_before_the_liner_loads_with_the_liners_current_row() {
    // The tree this test runs in, not the one its binary was built in: a job host keeps the
    // binary across source snapshots and prunes the old ones, so a path fixed at compile time
    // can name a folder that is gone.
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let dir = &std::path::Path::new(&manifest).join("../cubarium-session/tests/data/map-9187b737");
    let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("map.json")).expect("the fixture map")).unwrap();
    let rows = doc["resolved_config"]["materials"].as_object().expect("the fixture names its material rows");
    assert!(!rows.contains_key("liner"), "fixture: the old map names no liner row");
    let (meta, world) = map::load_map(dir).expect("the old map loads");
    assert_eq!(world.config().materials.liner, row_default());
    assert_eq!(meta.resolved_config.materials.liner, row_default());
}

#[test]
fn a_world_table_without_a_liner_row_reads_with_the_liners_current_row() {
    let table: toml::Table = r#"
        width = 8
        height = 6
        depth = 4
        [materials.soil]
        pore_capacity = 0.3
        permeability_per_s = 0.2
        field_capacity = 0.65
        wilting_point = 0.28
    "#
    .parse()
    .unwrap();
    let c = world_config_from_table(table).expect("a [world] table with no liner row reads");
    assert_eq!(c.materials.soil.pore_capacity, 0.3, "the rows it names are read");
    assert_eq!(c.materials.liner, row_default());
    c.validate().expect("and is a config a world can be built from");
}
