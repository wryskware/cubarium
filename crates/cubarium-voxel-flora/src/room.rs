//! **Crown room** (the light rule, Wrysk 2026-12-14, [`FloraConfig::crown_room`]): two crowns
//! cannot hold leaves in the same space.
//!
//! A stand's crown is the cells its foliage layers fill: each layer a disc of its radius (in
//! cells, the centre column always in) through the cells its band spans, `floor(bottom)` up
//! to `ceil(top)`. A cell two upright crowns fill is held by the stand with more wood, ties
//! to the lower id. A stand's **room** is the share of its own crown cells it holds, and its
//! foliage capacity is `alpha · wood · room` (`step::grow_stand_room`). Ground cover and
//! fungi take no room and have room 1.
//!
//! Plainly: a bush under a bigger bush's crown can only leaf where the bigger one does not,
//! so it stays small or dies of the upkeep its wood still costs. No spacing number: the
//! crowns' own sizes do it.
//!
//! The room is read beside the light, for the stands a step grows, against the stands whose
//! crown box covers each of the receiver's columns (the crowns' reach index), each a pure
//! read of the frozen stand list: the thread count changes nothing.

use cubarium_voxel::Wrap;

use crate::{CrownCache, FloraConfig, Stand, StandStore, Trophic};

/// What one call of [`crown_room`] did, for a cost report: counts, not times.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomCount {
    /// Upright receivers read (others have room 1 without a read).
    pub receivers: u64,
    /// Crown columns of those receivers visited.
    pub columns: u64,
    /// Entries of the reach index read at those columns (every stand whose box covers one).
    pub listed: u64,
    /// Distinct rivals with more wood whose layers were laid out (summed over receivers).
    pub rivals: u64,
    /// Rival discs tested against a receiver's column.
    pub disc_tests: u64,
    /// Calls that found no reach index for the stand list and built their own column lists.
    pub fallback: u64,
}

impl RoomCount {
    fn add(&mut self, o: RoomCount) {
        self.receivers += o.receivers;
        self.columns += o.columns;
        self.listed += o.listed;
        self.rivals += o.rivals;
        self.disc_tests += o.disc_tests;
        self.fallback += o.fallback;
    }
}

/// One foliage layer as cells: centre column, radius in cells, cells `y0..y1`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Disc {
    x: i64,
    z: i64,
    r: f64,
    y0: u32,
    y1: u32,
}

impl Disc {
    /// Whether this disc covers the column `dx, dz` cells from its centre.
    #[inline]
    fn covers(&self, dx: i64, dz: i64) -> bool {
        (dx == 0 && dz == 0) || ((dx * dx + dz * dz) as f64) <= self.r * self.r
    }

    /// Its span in cells sideways: the radius floored.
    #[inline]
    fn span(&self) -> i64 {
        self.r.floor() as i64
    }
}

/// Whether a stand takes crown room: an upright plant, neither ground cover nor a fungus.
pub fn takes_room(config: &FloraConfig, stand: &Stand) -> bool {
    let sc = config.species(stand.species);
    sc.trophic == Trophic::Photo && !sc.ground_cover
}

/// Whether `a` holds a cell it shares with `b`: more wood, ties to the lower id.
#[inline]
pub fn holds_over(a: &Stand, b: &Stand) -> bool {
    a.wood > b.wood || (a.wood == b.wood && a.id < b.id)
}

/// `stand`'s foliage layers as discs of cells, appended to `out`.
pub(crate) fn discs_into(config: &FloraConfig, stand: &Stand, voxel_m: f64, out: &mut Vec<Disc>) {
    for l in crate::layer_iter(config, stand, voxel_m).filter(|l| l.kind.bears_foliage()) {
        let y0 = l.band_v[0].floor().max(0.0) as u32;
        let y1 = (l.band_v[1].ceil().max(0.0) as u32).max(y0 + 1);
        out.push(Disc { x: i64::from(stand.site.x), z: i64::from(stand.site.z), r: l.radius_v.max(0.0), y0, y1 });
    }
}

