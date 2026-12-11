//! **ECS-S8a/S8b: the serial applies' bodies, and the frozen view** (`design/fauna-ecs-plan-2026-10-19.md`
//! §1, §2; Astra's ECS review, Phase C §3).
//!
//! Every stage that writes bodies one after another in id order — the act's serial pass and
//! its tails, the kicks, the pack's work on hunkered prey, the hits, grooming, the births'
//! and the deaths' applies, the circadian and the rules' serial lanes, the terrain, the dens,
//! dispersal, the drop-offs and host seeks, the pack upkeep, the anchored set-aside, the
//! colony and larva phases, the claims — runs inside a **lane**: an explicit body-access
//! context, [`Cx`], which reads and writes the bodies through [`Live`] (`cx.animals`), their
//! side state through [`LiveSide`] (`cx.side`, ECS-S8b) and the rest of the core through
//! `Deref<Target = FaunaCore>`.
//!
//! - **In a tick** ([`crate::ecs::Bodies::lane`]) `cx.animals` is the `Body` components: the
//!   listed bodies in id order, then the **pending spawns** at the tail (this tick's newborns,
//!   hatchlings, emerged adults and buds: rows with no entity until the barrier, held in
//!   [`crate::ecs::Pending`]). A body the lane removes is **unlisted** (its entity waits for
//!   the barrier); an unlisted body is not in `cx.animals`. The anchored bodies set aside
//!   ([`Live::set_aside`]) are unlisted too, with a copy in `FaunaCore::anchored_aside`, until
//!   [`Live::put_back`] writes the copies into their components and lists them again.
//! - **Out of a tick** ([`crate::Fauna::lane`]: a tool's edit, a test) it is the same lane over
//!   the components, between the structural sync and the barrier.
//! - `cx.side` reads through to the frozen side projection and keeps the lane's writes beside
//!   it; they land on the bodies' `Sides` components (and the projection) when the lane closes
//!   (`crate::side`).
//!
//! **The frozen view** ([`Roster`], its own resource, ECS-S8b) is the bodies and their side
//! state as the last frozen point ([`crate::ecs::Bodies::to_frozen`]) left them: what the
//! parallel passes read the other bodies from, and what [`crate::FaunaView`] publishes. Only
//! the sync writes it. A lane holds the core but not the roster, so a lane cannot read the
//! frozen bodies by mistake: it reads them through `cx.animals`. (The circadian bail lane reads
//! the frozen roster on purpose, through [`crate::ecs::Bodies::frozen_lane`]:
//! `step/maintenance.rs`.)

use std::ops::{Deref, DerefMut, Index, IndexMut};

use bevy_ecs::prelude::{Mut, Resource};

use crate::ecs::{Body, Listed};
use crate::side::{LiveSide, SideSeen, SideTable};
use crate::{Animal, FaunaCore};

/// **The frozen view** (module note): the bodies, id-ordered, and their side state's projection
/// ([`SideTable`]), as the last frozen point left them. Reads go through `Deref` (as the `Vec` it
/// was) and [`Roster::side`]; only the sync points and the decoders write it
/// ([`Roster::sync_rows`], [`Roster::side_sync`]).
#[derive(Resource, Clone, Debug, Default)]
pub struct Roster {
    rows: std::sync::Arc<Vec<Animal>>,
    side: SideTable,
    /// The ids a lane wrote side state for with no entity to hold it (a pending spawn's, or a
    /// gone body's), for the barrier's prune.
    homeless: Vec<u64>,
}

impl Roster {
    /// A frozen view of `rows` (id order) and their side state.
    pub(crate) fn of(rows: Vec<Animal>, side: SideTable) -> Roster {
        Roster { rows: rows.into(), side, homeless: Vec::new() }
    }

    /// The rows, to write: **the sync points only** (`crate::ecs`'s gathers), a decode, and the
    /// circadian bail lane's one-row refresh.
    pub(crate) fn sync_rows(&mut self) -> &mut Vec<Animal> {
        // APP-TICK: a reader holding the rows makes this a whole clone; timed with the frame
        // log on (measurement only).
        if std::sync::Arc::strong_count(&self.rows) > 1 && cubarium_voxel::shared::cow_meter_on() {
            cubarium_voxel::voxel_spot!("cow.animal_rows", {
                let _ = std::sync::Arc::make_mut(&mut self.rows);
            });
        }
        std::sync::Arc::make_mut(&mut self.rows)
    }

