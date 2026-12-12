//! APP-STALL-2: **the emitter table's CPU lists, kept as stands change** instead of rebuilt
//! from every changing stand each frame (`LifeFeed::record_emit_table`).
//!
//! The table's GPU passes run every frame (a cell's size follows the frame clock), but what
//! they are given depends only on the stands: the changing stands whose cells move (or that
//! carry a moving capture), the cells they draw, and the claim pages their halos touch. On
//! World 5 about 30,000 stands are changing at any time and rebuilding those lists cost
//! 6.5 ms a frame (25 ms in a flood) of the presenter's time. Here each slot's part is
//! counted once and taken out again just before anything it depends on changes
//! ([`LifeFeed::emit_touch`]); the next table counts the changed slots again. The lists the
//! GPU reads are the same values, in the same order, as the whole rebuild gives.
//!
//! What a slot's part depends on, and where each changes: its record and whether it is
//! changing (`set_slot`), whether it carries a moving capture (`plan_captures`), its halo
//! (`PlantRanges::update`, called from `plan_update`), its model and cell count
//! (`set_shapes`, for the slots whose shapes arrive). Every one of those calls
//! [`LifeFeed::emit_touch`] first.
use super::*;
use std::sync::Arc;

const CHUNK: usize = 4096;

/// Per brick, how many listed slots' halos hold it: dense, in chunks behind `Arc`s so a
/// revision's back copy shares them until it writes one.
#[derive(Clone, Default)]
pub(super) struct Counts {
    chunks: Vec<Arc<Vec<u32>>>,
}

impl Counts {
    /// Count one more; whether the brick was not held before.
    pub(super) fn add(&mut self, b: u32) -> bool {
        let b = b as usize;
        if self.chunks.len() <= b / CHUNK {
            self.chunks.resize_with(b / CHUNK + 1, || Arc::new(vec![0; CHUNK]));
        }
        let n = &mut Arc::make_mut(&mut self.chunks[b / CHUNK])[b % CHUNK];
        *n += 1;
        *n == 1
    }

    /// Count one fewer; whether the brick is now held by none.
    pub(super) fn remove(&mut self, b: u32) -> bool {
        let b = b as usize;
        let n = &mut Arc::make_mut(&mut self.chunks[b / CHUNK])[b % CHUNK];
        debug_assert!(*n > 0, "a brick or column counted out more than in");
        *n -= 1;
        *n == 0
    }
}

/// The emitter table's lists (module header).
#[derive(Clone, Default)]
pub(super) struct EmitIndex {
    /// Each listed slot, with the cells its record draws at most (`LifeFeed::cells_of`).
    jobs: BTreeMap<u32, u64>,
    /// The sum of `jobs`' cells.
    cells: u64,
    halo: Counts,
    /// A bit per brick with a positive halo count, in the order the GPU needs.
    held: Vec<u64>,
    /// Slots whose part is not counted: changed since the last table.
    dirty: BTreeSet<u32>,
    /// Everything is to be counted again (made, or a new shape library).
    whole: bool,
    /// The listed slots changed since `job_list` was made.
    jobs_moved: bool,
    /// A brick entered or left the halos since `edge_list` was made.
    halo_moved: bool,
    /// `PlantRanges::page_epoch` when `edge_list` was made.
    pages_at: u64,
    /// The lists as the GPU reads them, made again only when they change, with their buffers.
    job_list: Arc<Vec<u32>>,
    edge_list: Arc<Vec<[u32; 4]>>,
    job_buf: Option<wgpu::Buffer>,
    edge_buf: Option<wgpu::Buffer>,
}

/// What [`LifeFeed::emit_lists`] hands the table's passes.
pub(super) struct EmitLists {
    pub jobs: usize,
    pub cells: u64,
    pub edges: usize,
    pub job_buf: Option<wgpu::Buffer>,
    pub edge_buf: Option<wgpu::Buffer>,
}

impl EmitIndex {
    pub(super) fn new() -> EmitIndex {
        EmitIndex { whole: true, jobs_moved: true, halo_moved: true, pages_at: u64::MAX, ..EmitIndex::default() }
    }
}

impl LifeFeed {
    /// Whether slot `slot` belongs in the emitter table's jobs: changing, and its cells move
    /// or it carries a moving capture.
    fn emit_listed(&self, slot: u32) -> bool {
        self.changing.contains_key(&slot)
            && (self.moving_captures.contains(&slot) || ranges::moving(&self.models, &self.record(slot)))
    }

    /// **Before anything slot `slot`'s part depends on changes**: its part is taken out of
    /// the lists (as they were counted) and it is counted again at the next table.
    pub(super) fn emit_touch(&mut self, slot: u32) {
        let ix = &mut self.emit;
        if ix.whole || !ix.dirty.insert(slot) {
            return;
        }
        if let Some(cells) = ix.jobs.remove(&slot) {
            ix.cells -= cells;
            ix.jobs_moved = true;
            self.ranges.each_halo(slot, |b| {
                if ix.halo.remove(b) {
                    ix.held[b as usize / 64] &= !(1 << (b % 64));
                    ix.halo_moved = true;
                }
            });
        }
    }

