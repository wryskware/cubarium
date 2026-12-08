//! **The Commit phase** (colony P1 §2.1.3–4, §2.10; Astra 1, 3, 4, 20): where every colony
//! write lands, after the barrier and before the clock and the observers, on every schedule.
//!
//! [`commit`] runs once a tick (`TickPhase::Commit`, the sim's exclusive `sys_colony_commit`):
//! 1. **This tick's requests** ([`crate::ops::ColonyRequests`]), in op-id order — which is
//!    `(colonist, sequence)` order — in one animal-layer lane (`colony_lane`), so a feed reaches
//!    a stomach. Wildlife has eaten, drunk and been spawned or despawned already: the colony
//!    takes what is left (§2.3.4).
//! 2. **The terrain flush**: when terrain ops wait and the world's tick is the edit period's
//!    phase tick (TICK-TAILS, `cubarium_voxel::cadence::COLONY_FLUSH`), the queue is walked in op-id order and each op checked; at most
//!    `flush_max_cells` cells in at most `flush_max_chunks` edit chunks go into **one**
//!    `World::apply_batch`; the rest wait. The next flush is a period later, on the tick clock.
//!
//! **The transaction rule.** Each op is checked — its colonist still stands and still holds the
//! job generation it asked under; its cell in range and of the material it expects; no animal
//! in a cell turning solid (deferred, then refused after `occupied_retry_s`); no standing water
//! in a cell being filled — and then applied **whole**: the world write, the debit and the
//! credit together, and **one** receipt. A refused op's stock goes back to its colonist's hands
//! if it stands with room, else loose at the op's site. `apply_batch` reports only aggregate
//! counts and skips cells out of range, so the checks are made here, before the batch, and what
//! the world actually did is read off it around the batch (`ColonyLedger::world_delta`).
//!
//! **What a dug face held is kept** (§2.11, Astra 7). Before a removal is written, the cell's
//! face is excavated (FLORA-TAKE's `excavate`, booked the plants' `colony_*_out` and the
//! colony's `from_flora`): the parcel rides with the cells stock. A fill excavates the face it
//! covers and hands that parcel back onto the new top face (`return_from_colony`, through
//! `deposit_recycled`). Every face the flush makes is marked exposed, so the plants' lazy
//! provisioning never seeds mineral on it: a fresh hole is bare.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::{Entity, With};
use bevy_ecs::world::World as EcsWorld;
use cubarium_voxel::edit_log::chunk_of;
use cubarium_voxel::{CellEdit, Material, World};
use cubarium_voxel_fauna::ecs::{AnimalId, ColonyLane, Roster};
use cubarium_voxel_fauna::{FaunaConfig, FaunaCore, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::{Flora, Site, Taken};

use crate::jobs::{self, Job};
use crate::ops::{Amounts, ColonyRequests, CommitPass, Op, OpId, Outcome, Receipt, Reject, Request};
use crate::stock::{Cell, Held, Stock};
use crate::{Carry, Colonist, ColonyState};

/// The colonists' bodies as the Commit sees them.
pub trait CommitBodies {
    /// Body `id`'s position (metres `[x, y, z]`) when it stands.
    fn at(&self, id: u64) -> Option<[f64; 3]>;
    /// Feed body `id` from colony stock (zero outside the lane).
    fn feed(&mut self, id: u64, food: cubarium_voxel_fauna::Food, amount: Taken) -> Taken;
    fn equip_spear(&mut self, _id: u64) {}
    fn feed_raw(&mut self, id: u64, amount: Taken) -> Taken {
        self.feed(id, cubarium_voxel_fauna::Food::Carrion, amount)
    }
    /// Body `id`'s body, organic units (FOOD-STAPLE: a gatherer's load is a share of it); `None`
    /// outside the lane, which is where every take commits.
    fn body_organic(&self, _id: u64) -> Option<f64> {
        None
    }
    /// Whether a body's disc and height are in cell `c` (the flush's occupancy check; never
    /// inside the lane, which carries no terrain op).
    fn occupied(&self, _c: Cell, _v: f64, _wrap: cubarium_voxel::WrapM, _to: Material) -> bool {
        false
    }
    /// LATRINE: body `id`'s bowel into the soil at `site` (its own face with `None`); what it
    /// held (zero outside the lane).
    fn void_bowel(&mut self, _id: u64, _flora: &mut Flora, _site: Option<Site>) -> Taken {
        Taken::default()
    }
    /// CISTERN-2: body `id` drinks at most `m3` m³, what it is short of water at most; what it
    /// drank (zero outside the lane).
    fn drink(&mut self, _id: u64, _m3: f64) -> f64 {
        0.0
    }
    /// CISTERN-2: body `id`'s thirst, m³ short of water (`None` outside the lane, or for a body
    /// with no thirst).
    fn thirst_m3(&self, _id: u64) -> Option<f64> {
        None
    }
    /// REMAINS: dead body `id`'s face and the organic matter it still holds, while its record
    /// stands (`None` outside the lane, and for a body that is gone).
    fn remains_at(&self, _id: u64) -> Option<(Site, f64)> {
        None
    }
    /// REMAINS: a butcher's cut, `want` organic matter off dead body `id`, out of the animal
    /// layer (its `butchered_out`); what it took (zero outside the lane).
    fn take_remains(&mut self, _id: u64, _want: f64) -> Taken {
        Taken::default()
    }
}

impl CommitBodies for ColonyLane<'_, '_> {
    fn at(&self, id: u64) -> Option<[f64; 3]> {
        self.body(id).map(|a| [a.pose.x, a.pose.y_m, a.pose.z])
    }

    fn feed(&mut self, id: u64, food: cubarium_voxel_fauna::Food, amount: Taken) -> Taken {
        ColonyLane::feed(self, id, food, amount)
    }

    fn equip_spear(&mut self, id: u64) { ColonyLane::equip_spear(self, id); }
    fn feed_raw(&mut self, id: u64, amount: Taken) -> Taken { ColonyLane::feed_raw(self, id, amount) }

    fn body_organic(&self, id: u64) -> Option<f64> {
        self.body(id).map(|a| a.body)
    }

    fn void_bowel(&mut self, id: u64, flora: &mut Flora, site: Option<Site>) -> Taken {
        ColonyLane::void_bowel(self, id, flora, site)
    }

    fn remains_at(&self, id: u64) -> Option<(Site, f64)> {
        self.remains(id).map(|r| (r.site, r.held.organic))
    }

    fn take_remains(&mut self, id: u64, want: f64) -> Taken {
        ColonyLane::take_remains(self, id, want)
    }

    fn drink(&mut self, id: u64, m3: f64) -> f64 {
        ColonyLane::drink(self, id, m3)
    }

    fn thirst_m3(&self, id: u64) -> Option<f64> {
        ColonyLane::thirst_m3(self, id)
    }
}

/// One body's box for the occupancy check: its disc and its height.
#[derive(Clone, Copy, Debug)]
struct Occupant {
    #[allow(dead_code, reason = "named in the occupancy deferral's debug output")]
    id: u64,
    x: f64,
    z: f64,
    y0: f64,
    y1: f64,
    r: f64,
    passes_doors: bool,
}

/// No bodies: the wear pass's (it writes no stock to a colonist's hands).
struct NoBodies;

impl CommitBodies for NoBodies {
    fn at(&self, _id: u64) -> Option<[f64; 3]> {
        None
    }

    fn feed(&mut self, _id: u64, _food: cubarium_voxel_fauna::Food, _amount: Taken) -> Taken {
        Taken::default()
    }
}

/// The roster after the barrier: positions, and boxes for the occupancy check.
struct RosterBodies {
    at: BTreeMap<u64, [f64; 3]>,
    boxes: Vec<Occupant>,
}

impl CommitBodies for RosterBodies {
    fn at(&self, id: u64) -> Option<[f64; 3]> {
        self.at.get(&id).copied()
    }

    fn feed(&mut self, _id: u64, _food: cubarium_voxel_fauna::Food, _amount: Taken) -> Taken {
        Taken::default()
    }

    fn occupied(&self, c: Cell, v: f64, wrap: cubarium_voxel::WrapM, to: Material) -> bool {
        occupied(&self.boxes, c, v, wrap, to)
    }
}

/// **What a commit arm works with**: the world, the plants, the colony's state, the colonists'
/// carries and job generations (taken off their components for the Commit), their bodies, the
/// config and the tick.
pub struct CommitCx<'a> {
    pub world: &'a mut World,
    pub flora: &'a mut Flora,
    pub state: &'a mut ColonyState,
    pub carries: &'a mut BTreeMap<u64, Carry>,
    pub generations: &'a BTreeMap<u64, u32>,
    pub bodies: &'a mut dyn CommitBodies,
    pub config: &'a FaunaConfig,
    pub tick: u64,
}

