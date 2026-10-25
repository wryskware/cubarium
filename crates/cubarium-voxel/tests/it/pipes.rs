//! PIPES (implementer checks): the virtual pipes' own contract beside the independent physics
//! in `water_physics.rs` — the pooled driver moves the same water as the serial one to the
//! bit, a mirrored world stays mirrored, water over a ledge enters the lower column at the
//! sill row and nowhere twice, the face flow is saved with the world, the retention depth is
//! dead storage, and sleeping water ends where awake water does.
//!
//! Small bedrock `World::empty` fixtures (no pores, no infiltration); every knob the water
//! reads that matters here is set in [`cfg`].

use cubarium_voxel::water::{exchange, fall};
use cubarium_voxel::{Command, Config, Material, WaterSleep, World};

fn cfg(width: u32, height: u32, depth: u32, voxel_m: f64) -> Config {
    Config {
        width,
        height,
        depth,
        voxel_m,
        seed: 7,
        water_substeps: 4,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        water_sleep: WaterSleep {
            enabled: false,
            ..WaterSleep::default()
        },
        ..Config::default()
    }
}

fn bedrock(w: &mut World, x: i64, z: u32, ys: std::ops::RangeInclusive<u32>) {
    for y in ys {
        w.apply(Command::SetMaterial {
            x,
            y,
            z,
            material: Material::Bedrock,
        });
    }
}

/// `cells` of water into column `(x, z)` from row `from` up, as settled water.
fn pour(w: &mut World, x: i64, z: u32, from: u32, cells: f64) {
    let cell = w.config().voxel_volume();
    let mut left = cells * cell;
    for y in from..w.config().height {
        if left <= 1e-15 * cell {
            break;
        }
        left -= w.apply(Command::AddWater {
            x,
            y,
            z,
            volume_m3: left,
        });
    }
    assert!(left <= 1e-12 * cell, "fixture: column {x},{z} refused {left}");
}

fn bits(w: &World) -> Vec<u64> {
    w.view().free.iter().map(|f| f.to_bits()).collect()
}

fn free_total(w: &World) -> f64 {
    w.view().free.iter().sum()
}

fn column(w: &World, x: i64, z: u32) -> f64 {
    let v = w.view();
    (0..w.config().height).map(|y| v.free_at(x, y, z)).sum()
}

fn substep(w: &mut World, threads: usize) {
    fall(w, threads);
    exchange(w, threads);
}

/// Stepped bedrock and three heaps on a 32 × 16 plane (512 columns: the pooled driver's
/// threshold), no roof anywhere, so every face that carries water is a pipe.
fn terraces() -> World {
    let mut w = World::empty(cfg(32, 12, 16, 0.125));
    for x in 0..32i64 {
        for z in 0..16u32 {
            let top = 1 + (x as u32 / 4) % 3 + z / 8;
            bedrock(&mut w, x, z, 1..=top);
        }
    }
    for (x, z) in [(5i64, 3u32), (20, 10), (12, 7), (31, 0)] {
        let floor = 2 + (x as u32 / 4) % 3 + z / 8;
        pour(&mut w, x, z, floor, 4.0);
    }
    w
}

/// **The pooled driver is the serial one, to the bit.** Each pipe step is four passes over
/// columns (scan, faces, limiter, apply), each column writing only its own cells and its own
/// two faces from values the previous pass finished, so nothing depends on which worker ran
/// it. Defect caught: a face computed twice from different sides, a limiter read before its
/// neighbour wrote it, a sum whose order follows the chunking.
#[test]
fn serial_and_pooled_pipes_move_the_same_water_to_the_bit() {
    let mut one = terraces();
    let mut four = terraces();
    let start = free_total(&one);
    for s in 0..400 {
        substep(&mut one, 1);
        substep(&mut four, 4);
        if s % 50 == 49 {
            assert!(bits(&one) == bits(&four), "substep {s}: the pooled pipes moved different water");
        }
    }
    assert!(bits(&one) == bits(&four));
    // It moved, and every transfer was paired: the free water is the water poured.
    assert!(column(&one, 5, 3) < 3.0, "the heap never spread: {}", column(&one, 5, 3));
    assert!(
        (free_total(&one) - start).abs() <= 1e-12 * start,
        "free water {} against {start}",
        free_total(&one)
    );
    assert!(one.view().water_residual().abs() < 1e-12);
}

