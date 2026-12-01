//! PATH-S1's terrain edit log (`design/pathfinding-plan-2026-10-18.md` §3.1, §9 "S1"): every
//! passage-class change through `Command::SetMaterial` and `generate::repair_isolated` is in the log,
//! one entry per `solid_version`, in order; a write that keeps passage class moves no
//! `solid_version`; a reader the ring has dropped changes for, or one ahead of the log, is told
//! to rebuild; and a decoded or cloned world reads under a different key.
//!
//! Expected values come from a hand model of the scripted edits (which cell, which material,
//! air is the only non-solid material used in these fixtures), never from running the code.

use cubarium_voxel::edit_log::SOLID_LOG_CAP;
use cubarium_voxel::{Command, Config, Material, World};

const MATERIALS: [Material; 4] = [
    Material::Air,
    Material::Bedrock,
    Material::Rock,
    Material::Soil,
];

/// A tiny dry world: no rain, no evaporation, no aquifer charge.
fn tiny(width: u32, depth: u32, height: u32) -> World {
    World::empty(Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..Config::default()
    })
}

/// The cell index of `(x, y, z)` by `Config::index`'s documented layout: x wraps, rows of
/// `depth × width`.
fn cell(w: &World, x: i64, y: u32, z: u32) -> usize {
    let c = w.config();
    (y as usize * c.depth as usize + z as usize) * c.width as usize
        + x.rem_euclid(i64::from(c.width)) as usize
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

fn since(w: &World, v: u64) -> Option<Vec<usize>> {
    w.solid_log().since(v).map(Iterator::collect)
}

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x % n
    }
}

/// Random `SetMaterial` writes — wrapped and out-of-range coordinates, every material, the
/// same material again — against a hand model of the materials. After every write: the solid
/// version is the model's flip count, the terrain version its material-change count, the view
/// carries the same version and key, and `since(v)` for every `v` is the model's flips after
/// `v`, in order. Catches a flip missed or double-counted, a soil ↔ rock or same-material
/// write logged, an out-of-range write logged, a wrong cell recorded, a reversed or
/// off-by-one `since`, and a view whose key does not follow the solid version.
#[test]
fn every_set_material_flip_is_logged_once_in_order() {
    for seed in [1u64, 2, 3] {
        let (wd, dp, ht) = (5u32, 3u32, 6u32);
        let mut world = tiny(wd, dp, ht);
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        // The model starts from the world as built; from here on it is the spec.
        let n = (wd * dp * ht) as usize;
        let mut model: Vec<Material> = (0..n)
            .map(|i| {
                let (x, y, z) = world.config().coords(i);
                world.view().material_at(i64::from(x), y, z)
            })
            .collect();
        let v0 = world.solid_version();
        let t0 = world.terrain_version();
        let id = world
            .view()
            .solid_cache_key()
            .expect("a world view has a key")
            .0;
        let mut flips: Vec<usize> = Vec::new();
        let mut changes = 0u64;
        for step in 0..400 {
            let x = rng.below(3 * u64::from(wd)) as i64 - i64::from(wd);
            let y = rng.below(u64::from(ht) + 2) as u32;
            let z = rng.below(u64::from(dp) + 1) as u32;
            let m = MATERIALS[rng.below(4) as usize];
            set(&mut world, x, y, z, m);
            if y < ht && z < dp {
                let i = cell(&world, x, y, z);
                if model[i].is_solid() != m.is_solid() {
                    flips.push(i);
                }
                if model[i] != m {
                    changes += 1;
                }
                model[i] = m;
            }
            let at = format!("seed {seed}, write {step}");
            let version = v0 + flips.len() as u64;
            assert_eq!(world.solid_version(), version, "{at}: solid version");
            assert_eq!(
                world.terrain_version(),
                t0 + changes,
                "{at}: terrain version"
            );
            let view = world.view();
            assert_eq!(
                view.solid_version, version,
                "{at}: the view's solid version"
            );
            assert_eq!(
                view.solid_cache_key(),
                Some((id, version)),
                "{at}: the view's solid key"
            );
            if step % 25 == 0 || step == 399 {
                for (k, v) in (v0..=version).enumerate() {
                    assert_eq!(
                        since(&world, v).as_deref(),
                        Some(&flips[k..]),
                        "{at}: since({v})"
                    );
                    let through_view: Option<Vec<usize>> =
                        view.solid_changes_since(v).map(Iterator::collect);
                    assert_eq!(
                        through_view.as_deref(),
                        Some(&flips[k..]),
                        "{at}: the view's changes since {v}"
                    );
                }
                assert_eq!(
                    since(&world, version + 1),
                    None,
                    "{at}: a version ahead of the log"
                );
            }
        }
        assert!(
            flips.len() > 20 && (changes as usize) > flips.len(),
            "fixture: seed {seed} wrote flips and non-flips ({} / {changes})",
            flips.len()
        );
    }
}

