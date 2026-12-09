//! **The plan layer** (PLAN-LAYER, ORDERS-SIM-B2; Wrysk, 2026-10-22: the plan layer is
//! "definitely how building and digging should work"; `design/colony-orders-brainstorm-2026-10-22.md`
//! "Combined model", §4). The AI sculpts the future in its own model of the world — lower the
//! ground here, a wall there — and there are no verbs: **the job list is the difference between
//! the world and the plan**, worked in the colonists' own order.
//!
//! **The plan** ([`Plan`]): a sparse map, cell → target ([`PlanTarget`]: air, or a material the
//! colony can place today — soil from spoil, and the three wall materials), each planned cell
//! with its own priority dots. Grouped into **pieces**: square tiles of `plan.piece_cols`
//! columns (x wrapped, z on a torus). A cell the world already matches stays in the plan as
//! **done**, so a later change to it by anything else (an animal, water, another job) re-enters
//! the diff. Saved by field name in the colony's state; a save without a plan loads with none.
//!
//! **The diff** ([`sync`]), per piece, plan against world:
//! - **dig** — the world solid, the plan air, or a solid of another material (a *replace*: dug
//!   first, then filled); never bedrock (a bedrock cell is never planned). One Dig order per
//!   piece names its dig cells; the dig job digs them top down, as any dig.
//! - **fill** — the world air, the plan solid. One **plan building** per piece
//!   ([`BuildingKind::Plan`]) holds the fills as free-form blueprint cells, each costing what
//!   its material costs a shelter's wall cell (soil: one spoil cell), worked by `plan.crews`
//!   Build orders: the build job's own machine, so fills rise **course by course** from the
//!   lowest, each with a solid cell under or beside it, never in the air; a fill short of its
//!   stock waits with `MissingMaterials`.
//! - **held** — a planned dig that a planned fill not yet built needs as its support (the fill's
//!   only support that is not itself planned away) is left out of the Dig order until the fill
//!   is built: a dig never undercuts a planned fill.
//!
//! **Mass.** A built fill's stock is the plan building's embodied stock (from stores, or spoil
//! dumped into it); a dug cell's stock goes where a dig's goes: stone to stores, **spoil to the
//! plan's soil fills first** (`jobs::dig::dump_from` offers them before any dump), then dumps,
//! then a covered dirt pile with room (DIRT-PILE, `crate::pile`), then set down loose; a soil
//! fill short of spoil takes from a pile first. A dug fill returns its embodied stock. A fill removed by an external
//! world edit is reconciled as dismantled: its embodied stock is recovered loose at the cell,
//! and its built material is booked out of the world. Nothing is made or lost.
//!
//! **No drone**: the plan is the AI's own model, so its diff opens at once (an edit syncs its
//! pieces before it returns). **Re-derived only where something changed**: a plan edit marks its
//! pieces; each boundary reads the world's terrain change record since the version it last saw
//! and marks the pieces of each changed cell and its six neighbours (a support may have come or
//! gone); a world it has not seen (a load, another world) re-derives every piece once — the
//! plan's own cells, never the whole world.
//!
//! **Visible to the AI** (`crate::query::plan_rows`): each piece's counts per state and its
//! cells, sparse, by index chunk; every order the plan opens names its piece
//! (`Designation::plan`). The model view's look is Wrysk's: nothing here draws.

use std::collections::BTreeSet;

use cubarium_voxel::{Material, VoxelView};
use cubarium_voxel_fauna::settlement::WallMaterial;
use cubarium_voxel_fauna::{Fauna, SettlementConfig};
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};

use crate::assign::Target;
use crate::buildings::{Building, BuildingKind, SiteCell};
use crate::designate::{Delivery, Designation, DesignationKind, Status};
use crate::ops::Request;
use crate::stock::{Cell, LotKey};
use crate::{ColonyState, PLACEHOLDER_COLONY};

/// **What a planned cell should be** (module note): air, soil (from spoil), or a wall material's
/// world material. By name in saves and edits: `"air"`, `"soil"`, `"timber"`, `"stone"`,
/// `"earth"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanTarget {
    Air,
    Soil,
    Timber,
    Stone,
    Earth,
}

impl PlanTarget {
    pub const ALL: [PlanTarget; 5] = [PlanTarget::Air, PlanTarget::Soil, PlanTarget::Timber, PlanTarget::Stone, PlanTarget::Earth];

