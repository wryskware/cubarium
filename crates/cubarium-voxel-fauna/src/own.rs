//! **FAUNA-PAR: one body's write side, on a frozen view of the layer.**
//!
//! The controller stage's override rules (`step::controllers`) used to take `&mut Fauna`,
//! so they ran serially in body order and each body saw whatever the bodies before it had
//! written that tick. They now run against an [`Own`]: the layer as it stood when the stage
//! began, read through [`std::ops::Deref`] (so `fauna.config`, `fauna.animals[j]`,
//! `fauna.tick` read as before), plus the one body the rules decide for:
//!
//! - **its own body** (`me`), which the rules read and write: in the controller stage the
//!   body's own component, handed out by the parallel pass (ECS-S3, [`Own::over`]); on a live
//!   base or a test's frozen one, a copy of `animals[i]` ([`Me`]);
//! - **its own entries of the per-body side maps** ([`Side`]: pressed, steer, walk state,
//!   wading, percept record, …), copied on first write and read through [`side!`];
//! - **claims** ([`Own::claim`]): every write to shared state or to another body — ledger
//!   counters, tallies, call events, caches — as a closure applied after every body's own
//!   writes, in body order, then in the order the body made them.
//!
//! An `Own` has nothing to write through: a write to the frozen layer does not compile. So
//! every write a rule makes is one of the three above, by construction.
//!
//! **Two bases.** `Frozen` is the parallel pass: many `Own`s read one `&Fauna` side by side
//! and hand back [`Writes`]. `Live` wraps the layer itself, for the serial lane and for every
//! caller outside the stage (tests, scenario controls): [`Own::run`] applies the writes at
//! the end, which is what the old `&mut Fauna` rule did. A rule not yet expressed this way is
//! reached through [`Own::with_live`]: on a live base it flushes this body's writes, runs the
//! old rule on the layer and reloads; on a frozen base it **bails** — the body's decision is
//! thrown away and it is decided again in the serial lane, after the parallel pass. A shared
//! cache that is not warm on a frozen base bails the same way ([`Own::bail`]).
//!
//! **Determinism.** A frozen decision reads only the frozen layer and its own body, so it
//! does not depend on which thread ran it or on how many there were; the writes are applied
//! in body order; the serial lane runs in body order after them. One thread and N threads
//! give the same world.


use std::ops::Deref;

use crate::live::{Cx, See};
use crate::side::{KindSeen, Kinds, SideSeen, Sides};
use crate::{Animal, FaunaCore};

/// A deferred write to shared state or to another body, applied in a lane (ECS-S8a: the
/// bodies it writes are the lane's, `crate::live`).
pub(crate) type Claim = Box<dyn FnOnce(&mut Cx<'_>) + Send>;

/// What a body's write side reads through: the frozen view (ECS-S8b: the roster and the side
/// projection beside the core), or a lane (ECS-S8a: the live bodies are the lane's,
/// `crate::live`).
pub(crate) enum Base<'a> {
    Frozen(See<'a>),
    Live(Cx<'a>),
}

impl Base<'_> {
    pub(crate) fn get(&self) -> &FaunaCore {
        match self {
            Base::Frozen(f) => f.core(),
            Base::Live(f) => f,
        }
    }

    /// Body `i` as this base has it: the frozen roster's row, or the lane's body.
    pub(crate) fn row(&self, i: usize) -> Animal {
        match self {
            Base::Frozen(f) => f.animals[i],
            Base::Live(f) => f.animals[i],
        }
    }

    /// The side state as this base has it: the frozen projection, or the lane's.
    pub(crate) fn side(&self) -> SideSeen<'_> {
        match self {
            Base::Frozen(f) => f.side,
            Base::Live(f) => f.side.seen(),
        }
    }
}

/// **The deciding body's side state** (ECS-S7a): its own [`Sides`] component, which the
/// controller stage's parallel pass hands out and the rules write in place
/// ([`Own::over`]: no copy-on-write, current at the pass's start by the sync), or a record
/// staged over the base's table (a live base, and [`Own::frozen`]'s: made on the first write),
/// read through the table for each kind until that kind is first written.
pub(crate) enum MySides<'a> {
    Staged(Option<Box<Sides>>),
    Comp(&'a mut Sides),
}

impl MySides<'_> {
    /// Whether an untouched kind reads through the base's table.
    pub(crate) fn staged(&self) -> bool {
        matches!(self, MySides::Staged(_))
    }

    /// The record, if there is one yet.
    pub(crate) fn vals(&self) -> Option<&Sides> {
        match self {
            MySides::Staged(s) => s.as_deref(),
            MySides::Comp(s) => Some(s),
        }
    }

    /// The record, made (empty) if it is not yet.
    pub(crate) fn slot(&mut self) -> &mut Sides {
        match self {
            MySides::Staged(s) => s.get_or_insert_with(Box::default),
            MySides::Comp(s) => s,
        }
    }
}

