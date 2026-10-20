//! **The animals' home in the ECS** (ECS-S1b; `design/fauna-ecs-plan-2026-10-19.md` §1, §2).
//!
//! [`Fauna`] owns a bevy [`EcsWorld`]. In it:
//! - [`FaunaCore`], a resource: today's animal layer (config, clock, ledger, tallies, caches,
//!   packs) and its `animals`, the **roster** — the id-ordered frozen copy of the bodies that
//!   the parallel passes and every outside reader read ([`crate::FaunaView`]);
//! - one entity per body: [`AnimalId`], [`Body`] (today's whole `Animal`) and [`Listed`];
//! - [`IdIndex`] (the bodies' entities in id order), [`Pending`] (this tick's new bodies) and
//!   [`RosterSync`] (which side is ahead).
//!
//! **The components are the bodies' home in a tick** (ECS-S8a). A parallel pass writes them in
//! place ([`Bodies::each_body`], [`Bodies::each_lent`]); a serial apply writes them in a
//! **lane** ([`Bodies::lane`], `crate::live`), which also adds the pending spawns and unlists
//! the bodies that leave. No stage writes the roster: it is gathered from the components at
//! the tick's **frozen points** ([`Bodies::to_frozen`]: after the terrain and the dens, at the
//! end of `begin`, after the controller stage, before the births, at the end of the tick), and
//! the barrier ([`settle`]) spawns and despawns entities to match it, leaving both sides equal
//! ([`RosterSync::Fresh`]). A `&mut Fauna` between ticks (tests, `Sim::fauna_mut`, god tools)
//! writes the roster and marks it ahead ([`Bodies::to_roster`]), so the next stage scatters it
//! into the components ([`Bodies::to_components`]).
//!
//! **Determinism** (§1): a parallel pass ([`Bodies::each_body`]) writes only the body it
//! iterates and reads only frozen data; what it produces for others comes back sorted by
//! `(body id, sequence)` for a serial apply, so one thread and N threads fold the same
//! numbers in the same order. `Entity` never leaves this crate: it is never saved, sorted
//! on or hashed into a draw. Ids stay the identity everywhere.
//!
//! **Structural changes only at the barrier.** Spawn and despawn need the whole world, and
//! inside the Sim's bio leg any sync point would stall the water overlap. So a body that
//! leaves the roster mid-tick (a death, a kill, the terrain) is a **pending despawn**: it
//! keeps its entity, marked [`Listed`]`(false)` by the next scatter, until the barrier
//! despawns it. A row added mid-tick (a newborn, a hatchling, an emerged adult, a colony
//! bud) is a **pending spawn**: it has no entity, so the component-mode stages after the
//! births pass it by, until the barrier spawns it. Ids only rise, so the pending spawns are
//! exactly the roster's tail past [`IdIndex`]'s last id ([`Bodies::pending_from`]), and the
//! barrier appends them to the index.

use bevy_ecs::prelude::{Component, Entity, Mut, Resource};
use bevy_ecs::system::{Query, Res, ResMut, SystemParam, SystemState};
pub use bevy_ecs::world::World as EcsWorld;

use cubarium_voxel::World;
use cubarium_voxel_flora::Flora;

use crate::live::{Comps, Cx};
use crate::side::{Kinds, Sides};
use crate::{Animal, Fauna, FaunaCore, FaunaTick, Senses};

/// A body's identity: its animal id, the key of saves, taps, claims and every keyed draw.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[require(Brain, Sides)]
pub struct AnimalId(pub u64);

/// A body: today's whole `Animal`, one component for the move (§1: splitting it would change
/// every signature that takes `&Animal`, for scheduler concurrency only).
#[derive(Component, Clone, Copy, Debug)]
pub struct Body(pub Animal);

/// Whether this body is in the layer. `false` for a body a lane removed (the terrain, a death)
/// or set aside (an anchored colony body) since the barrier: its entity waits for the barrier,
/// and the passes and lanes skip it.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed(pub bool);

/// **The bodies' entities in id order**: `(animal id, entity)`, sorted by id, one per entity.
/// The deterministic order (bevy's table order is insertion order with swap-remove), the
/// id-ordered gathers and scatters, and lookup by id for serial systems. Maintained only at
/// the barrier ([`reconcile`], [`settle`]): births append, because ids only rise.
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct IdIndex(Vec<(u64, Entity)>);

impl IdIndex {
    /// Every `(id, entity)`, in id order.
    pub fn entries(&self) -> &[(u64, Entity)] {
        &self.0
    }

