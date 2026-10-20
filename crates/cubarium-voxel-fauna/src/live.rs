//! **ECS-S8a: the serial applies' bodies** (`design/fauna-ecs-plan-2026-10-19.md` §1, §2;
//! Astra's ECS review, Phase C §3).
//!
//! Every stage that writes bodies one after another in id order — the act's serial pass and
//! its tails, the kicks, the pack's work on hunkered prey, the hits, grooming, the births'
//! and the deaths' applies, the circadian and the rules' serial lanes, the terrain, the dens,
//! dispersal, the drop-offs and host seeks, the pack upkeep, the anchored set-aside, the
//! colony and larva phases, the claims — runs inside a **lane**: an explicit body-access
//! context, [`Cx`], which reads and writes the bodies through [`Live`] (`cx.animals`) and the
//! rest of the core through `Deref<Target = FaunaCore>`.
//!
//! - **In a tick** ([`crate::ecs::Bodies::lane`]) `cx.animals` is the `Body` components: the
//!   listed bodies in id order, then the **pending spawns** at the tail (this tick's newborns,
//!   hatchlings, emerged adults and buds: rows with no entity until the barrier, held in
//!   [`crate::ecs::Pending`]). A body the lane removes is **unlisted** (its entity waits for
//!   the barrier); an unlisted body is not in `cx.animals`. The anchored bodies set aside
//!   ([`Live::set_aside`]) are unlisted too, with a copy in `FaunaCore::anchored_aside`, until
//!   [`Live::put_back`] writes the copies into their components and lists them again.
//! - **Out of a tick** ([`FaunaCore::lane`]: a tool's edit, a test) it is the roster's rows,
//!   moved out of the core for the lane and back after; the owner marks the roster ahead
//!   ([`crate::Fauna::core_mut`]).
//!
//! **The frozen roster** (`FaunaCore::animals`, a [`Roster`]) is the bodies as the last frozen
//! point ([`crate::ecs::Bodies::to_frozen`]) gathered them: what the parallel passes read the
//! other bodies from, and what [`crate::FaunaView`] publishes. It is **lent** to the lane while
//! the lane runs: a read of it through the core inside a lane is a stale read of a body the
//! lane may have written, and a debug build panics on it. A lane reads the bodies through
//! `cx.animals`. (The circadian bail lane reads the frozen roster itself, out of any lane, as
//! its roster loop did: `step/maintenance.rs`.)

use std::ops::{Deref, DerefMut, Index, IndexMut};

use bevy_ecs::prelude::Mut;

use crate::ecs::{Body, Listed};
use crate::{Animal, FaunaCore};

/// **The frozen roster**: the bodies, id-ordered, as the last frozen point left them (module
/// note). Reads go through `Deref` (as the `Vec` it was); only the sync points, the decoders
/// and the out-of-tick lanes write it ([`Roster::sync_rows`]; tests through `DerefMut`).
#[derive(Clone, Debug, Default)]
pub struct Roster {
    rows: Vec<Animal>,
    /// A lane holds the bodies: a read through the core is stale (module note).
    lent: bool,
}

impl Roster {
    /// The rows, to write: **the sync points only** (`crate::ecs`'s gathers and scatters), a
    /// decode or a constructor, and the out-of-tick lane ([`FaunaCore::lane`]).
    pub(crate) fn sync_rows(&mut self) -> &mut Vec<Animal> {
        &mut self.rows
    }
}

impl Deref for Roster {
    type Target = Vec<Animal>;
    #[track_caller]
    fn deref(&self) -> &Vec<Animal> {
        debug_assert!(
            !self.lent,
            "the frozen roster read through the core inside a lane: read the bodies through the lane's `cx.animals` (crate::live)"
        );
        &self.rows
    }
}

/// Tests write rows in place (ECS-S8b rewrites them to body writes).
#[cfg(test)]
impl DerefMut for Roster {
    #[track_caller]
    fn deref_mut(&mut self) -> &mut Vec<Animal> {
        debug_assert!(!self.lent, "the frozen roster written inside a lane");
        &mut self.rows
    }
}

