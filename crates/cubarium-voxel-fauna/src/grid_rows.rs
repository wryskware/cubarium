//! Sorted rows split by their site's x coordinate. A Fenwick tree of slab sizes translates
//! a dense plant index to its slab without renumbering the slabs beyond an insertion.
use std::ops::{Index, IndexMut, Range};

#[derive(Clone, Debug)]
pub(crate) struct Rows<T> {
    slabs: Vec<Vec<T>>,
    counts: Vec<usize>,
    len: usize,
}

impl<T> Default for Rows<T> {
    fn default() -> Self {
        Self::new(1)
    }
}

impl<T> Rows<T> {
    pub fn new(width: usize) -> Self {
        let n = width.max(1);
        Self { slabs: (0..n).map(|_| Vec::new()).collect(), counts: vec![0; n + 1], len: 0 }
    }

    /// Append empty slabs, carrying existing prefix counts into their new tree nodes.
    pub fn ensure_width(&mut self, width: usize) {
        for i in self.slabs.len() + 1..=width {
            let count = self.base(i - 1) - self.base(i - (i & i.wrapping_neg()));
            self.counts.push(count);
            self.slabs.push(Vec::new());
        }
    }

    pub fn width(&self) -> usize {
        self.slabs.len()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.slabs.iter().flatten()
    }

    pub fn slab(&self, x: u32) -> usize {
        (x as usize).min(self.slabs.len() - 1)
    }

    fn base(&self, mut slab: usize) -> usize {
        let mut rank = 0;
        while slab > 0 {
            rank += self.counts[slab];
            slab &= slab - 1;
        }
        rank
    }

    fn locate(&self, mut rank: usize) -> (usize, usize) {
        debug_assert!(rank < self.len);
        let mut slab = 0;
        let mut bit = self.slabs.len().next_power_of_two();
        while bit > 0 {
            let next = slab + bit;
            if next < self.counts.len() && self.counts[next] <= rank {
                slab = next;
                rank -= self.counts[next];
            }
            bit >>= 1;
        }
        (slab, rank)
    }

    fn resize(&mut self, slab: usize, old: usize, new: usize) {
        if old == new {
            return;
        }
        self.len = self.len - old + new;
        let mut i = slab + 1;
        while i < self.counts.len() {
            self.counts[i] = self.counts[i] - old + new;
            i += i & i.wrapping_neg();
        }
    }

    pub fn push(&mut self, x: u32, row: T) {
        let slab = self.slab(x);
        self.slabs[slab].push(row);
        self.resize(slab, 0, 1);
    }

    #[cfg(test)]
    pub fn slab_rows(&self, slab: usize) -> (usize, &[T]) {
        (self.base(slab), &self.slabs[slab])
    }

    /// The local offsets and rows from a dense rank. A whole comparison locates its
    /// worker's first row once and streams the remaining slabs in order.
    pub fn from_rank(&self, rank: usize) -> impl Iterator<Item = (usize, &T)> {
        let (slab, offset) = self.locate(rank);
        self.slabs[slab].iter().enumerate().skip(offset)
            .chain(self.slabs[slab + 1..].iter().flat_map(|s| s.iter().enumerate()))
    }

    #[cfg(test)]
    pub fn set_local(&mut self, x: u32, offset: usize, row: T, insert: bool) {
        let slab = self.slab(x);
        if insert {
            self.slabs[slab].insert(offset, row);
            self.resize(slab, 0, 1);
        } else {
            self.slabs[slab][offset] = row;
        }
    }

    pub fn rank(&self, x: u32, before: impl Fn(&T) -> bool) -> usize {
        let slab = self.slab(x);
        self.base(slab) + self.slabs[slab].partition_point(before)
    }

    pub fn copy_range(&self, range: Range<usize>) -> Vec<T>
    where
        T: Copy,
    {
        let mut out = Vec::with_capacity(range.len());
        if !range.is_empty() {
            let (mut slab, mut offset) = self.locate(range.start);
            while out.len() < range.len() {
                let n = (range.len() - out.len()).min(self.slabs[slab].len() - offset);
                out.extend_from_slice(&self.slabs[slab][offset..offset + n]);
                slab += 1;
                offset = 0;
            }
        }
        out
    }

    /// Replace the rows at a dense rank, moving only suffixes of slabs whose length changes.
    pub fn replace(&mut self, mut rank: usize, mut old: usize, mut new: &[T], x: impl Fn(&T) -> u32) -> usize
    where
        T: Copy,
    {
        let mut shifted = 0;
        while old > 0 || !new.is_empty() {
            let left = (old > 0).then(|| self.locate(rank));
            let right = new.first().map(|r| self.slab(x(r)));
            let slab = left.map(|p| p.0).into_iter().chain(right).min().unwrap();
            let at = rank - self.base(slab);
            let n = if left.is_some_and(|p| p.0 == slab) { old.min(self.slabs[slab].len() - at) } else { 0 };
            let m = new.partition_point(|r| self.slab(x(r)) <= slab);
            if n != m {
                shifted += self.slabs[slab].len() - at - n;
            }
            self.slabs[slab].splice(at..at + n, new[..m].iter().copied());
            self.resize(slab, n, m);
            old -= n;
            rank += m;
            new = &new[m..];
        }
        shifted
    }
}

impl<T> Index<usize> for Rows<T> {
    type Output = T;
    fn index(&self, rank: usize) -> &T {
        let (slab, at) = self.locate(rank);
        &self.slabs[slab][at]
    }
}
impl<T> IndexMut<usize> for Rows<T> {
    fn index_mut(&mut self, rank: usize) -> &mut T {
        let (slab, at) = self.locate(rank);
        &mut self.slabs[slab][at]
    }
}
impl<T> cubarium_voxel::memory::HeapBytes for Rows<T> {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        r.vec(p, &self.counts);
        r.vec(p, &self.slabs);
        for slab in &self.slabs {
            r.vec(p, slab);
        }
    }
}

#[cfg(test)]
#[path = "grid_rows_indep_tests.rs"]
mod indep_tests;
