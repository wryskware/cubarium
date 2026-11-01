//! RENDER-FEED (RF-ENCODE): **the field producer**. At the session loop's post, on the sim's
//! pool, it reads the live world's water and pore water where the write-time journals say
//! they moved, quantises them with the pack's own display bytes ([`super::water_byte`],
//! [`super::pore_byte`]) and sends only the cells whose byte differs from what it last sent:
//! lane records `(cell, byte)` in texture order `(z·h + y)·w + x`, unique and ascending
//! (the plan's §5.1). It keeps its own shadows of the bytes it last sent:
//!
//! - **water:** a byte per cell in texture order, and a bit per cell whose byte is not 0;
//! - **pore water:** each terrain column's row ranges as the soil lays them
//!   ([`super::PoreSeg`]), one list per column so a column whose layout moved replaces only
//!   its own.
//!
//! A channel goes **whole** (every cell's byte, from a fresh shadow) only when there is no
//! valid shadow: the first post, another world (another world id or other dims) or a
//! [`FieldFeed::reset`]. A journal that cannot answer while the shadow is valid (a history
//! older than its ring, a journal rebuilt under a new identity) is a **full compare**:
//! every cell (or column) against the shadow, sending only the changed ones. A dense answer
//! is a diff too: every wet cell (or every column) is compared.
//!
//! The pore lane carries the soil's byte for every row, whatever the cell's material: the
//! compose gives a material with no pore space 0, as [`super::texel_of`] does. So an edit
//! that turns air into soil needs no pore record of its own.
//!
//! **Material records** come from the terrain edit log ([`MaterialFeed`]): the cells edited
//! since the last fill whose material now differs from what it was then.

use std::sync::Arc;

use cubarium_voxel::water_journal::BRICK;
use cubarium_voxel::{Material, VoxelView};
use rayon::prelude::*;

use super::{PoreSeg, pore_byte, pore_column, pore_diff, water_byte};

/// Cells a parallel task of the water compare takes: a multiple of 64, so each task owns
/// whole words of the bit sets.
const CHUNK: usize = 1 << 16;

/// **One lane's records** (§5.1): `cells` in texture order, unique and ascending, with
/// their bytes in `vals`. When `whole`, `cells` is empty and `vals` holds every cell's byte
/// in texture order. Capacities are kept across fills.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lane {
    pub cells: Vec<u32>,
    pub vals: Vec<u8>,
    pub whole: bool,
}

impl Lane {
    /// No records, not whole; capacity kept.
    pub fn clear(&mut self) {
        self.cells.clear();
        self.vals.clear();
        self.whole = false;
    }

    /// Whether it changes nothing.
    pub fn is_empty(&self) -> bool {
        !self.whole && self.cells.is_empty()
    }

    /// Write the records into `image` (a lane in texture order); a whole lane replaces it.
    pub fn apply(&self, image: &mut Vec<u8>) {
        if self.whole {
            image.clear();
            image.extend_from_slice(&self.vals);
            return;
        }
        for (&c, &v) in self.cells.iter().zip(&self.vals) {
            image[c as usize] = v;
        }
    }

    /// **Take in `newer`**, the next records of the same lane (the plan's §5.4): the result
    /// is what applying `self` then `newer` gives. A whole `newer` replaces; a whole `self`
    /// takes `newer`'s records into its bytes; else the two lists merge by cell, the newer
    /// record winning.
    pub fn merge(&mut self, newer: Lane) {
        if newer.whole {
            *self = newer;
        } else if self.whole {
            for (&c, &v) in newer.cells.iter().zip(&newer.vals) {
                self.vals[c as usize] = v;
            }
        } else if self.cells.is_empty() {
            *self = newer;
        } else if !newer.cells.is_empty() {
            let (cells, vals) = merge_by_cell(&self.cells, &self.vals, &newer.cells, &newer.vals);
            self.cells = cells;
            self.vals = vals;
        }
    }
}

/// Two lists of unique ascending cells and their values merged into one, `newer`'s value
/// winning on a cell both hold.
pub fn merge_by_cell<T: Copy>(oc: &[u32], ov: &[T], nc: &[u32], nv: &[T]) -> (Vec<u32>, Vec<T>) {
    let mut cells = Vec::with_capacity(oc.len() + nc.len());
    let mut vals = Vec::with_capacity(oc.len() + nc.len());
    let (mut i, mut j) = (0, 0);
    while i < oc.len() || j < nc.len() {
        let take_new = j < nc.len() && (i >= oc.len() || nc[j] <= oc[i]);
        if take_new {
            if i < oc.len() && oc[i] == nc[j] {
                i += 1;
            }
            cells.push(nc[j]);
            vals.push(nv[j]);
            j += 1;
        } else {
            cells.push(oc[i]);
            vals.push(ov[i]);
            i += 1;
        }
    }
    (cells, vals)
}

