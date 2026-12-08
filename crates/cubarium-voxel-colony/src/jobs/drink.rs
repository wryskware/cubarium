//! **Drink** (CISTERN-2; Wrysk, 2026-12-07: "build thirst for colonists"). The body grows thirsty
//! (`cubarium_voxel_fauna::thirst`, its clock, weakening and death); the colony sends it to water.
//!
//! **When.** In the need pass, after a due need to go and before hunger ([`need`]): a colonist
//! `thirst.drink_days` of need short of water or more ([`thirsty`]) is sent to the nearest water it
//! can reach that holds its whole thirst: a cell of free water beside a face on its search field
//! (a lake's or a stream's edge: the fetch's rule, [`super::fetch::nearest_water`], claims
//! ignored, a cistern's inside never), or a built cistern holding as much (from its pouring
//! spot, reaching over the rim), whichever is fewer route steps away (ties to the open water).
//! With none in reach it goes on as it would; its thirst keeps rising until it weakens and, at
//! `thirst.lethal_days`, dies of it.
//!
//! The machine:
//! 1. **`Travel`** to a face beside its water cell, or to the cistern's pouring spot.
//! 2. There, a [`Request::Drink`] and **`Await`** its receipt; done either way. The commit
//!    ([`commit_drink`]) takes at most its thirst out of the world's water (`RemoveWater`: the
//!    world books `user_in`), its thirst falls by what it drank, and the body passes the water on
//!    to the air (`AddAtmosphere`: the closed cycle's moisture store, where the tank's evaporation
//!    goes; under the open budget there is no air store and it leaves the world, as evaporation
//!    does there). Booked the colony's `water_drunk_m3`, a memo: it never was colony stock.

use cubarium_voxel_fauna::{Actions, Animal, FaunaConfig, Founder, RouteGraph, SettlementConfig, TICK_HZ};
use rustc_hash::FxHashMap;

use crate::assign::Target;
use crate::boundary::{Ctx, Frozen, Out, Seat};
use crate::commit::CommitCx;
use crate::jobs::dig::{Stand, cell_point, stand_for, stand_goal};
use crate::jobs::{Dest, Job, JobKind, Phase, Spot};
use crate::ops::{Amounts, Op, Outcome, Reject, Request, WaterAt};
use crate::route::{Goal, GoalKey, RouteCache, Travel};
use crate::{BuildingKind, ColonyState};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// Whether body `a` is thirsty enough to drink: `thirst.drink_days` of need short or more.
pub fn thirsty_body(config: &FaunaConfig, a: &Animal) -> bool {
    cubarium_voxel_fauna::thirst::applies(config, a) && cubarium_voxel_fauna::thirst::days(config, a) >= config.settlement.thirst.drink_days
}

/// [`thirsty_body`] under the boundary's config.
pub(crate) fn thirsty(f: &Ctx<'_>, a: &Animal) -> bool {
    thirsty_body(f.config, a)
}

/// **The need pass's drink** for idle colonist `seat` (module note), with its lineage's prepared
/// graph and its route field: a drink job, or `None` (not thirsty, or no water in reach).
pub(crate) fn need(
    f: &Ctx<'_>,
    state: &ColonyState,
    routes: &mut RouteCache,
    founder: Founder,
    graph: &RouteGraph,
    field: &FxHashMap<usize, u32>,
    seat: &Seat,
) -> Option<Job> {
    if !JobKind::Drink.ready() || !thirsty(f, &seat.body) {
        return None;
    }
    let want = seat.body.thirst_m3.max(0.0);
    let mut best: Option<(u32, Job)> = super::fetch::nearest_water(f, state, routes, field, founder, seat.id, want, false)
        .map(|(steps, _, cell)| (steps, Job { kind: JobKind::Drink, phase: Phase::Travel, target: Some(Target::Site(cell)), ..Job::default() }));
    for b in crate::cisterns_in(state, f.knobs, &f.world) {
        if !b.complete || b.m3 + 1e-12 < want {
            continue;
        }
        let Some(building) = state.buildings.get(b.building) else { continue };
        let goal = Goal { key: GoalKey::Building(b.building), at: crate::blueprints::cistern_at(f.config, building.origin, f.voxel_m), reach_m: f.knobs.reach_m };
        let Some(site) = routes.resolve(founder, &goal, f.wrap) else { continue };
        let Some(node) = graph.face(site) else { continue };
        let Some(&steps) = field.get(&node) else { continue };
        if best.as_ref().is_none_or(|(s, _)| steps < *s) {
            best = Some((steps, Job { kind: JobKind::Drink, phase: Phase::Travel, dest: Some(Dest::Cistern(b.building)), ..Job::default() }));
        }
    }
    best.map(|(_, job)| job)
}

