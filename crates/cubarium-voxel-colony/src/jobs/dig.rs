//! **Dig and dump** (J-DIG-BUILD; colony P1 §2.6, §2.10, §2.11): a colonist digs a Dig
//! designation's cells one by one from a standing face within reach, and carries what it dug —
//! **stone** (rock cells) to a store, **spoil** (soil cells, with the dug faces' life riding in
//! their parcels) to plan soil fills, Dump cells, then covered piles — then digs on.
//!
//! **Its machine** (one job works its designation until no cell of it is left to dig):
//! 1. **Choose a cell** ([`next_cell`]): the highest still-solid cell of the designation (never
//!    bedrock) with no op pending on it and a standing face within reach; ties by list order.
//!    With hands full (`dig.load_cells`), or holding cells of another kind than the next one, it
//!    delivers first.
//! 2. **`Travel`** to the cell's standing face ([`stand_for`]: a route node within reach that is
//!    not the cell itself — a body is never dug out from under — in the colonist's own walking
//!    component), then **`Work`** there for the cell's time (`dig_rock_s`, `dig_soil_s`,
//!    `dig_built_s` for a built wall or door), then a **`Dig`** op and **`Await`** its receipt.
//!    The flush excavates the face first (FLORA-TAKE's `excavate`, booked `colony_*_out`), so
//!    a dug soil cell's stock is the cell and its face's parcel; the stock lands in the hands.
//! 3. **`Deliver`**: stone to the nearest store with room (`StoreIn`); spoil to a reachable
//!    free plan soil fill, else a Dump cell, else a covered pile (`Dump`, one cell an op, the rest coming back
//!    to the hands, after `dump_s` of work at a standing face clear of the cell); with nowhere
//!    to put it, carry it back and set down inside the last dig cell (`SetDown`, a loose item).
//!    If the return is unreachable or stops making route progress, set down at the body instead.
//!    Loose cells block the designation and pause digging at load_cells × crews; haul clears them.
//!
//! A refused op (`Occupied`, `MaterialChanged`, `OutOfReach`, …) counts against the cell; after
//! `refusals_max` in a row the job gives up. The commit marks a Dig designation done when none
//! of its cells is left to dig, a Dump designation when all its cells are filled. A colonist
//! with nothing to dump is not assigned a Dump designation: dumps are destinations.
//!
//! **A dug body never vanishes**: the animal layer drops a body whose support face is dug away
//! to the floor below (`fauna::step::begin::terrain`), and the job never stands on the cell it
//! digs. A built cell dug back out returns its embodied stock (§2.6.4, no loss in P1).
//!
//! `Return` hands a carry back to the plants at a site (`return_from_colony`, through
//! `deposit_recycled`): a cells stock's parcels, or a bio stock as litter, dead wood or carrion.

use cubarium_voxel::Material;
use cubarium_voxel_fauna::{Actions, Animal, Fauna, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::{DugParcel, Site, Taken};

use crate::assign::Target;
use crate::boundary::{Frozen, Out, Seat};
use crate::commit::{CommitCx, Shape, Written};
use crate::designate::{Blocked, DesignationKind, Status};
use crate::jobs::{Dest, Job, Phase, Spot, ARRIVE_VOXELS};
use crate::ops::{Amounts, Op, Outcome, Reject, Request};
use crate::route::{Goal, GoalKey, Travel};
use crate::stock::{BioFood, Cell, Held, Stock};
use crate::ColonyState;

/// Whether this job plans and commits.
pub const READY: bool = true;

/// What the job waits on ([`Job::count`]'s low byte; the high bits count refusals in a row).
const DIGGING: u32 = 0;
const DELIVERING: u32 = 1;
const SETTING_DOWN: u32 = 2;
const RETURNING: u32 = 3;

fn mode(job: &Job) -> u32 {
    job.count & 0xff
}

fn refusals(job: &Job) -> u32 {
    job.count >> 8
}

fn with_mode(mut job: Job, m: u32) -> Job {
    job.count = (job.count & !0xff) | m;
    job
}

fn with_refusals(mut job: Job, n: u32) -> Job {
    job.count = (job.count & 0xff) | (n << 8);
    job
}

// ------------------------------------------------------------------ standing faces

/// What a standing face is for: digging a cell out, or filling one (a dump, a build), which
/// needs the body clear of the cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stand {
    Dig,
    Fill,
}

/// A cell's bottom centre, metres (what reach is measured to: the ops' and the commit's point).
pub(crate) fn cell_point(c: Cell, v: f64) -> [f64; 3] {
    [(f64::from(c[0]) + 0.5) * v, f64::from(c[1]) * v, (f64::from(c[2]) + 0.5) * v]
}

/// Whether a body of radius `r` and height `h` standing at `(x, y0, z)` (metres) is in cell `c`
/// (the flush's occupancy rule).
pub(crate) fn overlaps(c: Cell, v: f64, wrap: cubarium_voxel::WrapM, (x, y0, z): (f64, f64, f64), r: f64, h: f64) -> bool {
    let (cy0, cy1) = (f64::from(c[1]) * v, f64::from(c[1] + 1) * v);
    if !(y0 < cy1 && y0 + h > cy0) {
        return false;
    }
    let (cx, cz) = ((f64::from(c[0]) + 0.5) * v, (f64::from(c[2]) + 0.5) * v);
    let (dx, dz) = crate::route::wrapped(cx, cz, x, z, wrap);
    let (qx, qz) = ((dx.abs() - 0.5 * v).max(0.0), (dz.abs() - 0.5 * v).max(0.0));
    qx.hypot(qz) < r
}