impl CommitCx<'_> {
    pub fn knobs(&self) -> &SettlementConfig {
        &self.config.settlement
    }

    fn wrap(&self) -> cubarium_voxel::WrapM {
        self.world.config().wrap_m()
    }

    /// Whether colonist `by` (when there is one) stands within reach of `at`.
    pub fn in_reach(&self, by: Option<u64>, at: [f64; 3]) -> bool {
        let Some(by) = by else { return true };
        let Some(p) = self.bodies.at(by) else { return false };
        let reach = self.knobs().reach_m;
        let (dx, dz) = crate::route::wrapped(p[0], p[2], at[0], at[2], self.wrap());
        dx.hypot(dz) <= reach * 1.5 + 1e-9 && (p[1] - at[1]).abs() <= 2.0 * reach.max(0.25) + 1e-9
    }

    /// **`held` back to an owner**: colonist `by`'s hands when it stands with room (empty, or
    /// the same kind: merged), else a loose item at `at` (the stock keeps its id).
    pub fn give_back(&mut self, by: Option<u64>, held: Held, at: [f64; 3]) -> StockOwner {
        if let Some(by) = by
            && self.bodies.at(by).is_some()
            && let Some(carry) = self.carries.get_mut(&by)
        {
            match carry.load.as_mut() {
                None => {
                    let id = held.id;
                    carry.load = Some(held);
                    return StockOwner::Carry(id);
                }
                Some(h) if h.stock.key() == held.stock.key() => {
                    let id = h.id;
                    h.stock.merge(held.stock).expect("one key");
                    return StockOwner::Carry(id);
                }
                Some(_) => {}
            }
        }
        let id = held.id;
        self.state.put_loose(held, at);
        StockOwner::Loose(id)
    }

    /// A new stock id.
    pub fn new_id(&mut self) -> u64 {
        self.state.ids.take()
    }
}

