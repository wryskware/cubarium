//! **Haul, the reference job** (colony P1 §3.1, CONTRACT): carry a loose item to a store with
//! room, a blueprint cell or a dump. It replaces the probe `Take`.
//!
//! The assignment pass hands it out with the item claimed and the store room reserved
//! (`crate::assign`). Its machine:
//! 1. **`Travel`** to the item along the route; within reach it picks the item up (the
//!    boundary's apply: the loose stock becomes the carry, its claim goes with it) and turns to
//!    `Deliver`. An item gone, or hands full of another kind, ends the job.
//! 2. **`Deliver`** to its destination; within reach it asks for the write — `StoreIn`,
//!    `Supply` or `Dump` — and turns to `Await` on that op.
//! 3. **`Await`** the op's receipt (read once). Committed: done. Refused: the stock came back
//!    to its hands (or, with them gone, loose at the op's site), so it sets it down where it
//!    stands (a `SetDown`, which always commits) and is done when that commits.
//!
//! Blocked (unreachable, out of reach, route not ready) it holds still and says why; blocked
//! past `blocked_after_s` it sets down what it carries and gives up. A fleeing colonist keeps
//! its load and resumes (`crate::jobs`).

use cubarium_voxel_fauna::{Actions, Animal, SettlementConfig, TICK_HZ};

use crate::assign::Target;
use crate::boundary::{Frozen, Out, Seat};
use crate::designate::Blocked;
use crate::jobs::{Dest, Phase};
use crate::ops::{Outcome, Request};
use crate::route::{Goal, GoalKey, Travel};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// [`crate::jobs::Job::count`] while it waits on its own `SetDown`.
const SETTING_DOWN: u32 = 1;

/// Where it travels this tick: the item (`Travel`) or its destination (`Deliver`).
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    let reach = f.knobs.reach_m;
    match me.job.phase {
        Phase::Travel => match me.job.target {
            Some(Target::Item(id)) => f.state.items.get(id).map(|i| Goal { key: GoalKey::Item(id), at: i.at, reach_m: reach }),
            _ => None,
        },
        Phase::Deliver => delivery_goal(f, &me.body, me.job.dest?),
        _ => None,
    }
}

/// Where destination `dest` is worked from.
pub(crate) fn dest_goal(f: &Frozen<'_>, dest: Dest) -> Option<Goal> {
    let (v, reach) = (f.voxel_m, f.knobs.reach_m);
    let cell = |c: [u32; 3]| [(f64::from(c[0]) + 0.5) * v, f64::from(c[1]) * v, (f64::from(c[2]) + 0.5) * v];
    match dest {
        Dest::Store(s) => f.state.stores.get(s).map(|s| Goal { key: GoalKey::Store(s.id), at: s.at, reach_m: reach }),
        Dest::Blueprint { cell: c, .. } | Dest::Dump(c) | Dest::Pile(c) => Some(Goal { key: GoalKey::Cell(c), at: cell(c), reach_m: reach }),
        Dest::Shelter(b) => f.state.buildings.get(b).map(|b| Goal { key: GoalKey::Building(b.id), at: b.at(v), reach_m: reach }),
        Dest::Column { x, z } => Some(Goal::column(x, z, f)),
        Dest::Station(st) => f.state.stations.get(st).and_then(|st| f.state.buildings.get(st.building)).map(|b| Goal { key: GoalKey::Building(b.id), at: b.at(v), reach_m: reach }),
        // LATRINE: a going job's places are never a haul's.
        Dest::Latrine(_) | Dest::Away(_) | Dest::InPlace { .. } => None,
        // CISTERN-2: its pouring spot, in front of its front wall.
        Dest::Cistern(b) => f
            .state
            .buildings
            .get(b)
            .filter(|b| b.kind == crate::BuildingKind::Cistern)
            .map(|b| Goal { key: GoalKey::Building(b.id), at: crate::blueprints::cistern_at(f.config, b.origin, v), reach_m: reach }),
    }
}