/// **The face colonist `body` stands on to work cell `c`** (`None`: none in reach): a node of
/// its lineage's graph this epoch, its centre within `reach_m` of the cell's horizontally and
/// its surface within twice that of the cell's bottom, in the body's own walking component, not
/// the cell itself, not refused by `avoid`; for a fill, with the body standing there clear of
/// the cell by an arrival's slack. The nearest, ties by the node's key.
///
/// CISTERN-3: never a face in an unfinished cistern's footprint (its kerb's ring and inside):
/// its pit is dug, lined and covered from outside, so nobody goes down into it and is trapped
/// there (a colonist steps down half a metre but up only a quarter).
pub(crate) fn stand_for(f: &Frozen<'_>, body: &Animal, c: Cell, how: Stand, avoid: &dyn Fn(Site) -> bool) -> Option<Site> {
    let founder = body.founder?;
    let pits: Vec<Cell> = f.state.buildings.0.iter().filter(|b| b.kind == crate::buildings::BuildingKind::Cistern && !b.complete).map(|b| b.origin).collect();
    let wrap = f.world.config.wrap();
    let in_pit = |s: Site| pits.iter().any(|&o| crate::blueprints::in_cistern_footprint(f.knobs, o, wrap, s.x, s.z));
    let epoch = f.routes.epoch(founder)?;
    let g = &epoch.graph;
    let (v, reach) = (f.voxel_m, f.knobs.reach_m);
    let b = f.config.founder(founder).body_at(body.body);
    let (r, h) = (b.footprint_radius(), b.height_m);
    let slack = ARRIVE_VOXELS * v;
    let p = cell_point(c, v);
    let mine = crate::route::node_of(g, &f.world, f.config, body).and_then(|i| g.component_of(g.faces[i]));
    g.nodes_around((p[0], p[2]), reach)
        .filter_map(|i| {
            let face = g.faces[i];
            if [face.x, face.y, face.z] == c || avoid(face) || in_pit(face) {
                return None;
            }
            let (nx, nz) = g.centre(i);
            let (dx, dz) = crate::route::wrapped(p[0], p[2], nx, nz, f.wrap);
            let d = dx.hypot(dz);
            let surface = (f64::from(face.y) + 1.0) * v;
            if d > reach || (surface - p[1]).abs() > 2.0 * reach.max(0.25) + 1e-9 {
                return None;
            }
            if how == Stand::Fill && overlaps(c, v, f.wrap, (nx, surface, nz), r + slack, h) {
                return None;
            }
            if mine.is_some() && g.component_of(face) != mine {
                return None;
            }
            Some((d, g.node_key(i), face))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, _, face)| face)
}

/// The travel goal of standing face `s`: its top centre, keyed by the face.
pub(crate) fn stand_goal(s: Site, v: f64, reach_m: f64) -> Goal {
    Goal { key: GoalKey::Site(s), at: [(f64::from(s.x) + 0.5) * v, (f64::from(s.y) + 1.0) * v, (f64::from(s.z) + 0.5) * v], reach_m }
}

/// Whether `body` is within reach of cell `c` (the commit's rule: 1.5 reach across, twice it in
/// height, to the cell's bottom).
pub(crate) fn reaches(f: &Frozen<'_>, body: &Animal, c: Cell) -> bool {
    let p = cell_point(c, f.voxel_m);
    let reach = f.knobs.reach_m;
    let (dx, dz) = crate::route::wrapped(body.pose.x, body.pose.z, p[0], p[2], f.wrap);
    dx.hypot(dz) <= 1.5 * reach && (body.pose.y_m - p[1]).abs() <= 2.0 * reach.max(0.25)
}

/// Whether `body` (as it stands) is in cell `c`.
pub(crate) fn body_in(f: &Frozen<'_>, body: &Animal, c: Cell) -> bool {
    let Some(founder) = body.founder else { return false };
    let b = f.config.founder(founder).body_at(body.body);
    overlaps(c, f.voxel_m, f.wrap, (body.pose.x, body.pose.y_m, body.pose.z), b.footprint_radius(), b.height_m)
}

/// A refusal's reason, as the job's blocked reason.
pub(crate) fn blocked_of(r: Reject) -> Blocked {
    match r {
        Reject::Occupied => Blocked::Occupied,
        Reject::Flooded => Blocked::Flooded,
        Reject::OutOfReach => Blocked::OutOfReach,
        Reject::CellBusy => Blocked::ClaimedByAnother,
        Reject::NoRoom => Blocked::NoStoreRoom,
        Reject::WrongStock => Blocked::MissingMaterials,
        _ => Blocked::TargetGone,
    }
}

// ------------------------------------------------------------------ the plan

/// Seconds of work to dig a cell of `m`.
fn dig_seconds(f: &Frozen<'_>, m: Material) -> f64 {
    let k = f.knobs.dig;
    match m {
        Material::Soil => k.dig_soil_s,
        // DIRT-PILE: a pile's loose dirt is shovelled off, not dug.
        Material::DirtPile => f.knobs.pile.take_s,
        m if m.is_built() => k.dig_built_s,
        _ => k.dig_rock_s,
    }
}

/// Whether cell `c` is still to dig: solid, not bedrock, no op pending on it.
fn diggable(f: &Frozen<'_>, c: Cell) -> bool {
    let wc = f.world.config;
    if c[1] >= wc.height || c[2] >= wc.depth {
        return false;
    }
    let m = f.world.material_at(i64::from(c[0]), c[1], c[2]);
    m.is_solid() && m != Material::Bedrock && !f.state.pending.by_cell.contains_key(&c)
}

/// **The next cell of `cells` to dig** and its standing face (module note).
pub(crate) fn next_cell(f: &Frozen<'_>, body: &Animal, cells: &[Cell]) -> Option<(Cell, Site)> {
    let mut order: Vec<(usize, Cell)> = cells.iter().copied().enumerate().filter(|(_, c)| diggable(f, *c)).collect();
    order.sort_by_key(|(k, c)| (std::cmp::Reverse(c[1]), *k));
    order.into_iter().find_map(|(_, c)| stand_for(f, body, c, Stand::Dig, &|_| false).map(|s| (c, s)))
}