/// Where [`CommitCx::give_back`] put a stock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StockOwner {
    Carry(u64),
    Loose(u64),
}

impl StockOwner {
    pub fn id(self) -> u64 {
        match self {
            StockOwner::Carry(id) | StockOwner::Loose(id) => id,
        }
    }
}

/// **The colony's Commit** (module note) on the Sim's world `ecs` (the animal layer's), with the
/// voxel world and the plants taken out of it for the call.
pub fn commit(ecs: &mut EcsWorld, world: &mut World, flora: &mut Flora) {
    let Some(mut state) = ecs.remove_resource::<ColonyState>() else { return };
    let requests = ecs.get_resource_mut::<ColonyRequests>().map(|mut r| std::mem::take(&mut r.0)).unwrap_or_default();
    let tick = world.tick();
    let period = ecs.resource::<FaunaCore>().config().settlement.edit_period_ticks(TICK_HZ);
    // TICK-TAILS: the flush and the wear each on their own phase (`cubarium_voxel::cadence`), off
    // the other periodic pieces' ticks.
    use cubarium_voxel::cadence::{COLONY_FLUSH, WEAR, next_on_phase, on_phase};
    let flush_due = !state.pending.queue.is_empty() && on_phase(tick, period, COLONY_FLUSH);
    // WALL-MATERIALS: the wear pass over the built walls, on its own clock.
    let wear_due = on_phase(tick, crate::wear::period_ticks(&ecs.resource::<FaunaCore>().config().settlement), WEAR)
        && state.buildings.0.iter().any(|b| b.cells.iter().any(|c| c.built && c.material.is_wall()));
    if !state.is_empty() {
        state.pending.next_flush_tick = next_on_phase(tick, period, COLONY_FLUSH);
    }
    let mut pass = CommitPass { runs: ecs.get_resource::<CommitPass>().map_or(0, |p| p.runs) + 1, ..CommitPass::default() };
    if requests.is_empty() && !flush_due && !wear_due {
        pass.backlog = state.pending.queue.len() as u32;
        ecs.insert_resource(state);
        ecs.insert_resource(pass);
        crate::marks::publish(ecs, &world.view());
        return;
    }
    let config = ecs.resource::<FaunaCore>().shared_config();
    // The colonists' carries and generations, off their components for the Commit.
    let mut entities: BTreeMap<u64, Entity> = BTreeMap::new();
    let mut carries: BTreeMap<u64, Carry> = BTreeMap::new();
    let mut generations: BTreeMap<u64, u32> = BTreeMap::new();
    {
        let mut q = ecs.query_filtered::<(Entity, &AnimalId, &Job, &mut Carry), With<Colonist>>();
        for (e, id, job, mut carry) in q.iter_mut(ecs) {
            entities.insert(id.0, e);
            generations.insert(id.0, job.generation);
            carries.insert(id.0, std::mem::take(&mut *carry));
        }
    }
    if !requests.is_empty() {
        cubarium_voxel_fauna::ecs::colony_lane(ecs, |lane| {
            let mut cx = CommitCx { world, flora, state: &mut state, carries: &mut carries, generations: &generations, bodies: lane, config: &config, tick };
            for id in requests {
                commit_one(&mut cx, id, &mut pass);
            }
        });
    }
    if flush_due {
        let mut bodies = roster_bodies(ecs, &config);
        let mut cx = CommitCx { world, flora, state: &mut state, carries: &mut carries, generations: &generations, bodies: &mut bodies, config: &config, tick };
        flush(&mut cx, &mut pass);
    }
    if wear_due {
        let mut bodies = NoBodies;
        let mut cx = CommitCx { world, flora, state: &mut state, carries: &mut carries, generations: &generations, bodies: &mut bodies, config: &config, tick };
        crate::wear::pass(&mut cx);
    }
    for (id, carry) in carries {
        if let Some(&e) = entities.get(&id)
            && let Some(mut c) = ecs.get_mut::<Carry>(e)
        {
            *c = carry;
        }
    }
    pass.backlog = state.pending.queue.len() as u32;
    ecs.insert_resource(state);
    ecs.insert_resource(pass);
    crate::marks::publish(ecs, &world.view());
}

/// The roster's bodies, after the barrier: positions and boxes.
fn roster_bodies(ecs: &EcsWorld, config: &FaunaConfig) -> RosterBodies {
    let animals = ecs.resource::<Roster>().animals();
    let mut at = BTreeMap::new();
    let mut boxes = Vec::with_capacity(animals.len());
    for a in animals {
        at.insert(a.id, [a.pose.x, a.pose.y_m, a.pose.z]);
        if let Some(b) = cubarium_voxel_fauna::body_of(config, a) {
            boxes.push(Occupant { passes_doors: a.founder.is_some_and(cubarium_voxel_fauna::Founder::passes_doors), id: a.id, x: a.pose.x, z: a.pose.z, y0: a.pose.y_m, y1: a.pose.y_m + b.height_m, r: b.footprint_radius() });
        }
    }
    RosterBodies { at, boxes }
}

