//! REVIEW-SIM-FIX-TESTS (fix 2), mounted in `body_bins` to read the table lengths. The law,
//! from the module's contract and the package brief: a query returns every binned point within
//! its reach by the wrapped distance (a superset the caller filters), ascending and each once,
//! for any positive bin size and reach (1e-9 included, and more than the world), on a torus
//! and a ring, a world of one cell, with no point, one point and many in one bin; and the
//! counting sort's tables stay bounded whatever the bin size: at most the larger of 2^16 bins
//! and four per point (the brief's stated bound), never 2^32.
use super::*;
use cubarium_voxel::WrapM;

fn stream(seed: u64) -> impl FnMut() -> f64 {
    let mut s = seed;
    move || {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (s >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The wrapped distance, restated: `x` always wraps; `z` wraps on a torus only.
fn dist(ring: WrapM, a: (f64, f64), b: (f64, f64)) -> f64 {
    let wrap = |d: f64, p: f64| {
        let d = d.rem_euclid(p);
        d.min(p - d)
    };
    let dx = wrap(a.0 - b.0, ring.x_m);
    let dz = if ring.z_m > 0.0 { wrap(a.1 - b.1, ring.z_m) } else { (a.1 - b.1).abs() };
    (dx * dx + dz * dz).sqrt()
}

/// Every point within `reach` of `q` is returned; the result is ascending, unique, and only
/// holds binned indices.
fn check(bins: &BodyBins, ring: WrapM, points: &[(u32, f64, f64)], q: (f64, f64), reach: f64, what: &str) {
    let mut out = vec![u32::MAX];
    bins.around(q.0, q.1, reach, &mut out);
    assert!(out.windows(2).all(|w| w[0] < w[1]), "{what}: ascending, each once: {out:?}");
    for k in &out {
        assert!(points.iter().any(|p| p.0 == *k), "{what}: {k} was never binned");
    }
    for &(k, x, z) in points {
        if dist(ring, q, (x, z)) <= reach {
            assert!(out.binary_search(&k).is_ok(), "{what}: point {k} at ({x}, {z}) is {} m from {q:?}, within {reach}", dist(ring, q, (x, z)));
        }
    }
}

fn bins_held(bins: &BodyBins) -> usize {
    bins.start.len() - 1
}

/// **Any positive bin size, bounded tables, every point found**: worlds of 64 m (the brief's
/// case), a thin ring, and one cell (0.125 m square); bin sizes from 1e-9 m to twice the world;
/// no point, one point, 60 points inside one micrometre (many in one bin at any bin size), and
/// 400 spread points. Each query is at a point's own place and at random places, with reaches
/// of 1e-9, the bin size, 1 cm, a metre and three times the world.
#[test]
fn any_positive_bin_size_bins_in_bounded_tables_and_finds_every_point_in_reach() {
    let worlds = [
        ("64 m torus", WrapM::torus(64.0, 64.0)),
        ("64 m ring", WrapM::ring(64.0, 64.0)),
        ("thin ring", WrapM::ring(64.0, 0.125)),
        ("one cell torus", WrapM::torus(0.125, 0.125)),
        ("one cell ring", WrapM::ring(0.125, 0.125)),
    ];
    let mut r = stream(17);
    for (name, ring) in worlds {
        let depth = if ring.z_m > 0.0 { ring.z_m } else { ring.depth_m };
        let spread: Vec<(u32, f64, f64)> = (0..400u32).map(|k| (k * 3 + 1, r() * ring.x_m, r() * depth * 0.999)).collect();
        let (cx, cz) = (ring.x_m * 0.37, depth * 0.41);
        let clump: Vec<(u32, f64, f64)> = (0..60u32).map(|k| (k, cx + r() * 1e-6, cz + r() * 1e-6)).collect();
        let sets: [(&str, Vec<(u32, f64, f64)>); 4] = [("none", vec![]), ("one", vec![(7, cx, cz)]), ("clump", clump), ("spread", spread)];
        for (set, points) in &sets {
            for bin_m in [1e-9, 1e-6, 5e-4, 0.01, 0.3, ring.x_m * 2.0] {
                let what = format!("{name}, {set}, bin {bin_m}");
                let bins = BodyBins::build(ring, bin_m, points.iter().copied());
                assert_eq!(bins.len(), points.len(), "{what}: every point binned once");
                let cap = (1usize << 16).max(4 * points.len());
                assert!(bins_held(&bins) <= cap, "{what}: {} bins over the bound {cap}", bins_held(&bins));
                assert!(bins_held(&bins) >= 1, "{what}: at least one bin");
                for reach in [1e-9, bin_m, 0.01, 1.0, ring.x_m * 3.0] {
                    for &(k, x, z) in points.iter().take(40) {
                        check(&bins, ring, points, (x, z), reach, &format!("{what}, reach {reach}, at point {k}"));
                    }
                    for i in 0..20 {
                        let q = (r() * ring.x_m, r() * depth * 0.999);
                        check(&bins, ring, points, q, reach, &format!("{what}, reach {reach}, query {i}"));
                    }
                }
                // A reach over the world reads every point.
                let mut all = Vec::new();
                bins.around(cx, cz, ring.x_m.max(depth) * 3.0, &mut all);
                assert_eq!(all.len(), points.len(), "{what}: a reach over the world reads every point");
            }
        }
    }
}

/// **The bound is the larger of 2^16 and four per point**: with more points than 2^14 the
/// tables may grow past 2^16 bins but stay within four per point; a tiny bin on a 64 m torus
/// with 20 000 points (bins asked: 2^32) stays within 80 000 and still finds the neighbours.
#[test]
fn many_points_raise_the_bound_to_four_per_point_and_no_further() {
    let ring = WrapM::torus(64.0, 64.0);
    let mut r = stream(5);
    let points: Vec<(u32, f64, f64)> = (0..20_000u32).map(|k| (k, r() * 64.0, r() * 64.0)).collect();
    let bins = BodyBins::build(ring, 1e-9, points.iter().copied());
    assert!(bins_held(&bins) <= 80_000, "{} bins for 20 000 points", bins_held(&bins));
    for i in 0..50 {
        let q = (r() * 64.0, r() * 64.0);
        check(&bins, ring, &points, q, 0.3, &format!("query {i}"));
    }
}
