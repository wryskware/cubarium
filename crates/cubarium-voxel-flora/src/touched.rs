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

use std::borrow::Cow;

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
    /// The logs' lengths (from their beginning) when it closed: stands, ground, faces.
    at: [u32; 3],
    splices: Splices,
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
    /// How many entries of each log (stands, ground, faces) and how many epochs were
    /// dropped from the front.
    base: [u32; 4],
}

impl Default for Touched {
    fn default() -> Touched {
        Touched {
            id: NEXT_TOUCHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            stands: Vec::new(),
            ground: Vec::new(),
            faces: Vec::new(),
            epochs: Vec::new(),
            base: [0; 4],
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
        }
    }

    /// No log: [`crate::CrownCache::none`]'s, which promises nothing ([`Touched::since`] is
    /// always `None`).
    pub(crate) const NONE: Touched =
        Touched { id: 0, stands: Vec::new(), ground: Vec::new(), faces: Vec::new(), epochs: Vec::new(), base: [0; 4] };

    /// **What moved since `cursor`**, or `None` when the log began afresh since (anything it
    /// does not list may have moved), or this is no log: the consumer then reads the whole layer.
    pub fn since(&self, cursor: TouchCursor) -> Option<TouchedSince<'_>> {
        let within = |at: u32, base: u32, len: usize| at >= base && (at - base) as usize <= len;
        let ok = self.id != 0
            && cursor.id == self.id
            && within(cursor.stands, self.base[0], self.stands.len())
            && within(cursor.ground, self.base[1], self.ground.len())
            && within(cursor.faces, self.base[2], self.faces.len())
            && within(cursor.epochs, self.base[3], self.epochs.len());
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
        Some(TouchedSince {
            stands,
            ground: &self.ground[from[1]..],
            faces: &self.faces[from[2]..],
            splices,
            ground_all: epochs.iter().any(|e| e.ground_all),
        })
    }

    /// Begin afresh: every cursor held is stale.
    pub(crate) fn restart(&mut self) {
        self.id = NEXT_TOUCHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.stands.clear();
        self.ground.clear();
        self.faces.clear();
        self.epochs.clear();
        self.base = [0; 4];
    }

    /// **Close an epoch** (PLANT-SPREAD C): the stand list was edited by `splices`, and when
    /// `ground_all`, the ground may have moved anywhere. The log goes on; the oldest epoch
    /// past [`EPOCH_CAP`] is dropped with the entries before it.
    pub(crate) fn epoch(&mut self, splices: Splices, ground_all: bool) {
        let at = [
            self.base[0] + self.stands.len() as u32,
            self.base[1] + self.ground.len() as u32,
            self.base[2] + self.faces.len() as u32,
        ];
        self.epochs.push(Epoch { at, splices, ground_all });
        if self.epochs.len() > EPOCH_CAP {
            self.drop_oldest_epoch();
        }
    }

    /// The oldest epoch dropped with the entries listed before it closed. A cursor still
    /// valid after this was taken after the dropped epoch closed.
    fn drop_oldest_epoch(&mut self) {
        let gone = self.epochs.remove(0);
        for (k, log) in [0usize, 1, 2].into_iter().zip([gone.at[0], gone.at[1], gone.at[2]]) {
            let drop = (log - self.base[k]) as usize;
            match k {
                0 => drop_front(&mut self.stands, drop),
                1 => drop_front(&mut self.ground, drop),
                _ => drop_front(&mut self.faces, drop),
            }
            self.base[k] = log;
        }
        self.base[3] += 1;
    }

    /// Whether a log is at its cap, after dropping the oldest epochs to make room
    /// (PLANT-SPREAD F: a spread step lists its slice's ground every tick; a consumer a
    /// whole cap behind reads the layer whole, as it would after a new beginning).
    fn full(&mut self) -> bool {
        let at_cap = |t: &Touched| t.stands.len() >= TOUCHED_CAP || t.ground.len() >= TOUCHED_CAP || t.faces.len() >= TOUCHED_CAP;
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
            t.epoch(Splices::identity(0), false);
        }
        // The fourth epoch's entries found the log at its cap: the oldest made room.
        assert!(t.since(old).is_none(), "a reader behind the dropped epoch reads whole");
        let since = t.since(last).expect("a reader one epoch behind still reads the list");
        assert_eq!(since.ground.len(), per, "the last epoch's entries");
        assert_eq!(t.cursor().id, old.id, "the log did not begin afresh");
    }
}
