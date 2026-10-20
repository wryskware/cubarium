//! **The bodies' side state as components** (ECS-S7a SIDE-COMPONENTS-1;
//! design/fauna-ecs-plan-2026-10-19.md §1, §3 saves).
//!
//! A body's per-body side state (its percept record, its walk state, its trapped clock, …)
//! used to be one id-keyed map per kind on the layer, each pruned of the dead by its own code
//! at its own time (or never). It is now, per kind, a slot of the body's [`Sides`] component
//! (on its entity, beside [`crate::ecs::Body`]), with the same two homes as the bodies:
//!
//! - **[`Sides`], the component**: the store the controller stage's parallel pass writes in
//!   place. [`crate::own::Own::over`] holds the deciding body's own `Sides` (no copy-on-write
//!   slots), as it holds its own `Body`.
//! - **[`SideTable`], the side roster** (`FaunaCore::side`): the id-keyed frozen copy that the
//!   serial lanes (`crate::live`, ECS-S8a: they still write side state here), the other bodies'
//!   reads (a pursuer reads its prey's vigil) and a frozen decision's base read, as the roster
//!   (`animals`) is for the bodies. Every write to it marks the entry dirty ([`SideMap`]).
//!
//! **The sync** (`crate::ecs`): before the rules pass and at the barrier the dirty entries are
//! copied into their bodies' components (per kind, in id order); after the pass each decision's
//! touched kinds are copied back into the table, in id order, before the claims (the old
//! `apply_all` order). At the end of a tick the two are equal ([`crate::Fauna::sides_agree`]).
//!
//! **Despawn drops a body's side state at once.** The barrier ([`crate::ecs::settle`]) and the
//! structural sync ([`crate::ecs::reconcile`]) remove the table entries of every body whose
//! entity they despawn, and of every id written that has no entity at the barrier (a body that
//! died before it had one, or none at all); the component goes with the entity. So no per-kind
//! death prune is left, and no kind can grow over a run with the ids of the dead.
//!
//! **Saves** (schema 95): one record per body, in id order — its `Animal` and its saved kinds
//! ([`SavedSides`]) — instead of the roster plus id-keyed maps.
//!
//! **ECS-S7b** moved the remaining per-body maps by the recipe below (schema 96: home place
//! memory, brain rest bout, call records, Veilhound tactical memory and grooming contact join
//! the save record). Those kinds are written through the table (serial stages and claims), not
//! `side!`; a frozen decision reads them through [`crate::own::Own::table`]. The route fields
//! keyed by pack id (`pack_paths`, `den_paths`, `pup_den_paths`) are not per body and stay on
//! the layer.
//!
//! **The recipe** (S7b moved the remaining maps by it): add one row to [`side_table!`]'s call
//! below — `field: ValueType` under `saved` (carried by the save, a schema bump) or
//! `session` (not saved) — delete the map's field on `FaunaCore` and its `new()` line, rewrite
//! its uses `fauna.field` → `fauna.side.field` (the [`SideMap`] API is the map's), and delete its
//! death prune. Own's slots, the component, the sync, the despawn prune, the save record and the
//! agreement check come from the row.

use bevy_ecs::prelude::Component;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

/// **One kind's side roster**: an id-keyed map with the `FxHashMap` calls the stages used, and
/// the ids written since the last sync (`dirty`), which the sync copies into the components.
/// Every call that can change an entry marks it; reads mark nothing.
#[derive(Clone, Debug)]
pub struct SideMap<V> {
    map: FxHashMap<u64, V>,
    dirty: Vec<u64>,
}

impl<V> Default for SideMap<V> {
    fn default() -> Self {
        SideMap { map: FxHashMap::default(), dirty: Vec::new() }
    }
}

impl<V> SideMap<V> {
    fn mark(&mut self, id: u64) {
        self.dirty.push(id);
        // A table no sync drains (a bare core) stays bounded by its entries.
        if self.dirty.len() > 64 + 4 * self.map.len() {
            self.dirty.sort_unstable();
            self.dirty.dedup();
        }
    }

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

