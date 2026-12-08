//! **The animals' home in the ECS** (ECS-S1b, S8b; `design/fauna-ecs-plan-2026-10-19.md` §1, §2).
//!
//! [`Fauna`] owns a bevy [`EcsWorld`]. In it:
//! - [`FaunaCore`], a resource: the animal layer's config, clock, ledger, tallies, caches and
//!   packs — no bodies;
//! - one entity per body: [`AnimalId`], [`Body`] (today's whole `Animal`), [`Listed`] and its
//!   side state ([`Sides`]) — **the bodies' home**;
//! - [`Roster`], the **frozen view** (ECS-S8b: its own resource): the id-ordered copy of the
//!   bodies and their side state's projection that the parallel passes and every outside reader
//!   read ([`crate::FaunaView`]);
//! - [`IdIndex`] (the bodies' entities in id order), [`Pending`] (this tick's new bodies) and
//!   [`RosterSync`] (whether the roster is behind the components).
//!
//! **The components are the bodies' home** (ECS-S8a, S8b). A parallel pass writes them in
//! place ([`Bodies::each_body`], [`Bodies::each_lent`]), reading the others from the frozen
//! view it is handed; a serial apply writes them in a **lane** ([`Bodies::lane`],
//! `crate::live`), which also adds the pending spawns, unlists the bodies that leave and puts
//! its side writes on the bodies' `Sides` when it closes. Nothing else writes a body: the
//! roster is gathered from the components at the tick's **frozen points**
//! ([`Bodies::to_frozen`]: after the terrain and the dens, at the end of `begin`, after the
//! controller stage, before the births, at the end of the tick), and the barrier ([`settle`])
//! spawns and despawns entities to match it, leaving both sides equal ([`RosterSync::Fresh`]).
//! Between ticks an edit is a lane too ([`Fauna::lane`], [`Fauna::body_mut`]): there is no
//! roster-ahead mode (ECS-S8b deleted it with the scatter).
//!
//! **Determinism** (§1): a parallel pass ([`Bodies::each_body`]) writes only the body it
//! iterates and reads only frozen data (the [`See`] it is handed, the config); what it produces
//! for others comes back sorted by `(body id, sequence)` for a serial apply, so one thread and
//! N threads fold the same numbers in the same order. `Entity` never leaves this crate: it is
//! never saved, sorted on or hashed into a draw. Ids stay the identity everywhere.
//!
//! **Structural changes only at the barrier.** Spawn and despawn need the whole world, and
//! inside the Sim's bio leg any sync point would stall the water overlap. So a body that
//! leaves mid-tick (a death, a kill, the terrain) is a **pending despawn**: a lane unlists it
//! ([`Listed`]`(false)`) and its entity waits for the barrier. A body added mid-tick (a
//! newborn, a hatchling, an emerged adult, a colony bud) is a **pending spawn**: a row in
//! [`Pending`] with no entity, which the passes pass by, until the barrier spawns it. Ids only
//! rise, so the pending spawns are exactly the roster's tail past [`IdIndex`]'s last id
//! ([`Bodies::pending_from`]), and the barrier appends them to the index.

use bevy_ecs::prelude::{Component, Entity, Mut, Resource};
use bevy_ecs::system::{Query, Res, ResMut, SystemParam, SystemState};
pub use bevy_ecs::world::World as EcsWorld;

use cubarium_voxel::World;
use cubarium_voxel_flora::Flora;

pub use crate::live::Roster;
use crate::live::{Comps, Cx, Rows, See};
use crate::side::{Kinds, LiveSide, Overlay, SideHome, Sides};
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
///
/// FAUNA-TRIM: beside the pairs, the same entities as a unique set in id order, made with
/// them, which a lane walks for its bodies in id order instead of sorting them each time.
#[derive(Resource, Clone, Debug, Default)]
pub struct IdIndex(Vec<(u64, Entity)>, bevy_ecs::entity::index_set::EntityIndexSet);

impl PartialEq for IdIndex {
    fn eq(&self, other: &IdIndex) -> bool {
        self.0 == other.0
    }
}

impl Eq for IdIndex {}

impl IdIndex {
    /// The index of `entries` (id order, one per entity).
    fn of(entries: Vec<(u64, Entity)>) -> IdIndex {
        let order = entries.iter().map(|&(_, e)| e).collect();
        IdIndex(entries, order)
    }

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

/// **Whether the frozen roster is behind the bodies** (§2).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RosterSync {
    /// The roster holds the bodies as the components do (after the barrier, or a frozen
    /// point).
    #[default]
    Fresh,
    /// A pass or a lane wrote the components: the next frozen point (or the barrier)
    /// gathers first.
    ComponentsAhead,
}

/// **The body query and its bookkeeping**: the part of a stage's declared read/write set that
/// is the bodies, their side state and their frozen view. Stages take
/// `(&mut FaunaCore, &mut Bodies)`.
#[derive(SystemParam)]
pub struct Bodies<'w, 's> {
    /// ECS-S7a: each body's side state ([`Sides`]) beside it, for the rules pass.
    query: Query<'w, 's, (&'static AnimalId, &'static mut Body, &'static mut Listed, &'static mut Sides)>,
    index: Res<'w, IdIndex>,
    sync: ResMut<'w, RosterSync>,
    /// ECS-S8a: this tick's pending spawns ([`Pending`]).
    pending: ResMut<'w, Pending>,
    /// ECS-S8b: the frozen view ([`Roster`]), written only by the sync here.
    roster: ResMut<'w, Roster>,
    /// ECS-S3: the minds ([`Brain`]), beside the bodies (disjoint components).
    brains: Query<'w, 's, (&'static AnimalId, &'static mut Brain)>,
}