    /// The entity of body `id`.
    pub fn get(&self, id: u64) -> Option<Entity> {
        self.0.binary_search_by_key(&id, |&(k, _)| k).ok().map(|k| self.0[k].1)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// **The pending spawns** (ECS-S8a): the bodies a lane added this tick (a newborn, a
/// hatchling, an emerged adult, a colony bud), id order, every id above [`IdIndex`]'s. They
/// have no entity until the barrier ([`settle`]) spawns them; until then a lane sees them at
/// the tail of its bodies (`crate::live`) and a frozen point gathers them at the roster's tail.
#[derive(Resource, Clone, Debug, Default)]
pub struct Pending(pub(crate) Vec<Animal>);

/// **Which copy of the bodies is current** (§2, sync modes).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RosterSync {
    /// The roster and the components hold the same bodies (after the barrier, or a frozen
    /// point).
    #[default]
    Fresh,
    /// A `&mut Fauna` (a tool, a test) may have written the roster since the last sync: the
    /// next stage scatters first. No tick stage makes it (ECS-S8a: the stages write the
    /// components, in passes and in lanes).
    RosterAhead,
    /// A pass or a lane wrote the components: the next frozen point (or the barrier)
    /// gathers first.
    ComponentsAhead,
}

/// **The body query and its bookkeeping**: the part of a component-mode stage's declared
/// read/write set that is the bodies. Ported stages take `(&mut FaunaCore, &mut Bodies)`.
#[derive(SystemParam)]
pub struct Bodies<'w, 's> {
    /// ECS-S7a: each body's side state ([`Sides`]) beside it, for the rules pass.
    query: Query<'w, 's, (&'static AnimalId, &'static mut Body, &'static mut Listed, &'static mut Sides)>,
    index: Res<'w, IdIndex>,
    sync: ResMut<'w, RosterSync>,
    /// ECS-S8a: this tick's pending spawns ([`Pending`]).
    pending: ResMut<'w, Pending>,
    /// ECS-S3: the minds ([`Brain`]), beside the bodies (disjoint components).
    brains: Query<'w, 's, (&'static AnimalId, &'static mut Brain)>,
}

/// One body's output of a parallel pass ([`Bodies::each_body`]): pushed in order, tagged with
/// the body's id and a sequence number, so the serial apply reads them by `(id, sequence)`.
pub(crate) struct Emit<'a, T> {
    id: u64,
    seq: u32,
    out: &'a mut Vec<(u64, u32, T)>,
}

impl<T> Emit<'_, T> {
    /// Hand `t` to the serial apply, after this body's earlier outputs.
    pub(crate) fn push(&mut self, t: T) {
        self.out.push((self.id, self.seq, t));
        self.seq += 1;
    }
}

impl Bodies<'_, '_> {
    /// Which side is current.
    pub fn sync(&self) -> RosterSync {
        *self.sync
    }

    /// **The first id of the pending spawns**: one past the last id with an entity. Every
    /// roster row from this id on was added since the last barrier and has no entity until
    /// the next ([`settle`]); every row below it has one (the drivers reconcile before a
    /// tick). Ids only rise, so this splits the roster in two.
    pub(crate) fn pending_from(&self) -> u64 {
        self.index.0.last().map_or(0, |&(id, _)| id + 1)
    }

    /// **The roster handed to an out-of-tick writer** (a `&mut Fauna`: a tool, a test): the
    /// components gathered if they are ahead, and the roster marked ahead. No tick stage
    /// calls it (ECS-S8a: the stages write the components, in passes and in lanes).
    pub(crate) fn to_roster(&mut self, core: &mut FaunaCore) {
        if *self.sync == RosterSync::ComponentsAhead || !self.pending.0.is_empty() {
            cubarium_voxel::voxel_phase!(FaunaSync, { self.gather(core) });
        }
        *self.sync = RosterSync::RosterAhead;
    }

    /// **The components current**: the roster scattered into them if a `&mut Fauna` wrote it
    /// since the last sync (a tool's or a test's edit; never inside a tick), after which the
    /// two are equal. A pass or a lane then writes the components.
    pub(crate) fn to_components(&mut self, core: &FaunaCore) {
        if *self.sync == RosterSync::RosterAhead {
            cubarium_voxel::voxel_phase!(FaunaSync, { self.scatter(core) });
            *self.sync = RosterSync::Fresh;
        }
    }

    /// **A lane** (ECS-S8a, `crate::live`): `f` on the core and the bodies as components — the
    /// listed bodies in id order, then the pending spawns — for a serial apply that writes
    /// bodies one after another in id order. The roster is lent to the lane while it runs (a
    /// read of it through the core is stale: `crate::live`'s module note). The components are
    /// ahead after a lane that may have written a body.
    pub(crate) fn lane<R>(&mut self, core: &mut FaunaCore, f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        self.to_components(core);
        let aside: Vec<u64> = core.anchored_aside.iter().map(|a| a.id).collect();
        core.lend_roster(true);
        let (out, wrote) = {
            let items = self.query.iter_mut().map(|(id, body, listed, _)| (id.0, body, listed));
            let mut store = Comps::new(items, &mut self.pending.0, &aside);
            let out = f(&mut Cx::new(core, &mut store));
            (out, store.wrote)
        };
        core.lend_roster(false);
        if wrote {
            *self.sync = RosterSync::ComponentsAhead;
        }
        out
    }