    /// Every `(id, value)` to change, in no order (as the map's); marks every entry.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&u64, &mut V)> {
        let ids: Vec<u64> = self.map.keys().copied().collect();
        for id in ids {
            self.mark(id);
        }
        self.map.iter_mut()
    }

    pub fn get_mut(&mut self, id: &u64) -> Option<&mut V> {
        if self.map.contains_key(id) {
            self.mark(*id);
        }
        self.map.get_mut(id)
    }

    pub fn insert(&mut self, id: u64, v: V) -> Option<V> {
        self.mark(id);
        self.map.insert(id, v)
    }

    pub fn remove(&mut self, id: &u64) -> Option<V> {
        let out = self.map.remove(id);
        if out.is_some() {
            self.mark(*id);
        }
        out
    }

    pub fn entry(&mut self, id: u64) -> Entry<'_, V> {
        self.mark(id);
        Entry { map: &mut self.map, id }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&u64, &mut V) -> bool) {
        let mut gone = Vec::new();
        self.map.retain(|id, v| {
            // A kept entry may have been changed by `keep`.
            gone.push(*id);
            keep(id, v)
        });
        for id in gone {
            self.mark(id);
        }
    }

    pub fn clear(&mut self) {
        let ids: Vec<u64> = self.map.keys().copied().collect();
        self.map.clear();
        for id in ids {
            self.mark(id);
        }
    }

    /// The sync's write: `id`'s entry set to `v` without marking it (the component holds it).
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

    /// The prune's removal (no mark: the body has no component to sync).
    fn forget(&mut self, id: u64) {
        self.map.remove(&id);
    }
}

/// Equal entries (whatever is dirty).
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

/// [`SideMap::entry`]'s entry (the id is marked when it is made).
pub struct Entry<'a, V> {
    map: &'a mut FxHashMap<u64, V>,
    id: u64,
}

impl<'a, V> Entry<'a, V> {
    pub fn or_insert_with(self, make: impl FnOnce() -> V) -> &'a mut V {
        self.map.entry(self.id).or_insert_with(make)
    }

    pub fn or_insert(self, v: V) -> &'a mut V {
        self.map.entry(self.id).or_insert(v)
    }

    pub fn and_modify(self, f: impl FnOnce(&mut V)) -> Self {
        if let Some(v) = self.map.get_mut(&self.id) {
            f(v);
        }
        self
    }
}

impl<'a, V: Default> Entry<'a, V> {
    pub fn or_default(self) -> &'a mut V {
        self.map.entry(self.id).or_default()
    }
}

/// The kinds a decision touched, or the sync's dirty kinds of one body: a bit per kind
/// ([`Ix`]).
pub(crate) type Kinds = u64;

