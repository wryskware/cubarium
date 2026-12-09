//! **Blueprints as data** (colony P1 §2.6.3; J-DIG-BUILD): the store, the workbench and the
//! shelter as cell templates, read off the knobs (`fauna.settlement.dig.*`), placed as a
//! building record (`crate::buildings`) with its Build designations.
//!
//! - **The shelter**: a room `inner_x × inner_z` cells inside, walls one cell thick on the floor
//!   face's level, `headroom` cells high, a roof one cell thick over the whole outer footprint,
//!   and a doorway in the front wall (the low-z side), centred, `door_width` cells across
//!   (0: the colonist's route disc across plus a cell) and the headroom high, filled with door
//!   cells. Its walls and roof are of one **wall material** (WALL-MATERIALS, Wrysk's Q3: timber,
//!   dressed stone or packed earth; [`plan_with`], or the knob `dig.shelter_wall` through
//!   [`plan`]): each such cell is that material's world material and costs its stock by the
//!   cell's volume ([`wall_cost`]); a door cell costs `dig.door`. Cells already solid where the
//!   template falls (a slope, a bank) are left out: the ground is that part of the wall.
//! - **The store** and **the workbench**: a footprint and, for the store, a capacity
//!   (`store_organic`, `store_cells`; CISTERN-2: no water). They build no cell (their look is MARKS' interim box), so a placed one is
//!   complete at once and a store takes lots from then on.
//!
//! - **The hunter's rack** (STATIONS-A, `crate::stations`): the colonist stands on its origin
//!   face; `stations.rack_cells` timber cells stack one cell behind it (high z), each costing a
//!   timber wall cell's wood. Its look is Wrysk's: the block is an interim stand-in. With no
//!   cell to build (the knob 0, or the cells already solid) it is complete at once.
//!
//! - **The latrine** (LATRINE, `crate::jobs::relieve`): the colonist stands on its origin face
//!   and its waste goes into the soil there (its pit); `latrine.screen_cells` timber cells stack
//!   one cell behind it (high z) as the rack's do, its interim screen. Its look is Wrysk's.
//!
//! - **The cistern** (CISTERN, `fauna.settlement.cistern`). CISTERN-3 (Wrysk, 2026-12-08: an
//!   above-ground open tank "seems kindof off"; "cistern is lined"; a plank lid with an open draw
//!   hatch, "A is fine"): a pit dug into the ground under its floor face, `inner_x × inner_z`
//!   cells inside and `depth` courses deep ([`cistern_inside`], all below that face), lined with
//!   the ship's plastic film: its floor (one course under the inside) and its walls (the cells
//!   beside the inside, course by course; not the corners, which touch no water) are
//!   `Material::Liner` cells, each laid **in place** over the ground cell there (the Build op
//!   expects that ground and the liner cell embodies it; `jobs::build::in_place`), or, where the
//!   ground is open, laid over a cell of supplied spoil. A low kerb of dressed stone, one course
//!   round the whole footprint at ground level, and a lid of timber planks over the inside on the
//!   same course, every cell but the **draw hatch** ([`cistern_hatch`]: the front (low-z) row's
//!   middle cell), finish it. Bedrock or another building's cell where a liner cell falls is left
//!   out (it is sealed, or not ours); kerb and lid cells already solid likewise. The pit itself is
//!   no building cell: [`place`] opens Dig orders for it ([`Blueprint::dig`]), and its Build
//!   orders open once it is dug (`jobs::dig::commit_dig`), so the liner goes onto dug faces. Its
//!   water is the world's own free water in the inside ([`crate::cisterns`]), at most its volume
//!   ([`cistern_capacity_m3`]); it is worked from the ground in front of the hatch
//!   ([`cistern_at`]), where a colonist stands to pour in or draw out through the hatch.
//!
//! **Build order** ([`build_order`]): walls course by course from the floor up, then the roof,
//! then the door, so nothing is built in the air and the doorway stays open to the last.

use cubarium_voxel::{Material, VoxelView};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock, DigBuildConfig, WallMaterial};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};

use crate::buildings::{Building, BuildingKind, SiteCell, SitePart, Store};
use crate::designate::{Designation, DesignationKind};
use crate::stock::{BioFood, Cell, Goods, LotKey};
use crate::{ColonyState, PLACEHOLDER_COLONY};

