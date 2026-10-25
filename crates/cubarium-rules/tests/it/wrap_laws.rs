//! **Independent checks of the topology arithmetic** (WRAP-CORE test-author pass;
//! `design/wrap-both-ways-plan-2026-10-23.md` §1.2's laws). Every expectation here comes from
//! a brute-force reference over a small axis (enumerate the laps, enumerate the set of values a
//! span names), not from the folding the implementation does. Axes are 1..=16 long, so each
//! case is a handful of loops; proptest keeps its minimised failures in
//! `proptest-regressions/`.

use std::collections::BTreeSet;

use cubarium_rules::water::Grid;
use cubarium_rules::wrap::{NONE, Region, Span, Wrap, WrapM};
use proptest::prelude::*;

/// The shortest signed way from `from` to `to` on a period `n`, by enumerating the laps: of
/// every `to - from + k·n`, the one nearest zero, the positive one on a tie (exactly half).
fn brute_delta(from: i64, to: i64, n: i64) -> i64 {
    let base = to - from;
    let laps = base.abs() / n + 2;
    let mut best = base;
    for k in -laps..=laps {
        let c = base + k * n;
        if c.abs() < best.abs() || (c.abs() == best.abs() && c > best) {
            best = c;
        }
    }
    best
}

/// The values `lo ..= hi` name on a wrapping axis of length `n`.
fn wrapped_set(lo: i64, hi: i64, n: u32) -> BTreeSet<u32> {
    (lo..=hi).map(|v| v.rem_euclid(i64::from(n)) as u32).collect()
}

/// The values `lo ..= hi` name on a bounded axis of length `n`.
fn clipped_set(lo: i64, hi: i64, n: u32) -> BTreeSet<u32> {
    (lo..=hi).filter(|&v| (0..i64::from(n)).contains(&v)).map(|v| v as u32).collect()
}

fn span_set(s: Span) -> BTreeSet<u32> {
    (0..s.n).filter(|&v| s.contains(v)).collect()
}

/// Whether `set` is one interval of the axis: the whole axis, or (on a wrapping axis) exactly
/// one value whose predecessor round the seam is missing, or (bounded) contiguous.
fn is_one_interval(set: &BTreeSet<u32>, n: u32, wraps: bool) -> bool {
    if set.is_empty() {
        return false;
    }
    if set.len() == n as usize {
        return true;
    }
    if wraps {
        set.iter().filter(|&&v| !set.contains(&((v + n - 1) % n))).count() == 1
    } else {
        let (lo, hi) = (*set.first().unwrap(), *set.last().unwrap());
        (hi - lo + 1) as usize == set.len()
    }
}

/// A span's own invariants: canonical (`start < n`, `1 <= len <= n`, the whole axis at
/// `start = 0`, a bounded span never past `n`), `iter` visiting each value it contains once in
/// order from `start`, and `runs` the same values.
fn check_span_shape(s: Span) -> Result<(), TestCaseError> {
    prop_assert!(s.start < s.n && s.len >= 1 && s.len <= s.n, "not canonical: {s:?}");
    if s.len == s.n {
        prop_assert_eq!(s.start, 0, "the whole axis is start 0: {:?}", s);
    }
    if !s.wraps {
        prop_assert!(s.start + s.len <= s.n, "a bounded span past its end: {s:?}");
    }
    let visited: Vec<u32> = s.iter().collect();
    let distinct: BTreeSet<u32> = visited.iter().copied().collect();
    prop_assert_eq!(visited.len(), s.len as usize, "iter length against len: {:?}", s);
    prop_assert_eq!(distinct.len(), visited.len(), "iter visits a value twice: {:?} {:?}", s, visited);
    prop_assert_eq!(&distinct, &span_set(s), "iter and contains disagree: {:?}", s);
    prop_assert_eq!(visited[0], s.start);
    for pair in visited.windows(2) {
        prop_assert_eq!(pair[1], (pair[0] + 1) % s.n, "iter is not consecutive: {:?} {:?}", s, visited);
    }
    let runs: Vec<u32> = s.runs().into_iter().flatten().collect();
    prop_assert_eq!(runs, visited, "runs and iter disagree: {:?}", s);
    Ok(())
}