    /// A gather replaces every row. When a reader holds the old roster, start empty.
    pub(crate) fn clear_rows(&mut self) -> &mut Vec<Animal> {
        if std::sync::Arc::get_mut(&mut self.rows).is_none() {
            self.rows = std::sync::Arc::new(Vec::with_capacity(self.rows.len()));
        }
        let rows = self.sync_rows();
        rows.clear();
        rows
    }

    /// The frozen body rows held for an asynchronous reader.
    pub fn shared_animals(&self) -> std::sync::Arc<Vec<Animal>> {
        self.rows.clone()
    }

    /// The side projection, read.
    pub(crate) fn side(&self) -> &SideTable {
        &self.side
    }

    /// The side projection, to write: the sync only (a lane's close, the rules pass's copy back,
    /// a load, the barrier's prune).
    pub(crate) fn side_sync(&mut self) -> (&mut SideTable, &mut Vec<u64>) {
        (&mut self.side, &mut self.homeless)
    }

    /// The bodies, id order.
    pub fn animals(&self) -> &[Animal] {
        &self.rows
    }
}

impl Deref for Roster {
    type Target = Vec<Animal>;
    fn deref(&self) -> &Vec<Animal> {
        &self.rows
    }
}

/// Rows compare (the side projection is checked apart: [`crate::Fauna::sides_agree`]).
impl PartialEq for Roster {
    fn eq(&self, other: &Roster) -> bool {
        self.rows == other.rows
    }
}

impl<'a> IntoIterator for &'a Roster {
    type Item = &'a Animal;
    type IntoIter = std::slice::Iter<'a, Animal>;
    fn into_iter(self) -> Self::IntoIter {
        self.rows.iter()
    }
}

