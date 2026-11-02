//! **The independent test pass on WEB-SOLVE** (`src/solve/`), written from the solver's
//! contract (`problem.rs` module doc, `design/webmodel/README.md`, the WEB-SOLVE and
//! WEB-SOLVE-B briefs), not from its output. Fixtures are `Params::defaults()` with the few
//! numbers each test reads set explicitly, so no tuned default is pinned; expectations are
//! hand-worked (a half wound costs `0.5 · heal_cost`, a fat share is `r / (1 + r + f)`).
//!
//! The metrics used are the ones with one-line arithmetic: `heal_half_wound` and
//! `fat_share`. Every spec sets `growth_dt` coarse: the growth run is computed for every
//! budgeted lineage but no yardstick here reads it.

use std::collections::BTreeMap;
use std::sync::Mutex;

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::params::Params;
use cubarium_webmodel::solve::budget::{self, Typical};
use cubarium_webmodel::solve::cma::{minimize, Settings};
use cubarium_webmodel::solve::problem::{distance, Problem, Spec, D_MAX, FOCUS_WEIGHT};

const A: Founder = Founder::Capgnawer;
const B: Founder = Founder::Browser;
/// Any typical day: neither metric used here reads it.
const DAY: Typical = Typical { awake: 0.8, effort: 0.1 };

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * a.abs().max(b.abs()).max(1e-300)
}

/// Defaults with A and B founded, each with its own heal cost, and a shared one apart from both.
fn base() -> Params {
    let mut p = Params::defaults();
    for f in [A, B] {
        p.fauna.founders[f.index()].founding_count = 4;
    }
    p.fauna.founders[A.index()].heal_cost = Some(0.1);
    p.fauna.founders[B.index()].heal_cost = Some(0.4);
    p.fauna.predation.heal_cost = 0.07;
    p.fauna.validate().expect("the fixture validates");
    p
}

fn typical() -> [Option<Typical>; Founder::COUNT] {
    let mut t = [None; Founder::COUNT];
    t[A.index()] = Some(DAY);
    t[B.index()] = Some(DAY);
    t
}

fn dump(p: &Params) -> BTreeMap<String, String> {
    p.dump().expect("dump").into_iter().map(|l| (l.path, l.value)).collect()
}

/// The registry leaves `q` changed against `p`: what `proposed.toml`'s `set=` lines list.
fn changed(p: &Params, q: &Params) -> BTreeMap<String, (String, String)> {
    let a = dump(p);
    dump(q).into_iter().filter_map(|(k, v)| a.get(&k).filter(|o| **o != v).map(|o| (k, (o.clone(), v)))).collect()
}

/// Two heal genes (one per lineage) and a two-leaf gut gene on A, and a half-wound row each.
fn heal_spec(extra_solve: &str) -> String {
    let (a, b) = (A.name(), B.name());
    format!(
        r#"
[solve]
growth_dt = 600
{extra_solve}
[[gene]]
name = "heal_cost@{a}"
path = "fauna.founders.{a}.heal_cost"
range = [0.05, 20.0]
[[gene]]
name = "heal_cost@{b}"
path = "fauna.founders.{b}.heal_cost"
range = [0.05, 20.0]
[[gene]]
name = "gut@{a}"
path = ["fauna.founders.{a}.gut.stomach_k", "fauna.founders.{a}.gut.bite_per_body_s"]
range = [0.5, 2.0]
[[yardstick]]
name = "half wound A"
metric = "heal_half_wound"
species = ["{a}"]
range = [0.2, 0.3]
[[yardstick]]
name = "half wound B"
metric = "heal_half_wound"
species = ["{b}"]
range = [0.02, 0.05]
"#
    )
}

fn problem(spec: &str, p: Params) -> Problem {
    let spec = Spec::parse(spec).expect("the spec parses");
    Problem::new(&spec, p, typical(), None).expect("the problem poses")
}

/// A unit point with each gene at the multiplier given (inside its box), via the genome's own
/// search coordinates.
fn unit_at(pr: &Problem, factors: &[f64]) -> Vec<f64> {
    let s: Vec<f64> = factors.iter().map(|m| m.ln()).collect();
    pr.to_unit(&s)
}