/// The span `lo ..= hi` makes on an axis, and the set it must hold.
fn make_span(lo: i64, len: i64, n: u32, wraps: bool) -> Option<(Span, BTreeSet<u32>)> {
    let hi = lo + len - 1;
    if wraps {
        Some((Span::wrapped(lo, hi, n), wrapped_set(lo, hi, n)))
    } else {
        Span::clipped(lo, hi, n).map(|s| (s, clipped_set(lo, hi, n)))
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    /// Shortest delta: the brute-force nearest lap, in `(-n/2, n/2]`, landing on the target,
    /// antisymmetric except at exactly half the period; the same in `z` on a torus.
    #[test]
    fn deltas_are_the_nearest_lap(w in 1u32..=16, d in 1u32..=16, a in -60i64..60, b in -60i64..60) {
        let t = Wrap::torus(w, d);
        for (n, delta, land) in [
            (i64::from(w), t.dx(a, b), i64::from(t.x(a + t.dx(a, b)))),
            (i64::from(d), t.dz(a, b), i64::from(t.z(a + t.dz(a, b)).unwrap())),
        ] {
            prop_assert_eq!(delta, brute_delta(a, b, n), "n {} from {} to {}", n, a, b);
            prop_assert!(-n < 2 * delta && 2 * delta <= n, "delta {} outside (-n/2, n/2], n {}", delta, n);
            prop_assert_eq!(land, b.rem_euclid(n), "from + delta misses the target");
        }
        let (fwd, back) = (t.dx(a, b), t.dx(b, a));
        if 2 * fwd.abs() != i64::from(w) {
            prop_assert_eq!(fwd, -back, "dx not antisymmetric, w {} a {} b {}", w, a, b);
        } else {
            prop_assert!(fwd > 0 && back > 0, "half the period is the positive delta both ways");
        }
    }

    /// Wrap is idempotent and canonical: `x` into `0..width` and unchanged by a second wrap;
    /// `step` is `col` of the sum; on a torus `z` likewise.
    #[test]
    fn wrapping_is_idempotent_and_steps_add(w in 1u32..=16, d in 1u32..=16, x in -60i64..60, z in -60i64..60,
                                            ddx in -40i64..40, ddz in -40i64..40) {
        let t = Wrap::torus(w, d);
        let wx = t.x(x);
        prop_assert_eq!(i64::from(wx), x.rem_euclid(i64::from(w)));
        prop_assert_eq!(t.x(i64::from(wx)), wx);
        let wz = t.z(z).unwrap();
        prop_assert_eq!(i64::from(wz), z.rem_euclid(i64::from(d)));
        prop_assert_eq!(t.z(i64::from(wz)), Some(wz));
        prop_assert_eq!(t.col(x, z), Some((wx, wz)));
        prop_assert_eq!(t.step(wx, wz, ddx, ddz), t.col(i64::from(wx) + ddx, i64::from(wz) + ddz));
    }

    /// The ring keeps its walls: `z` is the identity inside `0..depth` and `None` past either
    /// end, never wrapped; `dz` is `to - from` whatever the distance; a step past a wall is
    /// `None` while `x` still wraps.
    #[test]
    fn a_ring_never_wraps_z(w in 1u32..=16, d in 1u32..=16, x in -60i64..60, z in -60i64..60, a in -60i64..60, b in -60i64..60) {
        let r = Wrap::ring(w, d);
        let inside = (0..i64::from(d)).contains(&z);
        prop_assert_eq!(r.z(z), inside.then_some(z as u32));
        prop_assert_eq!(r.col(x, z), inside.then(|| (x.rem_euclid(i64::from(w)) as u32, z as u32)));
        prop_assert_eq!(r.dz(a, b), b - a);
        prop_assert_eq!(r.dx(a, b), brute_delta(a, b, i64::from(w)), "the ring's x is unchanged");
    }

    /// A span from `lo ..= hi` holds exactly the values the interval names, mod `n` on a
    /// wrapping axis and clipped on a bounded one; an interval as long as the axis or longer is
    /// the whole axis once (it never laps itself).
    #[test]
    fn spans_hold_exactly_their_interval(n in 1u32..=16, lo in -40i64..40, len in 1i64..50, wraps: bool) {
        let hi = lo + len - 1;
        if wraps {
            let s = Span::wrapped(lo, hi, n);
            prop_assert_eq!(span_set(s), wrapped_set(lo, hi, n));
            prop_assert!(s.wraps);
            if len < i64::from(n) {
                prop_assert_eq!(i64::from(s.start), lo.rem_euclid(i64::from(n)), "a part span starts at lo");
            }
            check_span_shape(s)?;
        } else {
            let want = clipped_set(lo, hi, n);
            match Span::clipped(lo, hi, n) {
                None => prop_assert!(want.is_empty(), "clipped lost {:?}", want),
                Some(s) => {
                    prop_assert_eq!(span_set(s), want);
                    prop_assert!(!s.wraps);
                    check_span_shape(s)?;
                }
            }
        }
    }

    /// The neighbourhood spans: `x_span` and a torus's `z_span` are `x - r ..= x + r` mod the
    /// axis, the whole axis once when `2r + 1 >= n`; a ring's `z_span` is that interval cut at
    /// the walls. `x_interval` and `z_interval` follow `wrapped` / `clipped`.
    #[test]
    fn neighbourhoods_wrap_or_clip_by_topology(w in 1u32..=16, d in 1u32..=16, c in 0u32..16, r in 0u32..20,
                                               lo in -40i64..40, len in 1i64..40) {
        let (t, ring) = (Wrap::torus(w, d), Wrap::ring(w, d));
        let (x, z) = (c % w, c % d);
        let (xi, zi, ri) = (i64::from(x), i64::from(z), i64::from(r));
        for s in [t.x_span(x, r), ring.x_span(x, r)] {
            prop_assert_eq!(span_set(s), wrapped_set(xi - ri, xi + ri, w));
            check_span_shape(s)?;
        }
        let tz = t.z_span(z, r);
        prop_assert_eq!(span_set(tz), wrapped_set(zi - ri, zi + ri, d));
        check_span_shape(tz)?;
        let rz = ring.z_span(z, r);
        prop_assert_eq!(span_set(rz), clipped_set(zi - ri, zi + ri, d));
        prop_assert!(!rz.wraps, "a ring's z span is bounded");
        check_span_shape(rz)?;

        let hi = lo + len - 1;
        prop_assert_eq!(span_set(t.x_interval(lo, hi)), wrapped_set(lo, hi, w));
        prop_assert_eq!(t.z_interval(lo, hi).map(span_set), Some(wrapped_set(lo, hi, d)));
        let want = clipped_set(lo, hi, d);
        prop_assert_eq!(ring.z_interval(lo, hi).map(span_set), (!want.is_empty()).then_some(want));
    }

    /// Overlap and union against the sets: `overlaps` is a shared value; `union` is `Some`
    /// exactly when the two sets together are one interval of the axis (across the seam on a
    /// wrapping axis, never on a bounded one), and then it holds exactly their values.
    #[test]
    fn union_and_overlap_follow_the_sets(n in 1u32..=16, wraps: bool, a0 in -20i64..20, al in 1i64..20,
                                         b0 in -20i64..20, bl in 1i64..20) {
        let (Some((a, sa)), Some((b, sb))) = (make_span(a0, al, n, wraps), make_span(b0, bl, n, wraps)) else {
            return Ok(());
        };
        let both: BTreeSet<u32> = sa.union(&sb).copied().collect();
        prop_assert_eq!(a.overlaps(b), !sa.is_disjoint(&sb), "overlaps {:?} {:?}", a, b);
        prop_assert_eq!(b.overlaps(a), a.overlaps(b));
        let u = a.union(b);
        prop_assert_eq!(u.is_some(), is_one_interval(&both, n, wraps), "union {:?} of {:?} and {:?} (sets {:?})", u, a, b, both);
        if let Some(u) = u {
            prop_assert_eq!(span_set(u), both);
            prop_assert_eq!(u.wraps, wraps);
            check_span_shape(u)?;
            prop_assert_eq!(b.union(a), Some(u), "union is not symmetric");
        }
    }

    /// A region iterates each column under it exactly once, the columns are its spans'
    /// product, `columns()` counts them, and `contains` / `overlaps` agree with the cells.
    #[test]
    fn regions_cover_each_column_once(w in 1u32..=12, d in 1u32..=12, wrap_z: bool,
                                      x0 in -20i64..20, xl in 1i64..16, z0 in -20i64..20, zl in 1i64..16,
                                      y0 in 0u32..4, yl in 0u32..4,
                                      p0 in -20i64..20, pl in 1i64..16, q0 in -20i64..20, ql in 1i64..16, v0 in 0u32..6) {
        let (Some((xs, sx)), Some((zs, sz))) = (make_span(x0, xl, w, true), make_span(z0, zl, d, wrap_z)) else {
            return Ok(());
        };
        let reg = Region { x: xs, y: (y0, y0 + yl), z: zs };
        let mut seen = Vec::new();
        reg.for_each_col(|x, z| seen.push((x, z)));
        let distinct: BTreeSet<(u32, u32)> = seen.iter().copied().collect();
        prop_assert_eq!(distinct.len(), seen.len(), "a column visited twice: {:?}", seen);
        let want: BTreeSet<(u32, u32)> = sx.iter().flat_map(|&x| sz.iter().map(move |&z| (x, z))).collect();
        prop_assert_eq!(&distinct, &want);
        prop_assert_eq!(reg.columns(), want.len());
        for x in 0..w {
            for z in 0..d {
                prop_assert_eq!(reg.holds_col(x, z), want.contains(&(x, z)));
                for y in 0..8 {
                    let inside = want.contains(&(x, z)) && (y0..=y0 + yl).contains(&y);
                    prop_assert_eq!(reg.contains(x, y, z), inside, "cell ({}, {}, {})", x, y, z);
                }
            }
        }
        if let (Some((ps, spx)), Some((qs, sqz))) = (make_span(p0, pl, w, true), make_span(q0, ql, d, wrap_z)) {
            let other = Region { x: ps, y: (v0, v0 + 1), z: qs };
            let share = !sx.is_disjoint(&spx) && !sz.is_disjoint(&sqz) && v0 <= y0 + yl && y0 <= v0 + 1;
            prop_assert_eq!(reg.overlaps(other), share, "{:?} against {:?}", reg, other);
        }
    }

    /// A column's four neighbours, `-x, +x, -z, +z`, by coordinates: `x` round the ring, `z`
    /// round the torus or `NONE` past a ring's wall; the water grid's table is the same one, and
    /// its `south` / `north` are the `-z` / `+z` entries.
    #[test]
    fn neighbours_are_the_four_face_columns(w in 1u32..=12, d in 1u32..=12, c in 0usize..144, wrap_z: bool) {
        let wr = Wrap { width: w, depth: d, wrap_z };
        let col = c % (w as usize * d as usize);
        let (x, z) = ((col % w as usize) as i64, (col / w as usize) as i64);
        let at = |x: i64, z: i64| -> usize {
            let x = x.rem_euclid(i64::from(w)) as usize;
            if wrap_z {
                z.rem_euclid(i64::from(d)) as usize * w as usize + x
            } else if (0..i64::from(d)).contains(&z) {
                z as usize * w as usize + x
            } else {
                NONE
            }
        };
        let want = [at(x - 1, z), at(x + 1, z), at(x, z - 1), at(x, z + 1)];
        prop_assert_eq!(wr.neighbours4(col), want);
        let grid = Grid { width: w as usize, depth: d as usize, height: 4, wrap_z };
        prop_assert_eq!(grid.neighbours(col), want);
        prop_assert_eq!(grid.south(col), want[2]);
        prop_assert_eq!(grid.north(col), want[3]);
    }

    /// Metres on a ring are the old `wrapped_delta` bit for bit (fauna/pose.rs on main
    /// `2c1f8513`, the x-only fold, `z` as it is), including a period of 0 and non-canonical
    /// inputs; the ring's `z` component is the plain difference.
    #[test]
    fn a_ring_metre_delta_is_the_old_x_only_delta(ring_m in prop_oneof![Just(0.0), 0.25f64..200.0], depth_m in 0.25f64..50.0,
                                                  fx in -500.0f64..500.0, fz in -80.0f64..80.0,
                                                  tx in -500.0f64..500.0, tz in -80.0f64..80.0) {
        fn old(from_x: f64, from_z: f64, to_x: f64, to_z: f64, ring_m: f64) -> (f64, f64) {
            let mut dx = to_x - from_x;
            if ring_m > 0.0 && ring_m.is_finite() {
                dx = dx.rem_euclid(ring_m);
                if dx > 0.5 * ring_m {
                    dx -= ring_m;
                }
            }
            (dx, to_z - from_z)
        }
        let m = WrapM::ring(ring_m, depth_m);
        let (dx, dz) = m.delta((fx, fz), (tx, tz));
        let (ox, oz) = old(fx, fz, tx, tz, ring_m);
        prop_assert_eq!(dx.to_bits(), ox.to_bits(), "dx {} against the old {}", dx, ox);
        prop_assert_eq!(dz.to_bits(), oz.to_bits(), "dz {} against the old {}", dz, oz);
        prop_assert_eq!(m.dist2((fx, fz), (tx, tz)).to_bits(), (ox * ox + oz * oz).to_bits());
    }

    /// Metres on a torus: each component the shortest way round its own period (no longer than
    /// half of it, landing on the target modulo the period), antisymmetric away from the half;
    /// `canon` puts a place into the first lap on both axes, and keeps a ring's `z` or refuses
    /// it off the ends.
    #[test]
    fn torus_metres_fold_both_axes(xm in 1.0f64..100.0, zm in 1.0f64..100.0,
                                   fx in -300.0f64..300.0, fz in -300.0f64..300.0,
                                   tx in -300.0f64..300.0, tz in -300.0f64..300.0) {
        let m = WrapM::torus(xm, zm);
        let (dx, dz) = m.delta((fx, fz), (tx, tz));
        for (d, p, from, to) in [(dx, xm, fx, tx), (dz, zm, fz, tz)] {
            prop_assert!(d.abs() <= 0.5 * p + 1e-9, "delta {} longer than half of {}", d, p);
            let miss = (from + d - to).rem_euclid(p);
            prop_assert!(miss.min(p - miss) < 1e-9, "from + delta misses by {} on {}", miss, p);
        }
        let (bx, bz) = m.delta((tx, tz), (fx, fz));
        if (dx.abs() - 0.5 * xm).abs() > 1e-6 && (dz.abs() - 0.5 * zm).abs() > 1e-6 {
            prop_assert!((dx + bx).abs() < 1e-9 && (dz + bz).abs() < 1e-9, "not antisymmetric");
        }
        let (cx, cz) = m.canon(fx, fz).unwrap();
        prop_assert!((0.0..xm).contains(&cx) && (0.0..zm).contains(&cz), "canon ({}, {})", cx, cz);
        prop_assert!(m.canon(f64::NAN, fz).is_none() && m.canon(fx, f64::INFINITY).is_none());

        let ring = WrapM::ring(xm, zm);
        match ring.canon(fx, fz) {
            Some((rx, rz)) => {
                prop_assert!((0.0..zm).contains(&fz), "a ring kept z {} off its ends", fz);
                prop_assert_eq!(rz, fz, "a ring's z is not moved");
                prop_assert!((0.0..xm).contains(&rx));
            }
            None => prop_assert!(!(0.0..zm).contains(&fz), "a ring refused z {} inside", fz),
        }
    }
}

/// A torus as shallow as the floor still gives every column four different neighbours, and the
/// seam rows' `-z` / `+z` are each other (hand-worked on a 3 × 4 torus).
#[test]
fn the_seam_rows_are_each_others_neighbours() {
    let t = Wrap::torus(3, 4);
    // Column (1, 0) is 1; its -z is (1, 3) = 10, its +z is (1, 1) = 4.
    assert_eq!(t.neighbours4(1), [0, 2, 10, 4]);
    // Column (2, 3) is 11; its +x is (0, 3) = 9, its +z across the seam is (2, 0) = 2.
    assert_eq!(t.neighbours4(11), [10, 9, 8, 2]);
    // The ring twin: the walls.
    let r = Wrap::ring(3, 4);
    assert_eq!(r.neighbours4(1), [0, 2, NONE, 4]);
    assert_eq!(r.neighbours4(11), [10, 9, 8, NONE]);
    // Hand-worked union across the seam on an axis of 8: {6, 7, 0} and {1, 2} touch end to
    // start, one span of 5 from 6; {6, 7} and {1} leave a gap at 0 one way and 2..=5 the other.
    let (a, b) = (Span::wrapped(6, 8, 8), Span::wrapped(1, 2, 8));
    assert_eq!(a.union(b), Some(Span { start: 6, len: 5, n: 8, wraps: true }));
    assert_eq!(Span::wrapped(6, 7, 8).union(Span::wrapped(1, 1, 8)), None);
    // Two spans that overlap at both ends make the whole axis, as start 0.
    assert_eq!(Span::wrapped(0, 5, 8).union(Span::wrapped(4, 9, 8)), Some(Span::whole(8, true)));
}
