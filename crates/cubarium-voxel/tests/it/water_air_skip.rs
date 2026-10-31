//! WATER-AIR-SKIP (implementer checks): a taller world's exchange skips the stores its dry
//! columns' scratch does not need. These pin the mechanism through the public water API:
//! the scratch one substep leaves never changes the next (a reused backend moves the same
//! water to the bit as a fresh one, while columns go wet and dry in both mask words), a tall
//! world whose water stays in the low word moves it as the short world does, and water in
//! the upper word still exchanges and conserves.

use cubarium_voxel::water::{self, ExchangeBackend, Parallel, Serial};
use cubarium_voxel::{Command, Config, Material, World};

fn cfg(width: u32, height: u32, depth: u32) -> Config {
    Config {
        width,
        height,
        depth,
        voxel_m: 0.125,
        seed: 3,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        water_sleep: cubarium_voxel::WaterSleep {
            enabled: false,
            ..cubarium_voxel::WaterSleep::default()
        },
        ..Config::default()
    }
}

fn rock(w: &mut World, x: i64, y: u32, z: u32) {
    w.apply(Command::SetMaterial {
        x,
        y,
        z,
        material: Material::Rock,
    });
}

fn pour(w: &mut World, x: i64, y: u32, z: u32, cells: f64) {
    let m3 = cells * w.config().voxel_m.powi(3);
    w.apply(Command::AddWater {
        x,
        y,
        z,
        volume_m3: m3,
    });
}

/// Every cell's free water, in index order.
fn fills(w: &World) -> Vec<u64> {
    let c = w.config();
    let mut out = Vec::with_capacity(c.cells());
    for y in 0..c.height {
        for z in 0..c.depth {
            for x in 0..c.width {
                out.push(w.view().free_at(i64::from(x), y, z).to_bits());
            }
        }
    }
    out
}

/// A tall world whose columns go wet and dry in both words: a shelf at row `shelf` (above
/// the first word when the world is taller than 128) holding an uneven pool that spills off
/// its open edge, falls the height of the world and spreads over a floor with a roofed
/// pocket, so columns dry above, fill below and push full runs against a roof.
fn spill_world(height: u32) -> World {
    let (width, depth) = (12, 4);
    let mut w = World::empty(cfg(width, height, depth));
    let shelf = height - 100;
    for z in 0..depth {
        for x in 0..5 {
            rock(&mut w, x, shelf, z);
        }
        // A lip at x = 0 so the pool leans toward the open edge.
        rock(&mut w, 0, shelf + 1, z);
        // A low roof over x = 9..=11, two cells over the floor (row 0).
        for x in 9..12 {
            rock(&mut w, x, 2, z);
        }
    }
    for z in 0..depth {
        for (x, cells) in [(1, 2.6), (2, 1.9), (3, 1.2), (4, 0.7)] {
            let mut left: f64 = cells;
            let mut y = shelf + 1;
            while left > 0.0 {
                pour(&mut w, x, y, z, left.min(1.0));
                left -= 1.0;
                y += 1;
            }
        }
        // Water already under the roof, full, so a push from outside displaces it.
        for x in 9..12 {
            pour(&mut w, x, 0, z, 1.0);
            pour(&mut w, x, 1, z, 0.5);
        }
    }
    w
}

fn substep(w: &mut World, backend: &mut dyn ExchangeBackend) {
    water::fall(w, 1);
    water::exchange_with(w, backend);
}

/// A reused backend keeps its scratch from substep to substep; a fresh one starts from
/// zeros. They must move the same water to the bit, through columns going wet and dry above
/// and below row 128.
fn reused_scratch_matches_fresh(make: &dyn Fn() -> Box<dyn ExchangeBackend>, height: u32) {
    let mut a = spill_world(height);
    let mut b = a.clone();
    let mut kept = make();
    let start = a.view().total_water_m3();
    // The spill's falling stream passes column x = 5 under the shelf's edge, and leaves it
    // dry again once the pool is down to its film.
    let (mut wet_once, mut dried) = (false, false);
    let shelf = height - 100;
    for s in 0..400 {
        substep(&mut a, kept.as_mut());
        substep(&mut b, make().as_mut());
        assert!(
            fills(&a) == fills(&b),
            "substep {s}: the reused scratch moved different water"
        );
        let high = (shelf - 20..shelf).any(|y| a.view().free_at(5, y, 1) > 0.0);
        wet_once |= high;
        dried |= wet_once && !high;
    }
    assert!(
        wet_once && dried,
        "the stream under the shelf never went wet and dry again ({wet_once}, {dried})"
    );
    assert!(
        (a.view().total_water_m3() - start).abs() < 1e-12,
        "water was not conserved"
    );
}