/// Rows compare (the lend is bookkeeping).
impl PartialEq for Roster {
    fn eq(&self, other: &Roster) -> bool {
        **self == **other
    }
}

impl IntoIterator for Roster {
    type Item = Animal;
    type IntoIter = std::vec::IntoIter<Animal>;
    fn into_iter(self) -> Self::IntoIter {
        self.rows.into_iter()
    }
}

impl<'a> IntoIterator for &'a Roster {
    type Item = &'a Animal;
    type IntoIter = std::slice::Iter<'a, Animal>;
    fn into_iter(self) -> Self::IntoIter {
        self.deref().iter()
    }
}

#[cfg(test)]
impl<'a> IntoIterator for &'a mut Roster {
    type Item = &'a mut Animal;
    type IntoIter = std::slice::IterMut<'a, Animal>;
    fn into_iter(self) -> Self::IntoIter {
        self.deref_mut().iter_mut()
    }
}

/// **Where a lane's bodies live**: the components ([`Comps`]) or the roster's rows moved out
/// ([`Rows`]). Index `i` is the `i`-th body in id order; the store is sorted by id.
pub(crate) trait Store {
    fn len(&self) -> usize;
    fn row(&self, i: usize) -> &Animal;
    fn row_mut(&mut self, i: usize) -> &mut Animal;
    /// Body `i` out of the lane (unlisted: a pending despawn), its last state returned.
    fn remove(&mut self, i: usize) -> Animal;
    /// Keep the bodies `keep` keeps, asked in id order; the rest leave as [`Store::remove`].
    fn retain(&mut self, keep: &mut dyn FnMut(&Animal) -> bool);
    /// A new body (its id above every other): a pending spawn.
    fn push(&mut self, a: Animal);
    /// A body in id order (an id is never reused). In a tick only a new one, so a push.
    fn insert(&mut self, a: Animal);
    /// Every body, to write, in id order.
    fn rows_mut(&mut self) -> Vec<&mut Animal>;
    /// The bodies `pick` picks out of the lane, set aside (their copies returned, id order).
    fn set_aside(&mut self, pick: &dyn Fn(&Animal) -> bool) -> Vec<Animal>;
    /// Bodies set aside back into the lane, as `back` has them (id order).
    fn put_back(&mut self, back: Vec<Animal>);
}

/// One listed (or set-aside) body's components in a lane.
struct Comp<'w> {
    id: u64,
    body: Mut<'w, Body>,
    listed: Mut<'w, Listed>,
}

/// **The bodies as components** ([`crate::ecs::Bodies::lane`]).
pub(crate) struct Comps<'w> {
    /// The listed bodies, id order.
    rows: Vec<Comp<'w>>,
    /// The pending spawns, id order, every id above `rows`'.
    pending: &'w mut Vec<Animal>,
    /// The anchored bodies set aside (unlisted), for [`Store::put_back`].
    aside: Vec<Comp<'w>>,
    /// Whether the lane may have written a body.
    pub(crate) wrote: bool,
}

