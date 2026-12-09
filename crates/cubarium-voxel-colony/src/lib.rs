//! **The colony layer** (ECS-S9, COLONY-BRIDGE; colony P1 CONTRACT,
//! `design/colony-p1-plan-2026-10-21.md` §2, §3.1).
//!
//! A colonist is a **real animal**: a body in the animal layer (the colonist lineage,
//! `Founder::Colonist`, or a placeholder founder body), with its lineage's body, gut, senses and
//! rules, plus the colony's components on the same entity ([`Colonist`], [`jobs::Job`],
//! [`Carry`], [`Needs`]). Its food, predators and corpse are the ecology's. The colony's own
//! state is one resource in the same bevy world, the animal layer's: [`ColonyState`] — the
//! stocks and their owners, designations, buildings, claims and reservations, pending ops and
//! receipts, the terrain queue and the ledger — saved inside the animal layer's snapshot
//! ([`cubarium_voxel_fauna::ext`], name [`SAVE_NAME`], [`COLONY_SCHEMA`]).
//!
//! **The shared contract** (CONTRACT owns these files; each job slice fills in only its own
//! `jobs/<kind>.rs`):
//! - [`stock`]: stocks in the sim's own units, one owner each, exact split and merge;
//! - [`ledger`]: the colony's books, for the staged audit;
//! - [`ops`]: requests, ops, receipts and the terrain queue (the transaction rule);
//! - [`commit`]: the Commit phase's dispatcher and the terrain flush;
//! - [`codec`]: the save (`COLONY_SCHEMA` 7, by field name), validated before any write;
//! - [`designate`], [`assign`], [`route`], [`needs`], [`buildings`]: designations and blocked
//!   reasons, the serial assignment pass, route epochs and fields, needs from the body,
//!   blueprints and stores;
//! - [`offer`]: orders are offers (ORDERS-SIM-A): the take-or-refuse rule;
//! - [`beacons`]: ongoing work in an area (BEACONS), growing outward from its centre;
//! - [`plan`]: the AI's plan of the world (PLAN-LAYER); its diff with the world is dig and build;
//! - [`pile`]: covered dirt piles (DIRT-PILE): spare dug soil heaped, kept and taken back;
//! - [`marks`], [`query`]: the renderer's DTO and the API's serde shapes;
//! - [`jobs`]: the job table and the plan dispatch, with [`jobs::haul`] the reference job;
//! - [`boundary`]: the colony boundary, one point of every driver's tick;
//! - [`goals`]: the demo's staged goals (GOAL-LINE), advanced between ticks.
//!
//! **The tick** (§2.1): the boundary (after the animals' reads, before their act) assigns,
//! plans and applies; every write beyond claims, carries and held actions is a request,
//! committed at `TickPhase::Commit`, after the barrier and before the clock and the observers.
//!
//! **Determinism** (§2.1.5): colonists by id, requests by `(colonist, sequence)` (op-id order),
//! designations and ops by id, cells canonical with `x` wrapped. Nothing is keyed by `Entity`,
//! worker completion or wall time; everything saved is written in id order.
#![forbid(unsafe_code)]

pub mod assign;
pub mod beacons;
pub mod blueprints;
pub mod boundary;
pub mod brush;
pub mod buildings;
pub mod codec;
pub mod commit;
pub mod designate;
pub mod goals;
pub mod jobs;
pub mod ledger;
pub mod marks;
pub mod needs;
pub mod offer;
pub mod pile;
pub mod plan;
pub mod quarry;
pub mod ops;
pub mod query;
pub mod readiness;
pub mod route;
pub mod stations;
pub mod stock;
pub(crate) mod trip;
pub mod wear;

use std::sync::Arc;

use bevy_ecs::prelude::{Component, Resource};
use cubarium_voxel::{Material, VoxelView};
use cubarium_voxel_fauna::ecs::IdIndex;
use cubarium_voxel_fauna::{Fauna, TICK_HZ};
use serde::{Deserialize, Serialize};

pub use assign::{Claims, Reservation, Reservations, Target};
pub use beacons::{Beacon, Beacons, Until};
pub use boundary::ColonyParam;
pub use buildings::{Building, BuildingKind, Buildings, SiteCell, SitePart, Store, Stores};
pub use designate::{Blocked, Delivery, Designation, DesignationKind, Designations, Interrupt, Interruption, Refusal, Refuse, Status, Undelivered};
pub use jobs::{ARRIVE_VOXELS, Dest, Job, JobKind, Phase};
pub use ledger::{ColonyLedger, Holdings};
pub use marks::ColonyMarks;
pub use ops::{Amounts, ColonyRequests, CommitPass, Op, OpId, Ops, Outcome, PendingEdits, Receipt, Receipts, Reject, Request, WaterAt};
pub use route::{RouteCache, RouteCounters};
pub use stations::{Kit, Practice, Station, StationKind, Stations, Trade};
pub use stock::{BioFood, Cell, Goods, Held, Item, Lot, LotKey, Owner, Stock, StockId};

/// The name the colony's state is saved under in the animal layer's snapshot.
pub const SAVE_NAME: &str = "colony";

/// The colony save's own layout tag. Another is refused: always fresh, never migrate.
/// 2: colony P1 CONTRACT — stocks with one owner each, ops, receipts, designations, buildings,
/// the terrain queue and the ledger (schema-1 saves are refused).
/// 3: continuous blocked duration, no-reachable-store reason, modulo flush clock.
/// 4: TRAVEL-ARRIVE — the travel watchdog's record on the job, the `no_progress` reason, the
/// shunned work.
/// 5: TRAVEL-ARRIVE-2 — the watchdog keys on target and destination across phases.
/// 6: FOOD-STAPLE — a store's capacity in organic units with its own cells and m³ capacities;
/// meat cut and haul loads are body shares (no conversion: pre-0.1 saves start fresh).
/// 7: SAVE-FORMAT (2026-10-22, main's colony 2 merged onto 6) — written by field name
/// ([`cubarium_voxel::statecodec`]): every struct a map by field name, every enum variant by
/// name, a designation's `reasons` a map by [`Blocked`] name. Schemas 1–6 (positional postcard)
/// are refused by name, not converted (no conversion: pre-0.1).
///
/// From 7, a field added with `#[serde(default)]`, removed, or renamed with `#[serde(alias)]`,
/// and a new enum variant (an item, a job, a building kind, a blocked reason), are not new
/// versions. Bump only when what a saved field means changes (or for a change those rules
/// cannot read: a field retyped). Before 0.1 a bump without a converter says "no conversion" in
/// its commit; from 0.1 a converter is required.
///
/// WALL-MATERIALS (on 7): a building cell's wear and worn-in-place mark (`SiteCell::wear`,
/// `SiteCell::worn`) are `#[serde(default)]` fields, and the wall cells' three materials are
/// variants by name (`StoneWall` reads the old `Wall`): not a bump.
/// ORDERS-SIM-A (on 7): a designation's `priority`, `delivery`, `interrupted` and `refusals` are
/// `#[serde(default)]` fields (normal dots, delivered at once, none, none): not a bump.
/// STATIONS-A (on 7): the stations, a colonist's practice and a designation's `station` are
/// `#[serde(default)]` fields (none, none, a painted order); the rack is a new building kind, the
/// kit's errand a new job kind and its station a new destination: not a bump.
/// BEACONS (on 7): the beacons and a designation's `beacon` are `#[serde(default)]` fields (none,
/// none): not a bump.
/// PLAN-LAYER (on 7): the plan and a designation's `plan` are `#[serde(default)]` fields (none,
/// none), and the plan building a new building kind: not a bump.
/// CISTERN (on 7): the cistern a new building kind (its store a store record like any), the fetch
/// a new job kind and the draw a new request, each by name: not a bump.
/// GOAL-LINE (on 7): the staged goals a `#[serde(default)]` field (goal 1, nothing seen, checked
/// again at once): not a bump.
pub const COLONY_SCHEMA: u32 = 7;

