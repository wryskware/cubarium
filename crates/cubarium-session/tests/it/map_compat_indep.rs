//! MAP-COMPAT-INDEP: maps saved by older builds keep loading after the program gains new
//! settings (independent test pass; requirement in the MAP-COMPAT brief, 2026-10-24).
//!
//! The fixture `tests/data/map-9187b737/` was written by commit 9187b737's own `save_map`,
//! before c0332303 added `map_editor.hose_reach_m` (see `tests/data/README.md`). It carries
//! water intent with a hose pour, live water (`water.bin`) and an authored population intent.
//! Every test works on a fresh copy; the fixture is never edited in place.
//!
//! - it loads, its water.bin is accepted (no Rebuild), its population intent is accepted,
//!   both through the crate loaders and through the session's `map_load`;
//! - the same map with a water input really changed is refused or its water not accepted
//!   (and a changed population intent is refused by its `P#`);
//! - a map saved by today's code, with a newer setting off its default, still round-trips.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cubarium_session::{Reply, Session, SessionOptions, SimParams};
use cubarium_voxel::map::{self, MapMeta, WaterIntent};
use cubarium_voxel::{Command, Config};
use cubarium_voxel_flora::{PlantStage, Species};
use cubarium_voxel_sim::found::Population;
use cubarium_voxel_sim::found::intent::{self, Mode, PlantEntry, PopulationIntent};
use serde_json::{Value, json};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/map-9187b737");

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map-compat-indep-{}-{}",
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

/// A fresh copy of the old-build fixture inside `s`, as `s/map`.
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

fn write_doc(dir: &Path, doc: &Value) {
    std::fs::write(dir.join("map.json"), serde_json::to_vec_pretty(doc).unwrap()).unwrap();
}

/// The fixture's own record of what it holds, read from its raw JSON (not from the loaders).
fn fixture_doc() -> Value {
    read_doc(Path::new(FIXTURE))
}

#[test]
fn fixture_is_what_it_claims_an_old_map_with_water_and_life_without_the_newer_setting() {
    // Guards the fixture itself: if it ever carried the newer setting, the tests below would
    // stop standing for an older build's map.
    let doc = fixture_doc();
    let editor = doc["resolved_config"].get("map_editor");
    assert!(
        editor.is_none_or(|e| e.get("hose_reach_m").is_none()),
        "the fixture must predate map_editor.hose_reach_m: {editor:?}"
    );
    assert!(doc["water_bin"].is_object(), "the fixture carries live water");
    assert!(Path::new(FIXTURE).join("water.bin").is_file());
    assert!(!doc["water_intent"]["authored"]["pours"].as_array().unwrap().is_empty());
    assert!(!doc["population_intent"]["plants"].as_array().unwrap().is_empty());
}

#[test]
fn map_saved_by_an_older_build_loads() {
    let s = Scratch::new();
    let dir = fixture_copy(&s);
    let doc = read_doc(&dir);
    let (meta, world) = map::load_map(&dir).expect("an older build's map loads");
    let c = world.config();
    assert_eq!(
        (c.width, c.height, c.depth),
        (doc["width"].as_u64().unwrap() as u32, doc["height"].as_u64().unwrap() as u32, doc["depth"].as_u64().unwrap() as u32)
    );
    // Its water intent comes through as written.
    let intent = meta.water_intent.as_ref().expect("water intent kept");
    assert_eq!(serde_json::to_value(intent).unwrap(), doc["water_intent"]);
}

#[test]
fn older_maps_saved_water_is_accepted_without_a_rebuild() {
    let s = Scratch::new();
    let dir = fixture_copy(&s);
    let (meta, world) = map::load_map(&dir).expect("an older build's map loads");
    let wet = map::load_water_why(&dir, &meta, &world)
        .expect("its water.bin is accepted")
        .expect("its water.bin is used, not rebuilt from intent");
    assert!(wet.books().free_m3 > 0.0, "the saved free water is on the loaded world");
    assert_eq!(Some(wet.tick()), meta.water_bin.as_ref().map(|b| b.tick), "the saved water's tick");
}

#[test]
fn older_maps_population_intent_is_accepted() {
    let s = Scratch::new();
    let dir = fixture_copy(&s);
    let doc = read_doc(&dir);
    let meta = map::load_meta(&dir).expect("an older build's map.json validates");
    match Population::of_map(&meta).expect("its population intent is accepted") {
        Population::Authored(i) => {
            let want: Vec<&str> = doc["population_intent"]["plants"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["species"].as_str().unwrap())
                .collect();
            let got: Vec<&str> = i.plants.iter().map(|p| p.species.as_str()).collect();
            assert_eq!(got, want, "its authored entries come through");
        }
        other => panic!("an authored intent read as {other:?}"),
    }
}