/// **Where a lane's bodies live**: the components ([`Comps`]) or the roster's rows moved out
/// ([`Rows`]). Index `i` is the `i`-th body in id order; the store is sorted by id.
pub(crate) trait Store: Sync {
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
    /// The bodies as one slice, when the store holds them so (the frozen view's rows): a
    /// reader then reads them without the store's dispatch.
    fn as_rows(&self) -> Option<&[Animal]> {
        None
    }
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
    /// FAUNA-FLOOR: whether it may have written a body other than by setting bodies aside
    /// ([`Store::set_aside`]): a row written, removed, kept or added, or a body put back.
    pub(crate) wrote_rows: bool,
    /// FAUNA-FLOOR: the ids it set aside (unlisted, their bodies untouched), id order.
    pub(crate) left: Vec<u64>,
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
        Comps { rows, pending, aside: set, wrote: false, wrote_rows: false, left: Vec::new() }
    }

    /// FAUNA-TRIM: [`Comps::new`] over `items` already in rising id order ([`crate::ecs::IdIndex`]'s
    /// walk): the same lane, without sorting it again.
    pub(crate) fn in_id_order<I>(items: I, pending: &'w mut Vec<Animal>, aside: &[u64]) -> Comps<'w>
    where
        I: Iterator<Item = (u64, Mut<'w, Body>, Mut<'w, Listed>)>,
    {
        let mut rows = Vec::with_capacity(items.size_hint().1.unwrap_or(0));
        let mut set = Vec::new();
        for (id, body, listed) in items {
            if listed.0 {
                rows.push(Comp { id, body, listed });
            } else if !aside.is_empty() && aside.binary_search(&id).is_ok() {
                set.push(Comp { id, body, listed });
            }
        }
        debug_assert!(rows.windows(2).all(|w| w[0].id < w[1].id), "FAUNA-TRIM: the lane's bodies come in rising id order");
        Comps { rows, pending, aside: set, wrote: false, wrote_rows: false, left: Vec::new() }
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
        self.wrote_rows = true;
        let n = self.rows.len();
        match self.rows.get_mut(i) {
            Some(c) => &mut c.body.0,
            None => &mut self.pending[i - n],
        }
    }
    fn remove(&mut self, i: usize) -> Animal {
        self.wrote = true;
        self.wrote_rows = true;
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
        self.wrote_rows = true;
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
        self.wrote_rows = true;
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
        self.wrote_rows = true;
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
                self.left.push(c.id);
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
        self.wrote_rows = true;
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

/// **The bodies as the frozen roster's rows**, moved out of the [`Roster`] for a lane over the
/// frozen view ([`crate::ecs::Bodies::frozen_lane`]: an apply that writes side state, the books
/// and the caches but no body, reading the frozen bodies; [`crate::ecs::Bodies::refresh_lane`]:
/// the circadian bail lane's route asks, whose row writes refresh the frozen view).
pub(crate) struct Rows {
    pub(crate) rows: Vec<Animal>,
    /// A body write here is a mistake: the lane writes no body ([`crate::ecs::Bodies::frozen_lane`]).
    pub(crate) read_only: bool,
}

impl Rows {
    #[track_caller]
    fn writable(&self) {
        assert!(!self.read_only, "a body written in a lane over the frozen view: write it in a lane over the components (Bodies::lane)");
    }
}

impl Store for Rows {
    fn as_rows(&self) -> Option<&[Animal]> {
        Some(&self.rows)
    }
    fn len(&self) -> usize {
        self.rows.len()
    }
    fn row(&self, i: usize) -> &Animal {
        &self.rows[i]
    }
    fn row_mut(&mut self, i: usize) -> &mut Animal {
        self.writable();
        &mut self.rows[i]
    }
    fn remove(&mut self, i: usize) -> Animal {
        self.writable();
        self.rows.remove(i)
    }
    fn retain(&mut self, keep: &mut dyn FnMut(&Animal) -> bool) {
        self.writable();
        self.rows.retain(|a| keep(a));
    }
    fn push(&mut self, a: Animal) {
        self.writable();
        self.rows.push(a);
    }
    fn insert(&mut self, a: Animal) {
        self.writable();
        match self.rows.binary_search_by_key(&a.id, |r| r.id) {
            Ok(_) => unreachable!("an animal id is never reused"),
            Err(at) => self.rows.insert(at, a),
        }
    }
    fn rows_mut(&mut self) -> Vec<&mut Animal> {
        self.writable();
        self.rows.iter_mut().collect()
    }
    fn set_aside(&mut self, pick: &dyn Fn(&Animal) -> bool) -> Vec<Animal> {
        self.writable();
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
        self.writable();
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
    Live(&'a (dyn Store + 'a)),
}

impl<'a> Seen<'a> {
    #[track_caller]
    fn rows(&self) -> Result<&'a [Animal], &'a (dyn Store + 'a)> {
        match *self {
            Seen::Rows(r) => Ok(r),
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
/// ([`See::animals`]: a lane's own, live; a pass's, the frozen roster), their side state likewise
/// ([`See::side`], ECS-S8b), beside the rest of the core (`Deref<Target = FaunaCore>`). A
/// helper that reads other bodies takes any [`AsSee`] — the owner, a lane, an `Own`, a pass's
/// frozen view — and shadows it with its `see()`, so `fauna.animals` in its body reads the
/// right copy.
#[derive(Clone, Copy)]
pub(crate) struct See<'a> {
    pub(crate) animals: Seen<'a>,
    pub(crate) side: SideSeen<'a>,
    core: &'a FaunaCore,
}

impl<'a> See<'a> {
    /// The frozen view: `roster`'s rows and side projection, beside `core`.
    pub(crate) fn frozen(core: &'a FaunaCore, roster: &'a Roster) -> See<'a> {
        See { animals: Seen::Rows(&roster.rows), side: SideSeen::frozen(&roster.side), core }
    }

    /// The core, for the life of the read.
    pub(crate) fn core(&self) -> &'a FaunaCore {
        self.core
    }

    /// Body `id`, as this reader sees it ([`crate::FaunaView::animal`]'s lookup).
    pub(crate) fn animal_by_id(&self, id: u64) -> Option<&'a Animal> {
        self.animals.index_of(id).map(|k| self.animals.at(k))
    }

    /// Body `id`'s percept record as this reader sees it ([`crate::Fauna::percept`]).
    pub(crate) fn percept(&self, id: u64) -> Option<&'a crate::Percept> {
        self.side.percepts().get(&id)
    }

    /// Body `id`'s call records as this reader sees them ([`crate::calls::heard`]).
    pub(crate) fn heard(&self, id: u64) -> &'a [crate::calls::CallRecord] {
        self.side.heard().get(&id).map_or(&[], |h| h.records.as_slice())
    }

    /// [`crate::Fauna::steer_of`] as this reader sees it.
    pub(crate) fn steer_of(&self, id: u64) -> Option<crate::Steer> {
        self.side.steer().get(&id).copied()
    }

    /// [`crate::Fauna::lying_up`] as this reader sees it.
    pub(crate) fn lying_up(&self, id: u64) -> bool {
        self.side.lying_up().contains_key(&id)
            && self.side.hounds().get(&id).is_none_or(|h| !h.desperate && h.target.is_none())
    }

    /// `f` on the layer's read surface ([`crate::Fauna::view`]) over this reader's bodies: the
    /// frozen rows as they are, a lane's bodies copied out (in id order).
    pub(crate) fn with_view<R>(&self, f: impl FnOnce(&crate::FaunaView<'_>) -> R) -> R {
        match self.animals {
            Seen::Rows(rows) => f(&self.core.view_of(rows)),
            Seen::Live(_) => {
                let rows: Vec<Animal> = self.animals.iter().copied().collect();
                f(&self.core.view_of(&rows))
            }
        }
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

impl AsSee for Cx<'_> {
    fn see(&self) -> See<'_> {
        let animals = match self.animals.s.as_rows() {
            Some(rows) => Seen::Rows(rows),
            None => Seen::Live(&*self.animals.s),
        };
        See { animals, side: self.side.seen(), core: &*self.core }
    }
}

