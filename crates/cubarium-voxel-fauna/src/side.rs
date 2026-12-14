//! **The bodies' side state as components** (ECS-S7a SIDE-COMPONENTS-1, ECS-S8b;
//! design/fauna-ecs-plan-2026-10-19.md §1, §3 saves).
//!
//! A body's per-body side state (its percept record, its walk state, its trapped clock, …)
//! used to be one id-keyed map per kind on the layer, each pruned of the dead by its own code
//! at its own time (or never). It is now, per kind, a slot of the body's [`Sides`] component
//! (on its entity, beside [`crate::ecs::Body`]). **The components are its home**, as they are
//! the bodies':
//!
//! - **[`Sides`], the component**, written in two places only: the controller stage's parallel
//!   pass, in place ([`crate::own::Own::over`] holds the deciding body's own `Sides`, as it
//!   holds its own `Body`); and a **lane** (`crate::live`, ECS-S8b), whose writes go through
//!   [`LiveSide`] (`cx.side`) and land on the components when the lane closes.
//! - **[`SideTable`], the frozen projection** (in [`crate::live::Roster`], beside the frozen
//!   rows): the id-keyed copy the other bodies' reads see (a pursuer reads its prey's vigil, a
//!   frozen decision reads its base), as the roster's rows are for the bodies. **Only the sync
//!   writes it** ([`SideMap`] has no public write): a lane's touched entries when the lane
//!   closes ([`Overlay::apply`]), a rules-pass decision's touched kinds after the pass
//!   ([`Sides::back`]), a load, and the barrier's prune.
//!
//! **A lane's side state** ([`LiveSide`]): one [`LiveKind`] per kind, which reads through to
//! the projection and keeps the lane's writes beside it (copy on first write), so a lane reads
//! what it wrote and the frozen projection is not touched while it runs. When the lane closes
//! its writes go, in one [`Overlay`], into the bodies' components (an entity's own `Sides`) and
//! the projection. A body with no entity yet (a pending spawn) keeps its entries in the
//! projection until the barrier spawns it with them; an id with none at all (a body gone
//! before it had one) is pruned at the barrier.
//!
//! **Despawn drops a body's side state at once.** The barrier ([`crate::ecs::settle`]) and the
//! structural sync ([`crate::ecs::reconcile`]) remove the projection's entries of every body
//! whose entity they despawn, and of every id written that has no entity at the barrier; the
//! component goes with the entity. So no per-kind death prune is left, and no kind can grow
//! over a run with the ids of the dead.
//!
//! **Saves** (schema 95): one record per body, in id order — its `Animal` and its saved kinds
//! ([`SavedSides`]) — instead of the roster plus id-keyed maps.
//!
//! **ECS-S7b** moved the remaining per-body maps by the recipe below (schema 96: home place
//! memory, brain rest bout, call records, Veilhound tactical memory and grooming contact join
//! the save record). Those kinds are written in lanes (serial stages and claims), not `side!`;
//! a frozen decision reads them through [`crate::own::Own::table`]. The route fields keyed by
//! pack id (`pack_paths`, `den_paths`, `pup_den_paths`) are not per body and stay on the layer.
//!
//! **The recipe**: add one row to [`side_table!`]'s call below — `field: ValueType` under
//! `saved` (carried by the save, a schema bump) or `session` (not saved) — and use it as
//! `cx.side.field` in a lane (the [`LiveKind`] API is the map's), `see.side.field()` in a
//! reader, `side!(o, field)` in a rule. Own's slots, the component, the lane's overlay, the
//! projection, the despawn prune, the save record and the agreement check come from the row.

use bevy_ecs::prelude::Component;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

/// **One kind's frozen projection** (module note): an id-keyed map, read-only outside the sync.
#[derive(Clone, Debug)]
pub struct SideMap<V> {
    map: FxHashMap<u64, V>,
}

impl<V> Default for SideMap<V> {
    fn default() -> Self {
        SideMap { map: FxHashMap::default() }
    }
}

impl<V> SideMap<V> {
    pub fn get(&self, id: &u64) -> Option<&V> {
        self.map.get(id)
    }

