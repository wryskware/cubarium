//! **The plant layer's change list** (FAUNA-MAPS M2, PLANT-CLOCK,
//! `design/fauna-shared-maps-plan-2026-10-31.md` §2): every stand, ground entry and covered vine
//! face whose stocks a consumer's take or a deposit may have moved since the log began, so a
//! derived cache (the animals' occupancy grid, their beacons) re-reads those entries instead of
//! comparing the whole layer every tick.
//!
//! The log lives in the crown cache ([`crate::CrownCache::touched`]): it begins where a crown
//! refresh ends. It begins afresh (a new id, empty) whenever anything else could have moved the layer: at
//! the start of every plant step, at every crown refresh (the end of a plant step, every command
//! and edit, a decode), and at every other change it does not list (a fixture's spur, a
//! diagnostic's thinning, a founding). A consumer holding a cursor of an older log then reads the
//! whole layer, as before. Between two such points the stand list and the covered faces keep
//! their order, so a stand is named by its index and a face by its slot; the ground can gain an
//! entry (a deposit on a new face), so it is named by site.
//!
//! What it lists: the entries whose stocks moved (a stand's wood, foliage, layer stocks,
//! reserve, parcel, nectar, fruit, crop; a ground entry's pools and seed banks, or its arrival;
//! a vine face's leaf, nectar, beads and visits). A clock that only a plant step reads (a face's
//! `fragmented_s`) is not a stock and is not listed, nor are the drink's water receipts
//! (`water_m3`, settled the tick after a plant step: observation). Possibly repeated, in the
//! order they happened. Observation, not state: never saved, and every copy is a new log.
//!
//! **A spread plant step** (PLANT-SPREAD C, [`crate::spread`]) does not begin it afresh: it
//! closes an **epoch** with the runs of the stand list it replaced ([`Splices`]), so the log
//! goes on across it. A consumer behind one or more epochs reads their composed splices
//! ([`TouchedSince::splices`]), drops what it held for the replaced runs, reads the new runs
//! afresh and shifts the rest; the stands listed before an epoch come back at their places
//! after it. A spread step's ground moves are not listed one by one: the epoch says the
//! ground may have moved anywhere ([`TouchedSince::ground_all`]).
//!
//! **The sight lists** (SIGHT-PUSH): beside what moved, the log lists what moved **what an
//! eye sees**, for the animals' sight grid: the stands whose footprint moved
//! ([`crate::sight`]; published by the crown publish and by a bite) and the ground faces whose
//! pile crossed a whole voxel ([`crate::FloraConfig::pile_cells`]; published wherever the
//! ground's listing is). Their stand indices follow the epochs' **structural** splices only
//! (births and deaths, not the re-read runs), so a reader that trusts them reads none of a
//! spread step's re-read stands. The piles' last published heights are kept here while the
//! log lasts ([`Touched::pile`]); while they are not known (a new log, a step that moved the
//! ground anywhere) every listed face is published, until [`Touched::sync_piles`].

use std::borrow::Cow;

use rustc_hash::FxHashMap;

use crate::splice::Splices;
use crate::Site;

/// The longest log kept before it begins afresh; a consumer behind it reads the whole layer.
/// A buffer size, not an ecological number.
const TOUCHED_CAP: usize = 1 << 16;

/// The most epochs kept (a spread step closes one or two a tick): a consumer further behind
/// reads the whole layer. A buffer size.
const EPOCH_CAP: usize = 24;

static NEXT_TOUCHED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A consumer's place in the change list ([`Touched::since`]). Positions count from the
/// log's beginning, so they survive the log dropping its oldest entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TouchCursor {
    id: u64,
    stands: u32,
    ground: u32,
    faces: u32,
    epochs: u32,
    sight_stands: u32,
    sight_ground: u32,
}