/// The checks every op shares: its colonist stands and holds its generation.
fn claimant_ok(cx: &CommitCx<'_>, op: &Op) -> Result<(), Reject> {
    let Some(c) = op.colonist else { return Ok(()) };
    if cx.bodies.at(c).is_none() {
        return Err(Reject::ClaimantGone);
    }
    if cx.generations.get(&c) != Some(&op.generation) {
        return Err(Reject::StaleJob);
    }
    Ok(())
}

/// **Settle `op`** with `outcome`: a refused op's stock back to an owner; one receipt.
pub(crate) fn settle(state_cx: &mut CommitCx<'_>, mut op: Op, outcome: Outcome) {
    // A refused op's whole stock, or what a committed arm left behind (a fill's supply of more
    // than one cell), returns: nothing is lost. (DIG-CLOSE: the stock was once taken inside a
    // tuple matched only for a refusal, so a committed dump of a two-cell load dropped its
    // second cell and that cell's parcels.)
    if let Some(held) = op.stock.take() {
        state_cx.give_back(op.colonist, held, op.at);
    }
    state_cx.state.receipts.0.insert(op.id, Receipt { op: op.id, colonist: op.colonist, tick: state_cx.tick, outcome });
}

/// One non-terrain op: checked, applied whole or refused, its receipt written.
fn commit_one(cx: &mut CommitCx<'_>, id: OpId, pass: &mut CommitPass) {
    let Some(mut op) = cx.state.ops.0.remove(&id) else { return };
    let outcome = match claimant_ok(cx, &op) {
        Err(why) => Outcome::Rejected(why),
        Ok(()) => dispatch(cx, &mut op),
    };
    match outcome {
        Outcome::Committed(_) => pass.committed += 1,
        Outcome::Rejected(_) => pass.rejected += 1,
    }
    settle(cx, op, outcome);
}

/// **The dispatcher**: one arm per [`Request`] variant. CONTRACT implements the stock moves
/// (`SetDown`, `StoreIn`, `StoreOut`, `Feed`, `Supply`; the generic `Cell` op is the flush's);
/// the rest are their job slices' (`jobs::<kind>::commit_*`).
fn dispatch(cx: &mut CommitCx<'_>, op: &mut Op) -> Outcome {
    match op.request.clone() {
        Request::Take { .. } => jobs::gather::commit_take(cx, op),
        Request::Fell { .. } => jobs::fell::commit_fell(cx, op),
        Request::Butcher { .. } => jobs::butcher::commit_butcher(cx, op),
        Request::Return { .. } => jobs::dig::commit_return(cx, op),
        Request::SetDown => set_down(cx, op),
        Request::StoreIn { store } => store_in(cx, op, store),
        Request::Equip { store } => jobs::craft::equip(cx, op, store),
        Request::DrawCistern { building, want } => jobs::craft::draw_cistern(cx, op, building, want),
        Request::Stage { building } => jobs::craft::stage(cx, op, building),
        Request::Make { building } => jobs::craft::make(cx, op, building),
        Request::StoreOut { store, key, want } => store_out(cx, op, store, key, want),
        Request::Feed { store, key } => feed(cx, op, store, key),
        Request::Supply { blueprint, cell } => supply(cx, op, blueprint, cell),
        Request::Relieve { latrine } => jobs::relieve::commit_relieve(cx, op, latrine),
        Request::Draw { cell, want } => jobs::fetch::commit_draw(cx, op, cell, want),
        Request::Pour { cistern } => jobs::fetch::commit_pour(cx, op, cistern),
        Request::Drink { from } => jobs::drink::commit_drink(cx, op, from),
        // A terrain op commits only in the flush (its credit side: `credit_cell`,
        // `jobs::dig::commit_dig` and `commit_dump`, `jobs::build::commit_build`).
        Request::Cell { .. } | Request::Dig { .. } | Request::Dump { .. } | Request::Build { .. } => Outcome::Rejected(Reject::Unsupported),
    }
}

fn set_down(cx: &mut CommitCx<'_>, op: &mut Op) -> Outcome {
    let Some(held) = op.stock.take() else { return Outcome::Rejected(Reject::WrongStock) };
    let taken = held.stock.taken(cx.flora.config());
    let id = held.id;
    cx.state.put_loose(held, op.at);
    Outcome::Committed(Amounts { taken, stock: Some(id), ..Amounts::default() })
}

fn store_in(cx: &mut CommitCx<'_>, op: &mut Op, store: u64) -> Outcome {
    let Some(at) = cx.state.stores.get(store).map(|s| s.at) else { return Outcome::Rejected(Reject::TargetGone) };
    if !cx.in_reach(op.colonist, at) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    let Some(held) = op.stock.as_ref() else { return Outcome::Rejected(Reject::WrongStock) };
    let items = held.stock.qty();
    let room = crate::assign::store_room(cx.state, store, op.colonist, held.stock.measure());
    if items > room + 1e-9 {
        return Outcome::Rejected(Reject::NoRoom);
    }
    let held = op.stock.take().expect("checked");
    let taken = held.stock.taken(cx.flora.config());
    let s = cx.state.stores.get_mut(store).expect("checked");
    let key = held.stock.key();
    let lot = match s.lots.binary_search_by_key(&key, |h| h.stock.key()) {
        Ok(k) => {
            s.lots[k].stock.merge(held.stock).expect("one key");
            s.lots[k].id
        }
        Err(k) => {
            let id = held.id;
            s.lots.insert(k, held);
            id
        }
    };
    if let Some(c) = op.colonist {
        cx.state.reservations.0.remove(&c);
    }
    Outcome::Committed(Amounts { taken, stock: Some(lot), ..Amounts::default() })
}

