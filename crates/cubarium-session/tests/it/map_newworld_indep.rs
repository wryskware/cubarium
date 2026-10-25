//! MAP-NEWWORLD-INDEP: independent tests for founding a new world on a saved map (plan
//! `design/map-editor-plan-2026-10-24.md` §6 "New world loading a map" steps 1–4 and §11
//! checkpoint 1b; map contract `design/handoffs/map-editor-1a-contract-2026-10-24.md`: rows of
//! `map_list` carry `dir`, a map is loaded by `dir`, never by name), through the public
//! `Session` API the Godot binding uses (`map_list`, `found_map_into`, `founding`, `status`,
//! `home`, `save_blocking`, `stopper().save_snapshot_blocking`, `generate_candidates`,
//! `promote_into`). Written from the plan, not from the implementation:
//! - the source map is never overwritten: after the new world runs, is saved to its home and
//!   autosaved (twice) the maps root is the same, file for file, bytes and mtimes, and nothing
//!   new appears in it; the world's home is the one asked for, outside the maps;
//! - founding twice on one map gives two worlds, each with its own home; the second world's
//!   saves never touch the first's home;
//! - two maps with one name in different directories (and a map whose directory was renamed
//!   after it was saved) found the one picked by `dir`;
//! - a map deleted or corrupted between listing and founding is refused with a message naming
//!   it, installs nothing, creates no home and no directory, and the session can still found a
//!   generated candidate.
//!
//! The autosave the app makes is the binding's `world_save` (crate-private): a snapshot through
//! `SessionStop::save_snapshot_blocking` into `<home name> (autosave)` beside the home. These
//! tests drive that same session call directly, after an explicit `Step`, with no timers.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use cubarium_observatory::Command;
use cubarium_session::{FoundingInfo, Session, SessionOptions, SimParams, Status, WorldSpec, prepare_loaded};
use cubarium_voxel::map::{self, MapMeta};
use cubarium_voxel::{Config, Landform, Recipe, WaterPreroll, World};
use cubarium_voxel_fauna::Founder;