/// The cells of `[y0, y1)` runs, merged in place: sorted, overlaps and touches joined.
fn merge(runs: &mut Vec<(u32, u32)>) {
    runs.sort_unstable();
    let mut k = 0;
    for i in 0..runs.len() {
        if k > 0 && runs[i].0 <= runs[k - 1].1 {
            runs[k - 1].1 = runs[k - 1].1.max(runs[i].1);
        } else {
            runs[k] = runs[i];
            k += 1;
        }
    }
    runs.truncate(k);
}

/// Cells in merged runs `a` that merged runs `b` also hold.
fn overlap(a: &[(u32, u32)], b: &[(u32, u32)]) -> u64 {
    let (mut i, mut j, mut n) = (0, 0, 0u64);
    while i < a.len() && j < b.len() {
        let lo = a[i].0.max(b[j].0);
        let hi = a[i].1.min(b[j].1);
        if hi > lo {
            n += u64::from(hi - lo);
        }
        if a[i].1 < b[j].1 { i += 1 } else { j += 1 }
    }
    n
}

/// Where a receiver's rivals come from: the reach index, or column lists built for the call.
enum Rivals<'a> {
    Index(&'a CrownCache, usize, u32, u32),
    Own(Vec<Vec<u32>>, u32),
}

impl Rivals<'_> {
    fn at(&self, x: u32, z: u32, out: &mut Vec<u32>) {
        out.clear();
        match self {
            Rivals::Index(c, n, w, d) => {
                if let Some(it) = c.near_column(*n, *w, *d, i64::from(x), z) {
                    out.extend(it);
                }
            }
            Rivals::Own(cols, w) => out.extend_from_slice(&cols[z as usize * *w as usize + x as usize]),
        }
    }
}

/// Every upright stand under each column its crown box covers, ascending (the reach index's
/// lists, for a stand list it does not describe).
fn own_columns(config: &FloraConfig, stands: &StandStore, wrap: Wrap, voxel_m: f64) -> Vec<Vec<u32>> {
    let (w, d) = (wrap.width, wrap.depth);
    let mut cols: Vec<Vec<u32>> = vec![Vec::new(); w as usize * d as usize];
    let mut discs = Vec::new();
    for (j, s) in stands.iter().enumerate() {
        if !takes_room(config, s) {
            continue;
        }
        discs.clear();
        discs_into(config, s, voxel_m, &mut discs);
        let span = discs.iter().map(Disc::span).max().unwrap_or(0).min(i64::from(w.max(d)));
        let mut seen: Vec<usize> = Vec::new();
        for dz in -span..=span {
            for dx in -span..=span {
                let Some((x, z)) = wrap.col(i64::from(s.site.x) + dx, i64::from(s.site.z) + dz) else { continue };
                seen.push(z as usize * w as usize + x as usize);
            }
        }
        seen.sort_unstable();
        seen.dedup();
        for c in seen {
            cols[c].push(j as u32);
        }
    }
    cols
}

/// **Each receiver's crown room** (`receivers` are stand indices; the result follows them):
/// the share of its crown cells no upright stand holding over it ([`holds_over`]) also fills.
/// 1 for a stand that takes no room, has no cells, or with [`FloraConfig::crown_room`] off.
pub(crate) fn crown_room(
    config: &FloraConfig,
    stands: &StandStore,
    wrap: Wrap,
    voxel_m: f64,
    receivers: &[u32],
    crowns: &CrownCache,
    threads: usize,
) -> (Vec<f64>, RoomCount) {
    if !config.crown_room || receivers.is_empty() {
        return (vec![1.0; receivers.len()], RoomCount::default());
    }
    let n = stands.len();
    let (w, d) = (wrap.width, wrap.depth);
    let indexed = crowns.near_column(n, w, d, 0, 0).is_some();
    let rivals = if indexed {
        Rivals::Index(crowns, n, w, d)
    } else {
        Rivals::Own(own_columns(config, stands, wrap, voxel_m), w)
    };
    let parts = crate::step::for_chunks(receivers.len(), threads, &mut Vec::new(), || (), |r, _| {
        let mut count = RoomCount::default();
        let mut scratch = Scratch::default();
        let rooms: Vec<f64> = r
            .map(|m| {
                let i = receivers[m] as usize;
                let stand = &stands[i];
                if !takes_room(config, stand) {
                    return 1.0;
                }
                count.receivers += 1;
                let mut rival = |x: u32, z: u32, out: &mut Vec<u32>| {
                    rivals.at(x, z, out);
                    out.retain(|&j| j as usize != i && takes_room(config, &stands[j as usize]) && holds_over(&stands[j as usize], stand));
                };
                room_of(config, stands, wrap, voxel_m, stand, &mut rival, &mut scratch, &mut count)
            })
            .collect();
        (rooms, count)
    });
    let mut count = RoomCount { fallback: u64::from(!indexed), ..RoomCount::default() };
    let mut rooms = Vec::with_capacity(receivers.len());
    for (r, c) in parts {
        rooms.extend(r);
        count.add(c);
    }
    (rooms, count)
}

