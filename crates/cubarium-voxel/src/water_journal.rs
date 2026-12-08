//! **The water change journal** (RB-JOURNAL, render rebuild step 2b;
//! `design/7_Research/astra-render-rethink-2026-10-31.md` part 2, "Record changes where
//! simulation writes occur"): free water and soil water record, as they are written, which
//! tiles they changed, so a reader asks "what changed since version `v`" instead of comparing
//! every wet cell after the fact. The terrain change record ([`crate::edit_log`]) is the
//! pattern; this is its water twin, one journal per channel.
//!
//! # Tiles
//!
//! A tile is an 8³ **brick** ([`BRICK`]): `(x / 8, y / 8, z / 8)`. 8 is what the GPU water
//! volume uploads by (`cubarium_gpu::voxel::BRICK`); the mesher's and the feed's 16³ chunks
//! are 2 × 2 × 2 bricks, so a reader keyed on chunks coarsens by halving
//! ([`TileChanges::chunk_contains`]). A 512 × 256 × 512 world has 64 × 32 × 64 = 131,072
//! bricks: 16 KiB of bits per version.
//!
//! # What a mark means
//!
//! **Every brick holding a cell whose water changed, or a face neighbour of one, is marked.**
//! A write marks its column's word ([`cubarium_rules::water::Marks`]): the bands of
//! rows `y - 1 ..= y + 1`. When the marks are sealed into a version, each marked column also
//! marks the brick columns of its four face neighbours that lie in another brick column —
//! across the `x` seam always and across the `z` seam on a torus, through
//! [`cubarium_rules::wrap::Wrap::step`]; a ring's `z` wall has no neighbour. So whoever
//! draws a brick's exposed faces from its neighbours' cells, and whoever uploads a brick's
//! own cells, both find it marked. A mark is a candidate: a write that moved nothing may
//! have marked (over-marking is allowed, missing is not).
//!
//! # How it is written
//!
//! The pending marks are one `AtomicU32` per column (bands of 8 rows for worlds up to 256
//! tall, 16 to 512, and so on). Serial writes mark their cell directly; the column phases
//! gather a column's bits in a local word as they work it and OR them in once per column
//! ([`cubarium_rules::water::marks`]): no global lock and no atomic per transfer. Nothing is
//! merged at the tick barrier: the columns are the merge.
//!
//! # Versions
//!
//! A reader's query **seals** the pending marks into a new version (if any are pending) and
//! answers from the ring of sealed versions ([`WaterJournal::changes_since`]). The tick pays
//! for marking only; sealing (one pass over the column words, ~1 MiB on a 512² world) is
//! paid by the reader, on its own thread, under the journal's lock. A version is a count of
//! seals, not of ticks. Each journal has a runtime identity ([`WaterJournal::id`]): a world
//! built, decoded, cloned, resized or replaced has a fresh one, so a reader keyed on
//! `(id, version)` never applies a delta to the wrong water. The ring keeps the last
//! [`JOURNAL_VERSIONS`] seals; a reader further behind gets `None` and reads everything, as
//! every reader did before the journal.
//!
//! **A cache, not state:** never serialized, compares equal whatever it holds. The save format
//! is unchanged.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU16};

use cubarium_rules::water::Marks;
use cubarium_rules::wrap::Wrap;

use crate::Config;

/// The tile edge, in cells: the GPU water volume's brick.
pub const BRICK: u32 = 8;

/// The sealed versions the ring keeps. A cache size: a reader more than this many seals
/// behind reads everything once. Every reader's query seals, so two readers at 20 and 2 Hz
/// put about 11 versions between the slow one's queries; 64 leaves room for more readers.
/// At most 16 KiB a version on a 512 × 256 × 512 world (1 MiB full), less on smaller ones.
pub const JOURNAL_VERSIONS: usize = 64;

/// **The dense share**: when more than this fraction of a world's bricks changed, the
/// answer says [`TileChanges::is_dense`], and a reader sends the whole field instead of
/// keyed tiles (Astra: "once updates are dense, send contiguous tiles or a complete field").
/// A quarter is where the GPU volume already switches to a whole upload
/// (`cubarium_gpu::voxel`, more than ¼ of bricks owed). A transport threshold, not a knob.
pub const DENSE_SHARE: f64 = 0.25;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn fresh_id() -> u64 {
    NEXT_ID.fetch_add(1, Relaxed)
}

