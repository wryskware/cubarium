//! **Build** (J-DIG-BUILD; colony P1 §2.6): a colonist works one of a blueprint's Build
//! designations (`crate::blueprints` makes `dig.crews` of them, so that many build it at once):
//! it supplies the blueprint's cells and builds them, one cell an op, until every cell is built.
//!
//! **Its machine:**
//! 1. **Choose a cell** ([`next_cell`]): of the blueprint's unbuilt cells with no op pending, in
//!    build order (`blueprints::build_order`: walls course by course, the roof, the door last,
//!    and no door cell while any other is unbuilt), those with a solid cell under or beside
//!    them, still air, and with a standing face clear of them (a door cell's outside the
//!    shelter's footprint); crew `k` of `n` takes the `k`-th such cell (mod their count), so
//!    the crews spread. None: it waits (`WaitingToCommit` while ops are pending).
//! 2. **Supply** (the blueprint holds each cell's supplied stock until it is built, §2.6.4): with
//!    the cell short, it fetches the cost's lot from the nearest store that holds it
//!    (`StoreOut`, at most a load — `load_cells`, `load_wood` — and at most what the
//!    blueprint still lacks), carries it to the cell's standing face and supplies it
//!    (`Supply`: the whole load into that cell; what a cell holds beyond its cost moves on to
//!    the next cell when it is built). Hands holding another kind set it down first; no store
//!    holding the lot: `MissingMaterials`, and after `blocked_after_s` it lets the designation
//!    go.
//! 3. **Build**: at the standing face, its work ([`work_s`]: a wall cell its material's
//!    `work_s_per_unit` × its cost, any other cell `build_s`), then a **`Build`** op and **`Await`**.
//!    The flush checks it like every terrain op (air, no standing water — `Flooded`, no body
//!    in the cell — `Occupied`) and writes the material; the cell's cost becomes its embodied
//!    stock (booked `cells_built`); with every cell built the building is complete and its
//!    designations done.
//!
//! **Parts first** (CRAFT-SIM, `crate::buildings::SitePart`): a building with parts (a cistern's
//! liner film, a grill's grate of scrap metal, the ship's goods) builds no cell until every part
//! is at its site. Until then each cell lacks the first short part ([`lacks`]): the crew fetches
//! it from a store like any cost and supplies it at the cell it would build (the `Supply` commit
//! hands it to the part), and with none stored the site waits (`MissingMaterials`).
//!
//! A refused op counts against the job; after `refusals_max` in a row it lets the designation
//! go. Cancelling a blueprint (`blueprints::cancel`) sets its supplied stock down loose.
//!
//! **Soil from a pile** (DIRT-PILE, `crate::pile`): a cell short of soil (a plan soil fill, an
//! earth wall) takes it from a pile first — a walk to the pile's top cell, `pile.take_s` of work
//! there and a `Dig` op on it, the cell's embodied spoil landing in the hands — then from a store
//! holding soil, then waits for spoil from the digs (`MissingMaterials`).
//!
//! **A worn earth cell** (WALL-MATERIALS, `crate::wear`): water wore it back to soil, which
//! still fills the cell. Its rebuild rams that soil again: the cell is open to build while the
//! world shows soil there ([`in_place`]), it needs its cost less that one cell, and its Build op
//! expects soil, whose cell becomes part of the rebuilt cell's embodied spoil.

