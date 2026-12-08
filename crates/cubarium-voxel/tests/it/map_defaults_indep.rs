//! MAP-DEFAULTS-INDEP: independent checks of "yes editor maps take new defaults too" (the
//! owner, 2026-11-30) through the public `cubarium_voxel::map` API, on small hand-built maps.
//!
//! The requirement: a value in a map's `resolved_config` that is a retired default of its knob
//! loads as the current default; a value that was never a default stays; the map stays whole
//! (it loads, its `water.bin` is kept as a save's water is kept, loading writes nothing), and a
//! save after the load names the current value. `W#` keeps its meaning from main: a map whose
//! water inputs were changed by hand under its water is refused, and a `water.bin` keyed to
//! other inputs is ignored (W rebuilt from intent).
//!
//! The retired value `1e-4` of `world.water_sleep.still_head_cells` comes from the brief (the
//! knob's only retired default today); each test checks it is still retired before relying on it.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use cubarium_voxel::{Command, Config, World, map, registry};
use serde_json::Value;

const STILL: &str = "world.water_sleep.still_head_cells";
const RETIRED: f64 = 1e-4;
/// Never a default of the knob (neither retired nor current; checked in `never_default`).
const CHOSEN: f64 = 7e-4;

fn current() -> f64 {
    Config::default().water_sleep.still_head_cells
}

fn was_default(v: f64) -> bool {
    registry::world().was_default(STILL, registry::KnobNumber::Float(v))
}

fn retired() -> f64 {
    assert!(was_default(RETIRED), "{RETIRED} must be a retired default of {STILL} for these tests to mean anything");
    assert_ne!(RETIRED, current());
    RETIRED
}

