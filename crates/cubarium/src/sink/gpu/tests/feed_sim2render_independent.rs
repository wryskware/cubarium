//! SIM2RENDER-TESTS: the water and pore lanes after the change to simulation-order compares and
//! sparse pore columns. The expectation is the parent module's probe: after every post the lane
//! is exactly the cells whose quantised byte differs from a fresh quantisation of the world
//! (no missing, duplicate, unordered or unchanged records), and the receiver and both shadows
//! equal that fresh quantisation.
#![forbid(unsafe_code)]

use super::*;

/// The parent's bed (24 × 18 × 16 on a torus, soil at `y` 1..=5) under rain, so every water
/// step rewrites the wet bricks as the live world does.
fn rainy_bed() -> World {
    let c = Config {
        width: 24,
        height: 18,
        depth: 16,
        voxel_m: 0.125,
        seed: 0x7266,
        topology: Topology::Torus,
        rain_m_per_s: 2e-4,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        ..Config::default()
    };
    let mut m = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            m[c.index(i64::from(x), 0, z)] = Material::Bedrock;
            for y in 1..=5 {
                m[c.index(i64::from(x), y, z)] = Material::Soil;
            }
        }
    }
    let mut w = World::from_terrain(c, m).unwrap();
    w.set_wall_clock(Some(123456.0));
    water::begin(&mut w);
    w
}

/// Water added at a cell, as much as it takes (a full cell takes none).
fn add(w: &mut World, x: i64, y: u32, z: u32, amount: f64) {
    let volume_m3 = amount * w.config().voxel_volume();
    w.apply(Command::AddWater { x, y, z, volume_m3 });
}

/// splitmix64, so a failure replays from its seed.
fn mix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// **Random water edits on both sides of brick and wrap borders, under rain with posts
/// skipped, give exactly the fresh quantisation's differences on every post.** Edits: pours of
/// one wet cell, a block of many, removal (a cell drying), infiltration into the soil (the pore
/// lane), at coordinates chosen around the brick borders (8 and 16 in `x`, 8 in `y` and `z`)
/// and the torus seam (`x` 23 | 0, `z` 15 | 0). A large standing pool early on makes the
/// brick route reachable (more held cells than the changed bricks' volume); later drying makes
/// the wet-set route run. Fixed seeds.
#[test]
fn water_and_pore_lanes_follow_random_edits_across_brick_borders_under_rain_with_skipped_posts() {
    for seed in [1u64, 2, 3] {
        let mut rng = seed;
        let mut w = rainy_bed();
        let mut p = Probe::new();
        p.post(&w.view(), true);
        let near = |r: u64, edges: &[i64], n: i64| -> i64 {
            if r % 3 == 0 { (r / 3 % n as u64) as i64 } else { edges[(r / 3 % edges.len() as u64) as usize] }
        };
        let (mut sparse_posts, mut changed_posts) = (0, 0);
        for step in 0..90 {
            let r = mix(&mut rng);
            let x = near(r, &[7, 8, 15, 16, 23, 0], 24);
            let z = near(r >> 20, &[7, 8, 15, 0], 16) as u32;
            let y = 6 + (r >> 40) as u32 % 4;
            match (r >> 50) % 6 {
                0 => add(&mut w, x, y, z, 0.2 + 0.1 * ((r >> 8) % 8) as f64),
                1 => {
                    // Many: a 4 × 2 × 4 block straddling the borders at (x, z).
                    for dz in 0..4 {
                        for dx in 0..4 {
                            add(&mut w, (x + dx - 2).rem_euclid(24), y, (z + 14 + dz) % 16, 0.4);
                        }
                    }
                }
                2 => {
                    let volume_m3 = w.config().voxel_volume();
                    w.apply(Command::RemoveWater { x, y, z, volume_m3 });
                }
                3 => water::infiltrate(&mut w, 0.5, 1),
                4 => {
                    water::step(&mut w, 1);
                    w.advance_tick();
                }
                _ => {}
            }
            if step == 5 {
                // A standing pool: many held cells.
                for zz in 0..16 {
                    for xx in 0..24 {
                        add(&mut w, xx, 6, zz, 0.6);
                    }
                }
            }
            if mix(&mut rng) % 4 == 0 {
                continue; // a skipped post
            }
            let out = p.post(&w.view(), false);
            sparse_posts += u32::from(p.feed.water.compared_words > 0);
            changed_posts += u32::from(!out.water.is_empty() || !out.pore.is_empty());
        }
        assert!(sparse_posts > 10 && changed_posts > 10, "seed {seed}: fixture: sparse compares ran ({sparse_posts}) and found changes ({changed_posts})");
    }
}