/// Whether cell `c` is still one of the job's Dig designation's cells (PLAN-LAYER: a plan
/// piece's diff, or a cleared plan, can take a cell out of its order while it is worked).
fn listed(f: &Frozen<'_>, job: &Job, c: Cell) -> bool {
    job.designation.and_then(|d| f.state.designations.get(d)).is_none_or(|d| match &d.kind {
        DesignationKind::Dig { cells } => cells.contains(&c),
        _ => true,
    })
}

/// The material cell `c` holds now.
fn material(f: &Frozen<'_>, c: Cell) -> Material {
    f.world.material_at(i64::from(c[0]), c[1], c[2])
}

/// **The nearest free Dump cell** and its standing face: an Air cell of any Dump designation
/// with no standing water, a solid cell under it, no op pending, and a standing face clear of it.
pub(crate) fn dump_cell(f: &Frozen<'_>, body: &Animal) -> Option<(Cell, Site)> {
    let epoch = f.routes.epoch(body.founder?)?;
    let from = crate::route::node_of(&epoch.graph, &f.world, f.config, body)?;
    dump_from(f, body, epoch.graph.faces[from])
}

/// Rank available dump cells **bottom up** (the lowest cell first, so a dump rises in level
/// courses one cell high), then by route distance from the load, ties by cell. (DIG-CLOSE: ranked
/// by distance alone, the near cells of a dump were stacked three high before its far cells had
/// a first course, and the piles walled two colonists into a one-cell pocket of the dump.)
///
/// **PLAN-LAYER: the plan's soil fills first.** A plan building's unbuilt soil cell holding no
/// supplied stock is a dump cell by the same rules (`crate::plan`: spoil goes to the plan's soil
/// fills before any dump); only with none of them free is a Dump designation's cell chosen.
///
/// **DIRT-PILE: then a pile with room** (`crate::pile`): with no Dump cell free either, the next
/// cells of the heap (lowest, most central), covered as they go in; with none, `None` (the
/// caller sets the spoil down loose).
pub(crate) fn dump_from(f: &Frozen<'_>, body: &Animal, source: Site) -> Option<(Cell, Site)> {
    let wc = f.world.config;
    f.routes.epoch(body.founder?)?;
    let free = |c: Cell| {
        if c[1] == 0 || c[1] >= wc.height || c[2] >= wc.depth || f.state.pending.by_cell.contains_key(&c) {
            return None;
        }
        let (x, y, z) = (i64::from(c[0]), c[1], c[2]);
        if f.world.material_at(x, y, z).is_solid() || f.world.free_at(x, y, z) > 0.0 || !f.world.material_at(x, y - 1, z).is_solid() {
            return None;
        }
        stand_for(f, body, c, Stand::Fill, &|_| false).map(|site| (c, site))
    };
    let planned: Vec<(Cell, Site)> = f
        .state
        .buildings
        .0
        .iter()
        .filter(|b| b.kind == crate::buildings::BuildingKind::Plan && !b.complete)
        .flat_map(|b| b.cells.iter())
        .filter(|c| !c.built && c.material == Material::Soil && c.stock.is_none())
        .filter_map(|c| free(c.cell))
        .collect();
    if !planned.is_empty()
        && let Some(choice) = f.routes.dump_choice(body.founder?, source, planned, f.knobs.route_fields_max as usize)
    {
        return Some(choice);
    }
    let mut targets = Vec::new();
    for d in &f.state.designations.list {
        let DesignationKind::Dump { cells } = &d.kind else { continue };
        if d.status == Status::Done { continue; }
        targets.extend(cells.iter().filter_map(|&c| free(c)));
    }
    if let Some(choice) = f.routes.dump_choice(body.founder?, source, targets, f.knobs.route_fields_max as usize) {
        return Some(choice);
    }
    let piled = crate::pile::fill_cells(f, body);
    f.routes.dump_choice(body.founder?, source, piled, f.knobs.route_fields_max as usize)
}

/// The nearest reachable store with room, by route distance and then store id.
pub(crate) fn store_for(f: &Frozen<'_>, body: &Animal, held: &Held, by: u64) -> Option<u64> {
    let (items, m) = (held.stock.qty(), held.stock.measure());
    let founder = body.founder?;
    let graph = &f.routes.epoch(founder)?.graph;
    let field = f.routes.search_field(founder, crate::route::node_of(graph, &f.world, f.config, body)?, u32::MAX, f.knobs.route_fields_max as usize)?;
    f.state.stores.0.iter()
        .filter(|s| crate::assign::store_room(f.state, s.id, Some(by), m) + 1e-12 >= items)
        .filter_map(|s| {
            let goal = Goal { key: GoalKey::Store(s.id), at: s.at, reach_m: f.knobs.reach_m };
            let site = crate::route::approach(graph, &goal, f.wrap)?;
            Some((*field.get(&graph.face(site)?)?, s.id))
        }).min().map(|(_, id)| id)
}

/// Loose dug cells remain at the cell last worked, so no new saved provenance is needed.
pub(crate) fn loose_cells(state: &ColonyState, cells: &[Cell], v: f64) -> u64 {
    state.items.0.iter().filter_map(|item| {
        let (_, n) = item.stock.stock.cell_count()?;
        let at = item.at.map(|x| (x / v).floor() as u32);
        cells.contains(&at).then_some(u64::from(n))
    }).sum()
}

/// Keep the designation visibly blocked while its spoil waits, even with no free worker.
pub(crate) fn refresh_loose(cx: &crate::boundary::Ctx<'_>, state: &mut ColonyState) {
    for i in 0..state.designations.list.len() {
        let DesignationKind::Dig { cells } = &state.designations.list[i].kind else { continue };
        let loose = loose_cells(state, cells, cx.voxel_m);
        let left = cells.iter().any(|c| {
            let m = cx.world.material_at(i64::from(c[0]), c[1], c[2]);
            m.is_solid() && m != Material::Bedrock
        });
        let d = &mut state.designations.list[i];
        if loose > 0 {
            d.blocked = Some(Blocked::NoStoreRoom);
            if d.status == Status::Done { d.status = Status::Open; }
        } else if d.blocked == Some(Blocked::NoStoreRoom) {
            d.blocked = None;
            d.reasons = [0; Blocked::ALL.len()];
            if !left { d.status = Status::Done; }
        }
    }
}

