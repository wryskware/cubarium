//! **Change marks** (RB-JOURNAL): where the water drivers record, as they write, which cells
//! of free water they changed, for a host's change journal (`cubarium_voxel::water_journal`).
//!
//! One word per column; bit `b` of column `col`'s word says some row in band `b` (rows
//! `b << shift .. (b + 1) << shift`) of that column may have changed. A write at row `y`
//! marks the bands of rows `y - 1`, `y` and `y + 1` ([`Marks::rows`]), so a tile boundary in
//! `y` is crossed in both directions: whoever reads a cell's face neighbour above or below
//! finds that neighbour's band marked too. The host adds the `x` and `z` neighbours when it
//! seals the marks into tiles.
//!
//! **How the pool writes them.** A driver accumulates a column's bits in a local word while
//! it works the column, then ORs them in once ([`Marks::put`]): one relaxed load per column
//! per phase, and a `fetch_or` only when it adds a bit the word did not already have. Every
//! column phase hands each column to one task, so that `fetch_or` is never contended; it
//! stays correct if two tasks ever did share a column. No global lock, no atomic per
//! transfer.
//!
//! [`Marks::none`] marks nothing: what a caller without a journal (a test, a trial driver)
//! passes.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU16};
use core::sync::atomic::Ordering::Relaxed;

const FALL: u16 = 1;
const POOL: u16 = 2;
// Upper bits hold the only row written since the pool summary, plus one.
// Zero means unknown. Rows too high to fit always take the full check.
const ROW_SHIFT: u32 = 2;

/// A host collecting the columns written between two water passes.
pub trait ColumnWrites: Sync {
    fn record(&self, col: usize);
}

/// One word per column of band bits, shared by a phase's tasks ([`crate::water::marks`]).
#[derive(Clone, Copy)]
pub struct Marks<'a> {
    cols: &'a [AtomicU32],
    written: &'a [AtomicU16],
    listener: Option<&'a dyn ColumnWrites>,
    pending: Option<&'a AtomicBool>,
    /// `log2` of the rows per band.
    shift: u32,
    /// The world's height in rows (the last row is `height - 1`).
    height: usize,
}

impl Marks<'static> {
    /// Marks nothing.
    pub const fn none() -> Marks<'static> {
        Marks { cols: &[], written: &[], listener: None, pending: None, shift: 0, height: 0 }
    }
}

impl<'a> Marks<'a> {
    /// Initial state for a new or invalidated sleep tracker.
    pub const WRITTEN: u16 = FALL | POOL;

