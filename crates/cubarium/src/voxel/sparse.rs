//! A per-voxel grid stored only where it holds something (R3-PACKER).
//!
//! The packer's plant and animal grids ([`super::stand::Stands`], [`super::animal::Animals`])
//! hold a part in a few hundred thousand voxels of tens of millions, so a dense `Vec` per
//! grid spent hundreds of MB on empty cells at 512². [`SparseGrid`] reads and writes the same
//! linear index a dense `Vec` would, but keeps values only in **pages** of [`PAGE`]
//! consecutive indices that hold a non-empty value: a directory entry per page says which
//! page (if any) backs it. A read is two loads, as fast as the dense grid's in practice; a
//! page whose last value goes back to empty returns to a free list, so the memory follows
//! what is stamped now rather than everywhere anything was ever stamped.
//!
//! Both grids index `(z · width + x) · height + y`, so a page is a run of one column's
//! cells: a stand or a body touches one or two pages per column it stands in.

/// Index bits per page.
const PAGE_BITS: u32 = 5;
/// Indices per page.
pub const PAGE: usize = 1 << PAGE_BITS;
const MASK: usize = PAGE - 1;

/// A grid of `len` values, every one `empty` until set, stored by pages.
#[derive(Clone, Debug)]
pub struct SparseGrid<T> {
    len: usize,
    empty: T,
    /// Per block of [`PAGE`] indices, the page backing it plus one, or 0 for none (so a
    /// fresh directory is zeroed memory the kernel need not back until written).
    dir: Vec<u32>,
    /// Every page's values, page `p` at `p · PAGE`.
    pages: Vec<T>,
    /// Per page, how many of its values are not `empty`.
    live: Vec<u16>,
    /// Pages no block uses, all `empty`, to reuse first.
    free: Vec<u32>,
}

impl<T: Copy + PartialEq> SparseGrid<T> {
    /// `len` cells, all `empty`.
    pub fn new(len: usize, empty: T) -> SparseGrid<T> {
        SparseGrid { len, empty, dir: vec![0; len.div_ceil(PAGE)], pages: Vec::new(), live: Vec::new(), free: Vec::new() }
    }

    /// The number of cells, as the dense grid's `len()`.
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The value at `i`; `empty` past the end.
    #[inline]
    pub fn get(&self, i: usize) -> T {
        match self.dir.get(i >> PAGE_BITS) {
            Some(&p) if p != 0 && i < self.len => self.pages[((p - 1) as usize) << PAGE_BITS | (i & MASK)],
            _ => self.empty,
        }
    }

    /// Set the value at `i`. Panics past the end, as indexing the dense grid would.
    #[inline]
    pub fn set(&mut self, i: usize, v: T) {
        assert!(i < self.len, "index {i} past a grid of {}", self.len);
        let b = i >> PAGE_BITS;
        let mut p = self.dir[b];
        if p == 0 {
            if v == self.empty {
                return;
            }
            p = self.page();
            self.dir[b] = p;
        }
        let page = (p - 1) as usize;
        let at = page << PAGE_BITS | (i & MASK);
        let old = self.pages[at];
        if old == v {
            return;
        }
        self.pages[at] = v;
        if old == self.empty {
            self.live[page] += 1;
        } else if v == self.empty {
            self.live[page] -= 1;
            if self.live[page] == 0 {
                self.dir[b] = 0;
                self.free.push(p);
            }
        }
    }

    /// A page for a block, all `empty`: a free one, or a new one.
    fn page(&mut self) -> u32 {
        if let Some(p) = self.free.pop() {
            return p;
        }
        self.pages.resize(self.pages.len() + PAGE, self.empty);
        self.live.push(0);
        self.live.len() as u32
    }

    /// How many cells in `range` satisfy `pred`, the dense grid's
    /// `grid[range].iter().filter(pred).count()`, skipping blocks with no page (whose cells
    /// are `empty`, counted once per cell if `pred(&empty)`).
    pub fn count_in(&self, range: std::ops::Range<usize>, pred: impl Fn(&T) -> bool) -> usize {
        let (lo, hi) = (range.start, range.end.min(self.len));
        let empty_counts = pred(&self.empty);
        let mut n = 0;
        let mut i = lo;
        while i < hi {
            let end = ((i | MASK) + 1).min(hi);
            match self.dir[i >> PAGE_BITS] {
                0 => {
                    if empty_counts {
                        n += end - i;
                    }
                }
                p => {
                    let base = ((p - 1) as usize) << PAGE_BITS;
                    n += self.pages[base + (i & MASK)..base + ((end - 1) & MASK) + 1].iter().filter(|v| pred(v)).count();
                }
            }
            i = end;
        }
        n
    }

