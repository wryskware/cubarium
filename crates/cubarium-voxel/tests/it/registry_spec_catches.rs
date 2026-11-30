//! Independent checks (BUILD-QUICK-TESTS) that the shared registry spec, now batched and
//! indexed for speed, still fails on every broken table the one-set-at-a-time spec failed
//! on, and names the row. Each fixture is a tiny hand-built table with one deliberate fault;
//! the expected failure follows from the spec's documented contract ("set to another valid
//! value, get returns it, and no other leaf moved"; "every leaf has a row"; "a value outside
//! its row's range is refused"), not from what the spec prints today.

#[path = "../support/registry_spec.rs"]
mod spec;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use cubarium_voxel::registry::{Alias, Range, Registry, Row};
use serde::{Deserialize, Serialize};

// ------------------------------------------------------------------ harness

thread_local! {
    /// Set while a spec run is expected to panic, so its message is not printed.
    static QUIET: Cell<bool> = const { Cell::new(false) };
    /// The fault the [`Coupled`] table carries on this thread.
    static FAULT: Cell<Fault> = const { Cell::new(Fault::None) };
}

/// The spec's panic message, or `None` when it passed.
fn spec_failure(f: impl FnOnce()) -> Option<String> {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !QUIET.with(Cell::get) {
                prev(info)
            }
        }));
    });
    QUIET.with(|q| q.set(true));
    let r = catch_unwind(AssertUnwindSafe(f));
    QUIET.with(|q| q.set(false));
    r.err().map(|p| {
        p.downcast_ref::<String>()
            .cloned()
            .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
            .unwrap_or_else(|| "<non-string panic>".to_string())
    })
}

fn row(path: &str) -> Row {
    Row::new(path, "", Range::nonneg(), "a test number")
}

// ------------------------------------------------------------------ a set that moves another leaf

/// The fault a [`Coupled`] table carries when it is read back.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    /// Once leaf `from` is off its default, leaf `to` is moved, **unless `to` was itself set**
    /// (a derived field that follows its base until it is written): only a set of `from`
    /// without `to` shows it, so the spec must split every ordered pair.
    Moves { from: usize, to: usize },
    /// Only when `a` and `b` are both off their defaults is leaf `to` moved: no single set
    /// fails.
    PairMoves { a: usize, b: usize, to: usize },
    /// Only when `a` and `b` are both off their defaults does the struct refuse the config.
    PairRefused { a: usize, b: usize },
}

/// Leaf `i`'s default: distinct, inside `[0, inf)`.
fn base(i: usize) -> f64 {
    i as f64 + 1.0
}

/// Leaf `i`'s name, zero-padded so that the spec's list (sorted by path) holds leaf `i` at
/// place `i`: the pairs below are chosen by place.
fn key(i: usize) -> String {
    format!("k{i:05}")
}

/// Leaf `i`'s path.
fn leaf(i: usize) -> String {
    format!("t.v.{}", key(i))
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "Wire")]
struct Coupled {
    v: BTreeMap<String, f64>,
}

#[derive(Deserialize)]
struct Wire {
    v: BTreeMap<String, f64>,
}

impl TryFrom<Wire> for Coupled {
    type Error = String;
    fn try_from(w: Wire) -> Result<Coupled, String> {
        let mut v = w.v;
        let off = |v: &BTreeMap<String, f64>, i: usize| v[&key(i)] != base(i);
        match FAULT.with(Cell::get) {
            Fault::None => {}
            Fault::Moves { from, to } => {
                if off(&v, from) && !off(&v, to) {
                    v.insert(key(to), base(to) + 1000.0);
                }
            }
            Fault::PairMoves { a, b, to } => {
                if off(&v, a) && off(&v, b) {
                    *v.get_mut(&key(to)).unwrap() += 1000.0;
                }
            }
            Fault::PairRefused { a, b } => {
                if off(&v, a) && off(&v, b) {
                    return Err("leaves a and b may not both move".to_string());
                }
            }
        }
        Ok(Coupled { v })
    }
}