#[cfg(feature = "profile")]
impl crate::FloraView<'_> {
    /// On a whole sight comparison, record how far the reader fell behind and
    /// distinguish a missing journal from a view the journal does not describe.
    pub fn profile_sight_cursor(&self, cursor: TouchCursor, missing: bool) {
        use cubarium_voxel::profile::spot::count;
        let c = self.crowns;
        let now = self.touch_cursor();
        if now.id == cursor.id {
            for (key, end, start) in [
                ("grid.age.epochs", now.epochs, cursor.epochs),
                ("grid.age.stands", now.stands, cursor.stands),
                ("grid.age.ground", now.ground, cursor.ground),
                ("grid.age.faces", now.faces, cursor.faces),
                ("grid.age.sight_stands", now.sight_stands, cursor.sight_stands),
                ("grid.age.sight_ground", now.sight_ground, cursor.sight_ground),
            ] {
                count(key, u64::from(end.saturating_sub(start)));
            }
        }
        if missing {
            let reason = if c.generation == 0 || now.id == 0 {
                "grid.reject.no_log"
            } else if c.stands_at != self.stands.as_ptr() as usize {
                "grid.reject.stands_address"
            } else if c.reach.len() != self.stands.len() {
                "grid.reject.reach_length"
            } else if now.id != cursor.id {
                "grid.reject.reset"
            } else {
                "grid.reject.expired"
            };
            count(reason, 1);
        }
    }
}

/// What moved since a cursor ([`Touched::since`]): stand indices (in the list as it is now),
/// ground sites and vine face slots, possibly repeated, and the stand list's edits.
#[derive(Clone, Debug)]
pub struct TouchedSince<'a> {
    pub stands: Cow<'a, [u32]>,
    /// Changed sites, including a departure when an excavation closed a splice epoch.
    pub ground: &'a [Site],
    pub faces: &'a [u32],
    /// PLANT-SPREAD C: the stand list's edit since the cursor (the epochs' splices
    /// composed), `None` when it kept every entry in place. `stands` is in the list after it.
    pub splices: Option<Cow<'a, Splices>>,
    /// PLANT-SPREAD C: a spread step since the cursor may have moved the ground anywhere;
    /// `ground` then names only the consumers' own takes and deposits.
    pub ground_all: bool,
    /// SIGHT-PUSH: the stands whose footprint moved (indices in the list now), possibly
    /// repeated.
    pub sight_stands: Cow<'a, [u32]>,
    /// SIGHT-PUSH: the ground faces whose pile's whole voxels moved, or that came or went with
    /// a pile, possibly repeated (while `ground_all`, not every face a step moved is named).
    pub sight_ground: &'a [Site],
    /// SIGHT-PUSH: the stand list's structural edit since the cursor (births and deaths,
    /// the epochs' structural splices composed), `None` when it kept every entry in place.
    /// `sight_stands` is in the list after it.
    pub sight_splices: Option<Cow<'a, Splices>>,
}

impl TouchedSince<'_> {
    /// Nothing moved.
    pub fn is_empty(&self) -> bool {
        self.stands.is_empty() && self.ground.is_empty() && self.faces.is_empty() && self.splices.is_none() && !self.ground_all
    }
}

/// One closed epoch: the stand list's edit, made when the logs stood at `at`.
#[derive(Clone, Debug)]
struct Epoch {
    /// The logs' lengths (from their beginning) when it closed: stands, ground, faces,
    /// sight stands, sight ground.
    at: [u32; 5],
    splices: Splices,
    /// SIGHT-PUSH: the same edit without its re-read runs.
    structural: Splices,
    ground_all: bool,
}

/// The change list (module note).
#[derive(Debug)]
pub struct Touched {
    id: u64,
    stands: Vec<u32>,
    ground: Vec<Site>,
    faces: Vec<u32>,
    epochs: Vec<Epoch>,
    /// SIGHT-PUSH: the sight lists (module note).
    sight_stands: Vec<u32>,
    sight_ground: Vec<Site>,
    /// SIGHT-PUSH: every face whose pile fills a whole voxel, with its voxels, as last
    /// published in this log; `None` while not known (every listed face is then published).
    piles: Option<FxHashMap<Site, u32>>,
    /// SIGHT-PUSH: the address of the layer's ground list after the last write this log
    /// listed ([`Touched::ground_written`]); 0 for none.
    ground_at: usize,
    /// How many entries of each log (stands, ground, faces), how many epochs, and how many
    /// entries of each sight list were dropped from the front.
    base: [u32; 6],
}

