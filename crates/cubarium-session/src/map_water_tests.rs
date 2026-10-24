//! MAP-WATER's own session checks (map editor 2 contract §1): Add water, the run switch
//! stepping water alone, the hose's books, the busy and dry refusals, and save/load with
//! `water.bin`. A tiny flat editor map; every wait is bounded.
use super::*;

fn session() -> Session {
    Session::new(SessionOptions {
        feed: false,
        exec: SimParams { threads: 1, ..Default::default() },
        ..Default::default()
    })
}

fn reply(s: &Session, ticket: u64) -> Result<Value, String> {
    s.tickets().receive(ticket)
}

fn edit(s: &Session, cmd: Value) -> Result<Value, String> {
    reply(s, s.map_edit(&cmd))
}

/// A tiny flat editor map, installed.
fn installed(s: &Session) {
    let config = cubarium_voxel::Config {
        width: 8,
        height: 9,
        depth: 5,
        voxel_m: 0.2,
        initial_aquifer_head_m: 0.5,
        closed_water_budget: true,
        ..Default::default()
    };
    let prepared = Prepared {
        world: map::flat_blank(config, Some(0.8)).unwrap(),
        flora: Flora::new(Default::default()),
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "fixture".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    };
    reply(s, s.install_editor(prepared)).unwrap();
}

fn snapshot(s: &Session) -> super::map_session::EditorSnapshot {
    take_snapshot(&s.to_sim).unwrap()
}

#[test]
fn water_edits_before_add_water_are_dry_and_add_water_makes_it_live() {
    let s = session();
    installed(&s);
    assert_eq!(s.map_state()["water"]["stage"], "dry");
    let err = edit(&s, json!({"op": "water_run", "running": true})).unwrap_err();
    assert!(err.starts_with("map_dry"), "{err}");
    let err = edit(&s, json!({"op": "hose", "at": [1, 5, 1], "volume_m3": 0.001, "stroke": 1})).unwrap_err();
    assert!(err.starts_with("map_dry"), "{err}");
    let before = s.map_state()["revisions"].clone();
    let got = reply(&s, s.map_add_water(&json!({}))).unwrap();
    assert_eq!(got["water"]["stage"], "live", "{got}");
    let state = s.map_state();
    assert_eq!(state["water"]["water_bin"], "rebuilt");
    for key in ["w", "water"] {
        assert!(state["revisions"][key].as_u64() > before[key].as_u64(), "{key} moves on Add water");
    }
    for key in ["t", "p"] {
        assert_eq!(state["revisions"][key], before[key], "{key} does not move on Add water");
    }
    assert!(snapshot(&s).world.view().total_water_m3() > 0.0);
    let err = reply(&s, s.map_add_water(&json!({}))).unwrap_err();
    assert!(err.starts_with("map_wet"), "{err}");
}