    /// **Read the roster as the frozen view** (ECS-S6): for a stage that reads the bodies only
    /// from the roster and writes none of them (the cue field, the occupancy windows, the
    /// remote senses). Gathers the components if they are ahead, after which the two sides are
    /// equal ([`RosterSync::Fresh`]); otherwise the roster is already current and the state is
    /// left as it is. Unlike [`Self::to_roster`] it does not mark the roster ahead, so the
    /// next component-mode stage needs no scatter for it.
    pub(crate) fn to_frozen(&mut self, core: &mut FaunaCore) {
        if *self.sync == RosterSync::ComponentsAhead {
            cubarium_voxel::voxel_phase!(FaunaSync, { self.gather(core) });
            *self.sync = RosterSync::Fresh;
        }
    }

    /// **The roster rebuilt from the components** (ECS-S8a: the components are the bodies'
    /// home): every listed body's component in [`IdIndex`] order, then the pending spawns.
    /// An unlisted body (removed or set aside since the barrier) has no row.
    fn gather(&self, core: &mut FaunaCore) {
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::FaunaGathers, 1);
        let rows = core.animals.sync_rows();
        rows.clear();
        for &(_, e) in &self.index.0 {
            if let Ok((_, body, listed, _)) = self.query.get(e)
                && listed.0
            {
                rows.push(body.0);
            }
        }
        rows.extend_from_slice(&self.pending.0);
    }

    /// The roster rows into the components, in id order: each entity whose id has a row takes
    /// it and is listed; one whose id has none is unlisted (a pending despawn). The rows past
    /// the last entity's id are the pending spawns ([`Bodies::pending_from`]): they stay rows
    /// until the barrier. A row without an entity below that id cannot happen (the drivers
    /// reconcile before a tick, and ids only rise).
    fn scatter(&mut self, core: &FaunaCore) {
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::FaunaScatters, 1);
        let rows = &core.animals;
        let mut r = 0;
        let mut orphans = 0;
        for &(id, e) in &self.index.0 {
            while r < rows.len() && rows[r].id < id {
                orphans += 1;
                r += 1;
            }
            let Ok((_, mut body, mut listed, _)) = self.query.get_mut(e) else {
                continue;
            };
            if r < rows.len() && rows[r].id == id {
                body.0 = rows[r];
                if !listed.0 {
                    listed.0 = true;
                }
                r += 1;
            } else if listed.0 {
                listed.0 = false;
            }
        }
        debug_assert_eq!(orphans, 0, "a roster row without an entity below the pending spawns at a scatter: rows get entities at the barrier, and the drivers reconcile before a tick");
        debug_assert!(rows[r..].iter().all(|a| a.id >= self.pending_from()), "the pending spawns are the roster's tail");
    }

    /// **The component-mode pass** (determinism rules 1, 2 and 5): `each` runs once per listed
    /// body, on that body alone, reading only what it captured (frozen data: `&FaunaCore`, the
    /// roster in it, the config). On the compute pool with `threads > 1` (`par_iter_mut`, which
    /// needs the pool initialised and splits over the pool's own size, not `threads`), else
    /// serially (`iter_mut`). What it [`Emit::push`]es comes back sorted by
    /// `(body id, sequence)` whichever thread made it, for the caller's serial apply.
    pub(crate) fn each_body<T, F>(&mut self, threads: usize, each: F) -> Vec<(u64, T)>
    where
        T: Send,
        F: Fn(&mut Animal, &mut Emit<'_, T>) + Send + Sync,
    {
        debug_assert_ne!(*self.sync, RosterSync::RosterAhead, "a component-mode pass over components behind the roster");
        *self.sync = RosterSync::ComponentsAhead;
        let mut out: Vec<(u64, u32, T)> = Vec::new();
        #[cfg(feature = "parallel")]
        let serial = threads <= 1;
        #[cfg(not(feature = "parallel"))]
        let serial = {
            let _ = threads;
            true
        };
        if serial {
            for (id, mut body, listed, _) in self.query.iter_mut() {
                if listed.0 {
                    each(&mut body.0, &mut Emit { id: id.0, seq: 0, out: &mut out });
                }
            }
        } else {
            #[cfg(feature = "parallel")]
            {
                bevy_tasks::ComputeTaskPool::get_or_init(|| {
                    bevy_tasks::TaskPoolBuilder::new().num_threads(threads).build()
                });
                let parts: bevy_utils::Parallel<Vec<(u64, u32, T)>> = bevy_utils::Parallel::default();
                let each = &each;
                let parts_ref = &parts;
                self.query.par_iter_mut().for_each(move |(id, mut body, listed, _)| {
                    if listed.0 {
                        parts_ref.scope(|local| each(&mut body.0, &mut Emit { id: id.0, seq: 0, out: local }));
                    }
                });
                let mut parts = parts;
                parts.drain_into(&mut out);
            }
        }
        out.sort_unstable_by_key(|&(id, seq, _)| (id, seq));
        out.into_iter().map(|(id, _, t)| (id, t)).collect()
    }
}