/// Dump from a reachable standing face clear of the cell being filled.
fn delivery_goal(f: &Frozen<'_>, body: &Animal, dest: Dest) -> Option<Goal> {
    if let Dest::Dump(cell) = dest {
        let site = super::dig::stand_for(f, body, cell, super::dig::Stand::Fill, &|_| false)?;
        Some(super::dig::stand_goal(site, f.voxel_m, f.knobs.reach_m))
    } else {
        dest_goal(f, dest)
    }
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let reach = f.knobs.reach_m;
    let blocked_too_long = || job.blocked_since.is_some_and(|since| f.tick.saturating_sub(since) > SettlementConfig::ticks(f.knobs.blocked_after_s, TICK_HZ));
    match job.phase {
        Phase::Travel => {
            let Some(Target::Item(id)) = job.target else {
                out.push(Out::Done);
                return;
            };
            let Some(item) = f.state.items.get(id) else {
                out.push(Out::Done);
                return;
            };
            if me.carry.load.as_ref().is_some_and(|h| h.stock.key() != item.stock.stock.key()) {
                out.push(Out::Done);
                return;
            }
            if f.state.claims.holder(Target::Item(id)) != Some(me.id) {
                out.push(Out::Claim(Target::Item(id)));
            }
            let goal = Goal { key: GoalKey::Item(id), at: item.at, reach_m: reach };
            match super::arrive(f, body, &goal, reach, super::Spot::Point(goal.at)) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::PickUp(id));
                    out.push(Out::Job(job.at(Phase::Deliver, f.tick)));
                }
                Travel::Go(a) => out.push(Out::Hold(a)),
                Travel::Blocked(why) => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(why));
                    if blocked_too_long() {
                        out.push(Out::Done);
                    }
                }
            }
        }
        Phase::Deliver => {
            if me.carry.load.is_none() {
                out.push(Out::Done);
                return;
            }
            let Some(dest) = job.dest else {
                set_down(f, me, out);
                out.push(Out::Block(job.blocked.unwrap_or(Blocked::NoReachableStore)));
                return;
            };
            let Some(goal) = delivery_goal(f, body, dest) else {
                set_down(f, me, out);
                return;
            };
            let arrive = if matches!(dest, Dest::Dump(_)) { super::ARRIVE_VOXELS * f.voxel_m } else { reach };
            let spot = match dest {
                Dest::Dump(c) | Dest::Blueprint { cell: c, .. } => super::Spot::Fill(c),
                _ => super::Spot::Point(goal.at),
            };
            match super::arrive(f, body, &goal, arrive, spot) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    if matches!(dest, Dest::Dump(_)) {
                        let progress = job.progress + 1.0 / f64::from(TICK_HZ);
                        if progress + 1e-9 < f.knobs.dig.dump_s {
                            out.push(Out::Job(crate::jobs::Job { progress, ..job }));
                            return;
                        }
                    }
                    let request = match dest {
                        Dest::Store(store) => Request::StoreIn { store },
                        Dest::Blueprint { building, cell } => Request::Supply { blueprint: building, cell },
                        Dest::Dump(cell) => Request::Dump { cell },
                        Dest::Shelter(_) | Dest::Column { .. } | Dest::Station(_) | Dest::Pile(_) | Dest::Latrine(_) | Dest::Away(_) | Dest::InPlace { .. } | Dest::Cistern(_) => Request::SetDown,
                    };
                    out.push(Out::Job(job.at(Phase::Await, f.tick)));
                    out.push(Out::Request(request));
                }
                Travel::Go(a) => out.push(Out::Hold(a)),
                Travel::Blocked(why) => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(why));
                    if blocked_too_long() {
                        set_down(f, me, out);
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
                    match r.outcome {
                        Outcome::Committed(_) => out.push(Out::Done),
                        Outcome::Rejected(_) if job.count == SETTING_DOWN || me.carry.load.is_none() => out.push(Out::Done),
                        Outcome::Rejected(_) => set_down(f, me, out),
                    }
                }
            }
            // Keep the explanation through the SetDown receipt and onto the idle job.
            if job.count == SETTING_DOWN && let Some(why) = job.blocked {
                out.push(Out::Block(why));
            }
        }
        _ => out.push(Out::Done),
    }
}

/// Set the carry down where it stands, and wait on that.
fn set_down(f: &Frozen<'_>, me: &Seat, out: &mut Vec<Out>) {
    if me.carry.load.is_none() {
        out.push(Out::Done);
        return;
    }
    let mut next = me.job.at(Phase::Await, f.tick);
    next.count = SETTING_DOWN;
    out.push(Out::Job(next));
    out.push(Out::Request(Request::SetDown));
}