impl<'w> Comps<'w> {
    /// The lane over `items` (every body entity, any order), the pending spawns and the ids of
    /// the bodies set aside (`aside`, id order).
    pub(crate) fn new<I>(items: I, pending: &'w mut Vec<Animal>, aside: &[u64]) -> Comps<'w>
    where
        I: Iterator<Item = (u64, Mut<'w, Body>, Mut<'w, Listed>)>,
    {
        let mut rows = Vec::new();
        let mut set = Vec::new();
        for (id, body, listed) in items {
            if listed.0 {
                rows.push(Comp { id, body, listed });
            } else if !aside.is_empty() && aside.binary_search(&id).is_ok() {
                set.push(Comp { id, body, listed });
            }
        }
        rows.sort_unstable_by_key(|c| c.id);
        set.sort_unstable_by_key(|c| c.id);
        Comps { rows, pending, aside: set, wrote: false }
    }
}

impl Store for Comps<'_> {
    fn len(&self) -> usize {
        self.rows.len() + self.pending.len()
    }
    fn row(&self, i: usize) -> &Animal {
        match self.rows.get(i) {
            Some(c) => &c.body.0,
            None => &self.pending[i - self.rows.len()],
        }
    }
    fn row_mut(&mut self, i: usize) -> &mut Animal {
        self.wrote = true;
        let n = self.rows.len();
        match self.rows.get_mut(i) {
            Some(c) => &mut c.body.0,
            None => &mut self.pending[i - n],
        }
    }
    fn remove(&mut self, i: usize) -> Animal {
        self.wrote = true;
        let n = self.rows.len();
        if i < n {
            let mut c = self.rows.remove(i);
            c.listed.0 = false;
            c.body.0
        } else {
            self.pending.remove(i - n)
        }
    }
    fn retain(&mut self, keep: &mut dyn FnMut(&Animal) -> bool) {
        self.wrote = true;
        self.rows.retain_mut(|c| {
            let k = keep(&c.body.0);
            if !k {
                c.listed.0 = false;
            }
            k
        });
        self.pending.retain(|a| keep(a));
    }
    fn push(&mut self, a: Animal) {
        self.wrote = true;
        debug_assert!(
            self.pending.last().map(|p| p.id).or(self.rows.last().map(|c| c.id)).is_none_or(|last| a.id > last),
            "a pending spawn's id rises above every body's"
        );
        self.pending.push(a);
    }
    fn insert(&mut self, a: Animal) {
        let last = self.pending.last().map(|p| p.id).or(self.rows.last().map(|c| c.id));
        assert!(last.is_none_or(|last| a.id > last), "a body inserted below the last id in a tick: only a new body enters a tick's lane");
        self.push(a);
    }
    fn rows_mut(&mut self) -> Vec<&mut Animal> {
        self.wrote = true;
        self.rows.iter_mut().map(|c| &mut c.body.0).chain(self.pending.iter_mut()).collect()
    }
    fn set_aside(&mut self, pick: &dyn Fn(&Animal) -> bool) -> Vec<Animal> {
        if !self.rows.iter().any(|c| pick(&c.body.0)) {
            return Vec::new();
        }
        self.wrote = true;
        let mut out = Vec::new();
        let mut keep = Vec::with_capacity(self.rows.len());
        for mut c in self.rows.drain(..) {
            if pick(&c.body.0) {
                c.listed.0 = false;
                out.push(c.body.0);
                self.aside.push(c);
            } else {
                keep.push(c);
            }
        }
        self.rows = keep;
        self.aside.sort_unstable_by_key(|c| c.id);
        out
    }
    fn put_back(&mut self, back: Vec<Animal>) {
        if back.is_empty() {
            return;
        }
        self.wrote = true;
        for a in back {
            let Ok(k) = self.aside.binary_search_by_key(&a.id, |c| c.id) else {
                debug_assert!(false, "a body put back that this lane did not hold aside: {}", a.id);
                continue;
            };
            let mut c = self.aside.remove(k);
            c.body.0 = a;
            c.listed.0 = true;
            let at = self.rows.partition_point(|r| r.id < c.id);
            self.rows.insert(at, c);
        }
    }
}

/// **The bodies as the roster's rows**, moved out of the core for an out-of-tick lane
/// ([`FaunaCore::lane`]).
pub(crate) struct Rows {
    rows: Vec<Animal>,
}