use cubarium_voxel::{Material, VoxelView};
use cubarium_voxel_fauna::settlement::WallMaterial;
use cubarium_voxel_fauna::{Actions, Animal, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::Site;

use crate::assign::Target;
use crate::boundary::{Frozen, Out, Seat};
use crate::buildings::{Building, SiteCell};
use crate::commit::{CommitCx, Shape, Written};
use crate::designate::{Blocked, DesignationKind, Status};
use crate::jobs::dig::{blocked_of, body_in, cell_point, reaches, stand_for, stand_goal, Stand};
use crate::jobs::{arrive, Dest, Job, Phase, Spot, ARRIVE_VOXELS};
use crate::ops::{Amounts, Op, Outcome, Reject, Request};
use crate::route::{Goal, Travel};
use crate::stock::{Cell, Held, LotKey};

/// Whether this job plans and commits.
pub const READY: bool = true;

/// What the job waits on ([`Job::count`]'s low byte; the high bits count refusals in a row).
const BUILDING: u32 = 0;
const FETCHING: u32 = 1;
const SUPPLYING: u32 = 2;
const SETTING_DOWN: u32 = 3;
/// DIRT-PILE: walking to a pile's top cell and taking it.
const TAKING: u32 = 4;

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

/// The blueprint a Build designation builds.
fn blueprint_of(f: &Frozen<'_>, job: &Job) -> Option<u64> {
    match f.state.designations.get(job.designation?)?.kind {
        DesignationKind::Build { blueprint } => Some(blueprint),
        _ => None,
    }
}

/// This designation's crew number among its blueprint's Build designations, and their count.
fn crew(f: &Frozen<'_>, job: &Job, blueprint: u64) -> (usize, usize) {
    let mine = job.designation.unwrap_or(0);
    let ids: Vec<u64> = f
        .state
        .designations
        .list
        .iter()
        .filter(|d| matches!(d.kind, DesignationKind::Build { blueprint: b } if b == blueprint))
        .map(|d| d.id)
        .collect();
    (ids.iter().position(|&d| d == mine).unwrap_or(0), ids.len().max(1))
}

/// Whether face `s` lies within building `b`'s footprint (its cells' columns' box, from its
/// origin, x wrapped, z too on a torus): where a door's builder must not stand.
fn inside(b: &Building, wrap: cubarium_voxel::Wrap, s: Site) -> bool {
    let dx = |x: u32| (i64::from(x) - i64::from(b.origin[0])).rem_euclid(i64::from(wrap.width));
    if wrap.wrap_z {
        // On a torus z is an offset from the origin's row too, as x is.
        let dz = |z: u32| (i64::from(z) - i64::from(b.origin[2])).rem_euclid(i64::from(wrap.depth));
        let (mut x1, mut z1) = (0i64, 0i64);
        for c in &b.cells {
            x1 = x1.max(dx(c.cell[0]));
            z1 = z1.max(dz(c.cell[2]));
        }
        return dx(s.x) <= x1 && dz(s.z) <= z1;
    }
    let (mut x1, mut z0, mut z1) = (0i64, u32::MAX, 0u32);
    for c in &b.cells {
        x1 = x1.max(dx(c.cell[0]));
        z0 = z0.min(c.cell[2]);
        z1 = z1.max(c.cell[2]);
    }
    let sx = dx(s.x);
    sx <= x1 && s.z >= z0 && s.z <= z1
}

/// **Whether a body of radius `r` and height `h` standing at `(x, y0, z)` (metres) is in the
/// way of building `b`**: in one of its unbuilt cells that a body blocks (a wall or roof cell;
/// a door cell lets a colonist through), by the flush's occupancy rule (DIG-SHELTER), or in a
/// rising cistern's pit (CISTERN-5, [`pit`]: so nobody stands to build there, and an idle body
/// in it steps out).
pub(crate) fn in_the_way(f: &Frozen<'_>, b: &Building, (x, y0, z): (f64, f64, f64), r: f64, h: f64) -> bool {
    let (v, w) = (f.voxel_m, i64::from(f.world.config.width));
    let wrap = f.world.config.wrap();
    let cells = |lo: f64, hi: f64| ((lo / v).floor() as i64 - 1)..=((hi / v).floor() as i64 + 1);
    let ys = (y0 / v).floor().max(0.0) as u32..=((y0 + h) / v).ceil().max(0.0) as u32;
    for cx in cells(x - r, x + r) {
        // z wraps on a torus; rows past a ring's walls hold nothing.
        for cz in cells(z - r, z + r).filter_map(|cz| wrap.z(cz)) {
            for y in ys.clone() {
                let cell = [cx.rem_euclid(w) as u32, y, cz];
                if b.cell(cell).is_some_and(|c| !c.built && c.material != Material::Door)
                    && crate::jobs::dig::overlaps(cell, v, f.wrap, (x, y0, z), r, h)
                {
                    return true;
                }
            }
        }
    }
    pit(f.knobs, f.world.config, b).into_iter().any(|c| crate::jobs::dig::overlaps(c, v, f.wrap, (x, y0, z), r, h))
}

/// Its body's disc radius and height, metres.
fn dims(f: &Frozen<'_>, body: &Animal) -> Option<(f64, f64)> {
    let b = f.config.founder(body.founder?).body_at(body.body);
    Some((b.footprint_radius(), b.height_m))
}

/// **CISTERN-5: a cistern's pit while it is made** (CISTERN-3: the pit under its floor face):
/// its inside's cells, from when it is placed until it is finished; none for any other building
/// or a finished cistern. Nobody stands in it to dig, line or cover it (every standing face is
/// outside its footprint: `dig::stand_for`), so nobody is ever trapped in it or walled in: a body
/// in it is in the way ([`in_the_way`]: nobody stands there to build, an idle body in it steps
/// out, `step_off`), holds its Build ops ([`walls_in`]) as a body in the cell does, and holds the
/// Dig ops that would deepen it under that body ([`digs_under`]).
pub(crate) fn pit(k: &SettlementConfig, wc: &cubarium_voxel::Config, b: &Building) -> Vec<Cell> {
    if b.kind != crate::buildings::BuildingKind::Cistern || b.complete {
        return Vec::new();
    }
    crate::blueprints::cistern_inside(k, b.origin, wc)
}

/// **CISTERN-3: whether a body stands in an unfinished cistern's pit** whose inside holds `cell`:
/// a Dig op there waits on it, then is refused, as a Build op on a body in its cell is (the pit
/// is never deepened under anyone).
pub(crate) fn digs_under(cx: &CommitCx<'_>, op: &Op) -> bool {
    let Request::Dig { cell } = op.request else { return false };
    let wc = cx.world.config();
    let k = cx.knobs();
    cx.state.buildings.0.iter().filter(|b| b.kind == crate::buildings::BuildingKind::Cistern && !b.complete).any(|b| {
        let inside = pit(k, wc, b);
        inside.contains(&cell) && inside.iter().any(|&c| cx.bodies.occupied(c, wc.voxel_m, wc.wrap_m(), Material::Rock))
    })
}

/// CISTERN-5: whether Build op `op`, turning its cell to `to`, raises a cistern's wall while a
/// body stands in its pit ([`pit`]): the flush waits on it, then refuses it, as on a body in
/// the cell (`Occupied`).
pub(crate) fn walls_in(cx: &CommitCx<'_>, op: &Op, to: Material) -> bool {
    let Request::Build { blueprint, .. } = op.request else { return false };
    let Some(b) = cx.state.buildings.get(blueprint) else { return false };
    let wc = cx.world.config();
    pit(cx.knobs(), wc, b).into_iter().any(|c| cx.bodies.occupied(c, wc.voxel_m, wc.wrap_m(), to))
}

/// Whether `body`, as it stands, is in the way of building `b` ([`in_the_way`]).
fn blocking(f: &Frozen<'_>, body: &Animal, b: &Building) -> bool {
    dims(f, body).is_some_and(|(r, h)| in_the_way(f, b, (body.pose.x, body.pose.y_m, body.pose.z), r, h))
}

/// Whether `body`, as it stands, is in the way of any unfinished building (a body in one
/// building's wall line holds that building's flush, whoever's crew it is).
pub(crate) fn blocking_any(f: &Frozen<'_>, body: &Animal) -> bool {
    f.state.buildings.0.iter().filter(|b| !b.complete).any(|b| blocking(f, body, b))
}

/// A body standing on face `s`: its top centre, metres.
fn on_face(s: Site, v: f64) -> (f64, f64, f64) {
    ((f64::from(s.x) + 0.5) * v, (f64::from(s.y) + 1.0) * v, (f64::from(s.z) + 0.5) * v)
}

/// A blueprint cell's standing face: a fill's (clear of it), never on one of the building's own
/// cells (a wall's top is no place to build from), a door's outside the footprint, and clear of
/// every unfinished building's unbuilt wall and roof cells by an arrival's slack (DIG-SHELTER: a builder standing in
/// the next cell of the course deferred that cell's op, two crews each in the other's cell
/// were refused until both let go, and the one left idle there blocked the course).
/// CISTERN-3: a cistern is lined, kerbed and covered from outside its footprint (`stand_for`
/// never stands a body in one), and nobody is in its pit meanwhile (CISTERN-5, [`pit`]).
fn stand(f: &Frozen<'_>, body: &Animal, b: &Building, c: &SiteCell) -> Option<Site> {
    use crate::buildings::BuildingKind;
    let wrap = f.world.config.wrap();
    let door = c.material == Material::Door;
    let (r, h) = dims(f, body)?;
    let slack = ARRIVE_VOXELS * f.voxel_m;
    let ground = |x: &SiteCell| match b.kind {
        // PLAN-LAYER: a plan building's built cell is ground, a face to build the next course from.
        BuildingKind::Plan => x.built,
        _ => false,
    };
    stand_for(f, body, c.cell, Stand::Fill, &|s| {
        b.cell([s.x, s.y, s.z]).is_some_and(|x| !ground(x))
            || (door && inside(b, wrap, s))
            || f.state.buildings.0.iter().filter(|o| !o.complete).any(|o| in_the_way(f, o, on_face(s, f.voxel_m), r + slack, h))
    })
}

/// **Where an idle colonist in the way of a blueprint steps to** (DIG-SHELTER): when `body`
/// stands in an unbuilt wall or roof cell of an unfinished building, or in a rising cistern's
/// pit (CISTERN-5, [`pit`]), the nearest face by
/// walking steps (`field`: steps from its own node) that is its column's top (a walk's goal),
/// on none of a building's cells, and clear of every unfinished building's unbuilt cells by an
/// arrival's slack. `None` when it is in no one's way (or no such face is in its field).
pub(crate) fn step_off(f: &Frozen<'_>, body: &Animal, graph: &cubarium_voxel_fauna::RouteGraph, field: &rustc_hash::FxHashMap<usize, u32>) -> Option<(u32, u32)> {
    let open = || f.state.buildings.0.iter().filter(|b| !b.complete);
    if !open().any(|b| blocking(f, body, b)) {
        return None;
    }
    let (r, h) = dims(f, body)?;
    let (v, slack) = (f.voxel_m, ARRIVE_VOXELS * f.voxel_m);
    field
        .iter()
        .filter_map(|(&i, &steps)| {
            let s = graph.faces[i];
            let top = f.world.surface_y(i64::from(s.x), s.z) == Some(s.y);
            let clear = || {
                f.state.buildings.0.iter().all(|b| b.cell([s.x, s.y, s.z]).is_none()) && open().all(|b| !in_the_way(f, b, on_face(s, v), r + slack, h))
            };
            (top && clear()).then(|| (steps, graph.node_key(i), (s.x, s.z)))
        })
        .min()
        .map(|(_, _, xz)| xz)
}

/// **The cell this crew builds next** and its standing face (module note).
pub(crate) fn next_cell(f: &Frozen<'_>, me: u64, held: Option<LotKey>, body: &Animal, job: &Job, b: &Building) -> Option<(Cell, Site)> {
    let (k, _) = crew(f, job, b.id);
    let open = |c: &&SiteCell| {
        !c.built
            && f.state.claims.holder(Target::Site(c.cell)).is_none_or(|by| by == me)
            && !f.state.pending.by_cell.contains_key(&c.cell)
            && (!f.world.material_at(i64::from(c.cell[0]), c.cell[1], c.cell[2]).is_solid() || in_place(&f.world, c))
            && crate::blueprints::supported(&f.world, c.cell)
    };
    let walls_left = b.cells.iter().any(|c| !c.built && c.material != Material::Door);
    let mut cells: Vec<&SiteCell> = b.cells.iter().filter(open).filter(|c| !walls_left || c.material != Material::Door).collect();
    cells.sort_by_key(|c| crate::blueprints::build_order(c));
    // The lowest open course first: crews spread over its cells, never ahead of it.
    let low = cells.first().map(|c| c.cell[1]);
    cells.retain(|c| Some(c.cell[1]) == low);
    // The cell it holds, while it is still to build (claims go only when the job ends).
    if let Some(&c) = cells.iter().find(|c| f.state.claims.holder(Target::Site(c.cell)) == Some(me))
        && let Some(s) = stand(f, body, b, c)
    {
        return Some((c.cell, s));
    }
    // Supplied cells first (a surplus waits in them for the next), then the short ones whose
    // lot it holds or a store holds (PLAN-LAYER: a plan piece mixes costs; a soil fill waiting
    // for spoil never stops a stone one), then the rest (`MissingMaterials`).
    let (ready, short_ones): (Vec<&SiteCell>, Vec<&SiteCell>) = cells.into_iter().partition(|c| lacks(&f.world, b, c).is_none());
    let fetchable = |c: &&SiteCell| {
        lacks(&f.world, b, c).is_some_and(|(key, _)| held == Some(key) || fetchable_lot(f, body, key))
    };
    let (can, cannot): (Vec<&SiteCell>, Vec<&SiteCell>) = short_ones.into_iter().partition(fetchable);
    let pick = |list: &[&SiteCell]| {
        let n = list.len();
        (0..n).map(|i| list[(k + i) % n]).find_map(|c| stand(f, body, b, c).map(|s| (c.cell, s)))
    };
    pick(&ready).or_else(|| pick(&can)).or_else(|| pick(&cannot))
}

/// **PLAN-LAYER: why a plan building's Build order is not worth taking now** (`None`: it is): a
/// plan piece's fills are worked only while one of them is open (unbuilt, no op pending, air or
/// its own soil in place, a solid cell under or beside it) and either supplied or short of a lot
/// the colonist holds or a store holds — else `MissingMaterials` (a soil fill waits for the
/// plan's spoil, dumped into it) or, with none open, `OutOfReach` (the build job's own reason).
/// A blueprint's order is never gated: its builder shows its own reason.
pub(crate) fn plan_gate(f: &Frozen<'_>, held: Option<LotKey>, body: &Animal, b: &Building) -> Option<Blocked> {
    if b.kind != crate::buildings::BuildingKind::Plan {
        return None;
    }
    let mut open = false;
    for c in b.cells.iter().filter(|c| !c.built && !f.state.pending.by_cell.contains_key(&c.cell)) {
        if !open_in(&f.world, c) || !crate::blueprints::supported(&f.world, c.cell) {
            continue;
        }
        open = true;
        match short(&f.world, c) {
            None => return None,
            Some((key, _)) if held == Some(key) || fetchable_lot(f, body, key) => return None,
            Some(_) => {}
        }
    }
    Some(if open { Blocked::MissingMaterials } else { Blocked::OutOfReach })
}

/// **Whether `c` is built over what fills its place now** in `view`: a worn cell whose own stock
/// still fills it (module note: a worn earth cell's soil; a dressed-stone cell's rock, were stone
/// ever to wear), whose rebuild works that cell again, so it needs one cell less; or (CISTERN-3)
/// a liner cell over natural ground (`blueprints`: the film laid on the pit's dug face). Either
/// way its Build op expects that material, and the built cell embodies it ([`commit_build`]).
pub(crate) fn in_place(view: &VoxelView<'_>, c: &SiteCell) -> bool {
    let here = view.material_at(i64::from(c.cell[0]), c.cell[1], c.cell[2]);
    if c.built || !here.is_solid() {
        return false;
    }
    let worn = c.worn && c.need.is_some_and(|(k, _)| k == LotKey::Cells(here as u8));
    worn || laid_over(c.material, here)
}

/// CISTERN-3: whether a cell of `material` is laid over a cell of `here` in place: a liner over
/// natural ground (not bedrock, not a built cell).
fn laid_over(material: Material, here: Material) -> bool {
    material == Material::Liner && here.is_solid() && here != Material::Bedrock && !here.is_built()
}

/// Whether cell `c`'s place is open to build in `view`: air, or a worn earth cell's own soil.
fn open_in(view: &VoxelView<'_>, c: &SiteCell) -> bool {
    !view.material_at(i64::from(c.cell[0]), c.cell[1], c.cell[2]).is_solid() || in_place(view, c)
}

/// **The work seconds to build cell `c`** (WALL-MATERIALS): a wall cell's material's
/// `work_s_per_unit` × its cost (the full cost: a worn cell's soil is rammed again too), any
/// other cell (a door) `dig.build_s`.
pub fn work_s(knobs: &SettlementConfig, c: &SiteCell) -> f64 {
    match WallMaterial::of(c.material) {
        Some(w) => knobs.dig.walls.of(w).work_s_per_unit.max(0.0) * c.need.map_or(0.0, |(_, q)| q.max(0.0)),
        None => knobs.dig.build_s,
    }
}

/// **What cell `c` of `b` lacks before it is built** (module note, parts first): `b`'s first
/// short part, else the cell's own cost still short ([`short`]).
pub(crate) fn lacks(view: &VoxelView<'_>, b: &Building, c: &SiteCell) -> Option<(LotKey, f64)> {
    b.part_short().or_else(|| short(view, c))
}

/// What a cell still lacks of its cost, in the cost's unit (none: supplied), in `view`'s world.
fn short(view: &VoxelView<'_>, c: &SiteCell) -> Option<(LotKey, f64)> {
    let (key, qty) = c.need_now(in_place(view, c))?;
    let have = c.stock.as_ref().filter(|h| h.stock.key() == key).map_or(0.0, |h| h.stock.qty());
    (have + 1e-12 < qty).then_some((key, qty - have))
}

/// **Whether lot `key` can be fetched now** (DIRT-PILE): a pile holds a cell to take, for soil,
/// or a store holds the lot.
fn fetchable_lot(f: &Frozen<'_>, body: &Animal, key: LotKey) -> bool {
    (key == SOIL && crate::pile::stocked(f.state, &f.world)) || store_with(f, body, key).is_some()
}

/// Soil's lot.
const SOIL: LotKey = LotKey::Cells(Material::Soil as u8);

/// The nearest store holding lot `key` (ties by id).
fn store_with(f: &Frozen<'_>, body: &Animal, key: LotKey) -> Option<u64> {
    f.state
        .stores
        .0
        .iter()
        .filter(|s| s.lot(key).is_some_and(|h| h.stock.qty() > 0.0))
        .map(|s| {
            let (dx, dz) = crate::route::wrapped(body.pose.x, body.pose.z, s.at[0], s.at[2], f.wrap);
            (dx.hypot(dz), s.id)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, id)| id)
}

/// Where its travel goes this tick: a store it fetches from, or the standing face of the cell
/// it supplies or builds.
pub(crate) fn goal(f: &Frozen<'_>, me: &Seat) -> Option<Goal> {
    let (v, reach) = (f.voxel_m, f.knobs.reach_m);
    let b = f.state.buildings.get(blueprint_of(f, &me.job)?)?;
    match (me.job.phase, me.job.dest, me.job.target) {
        (Phase::Travel, Some(d @ Dest::Store(_)), _) => crate::jobs::haul::dest_goal(f, d),
        (Phase::Travel, Some(Dest::Pile(c)), _) => stand_for(f, &me.body, c, Stand::Dig, &|_| false).map(|s| stand_goal(s, v, reach)),
        (Phase::Travel | Phase::Deliver, _, Some(Target::Site(c))) => {
            let sc = b.cell(c)?;
            stand(f, &me.body, b, sc).map(|s| stand_goal(s, v, reach))
        }
        _ => None,
    }
}

/// What it does this tick (module note).
pub(crate) fn plan(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    match me.job.phase {
        Phase::Travel | Phase::Deliver if me.job.target.is_some() || me.job.dest.is_some() => travel(f, me, body, out),
        Phase::Work => work(f, me, body, out),
        Phase::Await => wait(f, me, body, out),
        _ => decide(f, me, body, me.job, out),
    }
}

fn stale(f: &Frozen<'_>, job: &Job) -> bool {
    f.tick.saturating_sub(job.since) > SettlementConfig::ticks(f.knobs.blocked_after_s, TICK_HZ)
}

fn hold_blocked(f: &Frozen<'_>, job: &Job, why: Blocked, out: &mut Vec<Out>) {
    out.push(Out::Hold(Actions::REST));
    out.push(Out::Block(why));
    if stale(f, job) {
        out.push(Out::Done);
    }
}

fn set_down(f: &Frozen<'_>, job: Job, out: &mut Vec<Out>) {
    out.push(Out::Hold(Actions::REST));
    out.push(Out::Job(with_mode(job.at(Phase::Await, f.tick), SETTING_DOWN)));
    out.push(Out::Request(Request::SetDown));
}

/// **The next step** (module note): build a supplied cell, supply a short one from the hands,
/// fetch its lot from a store, or finish.
fn decide(f: &Frozen<'_>, me: &Seat, body: &Animal, job: Job, out: &mut Vec<Out>) {
    let Some(b) = blueprint_of(f, &job).and_then(|id| f.state.buildings.get(id)) else {
        out.push(Out::Hold(Actions::REST));
        out.push(Out::Done);
        return;
    };
    if b.complete || b.cells.iter().all(|c| c.built) {
        out.push(Out::Hold(Actions::REST));
        out.push(Out::Done);
        return;
    }
    let Some((cell, _)) = next_cell(f, me.id, me.carry.load.as_ref().map(|h| h.stock.key()), body, &job, b) else {
        if b.cells.iter().any(|c| f.state.pending.by_cell.contains_key(&c.cell)) {
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Block(Blocked::WaitingToCommit));
        } else {
            hold_blocked(f, &job, Blocked::OutOfReach, out);
        }
        return;
    };
    let sc = b.cell(cell).expect("chosen from it");
    let carry = me.carry.load.as_ref();
    let mut next = Job { target: Some(Target::Site(cell)), dest: None, progress: 0.0, op: None, ..job };
    match lacks(&f.world, b, sc) {
        None => {
            if carry.is_some_and(|h| sc.need.is_none_or(|(k, _)| h.stock.key() != k)) {
                return set_down(f, next, out);
            }
            next = with_mode(next.at(Phase::Travel, f.tick), BUILDING);
        }
        Some((key, _)) if carry.is_some_and(|h| h.stock.key() == key) => {
            next = with_mode(next.at(Phase::Deliver, f.tick), SUPPLYING);
            next.dest = Some(Dest::Blueprint { building: b.id, cell });
        }
        Some(_) if carry.is_some() => return set_down(f, next, out),
        // DIRT-PILE: soil from a pile first (module note).
        Some((key, _)) if key == SOIL && let Some((top, _)) = crate::pile::take_cell(f, body) => {
            next = with_mode(next.at(Phase::Travel, f.tick), TAKING);
            next.dest = Some(Dest::Pile(top));
        }
        Some((key, _)) => {
            let Some(store) = store_with(f, body, key) else {
                return hold_blocked(f, &job, Blocked::MissingMaterials, out);
            };
            next = with_mode(next.at(Phase::Travel, f.tick), FETCHING);
            next.dest = Some(Dest::Store(store));
        }
    }
    // The cell is this crew's while it works it (another crew skips it).
    if f.state.claims.holder(Target::Site(cell)) != Some(me.id) {
        out.push(Out::Claim(Target::Site(cell)));
    }
    out.push(Out::Job(next));
    travel(f, &Seat { job: next, ..me.clone() }, body, out);
}