fn never_default() -> f64 {
    assert!(!was_default(CHOSEN) && CHOSEN != current(), "{CHOSEN} must never have been a default");
    CHOSEN
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map-defaults-indep-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn small(still: f64) -> Config {
    let mut c = Config { width: 16, height: 8, depth: 6, voxel_m: 0.25, ..Config::default() };
    c.water_sleep.still_head_cells = still;
    c
}

/// A map with water intent (one authored pour) and live water stepped three ticks, written by
/// `save_map` with `still` in its settings (so its `W#` covers `still`). Returns the live water.
fn wet_map(dir: &Path, still: f64) -> World {
    let terrain = map::flat_blank(small(still), Some(1.0)).unwrap();
    let mut meta = map::MapMeta::new("wet", &terrain);
    let mut intent = map::WaterIntent { prepared: true, ..map::WaterIntent::default() };
    intent.authored.add([5, 4, 3], 0.01);
    meta.water_intent = Some(intent);
    let mut wet = terrain.clone();
    wet.apply(Command::AddWater { x: 5, y: 4, z: 3, volume_m3: 0.01 });
    for _ in 0..3 {
        wet.step();
    }
    map::save_map(dir, &terrain, &meta, None, Some(&wet)).unwrap();
    assert!(wet.view().total_water_m3() > 0.0);
    wet
}

fn doc(dir: &Path) -> Value {
    serde_json::from_slice(&fs::read(dir.join("map.json")).unwrap()).unwrap()
}

fn write_doc(dir: &Path, doc: &Value) {
    fs::write(dir.join("map.json"), serde_json::to_vec_pretty(doc).unwrap()).unwrap();
}

fn named(dir: &Path) -> Option<f64> {
    doc(dir)["resolved_config"]["water_sleep"]["still_head_cells"].as_f64()
}

/// The map's live water is exactly `want`'s: every cell's free water, the clock, the books.
fn same_water(got: &World, want: &World, what: &str) {
    assert_eq!(got.tick(), want.tick(), "{what}: the saved water's tick");
    assert!(got.view().free == want.view().free, "{what}: free water differs cell for cell");
    assert_eq!(got.books().total_m3, want.books().total_m3, "{what}: total water");
}

/// The map's `W#` on disk is the one its `water.bin` record names.
fn keyed_together(dir: &Path, what: &str) {
    let d = doc(dir);
    assert!(d["water_bin"].is_object(), "{what}: the map has no water.bin record");
    assert_eq!(d["water_bin"]["water_digest"], d["water_digest"], "{what}: W# and water.bin's key differ on disk");
}

#[test]
fn map_defaults_a_water_bin_keeps_its_timber_water_at_the_new_capacity() {
    let s = Scratch::new();
    let dir = s.0.join("wet-timber");
    let mut config = small(current());
    config.initial_aquifer_head_m = 0.5;
    config.materials.timber_wall = cubarium_voxel::MaterialProps {
        pore_capacity: 0.02,
        permeability_per_s: 0.001,
        field_capacity: 0.5,
        wilting_point: 0.2,
    };
    let mut terrain = World::empty(config);
    terrain.apply(Command::SetMaterial { x: 2, y: 1, z: 2, material: cubarium_voxel::Material::TimberWall });
    let mut meta = map::MapMeta::new("wet timber", &terrain);
    meta.water_intent = Some(map::WaterIntent { prepared: true, ..Default::default() });
    let mut wet = terrain.clone();
    cubarium_voxel::water::water_table(&mut wet, 1);
    let held = 0.02 * wet.config().voxel_volume();
    assert_eq!(wet.view().pore_water_m3(2, 1, 2), held, "fixture: a saturated plank");
    map::save_map(&dir, &terrain, &meta, None, Some(&wet)).unwrap();

    let (meta, terrain) = map::load_map(&dir).unwrap();
    let loaded = map::load_water_why(&dir, &meta, &terrain).unwrap().expect("water.bin used");
    assert_eq!(loaded.config().materials.timber_wall, Config::default().materials.timber_wall);
    assert!((loaded.view().pore_water_m3(2, 1, 2) - held).abs() < 1e-15);
    assert!((loaded.view().total_water_m3() - wet.view().total_water_m3()).abs() < 1e-15);
}

#[test]
fn map_defaults_a_wet_map_at_a_retired_value_loads_current_with_its_own_water_cell_for_cell() {
    let s = Scratch::new();
    let dir = s.0.join("m");
    let wet = wet_map(&dir, retired());
    let (meta, world) = map::load_map(&dir).expect("the map loads");
    assert_eq!(meta.resolved_config.water_sleep.still_head_cells, current());
    assert_eq!(world.config().water_sleep.still_head_cells, current());
    let mut rest = meta.resolved_config.clone();
    rest.water_sleep.still_head_cells = RETIRED;
    assert_eq!(rest, small(RETIRED), "only the retired knob moved");
    let water = map::load_water_why(&dir, &meta, &world)
        .expect("water.bin is accepted under the moved setting")
        .expect("water.bin is used, not rebuilt");
    same_water(&water, &wet, "loaded");
    assert_eq!(water.config().water_sleep.still_head_cells, current());
    // The meta alone says the same.
    assert_eq!(map::load_meta(&dir).unwrap().resolved_config, meta.resolved_config);
}

/// Bytes and modification times of every file in `dir`, and the names beside it in its parent
/// (a writer's lock or staging folder would show there).
fn on_disk(dir: &Path) -> (Vec<(String, Vec<u8>, SystemTime)>, Vec<String>) {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let p = e.path();
            (e.file_name().to_string_lossy().into_owned(), fs::read(&p).unwrap(), fs::metadata(&p).unwrap().modified().unwrap())
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut beside: Vec<_> =
        fs::read_dir(dir.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    beside.sort();
    (files, beside)
}

/// Set every file's modification time to an old fixed instant, so a rewrite shows whatever the
/// file system's time resolution.
fn age(dir: &Path) {
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for e in fs::read_dir(dir).unwrap() {
        let f = fs::OpenOptions::new().write(true).open(e.unwrap().path()).unwrap();
        f.set_modified(old).unwrap();
    }
}

#[test]
fn map_defaults_loading_a_moved_map_writes_nothing_not_even_a_timestamp() {
    let s = Scratch::new();
    let dir = s.0.join("m");
    wet_map(&dir, retired());
    age(&dir);
    let before = on_disk(&dir);
    assert_eq!(before.0.len(), 3, "map.json, terrain.bin, water.bin");
    let meta = map::load_meta(&dir).unwrap();
    assert_eq!(meta.resolved_config.water_sleep.still_head_cells, current(), "the load moved the knob");
    let (meta, world) = map::load_map(&dir).unwrap();
    map::load_water_why(&dir, &meta, &world).unwrap().expect("its water");
    map::load_water(&dir, &meta, &world).unwrap().expect("its water");
    map::read_info(&dir).unwrap();
    assert!(on_disk(&dir) == before, "a load wrote into the map or beside it");
    assert_eq!(named(&dir), Some(RETIRED), "the file still names what its author wrote");
}

#[test]
fn map_defaults_w_still_refuses_hand_edited_water_inputs_beside_a_retired_value() {
    let s = Scratch::new();
    let refused = |dir: &Path, what: &str| {
        let err = map::load_meta(dir).expect_err(what);
        assert!(format!("{err:#}").contains("water_digest"), "{what}: refused for another reason: {err:#}");
        assert!(map::load_map(dir).is_err(), "{what}: load_map accepted it");
    };

    // A second, unrelated water input changed by hand, riding along with the retired value:
    // the move must not launder it.
    let dir = s.0.join("head");
    wet_map(&dir, retired());
    let mut d = doc(&dir);
    let head = d["resolved_config"]["initial_aquifer_head_m"].as_f64().unwrap();
    d["resolved_config"]["initial_aquifer_head_m"] = (head + 0.5).into();
    write_doc(&dir, &d);
    refused(&dir, "another water input edited beside a retired value");

    // The same edit beside an author's value is refused too (main's meaning of W#).
    let dir = s.0.join("head-chosen");
    wet_map(&dir, never_default());
    let mut d = doc(&dir);
    d["resolved_config"]["initial_aquifer_head_m"] = (head + 0.5).into();
    write_doc(&dir, &d);
    refused(&dir, "another water input edited beside an author's value");

    // The retired value itself changed by hand to some other, never-default value.
    let dir = s.0.join("still");
    wet_map(&dir, retired());
    let mut d = doc(&dir);
    d["resolved_config"]["water_sleep"]["still_head_cells"] = never_default().into();
    write_doc(&dir, &d);
    refused(&dir, "the retired value hand-edited to another value");

    // A document whose stored W# never verified: the move does not make it acceptable.
    let dir = s.0.join("stored");
    wet_map(&dir, retired());
    let mut d = doc(&dir);
    d["water_digest"] = "0".repeat(64).into();
    write_doc(&dir, &d);
    refused(&dir, "a stored W# that does not verify");
}

#[test]
fn map_defaults_a_water_bin_for_other_inputs_or_none_is_rebuilt_as_on_main() {
    let s = Scratch::new();
    // water.bin keyed to another W#: the map loads (moved), its water.bin is ignored.
    let dir = s.0.join("other");
    wet_map(&dir, retired());
    let mut d = doc(&dir);
    d["water_bin"]["water_digest"] = "0".repeat(64).into();
    write_doc(&dir, &d);
    let (meta, world) = map::load_map(&dir).expect("a stale water.bin record does not refuse the map");
    assert_eq!(meta.resolved_config.water_sleep.still_head_cells, current());
    let why = map::load_water_why(&dir, &meta, &world).expect_err("water.bin for other inputs");
    assert!(format!("{why:#}").contains("other water inputs"), "{why:#}");
    assert!(map::load_water(&dir, &meta, &world).unwrap().is_none(), "W is rebuilt from intent");

    // Water intent and no water.bin at all.
    let dir = s.0.join("none");
    wet_map(&dir, retired());
    let mut d = doc(&dir);
    d.as_object_mut().unwrap().remove("water_bin");
    write_doc(&dir, &d);
    fs::remove_file(dir.join("water.bin")).unwrap();
    let (meta, world) = map::load_map(&dir).expect("a map without water.bin loads");
    assert_eq!(meta.resolved_config.water_sleep.still_head_cells, current());
    assert!(meta.water_key().is_some() && meta.water_key() == meta.water_digest);
    assert!(map::load_water(&dir, &meta, &world).unwrap().is_none());
}

#[test]
fn map_defaults_a_dry_map_at_a_retired_value_loads_and_saves_current() {
    let s = Scratch::new();
    let dir = s.0.join("dry");
    let terrain = map::flat_blank(small(retired()), Some(1.0)).unwrap();
    map::save_map(&dir, &terrain, &map::MapMeta::new("dry", &terrain), None, None).unwrap();
    assert_eq!(named(&dir), Some(RETIRED));
    let (meta, world) = map::load_map(&dir).expect("the dry map loads");
    assert_eq!(world.config().water_sleep.still_head_cells, current());
    assert_eq!(meta.water_digest, None, "a dry map has no W#");
    let out = s.0.join("dry-again");
    map::save_map(&out, &world, &meta, None, None).unwrap();
    assert_eq!(named(&out), Some(current()), "the next save names the current value");
    let mut again = map::load_meta(&out).unwrap();
    assert_eq!(again.take_new_defaults().unwrap(), vec![], "a second load moves nothing");
}

/// The editor's Save writes over the map it loaded: twice, with nothing edited between. Each
/// time the file names the current value, its `W#` and `water.bin` are keyed together, and the
/// water that loads is the map's own, cell for cell.
#[test]
fn map_defaults_a_moved_map_saved_in_place_twice_stays_whole() {
    let s = Scratch::new();
    let dir = s.0.join("m");
    let wet = wet_map(&dir, retired());
    for round in 1..=2 {
        let what = format!("save {round}");
        let (meta, world) = map::load_map(&dir).unwrap_or_else(|e| panic!("{what}: before: {e:#}"));
        let water = map::load_water_why(&dir, &meta, &world).unwrap().expect("its water");
        map::save_map(&dir, &world, &meta, None, Some(&water)).unwrap_or_else(|e| panic!("{what}: {e:#}"));
        assert_eq!(named(&dir), Some(current()), "{what}: the save names the current value");
        keyed_together(&dir, &what);
        let (meta, world) = map::load_map(&dir).unwrap_or_else(|e| panic!("{what}: after: {e:#}"));
        let mut moved = meta.clone();
        assert_eq!(moved.take_new_defaults().unwrap(), vec![], "{what}: the saved map still holds a retired value");
        let back = map::load_water_why(&dir, &meta, &world)
            .unwrap_or_else(|e| panic!("{what}: water.bin refused: {e:#}"))
            .expect("water.bin used");
        same_water(&back, &wet, &what);
    }
}

/// The claim "no stale-water case exists": the registry ties a world knob's retired defaults to
/// `World::loaded_knob_admitted` (registry.rs, `Registry::new`'s assert; tests/it/registry_world.rs
/// `every_world_knob_with_retired_defaults_is_one_a_loaded_world_takes`). What no test held is
/// the other half: the inputs the editor marks stale (water table head, raised lakes; the lake
/// level is a declaration, outside `resolved_config`) and the shape fields are not admitted, so
/// a retired default on any of them fails the registry's assert. If one of these is ever
/// admitted, a map at its retired value would move under water settled for the old value.
#[test]
fn map_defaults_inputs_the_editor_marks_stale_and_shape_fields_cannot_take_retired_defaults() {
    let guarded = ["initial_aquifer_head_m", "raised_lakes", "width", "height", "depth", "voxel_m", "topology"];
    let mut seen = Vec::new();
    for row in registry::world().rows() {
        let Some(field) = row.path.split('.').nth(1) else { continue };
        if !guarded.contains(&field) {
            continue;
        }
        seen.push(field);
        assert!(!cubarium_voxel::World::loaded_knob_admitted(&row.path), "`{}` is admitted on a loaded world", row.path);
        assert!(!row.has_retired_defaults(), "`{}` has retired defaults", row.path);
    }
    for field in ["initial_aquifer_head_m", "raised_lakes", "width", "voxel_m"] {
        assert!(seen.contains(&field), "no world row for `{field}`: the guard would hold nothing");
    }
}