/// **One body's emissions into a parallel pass's queue** (TICK-TAIL-2): its rules run into a
/// buffer of their own and the buffer joins this thread's queue after, so no rule runs while
/// the queue's thread-local borrow is held. A rule may hand work to the compute pool
/// (`glider::pool_map`), and while it waits the pool runs other bodies of the pass on this
/// thread, which take the queue too ("RefCell already borrowed" when the borrow spanned the
/// rules). The pass sorts what it gathers by (id, seq), so where an emission sits in a queue
/// changes nothing.
#[cfg(feature = "parallel")]
fn emit_into<T: Send>(parts: &bevy_utils::Parallel<Vec<(u64, u32, T)>>, id: u64, run: impl FnOnce(&mut Emit<'_, T>)) {
    let mut buf = Vec::new();
    run(&mut Emit { id, seq: 0, out: &mut buf });
    if !buf.is_empty() {
        parts.scope(|local| local.append(&mut buf));
    }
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

    /// **The frozen view** (`crate::live`): the roster's rows and side projection beside
    /// `core`, as the last frozen point left them.
    pub(crate) fn frozen<'a>(&'a self, core: &'a FaunaCore) -> See<'a> {
        See::frozen(core, &self.roster)
    }

    /// The frozen roster's rows (id order).
    pub(crate) fn roster(&self) -> &[Animal] {
        &self.roster
    }

    /// A copy of the frozen roster, rows and side projection (the dry teachers' copy of the
    /// layer, `crate::dry::before`).
    pub(crate) fn roster_copy(&self) -> Roster {
        (*self.roster).clone()
    }

    /// **A lane** (ECS-S8a, `crate::live`): `f` on the core and the bodies as components — the
    /// listed bodies in id order, then the pending spawns — for a serial apply that writes
    /// bodies one after another in id order. Its side writes (`cx.side`) go onto the bodies'
    /// `Sides` and the side projection when it closes (ECS-S8b, `crate::side`). The components
    /// are ahead after a lane that may have written a body.
    pub(crate) fn lane<R>(&mut self, core: &mut FaunaCore, f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        let aside: Vec<u64> = core.anchored_aside.iter().map(|a| a.id).collect();
        let mut over = Overlay::default();
        let (out, wrote, wrote_rows, mut left) = {
            let mut store = cubarium_voxel::voxel_spot!("ecs.lane_setup", {
                if crate::old_path(crate::Trim::Order) {
                    let items = self.query.iter_mut().map(|(id, body, listed, _)| (id.0, body, listed));
                    Comps::new(items, &mut self.pending.0, &aside)
                } else {
                    // FAUNA-TRIM: the bodies walked in the index's id order, so not sorted again.
                    let items = self.query.iter_many_unique_mut(&self.index.1).map(|(id, body, listed, _)| (id.0, body, listed));
                    Comps::in_id_order(items, &mut self.pending.0, &aside)
                }
            });
            #[cfg(feature = "profile")]
            cubarium_voxel::profile::spot::count("ecs.lane_rows", crate::live::Store::len(&store) as u64);
            let side = LiveSide::over(self.roster.side(), &mut over);
            let out = f(&mut Cx::new(core, &mut store, side));
            (out, store.wrote, store.wrote_rows, std::mem::take(&mut store.left))
        };
        if wrote {
            if !wrote_rows && *self.sync == RosterSync::Fresh {
                // FAUNA-FLOOR: the lane only set bodies aside (unlisted, their bodies as they
                // were) on a roster that held the components: the gather would give the same rows
                // less theirs, so those rows leave and the roster stays current.
                left.sort_unstable();
                let rows = self.roster.sync_rows();
                rows.retain(|r| left.binary_search(&r.id).is_err());
                #[cfg(feature = "profile")]
                cubarium_voxel::profile::add(cubarium_voxel::profile::Count::FaunaGathersSpared, 1);
                #[cfg(debug_assertions)]
                {
                    let rows = self.roster.to_vec();
                    self.gather();
                    debug_assert!(
                        rows.len() == self.roster.len() && rows.iter().zip(self.roster.iter()).all(|(a, b)| same(a, b)),
                        "FAUNA-FLOOR: a set-aside lane's rows are a gather's"
                    );
                }
            } else {
                *self.sync = RosterSync::ComponentsAhead;
            }
        }
        self.close_side(over);
        out
    }

    /// **An apply over the frozen view** (ECS-S8b): `f` on the core and the frozen roster's
    /// rows, read only (a body write panics: [`Bodies::lane`] writes bodies), for a serial apply
    /// that writes side state, the books and the caches but no body, as its reads of the bodies
    /// read the frozen view. Its side writes go onto the bodies as a lane's do. Cheap to open: the
    /// rows are moved, not gathered.
    pub(crate) fn frozen_lane<R>(&mut self, core: &mut FaunaCore, f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        self.rows_lane(core, true, f)
    }

    /// **A lane over the frozen view whose row writes stay in it** (ECS-S8b): the circadian bail
    /// lane's route asks (`step/maintenance.rs`), the one stage that reads and refreshes the
    /// frozen bodies one at a time; its redone bodies go to their components after, in a lane.
    pub(crate) fn refresh_lane<R>(&mut self, core: &mut FaunaCore, f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        self.rows_lane(core, false, f)
    }

    /// The circadian bail lane's one-row frozen point: row `i` of the frozen view set to `a`
    /// (its component follows in a lane).
    pub(crate) fn refresh_row(&mut self, i: usize, a: Animal) {
        self.roster.sync_rows()[i] = a;
    }

    /// **Bodies back with the ids they had** (ECS-S8b, between ticks only, inside
    /// [`Fauna::with_parts`]): a lifted body and its riders set down, or a raw placement. Their
    /// rows go into the frozen roster at their ids, and the sync point that closes the edit gives
    /// each its entity, with its side projection's entries. A lane takes only a new id above
    /// every body's, so a body below them re-enters here.
    pub(crate) fn reenter(&mut self, core: &mut FaunaCore, back: Vec<Animal>) {
        if back.is_empty() {
            return;
        }
        self.to_frozen(core);
        let rows = self.roster.sync_rows();
        for a in back {
            match rows.binary_search_by_key(&a.id, |r| r.id) {
                Ok(_) => panic!("an animal id is never reused: {} is already a body", a.id),
                Err(at) => rows.insert(at, a),
            }
        }
    }

    fn rows_lane<R>(&mut self, core: &mut FaunaCore, read_only: bool, f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        let mut over = Overlay::default();
        let mut store = Rows { rows: std::mem::take(self.roster.sync_rows()), read_only };
        let out = {
            let side = LiveSide::over(self.roster.side(), &mut over);
            f(&mut Cx::new(core, &mut store, side))
        };
        *self.roster.sync_rows() = store.rows;
        self.close_side(over);
        out
    }

    /// A closed lane's side writes onto the bodies' components and the side projection
    /// (`crate::side`'s module note).
    fn close_side(&mut self, over: Overlay) {
        if over.is_empty() {
            return;
        }
        let mut home = Home { index: &self.index, query: &mut self.query };
        let (table, homeless) = self.roster.side_sync();
        over.apply(table, &mut home, homeless);
    }

    /// **A stage's serial apply** (ECS-S8b CORE-SPLIT): the core with the books' write methods
    /// ([`crate::live::Apply`]), for the id-order fold after a per-body pass. Only a stage holds
    /// the bodies, so only an apply (or a lane) writes the books; a per-body pass claims.
    pub(crate) fn apply<'c>(&mut self, core: &'c mut FaunaCore) -> crate::live::Apply<'c> {
        crate::live::Apply::over(core, self)
    }

    /// **Read the roster as the frozen view** (ECS-S6): the components gathered if they are
    /// ahead, after which the two sides are equal ([`RosterSync::Fresh`]); otherwise the roster
    /// is already current.
    pub(crate) fn to_frozen(&mut self, _core: &mut FaunaCore) {
        if *self.sync == RosterSync::ComponentsAhead {
            cubarium_voxel::voxel_phase!(FaunaSync, { self.gather() });
            *self.sync = RosterSync::Fresh;
        }
    }

    /// **The roster rebuilt from the components** (ECS-S8a: the components are the bodies'
    /// home): every listed body's component in [`IdIndex`] order, then the pending spawns.
    /// An unlisted body (removed or set aside since the barrier) has no row.
    fn gather(&mut self) {
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::add(cubarium_voxel::profile::Count::FaunaGathers, 1);
        let rows = self.roster.clear_rows();
        for &(_, e) in &self.index.0 {
            if let Ok((_, body, listed, _)) = self.query.get(e)
                && listed.0
            {
                rows.push(body.0);
            }
        }
        rows.extend_from_slice(&self.pending.0);
    }

    /// **The component-mode pass** (determinism rules 1, 2 and 5): `each` runs once per listed
    /// body, on that body alone, reading only frozen data: the frozen view it is handed (the
    /// roster and the side projection beside `core`) and what it captured (the config). On the
    /// compute pool with `threads > 1` (`par_iter_mut`, which needs the pool initialised and
    /// splits over the pool's own size, not `threads`), else serially (`iter_mut`). What it
    /// [`Emit::push`]es comes back sorted by `(body id, sequence)` whichever thread made it,
    /// for the caller's serial apply.
    pub(crate) fn each_body<T, F>(&mut self, core: &FaunaCore, threads: usize, each: F) -> Vec<(u64, T)>
    where
        T: Send,
        F: Fn(&See<'_>, &mut Animal, &mut Emit<'_, T>) + Send + Sync,
    {
        self.each_body_batched(core, threads, false, each)
    }

    /// [`Bodies::each_body`] split into several batches a worker ([`JOB_BATCHING`]), for a pass
    /// whose bodies cost unevenly (the act's motion and plans, the parents' site queries, the
    /// circadian rest asks): a worker that finishes its batch takes the next, so the pass is not
    /// as long as its heaviest single split (FAUNA-FLOOR). Only the split changes: every body is
    /// still visited once on the same frozen view, and the outputs come back sorted by
    /// `(body id, sequence)`, so the result is [`Bodies::each_body`]'s.
    pub(crate) fn each_body_balanced<T, F>(&mut self, core: &FaunaCore, threads: usize, each: F) -> Vec<(u64, T)>
    where
        T: Send,
        F: Fn(&See<'_>, &mut Animal, &mut Emit<'_, T>) + Send + Sync,
    {
        self.each_body_batched(core, threads, true, each)
    }

    fn each_body_batched<T, F>(&mut self, core: &FaunaCore, threads: usize, balanced: bool, each: F) -> Vec<(u64, T)>
    where
        T: Send,
        F: Fn(&See<'_>, &mut Animal, &mut Emit<'_, T>) + Send + Sync,
    {
        #[cfg(test)]
        let balanced = balanced && !BALANCED_OFF.with(|c| c.get());
        #[cfg(not(feature = "parallel"))]
        let _ = balanced;
        *self.sync = RosterSync::ComponentsAhead;
        let fz = See::frozen(core, &self.roster);
        let fz = &fz;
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
                    each(fz, &mut body.0, &mut Emit { id: id.0, seq: 0, out: &mut out });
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
                let mut pass = self.query.par_iter_mut();
                if balanced {
                    pass = pass.batching_strategy(JOB_BATCHING);
                }
                pass.for_each(move |(id, mut body, listed, _)| {
                    if listed.0 {
                        emit_into(parts_ref, id.0, |e| each(fz, &mut body.0, e));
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
    /// distinct) that has an entity, with its mind's slot in its [`Brain`]; it reads only frozen
    /// data (the frozen view it is handed beside `core`). On the compute pool with `threads > 1`
    /// (`par_iter_many_unique_mut`, [`JOB_BATCHING`]), else serially in id order. What it
    /// pushes comes back sorted by `(body id, sequence)`, as [`Bodies::each_body`]'s does.
    pub(crate) fn each_mind<T, F>(&mut self, core: &FaunaCore, threads: usize, ids: &[u64], each: F) -> Vec<(u64, T)>
    where
        T: Send,
        F: Fn(&See<'_>, u64, &mut Option<Box<dyn crate::Controller>>, &mut Emit<'_, T>) + Send + Sync,
    {
        let fz = See::frozen(core, &self.roster);
        let fz = &fz;
        let mut out: Vec<(u64, u32, T)> = Vec::new();
        if Self::serial(threads, ids.len()) {
            for &id in ids {
                if let Some(e) = self.index.get(id)
                    && let Ok((_, mut brain)) = self.brains.get_mut(e)
                {
                    each(fz, id, &mut brain.0, &mut Emit { id, seq: 0, out: &mut out });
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
                        emit_into(parts_ref, id.0, |e| each(fz, id.0, &mut brain.0, e));
                    });
                let mut parts = parts;
                parts.drain_into(&mut out);
            }
        }
        out.sort_unstable_by_key(|&(id, seq, _)| (id, seq));
        out.into_iter().map(|(id, _, t)| (id, t)).collect()
    }

    /// **A component-mode pass over some bodies** (the rules, plan §2 row 6): `each` once for
    /// each listed body of `ids` (id order, distinct), handed the frozen view (the roster and
    /// the side projection beside `core`, the frozen copy of every body), its id and its own
    /// `Body` and `Sides` components to write in place. Same determinism as
    /// [`Bodies::each_body`]: frozen reads only, outputs sorted by `(body id, sequence)`.
    ///
    /// The roster is made current first ([`Bodies::to_frozen`]: a gather if the components are
    /// ahead), and after the pass these bodies' components are gathered back into their rows
    /// ([`Bodies::gather_rows`]), so the roster is current at the end and a pass over the due
    /// bodies costs one copy of each of those, not of the whole roster. (Their side writes go
    /// into the projection with [`Bodies::sides_back`].)
    pub(crate) fn each_lent<T, F>(&mut self, core: &mut FaunaCore, threads: usize, ids: &[u64], each: F) -> Vec<(u64, T)>
    where
        T: Send,
        F: Fn(&See<'_>, u64, &mut Animal, &mut Sides, &mut Emit<'_, T>) + Send + Sync,
    {
        self.to_frozen(core);
        let mut out: Vec<(u64, u32, T)> = Vec::new();
        {
            let fz = See::frozen(core, &self.roster);
            let fz = &fz;
            if Self::serial(threads, ids.len()) {
                for &id in ids {
                    if let Some(e) = self.index.get(id)
                        && let Ok((_, mut body, listed, mut sides)) = self.query.get_mut(e)
                        && listed.0
                    {
                        each(fz, id, &mut body.0, &mut sides, &mut Emit { id, seq: 0, out: &mut out });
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
                    self.query
                        .par_iter_many_unique_mut(entities)
                        .batching_strategy(JOB_BATCHING)
                        .for_each(move |(id, mut body, listed, mut sides)| {
                            if listed.0 {
                                emit_into(parts_ref, id.0, |e| each(fz, id.0, &mut body.0, &mut sides, e));
                            }
                        });
                    let mut parts = parts;
                    parts.drain_into(&mut out);
                }
            }
        }
        cubarium_voxel::voxel_phase!(FaunaSync, { self.gather_rows(ids) });
        out.sort_unstable_by_key(|&(id, seq, _)| (id, seq));
        out.into_iter().map(|(id, _, t)| (id, t)).collect()
    }

    /// The listed components of `ids` (id order) into their roster rows: [`Bodies::gather`]
    /// for these bodies only, the same forward merge-join over the roster and [`IdIndex`].
    fn gather_rows(&mut self, ids: &[u64]) {
        let rows = self.roster.sync_rows();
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

    /// **The side sync's copy back** (ECS-S7a): after the rules pass, each decision's touched
    /// kinds of its own component into the side projection, in id order (`back` is in id order),
    /// before the claims.
    pub(crate) fn sides_back(&mut self, back: &[(u64, Kinds)]) {
        cubarium_voxel::voxel_phase!(FaunaSync, {
            let (table, _) = self.roster.side_sync();
            for &(id, kinds) in back {
                if kinds != 0
                    && let Some(e) = self.index.get(id)
                    && let Ok((_, _, _, sides)) = self.query.get(e)
                {
                    sides.back(table, id, kinds);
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
    /// Warm the live roster's drinking fields before any controller reads the world.
    pub fn warm_wild_drinkers(&mut self, view: &cubarium_voxel::VoxelView<'_>, protected: &rustc_hash::FxHashSet<[u32; 3]>) {
        let mut founders = crate::Founder::ALL;
        let mut count = 0;
        if self.core.config.wild_thirst.on {
            for f in crate::Founder::ALL {
                if f != crate::Founder::Colonist && self.core.config.founder(f).water_need_m3_per_day > 0.0 {
                    founders[count] = f;
                    count += 1;
                }
            }
        }
        self.core.warm_drinking_fields(self.bodies.roster(), view, &founders[..count], protected);
    }

    /// The core, read-only.
    pub fn core(&self) -> &FaunaCore {
        &self.core
    }

    /// [`Fauna::step_with`] on this world. The caller runs [`reconcile`] before and [`settle`]
    /// after (the Sim: `Sim::step` and the barrier).
    pub fn step_with(&mut self, world: &World, flora: &mut Flora, threads: usize) {
        crate::step::step(&mut self.core, &mut self.bodies, world, flora, threads);
    }

    /// [`Fauna::step_with_senses`] on this world.
    pub fn step_with_senses(&mut self, world: &World, flora: &mut Flora, threads: usize, senses: &mut Senses) {
        senses.follow_cue(self.core.config.cue);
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
        mut senses: Option<&mut Senses>,
        threads: usize,
    ) {
        // A cue knob changed between ticks is the one this tick's field update runs under.
        if let Some(s) = senses.as_deref_mut() {
            s.follow_cue(self.core.config.cue);
        }
        cubarium_voxel::voxel_phase!(FaunaStep, {
            crate::step::read(&mut self.core, &mut self.bodies, world, flora, senses, &tick.0, threads)
        });
    }

    /// [`Fauna::finish_tick`] on this world.
    pub fn finish_tick(&mut self, tick: FaunaTick, world: &World, flora: &mut Flora) {
        cubarium_voxel::voxel_phase!(FaunaStep, {
            crate::step::finish(&mut self.core, &mut self.bodies, world, flora, tick.0)
        });
        // Colony P1 (CONTRACT): the strike intents are this tick's; the act drained what it
        // resolves (J-WOOD-MEAT), and nothing carries over or is saved.
        self.core.strike_intents.clear();
    }

    /// **An extension's read of the bodies at its boundary** (COLONY-BRIDGE; Astra's Phase C
    /// review R1): the frozen view, current (gathered first if a lane left the components
    /// ahead), which is what the act starts from when the boundary sits between
    /// [`FaunaParam::read_tick`] and [`FaunaParam::finish_tick`]. A job plans from it.
    pub fn ext_view(&mut self) -> ExtView<'_> {
        self.bodies.to_frozen(&mut self.core);
        ExtView { rows: self.bodies.roster(), pending_from: self.bodies.pending_from(), side: self.bodies.roster.side(), remains: &self.core.remains }
    }

    /// **Colony P1 (CONTRACT, Astra 13): lineage `founder`'s walking route graph, prepared for an
    /// extension's boundary** — through the layer's own cache ([`crate::Fauna::routes`]: built
    /// lazily, kept across ticks, patched on terrain changes), against `world`, the world the
    /// animals read this tick. With its key `(world id, solid version)`
    /// ([`cubarium_voxel::VoxelView::solid_cache_key`]); a view with no key (terrain alone) has
    /// none, and its graph is built afresh. Serial: one call per boundary, before the plans.
    pub fn ext_routes(&mut self, world: &World, founder: crate::Founder) -> ExtRoutes {
        let view = world.view();
        let graph = self.core.routes(&view, founder);
        ExtRoutes { key: view.solid_cache_key(), graph }
    }

    /// **An extension's serial apply on the bodies** (COLONY-BRIDGE): `f` in one lane over the
    /// components ([`Bodies::lane`]), so its writes land on the bodies and leave the components
    /// ahead, and the next frozen point (the act's, at the start of [`FaunaParam::finish_tick`])
    /// gathers them before any pass reads the frozen view. The extension walks its outputs in
    /// `(body id, sequence)` order inside it; [`ExtLane`] lets it write only what it names.
    /// One lane for the whole batch, whatever the number of bodies it writes.
    pub fn ext_lane<R>(&mut self, f: impl FnOnce(&mut ExtLane<'_, '_>) -> R) -> R {
        let pending_from = self.bodies.pending_from();
        self.bodies.lane(&mut self.core, |cx| f(&mut ExtLane { cx, pending_from }))
    }
}

// ------------------------------------------------------------------ the extension boundary

/// **The bodies as an extension's job reads them** (COLONY-BRIDGE, [`FaunaParam::ext_view`]):
/// the frozen view after the controller stage, id order.
pub struct ExtView<'a> {
    rows: &'a [Animal],
    pending_from: u64,
    side: &'a crate::side::SideTable,
    remains: &'a [crate::Remains],
}

/// **An extension's prepared route graph** ([`FaunaParam::ext_routes`]): one lineage's walking
/// graph and the terrain it was read on.
#[derive(Clone)]
pub struct ExtRoutes {
    /// `(world id, solid version)`, or `None` for a view with no terrain key.
    pub key: Option<(u64, u64)>,
    pub graph: std::sync::Arc<crate::RouteGraph>,
}

impl<'a> ExtView<'a> {
    /// Every body of the frozen view, in id order (this tick's pending spawns at the tail): what
    /// a job reads of the others.
    pub fn bodies(&self) -> &'a [Animal] {
        self.rows
    }

    /// REMAINS: the dead bodies lying in the world, in id order ([`crate::Remains`]): what a
    /// butcher reads.
    pub fn remains(&self) -> &'a [crate::Remains] {
        self.remains
    }

    /// REMAINS: dead body `id`, while its record stands.
    pub fn remains_of(&self, id: u64) -> Option<&'a crate::Remains> {
        crate::remains::find(self.remains, id)
    }

    /// Body `id`, **when it may take a job**: in the layer (listed) and with an entity. A body
    /// removed since the barrier (unlisted: the terrain, a death, a kill), an anchored body set
    /// aside for the shared phases (`FaunaCore::anchored_aside`), a pending spawn and an unknown
    /// id are `None`.
    pub fn body(&self, id: u64) -> Option<&'a Animal> {
        eligible(self.rows, id, self.pending_from)
    }

    /// Colony P1 (CONTRACT): whether body `id` is fleeing (its ground response's flight,
    /// [`crate::Vigil::fleeing`], in the frozen side projection). `false` for a body with no
    /// percept yet, or none.
    pub fn fleeing(&self, id: u64) -> bool {
        crate::side::SideSeen::frozen(self.side).percepts().get(&id).is_some_and(|p| p.vigil.fleeing)
    }

    /// **FLEE-SITE: body `id`'s flight**, while it flees ([`ExtView::fleeing`]): the point it
    /// flees from (where it last knew the threat, `(x, z)` metres) and the tick the flight began
    /// ([`crate::Vigil`]'s `from_x`, `from_z`, `flee_tick`). `None` when it is not fleeing.
    pub fn flight(&self, id: u64) -> Option<(f64, f64, u64)> {
        let p = crate::side::SideSeen::frozen(self.side).percepts().get(&id).copied()?;
        p.vigil.fleeing.then_some((p.vigil.from_x, p.vigil.from_z, p.vigil.flee_tick))
    }

    /// **ORDERS-SIM-A: the threats body `id` senses**, from its own percept in the frozen side
    /// projection by the flight's own rule (fresh tracks of bodies whose lineage hunts its own:
    /// [`crate::vigil`]), each `(threat id, x, z)` in metres, nearest first. Empty for a body
    /// with no percept, or none. `now` is the tick, `ring` the ring's circumference and `vm` the
    /// voxel edge, metres. A read: nothing is sensed for it.
    pub fn threats(&self, config: &crate::FaunaConfig, id: u64, now: u64, ring: impl Into<cubarium_voxel::WrapM> + Copy, vm: f64) -> Vec<(u64, f64, f64)> {
        let ring = ring.into();
        let Ok(k) = self.rows.binary_search_by_key(&id, |a| a.id) else { return Vec::new() };
        let seen = crate::side::SideSeen::frozen(self.side);
        let Some(p) = seen.percepts().get(&id) else { return Vec::new() };
        crate::vigil::threats(config, &self.rows[k], p, now, ring, vm).into_iter().map(|t| (t.id, t.x, t.z)).collect()
    }

    /// **HUNT-ODDS: what body `id` senses**, its own percept's fresh tracks of bodies in the
    /// frozen side projection (each known and sensed within the flight's freshness, two
    /// perception staggers, as [`ExtView::threats`] reads them). Empty for a body with no
    /// percept. A read: nothing is sensed for it.
    pub fn sensed(&self, config: &crate::FaunaConfig, id: u64, now: u64) -> Vec<crate::perception::Track> {
        let seen = crate::side::SideSeen::frozen(self.side);
        let Some(p) = seen.percepts().get(&id) else { return Vec::new() };
        let fresh = 2 * config.perception.stagger_ticks();
        p.tracks().iter().filter(|t| t.known && now.saturating_sub(t.tick) <= fresh).copied().collect()
    }
}

/// Row `id` of `rows` (id order) when below the pending spawns.
fn eligible(rows: &[Animal], id: u64, pending_from: u64) -> Option<&Animal> {
    if id >= pending_from {
        return None;
    }
    rows.binary_search_by_key(&id, |a| a.id).ok().map(|k| &rows[k])
}

/// **An extension's handle on the bodies in its serial apply** (COLONY-BRIDGE,
/// [`FaunaParam::ext_lane`]): the bodies where they live (the components), read and written
/// one at a time, and only the bodies that may take a job ([`ExtView::body`]'s rule, checked
/// again at the write: listed, with an entity, not set aside). It writes only what its methods
/// name.
pub struct ExtLane<'c, 'a> {
    cx: &'c mut Cx<'a>,
    pending_from: u64,
}

impl ExtLane<'_, '_> {
    /// Body `id` as it stands now in this apply, when it may take a job (else `None`).
    pub fn body(&self, id: u64) -> Option<&Animal> {
        if id >= self.pending_from {
            return None;
        }
        self.cx.animals.index_of(id).map(|i| &self.cx.animals[i])
    }

    /// **Hold `held` as body `id`'s actions**: what this tick's act resolves for it (the
    /// controller stage's choice, which this replaces, is already made). `false`, writing
    /// nothing, when the body may not take a job.
    pub fn hold(&mut self, id: u64, held: crate::Actions) -> bool {
        if id >= self.pending_from {
            return false;
        }
        let Some(i) = self.cx.animals.index_of(id) else { return false };
        self.cx.animals[i].founder_state.held = held;
        true
    }

    /// **WALL-MATERIALS: set body `id`'s sleep cover** ([`crate::FounderState::sleep_cover`]):
    /// the share of its sleep upkeep the shelter it lies in saves. `false`, writing nothing,
    /// when the body may not take a job.
    pub fn cover(&mut self, id: u64, saving: f64) -> bool {
        if id >= self.pending_from {
            return false;
        }
        let Some(i) = self.cx.animals.index_of(id) else { return false };
        self.cx.animals[i].founder_state.sleep_cover = saving.clamp(0.0, 1.0);
        true
    }

    /// **Colony P1 (CONTRACT, Astra 16): ask the act to strike `prey` with `hunter`** this tick:
    /// an intent in the tick's queue, which the act drains through the strike machine (its cost,
    /// windup, lunge, contact, guard, dodge and recovery: J-WOOD-MEAT's resolution in
    /// `step/act.rs`), never a hit. `false`, queueing nothing, when the hunter may not take a
    /// job. The queue is the tick's: cleared at its end, never saved.
    pub fn strike_intent(&mut self, hunter: u64, prey: u64) -> bool {
        if hunter >= self.pending_from || self.cx.animals.index_of(hunter).is_none() {
            return false;
        }
        self.cx.strike_intents.push((hunter, prey));
        true
    }
}

/// **The colony's handle on the bodies at its Commit** (colony P1 CONTRACT, [`colony_lane`]):
/// after the barrier, between the tick's phases and its clock. It writes only what its methods
/// name: food into a stomach, a bowel into the soil (LATRINE).
pub struct ColonyLane<'c, 'a> {
    cx: &'c mut Cx<'a>,
}

impl ColonyLane<'_, '_> {
    /// Body `id` as it stands now, when it is listed (else `None`).
    pub fn body(&self, id: u64) -> Option<&Animal> {
        self.cx.animals.index_of(id).map(|i| &self.cx.animals[i])
    }

    /// **Feed body `id` from colony stock** (Astra 15): at most what its stomach has room for
    /// now (the stomach's capacity less what it holds: the bound a bite has, without the mouth's
    /// rate), `amount` pro rata, into its `food` pool, booked `swallowed` and `swallowed_colony`
    /// (the colony's boundary inflow). Returns what it took (zero for a body that is not listed
    /// or has no lineage, or a full stomach); the caller keeps the rest with its owner.
    pub fn feed(&mut self, id: u64, food: crate::Food, amount: crate::Taken) -> crate::Taken {
        let Some(i) = self.cx.animals.index_of(id) else { return crate::Taken::default() };
        crate::step::swallow_bounded(self.cx, i, food, amount)
    }

    pub fn equip_spear(&mut self, id: u64) {
        if let Some(i) = self.cx.animals.index_of(id) {
            self.cx.animals[i].founder_state.spear_equipped = true;
        }
    }

    /// The less digestible share of raw meat passes to the bowel with its mass intact.
    pub fn feed_raw(&mut self, id: u64, amount: crate::Taken) -> crate::Taken {
        let Some(i) = self.cx.animals.index_of(id) else { return crate::Taken::default() };
        let a = &self.cx.animals[i];
        let Some(founder) = a.founder else { return crate::Taken::default() };
        let k = self.cx.config.settlement.wood_meat;
        if a.stomach.organic() > self.cx.config.founder(founder).gut.capacity(a.body) * k.raw_fullness {
            return crate::Taken::default();
        }
        let food = crate::Food::Carrion;
        let took = self.feed(id, food, amount);
        let a = &mut self.cx.animals[i];
        let p = &mut a.stomach.pools[food.index()];
        let waste = 1.0 - k.raw_share;
        for (pool, bowel, eaten) in [
            (&mut p.organic, &mut a.bowel.organic, took.organic),
            (&mut p.mineral, &mut a.bowel.mineral, took.mineral),
            (&mut p.energy, &mut a.bowel.energy, took.energy),
        ] {
            let lost = eaten * waste;
            *pool -= lost;
            *bowel += lost;
        }
        took
    }

    /// **CISTERN-2: body `id` drinks** at most `m3` m³ ([`crate::thirst`]): what it is short of
    /// water ([`Animal::thirst_m3`]), at most `m3`, comes off its thirst. Returns what it drank
    /// (zero for a body that is not listed, has no thirst, or is not thirsty); the caller leaves
    /// the rest of the water where it was.
    pub fn drink(&mut self, id: u64, m3: f64) -> f64 {
        let Some(i) = self.cx.animals.index_of(id) else { return 0.0 };
        if !crate::thirst::applies(&self.cx.config, &self.cx.animals[i]) || !(m3 > 0.0) {
            return 0.0;
        }
        let a = &mut self.cx.animals[i];
        let took = m3.min(a.thirst_m3.max(0.0));
        a.thirst_m3 -= took;
        took
    }

    /// CISTERN-2: body `id`'s thirst, m³ short of water (`None` for a body that is not listed or
    /// has no thirst).
    pub fn thirst_m3(&self, id: u64) -> Option<f64> {
        let a = self.body(id)?;
        crate::thirst::applies(&self.cx.config, a).then_some(a.thirst_m3)
    }

    /// REMAINS: dead body `id`, while its record stands.
    pub fn remains(&self, id: u64) -> Option<&crate::Remains> {
        crate::remains::find(&self.cx.remains, id)
    }

    /// **REMAINS: a butcher's cut** off dead body `id`: `want` organic matter off its record, its
    /// mineral and energy pro rata, never more than it holds ([`crate::remains::take`]), out of
    /// this layer to the colony's stock (booked [`crate::FaunaLedger::butchered_out`], the
    /// colony's `from_fauna`). Returns what it took (zero for a body that is gone).
    pub fn take_remains(&mut self, id: u64, want: f64) -> crate::Taken {
        let Some(r) = crate::remains::find_mut(&mut self.cx.remains, id) else { return crate::Taken::default() };
        let taken = crate::remains::take(r, want);
        let out = &mut self.cx.ledger_mut().butchered_out;
        out.organic += taken.organic;
        out.mineral += taken.mineral;
        out.energy += taken.energy;
        taken
    }

    /// **LATRINE: body `id` goes** ([`crate::bowel`]): its whole bowel into the soil at `site` (a
    /// latrine's pit), or at its own face with `None` (away from camp, where it stands), as
    /// litter through the deposit path dung takes (booked `deposited_*_out`; a deposit the plants
    /// refuse is booked `removed_*_out`, as every deposit is). Returns what it held (zero for a
    /// body that is not listed, or an empty bowel).
    pub fn void_bowel(&mut self, id: u64, flora: &mut Flora, site: Option<cubarium_voxel_flora::Site>) -> crate::Taken {
        let Some(i) = self.cx.animals.index_of(id) else { return crate::Taken::default() };
        let held = std::mem::take(&mut self.cx.animals[i].bowel);
        let at = site.unwrap_or(self.cx.animals[i].site);
        self.cx.ledger_mut().book_deposit(flora, at, cubarium_voxel_flora::DepositKind::Litter, held);
        held
    }
}

/// **The colony's Commit lane** (colony P1 CONTRACT): `f` in one lane over the bodies of the
/// owner's world `world` (the Sim's world), then the structural sync, so the frozen roster holds
/// what it wrote before the tick's observers read it. Run between the barrier and the clock, or
/// between ticks; never inside the animal tick.
pub fn colony_lane<R>(world: &mut EcsWorld, f: impl FnOnce(&mut ColonyLane<'_, '_>) -> R) -> R {
    let out = with_param(world, |p| p.bodies.lane(&mut p.core, |cx| f(&mut ColonyLane { cx })));
    cubarium_voxel::voxel_phase!(FaunaSync, { sync_inner(world) });
    out
}

/// Commit the wild bodies' claims after settle and make the resulting bodies visible to observers.
pub fn commit_wild_drinks(ecs: &mut EcsWorld, world: &mut World, protected: &rustc_hash::FxHashSet<[u32; 3]>) {
    with_param(ecs, |p| p.bodies.lane(&mut p.core, |cx| crate::wild_thirst::commit(cx, world, protected)));
    cubarium_voxel::voxel_phase!(FaunaSync, { sync_inner(ecs) });
}

/// The owner's [`SystemState`] for [`FaunaParam`], kept in its world.
#[derive(Resource)]
struct ParamCache(SystemState<FaunaParam<'static, 'static>>);

/// Where a closing lane's side writes land (`crate::side::SideHome`): the entity's own
/// [`Sides`], found through the id index.
struct Home<'a, 'w, 's> {
    index: &'a IdIndex,
    query: &'a mut Query<'w, 's, (&'static AnimalId, &'static mut Body, &'static mut Listed, &'static mut Sides)>,
}

impl SideHome for Home<'_, '_, '_> {
    fn with(&mut self, id: u64, f: &mut dyn FnMut(&mut Sides)) -> bool {
        match self.index.get(id).map(|e| self.query.get_mut(e)) {
            Some(Ok((_, _, _, mut sides))) => {
                f(&mut sides);
                true
            }
            _ => false,
        }
    }
}

/// The fast check: the entity set already matches the roster's ids.
/// The barrier's structural half ([`settle`] without its prune): the components (and the
/// pending spawns) into the roster, which is then the bodies, and an entity for each new body.
/// A lane that adds a pending spawn leaves the components ahead, so a roster that is not
/// behind already ends with them (the tick's last frozen point gathered them).
fn sync_inner(world: &mut EcsWorld) {
    with_param(world, |p| {
        p.bodies.to_frozen(&mut p.core);
        p.bodies.pending.0.clear();
    });
    reconcile_inner(world);
}

fn structure_matches(world: &EcsWorld) -> bool {
    let rows = &world.resource::<Roster>();
    let index = &world.resource::<IdIndex>().0;
    index.len() == rows.len() && index.iter().zip(rows.iter()).all(|(&(id, _), a)| id == a.id)
}

/// **The structural sync**: spawn an entity for every roster row that has none (holding the
/// row and its side projection, listed) and despawn every entity whose id left the roster, then
/// rebuild [`IdIndex`]. Needs the whole world, so it runs only between ticks and at the
/// barrier. Returns whether anything changed.
pub fn reconcile(world: &mut EcsWorld) -> bool {
    cubarium_voxel::voxel_phase!(FaunaSync, { reconcile_inner(world) })
}

fn reconcile_inner(world: &mut EcsWorld) -> bool {
    if structure_matches(world) {
        return false;
    }
    // ECS-C-TESTS-6: the bodies leaving for good (out of the roster, not being lifted) are shown
    // to the extensions while their entities stand.
    let leaving: Vec<u64> = {
        let roster = world.resource::<Roster>().animals();
        let lifting = world.get_resource::<crate::ext::Lifting>().map_or(&[][..], |l| &l.0[..]);
        world
            .resource::<IdIndex>()
            .0
            .iter()
            .map(|&(id, _)| id)
            .filter(|id| roster.binary_search_by_key(id, |a| a.id).is_err() && !lifting.contains(id))
            .collect()
    };
    crate::ext::leaving(world, &leaving);
    let old = std::mem::take(&mut world.resource_mut::<IdIndex>().0);
    let rows: Vec<(u64, Option<Animal>)> = {
        let animals = world.resource::<Roster>();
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
                // ECS-S7a: a new entity takes the side entries its id has in the projection (a
                // pending spawn's, written in a lane before it had an entity).
                let sides = world.resource::<Roster>().side().sides_of(id);
                let e = world.spawn((AnimalId(id), Body(a), Listed(true), sides)).id();
                index.push((id, e));
            }
        }
    }
    for &(id, e) in &old[k..] {
        world.despawn(e);
        gone.push(id);
    }
    *world.resource_mut::<IdIndex>() = IdIndex::of(index);
    // ECS-S8b (S8a's open item): a body set aside (`FaunaCore::anchored_aside`, unlisted) is
    // still a body; a sync point that finds it out of the roster has dropped its entity, and the
    // lane that puts it back would find no component. Set aside and put back within one tick or
    // one edit's lane.
    debug_assert!(
        {
            let aside = &world.resource::<FaunaCore>().anchored_aside;
            gone.iter().all(|id| !aside.iter().any(|a| a.id == *id))
        },
        "a sync point despawned a body set aside: {:?}",
        gone
    );
    // ECS-S7a: a despawned body's side state goes with it — its component with the entity, its
    // projection's entries here.
    let mut roster = world.resource_mut::<Roster>();
    let (table, _) = roster.side_sync();
    for &id in &gone {
        table.forget(id);
    }
    // ASTRA-FIX-2 D1: the extensions drop what else they held of the departed (ids rising).
    crate::ext::departed(world, &gone);
    true
}