pub(crate) fn backlog_full(f: &Frozen<'_>, cells: &[Cell]) -> bool {
    loose_cells(f.state, cells, f.voxel_m) >= u64::from(f.knobs.dig.load_cells.max(1)) * u64::from(f.knobs.dig.crews.max(1))
}

/// Where its travel goes this tick: the standing face of the cell it digs (`Travel`), or of
/// the dump cell, or the store, it delivers to (`Deliver`).
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    let (v, reach) = (f.voxel_m, f.knobs.reach_m);
    match me.job.phase {
        Phase::Travel => match me.job.target {
            Some(Target::Site(c)) => stand_for(f, &me.body, c, Stand::Dig, &|_| false).map(|s| stand_goal(s, v, reach)),
            _ => None,
        },
        Phase::Deliver if mode(&me.job) == RETURNING => match me.job.target {
            Some(Target::Site(c)) => stand_for(f, &me.body, c, Stand::Dig, &|_| false).map(|s| stand_goal(s, v, reach)),
            _ => None,
        },
        Phase::Deliver => match me.job.dest? {
            Dest::Dump(c) => stand_for(f, &me.body, c, Stand::Fill, &|_| false).map(|s| stand_goal(s, v, reach)),
            d => crate::jobs::haul::dest_goal(f, d),
        },
        _ => None,
    }
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    match job.phase {
        Phase::Travel if matches!(job.target, Some(Target::Site(_))) => travel(f, me, body, out),
        Phase::Work => work(f, me, body, out),
        Phase::Deliver if mode(&job) == RETURNING => set_down(f, body, job, out),
        Phase::Deliver => deliver(f, me, body, out),
        Phase::Await => wait(f, me, body, out),
        _ => decide(f, me, body, job, out),
    }
}

/// Whether the job has been stopped past `blocked_after_s` (since its phase began).
fn stale(f: &Frozen<'_>, job: &Job) -> bool {
    f.tick.saturating_sub(job.since) > SettlementConfig::ticks(f.knobs.blocked_after_s, TICK_HZ)
}

/// Hold still, say why, and give up past `blocked_after_s`.
fn hold_blocked(f: &Frozen<'_>, job: &Job, why: Blocked, out: &mut Vec<Out>) {
    out.push(Out::Hold(Actions::REST));
    out.push(Out::Block(why));
    if stale(f, job) {
        out.push(Out::Done);
    }
}

/// **The next step** from `job` (its designation and the hands as they are): deliver, dig the
/// next cell, or finish.
fn decide(f: &Frozen<'_>, me: &Seat, body: &Animal, job: Job, out: &mut Vec<Out>) {
    let Some(d) = job.designation.and_then(|d| f.state.designations.get(d)) else {
        out.push(Out::Hold(Actions::REST));
        out.push(Out::Done);
        return;
    };
    let carry = me.carry.load.as_ref();
    let load = f.knobs.dig.load_cells.max(1);
    match &d.kind {
        DesignationKind::Dig { cells } => {
            let next = next_cell(f, body, cells);
            let loose = loose_cells(f.state, cells, f.voxel_m);
            if carry.is_none() && (backlog_full(f, cells) || (loose > 0 && next.is_none())) {
                out.push(Out::Hold(Actions::REST));
                out.push(Out::Done);
                out.push(Out::Block(Blocked::NoStoreRoom));
                return;
            }
            let deliver_first = carry.is_some_and(|h| match (h.stock.cell_count(), next) {
                (Some((_, n)), _) if n >= load => true,
                (Some((m, _)), Some((c, _))) => m != material(f, c),
                (Some(_), None) => true,
                (None, _) => true,
            });
            if deliver_first {
                start_delivery(f, me, body, job, out);
                return;
            }
            let Some((c, _)) = next else {
                if cells.iter().any(|&c| f.state.pending.by_cell.contains_key(&c)) {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(Blocked::WaitingToCommit));
                } else if cells.iter().any(|&c| diggable(f, c)) {
                    hold_blocked(f, &job, Blocked::OutOfReach, out);
                } else {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Done);
                }
                return;
            };
            let mut next = job.at(Phase::Travel, f.tick);
            next.target = Some(Target::Site(c));
            next.dest = None;
            next.progress = 0.0;
            next.blocked = None;
            let next = with_mode(next, DIGGING);
            out.push(Out::Job(next));
            let seat = Seat { job: next, ..me.clone() };
            travel(f, &seat, body, out);
            if loose > 0 { out.push(Out::Block(Blocked::NoStoreRoom)); }
        }
        DesignationKind::Dump { .. } => {
            if carry.is_some() {
                start_delivery(f, me, body, job, out);
            } else {
                hold_blocked(f, &job, Blocked::MissingMaterials, out);
            }
        }
        _ => {
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Done);
        }
    }
}

/// Choose where the hands' stock goes (module note), or return it to the last dig cell.
fn start_delivery(f: &Frozen<'_>, me: &Seat, body: &Animal, job: Job, out: &mut Vec<Out>) {
    let Some(held) = me.carry.load.as_ref() else {
        decide(f, me, body, with_mode(job, DIGGING), out);
        return;
    };
    let stone = matches!(held.stock.cell_count(), Some((m, _)) if m != Material::Soil);
    let store = if stone { store_for(f, body, held, me.id) } else { None };
    let dest = match store {
        Some(s) => Some(Dest::Store(s)),
        None if stone => None,
        None if held.stock.cell_count().is_some() => dump_cell(f, body).map(|(c, _)| Dest::Dump(c)),
        None => store_for(f, body, held, me.id).map(Dest::Store),
    };
    let Some(dest) = dest else {
        set_down(f, body, job, out);
        return;
    };
    let mut next = job.at(Phase::Deliver, f.tick);
    next.dest = Some(dest);
    // Keep the last dug cell through delivery so overflow can be carried back.
    next.progress = 0.0;
    let next = with_mode(next, DELIVERING);
    out.push(Out::Job(next));
    deliver(f, &Seat { job: next, ..me.clone() }, body, out);
}