#[test]
fn a_reused_serial_backend_moves_the_water_a_fresh_one_does() {
    reused_scratch_matches_fresh(&|| Box::new(Serial::default()), 256);
    reused_scratch_matches_fresh(&|| Box::new(Serial::default()), 128);
}

#[test]
fn a_reused_parallel_backend_moves_the_water_a_fresh_one_does() {
    reused_scratch_matches_fresh(&|| Box::new(Parallel::new(4)), 256);
    reused_scratch_matches_fresh(&|| Box::new(Parallel::new(4)), 128);
}

/// A basin in the bottom rows with uneven water and a roofed pocket, the same cells at any
/// height: everything above row 12 is air.
fn basin(height: u32) -> World {
    let (width, depth) = (10, 6);
    let mut w = World::empty(cfg(width, height, depth));
    for z in 0..depth {
        for x in 0..width {
            if x == 0 || x == width - 1 || z == 0 || z == depth - 1 {
                for y in 0..12 {
                    rock(&mut w, i64::from(x), y, z);
                }
            }
        }
        if (1..depth - 1).contains(&z) {
            rock(&mut w, 6, 3, z);
            rock(&mut w, 7, 3, z);
        }
    }
    for z in 1..depth - 1 {
        for (x, cells) in [(1, 6.5), (2, 5.0), (3, 2.25), (6, 3.0), (7, 3.0), (8, 0.5)] {
            let mut left: f64 = cells;
            let mut y = 0;
            while left > 0.0 && y < 12 {
                if w.view().material_at(x, y, z) == Material::Air {
                    pour(&mut w, x, y, z, left.min(1.0));
                    left -= 1.0;
                }
                y += 1;
            }
        }
    }
    w
}

#[test]
fn a_tall_world_with_its_water_in_the_low_word_moves_it_as_the_short_world_does() {
    for make in [
        &(|| Box::new(Serial::default()) as Box<dyn ExchangeBackend>)
            as &dyn Fn() -> Box<dyn ExchangeBackend>,
        &|| Box::new(Parallel::new(4)),
    ] {
        let (mut short, mut tall) = (basin(128), basin(256));
        let (mut bs, mut bt) = (make(), make());
        for s in 0..200 {
            substep(&mut short, bs.as_mut());
            substep(&mut tall, bt.as_mut());
            let c = short.config();
            let mut worst = 0.0f64;
            for y in 0..c.height {
                for z in 0..c.depth {
                    for x in 0..i64::from(c.width) {
                        worst = worst.max(
                            (short.view().free_at(x, y, z) - tall.view().free_at(x, y, z)).abs(),
                        );
                    }
                }
            }
            assert!(
                worst <= 1e-12,
                "substep {s}: the tall world's low rows differ by {worst}"
            );
        }
        let c = tall.config();
        for y in 128..c.height {
            for z in 0..c.depth {
                for x in 0..i64::from(c.width) {
                    assert_eq!(
                        tall.view().free_at(x, y, z),
                        0.0,
                        "water reached ({x}, {y}, {z}) in the air"
                    );
                }
            }
        }
    }
}