/// The shape a journal was fitted to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Shape {
    width: u32,
    depth: u32,
    height: u32,
    wrap_z: bool,
}

impl Shape {
    fn of(c: &Config) -> Shape {
        Shape { width: c.width, depth: c.depth, height: c.height, wrap_z: c.topology.wraps_z() }
    }

    fn plane(&self) -> usize {
        self.width as usize * self.depth as usize
    }

    /// `log2` of the rows per band: the least that fits the height in 32 bands, and at least
    /// a brick.
    fn shift(&self) -> u32 {
        let mut s = BRICK.trailing_zeros();
        while self.height > 0 && ((self.height - 1) >> s) >= 32 {
            s += 1;
        }
        s
    }

    /// Bricks along `x`, `y`, `z`.
    fn bricks(&self) -> (usize, usize, usize) {
        (
            self.width.div_ceil(BRICK) as usize,
            self.height.div_ceil(BRICK) as usize,
            self.depth.div_ceil(BRICK) as usize,
        )
    }

    fn wrap(&self) -> Wrap {
        Wrap { width: self.width, depth: self.depth, wrap_z: self.wrap_z }
    }
}

/// One sealed version's bricks.
#[derive(Debug)]
enum Entry {
    /// One bit per brick, in `(by · bz_n + bz) · bx_n + bx` order (the world's own index
    /// order, in bricks).
    Bricks(Vec<u64>),
    /// Everything (the whole channel was rewritten).
    All,
}

#[derive(Debug, Default)]
struct History {
    /// Seals so far.
    version: u64,
    /// The oldest version a reader may ask from: the ring holds every seal after it.
    floor: u64,
    ring: VecDeque<(u64, Entry)>,
    /// Bricks a seal is built in, reused.
    scratch: Vec<u32>,
}

/// Only present between discovery and exchange. A wholesale rewrite invalidates the list.
#[derive(Debug)]
struct AfterFallWrites(Mutex<Option<Vec<usize>>>);

impl cubarium_rules::water::marks::ColumnWrites for AfterFallWrites {
    fn record(&self, col: usize) {
        if let Some(cols) = self.0.lock().unwrap().as_mut() {
            cols.push(col);
        }
    }
}

/// **One channel's change journal** ([`crate::water_journal`]).
#[derive(Debug)]
pub struct WaterJournal {
    id: u64,
    shape: Shape,
    shift: u32,
    /// Pending marks: band bits per column ([`Marks`]).
    cols: Vec<AtomicU32>,
    /// Free water only. Independent of render journal seals, unfitted on load and clone.
    written: Vec<AtomicU16>,
    after_fall: Option<AfterFallWrites>,
    /// A pending "everything changed".
    all: AtomicBool,
    /// At least one column was marked since the last seal.
    pending: AtomicBool,
    history: Mutex<History>,
}

impl Default for WaterJournal {
    fn default() -> WaterJournal {
        WaterJournal {
            id: fresh_id(),
            shape: Shape::default(),
            shift: 0,
            cols: Vec::new(),
            written: Vec::new(),
            after_fall: None,
            all: AtomicBool::new(false),
            pending: AtomicBool::new(false),
            history: Mutex::new(History::default()),
        }
    }
}

/// A clone is a different journal: a fresh identity, unfitted (see the module doc).
impl Clone for WaterJournal {
    fn clone(&self) -> WaterJournal {
        WaterJournal::default()
    }
}

/// A journal compares equal whatever it holds: a cache of the write history.
impl PartialEq for WaterJournal {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl WaterJournal {
    /// The runtime identity: changes whenever the journal can no longer vouch for a reader's
    /// version (built, decoded, cloned, refitted or reset).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Whether the journal records for a world of `config`'s shape.
    pub fn fits(&self, config: &Config) -> bool {
        !self.cols.is_empty() && self.shape == Shape::of(config)
    }

    /// Record for a world of `config`'s shape from now on. A change of shape starts afresh
    /// under a new identity; the same shape keeps everything.
    pub fn fit(&mut self, config: &Config) {
        if self.fits(config) {
            return;
        }
        let shape = Shape::of(config);
        *self = WaterJournal::default();
        if shape.plane() == 0 || shape.height == 0 {
            return;
        }
        self.shape = shape;
        self.shift = shape.shift();
        self.cols = (0..shape.plane()).map(|_| AtomicU32::new(0)).collect();
    }

