//! A hand-rolled sparse set of cells: the **active set** a phase iterates instead of the
//! grid.
//!
//! Two storages, chosen when the set is built:
//!
//! - **Row masks** ([`CellSet::reset_columns`]): contiguous `u128` words per column,
//!   one per [`crate::world::MASK_ROWS`] rows, with bit `y % MASK_ROWS` set when the
//!   cell at row `y` is a member. The water phases walk a column's rows
//!   straight off its word and keep it as they go, so a phase split across a pool keeps
//!   the set without touching anything another task owns
//!   (`design/handoffs/voxel-water-parallel-2026-09-24.md`). Membership is a bit test;
//!   there is no member list to keep, sort or swap-remove from.
//! - **A member list** ([`CellSet::reset`]): one `Vec` of the members and
//!   one dense slot array over every cell, so `insert`, `remove` and `contains` are all
//!   constant time and the iteration is a linear walk of a small `Vec`. The order is the
//!   order of insertion with swap-removal, which is why every consumer either does
//!   per-cell work or reads the members back ascending ([`CellSet::sorted_into`])
//!   (`design/7_Research/voxel-tick-profile-2026-09-18.md`).
//!
//! **Not serialized.** A set is a cache of what the water arrays already say, so
//! [`World`](crate::World)'s copy is `#[serde(skip)]` and comes back from a snapshot empty
//! and `dirty`; the next step rebuilds it. Equality is therefore **set equality** and not
//! layout equality: two worlds holding the same water compare equal whatever order their
//! sets were built in.

use serde::{Deserialize, Serialize};

/// A set of cell indices with O(1) insert, remove and membership.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct CellSet {
    /// List storage: the members, in insertion order with swap-removal.
    cells: Vec<usize>,
    /// List storage: per cell, its index in `cells` plus one, or zero when it is not a
    /// member.
    slot: Vec<u32>,
    /// Mask storage: contiguous words per column (`index % plane`), with bit
    /// `(index / plane) % MASK_ROWS` in word `(index / plane) / MASK_ROWS`.
    cols: Vec<u128>,
    /// Columns per row when the set keeps row masks; zero for list storage.
    plane: usize,
    /// Words per column, preserving one word for heights up to 128.
    words: usize,
    /// The number of cells the set covers.
    n: usize,
    /// Mask storage: how many members.
    count: usize,
    /// Set when something wrote the water arrays directly — a snapshot, generation, a
    /// resize — so the next step rebuilds instead of trusting the cache.
    dirty: bool,
}

impl Default for CellSet {
    fn default() -> CellSet {
        CellSet {
            cells: Vec::new(),
            slot: Vec::new(),
            cols: Vec::new(),
            plane: 0,
            words: 0,
            n: 0,
            count: 0,
            dirty: true,
        }
    }
}

/// Set equality, not layout equality: the same members in any order are the same set, and a
/// **stale** set carries no information at all, so it equals anything. Two worlds holding
/// the same water are the same world whether or not either of them has built its cache
/// yet — which is what a snapshot round trip compares.
impl PartialEq for CellSet {
    fn eq(&self, other: &CellSet) -> bool {
        if self.dirty || other.dirty {
            return true;
        }
        if self.n != other.n || self.len() != other.len() {
            return false;
        }
        if self.plane != 0 && self.plane == other.plane {
            return self.cols == other.cols;
        }
        (0..self.n).all(|i| self.contains(i) == other.contains(i))
    }
}

impl CellSet {
    /// Become a copy of `other`, reusing this set's buffers (the read copy's per-tick wet
    /// set, [`crate::World::take_readable_from`]). `derive(Clone)`'s `clone_from` would
    /// allocate afresh.
    pub(crate) fn copy_from(&mut self, other: &CellSet) {
        self.cells.clone_from(&other.cells);
        self.slot.clone_from(&other.slot);
        self.cols.clone_from(&other.cols);
        self.plane = other.plane;
        self.words = other.words;
        self.n = other.n;
        self.count = other.count;
        self.dirty = other.dirty;
    }