/// How much of `key` to fetch: a load, at most what the blueprint's unbuilt cells still lack.
fn fetch_want(f: &Frozen<'_>, b: &Building, key: LotKey) -> f64 {
    // CRAFT-SIM: a part's goods, what it lacks, whole.
    if let Some(p) = b.parts.iter().find(|p| p.need.0 == key) {
        return p.short().map_or(1.0, |(_, q)| q.ceil().max(1.0));
    }
    // What its unbuilt cells cost of the lot, less what they hold of it (a cell's surplus moves
    // on to the next when it is built).
    let need: f64 = b.cells.iter().filter(|c| !c.built).filter_map(|c| c.need_now(in_place(&f.world, c))).filter(|(k, _)| *k == key).map(|(_, q)| q).sum();
    let held: f64 = b.cells.iter().filter(|c| !c.built).filter_map(|c| c.stock.as_ref()).filter(|h| h.stock.key() == key).map(|h| h.stock.qty()).sum();
    let lacking = (need - held).max(0.0);
    let load = match key {
        LotKey::Cells(_) => f64::from(f.knobs.dig.load_cells.max(1)),
        _ => f.knobs.dig.load_wood,
    };
    let want = lacking.min(load);
    if matches!(key, LotKey::Cells(_)) { want.ceil().max(1.0) } else { want }
}

