//! **The colony layer's slot** (ECS-S9, `design/fauna-ecs-plan-2026-10-19.md` §5 Phase C;
//! `design/colony-sim-roadmap-2026-10-19.md` §4 and §8 Q1).
//!
//! A colonist is a **real animal**: a body in the animal layer, with its lineage's body,
//! gut, senses and rules, plus the colony's components on the same entity ([`Colonist`],
//! [`Job`], [`Carry`], [`Needs`]). Its food, predators and corpse are the ecology's. The
//! colony's own state (loose [`Items`], [`Stores`], [`Buildings`], [`Claims`]) is resources in
//! the same bevy world, the animal layer's ([`Fauna::ecs`]).
//!
//! What exists so far is the slot, not the colony:
//! - the components and resources, saved and loaded with the bodies inside the animal layer's
//!   snapshot ([`cubarium_voxel_fauna::ext`], name [`SAVE_NAME`]) and carried by its `Clone`;
//! - the dev op [`make_colonist`]: the placeholder colonist is an existing founder body that
//!   keeps its lineage's body and rules (real colonists are a later lineage, roadmap Q1, and
//!   take the same place);
//! - **the colony boundary** ([`ColonyParam::boundary`], COLONY-BRIDGE; Astra's Phase C review
//!   R1 and R2): the one point of the tick where colony jobs run, between the controllers'
//!   decisions (the animals' reads) and the act, on every schedule and thread count;
//! - two **probe jobs** behind the dev op [`set_job`] ([`Job::WalkTo`], [`Job::Take`]), which
//!   exercise the boundary. They are not gameplay: real jobs are later packages.
//!
//! # The boundary
//!
//! **One driver, one point.** Every colony job is a stage of [`ColonyParam::boundary`], never
//! a system of its own: the sim calls the boundary inline in its one-thread overlapped tick
//! (whose animal tick runs whole before the water) and as the one system of
//! `TickPhase::Colony` on the others, each time after `FaunaParam::read_tick` and before
//! `FaunaParam::finish_tick`. A job added there runs at the same point of the same tick on
//! every driver.
//!
//! **Plan, then one apply** (the animals' write discipline, plan §1): each colonist that may
//! take a job — standing in the layer with an entity ([`ExtView::body`]: not removed this
//! tick, not an anchored body set aside, not a pending spawn) and carrying [`Colonist`] — plans
//! from the frozen view alone (the bodies as the act will start from them, its own colony
//! components, the items and claims as the boundary found them) and returns outputs
//! ([`Out`]). The outputs are applied serially, in `(colonist id, sequence)` order, in **one**
//! animal-layer lane for the whole batch ([`FaunaParam::ext_lane`]): a held action is written
//! on the body there, which leaves the components ahead, so the act's frozen point gathers it
//! before the motion pass reads it. Shared reservations resolve in that order (a claim goes to
//! the lowest id that asks; a colonist whose claim fails drops the rest of its outputs and its
//! job), and a stock moves as one value (a loose item into a carry), so mass is conserved
//! exactly. Nothing depends on the query's order or the thread count: the colonists are sorted
//! by id before they plan.
//!
//! Determinism: everything saved is written in id order (bodies by animal id, records by
//! their own ids, claims by target); nothing is keyed by `Entity`.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy_ecs::prelude::{Component, Entity, Resource, With};
use bevy_ecs::system::{Query, ResMut, SystemParam};
use bevy_ecs::world::World as EcsWorld;
use cubarium_voxel::World;
use cubarium_voxel_fauna::ecs::{AnimalId, Body, IdIndex, Roster};
use cubarium_voxel_fauna::{Actions, Animal, ExtView, Fauna, FaunaParam, SaveExt};
use serde::{Deserialize, Serialize};

/// The name the colony's state is saved under in the animal layer's snapshot.
pub const SAVE_NAME: &str = "colony";

/// The colony save's own schema. Another is refused: start a fresh world.
///
/// **SAVE-FORMAT (2: 2026-10-22)**: written by field name ([`cubarium_voxel::statecodec`]), so a
/// field added with `#[serde(default)]`, removed, or renamed with `#[serde(alias)]`, and a new
/// enum variant (an item, a job, a building kind), are not new versions. Bump only when what a
/// saved field means changes (or for a change those rules cannot read: a field retyped). Before
/// 0.1 a bump without a converter says "no conversion" in its commit; from 0.1 a converter is
/// required. Schema 1 (positional postcard) is refused by name, not converted.
pub const COLONY_SCHEMA: u32 = 2;

/// The colony a placeholder colonist joins ([`make_colonist`]).
pub const PLACEHOLDER_COLONY: u64 = 0;

// ------------------------------------------------------------------ per body

/// **This body is a colonist** of colony `colony`. Sparse: few bodies have one, and adding it
/// leaves the body's table row where it is.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
#[require(Job, Carry, Needs)]
pub struct Colonist {
    pub colony: u64,
}