/// A receiver's working lists, kept between receivers.
#[derive(Default)]
pub(crate) struct Scratch {
    mine: Vec<Disc>,
    own: Vec<(u32, u32)>,
    taken: Vec<(u32, u32)>,
    listed: Vec<u32>,
    /// Rivals laid out so far for this receiver: `(stand, first disc, end)` into `discs`.
    laid: Vec<(u32, u32, u32)>,
    discs: Vec<Disc>,
}

/// **One stand's room** against the rivals `rival(x, z)` lists at each of its crown's
/// columns (stand indices, already filtered to the ones holding over it; the column is
/// wrapped). The stand need not be in `stands` (a seedling's grown self,
/// `step::canopy_pays`).
pub(crate) fn room_of(
    config: &FloraConfig,
    stands: &StandStore,
    wrap: Wrap,
    voxel_m: f64,
    stand: &Stand,
    rival: &mut dyn FnMut(u32, u32, &mut Vec<u32>),
    s: &mut Scratch,
    count: &mut RoomCount,
) -> f64 {
    s.mine.clear();
    s.laid.clear();
    s.discs.clear();
    discs_into(config, stand, voxel_m, &mut s.mine);
    let span = s.mine.iter().map(Disc::span).max().unwrap_or(0).min(i64::from(wrap.width.max(wrap.depth)));
    let (x0, z0) = (i64::from(stand.site.x), i64::from(stand.site.z));
    let (mut own_cells, mut held) = (0u64, 0u64);
    // A crown wider than the world would visit a wrapped column twice; a world that small
    // holds no such crown in practice, and the count stays a share either way.
    for dz in -span..=span {
        for dx in -span..=span {
            s.own.clear();
            for disc in &s.mine {
                if disc.covers(dx, dz) {
                    s.own.push((disc.y0, disc.y1));
                }
            }
            if s.own.is_empty() {
                continue;
            }
            let Some((x, z)) = wrap.col(x0 + dx, z0 + dz) else { continue };
            count.columns += 1;
            merge(&mut s.own);
            let cells: u64 = s.own.iter().map(|r| u64::from(r.1 - r.0)).sum();
            own_cells += cells;
            rival(x, z, &mut s.listed);
            count.listed += s.listed.len() as u64;
            s.taken.clear();
            for &j in &s.listed {
                let (from, to) = match s.laid.binary_search_by_key(&j, |e| e.0) {
                    Ok(k) => (s.laid[k].1, s.laid[k].2),
                    Err(k) => {
                        let from = s.discs.len() as u32;
                        discs_into(config, &stands[j as usize], voxel_m, &mut s.discs);
                        let to = s.discs.len() as u32;
                        s.laid.insert(k, (j, from, to));
                        count.rivals += 1;
                        (from, to)
                    }
                };
                for disc in &s.discs[from as usize..to as usize] {
                    count.disc_tests += 1;
                    let ddx = wrap.dx(disc.x, i64::from(x));
                    let ddz = wrap.dz(disc.z, i64::from(z));
                    if disc.covers(ddx, ddz) {
                        s.taken.push((disc.y0, disc.y1));
                    }
                }
            }
            if s.taken.is_empty() {
                held += cells;
                continue;
            }
            merge(&mut s.taken);
            held += cells - overlap(&s.own, &s.taken);
        }
    }
    if own_cells == 0 { 1.0 } else { held as f64 / own_cells as f64 }
}