    pub fn contains_key(&self, id: &u64) -> bool {
        self.map.contains_key(id)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Every `(id, value)`, in no order (as the map's).
    pub fn iter(&self) -> impl Iterator<Item = (&u64, &V)> {
        self.map.iter()
    }

    pub fn keys(&self) -> impl Iterator<Item = &u64> {
        self.map.keys()
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.map.values()
    }

    /// The sync's write: `id`'s entry set to `v` (the component holds it, or will at the barrier).
    fn put_quiet(&mut self, id: u64, v: Option<V>) {
        match v {
            Some(v) => {
                self.map.insert(id, v);
            }
            None => {
                self.map.remove(&id);
            }
        }
    }

    /// The prune's removal.
    fn forget(&mut self, id: u64) {
        self.map.remove(&id);
    }
}

/// Equal entries.
impl<V: PartialEq> PartialEq for SideMap<V> {
    fn eq(&self, other: &Self) -> bool {
        self.map == other.map
    }
}

impl<V> std::ops::Index<&u64> for SideMap<V> {
    type Output = V;
    fn index(&self, id: &u64) -> &V {
        &self.map[id]
    }
}

/// **One kind as a reader sees it** ([`SideSeen`]): the frozen projection, or a lane's own state
/// (the projection with the lane's writes over it). `Copy`: a pair of borrows.
pub struct KindSeen<'a, V> {
    base: &'a SideMap<V>,
    over: Option<&'a FxHashMap<u64, Option<V>>>,
}

impl<V> Clone for KindSeen<'_, V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<V> Copy for KindSeen<'_, V> {}

impl<'a, V> KindSeen<'a, V> {
    pub fn get(&self, id: &u64) -> Option<&'a V> {
        if let Some(over) = self.over
            && let Some(v) = over.get(id)
        {
            return v.as_ref();
        }
        self.base.get(id)
    }

    pub fn contains_key(&self, id: &u64) -> bool {
        self.get(id).is_some()
    }

    /// Every `(id, value)`: the projection's untouched entries, in its order, then the lane's.
    pub fn iter(self) -> impl Iterator<Item = (&'a u64, &'a V)> + 'a {
        let over = self.over;
        let base = self.base.map.iter().filter(move |(id, _)| over.is_none_or(|o| !o.contains_key(*id)));
        let lane = over.into_iter().flat_map(|o| o.iter().filter_map(|(id, v)| v.as_ref().map(|v| (id, v))));
        base.chain(lane)
    }

    pub fn keys(self) -> impl Iterator<Item = &'a u64> + 'a {
        self.iter().map(|(id, _)| id)
    }

    pub fn values(self) -> impl Iterator<Item = &'a V> + 'a {
        self.iter().map(|(_, v)| v)
    }

    pub fn len(&self) -> usize {
        let Some(over) = self.over else { return self.base.len() };
        let mut n = self.base.len();
        for (id, v) in over {
            match (self.base.contains_key(id), v.is_some()) {
                (true, false) => n -= 1,
                (false, true) => n += 1,
                _ => {}
            }
        }
        n
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl<V> std::ops::Index<&u64> for KindSeen<'_, V> {
    type Output = V;
    fn index(&self, id: &u64) -> &V {
        self.get(id).expect("no side entry for this id")
    }
}

/// **One kind in a lane** (`cx.side.<kind>`, module note): the frozen projection's entries,
/// read through, and the lane's writes over them (`None`: removed; held in the lane's
/// [`Overlay`]). The map's API.
pub struct LiveKind<'a, V> {
    base: &'a SideMap<V>,
    over: &'a mut FxHashMap<u64, Option<V>>,
}