/// A colonist's current job. P1 brings fell, gather, hunt, dig, haul, build, craft, eat and
/// sleep (roadmap §5); until then a colonist is idle and its lineage's rules drive it, unless
/// a dev op gave it a **probe** (COLONY-BRIDGE: [`set_job`]), which exercises the colony
/// boundary and is not gameplay. A job that ends sets it back to [`Job::Idle`].
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub enum Job {
    #[default]
    Idle,
    /// **Probe: walk to the centre of column `(x, z)`.** Each tick it holds the body's actions
    /// (forward and turn toward the centre, no feeding) for that tick's act; idle on arrival,
    /// within [`ARRIVE_VOXELS`] of the centre.
    WalkTo { x: u32, z: u32 },
    /// **Probe: take loose item `item`** (one item from a finite stock). It claims the item,
    /// walks to it and, within [`REACH_VOXELS`] with empty hands, picks it up into its
    /// [`Carry`] (the item's whole load: the stock moves as one value). Idle once carried, and
    /// when the item is gone, claimed by another colonist, or its hands are full.
    Take { item: u64 },
}

/// [`Job::WalkTo`]'s arrival: this many voxels from the column's centre, horizontally.
pub const ARRIVE_VOXELS: f64 = 0.5;

/// [`Job::Take`]'s reach: this many voxels from the item, horizontally.
pub const REACH_VOXELS: f64 = 2.0;

/// What a colonist carries: at most one load.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub struct Carry {
    pub load: Option<Load>,
}

/// A mass of one item.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub item: Item,
    pub kg: f64,
}

/// The colony's reading of a colonist's state, each in `[0, 1]`: hunger from its gut, rest
/// from its sleep, fear from its flight (roadmap §5 P1: needs come from the body). Nothing
/// fills it yet; it reads zero.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub struct Needs {
    pub hunger: f64,
    pub rest: f64,
    pub fear: f64,
}

/// An item: a named mass of a real stock (roadmap §5 P1). Water, a volume, comes with P1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Item {
    Fruit,
    Wood,
    Stone,
    Meat,
    Meal,
}

// ------------------------------------------------------------------ the colony's resources

/// The next id for the colony's records (items, stores, buildings). Ids only rise.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColonyIds {
    pub next: u64,
}

/// An item lying loose in the world.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LooseItem {
    pub id: u64,
    pub load: Load,
    /// Where it lies, metres.
    pub at: [f64; 3],
}

/// The loose items, sorted by id.
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Items(pub Vec<LooseItem>);

/// A colony's store: what it holds, by item, in kilograms.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Store {
    pub id: u64,
    pub colony: u64,
    /// The building it is in ([`Buildings`]).
    pub building: u64,
    pub held: BTreeMap<Item, f64>,
}

/// The stores, sorted by id.
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stores(pub Vec<Store>);

/// What a building is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BuildingKind {
    Store,
    Workbench,
    Shelter,
}

/// A building of a colony.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Building {
    pub id: u64,
    pub colony: u64,
    pub kind: BuildingKind,
    /// Its origin, metres.
    pub at: [f64; 3],
}

/// The buildings, sorted by id.
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Buildings(pub Vec<Building>);

/// What a job can claim, so two colonists never take the same target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Target {
    Animal(u64),
    Plant(u64),
    Item(u64),
    /// A voxel, `(x, y, z)`.
    Site([u32; 3]),
}

/// The claims: each target's claiming colonist (its animal id).
///
/// A claim is a **live reservation** (ASTRA-FIX-2 D1): it lasts while its claimant and its
/// animal target stand. When a body leaves the animal layer (a death, a removal, a lift), every
/// claim it holds and every claim on it ([`Target::Animal`]) is released, before a save or a
/// clone can see the layer ([`SaveExt::departed`]); a lifted colonist comes back without them.
/// (Records that only remember a body — a mother, a lineage — are not claims, and stay.)
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Claims(pub BTreeMap<Target, u64>);

impl Claims {
    /// Every claim colonist `by` holds released.
    fn release_by(&mut self, by: u64) {
        self.0.retain(|_, holder| *holder != by);
    }

    /// Every claim held by, or on, one of `ids` (rising) released.
    fn release(&mut self, ids: &[u64]) {
        let has = |id: u64| ids.binary_search(&id).is_ok();
        self.0.retain(|t, by| !has(*by) && !matches!(*t, Target::Animal(a) if has(a)));
    }
}