impl Default for Touched {
    fn default() -> Touched {
        Touched {
            id: NEXT_TOUCHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            stands: Vec::new(),
            ground: Vec::new(),
            faces: Vec::new(),
            epochs: Vec::new(),
            sight_stands: Vec::new(),
            sight_ground: Vec::new(),
            piles: None,
            ground_at: 0,
            base: [0; 6],
        }
    }
}

/// Every copy is a new log: a consumer holding the original's cursor reads the copy whole.
impl Clone for Touched {
    fn clone(&self) -> Touched {
        Touched::default()
    }
}

impl Touched {
    /// The end of the log: a consumer that has read the layer as it stands now keeps this.
    pub fn cursor(&self) -> TouchCursor {
        TouchCursor {
            id: self.id,
            stands: self.base[0] + self.stands.len() as u32,
            ground: self.base[1] + self.ground.len() as u32,
            faces: self.base[2] + self.faces.len() as u32,
            epochs: self.base[3] + self.epochs.len() as u32,
            sight_stands: self.base[4] + self.sight_stands.len() as u32,
            sight_ground: self.base[5] + self.sight_ground.len() as u32,
        }
    }

    /// The log's identity: a record published in it ([`crate::sight::SightRec`]) is known
    /// while the log lasts. 0 for no log.
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// No log: [`crate::CrownCache::none`]'s, which promises nothing ([`Touched::since`] is
    /// always `None`).
    pub(crate) const NONE: Touched = Touched {
        id: 0,
        stands: Vec::new(),
        ground: Vec::new(),
        faces: Vec::new(),
        epochs: Vec::new(),
        sight_stands: Vec::new(),
        sight_ground: Vec::new(),
        piles: None,
        ground_at: 0,
        base: [0; 6],
    };

