//! **Fetch water to a cistern** (CISTERN; Wrysk, 2026-12-07: the demo's first water build is
//! "the cistern filled by hauling"). A colonist walks to the water's edge, fills its vessel from
//! the world's water, carries it to a cistern with room and pours it in.
//!
//! **When it runs.** Like a haul it is no order: the assignment pass offers it to an idle colonist
//! with empty hands while a built cistern has room for one load (room reserved by other fetches
//! counted, so a full cistern stops them), as one more candidate ranked nearest first by route
//! steps with the hauls and the orders ([`candidate`]). Its goal is the nearest face on the
//! colonist's search field from which a cell of free water holding a full load is within reach
//! (the four columns beside the face, level with its feet or one or two cells below them).
//!
//! **What it carries.** [`load_m3`]: `cistern.load_m3`, a bottle from the ship's kit until the
//! workbench's water carrier exists (a later package raises or gates it there).
//!
//! Its machine:
//! 1. **`Travel`** to a face beside its water cell (claimed: one colonist a cell).
//! 2. **`Work`** `cistern.fill_s` seconds there, then a [`Request::Draw`]: the cell's water, at
//!    most the load, leaves the world (`World::apply(RemoveWater)`, the world's books' signed
//!    `user_in`) and comes into its hands, booked the colony's `water_from_world_m3`
//!    ([`commit_draw`]). Mass is conserved: the world's loss is the colony's gain.
//! 3. **`Await`** the draw; committed, **`Deliver`** to the cistern; refused, done.
//! 4. Within reach of the cistern's pouring spot, a `StoreIn` ([`Await`](Phase::Await) on it,
//!    [`POURING`]); done either way. Water left in its hands (a refused pour, a dropped job)
//!    goes home as any load does: the assignment pass's hands-go-home haul.

use cubarium_voxel_fauna::{Actions, Animal, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::Site;

use crate::ColonyState;
use crate::assign::{Reservation, Target, store_room};
use crate::boundary::{Ctx, Frozen, Out, Seat};
use crate::commit::CommitCx;
use crate::jobs::dig::{Stand, cell_point, stand_for, stand_goal};
use crate::jobs::{Dest, Job, JobKind, Phase, Spot};
use crate::ops::{Amounts, Op, Outcome, Reject, Request};
use crate::route::{Goal, RouteCache, Travel};
use crate::stock::{Cell, Held, LotKey, Measure, Stock};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// [`Job::count`] while it waits on its pour (`StoreIn`), not its draw.
pub(crate) const POURING: u32 = 1;

/// **Water one trip carries, m³**: `cistern.load_m3`. The water carrier (a later package, made
/// at the workbench) raises or gates this here.
pub fn load_m3(k: &SettlementConfig) -> f64 {
    k.cistern.load_m3.max(0.0)
}

/// The built cisterns' stores with room for `load` m³ for colonist `by` (room others reserved
/// counted), as `(store, pouring spot)`.
pub(crate) fn cisterns_with_room(state: &ColonyState, by: Option<u64>, load: f64) -> Vec<(u64, [f64; 3])> {
    state
        .buildings
        .0
        .iter()
        .filter(|b| b.kind == crate::BuildingKind::Cistern && b.complete)
        .filter_map(|b| b.store)
        .filter(|&s| store_room(state, s, by, Measure::M3) + 1e-12 >= load)
        .filter_map(|s| state.stores.get(s).map(|st| (s, st.at)))
        .collect()
}

/// Whether any fetch is wanted: a built cistern with room for one load.
pub(crate) fn wanted(k: &SettlementConfig, state: &ColonyState) -> bool {
    let load = load_m3(k);
    load > 0.0 && !cisterns_with_room(state, None, load).is_empty()
}

/// **The water cell face `face` draws from**: a cell of free water holding at least `want` m³ in
/// one of the four columns beside it, level with its standing cell or one or two cells below it
/// (a bank), the first in that order; none: no water there.
fn water_by(f: &Ctx<'_>, face: Site, want: f64) -> Option<Cell> {
    let wc = f.world.config;
    let topo = wc.wrap();
    for dy in [1i64, 0, -1] {
        let y = i64::from(face.y) + dy;
        if y < 0 || y >= i64::from(wc.height) {
            continue;
        }
        for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
            let Some(z) = topo.z(i64::from(face.z) + dz) else { continue };
            let x = (i64::from(face.x) + dx).rem_euclid(i64::from(wc.width)) as u32;
            if f.world.free_at(i64::from(x), y as u32, z) + 1e-12 >= want {
                return Some([x, y as u32, z]);
            }
        }
    }
    None
}