/// The non-flips by hand: soil ↔ rock, bedrock → soil and same-material writes keep the solid
/// version (soil ↔ rock still moves the terrain version); air ↔ solid moves both. Catches
/// `solid_version` keyed on material change rather than solidity, and `terrain_version` no
/// longer moving on a soil ↔ rock change.
#[test]
fn a_write_that_keeps_solidity_keeps_the_solid_version() {
    let mut world = tiny(4, 2, 5);
    let (x, y, z) = (1i64, 2u32, 1u32);
    let i = cell(&world, x, y, z);
    // (write, solid version moves, terrain version moves)
    let script = [
        (Material::Air, false, false),
        (Material::Soil, true, true),
        (Material::Soil, false, false),
        (Material::Rock, false, true),
        (Material::Rock, false, false),
        (Material::Bedrock, false, true),
        (Material::Soil, false, true),
        (Material::Air, true, true),
        (Material::Air, false, false),
        (Material::Rock, true, true),
    ];
    let mut flips = Vec::new();
    for (k, &(m, solid_moves, terrain_moves)) in script.iter().enumerate() {
        let (s, t) = (world.solid_version(), world.terrain_version());
        set(&mut world, x, y, z, m);
        assert_eq!(
            world.solid_version(),
            s + u64::from(solid_moves),
            "write {k} ({m:?}): solid version"
        );
        assert_eq!(
            world.terrain_version(),
            t + u64::from(terrain_moves),
            "write {k} ({m:?}): terrain version"
        );
        if solid_moves {
            flips.push(i);
        }
    }
    assert_eq!(
        since(&world, 0).as_deref(),
        Some(&flips[..]),
        "the log is the three flips"
    );
    // Off the world: no write, no version.
    let (s, t) = (world.solid_version(), world.terrain_version());
    set(&mut world, 0, 5, 0, Material::Soil);
    set(&mut world, 0, 1, 2, Material::Soil);
    assert_eq!(
        (world.solid_version(), world.terrain_version()),
        (s, t),
        "an out-of-range write moves nothing"
    );
}

/// `repair_isolated` logs one entry per pocket it fills, as one batch (one solid version), after the carves that made them, and
/// leaves air the sky reaches alone. Catches the repair path not logging, logging once per
/// call instead of per cell, logging a cell it did not fill, and a second repair logging again.
#[test]
fn repair_isolated_logs_each_filled_pocket() {
    let (wd, dp, ht) = (5u32, 5u32, 6u32);
    let mut world = tiny(wd, dp, ht);
    // Solid from row 1 to the row under the top: the top row is open sky.
    for y in 1..ht - 1 {
        for z in 0..dp {
            for x in 0..i64::from(wd) {
                set(&mut world, x, y, z, Material::Soil);
            }
        }
    }
    let v0 = world.solid_version();
    // Two sealed pockets (one of two cells) and a shaft open to the sky, carved out of order.
    let carves = [
        (3i64, 2u32, 3u32),
        (1, 2, 1),
        (1, 3, 1),
        (4, 4, 0),
        (4, 3, 0),
    ];
    for &(x, y, z) in &carves {
        set(&mut world, x, y, z, Material::Air);
    }
    let carved: Vec<usize> = carves
        .iter()
        .map(|&(x, y, z)| cell(&world, x, y, z))
        .collect();
    assert_eq!(
        since(&world, v0).as_deref(),
        Some(&carved[..]),
        "the carves, in order"
    );
    let v1 = world.solid_version();
    let t1 = world.terrain_version();
    let filled = cubarium_voxel::generate::repair_isolated(&mut world);
    // The shaft (4, 4, 0) – (4, 3, 0) reaches the open top row; the other three cells do not.
    let mut pockets = vec![
        cell(&world, 3, 2, 3),
        cell(&world, 1, 2, 1),
        cell(&world, 1, 3, 1),
    ];
    assert_eq!(filled, pockets.len(), "three pocket cells filled");
    assert_eq!(
        world.solid_version(),
        v1 + 1,
        "the repair is one batch: one solid version (TERRAIN-EDITS)"
    );
    assert_eq!(
        world.terrain_version(),
        t1 + 1,
        "repair moves the terrain version once"
    );
    let mut logged = since(&world, v1).expect("the repair's entries are in the ring");
    logged.sort_unstable();
    pockets.sort_unstable();
    assert_eq!(logged, pockets, "the repair logged exactly its pockets");
    let all = since(&world, v0).expect("carves and repair are in the ring");
    assert_eq!(
        &all[..carved.len()],
        &carved[..],
        "the carves come before the repair"
    );
    for &(x, y, z) in &[(3i64, 2u32, 3u32), (1, 2, 1), (1, 3, 1)] {
        assert!(
            world.view().is_solid(x, y, z),
            "pocket ({x}, {y}, {z}) is filled"
        );
    }
    assert!(!world.view().is_solid(4, 3, 0), "the shaft is left open");
    assert_eq!(
        cubarium_voxel::generate::repair_isolated(&mut world),
        0,
        "nothing left to repair"
    );
    assert_eq!(
        world.solid_version(),
        v1 + 1,
        "a repair that fills nothing logs nothing"
    );
}

