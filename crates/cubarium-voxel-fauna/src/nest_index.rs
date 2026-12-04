//! **NEST-INDEX**: the nest-site brake's crowd count without the population scan.
//!
//! [`count`] answers what the scan answers — of lineage `f`, the living bodies other than
//! `me` and the waiting (not dormant) eggs, counted by clutch size, within `r` metres of a
//! point, with x wrapped and z wrapped on a torus — from a per-lineage bucket grid instead
//! of every body and clutch. The grid only prunes: each candidate is judged by the scan's own predicate on
//! the same numbers, so the count is the same, not merely close.
//!
//! **The epoch.** The grid is a picture of the animals and clutches at one moment, so it
//! is only consulted inside a *window* the tick opens ([`NestWindow::open`]) where nothing
//! it holds changes: the controller stage (`step::read`: nothing moves, is born, dies, or
//! lays there) and the births' parent loop (`step::reproduce`), where the one mutation is
//! a clutch appended by a laying — read as the list's tail past what the grid holds. The
//! grid is built lazily, at the window's first query, so a tick that asks nothing pays
//! nothing. Outside a window, or if the picture no longer matches (a different tick, body
//! count, or a shorter clutch list), [`count`] falls back to the scan.

use std::sync::OnceLock;

use cubarium_voxel::VoxelView;

use crate::{Founder};

/// The grid's target cell edge, metres. Any edge gives the same counts (a query covers
/// the cells its radius reaches); ~the nest radius keeps a query to a few cells.
const CELL_M: f64 = 1.0;
/// At most this many cells per lineage: the cell grows on a vast floor.
const MAX_CELLS: f64 = 4096.0;
#[derive(Clone, Copy, Debug)]
struct Item {
    x: f64,
    z: f64,
    weight: u32,
    /// The body's id; `None` for a clutch, so no `me` ever excludes eggs.
    id: Option<u64>,
}

/// One picture of the lineages' bodies and waiting clutches, bucketed by cell.
#[derive(Clone, Debug)]
pub(crate) struct NestIndex {
    tick: u64,
    animals: usize,
    clutches: usize,
    ring: f64,
    wrap_z: bool,
    voxel: f64,
    cell: f64,
    cols: i64,
    rows: i64,
    /// Per lineage, its slot in `starts` (`usize::MAX`: none of it in the picture).
    slot: [usize; Founder::COUNT],
    /// Per (slot, cell), where its items start in `items`; one more at the end.
    starts: Vec<u32>,
    items: Vec<Item>,
}

impl NestIndex {
    fn build(fauna: &(impl crate::live::AsSee + ?Sized), ring: f64, voxel: f64, depth_m: f64, wrap_z: bool) -> NestIndex {
        let fauna = &fauna.see();
        let mut cols = (ring / CELL_M).floor().max(1.0);
        let mut rows = (depth_m / CELL_M).ceil().max(1.0);
        if cols * rows > MAX_CELLS {
            let k = (cols * rows / MAX_CELLS).sqrt();
            cols = (cols / k).floor().max(1.0);
            rows = (rows / k).ceil().max(1.0);
        }
        // The columns tile the ring exactly, so a wrapped column is a cell of the same width.
        let cell = ring / cols;
        let (cols, rows) = (cols as i64, rows as i64);
        let mut index = NestIndex {
            tick: fauna.tick,
            animals: fauna.animals.len(),
            clutches: fauna.clutches.len(),
            ring,
            wrap_z,
            voxel,
            cell,
            cols,
            rows,
            slot: [usize::MAX; Founder::COUNT],
            starts: Vec::new(),
            items: Vec::new(),
        };
        let mut keyed: Vec<(Founder, usize, Item)> = Vec::with_capacity(fauna.animals.len() + fauna.clutches.len());
        for a in &fauna.animals {
            if let Some(f) = a.founder {
                keyed.push((f, index.cell_of(a.pose.x, a.pose.z), Item { x: a.pose.x, z: a.pose.z, weight: 1, id: Some(a.id) }));
            }
        }
        for c in fauna.clutches.iter().filter(|c| c.dormancy.is_none()) {
            let (x, z) = clutch_point(c, voxel);
            keyed.push((c.lineage, index.cell_of(x, z), Item { x, z, weight: c.count, id: None }));
        }
        let mut lineages = 0;
        for (f, _, _) in &keyed {
            if index.slot[f.index()] == usize::MAX {
                index.slot[f.index()] = lineages;
                lineages += 1;
            }
        }
        // A counting sort by (lineage slot, cell).
        let cells = (cols * rows) as usize;
        let bucket = |slot: &[usize; Founder::COUNT], f: Founder, cell: usize| slot[f.index()] * cells + cell;
        let mut starts = vec![0u32; lineages * cells + 1];
        for (f, cell, _) in &keyed {
            starts[bucket(&index.slot, *f, *cell) + 1] += 1;
        }
        for k in 1..starts.len() {
            starts[k] += starts[k - 1];
        }
        let mut fill = starts.clone();
        let blank = Item { x: 0.0, z: 0.0, weight: 0, id: None };
        let mut items = vec![blank; keyed.len()];
        for (f, cell, item) in keyed {
            let b = bucket(&index.slot, f, cell);
            items[fill[b] as usize] = item;
            fill[b] += 1;
        }
        index.starts = starts;
        index.items = items;
        index
    }

