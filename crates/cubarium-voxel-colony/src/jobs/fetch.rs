//! **Fetch water to a cistern** (CISTERN; Wrysk, 2026-12-07: the demo's first water build is
//! "the cistern filled by hauling"). A colonist walks to the water's edge, fills its vessel from
//! the world's water, carries it to a cistern with room and pours it in. CISTERN-2 ("real water
//! in the tank yeah"): the pour puts the water back into the world, inside the tank's stone walls
//! ([`commit_pour`]); the cistern's water is world water ([`crate::cisterns`]).
//!
//! **When it runs.** Like a haul it is no order: the assignment pass offers it to an idle colonist
//! with empty hands while a built cistern has room for one load (its inside's volume less the
//! water standing in it and the water other colonists are bringing, [`cistern_room`]; so a full
//! cistern stops them), as one more candidate ranked nearest first by route steps with the hauls
//! and the orders ([`candidate`]). Its goal is the nearest face on the colonist's search field
//! from which a cell of free water holding a full load is within reach (the four columns beside
//! the face, level with its feet or one or two cells below them), or, a pond thinned under a load
//! a cell (CISTERN-4), from which the water around such a cell within reach together holds one;
//! never a cell inside a cistern ([`water_by`]).
//!
//! **What it carries.** [`load_m3`]: `cistern.load_m3`, a bottle from the ship's kit until the
//! workbench's water carrier exists (a later package raises or gates it there).
//!
//! Its machine:
//! 1. **`Travel`** to a face beside its water cell (claimed: one colonist a cell).
//! 2. **`Work`** `cistern.fill_s` seconds there, then a [`Request::Draw`]: the cell's water, at
//!    most the load, leaves the world (`World::apply(RemoveWater)`, the world's books' signed
//!    `user_in`) and comes into its hands, booked the colony's `water_from_world_m3`
//!    ([`commit_draw`]); short of a load, it tops up from the water around the cell within its
//!    reach (CISTERN-4). Mass is conserved: the world's loss is the colony's gain.
//! 3. **`Await`** the draw; committed, **`Deliver`** to the cistern; refused, done.
//! 4. Within reach of the cistern's pouring spot, a [`Request::Pour`] ([`Await`](Phase::Await) on
//!    it, [`POURING`]): the water goes back into the world inside the tank (`AddWater`, lowest
//!    cells first), booked `water_to_world_m3`; done either way.
//!
//! **Water left in hand** (a refused pour, a dropped job) goes home through the assignment pass
//! ([`home`]): to the nearest cistern with room for it, or, with none, poured out on the ground
//! where the colonist stands. A store takes no water (CISTERN-2).

