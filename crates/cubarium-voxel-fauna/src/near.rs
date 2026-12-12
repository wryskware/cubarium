//! **FAUNA-GROW: queries within a radius that read only what lies near**, in place of scans
//! whose cost grew with the world's plants (`design` none; the aged cs-wet world, minute 122:
//! a vine nest search 120 µs a call over a band of every x column in reach, a larva layer's
//! vaulttree search 95 µs a call over every stand; 3 and 3 µs on the young wide world).
//!
//! Each returns exactly what the scan it replaced returned — the same faces or stands, read
//! with the same distance arithmetic and filtered by the same tests, in the same order — and
//! keeps that scan beside it as its oracle: with [`cubarium_voxel::profile::oracle`] on, every
//! call runs both and books whether they agreed.

use cubarium_voxel::{Config, VoxelView};
use cubarium_voxel_flora::{Face, FloraView, StandView, WALL_CELL};

/// A margin under each cell's distance bound, metres, against rounding in the bound's own
/// arithmetic (a tolerance, not a knob): a cell is skipped only when every face middle in it
/// lies farther than the bound less this.
const BOUND_EPS_M: f64 = 1e-6;

/// A nearest-first heap entry. Building the heap is linear; a nest query usually
/// reads just a few nearby cells rather than sorting every cell in its wide radius.
struct WallCell(f64, u32, u32);

impl PartialEq for WallCell {
    fn eq(&self, other: &Self) -> bool { self.cmp(other).is_eq() }
}
impl Eq for WallCell {}
impl PartialOrd for WallCell {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(other)) }
}
impl Ord for WallCell {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.0.total_cmp(&self.0).then((other.1, other.2).cmp(&(self.1, self.2)))
    }
}

/// The order a vine nest search ranks faces in: distance, then face.
fn by_distance(p: &(f64, Face), q: &(f64, Face)) -> std::cmp::Ordering {
    p.0.total_cmp(&q.0).then(p.1.cmp(&q.1))
}

/// Whether a face's middle row lies outside the band `lo..=hi` (metres), as the nest search
/// refuses it.
fn off_band(f: Face, v: f64, lo: f64, hi: f64) -> bool {
    let y = (f64::from(f.y) + 0.5) * v;
    y < lo || y > hi
}

/// Face `f`'s distance across the plane from `(px, pz)`, metres (`x` wraps, and `z` on a
/// torus: `wrap`).
fn plane_distance(f: Face, v: f64, px: f64, pz: f64, wrap: cubarium_voxel::WrapM) -> f64 {
    wrap.dist2((px, pz), ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v)).sqrt()
}

/// **WRAP-FAUNA: the least distance along one axis from `p` to the middle of any column of
/// wall cell `k`** (its columns `k · WALL_CELL ..` up to the edge of the map, `n` columns, so
/// the seam's cell may be partial), metres: round the axis where `period` (metres) wraps it,
/// straight across where it is 0. An axis under three cells across bounds nothing when it
/// wraps (an arc of a cell is then no longer shorter than half of it).
fn cell_bound(k: u32, n: u32, cells: u32, v: f64, p: f64, period: f64) -> f64 {
    if period > 0.0 && cells < 3 {
        return 0.0;
    }
    let (a, b) = (k * WALL_CELL, ((k + 1) * WALL_CELL).min(n) - 1);
    let mid = (0.5 * f64::from(a + b) + 0.5) * v;
    let half = 0.5 * f64::from(b - a) * v;
    let d = if period > 0.0 { cubarium_voxel::WrapM::ring(period, 0.0).delta((p, 0.0), (mid, 0.0)).0 } else { p - mid };
    (d.abs() - half).max(0.0)
}

/// The `n` nearest of `found` by [`by_distance`], nearest first.
fn nearest_n(mut found: Vec<(f64, Face)>, n: usize) -> Vec<(f64, Face)> {
    if found.len() > n {
        found.select_nth_unstable_by(n, by_distance);
        found.truncate(n);
    }
    found.sort_unstable_by(by_distance);
    found
}

/// **The nearest covered wall faces of a vine nest search**: the covered wall faces (not
/// undersides) whose middle row lies in `lo..=hi` metres and whose middle lies within `reach`
/// metres of `(px, pz)` across the plane (`x` wraps), the `n` nearest by distance then face,
/// nearest first — [`nearest_wall_faces_scan`]'s list, read cell by cell outward
/// ([`cubarium_voxel_flora::Cover::wall_covered_in_cell`]) until no unread cell can hold a face
/// nearer than the `n`th found.
#[allow(clippy::too_many_arguments)]
pub(crate) fn nearest_wall_faces(c: &Config, fv: &FloraView<'_>, px: f64, pz: f64, lo: f64, hi: f64, reach: f64, n: usize) -> Vec<(f64, Face)> {
    if n == 0 {
        return Vec::new();
    }
    let got = nearest_wall_faces_cells(c, fv, px, pz, lo, hi, reach, n);
    #[cfg(feature = "profile")]
    if cubarium_voxel::profile::oracle::on() {
        let scan = nearest_wall_faces_scan(c, fv, px, pz, lo, hi, reach, n);
        cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::NestNear, scan == got);
    }
    got
}

