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
//! - the colony pass ([`ColonyParam::step`]), which the sim runs in `TickPhase::Colony`,
//!   between the controllers' decisions (the animals' reads) and the act. It reads the
//!   colonists and changes nothing; jobs will set their bodies' held actions there.
//!
//! Determinism: everything saved is written in id order (bodies by animal id, records by
//! their own ids, claims by target); nothing is keyed by `Entity`.
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy_ecs::prelude::{Component, Resource};
use bevy_ecs::system::{Query, ResMut, SystemParam};
use bevy_ecs::world::World as EcsWorld;
use cubarium_voxel_fauna::ecs::{AnimalId, IdIndex, Roster};
use cubarium_voxel_fauna::{Fauna, SaveExt};
use serde::{Deserialize, Serialize};

/// The name the colony's state is saved under in the animal layer's snapshot.
pub const SAVE_NAME: &str = "colony";

/// The colony save's own layout tag. Another is refused: always fresh, never migrate.
pub const COLONY_SCHEMA: u32 = 1;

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
/// sleep (roadmap §5); until then every colonist is idle and its lineage's rules drive it.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub enum Job {
    #[default]
    Idle,
}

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
    /// Every claim held by, or on, one of `ids` (rising) released.
    fn release(&mut self, ids: &[u64]) {
        let has = |id: u64| ids.binary_search(&id).is_ok();
        self.0.retain(|t, by| !has(*by) && !matches!(*t, Target::Animal(a) if has(a)));
    }
}

/// What the last colony pass saw. Session state, not saved.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColonyPass {
    /// Passes run in this session.
    pub runs: u64,
    /// Colonists the last pass read (a body the tick removed before the pass still counts
    /// until the barrier despawns it).
    pub colonists: u32,
    /// Colonist records the load dropped because their bodies no longer stand (a colonist
    /// that died while no colony codec was installed: the parent's call, ASTRA-FIX-1).
    pub dropped_on_load: u32,
}

// ------------------------------------------------------------------ the pass

/// **The colony pass's reads and writes**: the colonists' components and the pass record.
/// The sim's `TickPhase::Colony` system takes it; the one-thread overlapped tick calls
/// [`ColonyParam::step`] inline at the same point.
#[derive(SystemParam)]
pub struct ColonyParam<'w, 's> {
    colonists: Query<'w, 's, (&'static Colonist, &'static Job, &'static Carry, &'static Needs)>,
    pass: ResMut<'w, ColonyPass>,
}

impl ColonyParam<'_, '_> {
    /// One pass, after the controllers decided and before the act: reads every colonist. A no-op for the world: no job sets a held action yet. (Jobs that write will
    /// walk the bodies in id order, `IdIndex`, as every serial stage does.)
    pub fn step(&mut self) {
        let seen = self.colonists.iter().count();
        self.pass.runs += 1;
        self.pass.colonists = seen as u32;
    }
}

/// The colony pass as a system.
pub fn sys_colony(mut colony: ColonyParam) {
    colony.step();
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

#[derive(Serialize)]
struct ColonySave {
    schema: u32,
    bodies: Vec<BodyRecord>,
    ids: ColonyIds,
    items: Items,
    stores: Stores,
    buildings: Buildings,
    claims: Claims,
}

/// [`ColonySave`] as read (its layout: postcard writes a map as its entries in order), with
/// each map still a list of entries, so a key written twice or out of order is seen and
/// refused ([`ColonySaveIn::validate`]) rather than collapsed to its last value.
#[derive(Deserialize)]
struct ColonySaveIn {
    _schema: u32,
    bodies: Vec<BodyRecord>,
    ids: ColonyIds,
    items: Items,
    stores: Vec<StoreIn>,
    buildings: Buildings,
    claims: Vec<(Target, u64)>,
}

/// [`Store`] as read: its `held` a list of entries.
#[derive(Deserialize)]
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
        let save = ColonySave { schema: COLONY_SCHEMA, bodies, ids, items, stores, buildings, claims };
        Some(postcard::to_stdvec(&save).expect("the colony state always serializes"))
    }

    fn load(&self, world: &mut EcsWorld, bytes: &[u8]) -> anyhow::Result<()> {
        let (schema, _): (u32, &[u8]) = postcard::take_from_bytes(bytes).map_err(|e| anyhow::anyhow!("not a colony save: {e}"))?;
        if schema != COLONY_SCHEMA {
            anyhow::bail!("colony save schema {schema} is not {COLONY_SCHEMA}: start a fresh world");
        }
        let save: ColonySaveIn = postcard::from_bytes(bytes).map_err(|e| anyhow::anyhow!("the colony save does not read: {e}"))?;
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
        (!records.is_empty()).then(|| postcard::to_stdvec(&records).expect("colonist records always serialize"))
    }

    /// ASTRA-FIX-2 D2: the lifted colonists' components back on their entities.
    fn reenter(&self, world: &mut EcsWorld, bytes: &[u8]) -> anyhow::Result<()> {
        let records: Vec<BodyRecord> = postcard::from_bytes(bytes).map_err(|e| anyhow::anyhow!("lifted colonist records do not read: {e}"))?;
        for r in records {
            let e = world.resource::<IdIndex>().get(r.id).ok_or_else(|| anyhow::anyhow!("lifted colonist {} has no entity", r.id))?;
            world.entity_mut(e).insert((r.colonist, r.job, r.carry, r.needs));
        }
        Ok(())
    }
}