impl Store for Rows {
    fn len(&self) -> usize {
        self.rows.len()
    }
    fn row(&self, i: usize) -> &Animal {
        &self.rows[i]
    }
    fn row_mut(&mut self, i: usize) -> &mut Animal {
        &mut self.rows[i]
    }
    fn remove(&mut self, i: usize) -> Animal {
        self.rows.remove(i)
    }
    fn retain(&mut self, keep: &mut dyn FnMut(&Animal) -> bool) {
        self.rows.retain(|a| keep(a));
    }
    fn push(&mut self, a: Animal) {
        self.rows.push(a);
    }
    fn insert(&mut self, a: Animal) {
        match self.rows.binary_search_by_key(&a.id, |r| r.id) {
            Ok(_) => unreachable!("an animal id is never reused"),
            Err(at) => self.rows.insert(at, a),
        }
    }
    fn rows_mut(&mut self) -> Vec<&mut Animal> {
        self.rows.iter_mut().collect()
    }
    fn set_aside(&mut self, pick: &dyn Fn(&Animal) -> bool) -> Vec<Animal> {
        if !self.rows.iter().any(pick) {
            return Vec::new();
        }
        let (aside, rest): (Vec<Animal>, Vec<Animal>) = std::mem::take(&mut self.rows).into_iter().partition(|a| pick(a));
        self.rows = rest;
        aside
    }
    fn put_back(&mut self, back: Vec<Animal>) {
        if back.is_empty() {
            return;
        }
        let rest = std::mem::take(&mut self.rows);
        let mut merged = Vec::with_capacity(rest.len() + back.len());
        let (mut r, mut s) = (rest.into_iter().peekable(), back.into_iter().peekable());
        loop {
            let next = match (r.peek(), s.peek()) {
                (Some(x), Some(y)) => {
                    if x.id < y.id {
                        r.next()
                    } else {
                        s.next()
                    }
                }
                (Some(_), None) => r.next(),
                (None, Some(_)) => s.next(),
                (None, None) => break,
            };
            merged.extend(next);
        }
        self.rows = merged;
    }
}

/// **A lane's bodies** (`cx.animals`): the bodies in id order, by index as the roster was —
/// `animals[i]`, `iter`, `binary_search_by_key`, `retain`, `push` — read and written where
/// they live (module note).
pub(crate) struct Live<'a> {
    s: &'a mut (dyn Store + 'a),
}

impl<'a> Live<'a> {
    pub(crate) fn len(&self) -> usize {
        self.s.len()
    }
    pub(crate) fn get(&self, i: usize) -> Option<&Animal> {
        (i < self.s.len()).then(|| self.s.row(i))
    }
    /// Every body, id order.
    pub(crate) fn iter(&self) -> LiveIter<'_> {
        LiveIter { s: &*self.s, front: 0, back: self.s.len() }
    }
    /// Every body, to write, id order.
    pub(crate) fn iter_mut(&mut self) -> std::vec::IntoIter<&mut Animal> {
        self.s.rows_mut().into_iter()
    }
    /// The slice method of the same name, over the bodies (sorted by id).
    pub(crate) fn binary_search_by_key<B: Ord>(&self, b: &B, mut f: impl FnMut(&Animal) -> B) -> Result<usize, usize> {
        let (mut lo, mut hi) = (0, self.s.len());
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match f(self.s.row(mid)).cmp(b) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return Ok(mid),
            }
        }
        Err(lo)
    }
    /// The index of body `id`.
    pub(crate) fn index_of(&self, id: u64) -> Option<usize> {
        self.binary_search_by_key(&id, |a| a.id).ok()
    }
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&Animal) -> bool) {
        self.s.retain(&mut keep);
    }
    pub(crate) fn remove(&mut self, i: usize) -> Animal {
        assert!(i < self.s.len(), "removal index {i} out of {} bodies", self.s.len());
        self.s.remove(i)
    }
    /// A body in id order (an id is never reused; in a tick only a new body, a push).
    pub(crate) fn insert(&mut self, a: Animal) {
        self.s.insert(a);
    }
    /// **The anchored bodies out of the lane** (COLONY C1): the bodies `pick` picks leave it
    /// (unlisted), and their copies come back for `FaunaCore::anchored_aside`.
    pub(crate) fn set_aside(&mut self, pick: &dyn Fn(&Animal) -> bool) -> Vec<Animal> {
        self.s.set_aside(pick)
    }
    /// The set-aside bodies back into the lane, as `back` has them.
    pub(crate) fn put_back(&mut self, back: Vec<Animal>) {
        self.s.put_back(back);
    }
}