    fn col_of(&self, x: f64) -> i64 {
        ((x.rem_euclid(self.ring) / self.cell).floor() as i64).clamp(0, self.cols - 1)
    }

    fn row_of(&self, z: f64) -> i64 {
        ((z / self.cell).floor() as i64).clamp(0, self.rows - 1)
    }

    fn cell_of(&self, x: f64, z: f64) -> usize {
        (self.row_of(z) * self.cols + self.col_of(x)) as usize
    }

    /// Whether this picture is still the layer as it stands.
    fn current(&self, fauna: &(impl crate::live::AsSee + ?Sized), ring: f64, voxel: f64, wrap_z: bool) -> bool {
        let fauna = &fauna.see();
        self.tick == fauna.tick
            && self.animals == fauna.animals.len()
            && self.clutches <= fauna.clutches.len()
            && self.ring == ring
            && self.wrap_z == wrap_z
            && self.voxel == voxel
    }

    /// The count, with `near` the scan's own predicate. The cell ranges carry a cell of
    /// margin each way, so a rounding at a cell edge can only add candidates, never drop one.
    fn count(&self, fauna: &(impl crate::live::AsSee + ?Sized), me: u64, f: Founder, px: f64, pz: f64, r: f64, near: &impl Fn(f64, f64) -> bool) -> u64 {
        let fauna = &fauna.see();
        let mut n = 0u64;
        let slot = self.slot[f.index()];
        if slot != usize::MAX {
            let cells = (self.cols * self.rows) as usize;
            let lo = (((px - r) / self.cell).floor() as i64).saturating_sub(1);
            let hi = (((px + r) / self.cell).floor() as i64).saturating_add(1);
            let (c0, c1) = if hi.saturating_sub(lo).saturating_add(1) >= self.cols { (0, self.cols - 1) } else { (lo, hi) };
            let r0 = (((pz - r) / self.cell).floor() as i64).saturating_sub(1);
            let r1 = (((pz + r) / self.cell).floor() as i64).saturating_add(1);
            let (r0, r1) = if self.wrap_z {
                if r1.saturating_sub(r0).saturating_add(1) >= self.rows { (0, self.rows - 1) } else { (r0, r1) }
            } else { (r0.clamp(0, self.rows - 1), r1.clamp(0, self.rows - 1)) };
            for row in r0..=r1 {
                let row = row.rem_euclid(self.rows);
                for col in c0..=c1 {
                    let b = slot * cells + (row * self.cols + col.rem_euclid(self.cols)) as usize;
                    for it in &self.items[self.starts[b] as usize..self.starts[b + 1] as usize] {
                        if it.id != Some(me) && near(it.x, it.z) {
                            n += u64::from(it.weight);
                        }
                    }
                }
            }
        }
        // Clutches laid since the picture was taken.
        for c in fauna.clutches[self.clutches..].iter().filter(|c| c.lineage == f && c.dormancy.is_none()) {
            let (x, z) = clutch_point(c, self.voxel);
            if near(x, z) {
                n += u64::from(c.count);
            }
        }
        n
    }
}

fn clutch_point(c: &crate::Clutch, voxel: f64) -> (f64, f64) {
    ((f64::from(c.site.x) + 0.5) * voxel, (f64::from(c.site.z) + 0.5) * voxel)
}

/// Where the tick allows the grid ([`NestIndex`]'s epoch), and the grid once built. Not
/// saved; a copy of the layer copies it (the same picture of the same layer).
#[derive(Clone, Debug, Default)]
pub(crate) struct NestWindow {
    open: bool,
    index: OnceLock<NestIndex>,
}