/// **The fetch on offer to `seat`** (module note): its job, goal, reservation and claim. None with
/// hands full, no cistern with room, or no unclaimed water on its search field `field`.
pub(crate) fn candidate(f: &Ctx<'_>, state: &ColonyState, routes: &RouteCache, field: &rustc_hash::FxHashMap<usize, u32>, seat: &Seat) -> Option<(Job, Goal, Reservation, Target)> {
    if seat.carry.load.is_some() {
        return None;
    }
    let load = load_m3(f.knobs);
    if !(load > 0.0) {
        return None;
    }
    let cisterns = cisterns_with_room(state, Some(seat.id), load);
    if cisterns.is_empty() {
        return None;
    }
    let epoch = routes.epoch(seat.body.founder?)?;
    let g = &epoch.graph;
    let mut best: Option<(u32, u64, Site, Cell)> = None;
    for (&node, &steps) in field {
        if best.is_some_and(|(s, ..)| steps > s) {
            continue;
        }
        let face = g.faces[node];
        let Some(cell) = water_by(f, face, load) else { continue };
        if state.claims.holder(Target::Site(cell)).is_some_and(|h| h != seat.id) {
            continue;
        }
        let key = g.node_key(node);
        if best.is_none_or(|(s, k, ..)| (steps, key) < (s, k)) {
            best = Some((steps, key, face, cell));
        }
    }
    let (_, _, face, cell) = best?;
    // The cistern nearest the water, straight (wrapped); ties by store id.
    let p = cell_point(cell, f.voxel_m);
    let (store, _) = cisterns
        .into_iter()
        .map(|(s, at)| {
            let (dx, dz) = crate::route::wrapped(p[0], p[2], at[0], at[2], f.wrap);
            (s, dx.hypot(dz))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))?;
    let job = Job { kind: JobKind::Fetch, phase: Phase::Travel, target: Some(Target::Site(cell)), dest: Some(Dest::Store(store)), ..Job::default() };
    let reservation = Reservation { qty: load, store: Some(store), room: load, measure: Measure::M3 };
    Some((job, stand_goal(face, f.voxel_m, f.knobs.reach_m), reservation, Target::Site(cell)))
}

/// **A job's end, its water still in hand** (CISTERN): its claims released, and for a fetch
/// with its water in hand (dropped by the travel watchdog, or given up blocked) the room it
/// reserved in its cistern kept for that water, so the hands-go-home haul still finds it (the next
/// assignment pass replaces the reservation); else everything released, as `crate::release`.
pub(crate) fn release_keeping_room(state: &mut ColonyState, by: u64, job: &Job, carry: &crate::Carry) {
    let keep = (job.kind == JobKind::Fetch && carry.load.as_ref().is_some_and(|h| h.stock.key() == LotKey::Water))
        .then(|| state.reservations.0.get(&by).copied())
        .flatten();
    crate::release(state, by);
    if let Some(r) = keep {
        state.reservations.0.insert(by, r);
    }
}

/// The face it stands on to draw from `cell` (the dig's rule: in reach, on its own component).
fn stand(f: &Frozen<'_>, body: &Animal, cell: Cell) -> Option<Site> {
    stand_for(f, body, cell, Stand::Dig, &|_| false)
}