impl AsSee for See<'_> {
    fn see(&self) -> See<'_> {
        *self
    }
}

impl AsSee for crate::Fauna {
    fn see(&self) -> See<'_> {
        crate::Fauna::see(self)
    }
}

/// **The books** (ECS-S8b CORE-SPLIT): the ledger and the tallies, each held in one of these in
/// the core. Read anywhere (`Deref`); written only in a lane ([`Cx::ledger_mut`] and its
/// siblings: a serial apply in id order, or a claim it applies), or between ticks by a test
/// ([`crate::Fauna::ledger_mut`]). A per-body pass holds the frozen view and the core shared,
/// so its write is a compile error: it claims. Saved and compared as the value it holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Books<T>(T);

impl<T> Books<T> {
    pub(crate) fn new(v: T) -> Books<T> {
        Books(v)
    }
}

impl<T> Deref for Books<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

/// The books' write methods, on each holder that may write them ([`Books`]): a lane ([`Cx`]),
/// an apply ([`Apply`]) and, between ticks, the owner ([`crate::Fauna`]).
macro_rules! book_writes {
    () => {
        /// The ledger, to write ([`Books`]).
        #[allow(dead_code)] // the same surface on each holder; not each writes each
        pub(crate) fn ledger_mut(&mut self) -> &mut crate::FaunaLedger {
            &mut self.books_core().ledger.0
        }

        /// The paid births by lineage, to write ([`Books`]).
        #[allow(dead_code)] // the same surface on each holder; not each writes each
        pub(crate) fn born_by_founder_mut(&mut self) -> &mut [u64; crate::Founder::COUNT] {
            &mut self.books_core().born_by_founder.0
        }

        /// CENSUS-PLUS: the census's books, to write ([`Books`]).
        #[allow(dead_code)] // the same surface on each holder; not each writes each
        pub(crate) fn census_books_mut(&mut self) -> &mut crate::CensusBooks {
            &mut self.books_core().census_books.0
        }

        /// The laying refusals by gate and lineage, to write ([`Books`]).
        #[allow(dead_code)] // the same surface on each holder; not each writes each
        pub(crate) fn lay_refusals_mut(&mut self) -> &mut [[u64; crate::LAY_GATES.len()]; crate::Founder::COUNT] {
            &mut self.books_core().lay_refusals_by_founder.0
        }

        /// The census readout, to write ([`Books`]).
        #[allow(dead_code)] // the same surface on each holder; not each writes each
        pub(crate) fn census_readout_mut(&mut self) -> &mut Option<crate::CensusReadout> {
            &mut self.books_core().census_readout.0
        }
    };
}

/// **An apply's hold on the core** (ECS-S8b CORE-SPLIT): the core (`Deref`/`DerefMut`) with the
/// books' write methods. A stage's serial apply takes one from its bodies
/// ([`crate::ecs::Bodies::apply`]) after its per-body pass; a lane hands one to a callee
/// ([`Cx::apply`], [`Cx::split`]). A per-body pass holds neither the bodies nor a lane, so it
/// cannot make one: it claims.
pub(crate) struct Apply<'b> {
    core: &'b mut FaunaCore,
}