/// **A body's mind** (ECS-S3; plan §3): its controller, on the body's own entity. Every body
/// entity has one (`AnimalId` requires it); a body without a controller holds `None`.
///
/// **Two homes, like the bodies'.** At rest the minds live in
/// `FaunaCore::controllers` ([`crate::FounderControllers`]): births install a newborn's there,
/// deaths and edits take them, the colony stage drives its own there, saves read their
/// memories there in id order. The controller stage moves the due bodies' minds into their
/// `Brain` for its parallel pass ([`Bodies::minds_in`], [`Bodies::each_mind`]) and back after
/// ([`Bodies::minds_out`]), in id order both ways: moves of boxes, not copies of minds.
/// The lanes leave them here (ECS-S8a).
#[derive(Component, Default)]
pub struct Brain(pub(crate) Option<Box<dyn crate::Controller>>);

/// The minds [`Bodies::minds_in`] moved into their bodies, for [`Bodies::minds_out`] to bring
/// back: `(id, entity)` in id order.
#[must_use = "the minds go back with Bodies::minds_out"]
pub(crate) struct MindsLent(Vec<(u64, Entity)>);

/// ECS-S3: the controller stage's parallel passes over a given set of bodies, and the minds'
/// moves.
impl Bodies<'_, '_> {
    /// **The minds into their bodies** (plan §3): the controllers of `ids` (id order, distinct)
    /// move out of `core.controllers` into their bodies' [`Brain`]s, in id order; one whose body
    /// has no entity (none mid-tick) stays in the table. Pair with [`Bodies::minds_out`].
    pub(crate) fn minds_in(&mut self, core: &mut FaunaCore, ids: &[u64]) -> MindsLent {
        cubarium_voxel::voxel_phase!(FaunaSync, {
            let lent = core.controllers.lend(ids);
            let mut moved = Vec::with_capacity(lent.len());
            let mut left = Vec::new();
            for (id, mind) in lent {
                let at = self.index.get(id);
                match at.map(|e| (e, self.brains.get_mut(e))) {
                    Some((e, Ok((_, mut brain)))) => {
                        debug_assert!(brain.0.is_none(), "a mind already on body {id}'s entity");
                        brain.0 = Some(mind);
                        moved.push((id, e));
                    }
                    _ => left.push((id, mind)),
                }
            }
            core.controllers.merge_back(left);
            MindsLent(moved)
        })
    }

    /// **The minds back into the table** ([`Bodies::minds_in`]'s pair), in id order. A mind
    /// installed in the table meanwhile for the same body wins (none is: nothing runs between
    /// the two but the stage's pass), and the one in its `Brain` is dropped.
    pub(crate) fn minds_out(&mut self, core: &mut FaunaCore, moved: MindsLent) {
        cubarium_voxel::voxel_phase!(FaunaSync, {
            let mut back = Vec::with_capacity(moved.0.len());
            for (id, e) in moved.0 {
                if let Ok((_, mut brain)) = self.brains.get_mut(e)
                    && let Some(mind) = brain.0.take()
                {
                    back.push((id, mind));
                }
            }
            core.controllers.merge_back(back);
        })
    }