/// What the colony boundary saw and did, the last time it ran. Session state, not saved.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColonyPass {
    /// Boundaries run in this session (one a tick).
    pub runs: u64,
    /// Colonists the last boundary read (a body the tick removed before it still counts
    /// until the barrier despawns it).
    pub colonists: u32,
    /// Of them, the colonists that could take a job ([`ExtView::body`]: standing in the
    /// layer with an entity).
    pub eligible: u32,
    /// Held actions the last boundary wrote on bodies.
    pub held: u32,
    /// Claims it refused (the target held by another colonist, or gone): each drops its
    /// colonist's job.
    pub lost: u32,
    /// Loose items it moved into a carry.
    pub taken: u32,
    /// Colonist records the load dropped because their bodies no longer stand (a colonist
    /// that died while no colony codec was installed: the parent's call, ASTRA-FIX-1).
    pub dropped_on_load: u32,
}

// ------------------------------------------------------------------ the boundary

/// **The colony boundary's reads and writes**: the colonists' colony components, the loose
/// items, the claims and the boundary's record. It holds no animal component and no animal
/// resource (the bodies come through the [`FaunaParam`] it is handed), so a system may take it
/// beside [`FaunaParam`]. The sim's one-thread overlapped tick calls [`ColonyParam::boundary`]
/// inline at the point where `TickPhase::Colony` runs it on the other schedules.
#[derive(SystemParam)]
pub struct ColonyParam<'w, 's> {
    colonists: Query<'w, 's, (Entity, &'static AnimalId, &'static mut Job, &'static mut Carry), With<Colonist>>,
    items: ResMut<'w, Items>,
    claims: ResMut<'w, Claims>,
    pass: ResMut<'w, ColonyPass>,
}

/// One colonist's output of its plan, applied in `(colonist id, sequence)` order in the
/// boundary's one serial apply.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Out {
    /// Hold these actions on its body for this tick's act.
    Hold(Actions),
    /// Claim this target. It fails when another colonist holds it, or when it is gone (an
    /// item no longer loose, an animal no longer standing); a failed claim drops the
    /// colonist's remaining outputs this tick and its job.
    Claim(Target),
    /// Pick loose item `id` up into its carry: it must hold the item's claim and have empty
    /// hands. The item's whole load moves; its claim goes with it (the item is no longer
    /// loose). The job ends either way.
    PickUp(u64),
    /// Its job is done: idle, its claims released.
    Done,
}

/// One colonist as the boundary found it.
#[derive(Clone, Copy)]
struct Seat {
    id: u64,
    entity: Entity,
    job: Job,
    carry: Carry,
}

/// What a colonist's plan reads: the frozen view, and the colony as the boundary found it.
struct Frozen<'a> {
    view: ExtView<'a>,
    items: &'a Items,
    claims: &'a Claims,
    voxel_m: f64,
    /// The `x` ring's length, metres.
    ring_m: f64,
}

impl ColonyParam<'_, '_> {
    /// **The colony boundary** (COLONY-BRIDGE; module note): every colony job, at the one point
    /// of every driver — after the animals' reads ([`FaunaParam::read_tick`]) and before their
    /// act ([`FaunaParam::finish_tick`]) of the same tick. Each colonist that may take a job
    /// plans from the frozen view; then one serial apply, in `(id, sequence)` order, in one
    /// animal-layer lane for every colonist, writes the bodies ([`FaunaParam::ext_lane`]) and
    /// the colony's state. With no colonist it touches nothing of the animal layer; with no
    /// output it opens no lane. `world` is the world the animals read this tick.
    pub fn boundary(&mut self, fauna: &mut FaunaParam, world: &World) {
        let pass = &mut *self.pass;
        *pass = ColonyPass { runs: pass.runs + 1, dropped_on_load: pass.dropped_on_load, ..ColonyPass::default() };
        let mut seats: Vec<Seat> =
            self.colonists.iter().map(|(entity, id, job, carry)| Seat { id: id.0, entity, job: *job, carry: *carry }).collect();
        pass.colonists = seats.len() as u32;
        if seats.is_empty() {
            return;
        }
        // Id order, whatever order the query found them in.
        seats.sort_unstable_by_key(|s| s.id);
        let config = world.config();
        let plans: Vec<(Seat, Vec<Out>)> = {
            let f = Frozen {
                view: fauna.ext_view(),
                items: &self.items,
                claims: &self.claims,
                voxel_m: config.voxel_m,
                ring_m: f64::from(config.width) * config.voxel_m,
            };
            seats
                .into_iter()
                .filter_map(|seat| {
                    let body = f.view.body(seat.id)?;
                    let mut out = Vec::new();
                    plan(&seat, body, &f, &mut out);
                    Some((seat, out))
                })
                .collect()
        };
        pass.eligible = plans.len() as u32;
        if plans.iter().all(|(_, out)| out.is_empty()) {
            return;
        }
        let (items, claims, colonists) = (&mut *self.items, &mut *self.claims, &mut self.colonists);
        fauna.ext_lane(|lane| {
            for (seat, outs) in plans {
                // Checked again where it writes (nothing in the boundary removes a body).
                if lane.body(seat.id).is_none() {
                    continue;
                }
                let Ok((_, _, mut job, mut carry)) = colonists.get_mut(seat.entity) else { continue };
                for out in outs {
                    match out {
                        Out::Hold(held) => {
                            if lane.hold(seat.id, held) {
                                pass.held += 1;
                            }
                        }
                        Out::Claim(target) => {
                            let stands = |a: u64| lane.body(a).is_some();
                            if !claim(claims, items, &stands, target, seat.id) {
                                pass.lost += 1;
                                claims.release_by(seat.id);
                                *job = Job::Idle;
                                break;
                            }
                        }
                        Out::PickUp(item) => {
                            if pick_up(items, claims, &mut carry, item, seat.id) {
                                pass.taken += 1;
                            }
                            claims.release_by(seat.id);
                            *job = Job::Idle;
                        }
                        Out::Done => {
                            claims.release_by(seat.id);
                            *job = Job::Idle;
                        }
                    }
                }
            }
        });
    }
}

