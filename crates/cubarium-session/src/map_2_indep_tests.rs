//! MAP-2-INDEP: independent tests for Map Editor checkpoint 2, written from
//! `design/map-editor-plan-2026-10-24.md` §2–§6 and §11 checkpoint 2, and the contract
//! `design/handoffs/map-editor-2-contract-2026-10-24.md` §1, §2, §4 and §6, not from the code.
//!
//! Everything goes through the session's map verbs (`map_add_water`, `map_edit`,
//! `map_rebuild_water`, `map_populate`, `map_checks_run`, `map_checks`, `map_state`,
//! `map_save`, `map_load`); the editor world is read with the snapshot the verbs themselves
//! use. Crate-internal access is limited to two test seams the integration tests cannot
//! reach: the acceptance override (`Session::accept`, test-only), so no tuned ecology number
//! decides whether Populate founds, and the check debounces (`map_life.*` registry rows),
//! set long so no automatic rerun races the reads.
//!
//! Tolerances: water totals are sums of a few hundred f64 cell volumes plus the lumped
//! stores, all O(1 m³); rounding is ~1e-15 relative. `close` allows 1e-9 · max(1, total),
//! the contract's own closure bar (`last.closed`), still five orders below the smallest
//! authored amount used here (1e-3 m³).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;
use crate::Reply;
use cubarium_voxel::{Landform, Recipe, SpringReport};
use cubarium_voxel_sim::params::Params;

// ---- fixtures -------------------------------------------------------------------------

struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map2-indep-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn session() -> Session {
    Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() })
}

/// A ticket's reply, waited for at most 90 s.
fn wait(s: &Session, ticket: u64) -> Result<Value, String> {
    let deadline = Instant::now() + Duration::from_secs(90);
    loop {
        match s.take_reply(ticket) {
            Reply::Ready(r) => return r,
            Reply::Pending => {
                assert!(Instant::now() < deadline, "ticket {ticket}: no reply in 90 s");
                std::thread::sleep(Duration::from_millis(2));
            }
            other => panic!("ticket {ticket}: {other:?}"),
        }
    }
}

fn edit(s: &Session, cmd: Value) -> Result<Value, String> {
    wait(s, s.map_edit(&cmd))
}

