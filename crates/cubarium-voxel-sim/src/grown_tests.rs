//! QUICK-CKPT (implementer's checks): a world loaded from the grown-world cache takes its
//! colonists on the same terms as the world grown in-process — the same minute and tick, a
//! valid face, the same place on it — and an entry this build refuses is regrown and
//! replaced. A tiny flat plain grown one minute; no tuned numbers, no world hashes.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{Flora, FloraConfig};

use crate::edit::At;
use crate::grown::{self, Cache, Lookup};
use crate::staged::TICKS_PER_MIN;
use crate::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;
const ONE: SimConfig = SimConfig { threads: 1, overlap: false, water_every: 1 };

fn plain() -> World {
    let mut world = World::empty(VoxelConfig {
        width: 24,
        height: 10,
        depth: 10,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..10 {
        for x in 0..24 {
            for y in 1..=SUPPORT_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A plain grown `minutes` sim minutes.
fn grown(minutes: u64) -> Sim {
    let mut sim = Sim::new(plain(), Flora::new(FloraConfig::default()), Fauna::new(FaunaConfig::default()), ONE, None);
    for _ in 0..minutes * TICKS_PER_MIN {
        sim.step();
    }
    sim
}

/// A fresh cache root of this test's own.
fn root(name: &str) -> std::path::PathBuf {
    let r = std::env::temp_dir().join(format!("cub-grown-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&r);
    r
}

fn store(cache: &Cache, sim: &Sim, replace: bool) -> std::path::PathBuf {
    let (w, fl, fa) = sim.layers();
    cache.store(w, fl, fa, replace).expect("the cache stores")
}

fn loaded(cache: &Cache) -> Sim {
    match cache.lookup(&[]) {
        Lookup::Loaded(s) => {
            assert_eq!(s.minute, cache.minute(), "the entry holds the key's minute");
            Sim::new(s.world, s.flora, s.fauna, ONE, None)
        }
        Lookup::Missing => panic!("missing"),
        Lookup::Refused(why) => panic!("refused: {why}"),
    }
}

fn colonist(sim: &mut Sim, at: At) -> cubarium_voxel_fauna::Animal {
    let id = sim.spawn_colonist_arriving(at, 0.0, 1.0, 0.0).expect("a colonist on the grown ground");
    let a = *sim.fauna().view().animal(id).expect("standing");
    assert_eq!(a.founder, Some(Founder::Colonist));
    a
}

/// **Loaded and grown worlds take colonists alike**: the cached world comes back at the
/// grown minute and tick, and a colonist placed on each at the same column stands on the
/// same face, in the same pose.
#[test]
fn a_cached_world_takes_colonists_as_the_grown_one_does() {
    let r = root("same");
    let mut in_process = grown(1);
    let cache = Cache::new(&r, b"[world]\nwidth = 24\n", 9, 1);
    assert!(matches!(cache.lookup(&[]), Lookup::Missing), "an empty cache has nothing");
    let path = store(&cache, &in_process, false);
    assert_eq!(path, cache.path());
    let mut from_cache = loaded(&cache);
    assert_eq!(from_cache.world().tick(), in_process.world().tick(), "the same grown tick");
    assert_eq!(from_cache.world().tick(), TICKS_PER_MIN, "grown to the key's minute");
    for at in [At::Column { x: 5, z: 4 }, At::Face { x: 12, y: SUPPORT_Y, z: 7 }] {
        let (a, b) = (colonist(&mut in_process, at), colonist(&mut from_cache, at));
        assert_eq!(format!("{:?}", a.pose), format!("{:?}", b.pose), "{at:?}: the same face and pose");
    }
    // A colonist asked onto air is refused on both alike.
    let air = At::Face { x: 3, y: SUPPORT_Y + 3, z: 3 };
    assert!(in_process.spawn_colonist(air, 0.0).is_err() && from_cache.spawn_colonist(air, 0.0).is_err());
    let _ = std::fs::remove_dir_all(&r);
}

/// **A refused entry is regrown**: a fauna file this build cannot read is a refusal (never a
/// panic), and storing with `replace` puts a loadable world in its place.
#[test]
fn a_refused_entry_is_regrown_and_replaced() {
    let r = root("refused");
    let sim = grown(0);
    let cache = Cache::new(&r, b"text", 1, 0);
    store(&cache, &sim, false);
    std::fs::write(cache.path().join("fauna.bin"), b"not a fauna layer").unwrap();
    let Lookup::Refused(why) = cache.lookup(&[]) else { panic!("a corrupt entry must be refused") };
    assert!(!why.is_empty());
    store(&cache, &sim, true);
    loaded(&cache);
    // A minute that is not the key's is refused too.
    std::fs::write(cache.path().join("minute"), b"7").unwrap();
    assert!(matches!(cache.lookup(&[]), Lookup::Refused(_)));
    // Without `replace`, an entry already there is kept, not overwritten.
    store(&cache, &sim, false);
    assert!(matches!(cache.lookup(&[]), Lookup::Refused(_)), "the existing entry was kept");
    let entry = cache.path().parent().unwrap().to_path_buf();
    let left: Vec<_> = std::fs::read_dir(&entry).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, vec![std::ffi::OsString::from("world")], "no temporary directories left");
    let _ = std::fs::remove_dir_all(&r);
}

/// **The key is the content, seed and minute**, not the file's path.
#[test]
fn the_key_follows_content_seed_and_minute() {
    assert_eq!(grown::key(b"a", 1, 180), grown::key(b"a", 1, 180));
    assert_ne!(grown::key(b"a", 1, 180), grown::key(b"b", 1, 180));
    assert_ne!(grown::key(b"a", 1, 180), grown::key(b"a", 2, 180));
    assert_ne!(grown::key(b"a", 1, 180), grown::key(b"a", 1, 120));
}

/// **The world regrows each day**: the same content, seed and minute on another day is another
/// entry, and storing today's world removes the earlier day's (and only that key's).
#[test]
fn a_new_day_is_a_new_entry_and_replaces_the_old_day() {
    let r = root("day");
    let sim = grown(0);
    let yesterday = Cache::on_day(&r, b"text", 1, 0, 100);
    let today = Cache::on_day(&r, b"text", 1, 0, 101);
    let other = Cache::on_day(&r, b"other", 1, 0, 100);
    assert_ne!(yesterday.key(), today.key());
    store(&yesterday, &sim, false);
    store(&other, &sim, false);
    assert!(matches!(today.lookup(&[]), Lookup::Missing), "another day's world is not today's");
    store(&today, &sim, false);
    loaded(&today);
    assert!(!yesterday.path().exists(), "the earlier day's world is removed");
    loaded(&other);
    let _ = std::fs::remove_dir_all(&r);
}

/// **A worktree's config shares the main checkout's cache.**
#[test]
fn a_worktree_config_finds_the_main_checkout() {
    if std::env::var_os("CUB_GROWN_CACHE").is_some() {
        return;
    }
    let r = root("repo");
    let main = r.join("main");
    let wt = main.join(".claude/worktrees/w");
    std::fs::create_dir_all(main.join(".git/worktrees/w")).unwrap();
    std::fs::create_dir_all(wt.join("config")).unwrap();
    std::fs::write(wt.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/w").display())).unwrap();
    std::fs::write(wt.join("config/a.toml"), "").unwrap();
    std::fs::write(main.join("b.toml"), "").unwrap();
    let main = std::fs::canonicalize(&main).unwrap();
    let want = Some(main.join("runs/checkpoints/grown"));
    assert_eq!(grown::default_root(&wt.join("config/a.toml")), want);
    assert_eq!(grown::default_root(&main.join("b.toml")), want);
    let _ = std::fs::remove_dir_all(&r);
}

/// **The arrival is the first dawn at or after the minute**: on a cycling clock the chosen
/// minute has the sun down the minute before and up at its start, no such crossing comes
/// between the asked minute and it, and it does not depend on which minute the world is at;
/// with the clock off it is the asked minute.
#[test]
fn the_arrival_is_the_first_dawn_at_or_after() {
    use cubarium_voxel::weather::{DayClock, DayMode};
    let world = |mode, tick: u64| {
        let mut w = World::empty(VoxelConfig {
            width: 8,
            height: 6,
            depth: 4,
            voxel_m: 0.25,
            day: DayClock { mode, length_min: 10.0, ..DayClock::default() },
            ..VoxelConfig::default()
        });
        for _ in 0..tick {
            w.step();
        }
        w
    };
    let up = |w: &World, m: u64| {
        let sun = w.config().day.sun(m * TICKS_PER_MIN, None);
        (sun.phase - sun.rise).rem_euclid(1.0) <= (sun.set - sun.rise).rem_euclid(1.0)
    };
    let fresh = world(DayMode::Cycle, 0);
    let mut seen = std::collections::BTreeSet::new();
    for at in 0..25 {
        let m = grown::first_dawn_min(&fresh, 0, at);
        assert!(m >= at && m < at + 11, "{at} -> {m}: within one day");
        assert!(!up(&fresh, m - 1) && up(&fresh, m), "{at} -> {m}: a dawn");
        assert!((at.max(1)..m).all(|k| up(&fresh, k - 1) || !up(&fresh, k)), "{at} -> {m}: the first");
        seen.insert(m);
    }
    assert!(seen.len() >= 2, "dawns recur");
    // The same answer from a world three minutes on.
    let later = world(DayMode::Cycle, 3 * TICKS_PER_MIN);
    for at in 0..25 {
        assert_eq!(grown::first_dawn_min(&later, 3, at), grown::first_dawn_min(&fresh, 0, at));
    }
    assert_eq!(grown::first_dawn_min(&world(DayMode::Off, 0), 0, 7), 7);
}