/// `n` numbers `t.v.k00000 ..`, one row for all, read back with `fault`.
fn coupled(n: usize, fault: Fault) -> (Registry, Coupled) {
    FAULT.with(|f| f.set(fault));
    let reg = Registry::new("t", vec![row("t.v.*")], vec![], vec![]);
    (reg, Coupled { v: (0..n).map(|i| (key(i), base(i))).collect() })
}

/// Runs the round trip on `n` leaves where setting `from` moves `to`, and checks the spec
/// fails, names the set of `from` with `to` among what it changed, and blames no other set.
fn check_pair_is_caught(n: usize, from: usize, to: usize) {
    let (reg, cfg) = coupled(n, Fault::Moves { from, to });
    let msg = spec_failure(|| spec::round_trip(&reg, &cfg))
        .unwrap_or_else(|| panic!("n={n}: a set of leaf {from} moves leaf {to}, and the round trip passed"));
    let culprit = format!("set `{}` = ", leaf(from));
    let line = msg
        .lines()
        .find(|l| l.starts_with(&culprit))
        .unwrap_or_else(|| panic!("n={n} {from}->{to}: no failure names the set of `{}`:\n{msg}", leaf(from)));
    assert!(line.contains(&format!("\"{}\"", leaf(to))), "n={n} {from}->{to}: the culprit's line does not list `{}`: {line}", leaf(to));
    for k in (0..n).filter(|&k| k != from) {
        assert!(
            !msg.contains(&format!("set `{}` = ", leaf(k))),
            "n={n} {from}->{to}: the innocent set of `{}` is blamed:\n{msg}",
            leaf(k)
        );
    }
}

#[test]
fn an_unfaulted_coupled_table_passes_the_whole_spec() {
    // The control for every fault below: the fixture itself is sound.
    for n in [1, 2, 5, 64] {
        let (reg, cfg) = coupled(n, Fault::None);
        assert_eq!(spec_failure(|| spec::coverage(&reg, &[&cfg])), None, "n={n}");
        assert_eq!(spec_failure(|| spec::round_trip(&reg, &cfg)), None, "n={n}");
        assert_eq!(spec_failure(|| spec::range_refusals(&reg, &cfg)), None, "n={n}");
    }
}

/// Every ordered pair, for small sizes that are and are not powers of two: neighbours whose
/// indices differ in one bit, the first and the last leaf, indices that are complements.
#[test]
fn the_round_trip_names_a_set_that_moves_any_other_leaf() {
    for n in [2, 3, 5, 7, 8, 9, 13] {
        for from in 0..n {
            for to in (0..n).filter(|&to| to != from) {
                check_pair_is_caught(n, from, to);
            }
        }
    }
}

/// **The batching's claim as a property**: for any `n` leaves and any two of them, some
/// batch sets the first and not the second. Stated through the spec's behaviour: a set of
/// `from` that moves `to` only when `to` is unset fails the round trip, naming `from`. Sizes
/// up to a few thousand, at and just past powers of two. The pairs are the hardest ones:
/// places in the spec's list that differ in exactly one bit, which only one batch can split (a scheme with
/// one side per bit, or a bit too few, misses some of them), always including the top bit in
/// both directions (for n = 2^k + 1 that is the first and the last leaf), plus seeded random
/// one-bit pairs. Bounded: a failing batch is retried one set at a time, n/2 round trips.
#[test]
fn any_two_leaves_are_split_by_some_batch_up_to_thousands_of_leaves() {
    let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = |m: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % m as u64) as usize
    };
    for n in [257usize, 1025, 2049, 3001] {
        let top_bit = usize::BITS - 1 - (n - 1).leading_zeros(); // the highest bit any index has
        let high = 1usize << top_bit;
        let mut pairs = vec![(0, high), (high, 0)];
        // Up to a thousand leaves (the larger sizes cost seconds a pair): the last leaf and
        // a one-bit neighbour of it (bit 0 if that is a leaf, else its lowest set bit
        // cleared), and random one-bit pairs.
        let last = n - 1;
        if n <= 1025 {
            pairs.push(if last ^ 1 < n { (last, last ^ 1) } else { (last, last & (last - 1)) });
        }
        while pairs.len() < if n <= 1025 { 5 } else { 2 } {
            let from = next(n);
            let to = from ^ (1 << next(top_bit as usize + 1));
            if to < n {
                pairs.push((from, to));
            }
        }
        for (from, to) in pairs {
            check_pair_is_caught(n, from, to);
        }
    }
}

