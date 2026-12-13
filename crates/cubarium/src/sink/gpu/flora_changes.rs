//! **STEP3-FLORA: what a snapshot's flora changed** (the render rebuild's step 3, package B).
//!
//! The simulation already knows which stands, ground sites and vine faces it moved: the plant
//! layer's change list ([`cubarium_voxel_flora::Touched`], FAUNA-MAPS M2 and PLANT-SPREAD C).
//! That list lives in the live layer's crown cache, and a snapshot's view has no crown cache
//! ([`cubarium_voxel_flora::CrownCache::none`]), so a reader on the pack's side of the
//! snapshot boundary could only compare every stand. The copier
//! ([`super::SnapshotCopier`]) therefore reads the list **from the live view during each fill**
//! and leaves on the snapshot an immutable description ([`FloraChanges`]) of how its flora
//! differs from the flora of an earlier fill:
//!
//! - **`end`** names this fill's flora ([`FloraStamp`], unique in the process); **`base`** the
//!   fill it is relative to; **`generation`** the renderer install the snapshot belongs to;
//! - **whole** ([`FloraChanges::changes`] `None`, with the reason, [`Whole`]), or **changes**
//!   ([`StandChanges`]): the stand list's replaced runs (old and new, composed across every
//!   epoch since `base`), every index of this snapshot's stand list whose value may differ
//!   from `base`'s, the stand identities removed and inserted, the ground sites and covered
//!   face slots listed, and `ground_all`.
//!
//! **Exact by construction, never "unchanged" by accident.** A stand at an index the changes do
//! not list is the stand `base` held at the index the splices map it from, the same value except
//! its drink receipt (`Stand::water_m3`, which no drawing reads: `touched.rs`'s module note);
//! likewise a ground entry at a site not listed (except `fragmented_s`) unless `ground_all`, and
//! a face slot not listed. A first fill, the list beginning afresh (a whole plant step, a command
//! or edit, a decode, the list's cap, more epochs behind than it keeps), another world, a flora
//! config change, a stand list whose length does not match, or the ground-cover field (whose
//! tufts the copier merges into the stand list, a second index space this description does not
//! translate yet) all make the description **whole**. Nothing here speaks for the terrain (the
//! material records do) or for the reader's own inputs (a model library or look change is the
//! reader's to notice).
//!
//! **A refill before the reader took the snapshot** ([`super::PackSnapshot::take_feed`] not
//! called) composes: the description keeps the older `base` and the two changes merged, so a
//! reader that never saw the first still follows. **Reading never advances anything**: the
//! copier's cursor is its own, and a reader keeps its place in a [`FloraReader`] (two readers,
//! two places), which answers whole unless the description's `base` is exactly where it was.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cubarium_voxel_flora::{FloraConfig, FloraView, Site, Splices, TouchCursor};

static NEXT_STAMP: AtomicU64 = AtomicU64::new(1);

/// One fill's flora, by name (unique in the process).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FloraStamp(u64);

impl FloraStamp {
    fn next() -> FloraStamp {
        FloraStamp(NEXT_STAMP.fetch_add(1, Ordering::Relaxed))
    }
}

/// Why a description is whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whole {
    /// No earlier fill (a new copier, or one reset for another world).
    First,
    /// The change list began afresh since, or cannot say (a whole plant step, a command or edit,
    /// a decode, its cap, too many epochs behind; or a view whose crowns promise nothing).
    Journal,
    /// The world's identity changed.
    World,
    /// The flora config changed.
    Config,
    /// The ground-cover field is on: the snapshot's stand list holds its tufts merged in.
    Field,
    /// The list's lengths did not chain (a defence: the list's own law says they do).
    Mismatch,
}

/// **The changes between two fills' flora** (module note). Indices are positions in the stand
/// lists; every list is ascending and unique.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StandChanges {
    /// The stand list's edit from `base`'s list to this one (its replaced runs, old and new),
    /// `None` when every entry kept its place.
    pub splices: Option<Splices>,
    /// The lengths of `base`'s stand list and of this one.
    pub old_len: u32,
    pub new_len: u32,
    /// Every index of this snapshot's stand list whose value may differ from `base`'s: each
    /// position of a new run and each stand a consumer's take moved.
    pub stands: Vec<u32>,
    /// The stand identities `base` held and this list does not, and those it holds and `base`
    /// did not.
    pub removed: Vec<u64>,
    pub inserted: Vec<u64>,
    /// The ground sites a take or deposit moved (when `ground_all`, only those).
    pub ground: Vec<Site>,
    /// The covered vine face slots that moved.
    pub faces: Vec<u32>,
    /// A spread plant step since may have moved the ground anywhere.
    pub ground_all: bool,
}