/// **A mirrored world stays mirrored.** Two bedrock supports with a one-cell hollow either
/// side, water perched on both supports: symmetric under `x -> 5 - x`, so every tick's state
/// must be. A face's update is antisymmetric in its two sides, so the only asymmetry left is
/// the order a column sums its four faces in (rounding). Defect caught: a face that favours
/// `+x` (an owner's face read before or after its neighbour's), upwinding by index.
#[test]
fn a_mirrored_spill_stays_mirrored_under_the_pipes() {
    let mut w = World::empty(Config {
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        ..cfg(6, 5, 1, 1.0)
    });
    for x in [0, 5] {
        bedrock(&mut w, x, 0, 1..=4);
    }
    for x in [2, 3] {
        bedrock(&mut w, x, 0, 1..=1);
        pour(&mut w, x, 0, 2, 0.7);
    }
    for tick in 0..400 {
        w.step();
        let v = w.view();
        for y in 0..5 {
            for x in 0..6 {
                let (l, r) = (v.free_at(x, y, 0), v.free_at(5 - x, y, 0));
                assert!((l - r).abs() < 1e-9, "tick {tick}: {x},{y} holds {l}, its mirror {r}");
            }
        }
    }
    // Both ways down were taken: the hollows hold nearly all of it, equally.
    let v = w.view();
    let (left, right) = (v.free_at(1, 1, 0), v.free_at(4, 1, 0));
    assert!(left > 0.65, "the left hollow holds {left}");
    assert!((left - right).abs() < 1e-9);
    assert!(w.view().water_residual().abs() < 1e-12);
}

/// **Over a ledge, water enters the lower column at the sill row, once.** A plateau whose
/// floor is row 6 beside open ground whose floor is row 1: one exchange (no fall) moves water
/// off the edge column. What arrives in the lower column enters at row 6, the face's sill (a
/// lip), and falls from there: the local exchange's own offer straight down takes it one
/// cell in the same call, so none of it may stand under row 5 — not at the receiver's floor;
/// and the edge column's loss is exactly what its two neighbours gained, so the local
/// exchange, which owns no sky-open face, delivered nothing a second time. Defect caught:
/// inflow placed at the receiver's own surface (water teleported down a cliff), a face both
/// laws move.
#[test]
fn water_over_a_ledge_enters_the_lower_column_at_the_sill_row_once() {
    let mut w = World::empty(cfg(12, 10, 1, 0.125));
    for x in 0..4 {
        bedrock(&mut w, x, 0, 1..=5);
    }
    bedrock(&mut w, 11, 0, 1..=8);
    pour(&mut w, 3, 0, 6, 0.5);
    let before: Vec<f64> = (0..12).map(|x| column(&w, x, 0)).collect();
    exchange(&mut w, 1);
    let after: Vec<f64> = (0..12).map(|x| column(&w, x, 0)).collect();
    let v = w.view();
    assert!(v.free_at(4, 5, 0) + v.free_at(4, 6, 0) > 0.0, "nothing came over the lip");
    for y in 0..5 {
        assert_eq!(v.free_at(4, y, 0), 0.0, "water arrived far below the sill, at row {y}");
    }
    let lost = before[3] - after[3];
    let gained = (after[2] - before[2]) + (after[4] - before[4]);
    assert!(lost > 0.0);
    assert!((lost - gained).abs() <= 1e-15 * before[3], "the edge lost {lost}, its neighbours gained {gained}");
    for x in (0..12).filter(|x| ![2, 3, 4].contains(x)) {
        assert_eq!(after[x as usize], before[x as usize], "column {x} changed in one exchange");
    }
}