/// **The barrier** (`Settle`): the components gathered if they are ahead, then the entity set
/// reconciled with the roster ([`reconcile`]), so the two are equal at the end of the tick
/// ([`RosterSync::Fresh`]), and the side entries of every id written without an entity that
/// still has none pruned.
pub fn settle(world: &mut EcsWorld) {
    cubarium_voxel::voxel_phase!(FaunaSync, { settle_inner(world) });
}

fn settle_inner(world: &mut EcsWorld) {
    sync_inner(world);
    // ECS-S8b: a lane's side writes for an id with no entity (a pending spawn's went with it
    // into its new entity above) — an id with none now has no body, and its entries go.
    let homeless = std::mem::take(world.resource_mut::<Roster>().side_sync().1);
    if !homeless.is_empty() {
        let gone: Vec<u64> = {
            let index = world.resource::<IdIndex>();
            homeless.into_iter().filter(|&id| index.get(id).is_none()).collect()
        };
        let mut roster = world.resource_mut::<Roster>();
        let (table, _) = roster.side_sync();
        for id in gone {
            table.forget(id);
        }
    }
}

/// Run `f` on the world's [`FaunaParam`], through the cached state.
pub(crate) fn with_param<R>(world: &mut EcsWorld, f: impl FnOnce(&mut FaunaParam<'_, '_>) -> R) -> R {
    world.resource_scope(|world, mut cache: Mut<'_, ParamCache>| {
        let mut p = cache.0.get_mut(world).expect("the owner's world holds the animal layer's resources");
        f(&mut p)
    })
}

