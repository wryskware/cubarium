//! **Eat from a store** (J-GATHER; colony P1 §2.5.3, §2.5.5): `SeekingFood` → the store → a
//! `Feed` request.
//!
//! **Eating stays the body's own** (§2.5.5). The colony adds one preference: a colonist whose
//! body wants food — its own eating latch is on ([`cubarium_voxel_fauna::Animal::eating`], the
//! lineage's rule 7: on-phase, stomach low) — eats from a store when one it can reach holds
//! food. Otherwise it stays idle, so its own rules forage for it.
//!
//! **Needs come first** ([`need`], called from the serial assignment pass for each idle,
//! awake, standing colonist): hungry with a reachable store holding food → an eat job; hungry
//! with none → [`Need::Body`]: LANDING-PROVISIONS, it takes food work (a hunt, a butcher, a
//! fruit gather, a haul of food; danger still weighs the offer) as its way of eating, and other
//! work stays closed; with no food work it takes, it stays idle; not hungry → the sleep job's
//! turn ([`crate::jobs::sleep::need`]), then work.
//!
//! The machine:
//! 1. **`SeekingFood`**: travel to the store along the route, holding the body's actions with
//!    `feed` at 0, so it never also bites wild food (one budget). The latch off, or the store
//!    empty of food, ends the job.
//! 2. Within reach it asks for a **`Feed`** of the store's lot its gut gains most from per
//!    organic unit ([`edible_for`]: its lineage's `yield_by_food`, a meal's lots weighted by their
//!    organic matter; ties in key order, fruit before meat) and turns to **`Await`**. The Commit feeds at most the stomach's room
//!    (`fauna::step::swallow_bounded`), and the rest stays stored.
//! 3. **`Await`** the receipt (read once). Committed with the latch still on and food left: one
//!    more `Feed` (at most [`MAX_FEEDS`] a visit). Else done.

use cubarium_voxel_fauna::{Actions, Animal, FaunaConfig, Founder, RouteGraph, SettlementConfig, TICK_HZ};
use rustc_hash::FxHashMap;

use crate::boundary::{Ctx, Frozen, Out, Seat};
use crate::buildings::Store;
use crate::jobs::{Dest, Job, JobKind, Phase};
use crate::ops::{Outcome, Request};
use crate::route::{Goal, GoalKey, RouteCache, Travel};
use crate::stock::{LotKey, Stock};
use crate::ColonyState;

/// Whether this job plans and commits.
pub const READY: bool = true;

/// `Feed`s one visit asks for at most (a loop bound, not a knob: a store holds one lot per key).
pub const MAX_FEEDS: u32 = 8;

/// **What an idle colonist's body needs first** (module note).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Need {
    /// Take this job (an eat or a sleep).
    Job(Job),
    /// Stay idle: the body's own rules see to it.
    Body,
    /// Free for work.
    Free,
}

/// Whether body `a` wants food: its own eating latch.
pub fn hungry(a: &Animal) -> bool {
    a.eating
}

/// Whether `s` holds something a gut takes.
fn edible_stock(s: &Stock) -> bool {
    match s {
        Stock::Bio { food, amount } => food.gut().is_some() && amount.organic > 0.0,
        Stock::Meal { parts, .. } => parts.iter().any(|l| l.food.gut().is_some() && l.amount.organic > 0.0),
        _ => false,
    }
}

/// The store's first lot (key order) a gut takes.
pub fn edible(store: &Store) -> Option<LotKey> {
    store.lots.iter().find(|h| edible_stock(&h.stock)).map(|h| h.stock.key())
}

/// What body `a`'s gut gains per organic unit of `s`: its lineage's yield of the food, a meal's
/// lots weighted by their organic matter (FOOD-STAPLE).
fn gain(s: &Stock, a: &Animal, config: &FaunaConfig) -> f64 {
    let Some(f) = a.founder else { return 0.0 };
    let y = &config.founder(f).yield_by_food;
    let of = |food: crate::stock::BioFood| food.gut().map_or(0.0, |g| y[g.index()]);
    match s {
        Stock::Bio { food: crate::BioFood::Meat, .. } => of(crate::BioFood::Meat) * config.settlement.wood_meat.raw_share,
        Stock::Bio { food, .. } => of(*food),
        Stock::Meal { parts, .. } => {
            let total: f64 = parts.iter().filter(|l| l.food.gut().is_some()).map(|l| l.amount.organic.max(0.0)).sum();
            if total > 0.0 { parts.iter().map(|l| of(l.food) * l.amount.organic.max(0.0)).sum::<f64>() / total } else { 0.0 }
        }
        _ => 0.0,
    }
}

/// **The store's lot body `a` eats** (FOOD-STAPLE): of the lots a gut takes, the one its gut
/// gains most from per organic unit ([`gain`]); ties in key order (fruit, meat, meals). The
/// raw meat lot is available only below the raw-food fullness threshold.
pub fn edible_for(store: &Store, a: &Animal, config: &FaunaConfig) -> Option<LotKey> {
    let mut best: Option<(f64, LotKey)> = None;
    for h in store.lots.iter().filter(|h| edible_stock(&h.stock)) {
        if h.stock.key() == LotKey::Bio(crate::BioFood::Meat) {
            let phys = config.founder(a.founder?);
            if a.stomach.organic() > phys.gut.capacity(a.body) * config.settlement.wood_meat.raw_fullness { continue; }
        }
        let g = gain(&h.stock, a, config);
        if best.is_none_or(|(b, _)| g > b) {
            best = Some((g, h.stock.key()));
        }
    }
    best.map(|(_, k)| k)
}