/// Travel to the store (fetching) or to the cell's standing face (supplying, building).
fn travel(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let Some(b) = blueprint_of(f, &job).and_then(|id| f.state.buildings.get(id)) else { return decide(f, me, body, job, out) };
    let Some(Target::Site(cell)) = job.target else { return decide(f, me, body, job, out) };
    let Some(sc) = b.cell(cell).filter(|c| !c.built) else { return decide(f, me, body, job, out) };
    if mode(&job) == TAKING {
        return travel_take(f, me, body, sc, out);
    }
    if mode(&job) == FETCHING {
        let Some(dest @ Dest::Store(store)) = job.dest else { return decide(f, me, body, job, out) };
        let Some(goal) = crate::jobs::haul::dest_goal(f, dest) else { return decide(f, me, body, job, out) };
        let Some((key, _)) = lacks(&f.world, b, sc) else { return decide(f, me, body, job, out) };
        return match arrive(f, body, &goal, f.knobs.reach_m, Spot::Point(goal.at)) {
            Travel::Arrived => {
                out.push(Out::Hold(Actions::REST));
                out.push(Out::Job(with_mode(job.at(Phase::Await, f.tick), FETCHING)));
                out.push(Out::Request(Request::StoreOut { store, key, want: fetch_want(f, b, key) }));
            }
            Travel::Go(a) => out.push(Out::Hold(a)),
            Travel::Blocked(why) => hold_blocked(f, &job, why, out),
        };
    }
    if !open_in(&f.world, sc) || f.state.pending.by_cell.contains_key(&cell) {
        return decide(f, me, body, job, out);
    }
    let Some(s) = stand(f, body, b, sc) else { return hold_blocked(f, &job, Blocked::OutOfReach, out) };
    let goal = stand_goal(s, f.voxel_m, f.knobs.reach_m);
    // Arrived on the way, too: within reach of the cell, clear of it and out of the way of the
    // building's other unbuilt cells (what `work` asks); else on to the standing face.
    let arrived = if blocking_any(f, body) { f.travel(body, &goal, ARRIVE_VOXELS * f.voxel_m) } else { arrive(f, body, &goal, ARRIVE_VOXELS * f.voxel_m, Spot::Fill(cell)) };
    match arrived {
        Travel::Arrived => {
            out.push(Out::Hold(Actions::REST));
            if mode(&job) == SUPPLYING {
                out.push(Out::Job(with_mode(job.at(Phase::Await, f.tick), SUPPLYING)));
                out.push(Out::Request(Request::Supply { blueprint: b.id, cell }));
            } else {
                out.push(Out::Job(Job { progress: 0.0, blocked: None, ..job.at(Phase::Work, f.tick) }));
            }
        }
        Travel::Go(a) => out.push(Out::Hold(a)),
        Travel::Blocked(why) => hold_blocked(f, &job, why, out),
    }
}

