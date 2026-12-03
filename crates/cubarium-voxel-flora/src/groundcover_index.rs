//! **The ground-cover field's index** (GC-SLICE, 2026-12-02): how
//! [`crate::groundcover::GroundCover`] finds its records without keeping them sorted.
//!
//! The field's cells and seed entries sit in **stable slots**: a new record is pushed at the
//! end and a removal swaps the last record into the gap, so adding or removing a cell moves
//! one record, never the tail of a sorted list (a sorted list of 139,000 cells moved up to
//! 5.6 MB for one insert near its front). Three derived lists find them; none is saved, and
//! each is rebuilt from the records after a load:
//!
//! - **per column of `x`, every key and its slot in key order** ([`ByX`]): a lookup is one
//!   binary search in a run of one `x` (a few hundred entries on a 512-wide world, against
//!   the field's whole length before), an insertion moves only the rest of that run, and
//!   the runs read by `x` give the whole field in key order — site order, the order the
//!   whole step and every whole-field reader see, so a one-slice step is the step it was;
//! - for cells also **per column of `x` in `(z, y)` order** ([`ColKey`]): a column `(x, z)`'s
//!   cells are one binary search away (a drink's column totals, the tufts' window);
//! - **per slice of the plant clock's map** ([`crate::spread::SliceMap`]), the keys in it in
//!   key order, split by column of `x` ([`Sliced`]): what a spread step steps. Filed the
//!   first time a step meets a map, from the whole field once, and then kept up to date with
//!   every insertion and removal (which moves only the rest of its slice's run of one `x`),
//!   so finding a slice's cells never reads the rest of the field.
//!
//! Dense by `x` (the world's columns), searched within a column: no hash on the sim path.

use crate::spread::{Active, SliceMap, work};
use crate::{Site, Species};

/// A record's key: ordered, and placed in one column of `x` and one site.
pub(crate) trait Key: Copy + Ord + std::fmt::Debug {
    fn x(&self) -> u32;
    fn site(&self) -> Site;
}

impl Key for Site {
    #[inline]
    fn x(&self) -> u32 {
        self.x
    }

    #[inline]
    fn site(&self) -> Site {
        *self
    }
}

impl Key for (Site, Species) {
    #[inline]
    fn x(&self) -> u32 {
        self.0.x
    }

    #[inline]
    fn site(&self) -> Site {
        self.0
    }
}

/// A cell's key in column order: `(x, z, y)`, so one column `(x, z)` is one run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ColKey {
    x: u32,
    z: u32,
    y: u32,
}

impl ColKey {
    #[inline]
    pub(crate) fn of(site: Site) -> ColKey {
        ColKey { x: site.x, z: site.z, y: site.y }
    }
}

impl Key for ColKey {
    #[inline]
    fn x(&self) -> u32 {
        self.x
    }

    #[inline]
    fn site(&self) -> Site {
        Site { x: self.x, y: self.y, z: self.z }
    }
}

/// Every key and its record's slot, per column of `x` in key order.
#[derive(Clone, Debug)]
pub(crate) struct ByX<K> {
    runs: Vec<Vec<(K, u32)>>,
    len: usize,
}

impl<K: Key> ByX<K> {
    pub(crate) const fn new() -> ByX<K> {
        ByX { runs: Vec::new(), len: 0 }
    }