/// One colonist's plan: what its job does this tick, from the frozen view alone.
fn plan(me: &Seat, body: &Animal, f: &Frozen<'_>, out: &mut Vec<Out>) {
    match me.job {
        Job::Idle => {}
        Job::WalkTo { x, z } => {
            let to = ((f64::from(x) + 0.5) * f.voxel_m, (f64::from(z) + 0.5) * f.voxel_m);
            match steer(body, to, ARRIVE_VOXELS * f.voxel_m, f.ring_m) {
                Some(held) => out.push(Out::Hold(held)),
                None => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Done);
                }
            }
        }
        Job::Take { item } => {
            let Ok(k) = f.items.0.binary_search_by_key(&item, |i| i.id) else {
                out.push(Out::Done);
                return;
            };
            let by = f.claims.0.get(&Target::Item(item)).copied();
            if me.carry.load.is_some() || by.is_some_and(|by| by != me.id) {
                out.push(Out::Done);
                return;
            }
            if by.is_none() {
                out.push(Out::Claim(Target::Item(item)));
            }
            let at = f.items.0[k].at;
            match steer(body, (at[0], at[2]), REACH_VOXELS * f.voxel_m, f.ring_m) {
                Some(held) => out.push(Out::Hold(held)),
                None => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::PickUp(item));
                }
            }
        }
    }
}

/// The actions that take `body` toward `to` (metres, `(x, z)`; `x` wraps on a ring of
/// `ring_m`): turn toward it (full turn at a quarter turn off or more) and walk at cruise ×
/// the cosine of the heading error (none while facing away). `None` within `arrive_m`.
fn steer(body: &Animal, to: (f64, f64), arrive_m: f64, ring_m: f64) -> Option<Actions> {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let p = body.pose;
    let mut dx = to.0 - p.x;
    if ring_m > 0.0 && ring_m.is_finite() {
        dx = dx.rem_euclid(ring_m);
        if dx > 0.5 * ring_m {
            dx -= ring_m;
        }
    }
    let dz = to.1 - p.z;
    if dx.hypot(dz) <= arrive_m {
        return None;
    }
    // The heading is from +z toward +x, and a positive turn raises it.
    let err = (dx.atan2(dz) - p.heading_rad + PI).rem_euclid(TAU) - PI;
    Some(Actions { forward: err.cos().max(0.0), turn: (err / FRAC_PI_2).clamp(-1.0, 1.0), feed: 0.0 })
}

/// Claim `target` for colonist `by` (it keeps a claim it holds already). Refused when another
/// colonist holds it, or when it is gone: an item no longer loose, an animal not standing.
fn claim(claims: &mut Claims, items: &Items, stands: &dyn Fn(u64) -> bool, target: Target, by: u64) -> bool {
    let there = match target {
        Target::Item(id) => items.0.binary_search_by_key(&id, |i| i.id).is_ok(),
        Target::Animal(id) => stands(id),
        Target::Plant(_) | Target::Site(_) => true,
    };
    if !there {
        return false;
    }
    match claims.0.get(&target) {
        Some(&holder) => holder == by,
        None => {
            claims.0.insert(target, by);
            true
        }
    }
}

/// Loose item `item` into colonist `by`'s empty `carry`, when `by` holds its claim: the
/// item's record leaves [`Items`] and its load, the same value, is the carry's.
fn pick_up(items: &mut Items, claims: &Claims, carry: &mut Carry, item: u64, by: u64) -> bool {
    if carry.load.is_some() || claims.0.get(&Target::Item(item)) != Some(&by) {
        return false;
    }
    let Ok(k) = items.0.binary_search_by_key(&item, |i| i.id) else { return false };
    carry.load = Some(items.0.remove(k).load);
    true
}

// ------------------------------------------------------------------ install, dev op, reads

