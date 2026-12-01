//! **Covered dirt piles** (DIRT-PILE; Wrysk, 2026-10-25: "gonna need a dirt or stone pile ... i
//! think it should be a specific dirt pile look. like the idea is that its easy to take from. but
//! also it can just be a pile ... a dump is uncovered and a dirt pile they cover so that stuff wont
//! grow and it doesnt get soggy ... if soil goes in a dump, plants could grow there";
//! `design/dirt-pile-2026-10-25.md`).
//!
//! A **dump** stays uncovered: dumped dirt is ordinary soil, rain soaks it, plants spread onto it.
//! A **pile** is covered: its cells are [`Material::DirtPile`], sealed (no pore water, no
//! infiltration: rain runs off), built (plants never root or seed on, in or against it), solid and
//! walkable on top like soil. Stone keeps going to the stores.
//!
//! **The record** ([`Pile`]): a colony building ([`BuildingKind::DirtPile`]) whose cells are the
//! pile's piled cells, each built, its **embodied stock** the spoil parcel that went in (with the
//! life riding in it, kept dormant: the covered face's life too), plus the pile's own footprint
//! (`cols` square from its low corner, on flat dry ground) and its slope (`rise`, frozen when
//! placed). Its building stays complete (every cell it lists is piled), so no build machinery
//! sees work in it.
//!
//! **The heap** ([`level_max`]): a cell `k` levels up from the pile's first row stands only where
//! its column is at least `k / rise` cells in from the footprint's edge, so the heap is a
//! stepped cone and never overhangs. It rises **bottom up**: the next cells to pile are the
//! lowest level with room, most central first ([`fill_cells`]); a cell is taken off the **top**:
//! the highest, outermost first, the reverse ([`take_cell`]). Each piled cell stands on the
//! ground or on a piled cell, so nothing floats.
//!
//! **Spare dirt's order** (`jobs::dig::dump_from`): the plan's soil fills, then marked Dump
//! cells, then a pile with room, then set down loose.
//!
//! **Taking** (`jobs::build`): a fill short of soil (a plan soil fill, an earth wall) takes from a
//! pile first: a colonist walks to the pile, works `pile.take_s` at the top cell (a `Dig` op on
//! it), and carries the returned spoil like any; then from a store holding soil; then it waits
//! for spoil from the digs. `plan::cell_state` counts pile stock, so a fill with a stocked pile is
//! not `missing_materials`.
//!
//! **Mass.** Piling a cell books it `cells_built` (`DirtPile`): one cell of the carried spoil
//! becomes the cell's embodied stock, so the colony still holds that soil; taking it books it
//! `cells_unbuilt` and hands that stock back. A pile cell gone from the world by anything else (a
//! sculpt, the map editor) is reconciled as dismantled ([`upkeep`]): its embodied stock set down
//! loose there, booked out of the world. Nothing is made or lost.
//!
//! **Placement** ([`upkeep`]): no pile until spare dirt needs one (spoil in hands or loose, no
//! pile with room, no free plan soil fill, no open dump cell); then the colony places one
//! beside its first store, on the nearest clear flat dry footprint within `pile.search_m` (no
//! building, plan cell, order cell, other pile or water within `pile.gap_m`), and another beside
//! it when full, up to `pile.max_piles`. A failed search waits `pile.retry_s`. The dev and player
//! op [`place_at`] (`edit {"colony": {"op": "pile", "at": …}}`) puts one where it is told.
//!
//! The look is Wrysk's: the renderer gives the material one flat placeholder cover colour.

use cubarium_voxel::{Material, VoxelView};
use cubarium_voxel_fauna::{Animal, Fauna, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::Site;
use serde::{Deserialize, Serialize};

use crate::boundary::{Ctx, Frozen, Seat};
use crate::buildings::{Building, BuildingKind, SiteCell};
use crate::designate::{DesignationKind, Status};
use crate::jobs::dig::{stand_for, Stand};
use crate::stock::{Cell, Held, Item, Stock};
use crate::{ColonyState, PLACEHOLDER_COLONY};

/// **One covered dirt pile** (module note).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pile {
    pub id: u64,
    pub colony: u64,
    /// Its building ([`BuildingKind::DirtPile`]): the piled cells and their embodied stock.
    pub building: u64,
    /// Its footprint's low corner, on the pile's first row (the row above the ground).
    pub origin: Cell,
    /// Its footprint's edge, cells (a square, x wrapped, z on a torus).
    pub cols: u32,
    /// Its slope, rise per run, as placed ([`level_max`]).
    pub rise: f64,
}

