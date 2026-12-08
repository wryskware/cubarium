//! SAVE-DEFAULTS for maps (2026-11-30). The owner's rule for saves, "yes existing saves take
//! new defaults", now reaches maps made in the Map Editor: "yes editor maps take new defaults
//! too". A setting in a map that is a retired default of its knob loads as the current
//! default; a value that was never a default is the author's and stays; a scenario TOML and a
//! `--set` are not maps and keep what they name.
//!
//! - the map fixture `tests/data/map-9187b737` names `still_head_cells` in its
//!   `resolved_config` (read raw from its JSON, a retired default of the knob): it loads with
//!   the current default, its world and its saved water too, the map's identity checks still
//!   pass, its `water.bin` is kept (not rebuilt), and loading writes nothing to its files;
//! - saved again (by the crate's `save_map` and by the editor's own Save), the map names the
//!   current value, its water comes back, and a load of it moves nothing;
//! - a map naming a value that was never a default keeps it; an old map without the key
//!   takes the default;
//! - a scenario TOML (and a `--set`) naming the retired still-water tolerance and the retired
//!   plant slice count keeps both.
//!
//! The module's name holds `map_compat` so that `-E 'test(/map_compat/)'` runs it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cubarium_session::{Reply, Session, SessionOptions, SimParams};
use cubarium_voxel::{Command, Config, World, map, registry, snapshot};
use cubarium_voxel_sim::found::Population;
use cubarium_voxel_sim::params::{Layers, Params};
use serde_json::Value;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/map-9187b737");
const STILL: &str = "world.water_sleep.still_head_cells";

fn is_retired(table: &registry::Registry, path: &str, v: f64) -> bool {
    table.was_default(path, registry::KnobNumber::Float(v))
}

fn current() -> f64 {
    Config::default().water_sleep.still_head_cells
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map-defaults-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A fresh copy of the fixture inside `s`, as `s/map`.
fn fixture_copy(s: &Scratch) -> PathBuf {
    let dir = s.0.join("map");
    std::fs::create_dir(&dir).unwrap();
    for entry in std::fs::read_dir(FIXTURE).expect("fixture dir") {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
    }
    dir
}

fn read_doc(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("map.json")).unwrap()).unwrap()
}

/// The tolerance a map names, read from its raw JSON (the loaders do not choose it).
fn named(dir: &Path) -> Option<f64> {
    read_doc(dir)["resolved_config"]["water_sleep"]["still_head_cells"].as_f64()
}

/// Every file of a map directory, by name, with its bytes.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (e.file_name().to_string_lossy().into_owned(), std::fs::read(e.path()).unwrap())
        })
        .collect();
    out.sort();
    out
}

/// The config a map document names, read over the defaults as serde reads it (no rule).
fn raw_config(dir: &Path) -> Config {
    serde_json::from_value(read_doc(dir)["resolved_config"].clone()).unwrap()
}

#[test]
fn map_compat_a_map_naming_a_retired_default_loads_with_the_current_one_and_keeps_its_water() {
    let was = named(Path::new(FIXTURE)).expect("the fixture names the tolerance");
    assert!(is_retired(registry::world(), STILL, was), "the fixture's {was} must be a retired default for this test to mean anything");
    assert_ne!(was, current());
    let before = files(Path::new(FIXTURE));

    // Read in place: loading writes nothing to the map's files.
    let (meta, world) = map::load_map(FIXTURE).expect("the map loads");
    assert_eq!(world.config().water_sleep.still_head_cells, current(), "the map's world takes the current default");
    assert_eq!(meta.resolved_config.water_sleep.still_head_cells, current());
    let water = map::load_water_why(FIXTURE, &meta, &world)
        .expect("its water.bin is accepted under the moved setting")
        .expect("its water.bin is used, not rebuilt from intent");
    assert_eq!(water.config().water_sleep.still_head_cells, current(), "the map's saved water loads with it too");
    assert!(water.books().free_m3 > 0.0, "the saved free water is on the loaded world");
    assert_eq!(Some(water.tick()), meta.water_bin.as_ref().map(|b| b.tick), "the saved water's own tick");
    assert_eq!(files(Path::new(FIXTURE)), before, "loading rewrote the map's files");

    // Compare the whole config after replacing the retired values this archived fixture names.
    let mut expect = raw_config(Path::new(FIXTURE));
    expect.water_sleep.still_head_cells = current();
    const RAIN: &str = "world.climate.dry_season_rain";
    if is_retired(registry::world(), RAIN, expect.climate.dry_season_rain) {
        expect.climate.dry_season_rain = Config::default().climate.dry_season_rain;
    }
    assert_eq!(expect.materials.timber_wall, cubarium_voxel::MaterialProps {
        pore_capacity: 0.02,
        permeability_per_s: 0.001,
        field_capacity: 0.5,
        wilting_point: 0.2,
    }, "fixture: timber names its four retired defaults");
    expect.materials.timber_wall = Config::default().materials.timber_wall;
    assert_eq!(meta.resolved_config, expect, "only retired defaults move");
    assert_eq!(water.config().materials.timber_wall, expect.materials.timber_wall);

    // A world saved from it is a save like any other and keeps the current value.
    let reloaded = snapshot::decode(&snapshot::encode(&water)).expect("the saved world loads");
    assert_eq!(reloaded.config().water_sleep.still_head_cells, current());
}

