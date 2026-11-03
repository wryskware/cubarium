//! **Splices: a list edited in runs** (PLANT-SPREAD C, 2026-11-02).
//!
//! A spread plant step ([`crate::spread`]) changes one slice's stands each tick: some die,
//! some are born, every one of them grows. A cache kept per stand (the crowns, the animals'
//! beacons, forage index and occupancy grid) follows by **splices**: the runs of the stand
//! list that were replaced, each an old run `[old, old + old_len)` of the list before and the
//! new run `[new, new + new_len)` that took its place. Every entry outside the old runs is the
//! same entry, unchanged, at its position shifted by the runs before it. A cache drops what
//! it held for the old runs, reads the new runs afresh and shifts the rest.
//!
//! A run may be replaced by one as long (an entry re-read in place: its stocks moved) or by
//! an empty one (deaths), and an empty run by a longer one (births). [`Splices::then`]
//! composes two edits into one, so a reader a few edits behind catches up in one pass.

/// One replaced run (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Splice {
    pub old: u32,
    pub old_len: u32,
    pub new: u32,
    pub new_len: u32,
}

impl Splice {
    /// The old run's positions.
    pub fn old_range(&self) -> std::ops::Range<usize> {
        self.old as usize..(self.old + self.old_len) as usize
    }

    /// The new run's positions.
    pub fn new_range(&self) -> std::ops::Range<usize> {
        self.new as usize..(self.new + self.new_len) as usize
    }

    fn old_end(&self) -> u32 {
        self.old + self.old_len
    }

    fn new_end(&self) -> u32 {
        self.new + self.new_len
    }
}

/// **An edit of a list of `from_len` entries into one of `to_len`** (module note): its
/// replaced runs, ascending in both lists, never touching one another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Splices {
    pub from_len: u32,
    pub to_len: u32,
    list: Vec<Splice>,
}

impl Splices {
    /// No edit of a list of `n`.
    pub fn identity(n: usize) -> Splices {
        Splices { from_len: n as u32, to_len: n as u32, list: Vec::new() }
    }

    /// The replaced runs, ascending.
    pub fn list(&self) -> &[Splice] {
        &self.list
    }

    /// Whether nothing was replaced.
    pub fn is_identity(&self) -> bool {
        self.list.is_empty() && self.from_len == self.to_len
    }

    /// From kept stretches `(from position, to position, length)`, ascending in both lists:
    /// every gap between two of them is one replaced run.
    fn from_kept(from_len: u32, to_len: u32, kept: impl IntoIterator<Item = (u32, u32, u32)>) -> Splices {
        let mut list: Vec<Splice> = Vec::new();
        let (mut e0, mut e1) = (0u32, 0u32);
        let gap = |s0: u32, s1: u32, e0: u32, e1: u32, list: &mut Vec<Splice>| {
            debug_assert!(s0 >= e0 && s1 >= e1, "kept stretches ascend");
            if s0 > e0 || s1 > e1 {
                list.push(Splice { old: e0, old_len: s0 - e0, new: e1, new_len: s1 - e1 });
            }
        };
        for (s0, s1, len) in kept {
            if len == 0 {
                continue;
            }
            gap(s0, s1, e0, e1, &mut list);
            e0 = s0 + len;
            e1 = s1 + len;
        }
        gap(from_len, to_len, e0, e1, &mut list);
        Splices { from_len, to_len, list }
    }

    /// The kept stretches, `(from position, to position, length)`, ascending.
    fn kept(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        let ends = self
            .list
            .iter()
            .map(|s| (s.old, s.new, s.old_end(), s.new_end()))
            .chain(std::iter::once((self.from_len, self.to_len, self.from_len, self.to_len)));
        let mut at = (0u32, 0u32);
        ends.map(move |(o, n, oe, ne)| {
            let k = (at.0, at.1, o - at.0);
            debug_assert_eq!(o - at.0, n - at.1, "a kept stretch is as long in both lists");
            at = (oe, ne);
            k
        })
    }

