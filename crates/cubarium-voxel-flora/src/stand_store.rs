//! One contiguous block per occupied x slab, in the same order as the column
//! and crown indexes. The directory moves when a slab appears or disappears.
//! Moving a plant record never entails moving the plants in the next slab.
//! Consumers and journals still address the concatenated sequence by rank.
use crate::{FaceLayer, FloraConfig, Site, Stand};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::cmp::Ordering;
use std::ops::{Bound, Index, IndexMut, Range, RangeBounds};
use std::slice;

#[derive(Clone, Debug)]
pub(crate) struct Slab {
    start: usize,
    rows: Vec<Stand>,
}

impl Slab {
    // A single new plant must not double a full slab, either here or in
    // each scene that copies it. Allow a little room for the next births.
    fn reserve_rows(&mut self, additional: usize) {
        if self.rows.capacity() < self.rows.len() + additional {
            self.rows.reserve_exact(additional + self.rows.len() / 8);
        }
    }

    fn copy_rows(&mut self, rows: &[Stand]) {
        self.reserve_rows(rows.len().saturating_sub(self.rows.len()));
        self.rows.clear();
        self.rows.extend_from_slice(rows);
    }
}

// A single entry for every 32 ranks (32 KiB for 262,144 plants). A lookup
// normally hits the right slab immediately, and crosses at most 31 boundaries.
// Empty slabs have no entry in the directory, even on a very sparse map.
const STRIDE: usize = 32;

#[derive(Clone, Default)]
pub(crate) struct StandStore {
    slabs: Vec<Slab>,
    hints: Vec<u32>,
    len: usize,
}