/// The colony a placeholder colonist joins ([`make_colonist`]).
pub const PLACEHOLDER_COLONY: u64 = 0;

// ------------------------------------------------------------------ per body

/// **This body is a colonist** of colony `colony`. Sparse: few bodies have one.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
#[require(Job, Carry, Needs, Wary, Practice, Urge)]
pub struct Colonist {
    pub colony: u64,
}

/// **LATRINE: a colonist's urge to go** (`crate::needs::urge`, `crate::jobs::relieve`): the
/// colony's reading of its bowel (`cubarium_voxel_fauna::Animal::bowel`), written each boundary,
/// and when it last went. Saved with the colonist; a save without it loads as none.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub struct Urge {
    /// Its reading in `[0, 1]`: what its bowel holds over its threshold, or the share of the
    /// longest hold (`latrine.max_hold_days`) it has held it, whichever is more; 1 when due.
    #[serde(default)]
    pub level: f64,
    /// The tick its need became due; urgency follows its grace or the earlier daily stage.
    #[serde(default)]
    pub due_since: Option<u64>,
    /// Whether its bowel held anything at the last boundary (how an accident the body had on
    /// its own, its bowel past capacity, is seen).
    #[serde(default)]
    pub held: bool,
    /// The last time it went: where, and the tick.
    #[serde(default)]
    pub last: Option<Relief>,
}

/// LATRINE: one time a colonist went ([`Urge::last`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relief {
    pub how: ReliefKind,
    pub tick: u64,
}

/// LATRINE: where a colonist went.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReliefKind {
    /// At a latrine, into its pit.
    Latrine,
    /// Off away from camp (no latrine in reach).
    Away,
    /// Where it stood, with no place it could reach (not an accident).
    Here,
    /// Where it stood, unable to hold it: its place too far for the time it had, or its bowel
    /// past capacity.
    Accident,
}

impl ReliefKind {
    pub fn name(self) -> &'static str {
        match self {
            ReliefKind::Latrine => "latrine",
            ReliefKind::Away => "away",
            ReliefKind::Here => "here",
            ReliefKind::Accident => "accident",
        }
    }
}

/// What a colonist carries: at most one stock (a merge of one kind).
#[derive(Component, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub struct Carry {
    /// Equipped tool, kept when the hauling load is put down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spear: Option<Held>,
    pub load: Option<Held>,
}

/// The colony's reading of a colonist's state, each in `[0, 1]` ([`needs`]): hunger from its
/// gut, rest from its sleep, fear from its flight. Written each boundary.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub struct Needs {
    pub hunger: f64,
    pub rest: f64,
    pub fear: f64,
}

/// **FLEE-SITE: the places a colonist fled from**, its own memory (`crate::offer`'s danger
/// reads it). Each flight its body makes adds one: the point it fled (where it last knew the
/// threat when the flight began) and the flight's first and latest ticks. A place is forgotten
/// `fauna.settlement.orders.fled_memory_s` after its flight ended. Written each boundary from
/// the flight that actually happened ([`cubarium_voxel_fauna::ecs::ExtView::flight`]); never
/// shared with other colonists. A save without it loads with no memory.
#[derive(Component, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[component(storage = "SparseSet")]
pub struct Wary {
    /// Oldest first.
    #[serde(default)]
    pub fled: Vec<FledFrom>,
}

/// One place a colonist fled from ([`Wary`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FledFrom {
    /// The point it fled, metres.
    pub x: f64,
    pub z: f64,
    /// The tick the flight began (it names the flight) and the last tick it was fleeing.
    pub since: u64,
    pub last: u64,
}

impl Wary {
    /// Its memory at `tick`: a flight `flight` (`(x, z, began)`, [`ExtView::flight`]) while it
    /// flees — a new place, or the same flight's latest tick — and every place whose flight
    /// ended more than `memory` ticks ago forgotten.
    ///
    /// [`ExtView::flight`]: cubarium_voxel_fauna::ecs::ExtView::flight
    pub fn note(&mut self, flight: Option<(f64, f64, u64)>, tick: u64, memory: u64) {
        if let Some((x, z, since)) = flight {
            match self.fled.last_mut() {
                Some(f) if f.since == since => f.last = tick,
                _ => self.fled.push(FledFrom { x, z, since, last: tick }),
            }
        }
        self.fled.retain(|f| tick.saturating_sub(f.last) <= memory);
    }
}

// ------------------------------------------------------------------ the colony's state

/// The next id for the colony's records (stocks, ops, designations, buildings, stores): one
/// counter, so ids are unique across them. Ids only rise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColonyIds {
    pub next: u64,
}

impl ColonyIds {
    /// The next id.
    pub fn take(&mut self) -> u64 {
        let id = self.next;
        self.next = id.checked_add(1).expect("the colony's record ids are spent");
        id
    }
}

/// A stock lying loose in the world.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LooseItem {
    pub stock: Held,
    /// Where it lies, metres.
    pub at: [f64; 3],
}

/// The loose items, sorted by stock id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Items(pub Vec<LooseItem>);

impl Items {
    /// Loose item `id`.
    pub fn get(&self, id: StockId) -> Option<&LooseItem> {
        self.0.binary_search_by_key(&id, |i| i.stock.id).ok().map(|k| &self.0[k])
    }

    /// Take loose item `id` out.
    pub fn take(&mut self, id: StockId) -> Option<LooseItem> {
        let k = self.0.binary_search_by_key(&id, |i| i.stock.id).ok()?;
        Some(self.0.remove(k))
    }

    /// Lay `item` (its place by id).
    pub fn put(&mut self, item: LooseItem) {
        let k = self.0.binary_search_by_key(&item.stock.id, |i| i.stock.id).unwrap_or_else(|k| k);
        self.0.insert(k, item);
    }
}