#[test]
fn water_in_the_upper_word_still_exchanges_and_conserves() {
    // A walled pool on a floor at row 180, entirely in the second word, uneven: it levels.
    let (width, depth, floor) = (8, 4, 180);
    let mut w = World::empty(cfg(width, 256, depth));
    for z in 0..depth {
        for x in 0..width {
            rock(&mut w, i64::from(x), floor, z);
            if x == 0 || x == width - 1 {
                for y in floor..floor + 8 {
                    rock(&mut w, i64::from(x), y, z);
                }
            }
        }
    }
    for z in 0..depth {
        for y in floor + 1..floor + 5 {
            pour(&mut w, 1, y, z, 1.0);
        }
    }
    let start = w.view().total_water_m3();
    let far = |w: &World| {
        (0..depth)
            .map(|z| w.view().free_at(6, floor + 1, z))
            .sum::<f64>()
    };
    assert_eq!(far(&w), 0.0);
    let mut backend = Parallel::new(4);
    for _ in 0..300 {
        substep(&mut w, &mut backend);
    }
    assert!(
        far(&w) > 0.1,
        "the pool did not spread across the upper word: {}",
        far(&w)
    );
    let spread: Vec<f64> = (1..width - 1)
        .map(|x| w.view().free_at(i64::from(x), floor + 1, 1))
        .collect();
    let (lo, hi) = spread
        .iter()
        .fold((f64::MAX, 0.0f64), |(l, h), &v| (l.min(v), h.max(v)));
    assert!(hi - lo < 0.5, "the pool did not level: {spread:?}");
    assert!(
        (w.view().total_water_m3() - start).abs() < 1e-12,
        "water was not conserved"
    );
}