impl Pile {
    /// The highest level (0: the first row) its column `(i, j)` of the footprint holds.
    pub fn level_max(&self, i: u32, j: u32) -> u32 {
        level_max(self.cols, self.rise, i, j)
    }

    /// Every cell the heap may hold, piled or not.
    pub fn capacity(&self) -> u32 {
        (0..self.cols).flat_map(|i| (0..self.cols).map(move |j| (i, j))).map(|(i, j)| self.level_max(i, j) + 1).sum()
    }

    /// Cell `c`'s place in the heap, `(i, j, k)` (column offsets and level), if the heap may
    /// hold it in a world of `width` × `depth` (`wrap_z`: z wraps).
    pub fn slot(&self, c: Cell, width: u32, depth: u32, wrap_z: bool) -> Option<(u32, u32, u32)> {
        let i = (i64::from(c[0]) - i64::from(self.origin[0])).rem_euclid(i64::from(width.max(1)));
        let j = if wrap_z { (i64::from(c[2]) - i64::from(self.origin[2])).rem_euclid(i64::from(depth.max(1))) } else { i64::from(c[2]) - i64::from(self.origin[2]) };
        let k = i64::from(c[1]) - i64::from(self.origin[1]);
        let n = i64::from(self.cols);
        if !(0..n).contains(&i) || !(0..n).contains(&j) || k < 0 {
            return None;
        }
        let (i, j, k) = (i as u32, j as u32, k as u32);
        (k <= self.level_max(i, j)).then_some((i, j, k))
    }

    /// The cell of heap place `(i, j, k)` in a world of `width` × `depth`.
    pub fn cell(&self, i: u32, j: u32, k: u32, width: u32, depth: u32) -> Cell {
        [(self.origin[0] + i) % width.max(1), self.origin[1] + k, (self.origin[2] + j) % depth.max(1)]
    }

    /// Every cell of the heap, `(cell, (i, j, k))`, in heap order ([`rank`]): lowest first,
    /// most central first.
    pub fn heap(&self, width: u32, depth: u32) -> Vec<(Cell, (u32, u32, u32))> {
        let mut out = Vec::new();
        for i in 0..self.cols {
            for j in 0..self.cols {
                for k in 0..=self.level_max(i, j) {
                    out.push((self.cell(i, j, k, width, depth), (i, j, k)));
                }
            }
        }
        out.sort_by_key(|&(c, p)| (rank(self.cols, p), c));
        out
    }

    /// The centre of its footprint at its first row, metres.
    pub fn centre(&self, voxel_m: f64, width: u32) -> [f64; 3] {
        let half = f64::from(self.cols) / 2.0;
        let x = (f64::from(self.origin[0]) + half).rem_euclid(f64::from(width.max(1)));
        [x * voxel_m, f64::from(self.origin[1]) * voxel_m, (f64::from(self.origin[2]) + half) * voxel_m]
    }
}

/// **The heap's slope rule** (module note): column `(i, j)` of a `cols`-square footprint is
/// `inset = min(i, j, cols-1-i, cols-1-j)` cells in from its edge, and holds levels `k` with
/// `k <= inset × rise`.
pub fn level_max(cols: u32, rise: f64, i: u32, j: u32) -> u32 {
    let last = cols.saturating_sub(1);
    let inset = i.min(j).min(last.saturating_sub(i)).min(last.saturating_sub(j));
    (f64::from(inset) * rise.max(0.0) + 1e-9).floor() as u32
}

/// **A heap place's order**: its level, then its (doubled, squared) distance from the
/// footprint's centre. Piled in rising order, taken in falling.
pub fn rank(cols: u32, (i, j, k): (u32, u32, u32)) -> (u32, u64) {
    let d = |a: u32| (2 * i64::from(a) - (i64::from(cols) - 1)).unsigned_abs();
    (k, d(i) * d(i) + d(j) * d(j))
}