    /// Forget everything: a new identity, so every reader reads everything once. For a
    /// wholesale replacement of the channel's values.
    pub fn reset(&mut self) {
        self.id = fresh_id();
        let h = self.history.get_mut().unwrap_or_else(|e| e.into_inner());
        h.ring.clear();
        h.version = 0;
        h.floor = 0;
        for c in &self.cols {
            c.store(0, Relaxed);
        }
        self.all.store(false, Relaxed);
        self.pending.store(false, Relaxed);
        self.written.clear();
        self.after_fall = None;
    }

    /// The marks the column phases write ([`Marks`]); nothing while unfitted.
    pub fn marks(&self) -> Marks<'_> {
        if self.cols.is_empty() {
            Marks::none()
        } else {
            let marks = Marks::new(&self.cols, self.shift, self.shape.height as usize)
                .track(&self.written)
                .notify_pending(&self.pending);
            match &self.after_fall {
                Some(writes) => marks.listen(writes),
                None => marks,
            }
        }
    }

    /// Mark a change of cell `i` (`Config::index` order).
    #[inline]
    pub fn mark_cell(&self, i: usize) {
        let plane = self.shape.plane();
        if plane == 0 {
            return;
        }
        let (col, y) = (i % plane, i / plane);
        if y < self.shape.height as usize {
            self.marks().mark(col, y);
        }
    }

    /// Mark a change anywhere in rows `lo..=hi` of column `col`.
    #[inline]
    pub fn mark_rows(&self, col: usize, lo: u32, hi: u32) {
        if col < self.cols.len() {
            let m = self.marks();
            m.put(col, m.span(lo as usize, hi as usize));
        }
    }

    /// Mark everything.
    pub fn mark_all(&self) {
        if let Some(writes) = &self.after_fall {
            *writes.0.lock().unwrap() = None;
        }
        self.all.store(true, Relaxed);
        for col in &self.written { col.store(Marks::WRITTEN, Relaxed); }
    }

    /// Seal the pending marks into a new version, if there are any; the version now.
    fn seal(&self, h: &mut History) -> u64 {
        let all = self.all.load(Relaxed);
        if !all && !self.pending.load(Relaxed) {
            return h.version;
        }
        self.all.store(false, Relaxed);
        self.pending.store(false, Relaxed);
        let shape = self.shape;
        let (bx_n, by_n, bz_n) = shape.bricks();
        // Per brick column, the band bits of its columns and their face neighbours.
        let acc = &mut h.scratch;
        acc.clear();
        acc.resize(bx_n * bz_n, 0);
        let mut any = false;
        if !all {
            let wrap = shape.wrap();
            let width = shape.width as usize;
            for (z, row) in self.cols.chunks(width.max(1)).enumerate() {
                let bz = z / BRICK as usize;
                // All columns of this row have the same z neighbours. Only a
                // different brick row can add anything to the owning brick.
                let neighbour_row = |dz| wrap.step(0, z as u32, 0, dz)
                    .map(|(_, nz)| nz as usize / BRICK as usize).filter(|&nz| nz != bz);
                let neighbours = [neighbour_row(-1), neighbour_row(1)];
                for (bx, run) in row.chunks(BRICK as usize).enumerate() {
                    let mut own = 0;
                    for (x, word) in run.iter().enumerate() {
                        if word.load(Relaxed) == 0 { continue; }
                        let bits = word.swap(0, Relaxed);
                        own |= bits;
                        // Only the two endpoints have an x neighbour outside
                        // the run, including the ends of a partial final brick.
                        if x == 0 {
                            let left = if bx == 0 { bx_n - 1 } else { bx - 1 };
                            acc[bz * bx_n + left] |= bits;
                        }
                        if x + 1 == run.len() {
                            let right = if bx + 1 == bx_n { 0 } else { bx + 1 };
                            acc[bz * bx_n + right] |= bits;
                        }
                    }
                    if own != 0 {
                        any = true;
                        acc[bz * bx_n + bx] |= own;
                        for nz in neighbours.into_iter().flatten() {
                            acc[nz * bx_n + bx] |= own;
                        }
                    }
                }
            }
        } else {
            for word in &self.cols {
                if word.load(Relaxed) != 0 {
                    word.store(0, Relaxed);
                }
            }
        }
        if !all && !any {
            return h.version;
        }
        let entry = if all {
            Entry::All
        } else {
            let mut bits = vec![0u64; (bx_n * by_n * bz_n).div_ceil(64)];
            // Brick rows per band: a band is `1 << shift` rows, a brick 8.
            let per = 1usize << (self.shift - BRICK.trailing_zeros());
            for (bcol, &bands) in acc.iter().enumerate() {
                let mut b = bands;
                while b != 0 {
                    let band = b.trailing_zeros() as usize;
                    b &= b - 1;
                    for by in band * per..((band + 1) * per).min(by_n) {
                        let t = by * bx_n * bz_n + bcol;
                        bits[t / 64] |= 1u64 << (t % 64);
                    }
                }
            }
            Entry::Bricks(bits)
        };
        h.version += 1;
        if h.ring.len() == JOURNAL_VERSIONS
            && let Some((v, _)) = h.ring.pop_front()
        {
            h.floor = v;
        }
        h.ring.push_back((h.version, entry));
        h.version
    }