/// One kind of the deciding body's side state ([`side!`]): its slot (`proj` of the record),
/// and on a staged record the base's entry it reads until it is written.
pub(crate) struct Handle<'h, 'x, V> {
    pub(crate) side: &'h mut MySides<'x>,
    pub(crate) proj: fn(&mut Sides) -> &mut Option<V>,
    pub(crate) touched: &'h mut Kinds,
    pub(crate) bit: Kinds,
    pub(crate) base: KindSeen<'h, V>,
    pub(crate) id: u64,
}

impl<'h, V: Clone> Handle<'h, '_, V> {
    fn untouched(&self) -> bool {
        *self.touched & self.bit == 0
    }

    pub(crate) fn get(self) -> Option<&'h V> {
        if self.side.staged() && self.untouched() {
            return self.base.get(&self.id);
        }
        let proj = self.proj;
        let slot: &'h mut Sides = self.side.slot();
        proj(slot).as_ref()
    }

    pub(crate) fn contains(self) -> bool {
        self.get().is_some()
    }

    /// The slot, written from now on: on a staged record first taken from the base.
    fn touch(self) -> &'h mut Option<V> {
        let first = self.untouched();
        *self.touched |= self.bit;
        let staged = self.side.staged();
        let (proj, base, id) = (self.proj, self.base, self.id);
        let slot: &'h mut Option<V> = proj(self.side.slot());
        if first && staged {
            *slot = base.get(&id).cloned();
        }
        slot
    }

    pub(crate) fn get_mut(self) -> Option<&'h mut V> {
        self.touch().as_mut()
    }

    /// The slot itself, written from now on (on a staged record first taken from the base).
    pub(crate) fn slot_mut(self) -> &'h mut Option<V> {
        self.touch()
    }

    pub(crate) fn entry_with(self, make: impl FnOnce() -> V) -> &'h mut V {
        self.touch().get_or_insert_with(make)
    }

    pub(crate) fn insert(self, v: V) {
        *self.touched |= self.bit;
        *(self.proj)(self.side.slot()) = Some(v);
    }

    pub(crate) fn remove(self) -> Option<V> {
        self.touch().take()
    }

    /// [`Handle::remove`] without the old value (no copy of it is made).
    pub(crate) fn delete(self) {
        *self.touched |= self.bit;
        *(self.proj)(self.side.slot()) = None;
    }
}

impl<'h, V: Clone + Default> Handle<'h, '_, V> {
    pub(crate) fn entry(self) -> &'h mut V {
        self.entry_with(V::default)
    }
}

/// The deciding body's entry of side map `$m` on `$o` (an `&mut Own`): a [`Handle`].
macro_rules! side {
    ($o:expr, $m:ident) => {
        $crate::own::Handle {
            side: &mut $o.side,
            proj: |s: &mut $crate::side::Sides| &mut s.$m,
            touched: &mut $o.touched,
            bit: $crate::side::bit($crate::side::Ix::$m),
            base: $o.base.side().$m(),
            id: $o.id,
        }
    };
}
pub(crate) use side;

/// The deciding body's entry of side map `$m` on `$o` (an `&Own`), read only.
macro_rules! side_get {
    ($o:expr, $m:ident) => {
        if $o.side.staged() && $o.touched & $crate::side::bit($crate::side::Ix::$m) == 0 {
            $o.base.side().$m().get(&$o.id)
        } else {
            $o.side.vals().and_then(|s| s.$m.as_ref())
        }
    };
}
pub(crate) use side_get;

/// Defer a write (a closure over `&mut Fauna`) on `$o` (an `&mut Own`): [`Own::claim`], by
/// field, so it can sit beside a live [`side!`] handle or a `base.get()` borrow.
macro_rules! claim {
    ($o:expr, $c:expr) => {
        $o.claims.push(Box::new($c))
    };
}
pub(crate) use claim;

/// **The deciding body** ([`Own::me`]): its own `Body` component, which the controller stage's
/// parallel pass hands out (ECS-S3: written in place, so there is no copy-in and no write-back),
/// or a copy of its roster row (a live base, and [`Own::frozen`]'s), written back by
/// [`Own::finish`] or [`apply_all`].
pub(crate) enum Me<'a> {
    Copy(Animal),
    Body(&'a mut Animal),
}

impl Deref for Me<'_> {
    type Target = Animal;
    fn deref(&self) -> &Animal {
        match self {
            Me::Copy(a) => a,
            Me::Body(a) => a,
        }
    }
}

impl std::ops::DerefMut for Me<'_> {
    fn deref_mut(&mut self) -> &mut Animal {
        match self {
            Me::Copy(a) => a,
            Me::Body(a) => a,
        }
    }
}

/// A decision thrown away: the body is decided again in the serial lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Bail;