/// Where it travels this tick: beside its water cell, or to its cistern's pouring spot.
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    if me.job.phase != Phase::Travel {
        return None;
    }
    match (me.job.target, me.job.dest) {
        (Some(Target::Site(c)), _) => stand_for(f, &me.body, c, Stand::Dig, &|_| false).map(|s| stand_goal(s, f.voxel_m, f.knobs.reach_m)),
        (_, Some(dest @ Dest::Cistern(_))) => super::haul::dest_goal(f, dest),
        _ => None,
    }
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let reach = f.knobs.reach_m;
    match job.phase {
        Phase::Travel => {
            let (goal, from, spot) = match (job.target, job.dest) {
                (Some(Target::Site(c)), _) => {
                    // The water gone from its cell: nothing to drink there.
                    if !(f.world.free_at(i64::from(c[0]), c[1], c[2]) > 0.0) {
                        out.push(Out::Done);
                        return;
                    }
                    let Some(site) = stand_for(f, body, c, Stand::Dig, &|_| false) else {
                        out.push(Out::Hold(Actions::REST));
                        out.push(Out::Done);
                        return;
                    };
                    (stand_goal(site, f.voxel_m, reach), WaterAt::Cell(c), Spot::Point(cell_point(c, f.voxel_m)))
                }
                (_, Some(dest @ Dest::Cistern(b))) => {
                    let Some(goal) = super::haul::dest_goal(f, dest) else {
                        out.push(Out::Done);
                        return;
                    };
                    (goal, WaterAt::Cistern(b), Spot::Point(goal.at))
                }
                _ => {
                    out.push(Out::Done);
                    return;
                }
            };
            match super::arrive(f, body, &goal, reach, spot) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Job(job.at(Phase::Await, f.tick)));
                    out.push(Out::Request(Request::Drink { from }));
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
                Some(_) => {
                    out.push(Out::Consume(op));
                    out.push(Out::Done);
                }
            }
        }
        _ => out.push(Out::Done),
    }
}

/// **The drink** ([`Request::Drink`]): at most the colonist's thirst out of the world's free water
/// at `from` (a cell in reach; or a built cistern, in reach of its pouring spot, its inside's
/// highest water first), its thirst down by what it drank, and the water on to the air (module
/// note). Refused for a body with no thirst, out of reach, or with no water there.
pub(crate) fn commit_drink(cx: &mut CommitCx<'_>, op: &mut Op, from: WaterAt) -> Outcome {
    let Some(by) = op.colonist else { return Outcome::Rejected(Reject::ClaimantGone) };
    let Some(want) = cx.bodies.thirst_m3(by) else { return Outcome::Rejected(Reject::ClaimantGone) };
    if !(want > 0.0) {
        return Outcome::Rejected(Reject::Refused);
    }
    let wc = cx.world.config().clone();
    let v = wc.voxel_m;
    let cells: Vec<crate::stock::Cell> = match from {
        WaterAt::Cell(c) => {
            if c[1] >= wc.height || c[2] >= wc.depth {
                return Outcome::Rejected(Reject::OutOfRange);
            }
            if !cx.in_reach(Some(by), cell_point(c, v)) {
                return Outcome::Rejected(Reject::OutOfReach);
            }
            vec![c]
        }
        WaterAt::Cistern(b) => {
            let Some(origin) = cx.state.buildings.get(b).filter(|b| b.kind == BuildingKind::Cistern && b.complete).map(|b| b.origin) else {
                return Outcome::Rejected(Reject::TargetGone);
            };
            if !cx.in_reach(Some(by), crate::blueprints::cistern_at(cx.config, origin, v)) {
                return Outcome::Rejected(Reject::OutOfReach);
            }
            let mut inside = crate::blueprints::cistern_inside(&cx.config.settlement, origin, &wc);
            inside.reverse();
            inside
        }
    };
    let mut got = 0.0;
    let mut last = None;
    for c in cells {
        let left = want - got;
        if !(left > 0.0) {
            break;
        }
        let took = -cx.world.apply(cubarium_voxel::Command::RemoveWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: left });
        if took > 0.0 {
            got += took;
            last = Some(c);
        }
    }
    if !(got > 0.0) {
        return Outcome::Rejected(Reject::TargetGone);
    }
    let drank = cx.bodies.drink(by, got);
    // What the body did not take (none, as it asked for its thirst) goes back where it was.
    if got - drank > 0.0
        && let Some(c) = last
    {
        cx.world.apply(cubarium_voxel::Command::AddWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: got - drank });
    }
    // The body passes it on to the air (the closed cycle's moisture store; refused, and so gone
    // from the world, under the open budget, which has none).
    cx.world.apply(cubarium_voxel::Command::AddAtmosphere { volume_m3: drank });
    cx.state.ledger.water_drunk_m3 += drank;
    Outcome::Committed(Amounts { m3: drank, ..Amounts::default() })
}
