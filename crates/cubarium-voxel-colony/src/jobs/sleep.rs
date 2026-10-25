//! **Sleep in a shelter** (J-GATHER; colony P1 §2.5.4–5): `TravelToRest` → the shelter, then the
//! body's own sleep.
//!
//! **Sleeping stays the body's own**: its lineage's rhythm puts it to rest wherever it stands
//! (`fauna::step::maintenance`, whatever its held actions). The colony adds one preference: when
//! the hour comes near — its lineage's waking chance at the hour
//! ([`cubarium_voxel_fauna::Rhythm::chance`] on the boundary's horizon clock) is below
//! `fauna.settlement.sleep.go_below` — an idle colonist with a complete shelter it can reach
//! walks there and lies in, so the rhythm finds it inside.
//!
//! The machine:
//! 1. **`TravelToRest`**: travel to the shelter, holding the body's actions (feed 0); there, it
//!    holds still until the body falls asleep. The hour past, the shelter gone, or the body
//!    hungry (the eat need comes first) ends the job.
//! 2. **`Sleeping`** (body-driven, the job holds nothing): asleep, wherever the rhythm took it
//!    (inside, or on the way). Awake again: back to `TravelToRest` while the hour holds, else
//!    done.
//!
//! With no shelter, or none reachable, the colonist is free for work: the rhythm still puts it
//! to sleep where it stands.

use cubarium_voxel_fauna::{Actions, Animal, Founder, RouteGraph, SettlementConfig, State, TICK_HZ};
use rustc_hash::FxHashMap;

use crate::boundary::{Ctx, Frozen, Out, Seat};
use crate::buildings::{Building, BuildingKind};
use crate::jobs::eat::Need;
use crate::jobs::{Dest, Job, JobKind, Phase};
use crate::route::{Goal, GoalKey, RouteCache, Travel};
use crate::ColonyState;

/// Whether this job plans and commits.
pub const READY: bool = true;

/// Every complete shelter, id order.
pub fn shelters(state: &ColonyState) -> impl Iterator<Item = &Building> {
    state.buildings.0.iter().filter(|b| b.kind == BuildingKind::Shelter && b.complete)
}

/// **Whether body `a`'s hour to rest is near** (module note): its lineage's waking chance now is
/// below `go_below`. Never with the knob at 0, or for a body with no lineage.
pub(crate) fn wants(f: &Ctx<'_>, a: &Animal) -> bool {
    let go = f.knobs.sleep.go_below;
    let Some(founder) = a.founder else { return false };
    go > 0.0 && f.config.founder(founder).rhythm.chance(f.horizon, false) < go
}

/// A shelter's goal.
fn shelter_goal(f: &Ctx<'_>, b: &Building) -> Goal {
    Goal { key: GoalKey::Building(b.id), at: b.at(f.voxel_m), reach_m: f.knobs.reach_m }
}

/// **The sleep need** of idle colonist `seat` (not hungry): its hour near and a shelter in
/// reach → a sleep job; else free for work.
pub(crate) fn need(
    f: &Ctx<'_>,
    state: &ColonyState,
    routes: &mut RouteCache,
    founder: Founder,
    graph: &RouteGraph,
    field: &FxHashMap<usize, u32>,
    seat: &Seat,
) -> Need {
    if !wants(f, &seat.body) {
        return Need::Free;
    }
    let goals = shelters(state).map(|b| (b.id, shelter_goal(f, b)));
    match crate::jobs::eat::nearest(f, routes, founder, graph, field, goals) {
        Some(b) => Need::Job(Job { kind: JobKind::Sleep, phase: Phase::TravelToRest, dest: Some(Dest::Shelter(b)), ..Job::default() }),
        None => Need::Free,
    }
}

/// The job's shelter, when it still stands complete.
fn shelter<'a>(f: &'a Frozen<'_>, me: &Seat) -> Option<&'a Building> {
    match me.job.dest {
        Some(Dest::Shelter(b)) => f.state.buildings.get(b).filter(|b| b.kind == BuildingKind::Shelter && b.complete),
        _ => None,
    }
}

/// Where it travels this tick: its shelter.
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    match me.job.phase {
        Phase::TravelToRest => shelter(f, me).map(|b| shelter_goal(f, b)),
        _ => None,
    }
}

/// What it does this tick, in its job-driven phase (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    if job.phase != Phase::TravelToRest {
        out.push(Out::Done);
        return;
    }
    if body.state == State::Asleep {
        out.push(Out::Job(job.at(Phase::Sleeping, f.tick)));
        return;
    }
    let Some(b) = shelter(f, me) else {
        out.push(Out::Done);
        return;
    };
    if !wants(f, body) || crate::jobs::eat::hungry(body) {
        out.push(Out::Done);
        return;
    }
    let goal = shelter_goal(f, b);
    match crate::jobs::arrive(f, body, &goal, f.knobs.reach_m, crate::jobs::Spot::Point(goal.at)) {
        // There: lie in until the rhythm puts it to sleep.
        Travel::Arrived => out.push(Out::Hold(Actions::REST)),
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

/// **Its body-driven phase** (`Sleeping`): nothing while the body sleeps; awake, back to the
/// shelter while the hour holds and the shelter stands, else done.
pub(crate) fn body_phase(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    if me.job.phase != Phase::Sleeping || body.state == State::Asleep {
        return;
    }
    if wants(f, body) && shelter(f, me).is_some() && !crate::jobs::eat::hungry(body) {
        out.push(Out::Job(me.job.at(Phase::TravelToRest, f.tick)));
    } else {
        out.push(Out::Done);
    }
}