/// One body's write side (module note).
pub(crate) struct Own<'a> {
    pub(crate) base: Base<'a>,
    pub(crate) i: usize,
    pub(crate) id: u64,
    pub(crate) me: Me<'a>,
    pub(crate) side: MySides<'a>,
    /// The kinds of [`Own::side`] this decision wrote ([`side!`]).
    pub(crate) touched: Kinds,
    pub(crate) claims: Vec<Claim>,
    bailed: bool,
    /// The call kinds this decision emitted, a bit each ([`crate::calls::emit_own`]).
    pub(crate) called: u8,
}

impl Deref for Own<'_> {
    type Target = FaunaCore;
    fn deref(&self) -> &FaunaCore {
        self.base.get()
    }
}

/// A frozen decision's writes, applied by [`apply_all`]. `me` is `None` when the decision wrote
/// its body's own component in place ([`Own::over`]).
pub(crate) struct Writes {
    i: usize,
    id: u64,
    me: Option<Animal>,
    /// The staged record of a decision on a copy, if it wrote one.
    side: Option<Box<Sides>>,
    /// Whether it wrote its own component instead ([`Own::over`]).
    comp: bool,
    touched: Kinds,
    claims: Vec<Claim>,
}

impl Writes {
    /// The body's id and, for a decision that wrote its own component ([`Own::over`]), the
    /// kinds to copy back into the table ([`crate::ecs::Bodies::sides_back`]).
    pub(crate) fn sides_back(&self) -> Option<(u64, Kinds)> {
        self.comp.then_some((self.id, self.touched))
    }
}

impl<'a> Own<'a> {
    pub(crate) fn frozen(fauna: See<'a>, i: usize) -> Own<'a> {
        let me = fauna.animals[i];
        Own { base: Base::Frozen(fauna), i, id: me.id, me: Me::Copy(me), side: MySides::Staged(None), touched: 0, claims: Vec::new(), bailed: false, called: 0 }
    }

    /// ECS-S3: a frozen decision on body `i`'s own component `body` (the parallel pass's), which
    /// it writes in place. `body` is the component of roster row `i` as the stage scattered it.
    /// A decision that bails leaves `body` written: its caller restores it from row `i`.
    pub(crate) fn over(fauna: See<'a>, i: usize, body: &'a mut Animal, sides: &'a mut Sides) -> Own<'a> {
        debug_assert_eq!(fauna.animals[i].id, body.id);
        let id = body.id;
        Own { base: Base::Frozen(fauna), i, id, me: Me::Body(body), side: MySides::Comp(sides), touched: 0, claims: Vec::new(), bailed: false, called: 0 }
    }

    /// A decision on body `i` of a lane (ECS-S8a), its writes applied by [`Own::finish`].
    pub(crate) fn live(fauna: &'a mut Cx<'_>, i: usize) -> Own<'a> {
        let me = fauna.animals[i];
        Own { base: Base::Live(fauna.reborrow()), i, id: me.id, me: Me::Copy(me), side: MySides::Staged(None), touched: 0, claims: Vec::new(), bailed: false, called: 0 }
    }

    /// Run `f` for body `i` on the lane and apply what it wrote: the old `&mut Fauna` rule's
    /// behaviour, for callers outside the parallel pass.
    pub(crate) fn run<T>(fauna: &mut Cx<'_>, i: usize, f: impl FnOnce(&mut Own<'_>) -> T) -> T {
        let mut o = Own::live(fauna, i);
        let out = f(&mut o);
        o.finish();
        out
    }

    /// [`Own::run`] for the body with id `id` of an out-of-tick lane on `fauna` (tests);
    /// `None` (and `f` not run) when there is none.
    #[cfg(test)]
    pub(crate) fn run_id<T>(fauna: &mut crate::Fauna, id: u64, f: impl FnOnce(&mut Own<'_>) -> T) -> Option<T> {
        fauna.lane(|cx| {
            let i = cx.animals.iter().position(|a| a.id == id)?;
            Some(Own::run(cx, i, f))
        })
    }

    /// The layer as this decision sees it ([`Layer::layer`]: a lane's bodies live, a pass's
    /// frozen).
    pub(crate) fn see(&self) -> crate::live::See<'_> {
        Layer::layer(self)
    }

    /// Whether this is the parallel pass's frozen base.
    pub(crate) fn is_frozen(&self) -> bool {
        matches!(self.base, Base::Frozen(_))
    }