    /// Whether this set has to be rebuilt before it is trusted: a fresh or decoded world,
    /// or one whose cell count no longer matches.
    pub(crate) fn needs_rebuild(&self, n: usize) -> bool {
        self.dirty || self.n != n
    }

    /// Start again over `n` cells as a member list. The caller fills it.
    #[cfg(test)]
    pub(crate) fn reset(&mut self, n: usize) {
        self.cells.clear();
        self.slot.clear();
        self.slot.resize(n, 0);
        self.cols = Vec::new();
        self.plane = 0;
        self.words = 0;
        self.n = n;
        self.count = 0;
        self.dirty = false;
    }

    /// Start again over `n` cells as per-column row masks of a world with `plane` columns
    /// with contiguous words for each column. The caller fills it.
    pub(crate) fn reset_columns(&mut self, n: usize, plane: usize) {
        debug_assert!(plane > 0);
        self.cells = Vec::new();
        self.slot = Vec::new();
        self.cols.clear();
        self.words = n.div_ceil(plane).div_ceil(crate::world::MASK_ROWS);
        self.cols.resize(plane * self.words, 0);
        self.plane = plane;
        self.n = n;
        self.count = 0;
        self.dirty = false;
    }

    /// The per-column row masks, or `None` for a member list.
    pub(crate) fn columns(&self) -> Option<&[u128]> {
        (self.plane != 0).then_some(&self.cols[..])
    }

    /// The row masks for a phase to keep in place, and the member count it reports back
    /// through [`CellSet::adjust`]. `None` for a member list.
    pub(crate) fn columns_mut(&mut self) -> Option<&mut [u128]> {
        (self.plane != 0).then_some(&mut self.cols[..])
    }

    /// Account for `delta` members a phase added (or, negative, removed) through
    /// [`CellSet::columns_mut`].
    pub(crate) fn adjust(&mut self, delta: isize) {
        self.count = self
            .count
            .checked_add_signed(delta)
            .expect("a set cannot hold fewer than no members");
    }

    /// Row `y` of column `col`, for a set keeping row masks.
    #[inline]
    pub(crate) fn insert_at(&mut self, y: usize, col: usize) {
        let at = col * self.words + y / crate::world::MASK_ROWS;
        let bit = 1u128 << (y % crate::world::MASK_ROWS);
        if self.cols[at] & bit == 0 {
            self.cols[at] |= bit;
            self.count += 1;
        }
    }

    pub(crate) fn contains(&self, i: usize) -> bool {
        if i >= self.n {
            return false;
        }
        if self.plane != 0 {
            let y = i / self.plane;
            let at = (i % self.plane) * self.words + y / crate::world::MASK_ROWS;
            return (self.cols[at] >> (y % crate::world::MASK_ROWS)) & 1 != 0;
        }
        self.slot[i] != 0
    }

    pub(crate) fn insert(&mut self, i: usize) {
        if i >= self.n {
            return;
        }
        if self.plane != 0 {
            self.insert_at(i / self.plane, i % self.plane);
            return;
        }
        if self.slot[i] != 0 {
            return;
        }
        self.cells.push(i);
        self.slot[i] = self.cells.len() as u32;
    }

    pub(crate) fn remove(&mut self, i: usize) {
        if i >= self.n {
            return;
        }
        if self.plane != 0 {
            let y = i / self.plane;
            let at = (i % self.plane) * self.words + y / crate::world::MASK_ROWS;
            let bit = 1u128 << (y % crate::world::MASK_ROWS);
            if self.cols[at] & bit != 0 {
                self.cols[at] &= !bit;
                self.count -= 1;
            }
            return;
        }
        if self.slot[i] == 0 {
            return;
        }
        let at = self.slot[i] as usize - 1;
        let last = self.cells.pop().expect("a member means a non-empty list");
        if at < self.cells.len() {
            self.cells[at] = last;
            self.slot[last] = at as u32 + 1;
        }
        self.slot[i] = 0;
    }

    /// Insert or remove by a predicate the caller has just made true or false.
    pub(crate) fn set(&mut self, i: usize, member: bool) {
        if member {
            self.insert(i);
        } else {
            self.remove(i);
        }
    }