/// The lot a cost is paid in.
pub fn lot_key(cost: BuildCost) -> LotKey {
    match cost.stock {
        BuildStock::Stone => LotKey::Cells(Material::Rock as u8),
        BuildStock::Spoil => LotKey::Cells(Material::Soil as u8),
        BuildStock::Wood => LotKey::Bio(BioFood::Wood),
    }
}

/// A cost as a cell's need (none when it costs nothing).
fn need(cost: BuildCost) -> Option<(LotKey, f64)> {
    (cost.qty > 0.0).then(|| (lot_key(cost), cost.qty))
}

/// **A planned blueprint**: what [`place`] records. Its cells are sorted by cell, x wrapped.
#[derive(Clone, Debug, PartialEq)]
pub struct Blueprint {
    pub kind: BuildingKind,
    /// The face its record is anchored at (`Building::origin`: where the assignment pass sends a
    /// builder, and its mark): a footprint's low-x, low-z corner; a shelter's doorstep, the
    /// floor face in front of its doorway, which its walls never cover.
    pub origin: Cell,
    pub cells: Vec<SiteCell>,
    /// Where the building is worked from, metres (a store's footprint centre on the floor).
    pub at: [f64; 3],
    /// CISTERN-3: the cells to dig before its cells are built (a cistern's pit: its inside's
    /// cells still solid when it was planned), lowest last. Empty for every other building.
    pub dig: Vec<Cell>,
}

/// **What one wall cell of `wall` costs** (WALL-MATERIALS), in its stock's own unit, before a
/// cells stock is rounded to whole cells: `per_m3` × the cell's volume for wood (organic
/// units), `per_m3` for dug rock or spoil (m³ of dug ground per m³ of wall is cells per cell).
pub fn wall_cost(k: &DigBuildConfig, wall: WallMaterial, voxel_m: f64) -> f64 {
    let per_m3 = k.walls.of(wall).per_m3.max(0.0);
    match wall.stock() {
        BuildStock::Wood => per_m3 * voxel_m * voxel_m * voxel_m,
        BuildStock::Stone | BuildStock::Spoil => per_m3,
    }
}

/// **The need of the `n`-th wall cell of `wall` in a run** (0-based; PLAN-LAYER: a plan piece's
/// cells of one wall material count as one run): its cost as [`WallCosts`] would give it — a
/// cells stock in whole cells summing to the run's rounded total, wood unrounded. None when it
/// costs nothing.
pub fn nth_wall_need(k: &DigBuildConfig, wall: WallMaterial, voxel_m: f64, n: u32) -> Option<(LotKey, f64)> {
    let per_cell = wall_cost(k, wall, voxel_m);
    let qty = match wall.stock() {
        BuildStock::Wood => per_cell,
        BuildStock::Stone | BuildStock::Spoil => (f64::from(n + 1) * per_cell).round() - (f64::from(n) * per_cell).round(),
    };
    need(BuildCost { stock: wall.stock(), qty })
}

/// **A run of wall cells' costs** (WALL-MATERIALS): the `n`-th cell of a cells stock costs
/// the whole cells that bring the run's total to `round(n · per_cell)` (so a 1.36-cell cost
/// is 1, 1, 2, 1, 2, … and any run of cells sums to its rounded total); wood is not rounded.
struct WallCosts {
    stock: BuildStock,
    per_cell: f64,
    sum: f64,
}

impl WallCosts {
    fn next(&mut self) -> f64 {
        let before = self.sum;
        self.sum += self.per_cell;
        match self.stock {
            BuildStock::Wood => self.per_cell,
            BuildStock::Stone | BuildStock::Spoil => self.sum.round() - before.round(),
        }
    }
}

/// The doorway's width in cells: the knob, or the colonist's route disc across plus a cell.
pub fn door_width(config: &FaunaConfig, voxel_m: f64) -> u32 {
    let k = config.settlement.dig.shelter.door_width;
    if k > 0 {
        return k;
    }
    let disc = config.founder(Founder::Colonist).adult_width_m;
    ((disc / voxel_m).ceil() as u32).max(1) + 1
}

/// The grill fits its fieldstone model: a one-course ring around a 3 × 3 open hearth.
const GRILL_WIDTH: i64 = 5;

/// **Plan a blueprint of `kind`** on floor face `origin` in the knobs' shelter wall material
/// (`dig.shelter_wall`): [`plan_with`].
pub fn plan(config: &FaunaConfig, kind: BuildingKind, origin: Cell, view: &VoxelView<'_>) -> Blueprint {
    plan_with(config, kind, origin, view, config.settlement.dig.shelter_wall)
}