impl StandStore {
    #[inline]
    pub fn view(&self) -> StandView<'_> {
        StandView(Source::Slabs(self))
    }

    pub fn len(&self) -> usize { self.len }
    pub fn is_empty(&self) -> bool { self.len == 0 }

    // First affected slab and all ranks after it may have moved. Rebuild
    // only metadata. Never use x as an allocation size on decoded input.
    fn reindex(&mut self, from: usize) {
        let mut start = if from == 0 { 0 } else {
            let prev = &self.slabs[from - 1];
            prev.start + prev.rows.len()
        };
        self.hints.truncate(start.div_ceil(STRIDE));
        for (k, slab) in self.slabs.iter_mut().enumerate().skip(from) {
            debug_assert!(!slab.rows.is_empty());
            slab.start = start;
            start += slab.rows.len();
            self.hints.resize(start.div_ceil(STRIDE), k as u32);
        }
        self.len = start;
    }

    // On a grown world x is usually the index directly. When an x is
    // unoccupied the directory stores just the nonempty neighbours.
    #[inline]
    fn slab_for_x(&self, x: u32) -> Result<usize, usize> {
        let k = x as usize;
        if self.slabs.get(k).is_some_and(|s| s.rows[0].site.x == x) {
            return Ok(k);
        }
        self.slabs.binary_search_by_key(&x, |s| s.rows[0].site.x)
    }

    #[inline]
    pub(crate) fn x_rows(&self, x: u32) -> (usize, &[Stand]) {
        match self.slab_for_x(x) {
            Ok(k) => (self.slabs[k].start, &self.slabs[k].rows),
            Err(k) => (self.slabs.get(k).map_or(self.len, |s| s.start), &[]),
        }
    }

    #[inline]
    fn locate(&self, rank: usize) -> usize {
        let mut k = self.hints[rank / STRIDE] as usize;
        while rank >= self.slabs[k].start + self.slabs[k].rows.len() {
            k += 1;
        }
        k
    }

    #[inline]
    pub(crate) fn get(&self, rank: usize) -> Option<&Stand> {
        if rank >= self.len { return None; }
        Some(&self[rank])
    }

    pub(crate) fn iter(&self) -> StandIter<'_> { self.range(..) }

    pub(crate) fn range(&self, r: impl RangeBounds<usize>) -> StandIter<'_> {
        let r = bounds(r, self.len);
        if r.is_empty() { return StandIter::flat(&[]); }
        let a = self.locate(r.start);
        let b = self.locate(r.end - 1);
        let first = &self.slabs[a];
        let last = &self.slabs[b];
        if a == b {
            return StandIter::flat(&first.rows[r.start - first.start..r.end - first.start]);
        }
        StandIter {
            front: first.rows[r.start - first.start..].iter(),
            middle: self.slabs[a + 1..b].iter(),
            back: last.rows[..r.end - last.start].iter(),
            remaining: r.len(),
        }
    }

    pub(crate) fn iter_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut Stand> {
        self.slabs.iter_mut().flat_map(|s| &mut s.rows)
    }

    pub(crate) fn pieces_mut(&mut self, r: Range<usize>) -> impl Iterator<Item = &mut [Stand]> {
        let pages = if r.is_empty() { 0..0 } else { self.locate(r.start)..self.locate(r.end - 1) + 1 };
        self.slabs[pages].iter_mut().map(move |s| {
            let a = r.start.saturating_sub(s.start);
            let b = (r.end - s.start).min(s.rows.len());
            &mut s.rows[a..b]
        })
    }

    /// Borrow only members of this tick's slice, in ascending rank order.
    /// Each split gives one worker a disjoint plant even across gaps.
    pub(crate) fn selected_mut(&mut self, mut ranks: &[u32]) -> Vec<&mut Stand> {
        let mut out = Vec::with_capacity(ranks.len());
        for slab in &mut self.slabs {
            if ranks.is_empty() { break; }
            let end = slab.start + slab.rows.len();
            let mut start = slab.start;
            let mut rest = &mut slab.rows[..];
            while let Some((&rank, after)) = ranks.split_first() {
                let rank = rank as usize;
                if rank >= end { break; }
                let (row, tail) = rest[rank - start..].split_first_mut().unwrap();
                out.push(row);
                rest = tail;
                start = rank + 1;
                ranks = after;
            }
        }
        assert!(ranks.is_empty());
        out
    }

    pub(crate) fn partition_point(&self, mut pred: impl FnMut(&Stand) -> bool) -> usize {
        let k = self.slabs.partition_point(|s| pred(s.rows.last().unwrap()));
        self.slabs.get(k).map_or(self.len, |s| s.start + s.rows.partition_point(pred))
    }

    pub(crate) fn insert(&mut self, rank: usize, row: Stand) {
        let k = match self.slab_for_x(row.site.x) {
            Ok(k) => {
                let s = &mut self.slabs[k];
                s.reserve_rows(1);
                s.rows.insert(rank - s.start, row);
                k
            }
            Err(k) => {
                debug_assert_eq!(rank, self.slabs.get(k).map_or(self.len, |s| s.start));
                self.slabs.insert(k, Slab { start: rank, rows: vec![row] });
                k
            }
        };
        self.reindex(k);
    }

    /// Merge each slab backwards, moving each affected resident at most once.
    /// Return global ranks in the final order, as the splice journal expects.
    pub(crate) fn insert_sorted(&mut self, config: &FloraConfig, mut born: Vec<Stand>) -> Vec<usize> {
        if born.is_empty() { return Vec::new(); }
        born.sort_unstable_by_key(|s| config.stand_key(s));
        let mut at = Vec::with_capacity(born.len());
        let mut first = self.slabs.len();
        for batch in born.chunk_by(|a, b| a.site.x == b.site.x) {
            let k = match self.slab_for_x(batch[0].site.x) {
                Ok(k) => k,
                Err(k) => {
                    let start = self.slabs.get(k).map_or(self.len, |s| s.start);
                    self.slabs.insert(k, Slab { start, rows: Vec::new() });
                    k
                }
            };
            first = first.min(k);
            let s = &mut self.slabs[k];
            let offset = at.len();
            let mut end = s.rows.len();
            at.resize(offset + batch.len(), 0);
            s.reserve_rows(batch.len());
            s.rows.extend_from_slice(batch);
            for (i, row) in batch.iter().enumerate().rev() {
                let pos = s.rows[..end].binary_search_by_key(&config.stand_key(row), |v| config.stand_key(v))
                    .expect_err("a birth in a free place");
                s.rows.copy_within(pos..end, pos + i + 1);
                s.rows[pos + i] = *row;
                at[offset + i] = s.start + offset + pos + i;
                end = pos;
            }
        }
        self.reindex(first);
        at
    }

    /// Old records shifted by the backward merge, excluding the births.
    #[cfg(feature = "profile")]
    pub(crate) fn shifted_by_births(&self, mut at: &[usize]) -> usize {
        let mut shifted = 0;
        while let Some(&i) = at.first() {
            let page = &self.slabs[self.locate(i)];
            let end = page.start + page.rows.len();
            let n = at.partition_point(|&rank| rank < end);
            shifted += end - i - n;
            at = &at[n..];
        }
        shifted
    }

    pub(crate) fn remove(&mut self, rank: usize) -> Stand {
        let k = self.locate(rank);
        let s = &mut self.slabs[k];
        let old = s.rows.remove(rank - s.start);
        if s.rows.is_empty() { self.slabs.remove(k); }
        self.reindex(k);
        old
    }

    /// Remove ascending pre-edit ranks from their own slabs, then refresh
    /// offsets once. The return value is the count of surviving rows moved.
    pub(crate) fn remove_at(&mut self, mut gone: &[usize]) -> usize {
        if gone.is_empty() { return 0; }
        let first = self.locate(gone[0]);
        let mut shifted = 0;
        for slab in &mut self.slabs[first..] {
            if gone.is_empty() { break; }
            let end = slab.start + slab.rows.len();
            if gone[0] >= end { continue; }
            let n = gone.partition_point(|&i| i < end);
            shifted += end - gone[0] - n;
            if n == 1 {
                slab.rows.remove(gone[0] - slab.start);
            } else {
                let mut i = slab.start;
                let mut next = 0;
                slab.rows.retain(|_| {
                    let keep = next == n || i != gone[next];
                    i += 1;
                    next += usize::from(!keep);
                    keep
                });
            }
            gone = &gone[n..];
        }
        assert!(gone.is_empty());
        self.slabs.retain(|s| !s.rows.is_empty());
        self.reindex(first);
        shifted
    }

    /// Edit tools remove a whole face at a time. All places share a slab.
    pub(crate) fn drain(&mut self, r: Range<usize>) -> std::vec::IntoIter<Stand> {
        if r.is_empty() { return Vec::new().into_iter(); }
        let k = self.locate(r.start);
        let s = &mut self.slabs[k];
        let removed: Vec<_> = s.rows.drain(r.start - s.start..r.end - s.start).collect();
        if s.rows.is_empty() { self.slabs.remove(k); }
        self.reindex(k);
        removed.into_iter()
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&Stand) -> bool) {
        for s in &mut self.slabs { s.rows.retain(&mut keep); }
        self.slabs.retain(|s| !s.rows.is_empty());
        self.reindex(0);
    }

    // A diagnostic can append hypothetical, unsorted receivers for a light
    // pass. Preserve their order, including a repeated x after another slab.
    pub(crate) fn push(&mut self, row: Stand) {
        let k = self.slabs.len();
        if self.slabs.last().is_some_and(|s| s.rows[0].site.x == row.site.x) {
            self.slabs[k - 1].rows.push(row);
        } else {
            self.slabs.push(Slab { start: self.len, rows: vec![row] });
        }
        if self.len % STRIDE == 0 { self.hints.push((self.slabs.len() - 1) as u32); }
        self.len += 1;
    }

    #[cfg(test)]
    pub(crate) fn to_vec(&self) -> Vec<Stand> { self.view().to_vec() }
    #[cfg(test)]
    pub(crate) fn last(&self) -> Option<&Stand> { self.slabs.last()?.rows.last() }

    #[cfg(test)]
    pub(crate) fn sort_by_key<K: Ord>(&mut self, f: impl FnMut(&Stand) -> K) {
        let mut v = self.to_vec();
        v.sort_by_key(f);
        *self = v.into();
    }

    pub(crate) fn trim_capacity(&mut self) -> usize {
        use cubarium_voxel::memory::trim_vec;
        trim_vec(&mut self.slabs) + trim_vec(&mut self.hints)
            + self.slabs.iter_mut().map(|s| trim_vec(&mut s.rows)).sum::<usize>()
    }

    pub(crate) fn identity(&self) -> usize {
        self.slabs.as_ptr() as usize
    }
}