/// Two sets that only fail together: no single set is the culprit, and the failure must not
/// be dropped when the one-at-a-time retry finds nothing. Leaves 1 and 3 share bit 0, so the
/// bit-0 batch sets both.
#[test]
fn a_batch_that_fails_only_as_a_pair_still_fails_the_round_trip() {
    let (reg, cfg) = coupled(6, Fault::PairMoves { a: 1, b: 3, to: 4 });
    let msg = spec_failure(|| spec::round_trip(&reg, &cfg)).expect("a pair of sets moved leaf 4, and the round trip passed");
    assert!(msg.contains(&leaf(4)), "the moved leaf is not named:\n{msg}");

    let (reg, cfg) = coupled(6, Fault::PairRefused { a: 1, b: 3 });
    let msg = spec_failure(|| spec::round_trip(&reg, &cfg)).expect("a pair of sets is refused by the struct, and the round trip passed");
    assert!(msg.contains("may not both move"), "the struct's refusal is not reported:\n{msg}");
}

// ------------------------------------------------------------------ one storage, two leaves

/// `a` is written twice, as `a` and `a_alias`; only `a` is read back.
#[derive(Clone, Serialize, Deserialize)]
#[serde(into = "AliasWire", from = "AliasWire")]
struct Aliased {
    a: f64,
    c: f64,
}

#[derive(Clone, Serialize, Deserialize)]
struct AliasWire {
    a: f64,
    a_alias: f64,
    c: f64,
}

impl From<Aliased> for AliasWire {
    fn from(x: Aliased) -> AliasWire {
        AliasWire { a: x.a, a_alias: x.a, c: x.c }
    }
}

impl From<AliasWire> for Aliased {
    fn from(w: AliasWire) -> Aliased {
        Aliased { a: w.a, c: w.c }
    }
}

#[test]
fn the_round_trip_names_two_rows_that_alias_one_number() {
    let reg = Registry::new("t", vec![row("t.a"), row("t.a_alias"), row("t.c")], vec![], vec![]);
    let cfg = Aliased { a: 1.0, c: 3.0 };
    assert_eq!(spec_failure(|| spec::coverage(&reg, &[&cfg])), None, "every row has a leaf: coverage alone cannot see it");
    let msg = spec_failure(|| spec::round_trip(&reg, &cfg)).expect("two rows on one number passed the round trip");
    // A set of `a` moves `a_alias`; a set of `a_alias` does not stick.
    assert!(
        msg.lines().any(|l| l.starts_with("set `t.a` = ") && l.contains("\"t.a_alias\"")),
        "the set of `t.a` moving `t.a_alias` is not named:\n{msg}"
    );
    assert!(
        msg.lines().any(|l| l.starts_with("set `t.a_alias` = ") && l.contains("then get")),
        "the set of `t.a_alias` that does not stick is not named:\n{msg}"
    );
    assert!(!msg.contains("set `t.c`"), "the innocent `t.c` is blamed:\n{msg}");
}

// ------------------------------------------------------------------ a leaf read but not written

fn seven() -> f64 {
    7.0
}

/// `b` is written out but never read back: the struct keeps its own value.
#[derive(Clone, Serialize, Deserialize)]
struct ReadOnly {
    a: f64,
    #[serde(skip_deserializing, default = "seven")]
    b: f64,
}