    /// The world material it is.
    pub fn material(self) -> Material {
        match self {
            PlanTarget::Air => Material::Air,
            PlanTarget::Soil => Material::Soil,
            PlanTarget::Timber | PlanTarget::Stone | PlanTarget::Earth => self.wall().expect("a wall").material(),
        }
    }

    /// The wall material it is, if one.
    pub fn wall(self) -> Option<WallMaterial> {
        match self {
            PlanTarget::Timber => Some(WallMaterial::Timber),
            PlanTarget::Stone => Some(WallMaterial::Stone),
            PlanTarget::Earth => Some(WallMaterial::Earth),
            PlanTarget::Air | PlanTarget::Soil => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            PlanTarget::Air => "air",
            PlanTarget::Soil => "soil",
            PlanTarget::Timber => "timber",
            PlanTarget::Stone => "stone",
            PlanTarget::Earth => "earth",
        }
    }
}

/// **One planned cell**: its target and its priority dots.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanCell {
    pub cell: Cell,
    pub target: PlanTarget,
    pub priority: u8,
}

/// **One piece of the plan** (module note): a tile's planned cells (in cell order) and its plan
/// building (none until it has a fill). Its orders are the designations naming it
/// (`Designation::plan`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub id: u64,
    /// Its tile: `(x / piece_cols, z / piece_cols)` of its cells' columns.
    pub tile: [u32; 2],
    pub cells: Vec<PlanCell>,
    #[serde(default)]
    pub building: Option<u64>,
}

impl Piece {
    /// Its cell `c`.
    pub fn cell(&self, c: Cell) -> Option<&PlanCell> {
        self.cells.binary_search_by_key(&c, |p| p.cell).ok().map(|k| &self.cells[k])
    }
}

/// The plan's derived indices and its watch on the world (never saved).
#[derive(Clone, Debug, Default)]
struct Runtime {
    indexed: bool,
    by_cell: FxHashMap<Cell, u64>,
    by_tile: FxHashMap<[u32; 2], u64>,
    /// The world identity and terrain version its pieces were last derived against.
    seen: Option<(u64, u64)>,
    /// Pieces to re-derive at the next boundary.
    dirty: BTreeSet<u64>,
}

/// **The plan** (module note): its pieces, by id. Saved by field name; the indices are derived.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Plan {
    pub pieces: Vec<Piece>,
    #[serde(skip)]
    rt: Runtime,
}

impl PartialEq for Plan {
    /// The pieces alone (the indices and the watch are derived).
    fn eq(&self, other: &Plan) -> bool {
        self.pieces == other.pieces
    }
}

impl Plan {
    /// A plan of `pieces` (sorted by id), its indices stale and every piece to re-derive.
    pub fn from_pieces(pieces: Vec<Piece>) -> Plan {
        Plan { pieces, rt: Runtime::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    pub fn piece(&self, id: u64) -> Option<&Piece> {
        self.pieces.binary_search_by_key(&id, |p| p.id).ok().map(|k| &self.pieces[k])
    }

    fn piece_mut(&mut self, id: u64) -> Option<&mut Piece> {
        self.pieces.binary_search_by_key(&id, |p| p.id).ok().map(move |k| &mut self.pieces[k])
    }

    fn index(&mut self) {
        if self.rt.indexed {
            return;
        }
        self.rt.by_cell.clear();
        self.rt.by_tile.clear();
        for p in &self.pieces {
            self.rt.by_tile.insert(p.tile, p.id);
            for c in &p.cells {
                self.rt.by_cell.insert(c.cell, p.id);
            }
        }
        self.rt.indexed = true;
    }

    /// The piece cell `c` is planned in (the index rebuilt first when stale).
    pub fn piece_of(&mut self, c: Cell) -> Option<u64> {
        self.index();
        self.rt.by_cell.get(&c).copied()
    }

    /// Cell `c`'s plan, if planned (a scan when the index is stale: reads only).
    pub fn at(&self, c: Cell) -> Option<&PlanCell> {
        if self.rt.indexed {
            return self.rt.by_cell.get(&c).and_then(|&id| self.piece(id)).and_then(|p| p.cell(c));
        }
        self.pieces.iter().find_map(|p| p.cell(c))
    }

    /// Every planned cell, by piece.
    pub fn cells(&self) -> impl Iterator<Item = (&Piece, &PlanCell)> {
        self.pieces.iter().flat_map(|p| p.cells.iter().map(move |c| (p, c)))
    }
}

// ------------------------------------------------------------------ the diff, cell by cell

/// **What a planned cell needs now** (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// The world matches the plan.
    Done,
    /// The world is solid and not the plan's: dig it (then fill it, for a solid target).
    Dig,
    /// The world is air and the plan solid (or a worn earth cell of its plan building holds its
    /// own soil in place, rammed again): build it.
    Fill,
    /// A dig a planned fill not yet built needs as its support: left until the fill is built.
    Held,
    /// Bedrock: never dug.
    Bedrock,
}

/// Cell `c`'s neighbour `d` in `world`: x wrapped, z wrapped on a torus (none past a ring's
/// walls), y inside.
fn step(world: &VoxelView<'_>, c: Cell, d: [i64; 3]) -> Option<Cell> {
    let wc = world.config;
    let y = i64::from(c[1]) + d[1];
    if y < 0 || y >= i64::from(wc.height) {
        return None;
    }
    let z = wc.wrap().z(i64::from(c[2]) + d[2])?;
    let x = (i64::from(c[0]) + d[0]).rem_euclid(i64::from(wc.width.max(1))) as u32;
    Some([x, y as u32, z])
}

const SIDES: [[i64; 3]; 4] = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];
const SIX: [[i64; 3]; 6] = [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]];