/// **The face flow is saved with the world.** A dam break still running at the save: the
/// world read back steps on to the same water, to the bit, as the one that never stopped —
/// which it could not do if the faces' discharge (the water's momentum) restarted at rest.
#[test]
fn a_world_saved_mid_flow_carries_on_to_the_same_water() {
    let mut w = World::empty(cfg(16, 8, 1, 0.125));
    bedrock(&mut w, 0, 0, 1..=7);
    bedrock(&mut w, 15, 0, 1..=7);
    for x in 1..4 {
        pour(&mut w, x, 0, 1, 5.0);
    }
    for _ in 0..20 {
        w.step();
    }
    let mut back = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(&w)).expect("round trip");
    assert!(bits(&back) == bits(&w), "the water itself did not round-trip");
    let moving = column(&w, 8, 0);
    for _ in 0..40 {
        w.step();
        back.step();
    }
    assert!((column(&w, 8, 0) - moving).abs() > 1e-6, "nothing was moving at the save");
    assert!(bits(&back) == bits(&w), "the read-back world went another way");
}

/// **Water at or under its floor's retention depth is still; only the excess runs.** On
/// 1 m cells with rock's retention at a quarter cell: a film of 0.2 beside a dry floor never
/// moves (bitwise, for 400 ticks), and 0.6 on one column of a flat row spreads while that
/// column never falls under the quarter. Defect caught: a film that leaks a sliver every
/// step (no slope cutoff), retention subtracted from the receiver instead of the source.
#[test]
fn the_retention_depth_is_dead_storage_to_the_pipes() {
    let film = Config {
        film_retention_rock_m: 0.25,
        film_retention_soil_m: 0.5,
        ..cfg(8, 4, 1, 1.0)
    };
    let mut w = World::empty(film.clone());
    pour(&mut w, 2, 0, 1, 0.2);
    let start = bits(&w);
    for _ in 0..400 {
        w.step();
    }
    assert!(bits(&w) == start, "a film under its retention depth moved");

    let mut w = World::empty(film);
    pour(&mut w, 2, 0, 1, 0.6);
    let mut least = f64::MAX;
    for _ in 0..1200 {
        w.step();
        least = least.min(w.view().free_at(2, 1, 0));
    }
    assert!(least >= 0.25 - 1e-12, "the source column fell to {least}, under its retention");
    let spread = (0..8).filter(|&x| x != 2 && column(&w, x, 0) > 0.0).count();
    assert!(spread >= 1, "the excess never ran");
    assert!((free_total(&w) - 0.6).abs() < 1e-12);
    assert!(w.view().water_residual().abs() < 1e-12);
}

/// **Sleeping water ends where awake water does.** The same dam break with sleeping on and
/// off: the sleeper may hold a column up to its `eps` off, never more, so moving water was
/// never put to sleep while its faces still carried flow; and it did sleep once at rest.
#[test]
fn sleeping_pipes_end_where_awake_pipes_do() {
    const EPS: f64 = 1e-3;
    let world = |enabled: bool| {
        let mut w = World::empty(Config {
            water_sleep: WaterSleep {
                enabled,
                eps: EPS,
                rest_substeps: 4,
                ..WaterSleep::default()
            },
            free_flow_deadband: 1.0 / (1u64 << 20) as f64,
            ..cfg(12, 8, 1, 0.125)
        });
        bedrock(&mut w, 0, 0, 1..=7);
        bedrock(&mut w, 11, 0, 1..=7);
        for x in 1..4 {
            pour(&mut w, x, 0, 1, 4.0);
        }
        w
    };
    let (mut on, mut off) = (world(true), world(false));
    for _ in 0..1200 {
        on.step();
        off.step();
    }
    for x in 1..11 {
        let (a, b) = (column(&on, x, 0), column(&off, x, 0));
        assert!((a - b).abs() <= 2.0 * EPS, "column {x}: {a} asleep-capable, {b} awake");
    }
    let before = on.water_sleep_stats().asleep;
    for _ in 0..10 {
        on.step();
    }
    assert!(on.water_sleep_stats().asleep > before, "the levelled pool never slept");
    assert!(on.view().water_residual().abs() < 1e-12);
}