/// Whether pile cell `c` is still there to take: the pile's material, nothing on it, no op
/// pending on it.
fn takeable(f: &Frozen<'_>, c: Cell) -> bool {
    let wc = f.world.config;
    let here = f.world.material_at(i64::from(c[0]), c[1], c[2]);
    let above = c[1] + 1 < wc.height && f.world.material_at(i64::from(c[0]), c[1] + 1, c[2]).is_solid();
    here == Material::DirtPile && !above && !f.state.pending.by_cell.contains_key(&c)
}

/// DIRT-PILE: `Travel` to the pile cell's standing face (the cell `sc` still short of soil, the
/// hands empty); arrived, `Work` the take.
fn travel_take(f: &Frozen<'_>, me: &Seat, body: &Animal, sc: &SiteCell, out: &mut Vec<Out>) {
    let job = me.job;
    let Some(Dest::Pile(top)) = job.dest else { return decide(f, me, body, with_mode(job, BUILDING), out) };
    if me.carry.load.is_some() || short(&f.world, sc).is_none() || !takeable(f, top) {
        return decide(f, me, body, with_mode(Job { dest: None, ..job }, BUILDING), out);
    }
    let Some(s) = stand_for(f, body, top, Stand::Dig, &|_| false) else {
        return decide(f, me, body, with_mode(Job { dest: None, ..job }, BUILDING), out);
    };
    let goal = stand_goal(s, f.voxel_m, f.knobs.reach_m);
    match arrive(f, body, &goal, ARRIVE_VOXELS * f.voxel_m, Spot::Dig(top)) {
        Travel::Arrived => {
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Job(Job { progress: 0.0, blocked: None, ..job.at(Phase::Work, f.tick) }));
        }
        Travel::Go(a) => out.push(Out::Hold(a)),
        Travel::Blocked(why) => hold_blocked(f, &job, why, out),
    }
}