/// **A gene at x1 changes nothing**: the base point decodes to the base set leaf for leaf,
/// so `proposed.toml` carries no `set=` line for a gene left at base (the prune puts genes
/// back at exactly `x_base`, and the result lists every dump string that differs).
#[test]
fn the_base_point_changes_no_leaf_at_all() {
    let p = base();
    let pr = problem(&heal_spec(""), p.clone());
    let x0 = pr.x_base();
    for (g, v) in pr.genome_at(&x0).genes.iter().zip(&x0) {
        assert!(close(g.value, 1.0, 1e-12), "{} decodes to x{} at base (unit {v})", g.name, g.value);
    }
    let q = pr.params_at(&x0).expect("the base point validates");
    let ch = changed(&p, &q);
    assert!(ch.is_empty(), "the base point writes set= lines: {ch:?}");
}

/// **The genome maps to overrides exactly**: at a point off base, the leaves that change are
/// exactly the genes' paths, each its base value times its gene's multiplier, and nothing else
/// moves (not the other lineage's heal cost, not the shared one).
#[test]
fn a_point_changes_exactly_the_genes_leaves_by_their_multipliers() {
    let p = base();
    let pr = problem(&heal_spec(""), p.clone());
    let want = [3.0, 0.25, 1.5];
    let x = unit_at(&pr, &want);
    let g = pr.genome_at(&x);
    for (gene, w) in g.genes.iter().zip(want) {
        assert!(close(gene.value, w, 1e-9), "{}: x{} decoded, x{w} meant", gene.name, gene.value);
    }
    let q = pr.params_at(&x).expect("validates");
    let ch = changed(&p, &q);
    let (a, b) = (A.name(), B.name());
    let expect: BTreeMap<String, f64> = [
        (format!("fauna.founders.{a}.heal_cost"), 3.0),
        (format!("fauna.founders.{b}.heal_cost"), 0.25),
        (format!("fauna.founders.{a}.gut.stomach_k"), 1.5),
        (format!("fauna.founders.{a}.gut.bite_per_body_s"), 1.5),
    ]
    .into_iter()
    .collect();
    let got: Vec<&String> = ch.keys().collect();
    let wanted: Vec<&String> = expect.keys().collect();
    assert_eq!(got, wanted, "the leaves changed are exactly the genes' paths");
    for (path, m) in &expect {
        let (old, new) = &ch[path];
        let (old, new): (f64, f64) = (old.parse().unwrap(), new.parse().unwrap());
        assert!(close(new, old * m, 1e-12), "{path}: {old} -> {new}, x{m} meant");
    }
    assert_eq!(q.fauna.predation.heal_cost, p.fauna.predation.heal_cost, "the shared heal cost stays");
}

/// **Per-lineage heal cost, budget side**: a lineage's own `heal_cost` is what its healing
/// rows read whether it is above or below the shared one, and a lineage without one reads
/// the shared one (the sim's `step/maintenance.rs` rule).
#[test]
fn the_healing_rows_read_the_lineages_own_cost_else_the_shared_one() {
    let mut p = base();
    let m = budget::minerals(&p).expect("minerals");
    // Own cost above the shared (0.4 vs 0.07) and below it (A at 0.01).
    p.fauna.founders[A.index()].heal_cost = Some(0.01);
    let half = |p: &Params, f| budget::species_budget(p, f, DAY, &m, 600.0).heal_half_wound;
    assert!(close(half(&p, B), 0.2, 1e-12), "own 0.4 over shared 0.07: half wound {}", half(&p, B));
    assert!(close(half(&p, A), 0.005, 1e-12), "own 0.01 under shared 0.07: half wound {}", half(&p, A));
    // Moving the shared cost moves neither.
    let mut q = p.clone();
    q.fauna.predation.heal_cost = 0.9;
    assert_eq!(half(&q, B), half(&p, B));
    assert_eq!(half(&q, A), half(&p, A));
    // Without its own, A pays the shared one, and the raise is linear in the cost it pays.
    q.fauna.founders[A.index()].heal_cost = None;
    assert!(close(half(&q, A), 0.45, 1e-12), "inherits the shared 0.9: half wound {}", half(&q, A));
    let raise = |p: &Params, f| budget::species_budget(p, f, DAY, &m, 600.0).heal_raise;
    let mut r = q.clone();
    r.fauna.founders[A.index()].heal_cost = Some(0.9);
    assert!(close(raise(&q, A), raise(&r, A), 1e-12), "inheriting 0.9 and owning 0.9 heal alike");
    r.fauna.founders[A.index()].heal_cost = Some(0.3);
    assert!(close(raise(&r, A) * 3.0, raise(&q, A), 1e-12), "a third of the cost, a third of the raise");
}

