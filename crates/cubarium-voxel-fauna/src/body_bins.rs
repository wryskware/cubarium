//! **SIM-SMALL: bodies binned on the plane, for the queries that scanned every body per
//! item** (the dormant egg bank's footfall, a hatchling's host). A query hands back the body
//! indices of the bins within its reach in ascending order, each once: a superset of every
//! body within the reach, which the caller filters by exactly the tests and the distance
//! arithmetic of the scan it replaced, in the scan's order — so it finds what the scan found.
//!
//! The bins are uniform on each axis (the axis divided into whole bins no narrower than the
//! asked size, so the period is a whole number of bins): a body within `reach` round a wrapped
//! axis lies in a bin of `floor((q ± reach) / bin)` taken round the axis, read with a margin of
//! a millionth of a bin against rounding. A ring's `z` is clamped into its end bins, and so is
//! the query's interval, which only brings a body outside the ring nearer in bins than it is in
//! metres. Exact: no knob.

use cubarium_voxel::{Wrap, WrapM};

/// A margin on a query's interval, bins, against rounding in the bin arithmetic (a tolerance,
/// not a knob).
const BIN_EPS: f64 = 1e-6;

/// The bins kept whatever the point count (a bound on the counting sort's tables, not a knob):
/// a 64 m world binned at 0.25 m.
const MAX_BINS: u32 = 1 << 16;

/// Body indices binned by `(x, z)`, as a counting sort: bin `b` holds `items[start[b]..start[b + 1]]`.
#[derive(Clone, Debug, Default)]
pub(crate) struct BodyBins {
    nx: u32,
    nz: u32,
    wrap_z: bool,
    bx: f64,
    bz: f64,
    x_m: f64,
    depth_m: f64,
    start: Vec<u32>,
    items: Vec<u32>,
}

impl BodyBins {
    /// Bin `points` (`(body index, x, z)`) of the world `ring` (`x` wraps; `z` wraps where
    /// `ring.z_m` is positive, else is the ring's `0..depth_m`) on bins at least `bin_m` on a
    /// side. A bin size, or an extent, that is not a positive finite number gives one bin on
    /// that axis (every query then reads every point along it).
    pub(crate) fn build(ring: WrapM, bin_m: f64, points: impl Iterator<Item = (u32, f64, f64)>) -> BodyBins {
        let x_m = ring.x_m;
        let wrap_z = ring.z_m > 0.0;
        let depth_m = if wrap_z { ring.z_m } else { ring.depth_m };
        let bin = if bin_m.is_finite() && bin_m > 0.0 { bin_m } else { f64::INFINITY };
        let count = |extent: f64| -> u32 {
            if !(extent > 0.0 && extent.is_finite()) || !bin.is_finite() {
                1
            } else {
                ((extent / bin).floor() as u32).clamp(1, 1 << 16)
            }
        };
        let points: Vec<(u32, f64, f64)> = points.collect();
        let (nx, nz) = Self::bounded(count(x_m), count(depth_m), points.len());
        let mut bins = BodyBins {
            nx,
            nz,
            wrap_z,
            bx: if nx > 1 { x_m / f64::from(nx) } else { f64::INFINITY },
            bz: if nz > 1 { depth_m / f64::from(nz) } else { f64::INFINITY },
            x_m,
            depth_m,
            start: Vec::new(),
            items: Vec::new(),
        };
        let keyed: Vec<(u32, u32)> = points.into_iter().map(|(k, x, z)| (bins.bin_of(x, z), k)).collect();
        let n = (nx * nz) as usize;
        let mut start = vec![0u32; n + 1];
        for &(b, _) in &keyed {
            start[b as usize + 1] += 1;
        }
        for b in 0..n {
            start[b + 1] += start[b];
        }
        let mut fill = start.clone();
        let mut items = vec![0u32; keyed.len()];
        for &(b, k) in &keyed {
            items[fill[b as usize] as usize] = k;
            fill[b as usize] += 1;
        }
        bins.start = start;
        bins.items = items;
        bins
    }