impl Index<usize> for StandStore {
    type Output = Stand;

    #[inline]
    fn index(&self, rank: usize) -> &Stand {
        let s = &self.slabs[self.locate(rank)];
        &s.rows[rank - s.start]
    }
}

impl IndexMut<usize> for StandStore {
    #[inline]
    fn index_mut(&mut self, rank: usize) -> &mut Stand {
        let i = self.locate(rank);
        let s = &mut self.slabs[i];
        &mut s.rows[rank - s.start]
    }
}

impl From<Vec<Stand>> for StandStore {
    fn from(v: Vec<Stand>) -> Self { v.as_slice().into() }
}

impl From<&[Stand]> for StandStore {
    fn from(v: &[Stand]) -> Self {
        let mut out = Self::default();
        for rows in v.chunk_by(|a, b| a.site.x == b.site.x) {
            out.slabs.push(Slab { start: 0, rows: rows.to_vec() });
        }
        out.reindex(0);
        out
    }
}

impl<'a> IntoIterator for &'a StandStore {
    type Item = &'a Stand;
    type IntoIter = StandIter<'a>;
    fn into_iter(self) -> Self::IntoIter { self.iter() }
}

impl<'a> IntoIterator for &'a mut StandStore {
    type Item = &'a mut Stand;
    type IntoIter = std::iter::FlatMap<slice::IterMut<'a, Slab>, &'a mut [Stand], fn(&'a mut Slab) -> &'a mut [Stand]>;
    fn into_iter(self) -> Self::IntoIter { self.slabs.iter_mut().flat_map(|s| &mut s.rows[..]) }
}

impl std::fmt::Debug for StandStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { self.view().fmt(f) }
}

