//! **SIM-SMALL, independent tests: the live grid's body counts** (mounted in `live_grid`).
//! The law: however the bodies came, moved and went, the counts and the cell bits equal a
//! grid laid from zero from the bodies there now; a cell holds a count only while a body
//! fills it; the cell's other bits are never touched.

use super::*;
use cubarium_voxel::{Topology, fixture};

/// A small deterministic stream on [0, 1) (splitmix64).
fn stream(seed: u64) -> impl FnMut() -> f64 {
    let mut s = seed;
    move || {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = s;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A body's slab at `(x_m, z_m)` (already on the world) as [`LiveGrid::lay_bodies`] makes
/// one: its column, a footprint radius, layers `from..to`.
fn slab(c: &cubarium_voxel::Config, id: u64, x_m: f64, z_m: f64, radius: f64, from: i64, tall: i64) -> Slab {
    let v = c.voxel_m;
    Slab {
        id,
        ax: (x_m / v).floor() as i64,
        az: (z_m / v).floor() as i64,
        x_m,
        z_m,
        r2: radius * radius,
        span: (radius / v).ceil() as i64,
        from,
        to: from + tall,
    }
}

/// The counts restated: for every body, every cell of every column its slab fills.
fn counts_of(c: &cubarium_voxel::Config, slabs: &[Slab]) -> FxHashMap<usize, u8> {
    let mut out: FxHashMap<usize, u8> = FxHashMap::default();
    for s in slabs {
        s.for_each_column(c, |x, z| s.column_cells(c, (x, z), |cell| *out.entry(cell).or_default() += 1));
    }
    out
}

/// The cells a grid laid from zero holds: the base bits, and the flavour's two bits from
/// the count.
fn cells_of(base: &[u8], counts: &FxHashMap<usize, u8>, (body, multi): (u8, u8)) -> Vec<u8> {
    let mut out = base.to_vec();
    for (&cell, &n) in counts {
        if n >= 1 {
            out[cell] |= body;
        }
        if n >= 2 {
            out[cell] |= multi;
        }
    }
    out
}

/// **A long random history of arrivals, moves and departures leaves the counts a fresh lay
/// gives**: up to 24 bodies crowded into a 6 × 6-cell patch across both seams of a torus (on a
/// ring, against its wall), so cells hold several bodies at once; moves within a cell, to a
/// neighbouring cell, far, and onto other layers (so both of `shift`'s paths run, and its
/// scratch is reused move after move). After every step: the counts equal the restated count
/// (no cell kept at zero), the cells equal the base bits plus the flavour's bits from those
/// counts; at the end a [`Bodies`] laid from zero from the bodies there now gives the same
/// counts and cells. Bounded: 3 seeds × 2 worlds × 1500 steps.
#[test]
fn sim_small_grid_body_counts_equal_a_fresh_lay_after_a_random_history() {
    let mut multi_seen = 0;
    let mut paths = [0usize; 2];
    for seed in 1..=3u64 {
        for topology in [Topology::Torus, Topology::Ring] {
            let c = fixture::config(16, 8, 12, topology);
            let v = c.voxel_m;
            let (x_m, d_m) = (f64::from(c.width) * v, f64::from(c.depth) * v);
            let bits = if seed % 2 == 0 { Flavour::Flat.bits() } else { Flavour::Volume.bits() };
            let mut r = stream(seed * 7 + topology as u64);
            // The base bits: environment and pool bits the body layer must leave alone.
            let base: Vec<u8> = (0..(c.width * c.height * c.depth) as usize).map(|i| (i % 7) as u8 & (ENV_MASK | POOL_BIT)).collect();
            let mut cells = base.clone();
            let mut bodies = Bodies::default();
            let mut live: Vec<Slab> = Vec::new();
            let mut next_id = 1u64;
            // A place in the patch: x across the x seam; z across the z seam on a torus, at
            // the front wall on a ring.
            let place = |r: &mut dyn FnMut() -> f64| -> (f64, f64) {
                let x = (r() * 1.5 - 0.75).rem_euclid(x_m);
                let z = if topology == Topology::Torus { (r() * 1.5 - 0.75).rem_euclid(d_m) } else { r() * 1.5 };
                (x, z)
            };
            let radii = [0.0, 0.2, 0.3, 0.45];
            for step in 0..1500 {
                let roll = r();
                if live.is_empty() || (roll < 0.2 && live.len() < 24) {
                    let (x, z) = place(&mut r);
                    let s = slab(&c, next_id, x, z, radii[(r() * 4.0) as usize], 1 + (r() * 3.0) as i64, 1 + (r() * 3.0) as i64);
                    next_id += 1;
                    bodies.apply(&mut cells, &c, &s, true, bits);
                    live.push(s);
                } else if roll < 0.35 {
                    let k = (r() * live.len() as f64) as usize;
                    let s = live.remove(k);
                    bodies.apply(&mut cells, &c, &s, false, bits);
                } else {
                    let k = (r() * live.len() as f64) as usize;
                    let o = live[k];
                    let (x, z, from, tall) = match (r() * 4.0) as u32 {
                        // Within its cell or to a neighbour, same layers.
                        0 | 1 => {
                            let x = (o.x_m + (r() - 0.5) * 0.4).rem_euclid(x_m);
                            let z = if topology == Topology::Torus { (o.z_m + (r() - 0.5) * 0.4).rem_euclid(d_m) } else { (o.z_m + (r() - 0.5) * 0.4).clamp(0.0, d_m - 1e-9) };
                            (x, z, o.from, o.to - o.from)
                        }
                        // Far, same layers.
                        2 => {
                            let (x, z) = place(&mut r);
                            (x, z, o.from, o.to - o.from)
                        }
                        // Onto other layers.
                        _ => {
                            let (x, z) = place(&mut r);
                            (x, z, 1 + (r() * 3.0) as i64, 1 + (r() * 3.0) as i64)
                        }
                    };
                    let radius = o.r2.sqrt();
                    let n = slab(&c, o.id, x, z, radius, from, tall);
                    paths[usize::from((o.from, o.to) != (n.from, n.to))] += 1;
                    bodies.shift(&mut cells, &c, &o, &n, bits);
                    live[k] = n;
                }
                let want = counts_of(&c, &live);
                assert_eq!(bodies.count, want, "seed {seed} {topology:?} step {step}: the counts");
                assert!(bodies.count.values().all(|&n| n > 0), "no cell kept at zero");
                assert!(cells == cells_of(&base, &want, bits), "seed {seed} {topology:?} step {step}: the cells");
                multi_seen += usize::from(want.values().any(|&n| n >= 3));
            }
            // A grid laid from zero.
            let mut fresh = Bodies::default();
            let mut fresh_cells = base.clone();
            for s in &live {
                fresh.apply(&mut fresh_cells, &c, s, true, bits);
            }
            assert_eq!(bodies.count, fresh.count, "seed {seed} {topology:?}: counts against a fresh lay");
            assert!(cells == fresh_cells, "seed {seed} {topology:?}: cells against a fresh lay");
        }
    }
    assert!(multi_seen > 100, "cells must often hold three or more bodies ({multi_seen})");
    assert!(paths[0] > 500 && paths[1] > 200, "both of shift's paths must run: {paths:?}");
}