#[test]
fn the_round_trip_names_a_row_whose_set_does_not_stick() {
    let reg = Registry::new("t", vec![row("t.a"), row("t.b")], vec![], vec![]);
    let cfg = ReadOnly { a: 1.0, b: 7.0 };
    let msg = spec_failure(|| spec::round_trip(&reg, &cfg)).expect("a set that does not stick passed the round trip");
    assert!(
        msg.lines().any(|l| l.starts_with("set `t.b` = ") && l.contains("then get = Some(7.0)")),
        "the set of `t.b` reading back 7 is not named:\n{msg}"
    );
    assert!(!msg.contains("set `t.a`"), "the innocent `t.a` is blamed:\n{msg}");
}

// ------------------------------------------------------------------ a leaf with no row

#[derive(Clone, Serialize, Deserialize)]
struct Extra {
    a: f64,
    extra: f64,
}

#[test]
fn every_spec_names_a_number_with_no_row() {
    let reg = Registry::new("t", vec![row("t.a")], vec![], vec![]);
    let cfg = Extra { a: 1.0, extra: 2.0 };
    for (name, msg) in [
        ("coverage", spec_failure(|| spec::coverage(&reg, &[&cfg]))),
        ("round trip", spec_failure(|| spec::round_trip(&reg, &cfg))),
        ("range", spec_failure(|| spec::range_refusals(&reg, &cfg))),
    ] {
        let msg = msg.unwrap_or_else(|| panic!("{name}: a number with no row passed"));
        assert!(msg.contains("no row for `t.extra`"), "{name}:\n{msg}");
    }
}

// ------------------------------------------------------------------ coverage's row index

#[derive(Clone, Serialize, Deserialize)]
struct Nest {
    p: Inner,
    w: Vec<Pair>,
}
#[derive(Clone, Serialize, Deserialize)]
struct Inner {
    x: f64,
}
#[derive(Clone, Serialize, Deserialize)]
struct Pair {
    x: f64,
    y: f64,
}

/// The coverage now asks only rows of a leaf's length whose last segment is the leaf's or
/// `*`. Rows that match through a middle `*` or through an element's name must still count
/// as matched, and a row of the same length and last segment as a real leaf, but a
/// different middle, must still be named as matching nothing.
#[test]
fn coverage_matches_rows_through_wildcards_and_names_and_names_a_stray_row() {
    let rows = vec![
        row("t.p.x"),
        row("t.w.*.x"),
        row("t.w.first.y"),
        row("t.w.second.y"),
        row("t.q.x"), // stray: `t.p.x` has its length and last segment
    ];
    let aliases = vec![Alias { pattern: "t.w".to_string(), names: vec!["first", "second"] }];
    let reg = Registry::new("t", rows, aliases, vec![]);
    let cfg = Nest { p: Inner { x: 1.0 }, w: vec![Pair { x: 2.0, y: 3.0 }, Pair { x: 4.0, y: 5.0 }] };
    let msg = spec_failure(|| spec::coverage(&reg, &[&cfg])).expect("a row with no number passed coverage");
    assert!(msg.starts_with("1 coverage failures"), "exactly the stray row fails:\n{msg}");
    assert!(msg.contains("row `t.q.x` matches no field"), "{msg}");
    // And the same table is otherwise sound: by name, set and range work too.
    assert_eq!(spec_failure(|| spec::round_trip(&reg, &cfg)), None);
    assert_eq!(spec_failure(|| spec::range_refusals(&reg, &cfg)), None);
}

// ------------------------------------------------------------------ get_in / apply_in

#[path = "../support/registry_split.rs"]
mod split;

/// The world table's `get_in` / `apply_in` answer as `get` / `apply` do, on each of the
/// configs the world's own spec tests run (the terrain variants hold different numbers).
#[test]
fn get_in_and_apply_in_answer_as_get_and_apply_on_the_world_table() {
    use cubarium_voxel::{Config, Landform, Recipe, Terrarium};
    for cfg in [
        Config::default(),
        Config { landform: Landform::Staged(Recipe::SMALL), ..Config::default() },
        Config { landform: Landform::Terrarium(Terrarium::DESK), ..Config::default() },
    ] {
        let n = split::get_in_and_apply_in_agree(cubarium_voxel::registry::world(), &cfg, 150);
        assert!(n > 150, "only {n} paths checked");
    }
}