#[test]
fn water_run_advances_the_world_and_no_life_clock() {
    let s = session();
    installed(&s);
    reply(&s, s.map_add_water(&json!({}))).unwrap();
    let a = snapshot(&s);
    let (tick, flora, fauna) = (a.world.tick(), a.flora.tick(), a.fauna.tick());
    let bodies = a.fauna.animals().len();
    edit(&s, json!({"op": "water_run", "running": true, "speed": 4.0})).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while s.status().tick < tick + 8 {
        assert!(Instant::now() < deadline, "the water never ran: {:?}", s.status());
        std::thread::sleep(Duration::from_millis(5));
    }
    edit(&s, json!({"op": "water_run", "running": false})).unwrap();
    let b = snapshot(&s);
    assert!(b.world.tick() >= tick + 8);
    assert_eq!((b.flora.tick(), b.fauna.tick()), (flora, fauna), "no plant or animal clock moved");
    assert_eq!(b.fauna.animals().len(), bodies);
    // water_step takes its ticks even while paused.
    let t = b.world.tick();
    edit(&s, json!({"op": "water_step", "ticks": 3})).unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while snapshot(&s).world.tick() < t + 3 {
        assert!(Instant::now() < deadline, "the steps never ran");
        std::thread::sleep(Duration::from_millis(5));
    }
    // A step taken while paused refreshes the readout too (MAP-2-INDEP found it stale).
    let deadline = Instant::now() + Duration::from_secs(20);
    while s.map_state()["water"]["books"]["as_of_tick"].as_u64().unwrap_or(0) < t + 3 {
        assert!(Instant::now() < deadline, "the books never caught up with the steps: {}", s.map_state()["water"]["books"]);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_hose_and_drain_close_their_books_and_author_intent() {
    let s = session();
    installed(&s);
    reply(&s, s.map_add_water(&json!({}))).unwrap();
    let w = s.map_state()["revisions"]["w"].as_u64().unwrap();
    // x wraps: -7 is 1 on an eight-wide map.
    let got = edit(&s, json!({"op": "hose", "at": [-7, 6, 2], "volume_m3": 0.002, "stroke": 1})).unwrap();
    assert!((got["accepted_m3"].as_f64().unwrap() - 0.002).abs() < 1e-12, "{got}");
    let state = s.map_state();
    let last = &state["water"]["books"]["last"];
    assert_eq!(last["closed"], true, "{last}");
    assert!((state["water"]["books"]["authored_net_m3"].as_f64().unwrap() - 0.002).abs() < 1e-12);
    assert!(state["revisions"]["w"].as_u64().unwrap() > w);
    let got = edit(&s, json!({"op": "drain", "at": [1, 6, 2], "volume_m3": 1.0, "stroke": 2})).unwrap();
    let removed = got["removed_m3"].as_f64().unwrap();
    assert!(removed > 0.0, "{got}");
    assert_eq!(s.map_state()["water"]["books"]["last"]["closed"], true);
    let err = edit(&s, json!({"op": "hose", "at": [1, 99, 2], "volume_m3": 0.001})).unwrap_err();
    assert!(err.starts_with("map_cell"), "{err}");
    let err = edit(&s, json!({"op": "spring", "at": [1, 0, 2]})).unwrap_err();
    assert!(err.starts_with("map_cell"), "solid ground: {err}");
}

#[test]
fn a_live_save_writes_water_bin_and_a_stale_one_does_not() {
    let s = session();
    installed(&s);
    reply(&s, s.map_add_water(&json!({}))).unwrap();
    edit(&s, json!({"op": "hose", "at": [2, 6, 2], "volume_m3": 0.003})).unwrap();
    let root = std::env::temp_dir().join(format!("cubarium-map-water-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("live");
    reply(&s, s.map_save(&dir, "Live", b"")).unwrap();
    assert!(dir.join("water.bin").exists());
    let saved = snapshot(&s).world;
    reply(&s, s.map_load(&dir)).unwrap();
    let state = s.map_state();
    assert_eq!((state["water"]["stage"].clone(), state["water"]["water_bin"].clone()), (json!("live"), json!("loaded")));
    assert_eq!(snapshot(&s).world.view().free, saved.view().free);

    let got = edit(&s, json!({"op": "water_table", "head_m": 0.7})).unwrap();
    assert_eq!(got["stale"], true);
    assert_eq!(s.map_state()["water"]["stage"], "stale");
    let stale = root.join("stale");
    reply(&s, s.map_save(&stale, "Stale", b"")).unwrap();
    assert!(!stale.join("water.bin").exists(), "stale water no longer matches its inputs");
    // Its intent says prepared, so the load rebuilds its water.
    reply(&s, s.map_load(&stale)).unwrap();
    let state = s.map_state();
    assert_eq!((state["water"]["stage"].clone(), state["water"]["water_bin"].clone()), (json!("live"), json!("rebuilt")));
    assert_eq!(state["water"]["inputs"]["water_table_head_m"], 0.7);
    let _ = std::fs::remove_dir_all(&root);
}
