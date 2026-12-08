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
//! - **The cistern** (CISTERN, `fauna.settlement.cistern`): an open-topped stone tank. CISTERN-2:
//!   a stone floor of `inner_x × inner_z` dressed-stone cells laid on the ground (the first
//!   course; soil under open water would drink it), walled by one ring of dressed-stone cells
//!   `depth` courses high, with no roof and no door; each cell costs a stone wall cell's stone
//!   ([`wall_cost`]). Cells already solid where it falls are left out, as a shelter's are (solid
//!   ground there is that part of the tank). Its inside ([`cistern_inside`]), `inner_x × inner_z
//!   × (depth − 1)` cells over the floor, holds the world's own free water ([`crate::cisterns`]), at
//!   most its volume ([`cistern_capacity_m3`]); it is worked from the ground in front of its
//!   front (low-z) wall's middle ([`cistern_at`]), where a colonist stands to pour over the rim
//!   or reach in to drink.
//!
//! **Build order** ([`build_order`]): walls course by course from the floor up, then the roof,
//! then the door, so nothing is built in the air and the doorway stays open to the last.

use cubarium_voxel::{Material, VoxelView};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock, DigBuildConfig, WallMaterial};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};

use crate::buildings::{Building, BuildingKind, SiteCell, Store};
use crate::designate::{Designation, DesignationKind};
use crate::stock::{BioFood, Cell, LotKey};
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
    /// Where its store is worked from, metres (a store's footprint centre on the floor).
    pub at: [f64; 3],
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
        BuildingKind::Cistern => {
            let c = config.settlement.cistern;
            let (ix, iz) = (c.inner_x.max(1), c.inner_z.max(1));
            let (ox, oz) = (ix + 2, iz + 2);
            at = cistern_at(config, origin, v);
            let stone = WallMaterial::Stone;
            let mut costs = WallCosts { stock: stone.stock(), per_cell: wall_cost(&k, stone, v), sum: 0.0 };
            // CISTERN-2: the floor (the inside's footprint, the first course) and the ring,
            // `depth` courses: the water stands `depth - 1` cells deep over the floor.
            for dy in 1..=c.depth.max(2) {
                let y = origin[1] + dy;
                if y >= wc.height {
                    break;
                }
                for dz in 0..oz {
                    let Some(z) = topo.z(i64::from(origin[2]) + i64::from(dz)) else { continue };
                    for dx in 0..ox {
                        let ring = dx == 0 || dz == 0 || dx == ox - 1 || dz == oz - 1;
                        if !ring && dy != 1 {
                            continue;
                        }
                        let x = wrap(i64::from(origin[0]) + i64::from(dx));
                        if view.material_at(i64::from(x), y, z).is_solid() {
                            continue;
                        }
                        let cost = BuildCost { stock: stone.stock(), qty: costs.next() };
                        cells.push(SiteCell::new([x, y, z], stone.material(), need(cost)));
                    }
                }
            }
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
    Blueprint { kind, origin: anchor, cells, at }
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
    let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
    if bp.cells.windows(2).any(|w| w[0].cell == w[1].cell) {
        return Err("a blueprint lists a cell twice".into());
    }
    let id = state.ids.take();
    let complete = bp.cells.is_empty();
    let mut b = Building { id, colony: PLACEHOLDER_COLONY, kind: bp.kind, origin: bp.origin, cells: bp.cells, complete, store: None };
    if bp.kind == BuildingKind::Store {
        let sid = state.ids.take();
        b.store = Some(sid);
        state.stores.0.push(Store { id: sid, colony: PLACEHOLDER_COLONY, building: id, at: bp.at, capacity: knobs.store_organic, capacity_cells: knobs.store_cells, lots: Vec::new() });
    }
    state.buildings.0.push(b);
    // STATIONS-A: a station's building gets its station.
    crate::stations::found(&mut state, id, bp.kind, &knobs);
    if !complete {
        for _ in 0..crews {
            let d = state.ids.take();
            let dots = dots.map_or_else(|| knobs.orders.normal_dots(), |n| knobs.orders.dots(n));
            state.designations.push(Designation::new(d, DesignationKind::Build { blueprint: id }, tick, dots, crate::designate::Delivery::Instant));
        }
    }
    Ok(id)
}