    /// **The key** `(identity, version)` now, every write so far sealed into the version: what
    /// a reader stores beside the values it has just read in full.
    ///
    /// Seal and read only on a **stable world**: between ticks, after the water workers have
    /// joined. The marks are `Relaxed` atomics and the history lock orders the journal, not
    /// the water values, so the join is what makes the values read and the marks sealed
    /// agree. Neither [`WaterJournal::key`] nor [`WaterJournal::changes_since`] is a snapshot
    /// taken mid-tick.
    pub fn key(&self) -> (u64, u64) {
        let mut h = self.history.lock().unwrap_or_else(|e| e.into_inner());
        (self.id, self.seal(&mut h))
    }

    /// **The bricks changed since key `since`** (a [`WaterJournal::key`] or a
    /// [`TileChanges::key`] this journal gave), up to the key the answer names (every write
    /// so far is sealed first). `None` when the journal cannot say — another identity (a
    /// rebuilt, decoded, cloned or replaced channel), unfitted, a version ahead of it or older
    /// than the ring holds: read everything and take [`WaterJournal::key`] again.
    pub fn changes_since(&self, since: (u64, u64)) -> Option<TileChanges> {
        let (id, v) = since;
        if self.cols.is_empty() || id != self.id {
            return None;
        }
        let mut h = self.history.lock().unwrap_or_else(|e| e.into_inner());
        let now = self.seal(&mut h);
        if v > now || v < h.floor {
            return None;
        }
        let (bx_n, by_n, bz_n) = self.shape.bricks();
        let total = bx_n * by_n * bz_n;
        let mut out = TileChanges {
            id: self.id,
            version: now,
            bricks: (bx_n as u32, by_n as u32, bz_n as u32),
            bits: vec![0u64; total.div_ceil(64)],
            count: 0,
            all: false,
        };
        for (ver, e) in h.ring.iter().rev() {
            if *ver <= v {
                break;
            }
            match e {
                Entry::All => {
                    out.all = true;
                    break;
                }
                Entry::Bricks(b) => {
                    for (o, w) in out.bits.iter_mut().zip(b) {
                        *o |= w;
                    }
                }
            }
        }
        if out.all {
            out.bits.iter_mut().for_each(|w| *w = u64::MAX);
            if total % 64 != 0
                && let Some(last) = out.bits.last_mut()
            {
                *last = (1u64 << (total % 64)) - 1;
            }
        }
        out.count = out.bits.iter().map(|w| w.count_ones() as usize).sum();
        Some(out)
    }
}

/// What a journal answers ([`WaterJournal::changes_since`]): the bricks changed, and the
/// version it answers up to — the reader's next `since`.
#[derive(Clone, Debug, PartialEq)]
pub struct TileChanges {
    /// The journal's identity.
    pub id: u64,
    /// The version this answer runs to.
    pub version: u64,
    /// Bricks along `x`, `y`, `z`.
    pub bricks: (u32, u32, u32),
    bits: Vec<u64>,
    count: usize,
    all: bool,
}

impl TileChanges {
    /// The key this answer runs to: the reader's next `since`.
    pub fn key(&self) -> (u64, u64) {
        (self.id, self.version)
    }

    /// How many bricks are marked.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Whether the whole channel was rewritten (every brick is marked).
    pub fn is_all(&self) -> bool {
        self.all
    }