impl<'b> Apply<'b> {
    /// The apply over `core` ([`crate::ecs::Bodies::apply`]'s; the owner's between ticks).
    pub(crate) fn over(core: &'b mut FaunaCore, _bodies: &mut crate::ecs::Bodies<'_, '_>) -> Apply<'b> {
        Apply { core }
    }

    fn books_core(&mut self) -> &mut FaunaCore {
        self.core
    }

    book_writes!();
}

impl Deref for Apply<'_> {
    type Target = FaunaCore;
    fn deref(&self) -> &FaunaCore {
        self.core
    }
}

impl DerefMut for Apply<'_> {
    fn deref_mut(&mut self) -> &mut FaunaCore {
        self.core
    }
}

/// **A lane** (module note): the bodies ([`Cx::animals`], written where they live) and their side
/// state ([`Cx::side`]) beside the rest of the core (`Deref<Target = FaunaCore>`: the config, read only; the
/// books, written through the lane's own methods ([`Books`]); the packs and the caches).
pub(crate) struct Cx<'a> {
    pub(crate) animals: Live<'a>,
    pub(crate) side: LiveSide<'a>,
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
    /// Body `id`'s percept record as the lane has it now ([`crate::Fauna::percept`]).
    pub(crate) fn percept(&self, id: u64) -> Option<&crate::Percept> {
        self.side.percepts.get(&id)
    }

    /// The lane over `store` and `side` beside `core`.
    pub(crate) fn new(core: &'a mut FaunaCore, store: &'a mut (dyn Store + 'a), side: LiveSide<'a>) -> Cx<'a> {
        Cx { animals: Live { s: store }, side, core }
    }

    fn books_core(&mut self) -> &mut FaunaCore {
        self.core
    }

    book_writes!();

    /// The core as an apply holds it ([`Apply`]: the books written too), for a callee that
    /// takes one.
    pub(crate) fn apply(&mut self) -> Apply<'_> {
        Apply { core: &mut *self.core }
    }

    /// The same lane, for a callee that holds it by value (a live [`crate::own::Own`]).
    pub(crate) fn reborrow(&mut self) -> Cx<'_> {
        Cx { animals: Live { s: &mut *self.animals.s }, side: self.side.reborrow(), core: &mut *self.core }
    }

    /// The lane as a reader sees it ([`See`]): its bodies and side state, live, beside the core.
    pub(crate) fn see(&self) -> See<'_> {
        AsSee::see(self)
    }

    /// Body `id` of the lane ([`crate::FaunaView::animal`]'s lookup).
    pub(crate) fn animal_by_id(&self, id: u64) -> Option<&Animal> {
        self.animals.index_of(id).map(|k| &self.animals[k])
    }

    /// The core and the bodies at once (a callee that borrows both).
    pub(crate) fn split(&mut self) -> (Apply<'_>, &mut Live<'a>) {
        (Apply { core: &mut *self.core }, &mut self.animals)
    }

    /// The core, the bodies and their side state at once (a callee that borrows all three).
    pub(crate) fn parts(&mut self) -> (&mut FaunaCore, &mut Live<'a>, &mut LiveSide<'a>) {
        (self.core, &mut self.animals, &mut self.side)
    }
}

/// ECS-S8b CORE-SPLIT: the read-only parts of the core, written between ticks.
impl crate::Fauna {
    /// **The config, to write between ticks**: copied on write when another owner shares it
    /// (a clone's), so the write is this layer's alone. Inside a tick the config is read only.
    pub fn config_mut(&mut self) -> &mut crate::FaunaConfig {
        std::sync::Arc::make_mut(&mut self.core_mut().config)
    }

    /// The core, for the books' write methods: between ticks the owner's edit writes them (a
    /// placement's introduced matter, a test's opening books).
    fn books_core(&mut self) -> &mut FaunaCore {
        self.core_mut()
    }

    /// **The core as an edit between ticks holds it** ([`Apply`]: the books written too), for
    /// a callee that takes one.
    pub(crate) fn edit_core(&mut self) -> Apply<'_> {
        Apply { core: self.core_mut() }
    }

    book_writes!();
}

crate::memory::owner!(Roster { vectors [homeless] maps [] fields [rows, side] });
impl<T: cubarium_voxel::memory::HeapBytes> cubarium_voxel::memory::HeapBytes for Books<T> {
    const HAS_HEAP: bool = T::HAS_HEAP;
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        cubarium_voxel::memory::HeapBytes::heap_bytes(&self.0, r, p);
    }
}
