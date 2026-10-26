//! **LATRINE: going** (Wrysk, 2026-10-26: "colonists have to poop obviously, so we need to set up
//! bathrooms so they arent just randomly pooping everywhere like the other animals do
//! constantly"; option A, composting later; "1/day is minimum tho").
//!
//! A colonist's body holds its waste in its bowel (`cubarium_voxel_fauna::bowel`); the colony
//! reads the urge each boundary ([`crate::needs::urge`], [`crate::Urge`]) and answers it here,
//! a body need like hunger and tiredness:
//! - **due** (its bowel at its own threshold, or the daily deadline minus urgency and hold
//!   intervals): an idle colonist takes the job between jobs ([`need`], from the assignment pass), and a gather
//!   lets its order go between loads;
//! - **urgent** (`latrine.urgent_after_s` after it became due): it drops its work to go
//!   ([`interrupts`], an `Interrupt::Relieved` on the order), as a body's flight does. A post's
//!   holder keeps its post meanwhile (a short errand, not a meal or a sleep);
//! - **an accident**: urgent and still not there `latrine.hold_s` later, it goes where it
//!   stands; and a bowel past its capacity voids where the body stands whatever the colony says
//!   (the animal layer's own rule; the colony sees it as an accident). The daily path instead
//!   becomes urgent `hold_s` before its deadline and voids at the deadline, whatever its job.
//!
//! **Where it goes**, in order ([`need`]): the nearest latrine it can reach with room
//! (`latrine.users` at once); else **off away from camp**: the nearest dry ground on its route
//! field at least `latrine.away_m` from every store and camp building, off plan cells and
//! blueprints ([`away_spot`]); else where it stands.
//!
//! The machine: **`Travel`** to the place (holding the body's actions), **`Work`** there for
//! `latrine.use_s` holding still, then a **`Relieve`** request and **`Await`** its receipt. The
//! Commit empties the bowel into the soil at the latrine's pit (its origin face) or at the
//! colonist's own face ([`commit_relieve`]), through the deposit path dung takes, so every
//! ledger closes and the ground there gets richer. Placeholder numbers (`fauna.settlement.latrine`).