    /// REVIEW-SIM-FIX: the bins per axis, both scaled down together (never below one) when
    /// there are more in all than [`MAX_BINS`] and four per point: a reach knob dragged near
    /// zero would otherwise ask for up to 2^32 bins (an overflow, or gigabytes). Coarser bins
    /// lose no result: a query hands back every point of the bins its interval meets, a
    /// superset the caller filters exactly; more bins than points are nearly all empty.
    fn bounded(nx: u32, nz: u32, points: usize) -> (u32, u32) {
        let cap = (MAX_BINS as u64).max(4 * points as u64);
        let all = u64::from(nx) * u64::from(nz);
        if all <= cap {
            return (nx, nz);
        }
        let f = (cap as f64 / all as f64).sqrt();
        let scale = |n: u32| ((f64::from(n) * f).floor() as u32).max(1);
        (scale(nx), scale(nz))
    }

    fn axis(v: f64, period: f64, wraps: bool, width: f64, n: u32) -> u32 {
        if n == 1 {
            return 0;
        }
        let v = if wraps { v.rem_euclid(period) } else { v };
        let i = (v / width).floor();
        // NaN reads as bin 0; the caller's distance test refuses it as the scan did.
        if i.is_nan() { 0 } else { (i.max(0.0) as u64).min(u64::from(n - 1)) as u32 }
    }

    fn bin_of(&self, x: f64, z: f64) -> u32 {
        let ix = Self::axis(x, self.x_m, true, self.bx, self.nx);
        let iz = Self::axis(z, self.depth_m, self.wrap_z, self.bz, self.nz);
        iz * self.nx + ix
    }

    /// The indices binned within `reach` metres of `(x, z)`, ascending and each once, into
    /// `out` (cleared first). A reach that is not a finite number reads every bin.
    pub(crate) fn around(&self, x: f64, z: f64, reach: f64, out: &mut Vec<u32>) {
        out.clear();
        // The bins `lo..=hi` (unwrapped) the interval `q ± reach` meets; the whole axis when it
        // is one bin, the reach or the query is not a number, or the interval is as long.
        let interval = |q: f64, period: f64, wraps: bool, width: f64, n: u32| -> (i64, i64) {
            let whole = (0, i64::from(n) - 1);
            if n == 1 || !reach.is_finite() || !q.is_finite() {
                return whole;
            }
            let q = if wraps { q.rem_euclid(period) } else { q };
            let r = reach.max(0.0);
            let lo = ((q - r) / width - BIN_EPS).floor();
            let hi = ((q + r) / width + BIN_EPS).floor();
            if hi - lo + 1.0 >= f64::from(n) {
                return whole;
            }
            if wraps { (lo as i64, hi as i64) } else { ((lo as i64).clamp(whole.0, whole.1), (hi as i64).clamp(whole.0, whole.1)) }
        };
        let (x0, x1) = interval(x, self.x_m, true, self.bx, self.nx);
        let (z0, z1) = interval(z, self.depth_m, self.wrap_z, self.bz, self.nz);
        let wrap = Wrap { width: self.nx, depth: self.nz, wrap_z: self.wrap_z };
        let rows = wrap.z_interval(z0, z1).expect("an interval clamped into the axis meets it");
        for ix in wrap.x_interval(x0, x1).iter() {
            for iz in rows.iter() {
                let bin = (iz * self.nx + ix) as usize;
                out.extend_from_slice(&self.items[self.start[bin] as usize..self.start[bin + 1] as usize]);
            }
        }
        out.sort_unstable();
    }

    /// How many indices are binned.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_voxel::Config;

    fn config(width: u32, depth: u32, torus: bool) -> Config {
        let mut c = Config { width, depth, height: 8, voxel_m: 0.125, ..Config::default() };
        if torus {
            c.topology = cubarium_voxel::Topology::Torus;
        }
        c
    }