impl StandChanges {
    /// No stand, ground site or face moved.
    pub fn is_empty(&self) -> bool {
        self.splices.is_none() && self.stands.is_empty() && self.ground.is_empty() && self.faces.is_empty() && !self.ground_all
    }

    /// Where index `i` of `base`'s list is in this one, or `None` when a run replaced it.
    pub fn map(&self, i: u32) -> Option<u32> {
        match &self.splices {
            Some(s) => s.map(i),
            None => (i < self.new_len).then_some(i),
        }
    }

    /// `self` (`a → b`), then `next` (`b → c`): the changes `a → c`.
    fn then(&self, next: &StandChanges) -> StandChanges {
        let splices = match (&self.splices, &next.splices) {
            (None, None) => None,
            (Some(a), None) => Some(a.clone()),
            (None, Some(b)) => Some(b.clone()),
            (Some(a), Some(b)) => Some(a.then(b)),
        };
        let mut stands: Vec<u32> = self.stands.iter().filter_map(|&i| next.map(i)).collect();
        stands.extend_from_slice(&next.stands);
        let mut removed = minus(&self.removed, &next.inserted);
        removed.extend(minus(&next.removed, &self.inserted));
        let mut inserted = minus(&self.inserted, &next.removed);
        inserted.extend(minus(&next.inserted, &self.removed));
        let mut ground = self.ground.clone();
        ground.extend_from_slice(&next.ground);
        let mut faces = self.faces.clone();
        faces.extend_from_slice(&next.faces);
        let mut out = StandChanges {
            splices: splices.filter(|s| !s.is_identity() || s.from_len != s.to_len),
            old_len: self.old_len,
            new_len: next.new_len,
            stands,
            removed,
            inserted,
            ground,
            faces,
            ground_all: self.ground_all || next.ground_all,
        };
        out.tidy();
        out
    }

    fn tidy(&mut self) {
        for v in [&mut self.stands, &mut self.faces] {
            v.sort_unstable();
            v.dedup();
        }
        for v in [&mut self.removed, &mut self.inserted] {
            v.sort_unstable();
            v.dedup();
        }
        self.ground.sort_unstable();
        self.ground.dedup();
    }
}

/// The entries of sorted `a` not in sorted `b`.
fn minus(a: &[u64], b: &[u64]) -> Vec<u64> {
    a.iter().copied().filter(|x| b.binary_search(x).is_err()).collect()
}

/// What a snapshot holds of its flora's changes (the copier writes it once a fill; readers
/// see it as [`FloraChanges`]).
#[derive(Clone, Debug)]
pub(crate) struct Held {
    pub(crate) base: Option<FloraStamp>,
    pub(crate) end: FloraStamp,
    pub(crate) what: Result<Arc<StandChanges>, Whole>,
}

/// **One snapshot's flora changes** (module note), as a reader sees them.
#[derive(Clone, Copy, Debug)]
pub struct FloraChanges<'a> {
    /// The renderer install the snapshot belongs to ([`super::PackSnapshot::generation`]).
    pub generation: u64,
    /// The fill these changes are relative to (`None` with whole).
    pub base: Option<FloraStamp>,
    /// This snapshot's fill.
    pub end: FloraStamp,
    /// The changes since `base`, or why the snapshot is to be read whole.
    pub what: Result<&'a StandChanges, Whole>,
}

impl<'a> FloraChanges<'a> {
    pub(crate) fn of(generation: u64, held: &'a Held) -> FloraChanges<'a> {
        FloraChanges { generation, base: held.base, end: held.end, what: held.what.as_deref().map_err(|w| *w) }
    }

    /// The changes, or `None`: read the snapshot's flora whole.
    pub fn changes(&self) -> Option<&'a StandChanges> {
        self.what.ok()
    }
}

/// **What a reader of the descriptions answers** ([`FloraReader::read`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FloraSince<'a> {
    /// Read the snapshot's flora whole.
    Whole,
    /// The very flora last read (the same snapshot again): nothing moved.
    Same,
    /// The flora last read, changed by these.
    Changes(&'a StandChanges),
}

/// **A reader's place among the descriptions**: the install and fill it last read. Each reader
/// keeps its own; reading never moves the copier's cursor or another reader's place.
#[derive(Clone, Copy, Debug, Default)]
pub struct FloraReader {
    at: Option<(u64, FloraStamp)>,
}

