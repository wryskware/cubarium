//! MAP-SCULPT's own session checks (map editor 3 contract §9): brush steps through the real
//! dispatcher on tiny editor maps, their transactions, undo and redo (cells, snapshots,
//! chunks), the fade fallback and a hose stroke's undo. Every wait is bounded (the test
//! ticket's 60 s).
use super::super::super::*;
use super::super::lock;
use cubarium_voxel::{CellEdit, Config, Material, Topology, map};

fn session() -> Session {
    Session::new(SessionOptions { feed: false, exec: SimParams { threads: 1, ..Default::default() }, ..Default::default() })
}

fn reply(s: &Session, ticket: u64) -> Result<Value, String> {
    s.tickets().receive(ticket)
}

fn edit(s: &Session, cmd: Value) -> Result<Value, String> {
    reply(s, s.map_edit(&cmd))
}

/// A flat editor map, `w × 12 × d` at 0.2 m: bedrock row 0, rock rows 1–2, soil row 3 (the
/// top), air above; `extra` edits applied before it is installed.
fn installed(s: &Session, topology: Topology, (w, d): (u32, u32), extra: &[CellEdit]) {
    let config = Config {
        width: w,
        height: 12,
        depth: d,
        voxel_m: 0.2,
        topology,
        initial_aquifer_head_m: 0.5,
        closed_water_budget: true,
        ..Default::default()
    };
    let mut world = map::flat_blank(config, Some(0.8)).unwrap();
    world.apply_batch(extra);
    let prepared = Prepared {
        world,
        flora: Flora::new(Default::default()),
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "fixture".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    };
    reply(s, s.install_editor(prepared)).unwrap();
}

fn world(s: &Session) -> World {
    super::super::take_snapshot(&s.to_sim).unwrap().world
}

fn mats(s: &Session) -> Vec<Material> {
    world(s).view().material.to_vec()
}

/// A raise step of `cells` cells per column (strength 4 cells/s over `cells / 4` s, under the
/// 0.25 s cap per step when `cells` is 1).
fn raise(stroke: i64, samples: Value, radius: u32, end: bool) -> Value {
    json!({"op": "sculpt", "kind": "raise", "stroke": stroke, "samples": samples, "radius": radius,
        "strength": 4.0, "dt_s": 0.25, "falloff": "flat", "end": end})
}

#[test]
fn a_sample_past_the_seam_lands_on_its_wrapped_row_and_a_ring_drops_it() {
    let s = session();
    installed(&s, Topology::Torus, (16, 16), &[]);
    let before = mats(&s);
    let got = edit(&s, raise(1, json!([[0, 5, -1]]), 0, true)).unwrap();
    assert_eq!(got["changed"]["cells"], 1, "{got}");
    let after = world(&s);
    let c = after.config().clone();
    let i = c.index(0, 4, 15);
    assert_eq!(after.view().material[i], Material::Soil, "z = -1 is row 15 on a torus");
    let differ: Vec<usize> = (0..before.len()).filter(|&k| before[k] != after.view().material[k]).collect();
    assert_eq!(differ, vec![i], "one cell, once");

    let s = session();
    installed(&s, Topology::Ring, (16, 16), &[]);
    let err = edit(&s, raise(1, json!([[0, 5, -1]]), 0, true)).unwrap_err();
    assert!(err.starts_with("map_brush: no sample inside the world"), "{err}");
    let err = edit(&s, raise(1, json!([[0, 5, 2]]), 99, true)).unwrap_err();
    assert!(err.starts_with("map_brush_size"), "{err}");
}

#[test]
fn raise_then_undo_restores_every_cell_and_redo_gives_the_after() {
    let s = session();
    installed(&s, Topology::Torus, (16, 16), &[]);
    let before = mats(&s);
    let t0 = s.map_state()["revisions"]["t"].as_u64().unwrap();
    edit(&s, raise(1, json!([[5, 5, 5]]), 2, false)).unwrap();
    edit(&s, raise(1, json!([[6, 5, 5]]), 2, true)).unwrap();
    let after = mats(&s);
    assert_ne!(before, after);
    let state = s.map_state();
    assert_eq!(state["undo"]["can_undo"], true, "{}", state["undo"]);
    assert_eq!(state["undo"]["undo_label"], "raise");
    let got = edit(&s, json!({"op": "undo"})).unwrap();
    assert_eq!(got["label"], "raise", "{got}");
    assert_eq!(mats(&s), before, "undo: every cell as before");
    let t1 = s.map_state()["revisions"]["t"].as_u64().unwrap();
    assert!(t1 > t0 + 1, "the steps and the undo each moved t");
    let err = edit(&s, json!({"op": "undo"})).unwrap_err();
    assert!(err.starts_with("map_nothing_to_undo"), "{err}");
    edit(&s, json!({"op": "redo"})).unwrap();
    assert_eq!(mats(&s), after, "redo: every cell as after");
    let err = edit(&s, json!({"op": "redo"})).unwrap_err();
    assert!(err.starts_with("map_nothing_to_redo"), "{err}");
}

