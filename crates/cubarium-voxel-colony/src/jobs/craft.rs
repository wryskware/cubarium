//! Counted work at a grill or workbench. Ingredients make real trips, and stay at the
//! station between workers. The last worker carries the product home through ordinary haul.
//!
//! **Orders** (CRAFT-SIM; Wrysk, 2026-12-08: one crafting window for every crafting building,
//! an order either "make N" or "keep N in the store", "both options"). A building holds at most
//! one order ([`Order`]); setting one replaces the last:
//! - **make N** ([`order`]): makes N, then stops; the finished order stays shown (made N, none
//!   remaining) until another replaces it or it is cancelled;
//! - **keep N** ([`keep`]): makes one whenever the stores (and loose items) hold fewer than N of
//!   its product ([`stored`]; a product still in a colonist's hands is not counted, so it can
//!   overshoot by one);
//! - **cancel** ([`cancel`]): clears the order. The one being made is dropped: the work done on
//!   it is lost, the ingredients already at the station stay there as its inputs (shown, and
//!   used by the next order), and an ingredient on its way goes back to a store by ordinary
//!   haul.
//!
//! Work waits ([`waiting`]) while the stores have no room for the product (`store_full`), while
//! an ingredient is in no store (`no_meat`, `no_wood`, `no_stone`; `no_water` when the last
//! search of a free colonist found none, [`crate::ColonyState::craft_dry`]), or, everything to
//! hand, while nobody takes it (`nobody_free`).