    /// Whether more than [`DENSE_SHARE`] of the bricks changed: send the whole field.
    pub fn is_dense(&self) -> bool {
        let (x, y, z) = self.bricks;
        let total = x as usize * y as usize * z as usize;
        self.all || self.count as f64 > DENSE_SHARE * total as f64
    }

    /// Whether brick `(bx, by, bz)` is marked.
    #[inline]
    pub fn contains(&self, bx: u32, by: u32, bz: u32) -> bool {
        let (nx, ny, nz) = self.bricks;
        if bx >= nx || by >= ny || bz >= nz {
            return false;
        }
        let t = (by as usize * nz as usize + bz as usize) * nx as usize + bx as usize;
        self.bits[t / 64] >> (t % 64) & 1 != 0
    }

    /// Whether the brick holding cell `(x, y, z)` is marked.
    #[inline]
    pub fn contains_cell(&self, x: u32, y: u32, z: u32) -> bool {
        self.contains(x / BRICK, y / BRICK, z / BRICK)
    }

    /// Whether any brick of the `edge`³-cell chunk `(cx, cy, cz)` is marked (`edge` a
    /// multiple of [`BRICK`]: 16 for the mesher's and the feed's chunks).
    pub fn chunk_contains(&self, edge: u32, cx: u32, cy: u32, cz: u32) -> bool {
        let k = (edge / BRICK).max(1);
        (0..k).any(|dy| (0..k).any(|dz| (0..k).any(|dx| self.contains(cx * k + dx, cy * k + dy, cz * k + dz))))
    }

    /// Every marked brick `(bx, by, bz)`, in index order (`y`, then `z`, then `x`).
    pub fn iter(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        let (nx, _, nz) = self.bricks;
        let (nx, nz) = (nx as usize, nz as usize);
        self.bits.iter().enumerate().flat_map(move |(w, &word)| {
            let mut b = word;
            std::iter::from_fn(move || {
                if b == 0 {
                    return None;
                }
                let t = w * 64 + b.trailing_zeros() as usize;
                b &= b - 1;
                Some(((t % nx) as u32, (t / (nx * nz)) as u32, ((t / nx) % nz) as u32))
            })
        })
    }
}

/// **The world's free water**: the per-cell fills (`Config::index` order, fractions of a
/// cell's void volume) and their change journal ([`crate::water_journal`]). Reads go
/// through `Deref` to `[f64]`; writes use the methods below. Single-cell writes mark
/// automatically; a phase handed a mutable slice must explicitly record its changes:
///
/// - [`FreeWater::set`] for one cell;
/// - [`FreeWater::split_mut`] hands a phase the cells and the [`Marks`] it must write;
/// - [`FreeWater::replace`] and [`FreeWater::resize`] rewrite the array and reset the
///   journal;
/// - [`FreeWater::swap_cells`] and [`FreeWater::cells_unjournaled`] are the overlapped tick's
///   lend, which moves the same values between a world and its read copy (`crate::lend`):
///   not a change of the world's water, so not marked.
///
/// Serialized as the bare array (`#[serde(transparent)]`): the save format is unchanged.
///
/// A clone copies only the dry array's wet pages ([`sparse_copy`], TICK-TAILS): the copy is
/// the same cells, bit for bit.
#[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct FreeWater {
    cells: Vec<f64>,
    #[serde(skip)]
    journal: WaterJournal,
    #[serde(skip)]
    log: CellLog,
}

/// **The cells [`FreeWater::set`] wrote, exactly** (GPU-WATER-FIX): the GPU water leg's upload
/// of the CPU's writes, which the journal's bricks over-send by a hundredfold (a brick and its
/// face neighbours for every write; the lake drain alone writes tens of thousands of columns a
/// tick). Off until [`FreeWater::log_restart`]; spoilt (the reader falls back to the bricks) by
/// any write that does not go through `set` — the column phases' `split_mut`, a replace, a
/// resize — or by more than [`LOG_CAP`] cells. A cache like the journal: never saved, never
/// compared, not carried by a clone.
#[derive(Debug, Default)]
struct CellLog {
    on: bool,
    ok: bool,
    cells: Vec<u32>,
}

/// The most cells a [`CellLog`] holds before it gives up for the bricks.
pub const LOG_CAP: usize = 1 << 21;

impl Clone for CellLog {
    fn clone(&self) -> CellLog {
        CellLog::default()
    }
}