/// **Per-lineage heal cost, gene side**: moving one lineage's heal gene moves its own
/// healing row by the multiplier and no other lineage's.
#[test]
fn one_lineages_heal_gene_moves_only_its_own_healing_row() {
    let pr = problem(&heal_spec(""), base());
    let x = unit_at(&pr, &[4.0, 1.0, 1.0]);
    let e = pr.evaluate(&pr.params_at(&x).expect("validates"), false, None).expect("evaluates");
    let row = |f: Founder| e.rows.iter().find(|r| r.species == Some(f)).expect("a row per lineage").value;
    assert!(close(row(A), 0.5 * 0.1 * 4.0, 1e-9), "A's half wound at x4: {}", row(A));
    assert!(close(row(B), 0.5 * 0.4, 1e-9), "B's half wound untouched: {}", row(B));
}

/// A heal gene on a lineage that has no override of its own: the gene must either be
/// refused when the problem is posed or move what that lineage pays. A gene that silently
/// scales nothing would let the search believe it had a knob it does not have.
#[test]
fn a_heal_gene_on_an_inheriting_lineage_is_refused_or_works() {
    let mut p = base();
    p.fauna.founders[A.index()].heal_cost = None;
    let spec = Spec::parse(&heal_spec("")).expect("parses");
    let Ok(pr) = Problem::new(&spec, p.clone(), typical(), None) else { return };
    let x = unit_at(&pr, &[4.0, 1.0, 1.0]);
    let q = pr.params_at(&x).expect("validates");
    let m = budget::minerals(&q).expect("minerals");
    let half = budget::species_budget(&q, A, DAY, &m, 600.0).heal_half_wound;
    assert!(
        close(half, 0.5 * 0.07 * 4.0, 1e-9),
        "A inherits the shared 0.07; its heal gene at x4 should give a half wound of 0.14, got {half} \
         (own {:?}, shared {})",
        q.fauna.founders[A.index()].heal_cost,
        q.fauna.predation.heal_cost
    );
}

/// **The distance law** over a grid (a bounded property, no randomness): `d >= 0`, `d = 0`
/// exactly inside the range, a log ratio to the nearer edge outside it (capped at
/// [`D_MAX`]), and non-decreasing as the value walks away from the range on either side.
#[test]
fn the_distance_is_zero_inside_and_grows_with_the_log_ratio_outside() {
    for &(lo, hi) in &[(0.2, 0.3), (1.0, 1.0), (0.0, 5.0), (1e-3, 1e3)] {
        let mut prev_up = 0.0;
        let mut prev_down = 0.0;
        for k in 0..400 {
            let t = k as f64 / 40.0; // 0 .. 10 in ln units past each edge
            let up = hi * t.exp();
            let d_up = distance(up, lo, hi);
            assert!(d_up >= prev_up && d_up >= 0.0, "[{lo}, {hi}] at {up}: {d_up} after {prev_up}");
            assert!((d_up - t.min(D_MAX)).abs() < 1e-9, "[{lo}, {hi}] at {up}: d {d_up}, ln ratio {t}");
            prev_up = d_up;
            if lo > 0.0 {
                let down = lo * (-t).exp();
                let d_down = distance(down, lo, hi);
                assert!(d_down >= prev_down, "[{lo}, {hi}] at {down}: {d_down} after {prev_down}");
                assert!((d_down - t.min(D_MAX)).abs() < 1e-9, "[{lo}, {hi}] at {down}: d {d_down}, ln ratio {t}");
                prev_down = d_down;
            }
        }
        for k in 0..=20 {
            let inside = lo + (hi - lo) * k as f64 / 20.0;
            if inside > 0.0 {
                assert_eq!(distance(inside, lo, hi), 0.0, "[{lo}, {hi}] at {inside}");
            }
        }
    }
    for bad in [f64::NAN, f64::NEG_INFINITY, -1.0] {
        assert_eq!(distance(bad, 0.0, 1.0), D_MAX, "{bad}");
    }
}