/// [`Live::iter`]: the bodies by index, id order.
#[derive(Clone)]
pub(crate) struct LiveIter<'b> {
    s: &'b dyn Store,
    front: usize,
    back: usize,
}

impl<'b> Iterator for LiveIter<'b> {
    type Item = &'b Animal;
    fn next(&mut self) -> Option<&'b Animal> {
        (self.front < self.back).then(|| {
            self.front += 1;
            self.s.row(self.front - 1)
        })
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.back - self.front;
        (n, Some(n))
    }
}

impl DoubleEndedIterator for LiveIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        (self.front < self.back).then(|| {
            self.back -= 1;
            self.s.row(self.back)
        })
    }
}

impl ExactSizeIterator for LiveIter<'_> {}

impl<'b> IntoIterator for &'b Live<'_> {
    type Item = &'b Animal;
    type IntoIter = LiveIter<'b>;
    fn into_iter(self) -> LiveIter<'b> {
        self.iter()
    }
}

impl<'b> IntoIterator for &'b mut Live<'_> {
    type Item = &'b mut Animal;
    type IntoIter = std::vec::IntoIter<&'b mut Animal>;
    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl Index<usize> for Live<'_> {
    type Output = Animal;
    fn index(&self, i: usize) -> &Animal {
        assert!(i < self.s.len(), "body index {i} out of {} bodies", self.s.len());
        self.s.row(i)
    }
}

impl IndexMut<usize> for Live<'_> {
    fn index_mut(&mut self, i: usize) -> &mut Animal {
        assert!(i < self.s.len(), "body index {i} out of {} bodies", self.s.len());
        self.s.row_mut(i)
    }
}

/// **A read of the bodies** ([`See::animals`]): the frozen roster's rows (a pass, a frozen
/// reader) or a lane's bodies where they live (`cx.animals`), with the roster's read API.
#[derive(Clone, Copy)]
pub(crate) enum Seen<'a> {
    Rows(&'a [Animal]),
    /// The frozen roster, checked at each read: a read of it inside a lane is stale (module
    /// note), and a debug build panics there, at the read.
    Frozen(&'a Roster),
    Live(&'a (dyn Store + 'a)),
}

impl<'a> Seen<'a> {
    #[track_caller]
    fn rows(&self) -> Result<&'a [Animal], &'a (dyn Store + 'a)> {
        match *self {
            Seen::Rows(r) => Ok(r),
            Seen::Frozen(r) => Ok(&r[..]),
            Seen::Live(s) => Err(s),
        }
    }
    #[track_caller]
    pub(crate) fn len(&self) -> usize {
        match self.rows() {
            Ok(r) => r.len(),
            Err(s) => s.len(),
        }
    }
    /// Body `i`, borrowed for the read's whole life.
    #[track_caller]
    pub(crate) fn get(&self, i: usize) -> Option<&'a Animal> {
        match self.rows() {
            Ok(r) => r.get(i),
            Err(s) => (i < s.len()).then(|| s.row(i)),
        }
    }
    /// Body `i` (panics out of range), borrowed for the read's whole life.
    #[track_caller]
    pub(crate) fn at(&self, i: usize) -> &'a Animal {
        match self.rows() {
            Ok(r) => &r[i],
            Err(s) => {
                assert!(i < s.len(), "body index {i} out of {} bodies", s.len());
                s.row(i)
            }
        }
    }
    /// Every body, id order.
    #[track_caller]
    pub(crate) fn iter(&self) -> SeenIter<'a> {
        match self.rows() {
            Ok(r) => SeenIter::Rows(r.iter()),
            Err(s) => SeenIter::Live(LiveIter { s, front: 0, back: s.len() }),
        }
    }
    /// The slice method of the same name (the bodies are sorted by id).
    #[track_caller]
    pub(crate) fn binary_search_by_key<B: Ord>(&self, b: &B, mut f: impl FnMut(&Animal) -> B) -> Result<usize, usize> {
        match self.rows() {
            Ok(r) => r.binary_search_by_key(b, f),
            Err(s) => {
                let (mut lo, mut hi) = (0, s.len());
                while lo < hi {
                    let mid = lo + (hi - lo) / 2;
                    match f(s.row(mid)).cmp(b) {
                        std::cmp::Ordering::Less => lo = mid + 1,
                        std::cmp::Ordering::Greater => hi = mid,
                        std::cmp::Ordering::Equal => return Ok(mid),
                    }
                }
                Err(lo)
            }
        }
    }
    /// The index of body `id`.
    #[track_caller]
    pub(crate) fn index_of(&self, id: u64) -> Option<usize> {
        self.binary_search_by_key(&id, |a| a.id).ok()
    }
}