/// **What one post sends of the fields**: the water and pore lanes' records.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldDelta {
    pub water: Lane,
    pub pore: Lane,
}

impl FieldDelta {
    pub fn clear(&mut self) {
        self.water.clear();
        self.pore.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.water.is_empty() && self.pore.is_empty()
    }

    /// Take in the next post's records ([`Lane::merge`]).
    pub fn merge(&mut self, newer: FieldDelta) {
        self.water.merge(newer.water);
        self.pore.merge(newer.pore);
    }
}

/// The world's `(w, h, d)` as `usize`.
fn dims(view: &VoxelView<'_>) -> (usize, usize, usize) {
    let c = view.config;
    (c.width as usize, c.height as usize, c.depth as usize)
}

/// **The field producer.** One per hosted live world; [`FieldFeed::fill`] at each post.
pub struct FieldFeed {
    pool: Arc<rayon::ThreadPool>,
    water: WaterShadow,
    pore: PoreShadow,
}

/// **The hosted app's feed pool**: the session thread's producer ([`FieldFeed`]) and the pack
/// thread's encoder compare fan out on it. Every core the process may use but one (the
/// session's own reserve), built once.
pub fn shared_pool() -> Arc<rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Arc<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).saturating_sub(1).max(1);
        Arc::new(rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("cubarium-feed-{i}")).build().expect("the feed pool"))
    })
    .clone()
}

impl FieldFeed {
    /// A producer that fans out on `pool` (the sim's water pool). Its first fill sends both
    /// channels whole.
    pub fn new(pool: Arc<rayon::ThreadPool>) -> FieldFeed {
        FieldFeed { pool, water: WaterShadow::default(), pore: PoreShadow::default() }
    }

    /// Forget what was sent: the next fill sends both channels whole (an install, a
    /// generation reset).
    pub fn reset(&mut self) {
        self.water.world = None;
        self.pore.world = None;
    }

    /// [`FieldFeed::reset`], then a fill: both channels whole from `view` (a load or an
    /// install, the plan's §4.6).
    pub fn reset_from(&mut self, view: &VoxelView<'_>, out: &mut FieldDelta) {
        self.reset();
        self.fill(view, out);
    }

    /// **The post's records**: `out` cleared, then every cell whose water or pore byte moved
    /// since the last fill, or a whole channel where the journal cannot say. Both channels
    /// run at once on the pool. `view` is the live world at a period end.
    pub fn fill(&mut self, view: &VoxelView<'_>, out: &mut FieldDelta) {
        out.clear();
        let FieldFeed { pool, water, pore } = self;
        pool.install(|| {
            rayon::join(|| water.fill(view, &mut out.water), || pore.fill(view, &mut out.pore));
        });
    }

    /// The pool it fans out on (the scene parts of a post share it:
    /// [`super::snapshot::SnapshotCopier::fill_scene`]).
    pub fn pool(&self) -> &Arc<rayon::ThreadPool> {
        &self.pool
    }

    /// The water bytes last sent, texture order (empty before the first fill).
    pub fn water_shadow(&self) -> &[u8] {
        &self.water.bytes
    }

    /// The pore bytes last sent, texture order, into `out` (empty before the first fill).
    pub fn pore_shadow(&self, out: &mut Vec<u8>) {
        let FieldFeed { pool, pore, .. } = self;
        pool.install(|| pore.expand(out));
    }
}

/// The free-water shadow.
#[derive(Default)]
struct WaterShadow {
    dims: (usize, usize, usize),
    /// The byte last sent per cell, texture order.
    bytes: Vec<u8>,
    /// A bit per cell whose byte is not 0, and how many.
    held: Vec<u64>,
    held_count: usize,
    /// Scratch: a bit per cell to compare this fill; the wet set.
    want: Vec<u64>,
    wet: Vec<usize>,
    /// The journal's key at the last fill; `None`: compare every cell.
    key: Option<(u64, u64)>,
    /// The world the shadow is of; `None`: no valid shadow, send whole.
    world: Option<u64>,
}