use cubarium_voxel_fauna::{Actions, Animal, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::Site;

use crate::ColonyState;
use crate::assign::{Reservation, Target};
use crate::boundary::{Ctx, Frozen, Out, Seat};
use crate::commit::CommitCx;
use crate::jobs::dig::{Stand, cell_point, stand_for, stand_goal};
use crate::jobs::{Dest, Job, JobKind, Phase, Spot};
use crate::ops::{Amounts, Op, Outcome, Reject, Request};
use crate::route::{Goal, RouteCache, Travel};
use crate::stock::{Cell, Held, LotKey, Measure, Stock};
use crate::{Building, BuildingKind};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// [`Job::count`] while it waits on its pour (`StoreIn`), not its draw.
pub(crate) const POURING: u32 = 1;

/// **Water one trip carries, m³**: `cistern.load_m3`. The water carrier (a later package, made
/// at the workbench) raises or gates this here.
pub fn load_m3(k: &SettlementConfig) -> f64 {
    k.cistern.load_m3.max(0.0)
}

/// **Cistern `b`'s room for colonist `by`, m³** (CISTERN-2): its inside's volume less the
/// world's water standing in it and the water others are bringing ([`Reservation::cistern`]);
/// none while its walls are unbuilt.
pub(crate) fn cistern_room(world: &cubarium_voxel::VoxelView<'_>, state: &ColonyState, k: &SettlementConfig, b: &Building, by: Option<u64>) -> f64 {
    if b.kind != BuildingKind::Cistern || !b.complete {
        return 0.0;
    }
    let inside = crate::blueprints::cistern_inside(k, b.origin, world.config);
    crate::blueprints::cistern_capacity_m3(k, world.config.voxel_m) - crate::blueprints::water_m3(world, &inside) - state.reservations.inbound_cistern(b.id, by)
}

/// The built cisterns with room for `load` m³ for colonist `by` (room others reserved counted),
/// as `(building, pouring spot)`.
pub(crate) fn cisterns_with_room(f: &Ctx<'_>, state: &ColonyState, by: Option<u64>, load: f64) -> Vec<(u64, [f64; 3])> {
    state
        .buildings
        .0
        .iter()
        .filter(|b| cistern_room(&f.world, state, f.knobs, b, by) + 1e-12 >= load)
        .map(|b| (b.id, crate::blueprints::cistern_at(f.config, b.origin, f.voxel_m)))
        .collect()
}

/// Whether any fetch is wanted: a built cistern with room for one load.
pub(crate) fn wanted(world: &cubarium_voxel::VoxelView<'_>, k: &SettlementConfig, state: &ColonyState) -> bool {
    let load = load_m3(k);
    load > 0.0 && state.buildings.0.iter().any(|b| cistern_room(world, state, k, b, None) + 1e-12 >= load)
}

/// **The cells inside every cistern** (CISTERN-2): the tank's own water, never a source for a
/// fetch (it would carry it in a circle) and reached from the pouring spot, not from a bank.
pub(crate) fn tank_cells(world: &cubarium_voxel::VoxelView<'_>, state: &ColonyState, k: &SettlementConfig) -> rustc_hash::FxHashSet<Cell> {
    state.buildings.0.iter().filter(|b| b.kind == BuildingKind::Cistern).flat_map(|b| crate::blueprints::cistern_inside(k, b.origin, world.config)).collect()
}

/// **The water cell face `face` draws from**: of the cells of free water in the four columns
/// beside it, level with its standing cell or one or two cells below it (a bank), never one of
/// `skip` (a cistern's inside): the first in that order holding at least `want` m³ (free water is
/// a share of the cell: × its volume); with none, but those cells together holding `want` (a
/// pond's water thinned to under a load a cell, CISTERN-4: the bottle is filled from several
/// cells, [`commit_draw`]), the fullest of them (the first of equals); else none: no water there.
pub(crate) fn water_by(f: &Ctx<'_>, face: Site, want: f64, skip: &rustc_hash::FxHashSet<Cell>) -> Option<Cell> {
    let wc = f.world.config;
    let topo = wc.wrap();
    let vol = wc.voxel_m.powi(3);
    let mut fullest: Option<(f64, Cell)> = None;
    for dy in [1i64, 0, -1] {
        let y = i64::from(face.y) + dy;
        if y < 0 || y >= i64::from(wc.height) {
            continue;
        }
        for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
            let Some(z) = topo.z(i64::from(face.z) + dz) else { continue };
            let x = (i64::from(face.x) + dx).rem_euclid(i64::from(wc.width)) as u32;
            let cell = [x, y as u32, z];
            let m3 = f.world.free_at(i64::from(x), y as u32, z) * vol;
            if !(m3 > 0.0) || skip.contains(&cell) {
                continue;
            }
            if m3 + 1e-12 >= want {
                return Some(cell);
            }
            if fullest.is_none_or(|(m, _)| m3 > m) {
                fullest = Some((m3, cell));
            }
        }
    }
    let (first, cell) = fullest?;
    // What the draw would top up from ([`commit_draw`]): its scoop cells within reach of the
    // face (the reach rule of `CommitCx::in_reach`, from the face's middle).
    let v = wc.voxel_m;
    let at = [(f64::from(face.x) + 0.5) * v, f64::from(face.y + 1) * v, (f64::from(face.z) + 0.5) * v];
    let reach = f.knobs.reach_m;
    let mut together = first;
    for c in scoop_cells(cell, wc) {
        if together + 1e-12 >= want {
            break;
        }
        if skip.contains(&c) {
            continue;
        }
        let p = cell_point(c, v);
        let (dx, dz) = crate::route::wrapped(at[0], at[2], p[0], p[2], f.wrap);
        if dx.hypot(dz) > reach * 1.5 + 1e-9 || (at[1] - p[1]).abs() > 2.0 * reach.max(0.25) + 1e-9 {
            continue;
        }
        together += f.world.free_at(i64::from(c[0]), c[1], c[2]) * vol;
    }
    (together + 1e-12 >= want).then_some(cell)
}