    /// **The observe pass** (plan §2 row 5): `each` once for each body of `ids` (id order,
    /// distinct) that has an entity, with its mind's slot in its [`Brain`]; it reads only what
    /// it captured (frozen data). On the compute pool with `threads > 1`
    /// (`par_iter_many_unique_mut`, [`JOB_BATCHING`]), else serially in id order. What it
    /// pushes comes back sorted by `(body id, sequence)`, as [`Bodies::each_body`]'s does.
    pub(crate) fn each_mind<T, F>(&mut self, threads: usize, ids: &[u64], each: F) -> Vec<(u64, T)>
    where
        T: Send,
        F: Fn(u64, &mut Option<Box<dyn crate::Controller>>, &mut Emit<'_, T>) + Send + Sync,
    {
        let mut out: Vec<(u64, u32, T)> = Vec::new();
        if Self::serial(threads, ids.len()) {
            for &id in ids {
                if let Some(e) = self.index.get(id)
                    && let Ok((_, mut brain)) = self.brains.get_mut(e)
                {
                    each(id, &mut brain.0, &mut Emit { id, seq: 0, out: &mut out });
                }
            }
        } else {
            #[cfg(feature = "parallel")]
            {
                let entities = self.entities_of(ids);
                Self::init_pool(threads);
                let parts: bevy_utils::Parallel<Vec<(u64, u32, T)>> = bevy_utils::Parallel::default();
                let each = &each;
                let parts_ref = &parts;
                self.brains
                    .par_iter_many_unique_mut(entities)
                    .batching_strategy(JOB_BATCHING)
                    .for_each(move |(id, mut brain)| {
                        parts_ref.scope(|local| each(id.0, &mut brain.0, &mut Emit { id: id.0, seq: 0, out: local }));
                    });
                let mut parts = parts;
                parts.drain_into(&mut out);
            }
        }
        out.sort_unstable_by_key(|&(id, seq, _)| (id, seq));
        out.into_iter().map(|(id, _, t)| (id, t)).collect()
    }

    /// **A component-mode pass over some bodies** (the rules, plan §2 row 6): `each` once for
    /// each listed body of `ids` (id order, distinct), handed the frozen core (whose roster is
    /// the frozen copy of every body), its id and its own `Body` component to write in place.
    /// Same determinism as [`Bodies::each_body`]: frozen reads only, outputs sorted by
    /// `(body id, sequence)`.
    ///
    /// **Its own sync, for these bodies only**: the roster is made current first
    /// ([`Bodies::to_frozen`]: a gather if the components are ahead); when the roster was ahead,
    /// each of these bodies takes its roster row into its component inside the pass, before
    /// `each`; after the pass their components are gathered back into their rows. The roster
    /// is current at the end, and the state says whether the other bodies' components are too
    /// ([`RosterSync::Fresh`]) or left to the next full scatter ([`RosterSync::RosterAhead`]).
    /// So a pass over the due bodies costs a copy of each of those in the pass and one after,
    /// not two of the whole roster.
    pub(crate) fn each_lent<T, F>(&mut self, core: &mut FaunaCore, threads: usize, ids: &[u64], each: F) -> Vec<(u64, T)>
    where
        T: Send,
        F: Fn(&FaunaCore, u64, &mut Animal, &mut Sides, &mut Emit<'_, T>) + Send + Sync,
    {
        // After a gather (or when fresh) every component equals its row already.
        let stale = *self.sync == RosterSync::RosterAhead;
        self.to_frozen(core);
        // ECS-S7a: the side entries written since the last sync into their components, so each
        // decision's own `Sides` is current; the table stays the frozen copy the pass reads.
        cubarium_voxel::voxel_phase!(FaunaSync, { self.scatter_sides(core, false) });
        let mut out: Vec<(u64, u32, T)> = Vec::new();
        {
            let fz: &FaunaCore = core;
            // One body: its row into its component if the roster was ahead, then `each`.
            let one = |id: u64, body: &mut Animal, listed: &mut Listed, sides: &mut Sides, out: &mut Emit<'_, T>| {
                if stale {
                    let Ok(r) = fz.animals.binary_search_by_key(&id, |a| a.id) else {
                        if listed.0 {
                            listed.0 = false;
                        }
                        return;
                    };
                    *body = fz.animals[r];
                    if !listed.0 {
                        listed.0 = true;
                    }
                }
                if listed.0 {
                    each(fz, id, body, sides, out);
                }
            };
            if Self::serial(threads, ids.len()) {
                for &id in ids {
                    if let Some(e) = self.index.get(id)
                        && let Ok((_, mut body, mut listed, mut sides)) = self.query.get_mut(e)
                    {
                        one(id, &mut body.0, &mut listed, &mut sides, &mut Emit { id, seq: 0, out: &mut out });
                    }
                }
            } else {
                #[cfg(feature = "parallel")]
                {
                    let entities = self.entities_of(ids);
                    Self::init_pool(threads);
                    let parts: bevy_utils::Parallel<Vec<(u64, u32, T)>> = bevy_utils::Parallel::default();
                    let one = &one;
                    let parts_ref = &parts;
                    self.query
                        .par_iter_many_unique_mut(entities)
                        .batching_strategy(JOB_BATCHING)
                        .for_each(move |(id, mut body, mut listed, mut sides)| {
                            parts_ref.scope(|local| one(id.0, &mut body.0, &mut listed, &mut sides, &mut Emit { id: id.0, seq: 0, out: local }));
                        });
                    let mut parts = parts;
                    parts.drain_into(&mut out);
                }
            }
        }
        cubarium_voxel::voxel_phase!(FaunaSync, { self.gather_rows(core, ids) });
        out.sort_unstable_by_key(|&(id, seq, _)| (id, seq));
        out.into_iter().map(|(id, _, t)| (id, t)).collect()
    }

    /// The listed components of `ids` (id order) into their roster rows: [`Bodies::gather`]
    /// for these bodies only, the same forward merge-join over the roster and [`IdIndex`].
    fn gather_rows(&self, core: &mut FaunaCore, ids: &[u64]) {
        let rows = core.animals.sync_rows();
        let index = &self.index.0;
        let (mut r, mut k) = (0, 0);
        for &id in ids {
            while r < rows.len() && rows[r].id < id {
                r += 1;
            }
            while k < index.len() && index[k].0 < id {
                k += 1;
            }
            if r == rows.len() || k == index.len() {
                break;
            }
            if rows[r].id != id || index[k].0 != id {
                continue;
            }
            if let Ok((_, body, listed, _)) = self.query.get(index[k].1)
                && listed.0
            {
                rows[r] = body.0;
            }
        }
    }

    /// **The side sync's scatter** (ECS-S7a): every side entry written since the last sync into
    /// its body's component, the dirty kinds only, in id order. An id with no entity is kept
    /// dirty for the barrier, or with `prune` (the barrier, after the structural sync: every
    /// roster row has an entity) dropped from the table — a body that had none, or none at all.
    pub(crate) fn scatter_sides(&mut self, core: &mut FaunaCore, prune: bool) {
        for (id, kinds) in core.side.take_dirty() {
            match self.index.get(id).map(|e| self.query.get_mut(e)) {
                Some(Ok((_, _, _, mut sides))) => sides.refresh(&core.side, id, kinds),
                _ if prune => core.side.forget(id),
                _ => core.side.remark(id, kinds),
            }
        }
    }

    /// **The side sync's copy back** (ECS-S7a): after the rules pass, each decision's touched
    /// kinds of its own component into the table, in id order (`back` is in id order), before
    /// the claims. Unmarked: the components hold them.
    pub(crate) fn sides_back(&self, core: &mut FaunaCore, back: &[(u64, Kinds)]) {
        cubarium_voxel::voxel_phase!(FaunaSync, {
            for &(id, kinds) in back {
                if kinds != 0
                    && let Some(e) = self.index.get(id)
                    && let Ok((_, _, _, sides)) = self.query.get(e)
                {
                    sides.back(&mut core.side, id, kinds);
                }
            }
        })
    }

    /// Whether a pass over `n` bodies runs serially: one thread, one body, or no `parallel`.
    fn serial(threads: usize, n: usize) -> bool {
        #[cfg(feature = "parallel")]
        {
            threads <= 1 || n <= 1
        }
        #[cfg(not(feature = "parallel"))]
        {
            let _ = (threads, n);
            true
        }
    }

    /// The entities of `ids` that have one, as the unique set a parallel pass takes.
    #[cfg(feature = "parallel")]
    fn entities_of(&self, ids: &[u64]) -> bevy_ecs::entity::UniqueEntityVec {
        let set: std::collections::BTreeSet<Entity> = ids.iter().filter_map(|&id| self.index.get(id)).collect();
        bevy_ecs::entity::UniqueEntityVec::from(set)
    }

    /// The compute pool, made with `threads` workers if no one has made it yet.
    #[cfg(feature = "parallel")]
    fn init_pool(threads: usize) {
        bevy_tasks::ComputeTaskPool::get_or_init(|| bevy_tasks::TaskPoolBuilder::new().num_threads(threads).build());
    }
}

/// The batching of [`Bodies::each_mind`] and [`Bodies::each_lent`]: one body's observation or
/// decision can cost many another's (a flyer's fan, a pack tactic), so several batches per
/// worker even that out as workers come free, at least two bodies a batch (the controller
/// stage's old job split, four jobs a worker of at least two bodies).
#[cfg(feature = "parallel")]
const JOB_BATCHING: bevy_ecs::batching::BatchingStrategy =
    bevy_ecs::batching::BatchingStrategy { batch_size_limits: 2..usize::MAX, batches_per_thread: 4 };

/// **The animal layer as a system parameter**: the core and the bodies, the union of the
/// stages' bundles. The Sim's bio systems take it; the owner's drivers run the same calls on
/// its own world through a cached [`SystemState`].
#[derive(SystemParam)]
pub struct FaunaParam<'w, 's> {
    core: ResMut<'w, FaunaCore>,
    bodies: Bodies<'w, 's>,
}

impl FaunaParam<'_, '_> {
    /// The core, read-only.
    pub fn core(&self) -> &FaunaCore {
        &self.core
    }