pub(crate) fn store_out(cx: &mut CommitCx<'_>, op: &mut Op, store: u64, key: crate::stock::LotKey, want: f64) -> Outcome {
    let Some(s) = cx.state.stores.get(store) else { return Outcome::Rejected(Reject::TargetGone) };
    let at = s.at;
    if s.lot(key).is_none() {
        return Outcome::Rejected(Reject::TargetGone);
    }
    if !cx.in_reach(op.colonist, at) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    let Some(by) = op.colonist else { return Outcome::Rejected(Reject::ClaimantGone) };
    if cx.carries.get(&by).and_then(|c| c.load.as_ref()).is_some_and(|h| h.stock.key() != key) {
        return Outcome::Rejected(Reject::NoRoom);
    }
    let new_id = cx.state.ids.take();
    let s = cx.state.stores.get_mut(store).expect("checked");
    let k = s.lots.binary_search_by_key(&key, |h| h.stock.key()).expect("checked");
    let Some(part) = s.lots[k].stock.split(want) else { return Outcome::Rejected(Reject::WrongStock) };
    if s.lots[k].stock.is_empty() {
        s.lots.remove(k);
    }
    let taken = part.taken(cx.flora.config());
    let owner = cx.give_back(Some(by), Held { id: new_id, stock: part }, op.at);
    Outcome::Committed(Amounts { taken, stock: Some(owner.id()), ..Amounts::default() })
}

fn feed(cx: &mut CommitCx<'_>, op: &mut Op, store: u64, key: crate::stock::LotKey) -> Outcome {
    let Some(by) = op.colonist else { return Outcome::Rejected(Reject::ClaimantGone) };
    let Some(s) = cx.state.stores.get(store) else { return Outcome::Rejected(Reject::TargetGone) };
    let at = s.at;
    let Some(lot) = s.lot(key) else { return Outcome::Rejected(Reject::NotFood) };
    if !cx.in_reach(Some(by), at) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    // The lot's class lots, in order: a bio lot is one; a meal its parts.
    let parts: Vec<(usize, crate::stock::BioFood, Taken)> = match &lot.stock {
        Stock::Bio { food, amount } => vec![(0, *food, *amount)],
        Stock::Meal { parts, .. } => parts.iter().enumerate().map(|(i, l)| (i, l.food, l.amount)).collect(),
        _ => Vec::new(),
    };
    if parts.iter().all(|(_, f, _)| f.gut().is_none()) {
        return Outcome::Rejected(Reject::NotFood);
    }
    let mut took = Taken::default();
    let mut eaten: Vec<(usize, Taken)> = Vec::new();
    for (i, food, amount) in parts {
        let Some(gut) = food.gut() else { continue };
        let t = if key == crate::LotKey::Bio(crate::BioFood::Meat) { cx.bodies.feed_raw(by, amount) } else { cx.bodies.feed(by, gut, amount) };
        if t.organic > 0.0 || t.mineral > 0.0 || t.energy > 0.0 {
            took.organic += t.organic;
            took.mineral += t.mineral;
            took.energy += t.energy;
            eaten.push((i, t));
        }
    }
    if eaten.is_empty() {
        return Outcome::Rejected(Reject::NoRoom);
    }
    // The lot less exactly what the stomach took (the fauna books the same numbers).
    let sub = |a: &mut Taken, t: Taken| {
        a.organic = (a.organic - t.organic).max(0.0);
        a.mineral = (a.mineral - t.mineral).max(0.0);
        a.energy = (a.energy - t.energy).max(0.0);
    };
    let s = cx.state.stores.get_mut(store).expect("checked");
    let k = s.lots.binary_search_by_key(&key, |h| h.stock.key()).expect("checked");
    match &mut s.lots[k].stock {
        Stock::Bio { amount, .. } => sub(amount, eaten[0].1),
        Stock::Meal { parts, .. } => {
            for (i, t) in &eaten {
                sub(&mut parts[*i].amount, *t);
            }
        }
        _ => {}
    }
    if s.lots[k].stock.is_empty() {
        s.lots.remove(k);
    }
    cx.state.ledger.eaten(took);
    Outcome::Committed(Amounts { taken: took, ..Amounts::default() })
}