impl PartialEq for CellLog {
    fn eq(&self, _: &CellLog) -> bool {
        true
    }
}

impl Clone for FreeWater {
    fn clone(&self) -> FreeWater {
        FreeWater { cells: sparse_copy(&self.cells), journal: self.journal.clone(), log: self.log.clone() }
    }
}

/// Cells per block of [`sparse_copy`]: one 4 KiB page of `f64`s.
pub const COPY_BLOCK: usize = 512;

/// **A copy of `cells` that writes only the blocks holding a nonzero bit** (TICK-TAILS): the
/// copy starts as zeroed memory, which the allocator takes from the system as untouched pages
/// for an array this size, and only the [`COPY_BLOCK`]s with any bit set are written into it.
/// A world's free water is dry nearly everywhere, so a save's copy reads the array once and
/// writes a few percent of it, where a plain copy wrote all of it and touched every page.
/// The result is `cells`, bit for bit (a `-0.0` is a set bit, and is copied).
pub fn sparse_copy(cells: &[f64]) -> Vec<f64> {
    let mut out = vec![0.0f64; cells.len()];
    for (dst, src) in out.chunks_mut(COPY_BLOCK).zip(cells.chunks(COPY_BLOCK)) {
        // An OR over the block's bits (no early exit, so it vectorises).
        if src.iter().fold(0u64, |a, v| a | v.to_bits()) != 0 {
            dst.copy_from_slice(src);
        }
    }
    out
}

/// The blocks [`sparse_copy`] writes for `cells`: what a clone of the free water copies.
pub fn sparse_copy_blocks(cells: &[f64]) -> usize {
    cells.chunks(COPY_BLOCK).filter(|src| src.iter().fold(0u64, |a, v| a | v.to_bits()) != 0).count()
}

impl std::ops::Deref for FreeWater {
    type Target = [f64];
    #[inline(always)]
    fn deref(&self) -> &[f64] {
        &self.cells
    }
}

impl From<Vec<f64>> for FreeWater {
    fn from(cells: Vec<f64>) -> FreeWater {
        FreeWater { cells, journal: WaterJournal::default(), log: CellLog::default() }
    }
}

impl FreeWater {
    /// The change journal.
    pub fn journal(&self) -> &WaterJournal {
        &self.journal
    }

    /// Fit the journal to `config`'s shape ([`WaterJournal::fit`]).
    pub(crate) fn fit(&mut self, config: &Config) {
        self.journal.fit(config);
    }

    pub(crate) fn watch_after_fall(&mut self) {
        self.journal.after_fall = Some(AfterFallWrites(Mutex::new(Some(Vec::new()))));
    }

    /// None if cloned or invalidated since the fall. The exchange then covers the plane.
    pub(crate) fn take_after_fall(&mut self) -> Option<Vec<usize>> {
        self.journal.after_fall.take()?.0.into_inner().unwrap()
    }

    pub(crate) fn track_sleep(&mut self, force_written: bool) {
        if force_written {
            self.journal.written.clear();
        } else {
            self.journal.written.resize_with(self.journal.cols.len(), || AtomicU16::new(Marks::WRITTEN));
        }
    }

    /// Set cell `i` to `v`, marking it when the value changes.
    #[inline]
    pub(crate) fn set(&mut self, i: usize, v: f64) {
        let c = &mut self.cells[i];
        if c.to_bits() != v.to_bits() {
            *c = v;
            self.journal.mark_cell(i);
            if self.log.on {
                if self.log.cells.len() < LOG_CAP {
                    self.log.cells.push(i as u32);
                } else {
                    self.log.ok = false;
                }
            }
        }
    }

    /// The cells to write and the marks every write must make: for the column phases.
    #[inline]
    pub(crate) fn split_mut(&mut self) -> (&mut [f64], Marks<'_>) {
        self.log.ok = false;
        (&mut self.cells, self.journal.marks())
    }

    /// GPU upload quantization can rewrite fills without producing renderer marks. The
    /// next CPU sleep check must read the columns again, including on a standalone upload.
    pub(crate) fn cells_for_gpu_snap(&mut self) -> &mut [f64] {
        self.journal.written.clear();
        self.journal.after_fall = None;
        self.log.ok = false;
        &mut self.cells
    }