/// **Give `fauna` the colony layer**: its save codec, which reads any colony state a load left
/// pending, and its resources (when missing). Idempotent. Refuses colony bytes it cannot read
/// or whose state is invalid (another [`COLONY_SCHEMA`], damaged bytes, a record that breaks
/// its type's rules); a colonist whose body is gone is dropped, not refused
/// ([`ColonyPass::dropped_on_load`]). A refusal
/// installs nothing (no codec, no resources, no components) and leaves the bytes pending.
pub fn install(fauna: &mut Fauna) -> anyhow::Result<()> {
    if !fauna.has_save_ext(SAVE_NAME) {
        fauna.install_save_ext(Arc::new(ColonyCodec))?;
    }
    // The resources every time: a layer cloned from one with the colony layer has the codec
    // (and what it loaded) but not, when it held nothing, the resources.
    let world = fauna.ecs_mut();
    world.init_resource::<ColonyIds>();
    world.init_resource::<Items>();
    world.init_resource::<Stores>();
    world.init_resource::<Buildings>();
    world.init_resource::<Claims>();
    world.init_resource::<ColonyPass>();
    Ok(())
}

/// **Dev op: make body `id` a colonist** of the placeholder colony. It must be a standing
/// founder body and not a colonist already; it keeps its lineage's body and rules. Between
/// ticks only.
pub fn make_colonist(fauna: &mut Fauna, id: u64) -> Result<(), String> {
    install(fauna).map_err(|e| format!("{e:#}"))?;
    let founder = match fauna.view().animals.binary_search_by_key(&id, |a| a.id) {
        Ok(k) => fauna.view().animals[k].founder,
        Err(_) => return Err(format!("no animal {id}")),
    };
    if founder.is_none() {
        return Err(format!("animal {id} is not a founder lineage's body"));
    }
    // A body placed since the last tick gets its entity first.
    fauna.reconcile();
    let world = fauna.ecs_mut();
    let entity = world.resource::<IdIndex>().get(id).ok_or_else(|| format!("animal {id} has no entity"))?;
    if world.get::<Colonist>(entity).is_some() {
        return Err(format!("animal {id} is a colonist already"));
    }
    world.entity_mut(entity).insert(Colonist { colony: PLACEHOLDER_COLONY });
    Ok(())
}

/// **Dev op (COLONY-BRIDGE): set colonist `id`'s job** — a probe ([`Job::WalkTo`],
/// [`Job::Take`]) or [`Job::Idle`]; not gameplay. The claims it held go with the job it had.
/// Between ticks only.
pub fn set_job(fauna: &mut Fauna, id: u64, job: Job) -> Result<(), String> {
    install(fauna).map_err(|e| format!("{e:#}"))?;
    fauna.reconcile();
    let world = fauna.ecs_mut();
    let entity = world.resource::<IdIndex>().get(id).ok_or_else(|| format!("no animal {id}"))?;
    if world.get::<Colonist>(entity).is_none() {
        return Err(format!("animal {id} is not a colonist"));
    }
    *world.get_mut::<Job>(entity).ok_or_else(|| format!("colonist {id} has no job component"))? = job;
    world.resource_mut::<Claims>().release_by(id);
    Ok(())
}

/// **Dev op (COLONY-BRIDGE): lay a loose item** of `load` at `at` (metres) for the probes, with
/// the colony's next record id, which it returns. It makes matter (a god tool's), so it is never
/// gameplay. Refuses a mass below zero or not finite, and a place not finite. Between ticks only.
pub fn place_item(fauna: &mut Fauna, load: Load, at: [f64; 3]) -> Result<u64, String> {
    if !mass_ok(load.kg) || !at.iter().all(|c| c.is_finite()) {
        return Err(format!("an item of {} kg at {at:?}", load.kg));
    }
    install(fauna).map_err(|e| format!("{e:#}"))?;
    let world = fauna.ecs_mut();
    let id = {
        let mut ids = world.resource_mut::<ColonyIds>();
        let id = ids.next;
        ids.next = id.checked_add(1).ok_or("the colony's record ids are spent")?;
        id
    };
    // Ids only rise, so the new item goes last: the list stays in id order.
    world.resource_mut::<Items>().0.push(LooseItem { id, load, at });
    Ok(id)
}

/// The loose items, in id order.
pub fn items(fauna: &Fauna) -> Vec<LooseItem> {
    fauna.ecs().get_resource::<Items>().map(|i| i.0.clone()).unwrap_or_default()
}

/// The claims, `(target, claimant)`, in target order.
pub fn claims(fauna: &Fauna) -> Vec<(Target, u64)> {
    fauna.ecs().get_resource::<Claims>().map(|c| c.0.iter().map(|(&t, &by)| (t, by)).collect()).unwrap_or_default()
}

/// Every colonist standing in the roster, `(animal id, colonist)`, in id order.
pub fn colonists(fauna: &Fauna) -> Vec<(u64, Colonist)> {
    body_records(fauna.ecs()).into_iter().map(|r| (r.id, r.colonist)).collect()
}