/// [`Seen::iter`].
#[derive(Clone)]
pub(crate) enum SeenIter<'a> {
    Rows(std::slice::Iter<'a, Animal>),
    Live(LiveIter<'a>),
}

impl<'a> Iterator for SeenIter<'a> {
    type Item = &'a Animal;
    fn next(&mut self) -> Option<&'a Animal> {
        match self {
            SeenIter::Rows(r) => r.next(),
            SeenIter::Live(l) => l.next(),
        }
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            SeenIter::Rows(r) => r.size_hint(),
            SeenIter::Live(l) => l.size_hint(),
        }
    }
}

impl DoubleEndedIterator for SeenIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            SeenIter::Rows(r) => r.next_back(),
            SeenIter::Live(l) => l.next_back(),
        }
    }
}

impl ExactSizeIterator for SeenIter<'_> {}

impl<'a> IntoIterator for &Seen<'a> {
    type Item = &'a Animal;
    type IntoIter = SeenIter<'a>;
    fn into_iter(self) -> SeenIter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for Seen<'a> {
    type Item = &'a Animal;
    type IntoIter = SeenIter<'a>;
    fn into_iter(self) -> SeenIter<'a> {
        self.iter()
    }
}

impl Index<usize> for Seen<'_> {
    type Output = Animal;
    #[track_caller]
    fn index(&self, i: usize) -> &Animal {
        self.at(i)
    }
}

/// **A reader's view of the layer** (ECS-S8a): the bodies as the reader should see them
/// ([`See::animals`]: a lane's own, live; a pass's, the frozen roster) beside the rest of the
/// core (`Deref<Target = FaunaCore>`). A helper that reads other bodies takes any
/// [`AsSee`] — the bare core (a pass), a lane, an `Own` — and shadows it with its `see()`, so
/// `fauna.animals` in its body reads the right copy.
#[derive(Clone, Copy)]
pub(crate) struct See<'a> {
    pub(crate) animals: Seen<'a>,
    core: &'a FaunaCore,
}

impl<'a> See<'a> {
    /// The core, for the life of the read.
    pub(crate) fn core(&self) -> &'a FaunaCore {
        self.core
    }

    /// Body `id`, as this reader sees it ([`crate::FaunaView::animal`]'s lookup).
    pub(crate) fn animal_by_id(&self, id: u64) -> Option<&'a Animal> {
        self.animals.index_of(id).map(|k| self.animals.at(k))
    }

    /// [`crate::FaunaView::tremor`] over this reader's bodies.
    pub(crate) fn tremor(&self, view: &cubarium_voxel::VoxelView<'_>, observer: u64) -> [f64; 2] {
        crate::tremor_among(&self.core.config, self.animals, view, observer)
    }
}

impl Deref for See<'_> {
    type Target = FaunaCore;
    fn deref(&self) -> &FaunaCore {
        self.core
    }
}

/// What a body-reading helper takes ([`See`]).
pub(crate) trait AsSee {
    fn see(&self) -> See<'_>;
}