#[test]
fn steps_of_one_stroke_are_one_transaction_and_another_stroke_or_idle_closes_it() {
    let s = session();
    installed(&s, Topology::Torus, (16, 16), &[]);
    let base = mats(&s);
    let a = edit(&s, raise(1, json!([[2, 5, 2]]), 1, false)).unwrap();
    let b = edit(&s, raise(1, json!([[3, 5, 2]]), 1, false)).unwrap();
    assert_eq!(a["txn"], b["txn"], "one stroke, one transaction");
    let one = mats(&s);
    let c = edit(&s, raise(2, json!([[10, 5, 10]]), 1, false)).unwrap();
    assert_ne!(c["txn"], a["txn"], "another stroke opens another");
    assert_eq!(s.map_state()["undo"]["depth"], 2);
    edit(&s, json!({"op": "undo"})).unwrap();
    assert_eq!(mats(&s), one, "undo took stroke 2 only");
    edit(&s, json!({"op": "undo"})).unwrap();
    assert_eq!(mats(&s), base, "then all of stroke 1");
    // stroke_end closes; an unknown stroke closes nothing.
    let d = edit(&s, raise(3, json!([[2, 5, 2]]), 0, false)).unwrap();
    assert_eq!(edit(&s, json!({"op": "stroke_end", "stroke": 99})).unwrap()["txn"], Value::Null);
    assert_eq!(edit(&s, json!({"op": "stroke_end", "stroke": 3})).unwrap()["txn"], d["txn"]);
    // stroke_idle_ms closes it at the next command point.
    lock(&s.editor).sculpt.config.stroke_idle_ms = 0;
    let e1 = edit(&s, raise(4, json!([[7, 5, 7]]), 0, false)).unwrap();
    // A message the loop answers after its command point has run once since.
    edit(&s, json!({"op": "brush_water", "mode": "live"})).unwrap();
    edit(&s, json!({"op": "brush_water", "mode": "live"})).unwrap();
    let e2 = edit(&s, raise(4, json!([[7, 5, 7]]), 0, false)).unwrap();
    assert_ne!(e1["txn"], e2["txn"], "the idle stroke was closed");
}

#[test]
fn lower_never_takes_bedrock_and_never_touches_a_built_cell() {
    let s = session();
    let wall = CellEdit { x: 4, y: 4, z: 4, material: Material::StoneWall };
    installed(&s, Topology::Torus, (16, 16), &[wall]);
    let got = edit(&s, json!({"op": "sculpt", "kind": "lower", "stroke": 1, "samples": [[4, 4, 4], [8, 4, 8]],
        "radius": 0, "strength": 400.0, "dt_s": 0.25, "falloff": "flat", "end": true}))
    .unwrap();
    assert_eq!(got["skipped"]["built"], 1, "{got}");
    assert_eq!(got["skipped"]["floor"], 1, "{got}");
    let w = world(&s);
    let c = w.config().clone();
    let v = w.view();
    assert_eq!(v.material[c.index(4, 4, 4)], Material::StoneWall);
    assert_eq!(v.material[c.index(4, 3, 4)], Material::Soil, "under the wall untouched");
    assert!((0..16).all(|z| (0..16).all(|x| v.material[c.index(x, 0, z)] == Material::Bedrock)), "row 0 all bedrock");
    assert_eq!(v.material[c.index(8, 1, 8)], Material::Air, "the plain column went down to its bedrock");
}

#[test]
fn a_low_snapshot_threshold_undoes_and_redoes_exactly() {
    let s = session();
    installed(&s, Topology::Torus, (16, 16), &[]);
    lock(&s.editor).sculpt.config.undo_snapshot_cells = 3;
    let before = mats(&s);
    edit(&s, raise(1, json!([[5, 5, 5]]), 2, false)).unwrap();
    edit(&s, raise(1, json!([[9, 5, 5]]), 2, true)).unwrap();
    let after = mats(&s);
    edit(&s, json!({"op": "undo"})).unwrap();
    assert_eq!(mats(&s), before);
    edit(&s, json!({"op": "redo"})).unwrap();
    assert_eq!(mats(&s), after);
}

