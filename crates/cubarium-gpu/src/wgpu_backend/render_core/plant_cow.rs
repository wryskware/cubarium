//! APP-STALL-2: **dense per-slot tables in shared chunks**. A dense revision's back copy
//! (`plant_revision.rs`'s `freeze`) copies the whole `LifeFeed`; with 150k stands its
//! records (19 MB) and stand ranges (a hash map of 150k entries) cost the presenter about
//! 4 ms on the freeze's frame, and the same again to free. Here each table is a list of
//! chunks behind `Arc`s: a copy shares every chunk, and a write copies only the chunk it
//! lands in, and only while the other copy still shares it.
use std::sync::Arc;

const CHUNK: usize = 1024;

/// A table of `T` by slot, every slot `T::default()` until written.
#[derive(Clone, Default)]
pub(super) struct CowVec<T: Clone + Default> {
    chunks: Vec<Arc<Vec<T>>>,
    len: usize,
}

impl<T: Clone + Default> CowVec<T> {
    /// One past the highest slot written.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn get(&self, i: usize) -> Option<&T> {
        if i >= self.len {
            return None;
        }
        self.chunks.get(i / CHUNK).map(|c| &c[i % CHUNK])
    }

    /// Write slot `i` (the table grows to hold it).
    pub fn set(&mut self, i: usize, v: T) {
        if self.chunks.len() <= i / CHUNK {
            self.chunks.resize_with(i / CHUNK + 1, || Arc::new(vec![T::default(); CHUNK]));
        }
        Arc::make_mut(&mut self.chunks[i / CHUNK])[i % CHUNK] = v;
        self.len = self.len.max(i + 1);
    }

    /// Every slot below [`Self::len`], in order.
    pub fn iter(&self) -> impl Iterator<Item = &T> + '_ {
        self.chunks.iter().flat_map(|c| c.iter()).take(self.len)
    }
}

/// A map from slot to `T`, dense by slot (a hash map's calls, ascending keys).
#[derive(Clone)]
pub(super) struct CowSlots<T: Clone> {
    chunks: Vec<Arc<Vec<Option<T>>>>,
    count: usize,
}

impl<T: Clone> Default for CowSlots<T> {
    fn default() -> Self {
        CowSlots { chunks: Vec::new(), count: 0 }
    }
}

impl<T: Clone> CowSlots<T> {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.count
    }

    pub fn get(&self, k: &u32) -> Option<&T> {
        let k = *k as usize;
        self.chunks.get(k / CHUNK)?[k % CHUNK].as_ref()
    }

    /// The entry, its chunk made this copy's own first.
    pub fn get_mut(&mut self, k: &u32) -> Option<&mut T> {
        let k = *k as usize;
        let chunk = self.chunks.get_mut(k / CHUNK)?;
        if chunk[k % CHUNK].is_none() {
            return None;
        }
        Arc::make_mut(chunk)[k % CHUNK].as_mut()
    }

    pub fn insert(&mut self, k: u32, v: T) -> Option<T> {
        let k = k as usize;
        if self.chunks.len() <= k / CHUNK {
            self.chunks.resize_with(k / CHUNK + 1, || Arc::new(vec![None; CHUNK]));
        }
        let old = Arc::make_mut(&mut self.chunks[k / CHUNK])[k % CHUNK].replace(v);
        self.count += usize::from(old.is_none());
        old
    }

    pub fn remove(&mut self, k: &u32) -> Option<T> {
        let k = *k as usize;
        let chunk = self.chunks.get_mut(k / CHUNK)?;
        chunk[k % CHUNK].as_ref()?;
        let old = Arc::make_mut(chunk)[k % CHUNK].take();
        self.count -= 1;
        old
    }

    /// Every key, ascending.
    pub fn keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.chunks.iter().enumerate().flat_map(|(n, c)| {
            c.iter().enumerate().filter(|(_, e)| e.is_some()).map(move |(i, _)| (n * CHUNK + i) as u32)
        })
    }
}

impl<T: Clone> std::ops::Index<&u32> for CowSlots<T> {
    type Output = T;
    fn index(&self, k: &u32) -> &T {
        self.get(k).expect("no entry for the slot")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_shares_its_chunks_until_one_side_writes_and_a_write_stays_on_its_side() {
        let mut a: CowSlots<u32> = CowSlots::default();
        a.insert(3, 30);
        a.insert(2000, 7);
        let mut b = a.clone();
        assert!(Arc::ptr_eq(&a.chunks[0], &b.chunks[0]) && Arc::ptr_eq(&a.chunks[1], &b.chunks[1]));
        *b.get_mut(&3).unwrap() = 31;
        b.remove(&2000);
        b.insert(5, 50);
        assert_eq!((a.get(&3), a.get(&2000), a.get(&5)), (Some(&30), Some(&7), None));
        assert_eq!((b.get(&3), b.get(&2000), b.get(&5)), (Some(&31), None, Some(&50)));
        assert_eq!((a.len(), b.len()), (2, 2));
        assert_eq!(a.keys().collect::<Vec<_>>(), [3, 2000]);
        assert_eq!(b.keys().collect::<Vec<_>>(), [3, 5]);
        // Neither missing key nor a read copies a chunk.
        assert!(b.get_mut(&9).is_none() && b.remove(&9).is_none());
    }

    #[test]
    fn a_table_reads_default_until_written_and_its_copy_keeps_the_old_values() {
        let mut a: CowVec<u64> = CowVec::default();
        a.set(1500, 9);
        assert_eq!((a.len(), a.get(0), a.get(1500), a.get(1501)), (1501, Some(&0), Some(&9), None));
        let b = a.clone();
        a.set(1500, 10);
        a.set(5, 1);
        assert_eq!((b.get(1500), b.get(5)), (Some(&9), Some(&0)));
        assert_eq!(a.iter().filter(|&&v| v != 0).count(), 2);
        assert_eq!(b.iter().count(), 1501);
    }
}