fn supply(cx: &mut CommitCx<'_>, op: &mut Op, blueprint: u64, cell: Cell) -> Outcome {
    let v = cx.world.config().voxel_m;
    let at = [(f64::from(cell[0]) + 0.5) * v, f64::from(cell[1]) * v, (f64::from(cell[2]) + 0.5) * v];
    let Some(b) = cx.state.buildings.get(blueprint) else { return Outcome::Rejected(Reject::TargetGone) };
    let Some(c) = b.cell(cell) else { return Outcome::Rejected(Reject::TargetGone) };
    if c.built {
        return Outcome::Rejected(Reject::TargetGone);
    }
    let Some(held) = op.stock.as_ref() else { return Outcome::Rejected(Reject::WrongStock) };
    // CRAFT-SIM: a short part's lot goes to the part (`crate::buildings::SitePart`), what it
    // lacks of it; the rest back to the hands.
    if let Some(k) = b.parts.iter().position(|p| p.short().is_some_and(|(key, _)| key == held.stock.key())) {
        if !cx.in_reach(op.colonist, at) {
            return Outcome::Rejected(Reject::OutOfReach);
        }
        let lacking = b.parts[k].short().map_or(0.0, |(_, q)| q);
        let mut held = op.stock.take().expect("checked");
        let rest = if held.stock.qty() > lacking + 1e-12 {
            let part = held.stock.split(lacking).expect("a positive lack");
            let rest = std::mem::replace(&mut held.stock, part);
            Some(crate::Held { id: cx.state.ids.take(), stock: rest })
        } else {
            None
        };
        let p = &mut cx.state.buildings.get_mut(blueprint).expect("checked").parts[k];
        let id = match p.stock.as_mut() {
            Some(h) => {
                h.stock.merge(held.stock).expect("one key");
                h.id
            }
            None => {
                let id = held.id;
                p.stock = Some(held);
                id
            }
        };
        if let Some(rest) = rest {
            cx.give_back(op.colonist, rest, at);
        }
        return Outcome::Committed(Amounts { stock: Some(id), ..Amounts::default() });
    }
    if c.need.is_some_and(|(key, _)| key != held.stock.key()) || c.stock.as_ref().is_some_and(|h| h.stock.key() != held.stock.key()) {
        return Outcome::Rejected(Reject::WrongStock);
    }
    if !cx.in_reach(op.colonist, at) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    let held = op.stock.take().expect("checked");
    let taken = held.stock.taken(cx.flora.config());
    let c = cx.state.buildings.get_mut(blueprint).and_then(|b| b.cell_mut(cell)).expect("checked");
    let id = match c.stock.as_mut() {
        Some(h) => {
            h.stock.merge(held.stock).expect("one key");
            h.id
        }
        None => {
            let id = held.id;
            c.stock = Some(held);
            id
        }
    };
    Outcome::Committed(Amounts { taken, stock: Some(id), ..Amounts::default() })
}

// ------------------------------------------------------------------ the terrain flush

/// **A terrain op's write**: its cell, the material it expects there and the one it writes.
/// The generic cell op says so itself; a job slice's (dig, dump, build) works it out from the
/// world and its records (`jobs::dig::shape`, `jobs::build::shape`), checking its own rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub cell: Cell,
    pub expect: Material,
    pub to: Material,
}

/// **What the flush wrote for one op**, for its credit side: the cell, its material before and
/// after (read off the world around the batch), and the dug face's parcel (a removal's,
/// excavated before the write; `None` for a fill).
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    pub cell: Cell,
    pub was: Material,
    pub now: Material,
    pub parcel: Option<cubarium_voxel_flora::DugParcel>,
}

/// One terrain op accepted into this flush.
struct Accepted {
    op: Op,
    shape: Shape,
}

/// Whether an animal's disc and height are in cell `c` (the short way round the world `wrap`).
/// Only a door fill ignores bodies whose lineage passes doors; walls and dumps block all.
fn occupied(boxes: &[Occupant], c: Cell, v: f64, wrap: cubarium_voxel::WrapM, to: Material) -> bool {
    let (y0, y1) = (f64::from(c[1]) * v, f64::from(c[1] + 1) * v);
    let (cx, cz) = ((f64::from(c[0]) + 0.5) * v, (f64::from(c[2]) + 0.5) * v);
    boxes.iter().any(|b| {
        if (to == Material::Door && b.passes_doors) || !(b.y0 < y1 && b.y1 > y0) {
            return false;
        }
        let (dx, dz) = crate::route::wrapped(cx, cz, b.x, b.z, wrap);
        let (qx, qz) = ((dx.abs() - 0.5 * v).max(0.0), (dz.abs() - 0.5 * v).max(0.0));
        qx.hypot(qz) < b.r
    })
}