    /// Defer a write to shared state or to another body. Never to this body's own record
    /// (that is `me`): a claim lands after the body's own write-back. Deferred on either
    /// base, so a live decision and a frozen one read the same things.
    pub(crate) fn claim(&mut self, c: impl FnOnce(&mut Cx<'_>) + Send + 'static) {
        self.claims.push(Box::new(c));
    }

    /// Give up this frozen decision (a cache not warm, an unconverted rule): the body is
    /// decided again in the serial lane. Never on a live base.
    pub(crate) fn bail(&mut self) {
        debug_assert!(self.is_frozen(), "a live decision never bails");
        self.bailed = true;
    }

    pub(crate) fn bailed(&self) -> bool {
        self.bailed
    }

    /// Reach a rule that still takes `&mut Fauna`: on a live base this body's writes so far
    /// are applied, `f` runs on the layer and the body is read back; on a frozen base the
    /// decision bails and `None` comes back.
    pub(crate) fn with_live<T>(&mut self, f: impl FnOnce(&mut Cx<'_>) -> T) -> Option<T> {
        if self.is_frozen() {
            self.bail();
            return None;
        }
        self.flush();
        let Base::Live(fauna) = &mut self.base else { unreachable!() };
        let out = f(fauna);
        *self.me = fauna.animals[self.i];
        Some(out)
    }

    /// The mutable core, on a live base only (caches a live decision fills as the old rule
    /// did). `None` on a frozen base. (The bodies are not in it: `crate::live`.)
    pub(crate) fn live_mut(&mut self) -> Option<&mut Cx<'a>> {
        match &mut self.base {
            Base::Live(f) => Some(f),
            Base::Frozen(_) => None,
        }
    }

    /// Apply this body's writes so far to a live base and start over from the layer.
    fn flush(&mut self) {
        debug_assert!(self.side.staged(), "a live decision stages its side state");
        let side = std::mem::replace(&mut self.side, MySides::Staged(None));
        let touched = std::mem::take(&mut self.touched);
        let claims = std::mem::take(&mut self.claims);
        let (i, id, me) = (self.i, self.id, *self.me);
        if let Base::Live(f) = &mut self.base {
            f.animals[i] = me;
            if let MySides::Staged(Some(s)) = side {
                s.apply(&mut f.side, id, touched);
            }
            for c in claims {
                c(f);
            }
        }
    }

    /// End a live decision: apply its writes.
    pub(crate) fn finish(mut self) {
        debug_assert!(!self.is_frozen());
        self.flush();
    }

    /// End a frozen decision: its writes, or `Err` when it bailed.
    pub(crate) fn into_writes(self) -> Result<Writes, Bail> {
        if self.bailed {
            return Err(Bail);
        }
        let me = match self.me {
            Me::Copy(a) => Some(a),
            Me::Body(_) => None,
        };
        let (side, comp) = match self.side {
            MySides::Staged(s) => (s, false),
            MySides::Comp(_) => (None, true),
        };
        Ok(Writes { i: self.i, id: self.id, me, side, comp, touched: self.touched, claims: self.claims })
    }

    /// A frozen decision's staged side state and the kinds it wrote, taken (the act's motion
    /// pass, which applies them in its serial pass: [`Sides::apply`]).
    pub(crate) fn take_side(&mut self) -> (Option<Box<Sides>>, Kinds) {
        debug_assert!(self.side.staged());
        let side = match std::mem::replace(&mut self.side, MySides::Staged(None)) {
            MySides::Staged(s) => s,
            MySides::Comp(_) => None,
        };
        (side, std::mem::take(&mut self.touched))
    }
}

/// The [`Fauna`] methods the write side calls that write the deciding body's side entries,
/// on its own entries. Same names, so a call site reads as it did; `id` must be this body's.
impl Own<'_> {
    /// [`Fauna::walk_shunned`] on this body's entries.
    pub(crate) fn walk_shunned(&mut self, id: u64, founder: crate::Founder) -> Vec<u64> {
        debug_assert_eq!(id, self.id);
        let now = self.tick;
        let tc = self.config.teachers;
        let ticks = |s: f64| if s.is_finite() && s > 0.0 { cubarium_voxel::ticks_at_least_one(s) } else { u64::MAX };
        let press = ticks(tc.press_replan_s);
        let gap = 2 * founder.manifest().cadence_ticks().max(1);
        if let Some(&(t, since, last)) = side!(self, walk_targets).get() {
            let pressed = side!(self, pressed).get().copied().unwrap_or(0);
            if now.saturating_sub(last) <= gap && now.saturating_sub(since) >= press && pressed >= press {
                let until = now.saturating_add(ticks(tc.press_shun_s).min(u64::MAX / 2));
                let list = side!(self, walk_shun).entry();
                list.retain(|&(k, u)| k != t && now < u);
                if list.len() >= crate::WALK_SHUN_SLOTS {
                    list.sort_by_key(|&(_, u)| std::cmp::Reverse(u));
                    list.truncate(crate::WALK_SHUN_SLOTS - 1);
                }
                list.push((t, until));
                side!(self, walk_targets).remove();
            }
        }
        side!(self, walk_shun).get().map_or(Vec::new(), |l| l.iter().filter(|&&(_, u)| now < u).map(|&(k, _)| k).collect())
    }