fn material(world: &VoxelView<'_>, c: Cell) -> Material {
    world.material_at(i64::from(c[0]), c[1], c[2])
}

/// Whether cell `s` is a support that lasts: solid in the world, and not planned to become
/// anything else (a planned dig or replace is not).
fn lasting(plan: &Plan, world: &VoxelView<'_>, s: Cell) -> bool {
    let m = material(world, s);
    m.is_solid() && plan.at(s).is_none_or(|p| p.target.material() == m)
}

/// **Whether planned dig `a` is held** (module note): a neighbour of it — the cell above, or one
/// beside it — is a planned fill not yet built (air in the world, solid in the plan, above the
/// floor row), and `a` is that fill's only lasting support (below it or beside it).
pub fn held(plan: &Plan, world: &VoxelView<'_>, a: Cell) -> bool {
    let up = [[0, 1, 0]];
    for d in up.iter().chain(SIDES.iter()) {
        let Some(n) = step(world, a, *d) else { continue };
        let Some(p) = plan.at(n) else { continue };
        if !p.target.material().is_solid() || material(world, n).is_solid() || n[1] == 0 {
            continue;
        }
        let below = [[0, -1, 0]];
        let other = below.iter().chain(SIDES.iter()).filter_map(|d| step(world, n, *d)).filter(|&s| s != a).any(|s| lasting(plan, world, s));
        if !other {
            return true;
        }
    }
    false
}

/// **What planned cell `pc` needs now** in `world`, its piece's plan building `building`.
pub fn work_of(plan: &Plan, world: &VoxelView<'_>, building: Option<&Building>, pc: &PlanCell) -> Work {
    let (m, t) = (material(world, pc.cell), pc.target.material());
    if m == t {
        return Work::Done;
    }
    // A worn earth cell of its own building: its soil is rammed again where it lies.
    if building.and_then(|b| b.cell(pc.cell)).is_some_and(|sc| !sc.built && sc.material == t && crate::jobs::build::in_place(world, sc)) {
        return Work::Fill;
    }
    if m.is_solid() {
        if m == Material::Bedrock {
            return Work::Bedrock;
        }
        return if held(plan, world, pc.cell) { Work::Held } else { Work::Dig };
    }
    if t.is_solid() { Work::Fill } else { Work::Done }
}

/// What a plan fill of `target` costs, its piece's building already holding `n` cells of that
/// material (a wall material's run, `blueprints::nth_wall_need`; soil one spoil cell).
fn fill_need(knobs: &SettlementConfig, voxel_m: f64, target: PlanTarget, n: u32) -> Option<(LotKey, f64)> {
    match target.wall() {
        Some(w) => crate::blueprints::nth_wall_need(&knobs.dig, w, voxel_m, n),
        None if target == PlanTarget::Soil => Some((LotKey::Cells(Material::Soil as u8), 1.0)),
        None => None,
    }
}

// ------------------------------------------------------------------ the sync