use cubarium_voxel::Material;
use cubarium_voxel_fauna::{Actions, Animal, Fauna, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::{DugParcel, Site};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::boundary::{Ctx, Frozen, Out, Seat};
use crate::commit::CommitCx;
use crate::jobs::{Job, JobKind, Phase, Spot};
use crate::ops::{Amounts, Op, Outcome, Reject, Request, WaterAt};
use crate::route::{Goal, GoalKey, RouteCache, Travel};
use crate::{BioFood, Building, BuildingKind, ColonyState, DesignationKind, Held, Lot, LotKey, Stock, Target};

pub const READY: bool = true;
const WOOD: LotKey = LotKey::Bio(BioFood::Wood);
const MEAT: LotKey = LotKey::Bio(BioFood::Meat);
const ROCK: LotKey = LotKey::Cells(Material::Rock as u8);

/// **A building's order and its inputs** (module note). A save from before CRAFT-SIM holds only
/// `remaining` and `inputs`: a make order of `remaining` (none made yet).
#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "OrderSaved")]
pub struct Order {
    /// A make order's products still to make (0 for a keep order).
    pub remaining: u32,
    /// The ingredients at the station.
    pub inputs: Vec<Held>,
    /// CRAFT-SIM: the order's N (0: no order, or an older save's make order: `remaining`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub count: u32,
    /// CRAFT-SIM: a keep-N order (else make N).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keep: bool,
    /// CRAFT-SIM: products made since the order was set.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub made: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// An [`Order`] as saved. A save from before CRAFT-SIM has no `count`: its make order of
/// `remaining` reads with that N, so it stays shown as made once it finishes, as a new one does.
#[derive(Deserialize)]
struct OrderSaved {
    remaining: u32,
    inputs: Vec<Held>,
    #[serde(default)]
    count: u32,
    #[serde(default)]
    keep: bool,
    #[serde(default)]
    made: u32,
}

impl From<OrderSaved> for Order {
    fn from(s: OrderSaved) -> Order {
        let count = if s.count == 0 && !s.keep { s.remaining } else { s.count };
        Order { remaining: s.remaining, inputs: s.inputs, count, keep: s.keep, made: s.made }
    }
}

impl Order {
    pub fn empty(&self) -> bool {
        self.remaining == 0 && self.inputs.is_empty() && self.count == 0 && !self.keep && self.made == 0
    }

    /// Whether it holds an order (a finished make order still counts: it is shown).
    pub fn active(&self) -> bool {
        self.count > 0 || self.remaining > 0
    }

    /// The order's N.
    pub fn n(&self) -> u32 {
        if self.keep { self.count } else { self.count.max(self.made.saturating_add(self.remaining)) }
    }

    fn held(&self, key: LotKey) -> f64 {
        self.inputs.iter().find(|h| h.stock.key() == key).map_or(0.0, |h| h.stock.qty())
    }

    fn take(&mut self, key: LotKey, qty: f64) -> Stock {
        let h = self.inputs.iter_mut().find(|h| h.stock.key() == key).expect("recipe checked");
        // A draw can differ from the requested measure by a few ulps.
        let available = h.stock.qty();
        let take = if available - qty <= qty * 1e-12 { available } else { qty };
        let stock = h.stock.split(take).expect("positive recipe quantity");
        self.inputs.retain(|h| !h.stock.is_empty());
        stock
    }
}

/// **Set a "make N" order** at grill or workbench `building` (module note), replacing any order.
/// Between ticks only.
pub fn order(fauna: &mut Fauna, building: u64, count: u32) -> Result<(), String> {
    set(fauna, building, count, false)
}

/// **CRAFT-SIM: set a "keep N in the store" order** at grill or workbench `building` (module
/// note), replacing any order. Between ticks only.
pub fn keep(fauna: &mut Fauna, building: u64, count: u32) -> Result<(), String> {
    set(fauna, building, count, true)
}

fn set(fauna: &mut Fauna, building: u64, count: u32, keep: bool) -> Result<(), String> {
    let mut state = crate::state_mut(fauna)?;
    let b = state.buildings.get_mut(building).ok_or_else(|| format!("no building {building}"))?;
    if !matches!(b.kind, BuildingKind::Grill | BuildingKind::Workbench) || count == 0 {
        return Err("order a positive count at a grill or workbench".into());
    }
    let inputs = std::mem::take(&mut b.craft.inputs);
    b.craft = Order { remaining: if keep { 0 } else { count }, inputs, count, keep, made: 0 };
    Ok(())
}

/// **CRAFT-SIM: cancel building `building`'s order** (module note: the inputs stay at the
/// station). Refused for a building that is not a grill or workbench, or holds no order.
/// Between ticks only.
pub fn cancel(fauna: &mut Fauna, building: u64) -> Result<(), String> {
    let mut state = crate::state_mut(fauna)?;
    let b = state.buildings.get_mut(building).ok_or_else(|| format!("no building {building}"))?;
    if !matches!(b.kind, BuildingKind::Grill | BuildingKind::Workbench) {
        return Err(format!("building {building} takes no crafting order"));
    }
    if !b.craft.active() {
        return Err(format!("building {building} has no order to cancel"));
    }
    let inputs = std::mem::take(&mut b.craft.inputs);
    b.craft = Order { inputs, ..Order::default() };
    Ok(())
}

/// Whether any building may want work (the boundary's gate: a complete building with an order
/// not done).
pub(crate) fn ordered(state: &ColonyState) -> bool {
    state.buildings.0.iter().any(|b| b.complete && (b.craft.remaining > 0 || b.craft.keep))
}

/// **What a building's order makes**: its product's lot key (none for a kind that crafts nothing).
pub fn product(kind: BuildingKind) -> Option<LotKey> {
    match kind {
        BuildingKind::Grill => Some(LotKey::Meal { cooked: true }),
        BuildingKind::Workbench => Some(LotKey::Spear),
        _ => None,
    }
}

/// **The stores' (and loose items') count of `key`, in item units** (a keep order's measure).
pub fn stored(state: &ColonyState, key: LotKey, units: &cubarium_voxel_fauna::ItemUnits) -> f64 {
    let lots = state.stores.0.iter().filter_map(|s| s.lot(key)).map(|h| h.stock.items(units));
    let loose = state.items.0.iter().filter(|i| i.stock.stock.key() == key).map(|i| i.stock.stock.items(units));
    lots.chain(loose).sum()
}

/// One product's quantity in its store measure, and that measure.
fn product_room_need(kind: BuildingKind, config: &SettlementConfig) -> (f64, crate::stock::Measure) {
    match kind {
        BuildingKind::Grill => (config.units.meal, crate::stock::Measure::Organic),
        _ => (1.0, crate::stock::Measure::Cells),
    }
}

/// Whether some store has room for one more of `b`'s product.
fn room_for_product(state: &ColonyState, b: &Building, config: &SettlementConfig) -> bool {
    let (qty, m) = product_room_need(b.kind, config);
    state.stores.0.iter().any(|s| crate::assign::store_room(state, s.id, None, m) + 1e-12 >= qty)
}

/// **Whether building `b`'s order wants one made now**: built, and a make order with some still
/// to make, or a keep order whose product the stores hold fewer than N of.
pub fn wanted(state: &ColonyState, b: &Building, config: &SettlementConfig) -> bool {
    if !b.complete || !b.craft.active() {
        return false;
    }
    if b.craft.keep {
        product(b.kind).is_some_and(|key| stored(state, key, &config.units) + 1e-9 < f64::from(b.craft.count))
    } else {
        b.craft.remaining > 0
    }
}

fn ingredients(kind: BuildingKind, config: &SettlementConfig) -> Vec<(LotKey, f64)> {
    let k = config.wood_meat;
    match kind {
        BuildingKind::Grill => vec![(MEAT, config.units.meal), (WOOD, k.meal_wood), (LotKey::Water, k.meal_water_m3)],
        BuildingKind::Workbench => vec![(WOOD, k.spear_wood), (ROCK, f64::from(k.spear_stone))],
        _ => Vec::new(),
    }
}

fn missing(b: &Building, config: &SettlementConfig) -> Option<(LotKey, f64)> {
    ingredients(b.kind, config).into_iter().find_map(|(key, qty)| {
        let left = qty - b.craft.held(key);
        (left > 1e-12 * qty).then_some((key, left))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    Supply { store: u64, key: LotKey, qty: f64 },
    Water { from: WaterAt, stand: Site, qty: f64 },
    Work,
    Equip { store: u64 },
}

fn station_at(b: &Building, world: &cubarium_voxel::Config) -> [f64; 3] {
    match b.kind {
        BuildingKind::Grill => crate::blueprints::grill_at(b.origin, world),
        _ => b.at(world.voxel_m),
    }
}

fn station_goal(f: &Ctx<'_>, b: &Building) -> Goal {
    Goal { key: GoalKey::Building(b.id), at: station_at(b, f.world.config), reach_m: f.knobs.reach_m }
}

fn store_goal(f: &Ctx<'_>, store: &crate::Store) -> Goal {
    Goal { key: GoalKey::Store(store.id), at: store.at, reach_m: f.knobs.reach_m }
}

pub(crate) fn candidates(
    f: &Ctx<'_>,
    state: &ColonyState,
    routes: &mut RouteCache,
    field: &FxHashMap<usize, u32>,
    seat: &Seat,
    food_only: bool,
    dry: &mut Vec<(u64, bool)>,
) -> Vec<(Job, Goal, bool)> {
    let mut jobs = Vec::new();
    let Some(founder) = seat.body.founder else { return jobs };
    let Some(graph) = routes.epoch(founder).map(|e| e.graph.clone()) else { return jobs };
    let reachable = |routes: &mut RouteCache, goal: &Goal| {
        routes.resolve(founder, goal, f.wrap).and_then(|s| graph.face(s)).and_then(|i| field.get(&i)).copied()
    };
    let mut push = |target, task, goal, food| {
        jobs.push((
            Job { kind: JobKind::Craft, phase: Phase::Travel, target: Some(target), craft: Some(task), ..Job::default() },
            goal,
            food,
        ));
    };
    let hunt = state.stations.holding(seat.id).is_some()
        || state.designations.list.iter().any(|d| d.offered(f.tick) && matches!(d.kind, DesignationKind::Hunt { .. }));
    if hunt && seat.carry.spear.is_none() {
        for s in state.stores.0.iter().filter(|s| s.lot(LotKey::Spear).is_some()) {
            push(Target::ArmAtStore(s.id), Task::Equip { store: s.id }, store_goal(f, s), true);
        }
    }
    for b in state.buildings.0.iter().filter(|b| wanted(state, b, f.knobs) && room_for_product(state, b, f.knobs)) {
        let food = b.kind == BuildingKind::Grill;
        let target = Target::Workshop(b.id);
        let goal = station_goal(f, b);
        if (food_only && !food) || state.claims.holder(target).is_some() || reachable(routes, &goal).is_none() {
            continue;
        }
        match missing(b, f.knobs) {
            None => push(target, Task::Work, goal, food),
            Some((LotKey::Water, left)) => {
                let qty = left.min(super::fetch::load_m3(f.knobs));
                if qty <= 0.0 {
                    continue;
                }
                let mut best =
                    super::fetch::nearest_water(f, state, routes, field, founder, seat.id, qty, true).map(|(steps, stand, cell)| {
                        (steps, WaterAt::Cell(cell), stand, super::dig::stand_goal(stand, f.voxel_m, f.knobs.reach_m))
                    });
                for tank in crate::cisterns_in(state, f.knobs, &f.world) {
                    if !tank.complete || tank.m3 + 1e-12 < qty {
                        continue;
                    }
                    let Some(b) = state.buildings.get(tank.building) else { continue };
                    let goal = Goal {
                        key: GoalKey::Building(b.id),
                        at: crate::blueprints::cistern_at(f.config, b.origin, f.voxel_m),
                        reach_m: f.knobs.reach_m,
                    };
                    if let Some(site) = routes.resolve(founder, &goal, f.wrap)
                        && let Some(steps) = graph.face(site).and_then(|i| field.get(&i)).copied()
                        && best.as_ref().is_none_or(|(s, ..)| steps <= *s)
                    {
                        best = Some((steps, WaterAt::Cistern(b.id), site, goal));
                    }
                }
                dry.push((b.id, best.is_none()));
                if let Some((_, from, stand, goal)) = best {
                    push(target, Task::Water { from, stand, qty }, goal, food);
                }
            }
            Some((key, left)) => {
                for s in &state.stores.0 {
                    if let Some(h) = s.lot(key) {
                        let capacity =
                            if key == ROCK { f64::from(f.knobs.dig.load_cells.max(1)) } else { f.knobs.carry_load(seat.body.body) };
                        let qty = left.min(h.stock.qty()).min(capacity);
                        if qty <= 0.0 {
                            continue;
                        }
                        push(target, Task::Supply { store: s.id, key, qty }, store_goal(f, s), food);
                    }
                }
            }
        }
    }
    jobs
}

pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    let task = me.job.craft?;
    if me.job.phase == Phase::Deliver || task == Task::Work {
        let Target::Workshop(id) = me.job.target? else { return None };
        return Some(station_goal(f, f.state.buildings.get(id)?));
    }
    match task {
        Task::Equip { store } | Task::Supply { store, .. } => Some(store_goal(f, f.state.stores.get(store)?)),
        Task::Water { from: WaterAt::Cistern(id), .. } => super::haul::dest_goal(f, super::Dest::Cistern(id)),
        Task::Water { stand, .. } => Some(super::dig::stand_goal(stand, f.voxel_m, f.knobs.reach_m)),
        Task::Work => None,
    }
}

pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let Some(task) = job.craft else {
        out.push(Out::Done);
        return;
    };
    out.push(Out::Hold(Actions::REST));
    if job.phase == Phase::Await {
        let Some(op) = job.op else {
            out.push(Out::Done);
            return;
        };
        if let Some(r) = f.state.receipts.0.get(&op) {
            out.push(Out::Consume(op));
            if matches!(r.outcome, Outcome::Committed(_)) && job.count == 0 && matches!(task, Task::Supply { .. } | Task::Water { .. }) {
                out.push(Out::Job(job.at(Phase::Deliver, f.tick)));
            } else {
                out.push(Out::Done);
            }
        } else if !f.state.ops.0.contains_key(&op) {
            out.push(Out::Done);
        }
        return;
    }
    // CRAFT-SIM: an order cancelled (or met) under it ends its work at the station (module note).
    if let Some(Target::Workshop(id)) = job.target
        && f.state.buildings.get(id).is_none_or(|b| !b.craft.active() || (!b.craft.keep && b.craft.remaining == 0))
    {
        out.push(Out::Done);
        return;
    }
    let Some(goal) = goal(f, me) else {
        out.push(Out::Done);
        return;
    };
    let spot = match (job.phase, task) {
        (Phase::Travel | Phase::Work, Task::Water { from: WaterAt::Cell(c), .. }) => super::dig::cell_point(c, f.voxel_m),
        _ => goal.at,
    };
    match super::arrive(f, body, &goal, f.knobs.reach_m, Spot::Point(spot)) {
        Travel::Go(a) => {
            out.push(Out::Hold(a));
            return;
        }
        Travel::Blocked(why) => {
            out.push(Out::Block(why));
            out.push(Out::Done);
            return;
        }
        Travel::Arrived => {}
    }
    let building = match job.target {
        Some(Target::Workshop(b)) => Some(b),
        _ => None,
    };
    let request = if job.phase == Phase::Deliver {
        let Some(building) = building else {
            out.push(Out::Done);
            return;
        };
        Request::Stage { building }
    } else {
        match task {
            Task::Supply { store, key, qty } => Request::StoreOut { store, key, want: qty },
            Task::Equip { store } => Request::Equip { store },
            Task::Work => {
                let Some(b) = building.and_then(|id| f.state.buildings.get(id)) else {
                    out.push(Out::Done);
                    return;
                };
                let k = f.knobs.wood_meat;
                let duration = if b.kind == BuildingKind::Grill { k.cook_s } else { k.spear_s };
                let progress = job.progress + 1.0 / f64::from(TICK_HZ);
                if progress + 1e-9 < duration {
                    out.push(Out::Job(Job { progress, ..job.at(Phase::Work, f.tick) }));
                    return;
                }
                Request::Make { building: b.id }
            }
            Task::Water { from, qty, .. } => {
                let progress = job.progress + 1.0 / f64::from(TICK_HZ);
                if progress + 1e-9 < f.knobs.cistern.fill_s {
                    out.push(Out::Job(Job { progress, ..job.at(Phase::Work, f.tick) }));
                    return;
                }
                match from {
                    WaterAt::Cell(cell) => Request::Draw { cell, want: qty },
                    WaterAt::Cistern(building) => Request::DrawCistern { building, want: qty },
                }
            }
        }
    };
    out.push(Out::Job(Job { count: u32::from(job.phase == Phase::Deliver), ..job.at(Phase::Await, f.tick) }));
    out.push(Out::Request(request));
}

fn station<'a>(cx: &'a CommitCx<'_>, op: &Op, id: u64) -> Result<&'a Building, Reject> {
    let b = cx.state.buildings.get(id).filter(|b| b.complete && b.craft.active() && (b.craft.keep || b.craft.remaining > 0)).ok_or(Reject::TargetGone)?;
    if op.colonist.is_none() || cx.state.claims.holder(Target::Workshop(id)) != op.colonist {
        return Err(Reject::Refused);
    }
    if !cx.in_reach(op.colonist, station_at(b, &cx.world.config())) {
        return Err(Reject::OutOfReach);
    }
    Ok(b)
}

pub(crate) fn stage(cx: &mut CommitCx<'_>, op: &mut Op, id: u64) -> Outcome {
    let b = match station(cx, op, id) {
        Ok(b) => b,
        Err(e) => return Outcome::Rejected(e),
    };
    let Some((key, left)) = missing(b, cx.knobs()) else { return Outcome::Rejected(Reject::WrongStock) };
    let Some(h) = op.stock.as_ref() else { return Outcome::Rejected(Reject::WrongStock) };
    if h.stock.key() != key || h.stock.qty() > left + 1e-12 {
        return Outcome::Rejected(Reject::WrongStock);
    }
    let h = op.stock.take().unwrap();
    let inputs = &mut cx.state.buildings.get_mut(id).unwrap().craft.inputs;
    if let Some(existing) = inputs.iter_mut().find(|s| s.stock.key() == key) {
        existing.stock.merge(h.stock).expect("same stock key");
    } else {
        inputs.push(h);
    }
    Outcome::Committed(Amounts::default())
}

pub(crate) fn make(cx: &mut CommitCx<'_>, op: &mut Op, id: u64) -> Outcome {
    let b = match station(cx, op, id) {
        Ok(b) => b,
        Err(e) => return Outcome::Rejected(e),
    };
    if missing(b, cx.knobs()).is_some() {
        return Outcome::Rejected(Reject::WrongStock);
    }
    let portion = cx.knobs().units.meal;
    let k = cx.knobs().wood_meat;
    let b = cx.state.buildings.get_mut(id).unwrap();
    let stock = match b.kind {
        BuildingKind::Grill => {
            let Stock::Bio { amount, .. } = b.craft.take(MEAT, portion) else { unreachable!() };
            let Stock::Bio { amount: mut fuel, .. } = b.craft.take(WOOD, k.meal_wood) else { unreachable!() };
            let water = b.craft.take(LotKey::Water, k.meal_water_m3).m3();
            cx.state.ledger.water_cooked_m3 += water;
            cx.world.apply(cubarium_voxel::Command::AddAtmosphere { volume_m3: water });
            let [x, y, z] = b.origin;
            let mut ash = DugParcel::default();
            let minerals = cubarium_voxel_flora::Taken { mineral: std::mem::take(&mut fuel.mineral), ..Default::default() };
            ash.mineral = minerals.mineral;
            if cx.flora.return_from_colony(Site { x, y, z }, ash).is_ok() {
                cx.state.ledger.to_flora(minerals);
            } else {
                fuel.mineral = minerals.mineral;
            }
            cx.state.ledger.burned(fuel);
            Stock::Meal { parts: vec![Lot { food: BioFood::Meat, amount }], cooked: true }
        }
        BuildingKind::Workbench => {
            let Stock::Bio { amount: wood, .. } = b.craft.take(WOOD, k.spear_wood) else { unreachable!() };
            let Stock::Cells { count: stone, parcels, .. } = b.craft.take(ROCK, f64::from(k.spear_stone)) else { unreachable!() };
            Stock::Spears(vec![crate::stock::Spear { wood, stone, parcels }])
        }
        _ => return Outcome::Rejected(Reject::Refused),
    };
    b.craft.remaining = b.craft.remaining.saturating_sub(1);
    b.craft.made = b.craft.made.saturating_add(1);
    let id = cx.new_id();
    let owner = cx.give_back(op.colonist, Held { id, stock }, op.at);
    Outcome::Committed(Amounts { stock: Some(owner.id()), ..Amounts::default() })
}

pub(crate) fn equip(cx: &mut CommitCx<'_>, op: &mut Op, store: u64) -> Outcome {
    let Some(by) = op.colonist else { return Outcome::Rejected(Reject::ClaimantGone) };
    if !cx.carries.get(&by).is_some_and(|c| c.spear.is_none() && c.load.is_none()) {
        return Outcome::Rejected(Reject::NoRoom);
    }
    let result = crate::commit::store_out(cx, op, store, LotKey::Spear, 1.0);
    if matches!(result, Outcome::Committed(_)) {
        let carry = cx.carries.get_mut(&by).unwrap();
        carry.spear = carry.load.take();
        cx.bodies.equip_spear(by);
    }
    result
}

pub(crate) fn draw_cistern(cx: &mut CommitCx<'_>, op: &mut Op, id: u64, want: f64) -> Outcome {
    let Some(b) = cx.state.buildings.get(id).filter(|b| b.complete && b.kind == BuildingKind::Cistern) else {
        return Outcome::Rejected(Reject::TargetGone);
    };
    let wc = cx.world.config().clone();
    if !cx.in_reach(op.colonist, crate::blueprints::cistern_at(cx.config, b.origin, wc.voxel_m)) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    let Some(by) = op.colonist else { return Outcome::Rejected(Reject::ClaimantGone) };
    if !cx.carries.get(&by).is_some_and(|c| c.load.is_none()) {
        return Outcome::Rejected(Reject::NoRoom);
    }
    let mut left = want.min(super::fetch::load_m3(cx.knobs()));
    if !(left > 0.0 && want.is_finite()) {
        return Outcome::Rejected(Reject::WrongStock);
    }
    let mut got = 0.0;
    for [x, y, z] in crate::blueprints::cistern_inside(cx.knobs(), b.origin, &wc).into_iter().rev() {
        let took = -cx.world.apply(cubarium_voxel::Command::RemoveWater { x: i64::from(x), y, z, volume_m3: left });
        got += took;
        left -= took;
        if left <= 0.0 {
            break;
        }
    }
    if got <= 0.0 {
        return Outcome::Rejected(Reject::TargetGone);
    }
    cx.state.ledger.water_from_world_m3 += got;
    let id = cx.new_id();
    cx.give_back(Some(by), Held { id, stock: Stock::Water { m3: got } }, op.at);
    Outcome::Committed(Amounts { m3: got, ..Amounts::default() })
}

// ------------------------------------------------------------------ the colony window's rows

/// One recipe's row: its key, its work, what it takes (`crate::query::RecipeRow`).
fn recipe(kind: BuildingKind, config: &SettlementConfig) -> Option<crate::query::RecipeRow> {
    use crate::query::{RecipeRow, TakeRow};
    let k = config.wood_meat;
    let u = config.units;
    let take = |item: crate::Item, amount: f64, unit: &str| TakeRow { item: item.name().into(), amount, unit: unit.into() };
    let per = |qty: f64, unit: f64| if unit > 0.0 { qty / unit } else { 0.0 };
    match kind {
        BuildingKind::Grill => Some(RecipeRow {
            key: "meal".into(),
            work_min: k.cook_s / 60.0,
            takes: vec![
                take(crate::Item::Meat, per(u.meal, u.meat), "item"),
                take(crate::Item::Wood, per(k.meal_wood, u.wood), "item"),
                take(crate::Item::Water, k.meal_water_m3 * 1000.0, "l"),
            ],
        }),
        BuildingKind::Workbench => Some(RecipeRow {
            key: "spear".into(),
            work_min: k.spear_s / 60.0,
            takes: vec![take(crate::Item::Wood, per(k.spear_wood, u.wood), "item"), take(crate::Item::Stone, f64::from(k.spear_stone), "cell")],
        }),
        _ => None,
    }
}

/// **Why building `b`'s order waits** (module note), `None` when it does not: not built, no
/// order, its order met, or a colonist at it.
pub fn waiting(state: &ColonyState, b: &Building, config: &SettlementConfig, world: &cubarium_voxel::VoxelView<'_>) -> Option<&'static str> {
    if !wanted(state, b, config) || state.claims.holder(Target::Workshop(b.id)).is_some() {
        return None;
    }
    if !room_for_product(state, b, config) {
        return Some("store_full");
    }
    let in_store = |key: LotKey| state.stores.0.iter().any(|s| s.lot(key).is_some_and(|h| h.stock.qty() > 0.0));
    // Each ingredient the station still lacks, in the recipe's order: the first one to be had
    // nowhere is why it waits.
    for (key, qty) in ingredients(b.kind, config) {
        let left = qty - b.craft.held(key);
        if left <= 1e-12 * qty {
            continue;
        }
        let why = match key {
            LotKey::Water => {
                let want = left.min(super::fetch::load_m3(config));
                let tank = crate::cisterns_in(state, config, world).iter().any(|t| t.complete && t.m3 + 1e-12 >= want);
                (!tank && state.craft_dry.contains(&b.id)).then_some("no_water")
            }
            k if in_store(k) => None,
            k if k == MEAT => Some("no_meat"),
            k if k == WOOD => Some("no_wood"),
            k if k == ROCK => Some("no_stone"),
            _ => None,
        };
        if why.is_some() {
            return why;
        }
    }
    Some("nobody_free")
}

/// **CRAFT-SIM: the colony window's crafting rows** (`query("colony")`'s `crafting`): one per
/// grill and workbench, built or not, in id order.
pub fn rows(fauna: &Fauna, world: &cubarium_voxel::VoxelView<'_>) -> Vec<crate::query::CraftingRow> {
    use crate::query::{CraftOrderRow, CraftingRow, MakingRow};
    let Some(state) = fauna.ecs().get_resource::<ColonyState>() else { return Vec::new() };
    let config = &fauna.config().settlement;
    let jobs: FxHashMap<u64, Job> = crate::codec::body_records(fauna.ecs()).into_iter().map(|r| (r.id, r.job)).collect();
    let k = config.wood_meat;
    state
        .buildings
        .0
        .iter()
        .filter(|b| product(b.kind).is_some())
        .map(|b| {
            let recipe = recipe(b.kind, config);
            let key = recipe.as_ref().map_or_else(String::new, |r| r.key.clone());
            let order = b.craft.active().then(|| {
                let remaining = if b.craft.keep {
                    let have = product(b.kind).map_or(0.0, |p| stored(state, p, &config.units));
                    (f64::from(b.craft.count) - have).ceil().max(0.0) as u32
                } else {
                    b.craft.remaining
                };
                CraftOrderRow { recipe: key, mode: if b.craft.keep { "keep" } else { "make" }.into(), count: b.craft.n(), made: b.craft.made, remaining }
            });
            let making = state.claims.holder(Target::Workshop(b.id)).map(|colonist| {
                let duration = if b.kind == BuildingKind::Grill { k.cook_s } else { k.spear_s };
                let progress = jobs
                    .get(&colonist)
                    .filter(|j| j.kind == JobKind::Craft && j.craft == Some(Task::Work) && duration > 0.0)
                    .map_or(0.0, |j| (j.progress / duration).clamp(0.0, 1.0));
                MakingRow { colonist, progress }
            });
            CraftingRow {
                id: b.id,
                kind: b.kind.name().into(),
                built: b.complete,
                recipes: recipe.into_iter().collect(),
                order,
                making,
                waiting: waiting(state, b, config, world).map(Into::into),
                inputs_held: b.craft.inputs.iter().map(|h| h.stock.item().name().to_string()).collect(),
            }
        })
        .collect()
}