/// **The cells a draw at `cell` tops its vessel up from** (CISTERN-4), in order: the columns
/// within two of it (its own first, then by distance, ties in a fixed order), each at its level
/// and one above and below; the caller keeps those in the colonist's reach, holding free water,
/// not inside a cistern and not claimed by another colonist.
fn scoop_cells(cell: Cell, wc: &cubarium_voxel::Config) -> Vec<Cell> {
    let topo = wc.wrap();
    let mut offsets: Vec<(i64, i64, i64)> = Vec::with_capacity(75);
    for dz in -2i64..=2 {
        for dx in -2i64..=2 {
            for dy in [0i64, 1, -1] {
                offsets.push((dx, dy, dz));
            }
        }
    }
    offsets.sort_by_key(|&(dx, dy, dz)| (dx * dx + dz * dz, dy.abs(), -dy));
    offsets
        .into_iter()
        .filter(|&o| o != (0, 0, 0))
        .filter_map(|(dx, dy, dz)| {
            let y = i64::from(cell[1]) + dy;
            if y < 0 || y >= i64::from(wc.height) {
                return None;
            }
            let z = topo.z(i64::from(cell[2]) + dz)?;
            let x = (i64::from(cell[0]) + dx).rem_euclid(i64::from(wc.width)) as u32;
            Some([x, y as u32, z])
        })
        .collect()
}

/// **The nearest water on search field `field`** for colonist `by` of lineage `founder`: the face
/// fewest route steps away (ties by node key) beside a cell holding `want` m³ ([`water_by`]), not
/// inside a cistern, and (with `unclaimed`) not claimed by another colonist; `(steps, face,
/// cell)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn nearest_water(f: &Ctx<'_>, state: &ColonyState, routes: &RouteCache, field: &rustc_hash::FxHashMap<usize, u32>, founder: cubarium_voxel_fauna::Founder, by: u64, want: f64, unclaimed: bool) -> Option<(u32, Site, Cell)> {
    let epoch = routes.epoch(founder)?;
    let g = &epoch.graph;
    let skip = tank_cells(&f.world, state, f.knobs);
    let mut best: Option<(u32, u64, Site, Cell)> = None;
    for (&node, &steps) in field {
        if best.is_some_and(|(s, ..)| steps > s) {
            continue;
        }
        let face = g.faces[node];
        let Some(cell) = water_by(f, face, want, &skip) else { continue };
        if unclaimed && state.claims.holder(Target::Site(cell)).is_some_and(|h| h != by) {
            continue;
        }
        let key = g.node_key(node);
        if best.is_none_or(|(s, k, ..)| (steps, key) < (s, k)) {
            best = Some((steps, key, face, cell));
        }
    }
    best.map(|(s, _, face, cell)| (s, face, cell))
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
    let cisterns = cisterns_with_room(f, state, Some(seat.id), load);
    if cisterns.is_empty() {
        return None;
    }
    let (_, face, cell) = nearest_water(f, state, routes, field, seat.body.founder?, seat.id, load, true)?;
    // The cistern nearest the water, straight (wrapped); ties by building id.
    let p = cell_point(cell, f.voxel_m);
    let (cistern, _) = cisterns
        .into_iter()
        .map(|(b, at)| {
            let (dx, dz) = crate::route::wrapped(p[0], p[2], at[0], at[2], f.wrap);
            (b, dx.hypot(dz))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))?;
    let job = Job { kind: JobKind::Fetch, phase: Phase::Travel, target: Some(Target::Site(cell)), dest: Some(Dest::Cistern(cistern)), ..Job::default() };
    let reservation = Reservation { qty: load, store: None, room: load, measure: Measure::M3, cistern: Some(cistern) };
    Some((job, stand_goal(face, f.voxel_m, f.knobs.reach_m), reservation, Target::Site(cell)))
}