/// The designations of piece `id`: `(dig, builds)`, each not done, rising id; with the Build
/// orders of its building `building` adopted (a wear repair may have opened some).
fn orders(state: &mut ColonyState, id: u64, building: Option<u64>) -> (Vec<u64>, Vec<u64>) {
    let (mut dig, mut builds) = (Vec::new(), Vec::new());
    for d in &mut state.designations.list {
        let mine = d.plan == Some(id);
        match d.kind {
            DesignationKind::Dig { .. } if mine && d.status != Status::Done => dig.push(d.id),
            DesignationKind::Build { blueprint } if (mine || Some(blueprint) == building) && d.status != Status::Done => {
                d.plan = Some(id);
                builds.push(d.id);
            }
            _ => {}
        }
    }
    (dig, builds)
}

/// Remove the done designations of piece `id` (and of its building), and any of `ids` still
/// open; the ones a colonist holds are kept. Whether any it kept.
fn close(state: &mut ColonyState, id: u64, building: Option<u64>, open: &[u64]) -> bool {
    let done: Vec<u64> = state
        .designations
        .list
        .iter()
        .filter(|d| d.status == Status::Done)
        .filter(|d| d.plan == Some(id) || matches!(d.kind, DesignationKind::Build { blueprint } if Some(blueprint) == building))
        .map(|d| d.id)
        .collect();
    let mut kept = false;
    for d in done.iter().chain(open) {
        match state.designations.get(*d).map(|d| d.status) {
            Some(Status::Claimed(_)) => kept = true,
            Some(_) => {
                state.designations.remove(*d);
                state.claims.0.remove(&Target::Designation(*d));
            }
            None => {}
        }
    }
    kept
}