/// Where it travels this tick: beside its water (`Travel`) or to its cistern (`Deliver`).
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    match me.job.phase {
        Phase::Travel => match me.job.target {
            Some(Target::Site(c)) => stand(f, &me.body, c).map(|s| stand_goal(s, f.voxel_m, f.knobs.reach_m)),
            _ => None,
        },
        Phase::Deliver => super::haul::dest_goal(f, me.job.dest?),
        _ => None,
    }
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let reach = f.knobs.reach_m;
    let blocked_too_long = || job.blocked_since.is_some_and(|since| f.tick.saturating_sub(since) > SettlementConfig::ticks(f.knobs.blocked_after_s, TICK_HZ));
    let blocked = |why, out: &mut Vec<Out>| {
        out.push(Out::Hold(Actions::REST));
        out.push(Out::Block(why));
        if blocked_too_long() {
            out.push(Out::Done);
        }
    };
    match job.phase {
        Phase::Travel | Phase::Work => {
            let Some(Target::Site(c)) = job.target else {
                out.push(Out::Done);
                return;
            };
            // Hands holding something else, or the water gone from its cell: nothing to fetch.
            if me.carry.load.as_ref().is_some_and(|h| h.stock.key() != LotKey::Water) || !(f.world.free_at(i64::from(c[0]), c[1], c[2]) > 0.0) {
                out.push(Out::Done);
                return;
            }
            if f.state.claims.holder(Target::Site(c)) != Some(me.id) {
                out.push(Out::Claim(Target::Site(c)));
            }
            if job.phase == Phase::Work {
                out.push(Out::Hold(Actions::REST));
                let progress = job.progress + 1.0 / f64::from(TICK_HZ);
                if progress + 1e-9 < f.knobs.cistern.fill_s {
                    out.push(Out::Job(Job { progress, ..job }));
                    return;
                }
                out.push(Out::Job(job.at(Phase::Await, f.tick)));
                out.push(Out::Request(Request::Draw { cell: c, want: load_m3(f.knobs) }));
                return;
            }
            let Some(site) = stand(f, body, c) else {
                blocked(crate::designate::Blocked::OutOfReach, out);
                return;
            };
            let goal = stand_goal(site, f.voxel_m, reach);
            match super::arrive(f, body, &goal, reach, Spot::Point(cell_point(c, f.voxel_m))) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Job(Job { progress: 0.0, ..job.at(Phase::Work, f.tick) }));
                }
                Travel::Go(a) => out.push(Out::Hold(a)),
                Travel::Blocked(why) => blocked(why, out),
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
                        Outcome::Committed(_) if job.count != POURING => out.push(Out::Job(job.at(Phase::Deliver, f.tick))),
                        Outcome::Committed(_) | Outcome::Rejected(_) => out.push(Out::Done),
                    }
                }
            }
        }
        Phase::Deliver => {
            if me.carry.load.is_none() {
                out.push(Out::Done);
                return;
            }
            let Some(dest @ Dest::Store(store)) = job.dest else {
                out.push(Out::Done);
                return;
            };
            let Some(goal) = super::haul::dest_goal(f, dest) else {
                out.push(Out::Done);
                return;
            };
            match super::arrive(f, body, &goal, reach, Spot::Point(goal.at)) {
                Travel::Arrived => {
                    out.push(Out::Hold(Actions::REST));
                    let mut next = job.at(Phase::Await, f.tick);
                    next.count = POURING;
                    out.push(Out::Job(next));
                    out.push(Out::Request(Request::StoreIn { store }));
                }
                Travel::Go(a) => out.push(Out::Hold(a)),
                Travel::Blocked(why) => blocked(why, out),
            }
        }
        _ => out.push(Out::Done),
    }
}

/// **The draw** ([`Request::Draw`]): at most `want` m³ of cell `cell`'s free water out of the world
/// into colonist's hands (empty, or already holding water), booked `water_from_world_m3`. Refused
/// out of reach, with hands holding another kind, or with no water left in the cell.
pub(crate) fn commit_draw(cx: &mut CommitCx<'_>, op: &mut Op, cell: Cell, want: f64) -> Outcome {
    let Some(by) = op.colonist else { return Outcome::Rejected(Reject::ClaimantGone) };
    if !(want.is_finite() && want > 0.0) {
        return Outcome::Rejected(Reject::WrongStock);
    }
    let (height, depth, v) = {
        let wc = cx.world.config();
        (wc.height, wc.depth, wc.voxel_m)
    };
    if cell[1] >= height || cell[2] >= depth {
        return Outcome::Rejected(Reject::OutOfRange);
    }
    if !cx.in_reach(Some(by), cell_point(cell, v)) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    if cx.carries.get(&by).and_then(|c| c.load.as_ref()).is_some_and(|h| h.stock.key() != LotKey::Water) {
        return Outcome::Rejected(Reject::NoRoom);
    }
    let got = -cx.world.apply(cubarium_voxel::Command::RemoveWater { x: i64::from(cell[0]), y: cell[1], z: cell[2], volume_m3: want });
    if !(got > 0.0) {
        return Outcome::Rejected(Reject::TargetGone);
    }
    cx.state.ledger.water_from_world_m3 += got;
    let id = cx.new_id();
    let owner = cx.give_back(Some(by), Held { id, stock: Stock::Water { m3: got } }, op.at);
    Outcome::Committed(Amounts { m3: got, stock: Some(owner.id()), ..Amounts::default() })
}