/// **The colony's whole saved state** (module note), one resource.
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ColonyState {
    pub ids: ColonyIds,
    pub items: Items,
    pub stores: Stores,
    pub buildings: Buildings,
    pub claims: Claims,
    pub reservations: Reservations,
    pub designations: Designations,
    pub ops: Ops,
    pub receipts: Receipts,
    pub pending: PendingEdits,
    pub ledger: ColonyLedger,
    /// Implicit haul diagnostics, refreshed by assignment.
    pub haul_blocked: std::collections::BTreeMap<StockId, designate::Blocked>,
    /// **Shunned work** (TRAVEL-ARRIVE): `(colonist, claim target)` → the tick before which the
    /// assignment pass does not hand that colonist that target again (its travel was dropped for
    /// no progress).
    pub shunned: std::collections::BTreeMap<(u64, Target), u64>,
    /// **STATIONS-A: the stations** and their posts (`crate::stations`), by id.
    #[serde(default)]
    pub stations: Stations,
    /// **BEACONS: the beacons** (`crate::beacons`), by id.
    #[serde(default)]
    pub beacons: beacons::Beacons,
    /// **PLAN-LAYER: the AI's plan** (`crate::plan`), its pieces by id.
    #[serde(default)]
    pub plan: plan::Plan,
    /// **DIRT-PILE: the covered dirt piles** (`crate::pile`), by id.
    #[serde(default)]
    pub piles: pile::Piles,
    /// **CRAFT-SIM: the crafting buildings short of water**: those whose last water search, by a
    /// free colonist the assignment pass offered their work, found none it could reach (the
    /// colony window's `no_water`). A diagnostic, refreshed by assignment; not saved (a load
    /// starts it empty).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub craft_dry: std::collections::BTreeSet<u64>,
    /// CRAFT-SIM: whether this colony has had the ship's goods (film, scrap metal). A colony saved
    /// before they existed reads false and gets them once when loaded ([`land_missing_ship_goods`]),
    /// so its next cistern or grill does not wait for a landing that will not come.
    #[serde(default)]
    pub ship_goods_landed: bool,
    /// CRAFT-SIM: loaded from a save from before the ship's goods (no record of them): owed them
    /// once ([`land_missing_ship_goods`]). Never saved; a new colony is owed nothing (its landing
    /// brings them).
    #[serde(skip)]
    pub ship_goods_owed: bool,
    /// **GOAL-LINE: the demo's staged goals** (`crate::goals`).
    #[serde(default)]
    pub goals: goals::Goals,
}

impl ColonyState {
    /// Whether it holds nothing at all (a world with no colony). The staged goals alone are no
    /// colony (GOAL-LINE: a world whose colonists left with nothing else kept saves none).
    pub fn is_empty(&self) -> bool {
        *self == ColonyState { goals: self.goals, ..ColonyState::default() }
    }

    /// Lay `held` loose at `at`.
    pub fn put_loose(&mut self, held: Held, at: [f64; 3]) {
        self.items.put(LooseItem { stock: held, at });
    }

    /// Every stock the state holds (not the carries: those are on the colonists), each once.
    pub fn stocks(&self) -> impl Iterator<Item = (Owner, &Held)> {
        let loose = self.items.0.iter().map(|i| (Owner::Loose(i.stock.id), &i.stock));
        let lots = self.stores.0.iter().flat_map(|s| s.lots.iter().map(move |h| (Owner::StoreLot { store: s.id, key: h.stock.key() }, h)));
        let cells = self.buildings.0.iter().flat_map(|b| {
            b.cells.iter().filter_map(move |c| {
                let h = c.stock.as_ref()?;
                Some((if c.built { Owner::Embodied { building: b.id, cell: c.cell } } else { Owner::Supplied { building: b.id, cell: c.cell } }, h))
            })
        });
        let ops = self.ops.0.values().filter_map(|o| o.stock.as_ref().map(|h| (Owner::Op(o.id), h)));
        let inputs = self.buildings.0.iter().flat_map(|b| b.craft.inputs.iter().map(move |h| (Owner::Workshop { building: b.id, key: h.stock.key() }, h)));
        let parts = self.buildings.0.iter().flat_map(|b| b.parts.iter().filter_map(move |p| p.stock.as_ref().map(|h| (Owner::Part { building: b.id, key: h.stock.key() }, h))));
        loose.chain(lots).chain(cells).chain(ops).chain(inputs).chain(parts)
    }
}

/// **Where the colony boundary's wall time goes** (WRAP-APP-3), nanoseconds summed over this
/// session's boundaries, stage by stage: measurement only — no rule reads it, it is never
/// saved, and it costs eight clock reads a boundary. A probe reads it between ticks
/// ([`times`]) and differences it tick to tick.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColonyTimes {
    /// Boundaries timed.
    pub runs: u64,
    /// The seats, their needs and their flight memories (step 1).
    pub seats_ns: u64,
    /// The lineages' walking graphs fetched from the animal layer and set as epochs (step 2).
    pub routes_ns: u64,
    /// The scavenge pass (step 3).
    pub scavenge_ns: u64,
    /// The assignment pass (step 3).
    pub assign_ns: u64,
    /// The goals resolved and their fields prepared (step 4).
    pub goals_ns: u64,
    /// The plans and the travel watchdog (step 4).
    pub plans_ns: u64,
    /// The one serial apply (step 5).
    pub apply_ns: u64,
}

/// What the colony boundary saw and did, the last time it ran. Session state, not saved.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ColonyPass {
    /// Boundaries run in this session (one a tick).
    pub runs: u64,
    /// Colonists the last boundary read.
    pub colonists: u32,
    /// Of them, the colonists that could take a job (standing in the layer with an entity).
    pub eligible: u32,
    /// Held actions it wrote on bodies.
    pub held: u32,
    /// Claims it refused: each drops its colonist's job.
    pub lost: u32,
    /// Loose items it moved into a carry.
    pub taken: u32,
    /// Jobs the assignment pass handed out.
    pub assigned: u32,
    /// Requests it made (ops).
    pub requested: u32,
    /// Colonist records loads dropped because their bodies no longer stand.
    pub dropped_on_load: u32,
    /// Of them, those whose carry was set down at the record's saved pose.
    pub orphans_on_load: u32,
}

// ------------------------------------------------------------------ the boundary's writes

/// Claim `target` for colonist `by` (it keeps a claim it holds). Refused when another colonist
/// holds it, or when it is gone: an item no longer loose, an animal not standing.
pub(crate) fn claim(state: &mut ColonyState, stands: &dyn Fn(u64) -> bool, target: Target, by: u64) -> bool {
    let there = match target {
        Target::Workshop(b) => state.buildings.get(b).is_some_and(|b| b.complete && (b.craft.remaining > 0 || b.craft.keep)),
        Target::ArmAtStore(s) => state.stores.get(s).is_some(),
        Target::Item(id) => state.items.get(id).is_some(),
        Target::Animal(id) => stands(id),
        Target::Designation(id) => state.designations.get(id).is_some(),
        Target::Plant(_) | Target::Site(_) => true,
        // HUNT-PARTY: a seat of a party still mustering.
        Target::Seat { party, .. } => state.stations.0.iter().any(|s| s.posts.iter().any(|p| p.muster.is_some_and(|m| m.id == party))),
    };
    there && state.claims.take(target, by)
}

/// Every claim and reservation colonist `by` holds released.
pub(crate) fn release(state: &mut ColonyState, by: u64) {
    state.claims.release_by(by);
    state.reservations.0.remove(&by);
}