/// **Re-derive piece `id`** (module note) against `world` at `tick`: its Dig order's cells, its
/// plan building's unbuilt cells and its Build orders, each order at the most dots of the cells
/// it works. The orders it opened go to `opened`. Whether it must look again next boundary (an
/// order a colonist holds has nothing left: it is closed once let go).
fn sync(state: &mut ColonyState, world: &VoxelView<'_>, knobs: &SettlementConfig, tick: u64, id: u64, opened: &mut Vec<u64>) -> bool {
    let voxel_m = world.config.voxel_m;
    let Some(piece) = state.plan.piece(id).cloned() else { return false };
    let building = piece.building.filter(|b| state.buildings.get(*b).is_some());
    // External world edits do not run commit_dig. Reconcile before deriving the diff so a
    // missing fill is unbuilt again, even when the world now holds another solid material.
    if let Some(bid) = building {
        let mut loose = Vec::new();
        let b = state.buildings.get_mut(bid).expect("held above");
        for sc in &mut b.cells {
            if sc.built && material(world, sc.cell) != sc.material {
                sc.built = false;
                sc.worn = false;
                sc.wear = 0.0;
                b.complete = false;
                // Recover the embodied stock, as a colony dig does, without inventing stock
                // of the replacement material. Include this observed removal in both books.
                state.ledger.cells_unbuilt[sc.material as usize] += 1;
                state.ledger.world_delta[sc.material as usize] -= 1;
                if let Some(h) = sc.stock.take() {
                    let [x, y, z] = sc.cell;
                    loose.push((h, [(f64::from(x) + 0.5) * voxel_m, (f64::from(y) + 1.0) * voxel_m, (f64::from(z) + 0.5) * voxel_m]));
                }
            }
        }
        for (h, at) in loose {
            state.put_loose(h, at);
        }
    }
    let mut digs: Vec<Cell> = Vec::new();
    let mut fills: Vec<PlanCell> = Vec::new();
    {
        let b = building.and_then(|b| state.buildings.get(b));
        for pc in &piece.cells {
            match work_of(&state.plan, world, b, pc) {
                Work::Dig => digs.push(pc.cell),
                Work::Fill => fills.push(*pc),
                Work::Done | Work::Held | Work::Bedrock => {}
            }
        }
    }
    let dots = |cells: &mut dyn Iterator<Item = Cell>| cells.filter_map(|c| piece.cell(c).map(|p| p.priority)).max();
    let (dig_live, build_live) = orders(state, id, building);
    let mut again = false;
    // Even a claimed order kept by close must reflect an empty diff: the dig job's listed
    // check stops further work on cleared cells once its current op resolves.
    for &d in &dig_live {
        if state.designations.get(d).is_some_and(|x| !matches!(&x.kind, DesignationKind::Dig { cells } if *cells == digs)) {
            state.designations.set_cells(d, digs.clone());
        }
    }
    // The Dig order.
    if digs.is_empty() {
        again |= close(state, id, building, &dig_live);
    } else {
        let p = dots(&mut digs.iter().copied()).unwrap_or(knobs.orders.normal_dots());
        match dig_live.first() {
            Some(&d) => {
                if let Some(x) = state.designations.get_mut(d) {
                    x.priority = p;
                }
            }
            None => {
                let d = state.ids.take();
                let mut des = Designation::new(d, DesignationKind::Dig { cells: digs.clone() }, tick, p, Delivery::Instant);
                des.plan = Some(id);
                state.designations.push(des);
                opened.push(d);
            }
        }
        close(state, id, None, &[]);
    }
    // The plan building's unbuilt cells: exactly the fills.
    let mut building = building;
    if building.is_none() && !fills.is_empty() {
        let b = state.ids.take();
        state.buildings.0.push(Building { id: b, colony: PLACEHOLDER_COLONY, kind: BuildingKind::Plan, origin: fills[0].cell, cells: Vec::new(), complete: true, store: None, craft: Default::default(), parts: Vec::new() });
        building = Some(b);
    }
    if let Some(bid) = building {
        let mut loose = Vec::new();
        {
            let b = state.buildings.get_mut(bid).expect("held above");
            // Unbuilt cells the plan no longer fills (or fills with another material) go, their
            // supplied stock set down at the cell.
            b.cells.retain_mut(|sc| {
                let keep = sc.built || fills.iter().any(|f| f.cell == sc.cell && f.target.material() == sc.material);
                if !keep && let Some(h) = sc.stock.take() {
                    let [x, y, z] = sc.cell;
                    loose.push((h, [(f64::from(x) + 0.5) * voxel_m, f64::from(y) * voxel_m, (f64::from(z) + 0.5) * voxel_m]));
                }
                keep
            });
            for f in &fills {
                if b.cell(f.cell).is_some() {
                    continue;
                }
                let m = f.target.material();
                let n = b.cells.iter().filter(|c| c.material == m).count() as u32;
                let k = b.cells.binary_search_by_key(&f.cell, |c| c.cell).unwrap_or_else(|k| k);
                b.cells.insert(k, SiteCell::new(f.cell, m, fill_need(knobs, voxel_m, f.target, n)));
            }
            // Its origin: under its first cell to build (a builder's walk goes there).
            if let Some(first) = b.cells.iter().filter(|c| !c.built).min_by_key(|c| crate::blueprints::build_order(c)) {
                let c = first.cell;
                b.origin = [c[0], c[1].saturating_sub(1), c[2]];
            }
            b.complete = b.cells.iter().all(|c| c.built);
        }
        for (h, at) in loose {
            state.put_loose(h, at);
        }
        let (unbuilt, empty) = {
            let b = state.buildings.get(bid).expect("held above");
            (b.cells.iter().any(|c| !c.built), b.cells.is_empty())
        };
        if unbuilt {
            let p = dots(&mut fills.iter().map(|f| f.cell)).unwrap_or(knobs.orders.normal_dots());
            for d in &build_live {
                if let Some(x) = state.designations.get_mut(*d) {
                    x.priority = p;
                }
            }
            for _ in build_live.len()..knobs.plan.crews.max(1) as usize {
                let d = state.ids.take();
                let mut des = Designation::new(d, DesignationKind::Build { blueprint: bid }, tick, p, Delivery::Instant);
                des.plan = Some(id);
                state.designations.push(des);
                opened.push(d);
            }
            close(state, id, Some(bid), &[]);
        } else {
            again |= close(state, id, Some(bid), &build_live);
        }
        if empty && !again {
            state.buildings.0.retain(|b| b.id != bid);
            building = None;
        }
    }
    // A piece with no cells left goes (a building it built stays, complete, as built).
    let gone = piece.cells.is_empty() && !again && !state.designations.list.iter().any(|d| d.plan == Some(id));
    if gone {
        state.plan.pieces.retain(|p| p.id != id);
        if state.plan.rt.by_tile.get(&piece.tile) == Some(&id) {
            state.plan.rt.by_tile.remove(&piece.tile);
        }
    } else if let Some(p) = state.plan.piece_mut(id) {
        p.building = building;
    }
    again
}