impl NestWindow {
    /// Opens a window: until [`NestWindow::close`], no body moves, is born or dies, no
    /// body's lineage changes, and clutches are only appended.
    pub(crate) fn open(&mut self) {
        self.open = true;
        self.index = OnceLock::new();
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.index = OnceLock::new();
    }
}

/// The scan [`count`] replaces: every body and clutch of the layer.
pub(crate) fn scan(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, f: Founder, near: &impl Fn(f64, f64) -> bool, voxel: f64) -> u64 {
    let fauna = &fauna.see();
    let mut n: u64 = fauna
        .animals
        .iter()
        .filter(|a| a.id != me && a.founder == Some(f) && near(a.pose.x, a.pose.z))
        .count() as u64;
    for c in fauna.clutches.iter().filter(|c| c.lineage == f && c.dormancy.is_none()) {
        let (x, z) = clutch_point(c, voxel);
        if near(x, z) {
            n += u64::from(c.count);
        }
    }
    n
}

/// Lineage `f`'s living bodies other than `me` and waiting eggs within `r` metres of
/// `(px, pz)`, with x wrapped and z wrapped on a torus. `r` above 0.
pub(crate) fn count(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, f: Founder, px: f64, pz: f64, r: f64, view: &VoxelView<'_>) -> u64 {
    let fauna = &fauna.see();
    #[cfg(feature = "profile")]
    let t0 = cubarium_voxel::profile::now();
    let voxel = view.config.voxel_m;
    let ring = f64::from(view.config.width) * voxel;
    let near = |x: f64, z: f64| {
        let (dx, dz) = view.config.wrap_m().delta((px, pz), (x, z));
        dx * dx + dz * dz <= r * r
    };
    let indexed = (fauna.nest.open && ring > 0.0 && ring.is_finite())
        .then(|| fauna.nest.index.get_or_init(|| NestIndex::build(fauna, ring, voxel, f64::from(view.config.depth) * voxel, view.config.topology.wraps_z())))
        .filter(|ix| ix.current(fauna, ring, voxel, view.config.topology.wraps_z()));
    let n = match indexed {
        Some(ix) => ix.count(fauna, me, f, px, pz, r, &near),
        None => scan(fauna, me, f, &near, voxel),
    };
    #[cfg(feature = "profile")]
    profile::note(t0, indexed.is_some(), || scan(fauna, me, f, &near, voxel), n);
    #[cfg(debug_assertions)]
    if indexed.is_some() {
        debug_assert_eq!(n, scan(fauna, me, f, &near, voxel), "NEST-INDEX: the grid's count differs from the scan's");
    }
    n
}

/// Measurement only, with the `profile` feature: the queries, their time, and with
/// `CUBARIUM_NEST_CHECK=1` the scan's time on the same queries and any disagreement.
#[cfg(feature = "profile")]
pub mod profile {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Queries; of them answered by the grid; their nanoseconds; the scan's nanoseconds on
    /// the checked queries; queries checked; checked queries whose counts differed.
    static C: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];

    fn checking() -> bool {
        static ON: OnceLock<bool> = OnceLock::new();
        *ON.get_or_init(|| std::env::var("CUBARIUM_NEST_CHECK").is_ok_and(|v| v == "1"))
    }

    /// FAUNA-TRIM: `t0` is `None` while the fine clocks are off, and then nothing is noted.
    pub(super) fn note(t0: Option<std::time::Instant>, indexed: bool, scan: impl FnOnce() -> u64, n: u64) {
        let Some(t0) = t0 else { return };
        C[0].fetch_add(1, Ordering::Relaxed);
        C[1].fetch_add(u64::from(indexed), Ordering::Relaxed);
        C[2].fetch_add(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
        if checking() {
            let t1 = std::time::Instant::now();
            let m = scan();
            C[3].fetch_add(t1.elapsed().as_nanos() as u64, Ordering::Relaxed);
            C[4].fetch_add(1, Ordering::Relaxed);
            C[5].fetch_add(u64::from(m != n), Ordering::Relaxed);
        }
    }

    /// `[queries, indexed, query_ns, scan_ns, checked, mismatches]`.
    pub fn counts() -> [u64; 6] {
        std::array::from_fn(|k| C[k].load(Ordering::Relaxed))
    }

    pub fn reset() {
        for c in &C {
            c.store(0, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
#[path = "nest_index_tests.rs"]
mod tests;

crate::memory::owner!(NestIndex { vectors [starts, items] maps [] fields [] });
cubarium_voxel::heap_struct!(NestWindow { index });
