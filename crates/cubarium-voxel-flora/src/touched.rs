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

use crate::Site;

/// The longest log kept before it begins afresh; a consumer behind it reads the whole layer.
/// A buffer size, not an ecological number.
const TOUCHED_CAP: usize = 1 << 16;

static NEXT_TOUCHED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A consumer's place in the change list ([`Touched::since`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TouchCursor {
    id: u64,
    stands: u32,
    ground: u32,
    faces: u32,
}

/// What moved since a cursor ([`Touched::since`]): stand indices, ground sites and vine face
/// slots, possibly repeated.
#[derive(Clone, Copy, Debug)]
pub struct TouchedSince<'a> {
    pub stands: &'a [u32],
    pub ground: &'a [Site],
    pub faces: &'a [u32],
}

impl TouchedSince<'_> {
    /// Nothing moved.
    pub fn is_empty(&self) -> bool {
        self.stands.is_empty() && self.ground.is_empty() && self.faces.is_empty()
    }
}

/// The change list (module note).
#[derive(Debug)]
pub struct Touched {
    id: u64,
    stands: Vec<u32>,
    ground: Vec<Site>,
    faces: Vec<u32>,
}

impl Default for Touched {
    fn default() -> Touched {
        Touched {
            id: NEXT_TOUCHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            stands: Vec::new(),
            ground: Vec::new(),
            faces: Vec::new(),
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
            stands: self.stands.len() as u32,
            ground: self.ground.len() as u32,
            faces: self.faces.len() as u32,
        }
    }

    /// No log: [`crate::CrownCache::none`]'s, which promises nothing ([`Touched::since`] is
    /// always `None`).
    pub(crate) const NONE: Touched = Touched { id: 0, stands: Vec::new(), ground: Vec::new(), faces: Vec::new() };

    /// **What moved since `cursor`**, or `None` when the log began afresh since (anything it
    /// does not list may have moved), or this is no log: the consumer then reads the whole layer.
    pub fn since(&self, cursor: TouchCursor) -> Option<TouchedSince<'_>> {
        let ok = self.id != 0
            && cursor.id == self.id
            && cursor.stands as usize <= self.stands.len()
            && cursor.ground as usize <= self.ground.len()
            && cursor.faces as usize <= self.faces.len();
        ok.then(|| TouchedSince {
            stands: &self.stands[cursor.stands as usize..],
            ground: &self.ground[cursor.ground as usize..],
            faces: &self.faces[cursor.faces as usize..],
        })
    }

    /// Begin afresh: every cursor held is stale.
    pub(crate) fn restart(&mut self) {
        self.id = NEXT_TOUCHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.stands.clear();
        self.ground.clear();
        self.faces.clear();
    }

    fn full(&self) -> bool {
        self.stands.len() >= TOUCHED_CAP || self.ground.len() >= TOUCHED_CAP || self.faces.len() >= TOUCHED_CAP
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