#[test]
fn map_compat_a_moved_map_keeps_its_identity_and_its_life() {
    let doc = read_doc(Path::new(FIXTURE));
    let meta = map::load_meta(FIXTURE).expect("the moved map's document still validates");
    assert_eq!(meta.resolved_config.water_sleep.still_head_cells, current());
    assert_eq!(meta.terrain_digest, doc["terrain_digest"].as_str().unwrap(), "T# is the document's");
    assert_eq!(meta.terrain_bin_digest, doc["terrain_bin_digest"].as_str().unwrap());
    assert_eq!(meta.water_digest.as_deref(), doc["water_digest"].as_str(), "W# is the document's");
    assert_eq!(meta.water_key(), meta.water_digest, "the map's W# matches its inputs after the move");
    assert_eq!(
        meta.water_key().as_deref(),
        doc["water_bin"]["water_digest"].as_str(),
        "water.bin still names the map's W#"
    );
    // Its declarations and authored water are as written.
    assert_eq!(serde_json::to_value(meta.water_intent.as_ref().unwrap()).unwrap(), doc["water_intent"]);
    assert_eq!(serde_json::to_value(&meta.declarations).unwrap(), doc["declarations"]);
    assert!(matches!(Population::of_map(&meta), Ok(Population::Authored(_))), "its population intent is accepted");
    // The listing reads the document as written: no setting, the same identity.
    let info = map::read_info(FIXTURE).unwrap();
    assert_eq!(info.terrain_digest, meta.terrain_digest);
}

#[test]
fn map_compat_a_moved_map_saved_again_names_the_current_value_and_moves_nothing_next_time() {
    let s = Scratch::new();
    let (meta, world) = map::load_map(FIXTURE).unwrap();
    let wet = map::load_water(FIXTURE, &meta, &world).unwrap().expect("the fixture's water");
    let out = s.0.join("again");
    map::save_map(&out, &world, &meta, None, Some(&wet)).expect("the moved map saves");
    assert_eq!(named(&out), Some(current()), "the saved map names the current value");

    // Loading it moves nothing: what it names is what loads.
    let (again, terrain) = map::load_map(&out).expect("the saved map loads");
    assert_eq!(again.resolved_config, raw_config(&out), "a load of a current map moved a knob");
    assert_eq!(again.clone().take_new_defaults().unwrap(), vec![], "a second take moves nothing");
    // Its water came across the save, keyed anew with its inputs.
    let back = map::load_water_why(&out, &again, &terrain)
        .expect("the saved water.bin is accepted")
        .expect("the saved water.bin is used");
    assert_eq!(back.tick(), wet.tick());
    assert_eq!(back.books().total_m3, wet.books().total_m3, "the saved water is the loaded water");
    assert_ne!(
        again.water_digest, meta.water_digest,
        "the saved W# stands for the inputs it now names, not the retired one"
    );
}

