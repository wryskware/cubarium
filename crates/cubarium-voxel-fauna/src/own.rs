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

use rustc_hash::FxHashMap;

use crate::{Animal, FaunaCore};

/// A deferred write to shared state or to another body.
pub(crate) type Claim = Box<dyn FnOnce(&mut FaunaCore) + Send>;

/// What a body's write side reads through: the frozen layer, or the live one.
pub(crate) enum Base<'a> {
    Frozen(&'a FaunaCore),
    Live(&'a mut FaunaCore),
}

impl Base<'_> {
    pub(crate) fn get(&self) -> &FaunaCore {
        match self {
            Base::Frozen(f) => f,
            Base::Live(f) => f,
        }
    }
}

/// One side map's entry for the deciding body: untouched (read from the base), or written
/// (its value, `None` for removed). Boxed, so an untouched slot is a word and a decision's
/// writes move cheaply (a percept record is kilobytes).
#[derive(Clone, Debug)]
pub(crate) struct Slot<V> {
    touched: bool,
    val: Option<Box<V>>,
}

impl<V> Default for Slot<V> {
    fn default() -> Self {
        Slot { touched: false, val: None }
    }
}

impl<V> Slot<V> {
    /// `Some(value)` once written (`Some(None)`: removed); `None` while untouched.
    pub(crate) fn touched_val(&self) -> Option<Option<&V>> {
        self.touched.then_some(self.val.as_deref())
    }
}

impl<V: Clone> Slot<V> {
    fn apply(self, map: &mut FxHashMap<u64, V>, id: u64) {
        if self.touched {
            match self.val {
                Some(v) => {
                    map.insert(id, *v);
                }
                None => {
                    map.remove(&id);
                }
            }
        }
    }
}

/// A side map's entry for body `id`, read through the base until it is written.
pub(crate) struct Handle<'h, V> {
    pub(crate) slot: &'h mut Slot<V>,
    pub(crate) base: &'h FxHashMap<u64, V>,
    pub(crate) id: u64,
}

impl<'h, V: Clone> Handle<'h, V> {
    pub(crate) fn get(self) -> Option<&'h V> {
        if self.slot.touched {
            self.slot.val.as_deref()
        } else {
            self.base.get(&self.id)
        }
    }

    pub(crate) fn contains(self) -> bool {
        self.get().is_some()
    }

    fn touch(&mut self) {
        if !self.slot.touched {
            self.slot.val = self.base.get(&self.id).map(|v| Box::new(v.clone()));
            self.slot.touched = true;
        }
    }

    pub(crate) fn get_mut(mut self) -> Option<&'h mut V> {
        self.touch();
        self.slot.val.as_deref_mut()
    }

    pub(crate) fn entry_with(mut self, make: impl FnOnce() -> V) -> &'h mut V {
        self.touch();
        self.slot.val.get_or_insert_with(|| Box::new(make()))
    }

    pub(crate) fn insert(self, v: V) {
        self.slot.touched = true;
        self.slot.val = Some(Box::new(v));
    }

    pub(crate) fn remove(mut self) -> Option<V> {
        self.touch();
        self.slot.val.take().map(|b| *b)
    }

    /// [`Handle::remove`] without the old value (no copy of it is made).
    pub(crate) fn delete(self) {
        self.slot.touched = true;
        self.slot.val = None;
    }
}

impl<'h, V: Clone + Default> Handle<'h, V> {
    pub(crate) fn entry(self) -> &'h mut V {
        self.entry_with(V::default)
    }
}

/// The deciding body's entry of side map `$m` on `$o` (an `&mut Own`): a [`Handle`].
macro_rules! side {
    ($o:expr, $m:ident) => {
        $crate::own::Handle { slot: &mut $o.side.$m, base: &$o.base.get().$m, id: $o.id }
    };
}
pub(crate) use side;