/// **Plan a blueprint of `kind`** on floor face `origin` (a support face: its low-x, low-z
/// corner), in `view`'s world, a shelter's walls and roof of `wall`: its cells from the knobs,
/// those already solid left out, x wrapped (z too on a torus), rows past a ring's depth or the height left out.
pub fn plan_with(config: &FaunaConfig, kind: BuildingKind, origin: Cell, view: &VoxelView<'_>, wall: WallMaterial) -> Blueprint {
    let k: DigBuildConfig = config.settlement.dig;
    let wc = view.config;
    let v = wc.voxel_m;
    let wrap = |x: i64| x.rem_euclid(i64::from(wc.width)) as u32;
    let topo = wc.wrap();
    let footprint = |nx: u32, nz: u32| {
        [
            (f64::from(origin[0]) + 0.5 * f64::from(nx)) * v,
            (f64::from(origin[1]) + 1.0) * v,
            (f64::from(origin[2]) + 0.5 * f64::from(nz)) * v,
        ]
    };
    let mut cells: Vec<SiteCell> = Vec::new();
    let mut dig: Vec<Cell> = Vec::new();
    let at;
    let mut anchor = origin;
    match kind {
        BuildingKind::Store => at = footprint(k.store_x.max(1), k.store_z.max(1)),
        BuildingKind::Workbench => at = footprint(k.bench_x.max(1), k.bench_z.max(1)),
        // PLAN-LAYER: a plan building is no template; the plan's sync gives it its cells.
        // DIRT-PILE: nor is a pile's; its cells are piled (`crate::pile`).
        BuildingKind::Plan | BuildingKind::DirtPile => at = footprint(1, 1),
        BuildingKind::HuntersRack | BuildingKind::Latrine => {
            at = footprint(1, 1);
            let timber = WallMaterial::Timber;
            let mut costs = WallCosts { stock: timber.stock(), per_cell: wall_cost(&k, timber, v), sum: 0.0 };
            // LATRINE: its screen stacks behind its pit face as the rack's block does.
            let n = if kind == BuildingKind::Latrine { config.settlement.latrine.screen_cells } else { config.settlement.stations.rack_cells };
            if let Some(z) = topo.z(i64::from(origin[2]) + 1) {
                for dy in 1..=n {
                    let y = origin[1] + dy;
                    if y >= wc.height || view.material_at(i64::from(origin[0]), y, z).is_solid() {
                        continue;
                    }
                    let cost = BuildCost { stock: timber.stock(), qty: costs.next() };
                    cells.push(SiteCell::new([origin[0], y, z], timber.material(), need(cost)));
                }
            }
        }
        BuildingKind::Grill => {
            at = grill_at(origin, wc);
            let y = origin[1] + 1;
            let stone = WallMaterial::Stone;
            let inside = 1..GRILL_WIDTH - 1;
            for dz in 0..GRILL_WIDTH {
                let Some(z) = topo.z(i64::from(origin[2]) + dz) else { continue };
                for dx in 0..GRILL_WIDTH {
                    if inside.contains(&dx) && inside.contains(&dz) { continue; }
                    let x = wrap(i64::from(origin[0]) + dx);
                    if y < wc.height && !view.material_at(i64::from(x), y, z).is_solid() {
                        let need = nth_wall_need(&k, stone, v, cells.len() as u32);
                        cells.push(SiteCell::new([x, y, z], stone.material(), need));
                    }
                }
            }
        }
        BuildingKind::Cistern => {
            let c = config.settlement.cistern;
            let (ix, iz, deep) = (c.inner_x.max(1), c.inner_z.max(1), c.depth.max(1));
            let (ox, oz) = (ix + 2, iz + 2);
            at = cistern_at(config, origin, v);
            let hatch = cistern_hatch(&config.settlement, origin, wc);
            let y0 = i64::from(origin[1]);
            let cell_at = |dx: u32, y: i64, dz: u32| -> Option<Cell> {
                let z = topo.z(i64::from(origin[2]) + i64::from(dz))?;
                (y >= 0 && y < i64::from(wc.height)).then(|| [wrap(i64::from(origin[0]) + i64::from(dx)), y as u32, z])
            };
            let here = |c: Cell| view.material_at(i64::from(c[0]), c[1], c[2]);
            // The liner: its floor under the inside, its walls beside it course by course.
            let spoil = BuildCost { stock: BuildStock::Spoil, qty: 1.0 };
            let liner = |c: Cell, cells: &mut Vec<SiteCell>| {
                let m = here(c);
                if m == Material::Bedrock || m.is_built() {
                    return;
                }
                // Laid in place over the ground, or over a cell of spoil where it is open.
                let cost = if m.is_solid() { None } else { need(spoil) };
                cells.push(SiteCell::new(c, Material::Liner, cost));
            };
            for dz in 1..=iz {
                for dx in 1..=ix {
                    if let Some(c) = cell_at(dx, y0 - i64::from(deep), dz) {
                        liner(c, &mut cells);
                    }
                }
            }
            for y in (y0 - i64::from(deep) + 1)..=y0 {
                for dz in 0..oz {
                    for dx in 0..ox {
                        let side_x = (dx == 0 || dx == ox - 1) && (1..=iz).contains(&dz);
                        let side_z = (dz == 0 || dz == oz - 1) && (1..=ix).contains(&dx);
                        if (side_x || side_z)
                            && let Some(c) = cell_at(dx, y, dz)
                        {
                            liner(c, &mut cells);
                        }
                    }
                }
            }
            // The kerb (the footprint's ring) and the lid (the inside but the hatch), one course
            // on the ground.
            let stone = WallMaterial::Stone;
            let timber = WallMaterial::Timber;
            let mut kerb = WallCosts { stock: stone.stock(), per_cell: wall_cost(&k, stone, v), sum: 0.0 };
            let mut lid = WallCosts { stock: timber.stock(), per_cell: wall_cost(&k, timber, v), sum: 0.0 };
            for dz in 0..oz {
                for dx in 0..ox {
                    let Some(c) = cell_at(dx, y0 + 1, dz) else { continue };
                    if Some(c) == hatch || here(c).is_solid() {
                        continue;
                    }
                    let ring = dx == 0 || dz == 0 || dx == ox - 1 || dz == oz - 1;
                    let (wall, costs) = if ring { (stone, &mut kerb) } else { (timber, &mut lid) };
                    let cost = BuildCost { stock: wall.stock(), qty: costs.next() };
                    cells.push(SiteCell::new(c, wall.material(), need(cost)));
                }
            }
            dig = cistern_inside(&config.settlement, origin, wc).into_iter().filter(|c| { let m = here(*c); m.is_solid() && m != Material::Bedrock }).collect();
            dig.reverse();
        }
        BuildingKind::Shelter => {
            let s = k.shelter;
            let (ox, oz) = (s.inner_x.max(1) + 2, s.inner_z.max(1) + 2);
            let h = s.headroom.max(1);
            let door = door_width(config, v).min(s.inner_x.max(1));
            let door_x0 = 1 + (s.inner_x.max(1) - door) / 2;
            at = footprint(ox, oz);
            // The cell before the door (low z): across the seam on a torus, row 0 on a ring.
            let before = topo.z(i64::from(origin[2]) - 1).unwrap_or(0);
            anchor = [wrap(i64::from(origin[0]) + i64::from(door_x0 + door / 2)), origin[1], before];
            let mut costs = WallCosts { stock: wall.stock(), per_cell: wall_cost(&k, wall, v), sum: 0.0 };
            let mut push = |dx: u32, dy: u32, dz: u32, material: Material| {
                let y = origin[1] + dy;
                // z wraps on a torus; rows past a ring's back are left out.
                let Some(z) = topo.z(i64::from(origin[2]) + i64::from(dz)) else { return };
                if y >= wc.height {
                    return;
                }
                let x = wrap(i64::from(origin[0]) + i64::from(dx));
                if view.material_at(i64::from(x), y, z).is_solid() {
                    return;
                }
                let cost = if material == Material::Door { k.door } else { BuildCost { stock: wall.stock(), qty: costs.next() } };
                cells.push(SiteCell::new([x, y, z], material, need(cost)));
            };
            let walls = wall.material();
            for dz in 0..oz {
                for dx in 0..ox {
                    let edge = dx == 0 || dz == 0 || dx == ox - 1 || dz == oz - 1;
                    if edge {
                        let doorway = dz == 0 && dx >= door_x0 && dx < door_x0 + door;
                        for dy in 1..=h {
                            push(dx, dy, dz, if doorway { Material::Door } else { walls });
                        }
                    }
                    push(dx, h + 1, dz, walls);
                }
            }
        }
    }
    cells.sort_by_key(|c| c.cell);
    cells.dedup_by_key(|c| c.cell);
    Blueprint { kind, origin: anchor, cells, at, dig }
}