/// **A new owner's world** around `core` and the bodies `roster` holds: one entity per row, in id
/// order, with its side state from the roster's projection; the index, the sync state and the
/// parameter cache.
pub(crate) fn world_of(core: FaunaCore, roster: Roster) -> EcsWorld {
    let mut world = EcsWorld::new();
    let bodies: Vec<(AnimalId, Body, Listed, Sides)> =
        roster.iter().map(|a| (AnimalId(a.id), Body(*a), Listed(true), roster.side().sides_of(a.id))).collect();
    let ids: Vec<u64> = roster.iter().map(|a| a.id).collect();
    let entities: Vec<Entity> = world.spawn_batch(bodies).collect();
    world.insert_resource(IdIndex::of(ids.into_iter().zip(entities).collect()));
    world.insert_resource(core);
    world.insert_resource(roster);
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

    /// The owner's world, mutably. The bodies are written through a lane ([`Fauna::lane`],
    /// [`Fauna::body_mut`]), which keeps the frozen roster current; a write to a [`Body`]
    /// through the world directly is not seen by it.
    pub fn ecs_mut(&mut self) -> &mut EcsWorld {
        &mut self.ecs
    }

    /// The structural sync between ticks ([`reconcile`]): what a driver runs before a tick.
    pub fn reconcile(&mut self) -> bool {
        reconcile(&mut self.ecs)
    }

    /// The barrier ([`settle`]): what a driver runs after a tick.
    pub fn settle(&mut self) {
        settle(&mut self.ecs)
    }

    /// **An edit between ticks** (ECS-S8b): `f` in a lane over the components
    /// ([`Bodies::lane`]: the bodies, their side state, the core) inside [`Fauna::with_parts`],
    /// so the frozen roster holds what it wrote when it returns. A tool's edit, a test's write.
    pub(crate) fn lane<R>(&mut self, f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        self.with_parts(|core, bodies| bodies.lane(core, f))
    }

    /// ECS-S3: run one stage `f` on this layer's core and bodies, between the structural sync
    /// ([`reconcile`]) and the barrier's structural half (the roster gathered, an entity for each
    /// new body): a stage run outside a tick (the dry teachers' copy, an edit, tests). ECS-S8b:
    /// not the barrier's prune — side state written for an id with no body stays until the
    /// barrier ([`Fauna::settle`]), as a write between ticks to the side table did (ECS-S7).
    pub(crate) fn with_parts<R>(&mut self, f: impl FnOnce(&mut FaunaCore, &mut Bodies<'_, '_>) -> R) -> R {
        reconcile(&mut self.ecs);
        let out = with_param(&mut self.ecs, |p| f(&mut p.core, &mut p.bodies));
        cubarium_voxel::voxel_phase!(FaunaSync, { sync_inner(&mut self.ecs) });
        out
    }

    /// Run one stage function on the owner's core and bodies (tests): the entity set
    /// reconciled with the roster first ([`reconcile`]); the stage syncs the bodies itself, and
    /// the roster is gathered after (a stage ends with the components ahead), so the test reads
    /// what it wrote. No barrier: a stage's pending spawns and removals stay pending.
    #[cfg(test)]
    pub(crate) fn with_bodies<R>(&mut self, f: impl FnOnce(&mut FaunaCore, &mut Bodies<'_, '_>) -> R) -> R {
        reconcile(&mut self.ecs);
        with_param(&mut self.ecs, |p| {
            let out = f(&mut p.core, &mut p.bodies);
            p.bodies.to_frozen(&mut p.core);
            out
        })
    }

    /// [`Fauna::with_bodies`] (ECS-S2's name for it).
    #[cfg(test)]
    pub(crate) fn in_stage<R>(&mut self, f: impl FnOnce(&mut FaunaCore, &mut Bodies<'_, '_>) -> R) -> R {
        self.with_bodies(f)
    }

    /// ECS-S7a: whether every body's side component holds its projection's entries, and the
    /// projection has no entry of an id without a body — the end-of-tick invariant of the side
    /// state.
    pub fn sides_agree(&mut self) -> bool {
        let mut q = self.ecs.query::<(&AnimalId, &Sides)>();
        let index = self.ecs.resource::<IdIndex>().0.clone();
        let table = self.ecs.resource::<Roster>().side();
        let comps = index.iter().all(|&(id, e)| q.get(&self.ecs, e).is_ok_and(|(_, s)| s.agrees(table, id)));
        let ids: std::collections::BTreeSet<u64> = table.ids().collect();
        comps && ids.iter().all(|&id| index.binary_search_by_key(&id, |&(k, _)| k).is_ok())
    }

    /// Whether every body's component equals its roster row, every entity is listed, and the
    /// entity set is the roster's ids — the end-of-tick invariant.
    pub fn bodies_agree(&mut self) -> bool {
        let bodies = bodies_of(&mut self.ecs);
        let rows = self.ecs.resource::<Roster>();
        bodies.len() == rows.len()
            && bodies.iter().zip(rows.iter()).all(|((id, b, listed), a)| *listed && *id == a.id && same(b, a))
    }
}