impl WaterShadow {
    fn fill(&mut self, view: &VoxelView<'_>, out: &mut Lane) {
        let (w, h, d) = dims(view);
        let n = w * h * d;
        if !(self.world.is_some() && self.world == world_of(view) && self.dims == (w, h, d) && self.bytes.len() == n) {
            self.whole(view, out);
            return;
        }
        let Some(ch) = self.key.and_then(|k| view.free_water_changes_since(k)) else {
            // The journal cannot say: every cell against the shadow.
            self.key = view.free_water_key();
            self.compare(view, None, out);
            return;
        };
        self.key = Some(ch.key());
        if ch.is_empty() {
            return;
        }
        // The changed bricks' cells while they are no more than the cells holding water;
        // else the cells wet now and the cells that held water (rain rewrites every wet
        // brick each tick); with no trusted wet set, every cell.
        let brick_cells = ch.len() * (BRICK as usize).pow(3);
        let mut want = std::mem::take(&mut self.want);
        want.clear();
        want.resize(n.div_ceil(64), 0);
        let every = if !ch.is_dense() && brick_cells <= self.held_count {
            let b = BRICK as usize;
            for (bx, by, bz) in ch.iter() {
                let (bx, by, bz) = (bx as usize, by as usize, bz as usize);
                for z in bz * b..(bz * b + b).min(d) {
                    for y in by * b..(by * b + b).min(h) {
                        for x in bx * b..(bx * b + b).min(w) {
                            set(&mut want, (z * h + y) * w + x);
                        }
                    }
                }
            }
            false
        } else if view.wet_cells(&mut self.wet) {
            want.copy_from_slice(&self.held);
            for &src in &self.wet {
                let (x, rest) = (src % w, src / w);
                let (z, y) = (rest % d, rest / d);
                set(&mut want, (z * h + y) * w + x);
            }
            false
        } else {
            true
        };
        self.compare(view, (!every).then_some(&want[..]), out);
        self.want = want;
    }

    /// Every cell quantised afresh into the shadow, and sent whole.
    fn whole(&mut self, view: &VoxelView<'_>, out: &mut Lane) {
        let (w, h, d) = dims(view);
        let n = w * h * d;
        self.key = view.free_water_key();
        self.world = world_of(view);
        self.dims = (w, h, d);
        self.bytes.clear();
        self.bytes.resize(n, 0);
        self.held.clear();
        self.held.resize(n.div_ceil(64), 0);
        let free = view.free;
        self.held_count = self
            .bytes
            .par_chunks_mut(CHUNK)
            .zip(self.held.par_chunks_mut(CHUNK / 64))
            .enumerate()
            .map(|(k, (bytes, held))| {
                let mut count = 0;
                for (j, b) in bytes.iter_mut().enumerate() {
                    let t = k * CHUNK + j;
                    *b = free_byte(free, src_of(t, w, h, d));
                    if *b != 0 {
                        held[j / 64] |= 1 << (j % 64);
                        count += 1;
                    }
                }
                count
            })
            .sum();
        out.whole = true;
        out.vals.extend_from_slice(&self.bytes);
    }

    /// Compare the cells `want` marks (all of them when `None`) with the shadow, update it
    /// and record each one that moved.
    fn compare(&mut self, view: &VoxelView<'_>, want: Option<&[u64]>, out: &mut Lane) {
        let (w, h, d) = self.dims;
        let free = view.free;
        let parts: Vec<(Vec<u32>, Vec<u8>, isize)> = self
            .bytes
            .par_chunks_mut(CHUNK)
            .zip(self.held.par_chunks_mut(CHUNK / 64))
            .enumerate()
            .map(|(k, (bytes, held))| {
                let (base, len) = (k * CHUNK, bytes.len());
                let (mut cells, mut vals, mut net) = (Vec::new(), Vec::new(), 0isize);
                let mut visit = |j: usize| {
                    let t = base + j;
                    let b = free_byte(free, src_of(t, w, h, d));
                    let was = bytes[j];
                    if b != was {
                        bytes[j] = b;
                        let bit = 1u64 << (j % 64);
                        if was == 0 {
                            held[j / 64] |= bit;
                            net += 1;
                        } else if b == 0 {
                            held[j / 64] &= !bit;
                            net -= 1;
                        }
                        cells.push(t as u32);
                        vals.push(b);
                    }
                };
                match want {
                    Some(want) => {
                        let words = &want[base / 64..(base / 64 + CHUNK / 64).min(want.len())];
                        for (i, &word) in words.iter().enumerate() {
                            let mut word = word;
                            while word != 0 {
                                visit(i * 64 + word.trailing_zeros() as usize);
                                word &= word - 1;
                            }
                        }
                    }
                    None => (0..len).for_each(&mut visit),
                }
                (cells, vals, net)
            })
            .collect();
        for (cells, vals, net) in parts {
            out.cells.extend_from_slice(&cells);
            out.vals.extend_from_slice(&vals);
            self.held_count = self.held_count.checked_add_signed(net).expect("the wet count stays positive");
        }
    }
}