    /// Count one slot's part.
    fn emit_count(&mut self, slot: u32) {
        if !self.emit_listed(slot) {
            return;
        }
        let cells = self.cells_of(&self.record(slot));
        let ix = &mut self.emit;
        ix.jobs.insert(slot, cells);
        ix.cells += cells;
        ix.jobs_moved = true;
        self.ranges.each_halo(slot, |b| {
            if ix.halo.add(b) {
                let w = b as usize / 64;
                if w >= ix.held.len() { ix.held.resize(w + 1, 0); }
                ix.held[w] |= 1 << (b % 64);
                ix.halo_moved = true;
            }
        });
    }

    /// **The changed slots counted again** (all of them once the index is made). The
    /// table does it first; a dense revision's back copy does it after each batch, so the
    /// revision's slots are counted over its batches, not all on its publish's frame.
    pub(super) fn emit_settle(&mut self) {
        if std::mem::take(&mut self.emit.whole) {
            let mut slots: Vec<u32> = self.changing.keys().copied().collect();
            slots.sort_unstable();
            self.emit = EmitIndex { whole: false, ..EmitIndex::new() };
            for slot in slots {
                self.emit_count(slot);
            }
        } else {
            for slot in std::mem::take(&mut self.emit.dirty) {
                self.emit_count(slot);
            }
        }
    }

    /// FRAME-TAILS: only these slots counted again, when changed (a staging batch's own; the
    /// whole index made first when it is owed).
    pub(super) fn emit_settle_slots(&mut self, slots: impl Iterator<Item = u32>) {
        if self.emit.whole {
            self.emit_settle();
            return;
        }
        for slot in slots {
            if self.emit.dirty.remove(&slot) {
                self.emit_count(slot);
            }
        }
    }

    /// **The emitter table's lists**: the changed slots counted again, and the job and edge
    /// lists (and their buffers) made again where they changed.
    pub(super) fn emit_lists(&mut self, gpu: &Gpu) -> Result<EmitLists> {
        self.emit_settle();
        let epoch = self.ranges.page_epoch();
        let ix = &mut self.emit;
        if ix.jobs_moved {
            let list: Vec<u32> = ix.jobs.keys().copied().collect();
            ix.job_buf = (!list.is_empty())
                .then(|| filled(gpu, "emit jobs", bytemuck::cast_slice(&list), wgpu::BufferUsages::STORAGE))
                .transpose()?;
            ix.job_list = Arc::new(list);
            // Keep the old list marked dirty if creating its replacement failed.
            ix.jobs_moved = false;
        }
        if ix.halo_moved || ix.pages_at != epoch {
            // Enumerate the halo in ascending order without walking every resident page.
            let mut edges = Vec::with_capacity(ix.edge_list.len().next_power_of_two());
            for (word, &held) in ix.held.iter().enumerate() {
                let mut bits = held;
                while bits != 0 {
                    let b = word as u32 * 64 + bits.trailing_zeros();
                    bits &= bits - 1;
                    for k in 0..self.ranges.page_groups(b) {
                        edges.push([b, k * 64, 0, 0]);
                    }
                }
            }
            ix.edge_buf = (!edges.is_empty())
                .then(|| filled(gpu, "changing plant edge pages", bytemuck::cast_slice(&edges), wgpu::BufferUsages::STORAGE))
                .transpose()?;
            ix.edge_list = Arc::new(edges);
            ix.pages_at = epoch;
            ix.halo_moved = false;
        }
        #[cfg(debug_assertions)]
        self.emit_check_whole();
        let ix = &self.emit;
        Ok(EmitLists {
            jobs: ix.job_list.len(),
            cells: ix.cells,
            edges: ix.edge_list.len(),
            job_buf: ix.job_buf.clone(),
            edge_buf: ix.edge_buf.clone(),
        })
    }

    /// Debug builds: the kept lists equal the whole rebuild from every changing stand (what
    /// the table gathered each frame before APP-STALL-2), so every test that records a table
    /// checks the index.
    #[cfg(debug_assertions)]
    fn emit_check_whole(&self) {
        let mut jobs: Vec<u32> = self.changing.keys().copied().filter(|&s| self.emit_listed(s)).collect();
        jobs.sort_unstable();
        let cells: u64 = jobs.iter().map(|&s| self.cells_of(&self.record(s))).sum();
        let mut touched = Vec::new();
        for &s in &jobs {
            self.ranges.each_halo(s, |b| touched.push(b));
        }
        touched.sort_unstable();
        touched.dedup();
        let mut edges = Vec::new();
        for b in touched {
            if let Some(page) = self.ranges.pages.get(&b) {
                for k in (0..page.range.capacity).step_by(64) {
                    edges.push([b, k, 0, 0]);
                }
            }
        }
        assert_eq!(*self.emit.job_list, jobs, "the kept emitter jobs differ from the whole rebuild");
        assert_eq!(self.emit.cells, cells, "the kept emitter cells differ from the whole rebuild");
        assert!(*self.emit.edge_list == edges, "the kept emitter edge pages differ from the whole rebuild");
    }

    /// The emitter lists as kept: the job slots, the edge page chunks, the cells, and the
    /// job buffer the table binds (tests).
    #[cfg(test)]
    pub(super) fn emit_index_lists(&self) -> (Vec<u32>, Vec<[u32; 4]>, u64, Option<wgpu::Buffer>) {
        let ix = &self.emit;
        (ix.job_list.to_vec(), ix.edge_list.to_vec(), ix.cells, ix.job_buf.clone())
    }
}
