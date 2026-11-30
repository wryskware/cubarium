//! REVIEW-SIM-FIX-TESTS, session level, written apart from the implementer's tests.
//!
//! Fix 3 (the plant-watch race). The law, from the package brief: a watch registered on a
//! running session never misses a sample bucket, and the hub's sites stay fresh, because every
//! publication made between a plant fetch's answer and its watch's registration carries the
//! sites. A fetch in flight is counted, not flagged: with two fetches at once, the first one
//! finishing (and its watch going away) must not stop the walks the second still needs; the
//! count is back at zero whatever way a fetch ends.
//!
//! Fix 4 at session level. The owner's rule (store.rs `resume`, Wrysk 2026-09-21): a directory
//! whose every snapshot is of another version is discarded and a fresh world founded;
//! anything else (damage) is kept and refused by name.
use super::*;
use crate::store;
use crate::watch::{PatchBox, WatchConfig};
use cubarium_voxel::{Command as WorldCommand, Material};
use cubarium_voxel_flora::{FloraConfig, Species};
use std::path::PathBuf;

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

/// A 32 × 12 × 4 world at 0.25 m with three seeded stands on z = 1, x = 3, 6, 9.
fn stands() -> Prepared {
    let mut world = World::empty(cubarium_voxel::Config {
        width: 32,
        height: 12,
        depth: 4,
        voxel_m: 0.25,
        rain_m_per_s: 0.0,
        ..Default::default()
    });
    for x in 0..32 {
        for z in 0..4 {
            world.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(WorldCommand::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut flora = Flora::new(FloraConfig::for_voxel_size(0.25));
    for (x, species) in [(3, Species::Springturf), (6, Species::Lanternberry), (9, Species::Bloomcrown)] {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x, z: 1, species, wood }), "fixture: {species:?} seeds");
    }
    Prepared {
        world,
        flora,
        fauna: Fauna::new(cubarium_voxel_fauna::FaunaConfig::placeholder()),
        label: "review sim fix indep".into(),
        exec: SimParams { threads: 1, ..Default::default() },
    }
}

fn bounds(max_x: f64) -> PatchBox {
    PatchBox { min: [0.0, 0.0, 0.0], max: [max_x, 3.0, 1.0] }
}

fn fetching(shared: &Shared) -> usize {
    shared.plants_fetching.load(Ordering::SeqCst)
}

/// Hand everything the loop sent so far to the hub, as the ingest thread would; how many
/// publications carried sites and how many did not.
fn ingest_all(shared: &Shared, reader: &Receiver<ToReader>) -> (usize, usize) {
    let (tx, rx) = mpsc::channel();
    let (mut with, mut without) = (0, 0);
    for m in reader.try_iter() {
        if let ToReader::Publication(_, plants) = &m {
            if plants.is_some() { with += 1 } else { without += 1 }
        }
        tx.send(m).unwrap();
    }
    drop(tx);
    ingest_main(rx, shared, 64);
    (with, without)
}