    /// Built from every `(key, slot)`, in any order.
    pub(crate) fn build(entries: impl Iterator<Item = (K, u32)>) -> ByX<K> {
        let mut by = ByX::new();
        for (k, slot) in entries {
            let x = k.x() as usize;
            if by.runs.len() <= x {
                by.runs.resize_with(x + 1, Vec::new);
            }
            by.runs[x].push((k, slot));
            by.len += 1;
        }
        for run in &mut by.runs {
            run.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        }
        by
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// The run of column `x`, in key order.
    #[inline]
    pub(crate) fn run(&self, x: u32) -> &[(K, u32)] {
        self.runs.get(x as usize).map_or(&[], |r| &r[..])
    }

    /// The slot of `k`, if indexed.
    #[inline]
    pub(crate) fn get(&self, k: K) -> Option<u32> {
        let run = self.run(k.x());
        run.binary_search_by(|e| e.0.cmp(&k)).ok().map(|i| run[i].1)
    }

    /// Index `k` at `slot` (not yet indexed).
    pub(crate) fn insert(&mut self, k: K, slot: u32) {
        let x = k.x() as usize;
        if self.runs.len() <= x {
            self.runs.resize_with(x + 1, Vec::new);
        }
        let run = &mut self.runs[x];
        let i = run.partition_point(|e| e.0 < k);
        debug_assert!(run.get(i).is_none_or(|e| e.0 != k), "{k:?} indexed twice");
        moved::<(K, u32)>(run.len() - i);
        run.insert(i, (k, slot));
        self.len += 1;
    }

    /// Drop `k`; its slot.
    pub(crate) fn remove(&mut self, k: K) -> Option<u32> {
        let run = self.runs.get_mut(k.x() as usize)?;
        let i = run.binary_search_by(|e| e.0.cmp(&k)).ok()?;
        moved::<(K, u32)>(run.len() - i - 1);
        self.len -= 1;
        Some(run.remove(i).1)
    }

    /// The record keyed `k` now sits in `slot`.
    pub(crate) fn reslot(&mut self, k: K, slot: u32) {
        let run = &mut self.runs[k.x() as usize];
        let i = run.binary_search_by(|e| e.0.cmp(&k)).expect("a moved record is indexed");
        run[i].1 = slot;
    }

    /// Every `(key, slot)` in key order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (K, u32)> + Clone + '_ {
        self.runs.iter().flatten().copied()
    }

    /// Every `(key, slot)` with a key at or after `from`, in key order.
    pub(crate) fn iter_from(&self, from: K) -> impl Iterator<Item = (K, u32)> + '_ {
        let x = from.x() as usize;
        let head = self.runs.get(x).map_or(&[][..], |r| &r[r.partition_point(|e| e.0 < from)..]);
        head.iter().chain(self.runs.iter().skip(x + 1).flatten()).copied()
    }

    /// The entries of column `x` with keys in `lo..hi`, in key order.
    pub(crate) fn range(&self, x: u32, lo: K, hi: K) -> &[(K, u32)] {
        let run = self.run(x);
        let a = run.partition_point(|e| e.0 < lo);
        let b = a + run[a..].partition_point(|e| e.0 < hi);
        &run[a..b]
    }
}

/// The keys per slice of one map, per column of `x`, each run in key order: a slice's keys
/// in key order are its runs read by `x`. Each key carries its record's slot (GC-PERF: a
/// slice's members are then a copy of its runs, not a search of [`ByX`] per key), kept in
/// step with [`ByX`]'s by every insertion, removal and reslot.
#[derive(Clone, Debug)]
pub(crate) struct Sliced<K> {
    map: SliceMap,
    lists: Vec<Vec<Vec<(K, u32)>>>,
}

impl<K: Key> Sliced<K> {
    fn build(map: &SliceMap, entries: impl Iterator<Item = (K, u32)>) -> Sliced<K> {
        let mut lists = vec![Vec::new(); map.count() as usize];
        let mut n = 0u64;
        for (k, slot) in entries {
            let s = k.site();
            let runs: &mut Vec<Vec<(K, u32)>> = &mut lists[map.slice_of(s.x, s.z) as usize];
            if runs.len() <= s.x as usize {
                runs.resize_with(s.x as usize + 1, Vec::new);
            }
            runs[s.x as usize].push((k, slot));
            n += 1;
        }
        work(|w| w.field_filed += n);
        Sliced { map: map.clone(), lists }
    }

    fn list_of(&mut self, k: K) -> &mut Vec<(K, u32)> {
        let s = k.site();
        let runs = &mut self.lists[self.map.slice_of(s.x, s.z) as usize];
        if runs.len() <= s.x as usize {
            runs.resize_with(s.x as usize + 1, Vec::new);
        }
        &mut runs[s.x as usize]
    }

    /// Slice `k`'s `(key, slot)` in key order.
    fn entries(&self, k: u32) -> impl Iterator<Item = (K, u32)> + '_ {
        self.lists[k as usize].iter().flatten().copied()
    }

    fn insert(&mut self, k: K, slot: u32) {
        let list = self.list_of(k);
        let i = list.partition_point(|e| e.0 < k);
        moved::<(K, u32)>(list.len() - i);
        list.insert(i, (k, slot));
    }

    fn remove(&mut self, k: K) {
        let list = self.list_of(k);
        if let Ok(i) = list.binary_search_by(|e| e.0.cmp(&k)) {
            moved::<(K, u32)>(list.len() - i - 1);
            list.remove(i);
        }
    }

    fn reslot(&mut self, k: K, slot: u32) {
        let list = self.list_of(k);
        let i = list.binary_search_by(|e| e.0.cmp(&k)).expect("a moved record is filed");
        list[i].1 = slot;
    }
}

