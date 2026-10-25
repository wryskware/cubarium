//! SLEEPING-WATER-R2 (independent tests): which full rows carry head through submerged water.
//!
//! The rule: a run of full rows is **confined** — carries a neighbour's head — only when the
//! row above the run is solid or past the world top. A full run under a void row (a partial
//! cell or an open dry cell) has its own column's surface as its pressure. Expectations are
//! hand-worked from one column's masks, for the one-word layout and the multi-word layout
//! (whose code is separate), with runs that cross a word boundary.

use cubarium_rules::water::{Grid, Layout, MASK_ROWS, One, Stride, confined_words};

fn rows(words: usize, set: impl IntoIterator<Item = usize>) -> Vec<u128> {
    let mut m = vec![0u128; words];
    for y in set {
        m[y / MASK_ROWS] |= 1u128 << (y % MASK_ROWS);
    }
    m
}

fn confined<L: Layout>(grid: Grid, layout: L, void: &[u128], full: &[u128]) -> Vec<u128> {
    // Garbage in `out` first: the function must write every word.
    let mut out = vec![u128::MAX; layout.words()];
    confined_words(grid, layout, void, full, &mut out);
    out
}

/// One word, ten rows. Rock at 0 and 5. Full runs: 1..=4 (under the rock at 5: confined),
/// 6..=7 (under void row 8, the column's surface: open), 9 (the world's top row: confined).
#[test]
fn one_word_roofed_and_top_runs_are_confined_open_runs_are_not() {
    let grid = Grid {
        width: 1,
        depth: 1,
        height: 10,
        wrap_z: false,
    };
    let void = rows(1, (1..10).filter(|&y| y != 5));
    let full = rows(1, [1, 2, 3, 4, 6, 7, 9]);
    assert_eq!(
        confined(grid, One, &void, &full),
        rows(1, [1, 2, 3, 4, 9]),
        "only the runs under rock or the world top are confined"
    );
    // A single full row under an open (dry, void) row is open; the same row under rock is
    // confined; nothing full, nothing confined.
    let open = rows(1, [1]);
    assert_eq!(confined(grid, One, &void, &open), rows(1, []));
    let roofed_void = rows(1, (1..10).filter(|&y| y != 2));
    assert_eq!(confined(grid, One, &roofed_void, &open), rows(1, [1]));
    assert_eq!(confined(grid, One, &void, &rows(1, [])), rows(1, []));
}

/// A one-word world exactly 128 rows tall: a run reaching row 127 is under the world top.
#[test]
fn one_word_run_reaching_the_last_row_is_confined() {
    let grid = Grid {
        width: 1,
        depth: 1,
        height: MASK_ROWS,
        wrap_z: false,
    };
    let void = rows(1, 1..MASK_ROWS);
    let full = rows(1, 120..MASK_ROWS);
    assert_eq!(confined(grid, One, &void, &full), full);
}

/// Three words, 300 rows. Rock at 0 and 130. Full runs: 120..=129 (crosses the word
/// boundary, roofed by the rock at 130: confined), 250..=255 (crosses the next boundary, row
/// 256 void: open), 290..=299 (the top: confined), 140 alone (row 141 void: open).
#[test]
fn multi_word_runs_across_word_boundaries_follow_the_same_rule() {
    let height = 300;
    let grid = Grid {
        width: 1,
        depth: 1,
        height,
        wrap_z: false,
    };
    let words = grid.mask_words();
    assert_eq!(words, 3, "fixture: three words");
    let void = rows(words, (1..height).filter(|&y| y != 130));
    let full = rows(
        words,
        (120..=129).chain([140]).chain(250..=255).chain(290..height),
    );
    assert_eq!(
        confined(grid, Stride(words), &void, &full),
        rows(words, (120..=129).chain(290..height)),
    );
}
