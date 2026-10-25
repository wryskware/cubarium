//! MAP-CORE-INDEP: independent tests for the editor install (contract
//! `design/handoffs/map-editor-1a-contract-2026-10-24.md`, plan §7), through the public `Session`
//! API the Godot binding uses:
//! - a refused `map_load` (and a refused `map_blank`) leaves the previously installed editor map
//!   in place: same map summary, no new world generation, still paused, still no home; the map
//!   it kept is what a following `map_save` writes. `map_info` still answers for the refused
//!   map, because it reads only `map.json`;
//! - the editor world is paused for life and water: console requests to resume, step or rain are
//!   refused, and after the loop has run whole periods the world's tick and the session's stepped
//!   count have not moved.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use cubarium_session::{LoopStage, Reply, Session, SessionOptions, SimParams};
use cubarium_voxel::map::{self, MapMeta};
use cubarium_voxel::Config;
use serde_json::{Value, json};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map-editor-indep-{}-{}",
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

fn blank(s: &Session) -> Value {
    let made = wait(s, s.map_blank(&json!({"size": "terrarium", "kind": "flat", "ground_m": 1.0})))
        .expect("a flat blank installs");
    assert_eq!(made["ok"], true);
    made
}

/// A small valid map named "intruder" whose terrain.bin is then replaced by garbage.
fn damaged_map(dir: &Path) {
    let config = Config { width: 16, height: 8, depth: 6, voxel_m: 0.25, ..Config::default() };
    let world = map::flat_blank(config, Some(1.0)).unwrap();
    map::save_map(dir, &world, &MapMeta::new("intruder", &world), None, None).unwrap();
    std::fs::write(dir.join("terrain.bin"), [0x5A; 97]).unwrap();
}

#[test]
fn refused_load_and_refused_blank_leave_the_previous_editor_map_installed() {
    let s = session();
    blank(&s);
    let kept = s.map_state()["map"].clone();
    assert!(kept.is_object(), "an editor map is installed: {kept}");
    let generation = s.status().generation;

    let scratch = Scratch::new();
    let bad = scratch.0.join("intruder");
    damaged_map(&bad);
    let info = s.map_info(&bad);
    assert!(info.get("error").is_none(), "map_info reads only map.json: {info}");
    assert_eq!(info["name"], "intruder");

    let err = wait(&s, s.map_load(&bad)).expect_err("a map with garbage terrain is refused");
    assert!(err.contains("terrain.bin"), "the refusal names terrain.bin: {err}");
    let after_refusals = |what: &str| {
        assert_eq!(s.map_state()["map"], kept, "{what}: the previous editor map stays current");
        let st = s.status();
        assert_eq!(st.generation, generation, "{what}: no world was installed");
        assert!(st.paused && !st.running, "{what}: still a paused editor world");
        assert!(s.home().is_none(), "{what}: still no autosave home");
    };
    after_refusals("refused map_load");

    let err = wait(&s, s.map_blank(&json!({"size": "terrarium", "kind": "crater"})))
        .expect_err("an unknown blank kind is refused");
    assert!(err.contains("crater"), "the refusal names the kind: {err}");
    after_refusals("refused map_blank");

    // What stayed installed is the blank: saving now writes its shape, not the intruder's.
    let out = scratch.0.join("kept");
    let saved = wait(&s, s.map_save(&out, "kept", &[])).expect("the kept map saves");
    for k in ["width", "height", "depth"] {
        assert_eq!(saved["info"][k], kept[k], "saved {k} is the kept map's");
    }
    let (_, world) = map::load_map(&out).expect("the saved map loads");
    assert_eq!(world.view().total_water_m3(), 0.0, "the kept editor map is dry");
}

/// Waits until the loop has finished `n` more whole periods (its status stage, the last in a
/// period, has advanced `n` times), at most 10 s.
fn periods(s: &Session, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last = s.loop_stages().get(LoopStage::Status);
    let mut seen = 0;
    while seen < n {
        assert!(Instant::now() < deadline, "the loop ran {seen} of {n} periods in 10 s");
        std::thread::sleep(Duration::from_millis(5));
        let now = s.loop_stages().get(LoopStage::Status);
        if now != last {
            seen += 1;
            last = now;
        }
    }
}

#[test]
fn editor_world_stays_paused_when_asked_to_run_step_or_rain() {
    let s = session();
    blank(&s);
    let start = s.status();
    assert!(start.paused, "an editor install is paused");
    assert_eq!(start.tick, 0);
    for line in ["p off", "s 3", "r 2", "a 1", "h 1"] {
        s.console(line);
    }
    // The edit travels the same command channel after the lines, so its reply means they
    // were handled; the editor refuses gameplay edits by name.
    let barrier = s.edit(&json!({"op": "pick", "x_m": 1.0, "y_m": 1.0, "z_m": 1.0}), Duration::from_secs(10)).unwrap();
    assert!(barrier.to_string().contains("editor_map"), "{barrier}");
    // Steps asked for are taken one per period; two whole periods give them every chance.
    periods(&s, 2);
    let end = s.status();
    assert!(end.paused, "still paused after `p off`");
    assert_eq!(end.tick, start.tick, "the editor world never ticks");
    assert_eq!(end.stepped, start.stepped, "the loop stepped nothing");
    assert!(s.home().is_none());
}