/// DIRT-PILE: `Work` the pile's top cell for `pile.take_s`, then ask for the `Dig` that hands its
/// embodied spoil over.
fn work_take(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let Some(Dest::Pile(top)) = job.dest else { return decide(f, me, body, with_mode(job, BUILDING), out) };
    if me.carry.load.is_some() || !takeable(f, top) {
        return decide(f, me, body, with_mode(Job { dest: None, ..job }, BUILDING), out);
    }
    if !reaches(f, body, top) || [body.site.x, body.site.y, body.site.z] == top {
        let next = job.at(Phase::Travel, f.tick);
        out.push(Out::Job(next));
        return travel(f, &Seat { job: next, ..me.clone() }, body, out);
    }
    out.push(Out::Hold(Actions::REST));
    let progress = job.progress + 1.0 / f64::from(TICK_HZ);
    if progress + 1e-9 >= f.knobs.pile.take_s.max(0.0) {
        out.push(Out::Job(with_mode(Job { progress: 0.0, ..job.at(Phase::Await, f.tick) }, TAKING)));
        out.push(Out::Request(Request::Dig { cell: top }));
    } else {
        out.push(Out::Job(Job { progress, ..job }));
    }
}

/// `Work` the supplied cell for its [`work_s`], then ask for the `Build`.
fn work(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    if mode(&job) == TAKING {
        return work_take(f, me, body, out);
    }
    let Some(b) = blueprint_of(f, &job).and_then(|id| f.state.buildings.get(id)) else { return decide(f, me, body, job, out) };
    let Some(Target::Site(cell)) = job.target else { return decide(f, me, body, job, out) };
    let Some(sc) = b.cell(cell).filter(|c| !c.built && lacks(&f.world, b, c).is_none()) else { return decide(f, me, body, job, out) };
    if !open_in(&f.world, sc) || f.state.pending.by_cell.contains_key(&cell) {
        return decide(f, me, body, job, out);
    }
    if !reaches(f, body, cell) || body_in(f, body, cell) || blocking_any(f, body) {
        let next = with_mode(job.at(Phase::Travel, f.tick), BUILDING);
        out.push(Out::Job(next));
        return travel(f, &Seat { job: next, ..me.clone() }, body, out);
    }
    out.push(Out::Hold(Actions::REST));
    let progress = job.progress + 1.0 / f64::from(TICK_HZ);
    if progress + 1e-9 >= work_s(f.knobs, sc) {
        out.push(Out::Job(with_mode(Job { progress: 0.0, ..job.at(Phase::Await, f.tick) }, BUILDING)));
        out.push(Out::Request(Request::Build { cell, material: sc.material, blueprint: b.id }));
    } else {
        out.push(Out::Job(Job { progress, ..job }));
    }
}

