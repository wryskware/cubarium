//! **The animals' home in the ECS** (ECS-S1b; `design/fauna-ecs-plan-2026-10-19.md` §1, §2).
//!
//! [`Fauna`] owns a bevy [`EcsWorld`]. In it:
//! - [`FaunaCore`], a resource: today's animal layer (config, clock, ledger, tallies, caches,
//!   packs) and its `animals`, the **roster** — the id-ordered frozen copy of the bodies that
//!   every reader reads ([`crate::FaunaView`]) and the legacy stages write;
//! - one entity per body: [`AnimalId`], [`Body`] (today's whole `Animal`) and [`Listed`];
//! - [`IdIndex`] (the bodies' entities in id order) and [`RosterSync`] (which side is ahead).
//!
//! **Two modes while the stages move.** A stage in *roster mode* is legacy code on
//! `&mut FaunaCore` and writes roster rows; a stage in *component mode* runs over the body
//! query ([`Bodies`]). Before a stage in the other mode the driver scatters the roster into
//! the components ([`Bodies::to_components`]) or gathers the components into the roster
//! ([`Bodies::to_roster`]), in [`IdIndex`] order. At the end of a tick the barrier
//! ([`settle`]) spawns and despawns entities to match the roster and leaves both sides equal
//! ([`RosterSync::Fresh`]). A `&mut Fauna` (tests, `Sim::fauna_mut`, god tools) marks the
//! roster ahead, so the next component-mode stage picks the change up.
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

use crate::{Animal, Fauna, FaunaCore, FaunaTick, Senses};

/// A body's identity: its animal id, the key of saves, taps, claims and every keyed draw.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnimalId(pub u64);

/// A body: today's whole `Animal`, one component for the move (§1: splitting it would change
/// every signature that takes `&Animal`, for scheduler concurrency only).
#[derive(Component, Clone, Copy, Debug)]
pub struct Body(pub Animal);

/// Whether this body is in the roster as of the last scatter. `false` for a body a roster-mode
/// stage removed (the terrain, a death) or set aside (an anchored colony body) since: its
/// entity waits for the barrier, and a component-mode stage skips it.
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

/// **Which copy of the bodies is current** (§2, sync modes).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RosterSync {
    /// The roster and the components hold the same bodies (after the barrier).
    #[default]
    Fresh,
    /// A roster-mode stage or a `&mut Fauna` may have written the roster since the last
    /// sync: the next component-mode stage scatters first.
    RosterAhead,
    /// A component-mode stage wrote the components: the next roster-mode stage (or the
    /// barrier) gathers first.
    ComponentsAhead,
}