impl PartialEq for StandStore {
    fn eq(&self, other: &Self) -> bool { self.view() == other.view() }
}

impl cubarium_voxel::memory::HeapBytes for StandStore {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        r.vec(&child(p, "slabs"), &self.slabs);
        r.vec(&child(p, "ranks"), &self.hints);
        for slab in &self.slabs { r.vec(p, &slab.rows); }
    }
}

// The saved sequence has exactly the same length prefix and elements as a
// Vec<Stand>. Slab boundaries and rank hints never enter the world file.
impl Serialize for StandStore {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

impl<'de> Deserialize<'de> for StandStore {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Rows;
        impl<'de> serde::de::Visitor<'de> for Rows {
            type Value = StandStore;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a sequence of plants")
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut rows: A) -> Result<StandStore, A::Error> {
                let mut store = StandStore::default();
                // Finish one slab at a time. Keep the append buffer's
                // geometric growth confined to the slab still being read.
                let finish = |s: &mut Slab| s.rows.shrink_to(s.rows.len() + s.rows.len() / 8);
                while let Some(row) = rows.next_element::<Stand>()? {
                    if let Some(s) = store.slabs.last_mut() {
                        let prev = s.rows.last().unwrap();
                        if (prev.site, prev.place) >= (row.site, row.place) {
                            return Err(serde::de::Error::custom("plant sites and places must be strictly ordered"));
                        }
                        if prev.site.x != row.site.x { finish(s); }
                    }
                    store.push(row);
                }
                if let Some(s) = store.slabs.last_mut() { finish(s); }
                Ok(store)
            }
        }
        d.deserialize_seq(Rows)
    }
}

#[derive(Clone, Copy)]
enum Source<'a> {
    Slabs(&'a StandStore),
    Flat(&'a [Stand]),
}

/// The complete list in site and place order. Borrowed flat lists are useful
/// for hand-built scenes and for a stand/ground-cover merge.
#[derive(Clone, Copy)]
pub struct StandView<'a>(Source<'a>);