/// Carry the hands' stock back to the last dig cell, or set it down here if unreachable.
fn set_down(f: &Frozen<'_>, body: &Animal, mut job: Job, out: &mut Vec<Out>) {
    if mode(&job) != RETURNING {
        job = with_mode(Job { dest: None, progress: 0.0, watch: None, ..job.at(Phase::Deliver, f.tick) }, RETURNING);
    }
    // Intercept the travel watchdog's deadline: dropping this job would leave loaded hands.
    let stalled = job.watch.is_some_and(|w| f.tick.saturating_sub(w.since)
        >= SettlementConfig::ticks(f.knobs.travel_progress_s, TICK_HZ).max(1));
    let arrival = if !stalled && let Some(Target::Site(c)) = job.target {
        stand_for(f, body, c, Stand::Dig, &|_| false).map(|s| {
            let goal = stand_goal(s, f.voxel_m, f.knobs.reach_m);
            crate::jobs::arrive(f, body, &goal, ARRIVE_VOXELS * f.voxel_m, Spot::Dig(c))
        })
    } else { None };
    match arrival {
        Some(Travel::Go(a)) => {
            out.push(Out::Job(job));
            out.push(Out::Hold(a));
            return;
        }
        Some(Travel::Arrived) => {}
        // The boundary uses a dig's site target as the loose item's location. Clear it
        // on failure so the fallback really is at the body, never a remote set-down.
        Some(Travel::Blocked(_)) | None => job.target = None,
    }
    out.push(Out::Hold(Actions::REST));
    out.push(Out::Job(with_mode(job.at(Phase::Await, f.tick), SETTING_DOWN)));
    out.push(Out::Request(Request::SetDown));
    out.push(Out::Block(Blocked::NoStoreRoom));
}

/// `Travel` to the dig cell's standing face; arrived, `Work`.
fn travel(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let Some(Target::Site(c)) = job.target else { return decide(f, me, body, job, out) };
    if !diggable(f, c) || !listed(f, &job, c) {
        return decide(f, me, body, job, out);
    }
    let Some(s) = stand_for(f, body, c, Stand::Dig, &|_| false) else {
        return hold_blocked(f, &job, Blocked::OutOfReach, out);
    };
    let goal = stand_goal(s, f.voxel_m, f.knobs.reach_m);
    // Arrived on the way, too: within reach of the cell and not on it (what `work` asks).
    match crate::jobs::arrive(f, body, &goal, ARRIVE_VOXELS * f.voxel_m, Spot::Dig(c)) {
        Travel::Arrived => {
            out.push(Out::Hold(Actions::REST));
            let mut next = job.at(Phase::Work, f.tick);
            next.progress = 0.0;
            next.blocked = None;
            out.push(Out::Job(next));
        }
        Travel::Go(a) => out.push(Out::Hold(a)),
        Travel::Blocked(why) => hold_blocked(f, &job, why, out),
    }
}

/// `Work` the dig cell for its time, then ask for the `Dig`.
fn work(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    if job.dest.is_some() {
        return work_dump(f, me, body, out);
    }
    let Some(Target::Site(c)) = job.target else { return decide(f, me, body, job, out) };
    if !diggable(f, c) || !listed(f, &job, c) {
        return decide(f, me, body, job, out);
    }
    if !reaches(f, body, c) || [body.site.x, body.site.y, body.site.z] == c {
        let next = job.at(Phase::Travel, f.tick);
        out.push(Out::Job(next));
        return travel(f, &Seat { job: next, ..me.clone() }, body, out);
    }
    out.push(Out::Hold(Actions::REST));
    let progress = job.progress + 1.0 / f64::from(TICK_HZ);
    if progress + 1e-9 >= dig_seconds(f, material(f, c)) {
        out.push(Out::Job(with_mode(Job { progress: 0.0, ..job.at(Phase::Await, f.tick) }, DIGGING)));
        out.push(Out::Request(Request::Dig { cell: c }));
    } else {
        out.push(Out::Job(Job { progress, ..job }));
    }
}

/// `Deliver` to a store (arrived: `StoreIn`) or a dump cell's standing face (arrived: `Work`
/// for `dump_s`, then a `Dump`).
fn deliver(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    if me.carry.load.is_none() {
        return decide(f, me, body, with_mode(job, DIGGING), out);
    }
    let Some(dest) = job.dest else { return start_delivery(f, me, body, job, out) };
    let (goal, arrive) = match dest {
        Dest::Dump(c) => {
            let free = !material(f, c).is_solid() && !f.state.pending.by_cell.contains_key(&c);
            let Some(s) = free.then(|| stand_for(f, body, c, Stand::Fill, &|_| false)).flatten() else {
                return start_delivery(f, me, body, Job { dest: None, ..job }, out);
            };
            (stand_goal(s, f.voxel_m, f.knobs.reach_m), ARRIVE_VOXELS * f.voxel_m)
        }
        d => match crate::jobs::haul::dest_goal(f, d) {
            Some(g) => (g, f.knobs.reach_m),
            None => return start_delivery(f, me, body, Job { dest: None, ..job }, out),
        },
    };
    let spot = match dest {
        Dest::Dump(c) | Dest::Blueprint { cell: c, .. } => Spot::Fill(c),
        _ => Spot::Point(goal.at),
    };
    match crate::jobs::arrive(f, body, &goal, arrive, spot) {
        Travel::Arrived => {
            out.push(Out::Hold(Actions::REST));
            match dest {
                Dest::Dump(_) => out.push(Out::Job(Job { progress: 0.0, ..job.at(Phase::Work, f.tick) })),
                Dest::Store(store) => {
                    out.push(Out::Job(with_mode(job.at(Phase::Await, f.tick), DELIVERING)));
                    out.push(Out::Request(Request::StoreIn { store }));
                }
                _ => set_down(f, body, job, out),
            }
        }
        Travel::Go(a) => out.push(Out::Hold(a)),
        Travel::Blocked(why) => {
            hold_blocked(f, &job, why, out);
        }
    }
}