/// Loose item `item` into colonist `by`'s carry, when `by` holds its claim and has room (empty
/// hands, or a stock of the same kind: merged). Picking it up releases the loose item claim.
pub(crate) fn pick_up(state: &mut ColonyState, carry: &mut Carry, item: StockId, by: u64) -> bool {
    if state.claims.holder(Target::Item(item)) != Some(by) {
        return false;
    }
    let Some(loose) = state.items.get(item) else { return false };
    if carry.load.as_ref().is_some_and(|h| h.stock.key() != loose.stock.stock.key()) {
        return false;
    }
    let loose = state.items.take(item).expect("checked");
    state.claims.0.remove(&Target::Item(item));
    match carry.load.as_mut() {
        None => carry.load = Some(loose.stock),
        Some(h) => h.stock.merge(loose.stock.stock).expect("one key"),
    }
    true
}

/// Whether a loose item is a wood lot (FOOD-STAPLE-3: a haul fills its hands from such lots).
fn wood_lot(i: &LooseItem) -> bool {
    i.stock.stock.key() == crate::stock::LotKey::Bio(crate::stock::BioFood::Wood)
}

/// **FOOD-STAPLE-3: a wood haul's bundle**, organic units: `item` and, while the sum stays within
/// `cap`, whole unclaimed wood lots lying where it lies (a felled stand's stump lots, in id
/// order). `item`'s own quantity alone when it is not wood.
pub(crate) fn haul_bundle(state: &ColonyState, item: &LooseItem, cap: f64) -> f64 {
    let mut total = item.stock.stock.qty();
    if !wood_lot(item) {
        return total;
    }
    for i in state.items.0.iter().filter(|i| i.stock.id != item.stock.id && i.at == item.at && wood_lot(i)) {
        if state.claims.holder(Target::Item(i.stock.id)).is_none() && total + i.stock.stock.qty() <= cap + 1e-12 {
            total += i.stock.stock.qty();
        }
    }
    total
}

/// **FOOD-STAPLE-3: fill the hands from the stump.** After a haul picks up its wood lot at `at`,
/// it takes the other unclaimed wood lots lying there whole, in id order, while its load stays
/// within `cap` (its carried load and the store room it reserved). Each lot moves whole into the
/// carry (parcels merge exactly). Returns how many it took.
pub(crate) fn pick_up_more(state: &mut ColonyState, carry: &mut Carry, at: [f64; 3], cap: f64) -> u32 {
    let Some(held) = carry.load.as_mut() else { return 0 };
    if held.stock.key() != crate::stock::LotKey::Bio(crate::stock::BioFood::Wood) {
        return 0;
    }
    let ids: Vec<StockId> = state.items.0.iter().filter(|i| i.at == at && wood_lot(i) && state.claims.holder(Target::Item(i.stock.id)).is_none()).map(|i| i.stock.id).collect();
    let mut n = 0;
    for id in ids {
        let q = state.items.get(id).map_or(f64::INFINITY, |i| i.stock.stock.qty());
        if held.stock.qty() + q > cap + 1e-12 {
            continue;
        }
        let loose = state.items.take(id).expect("listed");
        held.stock.merge(loose.stock.stock).expect("one key");
        n += 1;
    }
    n
}

/// **A request made into an op** (the transaction rule): its id from the colony's counter, the
/// carry moved into it when the request takes it (or, for a cell fill, the supply), a terrain op
/// into the queue — refused at once with `CellBusy` when its cell has one pending, its stock
/// back in the carry — and any other into this tick's requests. Returns the op's id.
pub(crate) fn request(
    state: &mut ColonyState,
    requests: &mut ColonyRequests,
    carry: &mut Carry,
    by: Option<(u64, u32)>,
    mut request: Request,
    width: u32,
    at: [f64; 3],
    tick: u64,
) -> OpId {
    let id = state.ids.take();
    canonical_request(&mut request, width);
    let fill = matches!(request, Request::Cell { to, .. } if to.is_solid());
    let stock = if request.takes_carry() || fill { carry.load.take() } else { None };
    let (colonist, generation) = by.map_or((None, 0), |(c, g)| (Some(c), g));
    let op = Op { id, colonist, generation, request: request.clone(), at, stock, tick, deferred_since: None };
    if request.is_terrain() {
        let cell = request.cell().expect("a terrain op has a cell");
        if state.pending.by_cell.contains_key(&cell) {
            carry.load = op.stock;
            state.receipts.0.insert(id, Receipt { op: id, colonist, tick, outcome: Outcome::Rejected(Reject::CellBusy) });
            return id;
        }
        state.pending.queue.push(id);
        state.pending.by_cell.insert(cell, id);
    } else {
        requests.0.push(id);
    }
    state.ops.0.insert(id, op);
    id
}

/// World dimensions for between-ticks colony tools. Installed by the sim, never saved.
#[derive(Resource, Clone, Copy)]
pub struct Geometry {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    /// The voxel edge, metres (ORDERS-SIM-A: where a drone flies).
    pub voxel_m: f64,
    /// Whether z wraps too (a torus world; WRAP-APP).
    pub wrap_z: bool,
}

impl Geometry {
    pub fn new(config: &cubarium_voxel::Config) -> Self {
        Self { width: config.width, height: config.height, depth: config.depth, voxel_m: config.voxel_m, wrap_z: config.topology.wraps_z() }
    }

    /// The world's topology in columns.
    pub fn wrap(self) -> cubarium_voxel::Wrap {
        cubarium_voxel::Wrap { width: self.width, depth: self.depth, wrap_z: self.wrap_z }
    }

    /// The same in metres.
    pub fn wrap_m(self) -> cubarium_voxel::WrapM {
        self.wrap().metres(self.voxel_m)
    }

    fn cell(self, mut cell: Cell) -> Result<Cell, String> {
        if self.width == 0 || cell[1] >= self.height || cell[2] >= self.depth {
            return Err(format!("cell {cell:?} is out of range"));
        }
        cell[0] %= self.width;
        Ok(cell)
    }
}

pub(crate) fn geometry(fauna: &Fauna) -> Result<Geometry, String> {
    fauna.ecs().get_resource::<Geometry>().copied().ok_or_else(|| "colony tools need the world's Geometry resource".into())
}

fn canonical_request(request: &mut Request, width: u32) {
    match request {
        Request::Cell { cell, .. } | Request::Dig { cell } | Request::Dump { cell } | Request::Build { cell, .. } | Request::Supply { cell, .. } | Request::Draw { cell, .. } | Request::Drink { from: ops::WaterAt::Cell(cell) } => cell[0] %= width.max(1),
        Request::Take { site, .. } | Request::Return { site } => site.x %= width.max(1),
        _ => {}
    }
}

/// **Cancel op `op` before it commits**: out of the queue, its stock back to `carry` (when given
/// and with room) or loose at the op's site, one receipt (`Cancelled`). `false` when it is not
/// pending.
pub(crate) fn cancel_op(state: &mut ColonyState, requests: &mut ColonyRequests, carry: &mut Carry, op: OpId, tick: u64) -> bool {
    let Some(mut o) = state.ops.0.remove(&op) else { return false };
    state.pending.dequeue(op);
    requests.0.retain(|&r| r != op);
    if let Some(held) = o.stock.take() {
        match carry.load.as_mut() {
            None => carry.load = Some(held),
            Some(h) if h.stock.key() == held.stock.key() => h.stock.merge(held.stock).expect("one key"),
            Some(_) => state.put_loose(held, o.at),
        }
    }
    state.receipts.0.insert(op, Receipt { op, colonist: o.colonist, tick, outcome: Outcome::Rejected(Reject::Cancelled) });
    true
}