/// Whether an idle colonist may have a need the colony answers: a store holds food, or a
/// shelter stands (the boundary prepares routes for idle colonists then).
pub(crate) fn needs_work(state: &ColonyState) -> bool {
    state.stores.0.iter().any(|s| edible(s).is_some()) || crate::jobs::sleep::shelters(state).next().is_some()
}

/// **The nearest of `goals` by route steps** from the field `field` (ties by id): the
/// assignment pass's rule for a need's destination. `None` when none is reachable.
pub(crate) fn nearest(
    f: &Ctx<'_>,
    routes: &mut RouteCache,
    founder: Founder,
    graph: &RouteGraph,
    field: &FxHashMap<usize, u32>,
    goals: impl Iterator<Item = (u64, Goal)>,
) -> Option<u64> {
    let mut best: Option<(u32, u64)> = None;
    for (id, goal) in goals {
        let Some(site) = routes.resolve(founder, &goal, f.wrap) else { continue };
        let Some(node) = graph.face(site) else { continue };
        let Some(&steps) = field.get(&node) else { continue };
        if best.is_none_or(|b| (steps, id) < b) {
            best = Some((steps, id));
        }
    }
    best.map(|(_, id)| id)
}

/// A store's goal (the haul's: one key, one point).
fn store_goal(f: &Ctx<'_>, s: &Store) -> Goal {
    Goal { key: GoalKey::Store(s.id), at: s.at, reach_m: f.knobs.reach_m }
}

/// **The need pass** for idle colonist `seat` (module note), with its lineage's prepared graph
/// and its route field from where it stands.
pub(crate) fn need(
    f: &Ctx<'_>,
    state: &ColonyState,
    routes: &mut RouteCache,
    founder: Founder,
    graph: &RouteGraph,
    field: &FxHashMap<usize, u32>,
    seat: &Seat,
) -> Need {
    if hungry(&seat.body) {
        let goals = state.stores.0.iter().filter(|s| edible_for(s, &seat.body, f.config).is_some()).map(|s| (s.id, store_goal(f, s)));
        return match nearest(f, routes, founder, graph, field, goals) {
            Some(store) => Need::Job(Job { kind: JobKind::Eat, phase: Phase::SeekingFood, dest: Some(Dest::Store(store)), ..Job::default() }),
            None => Need::Body,
        };
    }
    crate::jobs::sleep::need(f, state, routes, founder, graph, field, seat)
}

/// Where it travels this tick: its store, while seeking food.
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    match (me.job.phase, me.job.dest) {
        (Phase::SeekingFood, Some(Dest::Store(s))) => f.state.stores.get(s).map(|s| store_goal(f, s)),
        _ => None,
    }
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let store = match job.dest {
        Some(Dest::Store(s)) => f.state.stores.get(s),
        _ => None,
    };
    match job.phase {
        Phase::SeekingFood => {
            let Some(store) = store else {
                out.push(Out::Done);
                return;
            };
            let Some(key) = edible_for(store, body, f.config).filter(|_| hungry(body)) else {
                out.push(Out::Done);
                return;
            };
            let reach = f.knobs.reach_m;
            let goal = store_goal(f, store);
            match crate::jobs::arrive(f, body, &goal, reach, crate::jobs::Spot::Point(goal.at)) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    let mut next = job.at(Phase::Await, f.tick);
                    next.count = 1;
                    out.push(Out::Job(next));
                    out.push(Out::Request(Request::Feed { store: store.id, key }));
                }
                Travel::Go(a) => out.push(Out::Hold(a)),
                Travel::Blocked(why) => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(why));
                    if f.tick.saturating_sub(job.since) > SettlementConfig::ticks(f.knobs.blocked_after_s, TICK_HZ) {
                        out.push(Out::Done);
                    }
                }
            }
        }
        Phase::Await => {
            let Some(op) = job.op else {
                out.push(Out::Done);
                return;
            };
            out.push(Out::Hold(Actions::REST));
            match f.state.receipts.0.get(&op) {
                None if f.state.ops.0.contains_key(&op) => {}
                None => out.push(Out::Done),
                Some(r) => {
                    out.push(Out::Consume(op));
                    let again = match (r.outcome, store) {
                        (Outcome::Committed(_), Some(s)) if hungry(body) && job.count < MAX_FEEDS => edible_for(s, body, f.config).map(|k| (s.id, k)),
                        _ => None,
                    };
                    match again {
                        Some((store, key)) => {
                            let mut next = job.at(Phase::Await, f.tick);
                            next.count = job.count + 1;
                            out.push(Out::Job(next));
                            out.push(Out::Request(Request::Feed { store, key }));
                        }
                        None => out.push(Out::Done),
                    }
                }
            }
        }
        _ => out.push(Out::Done),
    }
}