impl<'a, V: Clone> LiveKind<'a, V> {
    /// This kind as a reader sees it (the lane's writes included).
    pub fn seen(&self) -> KindSeen<'_, V> {
        KindSeen { base: self.base, over: Some(&*self.over) }
    }

    /// The same view, for a callee that holds the lane by value.
    fn reborrow(&mut self) -> LiveKind<'_, V> {
        LiveKind { base: self.base, over: &mut *self.over }
    }

    pub fn get(&self, id: &u64) -> Option<&V> {
        match self.over.get(id) {
            Some(v) => v.as_ref(),
            None => self.base.get(id),
        }
    }

    pub fn contains_key(&self, id: &u64) -> bool {
        self.get(id).is_some()
    }

    pub fn len(&self) -> usize {
        self.seen().len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen().is_empty()
    }

    /// Every `(id, value)` (as [`KindSeen::iter`]).
    pub fn iter(&self) -> impl Iterator<Item = (&u64, &V)> {
        self.seen().iter()
    }

    pub fn keys(&self) -> impl Iterator<Item = &u64> {
        self.seen().keys()
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.seen().values()
    }

    /// `id`'s slot in the lane, taken from the projection on first write.
    fn slot(&mut self, id: u64) -> &mut Option<V> {
        let base = self.base;
        self.over.entry(id).or_insert_with(|| base.get(&id).cloned())
    }

    pub fn get_mut(&mut self, id: &u64) -> Option<&mut V> {
        if !self.contains_key(id) {
            return None;
        }
        self.slot(*id).as_mut()
    }

    pub fn insert(&mut self, id: u64, v: V) -> Option<V> {
        self.slot(id).replace(v)
    }

    pub fn remove(&mut self, id: &u64) -> Option<V> {
        if !self.contains_key(id) {
            return None;
        }
        self.slot(*id).take()
    }

    pub fn entry(&mut self, id: u64) -> Entry<'_, V> {
        Entry { slot: self.slot(id) }
    }

    /// Every entry, to change, in no order (the projection's, then the lane's).
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&u64, &mut V)> {
        let ids: Vec<u64> = self.keys().copied().collect();
        for id in ids {
            self.slot(id);
        }
        self.over.iter_mut().filter_map(|(id, v)| v.as_mut().map(|v| (id, v)))
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&u64, &mut V) -> bool) {
        let ids: Vec<u64> = self.keys().copied().collect();
        for id in ids {
            let slot = self.slot(id);
            if let Some(v) = slot.as_mut()
                && !keep(&id, v)
            {
                *slot = None;
            }
        }
    }

    pub fn clear(&mut self) {
        let ids: Vec<u64> = self.keys().copied().collect();
        for id in ids {
            *self.slot(id) = None;
        }
    }
}

impl<V: Clone> std::ops::Index<&u64> for LiveKind<'_, V> {
    type Output = V;
    fn index(&self, id: &u64) -> &V {
        self.get(id).expect("no side entry for this id")
    }
}

/// [`LiveKind::entry`]'s entry: the lane's slot for the id.
pub struct Entry<'a, V> {
    slot: &'a mut Option<V>,
}

impl<'a, V> Entry<'a, V> {
    pub fn or_insert_with(self, make: impl FnOnce() -> V) -> &'a mut V {
        self.slot.get_or_insert_with(make)
    }

    pub fn or_insert(self, v: V) -> &'a mut V {
        self.slot.get_or_insert(v)
    }

    pub fn and_modify(self, f: impl FnOnce(&mut V)) -> Self {
        if let Some(v) = self.slot.as_mut() {
            f(v);
        }
        self
    }
}

impl<'a, V: Default> Entry<'a, V> {
    pub fn or_default(self) -> &'a mut V {
        self.slot.get_or_insert_with(V::default)
    }
}

/// Where a closing lane's writes land: each body's own [`Sides`] component, by id
/// ([`crate::ecs`]: the entity's, through the id index). `false` when the id has no entity.
pub(crate) trait SideHome {
    fn with(&mut self, id: u64, f: &mut dyn FnMut(&mut Sides)) -> bool;
}

/// The kinds a decision touched, or the sync's dirty kinds of one body: a bit per kind
/// ([`Ix`]).
pub(crate) type Kinds = u64;