    /// [`Fauna::shun_target`] on this body's entries.
    pub(crate) fn shun_target(&mut self, id: u64, key: u64, until: u64) {
        debug_assert_eq!(id, self.id);
        let now = self.tick;
        let list = side!(self, walk_shun).entry();
        list.retain(|&(k, u)| k != key && now < u);
        if list.len() >= crate::WALK_SHUN_SLOTS {
            list.sort_by_key(|&(_, u)| std::cmp::Reverse(u));
            list.truncate(crate::WALK_SHUN_SLOTS - 1);
        }
        list.push((key, until));
    }

    /// [`Fauna::walking_to`] on this body's entries.
    pub(crate) fn walking_to(&mut self, id: u64, key: u64, kind: crate::Steer) {
        debug_assert_eq!(id, self.id);
        side!(self, walk_pending).insert((key, kind));
    }

    /// [`Fauna::walk_commit`] on this body's entries.
    pub(crate) fn walk_commit(&mut self, id: u64, founder: crate::Founder, held: crate::Steer) {
        debug_assert_eq!(id, self.id);
        let Some((key, kind)) = side!(self, walk_pending).remove() else { return };
        if kind != held {
            return;
        }
        let now = self.tick;
        let gap = 2 * founder.manifest().cadence_ticks().max(1);
        let since = match side!(self, walk_targets).get() {
            Some(&(t, since, last)) if t == key && now.saturating_sub(last) <= gap => since,
            _ => now,
        };
        side!(self, walk_targets).insert((key, since, now));
    }

    /// [`Fauna::routes`]: on a frozen base the graph warmed for this stage (a decision that
    /// finds it cold bails); on a live base the layer's own call.
    pub(crate) fn routes(&mut self, view: &cubarium_voxel::VoxelView<'_>, founder: crate::Founder) -> std::sync::Arc<crate::encounter::RouteGraph> {
        if let Base::Live(f) = &mut self.base {
            return f.routes(view, founder);
        }
        match self.base.get().routes_current(view, founder) {
            Some(g) => g,
            None => {
                self.bail();
                self.base.get().routes_any(view, founder)
            }
        }
    }

    /// [`Fauna::percept`] with this body's own record as it now stands.
    pub(crate) fn percept(&self, id: u64) -> Option<&crate::Percept> {
        if id == self.id { side_get!(self, percepts) } else { self.base.side().percepts().get(&id) }
    }

    /// **The side state as the base has it** (the frozen projection, or a lane's): every
    /// body's entries of the kinds no rule writes through [`side!`] (ECS-S7b), read as the
    /// layer's. (`self.side` is this body's own record.)
    pub(crate) fn table(&self) -> SideSeen<'_> {
        self.base.side()
    }

    /// The pressed run of this body as it now stands ([`Fauna::pressed`]).
    pub(crate) fn pressed_now(&self) -> u64 {
        side_get!(self, pressed).copied().unwrap_or(0)
    }
}

/// **A layer a shared helper reads**, with the one cache it may fill: the live layer, or a
/// body's decision ([`Own`], where the body at its own index reads as it now stands and a
/// cold cache bails the decision).
pub(crate) trait Layer {
    /// The layer as this reader sees it (ECS-S8a, [`crate::live::See`]): a lane's bodies live,
    /// a pass's frozen, beside the core.
    fn layer(&self) -> crate::live::See<'_>;
    /// Body `i`, as this layer has it now.
    fn animal(&self, i: usize) -> Animal;
    /// [`Fauna::open_air`].
    fn open_air(&mut self, view: &cubarium_voxel::VoxelView<'_>, flight: &crate::Flight) -> std::sync::Arc<crate::flight::OpenAir>;
    /// Body `id`'s record as this layer has it now ([`Fauna::percept`]).
    fn percept_now(&self, id: u64) -> Option<&crate::Percept>;
}

/// ECS-S8a: a lane's bodies are its own (`crate::live`); the core beside them.
impl Layer for Cx<'_> {
    fn layer(&self) -> crate::live::See<'_> {
        crate::live::AsSee::see(self)
    }
    fn animal(&self, i: usize) -> Animal {
        self.animals[i]
    }
    fn open_air(&mut self, view: &cubarium_voxel::VoxelView<'_>, flight: &crate::Flight) -> std::sync::Arc<crate::flight::OpenAir> {
        FaunaCore::open_air(self, view, flight)
    }
    fn percept_now(&self, id: u64) -> Option<&crate::Percept> {
        self.side.percepts.get(&id)
    }
}