impl<'a> StandView<'a> {
    pub fn from_slice(rows: &'a [Stand]) -> Self { Self(Source::Flat(rows)) }

    #[inline]
    pub fn len(self) -> usize {
        match self.0 { Source::Slabs(s) => s.len, Source::Flat(s) => s.len() }
    }

    pub fn is_empty(self) -> bool {
        match self.0 { Source::Slabs(s) => s.is_empty(), Source::Flat(s) => s.is_empty() }
    }

    #[inline]
    pub fn get(self, rank: usize) -> Option<&'a Stand> {
        match self.0 { Source::Slabs(s) => s.get(rank), Source::Flat(s) => s.get(rank) }
    }

    /// A flat scene or a single slab needs no page directory in the reader.
    pub fn as_slice(self) -> Option<&'a [Stand]> {
        match self.0 {
            Source::Flat(rows) => Some(rows),
            Source::Slabs(s) => match &s.slabs[..] {
                [] => Some(&[]),
                [one] => Some(&one.rows),
                _ => None,
            },
        }
    }

    pub fn first(self) -> Option<&'a Stand> { self.get(0) }
    pub fn last(self) -> Option<&'a Stand> { self.get(self.len().checked_sub(1)?) }
    pub fn iter(self) -> StandIter<'a> { self.range(..) }

    pub fn range(self, r: impl RangeBounds<usize>) -> StandIter<'a> {
        match self.0 {
            Source::Slabs(s) => s.range(r),
            Source::Flat(s) => StandIter::flat(&s[bounds(r, s.len())]),
        }
    }

    pub fn to_vec(self) -> Vec<Stand> {
        match self.0 {
            Source::Flat(s) => s.to_vec(),
            Source::Slabs(s) => {
                let mut out = Vec::with_capacity(s.len);
                for slab in &s.slabs { out.extend_from_slice(&slab.rows); }
                out
            }
        }
    }

    #[inline]
    pub fn partition_point(self, pred: impl FnMut(&Stand) -> bool) -> usize {
        match self.0 {
            Source::Slabs(s) => s.partition_point(pred),
            Source::Flat(s) => s.partition_point(pred),
        }
    }

    pub fn binary_search_by(self, mut f: impl FnMut(&Stand) -> Ordering) -> Result<usize, usize> {
        match self.0 {
            Source::Flat(s) => s.binary_search_by(f),
            Source::Slabs(s) => {
                let k = s.slabs.partition_point(|s| f(s.rows.last().unwrap()).is_lt());
                let page = s.slabs.get(k).ok_or(s.len)?;
                page.rows.binary_search_by(f).map(|i| page.start + i).map_err(|i| page.start + i)
            }
        }
    }

    pub fn binary_search_by_key<K: Ord>(self, key: &K, mut f: impl FnMut(&Stand) -> K) -> Result<usize, usize> {
        self.binary_search_by(|s| f(s).cmp(key))
    }

    #[inline]
    fn search_rows(self, x: u32) -> (usize, &'a [Stand]) {
        match self.0 {
            Source::Slabs(s) => s.x_rows(x),
            Source::Flat(s) => (0, s),
        }
    }

    pub(crate) fn at_site(self, site: Site) -> (usize, &'a [Stand]) {
        let (base, slab) = self.search_rows(site.x);
        let a = slab.partition_point(|s| s.site < site);
        let n = slab[a..].iter().take_while(|s| s.site == site).count();
        (base + a, &slab[a..a + n])
    }

    pub(crate) fn find(self, config: &FloraConfig, site: Site, layer: FaceLayer) -> Result<usize, usize> {
        let (base, slab) = self.search_rows(site.x);
        slab.binary_search_by(|s| config.stand_key(s).cmp(&(site, layer)))
            .map(|i| base + i).map_err(|i| base + i)
    }

    /// A hand-built list is never the source a live change log describes.
    pub(crate) fn belongs_to(self, store: &StandStore) -> bool {
        matches!(self.0, Source::Slabs(s) if std::ptr::eq(s, store))
    }

    /// Reject a caller's copy even when all its fields match.
    pub(crate) fn rank_of(self, row: &Stand) -> Option<usize> {
        let (base, rows) = self.search_rows(row.site.x);
        let offset = (std::ptr::from_ref(row) as usize).checked_sub(rows.as_ptr() as usize)?;
        let i = offset / std::mem::size_of::<Stand>();
        std::ptr::eq(rows.get(i)?, row).then_some(base + i)
    }
}