/// Body `id`'s colony components, when it is a colonist.
pub fn colonist(fauna: &Fauna, id: u64) -> Option<(Colonist, Job, Carry, Needs)> {
    let world = fauna.ecs();
    let entity = world.resource::<IdIndex>().get(id)?;
    let e = world.entity(entity);
    Some((*e.get::<Colonist>()?, *e.get::<Job>()?, *e.get::<Carry>()?, *e.get::<Needs>()?))
}

// ------------------------------------------------------------------ save

/// One colonist's components, by its animal id.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct BodyRecord {
    id: u64,
    colonist: Colonist,
    job: Job,
    carry: Carry,
    needs: Needs,
}

/// The colony's save. Each map (a store's `held`, the claims) is written as its list of entries
/// in key order, so a reader sees a key written twice or out of order and refuses it
/// ([`ColonySaveIn::validate`]) rather than collapsing it to its last value.
#[derive(Serialize)]
struct ColonySave {
    /// First, so [`cubarium_voxel::statecodec::head`] reads it without the rest.
    schema: u32,
    bodies: Vec<BodyRecord>,
    ids: ColonyIds,
    items: Items,
    stores: Vec<StoreIn>,
    buildings: Buildings,
    claims: Vec<(Target, u64)>,
}

/// [`ColonySave`] as read.
#[derive(Deserialize)]
struct ColonySaveIn {
    #[serde(rename = "schema")]
    _schema: u32,
    bodies: Vec<BodyRecord>,
    ids: ColonyIds,
    items: Items,
    stores: Vec<StoreIn>,
    buildings: Buildings,
    claims: Vec<(Target, u64)>,
}

/// [`Store`] as saved: its `held` a list of entries.
#[derive(Serialize, Deserialize)]
struct StoreIn {
    id: u64,
    colony: u64,
    building: u64,
    held: Vec<(Item, f64)>,
}

/// The colonists whose bodies are in the roster, in id order. (An entity whose body left the
/// roster since the last barrier is not saved: its components go with it at the barrier.)
fn body_records(world: &EcsWorld) -> Vec<BodyRecord> {
    let Some(mut q) = world.try_query::<(&AnimalId, &Colonist, &Job, &Carry, &Needs)>() else { return Vec::new() };
    let roster = world.resource::<Roster>().animals();
    let mut out: Vec<BodyRecord> = q
        .iter(world)
        .filter(|(id, ..)| roster.binary_search_by_key(&id.0, |a| a.id).is_ok())
        .map(|(id, &colonist, &job, &carry, &needs)| BodyRecord { id: id.0, colonist, job, carry, needs })
        .collect();
    out.sort_by_key(|r| r.id);
    out
}

/// A mass, a need or a coordinate as read back: finite, and a mass not below zero.
fn mass_ok(kg: f64) -> bool {
    kg.is_finite() && kg >= 0.0
}

fn unit_ok(x: f64) -> bool {
    (0.0..=1.0).contains(&x)
}

/// `ids` strictly rising (each once, in order).
fn rising(ids: impl IntoIterator<Item = u64>) -> bool {
    let mut last: Option<u64> = None;
    ids.into_iter().all(|id| {
        let ok = last.is_none_or(|l| l < id);
        last = Some(id);
        ok
    })
}