macro_rules! side_table {
    (
        saved { $($sm:ident: $sv:ty),* $(,)? }
        session { $($m:ident: $v:ty),* $(,)? }
    ) => {
        /// Each kind's bit in [`Kinds`].
        #[allow(non_camel_case_types, dead_code)]
        #[derive(Clone, Copy)]
        pub(crate) enum Ix { $($sm,)* $($m,)* }

        /// **The side roster** (module note): one [`SideMap`] per kind.
        #[derive(Clone, Debug, Default)]
        pub struct SideTable {
            $(pub(crate) $sm: SideMap<$sv>,)*
            $(pub(crate) $m: SideMap<$v>,)*
        }

        /// **A body's side state** (module note): one slot per kind, `None` where it has none.
        /// On every body entity ([`crate::ecs::AnimalId`] requires it).
        #[derive(Component, Clone, Debug, Default)]
        pub struct Sides {
            $(pub(crate) $sm: Option<$sv>,)*
            $(pub(crate) $m: Option<$v>,)*
        }

        /// **A body's saved side state**: the save record's second half, beside its `Animal`
        /// (schema 95). Positional: a row added under `saved` is a schema bump.
        #[derive(Clone, Debug, Default, Serialize, Deserialize)]
        pub(crate) struct SavedSides {
            $(pub(crate) $sm: Option<$sv>,)*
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
                SavedSides { $($sm: self.$sm.get(&id).cloned(),)* }
            }

            /// A loaded body's saved entries (no mark: a load builds its components from the table).
            pub(crate) fn put_saved(&mut self, id: u64, s: SavedSides) {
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

            /// **The dirty entries since the last call**, drained: `(id, kinds)` in id order.
            pub(crate) fn take_dirty(&mut self) -> Vec<(u64, Kinds)> {
                let mut all: Vec<(u64, Kinds)> = Vec::new();
                $(all.extend(self.$sm.dirty.drain(..).map(|id| (id, bit(Ix::$sm))));)*
                $(all.extend(self.$m.dirty.drain(..).map(|id| (id, bit(Ix::$m))));)*
                all.sort_unstable_by_key(|&(id, _)| id);
                let mut out: Vec<(u64, Kinds)> = Vec::new();
                for (id, k) in all {
                    match out.last_mut() {
                        Some((last, ks)) if *last == id => *ks |= k,
                        _ => out.push((id, k)),
                    }
                }
                out
            }

            /// Mark `kinds` of `id` dirty again (a sync that could not place them yet).
            pub(crate) fn remark(&mut self, id: u64, kinds: Kinds) {
                $(if kinds & bit(Ix::$sm) != 0 { self.$sm.dirty.push(id); })*
                $(if kinds & bit(Ix::$m) != 0 { self.$m.dirty.push(id); })*
            }
        }

        impl Sides {
            /// `kinds` of this component set from the table's entries for `id` (the sync's scatter,
            /// and a bailed decision's restore).
            pub(crate) fn refresh(&mut self, t: &SideTable, id: u64, kinds: Kinds) {
                $(if kinds & bit(Ix::$sm) != 0 { self.$sm = t.$sm.get(&id).cloned(); })*
                $(if kinds & bit(Ix::$m) != 0 { self.$m = t.$m.get(&id).cloned(); })*
            }

            /// `kinds` of this component copied into the table's entries for `id`, unmarked (the
            /// sync's copy back after the rules pass).
            pub(crate) fn back(&self, t: &mut SideTable, id: u64, kinds: Kinds) {
                $(if kinds & bit(Ix::$sm) != 0 { t.$sm.put_quiet(id, self.$sm.clone()); })*
                $(if kinds & bit(Ix::$m) != 0 { t.$m.put_quiet(id, self.$m.clone()); })*
            }

            /// `kinds` of this staged record applied to the table's entries for `id`, marked (a live
            /// decision's writes, [`crate::own::Own::finish`]).
            pub(crate) fn apply(self, t: &mut SideTable, id: u64, kinds: Kinds) {
                $(if kinds & bit(Ix::$sm) != 0 {
                    match self.$sm { Some(v) => { t.$sm.insert(id, v); } None => { t.$sm.remove(&id); } }
                })*
                $(if kinds & bit(Ix::$m) != 0 {
                    match self.$m { Some(v) => { t.$m.insert(id, v); } None => { t.$m.remove(&id); } }
                })*
            }

            /// Whether this component holds the table's entries for `id` (bitwise, through `Debug`:
            /// NaN-safe, and what the sync must keep is the value, not a numeric equality).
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
    }
    session {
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
        excursions: crate::roam::Excursion,
        mother_seen: crate::Track,
        route_flee: u64,
        check_walks: crate::treecheck::CheckWalk,
        nest_trips: crate::NestTrip,
        place_cache: crate::places::Cache,
        pack_hint: &'static str,
        brain_memory: crate::BrainMemory,
        forced_own: (),
        lying_up: (),
        hound_teach: crate::HoundTeach,
        kickers_seen: Vec<crate::Track>,
        flushes: crate::flush::Flush,
        host_quests: u64,
        hunt_paths: crate::PackPath,
    }
}

/// The bit of kind `ix`.
pub(crate) const fn bit(ix: Ix) -> Kinds {
    1 << ix as u32
}