impl Index<usize> for StandView<'_> {
    type Output = Stand;
    #[inline]
    fn index(&self, rank: usize) -> &Stand {
        match self.0 { Source::Slabs(s) => &s[rank], Source::Flat(s) => &s[rank] }
    }
}

impl<'a> From<&'a [Stand]> for StandView<'a> {
    fn from(v: &'a [Stand]) -> Self { Self::from_slice(v) }
}
impl<'a> From<&'a Vec<Stand>> for StandView<'a> {
    fn from(v: &'a Vec<Stand>) -> Self { Self::from_slice(v) }
}
impl<'a, const N: usize> From<&'a [Stand; N]> for StandView<'a> {
    fn from(v: &'a [Stand; N]) -> Self { Self::from_slice(v) }
}
impl<'a> From<&'a StandStore> for StandView<'a> {
    fn from(v: &'a StandStore) -> Self { v.view() }
}
impl<'a> IntoIterator for StandView<'a> {
    type Item = &'a Stand;
    type IntoIter = StandIter<'a>;
    fn into_iter(self) -> StandIter<'a> { self.iter() }
}
impl<'a> IntoIterator for &StandView<'a> {
    type Item = &'a Stand;
    type IntoIter = StandIter<'a>;
    fn into_iter(self) -> StandIter<'a> { self.iter() }
}
impl std::fmt::Debug for StandView<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.debug_list().entries(self.iter()).finish() }
}
impl PartialEq for StandView<'_> {
    fn eq(&self, other: &Self) -> bool { self.len() == other.len() && self.iter().eq(other.iter()) }
}
impl PartialEq<&[Stand]> for StandView<'_> {
    fn eq(&self, other: &&[Stand]) -> bool { self.iter().eq(other.iter()) }
}
impl PartialEq<Vec<Stand>> for StandView<'_> {
    fn eq(&self, other: &Vec<Stand>) -> bool { self.iter().eq(other.iter()) }
}

fn bounds(r: impl RangeBounds<usize>, n: usize) -> Range<usize> {
    let start = match r.start_bound() {
        Bound::Included(&k) => k, Bound::Excluded(&k) => k.checked_add(1).unwrap(), Bound::Unbounded => 0,
    };
    let end = match r.end_bound() {
        Bound::Included(&k) => k.checked_add(1).unwrap(), Bound::Excluded(&k) => k, Bound::Unbounded => n,
    };
    assert!(start <= end && end <= n, "stand range {start}..{end} outside 0..{n}");
    start..end
}

/// Most calls advance an ordinary slice iterator. Only a boundary crossing
/// visits the directory. Front and back can advance independently.
#[derive(Clone)]
pub struct StandIter<'a> {
    front: slice::Iter<'a, Stand>,
    middle: slice::Iter<'a, Slab>,
    back: slice::Iter<'a, Stand>,
    remaining: usize,
}

impl<'a> StandIter<'a> {
    fn flat(rows: &'a [Stand]) -> Self {
        Self { front: rows.iter(), middle: [].iter(), back: [].iter(), remaining: rows.len() }
    }
}

impl<'a> Iterator for StandIter<'a> {
    type Item = &'a Stand;
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if let Some(s) = self.front.next() {
            self.remaining -= 1;
            return Some(s);
        }
        self.front = match self.middle.next() {
            Some(s) => s.rows.iter(),
            None => std::mem::take(&mut self.back),
        };
        let row = self.front.next()?;
        self.remaining -= 1;
        Some(row)
    }
    fn size_hint(&self) -> (usize, Option<usize>) { (self.remaining, Some(self.remaining)) }
}
impl DoubleEndedIterator for StandIter<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        if let Some(s) = self.back.next_back() {
            self.remaining -= 1;
            return Some(s);
        }
        self.back = match self.middle.next_back() {
            Some(s) => s.rows.iter(),
            None => std::mem::take(&mut self.front),
        };
        let row = self.back.next_back()?;
        self.remaining -= 1;
        Some(row)
    }
}
impl ExactSizeIterator for StandIter<'_> {}
impl std::iter::FusedIterator for StandIter<'_> {}