/// The piles, by id (in [`ColonyState`]; saved), and the placement's retry clock (not saved).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Piles {
    pub list: Vec<Pile>,
    /// The tick before which a placement that found no footprint does not look again.
    #[serde(skip)]
    pub next_try: u64,
}

impl PartialEq for Piles {
    /// The piles alone (the retry clock is derived).
    fn eq(&self, other: &Piles) -> bool {
        self.list == other.list
    }
}

impl Piles {
    pub fn get(&self, id: u64) -> Option<&Pile> {
        self.list.binary_search_by_key(&id, |p| p.id).ok().map(|k| &self.list[k])
    }

    /// The pile whose building is `building`.
    pub fn of_building(&self, building: u64) -> Option<&Pile> {
        self.list.iter().find(|p| p.building == building)
    }
}

/// The pile a building's cell `c` belongs to (its heap may hold it), if any, and its building.
pub fn pile_at<'a>(state: &'a ColonyState, world: &VoxelView<'_>, c: Cell) -> Option<(&'a Pile, &'a Building)> {
    let wc = world.config;
    state.piles.list.iter().find_map(|p| {
        p.slot(c, wc.width, wc.depth, wc.wrap().wrap_z)?;
        Some((p, state.buildings.get(p.building)?))
    })
}

/// Cells piled on `pile` (its building's cells).
fn piled(state: &ColonyState, pile: &Pile) -> usize {
    state.buildings.get(pile.building).map_or(0, |b| b.cells.len())
}

/// Whether `pile` has room for another cell.
pub fn has_room(state: &ColonyState, pile: &Pile) -> bool {
    (piled(state, pile) as u32) < pile.capacity()
}

/// Whether heap cell `c` is free to pile now in `world`: air, no standing water, solid under it,
/// no op pending on it.
fn free_to_pile(state: &ColonyState, world: &VoxelView<'_>, c: Cell) -> bool {
    let wc = world.config;
    if c[1] == 0 || c[1] >= wc.height || c[2] >= wc.depth || state.pending.by_cell.contains_key(&c) {
        return false;
    }
    let (x, y, z) = (i64::from(c[0]), c[1], c[2]);
    !world.material_at(x, y, z).is_solid() && world.free_at(x, y, z) <= 0.0 && world.material_at(x, y - 1, z).is_solid()
}