/// `Work` at a dump cell for `dump_s`, then ask for the `Dump`.
fn work_dump(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let Some(Dest::Dump(c)) = job.dest else { return start_delivery(f, me, body, job, out) };
    if me.carry.load.is_none() {
        return decide(f, me, body, with_mode(job, DIGGING), out);
    }
    if material(f, c).is_solid() || f.state.pending.by_cell.contains_key(&c) {
        return start_delivery(f, me, body, Job { dest: None, ..job }, out);
    }
    if !reaches(f, body, c) || body_in(f, body, c) {
        let next = job.at(Phase::Deliver, f.tick);
        out.push(Out::Job(next));
        return deliver(f, &Seat { job: next, ..me.clone() }, body, out);
    }
    out.push(Out::Hold(Actions::REST));
    let progress = job.progress + 1.0 / f64::from(TICK_HZ);
    if progress + 1e-9 >= f.knobs.dig.dump_s {
        out.push(Out::Job(with_mode(Job { progress: 0.0, ..job.at(Phase::Await, f.tick) }, DELIVERING)));
        out.push(Out::Request(Request::Dump { cell: c }));
    } else {
        out.push(Out::Job(Job { progress, ..job }));
    }
}

/// `Await` its op's receipt (read once), then the next step.
fn wait(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let Some(op) = job.op else { return decide(f, me, body, with_mode(job, DIGGING), out) };
    let Some(r) = f.state.receipts.0.get(&op) else {
        out.push(Out::Hold(Actions::REST));
        if f.state.ops.0.contains_key(&op) {
            if f.state.pending.by_cell.values().any(|&o| o == op) {
                out.push(Out::Block(Blocked::WaitingToCommit));
            }
        } else {
            out.push(Out::Done);
        }
        return;
    };
    out.push(Out::Consume(op));
    let next = Job { op: None, ..job };
    match (r.outcome, mode(&job)) {
        (_, SETTING_DOWN) => decide(f, me, body, with_mode(with_refusals(next, 0), DIGGING), out),
        (Outcome::Committed(_), _) => decide(f, me, body, with_mode(with_refusals(Job { blocked: None, ..next }, 0), DIGGING), out),
        (Outcome::Rejected(Reject::StaleJob | Reject::ClaimantGone), _) => {
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Done);
        }
        (Outcome::Rejected(why), m) => {
            let n = refusals(&job) + 1;
            let next = with_refusals(Job { blocked: Some(blocked_of(why)), ..next }, n);
            if n >= f.knobs.dig.refusals_max.max(1) {
                if me.carry.load.is_some() {
                    set_down(f, body, next, out);
                } else {
                    out.push(Out::Hold(Actions::REST));
                    out.push(Out::Block(blocked_of(why)));
                    out.push(Out::Done);
                }
                return;
            }
            out.push(Out::Block(blocked_of(why)));
            let next = Job { dest: if m == DELIVERING { None } else { next.dest }, ..next };
            decide(f, me, body, with_mode(next, DIGGING), out);
        }
    }
}

// ------------------------------------------------------------------ the commit

/// **A Dig or Dump op's write** (the flush's check, before the batch): a dig's cell must hold a
/// solid that is not bedrock, a dump's stock must be cells of a solid; the claimant within reach
/// of the cell.
pub(crate) fn shape(cx: &CommitCx<'_>, op: &Op) -> Result<Shape, Reject> {
    let v = cx.world.config().voxel_m;
    let (cell, dig) = match op.request {
        Request::Dig { cell } => (cell, true),
        Request::Dump { cell } => (cell, false),
        _ => return Err(Reject::Unsupported),
    };
    let wc = cx.world.config();
    if cell[1] >= wc.height || cell[2] >= wc.depth || cell[0] >= wc.width {
        return Err(Reject::OutOfRange);
    }
    if !cx.in_reach(op.colonist, cell_point(cell, v)) {
        return Err(Reject::OutOfReach);
    }
    if dig {
        let m = cx.world.view().material_at(i64::from(cell[0]), cell[1], cell[2]);
        if !m.is_solid() || m == Material::Bedrock {
            return Err(Reject::MaterialChanged);
        }
        return Ok(Shape { cell, expect: m, to: Material::Air });
    }
    let stock = op.stock.as_ref().and_then(|h| h.stock.cell_count());
    // DIRT-PILE: a pile's heap cell takes soil only, onto solid (`crate::pile`), and is covered.
    let view = cx.world.view();
    if let Some((p, b)) = crate::pile::pile_at(cx.state, &view, cell)
        && b.cell(cell).is_none()
        && p.slot(cell, wc.width, wc.depth, wc.wrap().wrap_z).is_some()
    {
        if !matches!(stock, Some((Material::Soil, n)) if n >= 1) {
            return Err(Reject::WrongStock);
        }
        if cell[1] == 0 || !view.material_at(i64::from(cell[0]), cell[1] - 1, cell[2]).is_solid() {
            return Err(Reject::MaterialChanged);
        }
        return Ok(Shape { cell, expect: Material::Air, to: Material::DirtPile });
    }
    match stock {
        Some((m, n)) if n >= 1 && m.is_solid() => Ok(Shape { cell, expect: Material::Air, to: m }),
        _ => Err(Reject::WrongStock),
    }
}