/// **Place a planned blueprint** for the placeholder colony: the building record (its cells
/// unbuilt and unsupplied), a store for a store, and `dig.crews` Build designations when it has
/// cells to build (one colonist works each). Its building id. Between ticks only.
pub fn place(fauna: &mut Fauna, bp: Blueprint) -> Result<u64, String> {
    place_at_dots(fauna, bp, None)
}

/// **[`place`] with its Build orders at `dots`** (PLAN-VIEW: the plan view's chosen priority,
/// held to the levels; none: normal), so they never open at another priority first.
pub fn place_at_dots(fauna: &mut Fauna, bp: Blueprint, dots: Option<u8>) -> Result<u64, String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let crews = fauna.config().settlement.dig.crews.max(1);
    let knobs = fauna.config().settlement;
    let tick = fauna.tick();
    let voxel_m = if bp.kind == BuildingKind::Cistern { crate::geometry(fauna)?.voxel_m } else { 0.0 };
    let parts = parts(&knobs, bp.kind, &bp.cells, voxel_m);
    let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
    if bp.cells.windows(2).any(|w| w[0].cell == w[1].cell) {
        return Err("a blueprint lists a cell twice".into());
    }
    let id = state.ids.take();
    let complete = bp.cells.is_empty();
    // CRAFT-SIM: a building with nothing to build needs no parts either.
    let parts = if complete { Vec::new() } else { parts };
    let mut b = Building { id, colony: PLACEHOLDER_COLONY, kind: bp.kind, origin: bp.origin, cells: bp.cells, complete, store: None, craft: Default::default(), parts };
    if bp.kind == BuildingKind::Store {
        let sid = state.ids.take();
        b.store = Some(sid);
        state.stores.0.push(Store { id: sid, colony: PLACEHOLDER_COLONY, building: id, at: bp.at, capacity: knobs.store_organic, capacity_cells: knobs.store_cells, lots: Vec::new() });
    }
    state.buildings.0.push(b);
    // STATIONS-A: a station's building gets its station.
    crate::stations::found(&mut state, id, bp.kind, &knobs);
    let dots = dots.map_or_else(|| knobs.orders.normal_dots(), |n| knobs.orders.dots(n));
    if !bp.dig.is_empty() {
        // CISTERN-3: its pit is dug first, its cells built once it is (`open_build`).
        for k in 0..crews.min(bp.dig.len() as u32) {
            let cells: Vec<Cell> = bp.dig.iter().copied().enumerate().filter(|(i, _)| *i as u32 % crews == k).map(|(_, c)| c).collect();
            let d = state.ids.take();
            state.designations.push(Designation::new(d, DesignationKind::Dig { cells }, tick, dots, crate::designate::Delivery::Instant));
        }
    } else if !complete {
        open_build(&mut state, id, crews, dots, tick);
    }
    Ok(id)
}