/// **A row's loss**: zero inside its range, `weight · (d + d²)` outside, so it grows with the
/// distance and scales with the weight; a focused row counts [`FOCUS_WEIGHT`] times; the
/// total is the sum of the rows. Read through `evaluate`, so the row-to-lineage wiring counts.
#[test]
fn a_rows_loss_is_zero_in_range_and_weighted_d_plus_d_squared_outside() {
    let a = A.name();
    let spec = format!(
        r#"
[solve]
growth_dt = 600
[[gene]]
name = "heal_cost@{a}"
path = "fauna.founders.{a}.heal_cost"
range = [0.05, 20.0]
[[yardstick]]
name = "half wound"
metric = "heal_half_wound"
species = ["{a}"]
range = [0.2, 0.3]
weight = 3.0
[[yardstick]]
name = "half wound, loose"
metric = "heal_half_wound"
species = ["{a}"]
range = [0.0, 0.25]
"#
    );
    let pr = problem(&spec, base());
    // A's own 0.1 -> half wound 0.05 x factor.
    let mut last = -1.0;
    for factor in [0.5, 1.0, 2.0, 3.9, 4.0, 5.0, 6.0, 8.0, 12.0, 20.0] {
        let x = unit_at(&pr, &[factor]);
        let e = pr.evaluate(&pr.params_at(&x).expect("validates"), false, None).expect("evaluates");
        assert_eq!(e.rows.len(), 2);
        let v = 0.05 * factor;
        let d_hand = if v < 0.2 { (0.2 / v).ln() } else if v > 0.3 { (v / 0.3).ln() } else { 0.0 };
        let (r, loose) = (&e.rows[0], &e.rows[1]);
        assert!(close(r.value, v, 1e-9), "x{factor}: value {} vs {v}", r.value);
        assert!((r.d - d_hand).abs() < 1e-9, "x{factor}: d {} vs {d_hand}", r.d);
        assert!((r.loss - 3.0 * (d_hand + d_hand * d_hand)).abs() < 1e-9, "x{factor}: loss {}", r.loss);
        // Strictly inside (an edge itself is a rounding apart from either side).
        if v > 0.2 * (1.0 + 1e-9) && v < 0.3 * (1.0 - 1e-9) {
            assert_eq!(r.loss, 0.0, "x{factor}: in range costs nothing");
        }
        // lo = 0: only the top bounds.
        let d_loose = if v > 0.25 { (v / 0.25).ln() } else { 0.0 };
        assert!((loose.d - d_loose).abs() < 1e-9 && (loose.loss - (d_loose + d_loose * d_loose)).abs() < 1e-9, "x{factor}: loose {loose:?}");
        assert!((e.total - (r.loss + loose.loss)).abs() < 1e-12, "the total is the rows' sum");
        let f = pr.evaluate(&pr.params_at(&x).unwrap(), false, Some((0, Some(A)))).unwrap();
        assert!((f.total - (FOCUS_WEIGHT * r.loss + loose.loss)).abs() < 1e-9, "x{factor}: focus counts row 0 x100");
        // Above the range, the row's loss only grows with the factor.
        if v > 0.3 {
            assert!(r.loss > last, "x{factor}: {} not above {last}", r.loss);
            last = r.loss;
        }
    }
}