/// **The terrain flush** (module note). Every terrain op — the generic cell op and the job
/// slices' dig, dump and build — goes through the same checks, the same caps and the same one
/// `apply_batch`; only its credit side is its own.
fn flush(cx: &mut CommitCx<'_>, pass: &mut CommitPass) {
    let knobs = *cx.knobs();
    let wc = cx.world.config().clone();
    let (v, wrap) = (wc.voxel_m, wc.wrap_m());
    let retry = SettlementConfig::ticks(knobs.occupied_retry_s, TICK_HZ);
    let queue = cx.state.pending.queue.clone();
    let mut accepted: Vec<Accepted> = Vec::new();
    let mut refused: Vec<(Op, Reject)> = Vec::new();
    let mut chunks: BTreeSet<u32> = BTreeSet::new();
    for id in queue {
        if accepted.len() as u32 >= knobs.flush_max_cells.max(1) {
            break;
        }
        let Some(op) = cx.state.ops.0.get(&id).cloned() else { continue };
        let mut why = claimant_ok(cx, &op).err();
        let shaped = match op.request.clone() {
            Request::Cell { cell, expect, to } => Ok(Shape { cell, expect, to }),
            Request::Build { .. } => jobs::build::shape(cx, &op),
            _ => jobs::dig::shape(cx, &op),
        };
        let shape = match shaped {
            Ok(s) => Some(s),
            Err(r) => {
                why = why.or(Some(r));
                None
            }
        };
        if let Some(Shape { cell, expect, to }) = shape {
            if why.is_none() && (cell[1] >= wc.height || cell[2] >= wc.depth || cell[0] >= wc.width) {
                why = Some(Reject::OutOfRange);
            }
            if why.is_none() && cx.world.view().material_at(i64::from(cell[0]), cell[1], cell[2]) != expect {
                why = Some(Reject::MaterialChanged);
            }
            if why.is_none() && to.is_solid() && cx.world.view().free_at(i64::from(cell[0]), cell[1], cell[2]) > 0.0 {
                why = Some(Reject::Flooded);
            }
            let generic_fill = matches!(op.request, Request::Cell { .. }) && to.is_solid();
            if why.is_none() && generic_fill && !op.stock.as_ref().is_some_and(|h| h.stock.cell_count().is_some_and(|(m, n)| m == to && n >= 1)) {
                why = Some(Reject::WrongStock);
            }
        }
        let (Some(shape), None) = (shape, why) else {
            let op = cx.state.ops.0.remove(&id).expect("listed");
            cx.state.pending.dequeue(id);
            refused.push((op, why.unwrap_or(Reject::WrongStock)));
            continue;
        };
        let Shape { cell, to, .. } = shape;
        let chunk = chunk_of(&wc, wc.index(i64::from(cell[0]), cell[1], cell[2]));
        if !chunks.contains(&chunk) && chunks.len() as u32 >= knobs.flush_max_chunks.max(1) {
            continue;
        }
        // An animal in a cell turning solid: wait, then refuse. (A body standing on a cell dug
        // out from under it falls to the floor below: the animal layer's terrain step.)
        // CISTERN-5: so too one in a cistern's pit while it is made (nobody is walled in), and
        // CISTERN-3: a dig deepening that pit under a body in it (nobody is trapped).
        if (to.is_solid() && (cx.bodies.occupied(cell, v, wrap, to) || jobs::build::walls_in(cx, &op, to))) || jobs::build::digs_under(cx, &op) {
            let op = cx.state.ops.0.get_mut(&id).expect("listed");
            let since = *op.deferred_since.get_or_insert(cx.tick);
            if cx.tick.saturating_sub(since) >= retry {
                let op = cx.state.ops.0.remove(&id).expect("listed");
                cx.state.pending.dequeue(id);
                refused.push((op, Reject::Occupied));
            } else {
                pass.deferred += 1;
            }
            continue;
        }
        chunks.insert(chunk);
        let op = cx.state.ops.0.remove(&id).expect("listed");
        cx.state.pending.dequeue(id);
        accepted.push(Accepted { op, shape });
    }
    for (op, why) in refused {
        pass.rejected += 1;
        settle(cx, op, Outcome::Rejected(why));
    }
    cx.state.pending.next_flush_tick =
        cubarium_voxel::cadence::next_on_phase(cx.tick, knobs.edit_period_ticks(TICK_HZ), cubarium_voxel::cadence::COLONY_FLUSH);
    pass.flushed = true;
    if accepted.is_empty() {
        return;
    }
    pass.chunks = chunks.len() as u32;
    pass.cells = accepted.len() as u32;
    // Before the write: each removal's face excavated (its parcel rides with the cells); each
    // fill's covered face excavated (handed back onto the new top after).
    let site = |c: Cell| Site { x: c[0], y: c[1], z: c[2] };
    let mut parcels: Vec<Option<cubarium_voxel_flora::DugParcel>> = Vec::with_capacity(accepted.len());
    let mut covered: Vec<Option<(Site, cubarium_voxel_flora::DugParcel)>> = Vec::with_capacity(accepted.len());
    for a in &accepted {
        let Shape { cell, expect, to } = a.shape;
        let p = expect.is_solid().then(|| cx.flora.excavate(site(cell)));
        let below = (to.is_solid() && cell[1] > 0).then(|| [cell[0], cell[1] - 1, cell[2]]);
        let c = below.filter(|b| cx.world.view().material_at(i64::from(b[0]), b[1], b[2]).is_solid()).map(|b| (site(b), cx.flora.excavate(site(b))));
        for got in p.iter().chain(c.as_ref().map(|(_, p)| p)) {
            cx.state.ledger.from_flora(got.total(cx.flora.config()));
        }
        parcels.push(p);
        covered.push(c);
    }
    // The write, and what the world shows changed.
    let before: Vec<Material> = accepted.iter().map(|a| cx.world.view().material_at(i64::from(a.shape.cell[0]), a.shape.cell[1], a.shape.cell[2])).collect();
    let edits: Vec<CellEdit> = accepted.iter().map(|a| CellEdit { x: i64::from(a.shape.cell[0]), y: a.shape.cell[1], z: a.shape.cell[2], material: a.shape.to }).collect();
    cx.world.apply_batch(&edits);
    let mut exposed: Vec<Site> = Vec::new();
    let mut after: Vec<Material> = Vec::with_capacity(accepted.len());
    for (a, was) in accepted.iter().zip(&before) {
        let c = a.shape.cell;
        let now = cx.world.view().material_at(i64::from(c[0]), c[1], c[2]);
        after.push(now);
        if now != *was {
            cx.state.ledger.world_delta[*was as usize] -= 1;
            cx.state.ledger.world_delta[now as usize] += 1;
        }
        let air_above = c[1] + 1 >= wc.height || !cx.world.view().material_at(i64::from(c[0]), c[1] + 1, c[2]).is_solid();
        if a.shape.to.is_solid() && air_above {
            exposed.push(site(c));
        }
        if !a.shape.to.is_solid() && c[1] > 0 && cx.world.view().material_at(i64::from(c[0]), c[1] - 1, c[2]).is_solid() {
            exposed.push(site([c[0], c[1] - 1, c[2]]));
        }
    }
    exposed.sort();
    exposed.dedup();
    cx.flora.expose(&exposed);
    // The debits and credits, and one receipt each.
    for (((a, parcel), cover), (was, now)) in accepted.into_iter().zip(parcels).zip(covered).zip(before.into_iter().zip(after)) {
        let Accepted { mut op, shape } = a;
        // The covered face's life, onto the new top face; DIRT-PILE: under a pile's cover it
        // rides dormant in the pile cell's embodied stock (`jobs::dig::commit_pile`).
        let covered = match cover {
            Some((_, p)) if shape.to == Material::DirtPile => Some(p),
            Some((_, p)) => {
                hand_back(cx, &mut op, site(shape.cell), p);
                None
            }
            None => None,
        };
        let written = Written { cell: shape.cell, was, now, parcel };
        let amounts = match op.request {
            Request::Dig { .. } => jobs::dig::commit_dig(cx, &mut op, &written),
            Request::Dump { .. } => jobs::dig::commit_dump(cx, &mut op, &written, covered),
            Request::Build { .. } => jobs::build::commit_build(cx, &mut op, &written),
            _ => credit_cell(cx, &mut op, &written),
        };
        pass.committed += 1;
        settle(cx, op, Outcome::Committed(amounts));
    }
}