/// Re-derive every piece marked (module note); the orders opened. Also run after jobs have
/// released their orders, so cleared pieces disappear at the boundary their last holder ends.
pub(crate) fn sync_marked(state: &mut ColonyState, world: &VoxelView<'_>, knobs: &SettlementConfig, tick: u64) -> Vec<u64> {
    let mut opened = Vec::new();
    let marked = std::mem::take(&mut state.plan.rt.dirty);
    let mut again = BTreeSet::new();
    for id in marked {
        if sync(state, world, knobs, tick, id, &mut opened) {
            again.insert(id);
        }
    }
    state.plan.rt.dirty = again;
    opened
}

/// **The plan's serial step** of the colony boundary, before the beacons and the assignment
/// pass (module note): the pieces whose cells or neighbours the world changed since the version
/// it last saw re-derived (every piece on a world it has not seen), and those an edit or a held
/// order marked.
pub(crate) fn upkeep(world: &VoxelView<'_>, knobs: &SettlementConfig, tick: u64, state: &mut ColonyState) {
    if state.plan.is_empty() {
        return;
    }
    state.plan.index();
    let key = world.terrain_cache_key();
    let plan = &mut state.plan;
    match (plan.rt.seen, key) {
        (Some((id, v)), Some((nid, nv))) if id == nid && v == nv => {}
        (Some((id, v)), Some((nid, _))) if id == nid => match world.terrain_changes_since(v) {
            Some(edits) => {
                for e in edits {
                    let (x, y, z) = world.config.coords(e.cell as usize);
                    let c = [x, y, z];
                    for n in std::iter::once(Some(c)).chain(SIX.iter().map(|d| step(world, c, *d))).flatten() {
                        if let Some(&p) = plan.rt.by_cell.get(&n) {
                            plan.rt.dirty.insert(p);
                        }
                    }
                }
            }
            None => plan.rt.dirty.extend(plan.pieces.iter().map(|p| p.id)),
        },
        _ => plan.rt.dirty.extend(plan.pieces.iter().map(|p| p.id)),
    }
    plan.rt.seen = key;
    if !state.plan.rt.dirty.is_empty() {
        sync_marked(state, world, knobs, tick);
    }
}

// ------------------------------------------------------------------ the edits

/// **What a plan edit did**: the cells it set, cleared or re-dotted, and the orders its pieces'
/// diff opened at once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub cells: u32,
    pub opened: Vec<u64>,
}

