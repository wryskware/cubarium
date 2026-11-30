//! PRESENTER-CPU-TESTS: the crown-count plane's joined clears and the fading frame's column
//! union, against references worked from their definitions (no GPU).
//!
//! A brick column `c` of a `width` x `depth` plane (bricks of 8, `bw = ceil(width / 8)`) is
//! the cells `x` in `[8 (c % bw), min(8 (c % bw) + 8, width))`, `z` in
//! `[8 (c / bw), min(8 (c / bw) + 8, depth))`, at flat index `z width + x`. Clearing a set
//! of columns must zero exactly the union of their cells, touch nothing else, and do it in
//! one call per maximal run of consecutive flat indices in that union (the fewest calls
//! that clear exactly the union with contiguous ranges).
#![forbid(unsafe_code)]

use super::{ColumnSet, crown_clear_ranges};
use std::collections::BTreeSet;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n)) as u32
    }
}

/// The union of the columns' cells, by definition.
fn cells_of(width: u32, depth: u32, columns: &[u32]) -> BTreeSet<u64> {
    let bw = width.div_ceil(8);
    let mut set = BTreeSet::new();
    for &c in columns {
        let (x0, z0) = ((c % bw) * 8, (c / bw) * 8);
        for z in z0..(z0 + 8).min(depth) {
            for x in x0..(x0 + 8).min(width) {
                set.insert(u64::from(z) * u64::from(width) + u64::from(x));
            }
        }
    }
    set
}

/// Clears `columns` of a plane whose every cell holds its index plus one; the plane after and
/// the calls made. Panics on a call reaching past the plane or clearing nothing.
fn clear(width: u32, depth: u32, columns: &[u32]) -> (Vec<u64>, Vec<(u64, u64)>) {
    let n = u64::from(width) * u64::from(depth);
    let mut plane: Vec<u64> = (1..=n).collect();
    let mut calls = Vec::new();
    crown_clear_ranges(width, depth, columns, |at, count| {
        assert!(count > 0, "{width}x{depth} {columns:?}: an empty clear at {at}");
        assert!(at + count <= n, "{width}x{depth} {columns:?}: clear {at}+{count} past the plane's {n} cells");
        plane[at as usize..(at + count) as usize].fill(0);
        calls.push((at, count));
    });
    (plane, calls)
}

fn check(width: u32, depth: u32, columns: &[u32], what: &str) {
    let want = cells_of(width, depth, columns);
    let (plane, calls) = clear(width, depth, columns);
    for (i, &v) in plane.iter().enumerate() {
        let cleared = v == 0;
        assert_eq!(cleared, want.contains(&(i as u64)), "{what}: {width}x{depth} columns {columns:?}: cell {i} (x {}, z {}) cleared {cleared}", i as u32 % width, i as u32 / width);
    }
    let runs = want.iter().filter(|&&i| i == 0 || !want.contains(&(i - 1))).count();
    assert_eq!(calls.len(), runs, "{what}: {width}x{depth} columns {columns:?}: {} calls for {runs} maximal runs: {calls:?}", calls.len());
}

/// **Hand-worked**: on a 19 x 18 plane (3 x 3 brick columns, the right and bottom ones
/// partial), the right-edge column of the top band and the left column of the next band
/// join across the band boundary (row 7's x 16..19 runs into row 8's x 0..8): 8 rows of the
/// first apart, then that joined run, then row 8..15's left eight each on their own.
#[test]
fn a_right_edge_column_joins_the_next_bands_left_column() {
    let (_, calls) = clear(19, 18, &[2, 3]);
    let mut want: Vec<(u64, u64)> = (0..7).map(|z| (z * 19 + 16, 3)).collect();
    want.push((7 * 19 + 16, 3 + 8));
    want.extend((9..16).map(|z| (z * 19, 8)));
    assert_eq!(calls, want);
    check(19, 18, &[2, 3], "hand-worked");
}

/// **Property**: for 400 random planes (1 to 41 cells a side, so whole and partial edge
/// bricks) and random sorted column sets (single columns, runs of neighbours, the first and
/// last columns, every column, every column but one, and random scatter), the cleared cells
/// are exactly the union, nothing else changes, and the calls are one per maximal run. The
/// seed and case are in every message.
#[test]
fn joined_clears_clear_exactly_the_union_in_one_call_a_run() {
    let mut rng = Rng(0x00C1_EA25);
    for case in 0..400 {
        let (width, depth) = (1 + rng.below(41), 1 + rng.below(41));
        let total = width.div_ceil(8) * depth.div_ceil(8);
        let mut set = BTreeSet::new();
        match case % 6 {
            0 => {
                set.insert(rng.below(total));
            }
            1 => {
                let start = rng.below(total);
                for c in start..(start + 1 + rng.below(6)).min(total) {
                    set.insert(c);
                }
            }
            2 => {
                set.insert(0);
                set.insert(total - 1);
            }
            3 => set.extend(0..total),
            4 => {
                let skip = rng.below(total);
                set.extend((0..total).filter(|&c| c != skip));
            }
            _ => {
                for _ in 0..rng.below(total + 1) {
                    set.insert(rng.below(total));
                }
            }
        }
        let columns: Vec<u32> = set.into_iter().collect();
        check(width, depth, &columns, &format!("seed 0x00C1_EA25 case {case}"));
    }
}

/// **The fading frame's columns**: the changed set's columns with the held and owed bit
/// words, ascending and once each, and the changed set left empty. 200 random cases (bit
/// words of different lengths, overlapping, empty) against a B-tree union.
#[test]
fn the_fading_union_is_every_changed_held_and_owed_column_once_in_order() {
    let mut rng = Rng(0x0F4D_E000);
    for case in 0..200 {
        let words = |rng: &mut Rng| -> Vec<u64> { (0..rng.below(5)).map(|_| if rng.below(3) == 0 { 0 } else { rng.next() & rng.next() }).collect() };
        let (held, owed) = (words(&mut rng), words(&mut rng));
        let mut set = ColumnSet::default();
        let mut want = BTreeSet::new();
        for _ in 0..rng.below(12) {
            let c = rng.below(320);
            set.insert(c);
            want.insert(c);
        }
        for (w, &bits) in held.iter().chain(&owed).enumerate().map(|(i, b)| (if i < held.len() { i } else { i - held.len() }, b)) {
            for b in 0..64 {
                if bits >> b & 1 == 1 {
                    want.insert(w as u32 * 64 + b);
                }
            }
        }
        let got = set.take_union(&held, &owed);
        assert_eq!(got, want.into_iter().collect::<Vec<_>>(), "case {case}: held {held:x?} owed {owed:x?}");
        assert!(set.is_empty() && set.take().is_empty(), "case {case}: the changed set is left empty");
        set.insert(5);
        assert_eq!(set.take(), [5], "case {case}: a column taken by the union can be marked again");
    }
}