macro_rules! side_table {
    (
        saved { $($sm:ident: $sv:ty),* $(,)? }
        // A missing lie-up key invokes the old wound rule. A present nil means up.
        saved_latch { lying_up: $latch:ty }
        session { $($m:ident: $v:ty),* $(,)? }
    ) => {
        side_table!(@table { $($sm: $sv,)* } { lying_up: $latch, $($m: $v,)* });
    };
    (@table { $($sm:ident: $sv:ty,)* } { $($m:ident: $v:ty,)* }) => {
        /// Each kind's bit in [`Kinds`].
        #[allow(non_camel_case_types, dead_code)]
        #[derive(Clone, Copy)]
        pub(crate) enum Ix { $($sm,)* $($m,)* }

        /// **The frozen projection** (module note): one [`SideMap`] per kind.
        #[derive(Clone, Debug, Default)]
        pub struct SideTable {
            $(pub(crate) $sm: SideMap<$sv>,)*
            $(pub(crate) $m: SideMap<$v>,)*
        }

        impl cubarium_voxel::memory::HeapBytes for SideTable {
            fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
                use cubarium_voxel::memory::child;
                $(crate::memory::map(r, &child(p, stringify!($sm)), &self.$sm.map);)*
                $(crate::memory::map(r, &child(p, stringify!($m)), &self.$m.map);)*
                self.owned_heaps(r, p);
            }
        }

        /// **A body's side state** (module note): one slot per kind, `None` where it has none.
        /// On every body entity ([`crate::ecs::AnimalId`] requires it).
        #[derive(Component, Clone, Debug, Default)]
        pub struct Sides {
            $(pub(crate) $sm: Option<$sv>,)*
            $(pub(crate) $m: Option<$v>,)*
        }

        /// **A body's saved side state**: the save record's second half, beside its `Animal`
        /// By field name (SAVE-FORMAT): a row added under `saved` reads an older save as none.
        #[derive(Clone, Debug, Default, Serialize, Deserialize)]
        pub(crate) struct SavedSides {
            #[serde(default, deserialize_with = "read_lying_up")]
            pub(crate) lying_up: Option<Option<On>>,
            $(pub(crate) $sm: Option<$sv>,)*
        }

        /// **A lane's side state** (module note): every kind's lane view (`cx.side.<kind>`),
        /// over the frozen projection, its writes in the lane's [`Overlay`].
        pub(crate) struct LiveSide<'a> {
            table: &'a SideTable,
            $(pub(crate) $sm: LiveKind<'a, $sv>,)*
            $(pub(crate) $m: LiveKind<'a, $v>,)*
        }

        /// **The side state as a reader sees it** ([`crate::live::See::side`]): the frozen
        /// projection, or a lane's own (the projection with its writes over it). Per kind,
        /// `see.side.<kind>()`.
        #[derive(Clone, Copy)]
        pub(crate) struct SideSeen<'a> {
            table: &'a SideTable,
            live: Option<&'a LiveSide<'a>>,
        }

        impl<'a> SideSeen<'a> {
            /// The frozen projection.
            pub(crate) fn frozen(table: &'a SideTable) -> SideSeen<'a> {
                SideSeen { table, live: None }
            }

            /// Body `id`'s saved kinds as the frozen projection has them (a save: [`SideTable::saved_of`]).
            pub(crate) fn saved_of(&self, id: u64) -> SavedSides {
                self.table().saved_of(id)
            }

            /// The frozen projection under this view (a frozen view's own: a pass's bail restore).
            pub(crate) fn table(&self) -> &'a SideTable {
                debug_assert!(self.live.is_none(), "a lane's view has writes beside its projection");
                self.table
            }
            $(#[allow(dead_code)]
            pub(crate) fn $sm(&self) -> KindSeen<'a, $sv> {
                KindSeen { base: &self.table.$sm, over: self.live.map(|l| &*l.$sm.over) }
            })*
            $(#[allow(dead_code)]
            pub(crate) fn $m(&self) -> KindSeen<'a, $v> {
                KindSeen { base: &self.table.$m, over: self.live.map(|l| &*l.$m.over) }
            })*
        }

        /// **A lane's side writes** (module note), per kind: `id → value` (`None` removed). The
        /// lane's opener holds it; [`LiveSide`] writes it; [`Overlay::apply`] puts it on the
        /// bodies when the lane closes.
        #[derive(Default)]
        pub(crate) struct Overlay {
            $($sm: FxHashMap<u64, Option<$sv>>,)*
            $($m: FxHashMap<u64, Option<$v>>,)*
        }

        impl<'a> LiveSide<'a> {
            /// A lane's side state over the projection `table`, its writes into `over`.
            pub(crate) fn over(table: &'a SideTable, over: &'a mut Overlay) -> LiveSide<'a> {
                LiveSide {
                    table,
                    $($sm: LiveKind { base: &table.$sm, over: &mut over.$sm },)*
                    $($m: LiveKind { base: &table.$m, over: &mut over.$m },)*
                }
            }

            /// The same lane's side state, for a callee that holds the lane by value.
            pub(crate) fn reborrow(&mut self) -> LiveSide<'_> {
                LiveSide {
                    table: self.table,
                    $($sm: self.$sm.reborrow(),)*
                    $($m: self.$m.reborrow(),)*
                }
            }

            /// As a reader sees it ([`SideSeen`]): the lane's writes over the projection.
            pub(crate) fn seen(&self) -> SideSeen<'_> {
                SideSeen { table: self.table, live: Some(self) }
            }

            /// **Every kind of body `id` taken out of the lane** (ASTRA-FIX-2 D2: a lift's
            /// retained state): its entries as one [`Sides`], each removed here.
            pub(crate) fn take_all(&mut self, id: u64) -> Sides {
                Sides {
                    $($sm: self.$sm.remove(&id),)*
                    $($m: self.$m.remove(&id),)*
                }
            }

            /// **`s` back as body `id`'s entries** (ASTRA-FIX-2 D2: a set-down's): every kind
            /// set to `s`'s slot (`None` removes).
            pub(crate) fn put_all(&mut self, id: u64, s: Sides) {
                $(match s.$sm { Some(v) => { self.$sm.insert(id, v); } None => { self.$sm.remove(&id); } })*
                $(match s.$m { Some(v) => { self.$m.insert(id, v); } None => { self.$m.remove(&id); } })*
            }
        }

        impl Overlay {
            /// Whether the lane wrote no side state.
            pub(crate) fn is_empty(&self) -> bool {
                true $(&& self.$sm.is_empty())* $(&& self.$m.is_empty())*
            }

            /// **The lane's writes onto the bodies** (module note): each into its body's
            /// component where it has an entity (`home`), and into the projection `table`. The
            /// ids with no entity (a pending spawn's, or none's) are pushed to `homeless`, for the
            /// barrier. The writes are distinct `(kind, id)`s, so their order is immaterial.
            pub(crate) fn apply(self, table: &mut SideTable, home: &mut dyn SideHome, homeless: &mut Vec<u64>) {
                $(for (id, v) in self.$sm {
                    if !home.with(id, &mut |s: &mut Sides| s.$sm = v.clone()) {
                        homeless.push(id);
                    }
                    table.$sm.put_quiet(id, v);
                })*
                $(for (id, v) in self.$m {
                    if !home.with(id, &mut |s: &mut Sides| s.$m = v.clone()) {
                        homeless.push(id);
                    }
                    table.$m.put_quiet(id, v);
                })*
            }
        }

        impl SideTable {
            /// Body `id`'s entries, as its component.
            pub(crate) fn sides_of(&self, id: u64) -> Sides {
                Sides {
                    $($sm: self.$sm.get(&id).cloned(),)*
                    $($m: self.$m.get(&id).cloned(),)*
                }
            }

            /// Body `id`'s saved entries.
            pub(crate) fn saved_of(&self, id: u64) -> SavedSides {
                SavedSides { lying_up: Some(self.lying_up.get(&id).copied()), $($sm: self.$sm.get(&id).cloned(),)* }
            }

            /// A loaded body's saved entries (a load builds its components from the projection).
            pub(crate) fn put_saved(&mut self, id: u64, s: SavedSides) {
                if let Some(on) = s.lying_up.flatten() { self.lying_up.map.insert(id, on); }
                $(if let Some(v) = s.$sm { self.$sm.map.insert(id, v); })*
            }

            /// Every id with an entry of any kind (with repeats).
            pub(crate) fn ids(&self) -> impl Iterator<Item = u64> + '_ {
                std::iter::empty()
                    $(.chain(self.$sm.map.keys().copied()))*
                    $(.chain(self.$m.map.keys().copied()))*
            }

            /// Every entry of `id` gone (the despawn prune).
            pub(crate) fn forget(&mut self, id: u64) {
                $(self.$sm.forget(id);)*
                $(self.$m.forget(id);)*
            }
        }

        impl Sides {
            /// `kinds` of this component set from the projection's entries for `id` (a bailed
            /// decision's restore: the projection is the components at the pass's start).
            pub(crate) fn refresh(&mut self, t: &SideTable, id: u64, kinds: Kinds) {
                $(if kinds & bit(Ix::$sm) != 0 { self.$sm = t.$sm.get(&id).cloned(); })*
                $(if kinds & bit(Ix::$m) != 0 { self.$m = t.$m.get(&id).cloned(); })*
            }

            /// `kinds` of this component copied into the projection's entries for `id` (the sync
            /// after the rules pass, [`crate::ecs::Bodies::sides_back`]).
            pub(crate) fn back(&self, t: &mut SideTable, id: u64, kinds: Kinds) {
                $(if kinds & bit(Ix::$sm) != 0 { t.$sm.put_quiet(id, self.$sm.clone()); })*
                $(if kinds & bit(Ix::$m) != 0 { t.$m.put_quiet(id, self.$m.clone()); })*
            }

            /// `kinds` of this staged record written in a lane for `id` (a live decision's writes,
            /// [`crate::own::Own::finish`]; the act's motion pass, applied in its serial pass).
            pub(crate) fn apply(self, l: &mut LiveSide<'_>, id: u64, kinds: Kinds) {
                $(if kinds & bit(Ix::$sm) != 0 {
                    match self.$sm { Some(v) => { l.$sm.insert(id, v); } None => { l.$sm.remove(&id); } }
                })*
                $(if kinds & bit(Ix::$m) != 0 {
                    match self.$m { Some(v) => { l.$m.insert(id, v); } None => { l.$m.remove(&id); } }
                })*
            }

            /// Whether this component holds the projection's entries for `id` (bitwise, through
            /// `Debug`: NaN-safe, and what the sync must keep is the value, not a numeric equality).
            pub(crate) fn agrees(&self, t: &SideTable, id: u64) -> bool {
                let same = |a: &dyn std::fmt::Debug, b: &dyn std::fmt::Debug| format!("{a:?}") == format!("{b:?}");
                true $(&& same(&self.$sm, &t.$sm.get(&id)))* $(&& same(&self.$m, &t.$m.get(&id)))*
            }
        }
    };
}

