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
use cubarium_voxel_flora::{Face, FloraView, Stand, WALL_CELL};

/// A margin under each cell's distance bound, metres, against rounding in the bound's own
/// arithmetic (a tolerance, not a knob): a cell is skipped only when every face middle in it
/// lies farther than the bound less this.
const BOUND_EPS_M: f64 = 1e-6;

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
    let mut cells: Vec<(f64, u32, u32)> = Vec::with_capacity(xs.len() * zs.len());
    for &(cx, bx) in &xs {
        for &(cz, bz) in &zs {
            let b = (bx * bx + bz * bz).sqrt() - BOUND_EPS_M;
            if !(b > reach) {
                cells.push((b, cx, cz));
            }
        }
    }
    cells.sort_unstable_by(|p, q| p.0.total_cmp(&q.0).then((p.1, p.2).cmp(&(q.1, q.2))));
    let mut found: Vec<(f64, Face)> = Vec::new();
    // The `n`th nearest found so far once there are `n` (`found` then holds just the `n`).
    let mut nth = f64::INFINITY;
    for (b, cx, cz) in cells {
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
pub(crate) fn stands_in_x_band(view: &VoxelView<'_>, stands: &[Stand], px: f64, reach: f64) -> [std::ops::Range<usize>; 2] {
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
pub(crate) fn x_sorted(stands: &[Stand]) -> bool {
    stands.windows(2).all(|p| p[0].site.x <= p[1].site.x)
}


/// A spatial picture used only while the controller stage reads its frozen roster.
/// The first live body lane closes it before applying decisions: held lures can change
/// without movement or a new tick. Outside the window every query returns the full roster.
/// No cache survives an edit, movement, birth or death between stages.
#[derive(Clone, Debug, Default)]
pub(crate) struct BodyWindow {
    open: bool,
    index: std::sync::OnceLock<BodyIndex>,
}

#[derive(Clone, Debug)]
struct BodyIndex {
    tick: u64,
    count: usize,
    wrap: cubarium_voxel::WrapM,
    x: BinAxis,
    z: BinAxis,
    poses: rustc_hash::FxHashMap<(i64, i64), Vec<usize>>,
    sites: rustc_hash::FxHashMap<(i64, i64), Vec<usize>>,
    lures: Vec<usize>,
}

/// One axis of [`BodyIndex`]'s bins (WRAP-FAUNA-JOIN): a wrapping axis tiles its period
/// exactly (no short seam bin) and folds every key and query onto it; a bounded axis (a
/// ring's `z`) clamps to its extent.
#[derive(Clone, Copy, Debug)]
struct BinAxis {
    period: f64,
    cell: f64,
    n: i64,
}

impl BinAxis {
    fn new(period: f64, extent: f64, cell: f64) -> BinAxis {
        if period > 0.0 && period.is_finite() {
            let n = (period / 2.0).floor().max(1.0) as i64;
            BinAxis { period, cell: period / n as f64, n }
        } else {
            BinAxis { period: 0.0, cell, n: (extent / cell).floor().max(0.0) as i64 + 1 }
        }
    }

    fn key(self, v: f64) -> i64 {
        if self.period > 0.0 {
            ((v.rem_euclid(self.period) / self.cell).floor() as i64).min(self.n - 1)
        } else {
            ((v / self.cell).floor() as i64).clamp(0, self.n - 1)
        }
    }

    /// The bins a query over `v - reach ..= v + reach` must read, each once: a bin of
    /// padding on both sides against rounding at a bin edge.
    fn span(self, v: f64, reach: f64) -> Vec<i64> {
        let c0 = (((v - reach) / self.cell).floor() as i64).saturating_sub(1);
        let c1 = (((v + reach) / self.cell).floor() as i64).saturating_add(1);
        if self.period > 0.0 {
            if c1.saturating_sub(c0) >= self.n - 1 { (0..self.n).collect() } else { (c0..=c1).map(|c| c.rem_euclid(self.n)).collect() }
        } else {
            (c0.clamp(0, self.n - 1)..=c1.clamp(0, self.n - 1)).collect()
        }
    }
}

impl BodyWindow {
    pub(crate) fn open(&mut self) { self.open = true; self.index.take(); }
    pub(crate) fn close(&mut self) { self.open = false; self.index.take(); }

    fn get(&self, fauna: &crate::live::See<'_>, view: &VoxelView<'_>) -> Option<&BodyIndex> {
        let wrap = view.config.wrap_m();
        if !self.open || !(wrap.x_m > 0.0) || !wrap.x_m.is_finite() { return None; }
        let ix = self.index.get_or_init(|| {
            // Cache shape only: exact tiling of each wrapping axis avoids a short seam bucket.
            let x = BinAxis::new(wrap.x_m, wrap.x_m, 0.0);
            let z = BinAxis::new(wrap.z_m, wrap.depth_m, x.cell);
            let mut poses = rustc_hash::FxHashMap::<_, Vec<usize>>::default();
            let mut sites = rustc_hash::FxHashMap::<_, Vec<usize>>::default();
            let mut lures = Vec::new();
            let v = view.config.voxel_m;
            let key = |px: f64, pz: f64| (x.key(px), z.key(pz));
            for (i, a) in fauna.animals.iter().enumerate() {
                poses.entry(key(a.pose.x, a.pose.z)).or_default().push(i);
                sites.entry(key((f64::from(a.site.x) + 0.5) * v, (f64::from(a.site.z) + 0.5) * v)).or_default().push(i);
                if a.state != crate::State::Asleep && a.attached.is_none() && a.founder_state.lure > 0.0 { lures.push(i); }
            }
            BodyIndex { tick: fauna.tick, count: fauna.animals.len(), wrap, x, z, poses, sites, lures }
        });
        (ix.tick == fauna.tick && ix.count == fauna.animals.len() && ix.wrap == wrap).then_some(ix)
    }
}

/// Conservative local body rows, in the original roster order, once each. A site query
/// includes attached bodies too: the grazer's old crowd scan counted them. The bins wrap
/// through [`cubarium_voxel::WrapM`]: `x` on every world, `z` too on a torus.
pub(crate) fn body_candidates(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, x: f64, z: f64, reach: f64, sites: bool) -> Vec<usize> {
    let fauna = fauna.see();
    let all = || (0..fauna.animals.len()).collect();
    if !(reach >= 0.0) || !reach.is_finite() || !x.is_finite() || !z.is_finite() { return all(); }
    let Some(ix) = fauna.near_bodies.get(&fauna, view) else { return all() };
    let bins = if sites { &ix.sites } else { &ix.poses };
    let (cols, rows_z) = (ix.x.span(x, reach), ix.z.span(z, reach));
    let mut rows = Vec::new();
    for &r in &rows_z { for &c in &cols {
        if let Some(bucket) = bins.get(&(c, r)) { rows.extend_from_slice(bucket); }
    } }
    rows.sort_unstable();
    rows
}

pub(crate) fn lure_candidates(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>) -> Vec<usize> {
    let fauna = fauna.see();
    match fauna.near_bodies.get(&fauna, view) {
        Some(ix) => ix.lures.clone(),
        None => (0..fauna.animals.len()).collect(),
    }
}


/// The grazer's other lineage mates near the square it scores, in roster order.
/// One extra column protects the broad phase against rounding at the square's edge.
pub(crate) fn graze_mates(fauna: &(impl crate::live::AsSee + ?Sized), view: &VoxelView<'_>, a: &crate::Animal, reach: f64) -> Vec<cubarium_voxel_flora::Site> {
    let fauna = fauna.see();
    let v = view.config.voxel_m;
    let reach = (reach / v).ceil() * v + v;
    let centre = ((f64::from(a.site.x) + 0.5) * v, (f64::from(a.site.z) + 0.5) * v);
    let wrap = view.config.wrap_m();
    let local = |b: &&crate::Animal| {
        let (dx, dz) = wrap.delta(centre, ((f64::from(b.site.x) + 0.5) * v, (f64::from(b.site.z) + 0.5) * v));
        b.id != a.id && b.founder == a.founder && dx.abs() <= reach && dz.abs() <= reach
    };
    let rows = body_candidates(&fauna, view, centre.0, centre.1, reach, true);
    let got: Vec<_> = rows.into_iter().map(|i| &fauna.animals[i]).filter(local).map(|b| b.site).collect();
    #[cfg(feature = "profile")]
    if cubarium_voxel::profile::oracle::on() {
        let scan: Vec<_> = fauna.animals.iter().filter(local).map(|b| b.site).collect();
        cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::GrazeMates, scan == got);
    }
    got
}