/// Waits (at most 60 s) until `done` holds.
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "{what}: not within 60 s");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn snap(s: &Session) -> EditorSnapshot {
    take_snapshot(&s.to_sim).expect("an editor snapshot")
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

fn total(s: &Session) -> f64 {
    s.map_state()["water"]["books"]["total_m3"].as_f64().expect("books.total_m3")
}

/// `ticks` water ticks through `water_step`, waited for on the editor world's own clock.
fn step(s: &Session, ticks: u64) {
    let t0 = snap(s).world.tick();
    edit(s, json!({"op": "water_step", "ticks": ticks})).expect("water_step");
    until("the water steps", || snap(s).world.tick() >= t0 + ticks);
}

/// A flat 8×9×5 editor map, 0.2 m voxels, ground 0.8 m (solid y 0–3), closed budget.
/// `floor_m` is the spring's aquifer floor (`reentry_floor_head_m`).
fn flat(floor_m: f64) -> Prepared {
    let config = cubarium_voxel::Config {
        width: 8,
        height: 9,
        depth: 5,
        voxel_m: 0.2,
        initial_aquifer_head_m: 0.5,
        reentry_floor_head_m: floor_m,
        closed_water_budget: true,
        ..Default::default()
    };
    Prepared {
        world: map::flat_blank(config, Some(0.8)).unwrap(),
        flora: Flora::new(Default::default()),
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "flat".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    }
}

/// A flat map with its water added (stage `live`); the total right after Add water.
fn flat_live(s: &Session, floor_m: f64) -> f64 {
    wait(s, s.install_editor(flat(floor_m))).expect("installed");
    let got = wait(s, s.map_add_water(&json!({}))).expect("Add water");
    assert_eq!(got["water"]["stage"], "live", "{got}");
    total(s)
}

/// A short staged ring where life can be placed (as the founding stages build terrain).
fn ring() -> Prepared {
    let mut recipe = Recipe::DEFAULT;
    recipe.water.min_lake_m2 = 0.0;
    recipe.water.min_tier_pools = 0;
    let mut cfg = cubarium_voxel::Config {
        width: 32,
        height: 24,
        depth: 4,
        voxel_m: 0.25,
        seed: 6,
        landform: Landform::Staged(recipe),
        ..cubarium_voxel::Config::default()
    };
    cfg.climate.opening_min_s = 1.0;
    let world = World::dry(cfg.clone()).unwrap();
    let (flora, fauna) = LayerConfig::new(&Params::defaults(), cfg.voxel_m).layers();
    Prepared { world, flora, fauna, label: "ring".into(), exec: SimParams { world: cfg, threads: 1, ..SimParams::default() } }
}

/// The ring installed, water added through the real verb, and Populate's acceptance verdict
/// overridden so the test does not depend on tuned ecology.
fn ring_live() -> Session {
    let mut s = session();
    s.accept = Some(|_| true);
    wait(&s, s.install_editor(ring())).expect("ring installed");
    wait(&s, s.map_add_water(&json!({}))).expect("Add water on the ring");
    s
}

fn books_of(w: &World) -> [(&'static str, f64); 7] {
    let b = w.books();
    [
        ("total", b.total_m3),
        ("free", b.free_m3),
        ("pore", b.pore_m3),
        ("aquifer", b.aquifer_m3),
        ("reservoir", b.reservoir_m3),
        ("atmosphere", b.atmosphere_m3),
        ("cloud", b.cloud_m3),
    ]
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

// ---- water: hose, drain, rebuild, spring ----------------------------------------------

/// Plan §3 / §11: the hose and drain change the world's total by exactly the authored
/// amount; a partial drain takes exactly what was asked, an over-large one at most what is
/// there; the authored net follows. The total is read two ways: the session's books and the
/// world's own store sum.
#[test]
fn hose_and_drain_change_the_total_by_exactly_the_authored_amount() {
    let s = session();
    let t0 = flat_live(&s, 0.0);
    assert!(close(snap(&s).world.view().total_water_m3(), t0), "books and world agree after Add water");

    // y = 6 is open air two cells above the ground; one 0.008 m³ cell holds this.
    let hose = 0.003;
    let got = edit(&s, json!({"op": "hose", "at": [2, 6, 2], "volume_m3": hose, "stroke": 1})).unwrap();
    assert!(close(got["accepted_m3"].as_f64().unwrap(), hose), "a pour that fits is taken whole: {got}");
    let t1 = total(&s);
    assert!(close(t1, t0 + hose), "hose: {t0} + {hose} should be {t1}");
    assert!(close(snap(&s).world.view().total_water_m3(), t1), "the world holds what the books say");

    let part = 0.001;
    let got = edit(&s, json!({"op": "drain", "at": [2, 6, 2], "volume_m3": part, "stroke": 2})).unwrap();
    assert!(close(got["removed_m3"].as_f64().unwrap(), part), "a drain the cell can cover takes exactly that: {got}");
    let t2 = total(&s);
    assert!(close(t2, t1 - part), "drain: {t1} − {part} should be {t2}");

    // Ask for far more than the column holds: it takes at most what is there.
    let got = edit(&s, json!({"op": "drain", "at": [2, 6, 2], "volume_m3": 10.0, "stroke": 3})).unwrap();
    let removed = got["removed_m3"].as_f64().unwrap();
    assert!(removed > 0.0 && removed <= t2 + 1e-12, "capped by what is there: {got}");
    assert!(removed < 1.0, "it never takes the ten cubic metres asked for: {removed}");
    let t3 = total(&s);
    assert!(close(t3, t2 - removed), "drain: {t2} − {removed} should be {t3}");
    assert!(close(snap(&s).world.view().total_water_m3(), t3));

    let net = s.map_state()["water"]["books"]["authored_net_m3"].as_f64().unwrap();
    assert!(close(net, hose - part - removed), "authored net {net} is the sum of the authored amounts");
    assert!(close(t3, t0 + net), "the total moved by the authored net and nothing else");
}

/// Plan §3 / §11: Rebuild prepares water again from the initial inventory **plus** the
/// authored net, so it keeps the total the hose and drain made, even after the water ran.
#[test]
fn rebuild_keeps_the_total_including_authored_water() {
    let s = session();
    let t0 = flat_live(&s, 0.0);
    edit(&s, json!({"op": "hose", "at": [2, 6, 2], "volume_m3": 0.004})).unwrap();
    edit(&s, json!({"op": "hose", "at": [5, 7, 1], "volume_m3": 0.002})).unwrap();
    // Let the poured water fall to the ground, then drain it where it lies: that cell's net
    // pour is negative, so the replay has a withdrawal as well as additions to make.
    step(&s, 6);
    let got = edit(&s, json!({"op": "drain", "at": [2, 4, 2], "volume_m3": 0.0015})).unwrap();
    let drained = got["removed_m3"].as_f64().unwrap();
    assert!(drained > 0.0, "fixture: the drain found the fallen water: {got}");
    let pours = lock(&s.editor).current.as_ref().unwrap().meta.water_intent.clone().unwrap().authored.pours;
    assert!(pours.iter().any(|p| p.m3 < 0.0) && pours.iter().any(|p| p.m3 > 0.0), "fixture: both signs authored: {pours:?}");
    let net = 0.004 + 0.002 - drained;
    step(&s, 4); // the water runs between authoring and Rebuild
    let tick_before = snap(&s).world.tick();

    let got = wait(&s, s.map_rebuild_water()).expect("Rebuild");
    assert_eq!(got["water"]["stage"], "live", "{got}");
    let short = got["applied"]["short_m3"].as_f64().unwrap();
    assert_eq!(short, 0.0, "the aquifer covers this small withdrawal: {got}");
    let after = total(&s);
    assert!(close(after, t0 + net), "rebuilt total {after} should be initial {t0} + authored {net}");
    assert!(close(snap(&s).world.view().total_water_m3(), after));
    assert!(close(s.map_state()["water"]["books"]["authored_net_m3"].as_f64().unwrap(), net), "Rebuild keeps the authored net");
    assert!(snap(&s).world.tick() < tick_before, "the water was prepared again, not kept from before");
}

/// One spring arm after `ticks` water ticks on a flat map.
struct Arm {
    s: Session,
    books: [(&'static str, f64); 7],
    free: Vec<f64>,
    /// The session's spring readout when the spring was set.
    set: Value,
    /// The world's own spring report after the ticks.
    report: SpringReport,
}

fn spring_arm(floor_m: f64, rate_m3_s: f64, ticks: u64) -> Arm {
    let s = session();
    flat_live(&s, floor_m);
    // y = 6: open air, above the water table (head 0.5 m < 6 × 0.2 m), so the head-driven
    // seep is zero in every arm and the stream is the only thing the rate can change.
    let got = edit(&s, json!({"op": "spring", "at": [3, 6, 2], "rate_m3_s": rate_m3_s, "supply": "aquifer"})).unwrap();
    let set = got["spring"].clone();
    step(&s, ticks);
    let w = snap(&s).world;
    let report = w.spring_report().expect("the spring is set");
    Arm { books: books_of(&w), free: w.view().free.to_vec(), set, report, s }
}

/// Plan §3: a spring moves water between stores and never makes it; a rate with no supply
/// left delivers nothing, and the readout says so. Oracle: with the aquifer at or under the
/// spring's floor, a large rate leaves the world exactly as a zero rate does. Positive
/// control: with supply above the floor the same rate does change the world, so the
/// comparison can see a delivery, and the session's readout counts that supply down.
#[test]
fn a_spring_with_an_empty_supply_delivers_nothing() {
    let (rate, ticks) = (0.05, 20);
    // Floor 0.75 m over a 0.5 m water table: no supply.
    let empty = spring_arm(0.75, rate, ticks);
    assert_eq!(empty.set["supply_left_m3"].as_f64(), Some(0.0), "fixture: the supply starts empty: {}", empty.set);
    assert_eq!(empty.set["empty"], true, "the readout says the supply is empty: {}", empty.set);
    assert_eq!(empty.report.supply_left_m3, 0.0, "fixture: nothing recharged it past the floor: {:?}", empty.report);
    assert_eq!(empty.report.stream_m3_s, 0.0, "the stream delivered nothing: {:?}", empty.report);
    let none = spring_arm(0.75, 0.0, ticks);
    for ((name, a), (_, b)) in empty.books.iter().zip(none.books.iter()) {
        assert!(close(*a, *b), "{name}: {a} with the rate, {b} without; an empty spring changed the world");
    }
    let moved = empty.free.iter().zip(&none.free).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
    assert!(moved <= 1e-12, "no cell got water from an empty spring (largest difference {moved})");

    // Positive control: floor 0 m, supply above it.
    let full = spring_arm(0.0, rate, ticks);
    let left = full.set["supply_left_m3"].as_f64().unwrap();
    assert!(left > 0.0 && full.set["empty"] == false, "fixture: the control has supply: {}", full.set);
    assert!(full.report.stream_m3_s > 0.0, "control: the world reports its stream: {:?}", full.report);
    let dry = spring_arm(0.0, 0.0, ticks);
    let aq = |b: &[(&str, f64); 7]| b[3].1;
    let free = |b: &[(&str, f64); 7]| b[1].1;
    assert!(aq(&full.books) < aq(&dry.books) - 1e-6, "control: a supplied spring draws the aquifer down");
    assert!(free(&full.books) > free(&dry.books) + 1e-6, "control: and puts it out as free water");
    assert!(close(full.books[0].1, dry.books[0].1), "control: it moves water, it never makes it");

    // Plan §11 "see its supply count down": the session's readout follows running water.
    let s = &full.s;
    let before = s.map_state()["water"]["spring"]["supply_left_m3"].as_f64().unwrap();
    edit(s, json!({"op": "water_run", "running": true, "speed": 4.0})).unwrap();
    until("the readout counts the supply down", || {
        s.map_state()["water"]["spring"]["supply_left_m3"].as_f64().unwrap() < before
    });
    edit(s, json!({"op": "water_run", "running": false})).unwrap();
    assert!(s.map_state()["water"]["spring"]["stream_m3_s"].as_f64().unwrap() > 0.0, "the readout shows the stream");
}

// ---- checks ---------------------------------------------------------------------------

/// Plan §5 / §11 and contract §2: a check row tagged with revisions that have since moved is
/// kept but never shown as current. A water authoring action moves only `w` and `water`,
/// so a comparison on terrain or population alone would miss it.
#[test]
fn a_check_result_tagged_with_old_revisions_is_not_shown_as_current() {
    let s = session();
    flat_live(&s, 0.0);
    {
        // Long debounces: only "Run checks" starts a run, so nothing reruns under the reads.
        let mut e = lock(&s.editor);
        e.checks.config.checks_debounce_ms = 600_000;
        e.checks.config.checks_background_debounce_ms = 600_000;
    }
    let got = wait(&s, s.map_checks_run()).unwrap();
    let run = got["run"].clone();
    until("the background run finishes", || {
        let c = s.map_checks();
        c["background"]["run"] == run && c["background"]["state"] == "done"
    });
    let c = s.map_checks();
    let rows = c["rows"].as_array().unwrap().clone();
    assert!(!rows.is_empty(), "the background tier says something on a lifeless map: {c}");
    for r in &rows {
        assert_eq!(r["revisions"], c["revisions"], "fresh rows carry the current revisions: {r}");
        assert_eq!(r["current"], true, "{r}");
    }

    edit(&s, json!({"op": "hose", "at": [2, 6, 2], "volume_m3": 0.001})).unwrap();
    let c = s.map_checks();
    let now = c["revisions"].clone();
    assert_ne!(now, rows[0]["revisions"], "the hose moved a revision");
    let after = c["rows"].as_array().unwrap();
    assert_eq!(after.len(), rows.len(), "out-of-date rows are kept: {c}");
    for r in after {
        assert_ne!(r["revisions"], now, "no run since the edit: {r}");
        assert_eq!(r["current"], false, "a row from before the hose is not current: {r}");
    }
    assert!(after.iter().all(|r| r["current"] != true));

    // A new run brings current rows back.
    let got = wait(&s, s.map_checks_run()).unwrap();
    let run = got["run"].clone();
    until("the second run finishes", || {
        let c = s.map_checks();
        c["background"]["run"] == run && c["background"]["state"] == "done"
    });
    let c = s.map_checks();
    for r in c["rows"].as_array().unwrap().iter().filter(|r| r["tier"] == "background") {
        assert_eq!(r["current"], r["revisions"] == c["revisions"], "current means tagged with the current revisions: {r}");
    }
}

// ---- life on live water ---------------------------------------------------------------

/// Plan §2 / §3 / §11: Populate on live water that has moved since it was prepared adds no
/// water, moves none between stores (no settle, no pour priming the spring) and runs no
/// water tick; then running water in the editor advances no plant or animal.
#[test]
fn populate_on_moved_live_water_adds_no_water_and_water_ticks_move_no_life() {
    let s = ring_live();
    step(&s, 5); // the water moved since W: Populate reads it as it stands
    let a = snap(&s);
    let before = books_of(&a.world);
    let tick = a.world.tick();

    let got = wait(&s, s.map_populate(&json!({}))).expect("Populate");
    assert_eq!(got["ok"], true, "{got}");
    let b = snap(&s);
    let (stands, bodies) = (b.flora.view().stands.len(), b.fauna.animals().len());
    assert!(stands > 0 && bodies > 0, "fixture: Populate placed plants and animals ({stands}, {bodies}): {got}");
    for ((name, x), (_, y)) in before.iter().zip(books_of(&b.world).iter()) {
        assert!(close(*x, *y), "{name}: {x} before Populate, {y} after");
    }
    assert_eq!(b.world.tick(), tick, "Populate ran no water tick");

    // Life never runs in the editor: water ticks move no plant or animal and no life clock.
    let (ft, at) = (b.flora.tick(), b.fauna.tick());
    let plants = format!("{:?}", b.flora.view().stands);
    let animals: Vec<String> = b.fauna.animals().iter().map(|a| format!("{} {:?} {:?}", a.id, a.site, a.pose)).collect();
    step(&s, 10);
    let c = snap(&s);
    assert!(c.world.tick() >= tick + 10, "the water ran");
    assert_eq!((c.flora.tick(), c.fauna.tick()), (ft, at), "no plant or animal clock moved");
    assert_eq!(format!("{:?}", c.flora.view().stands), plants, "no plant grew, spread or died");
    let now: Vec<String> = c.fauna.animals().iter().map(|a| format!("{} {:?} {:?}", a.id, a.site, a.pose)).collect();
    assert_eq!(now, animals, "no animal moved, was born or died");
}

/// Plan §4 and contract §2: an authored entry the placement checks refuse is listed and kept
/// in the intent, never dropped on save, and is still there after a second load.
#[test]
fn an_authored_entry_the_checks_refuse_survives_save_and_load() {
    let s = ring_live();
    wait(&s, s.map_populate(&json!({}))).expect("Populate");
    let scratch = Scratch::new("refused");
    let first = scratch.0.join("first");
    wait(&s, s.map_save(&first, "first", b"")).expect("save");

    // Author one more plant by hand in the map document: a copy of a real entry, moved to
    // the top row of the world, open air over open air, which no plant can stand on.
    let height = 24u32; // ring()'s height
    let path = first.join("map.json");
    let mut doc = read_json(&path);
    let pop = &mut doc["population_intent"];
    let id = pop["next_id"].as_u64().unwrap();
    let mut plant = pop["plants"][0].clone();
    let face = plant["face"].clone();
    plant["id"] = json!(id);
    plant["face"] = json!([face[0], height - 1, face[2]]);
    pop["plants"].as_array_mut().unwrap().push(plant);
    pop["next_id"] = json!(id + 1);
    let typed = intent::parse(pop).expect("the edited intent parses");
    doc["population_digest"] = json!(intent::digest(&typed));
    std::fs::write(&path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();

    let refused_after_load = |dir: &Path| {
        wait(&s, s.map_load(dir)).expect("the edited map loads");
        until("the intent is re-applied", || {
            let st = s.map_state();
            st["life"]["applied"] == true && st["state"] != "working"
        });
        let st = s.map_state();
        assert_eq!(st["life"]["mode"], "authored", "{st}");
        assert!(st["life"]["refused"].as_u64().unwrap() >= 1, "the re-apply refused the entry: {}", st["life"]);
        let e = lock(&s.editor);
        assert!(e.life.refused.iter().any(|r| r.id == id), "our entry is among the refusals: {:?}", e.life.refused);
        assert!(e.life.intent.plants.iter().any(|p| p.id == id), "a refused entry stays in the intent");
    };
    refused_after_load(&first);

    let second = scratch.0.join("second");
    wait(&s, s.map_save(&second, "second", b"")).expect("save after the refusal");
    let saved = read_json(&second.join("map.json"));
    assert!(
        saved["population_intent"]["plants"].as_array().unwrap().iter().any(|p| p["id"] == id),
        "the refused entry was written back"
    );
    refused_after_load(&second);
}

// ---- the map file ---------------------------------------------------------------------

/// Plan §6 / contract §4: a `water.bin` whose keys do not match the map is never used; the
/// water is prepared again from the intent, keeping the total. The tag tampered here is
/// the terrain key (the core test tampers the water key).
#[test]
fn a_water_bin_whose_terrain_key_does_not_match_is_not_used() {
    let s = session();
    flat_live(&s, 0.0);
    edit(&s, json!({"op": "hose", "at": [2, 6, 2], "volume_m3": 0.003})).unwrap();
    step(&s, 5); // the saved water differs from a fresh preparation of the same intent
    let saved = snap(&s).world;
    let saved_total = total(&s);
    let scratch = Scratch::new("waterbin");
    let dir = scratch.0.join("live");
    wait(&s, s.map_save(&dir, "live", b"")).expect("save");
    assert!(dir.join("water.bin").exists(), "fixture: a live save writes water.bin");

    let path = dir.join("map.json");
    let mut doc = read_json(&path);
    assert!(doc["water_bin"]["terrain_digest"].is_string(), "fixture: {}", doc["water_bin"]);
    doc["water_bin"]["terrain_digest"] = json!("0".repeat(64));
    std::fs::write(&path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();

    wait(&s, s.map_load(&dir)).expect("a mismatched water.bin is ignored, never a refusal");
    let st = s.map_state();
    assert_eq!(st["water"]["water_bin"], "rebuilt", "{}", st["water"]);
    assert_eq!(st["water"]["stage"], "live");
    let w = snap(&s).world;
    assert_ne!(w.view().free, saved.view().free, "the saved distribution was not installed");
    assert_ne!(w.tick(), saved.tick());
    assert!(close(total(&s), saved_total), "rebuilt from intent, keeping the total");
}

/// Contract §4: a dry, lifeless map in 1a's shape loads as stage `dry` and mode `none`, can
/// neither run water nor Populate, and saves back with no water.bin and no intent.
#[test]
fn a_dry_lifeless_map_loads_as_dry_and_none_and_saves_back_unchanged_in_shape() {
    let scratch = Scratch::new("dry");
    let dir = scratch.0.join("old");
    let world = flat(0.0).world;
    map::save_map(&dir, &world, &map::MapMeta::new("old", &world), None, None).unwrap();
    let doc = read_json(&dir.join("map.json"));
    for key in ["water_intent", "population_intent", "water_bin"] {
        assert!(doc.get(key).is_none_or(Value::is_null), "fixture: a 1a-shaped map has no {key}");
    }

    let s = session();
    wait(&s, s.map_load(&dir)).expect("a 1a map loads");
    let st = s.map_state();
    assert_eq!(st["water"]["stage"], "dry", "{}", st["water"]);
    assert_eq!(st["water"]["water_bin"], "none");
    assert_eq!(st["life"]["mode"], "none", "{}", st["life"]);
    assert_eq!(snap(&s).world.view().total_water_m3(), 0.0);
    assert!(edit(&s, json!({"op": "water_run", "running": true})).unwrap_err().starts_with("map_dry"));
    assert!(wait(&s, s.map_populate(&json!({}))).unwrap_err().starts_with("map_dry"));

    let out = scratch.0.join("again");
    wait(&s, s.map_save(&out, "again", b"")).expect("save");
    assert!(!out.join("water.bin").exists());
    let back = read_json(&out.join("map.json"));
    for key in ["water_intent", "population_intent", "water_bin"] {
        assert!(back.get(key).is_none_or(Value::is_null), "still 1a-readable: no {key}");
    }
    assert_eq!(back["required_capabilities"], doc["required_capabilities"]);
}
