//! Counted work at a grill or workbench. Ingredients make real trips, and stay at the
//! station between workers. The last worker carries the product home through ordinary haul.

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

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub remaining: u32,
    pub inputs: Vec<Held>,
}

impl Order {
    pub fn empty(&self) -> bool {
        self.remaining == 0 && self.inputs.is_empty()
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

pub fn order(fauna: &mut Fauna, building: u64, count: u32) -> Result<(), String> {
    let mut state = crate::state_mut(fauna)?;
    let b = state.buildings.get_mut(building).ok_or_else(|| format!("no building {building}"))?;
    if !matches!(b.kind, BuildingKind::Grill | BuildingKind::Workbench) || count == 0 {
        return Err("order a positive count at a grill or workbench".into());
    }
    b.craft.remaining = b.craft.remaining.checked_add(count).ok_or("too many products ordered")?;
    Ok(())
}

pub(crate) fn ordered(state: &ColonyState) -> bool {
    state.buildings.0.iter().any(|b| b.complete && b.craft.remaining > 0)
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
    for b in state.buildings.0.iter().filter(|b| b.complete && b.craft.remaining > 0) {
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
    let b = cx.state.buildings.get(id).filter(|b| b.complete && b.craft.remaining > 0).ok_or(Reject::TargetGone)?;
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
    b.craft.remaining -= 1;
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
