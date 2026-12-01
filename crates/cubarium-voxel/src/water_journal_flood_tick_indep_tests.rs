//! FLOOD-TICK-TESTS (independent pass): the water journal's seal by brick row (each column's
//! marks go to its own brick and its four face neighbours' bricks, once per brick row; a
//! change marks the rows either side of it too) against
//! that meaning written per marked cell, on the shapes the brick row loop has edges at: a
//! world narrower than one brick (one brick column, its own x neighbour), exactly one brick,
//! one column past a brick, a partial final brick in z, both topologies, several cells in
//! several bricks marked between two keys (their bands combined), and row spans.
#![forbid(unsafe_code)]

use crate::config::{Config, Topology};
use crate::water_journal::{BRICK, WaterJournal};

/// The bricks a change of rows `lo..=hi` of column `(x, z)` is sealed into, by the meaning:
/// the bricks of those rows and the rows either side (clamped to the world; 24 rows keep one
/// brick a band) in its own column and each face neighbour's column (the world's wrap
/// deciding which exist).
fn bricks_of(config: &Config, x: u32, (lo, hi): (u32, u32), z: u32) -> Vec<(u32, u32, u32)> {
    let rows = lo.saturating_sub(1)..=(hi + 1).min(config.height - 1);
    [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)].into_iter()
        .filter_map(|(dx, dz)| config.wrap().step(x, z, dx, dz))
        .flat_map(|(cx, cz)| rows.clone().map(move |y| (cx / BRICK, y / BRICK, cz / BRICK)))
        .collect()
}

#[test]
fn marked_cells_and_rows_seal_into_their_own_and_neighbour_bricks_on_every_edge_shape() {
    let mut state = 0xB21C_u64;
    let mut next = move |n: u32| {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) % u64::from(n)) as u32
    };
    let shapes = [(1, 5, Topology::Ring), (3, 5, Topology::Ring), (8, 8, Topology::Torus), (9, 2, Topology::Ring),
        (16, 4, Topology::Torus), (17, 25, Topology::Torus), (2, 12, Topology::Torus), (24, 9, Topology::Ring)];
    for (width, depth, topology) in shapes {
        let config = Config { width, depth, height: 24, topology, ..Config::default() };
        let mut journal = WaterJournal::default();
        journal.fit(&config);
        for round in 0..60 {
            let key = journal.key();
            let mut want = Vec::new();
            let mut log = Vec::new();
            for _ in 0..1 + next(6) {
                let (x, z) = (next(width), next(depth));
                if next(4) == 0 {
                    let lo = next(24);
                    let hi = lo + next(24 - lo);
                    journal.mark_rows((z * width + x) as usize, lo, hi);
                    log.push(format!("rows {lo}..={hi} of ({x}, {z})"));
                    want.extend(bricks_of(&config, x, (lo, hi), z));
                } else {
                    let y = next(24);
                    journal.mark_cell(config.index(i64::from(x), y, z));
                    log.push(format!("cell ({x}, {y}, {z})"));
                    want.extend(bricks_of(&config, x, (y, y), z));
                }
            }
            want.sort_unstable();
            want.dedup();
            let mut got: Vec<_> = journal.changes_since(key).expect("the journal keeps its key").iter().collect();
            got.sort_unstable();
            assert_eq!(got, want, "{width} x {depth} {topology:?}, round {round}: {log:?}");
        }
    }
}