/// **The rivals a seedling's grown self would meet** (`step::canopy_pays`): every upright
/// stand ([`takes_room`]) with at least its wood whose crown could reach a column of its
/// grown crown (within the grown crown's span plus the widest any crown reaches, along each
/// axis), appended to `out` in store order. It is the newest stand, so it loses every tie.
/// A superset of the crowns that touch it; [`room_among`] counts only the cells they fill.
pub(crate) fn grown_rivals(config: &FloraConfig, stands: &StandStore, wrap: Wrap, voxel_m: f64, grown: &Stand, out: &mut Vec<Stand>) {
    let mut mine = Vec::new();
    discs_into(config, grown, voxel_m, &mut mine);
    let Some(span) = mine.iter().map(Disc::span).max() else { return };
    let window = span + crate::step::shade_reach(config, voxel_m);
    let (w, x0, z0) = (i64::from(wrap.width), i64::from(grown.site.x), i64::from(grown.site.z));
    let xs: Vec<u32> = if 2 * window + 1 >= w {
        (0..wrap.width).collect()
    } else {
        (-window..=window).map(|dx| (x0 + dx).rem_euclid(w) as u32).collect()
    };
    for x in xs {
        let a = stands.partition_point(|s| s.site.x < x);
        let b = stands.partition_point(|s| s.site.x <= x);
        for s in stands.range(a..b) {
            if s.wood >= grown.wood && takes_room(config, s) && wrap.dz(z0, i64::from(s.site.z)).abs() <= window {
                out.push(*s);
            }
        }
    }
}

/// **The room `stand` would keep against `rivals`**, every one of which holds over it (the
/// caller's filter): the share of its crown cells none of their crowns fills. `stand` need
/// not be in any stand list (a seedling's grown self, `step::canopy_pays`).
pub(crate) fn room_among(config: &FloraConfig, wrap: Wrap, voxel_m: f64, stand: &Stand, rivals: &[Stand]) -> f64 {
    let mut discs = Vec::new();
    for r in rivals {
        discs_into(config, r, voxel_m, &mut discs);
    }
    let mut mine = Vec::new();
    discs_into(config, stand, voxel_m, &mut mine);
    let span = mine.iter().map(Disc::span).max().unwrap_or(0).min(i64::from(wrap.width.max(wrap.depth)));
    let (x0, z0) = (i64::from(stand.site.x), i64::from(stand.site.z));
    let (mut own_cells, mut held) = (0u64, 0u64);
    let (mut own, mut taken) = (Vec::new(), Vec::new());
    for dz in -span..=span {
        for dx in -span..=span {
            own.clear();
            own.extend(mine.iter().filter(|d| d.covers(dx, dz)).map(|d| (d.y0, d.y1)));
            if own.is_empty() {
                continue;
            }
            let Some((x, z)) = wrap.col(x0 + dx, z0 + dz) else { continue };
            merge(&mut own);
            let cells: u64 = own.iter().map(|r| u64::from(r.1 - r.0)).sum();
            own_cells += cells;
            taken.clear();
            taken.extend(
                discs
                    .iter()
                    .filter(|d| d.covers(wrap.dx(d.x, i64::from(x)), wrap.dz(d.z, i64::from(z))))
                    .map(|d| (d.y0, d.y1)),
            );
            merge(&mut taken);
            held += cells - overlap(&own, &taken);
        }
    }
    if own_cells == 0 { 1.0 } else { held as f64 / own_cells as f64 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_runs_and_their_overlap() {
        let mut a = vec![(5, 8), (0, 2), (1, 3), (8, 9)];
        merge(&mut a);
        assert_eq!(a, vec![(0, 3), (5, 9)]);
        assert_eq!(overlap(&a, &[(2, 6)]), 2);
        assert_eq!(overlap(&a, &[(10, 12)]), 0);
    }
}