/// **The body query and its bookkeeping**: the part of a component-mode stage's declared
/// read/write set that is the bodies. Ported stages take `(&mut FaunaCore, &mut Bodies)`.
#[derive(SystemParam)]
pub struct Bodies<'w, 's> {
    query: Query<'w, 's, (&'static AnimalId, &'static mut Body, &'static mut Listed)>,
    index: Res<'w, IdIndex>,
    sync: ResMut<'w, RosterSync>,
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

    /// **Enter roster mode**: gather the components into the roster if they are ahead. The
    /// roster is ahead after it (a roster-mode stage writes rows).
    pub(crate) fn to_roster(&mut self, core: &mut FaunaCore) {
        if *self.sync == RosterSync::ComponentsAhead {
            cubarium_voxel::voxel_phase!(FaunaSync, { self.gather(core) });
        }
        *self.sync = RosterSync::RosterAhead;
    }

    /// **Enter component mode**: scatter the roster into the components if it is ahead. The
    /// components are ahead after it (a component-mode stage writes bodies).
    pub(crate) fn to_components(&mut self, core: &FaunaCore) {
        if *self.sync == RosterSync::RosterAhead {
            cubarium_voxel::voxel_phase!(FaunaSync, { self.scatter(core) });
        }
        *self.sync = RosterSync::ComponentsAhead;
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

    /// The components into the roster rows, in id order: each listed body's entity over the
    /// row of its id. A row with no entity (none mid-tick: rows get entities at the barrier)
    /// is left as it is.
    fn gather(&self, core: &mut FaunaCore) {
        let rows = &mut core.animals;
        let mut r = 0;
        for &(id, e) in &self.index.0 {
            while r < rows.len() && rows[r].id < id {
                r += 1;
            }
            if r == rows.len() {
                break;
            }
            if rows[r].id != id {
                continue;
            }
            if let Ok((_, body, listed)) = self.query.get(e)
                && listed.0
            {
                rows[r] = body.0;
            }
            r += 1;
        }
    }

    /// The roster rows into the components, in id order: each entity whose id has a row takes
    /// it and is listed; one whose id has none is unlisted (a pending despawn). The rows past
    /// the last entity's id are the pending spawns ([`Bodies::pending_from`]): they stay rows
    /// until the barrier. A row without an entity below that id cannot happen (the drivers
    /// reconcile before a tick, and ids only rise).
    fn scatter(&mut self, core: &FaunaCore) {
        let rows = &core.animals;
        let mut r = 0;
        let mut orphans = 0;
        for &(id, e) in &self.index.0 {
            while r < rows.len() && rows[r].id < id {
                orphans += 1;
                r += 1;
            }
            let Ok((_, mut body, mut listed)) = self.query.get_mut(e) else {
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

    /// ECS-S2: body `id`'s component set to `a`, in component mode: a serial lane's write on
    /// one body, in id order (determinism rule 3). An unlisted or unknown id is left alone.
    pub(crate) fn set_body(&mut self, id: u64, a: &Animal) {
        debug_assert_eq!(*self.sync, RosterSync::ComponentsAhead, "a serial component write outside component mode");
        if let Some(e) = self.index.get(id)
            && let Ok((_, mut body, listed)) = self.query.get_mut(e)
            && listed.0
        {
            body.0 = *a;
        }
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
        debug_assert_eq!(*self.sync, RosterSync::ComponentsAhead, "a component-mode pass outside component mode");
        let mut out: Vec<(u64, u32, T)> = Vec::new();
        #[cfg(feature = "parallel")]
        let serial = threads <= 1;
        #[cfg(not(feature = "parallel"))]
        let serial = {
            let _ = threads;
            true
        };
        if serial {
            for (id, mut body, listed) in self.query.iter_mut() {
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
                self.query.par_iter_mut().for_each(move |(id, mut body, listed)| {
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

    /// Roster mode now ([`Bodies::to_roster`]).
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
    let mut k = 0;
    for (id, fresh) in rows {
        while k < old.len() && old[k].0 < id {
            world.despawn(old[k].1);
            k += 1;
        }
        match fresh {
            None => {
                index.push(old[k]);
                k += 1;
            }
            Some(a) => {
                let e = world.spawn((AnimalId(id), Body(a), Listed(true))).id();
                index.push((id, e));
            }
        }
    }
    for &(_, e) in &old[k..] {
        world.despawn(e);
    }
    world.resource_mut::<IdIndex>().0 = index;
    true
}

/// **The barrier** (`Settle`): the components gathered if they are ahead, the entity set
/// reconciled with the roster ([`reconcile`]), then the roster scattered into every body, so
/// the two are equal at the end of the tick ([`RosterSync::Fresh`]).
pub fn settle(world: &mut EcsWorld) {
    cubarium_voxel::voxel_phase!(FaunaSync, { settle_inner(world) });
}

fn settle_inner(world: &mut EcsWorld) {
    if *world.resource::<RosterSync>() == RosterSync::ComponentsAhead {
        with_param(world, |p| p.bodies.gather(&mut p.core));
    }
    reconcile_inner(world);
    if *world.resource::<RosterSync>() != RosterSync::Fresh {
        with_param(world, |p| {
            p.bodies.scatter(&p.core);
            *p.bodies.sync = RosterSync::Fresh;
        });
    }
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
    let bodies: Vec<(AnimalId, Body, Listed)> =
        core.animals.iter().map(|a| (AnimalId(a.id), Body(*a), Listed(true))).collect();
    let ids: Vec<u64> = core.animals.iter().map(|a| a.id).collect();
    let entities: Vec<Entity> = world.spawn_batch(bodies).collect();
    world.insert_resource(IdIndex(ids.into_iter().zip(entities).collect()));
    world.insert_resource(core);
    world.insert_resource(RosterSync::Fresh);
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
    /// structure reconciled first), then back in roster mode, so the test reads the roster.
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

    /// Run one stage function on the owner's core and bodies (tests): the entity set
    /// reconciled with the roster first ([`reconcile`]); the stage syncs the bodies itself.
    #[cfg(test)]
    pub(crate) fn with_bodies<R>(&mut self, f: impl FnOnce(&mut FaunaCore, &mut Bodies<'_, '_>) -> R) -> R {
        reconcile(&mut self.ecs);
        with_param(&mut self.ecs, |p| f(&mut p.core, &mut p.bodies))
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