/// **Water in hand goes home** (CISTERN-2; the assignment pass's hands-go-home for water): the
/// colonist `by`'s claims and reservation released, then a fetch at `Deliver` to the nearest
/// cistern (straight, wrapped, from `at`; ties by id) with room for its `m3`, that room reserved;
/// with none, a fetch with no destination, which pours it out on the ground where it stands. Its
/// generation and start are the caller's.
pub(crate) fn home(f: &Ctx<'_>, state: &mut ColonyState, by: u64, at: [f64; 3], m3: f64) -> Job {
    crate::release(state, by);
    let pick = cisterns_with_room(f, state, Some(by), m3)
        .into_iter()
        .map(|(b, spot)| {
            let (dx, dz) = crate::route::wrapped(at[0], at[2], spot[0], spot[2], f.wrap);
            (b, dx.hypot(dz))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    let dest = pick.map(|(b, _)| b);
    if let Some(b) = dest {
        state.reservations.0.insert(by, Reservation { qty: m3, store: None, room: m3, measure: Measure::M3, cistern: Some(b) });
    }
    Job { kind: JobKind::Fetch, phase: Phase::Deliver, dest: dest.map(Dest::Cistern), ..Job::default() }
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
            if !me.carry.load.as_ref().is_some_and(|h| h.stock.key() == LotKey::Water) {
                out.push(Out::Done);
                return;
            }
            let pour = |cistern: Option<u64>, out: &mut Vec<Out>| {
                out.push(Out::Hold(Actions::REST));
                let mut next = job.at(Phase::Await, f.tick);
                next.count = POURING;
                out.push(Out::Job(next));
                out.push(Out::Request(Request::Pour { cistern }));
            };
            // Nowhere to take it: poured out where it stands.
            let Some(dest @ Dest::Cistern(cistern)) = job.dest else {
                pour(None, out);
                return;
            };
            let Some(goal) = super::haul::dest_goal(f, dest) else {
                out.push(Out::Done);
                return;
            };
            match super::arrive(f, body, &goal, reach, Spot::Point(goal.at)) {
                Travel::Arrived => pour(Some(cistern), out),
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
    let mut got = -cx.world.apply(cubarium_voxel::Command::RemoveWater { x: i64::from(cell[0]), y: cell[1], z: cell[2], volume_m3: want });
    if !(got > 0.0) {
        return Outcome::Rejected(Reject::TargetGone);
    }
    // CISTERN-4: short of a load (a thinned pond), topped up from the water around the cell in
    // its reach, never a cistern's own water or a cell another colonist has claimed.
    if got + 1e-12 < want {
        let wc = cx.world.config().clone();
        let tanks = tank_cells(&cx.world.view(), cx.state, &cx.config.settlement);
        for c in scoop_cells(cell, &wc) {
            if got + 1e-12 >= want {
                break;
            }
            if tanks.contains(&c) || cx.state.claims.holder(Target::Site(c)).is_some_and(|h| h != by) || !(cx.world.view().free_at(i64::from(c[0]), c[1], c[2]) > 0.0) || !cx.in_reach(Some(by), cell_point(c, v)) {
                continue;
            }
            got += -cx.world.apply(cubarium_voxel::Command::RemoveWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: want - got });
        }
    }
    cx.state.ledger.water_from_world_m3 += got;
    let id = cx.new_id();
    let owner = cx.give_back(Some(by), Held { id, stock: Stock::Water { m3: got } }, op.at);
    Outcome::Committed(Amounts { m3: got, stock: Some(owner.id()), ..Amounts::default() })
}

/// **The pour** ([`Request::Pour`]; CISTERN-2): the water in colonist's hands back into the
/// world. Into cistern `cistern` (built, the colonist within reach of its pouring spot): its
/// inside's cells lowest first, each an `AddWater` of what is left to pour (the cell takes what it
/// has room for), at most the cistern's room ([`crate::blueprints::cistern_capacity_m3`] less the
/// water standing in it); with `None`, onto the ground, into the cell its feet are in. The world
/// books each `AddWater` as `user_in`, the colony as `water_to_world_m3`; what did not go in stays
/// in hand. Refused with no water in hand, out of reach, or when nothing went in.
pub(crate) fn commit_pour(cx: &mut CommitCx<'_>, op: &mut Op, cistern: Option<u64>) -> Outcome {
    let Some(by) = op.colonist else { return Outcome::Rejected(Reject::ClaimantGone) };
    let Some(have) = cx.carries.get(&by).and_then(|c| c.load.as_ref()).filter(|h| h.stock.key() == LotKey::Water).map(|h| h.stock.m3()) else {
        return Outcome::Rejected(Reject::WrongStock);
    };
    let wc = cx.world.config().clone();
    let v = wc.voxel_m;
    let k = cx.config.settlement;
    let mut poured = 0.0;
    match cistern {
        Some(b) => {
            let Some(origin) = cx.state.buildings.get(b).filter(|b| b.kind == BuildingKind::Cistern && b.complete).map(|b| b.origin) else {
                return Outcome::Rejected(Reject::TargetGone);
            };
            if !cx.in_reach(Some(by), crate::blueprints::cistern_at(cx.config, origin, v)) {
                return Outcome::Rejected(Reject::OutOfReach);
            }
            let inside = crate::blueprints::cistern_inside(&k, origin, &wc);
            let held = crate::blueprints::water_m3(&cx.world.view(), &inside);
            let mut left = have.min((crate::blueprints::cistern_capacity_m3(&k, v) - held).max(0.0));
            for c in inside {
                if !(left > 0.0) {
                    break;
                }
                let got = cx.world.apply(cubarium_voxel::Command::AddWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: left });
                left -= got;
                poured += got;
            }
        }
        None => {
            let Some(p) = cx.bodies.at(by) else { return Outcome::Rejected(Reject::ClaimantGone) };
            let (x, y, z) = ((p[0] / v).floor(), (p[1] / v + 1e-9).floor(), (p[2] / v).floor());
            if ![x, y, z].iter().all(|c| c.is_finite()) || y < 0.0 || y >= f64::from(wc.height) {
                return Outcome::Rejected(Reject::OutOfRange);
            }
            // The world's own wrap: a torus wraps z, a ring stops at its walls.
            let Some(z) = wc.wrap().z(z as i64) else { return Outcome::Rejected(Reject::OutOfRange) };
            poured = cx.world.apply(cubarium_voxel::Command::AddWater { x: x as i64, y: y as u32, z, volume_m3: have });
        }
    }
    if !(poured > 0.0) {
        return Outcome::Rejected(Reject::NoRoom);
    }
    cx.state.ledger.water_to_world_m3 += poured;
    let carry = cx.carries.get_mut(&by).expect("checked above");
    let rest = have - poured;
    if rest > 1e-15 {
        if let Some(h) = carry.load.as_mut() {
            h.stock = Stock::Water { m3: rest };
        }
    } else {
        carry.load = None;
    }
    Outcome::Committed(Amounts { m3: poured, ..Amounts::default() })
}