    /// **What moved since `cursor`**, or `None` when the log began afresh since (anything it
    /// does not list may have moved), or this is no log: the consumer then reads the whole layer.
    pub fn since(&self, cursor: TouchCursor) -> Option<TouchedSince<'_>> {
        let within = |at: u32, base: u32, len: usize| at >= base && (at - base) as usize <= len;
        let ok = self.id != 0
            && cursor.id == self.id
            && within(cursor.stands, self.base[0], self.stands.len())
            && within(cursor.ground, self.base[1], self.ground.len())
            && within(cursor.faces, self.base[2], self.faces.len())
            && within(cursor.epochs, self.base[3], self.epochs.len())
            && within(cursor.sight_stands, self.base[4], self.sight_stands.len())
            && within(cursor.sight_ground, self.base[5], self.sight_ground.len());
        if !ok {
            return None;
        }
        let from = [cursor.stands - self.base[0], cursor.ground - self.base[1], cursor.faces - self.base[2]].map(|x| x as usize);
        let epochs = &self.epochs[(cursor.epochs - self.base[3]) as usize..];
        let listed = &self.stands[from[0]..];
        let (stands, splices) = match epochs {
            [] => (Cow::Borrowed(listed), None),
            _ => {
                let splices = epochs[1..].iter().fold(Cow::Borrowed(&epochs[0].splices), |acc, e| Cow::Owned(acc.then(&e.splices)));
                // Each listed stand through the epochs closed after it was listed; one a run
                // replaced since is read afresh with that run.
                let mut out = Vec::with_capacity(listed.len());
                for (k, &si) in listed.iter().enumerate() {
                    let at = self.base[0] + (from[0] + k) as u32;
                    let mut i = Some(si);
                    for e in epochs.iter().filter(|e| e.at[0] > at) {
                        i = i.and_then(|i| e.splices.map(i));
                    }
                    out.extend(i);
                }
                (Cow::Owned(out), Some(splices))
            }
        };
        // SIGHT-PUSH: the sight stands through the structural edits closed after each.
        let sight_from = (cursor.sight_stands - self.base[4]) as usize;
        let sight_listed = &self.sight_stands[sight_from..];
        let (sight_stands, sight_splices) = match epochs {
            [] => (Cow::Borrowed(sight_listed), None),
            _ => {
                let structural =
                    epochs[1..].iter().fold(Cow::Borrowed(&epochs[0].structural), |acc, e| Cow::Owned(acc.then(&e.structural)));
                let mut out = Vec::with_capacity(sight_listed.len());
                for (k, &si) in sight_listed.iter().enumerate() {
                    let at = self.base[4] + (sight_from + k) as u32;
                    let mut i = Some(si);
                    for e in epochs.iter().filter(|e| e.at[3] > at) {
                        i = i.and_then(|i| e.structural.map(i));
                    }
                    out.extend(i);
                }
                let structural = if structural.is_identity() { None } else { Some(structural) };
                (Cow::Owned(out), structural)
            }
        };
        Some(TouchedSince {
            stands,
            ground: &self.ground[from[1]..],
            faces: &self.faces[from[2]..],
            splices,
            ground_all: epochs.iter().any(|e| e.ground_all),
            sight_stands,
            sight_ground: &self.sight_ground[(cursor.sight_ground - self.base[5]) as usize..],
            sight_splices,
        })
    }

    /// Begin afresh: every cursor held is stale.
    pub(crate) fn restart(&mut self) {
        self.id = NEXT_TOUCHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.stands.clear();
        self.ground.clear();
        self.faces.clear();
        self.epochs.clear();
        self.sight_stands.clear();
        self.sight_ground.clear();
        self.piles = None;
        self.ground_at = 0;
        self.base = [0; 6];
    }

    /// SIGHT-PUSH: the layer's ground list is at `address` after a write this log listed.
    /// A write that inserts an entry may move the list; a reader holding the list's old
    /// address knows from this that the list now at `address` is the one the log describes
    /// (and not a view built by hand over another), and reads it from the log.
    pub(crate) fn ground_written(&mut self, address: usize) {
        self.ground_at = address;
    }

    /// [`Touched::ground_written`]'s last address, 0 for none in this log.
    pub(crate) fn ground_at(&self) -> usize {
        self.ground_at
    }

    /// **Close an epoch** (PLANT-SPREAD C): the stand list was edited by `splices`, and when
    /// `ground_all`, the ground may have moved anywhere. The log goes on; the oldest epoch
    /// past [`EPOCH_CAP`] is dropped with the entries before it.
    /// SIGHT-PUSH: `structural` is the same edit without its re-read runs (`splices` itself
    /// when it re-read none); when `ground_all`, the piles' heights are no longer known.
    pub(crate) fn epoch(&mut self, splices: Splices, structural: Splices, ground_all: bool) {
        let at = [
            self.base[0] + self.stands.len() as u32,
            self.base[1] + self.ground.len() as u32,
            self.base[2] + self.faces.len() as u32,
            self.base[4] + self.sight_stands.len() as u32,
            self.base[5] + self.sight_ground.len() as u32,
        ];
        if ground_all {
            self.piles = None;
        }
        self.epochs.push(Epoch { at, splices, structural, ground_all });
        if self.epochs.len() > EPOCH_CAP {
            self.drop_oldest_epoch();
        }
    }

    /// The oldest epoch dropped with the entries listed before it closed. A cursor still
    /// valid after this was taken after the dropped epoch closed.
    fn drop_oldest_epoch(&mut self) {
        let gone = self.epochs.remove(0);
        // The logs by their place in `base`: stands, ground, faces, (epochs), sight stands,
        // sight ground.
        for (k, log) in [0usize, 1, 2, 4, 5].into_iter().zip(gone.at) {
            let drop = (log - self.base[k]) as usize;
            match k {
                0 => drop_front(&mut self.stands, drop),
                1 => drop_front(&mut self.ground, drop),
                2 => drop_front(&mut self.faces, drop),
                4 => drop_front(&mut self.sight_stands, drop),
                _ => drop_front(&mut self.sight_ground, drop),
            }
            self.base[k] = log;
        }
        self.base[3] += 1;
    }

    /// Whether a log is at its cap, after dropping the oldest epochs to make room
    /// (PLANT-SPREAD F: a spread step lists its slice's ground every tick; a consumer a
    /// whole cap behind reads the layer whole, as it would after a new beginning).
    fn full(&mut self) -> bool {
        let at_cap = |t: &Touched| {
            t.stands.len() >= TOUCHED_CAP
                || t.ground.len() >= TOUCHED_CAP
                || t.faces.len() >= TOUCHED_CAP
                || t.sight_stands.len() >= TOUCHED_CAP
                || t.sight_ground.len() >= TOUCHED_CAP
        };
        while at_cap(self) && !self.epochs.is_empty() {
            self.drop_oldest_epoch();
        }
        at_cap(self)
    }

    /// Stand `index` of the layer's list moved.
    pub(crate) fn stand(&mut self, index: usize) {
        if self.full() {
            self.restart();
            return;
        }
        self.stands.push(index as u32);
    }

    /// The ground entry on `site` moved or arrived.
    pub(crate) fn ground(&mut self, site: Site) {
        if self.full() {
            self.restart();
            return;
        }
        self.ground.push(site);
    }

    /// SIGHT-PUSH: stand `index` of the layer's list moved its footprint.
    pub(crate) fn sight_stand(&mut self, index: usize) {
        if self.full() {
            self.restart();
            return;
        }
        self.sight_stands.push(index as u32);
    }

    /// SIGHT-PUSH: the ground face `site`, listed as moved, now has a pile of `cells` whole
    /// voxels (0 for none, or no entry): published when that is not the height last
    /// published, or always while the heights are not known.
    pub(crate) fn pile(&mut self, site: Site, cells: u32) {
        let moved = match &mut self.piles {
            None => true,
            Some(piles) => {
                let was = piles.get(&site).copied().unwrap_or(0);
                if was != cells {
                    if cells == 0 {
                        piles.remove(&site);
                    } else {
                        piles.insert(site, cells);
                    }
                }
                was != cells
            }
        };
        if !moved {
            return;
        }
        if self.full() {
            self.restart();
            return;
        }
        self.sight_ground.push(site);
    }

    /// SIGHT-PUSH: the piles' heights known again, read off `ground`: a call at a moment when
    /// every move made so far is listed (the end of a plant step), so that each face's height
    /// read here is the one its last listing published, or will be. Nothing when known.
    pub(crate) fn sync_piles(&mut self, ground: &[crate::Ground], cells: impl Fn(&crate::Ground) -> u32) {
        if self.piles.is_some() || self.id == 0 {
            return;
        }
        let mut piles = FxHashMap::default();
        for g in ground {
            let n = cells(g);
            if n > 0 {
                piles.insert(g.site, n);
            }
        }
        self.piles = Some(piles);
    }

    /// Whether the piles' heights are known.
    #[cfg(test)]
    pub(crate) fn piles_known(&self) -> bool {
        self.piles.is_some()
    }

    /// The covered vine face in `slot` moved.
    pub(crate) fn face(&mut self, slot: usize) {
        if self.full() {
            self.restart();
            return;
        }
        self.faces.push(slot as u32);
    }
}

fn drop_front<T>(v: &mut Vec<T>, n: usize) {
    v.drain(..n.min(v.len()));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// PLANT-SPREAD F: a log at its cap makes room by dropping its oldest epochs, so a reader
    /// one epoch behind still reads the list, and one behind the dropped epochs reads whole.
    #[test]
    fn a_full_log_drops_its_oldest_epochs_instead_of_beginning_afresh() {
        let mut t = Touched::default();
        let site = |i: usize| Site { x: (i % 1000) as u32, y: 0, z: (i / 1000) as u32 };
        let old = t.cursor();
        let per = TOUCHED_CAP / 4 + 1;
        let mut last = old;
        for e in 0..4 {
            last = t.cursor();
            for i in 0..per {
                t.ground(site(e * per + i));
            }
            t.epoch(Splices::identity(0), Splices::identity(0), false);
        }
        // The fourth epoch's entries found the log at its cap: the oldest made room.
        assert!(t.since(old).is_none(), "a reader behind the dropped epoch reads whole");
        let since = t.since(last).expect("a reader one epoch behind still reads the list");
        assert_eq!(since.ground.len(), per, "the last epoch's entries");
        assert_eq!(t.cursor().id, old.id, "the log did not begin afresh");
    }
}