use cubarium_voxel_fauna::{Actions, Animal, Founder, RouteGraph, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::Site;
use rustc_hash::{FxHashMap, FxHashSet};

use crate::boundary::{Ctx, Frozen, Out, Seat};
use crate::buildings::{Building, BuildingKind};
use crate::commit::CommitCx;
use crate::jobs::{Dest, Job, JobKind, Phase};
use crate::ops::{Amounts, Op, Outcome, Reject, Request};
use crate::route::{Goal, GoalKey, RouteCache, Travel};
use crate::stock::Cell;
use crate::{ColonyState, ReliefKind, Urge};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// Whether colonist `u`'s need to go is due.
pub fn due(u: &Urge) -> bool {
    u.due_since.is_some()
}

/// Whether either the threshold grace or the daily urgency stage has elapsed.
pub(crate) fn urgent(f: &Ctx<'_>, u: &Urge, body: &Animal) -> bool {
    u.due_since.is_some_and(|d| f.tick.saturating_sub(d) >= SettlementConfig::ticks(f.knobs.latrine.urgent_after_s, TICK_HZ))
        || (u.held && crate::needs::daily_stage(body, f.knobs, f.day_s, SettlementConfig::ticks(f.knobs.latrine.hold_s, TICK_HZ)))
}

/// The daily deadline applies during every job, including work, sleep and flight.
pub(crate) fn daily_accident(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) -> bool {
    if !body.founder.is_some_and(|founder| f.config.founder(founder).bowel.holds)
        || !crate::needs::daily_stage(body, f.knobs, f.day_s, 0)
    {
        return false;
    }
    if let Some(op) = me.job.op {
        out.push(Out::Cancel(op));
        out.push(Out::Consume(op));
    }
    out.push(Out::Interrupted(crate::designate::Interrupt::Relieved));
    out.push(Out::Done);
    out.push(Out::BeginAccident);
    out.push(Out::Hold(Actions::REST));
    out.push(Out::Request(request(Some(Dest::InPlace { accident: true }))));
    true
}

/// Whether an urgent colonist has run out of time to reach its place (`hold_s` more).
fn out_of_time(f: &Ctx<'_>, u: &Urge) -> bool {
    let k = &f.knobs.latrine;
    u.due_since.is_some_and(|d| f.tick.saturating_sub(d) >= SettlementConfig::ticks(k.urgent_after_s + k.hold_s, TICK_HZ))
}

/// Every complete latrine, id order.
pub fn latrines(state: &ColonyState) -> impl Iterator<Item = &Building> {
    state.buildings.0.iter().filter(|b| b.kind == BuildingKind::Latrine && b.complete)
}

/// A latrine's goal: its origin face (its pit), where the colonist stands.
fn latrine_goal(f: &Ctx<'_>, b: &Building) -> Goal {
    Goal { key: GoalKey::Building(b.id), at: b.at(f.voxel_m), reach_m: f.knobs.reach_m }
}

/// A support face's top centre, metres.
fn face_point(c: Cell, voxel_m: f64) -> [f64; 3] {
    [(f64::from(c[0]) + 0.5) * voxel_m, (f64::from(c[1]) + 1.0) * voxel_m, (f64::from(c[2]) + 0.5) * voxel_m]
}

/// An away spot's goal.
fn away_goal(f: &Ctx<'_>, c: Cell) -> Goal {
    Goal { key: GoalKey::Site(Site { x: c[0], y: c[1], z: c[2] }), at: face_point(c, f.voxel_m), reach_m: 0.0 }
}

/// Colonists other than `but` whose job is going at latrine `b`.
fn users(seats: &[Seat], b: u64, but: u64) -> u32 {
    seats.iter().filter(|s| s.id != but && s.job.kind == JobKind::Relieve && s.job.dest == Some(Dest::Latrine(b))).count() as u32
}

/// A going job to `dest` from `phase`.
fn job(dest: Dest, phase: Phase) -> Job {
    Job { kind: JobKind::Relieve, phase, dest: Some(dest), ..Job::default() }
}

/// **The need pass** for idle colonist `seats[k]` (module note), with its lineage's prepared
/// graph and its route field from where it stands: a going job when its need is due (the nearest
/// latrine with room, else an away spot, else where it stands), else `None`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn need(
    f: &Ctx<'_>,
    state: &ColonyState,
    routes: &mut RouteCache,
    founder: Founder,
    graph: &RouteGraph,
    field: &FxHashMap<usize, u32>,
    seats: &[Seat],
    k: usize,
) -> Option<Job> {
    let seat = &seats[k];
    if !due(&seat.urge) {
        return None;
    }
    let room = f.knobs.latrine.users.max(1);
    let goals = latrines(state).filter(|b| users(seats, b.id, seat.id) < room).map(|b| (b.id, latrine_goal(f, b)));
    if let Some(b) = crate::jobs::eat::nearest(f, routes, founder, graph, field, goals) {
        return Some(job(Dest::Latrine(b), Phase::Travel));
    }
    if let Some(c) = away_spot(f, state, graph, field) {
        return Some(job(Dest::Away(c), Phase::Travel));
    }
    Some(job(Dest::InPlace { accident: false }, Phase::Work))
}