/// **Cancel blueprint `building`** (§2.6.4): every unbuilt cell's supplied stock set down loose
/// at its cell, its unbuilt cells and Build designations dropped. With no cell built the record
/// goes; a part-built one stays as built (complete), keeping its embodied stock. Pending Build
/// ops on it are refused at the flush (`TargetGone`). `voxel_m` is the world's voxel edge (the
/// cells' centres, metres). Between ticks only.
pub fn cancel(fauna: &mut Fauna, building: u64, voxel_m: f64) -> Result<(), String> {
    crate::install(fauna).map_err(|e| format!("{e:#}"))?;
    let mut state = fauna.ecs_mut().resource_mut::<ColonyState>();
    let b = state.buildings.get_mut(building).ok_or_else(|| format!("no building {building}"))?;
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
        .filter(|d| matches!(d.kind, DesignationKind::Build { blueprint } if blueprint == building))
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

/// **Where a cistern on floor face `origin` is worked from**, metres: on the floor one cell out
/// from the middle of its front (low-z) wall, where a colonist stands to pour over the rim. One
/// cell out, so the nearest walking face to it is the ground in front, never the wall's top.
pub fn cistern_at(config: &FaunaConfig, origin: Cell, voxel_m: f64) -> [f64; 3] {
    let ox = config.settlement.cistern.inner_x.max(1) + 2;
    [(f64::from(origin[0]) + 0.5 * f64::from(ox)) * voxel_m, (f64::from(origin[1]) + 1.0) * voxel_m, (f64::from(origin[2]) - 1.0) * voxel_m]
}

/// **Where building `b`'s builders are sent** (its Build orders' goal), metres: the face its
/// record is anchored at (`Building::at`: a shelter's doorstep, a station's standing face, a
/// footprint's corner), except a cistern's, which is the ground in front of its front wall
/// ([`cistern_at`]). CISTERN-3: a cistern's anchor is its footprint's low corner, under its own
/// corner wall; once that wall stood a course or two high, the nearest walking face to it was the
/// wall's top, which no colonist walks to, so a Build order a builder let go part-way (asleep at
/// nightfall, the travel watchdog's `NoProgress`) was `Unreachable` to everyone after.
pub fn site_at(config: &FaunaConfig, b: &Building, voxel_m: f64) -> [f64; 3] {
    match b.kind {
        BuildingKind::Cistern => cistern_at(config, b.origin, voxel_m),
        _ => b.at(voxel_m),
    }
}

/// **A cistern's capacity, m³** (CISTERN): its inside's volume, `inner_x × inner_z × (depth −
/// 1)` cells of `voxel_m` edge (CISTERN-2: its floor takes the first of its `depth` courses).
pub fn cistern_capacity_m3(k: &cubarium_voxel_fauna::SettlementConfig, voxel_m: f64) -> f64 {
    let c = k.cistern;
    f64::from(c.inner_x.max(1)) * f64::from(c.inner_z.max(1)) * f64::from(c.depth.max(2) - 1) * voxel_m.powi(3)
}

/// **A cistern's inside** (CISTERN-2): the cells its water stands in, over its floor and inside
/// its ring, for the cistern on floor face `origin` in a world of `wc` (x wrapped, z on a torus;
/// rows past the height left out), lowest first (by course, then z, then x).
pub fn cistern_inside(k: &cubarium_voxel_fauna::SettlementConfig, origin: Cell, wc: &cubarium_voxel::Config) -> Vec<Cell> {
    let c = k.cistern;
    let topo = wc.wrap();
    let mut out = Vec::new();
    for dy in 2..=c.depth.max(2) {
        let y = origin[1] + dy;
        if y >= wc.height {
            break;
        }
        for dz in 1..=c.inner_z.max(1) {
            let Some(z) = topo.z(i64::from(origin[2]) + i64::from(dz)) else { continue };
            for dx in 1..=c.inner_x.max(1) {
                let x = (i64::from(origin[0]) + i64::from(dx)).rem_euclid(i64::from(wc.width)) as u32;
                out.push([x, y, z]);
            }
        }
    }
    out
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

/// **Dev op: supply every unbuilt cell of `building` with its cost**, granted (booked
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
    Ok(supplied)
}

/// The material with code `m` (`Material as u8`).
fn material_of(m: u8) -> Material {
    Material::ALL.get(m as usize).copied().unwrap_or(Material::Rock)
}