/// Bitwise equality of two bodies (an `Animal` holds floats; NaN-safe, and what the sync must
/// keep is the bytes, not a numeric equality).
fn same(a: &Animal, b: &Animal) -> bool {
    postcard::to_stdvec(a).ok() == postcard::to_stdvec(b).ok()
}

/// Retained fauna heap in an ECS world, usable both by a standalone layer and Sim.
/// Table component/entity capacities are exact payload sizes. Bevy archetype,
/// query/resource bookkeeping and opaque controller buffers remain in RSS's remainder.
/// This borrows the existing resources and components without building a query or copy.
pub fn heap_bytes(world: &EcsWorld, r: &mut cubarium_voxel::memory::Report, p: &str) {
    use cubarium_voxel::memory::{HeapBytes as _, child};
    use std::mem::size_of;
    fn resource<T: Resource>(world: &EcsWorld, r: &mut cubarium_voxel::memory::Report, p: &str) {
        if world.contains_resource::<T>() {
            r.record(p, size_of::<T>(), size_of::<T>());
        }
    }
    if let Some(core) = world.get_resource::<FaunaCore>() {
        resource::<FaunaCore>(world, r, &child(p, "core.resource"));
        core.heap_bytes(r, &child(p, "core"));
    }
    if let Some(roster) = world.get_resource::<Roster>() {
        resource::<Roster>(world, r, &child(p, "roster.resource"));
        roster.heap_bytes(r, &child(p, "roster"));
    }
    if let Some(pending) = world.get_resource::<Pending>() {
        resource::<Pending>(world, r, &child(p, "pending.resource"));
        r.vec(&child(p, "pending"), &pending.0);
    }
    if let Some(ids) = world.get_resource::<IdIndex>() {
        resource::<IdIndex>(world, r, &child(p, "id_index.resource"));
        r.vec(&child(p, "id_index"), &ids.0);
        for &(_, e) in &ids.0 {
            if let Some(sides) = world.get::<Sides>(e) {
                sides.heap_bytes(r, &child(p, "ecs.sides"));
            }
            if let Some(brain) = world.get::<Brain>(e)
                && let Some(controller) = &brain.0
            {
                crate::memory::controller(r, &child(p, "ecs.controllers"), &**controller);
            }
        }
    }
    resource::<ParamCache>(world, r, &child(p, "ecs.param_cache_lower_bound"));
    resource::<RosterSync>(world, r, &child(p, "ecs.roster_sync"));
    let Some(body_id) = world.component_id::<AnimalId>() else {
        return;
    };
    for table in world.storages().tables.iter() {
        if table.get_column(body_id).is_none() {
            continue;
        }
        let capacity = table.capacity();
        let len = table.entities().len();
        r.record(
            &child(p, "ecs.entities"),
            capacity * size_of::<Entity>(),
            len * size_of::<Entity>(),
        );
        macro_rules! column {
            ($ty:ty, $name:literal) => {
                if let Some(id) = world.component_id::<$ty>()
                    && table.get_column(id).is_some()
                {
                    r.record(
                        &child(p, concat!("ecs.", $name)),
                        capacity * size_of::<$ty>(),
                        len * size_of::<$ty>(),
                    );
                    let ticks = 2 * size_of::<bevy_ecs::change_detection::Tick>();
                    r.record(
                        &child(p, "ecs.component_ticks"),
                        capacity * ticks,
                        len * ticks,
                    );
                    if table.get_changed_by_slice_for(id).into_option().is_some() {
                        let locations = size_of::<&'static std::panic::Location<'static>>();
                        r.record(
                            &child(p, "ecs.change_locations"),
                            capacity * locations,
                            len * locations,
                        );
                    }
                }
            };
        }
        column!(AnimalId, "animal_id");
        column!(Body, "bodies");
        column!(Listed, "listed");
        column!(Sides, "side_slots");
        column!(Brain, "brain_slots");
    }
}

#[cfg(test)]
#[path = "balanced_pass_tests.rs"]
mod balanced_pass_tests;

#[cfg(test)]
thread_local! {
    /// Test plumbing (FAUNA-FLOOR independent pass): every balanced pass split as the plain
    /// one, for a tick against the tick before the change.
    pub(crate) static BALANCED_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
#[path = "fauna_floor_ecs_indep_tests.rs"]
mod fauna_floor_ecs_indep_tests;
