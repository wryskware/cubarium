//! SAVE-DEFAULTS-INDEP (independent test pass, 2026-11-30): **authored configs keep what they
//! name.** The rule built for the owner's "yes existing saves take new defaults" moves a
//! retired default only in a save; a map file and a scenario TOML that name a value are their
//! author's choice and keep it.
//!
//! - the map fixture `tests/data/map-9187b737` names `still_head_cells` in its
//!   `resolved_config`; read raw from its JSON, that value is a retired default of the knob,
//!   and the map's world and its saved water load with it;
//! - a world built from that map and then saved is a save like any other: it takes the
//!   current default on its next load (the consequence of the rule, shown, not judged here);
//! - a scenario TOML (and a `--set`) naming the retired still-water tolerance and the retired
//!   plant slice count keeps both.
//!
//! The module's name holds `map_compat` so that `-E 'test(/map_compat/)'` runs it.

use std::path::Path;

use cubarium_voxel::{Config, map, registry, snapshot};
use cubarium_voxel_sim::params::{Layers, Params};
use serde_json::Value;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/map-9187b737");
const STILL: &str = "world.water_sleep.still_head_cells";

fn is_retired(table: &registry::Registry, path: &str, v: f64) -> bool {
    table.row_for(path).is_some_and(|r| r.retired.contains(&v))
}

/// The value the fixture names, read from its raw JSON (the loaders do not choose it).
fn named_in_fixture() -> f64 {
    let doc: Value = serde_json::from_slice(&std::fs::read(Path::new(FIXTURE).join("map.json")).unwrap()).unwrap();
    doc["resolved_config"]["water_sleep"]["still_head_cells"].as_f64().expect("the fixture names the tolerance")
}

#[test]
fn map_compat_a_map_naming_a_retired_default_keeps_it_until_its_world_is_saved() {
    let named = named_in_fixture();
    assert!(is_retired(registry::world(), STILL, named), "the fixture's {named} must be a retired default for this test to mean anything");
    assert_ne!(named, Config::default().water_sleep.still_head_cells);

    let (meta, world) = map::load_map(FIXTURE).expect("the map loads");
    assert_eq!(world.config().water_sleep.still_head_cells, named, "the map's world keeps what the map names");
    assert_eq!(meta.resolved_config.water_sleep.still_head_cells, named);
    let water = map::load_water(FIXTURE, &meta, &world).expect("its water reads").expect("the fixture carries water");
    assert_eq!(water.config().water_sleep.still_head_cells, named, "the map's saved water keeps it too");

    // Saved as a world, it is a save: the retired value cannot be told from an untouched one.
    let reloaded = snapshot::decode(&snapshot::encode(&water)).expect("the saved world loads");
    assert_eq!(reloaded.config().water_sleep.still_head_cells, Config::default().water_sleep.still_head_cells);
}

#[test]
fn map_compat_a_scenario_naming_retired_defaults_keeps_them() {
    let still = 1e-4;
    let slices = 20u32;
    assert!(is_retired(registry::world(), STILL, still));
    assert!(is_retired(cubarium_voxel_flora::registry(), "flora.plant_slices", f64::from(slices)));
    let file: toml::Table = toml::from_str(&format!(
        "[world.water_sleep]\nstill_head_cells = {still:e}\n\n[flora]\nplant_slices = {slices}\n"
    ))
    .unwrap();
    let p = Params::resolve(&Layers { file: Some(file), ..Layers::default() }).expect("the scenario resolves");
    assert_eq!(p.world.water_sleep.still_head_cells, still);
    assert_eq!(p.flora.plant_slices, slices);

    let p = Params::resolve(&Layers {
        sets: vec![format!("{STILL}={still:e}"), format!("flora.plant_slices={slices}")],
        ..Layers::default()
    })
    .expect("the sets resolve");
    assert_eq!(p.world.water_sleep.still_head_cells, still);
    assert_eq!(p.flora.plant_slices, slices);
}