impl<K> Default for ByX<K> {
    fn default() -> ByX<K> {
        ByX { runs: Vec::new(), len: 0 }
    }
}

impl<K> Default for KeyIndex<K> {
    fn default() -> KeyIndex<K> {
        KeyIndex { by_x: ByX::default(), sliced: None }
    }
}

/// Bytes an index list moved for `n` entries of `T`.
#[inline]
fn moved<T>(n: usize) {
    if n > 0 {
        work(|w| w.field_index_bytes_moved += (n * std::mem::size_of::<T>()) as u64);
    }
}

/// The keys of one kind of record: per `x` with slots, and per slice once a map is met.
#[derive(Clone, Debug)]
pub(crate) struct KeyIndex<K> {
    pub(crate) by_x: ByX<K>,
    sliced: Option<Sliced<K>>,
}

impl<K: Key> KeyIndex<K> {
    pub(crate) const fn new() -> KeyIndex<K> {
        KeyIndex { by_x: ByX::new(), sliced: None }
    }

    pub(crate) fn build(entries: impl Iterator<Item = (K, u32)>) -> KeyIndex<K> {
        KeyIndex { by_x: ByX::build(entries), sliced: None }
    }

    #[inline]
    pub(crate) fn get(&self, k: K) -> Option<u32> {
        self.by_x.get(k)
    }

    pub(crate) fn insert(&mut self, k: K, slot: u32) {
        self.by_x.insert(k, slot);
        if let Some(s) = &mut self.sliced {
            s.insert(k, slot);
        }
    }

    pub(crate) fn remove(&mut self, k: K) -> Option<u32> {
        let slot = self.by_x.remove(k)?;
        if let Some(s) = &mut self.sliced {
            s.remove(k);
        }
        Some(slot)
    }

    pub(crate) fn reslot(&mut self, k: K, slot: u32) {
        self.by_x.reslot(k, slot);
        if let Some(s) = &mut self.sliced {
            s.reslot(k, slot);
        }
    }

    /// File the keys by `act`'s slices, if it has a map this index has not filed by.
    pub(crate) fn prepare(&mut self, act: &Active) {
        if let Some(map) = act.map()
            && !self.sliced.as_ref().is_some_and(|s| s.map.same(map))
        {
            self.sliced = Some(Sliced::build(map, self.by_x.iter()));
        }
    }

    /// The slots a step of `act` covers, in key order: every record for the whole step, the
    /// slice's filed list on a spread step. Without a filing for the map (a step that skipped
    /// [`KeyIndex::prepare`]), the same list by one pass over every key.
    pub(crate) fn members(&self, act: &Active) -> Vec<u32> {
        match act.map() {
            None => self.by_x.iter().map(|(_, slot)| slot).collect(),
            Some(map) => match &self.sliced {
                Some(s) if s.map.same(map) => {
                    let slots: Vec<u32> = s.entries(act.index()).map(|(_, slot)| slot).collect();
                    debug_assert!(
                        s.entries(act.index()).all(|(k, slot)| self.by_x.get(k) == Some(slot)),
                        "a filed slot is the index's"
                    );
                    slots
                }
                _ => {
                    work(|w| w.field_scanned += self.by_x.len() as u64);
                    self.by_x.iter().filter(|(k, _)| act.has(k.site())).map(|(_, slot)| slot).collect()
                }
            },
        }
    }
}

/// Retained allocation capacities; observation only.
impl<K> cubarium_voxel::memory::HeapBytes for ByX<K> {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "runs"), &self.runs);
        let q = child(p, "runs.items");
        for run in &self.runs {
            r.vec(&q, run);
        }
    }
}

/// Retained allocation capacities; observation only.
impl<K> cubarium_voxel::memory::HeapBytes for KeyIndex<K> {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::{HeapBytes, child};
        HeapBytes::heap_bytes(&self.by_x, r, &child(p, "by_x"));
        if let Some(s) = &self.sliced {
            let q = child(p, "sliced");
            s.map.heap_bytes(r, &child(&q, "map"));
            r.vec(&child(&q, "lists"), &s.lists);
            let q = child(&q, "lists.items");
            for runs in &s.lists {
                r.vec(&q, runs);
                for run in runs {
                    r.vec(&q, run);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "groundcover_slice_tests.rs"]
mod groundcover_slice_tests;