/// A reader's view is a layer to the shared helpers ([`crate::live::See`]): its bodies as it
/// sees them. It writes nothing, so its open air is the cached one or a fresh build, uncached.
impl Layer for crate::live::See<'_> {
    fn layer(&self) -> crate::live::See<'_> {
        *self
    }
    fn animal(&self, i: usize) -> Animal {
        self.animals[i]
    }
    fn open_air(&mut self, view: &cubarium_voxel::VoxelView<'_>, flight: &crate::Flight) -> std::sync::Arc<crate::flight::OpenAir> {
        self.open_air_current(flight).unwrap_or_else(|| std::sync::Arc::new(crate::flight::OpenAir::build(view, flight.band_max_m)))
    }
    fn percept_now(&self, id: u64) -> Option<&crate::Percept> {
        self.side.percepts().get(&id)
    }
}

/// A helper that reads bodies reads an `Own`'s as its base has them ([`Layer::layer`]).
impl crate::live::AsSee for Own<'_> {
    fn see(&self) -> crate::live::See<'_> {
        self.layer()
    }
}

impl Layer for Own<'_> {
    fn layer(&self) -> crate::live::See<'_> {
        match &self.base {
            Base::Frozen(f) => *f,
            Base::Live(f) => crate::live::AsSee::see(f),
        }
    }
    fn animal(&self, i: usize) -> Animal {
        if i == self.i { *self.me } else { self.base.row(i) }
    }
    fn open_air(&mut self, view: &cubarium_voxel::VoxelView<'_>, flight: &crate::Flight) -> std::sync::Arc<crate::flight::OpenAir> {
        if let Base::Live(f) = &mut self.base {
            return f.open_air(view, flight);
        }
        match self.base.get().open_air_current(flight) {
            Some(a) => a,
            None => {
                self.bail();
                std::sync::Arc::new(crate::flight::OpenAir::build(view, flight.band_max_m))
            }
        }
    }
    fn percept_now(&self, id: u64) -> Option<&crate::Percept> {
        Own::percept(self, id)
    }
}