/// The cells of an edit checked: inside `world` (canonical), each once, at most the knob.
fn checked(world: &VoxelView<'_>, knobs: &SettlementConfig, cells: &[Cell]) -> Result<Vec<Cell>, String> {
    let wc = world.config;
    if cells.len() > knobs.plan.edit_max_cells as usize {
        return Err(format!("a plan edit of {} cells is over plan.edit_max_cells ({})", cells.len(), knobs.plan.edit_max_cells));
    }
    let mut out = cells.to_vec();
    if let Some(c) = out.iter().find(|c| c[0] >= wc.width || c[1] >= wc.height || c[2] >= wc.depth) {
        return Err(format!("plan cell {c:?} is outside the world"));
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// The tile of cell `c` for pieces of `cols` columns.
fn tile(c: Cell, cols: u32) -> [u32; 2] {
    let cols = cols.max(1);
    [c[0] / cols, c[2] / cols]
}

/// **Plan `cells` as `target`** with `dots` priority dots (normal when `None`, held to the
/// levels): each cell's target and dots set (a bedrock cell is skipped: it never changes), its
/// piece's diff re-derived at once. Between ticks only, with `world` the sim's.
pub fn set(fauna: &mut Fauna, world: &VoxelView<'_>, cells: &[Cell], target: PlanTarget, dots: Option<u8>) -> Result<Change, String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let knobs = fauna.config().settlement;
    let cells = checked(world, &knobs, cells)?;
    let priority = knobs.orders.dots(dots.unwrap_or(knobs.orders.normal));
    let tick = fauna.tick();
    let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
    let state = &mut *state;
    state.plan.index();
    let mut n = 0;
    for c in cells {
        if material(world, c) == Material::Bedrock {
            continue;
        }
        n += 1;
        let pc = PlanCell { cell: c, target, priority };
        let id = match state.plan.rt.by_cell.get(&c).copied() {
            Some(id) => id,
            None => {
                let t = tile(c, knobs.plan.piece_cols);
                let id = match state.plan.rt.by_tile.get(&t).copied() {
                    Some(id) => id,
                    None => {
                        let id = state.ids.take();
                        state.plan.pieces.push(Piece { id, tile: t, cells: Vec::new(), building: None });
                        state.plan.rt.by_tile.insert(t, id);
                        id
                    }
                };
                state.plan.rt.by_cell.insert(c, id);
                id
            }
        };
        let p = state.plan.piece_mut(id).expect("indexed");
        match p.cells.binary_search_by_key(&c, |x| x.cell) {
            Ok(k) => p.cells[k] = pc,
            Err(k) => p.cells.insert(k, pc),
        }
        state.plan.rt.dirty.insert(id);
    }
    let opened = sync_marked(state, world, &knobs, tick);
    Ok(Change { cells: n, opened })
}

/// **Set the dots of the planned cells among `cells`** (held to the levels); their pieces'
/// orders take them at once. Between ticks only.
pub fn set_dots(fauna: &mut Fauna, world: &VoxelView<'_>, cells: &[Cell], dots: u8) -> Result<Change, String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let knobs = fauna.config().settlement;
    let cells = checked(world, &knobs, cells)?;
    let priority = knobs.orders.dots(dots);
    let tick = fauna.tick();
    let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
    let state = &mut *state;
    state.plan.index();
    let mut n = 0;
    for c in cells {
        let Some(id) = state.plan.rt.by_cell.get(&c).copied() else { continue };
        let p = state.plan.piece_mut(id).expect("indexed");
        if let Ok(k) = p.cells.binary_search_by_key(&c, |x| x.cell) {
            p.cells[k].priority = priority;
            n += 1;
            state.plan.rt.dirty.insert(id);
        }
    }
    let opened = sync_marked(state, world, &knobs, tick);
    Ok(Change { cells: n, opened })
}

/// **Clear the planned cells among `cells` from the plan**: their open work goes at once — out
/// of their pieces' Dig orders, their unbuilt fills out of the plan buildings (supplied stock set
/// down at the cell), an order left with nothing to do removed (one a colonist holds once it
/// lets go) — and a dig or dump op still pending on a cleared cell is cancelled (its stock back
/// to its colonist's hands). Built fills stay built. Between ticks only.
pub fn clear(fauna: &mut Fauna, world: &VoxelView<'_>, cells: &[Cell]) -> Result<Change, String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let knobs = fauna.config().settlement;
    let cells = checked(world, &knobs, cells)?;
    let tick = fauna.tick();
    let (ops, n) = {
        let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
        let state = &mut *state;
        state.plan.index();
        let mut gone = Vec::new();
        for c in &cells {
            let Some(id) = state.plan.rt.by_cell.remove(c) else { continue };
            let p = state.plan.piece_mut(id).expect("indexed");
            if let Ok(k) = p.cells.binary_search_by_key(c, |x| x.cell) {
                p.cells.remove(k);
                gone.push(*c);
                state.plan.rt.dirty.insert(id);
            }
        }
        sync_marked(state, world, &knobs, tick);
        let ops: Vec<crate::ops::OpId> = state
            .ops
            .0
            .values()
            .filter(|o| matches!(o.request, Request::Dig { cell } | Request::Dump { cell } if gone.binary_search(&cell).is_ok()))
            .map(|o| o.id)
            .collect();
        (ops, gone.len() as u32)
    };
    for op in ops {
        crate::cancel(fauna, op)?;
    }
    Ok(Change { cells: n, opened: Vec::new() })
}

// ------------------------------------------------------------------ what the AI sees

/// **A planned cell's state** for the AI (`crate::query::plan_rows`): `done`; `dig` or `fill`
/// (open, waiting for a colonist); `working` (an op pending on it, its piece's Dig order held by
/// a colonist, or a builder holding the cell); `blocked` with why — `holds_support` (a held dig),
/// `no_support` (a fill with nothing solid under or beside it yet), `bedrock`,
/// `missing_materials` (a fill short of its stock with none in any store, nor spoil coming from
/// the plan's own digs or a stocked dirt pile for a soil fill), a working colonist's stopped job's reason, or its open
/// order's (`Blocked::name`).
///
/// `orders` is [`PlanOrders::of`] and `spoil` [`spoil_coming`]'s answer, each read once for a
/// whole query.
pub fn cell_state(state: &ColonyState, world: &VoxelView<'_>, orders: &PlanOrders<'_>, piece: &Piece, pc: &PlanCell, spoil: bool,
    job_blocked: &dyn Fn(u64) -> Option<crate::Blocked>) -> (&'static str, Option<&'static str>) {
    let building = piece.building.and_then(|b| state.buildings.get(b));
    let by_order = |d: &Designation| match d.status {
        Status::Claimed(by) => match job_blocked(by) {
            Some(b) => ("blocked", Some(b.name())),
            None => ("working", None),
        },
        _ => ("", d.blocked.map(|b| b.name())),
    };
    let pending = state.pending.by_cell.contains_key(&pc.cell);
    match work_of(&state.plan, world, building, pc) {
        Work::Done => ("done", None),
        Work::Bedrock => ("blocked", Some("bedrock")),
        Work::Held => ("blocked", Some("holds_support")),
        Work::Dig if pending => ("working", None),
        Work::Dig => {
            match orders.dig(piece.id, pc.cell).map(by_order) {
                Some(("", Some(why))) => ("blocked", Some(why)),
                Some(("", None)) | None => ("dig", None),
                Some(s) => s,
            }
        }
        Work::Fill if pending => ("working", None),
        Work::Fill => {
            if !crate::blueprints::supported(world, pc.cell) {
                return ("blocked", Some("no_support"));
            }
            if let Some(by) = state.claims.holder(Target::Site(pc.cell)) {
                return match job_blocked(by) {
                    Some(b) => ("blocked", Some(b.name())),
                    None => ("working", None),
                };
            }
            let sc = building.and_then(|b| b.cell(pc.cell));
            let lacking = sc.and_then(|sc| {
                let (key, qty) = sc.need_now(crate::jobs::build::in_place(world, sc))?;
                let have = sc.stock.as_ref().filter(|h| h.stock.key() == key).map_or(0.0, |h| h.stock.qty());
                (have + 1e-12 < qty).then_some(key)
            });
            if let Some(key) = lacking {
                let stored = state.stores.0.iter().any(|s| s.lot(key).is_some_and(|h| h.stock.qty() > 0.0));
                let soil = key == LotKey::Cells(Material::Soil as u8);
                let spoil = spoil && soil;
                // DIRT-PILE: a stocked pile is soil to hand (`crate::pile`).
                let piled = soil && crate::pile::stocked(state, world);
                if !stored && !spoil && !piled {
                    return ("blocked", Some("missing_materials"));
                }
            }
            match orders.open_build(piece.id).map(by_order) {
                Some(("", Some(why))) => ("blocked", Some(why)),
                _ => ("fill", None),
            }
        }
    }
}

/// **The plan pieces' open orders, indexed once per query** ([`cell_state`]): per piece, its
/// Dig orders (not done) in the orders' list order and its first open Build order, so a cell's
/// order is a lookup rather than a scan of every order.
pub struct PlanOrders<'a> {
    pieces: FxHashMap<u64, PieceOrders<'a>>,
}

#[derive(Default)]
struct PieceOrders<'a> {
    digs: Vec<&'a Designation>,
    build: Option<&'a Designation>,
}

