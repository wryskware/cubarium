//! DIG-512-TESTS: the weather's column tops read whole ([`column_tops`]) and patched in the
//! changed columns ([`patch_column_tops`]).
//!
//! Contract: a column's top is its highest solid voxel + 1 (0 for an all-air column), and the fog
//! floor is the [`FOG_FLOOR_PERCENTILE`] of the non-zero tops as a sort places it (index
//! `len · p / 100` of the sorted tops). Expected tops are worked by hand on a tiny terrain; the
//! floor's reference sorts; the scan's reference is the column walk `VoxelView::surface_y`.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::{Config, Ledger, Material, VoxelView};

fn cfg() -> Config {
    Config { width: 6, height: 10, depth: 2, ..Config::default() }
}

fn at(c: &Config, x: u32, y: u32, z: u32) -> usize {
    ((y * c.depth + z) * c.width + x) as usize
}

/// The floor as a sort of the non-zero tops places it.
fn sorted_floor(tops: &[u16]) -> f32 {
    let mut s: Vec<u16> = tops.iter().copied().filter(|&t| t > 0).collect();
    s.sort_unstable();
    s.get(s.len() * FOG_FLOOR_PERCENTILE / 100).map_or(0.0, |&t| f32::from(t))
}

/// Bedrock at row 0 and soil 1..=3 (top 4) in every column but: (1, 0) an overhang, rock at 6
/// over air 4..=5 (top 7); (2, 0) soil to 5 (top 6); (3, 0) all air (top 0); (0, 1) soil to 8
/// (top 9).
fn terrain(c: &Config) -> Vec<Material> {
    let mut m = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            if (x, z) == (3, 0) {
                continue;
            }
            m[at(c, x, 0, z)] = Material::Bedrock;
            let top = match (x, z) {
                (2, 0) => 5,
                (0, 1) => 8,
                _ => 3,
            };
            for y in 1..=top {
                m[at(c, x, y, z)] = Material::Soil;
            }
        }
    }
    m[at(c, 1, 6, 0)] = Material::Rock;
    m
}

/// **The tops after a dig through an overhang, a fill above the old top, a column dug to its
/// bedrock, a column dug out entirely, a fill in an all-air column, a dig under a top and a fill
/// in the top row are the hand-worked ones, patched in those columns alone as read whole; the fog
/// floor moves with them as a sort would place it.** Rejects a patch that misses a listed column,
/// keeps a top that only rose (a dig never lowering it), stops at the first air going down (the
/// overhang), or gives an emptied column a top; and a counted floor off a sort's.
#[test]
fn tops_patched_after_digs_and_fills_are_the_hand_worked_ones_and_a_whole_reads() {
    let c = cfg();
    let ledger = Ledger::default();
    let mut m = terrain(&c);
    let (tops, floor) = column_tops(&VoxelView::of_terrain(&c, &m, &ledger));
    // `x + z · 6`: row z 0 then row z 1.
    assert_eq!(tops, vec![4, 7, 6, 0, 4, 4, 9, 4, 4, 4, 4, 4], "the tops before");
    // Sorted non-zero: 4 ×8, 6, 7, 9 (11 of them): index 11 · 10 / 100 = 1 is 4.
    assert_eq!(floor, 4.0, "the floor before");
    assert_eq!(floor, sorted_floor(&tops));

    m[at(&c, 1, 6, 0)] = Material::Air; // the overhang's rock: down to the soil's top, 4
    m[at(&c, 2, 8, 0)] = Material::Rock; // floating over the old top 6: 9
    for y in 1..=3 {
        m[at(&c, 4, y, 0)] = Material::Air; // down to the bedrock: 1
    }
    for y in 0..=3 {
        m[at(&c, 5, y, 0)] = Material::Air; // nothing left: 0
    }
    m[at(&c, 3, 2, 0)] = Material::Rock; // in the empty column: 3
    m[at(&c, 0, 5, 1)] = Material::Air; // under the top: still 9
    m[at(&c, 1, 9, 1)] = Material::Rock; // the top row: 10
    let view = VoxelView::of_terrain(&c, &m, &ledger);
    let want = vec![4, 4, 9, 3, 1, 0, 9, 10, 4, 4, 4, 4];
    let mut patched = tops.clone();
    let floor = patch_column_tops(&view, &mut patched, &[1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(patched, want, "the patched tops");
    // Sorted non-zero: 1, 3, 4 ×6, 9, 9, 10 (11): index 1 is 3.
    assert_eq!(floor, 3.0, "the patched floor");
    assert_eq!(column_tops(&view), (want.clone(), 3.0), "a whole read of the edited terrain");
    // Columns not listed are left as they were: patching none keeps the old table.
    let mut kept = tops.clone();
    patch_column_tops(&view, &mut kept, &[]);
    assert_eq!(kept, tops, "a patch of no columns moves nothing");
}

/// **The row scan reads every column's highest solid, as the column walk does, and the counted
/// floor is the sort's**, on a seeded jumble of floors, overhangs, floating cells and empty
/// columns (16 × 12 × 9, a non-square plane so x and z cannot be swapped unnoticed).
#[test]
fn the_row_scan_agrees_with_the_column_walk_on_a_jumbled_terrain() {
    let c = Config { width: 16, height: 12, depth: 9, ..Config::default() };
    let mut m = vec![Material::Air; c.cells()];
    let mut s = 0x0DD5_C0FF_EEu64;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    for z in 0..c.depth {
        for x in 0..c.width {
            let r = next();
            if r % 7 == 0 {
                continue; // an empty column
            }
            let floor = (r >> 8) % 6;
            for y in 0..=floor as u32 {
                m[at(&c, x, y, z)] = Material::Soil;
            }
            if r % 3 == 0 {
                // An overhang or a floating cell over a gap.
                let y = floor as u32 + 2 + ((r >> 16) % 6) as u32;
                m[at(&c, x, y.min(c.height - 1), z)] = Material::Rock;
            }
        }
    }
    let ledger = Ledger::default();
    let view = VoxelView::of_terrain(&c, &m, &ledger);
    let (tops, floor) = column_tops(&view);
    for z in 0..c.depth {
        for x in 0..c.width {
            let walked = view.surface_y(i64::from(x), z).map_or(0, |y| y as u16 + 1);
            assert_eq!(tops[(z * c.width + x) as usize], walked, "column ({x}, {z})");
        }
    }
    assert!(tops.contains(&0) && tops.iter().any(|&t| t > 6), "fixture: empty columns and overhangs");
    assert_eq!(floor, sorted_floor(&tops), "the counted floor is the sort's");
}