const SAVE: Duration = Duration::from_secs(30);

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "cubarium-map-newworld-indep-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("maps")).unwrap();
        std::fs::create_dir_all(dir.join("saves")).unwrap();
        Self(dir)
    }
    fn maps(&self) -> PathBuf {
        self.0.join("maps")
    }
    fn saves(&self) -> PathBuf {
        self.0.join("saves")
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

/// A small dry map (generated terrain, no water) saved under `dir` as `name`. Lake gates that
/// pass anything and the direct water preroll keep founding quick; the shape varies by width.
fn save_small_map(dir: &Path, name: &str, width: u32, seed: u64) -> u64 {
    let mut recipe = Recipe::DEFAULT;
    recipe.water.min_lake_m2 = 0.0;
    recipe.water.min_tier_pools = 0;
    let mut config = Config {
        width,
        height: 24,
        depth: 4,
        voxel_m: 0.25,
        seed,
        landform: Landform::Staged(recipe),
        ..Default::default()
    };
    config.climate.opening_min_s = 1.0;
    config.founding.water_preroll = WaterPreroll::Direct;
    let world = World::dry(config).unwrap();
    map::save_map(dir, &world, &MapMeta::new(name, &world), Some(b"thumb"), None).unwrap();
    world.terrain_hash()
}

/// Today's ecology with every animal founder's count set to zero, so placement cannot refuse
/// on counts and no tuned lineage number enters these tests.
fn no_animals() -> WorldSpec {
    WorldSpec {
        sets: Founder::ALL.iter().map(|f| format!("fauna.founders.{}.founding_count=0", f.name())).collect(),
        ..Default::default()
    }
}

/// Every entry under `root` (directories included, so an added or removed file shows in its
/// directory's mtime), relative path -> (bytes or empty for a directory, mtime).
fn tree(root: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<PathBuf, (Vec<u8>, SystemTime)>) {
        for e in std::fs::read_dir(at).unwrap() {
            let e = e.unwrap();
            let path = e.path();
            let meta = e.metadata().unwrap();
            let rel = path.strip_prefix(root).unwrap().to_path_buf();
            if meta.is_dir() {
                out.insert(rel, (Vec::new(), meta.modified().unwrap()));
                walk(root, &path, out);
            } else {
                out.insert(rel, (std::fs::read(&path).unwrap(), meta.modified().unwrap()));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn wait_status(s: &Session, what: &str, until: impl Fn(&Status) -> bool) -> Status {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let st = s.status();
        if until(&st) {
            return st;
        }
        assert!(Instant::now() < deadline, "timed out waiting until {what}: {st:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The founding in flight, ended (any state but `founding`) within 120 s.
fn ended(s: &Session) -> FoundingInfo {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let f = s.founding();
        if f.state != "founding" {
            return f;
        }
        assert!(Instant::now() < deadline, "the founding did not end: {f:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Found on the map at `dir` with `home`, and wait until that world is installed and running.
fn found_and_install(s: &Session, dir: &Path, home: &Path) -> Status {
    let generation = s.status().generation;
    s.found_map_into(dir, &no_animals(), Some(home.to_path_buf())).expect("the founding starts");
    let f = ended(s);
    assert_eq!(f.state, "done", "{f:?}");
    wait_status(s, "the founded world is installed", |st| st.generation > generation && st.running)
}

/// Pause and advance exactly `n` ticks, waiting for them.
fn step(s: &Session, n: u32) {
    let from = s.status().tick;
    s.command(Command::Step(n));
    wait_status(s, "the stepped ticks", |st| st.tick >= from + u64::from(n));
}

/// The autosave slot the app's `world_save` uses for a home: `<name> (autosave)` beside it.
fn autosave_slot(home: &Path) -> PathBuf {
    home.with_file_name(format!("{} (autosave)", home.file_name().unwrap().to_string_lossy()))
}

#[test]
fn the_source_map_is_untouched_after_its_world_runs_saves_and_autosaves() {
    let scratch = Scratch::new();
    let map_dir = scratch.maps().join("garden");
    save_small_map(&map_dir, "Garden", 32, 6);
    let before = tree(&scratch.maps());
    let map_dir_mtime = std::fs::metadata(&map_dir).unwrap().modified().unwrap();

    let s = session();
    let home = scratch.saves().join("Garden world");
    found_and_install(&s, &map_dir, &home);
    assert_eq!(s.home(), Some(home.clone()), "the new world's home is the one asked for");

    // The world runs, is autosaved, saved by the player, runs on and is autosaved again.
    let slot = autosave_slot(&home);
    step(&s, 3);
    s.stopper().save_snapshot_blocking(&slot, SAVE).expect("the first autosave");
    s.save_blocking(&home, SAVE).expect("the player's save to the home");
    step(&s, 3);
    s.stopper().save_snapshot_blocking(&slot, SAVE).expect("the second autosave");
    assert_eq!(s.home(), Some(home.clone()), "autosaves keep the world's home");

    let after = tree(&scratch.maps());
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>(),
        "nothing appeared in or vanished from the maps root"
    );
    for (path, (bytes, mtime)) in &before {
        assert!(after[path].0 == *bytes, "{} changed bytes", path.display());
        assert_eq!(after[path].1, *mtime, "{} changed mtime", path.display());
    }
    assert_eq!(std::fs::metadata(&map_dir).unwrap().modified().unwrap(), map_dir_mtime);
    let rows = s.map_list(&scratch.maps());
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].get("error").is_none(), "the map still lists cleanly: {rows:?}");
    // The saves landed where the world lives, and load back.
    prepare_loaded(&SimParams::default(), &home).expect("the home holds the world");
    prepare_loaded(&SimParams::default(), &slot).expect("the autosave slot holds the world");
}

#[test]
fn founding_twice_on_one_map_gives_two_worlds_with_their_own_homes() {
    let scratch = Scratch::new();
    let map_dir = scratch.maps().join("garden");
    save_small_map(&map_dir, "Garden", 32, 6);
    let map_before = tree(&scratch.maps());

    let s = session();
    let first = scratch.saves().join("First");
    let second = scratch.saves().join("Second");
    let g1 = found_and_install(&s, &map_dir, &first).generation;
    step(&s, 3);
    s.save_blocking(&first, SAVE).expect("the first world saves");
    let first_saved = tree(&first);

    let g2 = found_and_install(&s, &map_dir, &second).generation;
    assert!(g2 > g1, "a second world was installed");
    assert_eq!(s.home(), Some(second.clone()), "the second world has its own home, not the first's");
    step(&s, 3);
    s.stopper().save_snapshot_blocking(&autosave_slot(&second), SAVE).expect("the second world autosaves");
    s.save_blocking(&s.home().unwrap(), SAVE).expect("the second world saves to its home");

    assert!(second.join("meta.json").exists(), "the second home holds a save");
    assert_eq!(tree(&first), first_saved, "the second world never wrote into the first's home");
    assert_eq!(tree(&scratch.maps()), map_before, "neither world touched the map");
    prepare_loaded(&SimParams::default(), &first).expect("the first world still loads");
    prepare_loaded(&SimParams::default(), &second).expect("the second world loads");
}

#[test]
fn same_named_maps_found_the_one_picked_by_directory() {
    let scratch = Scratch::new();
    let a = scratch.maps().join("a");
    let b = scratch.maps().join("b");
    let hash_a = save_small_map(&a, "Garden", 32, 6);
    let hash_b = save_small_map(&b, "Garden", 40, 7);
    assert_ne!(hash_a, hash_b, "fixture: the two maps differ");

    let s = session();
    s.command(Command::Pause);
    let pick = |rows: &[serde_json::Value], dir: &Path| -> PathBuf {
        assert!(rows.iter().all(|r| r["name"] == "Garden"), "{rows:?}");
        let row = rows.iter().find(|r| r["dir"] == dir.to_string_lossy().as_ref()).expect("a row for the dir");
        PathBuf::from(row["dir"].as_str().unwrap())
    };
    let founded = |s: &Session, dir: &Path, home: &Path| -> (u64, u32) {
        found_and_install(s, dir, home);
        s.command(Command::Pause);
        s.save_blocking(home, SAVE).expect("the world saves");
        let w = prepare_loaded(&SimParams::default(), home).expect("loads").world;
        (w.terrain_hash(), w.config().width)
    };

    let rows = s.map_list(&scratch.maps());
    assert_eq!(rows.len(), 2, "{rows:?}");
    let got = founded(&s, &pick(&rows, &b), &scratch.saves().join("From b"));
    assert_eq!(got, (hash_b, 40), "the map in b was founded, not its namesake in a");

    // A map whose directory was renamed after saving is found under its new directory.
    let moved = scratch.maps().join("z-moved");
    std::fs::rename(&a, &moved).unwrap();
    let rows = s.map_list(&scratch.maps());
    let got = founded(&s, &pick(&rows, &moved), &scratch.saves().join("From moved"));
    assert_eq!(got, (hash_a, 32), "the renamed map was founded from its new directory");
}

#[test]
fn a_map_lost_or_damaged_after_listing_is_refused_by_name_and_the_session_still_founds() {
    let scratch = Scratch::new();
    let gone = scratch.maps().join("gone");
    let broken = scratch.maps().join("broken");
    save_small_map(&gone, "Vanished garden", 32, 6);
    save_small_map(&broken, "Broken garden", 32, 7);
    let s = session();
    assert_eq!(s.map_list(&scratch.maps()).len(), 2, "both maps listed");

    // Between listing and founding: one directory is deleted, the other's terrain truncated.
    std::fs::remove_dir_all(&gone).unwrap();
    let terrain = std::fs::read(broken.join("terrain.bin")).unwrap();
    std::fs::write(broken.join("terrain.bin"), &terrain[..terrain.len() / 2]).unwrap();

    let refusal = |dir: &Path, home: &Path| -> String {
        match s.found_map_into(dir, &no_animals(), Some(home.to_path_buf())) {
            Err(e) => e,
            Ok(()) => {
                let f = ended(&s);
                assert_eq!(f.state, "failed", "{f:?}");
                f.error.expect("a failed founding says why")
            }
        }
    };
    let home_gone = scratch.saves().join("World on gone");
    let why = refusal(&gone, &home_gone);
    assert!(why.contains("gone"), "the refusal names the map it could not read: {why}");
    assert!(!gone.exists(), "a refused founding does not recreate the map's directory");
    let home_broken = scratch.saves().join("World on broken");
    let why = refusal(&broken, &home_broken);
    assert!(why.contains("Broken garden"), "the refusal names the damaged map: {why}");

    assert_eq!(s.status().generation, 0, "nothing was installed");
    assert!(s.home().is_none(), "no home was attached");
    assert!(!home_gone.exists() && !home_broken.exists(), "no home was created for a refused world");

    // The session is still usable: it draws and founds a generated candidate.
    let config = scratch.0.join("tiny.toml");
    std::fs::write(
        &config,
        "[world]\nwidth = 32\nheight = 24\ndepth = 4\nvoxel_m = 0.25\n\
         [world.landform]\npreset = \"default\"\n\
         [world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n\
         [world.climate]\nopening_min_s = 1.0\n\
         [world.founding]\nwater_preroll = \"direct\"\n",
    )
    .unwrap();
    let spec = WorldSpec { config: Some(config), seed: Some(21), ..no_animals() };
    s.generate_candidates(&spec, 1).expect("candidates start");
    let deadline = Instant::now() + Duration::from_secs(120);
    while s.candidates().iter().any(|c| c.state == "generating") || s.candidates().is_empty() {
        assert!(Instant::now() < deadline, "the candidate did not settle: {:?}", s.candidates());
        std::thread::sleep(Duration::from_millis(5));
    }
    let home = scratch.saves().join("Generated");
    s.promote_into(0, Some(home.clone())).expect("the founding starts");
    let f = ended(&s);
    assert_eq!(f.state, "done", "{f:?}");
    wait_status(&s, "the generated world runs", |st| st.generation >= 1 && st.running);
    assert_eq!(s.home(), Some(home));
}
