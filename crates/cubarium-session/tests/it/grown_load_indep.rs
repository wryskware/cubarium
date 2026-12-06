//! GROWN-LOAD-TESTS: independent tests for a session loading a grown-world cache directory
//! (`world.bin`, `flora.bin`, `fauna.bin`, `minute`: the layout `cubarium_voxel_sim::saved::save`
//! writes and the colony quicks read back with `saved::load`).
//!
//! Expectations come from the requirements (brief-orders-ui-live-3b.md): the loaded sim is the
//! quicks' own reading of the same directory (tick, the stands' and bodies' ids and places, not
//! only counts); the cache is never written, nor made the world's home; a normal save loads as
//! before even with cache files lying in it; a half or truncated cache is an error, never a
//! panic and never an empty world. The cache under test is a stepped world with one stand and
//! one body removed by hand, so a fresh founding of the same terrain cannot pass for it.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use cubarium_session::{Session, SessionOptions, SimParams, WorldSpec, prepare_loaded, prepare_new, store};
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::Flora;
use cubarium_voxel_sim::saved;
use serde_json::{Value, json};

const LOAD_WAIT: Duration = Duration::from_secs(30);

/// A scratch directory of the test's own, removed when it drops (also on failure).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("cubarium-grown-indep-{tag}-{}-{nanos}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A tiny strip world (32 x 24 x 4 at 0.25 m), a lake gate that passes anything and a
/// one-second opening shower, so founding takes well under a second.
fn tiny_spec(dir: &Path, seed: u64) -> WorldSpec {
    let path = dir.join("tiny.toml");
    std::fs::write(
        &path,
        "threads = 2\n\
         [world]\nwidth = 32\nheight = 24\ndepth = 4\nvoxel_m = 0.25\n\
         [world.landform]\npreset = \"default\"\n\
         [world.landform.water]\nmin_lake_m2 = 0.0\nmin_tier_pools = 0\n\
         [world.climate]\nopening_min_s = 1.0\n\
         [world.founding]\nwater_preroll = \"simulate\" # a mechanism fixture, founded as before FOUNDING-FAST-B\n",
    )
    .unwrap();
    // Founders standing from founding (the at-founding mode by name, ARRIVAL-2): the fixture
    // removes a founded body and compares bodies, so it needs them at once.
    WorldSpec { config: Some(path), seed: Some(seed), sets: vec!["fauna.founding.arrival.mode=at_founding".into()], ..WorldSpec::default() }
}

fn exec() -> SimParams {
    SimParams { threads: 2, ..SimParams::default() }
}

fn session() -> Session {
    Session::new(SessionOptions { exec: exec(), ..SessionOptions::default() })
}

fn wait(session: &Session, what: &str, until: impl Fn(&cubarium_session::Status) -> bool) -> cubarium_session::Status {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let st = session.status();
        if until(&st) {
            return st;
        }
        assert!(Instant::now() < deadline, "timed out waiting until {what}: {st:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Every file under `dir` (recursively) with its bytes: equal before and after means nothing
/// was written, added or removed there.
fn tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(tree(&p));
        } else {
            out.push((p.clone(), std::fs::read(&p).unwrap()));
        }
    }
    out.sort();
    out
}

/// `(id, site, species)` of every stand.
fn stands(flora: &Flora) -> Vec<(u64, [u32; 3], String)> {
    let mut v: Vec<_> =
        flora.view().stands.iter().map(|s| (s.id, [s.site.x, s.site.y, s.site.z], format!("{:?}", s.species))).collect();
    v.sort();
    v
}

/// `(id, founder, [x, y, z] pose in metres as bits)` of every body.
fn bodies(fauna: &Fauna) -> Vec<(u64, String, [u64; 3])> {
    let mut v: Vec<_> = fauna
        .view()
        .animals
        .iter()
        .map(|a| (a.id, format!("{:?}", a.founder), [a.pose.x.to_bits(), a.pose.y_m.to_bits(), a.pose.z.to_bits()]))
        .collect();
    v.sort();
    v
}