    /// The roster handed to an out-of-tick writer ([`Bodies::to_roster`]).
    pub(crate) fn to_roster(&mut self) {
        self.bodies.to_roster(&mut self.core);
    }

    /// [`Fauna::step_with`] on this world. The caller runs [`reconcile`] before and [`settle`]
    /// after (the Sim: `Sim::step` and the barrier).
    pub fn step_with(&mut self, world: &World, flora: &mut Flora, threads: usize) {
        crate::step::step(&mut self.core, &mut self.bodies, world, flora, threads);
    }

    /// [`Fauna::step_with_senses`] on this world.
    pub fn step_with_senses(&mut self, world: &World, flora: &mut Flora, threads: usize, senses: &mut Senses) {
        crate::step::step_with_senses(&mut self.core, &mut self.bodies, world, flora, senses, threads);
    }

    /// [`Fauna::begin_tick`] on this world, with the host's thread count for its
    /// component-mode stages.
    pub fn begin_tick(&mut self, world: &World, flora: &mut Flora, threads: usize) -> FaunaTick {
        cubarium_voxel::voxel_phase!(FaunaStep, {
            FaunaTick(crate::step::begin(&mut self.core, &mut self.bodies, world, flora, threads))
        })
    }

    /// [`Fauna::read_tick`] on this world.
    pub fn read_tick(
        &mut self,
        tick: &FaunaTick,
        world: &World,
        flora: &Flora,
        senses: Option<&mut Senses>,
        threads: usize,
    ) {
        cubarium_voxel::voxel_phase!(FaunaStep, {
            crate::step::read(&mut self.core, &mut self.bodies, world, flora, senses, &tick.0, threads)
        });
    }