/// `Await` its op's receipt (read once), then the next step.
fn wait(f: &Frozen<'_>, me: &Seat, body: &Animal, out: &mut Vec<Out>) {
    let job = me.job;
    let Some(op) = job.op else { return decide(f, me, body, with_mode(job, BUILDING), out) };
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
    match r.outcome {
        _ if mode(&job) == SETTING_DOWN => decide(f, me, body, with_mode(next, BUILDING), out),
        Outcome::Committed(_) => decide(f, me, body, with_mode(with_refusals(Job { blocked: None, ..next }, 0), BUILDING), out),
        Outcome::Rejected(Reject::StaleJob | Reject::ClaimantGone) => {
            out.push(Out::Hold(Actions::REST));
            out.push(Out::Done);
        }
        Outcome::Rejected(why) => {
            let n = refusals(&job) + 1;
            let next = with_refusals(Job { blocked: Some(blocked_of(why)), ..next }, n);
            out.push(Out::Block(blocked_of(why)));
            if n >= f.knobs.dig.refusals_max.max(1) {
                if me.carry.load.is_some() {
                    return set_down(f, next, out);
                }
                out.push(Out::Hold(Actions::REST));
                out.push(Out::Done);
                return;
            }
            decide(f, me, body, with_mode(next, BUILDING), out);
        }
    }
}

// ------------------------------------------------------------------ the commit

