//! **GC-FAUNA: a column window of the field is the column filtered by `z`** — the
//! implementer's test (an independent pass follows). [`GroundCover::column_window`] reads a
//! window from the column index by one binary search where its readers walked the whole
//! column of `x` and kept the rows in `z0..=z1`: the plain answer is that filter, written out
//! here, and the law is that the two hand out the same cells (the window in `(z, y)` order, the
//! filter in site order `(y, z)`), after any mix of cells made and taken out.

use super::GroundCover;
use crate::Site;

const W: u32 = 9;
const D: u32 = 11;

/// A small deterministic generator for the property's random cases (not the sim's).
struct Gen(u64);

impl Gen {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// The plain answer: the whole column of `x`, in site order, kept where `z` is in the window.
fn plain(field: &GroundCover, x: u32, z0: u32, z1: u32) -> Vec<Site> {
    field.column(x).filter(|c| (z0..=z1).contains(&c.site.z)).map(|c| c.site).collect()
}

/// The window, in the order it hands its cells out and sorted into site order.
fn window(field: &GroundCover, x: u32, z0: u32, z1: u32) -> (Vec<Site>, Vec<Site>) {
    let raw: Vec<Site> = field.column_window(x, z0, z1).map(|c| c.site).collect();
    let mut sorted = raw.clone();
    sorted.sort_unstable();
    (raw, sorted)
}

/// Every window of every column (empty, one row, the edges, the whole depth, reversed
/// bounds, `z1 = u32::MAX`), checked against the filter.
fn check_all(field: &GroundCover, what: &str) -> usize {
    let mut seen = 0;
    for x in 0..=W {
        let mut bounds: Vec<(u32, u32)> = vec![(0, D - 1), (0, u32::MAX), (D, u32::MAX), (5, 4), (u32::MAX, u32::MAX)];
        for z0 in 0..D {
            for z1 in z0..D {
                bounds.push((z0, z1));
            }
        }
        for (z0, z1) in bounds {
            let want = plain(field, x, z0, z1);
            let (raw, sorted) = window(field, x, z0, z1);
            assert_eq!(sorted, want, "{what}: column {x}, rows {z0}..={z1}: the window's cells");
            // The window comes in column order (z, then y), each cell once.
            assert!(raw.windows(2).all(|p| (p[0].z, p[0].y) < (p[1].z, p[1].y)), "{what}: column {x}, rows {z0}..={z1}: not in (z, y) order: {raw:?}");
            seen += raw.len();
        }
    }
    seen
}

/// **A column window holds exactly the column's cells in its rows**, on a field with several
/// cells stacked on one column (an overhang's faces), cells in the first and last rows and
/// columns, and empty columns, through rounds of random cells made and taken out (a removal
/// swaps the last slot into its gap, so the slots the index holds move).
///
/// Catches: a window whose upper bound drops the last row (`z1` exclusive) or reaches into the
/// next column of `x`; one that misses a stacked cell (the `y` part of the key); a stale slot
/// after a swap-removal (the cell handed out is another site's).
#[test]
fn a_column_window_is_the_column_filtered_by_its_rows() {
    let mut g = Gen(0x6cfa_0001);
    let mut field = GroundCover::default();
    let mut present: Vec<Site> = Vec::new();
    let mut checked = 0;
    for round in 0..40 {
        for _ in 0..12 {
            let site = Site { x: g.below(u64::from(W)) as u32, y: 1 + g.below(4) as u32, z: g.below(u64::from(D)) as u32 };
            if present.contains(&site) {
                continue;
            }
            field.entry(site);
            present.push(site);
        }
        for _ in 0..g.below(9) {
            if present.is_empty() {
                break;
            }
            let k = g.below(present.len() as u64) as usize;
            let site = present.swap_remove(k);
            assert!(field.take(site).is_some(), "fixture: {site:?} was in the field");
        }
        // The edges always hold a cell from round 5 on.
        if round == 5 {
            for site in [Site { x: 0, y: 1, z: 0 }, Site { x: W - 1, y: 2, z: D - 1 }, Site { x: 0, y: 3, z: D - 1 }] {
                if !present.contains(&site) {
                    field.entry(site);
                    present.push(site);
                }
            }
        }
        checked += check_all(&field, &format!("round {round}"));
    }
    let stacked = present.iter().any(|a| present.iter().any(|b| a != b && (a.x, a.z) == (b.x, b.z)));
    assert!(stacked && checked > 1000, "fixture: stacked cells ({stacked}) and enough windows read ({checked})");
}