    /// [`Fauna::finish_tick`] on this world.
    pub fn finish_tick(&mut self, tick: FaunaTick, world: &World, flora: &mut Flora) {
        cubarium_voxel::voxel_phase!(FaunaStep, {
            crate::step::finish(&mut self.core, &mut self.bodies, world, flora, tick.0)
        });
    }
}

/// The owner's [`SystemState`] for [`FaunaParam`], kept in its world.
#[derive(Resource)]
struct ParamCache(SystemState<FaunaParam<'static, 'static>>);

/// The fast check: the entity set already matches the roster's ids.
fn structure_matches(world: &EcsWorld) -> bool {
    let rows = &world.resource::<FaunaCore>().animals;
    let index = &world.resource::<IdIndex>().0;
    index.len() == rows.len() && index.iter().zip(rows).all(|(&(id, _), a)| id == a.id)
}

/// **The structural sync**: spawn an entity for every roster row that has none (holding the
/// row, listed) and despawn every entity whose id left the roster, then rebuild [`IdIndex`].
/// Existing bodies' contents are left to the next scatter. Needs the whole world, so it runs
/// only between ticks and at the barrier. Returns whether anything changed.
pub fn reconcile(world: &mut EcsWorld) -> bool {
    cubarium_voxel::voxel_phase!(FaunaSync, { reconcile_inner(world) })
}

fn reconcile_inner(world: &mut EcsWorld) -> bool {
    if structure_matches(world) {
        return false;
    }
    let old = std::mem::take(&mut world.resource_mut::<IdIndex>().0);
    let rows: Vec<(u64, Option<Animal>)> = {
        let animals = &world.resource::<FaunaCore>().animals;
        let mut k = 0;
        animals
            .iter()
            .map(|a| {
                while k < old.len() && old[k].0 < a.id {
                    k += 1;
                }
                let has = k < old.len() && old[k].0 == a.id;
                (a.id, (!has).then_some(*a))
            })
            .collect()
    };
    let mut index = Vec::with_capacity(rows.len());
    let mut gone = Vec::new();
    let mut k = 0;
    for (id, fresh) in rows {
        while k < old.len() && old[k].0 < id {
            world.despawn(old[k].1);
            gone.push(old[k].0);
            k += 1;
        }
        match fresh {
            None => {
                index.push(old[k]);
                k += 1;
            }
            Some(a) => {
                // ECS-S7a: a new entity takes the side entries its id has in the table.
                let sides = world.resource::<FaunaCore>().side.sides_of(id);
                let e = world.spawn((AnimalId(id), Body(a), Listed(true), sides)).id();
                index.push((id, e));
            }
        }
    }
    for &(id, e) in &old[k..] {
        world.despawn(e);
        gone.push(id);
    }
    world.resource_mut::<IdIndex>().0 = index;
    // ECS-S7a: a despawned body's side state goes with it — its component with the entity, its
    // table entries here.
    let mut core = world.resource_mut::<FaunaCore>();
    for id in gone {
        core.side.forget(id);
    }
    true
}

/// **The barrier** (`Settle`): the components gathered if they are ahead, the entity set
/// reconciled with the roster ([`reconcile`]), then the roster scattered into every body, so
/// the two are equal at the end of the tick ([`RosterSync::Fresh`]).
pub fn settle(world: &mut EcsWorld) {
    cubarium_voxel::voxel_phase!(FaunaSync, { settle_inner(world) });
}

fn settle_inner(world: &mut EcsWorld) {
    // ECS-S8a: the components (and the pending spawns) into the roster, which is then the
    // bodies: no scatter after, unless a `&mut Fauna` wrote the roster. A lane that adds a
    // pending spawn leaves the components ahead, so a roster that is not behind already ends
    // with them (the tick's last frozen point gathered them).
    with_param(world, |p| {
        p.bodies.to_frozen(&mut p.core);
        p.bodies.pending.0.clear();
    });
    reconcile_inner(world);
    if *world.resource::<RosterSync>() != RosterSync::Fresh {
        with_param(world, |p| {
            p.bodies.scatter(&p.core);
            *p.bodies.sync = RosterSync::Fresh;
        });
    }
    // ECS-S7a: the side entries written since the last sync into their components; an id
    // without an entity now has no body, and its entries go.
    with_param(world, |p| p.bodies.scatter_sides(&mut p.core, true));
}

/// Run `f` on the world's [`FaunaParam`], through the cached state.
pub(crate) fn with_param<R>(world: &mut EcsWorld, f: impl FnOnce(&mut FaunaParam<'_, '_>) -> R) -> R {
    world.resource_scope(|world, mut cache: Mut<'_, ParamCache>| {
        let mut p = cache.0.get_mut(world).expect("the owner's world holds the animal layer's resources");
        f(&mut p)
    })
}

/// **A new owner's world** around `core`: one entity per roster row, in id order, the index,
/// the sync state and the parameter cache.
pub(crate) fn world_of(core: FaunaCore) -> EcsWorld {
    let mut world = EcsWorld::new();
    let mut core = core;
    // ECS-S7a: each body's side state from the table, which is then current (nothing dirty).
    let _ = core.side.take_dirty();
    let bodies: Vec<(AnimalId, Body, Listed, Sides)> =
        core.animals.iter().map(|a| (AnimalId(a.id), Body(*a), Listed(true), core.side.sides_of(a.id))).collect();
    let ids: Vec<u64> = core.animals.iter().map(|a| a.id).collect();
    let entities: Vec<Entity> = world.spawn_batch(bodies).collect();
    world.insert_resource(IdIndex(ids.into_iter().zip(entities).collect()));
    world.insert_resource(core);
    world.insert_resource(RosterSync::Fresh);
    world.insert_resource(Pending::default());
    let cache = ParamCache(SystemState::new(&mut world));
    world.insert_resource(cache);
    world
}