/// **A Build op's write** (the flush's check, before the batch): the building and its cell
/// still there and unbuilt, of the material asked, supplied; the claimant within reach.
pub(crate) fn shape(cx: &CommitCx<'_>, op: &Op) -> Result<Shape, Reject> {
    let Request::Build { cell, material, blueprint } = op.request else { return Err(Reject::Unsupported) };
    let Some(b) = cx.state.buildings.get(blueprint) else { return Err(Reject::TargetGone) };
    let Some(c) = b.cell(cell) else { return Err(Reject::TargetGone) };
    if c.built {
        return Err(Reject::TargetGone);
    }
    let view = cx.world.view();
    if c.material != material || !material.is_solid() || lacks(&view, b, c).is_some() {
        return Err(Reject::WrongStock);
    }
    if !cx.in_reach(op.colonist, cell_point(cell, cx.world.config().voxel_m)) {
        return Err(Reject::OutOfReach);
    }
    // A worn earth cell rams its own soil again (module note); every other cell fills air.
    let expect = if in_place(&view, c) { view.material_at(i64::from(cell[0]), cell[1], cell[2]) } else { Material::Air };
    Ok(Shape { cell, expect, to: material })
}

/// **A Build's credit side**: the cell's cost split off its supplied stock as its embodied
/// stock (cells costs in whole cells), booked `cells_built`; what it held beyond the cost moves
/// on to the next unbuilt cell short of that lot (in build order), else back to the hands. With
/// every cell built the building is complete and its Build designations done.
///
/// **A worn earth cell rammed again** (module note; the flush wrote soil to the wall): its cost
/// less one cell is split off its supply, and the world's soil cell — booked
/// `cells_from_world`, with the dug face's parcel — joins it as its embodied spoil.
pub(crate) fn commit_build(cx: &mut CommitCx<'_>, op: &mut Op, w: &Written) -> Amounts {
    let Request::Build { cell, blueprint, .. } = op.request else { return Amounts::default() };
    let v = cx.world.config().voxel_m;
    let mut amounts = Amounts { cells: -1, ..Amounts::default() };
    cx.state.ledger.cells_built[w.now as usize] += 1;
    let Some(sc) = cx.state.buildings.get_mut(blueprint).and_then(|b| b.cell_mut(cell)) else { return amounts };
    let rammed = sc.worn && w.was.is_solid() && sc.need.is_some_and(|(k, _)| k == crate::stock::LotKey::Cells(w.was as u8));
    // CISTERN-3: a liner laid over the ground embodies that ground cell as a rammed cell does.
    let laid = laid_over(sc.material, w.was);
    // The cost is read while the cell still counts as worn: a rammed cell's own soil is part of it.
    let need = sc.need_now(rammed);
    sc.built = true;
    sc.worn = false;
    sc.wear = 0.0;
    let supplied = sc.stock.take();
    let (embodied, rest) = match (need, supplied) {
        // Its cost is all it holds: that stock is embodied whole.
        (Some((_, qty)), Some(h)) if qty + 1e-12 >= h.stock.qty() => (Some(h), None),
        (Some((_, qty)), Some(mut h)) => match h.stock.split(qty) {
            Some(part) => (Some(Held { id: cx.state.ids.take(), stock: part }), Some(h)),
            None => (None, Some(h)),
        },
        (None, h) => (None, h),
        (Some(_), None) => (None, None),
    };
    // The rammed cell's own soil (or the ground a liner was laid over), out of the world into
    // its embodied stock.
    let mut embodied = embodied;
    if rammed || laid {
        let parcels: Vec<_> = w.parcel.clone().into_iter().filter(|p| *p != cubarium_voxel_flora::DugParcel::default()).collect();
        let soil = crate::stock::Stock::Cells { material: w.was, count: 1, parcels };
        cx.state.ledger.cells_from_world[w.was as usize] += 1;
        match embodied.as_mut() {
            Some(h) if h.stock.key() == soil.key() => h.stock.merge(soil).expect("one key"),
            _ => {
                if let Some(other) = embodied.take() {
                    cx.give_back(op.colonist, other, [(f64::from(cell[0]) + 0.5) * v, (f64::from(cell[1]) + 1.0) * v, (f64::from(cell[2]) + 0.5) * v]);
                }
                embodied = Some(Held { id: cx.state.ids.take(), stock: soil });
            }
        }
    }
    if let Some(h) = embodied.as_ref() {
        amounts.taken = h.stock.taken(cx.flora.config());
        amounts.stock = Some(h.id);
    }
    let view = cx.world.view();
    let b = cx.state.buildings.get_mut(blueprint).expect("found above");
    b.cell_mut(cell).expect("found above").stock = embodied;
    // The rest moves on, or back to the hands.
    if let Some(rest) = rest.filter(|h| !h.stock.is_empty()) {
        let key = rest.stock.key();
        let mut order: Vec<usize> = (0..b.cells.len()).filter(|&i| !b.cells[i].built && short(&view, &b.cells[i]).is_some_and(|(k, _)| k == key)).collect();
        order.sort_by_key(|&i| crate::blueprints::build_order(&b.cells[i]));
        match order.first() {
            Some(&i) => match b.cells[i].stock.as_mut() {
                Some(h) => h.stock.merge(rest.stock).expect("one key"),
                None => b.cells[i].stock = Some(rest),
            },
            None => {
                cx.give_back(op.colonist, rest, [(f64::from(cell[0]) + 0.5) * v, (f64::from(cell[1]) + 1.0) * v, (f64::from(cell[2]) + 0.5) * v]);
            }
        }
    }
    let b = cx.state.buildings.get_mut(blueprint).expect("found above");
    b.complete = b.cells.iter().all(|c| c.built);
    if b.complete {
        for d in cx.state.designations.list.iter_mut() {
            if matches!(d.kind, DesignationKind::Build { blueprint: x } if x == blueprint) {
                d.status = Status::Done;
            }
        }
    }
    amounts
}