/// **Off away from camp** (module note): of the faces on route field `field` (nearest first by
/// route steps, ties by face), the first that is dry, not a plan cell or a blueprint's cell (nor
/// under one), and at least `latrine.away_m` (horizontal, wrapped) from every store and every
/// camp building's origin and cells (latrines and plan buildings are not camp). `None` when no
/// face in the field is.
pub(crate) fn away_spot(f: &Ctx<'_>, state: &ColonyState, graph: &RouteGraph, field: &FxHashMap<usize, u32>) -> Option<Cell> {
    let v = f.voxel_m;
    let centre = |c: Cell| ((f64::from(c[0]) + 0.5) * v, (f64::from(c[2]) + 0.5) * v);
    let mut camp: Vec<(f64, f64)> = state.stores.0.iter().map(|s| (s.at[0], s.at[2])).collect();
    let mut off: FxHashSet<Cell> = FxHashSet::default();
    for b in &state.buildings.0 {
        for c in b.cells.iter().filter(|c| !c.built) {
            off.insert(c.cell);
        }
        if matches!(b.kind, BuildingKind::Latrine | BuildingKind::Plan) {
            continue;
        }
        let at = b.at(v);
        camp.push((at[0], at[2]));
        camp.extend(b.cells.iter().map(|c| centre(c.cell)));
    }
    off.extend(state.plan.cells().map(|(_, pc)| pc.cell));
    let away = f.knobs.latrine.away_m.max(0.0);
    let mut order: Vec<(u32, Cell)> = field
        .iter()
        .filter_map(|(&node, &steps)| graph.faces.get(node).map(|s| (steps, [s.x, s.y, s.z])))
        .collect();
    order.sort_unstable();
    order.into_iter().map(|(_, c)| c).find(|&c| {
        if off.contains(&c) || off.contains(&[c[0], c[1] + 1, c[2]]) {
            return false;
        }
        if f.world.water_depth_m(i64::from(c[0]), c[1], c[2]) > 0.0 {
            return false;
        }
        let (x, z) = centre(c);
        camp.iter().all(|&(cx, cz)| {
            let (dx, dz) = crate::route::wrapped(x, z, cx, cz, f.wrap);
            dx.hypot(dz) + 1e-9 >= away
        })
    })
}

/// The job's latrine, when it still stands complete.
fn latrine<'a>(f: &'a Frozen<'_>, me: &Seat) -> Option<&'a Building> {
    match me.job.dest {
        Some(Dest::Latrine(b)) => f.state.buildings.get(b).filter(|b| b.kind == BuildingKind::Latrine && b.complete),
        _ => None,
    }
}

/// Where it travels this tick: its latrine or its away spot.
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    if me.job.phase != Phase::Travel {
        return None;
    }
    match me.job.dest {
        Some(Dest::Latrine(_)) => latrine(f, me).map(|b| latrine_goal(f, b)),
        Some(Dest::Away(c)) => Some(away_goal(f, c)),
        _ => None,
    }
}

/// What a finished visit to `dest` was.
fn kind_of(dest: Option<Dest>) -> ReliefKind {
    match dest {
        Some(Dest::Latrine(_)) => ReliefKind::Latrine,
        Some(Dest::Away(_)) => ReliefKind::Away,
        Some(Dest::InPlace { accident: true }) => ReliefKind::Accident,
        _ => ReliefKind::Here,
    }
}

