//! MAP-DEFAULTS-INDEP: the Map Editor on a map naming a retired default (the fixture
//! `tests/data/map-9187b737`, whose raw `still_head_cells` is a retired default and whose
//! document is a legacy one: no `map_editor` key, a smaller field set than today's).
//!
//! From the requirement (the owner, 2026-11-30: "yes editor maps take new defaults too"): the
//! editor's load writes nothing; nothing before the load can be undone (so no undo brings the
//! retired value back); and through every save in place that follows (none, a stale-marking
//! water-table edit, a terrain stroke, their undo and redo, a rename) the map still loads, names
//! the current value, and its `W#` on disk is the key its `water.bin` names and accepts.
//! Saving with nothing edited keeps the map's own water, cell for cell.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use cubarium_session::{Reply, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, map, registry};
use serde_json::{Value, json};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/map-9187b737");
const STILL: &str = "world.water_sleep.still_head_cells";

fn current() -> f64 {
    Config::default().water_sleep.still_head_cells
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map-defaults-editor-{}-{}",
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

/// The editor's own state says it is ready and the map's authored life is placed (a load
/// replies before the automatic re-apply of its life ends, which holds other edits off);
/// waited for at most 60 s, as the editor's own tests wait.
fn ready(s: &Session) {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let state = s.map_state();
        if state["state"] == "ready" && state["life"]["applied"] == true {
            return;
        }
        assert!(Instant::now() < deadline, "the editor is not ready after 60 s: {state}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn doc(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("map.json")).unwrap()).unwrap()
}

fn on_disk(dir: &Path) -> Vec<(String, Vec<u8>, SystemTime)> {
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            let m = std::fs::metadata(&p).unwrap().modified().unwrap();
            (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap(), m)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// The map as saved in place is whole: it loads, it names the current value and moves nothing
/// on load, and when it carries a `water.bin` the file's key is the map's `W#` and is accepted.
/// Returns the head and the live water, if any.
fn whole(dir: &Path, what: &str) -> (f64, Option<cubarium_voxel::World>) {
    let d = doc(dir);
    assert_eq!(
        d["resolved_config"]["water_sleep"]["still_head_cells"].as_f64(),
        Some(current()),
        "{what}: the saved map does not name the current value"
    );
    let (meta, world) = map::load_map(dir).unwrap_or_else(|e| panic!("{what}: the map no longer loads: {e:#}"));
    assert_eq!(meta.clone().take_new_defaults().unwrap(), vec![], "{what}: a retired value came back");
    let water = if d["water_bin"].is_object() {
        assert_eq!(d["water_bin"]["water_digest"], d["water_digest"], "{what}: W# and water.bin's key differ on disk");
        let w = map::load_water_why(dir, &meta, &world)
            .unwrap_or_else(|e| panic!("{what}: water.bin refused: {e:#}"))
            .expect("water.bin used");
        Some(w)
    } else {
        None
    };
    (meta.resolved_config.initial_aquifer_head_m, water)
}

#[test]
fn map_defaults_the_editor_keeps_a_moved_map_whole_through_saves_edits_undo_and_redo() {
    assert!(registry::world().was_default(
        STILL,
        registry::KnobNumber::Float(doc(Path::new(FIXTURE))["resolved_config"]["water_sleep"]["still_head_cells"].as_f64().unwrap())
    ));
    // The fixture's own water, read independently of the editor.
    let (fm, fw) = map::load_map(FIXTURE).unwrap();
    let fixture_water = map::load_water(FIXTURE, &fm, &fw).unwrap().expect("the fixture's water.bin");
    let fixture_head = fm.resolved_config.initial_aquifer_head_m;

    let s = Scratch::new();
    let dir = s.0.join("map");
    std::fs::create_dir(&dir).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for entry in std::fs::read_dir(FIXTURE).unwrap() {
        let entry = entry.unwrap();
        let to = dir.join(entry.file_name());
        std::fs::copy(entry.path(), &to).unwrap();
        std::fs::OpenOptions::new().write(true).open(&to).unwrap().set_modified(old).unwrap();
    }
    let before = on_disk(&dir);
    let sess = Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() });
    let edit = |cmd: Value| wait(&sess, sess.map_edit(&cmd));
    let save = |name: &str, what: &str| {
        wait(&sess, sess.map_save(&dir, name, &[])).unwrap_or_else(|e| panic!("{what}: the editor's save: {e}"));
    };

    wait(&sess, sess.map_load(&dir)).expect("the editor loads the map");
    ready(&sess);
    assert!(on_disk(&dir) == before, "the editor's load wrote into the map");
    let state = sess.map_state();
    assert_eq!(state["water"]["water_bin"], "loaded", "{}", state["water"]);
    assert_eq!(state["undo"]["can_undo"], false, "an undo reaches before the load: {}", state["undo"]);
    let err = edit(json!({"op": "undo"})).unwrap_err();
    assert!(err.starts_with("map_nothing_to_undo"), "{err}: {}", sess.map_state());

    // (a) Saved in place with nothing edited, twice: the map's own water each time.
    for round in 1..=2 {
        let what = format!("unedited save {round}");
        save("compat-9187b737", &what);
        let (head, water) = whole(&dir, &what);
        assert_eq!(head, fixture_head);
        let water = water.unwrap_or_else(|| panic!("{what}: the live water was not saved"));
        assert_eq!(water.tick(), fixture_water.tick(), "{what}: tick");
        assert!(water.view().free == fixture_water.view().free, "{what}: the water differs cell for cell");
    }

    // (b) A water-table edit (the editor marks water stale), saved; its undo and redo, saved.
    let head = fixture_head + 0.5;
    edit(json!({"op": "water_table", "head_m": head})).expect("water table");
    save("compat-9187b737", "water table");
    assert_eq!(whole(&dir, "water table").0, head);
    edit(json!({"op": "undo"})).expect("undo the water table");
    save("compat-9187b737", "water table undone");
    assert_eq!(whole(&dir, "water table undone").0, fixture_head);
    edit(json!({"op": "redo"})).expect("redo the water table");
    save("compat-9187b737", "water table redone");
    assert_eq!(whole(&dir, "water table redone").0, head);

    // (c) A terrain stroke and a rename, saved; the stroke's undo, saved.
    let t = doc(&dir)["terrain_digest"].clone();
    edit(json!({"op": "sculpt", "kind": "raise", "stroke": 1, "samples": [[8, 4, 3]], "radius": 1,
        "strength": 4.0, "dt_s": 0.25, "falloff": "flat", "end": true}))
    .expect("a raise stroke");
    save("renamed", "stroke and rename");
    whole(&dir, "stroke and rename");
    assert_ne!(doc(&dir)["terrain_digest"], t, "the stroke changed no terrain: the test holds nothing");
    assert_eq!(doc(&dir)["name"], "renamed");
    edit(json!({"op": "undo"})).expect("undo the stroke");
    save("renamed", "stroke undone");
    whole(&dir, "stroke undone");
    assert_eq!(doc(&dir)["terrain_digest"], t, "undo restored the terrain");
}