    /// A small deterministic stream on [0, 1).
    fn stream(seed: u64) -> impl FnMut() -> f64 {
        let mut s = seed;
        move || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// Every point within the reach by the wrapped distance is among a query's indices, each
    /// once and ascending: on a ring and a torus, across both seams, with points a little
    /// outside a ring's z extent, a reach over the bin size and under it, and one wider than
    /// the world.
    #[test]
    fn a_query_holds_every_body_within_its_reach_once_and_in_order() {
        for torus in [false, true] {
            let c = config(160, 96, torus);
            let ring = c.wrap_m();
            let (x_m, depth_m) = (f64::from(c.width) * c.voxel_m, f64::from(c.depth) * c.voxel_m);
            let mut r = stream(if torus { 7 } else { 3 });
            let points: Vec<(u32, f64, f64)> =
                (0..400).map(|k| (k, r() * x_m * 1.2 - 0.1 * x_m, r() * depth_m * 1.1 - 0.05 * depth_m)).collect();
            for bin_m in [0.5, 2.0, 3.3] {
                let bins = BodyBins::build(c.wrap_m(), bin_m, points.iter().copied());
                assert_eq!(bins.len(), points.len());
                let mut out = Vec::new();
                for reach in [0.4, 2.0, 2.7, 50.0] {
                    for _ in 0..60 {
                        let (qx, qz) = (r() * x_m, r() * depth_m);
                        bins.around(qx, qz, reach, &mut out);
                        assert!(out.windows(2).all(|w| w[0] < w[1]), "ascending, each once");
                        for &(k, x, z) in &points {
                            let (dx, dz) = ring.delta((qx, qz), (x, z));
                            if (dx * dx + dz * dz).sqrt() <= reach {
                                assert!(out.binary_search(&k).is_ok(), "point {k} within {reach} m missed (bin {bin_m}, torus {torus})");
                            }
                        }
                    }
                }
            }
        }
    }

    /// REVIEW-SIM-FIX: a reach knob dragged near zero (half a millimetre on a 64 m torus asks
    /// for 2^16 bins an axis, 2^32 in all) bins in bounded tables and still finds every point
    /// within its reach.
    #[test]
    fn a_reach_near_zero_bins_in_bounded_tables_and_finds_every_point() {
        let c = config(512, 512, true);
        let ring = c.wrap_m();
        let points: Vec<(u32, f64, f64)> = vec![(0, 1.0, 1.0), (1, 1.0002, 1.0), (2, 63.9, 63.9), (3, 32.0, 0.0001)];
        for bin_m in [0.0005, 1e-9, f64::MIN_POSITIVE] {
            let bins = BodyBins::build(ring, bin_m, points.iter().copied());
            assert_eq!(bins.len(), points.len());
            assert!(bins.start.len() <= (1 << 20) + 1, "bin {bin_m}: {} bins", bins.start.len() - 1);
            let mut out = Vec::new();
            for &(k, x, z) in &points {
                for reach in [bin_m, 0.0005, 0.01] {
                    bins.around(x, z, reach, &mut out);
                    assert!(out.binary_search(&k).is_ok(), "point {k} not found from itself (bin {bin_m}, reach {reach})");
                    for &(j, xj, zj) in &points {
                        let (dx, dz) = ring.delta((x, z), (xj, zj));
                        if (dx * dx + dz * dz).sqrt() <= reach {
                            assert!(out.binary_search(&j).is_ok(), "point {j} within {reach} m of {k} missed");
                        }
                    }
                }
            }
        }
    }

    /// A query reads only the bins near it: on a 20 m by 12 m ring with 2 m bins, a 2 m
    /// reach reads 5 × 5 of the 60 bins, so a spread of points is mostly left out.
    #[test]
    fn a_query_reads_only_the_bins_near_it() {
        let c = config(160, 96, false);
        let points: Vec<(u32, f64, f64)> = (0..600).map(|k| (k, f64::from(k % 40) * 0.5, f64::from(k / 40) * 0.8)).collect();
        let bins = BodyBins::build(c.wrap_m(), 2.0, points.iter().copied());
        let mut out = Vec::new();
        bins.around(10.0, 6.0, 2.0, &mut out);
        // x: 10 bins of 2 m, ±2 bins of the query's; z: 6 bins of 2 m, ±2: a 10 m × 10 m box.
        assert!(!out.is_empty() && out.len() <= points.len() * 25 / 60 + 40, "{} of {}", out.len(), points.len());
        for &k in &out {
            let (_, x, z) = points[k as usize];
            assert!((x - 10.0).abs() <= 6.0 && (z - 6.0).abs() <= 6.0, "point {k} at ({x}, {z}) from a far bin");
        }
    }
}

#[cfg(test)]
#[path = "body_bins_indep_tests.rs"]
mod body_bins_indep_tests;