/// **The stay term**: a gene's pull is `weight · (ln multiplier)²` (the same for x m and x 1/m,
/// growing with the move and with the weight), a gene with `stay = 0` costs nothing to move,
/// and `eval_at`'s total is the rows' loss plus exactly that term.
#[test]
fn the_stay_term_grows_with_log_distance_and_weight_and_adds_to_the_total() {
    let mut spec = heal_spec("stay = 0.5");
    // B's heal gene its own heavy pull, the gut gene none.
    spec = spec.replacen(&format!("path = \"fauna.founders.{}.heal_cost\"\n", B.name()), &format!("path = \"fauna.founders.{}.heal_cost\"\nstay = 4.0\n", B.name()), 1);
    spec = spec.replacen("range = [0.5, 2.0]\n", "range = [0.5, 2.0]\nstay = 0\n", 1);
    let pr = problem(&spec, base());
    let st = |f: [f64; 3]| pr.stay_at(&unit_at(&pr, &f));
    let l2 = 2f64.ln().powi(2);
    assert!(close(st([2.0, 1.0, 1.0]), 0.5 * l2, 1e-9), "solve stay on A's gene");
    assert!(close(st([0.5, 1.0, 1.0]), st([2.0, 1.0, 1.0]), 1e-9), "x2 and x1/2 pull alike");
    assert!(st([4.0, 1.0, 1.0]) > st([2.0, 1.0, 1.0]), "a bigger move pulls harder");
    assert!(close(st([1.0, 2.0, 1.0]), 4.0 * l2, 1e-9), "B's own stay 4.0 replaces the solve's");
    assert!(st([1.0, 1.0, 2.0]).abs() < 1e-12, "stay = 0: free to move");
    let f = [3.0, 0.4, 1.7];
    let x = unit_at(&pr, &f);
    let e = pr.eval_at(&x, false, None).expect("evaluates");
    let rows: f64 = e.rows.iter().map(|r| r.loss).sum();
    let hand = 0.5 * 3f64.ln().powi(2) + 4.0 * 0.4f64.ln().powi(2);
    assert!(close(e.stay, hand, 1e-9), "stay {} vs {hand}", e.stay);
    assert!(close(e.total, rows + hand, 1e-12), "total {} vs rows {rows} + stay {hand}", e.total);
    assert!(close(pr.loss_at(&x, false, None), e.total, 1e-12));
}

/// The spec refuses a `stay` it cannot place (no gene name, a negative weight, a gene the
/// genome does not have) and a range that is not `[lo, hi]` with `lo <= hi`.
#[test]
fn the_spec_refuses_stays_and_ranges_it_cannot_honour() {
    let gene = |extra: &str| format!("[[gene]]\npath = \"fauna.founders.{}.gut.stomach_k\"\n{extra}\n", A.name());
    assert!(Spec::parse(&gene("stay = 1.0")).is_err(), "a stay on a gene with no name");
    assert!(Spec::parse(&gene("name = \"g\"\nstay = -0.5")).is_err(), "a negative stay");
    let ok = Spec::parse(&format!("{}[[gene]]\nname = \"h\"\npath = \"fauna.founders.{}.gut.stomach_k\"\nstay = 1.0\n", gene("name = \"g\""), B.name())).expect("two named genes");
    let mut spec = ok;
    spec.gene_stay.insert("not-a-gene".into(), 1.0);
    assert!(Problem::new(&spec, base(), typical(), None).is_err(), "a stay naming no gene of the genome");
    let ys = |range: &str| format!("[[yardstick]]\nname = \"y\"\nmetric = \"fat_share\"\nspecies = [\"{}\"]\nrange = {range}\n", A.name());
    assert!(Spec::parse(&ys("[0.3, 0.2]")).is_err(), "lo above hi");
    assert!(Spec::parse(&ys("[0.0, 0.0]")).is_err(), "hi = 0");
    assert!(Spec::parse(&ys("[0.2]")).is_err(), "one number");
    assert!(Spec::parse(&ys("[0.2, 0.3]")).is_ok());
}