impl PendingEdits {
    /// Op `op` out of the queue and the cell index.
    pub fn dequeue(&mut self, op: OpId) {
        self.queue.retain(|&q| q != op);
        self.by_cell.retain(|_, &mut o| o != op);
    }

    /// The cell index rebuilt from the queue and the ops (a load).
    pub fn reindex(&mut self, ops: &Ops) {
        self.by_cell = self.queue.iter().filter_map(|id| ops.0.get(id).and_then(|o| o.request.cell().map(|c| (c, *id)))).collect();
    }
}

// ------------------------------------------------------------------ install, dev ops, reads

/// **Give `fauna` the colony layer**: its save codec, which reads any colony state a load left
/// pending, and its resources (when missing). Idempotent. Refuses colony bytes it cannot read or
/// whose state is invalid (another [`COLONY_SCHEMA`], damaged bytes, a record that breaks its
/// type's rules, a cross-reference that does not resolve); a colonist whose body is gone is
/// dropped, its carry set down at its saved pose, not refused. A refusal installs nothing and
/// leaves the bytes pending.
pub fn install(fauna: &mut Fauna) -> anyhow::Result<()> {
    if !fauna.has_save_ext(SAVE_NAME) {
        fauna.install_save_ext(Arc::new(codec::ColonyCodec))?;
    }
    let world = fauna.ecs_mut();
    world.init_resource::<ColonyState>();
    world.init_resource::<ColonyPass>();
    world.init_resource::<ColonyTimes>();
    world.init_resource::<ColonyRequests>();
    world.init_resource::<RouteCache>();
    world.init_resource::<CommitPass>();
    world.init_resource::<marks::PublishedMarks>();
    Ok(())
}

/// The colony's state, mutably (installing the layer first). Between ticks only.
fn state_mut(fauna: &mut Fauna) -> Result<bevy_ecs::world::Mut<'_, ColonyState>, String> {
    install(fauna).map_err(|e| format!("{e:#}"))?;
    Ok(fauna.ecs_mut().resource_mut::<ColonyState>())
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
    fauna.reconcile();
    let world = fauna.ecs_mut();
    let entity = world.resource::<IdIndex>().get(id).ok_or_else(|| format!("animal {id} has no entity"))?;
    if world.get::<Colonist>(entity).is_some() {
        return Err(format!("animal {id} is a colonist already"));
    }
    world.entity_mut(entity).insert(Colonist { colony: PLACEHOLDER_COLONY });
    Ok(())
}

/// **Dev op: set colonist `id`'s job** (a probe, a haul, or idle); not gameplay. Its generation
/// rises; the claims and reservations it held go with the job it had. Between ticks only.
pub fn set_job(fauna: &mut Fauna, id: u64, mut job: Job) -> Result<(), String> {
    if let Some(Target::Site(cell)) = &mut job.target {
        *cell = geometry(fauna)?.cell(*cell)?;
    }
    if let Some(dest) = &mut job.dest {
        match dest {
            jobs::Dest::Blueprint { cell, .. } | jobs::Dest::Dump(cell) => *cell = geometry(fauna)?.cell(*cell)?,
            jobs::Dest::Column { x, z } => {
                *x = geometry(fauna)?.cell([*x, 0, *z])?[0];
            }
            _ => {}
        }
    }
    install(fauna).map_err(|e| format!("{e:#}"))?;
    fauna.reconcile();
    let tick = fauna.tick();
    let world = fauna.ecs_mut();
    let entity = world.resource::<IdIndex>().get(id).ok_or_else(|| format!("no animal {id}"))?;
    if world.get::<Colonist>(entity).is_none() {
        return Err(format!("animal {id} is not a colonist"));
    }
    let mut slot = world.get_mut::<Job>(entity).ok_or_else(|| format!("colonist {id} has no job component"))?;
    let generation = slot.generation.wrapping_add(1);
    *slot = Job { generation, since: tick, ..job };
    release(&mut world.resource_mut::<ColonyState>(), id);
    Ok(())
}

/// **Dev op: lay `stock` loose at `at`** (metres), booked `granted_in` (a god tool's stock, an
/// explicit external source), with the colony's next id, which it returns. Refuses a stock that
/// breaks its rules or a place not finite. Between ticks only.
pub fn place_item(fauna: &mut Fauna, stock: Stock, at: [f64; 3]) -> Result<StockId, String> {
    stock.validate()?;
    if !at.iter().all(|c| c.is_finite()) {
        return Err(format!("an item at {at:?}"));
    }
    let flora_free = stock.taken(&cubarium_voxel_flora::FloraConfig::default());
    let mut state = state_mut(fauna)?;
    let id = state.ids.take();
    grant(&mut state.ledger, &stock, flora_free);
    state.put_loose(Held { id, stock }, at);
    Ok(id)
}

/// **Dev op: put `stock` in colonist `id`'s empty hands**, booked `granted_in` like
/// [`place_item`], with the colony's next id, which it returns. Between ticks only.
pub fn give_carry(fauna: &mut Fauna, id: u64, stock: Stock) -> Result<StockId, String> {
    stock.validate()?;
    install(fauna).map_err(|e| format!("{e:#}"))?;
    fauna.reconcile();
    let flora_free = stock.taken(&cubarium_voxel_flora::FloraConfig::default());
    let world = fauna.ecs_mut();
    let entity = world.resource::<IdIndex>().get(id).ok_or_else(|| format!("no animal {id}"))?;
    match world.get::<Carry>(entity) {
        None => return Err(format!("animal {id} is not a colonist")),
        Some(c) if c.load.is_some() => return Err(format!("colonist {id}'s hands are full")),
        Some(_) => {}
    }
    let sid = {
        let mut state = world.resource_mut::<ColonyState>();
        let sid = state.ids.take();
        grant(&mut state.ledger, &stock, flora_free);
        sid
    };
    world.get_mut::<Carry>(entity).expect("checked").load = Some(Held { id: sid, stock });
    Ok(sid)
}

/// `stock` booked as granted.
fn grant(ledger: &mut ColonyLedger, stock: &Stock, taken: cubarium_voxel_flora::Taken) {
    ledger.grant(taken);
    if let Some((m, n)) = stock.cell_count() {
        ledger.cells_granted_in[m as usize] += u64::from(n);
    }
    ledger.water_granted_in_m3 += stock.m3();
}