impl ColonySaveIn {
    /// **The state's rules** (ASTRA-FIX-1 R2), checked on a read before anything is
    /// installed: one record per colonist in id order; carried and held masses finite and not
    /// below zero; needs in `[0, 1]`; places finite; items, stores and buildings each in id
    /// order, their ids unique across all three (they share [`ColonyIds`]) and below
    /// `ids.next`; a store's items and the claims' targets each once, in order; a store's
    /// building one of the buildings; a claim's claimant one of the colonists and a claimed
    /// item one of the loose items. (Animal and plant targets name other layers' records and
    /// are not checked here. A colonist whose body no longer stands is dropped by the codec,
    /// not refused.)
    fn validate(&self) -> Result<(), String> {
        if !rising(self.bodies.iter().map(|r| r.id)) {
            return Err("its colonists are not each once in id order".into());
        }
        for r in &self.bodies {
            if let Some(l) = r.carry.load.filter(|l| !mass_ok(l.kg)) {
                return Err(format!("colonist {} carries {} kg", r.id, l.kg));
            }
            let n = r.needs;
            if !(unit_ok(n.hunger) && unit_ok(n.rest) && unit_ok(n.fear)) {
                return Err(format!("colonist {}'s needs {n:?} are not each in [0, 1]", r.id));
            }
        }
        let place_ok = |at: &[f64; 3]| at.iter().all(|c| c.is_finite());
        if !rising(self.items.0.iter().map(|i| i.id)) {
            return Err("its loose items are not each once in id order".into());
        }
        for i in &self.items.0 {
            if !mass_ok(i.load.kg) || !place_ok(&i.at) {
                return Err(format!("item {} is {} kg at {:?}", i.id, i.load.kg, i.at));
            }
        }
        if !rising(self.buildings.0.iter().map(|b| b.id)) {
            return Err("its buildings are not each once in id order".into());
        }
        if let Some(b) = self.buildings.0.iter().find(|b| !place_ok(&b.at)) {
            return Err(format!("building {} is at {:?}", b.id, b.at));
        }
        if !rising(self.stores.iter().map(|s| s.id)) {
            return Err("its stores are not each once in id order".into());
        }
        for s in &self.stores {
            if let Some(w) = s.held.windows(2).find(|w| w[0].0 >= w[1].0) {
                return Err(format!("store {} holds {:?} twice or out of order", s.id, w[1].0));
            }
            if let Some(&(item, kg)) = s.held.iter().find(|&&(_, kg)| !mass_ok(kg)) {
                return Err(format!("store {} holds {kg} kg of {item:?}", s.id));
            }
            if self.buildings.0.binary_search_by_key(&s.building, |b| b.id).is_err() {
                return Err(format!("store {} is in building {}, which is not one of the colony's", s.id, s.building));
            }
        }
        let mut ids: Vec<u64> = self.items.0.iter().map(|i| i.id).chain(self.stores.iter().map(|s| s.id)).chain(self.buildings.0.iter().map(|b| b.id)).collect();
        ids.sort_unstable();
        if !rising(ids.iter().copied()) {
            return Err("two of its items, stores and buildings share an id".into());
        }
        if let Some(&top) = ids.last().filter(|&&top| top >= self.ids.next) {
            return Err(format!("its next id {} is not above id {top}, which is in use", self.ids.next));
        }
        if let Some(w) = self.claims.windows(2).find(|w| w[0].0 >= w[1].0) {
            return Err(format!("{:?} is claimed twice or out of order", w[1].0));
        }
        for &(target, by) in &self.claims {
            if self.bodies.binary_search_by_key(&by, |r| r.id).is_err() {
                return Err(format!("{target:?} is claimed by {by}, which is not a colonist"));
            }
            if let Target::Item(id) = target
                && self.items.0.binary_search_by_key(&id, |i| i.id).is_err()
            {
                return Err(format!("item {id} is claimed but is not one of the loose items"));
            }
        }
        Ok(())
    }
}

/// The colony's save codec ([`SaveExt`]).
struct ColonyCodec;

