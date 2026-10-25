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


// ---- MAP-2-FIX ------------------------------------------------------------------------
// The first real-session drive (labd 1024-104154): a held hose moved `w` 8940 times, poured
// 0.68 m³ of a 20 m³ aim as a one-cell pillar, and the world took 28 ticks in 300 s.

/// The tiny flat map with the hose's reach set explicitly (`reach_m`), wet. Ground fills rows
/// 0–3 (0.8 m at 0.2 m voxels); row 4 is the first air row. A cell holds 0.008 m³.
fn wet_flat(s: &Session, reach_m: f64) {
    let mut config = cubarium_voxel::Config {
        width: 8,
        height: 9,
        depth: 5,
        voxel_m: 0.2,
        initial_aquifer_head_m: 0.5,
        closed_water_budget: true,
        ..Default::default()
    };
    config.map_editor.hose_reach_m = reach_m;
    let prepared = Prepared {
        world: map::flat_blank(config, Some(0.8)).unwrap(),
        flora: Flora::new(Default::default()),
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "fixture".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    };
    reply(s, s.install_editor(prepared)).unwrap();
    reply(s, s.map_add_water(&json!({}))).unwrap();
}

fn revisions(s: &Session) -> Value {
    s.map_state()["revisions"].clone()
}

fn total(s: &Session) -> f64 {
    snapshot(s).world.books().total_m3
}