/// **A Dig's credit side**: a natural cell is the generic removal (a cells stock with its face's
/// parcel, into the hands); a building's built cell returns its embodied stock (booked
/// `cells_unbuilt`), its face's parcel handed back to the plants below. A Dig designation with
/// no cell left to dig is done.
pub(crate) fn commit_dig(cx: &mut CommitCx<'_>, op: &mut Op, w: &Written) -> Amounts {
    let c = w.cell;
    let built = cx.state.buildings.0.iter().position(|b| b.cell(c).is_some_and(|s| s.built && s.material == w.was));
    let amounts = match built {
        Some(k) if !w.now.is_solid() => {
            let v = cx.world.config().voxel_m;
            let b = &mut cx.state.buildings.0[k];
            b.complete = false;
            let sc = b.cell_mut(c).expect("found above");
            sc.built = false;
            sc.wear = 0.0;
            let embodied = sc.stock.take();
            // DIRT-PILE: a pile cell taken leaves its pile (which lists only piled cells).
            if b.kind == crate::buildings::BuildingKind::DirtPile {
                b.cells.retain(|x| x.cell != c);
                b.complete = true;
            }
            cx.state.ledger.cells_unbuilt[w.was as usize] += 1;
            let mut amounts = Amounts { cells: 1, ..Amounts::default() };
            if let Some(held) = embodied {
                amounts.taken = held.stock.taken(cx.flora.config());
                let at = [(f64::from(c[0]) + 0.5) * v, (f64::from(c[1]) + 1.0) * v, (f64::from(c[2]) + 0.5) * v];
                amounts.stock = Some(cx.give_back(op.colonist, held, at).id());
            }
            if let Some(p) = w.parcel.clone() {
                let below = if c[1] > 0 { [c[0], c[1] - 1, c[2]] } else { c };
                crate::commit::hand_back(cx, op, Site { x: below[0], y: below[1], z: below[2] }, p);
            }
            amounts
        }
        _ => crate::commit::credit_cell(cx, op, w),
    };
    let wv = cx.world.view();
    let left = |cells: &[Cell]| cells.iter().any(|&q| {
        let m = wv.material_at(i64::from(q[0]), q[1], q[2]);
        m.is_solid() && m != Material::Bedrock
    });
    let mut dots = None;
    for d in cx.state.designations.list.iter_mut() {
        if let DesignationKind::Dig { cells } = &d.kind
            && d.status != Status::Done
            && cells.contains(&c)
        {
            dots = Some(d.priority);
            if !left(cells) {
                d.status = Status::Done;
            }
        }
    }
    open_cistern_build(cx, c, dots);
    amounts
}

/// **CISTERN-3: a cistern's pit dug, its Build orders open** (`blueprints::place` opened only its
/// Dig orders): when dug cell `c` was the last solid cell of an unfinished cistern's inside and
/// it has no Build order yet, `dig.crews` of them at the dig's `dots`, so its liner goes onto the
/// dug faces, then its kerb and lid.
fn open_cistern_build(cx: &mut CommitCx<'_>, c: Cell, dots: Option<u8>) {
    let k = *cx.knobs();
    let view = cx.world.view();
    let ready: Vec<u64> = cx
        .state
        .buildings
        .0
        .iter()
        .filter(|b| b.kind == crate::buildings::BuildingKind::Cistern && !b.complete)
        .filter(|b| crate::blueprints::cistern_inside(&k, b.origin, view.config).contains(&c) && crate::blueprints::cistern_dug(&k, b, &view))
        .map(|b| b.id)
        .collect();
    for id in ready {
        let open = cx.state.designations.list.iter().any(|d| matches!(d.kind, DesignationKind::Build { blueprint } if blueprint == id) && d.status != Status::Done);
        if !open {
            let dots = dots.unwrap_or_else(|| k.orders.normal_dots());
            crate::blueprints::open_build(cx.state, id, k.dig.crews.max(1), dots, cx.tick);
        }
    }
}

/// **A Dump's credit side**: the generic fill (one cell of the carried stock, its parcels back to
/// the plants on the new top face; the rest back to the hands). A Dump designation with every
/// cell filled is done.
///
/// **DIRT-PILE: a pile cell** ([`commit_pile`]) instead keeps its cell of spoil, and the
/// `covered` face's life, as its embodied stock.
pub(crate) fn commit_dump(cx: &mut CommitCx<'_>, op: &mut Op, w: &Written, covered: Option<DugParcel>) -> Amounts {
    if w.now == Material::DirtPile {
        return commit_pile(cx, op, w, covered);
    }
    let amounts = crate::commit::credit_cell(cx, op, w);
    let c = w.cell;
    let wv = cx.world.view();
    for d in cx.state.designations.list.iter_mut() {
        if let DesignationKind::Dump { cells } = &d.kind
            && d.status != Status::Done
            && cells.contains(&c)
            && cells.iter().all(|q| wv.material_at(i64::from(q[0]), q[1], q[2]).is_solid())
        {
            d.status = Status::Done;
        }
    }
    amounts
}

/// **A pile cell's credit side** (DIRT-PILE, `crate::pile`): one cell of the carried spoil (with
/// its parcels, and the `covered` face's life, dormant under the cover) becomes the cell's
/// embodied stock in its pile's building, booked `cells_built`; the rest back to the hands.
pub(crate) fn commit_pile(cx: &mut CommitCx<'_>, op: &mut Op, w: &Written, covered: Option<DugParcel>) -> Amounts {
    let c = w.cell;
    let mut amounts = Amounts { cells: -1, ..Amounts::default() };
    cx.state.ledger.cells_built[Material::DirtPile as usize] += 1;
    let held = op.stock.as_mut().expect("checked: a pile cell has its spoil");
    let mut one = held.stock.split(1.0).expect("checked: a cell of it");
    if held.stock.is_empty() {
        op.stock = None;
    }
    if let (Some(p), Stock::Cells { parcels, .. }) = (covered, &mut one)
        && p != DugParcel::default()
    {
        parcels.push(p);
    }
    amounts.taken = one.taken(cx.flora.config());
    let id = cx.state.ids.take();
    amounts.stock = Some(id);
    let view = cx.world.view();
    let building = crate::pile::pile_at(cx.state, &view, c).map(|(p, _)| p.building).expect("checked: the cell is a pile's");
    let b = cx.state.buildings.get_mut(building).expect("a pile's building");
    let k = b.cells.binary_search_by_key(&c, |x| x.cell).unwrap_or_else(|k| k);
    b.cells.insert(k, crate::pile::piled_cell(c, Held { id, stock: one }));
    b.complete = true;
    amounts
}