/// **Dev op: place a building** of `kind` with origin `origin` (a cell) and these cells (its
/// blueprint; none: complete at once), for the placeholder colony; a store building gets a store
/// of `capacity` organic units at the origin (FOOD-STAPLE; its cells capacity is
/// `fauna.settlement.store_cells`; CISTERN-2: it takes no water). Its id. Between ticks only.
pub fn place_building(fauna: &mut Fauna, kind: BuildingKind, origin: Cell, cells: Vec<SiteCell>, capacity: f64) -> Result<u64, String> {
    let geometry = geometry(fauna)?;
    let origin = geometry.cell(origin)?;
    let cells = cells
        .into_iter()
        .map(|mut c| {
            c.cell = geometry.cell(c.cell)?;
            Ok(c)
        })
        .collect::<Result<Vec<_>, String>>()?;
    let knobs = fauna.config().settlement;
    let mut state = state_mut(fauna)?;
    let id = state.ids.take();
    let mut cells = cells;
    cells.sort_by_key(|c| c.cell);
    if cells.windows(2).any(|w| w[0].cell == w[1].cell) {
        return Err("a blueprint lists a cell twice".into());
    }
    let complete = cells.iter().all(|c| c.built);
    let mut b = Building { id, colony: PLACEHOLDER_COLONY, kind, origin, cells, complete, store: None, craft: Default::default(), parts: Vec::new() };
    if kind == BuildingKind::Store {
        let sid = state.ids.take();
        b.store = Some(sid);
        state.stores.0.push(Store { id: sid, colony: PLACEHOLDER_COLONY, building: id, at: [0.0; 3], capacity, capacity_cells: knobs.store_cells, lots: Vec::new() });
    }
    state.buildings.0.push(b);
    // STATIONS-A: a station's building gets its station.
    stations::found(&mut state, id, kind, &knobs);
    Ok(id)
}

/// **Dev op: a store** at `at` (metres; its origin cell from `voxel_m`) of `capacity` organic
/// units (a complete store building with no cells; cells as [`place_building`]). Its store id. Between ticks only.
pub fn place_store(fauna: &mut Fauna, at: [f64; 3], voxel_m: f64, capacity: f64) -> Result<u64, String> {
    if !at.iter().all(|c| c.is_finite()) || !(capacity >= 0.0) {
        return Err(format!("a store of {capacity} at {at:?}"));
    }
    let cell = [(at[0] / voxel_m).floor().max(0.0) as u32, (at[1] / voxel_m).floor().max(0.0) as u32, (at[2] / voxel_m).floor().max(0.0) as u32];
    let b = place_building(fauna, BuildingKind::Store, cell, Vec::new(), capacity)?;
    let mut state = state_mut(fauna)?;
    let sid = state.buildings.get(b).and_then(|b| b.store).expect("a store building has its store");
    state.stores.get_mut(sid).expect("placed").at = at;
    Ok(sid)
}

/// **LANDING-PROVISIONS: meat one colonist eats in a world day** of `day_s` seconds, organic
/// units: its awake upkeep (`maintenance_per_s × body_max`) over the day, at its gut's yield of
/// meat (`yield_by_food[Carrion]`). The awake-at-rest rate is the food budget's planning mean
/// (`design/7_Research/colonist-food-2026-10-21/budget.md` §2: ~16 raw an hour): sleep's saving
/// pays for the walking. Zero for a yield of zero.
pub fn provisions_per_colonist(config: &cubarium_voxel_fauna::FaunaConfig, day_s: f64) -> f64 {
    let phys = config.founder(cubarium_voxel_fauna::Founder::Colonist);
    let y = phys.yield_by_food[cubarium_voxel_fauna::Food::Carrion.index()];
    if !(y > 0.0) || !(day_s > 0.0) {
        return 0.0;
    }
    (phys.core.maintenance_per_s * phys.core.body_max * day_s / y).max(0.0)
}

/// **CISTERN: the water a party of `colonists` drinks in a world day, m³**:
/// `thirst.drink_m3_per_day` each (the staged goal's arithmetic: about half the dry season's
/// needs is `0.5 × this × the season's days`). CISTERN-2: the thirst rule's own rate reads it
/// (`cubarium_voxel_fauna::thirst::tick`, through [`cubarium_voxel_fauna::thirst::need_m3_per_day`]).
pub fn water_need_m3_per_day(config: &cubarium_voxel_fauna::FaunaConfig, colonists: u32) -> f64 {
    cubarium_voxel_fauna::thirst::need_m3_per_day(config) * f64::from(colonists)
}

/// The protected free-water cells inside all colony cisterns, including those still being built.
pub fn cistern_cells(fauna: &Fauna, world: &VoxelView<'_>) -> rustc_hash::FxHashSet<Cell> {
    let Some(state) = fauna.ecs().get_resource::<ColonyState>() else { return Default::default() };
    cistern_cells_in(state, world, &fauna.config().settlement)
}

/// Protected cistern interiors when called from a tick system borrowing the colony state.
pub fn cistern_cells_in(state: &ColonyState, world: &VoxelView<'_>, config: &cubarium_voxel_fauna::SettlementConfig) -> rustc_hash::FxHashSet<Cell> {
    jobs::fetch::tank_cells(world, state, config)
}

/// **CISTERN: one cistern's water**, for the staged goals and the drawn water level. CISTERN-2:
/// read off the world: the free water standing in its inside's cells.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CisternWater {
    /// Its building ([`Building::origin`] is its floor face's low-x, low-z corner).
    pub building: u64,
    /// Whether its walls all stand (an unbuilt one is no tank: nothing is poured into it).
    pub complete: bool,
    /// The water standing in it, m³ (the world's free water in its inside's cells).
    pub m3: f64,
    /// The most it holds, m³ (its inside's volume).
    pub capacity_m3: f64,
}

/// **CISTERN: every cistern's water** in `world`, by building id (none: no colony). CISTERN-2:
/// the world's own water inside its walls ([`blueprints::cistern_inside`]).
pub fn cisterns(fauna: &Fauna, world: &VoxelView<'_>) -> Vec<CisternWater> {
    let Some(state) = fauna.ecs().get_resource::<ColonyState>() else { return Vec::new() };
    cisterns_in(state, &fauna.config().settlement, world)
}

/// [`cisterns`] of a colony's state.
pub(crate) fn cisterns_in(state: &ColonyState, k: &cubarium_voxel_fauna::SettlementConfig, world: &VoxelView<'_>) -> Vec<CisternWater> {
    state
        .buildings
        .0
        .iter()
        .filter(|b| b.kind == BuildingKind::Cistern)
        .map(|b| {
            let inside = blueprints::cistern_inside(k, b.origin, world.config);
            CisternWater { building: b.id, complete: b.complete, m3: blueprints::water_m3(world, &inside), capacity_m3: blueprints::cistern_capacity_m3(k, world.config.voxel_m) }
        })
        .collect()
}

/// **CRAFT-SIM: the ship's goods into store `store`**: the landing's film sheets and scrap metal
/// pieces, whole, at most the store's free cells room; the colony is marked as having had them.
fn land_ship_goods(state: &mut ColonyState, store: u64, landing: &cubarium_voxel_fauna::LandingKnobs) {
    let goods = [(stock::Goods::Film, landing.film_sheets), (stock::Goods::ScrapMetal, landing.scrap_metal_pieces)];
    for (g, n) in goods {
        let room = assign::store_room(state, store, None, stock::Measure::Cells).max(0.0).floor();
        let n = f64::from(n).min(room) as u32;
        if n > 0 {
            let id = state.ids.take();
            put_lot(state, store, Held { id, stock: Stock::goods(g, n) });
        }
    }
    state.ship_goods_landed = true;
}