#[test]
fn a_chunked_undo_replies_after_its_last_chunk_and_cancel_does_not_stop_it() {
    let s = session();
    installed(&s, Topology::Torus, (16, 16), &[]);
    lock(&s.editor).sculpt.config.undo_chunk_cells = 2;
    let before = mats(&s);
    let got = edit(&s, raise(1, json!([[5, 5, 5]]), 2, true)).unwrap();
    assert!(got["changed"]["cells"].as_u64().unwrap() >= 9, "{got}");
    let undo = s.map_edit(&json!({"op": "undo"}));
    // Answered after the undo began: the loop handled it first, then one chunk at most.
    edit(&s, json!({"op": "brush_water", "mode": "live"})).unwrap();
    let state = s.map_state();
    assert_eq!((state["state"].clone(), state["op"].clone()), (json!("working"), json!("undo")), "{state}");
    assert_eq!(state["undo"]["working"], true);
    let err = edit(&s, raise(2, json!([[1, 5, 1]]), 0, true)).unwrap_err();
    assert!(err.starts_with("map_busy"), "{err}");
    s.cancel();
    let done = reply(&s, undo).unwrap();
    assert_eq!(done["label"], "raise", "{done}");
    assert_eq!(mats(&s), before, "every chunk landed");
    let state = s.map_state();
    assert_eq!(state["state"], "ready");
    assert_eq!(state["undo"]["can_redo"], true);
}

/// The fixture map, wet: Add water, then a hose of `cells` cells' worth into the air over
/// column (5, 5), stroke 100 (closed).
fn wet(s: &Session, cells: f64) {
    installed(s, Topology::Torus, (12, 12), &[]);
    reply(s, s.map_add_water(&json!({}))).unwrap();
    let cell = 0.2f64.powi(3);
    edit(s, json!({"op": "hose", "at": [5, 4, 5], "volume_m3": cells * cell, "stroke": 100})).unwrap();
    edit(s, json!({"op": "stroke_end", "stroke": 100})).unwrap();
}

fn books(s: &Session) -> Value {
    s.map_state()["water"]["books"].clone()
}

#[test]
fn a_wet_stroke_and_its_undo_leave_the_books_closed() {
    let s = session();
    wet(&s, 3.0);
    let got = edit(&s, raise(1, json!([[5, 4, 5]]), 1, true)).unwrap();
    assert!(got["water"]["wet_cells"].as_u64().unwrap() > 0, "{got}");
    assert_eq!(got["water"]["mode"], "live");
    assert_eq!(got["water"]["last"]["closed"], true, "{got}");
    assert_eq!(s.map_state()["water"]["stage"], "live", "live water stays live");
    let undone = edit(&s, json!({"op": "undo"})).unwrap();
    assert!(undone["rows"].as_array().unwrap().iter().any(|r| r["check"] == "undo_water"), "{undone}");
    let b = books(&s);
    assert_eq!(b["last"]["action"], "undo");
    assert_eq!(b["last"]["closed"], true, "{b}");
    let tol = 1e-9 * b["total_m3"].as_f64().unwrap().max(1.0);
    assert!(b["residual_m3"].as_f64().unwrap().abs() <= tol, "{b}");
}

#[test]
fn a_faded_stroke_books_its_water_and_rebuild_brings_the_total_back() {
    let s = session();
    wet(&s, 3.0);
    let total0 = books(&s)["total_m3"].as_f64().unwrap();
    let authored0 = books(&s)["authored_net_m3"].clone();
    let intent0 = lock(&s.editor).current.as_ref().unwrap().meta.water_intent.clone();
    edit(&s, json!({"op": "brush_water", "mode": "fade"})).unwrap();
    let got = edit(&s, raise(1, json!([[5, 4, 5]]), 1, true)).unwrap();
    let faded = got["water"]["faded_m3"].as_f64().unwrap();
    assert!(faded > 0.0, "{got}");
    assert_eq!(got["water"]["last"]["action"], "fade");
    assert_eq!(got["water"]["last"]["closed"], true, "{got}");
    assert!(got["rows"].as_array().unwrap().iter().any(|r| r["check"] == "water_faded"), "{got}");
    let state = s.map_state();
    assert_eq!(state["water"]["stage"], "stale");
    assert_eq!(state["water"]["stale_why"], json!(["faded"]));
    assert_eq!(state["sculpt"]["faded_m3"].as_f64().unwrap(), faded);
    let total1 = state["water"]["books"]["total_m3"].as_f64().unwrap();
    assert!((total0 - faded - total1).abs() < 1e-9, "booked as a withdrawal: {total0} - {faded} vs {total1}");
    assert_eq!(state["water"]["books"]["authored_net_m3"], authored0, "the water intent is not changed");
    assert_eq!(lock(&s.editor).current.as_ref().unwrap().meta.water_intent, intent0);
    reply(&s, s.map_rebuild_water()).unwrap();
    let state = s.map_state();
    assert_eq!(state["water"]["stage"], "live");
    assert_eq!(state["water"]["stale_why"], json!([]));
    assert_eq!(state["sculpt"]["faded_m3"], 0.0);
    let total2 = state["water"]["books"]["total_m3"].as_f64().unwrap();
    assert!(total2 > total1, "the faded water came back with Rebuild: {total1} -> {total2}");
}