    pub(crate) fn len(&self) -> usize {
        if self.plane != 0 {
            self.count
        } else {
            self.cells.len()
        }
    }

    /// The members, ascending. Allocates: for tests, the census and cold paths.
    pub(crate) fn members(&self) -> Vec<usize> {
        let (mut bits, mut out) = (Vec::new(), Vec::new());
        self.sorted_into(&mut bits, &mut out);
        out
    }

    /// The members in **ascending index order**, written into `out`, without a comparison
    /// sort. A member list sets one bit of `bits` per member and reads the words back in
    /// order: one pass over the members and one over `n / 64` words, against a sort's
    /// `m log m`. Row masks read row by row across the columns.
    ///
    /// `bits` is scratch the caller keeps between calls and is left all zero again.
    pub(crate) fn sorted_into(&self, bits: &mut Vec<u64>, out: &mut Vec<usize>) {
        out.clear();
        if self.plane != 0 {
            let rows = self.n.div_ceil(self.plane);
            for k in 0..self.words {
                let any = self
                    .cols
                    .chunks_exact(self.words)
                    .fold(0u128, |a, m| a | m[k]);
                for bit in 0..crate::world::MASK_ROWS.min(rows - k * crate::world::MASK_ROWS) {
                    if (any >> bit) & 1 == 0 {
                        continue;
                    }
                    let y = k * crate::world::MASK_ROWS + bit;
                    let base = y * self.plane;
                    for (col, m) in self.cols.chunks_exact(self.words).enumerate() {
                        if (m[k] >> bit) & 1 != 0 && base + col < self.n {
                            out.push(base + col);
                        }
                    }
                }
            }
            return;
        }
        let words = self.slot.len().div_ceil(64);
        if bits.len() != words {
            bits.clear();
            bits.resize(words, 0);
        }
        for &i in &self.cells {
            bits[i >> 6] |= 1u64 << (i & 63);
        }
        for (w, word) in bits.iter_mut().enumerate() {
            let mut b = *word;
            if b == 0 {
                continue;
            }
            *word = 0;
            while b != 0 {
                out.push(w * 64 + b.trailing_zeros() as usize);
                b &= b - 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CellSet;

    /// The sorted read-back is the set, ascending, and leaves its scratch clean for the
    /// next call — including across the removals that scramble the insertion order.
    #[test]
    fn sorted_into_returns_the_members_ascending() {
        let mut set = CellSet::default();
        set.reset(200);
        for i in [150, 3, 64, 63, 199, 0, 128, 77] {
            set.insert(i);
        }
        set.remove(64);
        set.remove(0);
        let (mut bits, mut out) = (Vec::new(), Vec::new());
        set.sorted_into(&mut bits, &mut out);
        assert_eq!(out, [3, 63, 77, 128, 150, 199]);
        assert!(bits.iter().all(|&w| w == 0), "scratch left dirty");
        set.insert(64);
        set.sorted_into(&mut bits, &mut out);
        assert_eq!(out, [3, 63, 64, 77, 128, 150, 199]);
    }

    /// The row-mask storage holds the same set as the list: the same members ascending,
    /// the same count through inserts, repeats and removals, and it compares equal to a
    /// list holding them.
    #[test]
    fn row_masks_hold_the_same_set_as_the_list() {
        let (plane, n) = (7, 7 * 128);
        let (mut list, mut masks) = (CellSet::default(), CellSet::default());
        list.reset(n);
        masks.reset_columns(n, plane);
        for i in [0, 6, 7, 300, 127 * 7 + 6, 63 * 7 + 2, 64 * 7 + 2, 300, 5] {
            list.insert(i);
            masks.insert(i);
        }
        for i in [300, 5, 11] {
            list.remove(i);
            masks.remove(i);
        }
        assert_eq!(masks.len(), list.len());
        assert_eq!(masks.members(), list.members());
        assert_eq!(
            masks.members(),
            [0, 6, 7, 63 * 7 + 2, 64 * 7 + 2, 127 * 7 + 6]
        );
        assert!(masks.contains(127 * 7 + 6) && !masks.contains(300));
        assert_eq!(masks, list);
        masks.insert(8);
        assert_ne!(masks, list);
    }

    #[test]
    fn multiple_words_keep_boundary_rows_in_index_order() {
        for height in [129, 138, 168, 256, 259] {
            let (plane, n) = (3, 3 * height);
            let (mut list, mut masks) = (CellSet::default(), CellSet::default());
            list.reset(n);
            masks.reset_columns(n, plane);
            for y in [0, 126, 127, 128, 129, 254, 255, 256, height - 1] {
                if y >= height {
                    continue;
                }
                for col in 0..plane {
                    list.insert(y * plane + col);
                    masks.insert(y * plane + col);
                }
            }
            for i in [127 * plane + 1, 128 * plane + 2, n - 1] {
                list.remove(i);
                masks.remove(i);
            }
            assert_eq!(masks.len(), list.len());
            assert_eq!(masks.members(), list.members());
            assert_eq!(masks, list);
            assert!((0..n).all(|i| masks.contains(i) == list.contains(i)));
            assert_eq!(
                masks.columns().unwrap().len(),
                plane * height.div_ceil(crate::world::MASK_ROWS)
            );
        }
    }

    /// PATH-S1's `copy_from` (the read copy's wet set, every lend): whatever storage the
    /// destination held, it becomes the source — the same members, count, storage and
    /// trust — and stays a working set of its own afterwards. Catches a field left behind
    /// (a stale storage mode, member count, word count or dirty flag) and buffers shared
    /// with the source.
    #[test]
    fn copy_from_becomes_the_source_in_every_storage() {
        fn list(n: usize, members: &[usize]) -> CellSet {
            let mut s = CellSet::default();
            s.reset(n);
            members.iter().for_each(|&i| s.insert(i));
            s
        }
        fn masks(n: usize, plane: usize, members: &[usize]) -> CellSet {
            let mut s = CellSet::default();
            s.reset_columns(n, plane);
            members.iter().for_each(|&i| s.insert(i));
            s
        }
        let sets = || {
            vec![
                ("list", list(200, &[150, 3, 64, 199, 0])),
                ("one word", masks(7 * 128, 7, &[0, 6, 300, 127 * 7 + 6])),
                ("three words", masks(3 * 300, 3, &[1, 127 * 3, 128 * 3 + 2, 299 * 3 + 1])),
                ("stale", CellSet::default()),
            ]
        };
        for (sname, src) in sets() {
            for (dname, mut dst) in sets() {
                let at = format!("{dname} <- {sname}");
                dst.copy_from(&src);
                assert_eq!(dst.needs_rebuild(src.n), src.needs_rebuild(src.n), "{at}: trust");
                if src.dirty {
                    continue;
                }
                assert_eq!(dst.columns().is_some(), src.columns().is_some(), "{at}: storage");
                assert_eq!(dst.len(), src.len(), "{at}: count");
                assert_eq!(dst.members(), src.members(), "{at}: members");
                assert!((0..src.n).all(|i| dst.contains(i) == src.contains(i)), "{at}: membership");
                // The copy is its own set: editing it leaves the source as it was.
                let before = src.members();
                let fresh = (0..src.n).find(|&i| !src.contains(i)).expect("room");
                let gone = before[0];
                dst.insert(fresh);
                dst.remove(gone);
                assert_eq!(dst.len(), src.len(), "{at}: one in, one out");
                assert!(dst.contains(fresh) && !dst.contains(gone), "{at}: the copy edits");
                assert_eq!(src.members(), before, "{at}: the source is untouched");
            }
        }
    }
}

/// Retained allocation capacities; observation only.
impl crate::memory::HeapBytes for CellSet {
    fn heap_bytes(&self, r: &mut crate::memory::Report, p: &str) {
        use crate::memory::child;
        r.vec(&child(p, "cells"), &self.cells);
        r.vec(&child(p, "slot"), &self.slot);
        r.vec(&child(p, "cols"), &self.cols);
    }
}