/// The bare core reads its frozen roster (a pass, a frozen reader, a test between ticks). In a
/// lane that is a stale read, and a debug build panics on it (module note): pass the lane.
impl AsSee for FaunaCore {
    fn see(&self) -> See<'_> {
        See { animals: Seen::Frozen(&self.animals), core: self }
    }
}

impl AsSee for Cx<'_> {
    fn see(&self) -> See<'_> {
        See { animals: Seen::Live(&*self.animals.s), core: &*self.core }
    }
}

impl AsSee for See<'_> {
    fn see(&self) -> See<'_> {
        *self
    }
}

impl AsSee for crate::Fauna {
    fn see(&self) -> See<'_> {
        self.core().see()
    }
}

/// **A lane** (module note): the bodies ([`Cx::animals`], written where they live) beside the
/// rest of the core (`Deref<Target = FaunaCore>`: the config, the ledger, the side table, the
/// packs, the caches).
pub(crate) struct Cx<'a> {
    pub(crate) animals: Live<'a>,
    core: &'a mut FaunaCore,
}

impl Deref for Cx<'_> {
    type Target = FaunaCore;
    fn deref(&self) -> &FaunaCore {
        self.core
    }
}

impl DerefMut for Cx<'_> {
    fn deref_mut(&mut self) -> &mut FaunaCore {
        self.core
    }
}

impl<'a> Cx<'a> {
    /// The lane over `store` beside `core`; the roster is lent to it (module note).
    pub(crate) fn new(core: &'a mut FaunaCore, store: &'a mut (dyn Store + 'a)) -> Cx<'a> {
        Cx { animals: Live { s: store }, core }
    }

    /// The same lane, for a callee that holds it by value (a live [`crate::own::Own`]).
    pub(crate) fn reborrow(&mut self) -> Cx<'_> {
        Cx { animals: Live { s: &mut *self.animals.s }, core: &mut *self.core }
    }

    /// The lane as a reader sees it ([`See`]): its bodies, live, beside the core.
    pub(crate) fn see(&self) -> See<'_> {
        AsSee::see(self)
    }

    /// Body `id` of the lane ([`crate::FaunaView::animal`]'s lookup).
    pub(crate) fn animal_by_id(&self, id: u64) -> Option<&Animal> {
        self.animals.index_of(id).map(|k| &self.animals[k])
    }

    /// The core and the bodies at once (a callee that borrows both).
    pub(crate) fn split(&mut self) -> (&mut FaunaCore, &mut Live<'a>) {
        (self.core, &mut self.animals)
    }
}

impl FaunaCore {
    /// **An out-of-tick lane** (module note): `f` on this core with its roster's rows as the
    /// bodies, moved out for the lane and back after. A tool's edit or a test; in a tick the
    /// lanes are the components' ([`crate::ecs::Bodies::lane`]).
    pub(crate) fn lane<R>(&mut self, f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        assert!(!self.animals.lent, "a lane opened inside a lane: pass the lane (`&mut Cx`) down instead");
        let mut store = Rows { rows: std::mem::take(&mut self.animals.rows) };
        self.animals.lent = true;
        let out = f(&mut Cx::new(self, &mut store));
        self.animals.lent = false;
        self.animals.rows = store.rows;
        out
    }

    /// Body `id` of the frozen roster ([`crate::FaunaView::animal`]'s lookup; a stale read in a
    /// lane, which a debug build refuses). Tests; the stages read through a lane or a [`See`].
    #[cfg(test)]
    #[track_caller]
    pub(crate) fn animal_by_id(&self, id: u64) -> Option<&Animal> {
        let rows: &[Animal] = &self.animals;
        rows.binary_search_by_key(&id, |a| a.id).ok().map(|k| &rows[k])
    }

    /// Lend the roster to a lane over the components ([`crate::ecs::Bodies::lane`]), or take
    /// it back.
    pub(crate) fn lend_roster(&mut self, lent: bool) {
        assert!(!lent || !self.animals.lent, "a lane opened inside a lane: pass the lane (`&mut Cx`) down instead");
        self.animals.lent = lent;
    }
}