/// Its request: into the latrine's pit, else at its own face.
fn request(dest: Option<Dest>) -> Request {
    match dest {
        Some(Dest::Latrine(b)) => Request::Relieve { latrine: Some(b) },
        _ => Request::Relieve { latrine: None },
    }
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    match job.phase {
        Phase::Travel => {
            // Nothing to go with (its bowel already emptied on its own): done.
            if !cubarium_voxel_fauna::bowel::held(body) {
                out.push(Out::Done);
                return;
            }
            if out_of_time(f, &me.urge) {
                // An accident: where it stands, at once.
                let dest = Dest::InPlace { accident: true };
                out.push(Out::Hold(Actions::REST));
                out.push(Out::Job(Job { dest: Some(dest), ..job.at(Phase::Await, f.tick) }));
                out.push(Out::Request(request(Some(dest))));
                return;
            }
            let goal = match job.dest {
                Some(Dest::Latrine(_)) => match latrine(f, me) {
                    Some(b) => latrine_goal(f, b),
                    // Gone: the next pass finds it another place.
                    None => {
                        out.push(Out::Done);
                        return;
                    }
                },
                Some(Dest::Away(c)) => away_goal(f, c),
                _ => {
                    out.push(Out::Job(Job { progress: 0.0, ..job.at(Phase::Work, f.tick) }));
                    return;
                }
            };
            let travel = match job.dest {
                Some(Dest::Away(c)) => {
                    // Job reach can stop inside camp clearance. An away visit must stand on
                    // the selected face, since void_bowel deposits at the body's own face.
                    if [body.site.x, body.site.y, body.site.z] == c {
                        Travel::Arrived
                    } else {
                        f.travel(body, &goal, 0.0)
                    }
                }
                _ => crate::jobs::arrive(f, body, &goal, f.knobs.reach_m, crate::jobs::Spot::Point(goal.at)),
            };
            match travel {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Job(Job { progress: 0.0, ..job.at(Phase::Work, f.tick) }));
                }
                Travel::Go(a) => out.push(Out::Hold(a)),
                Travel::Blocked(why) => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(why));
                    // No way there: where it stands (not an accident: it had nowhere to go).
                    if f.tick.saturating_sub(job.since) > SettlementConfig::ticks(f.knobs.blocked_after_s, TICK_HZ) {
                        out.push(Out::Job(Job { dest: Some(Dest::InPlace { accident: false }), progress: 0.0, ..job.at(Phase::Work, f.tick) }));
                    }
                }
            }
        }
        Phase::Work => {
            out.push(Out::Hold(Actions::REST));
            if let Some(Dest::Away(c)) = job.dest
                && [body.site.x, body.site.y, body.site.z] != c
            {
                // A displaced or resumed visit must return to its cleared face before going.
                out.push(Out::Job(Job { progress: 0.0, ..job.at(Phase::Travel, f.tick) }));
                return;
            }
            if matches!(job.dest, Some(Dest::Latrine(_))) && latrine(f, me).is_none() {
                out.push(Out::Done);
                return;
            }
            let mut next = job;
            next.progress += 1.0 / f64::from(TICK_HZ);
            if next.progress + 1e-9 >= f.knobs.latrine.use_s {
                out.push(Out::Job(job.at(Phase::Await, f.tick)));
                out.push(Out::Request(request(job.dest)));
            } else {
                out.push(Out::Job(next));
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
                    if matches!(r.outcome, Outcome::Committed(_)) {
                        out.push(Out::Relieved(kind_of(job.dest)));
                    }
                    out.push(Out::Done);
                }
            }
        }
        _ => out.push(Out::Done),
    }
}

/// **Whether colonist `me`'s urge drops its job now** ([`plan`]'s dispatch, module note): urgent,
/// on any job but going itself, idling, a station's kit errand or a hunt party's muster (short
/// errands its post keeps).
pub(crate) fn interrupts(f: &Frozen<'_>, me: &Seat) -> bool {
    !matches!(me.job.kind, JobKind::Idle | JobKind::Relieve | JobKind::Kit | JobKind::Muster) && urgent(f, &me.urge, &me.body)
}

/// **The `Relieve` commit**: colonist `op.colonist`'s whole bowel into the soil at latrine
/// `latrine`'s pit (its origin face; refused when the latrine is gone or the colonist out of
/// reach of it), or at its own face with `None` ([`CommitCx`]'s bodies, the animal layer's
/// `ColonyLane::void_bowel`: the deposit path dung takes). Nothing passes through the colony's
/// books: the matter goes from the animal layer to the plants'.
pub(crate) fn commit_relieve(cx: &mut CommitCx<'_>, op: &mut Op, latrine: Option<u64>) -> Outcome {
    let Some(by) = op.colonist else { return Outcome::Rejected(Reject::ClaimantGone) };
    let site = match latrine {
        Some(b) => {
            let v = cx.world.config().voxel_m;
            let Some(b) = cx.state.buildings.get(b).filter(|b| b.kind == BuildingKind::Latrine && b.complete) else {
                return Outcome::Rejected(Reject::TargetGone);
            };
            let (pit, at) = (b.origin, b.at(v));
            if !cx.in_reach(Some(by), at) {
                return Outcome::Rejected(Reject::OutOfReach);
            }
            Some(Site { x: pit[0], y: pit[1], z: pit[2] })
        }
        None => None,
    };
    let taken = cx.bodies.void_bowel(by, cx.flora, site);
    Outcome::Committed(Amounts { taken, ..Amounts::default() })
}