#[test]
fn map_compat_the_editor_loads_a_moved_map_with_its_saved_water_and_saves_the_current_value() {
    let s = Scratch::new();
    let dir = fixture_copy(&s);
    let before = files(&dir);
    let sess = Session::new(SessionOptions {
        feed: false,
        exec: SimParams { threads: 1, ..Default::default() },
        ..Default::default()
    });
    let reply = wait(&sess, sess.map_load(&dir)).expect("map_load accepts the map");
    assert_eq!(reply["ok"], true);
    let state = sess.map_state();
    assert_eq!(state["water"]["water_bin"], "loaded", "water.bin used, no Rebuild: {}", state["water"]);
    assert_eq!(state["water"]["stage"], "live", "{}", state["water"]);
    assert_eq!(files(&dir), before, "the editor's load rewrote the map");

    let out = s.0.join("saved");
    wait(&sess, sess.map_save(&out, "saved", &[])).expect("the editor saves the map");
    assert_eq!(named(&out), Some(current()), "the editor's save names the current value");
    let (meta, terrain) = map::load_map(&out).expect("the editor's save loads");
    assert_eq!(meta.resolved_config, raw_config(&out), "its load moves nothing");
    assert!(map::load_water(&out, &meta, &terrain).unwrap().is_some(), "its live water was saved and is accepted");
}

/// A map ticket's reply, waited for at most 60 s.
fn wait(s: &Session, ticket: u64) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match s.take_reply(ticket) {
            Reply::Ready(r) => return r,
            Reply::Pending => {
                assert!(Instant::now() < deadline, "map ticket {ticket}: no reply in 60 s");
                std::thread::sleep(Duration::from_millis(2));
            }
            other => panic!("map ticket {ticket}: {other:?}"),
        }
    }
}

/// A small flat map with `still` as its tolerance, with water intent and live water.
fn wet_map(dir: &Path, still: f64) {
    let mut config = Config { width: 16, height: 8, depth: 6, voxel_m: 0.25, ..Config::default() };
    config.water_sleep.still_head_cells = still;
    let terrain = map::flat_blank(config, Some(1.0)).unwrap();
    let mut meta = map::MapMeta::new("authored", &terrain);
    let mut wi = map::WaterIntent { prepared: true, ..map::WaterIntent::default() };
    wi.authored.add([5, 4, 3], 0.01);
    meta.water_intent = Some(wi);
    let mut wet: World = terrain.clone();
    wet.apply(Command::AddWater { x: 5, y: 4, z: 3, volume_m3: 0.01 });
    wet.step();
    map::save_map(dir, &terrain, &meta, None, Some(&wet)).unwrap();
}

#[test]
fn map_compat_a_map_naming_a_value_never_a_default_keeps_it() {
    let s = Scratch::new();
    let dir = s.0.join("chosen");
    // Between the retired 1e-4 and today's default: never a default of the knob.
    let chosen = 2.5e-4;
    assert!(!is_retired(registry::world(), STILL, chosen));
    assert_ne!(chosen, current());
    wet_map(&dir, chosen);
    let before = files(&dir);
    let (meta, world) = map::load_map(&dir).expect("the map loads");
    assert_eq!(world.config().water_sleep.still_head_cells, chosen, "the author's value stays");
    assert_eq!(meta.resolved_config, raw_config(&dir), "nothing moved");
    let wet = map::load_water(&dir, &meta, &world).unwrap().expect("its water.bin is used");
    assert_eq!(wet.config().water_sleep.still_head_cells, chosen);
    assert_eq!(files(&dir), before);
}

#[test]
fn map_compat_a_current_map_with_water_loads_unchanged() {
    let s = Scratch::new();
    let dir = s.0.join("current");
    wet_map(&dir, current());
    let doc = read_doc(&dir);
    let meta = map::load_meta(&dir).unwrap();
    assert_eq!(meta.resolved_config, raw_config(&dir));
    assert_eq!(meta.water_digest.as_deref(), doc["water_digest"].as_str());
    assert_eq!(meta.clone().take_new_defaults().unwrap(), vec![]);
}

#[test]
fn map_compat_an_old_map_without_the_key_takes_the_default() {
    let s = Scratch::new();
    let dir = s.0.join("dry");
    let config = Config { width: 16, height: 8, depth: 6, voxel_m: 0.25, ..Config::default() };
    let terrain = map::flat_blank(config, Some(1.0)).unwrap();
    map::save_map(&dir, &terrain, &map::MapMeta::new("dry", &terrain), None, None).unwrap();
    // A dry map carries no W#, so dropping a key is not a hand-edited water input.
    let mut doc = read_doc(&dir);
    doc["resolved_config"]["water_sleep"].as_object_mut().unwrap().remove("still_head_cells").unwrap();
    std::fs::write(dir.join("map.json"), serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
    assert_eq!(named(&dir), None);
    let (meta, world) = map::load_map(&dir).expect("the old map loads");
    assert_eq!(world.config().water_sleep.still_head_cells, current());
    assert_eq!(meta.resolved_config.water_sleep.still_head_cells, current());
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