impl FloraReader {
    /// What `d` is to this reader, without taking it.
    pub fn peek<'a>(&self, d: &FloraChanges<'a>) -> FloraSince<'a> {
        match self.at {
            Some((g, e)) if g == d.generation && e == d.end => FloraSince::Same,
            Some((g, e)) if g == d.generation && Some(e) == d.base => match d.what {
                Ok(c) => FloraSince::Changes(c),
                Err(_) => FloraSince::Whole,
            },
            _ => FloraSince::Whole,
        }
    }

    /// What `d` is to this reader ([`FloraReader::peek`]), and the reader is now at `d`.
    pub fn read<'a>(&mut self, d: &FloraChanges<'a>) -> FloraSince<'a> {
        let r = self.peek(d);
        self.at = Some((d.generation, d.end));
        r
    }

    /// Forget the place: the next read is whole.
    pub fn forget(&mut self) {
        self.at = None;
    }
}

/// **The copier's side** (module note): its cursor in the live change list, the last fill's
/// name, and the live stand list's identities at that fill.
#[derive(Debug, Default)]
pub(crate) struct FloraTrack {
    cursor: Option<TouchCursor>,
    end: Option<FloraStamp>,
    world: Option<u64>,
    config: Option<FloraConfig>,
    /// The identities of the live stand list at the last fill, by index.
    ids: Vec<u64>,
    /// HOOK-MEASURE: whether the last fill asked the live list for `touched_since`.
    pub(crate) touched_runs: u8,
}

impl FloraTrack {
    /// Another world: the next fill is whole.
    pub(crate) fn reset(&mut self) {
        self.cursor = None;
        self.end = None;
        self.world = None;
        self.ids.clear();
    }

    /// **One fill's description**, from the live view the fill copies (on the simulation's
    /// thread, the world standing still). `held` is what the snapshot being refilled holds, and
    /// `kept` whether no reader took it since: then the two compose (module note).
    pub(crate) fn fill(&mut self, flora: FloraView<'_>, world: Option<u64>, held: Option<&Held>, kept: bool) -> Held {
        let end = FloraStamp::next();
        self.touched_runs = 0;
        let base = self.end;
        let cursor = flora.scene_cursor();
        let config_moved = self.config.as_ref() != Some(flora.config);
        if config_moved {
            self.config = Some(flora.config.clone());
        }
        let why = if base.is_none() {
            Some(Whole::First)
        } else if self.world != world {
            Some(Whole::World)
        } else if config_moved {
            Some(Whole::Config)
        } else if !flora.field.is_empty() {
            Some(Whole::Field)
        } else if cursor.is_none() {
            Some(Whole::Journal)
        } else {
            None
        };
        let what = match why {
            Some(w) => Err(w),
            None => self.changes(flora),
        };
        if what.is_err() {
            self.ids.clear();
            self.ids.extend(flora.stands.iter().map(|s| s.id));
        }
        self.cursor = cursor;
        self.end = Some(end);
        self.world = world;
        let fresh = Held { base, end, what: what.map(Arc::new) };
        match held {
            // A refill nobody read: from the older base, the two changes composed.
            Some(h) if kept && Some(h.end) == base => Held {
                base: h.base,
                end,
                what: match (&h.what, fresh.what) {
                    (Ok(a), Ok(b)) => Ok(Arc::new(a.then(&b))),
                    (Err(w), _) => Err(*w),
                    (_, Err(w)) => Err(w),
                },
            },
            _ => fresh,
        }
    }

    /// The live list's changes since the last fill, the identities brought forward.
    fn changes(&mut self, flora: FloraView<'_>) -> Result<StandChanges, Whole> {
        self.touched_runs += u8::from(self.cursor.is_some());
        let t = self.cursor.and_then(|c| flora.touched_since(c)).ok_or(Whole::Journal)?;
        let (old_len, new_len) = (self.ids.len() as u32, flora.stands.len() as u32);
        let chained = match &t.splices {
            Some(s) => s.from_len == old_len && s.to_len == new_len,
            None => old_len == new_len,
        };
        if !chained {
            return Err(Whole::Mismatch);
        }
        let mut c = StandChanges { old_len, new_len, ground_all: t.ground_all, ..StandChanges::default() };
        c.stands.extend(t.stands.iter().copied().filter(|&i| i < new_len));
        c.ground.extend_from_slice(t.ground);
        c.faces.extend_from_slice(t.faces);
        if let Some(s) = t.splices.as_deref() {
            let (mut gone, mut came) = (Vec::new(), Vec::new());
            s.apply_in_place(&mut self.ids, 0, |old, new, slots| {
                gone.extend_from_slice(old);
                for (slot, st) in slots.iter_mut().zip(flora.stands.range(new.clone())) {
                    *slot = st.id;
                }
                came.extend_from_slice(slots);
                c.stands.extend(new.map(|i| i as u32));
            });
            gone.sort_unstable();
            came.sort_unstable();
            c.removed = minus(&gone, &came);
            c.inserted = minus(&came, &gone);
            c.splices = Some(s.clone());
        }
        c.tidy();
        Ok(c)
    }
}

#[cfg(test)]
#[path = "flora_changes_tests.rs"]
mod tests;