/// **The cells to pile next** (module note), for a body of colonist `body`: of the first pile
/// (by id) with a free cell, its lowest, most central free cells that have a standing face clear
/// of them, each with that face. Empty: no pile has a cell to take spoil now.
pub(crate) fn fill_cells(f: &Frozen<'_>, body: &Animal) -> Vec<(Cell, Site)> {
    let wc = f.world.config;
    for p in &f.state.piles.list {
        let heap = p.heap(wc.width, wc.depth);
        let mut k = 0;
        while k < heap.len() {
            let r = rank(p.cols, heap[k].1);
            let mut out = Vec::new();
            while k < heap.len() && rank(p.cols, heap[k].1) == r {
                let c = heap[k].0;
                k += 1;
                if !free_to_pile(f.state, &f.world, c) {
                    continue;
                }
                if let Some(site) = stand_for(f, body, c, Stand::Fill, &|_| false) {
                    out.push((c, site));
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    Vec::new()
}

/// Whether piled cell `c` is on its heap's top now: nothing solid above it, no op pending on it.
fn on_top(state: &ColonyState, world: &VoxelView<'_>, c: Cell) -> bool {
    let wc = world.config;
    let above = c[1] + 1 < wc.height && world.material_at(i64::from(c[0]), c[1] + 1, c[2]).is_solid();
    !above && !state.pending.by_cell.contains_key(&c) && world.material_at(i64::from(c[0]), c[1], c[2]) == Material::DirtPile
}

/// Whether any pile holds a cell to take now (piled, on its top).
pub fn stocked(state: &ColonyState, world: &VoxelView<'_>) -> bool {
    state.piles.list.iter().filter_map(|p| state.buildings.get(p.building)).any(|b| b.cells.iter().any(|c| c.built && on_top(state, world, c.cell)))
}

/// **The pile cell to take next** for `body` (module note): of every pile's top cells, the
/// highest, outermost first (nearest pile first: by the body's distance to its centre), the
/// first with a standing face in reach, with that face.
pub(crate) fn take_cell(f: &Frozen<'_>, body: &Animal) -> Option<(Cell, Site)> {
    let wc = f.world.config;
    let mut piles: Vec<(f64, &Pile)> = f
        .state
        .piles
        .list
        .iter()
        .map(|p| {
            let c = p.centre(f.voxel_m, wc.width);
            let (dx, dz) = crate::route::wrapped(body.pose.x, body.pose.z, c[0], c[2], f.wrap);
            (dx.hypot(dz), p)
        })
        .collect();
    piles.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.id.cmp(&b.1.id)));
    for (_, p) in piles {
        let Some(b) = f.state.buildings.get(p.building) else { continue };
        let mut top: Vec<((u32, u64), Cell)> = b
            .cells
            .iter()
            .filter(|c| c.built && on_top(f.state, &f.world, c.cell))
            .filter_map(|c| p.slot(c.cell, wc.width, wc.depth, wc.wrap().wrap_z).map(|s| (rank(p.cols, s), c.cell)))
            .collect();
        top.sort_by(|a, b| b.cmp(a));
        if let Some(found) = top.into_iter().find_map(|(_, c)| stand_for(f, body, c, Stand::Dig, &|_| false).map(|s| (c, s))) {
            return Some(found);
        }
    }
    None
}

// ------------------------------------------------------------------ placement

/// **Whether the colony needs a pile now** (module note): spoil in a colonist's hands or loose,
/// no pile with room, no unbuilt plan soil fill waiting for spoil, no open Dump cell of air.
fn needs_pile(world: &VoxelView<'_>, seats: &[Seat], state: &ColonyState) -> bool {
    let spoil = |s: &Stock| s.item() == Item::Spoil && s.cell_count().is_some_and(|(_, n)| n >= 1);
    let spare = seats.iter().any(|s| s.carry.load.as_ref().is_some_and(|h| spoil(&h.stock))) || state.items.0.iter().any(|i| spoil(&i.stock.stock));
    if !spare || state.piles.list.iter().any(|p| has_room(state, p)) {
        return false;
    }
    let air = |c: &Cell| !world.material_at(i64::from(c[0]), c[1], c[2]).is_solid();
    let fills = state
        .buildings
        .0
        .iter()
        .filter(|b| b.kind == BuildingKind::Plan && !b.complete)
        .flat_map(|b| b.cells.iter())
        .any(|c| !c.built && c.material == Material::Soil && c.stock.is_none() && air(&c.cell));
    let dumps = state.designations.list.iter().any(|d| d.status != Status::Done && matches!(&d.kind, DesignationKind::Dump { cells } if cells.iter().any(air)));
    !fills && !dumps
}

/// A pile's footprint edge in cells for `knobs` at `voxel_m` (whole cells, at least one).
pub fn cols_of(knobs: &SettlementConfig, voxel_m: f64) -> u32 {
    ((knobs.pile.footprint_m / voxel_m.max(1e-9)).round() as u32).max(1)
}

/// Columns kept clear of a footprint: every building's cells and origin, every pile's
/// footprint, every planned cell's and every open order's cell's column.
fn taken_columns(state: &ColonyState, width: u32, depth: u32) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for b in &state.buildings.0 {
        out.push((b.origin[0], b.origin[2]));
        out.extend(b.cells.iter().map(|c| (c.cell[0], c.cell[2])));
    }
    for p in &state.piles.list {
        for i in 0..p.cols {
            for j in 0..p.cols {
                out.push(((p.origin[0] + i) % width.max(1), (p.origin[2] + j) % depth.max(1)));
            }
        }
    }
    for (_, c) in state.plan.cells() {
        out.push((c.cell[0], c.cell[2]));
    }
    for d in state.designations.list.iter().filter(|d| d.status != Status::Done) {
        if let DesignationKind::Dig { cells } | DesignationKind::Dump { cells } = &d.kind {
            out.extend(cells.iter().map(|c| (c[0], c[2])));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// **Whether a `cols`-square footprint with its low corner at column `(x0, z0)` is clear, flat
/// and dry in `world`** (module note): every column's top solid at one height `top`, natural
/// ground (soil or rock) on top, no standing water over it, every heap cell above it air, and no
/// `taken` column within `gap` cells. Its first row (`top + 1`).
fn footprint_ok(world: &VoxelView<'_>, x0: i64, z0: i64, cols: u32, rise: f64, gap: u32, taken: &[(u32, u32)]) -> Option<u32> {
    let wc = world.config;
    let wrap = wc.wrap();
    let width = i64::from(wc.width.max(1));
    let col = |dx: i64, dz: i64| -> Option<(u32, u32)> { Some(((x0 + dx).rem_euclid(width) as u32, wrap.z(z0 + dz)?)) };
    // The walkway: no taken column within `gap` of the footprint (Chebyshev, wrapped).
    let n = i64::from(cols);
    let g = i64::from(gap);
    for &(tx, tz) in taken {
        let dx = (i64::from(tx) - x0).rem_euclid(width);
        let dx = if dx >= width - g { dx - width } else { dx };
        let dz = if wrap.wrap_z { let d = (i64::from(tz) - z0).rem_euclid(i64::from(wc.depth.max(1))); if d >= i64::from(wc.depth) - g { d - i64::from(wc.depth) } else { d } } else { i64::from(tz) - z0 };
        if dx >= -g && dx < n + g && dz >= -g && dz < n + g {
            return None;
        }
    }
    let mut row: Option<u32> = None;
    for i in 0..cols {
        for j in 0..cols {
            let (x, z) = col(i64::from(i), i64::from(j))?;
            let top = surface_y(world, i64::from(x), z)?;
            if row.is_some_and(|r| r != top + 1) {
                return None;
            }
            row = Some(top + 1);
            let ground = world.material_at(i64::from(x), top, z);
            if !matches!(ground, Material::Soil | Material::Rock) {
                return None;
            }
            let k_max = level_max(cols, rise, i, j);
            if top + 1 + k_max >= wc.height {
                return None;
            }
            for k in 0..=k_max {
                let y = top + 1 + k;
                if world.material_at(i64::from(x), y, z).is_solid() || world.free_at(i64::from(x), y, z) > 0.0 {
                    return None;
                }
            }
        }
    }
    row
}

/// **[`VoxelView::surface_y`] off column `(x, z)`'s solid bits** (TICK-TAIL-2): its top cell
/// when that is solid, else its highest support face, which is its highest solid. The scan
/// reads `material_at` row by row from the top of the world; the pile search asks the first
/// column of every corner within `pile.search_m` (World 5 tick 162729: 7,213 corners, 12 ms on
/// one tick). The boundary's view is the live world's, whose bits the animals' support
/// queries read all tick; debug builds check each answer against the scan.
fn surface_y(world: &VoxelView<'_>, x: i64, z: u32) -> Option<u32> {
    let h = world.config.height;
    if h == 0 {
        return None;
    }
    let top = if world.is_solid(x, h - 1, z) { Some(h - 1) } else { world.highest_support_in(x, z, 0, h.saturating_sub(2)) };
    debug_assert_eq!(top, world.surface_y(x, z), "TICK-TAIL-2: column ({x}, {z})'s surface off its bits");
    top
}

/// **The nearest clear flat footprint to column `(cx, cz)`** within `pile.search_m` (module
/// note): its low corner and first row. By the (wrapped) distance from the footprint's centre to
/// the column, ties by corner.
fn find_footprint(world: &VoxelView<'_>, knobs: &SettlementConfig, state: &ColonyState, cx: u32, cz: u32) -> Option<Cell> {
    let wc = world.config;
    let v = wc.voxel_m;
    let cols = cols_of(knobs, v);
    let gap = (knobs.pile.gap_m.max(0.0) / v).ceil() as u32;
    let r = (knobs.pile.search_m.max(0.0) / v).ceil() as i64;
    let taken = taken_columns(state, wc.width, wc.depth);
    let half = i64::from(cols) / 2;
    let mut corners: Vec<(i64, i64, i64)> = Vec::new();
    for dz in -r..=r {
        for dx in -r..=r {
            if dx * dx + dz * dz > r * r {
                continue;
            }
            corners.push((dx * dx + dz * dz, dx, dz));
        }
    }
    corners.sort_unstable();
    let width = i64::from(wc.width.max(1));
    for (_, dx, dz) in corners {
        // The footprint centred on the column offset (dx, dz) from (cx, cz).
        let x0 = (i64::from(cx) + dx - half).rem_euclid(width);
        let Some(z0) = wc.wrap().z(i64::from(cz) + dz - half) else { continue };
        if !wc.wrap().wrap_z && i64::from(z0) + i64::from(cols) > i64::from(wc.depth) {
            continue;
        }
        if let Some(row) = footprint_ok(world, x0, i64::from(z0), cols, knobs.pile.rise, gap, &taken) {
            return Some([x0 as u32, row, z0]);
        }
    }
    None
}

/// A new pile with its footprint's low corner and first row at `origin`, and its building.
fn found(state: &mut ColonyState, knobs: &SettlementConfig, voxel_m: f64, origin: Cell) -> u64 {
    let cols = cols_of(knobs, voxel_m);
    let b = state.ids.take();
    let id = state.ids.take();
    let pile = Pile { id, colony: PLACEHOLDER_COLONY, building: b, origin, cols, rise: knobs.pile.rise.max(0.0) };
    // The building's origin: the ground cell under the footprint's centre.
    let ground = [origin[0] + cols / 2, origin[1].saturating_sub(1), origin[2] + cols / 2];
    state.buildings.0.push(Building { id: b, colony: PLACEHOLDER_COLONY, kind: BuildingKind::DirtPile, origin: ground, cells: Vec::new(), complete: true, store: None });
    state.buildings.0.sort_by_key(|b| b.id);
    state.piles.list.push(pile);
    state.piles.list.sort_by_key(|p| p.id);
    id
}

/// A pile building's cells whose world cell is no longer the pile's material (a sculpt, the map
/// editor): dismantled, their embodied stock set down loose on the cell, booked out of the world.
fn reconcile(world: &VoxelView<'_>, state: &mut ColonyState) {
    let voxel_m = world.config.voxel_m;
    let mut loose: Vec<(Held, [f64; 3])> = Vec::new();
    for p in &state.piles.list {
        let Some(b) = state.buildings.get_mut(p.building) else { continue };
        b.cells.retain_mut(|sc| {
            if world.material_at(i64::from(sc.cell[0]), sc.cell[1], sc.cell[2]) == Material::DirtPile {
                return true;
            }
            state.ledger.cells_unbuilt[Material::DirtPile as usize] += 1;
            state.ledger.world_delta[Material::DirtPile as usize] -= 1;
            if let Some(h) = sc.stock.take() {
                let [x, y, z] = sc.cell;
                loose.push((h, [(f64::from(x) + 0.5) * voxel_m, f64::from(y) * voxel_m, (f64::from(z) + 0.5) * voxel_m]));
            }
            false
        });
        b.complete = true;
    }
    for (h, at) in loose {
        state.put_loose(h, at);
    }
}

/// **The piles' serial step** of the colony boundary, after the plan's (module note): pile cells
/// the world lost reconciled; a new pile placed when spare dirt needs one.
pub(crate) fn upkeep(cx: &Ctx<'_>, seats: &[Seat], state: &mut ColonyState) {
    if !state.piles.list.is_empty() {
        reconcile(&cx.world, state);
    }
    let knobs = cx.knobs;
    if state.piles.list.len() >= knobs.pile.max_piles as usize || cx.tick < state.piles.next_try || !needs_pile(&cx.world, seats, state) {
        return;
    }
    // Beside the first store, or beside the newest pile when there is one.
    let near = match state.piles.list.last() {
        Some(p) => Some([p.origin[0] + p.cols / 2, p.origin[2] + p.cols / 2]),
        None => state.stores.0.first().and_then(|s| state.buildings.get(s.building)).map(|b| [b.origin[0], b.origin[2]]),
    };
    let spot = near.and_then(|[x, z]| find_footprint(&cx.world, knobs, state, x, z));
    match spot {
        Some(origin) => {
            found(state, knobs, cx.voxel_m, origin);
        }
        None => state.piles.next_try = cx.tick + SettlementConfig::ticks(knobs.pile.retry_s, TICK_HZ).max(1),
    }
}

/// **Place a pile with its footprint centred on column `(x, z)`** (the player and dev op,
/// `edit {"colony": {"op": "pile", "at": [x, y, z]}}`; `y` is ignored: the pile sits on the
/// column's surface): its footprint must be clear, flat and dry as the colony's own placement
/// asks. Its id. Between ticks only.
pub fn place_at(fauna: &mut Fauna, world: &VoxelView<'_>, x: u32, z: u32) -> Result<u64, String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let wc = world.config;
    // Player input must name an existing column, even on a torus.
    if x >= wc.width || cubarium_voxel::Wrap::ring(wc.width, wc.depth).z(i64::from(z)).is_none() {
        return Err(format!("pile column ({x}, {z}) is outside the world"));
    }
    let knobs = fauna.config().settlement;
    let cols = cols_of(&knobs, wc.voxel_m);
    let gap = (knobs.pile.gap_m.max(0.0) / wc.voxel_m).ceil() as u32;
    let half = i64::from(cols) / 2;
    let x0 = (i64::from(x) - half).rem_euclid(i64::from(wc.width.max(1)));
    let z0 = wc.wrap().z(i64::from(z) - half).ok_or("the pile's footprint runs past the world's edge")?;
    if !wc.wrap().wrap_z && i64::from(z0) + i64::from(cols) > i64::from(wc.depth) {
        return Err("the pile's footprint runs past the world's edge".into());
    }
    let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
    let taken = taken_columns(&state, wc.width, wc.depth);
    let row = footprint_ok(world, x0, i64::from(z0), cols, knobs.pile.rise, gap, &taken).ok_or("no clear, flat, dry footprint there")?;
    Ok(found(&mut state, &knobs, wc.voxel_m, [x0 as u32, row, z0]))
}

/// **A piled cell's record**: built, of the pile's material, its embodied stock `stock`.
pub(crate) fn piled_cell(cell: Cell, stock: Held) -> SiteCell {
    SiteCell { built: true, stock: Some(stock), ..SiteCell::new(cell, Material::DirtPile, None) }
}

/// **What `job` is doing at a pile** (DIRT-PILE, the colonist row's `doing`): `"piling"` when it
/// carries spoil to a pile's heap cell, `"taking"` when it takes a cell off a pile; `None`
/// otherwise. `wrap`: the world's.
pub fn doing(state: &ColonyState, job: &crate::jobs::Job, wrap: cubarium_voxel::Wrap) -> Option<&'static str> {
    match job.dest? {
        crate::jobs::Dest::Pile(_) => Some("taking"),
        crate::jobs::Dest::Dump(c) if state.piles.list.iter().any(|p| p.slot(c, wrap.width, wrap.depth, wrap.wrap_z).is_some()) => Some("piling"),
        _ => None,
    }
}

/// **A pile's rows for the AI** (`query("colony")`'s `piles`): its id, building, its
/// footprint's centre (metres, on its first row) and footprint, the cells piled and the cells it
/// may hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PileRow {
    pub id: u64,
    pub building: u64,
    pub at: [f64; 3],
    pub origin: [u32; 3],
    pub cols: u32,
    pub piled: u32,
    pub capacity: u32,
}

/// Every pile's row, by id, in a world of `width` columns of `voxel_m`.
pub fn rows(state: &ColonyState, voxel_m: f64, width: u32) -> Vec<PileRow> {
    state.piles.list.iter().map(|p| PileRow { id: p.id, building: p.building, at: p.centre(voxel_m, width), origin: p.origin, cols: p.cols, piled: piled(state, p) as u32, capacity: p.capacity() }).collect()
}

#[cfg(test)]
#[path = "pile_surface_indep_tests.rs"]
mod pile_surface_indep_tests;