side_table! {
    saved {
        percepts: crate::Percept,
        rest_asks: crate::RestAsk,
        tree_checks: crate::treecheck::TreeChecks,
        place_memory: crate::places::Memory,
        brain_bouts: u64,
        heard: crate::calls::Heard,
        hounds: crate::Hound,
        groom_contacts: crate::groom::Contact,
        // LOAD-EQUAL: what a body is in the middle of (a walk, a wade, a flush, a lead, a
        // quest, a trip, a lie-up, …) is saved with it, so a loaded body carries on as the
        // body never saved does. Named fields: a save without one reads it as none.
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
        call_answer: u8,
        excursions: crate::roam::Excursion,
        mother_seen: crate::Track,
        route_flee: u64,
        check_walks: crate::treecheck::CheckWalk,
        nest_trips: crate::NestTrip,
        nest_flights: u64,
        forced_own: crate::side::On,
        kickers_seen: Vec<crate::Track>,
        flushes: crate::flush::Flush,
        host_quests: u64,
        pit_escape: u64,
        hatch_quests: crate::side::On,
        // BONDS stage 1: a body's bond table and its two-generation pedigree. By name; a save
        // without them reads none.
        bonds: crate::bonds::Bonds,
        kin: crate::kin::Kin,
        // BONDS-ODOUR: a Veilhound's pack odour ([`crate::odour::Odour`]). By name.
        odour: crate::odour::Odour,
        // BONDS-SECOND: a grown hound's abundance over the last `social.abundance_days`
        // ([`crate::bonded::track_abundance`]). By name; a save without it reads none.
        abundance: crate::SurplusWindow,
    }
    saved_latch { lying_up: crate::side::On }
    session {
        // Teacher labels, a cache only a brain's tail reads, a loaded brain's memory until
        // its controller takes it, and the hunters' route fields (rebuilt on demand).
        ls_teach: crate::intent::Teach,
        place_cache: crate::places::Cache,
        pack_hint: &'static str,
        brain_memory: crate::BrainMemory,
        hound_teach: crate::HoundTeach,
        hunt_paths: crate::PackPath,
        // JAW-CACHE: the flowers a hunter's ambush proved out of reach, under what the proof
        // holds on (`hunt::AmbushMemo`; a cache, proved again after a load).
        ambush_memo: crate::hunt::AmbushMemo,
        // PATROL-SPREAD: a hunter's route searches' answers from where it stands
        // (`hunt::RouteMemo`; a cache, searched again after a load).
        route_memo: crate::hunt::RouteMemo,
    }
}