impl<'a> PlanOrders<'a> {
    pub fn of(state: &'a ColonyState) -> Self {
        let mut pieces: FxHashMap<u64, PieceOrders<'a>> = FxHashMap::default();
        for d in &state.designations.list {
            let Some(piece) = d.plan else { continue };
            if d.status == Status::Done {
                continue;
            }
            match &d.kind {
                DesignationKind::Dig { .. } => pieces.entry(piece).or_default().digs.push(d),
                DesignationKind::Build { .. } if d.status == Status::Open => {
                    pieces.entry(piece).or_default().build.get_or_insert(d);
                }
                _ => {}
            }
        }
        PlanOrders { pieces }
    }

    /// Piece `piece`'s first Dig order (not done) that holds cell `c`.
    pub fn dig(&self, piece: u64, c: Cell) -> Option<&'a Designation> {
        self.pieces.get(&piece)?.digs.iter().copied()
            .find(|d| matches!(&d.kind, DesignationKind::Dig { cells } if cells.binary_search(&c).is_ok()))
    }

    /// Piece `piece`'s first open Build order.
    pub fn open_build(&self, piece: u64) -> Option<&'a Designation> {
        self.pieces.get(&piece)?.build
    }
}

/// Whether the plan's own digs will make spoil: a planned cell of soil in the world to dig.
pub fn spoil_coming(state: &ColonyState, world: &VoxelView<'_>) -> bool {
    state.plan.cells().any(|(p, c)| material(world, c.cell) == Material::Soil && work_of(&state.plan, world, p.building.and_then(|b| state.buildings.get(b)), c) == Work::Dig)
}