/// The ring holds `SOLID_LOG_CAP` entries: full but whole, every version still answers; one
/// flip past it, the oldest reader is told to rebuild while the newest `SOLID_LOG_CAP` versions
/// still answer with their cells; and a version ahead of the log is refused. Catches an
/// off-by-one at the cap (dropping one early or answering for a dropped entry), a ring that
/// grows without bound, and `since` returning the wrong window after wrap-around.
#[test]
fn the_ring_reports_what_it_dropped() {
    let mut world = tiny(3, 2, 4);
    let cells = [(0i64, 1u32, 0u32), (2, 2, 1), (1, 3, 0)];
    let ids: Vec<usize> = cells
        .iter()
        .map(|&(x, y, z)| cell(&world, x, y, z))
        .collect();
    let v0 = world.solid_version();
    // Flip k turns cell k % 3 solid on its even visits (k / 3 even) and back to air on its odd.
    let flip = |world: &mut World, k: usize| {
        let (x, y, z) = cells[k % 3];
        set(
            world,
            x,
            y,
            z,
            if (k / 3) % 2 == 0 {
                Material::Soil
            } else {
                Material::Air
            },
        );
    };
    let extra = 10;
    let flips: Vec<usize> = (0..SOLID_LOG_CAP + extra).map(|k| ids[k % 3]).collect();
    for k in 0..SOLID_LOG_CAP {
        flip(&mut world, k);
    }
    // Starts from v0 = 0 (a fresh empty world logs nothing), so the ring is exactly full.
    assert_eq!(v0, 0, "fixture: an empty world starts at solid version 0");
    assert_eq!(world.solid_log().len(), SOLID_LOG_CAP, "full");
    assert_eq!(
        since(&world, 0).as_deref(),
        Some(&flips[..SOLID_LOG_CAP]),
        "full and whole: version 0 still answers"
    );
    for k in SOLID_LOG_CAP..SOLID_LOG_CAP + extra {
        flip(&mut world, k);
    }
    let version = (SOLID_LOG_CAP + extra) as u64;
    assert_eq!(world.solid_version(), version);
    assert_eq!(
        world.solid_log().len(),
        SOLID_LOG_CAP,
        "the ring does not grow past its cap"
    );
    for v in 0..extra as u64 {
        assert!(
            since(&world, v).is_none(),
            "since({v}) lost entries and says so"
        );
        assert!(
            world.view().solid_changes_since(v).is_none(),
            "the view says so too ({v})"
        );
    }
    for v in [extra as u64, extra as u64 + 1, version - 1] {
        let k = v as usize;
        assert_eq!(
            since(&world, v).as_deref(),
            Some(&flips[k..]),
            "since({v}) after the wrap"
        );
    }
    assert_eq!(
        since(&world, version).map(|c| c.len()),
        Some(0),
        "since(now) is empty"
    );
    assert!(since(&world, version + 1).is_none(), "a future version");
    assert!(since(&world, u64::MAX).is_none(), "a far future version");
}

/// The log is runtime cache: a decoded world starts at solid version 0 with an empty log, and
/// both a decoded and a cloned world read under a different solid key than the original, so a
/// cache built on one never trusts the other. Catches the log or the identity surviving a
/// round trip (a decoded world at version 0 colliding with a fresh world's key would rebuild
/// nothing).
#[test]
fn a_decoded_or_cloned_world_reads_under_its_own_key() {
    let mut world = tiny(4, 2, 5);
    set(&mut world, 1, 2, 1, Material::Soil);
    set(&mut world, 2, 2, 1, Material::Rock);
    let key = world.view().solid_cache_key().expect("key");
    assert_eq!(key.1, 2, "two flips");
    let saved = World::load(&world.save()).expect("round trip");
    assert_eq!(saved.solid_version(), key.1);
    assert_eq!(saved.solid_log().len(), world.solid_log().len());
    assert_ne!(saved.view().solid_cache_key().unwrap().0, key.0);
    let decoded = World::load(&cubarium_voxel::snapshot::v29::encode_for_tests(&world)).expect("legacy save");
    assert_eq!(
        decoded.solid_version(),
        0,
        "a decoded world starts at version 0"
    );
    assert!(decoded.solid_log().is_empty(), "with an empty log");
    let dkey = decoded.view().solid_cache_key().expect("key");
    assert_ne!(dkey.0, key.0, "a decoded world has its own identity");
    let cloned = world.clone();
    let ckey = cloned.view().solid_cache_key().expect("key");
    assert_ne!(ckey.0, key.0, "a cloned world has its own identity");
    assert_ne!(ckey, key);
    // Both still read the terrain: the decoded world is the same terrain at version 0.
    assert!(decoded.view().is_solid(1, 2, 1) && decoded.view().is_solid(2, 2, 1));
}