    /// Start (or clear) the cell log ([`CellLog`]): from here every [`FreeWater::set`] is listed.
    pub(crate) fn log_restart(&mut self) {
        self.log.on = true;
        self.log.ok = true;
        self.log.cells.clear();
    }

    /// The cells set since [`FreeWater::log_restart`] (with repeats), if every write since went
    /// through `set`; the log is then empty and spoilt until the next restart.
    pub(crate) fn log_take(&mut self) -> Option<Vec<u32>> {
        let ok = self.log.on && self.log.ok && self.cells.len() <= u32::MAX as usize;
        self.log.ok = false;
        let cells = std::mem::take(&mut self.log.cells);
        ok.then_some(cells)
    }

    /// Replace every cell with `cells`: the journal starts afresh.
    pub(crate) fn replace(&mut self, cells: Vec<f64>) {
        self.cells = cells;
        self.journal.reset();
        self.log.ok = false;
    }

    /// Resize to `n` cells, new cells dry: the journal starts afresh when the length moves.
    #[cfg_attr(not(feature = "profile"), allow(dead_code))]
    pub(crate) fn resize(&mut self, n: usize) {
        if self.cells.len() != n {
            self.cells.resize(n, 0.0);
            self.journal.reset();
            self.log.ok = false;
        }
    }

    /// Forget this channel's history under a new identity ([`WaterJournal::reset`]): the
    /// values were replaced by a route that marks nothing, such as the lend's swap into a
    /// read copy.
    pub(crate) fn reset_journal(&mut self) {
        self.journal.reset();
        self.log.ok = false;
    }

    /// Swap the cells, not the journals, with `other`: the overlapped tick's lend.
    pub(crate) fn swap_cells(&mut self, other: &mut FreeWater) {
        std::mem::swap(&mut self.cells, &mut other.cells);
    }

    /// The cells, written without marking: **only** for the lend's restore, which copies back
    /// the values the world already held ([`crate::lend`]).
    pub(crate) fn cells_unjournaled(&mut self) -> &mut [f64] {
        &mut self.cells
    }

    /// The cells as a plain array, for a caller building another world's water.
    pub fn to_vec(&self) -> Vec<f64> {
        self.cells.clone()
    }
}

impl crate::memory::HeapBytes for FreeWater {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        r.vec(p, &self.cells);
        self.journal.heap_bytes(r, &crate::memory::child(p, "journal"));
    }
}

impl crate::memory::HeapBytes for WaterJournal {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        r.vec(&crate::memory::child(p, "cols"), &self.cols);
        r.vec(&crate::memory::child(p, "written"), &self.written);
    }
}

#[cfg(test)]
mod sparse_copy_tests {
    use super::*;

    /// A clone of the free water is its cells bit for bit, whatever they hold and wherever:
    /// the first and last cell, a block's edges, a short last block, `-0.0`, a subnormal, NaN.
    #[test]
    fn a_clone_is_the_cells_bit_for_bit() {
        let n = 5 * COPY_BLOCK + 7;
        let mut cells = vec![0.0f64; n];
        let marks = [
            (0, 0.5),
            (COPY_BLOCK - 1, -0.0),
            (COPY_BLOCK, f64::MIN_POSITIVE / 4.0),
            (3 * COPY_BLOCK + 100, f64::NAN),
            (n - 1, 1.0),
        ];
        for (i, v) in marks {
            cells[i] = v;
        }
        let water = FreeWater::from(cells.clone());
        let copy = water.clone();
        assert_eq!(copy.len(), n);
        assert!(copy.iter().zip(&cells).all(|(a, b)| a.to_bits() == b.to_bits()), "every cell's bits");
        // Blocks 0, 1, 3 and the short last one hold a set bit; block 2 and 4 are dry.
        assert_eq!(sparse_copy_blocks(&cells), 4);
    }

    /// A dry array writes no block; a wet one writes every block.
    #[test]
    fn the_copy_writes_only_the_wet_blocks() {
        let dry = vec![0.0f64; 8 * COPY_BLOCK];
        assert_eq!(sparse_copy_blocks(&dry), 0);
        assert!(sparse_copy(&dry).iter().all(|v| v.to_bits() == 0));
        let wet = vec![0.25f64; 8 * COPY_BLOCK + 1];
        assert_eq!(sparse_copy_blocks(&wet), 9);
        assert_eq!(sparse_copy(&wet), wet);
        assert!(sparse_copy(&[]).is_empty());
    }
}