    /// Over `cols` (one word per column), bands of `1 << shift` rows, a world `height` rows
    /// tall. `(height - 1) >> shift` must be under 32.
    pub fn new(cols: &'a [AtomicU32], shift: u32, height: usize) -> Marks<'a> {
        assert!(height == 0 || ((height - 1) >> shift) < 32, "a column's bands must fit one word");
        Marks { cols, written: &[], listener: None, pending: None, shift, height }
    }

    /// Track changes independently of the renderer sealing its journal. Without tracking,
    /// consumers must treat every column as written.
    pub fn track(mut self, written: &'a [AtomicU16]) -> Self {
        debug_assert!(written.is_empty() || written.len() == self.cols.len());
        self.written = written;
        self
    }

    pub fn listen(mut self, listener: &'a dyn ColumnWrites) -> Self {
        self.listener = Some(listener);
        self
    }

    /// Flag the first column marked after a journal seal. The reader clears the flag
    /// only after all writers have joined, when it can seal their marks.
    pub fn notify_pending(mut self, pending: &'a AtomicBool) -> Self {
        self.pending = Some(pending);
        self
    }

    #[inline]
    pub fn tracks_sleep(&self) -> bool {
        !self.written.is_empty()
    }

    /// Whether the fall must check a sleeping column. A write also invalidates its pool
    /// summary, which can outlive the fall check (a sub-tolerance change still shares).
    #[inline]
    pub fn written(&self, col: usize) -> bool {
        self.written.is_empty() || self.written[col].load(Relaxed) & FALL != 0
    }

    /// The fall established that this sleeper has no work until the next write.
    #[inline]
    pub fn checked_fall(&self, col: usize) {
        if !self.written.is_empty() {
            let flag = &self.written[col];
            flag.store(flag.load(Relaxed) & !FALL, Relaxed);
        }
    }

    /// The pool needs the member's current signature and stack.
    #[inline]
    pub fn pool_written(&self, col: usize) -> bool {
        self.written.is_empty() || self.written[col].load(Relaxed) & POOL != 0
    }

    /// True when every fill write since the pool last cached its stack was in this row.
    #[inline]
    pub fn only_row(&self, col: usize, row: u32) -> bool {
        self.written.get(col).is_some_and(|flag| {
            let encoded = u32::from(flag.load(Relaxed) >> ROW_SHIFT);
            encoded != 0 && encoded - 1 == row
        })
    }

    /// The pool cached the current stack and re-anchored the member.
    #[inline]
    pub fn anchored(&self, col: usize) {
        if !self.written.is_empty() {
            let flag = &self.written[col];
            flag.store(flag.load(Relaxed) & FALL, Relaxed);
        }
    }

    /// A fill write or a change of the column's supporting terrain.
    #[inline]
    pub fn disturb(&self, col: usize) {
        if !self.written.is_empty() && self.written[col].load(Relaxed) != Self::WRITTEN {
            self.written[col].store(Self::WRITTEN, Relaxed);
        }
    }

    /// Whether these marks record anything.
    #[inline(always)]
    pub fn is_on(&self) -> bool {
        !self.cols.is_empty()
    }

    /// The bits a change at row `y` sets: the bands of rows `y - 1`, `y` and `y + 1` (clamped
    /// to the world; `y`'s own band is always one of the two ends').
    #[inline(always)]
    pub fn rows(&self, y: usize) -> u32 {
        if self.height == 0 {
            return 0;
        }
        let lo = y.saturating_sub(1);
        let hi = (y + 1).min(self.height - 1);
        (1u32 << (lo >> self.shift)) | (1u32 << (hi >> self.shift))
    }

    /// The bits a change anywhere in rows `lo..=hi` sets: their bands and the rows either
    /// side.
    #[inline]
    pub fn span(&self, lo: usize, hi: usize) -> u32 {
        if self.height == 0 || lo > hi {
            return 0;
        }
        let a = lo.saturating_sub(1) >> self.shift;
        let b = (hi + 1).min(self.height - 1) >> self.shift;
        let top = if b >= 31 { u32::MAX } else { (1u32 << (b + 1)) - 1 };
        top & !((1u32 << a) - 1)
    }

    /// OR `bits` into column `col`'s word.
    #[inline(always)]
    pub fn put(&self, col: usize, bits: u32) {
        if bits == 0 || self.cols.is_empty() {
            return;
        }
        self.disturb(col);
        self.mark_bands(col, bits);
    }

    #[inline]
    fn mark_bands(&self, col: usize, bits: u32) {
        // Renderer bits may already be set when a later pass starts listening.
        if let Some(listener) = self.listener {
            listener.record(col);
        }
        let a = &self.cols[col];
        if a.load(Relaxed) & bits != bits {
            let previous = a.fetch_or(bits, Relaxed);
            if previous == 0 && let Some(pending) = self.pending && !pending.load(Relaxed) {
                pending.store(true, Relaxed);
            }
        }
    }

    /// Mark a change at row `y` of column `col` ([`Marks::rows`]).
    #[inline(always)]
    pub fn mark(&self, col: usize, y: usize) {
        if self.is_on() {
            if let Some(flag) = self.written.get(col) {
                let row = if y < usize::from(u16::MAX >> ROW_SHIFT) {
                    ((y + 1) as u16) << ROW_SHIFT
                } else {
                    0
                };
                // Parallel callers may mark different rows of the same column.
                // Losing the exact row is safe. Losing the other caller's write isn't.
                let mut old = flag.load(Relaxed);
                loop {
                    let keep = old & POOL == 0 || old >> ROW_SHIFT == row >> ROW_SHIFT;
                    let next = Self::WRITTEN | if keep { row } else { 0 };
                    if next == old { break; }
                    match flag.compare_exchange_weak(old, next, Relaxed, Relaxed) {
                        Ok(_) => break,
                        Err(other) => old = other,
                    }
                }
            }
            self.mark_bands(col, self.rows(y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_surface_is_valid_only_for_writes_to_its_own_row() {
        let cols = [AtomicU32::new(0)];
        let flags = [AtomicU16::new(Marks::WRITTEN)];
        let m = Marks::new(&cols, 1, 64).track(&flags);
        m.mark(0, 5);
        assert!(!m.only_row(0, 5)); // Unknown since load.
        m.anchored(0);
        m.mark(0, 5);
        m.mark(0, 5);
        m.checked_fall(0);
        assert!(m.only_row(0, 5));
        assert!(m.pool_written(0));
        assert!(!m.written(0));
        m.mark(0, 4); // Same journal band.
        assert!(!m.only_row(0, 5));
        assert!(!m.only_row(0, 4));
        assert!(m.written(0));
        m.anchored(0);
        m.mark(0, 5);
        m.disturb(0); // Terrain edit, unknown row.
        assert!(!m.only_row(0, 5));
    }

    #[test]
    fn a_row_marks_its_band_and_the_bands_either_side_it_touches() {
        let cols: [AtomicU32; 1] = [AtomicU32::new(0)];
        let m = Marks::new(&cols, 3, 32);
        assert_eq!(m.rows(0), 0b1);
        assert_eq!(m.rows(3), 0b1);
        assert_eq!(m.rows(7), 0b11);
        assert_eq!(m.rows(8), 0b11);
        assert_eq!(m.rows(9), 0b10);
        assert_eq!(m.rows(31), 0b1000);
        assert_eq!(m.span(9, 14), 0b10);
        assert_eq!(m.span(8, 15), 0b111);
        assert_eq!(m.span(0, 31), 0b1111);
        m.mark(0, 8);
        assert_eq!(cols[0].load(Relaxed), 0b11);
        Marks::none().mark(5, 5);
    }
}