/// **CRAFT-SIM: the parts a building of `kind` with these cells needs** (`crate::buildings::SitePart`):
/// a cistern its liner's film, `⌈liner cells × voxel_m² / cistern.film_sheet_m2⌉` sheets (each
/// liner cell lines one face of the pit); a grill its grate, `wood_meat.grate_scrap` pieces of
/// scrap metal. None for any other kind, or a knob of 0. In key order.
pub fn parts(k: &cubarium_voxel_fauna::SettlementConfig, kind: BuildingKind, cells: &[SiteCell], voxel_m: f64) -> Vec<SitePart> {
    let mut out = Vec::new();
    match kind {
        BuildingKind::Cistern => {
            let liner = cells.iter().filter(|c| c.material == Material::Liner).count() as f64;
            let per = k.cistern.film_sheet_m2;
            if per > 0.0 && liner > 0.0 {
                // A hair under a whole sheet's area is that sheet (rounding of voxel_m²).
                let sheets = (liner * voxel_m * voxel_m / per - 1e-9).ceil().max(1.0);
                out.push(SitePart::new(LotKey::Goods(Goods::Film), sheets));
            }
        }
        BuildingKind::Grill if k.wood_meat.grate_scrap > 0 => {
            out.push(SitePart::new(LotKey::Goods(Goods::ScrapMetal), f64::from(k.wood_meat.grate_scrap)));
        }
        _ => {}
    }
    out.sort_by_key(|p| p.need.0);
    out
}