/// **The writes a shared rule helper makes** beyond [`Layer`]'s reads: its own body, the
/// lineage route graph, the walk state, the roost ledges, deferred shared writes. The live
/// layer writes in place; a decision ([`Own`]) writes its own entries and claims, and a cold
/// cache bails it. A helper generic over this runs the same on either.
pub(crate) trait Rules: Layer {
    /// Body `i`'s record, to write: on a decision only its own body.
    fn me_mut(&mut self, i: usize) -> &mut Animal;
    fn routes(&mut self, view: &cubarium_voxel::VoxelView<'_>, founder: crate::Founder) -> std::sync::Arc<crate::encounter::RouteGraph>;
    fn walk_shunned(&mut self, id: u64, founder: crate::Founder) -> Vec<u64>;
    fn walking_to(&mut self, id: u64, key: u64, kind: crate::Steer);
    /// The roost ledges ([`crate::step::ledges_of`]).
    fn ledges(&mut self, view: &cubarium_voxel::VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>) -> Vec<crate::Ledge>;
    /// FAUNA-MAPS M1: the roost ledges whose `kind` end lies within `reach_m` of `at`, in the
    /// list's order, off the forage index ([`crate::step::ledges_pick`]); `None` when the index
    /// was not built from the list as it stands (read the whole list). The list is brought up
    /// as [`Rules::ledges`] does (a frozen decision that finds it cold bails).
    fn ledges_near(&mut self, view: &cubarium_voxel::VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, at: (f64, f64), reach_m: f64, kind: crate::maps::forage::Kind) -> Option<Vec<crate::Ledge>>;
    /// A write to shared state or another body: now on the live layer, deferred on a
    /// decision ([`Own::claim`]).
    fn defer(&mut self, c: impl FnOnce(&mut Cx<'_>) + Send + 'static);
    /// Body `id`'s percept record, to write (made when it has none): on a decision only its
    /// own body's.
    fn percept_mut(&mut self, id: u64) -> &mut crate::Percept;
    /// Hunter `id`'s route field to node `goal` ([`Cx::hunt_path`]): its own side entry
    /// (`side.hunt_paths`); on a decision only its own body's.
    fn hunt_path(
        &mut self,
        graph: &std::sync::Arc<crate::encounter::RouteGraph>,
        id: u64,
        goal: usize,
        max_steps: u32,
    ) -> std::sync::Arc<rustc_hash::FxHashMap<usize, u32>>;
    /// Hunter `id`'s memory of the flowers its ambush cannot walk to (JAW-CACHE,
    /// `side.ambush_memo`): its own side entry; on a decision only its own body's.
    fn ambush_memo(&self, id: u64) -> Option<&crate::hunt::AmbushMemo>;
    /// Write it (`None`: drop it); on a decision only its own body's.
    fn set_ambush_memo(&mut self, id: u64, memo: Option<crate::hunt::AmbushMemo>);
    /// Hunter `id`'s memory of its route searches from where it stands (PATROL-SPREAD,
    /// `side.route_memo`): its own side entry; on a decision only its own body's.
    fn route_memo(&self, id: u64) -> Option<&crate::hunt::RouteMemo>;
    /// Write it (`None`: drop it); on a decision only its own body's.
    fn set_route_memo(&mut self, id: u64, memo: Option<crate::hunt::RouteMemo>);
}

impl Rules for Cx<'_> {
    fn me_mut(&mut self, i: usize) -> &mut Animal {
        &mut self.animals[i]
    }
    fn routes(&mut self, view: &cubarium_voxel::VoxelView<'_>, founder: crate::Founder) -> std::sync::Arc<crate::encounter::RouteGraph> {
        FaunaCore::routes(self, view, founder)
    }
    fn walk_shunned(&mut self, id: u64, founder: crate::Founder) -> Vec<u64> {
        Cx::walk_shunned(self, id, founder)
    }
    fn walking_to(&mut self, id: u64, key: u64, kind: crate::Steer) {
        Cx::walking_to(self, id, key, kind)
    }
    fn ledges(&mut self, view: &cubarium_voxel::VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>) -> Vec<crate::Ledge> {
        crate::step::ledges_of(self, view, fv)
    }
    fn ledges_near(&mut self, view: &cubarium_voxel::VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, at: (f64, f64), reach_m: f64, kind: crate::maps::forage::Kind) -> Option<Vec<crate::Ledge>> {
        crate::step::ledges_fresh(self, view, fv);
        crate::step::ledges_pick(self, view, at, reach_m, kind)
    }
    fn defer(&mut self, c: impl FnOnce(&mut Cx<'_>) + Send + 'static) {
        c(self)
    }
    fn percept_mut(&mut self, id: u64) -> &mut crate::Percept {
        self.side.percepts.entry(id).or_default()
    }
    fn hunt_path(
        &mut self,
        graph: &std::sync::Arc<crate::encounter::RouteGraph>,
        id: u64,
        goal: usize,
        max_steps: u32,
    ) -> std::sync::Arc<rustc_hash::FxHashMap<usize, u32>> {
        Cx::hunt_path(self, graph, id, goal, max_steps)
    }
    fn ambush_memo(&self, id: u64) -> Option<&crate::hunt::AmbushMemo> {
        self.side.ambush_memo.get(&id)
    }
    fn set_ambush_memo(&mut self, id: u64, memo: Option<crate::hunt::AmbushMemo>) {
        match memo {
            Some(m) => {
                self.side.ambush_memo.insert(id, m);
            }
            None => {
                self.side.ambush_memo.remove(&id);
            }
        }
    }
    fn route_memo(&self, id: u64) -> Option<&crate::hunt::RouteMemo> {
        self.side.route_memo.get(&id)
    }
    fn set_route_memo(&mut self, id: u64, memo: Option<crate::hunt::RouteMemo>) {
        match memo {
            Some(m) => {
                self.side.route_memo.insert(id, m);
            }
            None => {
                self.side.route_memo.remove(&id);
            }
        }
    }
}

/// ECS-S1b: tests hand the owner ([`crate::Fauna`]) to the shared readers: its frozen view
/// (between ticks, the bodies). (A writer is a lane: [`crate::Fauna::lane`].)
#[cfg(test)]
impl Layer for crate::Fauna {
    fn layer(&self) -> crate::live::See<'_> {
        crate::Fauna::see(self)
    }
    fn animal(&self, i: usize) -> Animal {
        self.roster()[i]
    }
    fn open_air(&mut self, view: &cubarium_voxel::VoxelView<'_>, flight: &crate::Flight) -> std::sync::Arc<crate::flight::OpenAir> {
        FaunaCore::open_air(self.core_mut(), view, flight)
    }
    fn percept_now(&self, id: u64) -> Option<&crate::Percept> {
        self.side().percepts.get(&id)
    }
}

impl Rules for Own<'_> {
    fn me_mut(&mut self, i: usize) -> &mut Animal {
        assert_eq!(i, self.i, "a decision writes only its own body");
        &mut self.me
    }
    fn routes(&mut self, view: &cubarium_voxel::VoxelView<'_>, founder: crate::Founder) -> std::sync::Arc<crate::encounter::RouteGraph> {
        Own::routes(self, view, founder)
    }
    fn walk_shunned(&mut self, id: u64, founder: crate::Founder) -> Vec<u64> {
        Own::walk_shunned(self, id, founder)
    }
    fn walking_to(&mut self, id: u64, key: u64, kind: crate::Steer) {
        Own::walking_to(self, id, key, kind)
    }
    fn ledges(&mut self, view: &cubarium_voxel::VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>) -> Vec<crate::Ledge> {
        if let Base::Live(f) = &mut self.base {
            return crate::step::ledges_of(&mut **f, view, fv);
        }
        match crate::step::ledges_current(self.base.get()) {
            Some(l) => l.to_vec(),
            None => {
                self.bail();
                Vec::new()
            }
        }
    }
    fn ledges_near(&mut self, view: &cubarium_voxel::VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, at: (f64, f64), reach_m: f64, kind: crate::maps::forage::Kind) -> Option<Vec<crate::Ledge>> {
        if let Base::Live(f) = &mut self.base {
            crate::step::ledges_fresh(&mut **f, view, fv);
            return crate::step::ledges_pick(f, view, at, reach_m, kind);
        }
        if crate::step::ledges_current(self.base.get()).is_none() {
            // Cold: the whole-list read bails, as `Rules::ledges` does.
            return None;
        }
        crate::step::ledges_pick(self.base.get(), view, at, reach_m, kind)
    }
    fn defer(&mut self, c: impl FnOnce(&mut Cx<'_>) + Send + 'static) {
        self.claim(c)
    }
    fn percept_mut(&mut self, id: u64) -> &mut crate::Percept {
        assert_eq!(id, self.id, "a decision writes only its own record");
        side!(self, percepts).entry()
    }
    /// FAUNA-MAPS stage 1: the hunter's field in its own side entry, on either base (a live
    /// base applies it with the body's other entries), the cache's counters a claim.
    fn hunt_path(
        &mut self,
        graph: &std::sync::Arc<crate::encounter::RouteGraph>,
        id: u64,
        goal: usize,
        max_steps: u32,
    ) -> std::sync::Arc<rustc_hash::FxHashMap<usize, u32>> {
        assert_eq!(id, self.id, "a decision writes only its own route field");
        let check = self.base.get().route_field_check;
        let mut stats = crate::FieldStats::default();
        let field = {
            let mut slot = OneField { id, slot: side!(self, hunt_paths).slot_mut() };
            FaunaCore::field_cached(&mut slot, &mut stats, check, crate::FieldCache::Hunt, graph, id, goal, max_steps)
        };
        if stats != crate::FieldStats::default() {
            claim!(self, move |f: &mut Cx<'_>| f.route_stats.hunt_fields.absorb(&stats));
        }
        field
    }
    /// JAW-CACHE: the body's own side entry, read as it now stands.
    fn ambush_memo(&self, id: u64) -> Option<&crate::hunt::AmbushMemo> {
        assert_eq!(id, self.id, "a decision reads only its own ambush memory");
        side_get!(self, ambush_memo)
    }
    fn set_ambush_memo(&mut self, id: u64, memo: Option<crate::hunt::AmbushMemo>) {
        assert_eq!(id, self.id, "a decision writes only its own ambush memory");
        match memo {
            Some(m) => side!(self, ambush_memo).insert(m),
            None => side!(self, ambush_memo).delete(),
        }
    }
    /// PATROL-SPREAD: the body's own side entry, read as it now stands.
    fn route_memo(&self, id: u64) -> Option<&crate::hunt::RouteMemo> {
        assert_eq!(id, self.id, "a decision reads only its own route memory");
        side_get!(self, route_memo)
    }
    fn set_route_memo(&mut self, id: u64, memo: Option<crate::hunt::RouteMemo>) {
        assert_eq!(id, self.id, "a decision writes only its own route memory");
        match memo {
            Some(m) => side!(self, route_memo).insert(m),
            None => side!(self, route_memo).delete(),
        }
    }
}

/// One body's route-field slot as a [`crate::FieldStore`] (its own side entry).
struct OneField<'s> {
    id: u64,
    slot: &'s mut Option<crate::PackPath>,
}

impl crate::FieldStore for OneField<'_> {
    fn get_mut(&mut self, id: &u64) -> Option<&mut crate::PackPath> {
        if *id == self.id { self.slot.as_mut() } else { None }
    }
    fn insert(&mut self, id: u64, p: crate::PackPath) {
        debug_assert_eq!(id, self.id);
        *self.slot = Some(p);
    }
}

/// Apply the parallel pass's writes, in body order: first every body's own body and side
/// entries, then every body's claims (so a claim on another body's record is never undone
/// by that body's own write-back). A body written in place ([`Own::over`]) is in the roster
/// already (the stage gathered the components first).
pub(crate) fn apply_all(fauna: &mut Cx<'_>, writes: Vec<Writes>) {
    let mut claims = Vec::with_capacity(writes.len());
    for w in writes {
        debug_assert_eq!(fauna.animals[w.i].id, w.id);
        if let Some(me) = w.me {
            fauna.animals[w.i] = me;
        }
        // A decision on its own component was copied back by the pass's caller
        // ([`crate::ecs::Bodies::sides_back`]), before these applies.
        if let Some(s) = w.side {
            s.apply(&mut fauna.side, w.id, w.touched);
        }
        claims.push(w.claims);
    }
    for cs in claims {
        for c in cs {
            c(fauna);
        }
    }
}