/// The plants' parcel for a bio stock: fruit and meals as litter, wood as dead wood, meat as
/// carrion.
fn parcel_of(stock: &Stock) -> Option<DugParcel> {
    let add = |a: &mut Taken, b: Taken| {
        a.organic += b.organic;
        a.mineral += b.mineral;
        a.energy += b.energy;
    };
    let mut p = DugParcel::default();
    match stock {
        Stock::Bio { food: BioFood::Wood, amount } => p.dead_wood = *amount,
        Stock::Bio { food: BioFood::Meat, amount } => p.carrion = *amount,
        Stock::Bio { food: BioFood::Fruit, amount } => p.litter = *amount,
        Stock::Meal { parts, .. } => parts.iter().for_each(|l| add(&mut p.litter, l.amount)),
        _ => return None,
    }
    Some(p)
}

/// **The `Return` op** (not a terrain op: the tick's own Commit): the carry handed back to the
/// plants at `site`, within reach of its top. A cells stock's parcels go (its cells stay, back
/// to the hands); a bio stock goes whole as litter, dead wood or carrion. Refused by the plants:
/// `Refused`, the stock back with its owner.
pub(crate) fn commit_return(cx: &mut CommitCx<'_>, op: &mut Op) -> Outcome {
    let Request::Return { site } = op.request else { return Outcome::Rejected(Reject::Unsupported) };
    let v = cx.world.config().voxel_m;
    let top = [(f64::from(site.x) + 0.5) * v, (f64::from(site.y) + 1.0) * v, (f64::from(site.z) + 0.5) * v];
    if !cx.in_reach(op.colonist, top) {
        return Outcome::Rejected(Reject::OutOfReach);
    }
    let Some(held) = op.stock.as_mut() else { return Outcome::Rejected(Reject::WrongStock) };
    let parcels: Vec<DugParcel> = match &mut held.stock {
        Stock::Cells { parcels, .. } if !parcels.is_empty() => std::mem::take(parcels),
        s => match parcel_of(s) {
            Some(p) => vec![p],
            None => return Outcome::Rejected(Reject::WrongStock),
        },
    };
    let whole_bio = !matches!(held.stock, Stock::Cells { .. });
    let mut taken = Taken::default();
    let mut refused: Vec<DugParcel> = Vec::new();
    for p in parcels {
        let t = p.total(cx.flora.config());
        match cx.flora.return_from_colony(site, p) {
            Ok(()) => {
                cx.state.ledger.to_flora(t);
                taken.organic += t.organic;
                taken.mineral += t.mineral;
                taken.energy += t.energy;
            }
            Err(p) => refused.push(p),
        }
    }
    let held = op.stock.as_mut().expect("checked");
    if whole_bio {
        if refused.is_empty() {
            op.stock = None;
        } else {
            return Outcome::Rejected(Reject::Refused);
        }
    } else if let Stock::Cells { parcels, count, .. } = &mut held.stock {
        parcels.extend(refused);
        if *count == 0 && parcels.is_empty() {
            op.stock = None;
        }
    }
    if taken == Taken::default() {
        return Outcome::Rejected(Reject::Refused);
    }
    Outcome::Committed(Amounts { taken, ..Amounts::default() })
}

// ------------------------------------------------------------------ dev ops

/// A designation of `kind` for the placeholder colony, open from now (a dev placement: no
/// drone), normal dots. Its id.
fn designate(fauna: &mut Fauna, kind: DesignationKind) -> Result<u64, String> {
    crate::offer(fauna, kind, None, true)
}

/// **Dev op: designate `cells` to dig** (x wrapped by the caller). One colonist works it at a
/// time; split a big dig into several to put several to it. Its id. Between ticks only.
pub fn designate_dig(fauna: &mut Fauna, cells: Vec<Cell>) -> Result<u64, String> {
    if cells.is_empty() {
        return Err("a dig of no cells".into());
    }
    designate(fauna, DesignationKind::Dig { cells })
}

/// **Dev op: designate `cells` as a dump** (filled with spoil, bottom up, by whoever carries
/// some). Its id. Between ticks only.
pub fn designate_dump(fauna: &mut Fauna, cells: Vec<Cell>) -> Result<u64, String> {
    if cells.is_empty() {
        return Err("a dump of no cells".into());
    }
    designate(fauna, DesignationKind::Dump { cells })
}

/// **Dev op: a job-less terrain or stock op** (`Dig`, `Dump`, `Build`, `Return`; tests, the cost
/// readout and the quick): `request` from no colonist at `at` (metres), moving `stock` into the
/// op when the request takes a carry. Its op id (a `CellBusy` is refused at once, in its
/// receipt, the stock laid loose at `at`). Between ticks only.
pub fn request_op(fauna: &mut Fauna, request: Request, stock: Option<Held>, at: [f64; 3]) -> Result<crate::ops::OpId, String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let tick = fauna.tick();
    let width = crate::geometry(fauna)?.width;
    let world = fauna.ecs_mut();
    Ok(world.resource_scope(|world, mut requests: bevy_ecs::world::Mut<'_, crate::ops::ColonyRequests>| {
        let mut state = world.resource_mut::<ColonyState>();
        let mut carry = crate::Carry { load: stock, spear: None };
        let id = crate::request(&mut state, &mut requests, &mut carry, None, request, width, at, tick);
        if let Some(back) = carry.load.take() {
            state.put_loose(back, at);
        }
        id
    }))
}