/// **Open building `id`'s Build orders**: `crews` of them at `dots` from `tick` (one colonist
/// works each).
pub(crate) fn open_build(state: &mut ColonyState, id: u64, crews: u32, dots: u8, tick: u64) {
    for _ in 0..crews.max(1) {
        let d = state.ids.take();
        state.designations.push(Designation::new(d, DesignationKind::Build { blueprint: id }, tick, dots, crate::designate::Delivery::Instant));
    }
}

/// **Cancel blueprint `building`** (§2.6.4): every unbuilt cell's supplied stock set down loose
/// at its cell, its unbuilt cells and Build designations dropped. With no cell built the record
/// goes; a part-built one stays as built (complete), keeping its embodied stock. Pending Build
/// ops on it are refused at the flush (`TargetGone`). `voxel_m` is the world's voxel edge (the
/// cells' centres, metres). Between ticks only.
pub fn cancel(fauna: &mut Fauna, building: u64, voxel_m: f64) -> Result<(), String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let k = fauna.config().settlement;
    let g = crate::geometry(fauna)?;
    let wrap = cubarium_voxel::Wrap { width: g.width, depth: g.depth, wrap_z: g.wrap_z };
    let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
    let b = state.buildings.get_mut(building).ok_or_else(|| format!("no building {building}"))?;
    let pit = (b.kind == BuildingKind::Cistern && !b.complete).then_some(b.origin);
    let back = b.take_supplied(voxel_m);
    b.cells.retain(|c| c.built);
    b.complete = true;
    let gone = b.cells.is_empty();
    for (held, at) in back {
        state.put_loose(held, at);
    }
    let ds: Vec<u64> = state
        .designations
        .list
        .iter()
        .filter(|d| match &d.kind {
            DesignationKind::Build { blueprint } => *blueprint == building,
            // CISTERN-3: a cistern's pit orders go with it (`place`).
            DesignationKind::Dig { cells } => {
                pit.is_some_and(|o| cells.iter().all(|c| in_cistern_footprint(&k, o, wrap, c[0], c[2]) && c[1] <= o[1])) && d.status != crate::designate::Status::Done
            }
            _ => false,
        })
        .map(|d| d.id)
        .collect();
    for d in ds {
        state.designations.remove(d);
        state.claims.0.remove(&crate::Target::Designation(d));
    }
    if gone {
        let k = state.buildings.0.binary_search_by_key(&building, |b| b.id).expect("found above");
        state.buildings.0.remove(k);
    }
    Ok(())
}

/// The standing face for cooking, centered one cell in front of the low-z edge.
pub(crate) fn grill_at(origin: Cell, world: &cubarium_voxel::Config) -> [f64; 3] {
    let [x, y, z] = origin;
    let wrap = world.wrap();
    let (x, z) = wrap.step(x, z, GRILL_WIDTH / 2, -1)
        // Alongside the front corner when a ring world's boundary leaves no row in front.
        .unwrap_or_else(|| (wrap.x(i64::from(x) - 1), z));
    let v = world.voxel_m;
    [(f64::from(x) + 0.5) * v, (f64::from(y) + 1.0) * v, (f64::from(z) + 0.5) * v]
}

/// **Where a cistern on floor face `origin` is worked from**, metres: on the ground one cell out
/// from its front (low-z) kerb, in line with its draw hatch ([`cistern_hatch`]), where a colonist
/// stands to pour in or lower its vessel through the hatch. One cell out, so the nearest walking
/// face to it is the ground in front, never the kerb's or the lid's top.
pub fn cistern_at(config: &FaunaConfig, origin: Cell, voxel_m: f64) -> [f64; 3] {
    let ix = config.settlement.cistern.inner_x.max(1);
    let hx = f64::from(origin[0]) + f64::from(1 + ix / 2) + 0.5;
    [hx * voxel_m, (f64::from(origin[1]) + 1.0) * voxel_m, (f64::from(origin[2]) - 1.0) * voxel_m]
}

/// **Where building `b`'s builders are sent** (its Build orders' goal), metres: the face its
/// record is anchored at (`Building::at`: a shelter's doorstep, a station's standing face, a
/// footprint's corner), except a cistern's, which is the ground in front of it ([`cistern_at`]):
/// its anchor is its footprint's corner, under its own kerb.
pub fn site_at(config: &FaunaConfig, b: &Building, voxel_m: f64) -> [f64; 3] {
    match b.kind {
        BuildingKind::Cistern => cistern_at(config, b.origin, voxel_m),
        _ => b.at(voxel_m),
    }
}