#[inline]
fn set(bits: &mut [u64], i: usize) {
    bits[i / 64] |= 1 << (i % 64);
}

/// The world a view is of ([`VoxelView::terrain_cache_key`]'s identity); `None` for a
/// terrain-only view, which never has a valid shadow.
#[inline]
fn world_of(view: &VoxelView<'_>) -> Option<u64> {
    view.terrain_cache_key().map(|k| k.0)
}

/// The world index (`Config::index`, `y`-major) of texture cell `t`.
#[inline]
pub(crate) fn src_of(t: usize, w: usize, h: usize, d: usize) -> usize {
    let (x, rest) = (t % w, t / w);
    let (y, z) = (rest % h, rest / h);
    (y * d + z) * w + x
}

/// The water byte of world cell `src` (0 for a view without water).
#[inline]
fn free_byte(free: &[f64], src: usize) -> u8 {
    free.get(src).map_or(0, |&f| water_byte(f))
}

/// The pore-water shadow: each column's row ranges (`z · w + x`).
#[derive(Default)]
struct PoreShadow {
    dims: (usize, usize, usize),
    cols: Vec<Vec<PoreSeg>>,
    /// Scratch: a bit per column to read this fill.
    want: Vec<u64>,
    /// The journal's key at the last fill; `None`: compare every column.
    key: Option<(u64, u64)>,
    /// The world the shadow is of; `None`: no valid shadow, send whole.
    world: Option<u64>,
}

impl PoreShadow {
    fn fill(&mut self, view: &VoxelView<'_>, out: &mut Lane) {
        let (w, h, d) = dims(view);
        if !(self.world.is_some() && self.world == world_of(view) && self.dims == (w, h, d) && self.cols.len() == w * d) {
            self.whole(view, out);
            return;
        }
        let changes = self.key.and_then(|k| view.soil_water_changes_since(k));
        self.key = match &changes {
            Some(ch) => Some(ch.key()),
            None => view.soil_water_key(),
        };
        if changes.as_ref().is_some_and(|ch| ch.is_empty()) {
            return;
        }
        // The columns of the bricks the journal names; every column when it is dense or
        // the journal cannot say.
        let all = changes.as_ref().is_none_or(|ch| ch.is_dense());
        if let Some(ch) = changes.as_ref().filter(|_| !all) {
            self.want.clear();
            self.want.resize((w * d).div_ceil(64), 0);
            let b = BRICK as usize;
            for (bx, _, bz) in ch.iter() {
                let (bx, bz) = (bx as usize, bz as usize);
                for z in bz * b..(bz * b + b).min(d) {
                    for x in bx * b..(bx * b + b).min(w) {
                        let col = z * w + x;
                        self.want[col / 64] |= 1 << (col % 64);
                    }
                }
            }
        }
        let want = &self.want;
        let zero = pore_byte(0.0);
        // A row of columns (one `z`) per task: its records are one ascending run of the lane.
        let parts: Vec<Vec<(u32, u8)>> = self
            .cols
            .par_chunks_mut(w)
            .enumerate()
            .map(|(z, row)| {
                let (mut new, mut recs) = (Vec::new(), Vec::new());
                for (x, old) in row.iter_mut().enumerate() {
                    let col = z * w + x;
                    if !all && want[col / 64] & (1 << (col % 64)) == 0 {
                        continue;
                    }
                    new.clear();
                    pore_column(view, col, &mut new);
                    if *old == new {
                        continue;
                    }
                    pore_diff(old, &new, zero, |lo, hi| {
                        for y in lo as usize..(hi as usize).saturating_add(1).min(h) {
                            recs.push((((z * h + y) * w + x) as u32, byte_at(&new, y as u32, zero)));
                        }
                    });
                    old.clear();
                    old.extend_from_slice(&new);
                }
                recs.sort_unstable_by_key(|r| r.0);
                recs
            })
            .collect();
        for recs in parts {
            out.cells.extend(recs.iter().map(|r| r.0));
            out.vals.extend(recs.iter().map(|r| r.1));
        }
    }