    /// How many pages hold a value now.
    pub fn pages_in_use(&self) -> usize {
        self.live.len() - self.free.len()
    }

    /// Account the grid's allocations under `path`.
    pub fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, path: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(path, "dir"), &self.dir);
        r.vec(&child(path, "pages"), &self.pages);
        r.vec(&child(path, "live"), &self.live);
        r.vec(&child(path, "free"), &self.free);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic generator, so the trial is the same every run.
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 33
        }
    }

    #[test]
    fn reads_what_a_dense_grid_reads_through_any_writes() {
        // Not a multiple of the page, so the last page is partial.
        let len = PAGE * 7 + 5;
        let mut dense = vec![0u16; len];
        let mut sparse = SparseGrid::new(len, 0u16);
        let mut rng = Lcg(7);
        for step in 0..20_000 {
            let i = rng.next() as usize % len;
            // Mostly clears, so pages empty out and come back.
            let v = if rng.next() % 3 == 0 { (rng.next() % 4) as u16 } else { 0 };
            dense[i] = v;
            sparse.set(i, v);
            if step % 997 == 0 {
                for j in 0..len {
                    assert_eq!(sparse.get(j), dense[j], "step {step}, cell {j}");
                }
            }
        }
        for j in 0..len {
            assert_eq!(sparse.get(j), dense[j], "cell {j}");
        }
        let used = dense.chunks(PAGE).filter(|c| c.iter().any(|&v| v != 0)).count();
        assert_eq!(sparse.pages_in_use(), used, "a page is kept exactly while it holds a value");
    }

    #[test]
    fn edge_cells_and_page_boundaries_hold_their_own_values() {
        let len = PAGE * 3 + 1;
        let mut g = SparseGrid::new(len, -1i32);
        for (k, &i) in [0, PAGE - 1, PAGE, 2 * PAGE - 1, len - 1].iter().enumerate() {
            g.set(i, k as i32);
        }
        assert_eq!(g.get(0), 0);
        assert_eq!(g.get(PAGE - 1), 1);
        assert_eq!(g.get(PAGE), 2);
        assert_eq!(g.get(2 * PAGE - 1), 3);
        assert_eq!(g.get(len - 1), 4);
        assert_eq!(g.get(1), -1, "a neighbour in a used page is still empty");
        assert_eq!(g.get(2 * PAGE), -1, "an unused page reads empty");
        assert_eq!(g.get(len), -1, "past the end reads empty");
        // Pages 0 and 1 hold two values each, the last (partial) page one.
        assert_eq!(g.pages_in_use(), 3);
        // Writing empty where nothing is allocates nothing.
        g.set(2 * PAGE + 3, -1);
        assert_eq!(g.pages_in_use(), 3);
        // Clearing a page's only value frees it, and the next new page reuses it.
        g.set(len - 1, -1);
        assert_eq!(g.pages_in_use(), 2);
        let pages = g.pages.len();
        g.set(2 * PAGE + 3, 9);
        assert_eq!(g.pages.len(), pages, "the freed page is reused");
        assert_eq!(g.get(2 * PAGE + 3), 9);
        assert_eq!(g.get(2 * PAGE + 4), -1, "a reused page comes back empty");
    }

    #[test]
    #[should_panic]
    fn a_write_past_the_end_panics_as_the_dense_grid_does() {
        SparseGrid::new(PAGE + 1, 0u8).set(PAGE + 1, 1);
    }

    #[test]
    fn counts_a_range_as_the_dense_slice_counts() {
        let len = PAGE * 5 + 9;
        let mut dense = vec![0u8; len];
        let mut sparse = SparseGrid::new(len, 0u8);
        let mut rng = Lcg(3);
        for _ in 0..200 {
            let i = rng.next() as usize % len;
            let v = (rng.next() % 3) as u8;
            dense[i] = v;
            sparse.set(i, v);
        }
        for (lo, hi) in [(0, len), (0, 1), (PAGE - 1, PAGE + 1), (3, 3 * PAGE + 7), (len - 4, len), (5, 5)] {
            for want in 0..3u8 {
                let d = dense[lo..hi].iter().filter(|&&v| v == want).count();
                assert_eq!(sparse.count_in(lo..hi, |&v| v == want), d, "{lo}..{hi} counting {want}");
            }
        }
    }
}