/// **A cistern's capacity, m³** (CISTERN-3): its inside's volume, `inner_x × inner_z × depth`
/// cells of `voxel_m` edge.
pub fn cistern_capacity_m3(k: &cubarium_voxel_fauna::SettlementConfig, voxel_m: f64) -> f64 {
    let c = k.cistern;
    f64::from(c.inner_x.max(1)) * f64::from(c.inner_z.max(1)) * f64::from(c.depth.max(1)) * voxel_m.powi(3)
}

/// **A cistern's inside** (CISTERN-3): the cells its water stands in, the pit under its floor
/// face `origin` (inside its liner walls, over its liner floor: `depth` courses, the top one the
/// floor face's own course), in a world of `wc` (x wrapped, z on a torus; courses under the
/// world left out), lowest first (by course, then z, then x).
pub fn cistern_inside(k: &cubarium_voxel_fauna::SettlementConfig, origin: Cell, wc: &cubarium_voxel::Config) -> Vec<Cell> {
    let c = k.cistern;
    let topo = wc.wrap();
    let y0 = i64::from(origin[1]);
    let mut out = Vec::new();
    for y in (y0 - i64::from(c.depth.max(1)) + 1)..=y0 {
        if y < 0 || y >= i64::from(wc.height) {
            continue;
        }
        for dz in 1..=c.inner_z.max(1) {
            let Some(z) = topo.z(i64::from(origin[2]) + i64::from(dz)) else { continue };
            for dx in 1..=c.inner_x.max(1) {
                let x = (i64::from(origin[0]) + i64::from(dx)).rem_euclid(i64::from(wc.width)) as u32;
                out.push([x, y as u32, z]);
            }
        }
    }
    out
}

/// **A cistern's draw hatch** (CISTERN-3): the one lid cell left open, the front (low-z) row's
/// middle cell on the lid's course, through which colonists pour and draw and the player sees the
/// water; `None` when that cell is outside the world.
pub fn cistern_hatch(k: &cubarium_voxel_fauna::SettlementConfig, origin: Cell, wc: &cubarium_voxel::Config) -> Option<Cell> {
    let ix = k.cistern.inner_x.max(1);
    let y = origin[1] + 1;
    let z = wc.wrap().z(i64::from(origin[2]) + 1)?;
    (y < wc.height).then(|| [(i64::from(origin[0]) + i64::from(1 + ix / 2)).rem_euclid(i64::from(wc.width)) as u32, y, z])
}

/// **Whether column `(x, z)` lies in a cistern's footprint** on floor face `origin` (its kerb's
/// ring and everything inside it, x wrapped, z too on a torus).
pub fn in_cistern_footprint(k: &cubarium_voxel_fauna::SettlementConfig, origin: Cell, wrap: cubarium_voxel::Wrap, x: u32, z: u32) -> bool {
    let (ox, oz) = (i64::from(k.cistern.inner_x.max(1) + 2), i64::from(k.cistern.inner_z.max(1) + 2));
    let dx = (i64::from(x) - i64::from(origin[0])).rem_euclid(i64::from(wrap.width));
    let dz = if wrap.wrap_z { (i64::from(z) - i64::from(origin[2])).rem_euclid(i64::from(wrap.depth)) } else { i64::from(z) - i64::from(origin[2]) };
    dx < ox && (0..oz).contains(&dz)
}

/// **Whether cistern `b`'s pit is dug** in `view`: no cell of its inside is still solid.
pub fn cistern_dug(k: &cubarium_voxel_fauna::SettlementConfig, b: &Building, view: &VoxelView<'_>) -> bool {
    cistern_inside(k, b.origin, view.config).into_iter().all(|c| !view.material_at(i64::from(c[0]), c[1], c[2]).is_solid())
}

/// The m³ of free water in `cells` of `view` (free water is a share of the voxel: × its volume).
pub fn water_m3(view: &VoxelView<'_>, cells: &[Cell]) -> f64 {
    let vol = view.config.voxel_m.powi(3);
    cells.iter().map(|c| view.free_at(i64::from(c[0]), c[1], c[2]).max(0.0) * vol).sum()
}

/// **The order a blueprint's cells are built in** (module note): walls course by course
/// (rising y), the roof (its top course) with them by height, the door cells last; ties by
/// `(z, x)`.
pub fn build_order(c: &SiteCell) -> (bool, u32, u32, u32) {
    (c.material == Material::Door, c.cell[1], c.cell[2], c.cell[0])
}