    /// **`self`, then `next`**: one edit from `self`'s first list to `next`'s last. An entry
    /// is kept when both keep it; every other run between kept ones is replaced.
    pub fn then(&self, next: &Splices) -> Splices {
        debug_assert_eq!(self.to_len, next.from_len, "the edits chain");
        if self.is_identity() {
            return Splices { from_len: self.from_len, ..next.clone() };
        }
        if next.is_identity() {
            return self.clone();
        }
        // The kept stretches of both, in the middle list's positions, intersected.
        let a: Vec<(u32, u32, u32)> = self.kept().filter(|k| k.2 > 0).collect();
        let b: Vec<(u32, u32, u32)> = next.kept().filter(|k| k.2 > 0).collect();
        let mut kept: Vec<(u32, u32, u32)> = Vec::with_capacity(a.len() + b.len());
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            let (a0, a1, al) = a[i];
            let (b1, b2, bl) = b[j];
            let lo = a1.max(b1);
            let hi = (a1 + al).min(b1 + bl);
            if lo < hi {
                kept.push((a0 + (lo - a1), b2 + (lo - b1), hi - lo));
            }
            if a1 + al <= b1 + bl {
                i += 1;
            } else {
                j += 1;
            }
        }
        Splices::from_kept(self.from_len, next.to_len, kept)
    }

    /// Where entry `i` of the first list is in the last, or `None` when a run replaced it.
    pub fn map(&self, i: u32) -> Option<u32> {
        let k = self.list.partition_point(|s| s.old <= i);
        match k.checked_sub(1).map(|k| self.list[k]) {
            None => Some(i),
            Some(s) if i < s.old_end() => None,
            Some(s) => Some(i - s.old_end() + s.new_end()),
        }
    }

    /// [`Splices::map`] for every entry of the first list: `u32::MAX` where a run replaced it.
    pub fn dense(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.from_len as usize);
        for (o, n, len) in self.kept() {
            out.resize(o as usize, u32::MAX);
            out.extend(n..n + len);
        }
        out.resize(self.from_len as usize, u32::MAX);
        out
    }

    /// **The edit removing the entries at `gone`** (ascending, distinct) of a list of `n`.
    pub fn removing(n: usize, gone: &[usize]) -> Splices {
        let mut list: Vec<Splice> = Vec::new();
        for (k, &i) in gone.iter().enumerate() {
            debug_assert!(k == 0 || gone[k - 1] < i, "ascending and distinct");
            match list.last_mut() {
                Some(s) if s.old_end() == i as u32 => s.old_len += 1,
                _ => list.push(Splice { old: i as u32, old_len: 1, new: (i - k) as u32, new_len: 0 }),
            }
        }
        Splices { from_len: n as u32, to_len: (n - gone.len()) as u32, list }
    }

    /// **The edit inserting entries that land at `at`** (ascending, distinct positions in the
    /// list after) into a list that then holds `n_after`.
    pub fn inserting(n_after: usize, at: &[usize]) -> Splices {
        let mut list: Vec<Splice> = Vec::new();
        for (k, &p) in at.iter().enumerate() {
            debug_assert!(k == 0 || at[k - 1] < p, "ascending and distinct");
            match list.last_mut() {
                Some(s) if s.new_end() == p as u32 => s.new_len += 1,
                _ => list.push(Splice { old: (p - k) as u32, old_len: 0, new: p as u32, new_len: 1 }),
            }
        }
        Splices { from_len: (n_after - at.len()) as u32, to_len: n_after as u32, list }
    }

    /// **The edit re-reading the runs `runs`** (ascending, disjoint) of a list of `n` in place:
    /// the same positions, their entries to be read afresh.
    pub fn rereading(n: usize, runs: impl IntoIterator<Item = std::ops::Range<usize>>) -> Splices {
        let mut list: Vec<Splice> = Vec::new();
        for r in runs {
            if r.is_empty() {
                continue;
            }
            match list.last_mut() {
                Some(s) if s.old_end() as usize >= r.start => {
                    let end = (r.end as u32).max(s.old_end());
                    s.old_len = end - s.old;
                    s.new_len = end - s.new;
                }
                _ => list.push(Splice { old: r.start as u32, old_len: r.len() as u32, new: r.start as u32, new_len: r.len() as u32 }),
            }
        }
        Splices { from_len: n as u32, to_len: n as u32, list }
    }

    /// **A list kept in step with this edit**: `old` (one entry per entry of the first list)
    /// becomes one per entry of the last, each kept entry moved, and `fresh` called for each
    /// replaced run with its old entries and the new run's positions, to push the new run's.
    pub fn apply<T: Clone>(&self, old: &[T], mut fresh: impl FnMut(&[T], std::ops::Range<usize>, &mut Vec<T>)) -> Vec<T> {
        debug_assert_eq!(old.len(), self.from_len as usize);
        let mut out: Vec<T> = Vec::with_capacity(self.to_len as usize);
        let mut at = 0usize;
        for s in &self.list {
            out.extend_from_slice(&old[at..s.old as usize]);
            let before = out.len();
            fresh(&old[s.old_range()], s.new_range(), &mut out);
            debug_assert_eq!(out.len() - before, s.new_len as usize, "a run's entries, one each");
            at = s.old_end() as usize;
        }
        out.extend_from_slice(&old[at..]);
        out
    }

    /// **[`Splices::apply`] in place** (PLANT-SPREAD D): `list` (one entry per entry of the
    /// first list) becomes one per entry of the last without a second list. The replaced
    /// runs' old entries are copied aside (a slice's few), every kept stretch is moved once
    /// (`copy_within`: those moving down in ascending order, then those moving up in
    /// descending order, so no move reads an entry another already overwrote), and `fresh`
    /// is called per replaced run with its old entries and the new run's slots to fill.
    /// `filler` pads a list that grows before its slots are filled. Same result as
    /// [`Splices::apply`].
    pub fn apply_in_place<T: Copy>(&self, list: &mut Vec<T>, filler: T, mut fresh: impl FnMut(&[T], std::ops::Range<usize>, &mut [T])) {
        debug_assert_eq!(list.len(), self.from_len as usize);
        if self.list.is_empty() {
            return;
        }
        let mut aside: Vec<T> = Vec::with_capacity(self.list.iter().map(|s| s.old_len as usize).sum());
        let mut at: Vec<usize> = Vec::with_capacity(self.list.len() + 1);
        for s in &self.list {
            at.push(aside.len());
            aside.extend_from_slice(&list[s.old_range()]);
        }
        at.push(aside.len());
        let (from, to) = (self.from_len as usize, self.to_len as usize);
        if to > from {
            list.resize(to, filler);
        }
        let kept: Vec<(u32, u32, u32)> = self.kept().filter(|k| k.2 > 0 && k.0 != k.1).collect();
        for &(o, n, len) in kept.iter().filter(|k| k.1 < k.0) {
            list.copy_within(o as usize..(o + len) as usize, n as usize);
        }
        for &(o, n, len) in kept.iter().rev().filter(|k| k.1 > k.0) {
            list.copy_within(o as usize..(o + len) as usize, n as usize);
        }
        list.truncate(to);
        for (k, s) in self.list.iter().enumerate() {
            fresh(&aside[at[k]..at[k + 1]], s.new_range(), &mut list[s.new_range()]);
        }
    }

    /// **A sorted index list remapped in place** (PLANT-SPREAD D): every entry `i` of `ids`
    /// (positions in the first list, ascending) becomes [`Splices::map`]`(i)`, and the
    /// entries a run replaced are dropped. Returns whether any entry was dropped.
    pub fn remap_sorted(&self, ids: &mut Vec<u32>) -> bool {
        let before = ids.len();
        let mut k = 0usize;
        let list = &self.list;
        ids.retain_mut(|i| {
            while k < list.len() && list[k].old_end() <= *i {
                k += 1;
            }
            if k < list.len() && list[k].old <= *i {
                return false;
            }
            // The shift of every entry past the runs before it.
            if k > 0 {
                let s = list[k - 1];
                *i = *i - s.old_end() + s.new_end();
            }
            true
        });
        ids.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny deterministic generator, so the property runs need no crate.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            self.0 >> 33
        }
        fn below(&mut self, n: u64) -> u64 {
            if n == 0 { 0 } else { self.next() % n }
        }
    }

    /// A list of identities, edited at random, with the splices each edit gives and the
    /// entries each one re-read (given new identities, as a fresh read would).
    fn edit(rng: &mut Rng, list: &mut Vec<u64>, next_id: &mut u64) -> Splices {
        let n = list.len();
        match rng.below(3) {
            0 => {
                let mut gone: Vec<usize> = (0..n).filter(|_| rng.below(5) == 0).collect();
                gone.dedup();
                let s = Splices::removing(n, &gone);
                let mut k = 0;
                let mut i = 0;
                list.retain(|_| {
                    let g = k < gone.len() && gone[k] == i;
                    k += usize::from(g);
                    i += 1;
                    !g
                });
                s
            }
            1 => {
                let born = rng.below(6) as usize;
                let mut at: Vec<usize> = Vec::new();
                for _ in 0..born {
                    let p = rng.below(list.len() as u64 + 1) as usize;
                    list.insert(p, *next_id);
                    *next_id += 1;
                    for q in at.iter_mut() {
                        if *q >= p {
                            *q += 1;
                        }
                    }
                    at.push(p);
                }
                at.sort_unstable();
                Splices::inserting(list.len(), &at)
            }
            _ => {
                let mut runs = Vec::new();
                let mut p = 0;
                while p < n {
                    let a = p + rng.below(6) as usize;
                    let b = (a + rng.below(4) as usize).min(n);
                    if a < b {
                        runs.push(a..b);
                    }
                    p = b + 1;
                }
                for r in &runs {
                    for e in &mut list[r.clone()] {
                        *e = *next_id;
                        *next_id += 1;
                    }
                }
                Splices::rereading(n, runs)
            }
        }
    }

    /// Composed edits describe the list exactly: every kept entry is the same entry at its
    /// mapped position, and nothing else is kept.
    fn check(s: &Splices, before: &[u64], after: &[u64]) {
        assert_eq!((s.from_len as usize, s.to_len as usize), (before.len(), after.len()));
        let dense = s.dense();
        let mut kept_after = vec![false; after.len()];
        for (i, &d) in dense.iter().enumerate() {
            assert_eq!(s.map(i as u32), (d != u32::MAX).then_some(d));
            if d != u32::MAX {
                assert_eq!(after[d as usize], before[i], "entry {i} kept at {d}");
                kept_after[d as usize] = true;
            }
        }
        // What is not kept is in a new run, and a new run holds nothing kept.
        let mut in_new = vec![false; after.len()];
        for sp in s.list() {
            for p in sp.new_range() {
                in_new[p] = true;
            }
        }
        for p in 0..after.len() {
            assert_ne!(kept_after[p], in_new[p], "position {p}: kept xor new");
        }
        // Runs ascend and never touch.
        for w in s.list().windows(2) {
            assert!(w[0].old_end() < w[1].old || w[0].new_end() < w[1].new, "{:?}", w);
            assert!(w[0].old_end() <= w[1].old && w[0].new_end() <= w[1].new);
        }
        let applied = s.apply(before, |_, r, out| out.extend(r.map(|p| after[p])));
        assert_eq!(applied, after);
        // In place: the same list, and each run handed the old entries `apply` hands it.
        let mut inplace = before.to_vec();
        let mut runs = 0;
        s.apply_in_place(&mut inplace, u64::MAX, |old, r, out| {
            assert_eq!(old, &before[s.list()[runs].old_range()]);
            runs += 1;
            for (slot, p) in out.iter_mut().zip(r) {
                *slot = after[p];
            }
        });
        assert_eq!(runs, s.list().len());
        assert_eq!(inplace, after);
        // A sorted index list: `map` per entry, the replaced ones dropped.
        let mut ids: Vec<u32> = (0..before.len() as u32).filter(|i| i % 3 != 1).collect();
        let want: Vec<u32> = ids.iter().filter_map(|&i| s.map(i)).collect();
        let dropped = s.remap_sorted(&mut ids);
        assert_eq!(ids, want);
        assert_eq!(dropped, want.len() != (0..before.len() as u32).filter(|i| i % 3 != 1).count());
    }

    #[test]
    fn composed_edits_map_every_kept_entry() {
        let mut rng = Rng(7);
        for trial in 0..300 {
            let n = rng.below(40) as usize;
            let mut next_id = 1000u64;
            let start: Vec<u64> = (0..n as u64).collect();
            let mut list = start.clone();
            let mut total = Splices::identity(n);
            for _ in 0..rng.below(6) + 1 {
                let before = list.clone();
                let s = edit(&mut rng, &mut list, &mut next_id);
                check(&s, &before, &list);
                total = total.then(&s);
                check(&total, &start, &list);
            }
            let _ = trial;
        }
    }

    #[test]
    fn a_reread_stays_replaced_and_identity_is_neutral() {
        let s = Splices::rereading(10, [2..4, 3..6, 8..9]);
        assert_eq!(s.list(), &[Splice { old: 2, old_len: 4, new: 2, new_len: 4 }, Splice { old: 8, old_len: 1, new: 8, new_len: 1 }]);
        assert_eq!(Splices::identity(10).then(&s), s);
        assert_eq!(s.then(&Splices::identity(10)), s);
        assert_eq!(s.map(1), Some(1));
        assert_eq!(s.map(2), None);
        assert_eq!(s.map(7), Some(7));
    }
}
