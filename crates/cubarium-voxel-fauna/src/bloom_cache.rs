//! **The stage's blooms kept across ticks** (FAUNA-FLOOR): the flower heads every flyer's fan
//! reads ([`Blooms::bucketed`]) used to be read afresh by every controller stage that had a
//! flyer due: every stand of the plant layer looked at for its nectar (about 165,000 on
//! World 5), on one thread, every tick, to list a few hundred heads.
//!
//! This keeps the list from the last stage that read it and brings it up to the plant layer
//! as it stands now through the plant layer's change list ([`FloraView::touched_since`]): the
//! spread plant steps' splices (the runs of the stand list a slice replaced: their entries
//! dropped, the new runs read afresh, every other entry shifted with its stand) and then every
//! stand a take or a deposit moved since (read again). A stand the list does not name and no
//! splice replaced is the stand the last read saw, so its entry is the one held. When the list
//! cannot say (it began afresh, the crowns were refreshed, a hand-built view, another layer)
//! the whole layer is read, as before. The blocks ([`BloomBlocks`]) are cut again only when
//! the list's entries changed.
//!
//! The law: the list and its blocks are [`Blooms::bucketed`]'s for the view, every time
//! (checked against a full build in debug builds and by the `blooms_patch` oracle).
//! Observation, not state: never saved, read afresh after a load.

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::{FloraView, TouchCursor, TouchedSince};

use super::{BloomBlocks, Blooms, bloom_entry};

/// One head as the list holds it ([`Blooms`]'s entries).
type Head = (i64, i64, i64, f64);

/// What a held read is valid under besides the change list: the crowns' refresh (a plant
/// step that was not spread, a command, a decode draws a new one), matter introduced by hand,
/// and the world's plane and block size the blocks were cut for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key {
    generation: u64,
    seeded_bits: u64,
    width: u32,
    depth: u32,
    voxel_bits: u64,
    wraps_z: bool,
    block_bits: u64,
}

impl Key {
    fn of(view: &VoxelView<'_>, fv: &FloraView<'_>, block_m: f64) -> Key {
        let c = view.config;
        Key {
            generation: fv.crowns.generation(),
            seeded_bits: fv.ledger.seeded_organic_in.to_bits(),
            width: c.width,
            depth: c.depth,
            voxel_bits: c.voxel_m.to_bits(),
            wraps_z: c.topology.wraps_z(),
            block_bits: block_m.to_bits(),
        }
    }
}

/// How the last [`BloomCache::refresh`] brought the list up (tests and the probe's counts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Read {
    /// Every stand was read (no list to patch from).
    pub(crate) whole: bool,
    /// Stands whose entry was read (all of them for a whole read).
    pub(crate) stands: usize,
    /// The blocks were cut again.
    pub(crate) blocks: bool,
}

/// The kept blooms (module note). Default: nothing held, the next read is whole.
#[derive(Clone, Debug, Default)]
pub(crate) struct BloomCache {
    /// The list and its blocks, as [`Blooms::bucketed`] builds them.
    blooms: Option<Blooms>,
    /// The stand index of each entry of the list, ascending (the list is in stand order).
    at: Vec<u32>,
    /// The change list's end when the list was last brought up, and the stand count then.
    touch: Option<TouchCursor>,
    stands: usize,
    key: Option<Key>,
    pub(crate) last: Read,
}

/// Two heads are the same entry, to the bit.
fn same(a: &Head, b: &Head) -> bool {
    a.0 == b.0 && a.1 == b.1 && a.2 == b.2 && a.3.to_bits() == b.3.to_bits()
}

impl BloomCache {
    /// **The blooms of `fv`, bucketed in blocks of `block_m`**: [`Blooms::bucketed`]'s, brought
    /// up from the last read where the change list allows (module note).
    pub(crate) fn refresh(&mut self, view: &VoxelView<'_>, fv: &FloraView<'_>, block_m: f64) -> &Blooms {
        let key = Key::of(view, fv, block_m);
        let listed = match (&self.blooms, self.key, self.touch) {
            (Some(_), Some(k), Some(t)) if k == key && patch_on() => fv.touched_since(t),
            _ => None,
        };
        let mut read = Read::default();
        let patched = listed.is_some_and(|l| self.patch(fv, &l, &mut read));
        if !patched {
            read = Read { whole: true, stands: fv.stands.len(), blocks: true };
            self.at.clear();
            let mut list = Vec::new();
            for (i, s) in fv.stands.iter().enumerate() {
                if let Some(e) = bloom_entry(fv, s) {
                    self.at.push(i as u32);
                    list.push(e);
                }
            }
            self.blooms = Some(Blooms(list, None));
        }
        let blooms = self.blooms.as_mut().expect("the list was just brought up");
        if read.blocks {
            blooms.1 = BloomBlocks::of(view, &blooms.0, block_m);
        }
        self.touch = Some(fv.touch_cursor());
        self.stands = fv.stands.len();
        self.key = Some(key);
        self.last = read;
        #[cfg(feature = "profile")]
        {
            use cubarium_voxel::profile::{Count, add};
            add(Count::BloomStandsRead, read.stands as u64);
            add(Count::BloomHeads, blooms.0.len() as u64);
            add(Count::BloomBlockCuts, u64::from(read.blocks));
        }
        let blooms = self.blooms.as_ref().expect("the list was just brought up");
        // The law, in debug builds and under the oracle: a whole build's list and blocks.
        let oracle = crate::maps::clock_oracle_on();
        if cfg!(debug_assertions) || oracle {
            let same = blooms.same_as(&Blooms::bucketed(view, fv, block_m));
            if oracle {
                crate::maps::clock_book(crate::maps::ClockOracle::BloomsPatch, same);
            }
            debug_assert!(same, "FAUNA-FLOOR: the kept blooms are a whole build's");
        }
        blooms
    }