/// Whether blueprint cell `c` may be built now in `view`: a solid cell under it, or a solid cell
/// beside it (a roof course grows in from its walls), never in the air.
pub fn supported(view: &VoxelView<'_>, c: Cell) -> bool {
    let wc = view.config;
    if c[1] == 0 {
        return true;
    }
    if view.material_at(i64::from(c[0]), c[1] - 1, c[2]).is_solid() {
        return true;
    }
    let x = i64::from(c[0]);
    let side = |dx: i64, dz: i64| {
        wc.wrap().z(i64::from(c[2]) + dz).is_some_and(|z| view.material_at(x + dx, c[1], z).is_solid())
    };
    side(1, 0) || side(-1, 0) || side(0, 1) || side(0, -1)
}

/// **Dev op: supply every unbuilt cell of `building` with its cost** (and every part, CRAFT-SIM), granted (booked
/// `granted_in`, cells `cells_granted_in`: a god tool's stock, never gameplay; the cost readout
/// and tests). Between ticks only.
pub fn grant_supply(fauna: &mut Fauna, building: u64) -> Result<u32, String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let flora = cubarium_voxel_flora::FloraConfig::default();
    let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
    let n = state.buildings.get(building).ok_or_else(|| format!("no building {building}"))?.cells.len();
    let mut supplied = 0;
    for k in 0..n {
        let c = &state.buildings.get(building).expect("found").cells[k];
        let (Some((key, qty)), false, None) = (c.need, c.built, c.stock.as_ref()) else { continue };
        let stock = match key {
            LotKey::Cells(m) => crate::Stock::cells(material_of(m), qty.ceil() as u32),
            LotKey::Bio(food) => crate::Stock::bio(food, cubarium_voxel_flora::Taken { organic: qty, mineral: 0.0, energy: 0.0 }),
            _ => continue,
        };
        let t = stock.taken(&flora);
        state.ledger.grant(t);
        if let Some((m, n)) = stock.cell_count() {
            state.ledger.cells_granted_in[m as usize] += u64::from(n);
        }
        let id = state.ids.take();
        state.buildings.get_mut(building).expect("found").cells[k].stock = Some(crate::Held { id, stock });
        supplied += 1;
    }
    // CRAFT-SIM: its parts too (the ship's goods carry no organic matter, mineral or energy).
    let parts = state.buildings.get(building).expect("found").parts.len();
    for k in 0..parts {
        let p = &state.buildings.get(building).expect("found").parts[k];
        let (Some((LotKey::Goods(goods), _)), None) = (p.short(), p.stock.as_ref()) else { continue };
        let count = p.need.1.ceil() as u32;
        let id = state.ids.take();
        state.buildings.get_mut(building).expect("found").parts[k].stock = Some(crate::Held { id, stock: crate::Stock::goods(goods, count) });
        supplied += 1;
    }
    Ok(supplied)
}

/// The material with code `m` (`Material as u8`).
fn material_of(m: u8) -> Material {
    Material::ALL.get(m as usize).copied().unwrap_or(Material::Rock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grill_plans_a_single_stone_course_around_a_clear_hearth() {
        let config = FaunaConfig::default();
        let v = 0.125;
        let world = cubarium_voxel::World::empty(cubarium_voxel::Config {
            width: 16, depth: 16, height: 8, voxel_m: v, ..Default::default()
        });
        let bp = plan(&config, BuildingKind::Grill, [5, 1, 6], &world.view());
        assert_eq!(bp.origin, [5, 1, 6]);
        assert_eq!(bp.at, [7.5 * v, 2.0 * v, 5.5 * v]);
        assert!(bp.dig.is_empty());
        let expected: Vec<_> = (5..10).flat_map(|x| {
            (6..11).filter(move |&z| x == 5 || x == 9 || z == 6 || z == 10).map(move |z| [x, 2, z])
        }).collect();
        assert_eq!(bp.cells.iter().map(|c| c.cell).collect::<Vec<_>>(), expected);
        assert!(bp.cells.iter().all(|c| c.material == Material::StoneWall));
        let cost: f64 = bp.cells.iter().filter_map(|c| c.need).map(|(key, qty)| {
            assert_eq!(key, LotKey::Cells(Material::Rock as u8));
            qty
        }).sum();
        assert_eq!(cost, (16.0 * config.settlement.dig.walls.stone.per_m3).round());
    }
}