#[test]
fn a_reused_pipe_scratch_moves_the_water_a_fresh_one_does() {
    use cubarium_rules::water::Grid;
    use cubarium_rules::water::host::{Exec, pool};
    use cubarium_rules::water::pipes::{PipeParams, PipeScratch, Surface, step};

    // PIPES-SCAN: only active columns write their surface, available depth and floor material in
    // `pipes::scan`, and `faces`/`limit` store only when a value changes. Verify both directly on
    // `pipes::step` (reused `PipeScratch` vs `PipeScratch::default()` each substep) and through
    // `World` (`water::exchange` keeping `ExchangeScratch` vs cloning a fresh scratch each
    // substep) across rock and soil floors while columns wet and dry at heights 128 and 256.
    let p = PipeParams {
        voxel_m: 0.125,
        manning: [0.03, 0.05],
        retain: [0.008, 0.024],
        cfl: 0.5,
        max_steps: 8,
        theta: 0.9,
        froude_max: 1.0,
        damping: 0.25,
        damping_depth: 0.25,
        deadband: 1e-9,
        hold: 0.004,
        q_stop: 1e-7,
        still_head: 2e-4,
        still_speed: 5e-4,
        still_wake: 2.0,
    };
    let shared = pool(4);
    for height in [128usize, 256] {
        let grid = Grid {
            width: 16,
            depth: 4,
            height,
            wrap_z: false,
        };
        let (plane, words) = (grid.plane(), grid.mask_words());
        let base = height - 40;
        let mut sky = vec![0u32; plane];
        let mut soil = vec![0u128; plane * words];
        for c in 0..plane {
            let x = c % grid.width;
            // A deep pool at x = 0..2 (floor `base`), a dry sill at x = 2..4 (floor `base + 1`)
            // that the pool overtops and then drains off into a lower basin (x = 4..15, floor
            // `base - 2`), and a ceiling-blocked column at x = 15 (`sky == height`).
            let b = if x == grid.width - 1 {
                height as u32
            } else if x < 2 {
                base as u32
            } else if x < 4 {
                (base + 1) as u32
            } else {
                (base - 2) as u32
            };
            sky[c] = b;
            if b > 0 && (b as usize) <= height && (x + c / grid.width) % 2 == 1 {
                let y = b as usize - 1;
                soil[c * words + y / 128] |= 1u128 << (y % 128);
            }
        }
        let init = || {
            let mut free = vec![0.0f64; grid.cells()];
            let mut wet = vec![0u128; plane * words];
            for z in 0..grid.depth {
                for (x, depth_cells) in [(0usize, 3.6f64), (1, 3.2)] {
                    let c = z * grid.width + x;
                    let mut left = depth_cells;
                    let mut y = sky[c] as usize;
                    while left > 0.0 && y < height {
                        let f = left.min(1.0);
                        free[y * plane + c] = f;
                        wet[c * words + y / 128] |= 1u128 << (y % 128);
                        left -= f;
                        y += 1;
                    }
                }
            }
            (free, wet, vec![0.0f64; plane], vec![0.0f64; plane])
        };
        for exec in [Exec::serial(), Exec::on(&shared)] {
            let (mut free_a, mut wet_a, mut qx_a, mut qz_a) = init();
            let (mut free_b, mut wet_b, mut qx_b, mut qz_b) = init();
            let mut kept = PipeScratch::default();
            let (mut speed_a, mut speed_b) = (0.0, 0.0);
            let (mut sill_wet, mut sill_row_dried) = (false, false);
            let sill_col = 2;
            let sill_floor = sky[sill_col] as usize;
            let sill_upper = sill_floor + 1;
            let ( mut upper_wet, mut top_dried) = (false, false);
            let top_col = 0;
            let top_y = sky[top_col] as usize + 3;
            for s in 0..240 {
                let rep_a = step(
                    &exec,
                    Surface {
                        grid,
                        free: &mut free_a,
                        wet: &mut wet_a,
                        soil: &soil,
                        sky: &sky,
                        qx: &mut qx_a,
                        qz: &mut qz_a,
                        marks: cubarium_rules::water::Marks::none(),
                    },
                    &mut kept,
                    &p,
                    0.025,
                    speed_a,
                    None,
                );
                speed_a = rep_a.speed;
                let rep_b = step(
                    &exec,
                    Surface {
                        grid,
                        free: &mut free_b,
                        wet: &mut wet_b,
                        soil: &soil,
                        sky: &sky,
                        qx: &mut qx_b,
                        qz: &mut qz_b,
                        marks: cubarium_rules::water::Marks::none(),
                    },
                    &mut PipeScratch::default(),
                    &p,
                    0.025,
                    speed_b,
                    None,
                );
                speed_b = rep_b.speed;
                assert_eq!(rep_a.wet, rep_b.wet, "substep {s}: wet delta");
                assert_eq!(rep_a.steps, rep_b.steps, "substep {s}: steps");
                assert_eq!(rep_a.speed.to_bits(), rep_b.speed.to_bits(), "substep {s}: speed");
                assert_eq!(rep_a.moved.to_bits(), rep_b.moved.to_bits(), "substep {s}: moved");
                assert_eq!(wet_a, wet_b, "substep {s}: wet masks");
                for (i, (&fa, &fb)) in free_a.iter().zip(&free_b).enumerate() {
                    assert_eq!(fa.to_bits(), fb.to_bits(), "substep {s}: cell {i} free");
                }
                for (c, ((&xa, &xb), (&za, &zb))) in
                    qx_a.iter().zip(&qx_b).zip(qz_a.iter().zip(&qz_b)).enumerate()
                {
                    assert_eq!(xa.to_bits(), xb.to_bits(), "substep {s}: col {c} qx");
                    assert_eq!(za.to_bits(), zb.to_bits(), "substep {s}: col {c} qz");
                }
                sill_wet |= free_a[sill_floor * plane + sill_col] > 0.1;
                let up = free_a[sill_upper * plane + sill_col] > 0.0;
                upper_wet |= up;
                sill_row_dried |= upper_wet && !up;
                top_dried |= free_a[top_y * plane + top_col] == 0.0;
            }
            assert!(
                sill_wet && sill_row_dried && top_dried,
                "sill wave did not wet and dry ({sill_wet}, {sill_row_dried}, {top_dried})"
            );
        }
    }

    // Also through `World` (where `clone()` drops `ExchangeScratch`, including `PipeScratch`):
    for height in [128, 256] {
        for threads in [1, 4] {
            let mut a = spill_world(height);
            for z in 0..4 {
                for x in [2, 4, 6, 8] {
                    a.apply(Command::SetMaterial {
                        x,
                        y: 0,
                        z,
                        material: Material::Soil,
                    });
                }
            }
            let mut b = a.clone();
            for s in 0..200 {
                water::fall(&mut a, threads);
                water::exchange(&mut a, threads);
                b = b.clone();
                water::fall(&mut b, threads);
                water::exchange(&mut b, threads);
                assert!(
                    fills(&a) == fills(&b),
                    "height {height} threads {threads} substep {s}: reused PipeScratch differed"
                );
            }
        }
    }
}