/// The fixture: a world founded with `seed`, stepped in a session past its founding tick, saved
/// as a normal session save into `root/slot`, then written as a grown cache into `root/cache`
/// (by the quicks' writer, `saved::save`) with its first stand and first body removed. Returns
/// `(slot, cache, founded tick)`.
fn grown_cache(root: &Path, seed: u64) -> (PathBuf, PathBuf, u64) {
    let spec = tiny_spec(root, seed);
    let founded = prepare_new(&spec.sim_params().unwrap(), &spec).expect("a tiny world founds");
    let founded_tick = founded.world.tick();
    let s = session();
    s.install(founded);
    wait(&s, "the founded world runs", |st| st.running && st.generation >= 1);
    s.console("speed 8");
    wait(&s, "the world has stepped", |st| st.tick >= founded_tick + 40);
    s.command(Command::Pause);
    wait(&s, "paused", |st| st.paused);
    let slot = root.join("slot");
    s.save_blocking(&slot, LOAD_WAIT).expect("the stepped world saves");
    drop(s);

    let mut grown = store::load_save(&slot).expect("the session's own save loads");
    assert!(grown.world.tick() > founded_tick, "the cached world is past its founding tick");
    let stand = grown.flora.view().stands.first().map(|s| s.id).expect("the fixture has a stand");
    grown.flora.remove_stand(&grown.world, stand).expect("a stand comes out");
    let body = grown.fauna.view().animals.first().map(|a| a.id).expect("the fixture has a body");
    grown.fauna.remove_body(body).expect("a body comes out");
    let minute = grown.world.tick() / (60 * u64::from(cubarium_voxel_fauna::TICK_HZ));
    let cache = root.join("cache").join("KEY").join("world");
    std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
    saved::save(&cache, &grown.world, &grown.flora, &grown.fauna, minute).expect("the quicks' writer saves");
    assert!(!stands(&grown.flora).iter().any(|s| s.0 == stand) && !bodies(&grown.fauna).iter().any(|b| b.0 == body));
    (slot, cache, founded_tick)
}