/// **A saved kind that is only there or not** (a forced own step, a lying-up, a hatchling's
/// first quest). LOAD-EQUAL: written as `true`, because `Some(())` and `None` write the same
/// bytes (nil) and such a kind would load absent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct On;

/// Serde calls this only for a present key, including a saved nil (the hound was up).
fn read_lying_up<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<On>>, D::Error> {
    Option::<On>::deserialize(d).map(Some)
}

impl Serialize for On {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_bool(true)
    }
}

impl<'de> Deserialize<'de> for On {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<On, D::Error> {
        bool::deserialize(d).map(|_| On)
    }
}

impl SideTable {
    /// A loaded brain's memory (the decoder's, before the layer is made: `crate::snapshot`).
    pub(crate) fn load_brain_memory(&mut self, id: u64, m: crate::BrainMemory) {
        self.brain_memory.map.insert(id, m);
    }
}

/// The bit of kind `ix`.
pub(crate) const fn bit(ix: Ix) -> Kinds {
    1 << ix as u32
}

// Only these kinds own allocations. The macro above accounts every map's backing
// payload, including kinds whose values contain only inline state.
impl SideTable {
    fn owned_heaps(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::{HeapBytes as _, child};
        macro_rules! nested {
            ($($field:ident),*) => {$ (
                for value in self.$field.values() {
                    value.heap_bytes(r, &child(p, stringify!($field)));
                }
            )*};
        }
        nested!(
            tree_checks,
            heard,
            walk_shun,
            wading,
            rove,
            brain_memory,
            hunt_paths,
            bonds,
            ambush_memo,
            route_memo
        );
        for value in self.kickers_seen.values() {
            r.vec(&child(p, "kickers_seen"), value);
        }
    }
}
impl cubarium_voxel::memory::HeapBytes for Sides {
    fn heap_bytes(&self, r: &mut cubarium_voxel::memory::Report, p: &str) {
        use cubarium_voxel::memory::child;
        macro_rules! nested {
            ($($field:ident),*) => {$ (
                self.$field.heap_bytes(r, &child(p, stringify!($field)));
            )*};
        }
        nested!(
            tree_checks,
            heard,
            walk_shun,
            wading,
            rove,
            brain_memory,
            hunt_paths,
            bonds,
            ambush_memo,
            route_memo
        );
        if let Some(value) = &self.kickers_seen {
            r.vec(&child(p, "kickers_seen"), value);
        }
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;
    use cubarium_voxel::memory::{HeapBytes, Report};

    #[test]
    fn projection_and_component_buffers_are_separate_allocations() {
        let mut values = Vec::with_capacity(11);
        values.push((3u64, 5u64));
        let component = Sides {
            walk_shun: Some(values),
            ..Sides::default()
        };
        let mut projection = SideTable::default();
        projection
            .walk_shun
            .map
            .insert(7, component.walk_shun.clone().unwrap());
        let bytes = (component.walk_shun.as_ref().unwrap().capacity()
            + projection.walk_shun.map[&7].capacity())
            * std::mem::size_of::<(u64, u64)>();
        let mut report = Report::default();
        component.heap_bytes(&mut report, "side");
        projection.heap_bytes(&mut report, "side");
        assert_eq!(report.rows["side.walk_shun"].allocated, bytes);
        assert_eq!(
            report.rows["side.walk_shun"].used,
            2 * std::mem::size_of::<(u64, u64)>()
        );
    }
}