/// The deciding body's entry of side map `$m` on `$o` (an `&Own`), read only.
macro_rules! side_get {
    ($o:expr, $m:ident) => {
        match $o.side.$m.touched_val() {
            Some(v) => v,
            None => $o.base.get().$m.get(&$o.id),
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

macro_rules! side_maps {
    ($($m:ident: $v:ty),* $(,)?) => {
        /// The deciding body's entries of the per-body side maps the write side writes.
        #[derive(Default)]
        pub(crate) struct Side {
            $(pub(crate) $m: Slot<$v>,)*
        }
        impl Side {
            /// These entries onto the live layer (`id` is the deciding body's).
            pub(crate) fn apply(self, fauna: &mut FaunaCore, id: u64) {
                $(self.$m.apply(&mut fauna.$m, id);)*
            }
        }
    };
}

side_maps! {
    pressed: u64,
    steer: crate::Steer,
    walk_targets: (u64, u64, u64),
    walk_pending: (u64, crate::Steer),
    walk_shun: Vec<(u64, u64)>,
    wading: crate::step::jump::Wade,
    trapped: crate::step::jump::Trapped,
    drop_plans: crate::step::jump::DropPlan,
    rove: crate::step::rove::Rove,
    forage: crate::step::forage::Patch,
    ls_teach: crate::intent::Teach,
    call_answer: u8,
    rest_asks: crate::RestAsk,
    percepts: crate::Percept,
    excursions: crate::roam::Excursion,
    mother_seen: crate::Track,
    route_flee: u64,
    tree_checks: crate::treecheck::TreeChecks,
    check_walks: crate::treecheck::CheckWalk,
    nest_trips: crate::NestTrip,
}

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
    pub(crate) side: Side,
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
    side: Side,
    claims: Vec<Claim>,
}

impl<'a> Own<'a> {
    pub(crate) fn frozen(fauna: &'a FaunaCore, i: usize) -> Own<'a> {
        let me = fauna.animals[i];
        Own { base: Base::Frozen(fauna), i, id: me.id, me: Me::Copy(me), side: Side::default(), claims: Vec::new(), bailed: false, called: 0 }
    }

    /// ECS-S3: a frozen decision on body `i`'s own component `body` (the parallel pass's), which
    /// it writes in place. `body` is the component of roster row `i` as the stage scattered it.
    /// A decision that bails leaves `body` written: its caller restores it from row `i`.
    pub(crate) fn over(fauna: &'a FaunaCore, i: usize, body: &'a mut Animal) -> Own<'a> {
        debug_assert_eq!(fauna.animals[i].id, body.id);
        let id = body.id;
        Own { base: Base::Frozen(fauna), i, id, me: Me::Body(body), side: Side::default(), claims: Vec::new(), bailed: false, called: 0 }
    }

    pub(crate) fn live(fauna: &'a mut FaunaCore, i: usize) -> Own<'a> {
        let me = fauna.animals[i];
        Own { base: Base::Live(fauna), i, id: me.id, me: Me::Copy(me), side: Side::default(), claims: Vec::new(), bailed: false, called: 0 }
    }

    /// Run `f` for body `i` on the live layer and apply what it wrote: the old `&mut Fauna`
    /// rule's behaviour, for callers outside the parallel pass.
    pub(crate) fn run<T>(fauna: &mut FaunaCore, i: usize, f: impl FnOnce(&mut Own<'_>) -> T) -> T {
        let mut o = Own::live(fauna, i);
        let out = f(&mut o);
        o.finish();
        out
    }

    /// [`Own::run`] for the body with id `id`; `None` (and `f` not run) when there is none.
    #[cfg(test)]
    pub(crate) fn run_id<T>(fauna: &mut FaunaCore, id: u64, f: impl FnOnce(&mut Own<'_>) -> T) -> Option<T> {
        let i = fauna.animals.iter().position(|a| a.id == id)?;
        Some(Own::run(fauna, i, f))
    }

    /// Whether this is the parallel pass's frozen base.
    pub(crate) fn is_frozen(&self) -> bool {
        matches!(self.base, Base::Frozen(_))
    }

    /// Defer a write to shared state or to another body. Never to this body's own record
    /// (that is `me`): a claim lands after the body's own write-back. Deferred on either
    /// base, so a live decision and a frozen one read the same things.
    pub(crate) fn claim(&mut self, c: impl FnOnce(&mut FaunaCore) + Send + 'static) {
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
    pub(crate) fn with_live<T>(&mut self, f: impl FnOnce(&mut FaunaCore) -> T) -> Option<T> {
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

    /// The mutable layer, on a live base only (caches a live decision fills as the old rule
    /// did). `None` on a frozen base.
    pub(crate) fn live_mut(&mut self) -> Option<&mut FaunaCore> {
        match &mut self.base {
            Base::Live(f) => Some(f),
            Base::Frozen(_) => None,
        }
    }

    /// Apply this body's writes so far to a live base and start over from the layer.
    fn flush(&mut self) {
        let side = std::mem::take(&mut self.side);
        let claims = std::mem::take(&mut self.claims);
        let (i, id, me) = (self.i, self.id, *self.me);
        if let Base::Live(f) = &mut self.base {
            f.animals[i] = me;
            side.apply(f, id);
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
        Ok(Writes { i: self.i, id: self.id, me, side: self.side, claims: self.claims })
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
        if id == self.id {
            match self.side.percepts.touched_val() {
                Some(v) => v,
                None => self.base.get().percepts.get(&id),
            }
        } else {
            self.base.get().percepts.get(&id)
        }
    }

    /// The pressed run of this body as it now stands ([`Fauna::pressed`]).
    pub(crate) fn pressed_now(&self) -> u64 {
        match self.side.pressed.touched_val() {
            Some(v) => v.copied().unwrap_or(0),
            None => self.base.get().pressed.get(&self.id).copied().unwrap_or(0),
        }
    }
}

/// **A layer a shared helper reads**, with the one cache it may fill: the live layer, or a
/// body's decision ([`Own`], where the body at its own index reads as it now stands and a
/// cold cache bails the decision).
pub(crate) trait Layer {
    fn layer(&self) -> &FaunaCore;
    /// Body `i`, as this layer has it now.
    fn animal(&self, i: usize) -> Animal;
    /// [`Fauna::open_air`].
    fn open_air(&mut self, view: &cubarium_voxel::VoxelView<'_>, flight: &crate::Flight) -> std::sync::Arc<crate::flight::OpenAir>;
    /// Body `id`'s record as this layer has it now ([`Fauna::percept`]).
    fn percept_now(&self, id: u64) -> Option<&crate::Percept>;
}

impl Layer for FaunaCore {
    fn layer(&self) -> &FaunaCore {
        self
    }
    fn animal(&self, i: usize) -> Animal {
        self.animals[i]
    }
    fn open_air(&mut self, view: &cubarium_voxel::VoxelView<'_>, flight: &crate::Flight) -> std::sync::Arc<crate::flight::OpenAir> {
        FaunaCore::open_air(self, view, flight)
    }
    fn percept_now(&self, id: u64) -> Option<&crate::Percept> {
        self.percepts.get(&id)
    }
}

impl Layer for Own<'_> {
    fn layer(&self) -> &FaunaCore {
        self.base.get()
    }
    fn animal(&self, i: usize) -> Animal {
        if i == self.i { *self.me } else { self.base.get().animals[i] }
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
    /// A write to shared state or another body: now on the live layer, deferred on a
    /// decision ([`Own::claim`]).
    fn defer(&mut self, c: impl FnOnce(&mut FaunaCore) + Send + 'static);
    /// Body `id`'s percept record, to write (made when it has none): on a decision only its
    /// own body's.
    fn percept_mut(&mut self, id: u64) -> &mut crate::Percept;
    /// The carcass faces of this tick ([`Fauna::carcass_sites`]).
    fn carcass_sites_now(&mut self, fv: &cubarium_voxel_flora::FloraView<'_>) -> Vec<cubarium_voxel_flora::Site>;
}

impl Rules for FaunaCore {
    fn me_mut(&mut self, i: usize) -> &mut Animal {
        &mut self.animals[i]
    }
    fn routes(&mut self, view: &cubarium_voxel::VoxelView<'_>, founder: crate::Founder) -> std::sync::Arc<crate::encounter::RouteGraph> {
        FaunaCore::routes(self, view, founder)
    }
    fn walk_shunned(&mut self, id: u64, founder: crate::Founder) -> Vec<u64> {
        FaunaCore::walk_shunned(self, id, founder)
    }
    fn walking_to(&mut self, id: u64, key: u64, kind: crate::Steer) {
        FaunaCore::walking_to(self, id, key, kind)
    }
    fn ledges(&mut self, view: &cubarium_voxel::VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>) -> Vec<crate::Ledge> {
        crate::step::ledges_of(self, view, fv)
    }
    fn defer(&mut self, c: impl FnOnce(&mut FaunaCore) + Send + 'static) {
        c(self)
    }
    fn percept_mut(&mut self, id: u64) -> &mut crate::Percept {
        self.percepts.entry(id).or_default()
    }
    fn carcass_sites_now(&mut self, fv: &cubarium_voxel_flora::FloraView<'_>) -> Vec<cubarium_voxel_flora::Site> {
        self.carcass_sites(fv).to_vec()
    }
}

/// ECS-S1b: tests hand the owner ([`crate::Fauna`]) to the shared helpers; it reads and
/// writes through its core (a write marks the roster ahead).
#[cfg(test)]
impl Layer for crate::Fauna {
    fn layer(&self) -> &FaunaCore {
        self.core()
    }
    fn animal(&self, i: usize) -> Animal {
        Layer::animal(self.core(), i)
    }
    fn open_air(&mut self, view: &cubarium_voxel::VoxelView<'_>, flight: &crate::Flight) -> std::sync::Arc<crate::flight::OpenAir> {
        Layer::open_air(self.core_mut(), view, flight)
    }
    fn percept_now(&self, id: u64) -> Option<&crate::Percept> {
        Layer::percept_now(self.core(), id)
    }
}

#[cfg(test)]
impl Rules for crate::Fauna {
    fn me_mut(&mut self, i: usize) -> &mut Animal {
        Rules::me_mut(self.core_mut(), i)
    }
    fn routes(&mut self, view: &cubarium_voxel::VoxelView<'_>, founder: crate::Founder) -> std::sync::Arc<crate::encounter::RouteGraph> {
        Rules::routes(self.core_mut(), view, founder)
    }
    fn walk_shunned(&mut self, id: u64, founder: crate::Founder) -> Vec<u64> {
        Rules::walk_shunned(self.core_mut(), id, founder)
    }
    fn walking_to(&mut self, id: u64, key: u64, kind: crate::Steer) {
        Rules::walking_to(self.core_mut(), id, key, kind)
    }
    fn ledges(&mut self, view: &cubarium_voxel::VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>) -> Vec<crate::Ledge> {
        Rules::ledges(self.core_mut(), view, fv)
    }
    fn defer(&mut self, c: impl FnOnce(&mut FaunaCore) + Send + 'static) {
        Rules::defer(self.core_mut(), c)
    }
    fn percept_mut(&mut self, id: u64) -> &mut crate::Percept {
        Rules::percept_mut(self.core_mut(), id)
    }
    fn carcass_sites_now(&mut self, fv: &cubarium_voxel_flora::FloraView<'_>) -> Vec<cubarium_voxel_flora::Site> {
        Rules::carcass_sites_now(self.core_mut(), fv)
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
            return crate::step::ledges_of(f, view, fv);
        }
        match crate::step::ledges_current(self.base.get()) {
            Some(l) => l.to_vec(),
            None => {
                self.bail();
                Vec::new()
            }
        }
    }
    fn defer(&mut self, c: impl FnOnce(&mut FaunaCore) + Send + 'static) {
        self.claim(c)
    }
    fn percept_mut(&mut self, id: u64) -> &mut crate::Percept {
        assert_eq!(id, self.id, "a decision writes only its own record");
        side!(self, percepts).entry()
    }
    fn carcass_sites_now(&mut self, fv: &cubarium_voxel_flora::FloraView<'_>) -> Vec<cubarium_voxel_flora::Site> {
        if let Base::Live(f) = &mut self.base {
            return f.carcass_sites(fv).to_vec();
        }
        match self.base.get().carcass_sites_current() {
            Some(s) => s.to_vec(),
            None => {
                self.bail();
                Vec::new()
            }
        }
    }
}

/// Apply the parallel pass's writes, in body order: first every body's own body and side
/// entries, then every body's claims (so a claim on another body's record is never undone
/// by that body's own write-back). A body written in place ([`Own::over`]) is in the roster
/// already (the stage gathered the components first).
pub(crate) fn apply_all(fauna: &mut FaunaCore, writes: Vec<Writes>) {
    let mut claims = Vec::with_capacity(writes.len());
    for w in writes {
        debug_assert_eq!(fauna.animals[w.i].id, w.id);
        if let Some(me) = w.me {
            fauna.animals[w.i] = me;
        }
        w.side.apply(fauna, w.id);
        claims.push(w.claims);
    }
    for cs in claims {
        for c in cs {
            c(fauna);
        }
    }
}