/// **CRAFT-SIM: a colony saved before the ship's goods gets them once** (Sim::new, on load): into
/// its first store (the landing's), as its landing would have brought them. Only a colony loaded
/// from such a save is owed them (`ship_goods_owed`); nothing for a new world, a colony whose save
/// records them, or a colony with no store yet.
pub fn land_missing_ship_goods(fauna: &mut Fauna) {
    let landing = fauna.config().settlement.landing;
    let Some(mut state) = fauna.ecs_mut().get_resource_mut::<ColonyState>() else { return };
    if !state.ship_goods_owed {
        return;
    }
    state.ship_goods_owed = false;
    if state.ship_goods_landed {
        return;
    }
    let Some(store) = state.stores.0.first().map(|s| s.id) else { return };
    land_ship_goods(&mut state, store, &landing);
}

/// **LANDING-PROVISIONS: a landing's meals into store `store`** for a party of `party`
/// colonists: `landing.provisions_days` world days of `day_s` seconds of
/// [`provisions_per_colonist`], as meat (the colony's staple, FOOD-STAPLE) with the mineral and
/// energy of the colonist lineage's own tissue (`n_tissue`, `energy_density`), at most the
/// store's free organic room. It comes from off the world: booked `landed_in` (an import, apart
/// from the dev grants). What it put in (zero for none). CRAFT-SIM: the ship's goods come with
/// it, `landing.film_sheets` of film and `landing.scrap_metal_pieces` of scrap metal, whole, at
/// most the store's free cells room (they carry no booked currency). Between ticks only.
pub fn provision(fauna: &mut Fauna, store: u64, party: u32, day_s: f64) -> Result<cubarium_voxel_flora::Taken, String> {
    let config = fauna.config();
    let days = config.settlement.landing.provisions_days.max(0.0);
    let landing = config.settlement.landing;
    let core = config.founder(cubarium_voxel_fauna::Founder::Colonist).core;
    let want = provisions_per_colonist(config, day_s) * days * f64::from(party);
    let mut state = state_mut(fauna)?;
    if state.stores.get(store).is_none() {
        return Err(format!("no store {store}"));
    }
    // CRAFT-SIM: the ship's goods land with the food.
    land_ship_goods(&mut state, store, &landing);
    let organic = want.min(assign::store_room(&state, store, None, stock::Measure::Organic).max(0.0));
    if !(organic > 0.0) {
        return Ok(cubarium_voxel_flora::Taken::default());
    }
    let taken = cubarium_voxel_flora::Taken { organic, mineral: core.n_tissue.max(0.0) * organic, energy: core.energy_density.max(0.0) * organic };
    let id = state.ids.take();
    state.ledger.landed(taken);
    put_lot(&mut state, store, Held { id, stock: Stock::bio(BioFood::Meat, taken) });
    Ok(taken)
}

/// `held` into store `store`'s lot of its key (merged, or a new lot in key order).
fn put_lot(state: &mut ColonyState, store: u64, held: Held) {
    let s = state.stores.get_mut(store).expect("checked");
    match s.lots.binary_search_by_key(&held.stock.key(), |h| h.stock.key()) {
        Ok(k) => s.lots[k].stock.merge(held.stock).expect("one key"),
        Err(k) => s.lots.insert(k, held),
    }
}

/// **Dev op: a generic cell op with no job** (tests, the quick): `cell` (x wrapped) from
/// `expect` to `to`, queued for the next flush. A solid `to` is filled from loose item `supply`
/// (moved into the op; it must be cells of `to`). Its op id (a `CellBusy` is refused at once,
/// in its receipt). Between ticks only.
pub fn request_cell(fauna: &mut Fauna, cell: Cell, expect: Material, to: Material, supply: Option<StockId>) -> Result<OpId, String> {
    install(fauna).map_err(|e| format!("{e:#}"))?;
    let tick = fauna.tick();
    let width = geometry(fauna)?.width;
    let world = fauna.ecs_mut();
    world.resource_scope(|world, mut requests: bevy_ecs::world::Mut<'_, ColonyRequests>| {
        let mut state = world.resource_mut::<ColonyState>();
        let mut carry = Carry::default();
        let mut at = [0.0; 3];
        if let Some(s) = supply {
            let item = state.items.take(s).ok_or_else(|| format!("no loose item {s}"))?;
            at = item.at;
            carry.load = Some(item.stock);
        }
        let r = Request::Cell { cell, expect, to };
        let id = request(&mut state, &mut requests, &mut carry, None, r, width, at, tick);
        if let Some(back) = carry.load.take() {
            state.put_loose(back, at);
        }
        Ok(id)
    })
}

/// **Place an order** (ORDERS-SIM-A) of `kind` for the placeholder colony with `dots` priority
/// dots (normal when `None`; held to the levels). `instant` is the explicit dev/test flag: the
/// order opens at once. Otherwise a drone flies it from the colony's first store
/// ([`designate::drone`]) and it opens when the drone arrives; with no store, or no place to fly
/// to, it is never delivered (its reason kept). Its id. Between ticks only.
pub fn offer(fauna: &mut Fauna, kind: DesignationKind, dots: Option<u8>, instant: bool) -> Result<u64, String> {
    install(fauna).map_err(|e| format!("{e:#}"))?;
    let geometry = geometry(fauna).ok();
    let knobs = fauna.config().settlement.orders;
    let tick = fauna.tick();
    let animal_at = |id: u64| {
        let view = fauna.view();
        view.animals.binary_search_by_key(&id, |a| a.id).ok().map(|k| {
            let p = view.animals[k].pose;
            [p.x, p.y_m, p.z]
        })
    };
    let delivery = if instant {
        Delivery::Instant
    } else {
        let g = geometry.ok_or_else(|| "a drone needs the world's Geometry resource".to_string())?;
        let state = fauna.ecs().resource::<ColonyState>();
        let probe = Designation::new(0, kind.clone(), tick, 0, Delivery::Instant);
        let place = probe.place(g.voxel_m, animal_at, |b| state.buildings.get(b).map(|b| b.origin));
        designate::drone(state, place, &knobs, tick, g.wrap_m())
    };
    let priority = knobs.dots(dots.unwrap_or(knobs.normal));
    let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
    let id = state.ids.take();
    state.designations.push(Designation::new(id, kind, tick, priority, delivery));
    Ok(id)
}

/// **Set order `id`'s priority dots** (ORDERS-SIM-A: the wheel on what you point at), held to
/// 1..=levels; the dots it now has. Between ticks only.
pub fn set_priority(fauna: &mut Fauna, id: u64, dots: u8) -> Result<u8, String> {
    let dots = fauna.config().settlement.orders.dots(dots);
    let mut state = state_mut(fauna)?;
    let d = state.designations.get_mut(id).ok_or_else(|| format!("no designation {id}"))?;
    d.priority = dots;
    Ok(dots)
}

