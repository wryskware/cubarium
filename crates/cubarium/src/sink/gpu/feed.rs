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
    /// APP-POST (measurement): the last fill's water and pore ms, the water's path (0 none
    /// moved, 1 the changed bricks, 2 the wet set, 3 every cell, 4 whole) and the cells it
    /// visited.
    pub(crate) laps: [f64; 4],
    /// HOOK-MEASURE: what the last fill walked and emitted ([`FeedCounts`]).
    pub(crate) counts: FeedCounts,
    /// HOOK-MEASURE ([`crate::sink::gpu::pack_timer::hook_serial`]): water then pore, each alone on the
    /// pool, in place of both at once. The records are the same either way.
    pub(crate) serial: bool,
}

/// HOOK-MEASURE: what one [`FieldFeed::fill`] walked and emitted, beside its laps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FeedCounts {
    /// Water records emitted (every cell when whole).
    pub water_emitted: usize,
    /// The free-water journal's marked bricks this fill, and whether it answered dense
    /// (0 and false when it was not asked or could not say).
    pub water_bricks: usize,
    pub water_dense: bool,
    /// Pore columns visited and columns that emitted at least one record (every column when whole).
    pub pore_columns: usize,
    pub pore_columns_emitted: usize,
    /// Pore records emitted.
    pub pore_emitted: usize,
    /// The soil journal's marked bricks this fill, and whether it answered dense.
    pub pore_bricks: usize,
    pub pore_dense: bool,
    /// With [`FieldFeed::serial`] and laps on: water's and pore's own pool CPU and run-queue
    /// wait ms ([`crate::sink::gpu::pack_timer::PartTime`]).
    pub water_cpu: f64,
    pub water_wait: f64,
    pub pore_cpu: f64,
    pub pore_wait: f64,
}

impl FeedCounts {
    /// As laps (`#…` counts, `… cpu`/`… wait` ms only when run serially).
    pub(crate) fn laps(&self, serial: bool) -> Vec<(&'static str, f64)> {
        let mut v = vec![
            ("#feed water emitted", self.water_emitted as f64),
            ("#feed water journal bricks", self.water_bricks as f64),
            ("#feed water journal dense", f64::from(u8::from(self.water_dense))),
            ("#feed pore columns", self.pore_columns as f64),
            ("#feed pore columns emitted", self.pore_columns_emitted as f64),
            ("#feed pore emitted", self.pore_emitted as f64),
            ("#feed pore journal bricks", self.pore_bricks as f64),
            ("#feed pore journal dense", f64::from(u8::from(self.pore_dense))),
        ];
        if serial {
            v.extend([
                ("feed water cpu", self.water_cpu),
                ("feed water wait", self.water_wait),
                ("feed pore cpu", self.pore_cpu),
                ("feed pore wait", self.pore_wait),
            ]);
        }
        v
    }
}

/// **The hosted app's feed pool**: the session thread's producer ([`FieldFeed`]) and the pack
/// thread's encoder compare fan out on it. Every core the process may use but one (the
/// session's own reserve), built once. HOOK-MEASURE: `CUBARIUM_FEED_THREADS=N` (read once,
/// a diagnostic) sets its thread count instead.
pub fn shared_pool() -> Arc<rayon::ThreadPool> {
    static POOL: std::sync::OnceLock<Arc<rayon::ThreadPool>> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::env::var("CUBARIUM_FEED_THREADS").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|&n| n > 0).unwrap_or_else(|| {
            std::thread::available_parallelism().map_or(1, |n| n.get()).saturating_sub(1).max(1)
        });
        Arc::new(rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("cubarium-feed-{i}")).build().expect("the feed pool"))
    })
    .clone()
}