#[allow(clippy::too_many_arguments)]
fn nearest_wall_faces_cells(c: &Config, fv: &FloraView<'_>, px: f64, pz: f64, lo: f64, hi: f64, reach: f64, n: usize) -> Vec<(f64, Face)> {
    let v = c.voxel_m;
    let wrap = c.wrap_m();
    let (cells_x, cells_z) = (c.width.div_ceil(WALL_CELL), c.depth.div_ceil(WALL_CELL));
    // Per cell along an axis: the least distance from the point to the middle of any column
    // in it, metres ([`cell_bound`]): round the ring in `x`, and in `z` on a torus.
    let bound_x = |k: u32| cell_bound(k, c.width, cells_x, v, px, wrap.x_m);
    let bound_z = |k: u32| cell_bound(k, c.depth, cells_z, v, pz, wrap.z_m);
    let xs: Vec<(u32, f64)> = (0..cells_x).map(|k| (k, bound_x(k))).filter(|&(_, b)| !(b - BOUND_EPS_M > reach)).collect();
    let zs: Vec<(u32, f64)> = (0..cells_z).map(|k| (k, bound_z(k))).filter(|&(_, b)| !(b - BOUND_EPS_M > reach)).collect();
    let mut cells = Vec::with_capacity(xs.len() * zs.len());
    for &(cx, bx) in &xs {
        for &(cz, bz) in &zs {
            let b = (bx * bx + bz * bz).sqrt() - BOUND_EPS_M;
            if !(b > reach) {
                cells.push(WallCell(b, cx, cz));
            }
        }
    }
    let mut cells = std::collections::BinaryHeap::from(cells);
    let mut found: Vec<(f64, Face)> = Vec::new();
    // The `n`th nearest found so far once there are `n` (`found` then holds just the `n`).
    let mut nth = f64::INFINITY;
    while let Some(WallCell(b, cx, cz)) = cells.pop() {
        if found.len() >= n && b > nth {
            break;
        }
        let before = found.len();
        for cf in fv.cover.wall_covered_in_cell(cx, cz) {
            let f = cf.face;
            if off_band(f, v, lo, hi) {
                continue;
            }
            let d = plane_distance(f, v, px, pz, wrap);
            if d <= reach {
                found.push((d, f));
            }
        }
        if found.len() > before && found.len() >= n {
            if found.len() > n {
                found.select_nth_unstable_by(n, by_distance);
                found.truncate(n);
            }
            nth = found.iter().map(|p| p.0).fold(f64::NEG_INFINITY, f64::max);
        }
    }
    nearest_n(found, n)
}

/// [`nearest_wall_faces`] by the scan it replaced: every covered wall face in the x columns
/// within `reach` and a voxel, filtered and ranked the same. Its oracle (and the tests').
#[allow(clippy::too_many_arguments)]
#[allow(dead_code)] // the oracle under the profile feature; tests may call it
pub(crate) fn nearest_wall_faces_scan(c: &Config, fv: &FloraView<'_>, px: f64, pz: f64, lo: f64, hi: f64, reach: f64, n: usize) -> Vec<(f64, Face)> {
    let v = c.voxel_m;
    let ring = c.wrap_m();
    let wrap = c.wrap_m();
    let found: Vec<(f64, Face)> = fv
        .cover
        .wall_faces_in_columns(move |x| {
            let (dx, _) = crate::pose::wrapped_delta(px, pz, (f64::from(x) + 0.5) * v, pz, ring);
            // A conservative broad phase: keep a voxel of padding at the boundary,
            // then use the original distance calculation and cutoff below.
            dx.abs() <= reach + v
        })
        .filter_map(|f| {
            if off_band(f, v, lo, hi) {
                return None;
            }
            let d = plane_distance(f, v, px, pz, wrap);
            (d <= reach).then_some((d, f))
        })
        .collect();
    nearest_n(found, n)
}

/// **The stands of `view.stands` whose column lies within `reach` metres of `px` across `x`**
/// (wrapped), and a margin: index ranges into the stands, ascending, which together hold every
/// stand any test of distance `reach` or less across the plane from `(px, ·)` can accept, read
/// off the stands' sort by site (`x` first; the flora view keeps them sorted by
/// `(site, place)`) by binary search instead of a scan of them all. Every stand when the band
/// spans the map.
pub(crate) fn stands_in_x_band(view: &VoxelView<'_>, stands: StandView<'_>, px: f64, reach: f64) -> [std::ops::Range<usize>; 2] {
    let all = [0..stands.len(), 0..0];
    let c = view.config;
    let (v, w) = (c.voxel_m, i64::from(c.width));
    if !(v > 0.0) || !(reach >= 0.0) || !reach.is_finite() || !px.is_finite() || w == 0 {
        return all;
    }
    // Two columns of margin each side: a stand outside lies more than `reach` and a voxel
    // and a half off across `x`, so farther than `reach` across the plane.
    let a = ((px - reach) / v).floor() as i64 - 2;
    let b = ((px + reach) / v).floor() as i64 + 2;
    if b - a + 1 >= w {
        return all;
    }
    let (lo, hi) = (a.rem_euclid(w) as u32, b.rem_euclid(w) as u32);
    let first = |x: u32| stands.partition_point(|s| s.site.x < x);
    if lo <= hi {
        [first(lo)..first(hi + 1), 0..0]
    } else {
        // Wrapped: the low columns come first in the stands' order, then the high ones.
        [0..first(hi + 1), first(lo)..stands.len()]
    }
}

/// Whether `stands` are in site order, `x` first, as [`stands_in_x_band`] needs (the flora
/// view keeps them sorted by `(site, place)`).
pub(crate) fn x_sorted(stands: StandView<'_>) -> bool {
    stands.iter().is_sorted_by_key(|s| s.site.x)
}