/// **Dev op: cancel pending op `op`**: its stock back to its colonist's hands (standing, with
/// room) or loose at its site; one `Cancelled` receipt. Between ticks only.
pub fn cancel(fauna: &mut Fauna, op: OpId) -> Result<(), String> {
    install(fauna).map_err(|e| format!("{e:#}"))?;
    let tick = fauna.tick();
    let world = fauna.ecs_mut();
    let pending = world.resource::<ColonyState>().ops.0.get(&op).ok_or_else(|| format!("op {op} is not pending"))?;
    let (colonist, at) = (pending.colonist, pending.at);
    let entity = colonist.and_then(|c| world.resource::<IdIndex>().get(c)).filter(|&e| world.get::<Carry>(e).is_some());
    let mut carry = entity.and_then(|e| world.get_mut::<Carry>(e).map(|mut c| std::mem::take(&mut *c))).unwrap_or_default();
    world.resource_scope(|world, mut requests: bevy_ecs::world::Mut<'_, ColonyRequests>| {
        cancel_op(&mut world.resource_mut::<ColonyState>(), &mut requests, &mut carry, op, tick);
    });
    match entity {
        Some(e) => *world.get_mut::<Carry>(e).expect("taken above") = carry,
        None => {
            if let Some(held) = carry.load.take() {
                world.resource_mut::<ColonyState>().put_loose(held, at);
            }
        }
    }
    Ok(())
}

/// **Dev op: read op `op`'s receipt once** (a second read finds nothing).
pub fn take_receipt(fauna: &mut Fauna, op: OpId) -> Option<Receipt> {
    fauna.ecs_mut().get_resource_mut::<ColonyState>()?.receipts.0.remove(&op)
}

/// The colony's state (empty with no colony layer).
pub fn state(fauna: &Fauna) -> ColonyState {
    fauna.ecs().get_resource::<ColonyState>().cloned().unwrap_or_default()
}

/// The loose items, in id order.
pub fn items(fauna: &Fauna) -> Vec<LooseItem> {
    fauna.ecs().get_resource::<ColonyState>().map(|s| s.items.0.clone()).unwrap_or_default()
}

/// The claims, `(target, claimant)`, in target order.
pub fn claims(fauna: &Fauna) -> Vec<(Target, u64)> {
    fauna.ecs().get_resource::<ColonyState>().map(|s| s.claims.0.iter().map(|(&t, &by)| (t, by)).collect()).unwrap_or_default()
}

/// Every colonist standing in the roster, `(animal id, colonist)`, in id order.
pub fn colonists(fauna: &Fauna) -> Vec<(u64, Colonist)> {
    codec::body_records(fauna.ecs()).into_iter().map(|r| (r.id, r.colonist)).collect()
}

/// **FLEE-SITE: colonist `id`'s memory of the places it fled from** ([`Wary`]), if it is one.
pub fn wary(fauna: &Fauna, id: u64) -> Option<Wary> {
    let world = fauna.ecs();
    let entity = world.get_resource::<IdIndex>()?.get(id)?;
    world.get::<Colonist>(entity)?;
    world.get::<Wary>(entity).cloned()
}

/// **STATIONS-A: colonist `id`'s practice**, if it is one.
pub fn practice(fauna: &Fauna, id: u64) -> Option<Practice> {
    let world = fauna.ecs();
    let entity = world.get_resource::<IdIndex>()?.get(id)?;
    world.get::<Colonist>(entity)?;
    world.get::<Practice>(entity).copied()
}

/// **STATIONS-A, dev/test: set colonist `id`'s practice** (a fixture's history). Between ticks only.
pub fn set_practice(fauna: &mut Fauna, id: u64, practice: Practice) -> Result<(), String> {
    install(fauna).map_err(|e| format!("{e:#}"))?;
    fauna.reconcile();
    let world = fauna.ecs_mut();
    let entity = world.resource::<IdIndex>().get(id).ok_or_else(|| format!("no animal {id}"))?;
    if world.get::<Colonist>(entity).is_none() {
        return Err(format!("animal {id} is not a colonist"));
    }
    world.entity_mut(entity).insert(practice);
    Ok(())
}

/// Body `id`'s colony components, when it is a colonist.
pub fn colonist(fauna: &Fauna, id: u64) -> Option<(Colonist, Job, Carry, Needs)> {
    let world = fauna.ecs();
    let entity = world.resource::<IdIndex>().get(id)?;
    let e = world.entity(entity);
    Some((*e.get::<Colonist>()?, *e.get::<Job>()?, e.get::<Carry>()?.clone(), *e.get::<Needs>()?))
}

/// LATRINE: colonist `id`'s urge to go (its last reading and relief), when it is a colonist.
pub fn urge(fauna: &Fauna, id: u64) -> Option<Urge> {
    let world = fauna.ecs();
    let entity = world.resource::<IdIndex>().get(id)?;
    world.entity(entity).get::<Urge>().copied()
}

/// The newest published marks (version 0: none yet).
pub fn marks(fauna: &Fauna) -> Arc<ColonyMarks> {
    fauna.ecs().get_resource::<marks::PublishedMarks>().map(|m| m.0.clone()).unwrap_or_default()
}

/// **What the colony holds**, every owner summed (the carries on the colonists included), at the
/// plants' energy densities in `flora`.
pub fn holdings(fauna: &Fauna, flora: &cubarium_voxel_flora::FloraConfig) -> Holdings {
    let world = fauna.ecs();
    let Some(state) = world.get_resource::<ColonyState>() else { return Holdings::default() };
    let carries: Vec<Held> = codec::body_records(world).into_iter().flat_map(|r| [r.carry.load, r.carry.spear].into_iter().flatten()).collect();
    ledger::held(state.stocks().map(|(_, h)| &h.stock).chain(carries.iter().map(|h| &h.stock)), flora)
}

/// The colony's ledger (zero with no colony layer).
pub fn ledger(fauna: &Fauna) -> ColonyLedger {
    fauna.ecs().get_resource::<ColonyState>().map(|s| s.ledger).unwrap_or_default()
}

/// The last boundary's record.
pub fn pass(fauna: &Fauna) -> ColonyPass {
    fauna.ecs().get_resource::<ColonyPass>().copied().unwrap_or_default()
}

/// The colony boundary's stage times so far (zero with no colony layer).
pub fn times(fauna: &Fauna) -> ColonyTimes {
    fauna.ecs().get_resource::<ColonyTimes>().copied().unwrap_or_default()
}

/// The last Commit's record.
pub fn commit_pass(fauna: &Fauna) -> CommitPass {
    fauna.ecs().get_resource::<CommitPass>().copied().unwrap_or_default()
}

/// The route cache's counters.
pub fn route_counters(fauna: &Fauna) -> RouteCounters {
    fauna.ecs().get_resource::<RouteCache>().map(|r| r.counters).unwrap_or_default()
}

/// Ticks in `s` seconds.
pub fn ticks(s: f64) -> u64 {
    cubarium_voxel_fauna::SettlementConfig::ticks(s, TICK_HZ)
}

#[cfg(test)]
mod craft_sim_tests;