impl FieldFeed {
    /// A producer that fans out on `pool` (the sim's water pool). Its first fill sends both
    /// channels whole.
    pub fn new(pool: Arc<rayon::ThreadPool>) -> FieldFeed {
        FieldFeed {
            pool,
            water: WaterShadow::default(),
            pore: PoreShadow::default(),
            laps: [0.0; 4],
            counts: FeedCounts::default(),
            serial: crate::sink::gpu::pack_timer::hook_serial(),
        }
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
    /// since the last fill, or a whole channel where the shadow is invalid. Both channels
    /// run at once on the pool. `view` is the live world at a period end.
    pub fn fill(&mut self, view: &VoxelView<'_>, out: &mut FieldDelta) {
        out.clear();
        let FieldFeed { pool, water, pore, laps, counts, serial } = self;
        let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;
        let mut c = FeedCounts::default();
        let ((w_ms, path, cells), p_ms) = if *serial {
            let sched = crate::sink::gpu::pack_timer::enabled();
            let ((path, cells), wt) = crate::sink::gpu::pack_timer::pool_part(pool, sched, || water.fill(view, &mut out.water));
            let (_, pt) = crate::sink::gpu::pack_timer::pool_part(pool, sched, || pore.fill(view, &mut out.pore));
            (c.water_cpu, c.water_wait, c.pore_cpu, c.pore_wait) = (wt.cpu, wt.wait, pt.cpu, pt.wait);
            ((wt.wall, path, cells), pt.wall)
        } else {
            pool.install(|| {
                rayon::join(|| { let t = std::time::Instant::now(); let (path, cells) = water.fill(view, &mut out.water); (ms(t), path, cells) },
                    || { let t = std::time::Instant::now(); pore.fill(view, &mut out.pore); ms(t) })
            })
        };
        *laps = [w_ms, p_ms, f64::from(path), cells as f64];
        let lane_len = |l: &Lane| if l.whole { l.vals.len() } else { l.cells.len() };
        c.water_emitted = lane_len(&out.water);
        (c.water_bricks, c.water_dense) = water.journal;
        c.pore_emitted = lane_len(&out.pore);
        (c.pore_bricks, c.pore_dense, c.pore_columns, c.pore_columns_emitted) = pore.walked;
        *counts = c;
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

/// A task reads columns in x order. Bucketing only the changes by y gives
/// texture order without sorting the plane. Reuse the buckets across planes.
struct RowChanges {
    rows: Vec<Vec<(u32, u8)>>,
    count: usize,
}

impl RowChanges {
    fn new(h: usize) -> Self {
        Self { rows: vec![Vec::new(); h], count: 0 }
    }

    fn push(&mut self, y: usize, t: usize, byte: u8) {
        self.rows[y].push((t as u32, byte));
        self.count += 1;
    }

    fn finish(&mut self) -> Vec<(u32, u8)> {
        let mut records = Vec::with_capacity(self.count);
        if self.count != 0 {
            for row in &mut self.rows {
                if !row.is_empty() { records.append(row); }
            }
            self.count = 0;
        }
        records
    }
}

/// The free-water shadow.
#[derive(Default)]
struct WaterShadow {
    dims: (usize, usize, usize),
    /// The byte last sent per cell, texture order.
    bytes: Vec<u8>,
    /// Nonzero display bytes, in the same vertical masks as VoxelView::wet_solid_masks.
    held: Vec<u128>,
    held_count: usize,
    want: Vec<u64>,
    words: Vec<usize>,
    wet: Vec<usize>,
    /// Candidate bitmap words touched on the last sparse compare.
    #[cfg(test)]
    compared_words: usize,
    /// Fills that compared the wet set from its column masks ([`WaterShadow::compare_wet`]).
    #[cfg(test)]
    pub(crate) wet_column_fills: usize,
    /// The journal's key at the last fill; `None`: compare every cell.
    key: Option<(u64, u64)>,
    /// The world the shadow is of; `None`: no valid shadow, send whole.
    world: Option<u64>,
    /// HOOK-MEASURE: the last fill's journal answer (marked bricks, dense).
    journal: (usize, bool),
}

impl WaterShadow {
    fn fill(&mut self, view: &VoxelView<'_>, out: &mut Lane) -> (u8, usize) {
        let (w, h, d) = dims(view);
        let n = w * h * d;
        self.journal = (0, false);
        #[cfg(test)]
        { self.compared_words = 0; }
        if !(self.world.is_some() && self.world == world_of(view) && self.dims == (w, h, d) && self.bytes.len() == n) {
            self.whole(view, out);
            return (4, n);
        }
        let Some(ch) = self.key.and_then(|k| view.free_water_changes_since(k)) else {
            // The journal cannot say: every cell against the shadow.
            self.key = view.free_water_key();
            self.compare(view, None, out);
            return (3, n);
        };
        self.key = Some(ch.key());
        self.journal = (ch.len(), ch.is_dense());
        if ch.is_empty() {
            return (0, 0);
        }
        // The changed bricks' cells while they are no more than the cells holding water;
        // else the cells wet now and the cells that held water (rain rewrites every wet
        // brick each tick); with no trusted wet set, every cell.
        let brick_cells = ch.len() * (BRICK as usize).pow(3);
        let sparse = !ch.is_dense() && brick_cells <= self.held_count;
        // Each task owns a whole z plane of bytes and vertical masks. This
        // also works when a horizontal row crosses a source word.
        if !sparse && let Some((cols, _)) = view.wet_solid_masks() {
            let visited = self.compare_wet(view, cols, out);
            return (2, visited);
        }
        self.want.resize(n.div_ceil(64), 0);
        let mut words = std::mem::take(&mut self.words);
        let path;
        if sparse {
            path = (1, brick_cells);
            let b = BRICK as usize;
            for (bx, by, bz) in ch.iter() {
                let (bx, by, bz) = (bx as usize * b, by as usize * b, bz as usize * b);
                for y in by..(by + b).min(h) {
                    for z in bz..(bz + b).min(d) {
                        for x in bx..(bx + b).min(w) {
                            self.want_cell((y * d + z) * w + x, &mut words);
                        }
                    }
                }
            }
        } else if view.wet_cells(&mut self.wet) {
            path = (2, self.wet.len() + self.held_count);
            let per = h.div_ceil(128);
            for i in 0..self.held.len() {
                let mut mask = self.held[i];
                while mask != 0 {
                    let y = i % per * 128 + mask.trailing_zeros() as usize;
                    self.want_cell(y * w * d + i / per, &mut words);
                    mask &= mask - 1;
                }
            }
            for j in 0..self.wet.len() {
                self.want_cell(self.wet[j], &mut words);
            }
        } else {
            self.compare(view, None, out);
            self.words = words;
            return (3, n);
        }
        #[cfg(test)]
        { self.compared_words = words.len(); }
        words.sort_unstable();
        self.compare(view, Some(&words), out);
        for i in words.drain(..) { self.want[i] = 0; }
        self.words = words;
        path
    }

    fn want_cell(&mut self, src: usize, words: &mut Vec<usize>) {
        let i = src / 64;
        if self.want[i] == 0 { words.push(i); }
        self.want[i] |= 1 << (src % 64);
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
        let per = h.div_ceil(128);
        self.held.resize(w * d * per, 0);
        self.want.clear();
        self.held_count = 0;
        // Transpose rows only at this whole-image boundary.
        if n != 0 {
            self.held_count = self.bytes.par_chunks_mut(w * h)
                .zip(self.held.par_chunks_mut(w * per)).enumerate().map(|(z, (plane, held))| {
                let mut count = 0;
                for (y, row) in plane.chunks_mut(w).enumerate() {
                    let src = (y * d + z) * w;
                    for (x, b) in row.iter_mut().enumerate() {
                        *b = free_byte(view.free, src + x);
                        if *b != 0 {
                            held[x * per + y / 128] |= 1 << (y % 128);
                            count += 1;
                        }
                    }
                }
                count
            }).sum();
        }
        out.whole = true;
        out.vals.extend_from_slice(&self.bytes);
    }

    /// Compare in source order. Only changed bytes are sorted into wire order.
    fn compare(&mut self, view: &VoxelView<'_>, words: Option<&[usize]>, out: &mut Lane) {
        let (w, h, d) = self.dims;
        let n = self.bytes.len();
        let visit = |src: usize| {
            let t = tex_of(src, w, h, d);
            let b = free_byte(view.free, src);
            (b != self.bytes[t]).then_some((t as u32, src, b))
        };
        let changed: Vec<_> = match words {
            Some(words) => words.par_chunks(CHUNK / 64).flat_map_iter(|chunk| {
                let mut part = Vec::new();
                for &i in chunk {
                    let mut bits = self.want[i];
                    while bits != 0 {
                        part.extend(visit(i * 64 + bits.trailing_zeros() as usize));
                        bits &= bits - 1;
                    }
                }
                part
            }).collect(),
            None => (0..n).into_par_iter().filter_map(visit).collect(),
        };
        self.apply(changed, out);
    }

    /// Union the live and previously displayed masks directly. Each z plane
    /// owns its bytes and masks, including cells no longer wet. A wet cell
    /// can quantise to zero, so only the display byte updates the held mask.
    fn compare_wet(&mut self, view: &VoxelView<'_>, cols: &[u128], out: &mut Lane) -> usize {
        let (w, h, d) = self.dims;
        let plane = w * d;
        let per = h.div_ceil(128);
        let parts: Vec<_> = self.bytes.par_chunks_mut(w * h)
            .zip(self.held.par_chunks_mut(w * per)).zip(cols.par_chunks(w * per))
            .enumerate().with_min_len(4).map_init(
            || RowChanges::new(h),
            |changes, (z, ((bytes, held), wet))| {
                let (mut words, mut cells, mut count) = (0, 0, 0);
                for (x, (old, live)) in held.chunks_exact_mut(per).zip(wet.chunks_exact(per)).enumerate() {
                    for (j, (mask, &now)) in old.iter_mut().zip(live).enumerate() {
                        let mut bits = now | *mask;
                        if bits == 0 { continue; }
                        words += 1;
                        let mut next = 0u128;
                        while bits != 0 {
                            let k = bits.trailing_zeros() as usize;
                            let y = j * 128 + k;
                            if y >= h { break; }
                            cells += 1;
                            let t = y * w + x;
                            let b = free_byte(view.free, y * plane + z * w + x);
                            if b != 0 {
                                next |= 1 << k;
                                count += 1;
                            }
                            if bytes[t] != b {
                                bytes[t] = b;
                                changes.push(y, z * w * h + t, b);
                            }
                            bits &= bits - 1;
                        }
                        if *mask != next { *mask = next; }
                    }
                }
                (words, cells, count, changes.finish())
            },
        ).collect();
        #[cfg(test)]
        {
            self.compared_words = parts.iter().map(|p| p.0).sum();
            self.wet_column_fills += 1;
        }
        let mut visited = 0;
        self.held_count = 0;
        for (_, cells, count, changed) in parts {
            visited += cells;
            self.held_count += count;
            out.cells.extend(changed.iter().map(|v| v.0));
            out.vals.extend(changed.iter().map(|v| v.1));
        }
        visited
    }

    /// The changed cells (`(texture index, source index, byte)`, any order) into the shadow
    /// and `out`, in texture order.
    fn apply(&mut self, mut changed: Vec<(u32, usize, u8)>, out: &mut Lane) {
        changed.par_sort_unstable_by_key(|r| r.0);
        let (w, h, d) = self.dims;
        let plane = w * d;
        for (t, src, b) in changed {
            let old = std::mem::replace(&mut self.bytes[t as usize], b);
            if old == 0 || b == 0 {
                let (col, y) = (src % plane, src / plane);
                let mask = &mut self.held[col * h.div_ceil(128) + y / 128];
                let bit = 1u128 << (y % 128);
                if old == 0 {
                    *mask |= bit;
                    self.held_count += 1;
                } else {
                    *mask &= !bit;
                    self.held_count -= 1;
                }
            }
            out.cells.push(t);
            out.vals.push(b);
        }
    }
}

/// Texture index of a simulation cell.
fn tex_of(src: usize, w: usize, h: usize, d: usize) -> usize {
    (src / w % d * h + src / w / d) * w + src % w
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
    /// One bit per horizontal brick. Several heights can mark the same columns.
    blocks: Vec<u64>,
    /// The journal's key at the last fill; `None`: compare every column.
    key: Option<(u64, u64)>,
    /// The world the shadow is of; `None`: no valid shadow, send whole.
    world: Option<u64>,
    /// HOOK-MEASURE: the last fill's journal answer (marked bricks, dense), the columns it
    /// visited and the columns that emitted.
    walked: (usize, bool, usize, usize),
}

impl PoreShadow {
    fn fill(&mut self, view: &VoxelView<'_>, out: &mut Lane) {
        let (w, h, d) = dims(view);
        self.walked = (0, false, 0, 0);
        if !(self.world.is_some() && self.world == world_of(view) && self.dims == (w, h, d) && self.cols.len() == w * d) {
            self.whole(view, out);
            self.walked = (0, false, w * d, w * d);
            return;
        }
        let changes = self.key.and_then(|k| view.soil_water_changes_since(k));
        self.key = match &changes {
            Some(ch) => Some(ch.key()),
            None => view.soil_water_key(),
        };
        if let Some(ch) = &changes {
            (self.walked.0, self.walked.1) = (ch.len(), ch.is_dense());
        }
        if changes.as_ref().is_some_and(|ch| ch.is_empty()) {
            return;
        }
        // The columns of the bricks the journal names; every column when it is dense or
        // the journal cannot say.
        let b = BRICK as usize;
        let stride = w.div_ceil(b * 64);
        let blocks = if let Some(ch) = changes.as_ref().filter(|ch| !ch.is_dense()) {
            self.blocks.clear();
            self.blocks.resize(d.div_ceil(b) * stride, 0);
            for (bx, _, bz) in ch.iter() {
                let (bx, bz) = (bx as usize, bz as usize);
                if bz < d.div_ceil(b) && bx < w.div_ceil(b) {
                    self.blocks[bz * stride + bx / 64] |= 1 << (bx % 64);
                }
            }
            Some(&self.blocks)
        } else {
            None
        };
        let parts: Vec<_> = self.cols.par_chunks_mut(w).enumerate().with_min_len(4).map_init(
            || (RowChanges::new(h), Vec::new()),
            |(changes, scratch), (z, row)| {
                let (mut visited, mut emitted) = (0usize, 0usize);
                let mut visit = |range: std::ops::Range<usize>| {
                    for x in range {
                        let before = changes.count;
                        update_pore_column(view, z * w + x, &mut row[x], scratch, |lo, hi, byte| {
                            for y in lo as usize..(hi as usize).saturating_add(1).min(h) {
                                changes.push(y, (z * h + y) * w + x, byte);
                            }
                        });
                        visited += 1;
                        emitted += usize::from(changes.count != before);
                    }
                };
                if let Some(blocks) = blocks {
                    let start = z / b * stride;
                    for (word, &mask) in blocks[start..start + stride].iter().enumerate() {
                        let mut mask = mask;
                        while mask != 0 {
                            let x = (word * 64 + mask.trailing_zeros() as usize) * b;
                            visit(x..(x + b).min(w));
                            mask &= mask - 1;
                        }
                    }
                } else {
                    visit(0..w);
                }
                (changes.finish(), visited, emitted)
            },
        ).collect();
        for (recs, visited, emitted) in parts {
            self.walked.2 += visited;
            self.walked.3 += emitted;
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

/// Soil reports disjoint, ascending ranges. While their bounds match the
/// shadow, compare and update each byte in place. After the first different
/// boundary, only the two remaining tails need a general range diff.
fn update_pore_column(
    view: &VoxelView<'_>,
    col: usize,
    old: &mut Vec<PoreSeg>,
    tail: &mut Vec<PoreSeg>,
    mut emit: impl FnMut(u32, u32, u8),
) {
    let mut matched = 0;
    tail.clear();
    if let Some(soil) = view.soil() {
        soil.column_fills(&view.config.materials, col, |lo, hi, fill| {
            let b = pore_byte(fill);
            if tail.is_empty() && let Some(seg) = old.get_mut(matched) && seg.lo == lo && seg.hi == hi {
                if seg.b != b {
                    seg.b = b;
                    emit(lo, hi, b);
                }
                matched += 1;
            } else {
                tail.push(PoreSeg { lo, hi, b });
            }
        });
    }
    if matched == old.len() && tail.is_empty() { return; }
    let zero = pore_byte(0.0);
    let mut ranges = tail.iter().peekable();
    pore_diff(&old[matched..], tail, zero, |lo, hi| {
        // pore_diff stops at each boundary, so one byte covers the entire range.
        while ranges.peek().is_some_and(|s| s.hi < lo) { ranges.next(); }
        let byte = ranges.peek().filter(|s| s.lo <= lo).map_or(zero, |s| s.b);
        emit(lo, hi, byte);
    });
    old.truncate(matched);
    old.extend_from_slice(tail);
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