    /// Every column read afresh into the shadow, and sent whole.
    fn whole(&mut self, view: &VoxelView<'_>, out: &mut Lane) {
        let (w, h, d) = dims(view);
        self.key = view.soil_water_key();
        self.world = world_of(view);
        self.dims = (w, h, d);
        self.cols.resize_with(w * d, Vec::new);
        self.cols.truncate(w * d);
        self.cols.par_iter_mut().enumerate().for_each(|(col, segs)| {
            segs.clear();
            pore_column(view, col, segs);
        });
        out.whole = true;
        self.expand(&mut out.vals);
    }

    /// The shadow as a byte per cell, texture order.
    fn expand(&self, out: &mut Vec<u8>) {
        let (w, h, d) = self.dims;
        let zero = pore_byte(0.0);
        out.clear();
        out.resize(w * h * d, zero);
        if w * h == 0 {
            return;
        }
        out.par_chunks_mut(w * h).enumerate().for_each(|(z, slab)| {
            for x in 0..w {
                for s in &self.cols[z * w + x] {
                    for y in s.lo as usize..(s.hi as usize).saturating_add(1).min(h) {
                        slab[y * w + x] = s.b;
                    }
                }
            }
        });
    }
}

/// The byte ranges `segs` give row `y` (`zero` where none covers it).
#[inline]
fn byte_at(segs: &[PoreSeg], y: u32, zero: u8) -> u8 {
    segs.iter().find(|s| s.lo <= y && y <= s.hi).map_or(zero, |s| s.b)
}

/// **Material records from the terrain edit log**: the cells edited since the last fill
/// whose material differs from what it was then, as the sim's `Material` code. Another
/// world, a terrain-only view or a log that no longer reaches back sends the lane whole.
/// The encoder's (the pack thread's): its whole lane is a plain pass over the material.
#[derive(Default)]
pub struct MaterialFeed {
    /// The world identity and terrain version at the last fill, and the dims.
    key: Option<(u64, u64)>,
    dims: (usize, usize, usize),
    scratch: Vec<(u32, Material)>,
}

impl MaterialFeed {
    pub fn new() -> MaterialFeed {
        MaterialFeed::default()
    }

    /// The next fill sends the lane whole.
    pub fn reset(&mut self) {
        self.key = None;
    }

    /// The receiver holds `view`'s material (a whole lane went with an install): the next
    /// fill sends only what moved since.
    pub fn sent_whole(&mut self, view: &VoxelView<'_>) {
        self.key = view.terrain_cache_key();
        self.dims = dims(view);
    }

    /// `out` cleared, then this fill's material records.
    pub fn fill(&mut self, view: &VoxelView<'_>, out: &mut Lane) {
        out.clear();
        let (w, h, d) = dims(view);
        let now = view.terrain_cache_key();
        let listed = match (self.key, now) {
            (Some((id, v)), Some((nid, nv))) if id == nid && self.dims == (w, h, d) => {
                if v == nv { true } else { self.listed(view, v, out) }
            }
            _ => false,
        };
        if !listed {
            out.clear();
            out.whole = true;
            out.vals.resize(w * h * d, 0);
            for (t, b) in out.vals.iter_mut().enumerate() {
                *b = view.material[src_of(t, w, h, d)] as u8;
            }
        }
        self.key = now;
        self.dims = (w, h, d);
    }

    /// The records since terrain version `v`; false when the log cannot say.
    fn listed(&mut self, view: &VoxelView<'_>, v: u64, out: &mut Lane) -> bool {
        let (w, h, d) = dims(view);
        let Some(edits) = view.terrain_changes_since(v) else { return false };
        self.scratch.clear();
        self.scratch.extend(edits.map(|e| {
            let (x, rest) = (e.cell as usize % w, e.cell as usize / w);
            let (z, y) = (rest % d, rest / d);
            (((z * h + y) * w + x) as u32, e.was)
        }));
        // Stable: each cell's first edit, which holds its material at version `v`.
        self.scratch.sort_by_key(|r| r.0);
        self.scratch.dedup_by_key(|r| r.0);
        for &(t, was) in &self.scratch {
            let m = view.material[src_of(t as usize, w, h, d)];
            if m != was {
                out.cells.push(t);
                out.vals.push(m as u8);
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "tests/feed.rs"]
mod tests;