#[test]
fn edits_that_change_nothing_move_no_revision_and_leave_the_map_clean() {
    let s = session();
    wet_flat(&s, 10.0);
    let root = std::env::temp_dir().join(format!("cubarium-map-2-fix-noop-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    reply(&s, s.map_save(&root.join("m"), "M", b"")).unwrap();
    assert_eq!(s.map_state()["dirty"], false, "a saved map is clean");
    let rev = revisions(&s);
    let state = s.map_state();
    let open = state["water"]["outlet"]["open"].as_bool().unwrap();
    let head = state["water"]["inputs"]["water_table_head_m"].clone();
    let before = total(&s);
    // A hose of nothing, a hose into solid ground, a drain of a dry cell.
    let got = edit(&s, json!({"op": "hose", "at": [1, 4, 1], "volume_m3": 0.0, "stroke": 1})).unwrap();
    assert_eq!(got["accepted_m3"], 0.0);
    let got = edit(&s, json!({"op": "hose", "at": [1, 2, 1], "volume_m3": 0.01, "stroke": 2})).unwrap();
    assert_eq!(got["accepted_m3"], 0.0, "solid ground takes no water: {got}");
    let got = edit(&s, json!({"op": "drain", "at": [1, 7, 1], "volume_m3": 0.01, "stroke": 3})).unwrap();
    assert_eq!(got["removed_m3"], 0.0, "{got}");
    // Inputs set to what they already are.
    edit(&s, json!({"op": "outlet", "open": open})).unwrap();
    edit(&s, json!({"op": "water_table", "head_m": head})).unwrap();
    let spring = s.map_state()["water"]["spring"].clone();
    if spring.is_null() {
        edit(&s, json!({"op": "spring", "at": null})).unwrap();
    } else {
        edit(&s, json!({"op": "spring", "at": spring["at"], "rate_m3_s": spring["rate_m3_s"], "supply": spring["supply"]})).unwrap();
    }
    assert_eq!(revisions(&s), rev, "no revision moves for an edit that changes nothing");
    let state = s.map_state();
    assert_eq!(state["dirty"], false, "the map stays clean");
    assert_eq!(state["water"]["stage"], "live", "no input went stale");
    assert_eq!(total(&s), before, "no water came or went");
    // A real edit still moves them.
    edit(&s, json!({"op": "outlet", "open": !open})).unwrap();
    assert!(revisions(&s)["w"].as_u64() > rev["w"].as_u64());
    assert_eq!(s.map_state()["dirty"], true);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_held_hose_keeps_pouring_its_rate_into_the_lowest_room_near_the_spot() {
    let s = session();
    wet_flat(&s, 10.0);
    // Twenty sends of 0.05 m³ at one spot: 1 m³, 125 cells' worth, far more than the
    // column over the spot (rows 4–8, 0.04 m³) holds. The world is paused, so only the hose
    // moves water.
    let cell = 0.2f64.powi(3);
    let mut poured = 0.0;
    for k in 0..20 {
        let before = total(&s);
        let got = edit(&s, json!({"op": "hose", "at": [1, 4, 1], "volume_m3": 0.05, "stroke": 1})).unwrap();
        let accepted = got["accepted_m3"].as_f64().unwrap();
        assert!((accepted - 0.05).abs() < 1e-12, "send {k} poured its whole volume: {got}");
        let after = total(&s);
        assert!((before + accepted - after).abs() < 1e-9 * after.max(1.0), "send {k}: books exact");
        assert_eq!(s.map_state()["water"]["books"]["last"]["closed"], true);
        poured += accepted;
    }
    let snap = snapshot(&s);
    let intent = snap.meta.water_intent.as_ref().unwrap();
    assert!((intent.authored.net_m3 - poured).abs() < 1e-9);
    // Lowest first: 1 m³ fills rows 4, 5 and 6 (40 cells each, 0.96 m³) and starts row 7;
    // nothing reaches row 8, where a column pour would have stacked first.
    let free = |x: u32, y: u32, z: u32| snap.world.view().free[snap.world.config().index(i64::from(x), y, z)];
    for y in 4..=6 {
        for z in 0..5 {
            for x in 0..8 {
                assert!(free(x, y, z) >= 1.0 - 1e-9, "({x}, {y}, {z}) is full before anything goes higher");
            }
        }
    }
    assert!(intent.authored.pours.iter().all(|p| p.cell[1] <= 7), "nothing poured above row 7");
    let row7: f64 = intent.authored.pours.iter().filter(|p| p.cell[1] == 7).map(|p| p.m3).sum();
    assert!((row7 - (1.0 - 120.0 * cell)).abs() < 1e-9, "row 7 holds the rest: {row7}");
}

#[test]
fn the_hose_spreads_no_farther_than_its_reach() {
    let s = session();
    // Reach 0.2 m: one cell either way across the ground from the spot (x wraps).
    wet_flat(&s, 0.2);
    let got = edit(&s, json!({"op": "hose", "at": [0, 4, 2], "volume_m3": 0.1, "stroke": 1})).unwrap();
    assert!((got["accepted_m3"].as_f64().unwrap() - 0.1).abs() < 1e-12, "{got}");
    let snap = snapshot(&s);
    for p in &snap.meta.water_intent.as_ref().unwrap().authored.pours {
        let [x, _, z] = p.cell;
        assert!([7, 0, 1].contains(&x) && (1..=3).contains(&z), "{:?} is beyond the reach", p.cell);
    }
    // A full neighbourhood refuses what it cannot hold: 3 × 3 cells × rows 4–8 is 0.36 m³.
    let got = edit(&s, json!({"op": "hose", "at": [0, 4, 2], "volume_m3": 1.0, "stroke": 2})).unwrap();
    let accepted = got["accepted_m3"].as_f64().unwrap();
    assert!((accepted - (0.36 - 0.1)).abs() < 1e-9, "only the room within reach: {got}");
}

#[test]
fn a_flood_of_edits_does_not_stop_the_water_running() {
    let s = session();
    wet_flat(&s, 10.0);
    edit(&s, json!({"op": "water_run", "running": true, "speed": 1.0})).unwrap();
    // A client that always has 64 edits waiting (the hose sent one a frame, each slower to
    // answer than a frame on a 512² map): the loop never finds its queue empty.
    let mut waiting = std::collections::VecDeque::new();
    let send = |s: &Session| s.map_edit(&json!({"op": "hose", "at": [3, 6, 2], "volume_m3": 1e-7, "stroke": 1}));
    for _ in 0..64 {
        waiting.push_back(send(&s));
    }
    // A starved loop never ticks; a running one ticks 20 times a second at speed 1. The flood
    // goes on until the world has ticked 5 times (bounded), so a loaded host can't fail it.
    let t0 = s.status().tick;
    let end = Instant::now() + Duration::from_secs(10);
    while s.status().tick - t0 < 5 && Instant::now() < end {
        let t = waiting.pop_front().unwrap();
        reply(&s, t).unwrap();
        waiting.push_back(send(&s));
    }
    let ticked = s.status().tick - t0;
    for t in waiting {
        let _ = reply(&s, t);
    }
    assert!(ticked >= 5, "the world took {ticked} ticks in 10 s under a flood of edits");
}

#[test]
fn a_placed_spring_reads_back_in_its_reply_and_the_state_after_it() {
    let s = session();
    wet_flat(&s, 10.0);
    let got = edit(&s, json!({"op": "spring", "at": [2, 4, 2], "rate_m3_s": 0.01, "supply": "aquifer"})).unwrap();
    assert_eq!(got["spring"]["at"], json!([2, 4, 2]), "{got}");
    let spring = s.map_state()["water"]["spring"].clone();
    assert_eq!((spring["at"].clone(), spring["supply"].clone()), (json!([2, 4, 2]), json!("aquifer")), "{spring}");
    let moved = edit(&s, json!({"op": "spring", "at": [5, 4, 3], "supply": "core"})).unwrap();
    assert_eq!(moved["spring"]["at"], json!([5, 4, 3]));
    assert_eq!(s.map_state()["water"]["spring"]["supply"], "core");
}