/// **The generic cell op's credit side** (and a natural dig's and a dump's): a fill takes one
/// cell of the op's stock (its parcels back to the plants on the new top face), booked
/// `cells_to_world`; a removal makes a cells stock of what was there with the dug face's
/// parcel, into the claimant's hands (or loose on the cell's top), booked `cells_from_world`.
pub(crate) fn credit_cell(cx: &mut CommitCx<'_>, op: &mut Op, w: &Written) -> Amounts {
    let v = cx.world.config().voxel_m;
    let site = |c: Cell| Site { x: c[0], y: c[1], z: c[2] };
    let cell = w.cell;
    let at = [(f64::from(cell[0]) + 0.5) * v, (f64::from(cell[1]) + 1.0) * v, (f64::from(cell[2]) + 0.5) * v];
    let mut amounts = Amounts::default();
    if w.now.is_solid() && !w.was.is_solid() {
        let held = op.stock.as_mut().expect("checked: a fill has its stock");
        let one = held.stock.split(1.0).expect("checked: a cell of it");
        if held.stock.is_empty() {
            op.stock = None;
        }
        amounts.taken = one.taken(cx.flora.config());
        // A placed cell's parcels (none in a plain cell) go back to the plants on its top.
        if let Stock::Cells { parcels, .. } = one {
            for p in parcels {
                hand_back(cx, op, site(cell), p);
            }
        }
        cx.state.ledger.cells_to_world[w.now as usize] += 1;
        amounts.cells -= 1;
    }
    if w.was.is_solid() && !w.now.is_solid() {
        let parcels: Vec<_> = w.parcel.clone().into_iter().filter(|p| *p != cubarium_voxel_flora::DugParcel::default()).collect();
        let stock = Stock::Cells { material: w.was, count: 1, parcels };
        amounts.taken = stock.taken(cx.flora.config());
        let id = cx.new_id();
        let owner = cx.give_back(op.colonist, Held { id, stock }, at);
        cx.state.ledger.cells_from_world[w.was as usize] += 1;
        amounts.cells += 1;
        amounts.stock = Some(owner.id());
    }
    amounts
}

/// `parcel` handed back to the plants at `site` (`return_from_colony`, booked `to_flora`); a
/// refused one stays colony stock, loose on the site.
pub(crate) fn hand_back(cx: &mut CommitCx<'_>, op: &mut Op, site: Site, parcel: cubarium_voxel_flora::DugParcel) {
    if parcel == cubarium_voxel_flora::DugParcel::default() {
        return;
    }
    let total = parcel.total(cx.flora.config());
    match cx.flora.return_from_colony(site, parcel) {
        Ok(()) => cx.state.ledger.to_flora(total),
        Err(parcel) => {
            let v = cx.world.config().voxel_m;
            let id = cx.new_id();
            let stock = Stock::Cells { material: Material::Soil, count: 0, parcels: vec![parcel] };
            cx.state.put_loose(Held { id, stock }, [(f64::from(site.x) + 0.5) * v, (f64::from(site.y) + 1.0) * v, (f64::from(site.z) + 0.5) * v]);
            let _ = op;
        }
    }
}