#[test]
fn a_hose_stroke_undoes_by_its_net_within_short() {
    let s = session();
    installed(&s, Topology::Torus, (12, 12), &[]);
    reply(&s, s.map_add_water(&json!({}))).unwrap();
    let cell = 0.2f64.powi(3);
    let total0 = books(&s)["total_m3"].as_f64().unwrap();
    let authored0 = books(&s)["authored_net_m3"].as_f64().unwrap();
    for _ in 0..3 {
        edit(&s, json!({"op": "hose", "at": [3, 4, 3], "volume_m3": 0.7 * cell, "stroke": 7})).unwrap();
    }
    let total1 = books(&s)["total_m3"].as_f64().unwrap();
    assert!((total1 - total0 - 2.1 * cell).abs() < 1e-12);
    let got = edit(&s, json!({"op": "undo"})).unwrap();
    assert_eq!(got["label"], "hose", "the three sends are one transaction: {got}");
    let short = got["water"]["short_m3"].as_f64().unwrap();
    let total2 = books(&s)["total_m3"].as_f64().unwrap();
    assert!((total2 - total0).abs() <= short + 1e-12, "{total0} -> {total2}, short {short}");
    assert!((books(&s)["authored_net_m3"].as_f64().unwrap() - authored0).abs() < 1e-12);
    assert_eq!(books(&s)["last"]["closed"], true);
    let err = edit(&s, json!({"op": "undo"})).unwrap_err();
    assert!(err.starts_with("map_nothing_to_undo"), "Add water is not in the history: {err}");
}

/// The heightmap at the editor's current revision: the command point rebuilds it after it
/// answers a message (`map_sculpt_poll`), so a reply can arrive first. `map_heightmap` never
/// waits for that rebuild (it waits only on the editor lock; the non-waiting read is
/// `map_heightmap_try`), so this does, bounded by the test ticket's 60 s.
fn heights_now(s: &Session) -> super::Heightmap {
    let want = s.map_state()["revisions"]["t"].as_u64().unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Some(h) = s.map_heightmap().filter(|h| h.t == want) {
            return h;
        }
        assert!(std::time::Instant::now() < until, "no heightmap at revision {want} within 60 s");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn the_heightmap_follows_each_step() {
    let s = session();
    installed(&s, Topology::Torus, (16, 16), &[]);
    edit(&s, json!({"op": "brush_water", "mode": "live"})).unwrap();
    let h = heights_now(&s);
    assert_eq!((h.width, h.depth, h.top.len()), (16, 16, 16 * 16 * 2));
    let top = |h: &super::Heightmap, x: usize, z: usize| u16::from_le_bytes([h.top[2 * (z * 16 + x)], h.top[2 * (z * 16 + x) + 1]]);
    assert_eq!(top(&h, 3, 2), 3);
    edit(&s, raise(1, json!([[3, 5, 2]]), 0, true)).unwrap();
    let h2 = heights_now(&s);
    assert_eq!(top(&h2, 3, 2), 4);
    assert_eq!(h2.t, s.map_state()["revisions"]["t"].as_u64().unwrap());
    assert_eq!(s.map_state()["heights_t"], h2.t);
}

/// Solid cells in column (`x`, `z`).
fn solid_in(s: &Session, x: i64, z: u32) -> usize {
    let w = world(s);
    let c = w.config().clone();
    (0..c.height).filter(|&y| w.view().material[c.index(x, y, z)].is_solid()).count()
}

#[test]
fn fast_steps_each_under_a_cell_add_up_and_the_stroke_is_one_transaction() {
    // The real UI sends a step per reply: at strength 4 cells/s and dt 0.05 s each step owes
    // 0.2 cells. Twelve of them owe 2.4, so the column rises by 2 and keeps 0.4 owed.
    let s = session();
    installed(&s, Topology::Torus, (16, 16), &[]);
    let before = mats(&s);
    let rise0 = solid_in(&s, 5, 5);
    for k in 0..12 {
        edit(&s, json!({"op": "sculpt", "kind": "raise", "stroke": 7, "samples": [[5, 5, 5]], "radius": 0,
            "strength": 4.0, "dt_s": 0.05, "falloff": "flat", "end": k == 11}))
        .unwrap();
    }
    assert_eq!(solid_in(&s, 5, 5), rise0 + 2, "floor(12 × 4 × 0.05) cells");
    let state = s.map_state();
    assert_eq!(state["undo"]["depth"], 1, "{}", state["undo"]);
    assert_eq!(state["undo"]["undo_label"], "raise");
    edit(&s, json!({"op": "undo"})).unwrap();
    assert_eq!(mats(&s), before, "one undo takes back the whole stroke");
}