fn session() -> Session {
    Session::new(SessionOptions {
        feed: false,
        exec: SimParams { threads: 1, ..Default::default() },
        ..Default::default()
    })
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

#[test]
fn session_opens_an_older_map_with_its_saved_water_and_its_life() {
    let s = Scratch::new();
    let dir = fixture_copy(&s);
    let doc = read_doc(&dir);
    let sess = session();
    let reply = wait(&sess, sess.map_load(&dir)).expect("map_load accepts an older build's map");
    assert_eq!(reply["ok"], true);
    let state = sess.map_state();
    assert_eq!(state["water"]["water_bin"], "loaded", "water.bin used, no forced Rebuild: {}", state["water"]);
    assert_eq!(state["water"]["stage"], "live", "{}", state["water"]);
    assert_eq!(state["life"]["mode"], doc["population_intent"]["mode"], "{}", state["life"]);
    let plants = doc["population_intent"]["plants"].as_array().unwrap().len();
    assert_eq!(state["life"]["entries"]["plants"], json!(plants), "{}", state["life"]);
}

/// The fixture with `edit` applied to its map.json, then loaded: `Err` when refused, else
/// whether its water.bin was accepted.
fn load_edited(edit: impl Fn(&mut Value)) -> Result<bool, String> {
    let s = Scratch::new();
    let dir = fixture_copy(&s);
    let mut doc = read_doc(&dir);
    edit(&mut doc);
    // The edit stays a valid input, so a refusal is about the changed water, not a bad value.
    let c: Config = serde_json::from_value(doc["resolved_config"].clone()).unwrap();
    c.validate().expect("the edited config is itself valid");
    write_doc(&dir, &doc);
    let (meta, world) = map::load_map(&dir).map_err(|e| format!("{e:#}"))?;
    Ok(map::load_water(&dir, &meta, &world).unwrap().is_some())
}

#[test]
fn older_map_with_a_water_input_changed_after_saving_is_refused_or_its_water_not_used() {
    let cases: [(&str, Box<dyn Fn(&mut Value)>); 2] = [
        (
            "resolved_config.initial_aquifer_head_m",
            Box::new(|d: &mut Value| {
                let head = d["resolved_config"]["initial_aquifer_head_m"].as_f64().unwrap();
                d["resolved_config"]["initial_aquifer_head_m"] = json!(head + 0.5);
            }),
        ),
        (
            "water_intent pour volume",
            Box::new(|d: &mut Value| {
                let a = &mut d["water_intent"]["authored"];
                let m3 = a["pours"][0]["m3"].as_f64().unwrap();
                a["pours"][0]["m3"] = json!(2.0 * m3);
                a["net_m3"] = json!(a["net_m3"].as_f64().unwrap() + m3);
            }),
        ),
    ];
    for (name, edit) in cases {
        match load_edited(edit) {
            Err(_) => {}
            Ok(used) => assert!(!used, "{name} changed after saving, yet water.bin was accepted"),
        }
    }
}

#[test]
fn older_map_with_its_population_intent_changed_after_saving_is_refused() {
    let s = Scratch::new();
    let dir = fixture_copy(&s);
    let mut doc = read_doc(&dir);
    let face = &mut doc["population_intent"]["plants"][0]["face"];
    face[0] = json!(face[0].as_u64().unwrap() + 1);
    write_doc(&dir, &doc);
    if let Ok(meta) = map::load_meta(&dir) {
        assert!(Population::of_map(&meta).is_err(), "a moved entry with the old P# is accepted");
    }
}

#[test]
fn todays_map_with_a_newer_setting_off_its_default_round_trips() {
    let s = Scratch::new();
    let dir = s.0.join("today");
    let mut config = Config { width: 16, height: 8, depth: 6, voxel_m: 0.25, ..Config::default() };
    config.map_editor.hose_reach_m *= 1.5;
    let terrain = map::flat_blank(config, Some(1.0)).unwrap();
    let mut meta = MapMeta::new("today", &terrain);
    let mut wi = WaterIntent { prepared: true, ..WaterIntent::default() };
    wi.authored.add([5, 4, 3], 0.01);
    meta.water_intent = Some(wi);
    let mut wet = terrain.clone();
    wet.apply(Command::AddWater { x: 5, y: 4, z: 3, volume_m3: 0.01 });
    wet.step();
    let pop = PopulationIntent {
        mode: Mode::Authored,
        next_id: 2,
        plants: vec![PlantEntry {
            id: 1,
            species: Species::ALL[0].name().into(),
            face: [8, 3, 2],
            stage: PlantStage::Seedling,
            wood_frac: None,
        }],
        ..PopulationIntent::default()
    };
    meta.population_intent = Some(serde_json::to_value(&pop).unwrap());
    meta.population_digest = Some(intent::digest(&pop));
    map::save_map(&dir, &terrain, &meta, None, Some(&wet)).expect("today's save");

    let (back, world) = map::load_map(&dir).expect("today's map loads");
    assert_eq!(back.resolved_config.map_editor, terrain.config().map_editor, "the newer setting kept");
    assert_eq!(world.view().material, terrain.view().material, "the terrain kept");
    let loaded = map::load_water_why(&dir, &back, &world).expect("its water.bin is accepted").expect("and used");
    let (a, b) = (loaded.books().free_m3, wet.books().free_m3);
    assert!(a > 0.0 && (a - b).abs() <= 1e-12 * b, "the saved free water: {a} vs {b}");
    match Population::of_map(&back).expect("its population intent is accepted") {
        Population::Authored(i) => assert_eq!(*i, pop),
        other => panic!("an authored intent read as {other:?}"),
    }
}