/// **Boxes**: the search hands the loss only points inside the unit box, even with a step far
/// wider than the box and an optimum far outside it; and a unit point outside the box decodes
/// to the box's wall, never past it.
#[test]
fn no_point_outside_the_box_is_ever_evaluated_or_decoded() {
    let seen = Mutex::new((f64::INFINITY, f64::NEG_INFINITY, 0usize));
    let f = |x: &[f64]| {
        let mut s = seen.lock().unwrap();
        for &v in x {
            s.0 = s.0.min(v);
            s.1 = s.1.max(v);
        }
        s.2 += 1;
        // Optimum at (3, -2): both coordinates want past a wall.
        (x[0] - 3.0).powi(2) + (x[1] + 2.0).powi(2)
    };
    let b = minimize(f, &[0.5, 0.5], Settings { sigma0: 2.0, max_evals: 400, seed: 9, threads: 1, ..Settings::default() });
    let (lo, hi, n) = *seen.lock().unwrap();
    assert!(n > 50, "the search ran ({n} evaluations)");
    assert!(lo >= 0.0 && hi <= 1.0, "evaluated outside the unit box: [{lo}, {hi}]");
    assert!((b.x[0] - 1.0).abs() < 1e-6 && b.x[1].abs() < 1e-6, "the bounded optimum is the corner (1, 0): {:?}", b.x);

    let pr = problem(&heal_spec(""), base());
    let g = pr.genome_at(&[1.7, -0.4, 0.5]);
    let (top, bottom) = (g.genes[0].value, g.genes[1].value);
    assert!(top <= 20.0 && close(top, 20.0, 1e-12), "above the box decodes to its top wall: x{top}");
    assert!(bottom >= 0.05 && close(bottom, 0.05, 1e-12), "below the box decodes to its bottom wall: x{bottom}");
    let q = pr.params_at(&[1.7, -0.4, 0.5]).expect("validates");
    assert!(close(q.fauna.founders[A.index()].heal_cost.unwrap(), 0.1 * 20.0, 1e-12));
    assert!(close(q.fauna.founders[B.index()].heal_cost.unwrap(), 0.4 * 0.05, 1e-12));
}

/// **The solve on a known optimum**: two lineages' heal genes, each with its own half-wound
/// row, independent. A at 0.1 gives 0.05 against [0.2, 0.3], B at 0.4 gives 0.2 against
/// [0.02, 0.05]: both are met only by moving, and with a small stay the cheapest meeting
/// point is each range's edge nearest base: x4 for A (0.2) and x0.25 for B (0.05). The exact penalty's slope (weight 1 per unit `d`) beats the
/// stay's (2 · 0.01 · |ln m| <= 0.06 here) at the edge, so the rows are met, not left just
/// outside. A fixed seed gives the same answer twice.
#[test]
fn the_search_meets_two_independent_rows_at_their_nearest_edges_and_a_seed_fixes_it() {
    let pr = problem(&heal_spec("stay = 0.01"), base());
    let run = || minimize(|x| pr.loss_at(x, false, None), &pr.x_base(), Settings { sigma0: 0.25, max_evals: 1500, seed: 4, threads: 1, ..Settings::default() });
    let b = run();
    let e = pr.eval_at(&b.x, false, None).expect("evaluates");
    for r in &e.rows {
        assert!(r.d < 1e-3, "row {} on {:?} unmet: value {} d {} (loss {}, {} evals, {})", r.yardstick, r.species, r.value, r.d, b.f, b.evals, b.stop);
    }
    let g = pr.genome_at(&b.x);
    assert!(close(g.genes[0].value, 4.0, 5e-3), "A's heal gene x{} (x4 meant)", g.genes[0].value);
    assert!(close(g.genes[1].value, 0.25, 5e-3), "B's heal gene x{} (x0.25 meant)", g.genes[1].value);
    // The gut gene no row reads is held only by its stay pull (0.01 · (ln m)², a slope of
    // 3e-4 at x1.015 against the rows' 1): the search stops (`tol_x`) once the two kinks are
    // resolved and leaves it about 1 % off (x1.013 at this seed; web_solve's prune puts such a
    // gene back). Without the pull it would drift freely from sigma0 = 0.25 of the box; 3 %
    // tells the two apart.
    assert!(g.genes[2].value.ln().abs() < 0.03, "the gut gene no row reads stays near base: x{} ({}, {} evals)", g.genes[2].value, b.stop, b.evals);
    // The answer's loss is the hand-worked floor: both rows met, the stay of x4 and x1/4.
    let floor = 2.0 * 0.01 * 4f64.ln().powi(2);
    assert!(e.total >= floor - 1e-12 && e.total - floor < 1e-5, "loss {} vs floor {floor}", e.total);
    let again = run();
    assert_eq!(b.x, again.x, "a fixed seed fixes the answer");
    assert_eq!(b.f.to_bits(), again.f.to_bits());
}