/// Every body component as it stands, in [`IdIndex`] order, with whether it is listed: for a
/// check that the roster and the components agree.
pub fn bodies_of(world: &mut EcsWorld) -> Vec<(u64, Animal, bool)> {
    let mut q = world.query::<(&AnimalId, &Body, &Listed)>();
    let index = world.resource::<IdIndex>().0.clone();
    index
        .iter()
        .filter_map(|&(_, e)| q.get(world, e).ok().map(|(id, b, l)| (id.0, b.0, l.0)))
        .collect()
}

impl Fauna {
    /// The owner's world: the core, the bodies and their bookkeeping (and, inside a Sim, the
    /// Sim's resources and schedules too).
    pub fn ecs(&self) -> &EcsWorld {
        &self.ecs
    }

    /// The owner's world, mutably. A write to [`FaunaCore`]'s roster through it is not seen
    /// by the sync: write through `&mut Fauna` (which marks the roster ahead) instead.
    pub fn ecs_mut(&mut self) -> &mut EcsWorld {
        &mut self.ecs
    }

    /// The structural sync between ticks ([`reconcile`]): what a driver runs before a tick.
    pub fn reconcile(&mut self) -> bool {
        reconcile(&mut self.ecs)
    }

    /// ECS-S2, for tests: `f` on the core and the bodies as one stage would have them (the
    /// structure reconciled first), then the roster handed back ([`Bodies::to_roster`]), so
    /// the test reads and writes it.
    #[cfg(test)]
    pub(crate) fn in_stage<R>(&mut self, f: impl FnOnce(&mut FaunaCore, &mut Bodies<'_, '_>) -> R) -> R {
        reconcile(&mut self.ecs);
        with_param(&mut self.ecs, |p| {
            let r = f(&mut p.core, &mut p.bodies);
            p.bodies.to_roster(&mut p.core);
            r
        })
    }

    /// The barrier ([`settle`]): what a driver runs after a tick.
    pub fn settle(&mut self) {
        settle(&mut self.ecs)
    }

    /// ECS-S3: run one stage `f` on this layer's core and bodies, between the structural sync
    /// ([`reconcile`]) and the barrier ([`settle`]): a stage run outside a tick (the dry
    /// teachers' copy, tests).
    pub(crate) fn with_parts<R>(&mut self, f: impl FnOnce(&mut FaunaCore, &mut Bodies<'_, '_>) -> R) -> R {
        reconcile(&mut self.ecs);
        let out = with_param(&mut self.ecs, |p| f(&mut p.core, &mut p.bodies));
        settle(&mut self.ecs);
        out
    }

    /// ECS-S3: the core out of its owner (after the barrier, so the roster is current).
    pub(crate) fn into_core(mut self) -> FaunaCore {
        settle(&mut self.ecs);
        self.ecs.remove_resource::<FaunaCore>().expect("the owner's world holds its core")
    }

    /// Run one stage function on the owner's core and bodies (tests): the entity set
    /// reconciled with the roster first ([`reconcile`]); the stage syncs the bodies itself, and
    /// the roster is gathered after (ECS-S8a: a stage ends with the components ahead), so the
    /// test reads what it wrote.
    #[cfg(test)]
    pub(crate) fn with_bodies<R>(&mut self, f: impl FnOnce(&mut FaunaCore, &mut Bodies<'_, '_>) -> R) -> R {
        reconcile(&mut self.ecs);
        with_param(&mut self.ecs, |p| {
            let out = f(&mut p.core, &mut p.bodies);
            p.bodies.to_frozen(&mut p.core);
            out
        })
    }

    /// ECS-S7a: whether every body's side component holds its table entries, and the table has
    /// no entry of an id without a body — the end-of-tick invariant of the side state.
    pub fn sides_agree(&mut self) -> bool {
        let mut q = self.ecs.query::<(&AnimalId, &Sides)>();
        let index = self.ecs.resource::<IdIndex>().0.clone();
        let core = self.core();
        let comps = index.iter().all(|&(id, e)| q.get(&self.ecs, e).is_ok_and(|(_, s)| s.agrees(&core.side, id)));
        let ids: std::collections::BTreeSet<u64> = core.side.ids().collect();
        comps && ids.iter().all(|&id| index.binary_search_by_key(&id, |&(k, _)| k).is_ok())
    }

    /// Whether every body's component equals its roster row, every entity is listed, and the
    /// entity set is the roster's ids — the end-of-tick invariant.
    pub fn bodies_agree(&mut self) -> bool {
        let bodies = bodies_of(&mut self.ecs);
        let rows = &self.core().animals;
        bodies.len() == rows.len()
            && bodies.iter().zip(rows).all(|((id, b, listed), a)| *listed && *id == a.id && same(b, a))
    }
}

/// Bitwise equality of two bodies (an `Animal` holds floats; NaN-safe, and what the sync must
/// keep is the bytes, not a numeric equality).
fn same(a: &Animal, b: &Animal) -> bool {
    postcard::to_stdvec(a).ok() == postcard::to_stdvec(b).ok()
}