/// Polls the published snapshot until it is of `tick`, and returns its `animals` rows.
fn animals_at(session: &Session, tick: u64) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(snap) = session.query("snapshot", &json!({}))
            && snap["summary"]["tick"].as_u64() == Some(tick)
        {
            return snap["animals"].as_array().cloned().unwrap_or_default();
        }
        assert!(Instant::now() < deadline, "no publication of tick {tick}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Requirement 1: the session's load of a cache is the quicks' reading of it, body for body and
/// stand for stand — not a world with the same counts.
#[test]
fn a_grown_cache_loads_the_quicks_world_ids_and_places_not_just_counts() {
    // Plumbing (BONDS-P4): this frame founds, saves and loads worlds on libtest's 2 MiB test
    // thread, holding configs and load results by value. BONDS-P4's larger tactic table and
    // hound memory tipped it over: it passes on 4 MiB, and it overflowed the same with the
    // meeting's call switched off, with the new ledger counters taken out, and with the
    // meeting not saved (the sizes, not the ladder's work). Run on 8 MiB; the checks are
    // unchanged.
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(grown_cache_loads_the_quicks_world)
        .expect("a test thread")
        .join()
        .expect("the checks pass");
}

fn grown_cache_loads_the_quicks_world() {
    let scratch = Scratch::new("same");
    let (_slot, cache, founded_tick) = grown_cache(&scratch.0, 5);
    let quick = saved::load(&cache, &[]).expect("the quicks read the cache");
    assert!(quick.world.tick() > founded_tick);
    let (want_stands, want_bodies) = (stands(&quick.flora), bodies(&quick.fauna));
    assert!(!want_stands.is_empty() && !want_bodies.is_empty(), "the fixture keeps plants and animals");

    // The load the session's loop runs, seen whole.
    let p = prepare_loaded(&exec(), &cache).expect("a cache entry prepares as a save");
    assert_eq!(p.world.tick(), quick.world.tick(), "the tick the cache was grown to");
    assert_eq!(p.world.tick() / (60 * u64::from(cubarium_voxel_fauna::TICK_HZ)), quick.minute, "the cache's minute");
    assert_eq!(stands(&p.flora), want_stands, "the cache's stands: ids, sites, species");
    assert_eq!(bodies(&p.fauna), want_bodies, "the cache's bodies: ids, founders, poses");

    // And through a running session, paused before the world lands so nothing steps.
    let s = session();
    s.command(Command::Pause);
    s.load_blocking(&cache, LOAD_WAIT).expect("the session loads the cache");
    let st = wait(&s, "the cache's world is installed", |st| st.running && st.generation >= 1);
    assert_eq!(st.tick, quick.world.tick());
    let mut rows: Vec<(u64, [u64; 3])> = animals_at(&s, quick.world.tick())
        .iter()
        .map(|a| {
            let m = |k: &str| a[k].as_f64().unwrap().to_bits();
            (a["id"].as_u64().unwrap(), [m("x_m"), m("y_m"), m("z_m")])
        })
        .collect();
    rows.sort();
    let want: Vec<(u64, [u64; 3])> = want_bodies.iter().map(|(id, _, pose)| (*id, *pose)).collect();
    assert_eq!(rows, want, "the running session's bodies are the cache's, where the cache has them");
}

/// Requirement 2: loading reads only. Whichever load call is used, the cache is never the
/// world's home (the autosave goes beside the home), its files never change, and a world run on
/// and saved after the load is saved elsewhere.
#[test]
fn loading_a_cache_never_writes_into_it_nor_makes_it_home() {
    let scratch = Scratch::new("ro");
    let (_slot, cache, _) = grown_cache(&scratch.0, 6);
    let cache_root = scratch.0.join("cache");
    let before = tree(&cache_root);
    let not_inside = |s: &Session, how: &str| {
        let home = s.home();
        assert!(home.as_ref().is_none_or(|h| !h.starts_with(&cache_root)), "{how}: the home is {home:?}, in the cache");
    };

    let s = session();
    s.load_blocking(&cache, LOAD_WAIT).expect("load_blocking");
    wait(&s, "first load installed", |st| st.running && st.generation >= 1 && !st.loading);
    not_inside(&s, "load_blocking");
    s.load(&cache);
    wait(&s, "second load installed", |st| st.generation >= 2 && !st.loading);
    not_inside(&s, "load");
    s.load_with_home(&cache, &cache);
    let st = wait(&s, "third load installed", |st| st.generation >= 3 && !st.loading);
    assert!(st.last_error.is_none(), "{st:?}");
    not_inside(&s, "load_with_home(cache, cache)");

    // Later: it runs on, an automatic snapshot and a save go where they are sent.
    s.console("speed 8");
    wait(&s, "the loaded world steps", |now| now.tick >= st.tick + 20);
    let snap = scratch.0.join("snapshot");
    s.stopper().save_snapshot_blocking(&snap, LOAD_WAIT).expect("a snapshot");
    not_inside(&s, "after a snapshot");
    let elsewhere = scratch.0.join("elsewhere");
    let meta = s.save_blocking(&elsewhere, LOAD_WAIT).expect("a save after the load");
    assert_eq!(s.home().as_deref(), Some(elsewhere.as_path()), "a save makes its own directory home");
    assert_eq!(store::load_save(&elsewhere).expect("that save loads").world.tick(), meta.tick);
    drop(s);
    assert_eq!(tree(&cache_root), before, "nothing was written, added or removed under the cache");
}

/// A normal session save (`root/slot`) with `stray` files of the cache copied into it, the
/// save's own layers, and the cache's (which differ: one stand and one body fewer).
type Layers = (Vec<(u64, [u32; 3], String)>, Vec<(u64, String, [u64; 3])>);
fn save_with_strays(root: &Path, seed: u64, stray: &[&str]) -> (PathBuf, Layers) {
    let (slot, cache, _) = grown_cache(root, seed);
    let plain = store::load_save(&slot).expect("the plain save loads");
    let want = (stands(&plain.flora), bodies(&plain.fauna));
    let quick = saved::load(&cache, &[]).unwrap();
    assert_ne!((stands(&quick.flora), bodies(&quick.fauna)), want, "the fixture tells the save from the cache");
    for name in stray {
        std::fs::copy(cache.join(name), slot.join(name)).unwrap();
    }
    (slot, want)
}

const ALL_FOUR: [&str; 4] = ["world.bin", "flora.bin", "fauna.bin", "minute"];

/// Requirement 3, the additive half: a normal session save loads its own `world-N.voxel` and
/// its own layers, in `load_save` and in a running session, also when a stray `world.bin` or a
/// whole grown cache's four files lie in it.
#[test]
fn a_normal_save_with_cache_files_in_it_loads_its_own_world() {
    for (seed, stray) in [(7, &ALL_FOUR[..1]), (17, &ALL_FOUR[..])] {
        let scratch = Scratch::new("normal");
        let (slot, want) = save_with_strays(&scratch.0, seed, stray);
        let loaded = store::load_save(&slot).unwrap_or_else(|e| panic!("with stray {stray:?}: {e}"));
        assert_eq!((stands(&loaded.flora), bodies(&loaded.fauna)), want, "with stray {stray:?}: the save's layers");

        let s = session();
        s.command(Command::Pause);
        s.load_blocking(&slot, LOAD_WAIT).unwrap_or_else(|e| panic!("with stray {stray:?}: {e}"));
        let st = wait(&s, "the save is installed", |st| st.running && st.generation >= 1 && !st.loading);
        let mut ids: Vec<u64> = animals_at(&s, st.tick).iter().map(|a| a["id"].as_u64().unwrap()).collect();
        ids.sort();
        assert_eq!(ids, want.1.iter().map(|b| b.0).collect::<Vec<_>>(), "with stray {stray:?}: the session runs the save's bodies");
    }
}

/// Requirement 3, "loads as before": loading a normal save makes it the world's home (where its
/// autosave goes beside), also when a whole grown cache's four files lie in it.
#[test]
fn a_normal_save_with_cache_files_in_it_stays_its_worlds_home() {
    for (seed, stray) in [(7, &ALL_FOUR[..1]), (17, &ALL_FOUR[..])] {
        let scratch = Scratch::new("home");
        let (slot, _) = save_with_strays(&scratch.0, seed, stray);
        let s = session();
        s.load_blocking(&slot, LOAD_WAIT).unwrap_or_else(|e| panic!("with stray {stray:?}: {e}"));
        wait(&s, "the save is installed", |st| st.running && st.generation >= 1 && !st.loading);
        assert_eq!(s.home().as_deref(), Some(slot.as_path()), "with stray {stray:?}: a normal save stays its world's home");
    }
}

/// Requirement 3, the refusing half: a directory with three of the cache's four files is not a
/// save. It is an error (not a panic, not an empty world), and the running world stays.
#[test]
fn a_half_cache_is_refused_and_the_running_world_stays() {
    let scratch = Scratch::new("half");
    let (_slot, cache, _) = grown_cache(&scratch.0, 8);
    let s = session();
    s.load_blocking(&cache, LOAD_WAIT).expect("the whole cache loads");
    let st = wait(&s, "the whole cache runs", |st| st.running && st.generation >= 1 && !st.loading);
    for missing in ["world.bin", "flora.bin", "fauna.bin", "minute"] {
        let half = scratch.0.join(format!("half-without-{missing}"));
        std::fs::create_dir_all(&half).unwrap();
        for name in ["world.bin", "flora.bin", "fauna.bin", "minute"].into_iter().filter(|n| *n != missing) {
            std::fs::copy(cache.join(name), half.join(name)).unwrap();
        }
        let got = std::panic::catch_unwind(|| store::load_save(&half).map(|l| l.world.tick()));
        match got {
            Ok(Err(_)) => {}
            Ok(Ok(tick)) => panic!("without {missing}: loaded a world at tick {tick}"),
            Err(_) => panic!("without {missing}: load_save panicked"),
        }
        let err = s.load_blocking(&half, LOAD_WAIT);
        assert!(err.is_err(), "without {missing}: the session loaded it");
        let now = s.status();
        assert!(s.stopper().alive() && now.running && now.generation == st.generation, "without {missing}: {now:?}");
    }
}

/// Requirement 4: a cache cut short in any of its files is reported as an error, never a crash;
/// the session survives with its world.
#[test]
fn a_truncated_cache_is_an_error_not_a_crash() {
    let scratch = Scratch::new("cut");
    let (_slot, cache, _) = grown_cache(&scratch.0, 9);
    let s = session();
    s.load_blocking(&cache, LOAD_WAIT).expect("the whole cache loads");
    let st = wait(&s, "the whole cache runs", |st| st.running && st.generation >= 1 && !st.loading);
    for cut in ["world.bin", "flora.bin", "fauna.bin", "minute"] {
        let damaged = scratch.0.join(format!("cut-{cut}"));
        std::fs::create_dir_all(&damaged).unwrap();
        for name in ["world.bin", "flora.bin", "fauna.bin", "minute"] {
            let bytes = std::fs::read(cache.join(name)).unwrap();
            // The minute is cut to nothing (no number); a layer to a third of its bytes.
            let keep = if name != cut { bytes.len() } else if name == "minute" { 0 } else { bytes.len() / 3 };
            std::fs::write(damaged.join(name), &bytes[..keep]).unwrap();
        }
        let got = std::panic::catch_unwind(|| store::load_save(&damaged).map(|l| l.world.tick()));
        match got {
            Ok(Err(_)) => {}
            Ok(Ok(tick)) => panic!("{cut} cut short: loaded a world at tick {tick}"),
            Err(_) => panic!("{cut} cut short: load_save panicked"),
        }
        assert!(s.load_blocking(&damaged, LOAD_WAIT).is_err(), "{cut} cut short: the session loaded it");
        let now = s.status();
        assert!(s.stopper().alive() && now.running && now.generation == st.generation, "{cut} cut short: {now:?}");
    }
}