impl SaveExt for ColonyCodec {
    fn name(&self) -> &'static str {
        SAVE_NAME
    }

    fn save(&self, world: &EcsWorld) -> Option<Vec<u8>> {
        let bodies = body_records(world);
        let ids = world.get_resource::<ColonyIds>().copied().unwrap_or_default();
        let items = world.get_resource::<Items>().cloned().unwrap_or_default();
        let stores = world.get_resource::<Stores>().cloned().unwrap_or_default();
        let buildings = world.get_resource::<Buildings>().cloned().unwrap_or_default();
        let mut claims = world.get_resource::<Claims>().cloned().unwrap_or_default();
        // ASTRA-FIX-2 D1: only claims whose claimant is a saved colonist (the departure hook
        // released the others already; a body out of the roster but not yet despawned is not
        // saved, nor are its claims).
        claims.0.retain(|_, by| bodies.binary_search_by_key(by, |r| r.id).is_ok());
        let empty = bodies.is_empty()
            && ids == ColonyIds::default()
            && items.0.is_empty()
            && stores.0.is_empty()
            && buildings.0.is_empty()
            && claims.0.is_empty();
        if empty {
            return None;
        }
        let stores = stores
            .0
            .into_iter()
            .map(|s| StoreIn { id: s.id, colony: s.colony, building: s.building, held: s.held.into_iter().collect() })
            .collect();
        let claims = claims.0.into_iter().collect();
        let save = ColonySave { schema: COLONY_SCHEMA, bodies, ids, items, stores, buildings, claims };
        Some(cubarium_voxel::statecodec::encode(&save))
    }

    fn load(&self, world: &mut EcsWorld, bytes: &[u8]) -> anyhow::Result<()> {
        use cubarium_voxel::statecodec::{Head, head};
        match head(bytes) {
            Some(Head::Named(COLONY_SCHEMA)) => {}
            Some(Head::Named(schema)) => anyhow::bail!("colony save schema {schema} is not {COLONY_SCHEMA}: start a fresh world"),
            Some(Head::Positional(tag)) => anyhow::bail!("{}", cubarium_voxel::statecodec::positional_refusal("colony", tag)),
            None => anyhow::bail!("not a colony save"),
        }
        let save: ColonySaveIn =
            cubarium_voxel::statecodec::decode(bytes).map_err(|e| anyhow::anyhow!("the colony save does not read: {e}"))?;
        // Every check before the first write, so a refusal leaves the world as it was.
        save.validate().map_err(|e| anyhow::anyhow!("invalid colony save — {e}"))?;
        // A colonist whose body no longer stands died while no colony codec was installed (a
        // tool that loaded and stepped the world without the colony layer saves its bytes back
        // unchanged): a dead colonist. Its record and its claims are dropped, and counted
        // (`ColonyPass::dropped_on_load`), not refused (the parent's call, ASTRA-FIX-1).
        let mut placed = Vec::with_capacity(save.bodies.len());
        let mut gone = Vec::new();
        for r in &save.bodies {
            match world.resource::<IdIndex>().get(r.id) {
                Some(e) => placed.push((r, e)),
                None => gone.push(r.id),
            }
        }
        if !gone.is_empty() {
            eprintln!("colony: dropped {} colonist records whose bodies no longer stand ({gone:?}), and their claims", gone.len());
        }
        for (r, e) in placed {
            world.entity_mut(e).insert((r.colonist, r.job, r.carry, r.needs));
        }
        world.get_resource_or_insert_with(ColonyPass::default).dropped_on_load += gone.len() as u32;
        world.insert_resource(save.ids);
        world.insert_resource(save.items);
        world.insert_resource(Stores(
            save.stores.into_iter().map(|s| Store { id: s.id, colony: s.colony, building: s.building, held: s.held.into_iter().collect() }).collect(),
        ));
        world.insert_resource(save.buildings);
        // A claim on an animal that no longer stands (one that died while no codec was
        // installed) is released too (ASTRA-FIX-2 D1: a claim is a live reservation).
        let stands = |id: u64| world.resource::<IdIndex>().get(id).is_some();
        let claims: BTreeMap<Target, u64> =
            save.claims.into_iter().filter(|&(t, by)| !gone.contains(&by) && !matches!(t, Target::Animal(a) if !stands(a))).collect();
        world.insert_resource(Claims(claims));
        Ok(())
    }

    /// ASTRA-FIX-2 D1: the claims of, and on, bodies that left.
    fn departed(&self, world: &mut EcsWorld, ids: &[u64]) {
        if let Some(mut claims) = world.get_resource_mut::<Claims>() {
            claims.release(ids);
        }
    }

    /// ECS-C-TESTS-6 (Astra's Phase C note: a departure hands the carry to a stock that stays):
    /// a colonist leaving for good with a load sets it down where it stood, a loose item with
    /// the colony's next record id, so the items' mass is kept. A lift keeps its carry instead.
    fn leaving(&self, world: &mut EcsWorld, ids: &[u64]) {
        let set_down: Vec<(Load, [f64; 3])> = {
            let index = world.resource::<IdIndex>();
            ids.iter()
                .filter_map(|&id| {
                    let e = world.entity(index.get(id)?);
                    let load = e.get::<Carry>()?.load?;
                    let p = e.get::<Body>()?.0.pose;
                    Some((load, [p.x, p.y_m, p.z]))
                })
                .collect()
        };
        for (load, at) in set_down {
            let id = {
                let mut ids = world.get_resource_or_insert_with(ColonyIds::default);
                let id = ids.next;
                ids.next = id.checked_add(1).expect("the colony's record ids are spent");
                id
            };
            // Ids only rise, so the item goes last: the list stays in id order.
            world.get_resource_or_insert_with(Items::default).0.push(LooseItem { id, load, at });
        }
    }

    /// ASTRA-FIX-2 D2: a lifted colonist's components (its claims are released when it
    /// departs: it is off the world).
    fn lift(&self, world: &EcsWorld, ids: &[u64]) -> Option<Vec<u8>> {
        let index = world.resource::<IdIndex>();
        let records: Vec<BodyRecord> = ids
            .iter()
            .filter_map(|&id| {
                let e = world.entity(index.get(id)?);
                Some(BodyRecord { id, colonist: *e.get::<Colonist>()?, job: *e.get::<Job>()?, carry: *e.get::<Carry>()?, needs: *e.get::<Needs>()? })
            })
            .collect();
        (!records.is_empty()).then(|| cubarium_voxel::statecodec::encode(&records))
    }

    /// ASTRA-FIX-2 D2: the lifted colonists' components back on their entities.
    fn reenter(&self, world: &mut EcsWorld, bytes: &[u8]) -> anyhow::Result<()> {
        let records: Vec<BodyRecord> =
            cubarium_voxel::statecodec::decode(bytes).map_err(|e| anyhow::anyhow!("lifted colonist records do not read: {e}"))?;
        for r in records {
            let e = world.resource::<IdIndex>().get(r.id).ok_or_else(|| anyhow::anyhow!("lifted colonist {} has no entity", r.id))?;
            world.entity_mut(e).insert((r.colonist, r.job, r.carry, r.needs));
        }
        Ok(())
    }
}