/// A scene's own copy. Each spare has a different cursor. Its slabs can
/// lag the live layer for several ticks and never share writable storage
/// with it. Hand-built scenes may instead supply an ordinary flat slice.
#[derive(Default)]
pub struct StandSnapshot(StandStore);

impl StandSnapshot {
    pub fn view(&self) -> StandView<'_> { self.0.view() }

    /// Update this spare from its own composed journal. Count row writes,
    /// including repeated hits, on the same basis as a dense scene copy.
    pub fn update(&mut self, live: StandView<'_>, touched: Option<&crate::TouchedSince<'_>>) -> usize {
        let src = match live.0 {
            Source::Slabs(src) => src,
            Source::Flat(rows) => {
                self.0 = rows.into();
                return rows.len();
            }
        };
        let dst = &mut self.0;
        let Some(t) = touched.filter(|t| t.splices.as_ref().map_or(dst.len == src.len, |s| {
            s.from_len as usize == dst.len && s.to_len as usize == src.len
        })) else {
            // A missed log still allows the spare to reuse its allocations.
            dst.slabs.truncate(src.slabs.len());
            for (old, page) in dst.slabs.iter_mut().zip(&src.slabs) {
                old.start = page.start;
                old.copy_rows(&page.rows);
            }
            dst.slabs.extend_from_slice(&src.slabs[dst.slabs.len()..]);
            dst.hints.clone_from(&src.hints);
            dst.len = src.len;
            return src.len;
        };

        let mut copied = 0;
        if let Some(edits) = &t.splices {
            // A gap between edits is reusable wherever the same rows have
            // the same *local* offset. A shift of all later global ranks
            // costs just a directory update, even across an empty slab.
            let starts = std::iter::once((0, 0)).chain(edits.list().iter()
                .map(|e| (e.old_range().end, e.new_range().end)));
            let ends = edits.list().iter().map(|e| e.new as usize).chain(std::iter::once(src.len));
            let mut gaps = starts.zip(ends).peekable();
            for (k, page) in src.slabs.iter().enumerate() {
                let x = page.rows[0].site.x;
                while dst.slabs.get(k).is_some_and(|old| old.rows[0].site.x < x) {
                    dst.slabs.remove(k);
                }
                if dst.slabs.get(k).is_none_or(|old| old.rows[0].site.x != x) {
                    dst.slabs.insert(k, page.clone());
                    copied += page.rows.len();
                    continue;
                }
                let old = &mut dst.slabs[k];
                let start = page.start;
                let end = start + page.rows.len();
                if old.rows.len() != page.rows.len() {
                    old.copy_rows(&page.rows);
                    copied += page.rows.len();
                } else {
                    let mut from = 0;
                    while let Some(&((was, now), until)) = gaps.peek() {
                        if now >= end { break; }
                        if until > start && was + start == now + old.start {
                            let keep = now.saturating_sub(start);
                            old.rows[from..keep].copy_from_slice(&page.rows[from..keep]);
                            copied += keep - from;
                            from = until.min(end) - start;
                        }
                        if until > end { break; }
                        gaps.next();
                    }
                    old.rows[from..].copy_from_slice(&page.rows[from..]);
                    copied += page.rows.len() - from;
                }
                old.start = start;
            }
            dst.slabs.truncate(src.slabs.len());
            dst.hints.clone_from(&src.hints);
            dst.len = src.len;
        }
        for &rank in t.stands.iter() {
            dst[rank as usize] = src[rank as usize];
        }
        copied + t.stands.len()
    }
}

impl cubarium_voxel::memory::HeapBytes for StandSnapshot {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) { self.0.heap_bytes(r, p) }
}