    /// The blooms as the last [`BloomCache::refresh`] left them (what it returned), `None`
    /// before the first.
    pub(crate) fn held(&self) -> Option<&Blooms> {
        self.blooms.as_ref()
    }

    /// The held list brought up by `listed` (module note); `false` when it cannot be (the
    /// counts disagree with the read it was taken at), and the caller reads the whole layer.
    fn patch(&mut self, fv: &FloraView<'_>, listed: &TouchedSince<'_>, read: &mut Read) -> bool {
        let n = fv.stands.len();
        let Some(blooms) = self.blooms.as_mut() else { return false };
        let list = &mut blooms.0;
        let mut changed = false;
        match &listed.splices {
            Some(sp) => {
                if sp.from_len as usize != self.stands || sp.to_len as usize != n {
                    return false;
                }
                let mut at = Vec::with_capacity(self.at.len() + 16);
                let mut heads: Vec<Head> = Vec::with_capacity(list.len() + 16);
                let (mut k, mut shift) = (0usize, 0i64);
                for s in sp.list() {
                    while k < self.at.len() && self.at[k] < s.old {
                        at.push((i64::from(self.at[k]) + shift) as u32);
                        heads.push(list[k]);
                        k += 1;
                    }
                    // The replaced run's entries, against the new run's read below.
                    let from = heads.len();
                    let mut gone: Vec<Head> = Vec::new();
                    while k < self.at.len() && (self.at[k] as usize) < s.old_range().end {
                        gone.push(list[k]);
                        k += 1;
                    }
                    for i in s.new_range() {
                        read.stands += 1;
                        if let Some(e) = bloom_entry(fv, &fv.stands[i]) {
                            at.push(i as u32);
                            heads.push(e);
                        }
                    }
                    let new = &heads[from..];
                    changed |= gone.len() != new.len() || gone.iter().zip(new).any(|(a, b)| !same(a, b));
                    shift = i64::from(s.new) + i64::from(s.new_len) - i64::from(s.old) - i64::from(s.old_len);
                }
                while k < self.at.len() {
                    at.push((i64::from(self.at[k]) + shift) as u32);
                    heads.push(list[k]);
                    k += 1;
                }
                self.at = at;
                *list = heads;
            }
            None => {
                if self.stands != n {
                    return false;
                }
            }
        }
        // Every stand a take or a deposit moved since, in the list as it is now.
        let mut moved: Vec<u32> = listed.stands.to_vec();
        moved.sort_unstable();
        moved.dedup();
        for si in moved {
            let Some(s) = fv.stands.get(si as usize) else { return false };
            read.stands += 1;
            let e = bloom_entry(fv, s);
            match (self.at.binary_search(&si), e) {
                (Ok(k), Some(e)) => {
                    if !same(&list[k], &e) {
                        list[k] = e;
                        changed = true;
                    }
                }
                (Ok(k), None) => {
                    self.at.remove(k);
                    list.remove(k);
                    changed = true;
                }
                (Err(k), Some(e)) => {
                    self.at.insert(k, si);
                    list.insert(k, e);
                    changed = true;
                }
                (Err(_), None) => {}
            }
        }
        read.blocks = changed || blooms.1.is_none();
        true
    }
}

impl Blooms {
    /// The same list, to the bit, and the same blocks.
    pub(crate) fn same_as(&self, other: &Blooms) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| same(a, b)) && self.1 == other.1
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: read the whole layer at every refresh (the kept list off).
    pub(crate) static PATCH_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Tests: this thread's [`PATCH_OFF`], for a refresh run on a pool worker to carry
/// ([`with_patch_off`]; ANIMAL-WARM runs the stage's refresh beside others on the pool).
#[cfg(test)]
pub(crate) fn patch_off() -> bool {
    PATCH_OFF.with(|c| c.get())
}

/// Tests: `f` with this thread's [`PATCH_OFF`] at `off`, put back after.
#[cfg(test)]
pub(crate) fn with_patch_off<R>(off: bool, f: impl FnOnce() -> R) -> R {
    let was = PATCH_OFF.with(|c| c.replace(off));
    let out = f();
    PATCH_OFF.with(|c| c.set(was));
    out
}

/// Whether a refresh may bring the held list up (tests switch it off).
fn patch_on() -> bool {
    #[cfg(test)]
    {
        !PATCH_OFF.with(|c| c.get())
    }
    #[cfg(not(test))]
    {
        true
    }
}

#[cfg(test)]
#[path = "bloom_cache_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "bloom_cache_indep_tests.rs"]
mod indep_tests;