/// A bounded wait on a real session (its loop runs on real time, so there is no signal to
/// wait on; each poll is short and the whole wait has a deadline with a message).
fn until(session: &Session, what: &str, secs: u64, done: impl Fn(&Session) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !done(session) {
        assert!(Instant::now() < deadline, "timed out waiting until {what}: {:?}", session.status());
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn walks(session: &Session) -> u64 {
    session.shared.plant_walks.load(Ordering::SeqCst)
}

fn running_session() -> Session {
    let session = Session::new(SessionOptions { feed: false, speed: 4.0, ..SessionOptions::default() });
    session.install(stands());
    until(&session, "the world runs and has published", 30, |s| {
        let st = s.status();
        st.running && s.shared.hub.lock().unwrap().snapshot.is_some()
    });
    session
}

// ---------------------------------------------------------------------------------------------
// Fix 3: the plant fetch in flight
// ---------------------------------------------------------------------------------------------

/// **Two fetches at once, the first finishing and its watch removed while the second is in
/// flight** (the loop driven by hand, so the interleaving is exact). Store watch A and patch B
/// both fetch; A registers and its fetch ends; A's watch is removed (no watch left); the loop
/// steps and publishes while B is still in flight: that publication must carry the sites (a
/// flag cleared by A's end, or a "wanted" read alone, would send it bare). Once B registers,
/// every publication ingested carried sites, the hub is fresh, and B's watch holds its
/// registration row and the window publication's (a later sample bucket: the period is a
/// millisecond and the loop stepped).
#[test]
fn a_second_fetch_in_flight_keeps_the_sites_after_the_first_ends_and_its_watch_goes() {
    let options = SessionOptions { feed: false, ..SessionOptions::default() };
    let session = Session::new(options.clone());
    let (out, reader) = mpsc::channel();
    let mut host = Loop::new(options, out, session.shared.clone());
    host.install(stands(), 0);
    let shared = session.shared.clone();
    shared.hub.lock().unwrap().watches.configure(WatchConfig { sample_period_s: 1e-3, ..WatchConfig::default() }).unwrap();
    host.publish(true);
    assert_eq!(ingest_all(&shared, &reader).0, 0, "fixture: nothing watches, so no sites");

    let a = shared.fetching_plants();
    let b = shared.fetching_plants();
    assert_eq!(fetching(&shared), 2, "two fetches are counted");
    let (tx, rx) = mpsc::channel();
    assert!(host.handle(ToSim::Plants(tx.clone())));
    assert!(host.handle(ToSim::Plants(tx)));
    let fa = rx.try_recv().unwrap().expect("a world runs");
    let fb = rx.try_recv().unwrap().expect("a world runs");

    shared.hub.lock().unwrap().watches.register_with("store:a".into(), bounds(4.0), "a".into(), true, &fa.snapshot, Some(&fa.plants)).unwrap();
    drop(a);
    assert_eq!(fetching(&shared), 1, "A's end leaves B counted");
    shared.hub.lock().unwrap().watches.remove("store:a");
    assert!(!shared.plants_wanted.load(Ordering::SeqCst), "fixture: no watch is left");

    host.run.as_mut().unwrap().sim.step();
    host.publish(true);

    let args = json!({"box": {"min": [0.0, 0.0, 0.0], "max": [2.0, 3.0, 1.0]}, "label": "b"});
    shared.hub.lock().unwrap().watches.patch_with(&args, &fb.snapshot, &fb.plants).unwrap();
    drop(b);
    assert_eq!(fetching(&shared), 0, "both fetches ended");

    let (with, without) = ingest_all(&shared, &reader);
    assert_eq!(without, 0, "a publication went out bare while B was in flight ({with} carried sites)");
    let h = shared.hub.lock().unwrap();
    assert!(h.watches.plants_fresh(), "the hub's sites came with the latest publication");
    let snap = h.snapshot.clone().unwrap();
    drop(h);
    let report = shared.hub.lock().unwrap().watches.patch(&args, &snap).unwrap();
    assert_eq!(report["samples"], json!(2), "B's registration row and the window's: {report}");
}

/// **The real threads: a publication made while a store watch's caller is between its fetch
/// and its registration walks the plants.** The test holds the hub lock once the caller is
/// counted in flight, so the caller (and the ingest thread) wait at the lock while the loop
/// keeps stepping and publishing on its own thread. The loop must walk the plants for at
/// least one publication after the fetch's own (which walks them anyway): with no watch yet
/// registered, only the count of the fetch in flight asks for it. Then the caller registers,
/// the count is back at zero, the hub turns fresh and the watch is sampled by publications
/// after its registration. A caller that beat the test to the lock makes the attempt
/// inconclusive; it is retried with a new key (bounded).
#[test]
fn on_a_running_session_publications_between_the_fetch_and_the_registration_walk_the_plants() {
    let session = Arc::new(running_session());
    session.set_watch_config(WatchConfig { sample_period_s: 1e-3, ..WatchConfig::default() }).unwrap();
    let mut decided = false;
    for attempt in 0..40 {
        let key = format!("pantry-{attempt}");
        assert!(!session.shared.plants_wanted.load(Ordering::SeqCst), "fixture: no watch before attempt {attempt}");
        let caller = {
            let session = session.clone();
            let key = key.clone();
            std::thread::spawn(move || session.watch_store(&key, bounds(4.0), "pantry"))
        };
        // A tight spin (bounded): the fetch's round trip is short, and the test must hold the
        // hub before the caller takes it back to register.
        let deadline = Instant::now() + Duration::from_secs(20);
        while fetching(&session.shared) == 0 && !caller.is_finished() {
            assert!(Instant::now() < deadline, "the caller's fetch was never counted");
            std::hint::spin_loop();
        }
        let h = session.shared.hub.lock().unwrap();
        if session.shared.plants_wanted.load(Ordering::SeqCst) {
            // The caller registered before the test held the lock: nothing was tested.
            drop(h);
            caller.join().unwrap().unwrap();
            session.unwatch_store(&key).unwrap();
            continue;
        }
        let w0 = walks(&session);
        let deadline = Instant::now() + Duration::from_secs(20);
        while walks(&session) < w0 + 2 {
            assert!(
                Instant::now() < deadline,
                "with a fetch in flight ({} counted) and no watch, the loop's publications stopped walking the plants after {} walk(s)",
                fetching(&session.shared),
                walks(&session) - w0
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(fetching(&session.shared) > 0, "the caller is still in flight while the test holds the hub");
        drop(h);
        caller.join().unwrap().expect("the store watch registers");
        assert_eq!(fetching(&session.shared), 0, "the fetch is no longer counted");
        let w1 = walks(&session);
        until(&session, "two more walks after the registration", 30, |s| walks(s) >= w1 + 2);
        until(&session, "the hub's sites are fresh", 30, |s| s.shared.hub.lock().unwrap().watches.plants_fresh());
        assert!(session.shared.plants_wanted.load(Ordering::SeqCst), "the store watch is held");
        decided = true;
        break;
    }
    assert!(decided, "every attempt's caller beat the test to the hub lock");
}

/// The count is back at zero however a fetch ends: answered by a loop that has stopped
/// (shut down: the fetch fails within its bound), and on a panic while a fetch is held.
#[test]
fn the_fetch_count_returns_to_zero_on_failure_and_on_a_panic() {
    let session = running_session();
    assert!(!session.shared.hub.lock().unwrap().watches.plants_fresh(), "fixture: no watch, so the hub's sites are not fresh");
    session.stopper().shutdown();
    let at = Instant::now();
    let gone = session.watch_store("late", bounds(4.0), "late");
    assert!(gone.is_err(), "a stopped loop registers nothing: {gone:?}");
    assert!(at.elapsed() < Duration::from_secs(7), "failed within its bound: {:?}", at.elapsed());
    assert_eq!(fetching(&session.shared), 0, "a failed store fetch is not left counted");
    let gone = session.query("patch", &json!({"box": bounds(4.0)}));
    assert!(gone.is_err(), "{gone:?}");
    assert_eq!(fetching(&session.shared), 0, "a failed patch fetch is not left counted");

    let shared = session.shared.clone();
    let panicked = std::thread::spawn(move || {
        let _held = shared.fetching_plants();
        panic!("a caller panics with a fetch in flight");
    })
    .join();
    assert!(panicked.is_err());
    assert_eq!(fetching(&session.shared), 0, "a panic drops the count");
}

// ---------------------------------------------------------------------------------------------
// Fix 4 at session level: damage is kept, another version is discarded
// ---------------------------------------------------------------------------------------------

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("cubarium-review-sim-fix-indep-{tag}-{}", std::process::id()));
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

/// A sole snapshot that is damage under an old tag's first byte (a newline is tag 10, one
/// byte is tag 5, and eleven bytes are one short of the smallest old world): `resume` keeps
/// the file and fails naming the directory.
#[test]
fn resume_keeps_a_damaged_sole_snapshot_behind_an_old_tag_and_fails_by_name() {
    let mut r: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut eleven = vec![7u8];
    for _ in 0..10 {
        r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        eleven.push((r >> 56) as u8);
    }
    for (name, bytes) in [("newline", b"\n".to_vec()), ("one-byte", vec![5u8]), ("eleven", eleven)] {
        let scratch = Scratch::new(name);
        let file = scratch.0.join("world-1200.voxel");
        std::fs::write(&file, &bytes).unwrap();
        let out = store::resume(&scratch.0);
        let err = match out {
            Err(e) => format!("{e:#}"),
            Ok(r) => panic!("{name}: a damaged sole snapshot resumed as {:?}", r.map(|r| r.1)),
        };
        assert!(err.contains(&scratch.0.display().to_string()), "{name}: the refusal names the directory: {err}");
        assert_eq!(std::fs::read(&file).ok(), Some(bytes), "{name}: the damaged file is kept as it was");
    }
}

/// A directory of genuine old snapshots (a schema-1 layout, and the repository's schema-29
/// world retagged 27, the layout schemas 23..=28 wrote) is discarded and `resume` founds
/// fresh (`Ok(None)`), the files gone.
#[test]
fn resume_still_discards_a_directory_of_genuine_old_snapshots() {
    let scratch = Scratch::new("old");
    // postcard by hand: tag 1, width 32, height 12, depth 4 (one-byte varints), voxel_m 0.25
    // (f64 little-endian), seed 1, rain 0, evaporation 0, substeps 4, then the cells.
    let mut one = vec![1u8, 32, 12, 4];
    one.extend_from_slice(&0.25f64.to_le_bytes());
    one.push(1);
    one.extend_from_slice(&[0u8; 16]);
    one.push(4);
    one.extend_from_slice(&[0x80, 0x0c]); // 1536 cells
    one.extend_from_slice(&[0u8; 32 * 12 * 4]);
    let mut retagged = cubarium_voxel::savefile::decompress(include_bytes!("../../cubarium-voxel/src/testdata/world-schema29.voxel"))
        .unwrap()
        .into_owned();
    assert_eq!(retagged[0], 29, "fixture: a positional schema-29 world");
    retagged[0] = 27;
    let (a, b) = (scratch.0.join("world-100.voxel"), scratch.0.join("world-200.voxel"));
    std::fs::write(&a, one).unwrap();
    std::fs::write(&b, retagged).unwrap();
    let out = store::resume(&scratch.0).unwrap_or_else(|e| panic!("old snapshots are not damage: {e:#}"));
    assert!(out.is_none(), "a fresh world is founded");
    assert!(!a.exists() && !b.exists(), "the old snapshots are discarded");
}
