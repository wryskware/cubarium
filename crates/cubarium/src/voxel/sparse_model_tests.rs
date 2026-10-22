//! R3-PACKER-TESTS: [`SparseGrid`] against the dense grid it replaced, a plain `Vec`.
//!
//! Contract (the brief, not the code): a read at any index is the last value written there, or
//! empty if none or cleared; a write at one index never disturbs another, across page
//! boundaries and in a partial last page; clearing every written cell (a rebuild's clear)
//! leaves the grid reading as a fresh one, and a page freed by emptying may be reused without
//! its old values showing; a range count is the dense slice's count; the pages kept follow
//! what holds a value now (the change's memory claim, `sparse.rs` module docs).
//!
//! Oracle: a `Vec` model, the dense grid itself. Random operation sequences (bounded: ≤ 6 pages,
//! ≤ 160 operations, 256 cases, a fixed seed so a failure replays; proptest shrinks it and prints
//! the minimal sequence) whose indices crowd page boundaries and the last cells, and whose
//! values are pairs with `(0, 0)` empty, so a half-empty value (the animal grid's leg mark,
//! `(None, byte)`) must count as a value.
#![forbid(unsafe_code)]

use super::sparse::{PAGE, SparseGrid};
use proptest::prelude::*;
use proptest::test_runner::{Config, RngSeed, TestRunner};

type V = (u8, u8);
const EMPTY: V = (0, 0);

#[derive(Clone, Debug)]
enum Idx {
    /// `k · PAGE − 1 + d` for `d` in 0..3: the cells either side of a page boundary.
    Boundary(usize, usize),
    /// `len − 1 − d`: the last cells, in the partial last page when there is one.
    Last(usize),
    Any(usize),
}

impl Idx {
    fn at(&self, len: usize) -> usize {
        match *self {
            Idx::Boundary(k, d) => ((k * PAGE + d).saturating_sub(1)) % len,
            Idx::Last(d) => len - 1 - d % len,
            Idx::Any(u) => u % len,
        }
    }
}

#[derive(Clone, Debug)]
enum Op {
    Set(Idx, V),
    /// Every cell written so far back to empty, as a rebuild clears its stamped list.
    ClearWritten,
    /// Count `lo..hi` (as fractions of `len + 1`) by one of three predicates.
    Count(usize, usize, u8),
}

fn idx() -> impl Strategy<Value = Idx> {
    prop_oneof![
        3 => (0usize..7, 0usize..3).prop_map(|(k, d)| Idx::Boundary(k, d)),
        1 => (0usize..3).prop_map(Idx::Last),
        2 => any::<usize>().prop_map(Idx::Any),
    ]
}

fn value() -> impl Strategy<Value = V> {
    prop_oneof![2 => Just(EMPTY), 3 => (0u8..3, 0u8..3)]
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        12 => (idx(), value()).prop_map(|(i, v)| Op::Set(i, v)),
        1 => Just(Op::ClearWritten),
        3 => (any::<usize>(), any::<usize>(), 0u8..3).prop_map(|(a, b, p)| Op::Count(a, b, p)),
    ]
}

fn pred(which: u8) -> impl Fn(&V) -> bool {
    move |v: &V| match which {
        0 => *v == EMPTY,
        1 => v.0 == 1,
        _ => v.1 != 0,
    }
}

/// Blocks of [`PAGE`] cells in the model holding any value: the pages the grid should keep.
fn live_blocks(model: &[V]) -> usize {
    model.chunks(PAGE).filter(|c| c.iter().any(|&v| v != EMPTY)).count()
}

fn runner() -> TestRunner {
    TestRunner::new(Config { cases: 256, rng_seed: RngSeed::Fixed(0x5ba5_e4d0), failure_persistence: None, ..Config::default() })
}

/// Requirements 1 and 2: every read after every operation is the dense grid's, including just
/// past the end; a range count is the dense slice's, whatever the range's page alignment; after
/// a clear of everything written the grid reads as a fresh one and keeps no page; the pages kept
/// are exactly the blocks holding a value.
#[test]
fn a_sparse_grid_reads_and_counts_as_a_dense_vec_through_any_writes_and_clears() {
    let strategy = (1usize..PAGE * 6, prop::collection::vec(op(), 0..160));
    runner()
        .run(&strategy, |(len, ops)| {
            let mut grid = SparseGrid::new(len, EMPTY);
            let mut model = vec![EMPTY; len];
            let mut written: Vec<usize> = Vec::new();
            prop_assert_eq!(grid.len(), len);
            for (step, op) in ops.iter().enumerate() {
                match op {
                    Op::Set(i, v) => {
                        let i = i.at(len);
                        grid.set(i, *v);
                        model[i] = *v;
                        written.push(i);
                    }
                    Op::ClearWritten => {
                        for i in written.drain(..) {
                            grid.set(i, EMPTY);
                            model[i] = EMPTY;
                        }
                        prop_assert_eq!(grid.pages_in_use(), 0, "step {}: a cleared grid keeps no page", step);
                    }
                    Op::Count(a, b, p) => {
                        let (a, b) = (a % (len + 1), b % (len + 1));
                        let (lo, hi) = (a.min(b), a.max(b));
                        let want = model[lo..hi].iter().filter(|v| pred(*p)(v)).count();
                        prop_assert_eq!(grid.count_in(lo..hi, pred(*p)), want, "step {}: count {}..{} by {}", step, lo, hi, p);
                    }
                }
                for (j, &want) in model.iter().enumerate() {
                    prop_assert_eq!(grid.get(j), want, "step {} ({:?}): cell {}", step, op, j);
                }
                prop_assert_eq!(grid.get(len), EMPTY, "past the end reads empty");
                prop_assert_eq!(grid.pages_in_use(), live_blocks(&model), "step {}: pages kept", step);
            }
            Ok(())
        })
        .unwrap();
}

/// Requirement 2, the reuse case by hand: a page freed by emptying is handed to another block,
/// and that block reads only what was written to it, never the freed page's old values, while
/// the first block reads empty; then the first block written again reads its new value only.
#[test]
fn a_page_freed_by_emptying_comes_back_to_another_block_holding_nothing_old() {
    let len = PAGE * 3 + 5;
    let mut g = SparseGrid::new(len, EMPTY);
    for j in 0..PAGE {
        g.set(j, (1, j as u8));
    }
    // Overwrite values with other values first: a page counts what it holds, not its writes.
    for j in 0..PAGE {
        g.set(j, (2, 1));
    }
    assert_eq!(g.pages_in_use(), 1);
    for j in 0..PAGE {
        assert_eq!(g.get(j), (2, 1), "cell {j} keeps its last value");
    }
    for j in 0..PAGE {
        g.set(j, EMPTY);
    }
    assert_eq!(g.pages_in_use(), 0, "the emptied page is freed");
    // The partial last page takes the freed page.
    g.set(len - 1, (0, 7));
    assert_eq!(g.pages_in_use(), 1);
    for j in PAGE * 3..len - 1 {
        assert_eq!(g.get(j), EMPTY, "cell {j} of the reused page holds nothing old");
    }
    assert_eq!(g.get(len - 1), (0, 7), "a half-empty value is a value");
    for j in 0..PAGE {
        assert_eq!(g.get(j), EMPTY, "the freed block reads empty");
    }
    g.set(PAGE - 1, (1, 1));
    assert_eq!(g.count_in(0..len, |v| *v != EMPTY), 2);
    assert_eq!(g.count_in(PAGE * 3..len, |v| *v == EMPTY), 4, "the partial page's empties count");
}
