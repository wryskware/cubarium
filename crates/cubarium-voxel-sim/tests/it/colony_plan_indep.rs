//! **PLAN-LAYER-TESTS** (independent pass on PLAN-LAYER, ORDERS-SIM-B2, 529bab64): the plan's
//! diff with the world, worked as dig and build.
//!
//! The rules (from the brief, not from the implementation's output):
//! 1. bedrock is never planned nor dug, and a planned cell that turns to bedrock opens no dig;
//! 2. nothing is built in the air: a fill cell turns solid only with a solid cell under or
//!    beside it the tick before, whatever its dots and however many crews;
//! 3. a planned dig never takes away a planned unbuilt fill's only support (beside it as well
//!    as under it);
//! 4. a replace ends in its target material; its dug stock lands in a dump, its fill's from a
//!    store;
//! 5. mass is conserved to the cell: for rock and for soil, the world's cells plus every cell
//!    the colony holds (stores, loose, a building's supplied or embodied cells, ops, hands)
//!    are the same at every tick; a built stone cell embodies its rock (one a cell here: the
//!    stone cost is set to 1); and the colony's own books (`Residuals`) close;
//! 6. a fill short of its stock waits (`missing_materials`) and is built once stock comes;
//! 7. spoil from planned digs fills the plan's soil cells before any dump, even a nearer one;
//! 8. a planned cell the world changes after it was done (another job, or no job at all)
//!    re-enters the diff and is worked back to the plan;
//! 9. a piece far from a change is not re-derived (only touched pieces);
//! 10. clearing cells mid-dig stops the dig on them;
//! 11. a save mid-work loads and the work finishes, with no order opened twice; a save from
//!     before the plan (no `plan` keys) loads with none;
//! 12. a shelter blueprint still builds to completion with a plan present (holding only a done
//!     cell, so the plan's upkeep runs every boundary).
//!
//! Tiny flat worlds at the shipped 0.125 m voxel; work times, flush period, the stone cost,
//! crews and piece size are explicit test inputs, never the shipped values.

use ciborium::Value;
use cubarium_voxel::statecodec::{decode_prefix, encode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, blueprints, BuildingKind, DesignationKind, Stock, SAVE_NAME};
use colony::jobs::dig;
use colony::plan::{self, PlanTarget};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock, ShelterShape};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

type Cell = [u32; 3];

const V: f64 = 0.125;
const W: u32 = 48;
const D: u32 = 32;
/// The floor's support face: bedrock at 0, rock in `1..FLOOR`, soil on `FLOOR`.
const FLOOR: u32 = 3;
/// A bound on every run here (ticks): far past what these few cells take at these work times.
const RUN: usize = 6000;

fn world() -> World {
    world_of(W, D)
}

fn world_of(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 24,
        depth: d,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 0..=FLOOR {
                let m = match y {
                    0 => Material::Bedrock,
                    FLOOR => Material::Soil,
                    _ => Material::Rock,
                };
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
            }
        }
    }
    world
}

/// Short work times, a flush every few ticks, one rock a stone cell, pieces of 8 columns,
/// `crews` Build orders a plan building.
fn config(crews: u32) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 0.05;
    s.occupied_retry_s = 1.0;
    s.dig.dig_rock_s = 0.2;
    s.dig.dig_soil_s = 0.1;
    s.dig.build_s = 0.1;
    s.dig.dump_s = 0.05;
    s.dig.load_cells = 8;
    s.dig.walls.stone.work_s_per_unit = 0.1;
    s.dig.walls.stone.per_m3 = 1.0;
    s.plan.piece_cols = 8;
    s.plan.crews = crews;
    s.plan.edit_max_cells = 512;
    c
}

fn sim_with(config: FaunaConfig) -> Sim {
    sim_in(world(), config)
}

fn sim_in(world: World, config: FaunaConfig) -> Sim {
    Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn sim() -> Sim {
    sim_with(config(1))
}

fn at(sim: &Sim, c: Cell) -> Material {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2])
}

fn set_world(sim: &mut Sim, c: Cell, material: Material) {
    sim.with_layers_mut(|world, _, _| world.apply(WorldCommand::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material }));
}

fn plan_set(sim: &mut Sim, cells: &[Cell], target: PlanTarget, dots: Option<u8>) -> plan::Change {
    sim.with_layers_mut(|world, _, fauna| plan::set(fauna, &world.view(), cells, target, dots)).expect("planned")
}

fn closes(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the colony's books close: {r:?}");
}

fn colonist(sim: &mut Sim, x: u32, z: u32) -> u64 {
    sim.spawn_colonist(At::Face { x, y: FLOOR, z }, 0.0).expect("a colonist")
}

fn idle(sim: &Sim, ids: &[u64]) -> bool {
    ids.iter().all(|&id| colony::colonist(sim.fauna(), id).is_some_and(|(_, j, c, _)| j.kind == colony::JobKind::Idle && c.load.is_none()))
}

/// A store on the floor at column `(x, z)`, holding `rock` cells of rock (granted, booked).
fn store(sim: &mut Sim, x: u32, z: u32, rock: u32) -> u64 {
    let id = colony::place_store(sim.fauna_mut(), [(f64::from(x) + 0.5) * V, f64::from(FLOOR + 1) * V, (f64::from(z) + 0.5) * V], V, 1000.0).expect("a store");
    if rock > 0 {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        let lot = s.ids.take();
        s.stores.get_mut(id).expect("placed").lots.push(colony::Held { id: lot, stock: Stock::cells(Material::Rock, rock) });
        s.ledger.cells_granted_in[Material::Rock as usize] += u64::from(rock);
    }
    id
}

fn cells_of(stock: &Stock, m: Material) -> u64 {
    stock.cell_count().filter(|(x, _)| *x == m).map_or(0, |(_, n)| u64::from(n))
}

fn store_rock(sim: &Sim, id: u64) -> u64 {
    colony::state(sim.fauna()).stores.get(id).expect("a store").lots.iter().map(|h| cells_of(&h.stock, Material::Rock)).sum()
}

/// Rule 5's census for material `m`: the world's cells of it plus every cell of it the colony
/// holds — stores, loose items, buildings' supplied and embodied cells, ops — and its
/// colonists' hands.
fn census(sim: &Sim, m: Material) -> u64 {
    let c = sim.world().config().clone();
    let mut n = 0u64;
    for z in 0..c.depth {
        for y in 0..c.height {
            for x in 0..c.width {
                n += u64::from(sim.world().view().material_at(i64::from(x), y, z) == m);
            }
        }
    }
    let state = colony::state(sim.fauna());
    n += state.stocks().map(|(_, h)| cells_of(&h.stock, m)).sum::<u64>();
    for (id, _) in colony::colonists(sim.fauna()) {
        if let Some((_, _, carry, _)) = colony::colonist(sim.fauna(), id) {
            n += carry.load.as_ref().map_or(0, |h| cells_of(&h.stock, m));
        }
    }
    n
}

/// Rock embodied in the built cells of every plan building.
fn embodied_rock(sim: &Sim) -> u64 {
    let state = colony::state(sim.fauna());
    state.buildings.0.iter().filter(|b| b.kind == BuildingKind::Plan).flat_map(|b| b.cells.iter()).filter(|c| c.built).filter_map(|c| c.stock.as_ref()).map(|h| cells_of(&h.stock, Material::Rock)).sum()
}

/// Every planned cell's `(cell, state, why)`, as the AI's query reads it.
fn states(sim: &Sim) -> Vec<(Cell, String, Option<String>)> {
    let state = colony::state(sim.fauna());
    let reply = colony::query::plan_rows(&state, &sim.world().view(), &|_| None, true, None);
    reply.chunks.into_iter().flat_map(|c| c.cells.into_iter().map(|r| (r.cell, r.state, r.why))).collect()
}

fn state_of(sim: &Sim, c: Cell) -> (String, Option<String>) {
    states(sim).into_iter().find(|(x, _, _)| *x == c).map(|(_, s, w)| (s, w)).unwrap_or_else(|| panic!("cell {c:?} is not planned"))
}

/// The cells of every open (not done) Dig order, plan or not.
fn dig_listed(sim: &Sim) -> Vec<Cell> {
    colony::state(sim.fauna())
        .designations
        .list
        .iter()
        .filter(|d| d.status != colony::Status::Done)
        .filter_map(|d| match &d.kind {
            DesignationKind::Dig { cells } => Some(cells.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Rule 2 on one tick: every cell of `fills` solid now and air before had a solid neighbour
/// (under or beside it) before.
fn never_in_the_air(before: &[(Cell, bool, bool)], sim: &Sim, tick: u64) {
    for &(c, was_solid, had_support) in before {
        if !was_solid && at(sim, c).is_solid() {
            assert!(had_support, "tick {tick}: fill {c:?} built with nothing solid under or beside it");
        }
    }
}

/// For each of `fills`: `(cell, solid now, a solid cell under or beside it now)`.
fn snapshot(sim: &Sim, fills: &[Cell]) -> Vec<(Cell, bool, bool)> {
    fills
        .iter()
        .map(|&c| {
            let n = [[0i64, -1, 0], [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];
            let support = n.iter().any(|d| {
                let (x, y, z) = (i64::from(c[0]) + d[0], i64::from(c[1]) + d[1], i64::from(c[2]) + d[2]);
                y >= 0 && sim.world().view().material_at(x, y as u32, z as u32).is_solid()
            });
            (c, at(sim, c).is_solid(), support)
        })
        .collect()
}

// ------------------------------------------------------------------ 1: bedrock

/// **Rule 1: bedrock is never planned nor dug.** Two columns planned air from the bedrock row
/// up: the edit counts only the cells above bedrock, no Dig order ever lists a bedrock cell,
/// and the columns are dug down to the bedrock, which stays. Then a planned air cell that the
/// world turns to bedrock opens no dig, reads blocked (`bedrock`), and the colonist ends idle.
/// Catches a diff that plans or digs bedrock, and a dig order left open on it forever.
#[test]
fn bedrock_is_never_planned_nor_dug() {
    let mut sim = sim();
    let id = colonist(&mut sim, 16, 10);
    store(&mut sim, 14, 4, 0);
    dig::designate_dump(sim.fauna_mut(), (0..8).map(|k| [4 + k, FLOOR + 1, 26]).collect()).expect("a dump");
    let cols = [[20u32, 10u32], [21, 10]];
    let cells: Vec<Cell> = cols.iter().flat_map(|&[x, z]| (0..=FLOOR).map(move |y| [x, y, z])).collect();
    let change = plan_set(&mut sim, &cells, PlanTarget::Air, None);
    assert_eq!(change.cells, 2 * FLOOR, "the bedrock cells are not planned");
    let bedrock: Vec<Cell> = cols.iter().map(|&[x, z]| [x, 0, z]).collect();
    let dug = |sim: &Sim| cells.iter().filter(|c| c[1] > 0).all(|&c| at(sim, c) == Material::Air);
    for _ in 0..RUN {
        sim.step();
        for &b in &bedrock {
            assert_eq!(at(&sim, b), Material::Bedrock, "tick {}: bedrock {b:?} dug", sim.world().tick());
            assert!(!dig_listed(&sim).contains(&b), "tick {}: a Dig order lists bedrock {b:?}", sim.world().tick());
        }
        if dug(&sim) && idle(&sim, &[id]) {
            break;
        }
    }
    assert!(dug(&sim), "the columns are dug to the bedrock: {:?}", states(&sim));
    closes(&sim);

    // A planned cell (done: air) that turns to bedrock.
    let cell = [30, FLOOR + 1, 10];
    plan_set(&mut sim, &[cell], PlanTarget::Air, None);
    set_world(&mut sim, cell, Material::Bedrock);
    for _ in 0..200 {
        sim.step();
        assert!(!dig_listed(&sim).contains(&cell), "tick {}: a Dig order lists the bedrock cell", sim.world().tick());
    }
    assert_eq!(at(&sim, cell), Material::Bedrock);
    assert_eq!(state_of(&sim, cell), ("blocked".to_string(), Some("bedrock".to_string())));
    assert!(idle(&sim, &[id]), "nobody is kept on a bedrock dig: {:?}", colony::colonist(sim.fauna(), id).map(|x| x.1));
}

// ------------------------------------------------------------------ 2: bottom up

/// **Rule 2: a three-high column rises strictly bottom up, its top dotted highest, two crews
/// on it.** The top cell is planned first at 5 dots, the two under it after at 1; two
/// colonists, two Build orders. At no tick does a column cell turn solid without a solid cell
/// under or beside it the tick before; it ends all stone, every cell done. Catches dots (or
/// the plan's cell order) ranking a cell ahead of its support, and a second crew building
/// the next course before the one under it stands.
#[test]
fn a_three_high_column_rises_strictly_bottom_up_whatever_its_dots_and_crews() {
    let mut sim = sim_with(config(2));
    let ids = [colonist(&mut sim, 16, 8), colonist(&mut sim, 16, 12)];
    store(&mut sim, 14, 4, 12);
    let column: Vec<Cell> = (1..=3).map(|k| [20, FLOOR + k, 10]).collect();
    plan_set(&mut sim, &column[2..], PlanTarget::Stone, Some(5));
    plan_set(&mut sim, &column[..2], PlanTarget::Stone, Some(1));
    let state = colony::state(sim.fauna());
    let builds = state.designations.list.iter().filter(|d| d.plan.is_some() && matches!(d.kind, DesignationKind::Build { .. })).count();
    assert_eq!(builds, 2, "fixture: two crews' Build orders");
    let done = |sim: &Sim| column.iter().all(|&c| at(sim, c) == Material::StoneWall);
    for _ in 0..RUN {
        let before = snapshot(&sim, &column);
        sim.step();
        never_in_the_air(&before, &sim, sim.world().tick());
        if done(&sim) && idle(&sim, &ids) {
            break;
        }
    }
    assert!(done(&sim), "the column stands: {:?}", states(&sim));
    assert!(states(&sim).iter().all(|(_, s, _)| s == "done"), "{:?}", states(&sim));
    closes(&sim);
}

// ------------------------------------------------------------------ 3: overhang

/// **Rule 3: an overhang's only support is beside it, and is itself planned away.** A rock
/// pillar two high, planned air, stands beside a stone fill planned two cells over the floor
/// (nothing under the fill). At no tick is the pillar's top cell gone while the fill is
/// still air, and the fill never turns solid with nothing solid under or beside it; it ends
/// with the fill built and the pillar dug. Catches a support rule that looks only under the
/// fill (the implementer's own check is the under case).
#[test]
fn an_overhang_keeps_its_side_support_until_it_is_built() {
    let mut sim = sim();
    let id = colonist(&mut sim, 16, 10);
    store(&mut sim, 14, 4, 6);
    dig::designate_dump(sim.fauna_mut(), (0..4).map(|k| [4 + k, FLOOR + 1, 26]).collect()).expect("a dump");
    let pillar = [[22, FLOOR + 1, 10], [22, FLOOR + 2, 10]];
    for c in pillar {
        set_world(&mut sim, c, Material::Rock);
    }
    sim.step();
    let fill = [21, FLOOR + 2, 10];
    plan_set(&mut sim, &pillar, PlanTarget::Air, None);
    plan_set(&mut sim, &[fill], PlanTarget::Stone, None);
    let finished = |sim: &Sim| at(sim, fill) == Material::StoneWall && pillar.iter().all(|&c| at(sim, c) == Material::Air);
    for _ in 0..RUN {
        let before = snapshot(&sim, &[fill]);
        sim.step();
        let t = sim.world().tick();
        never_in_the_air(&before, &sim, t);
        assert!(at(&sim, fill).is_solid() || at(&sim, pillar[1]).is_solid(), "tick {t}: the fill's only support was dug before the fill stood");
        if finished(&sim) && idle(&sim, &[id]) {
            break;
        }
    }
    assert!(finished(&sim), "fill built, pillar dug: {:?}", states(&sim));
    closes(&sim);
}

// ------------------------------------------------------------------ 4, 5, 6: replace and mass

/// **Rule 4 and 5: a replace ends in its material, every cell accounted for.** Two floor soil
/// cells planned stone, two rock in a store, a dump: the cells end stone, their soil is the
/// dump's two cells, the store's two rock are the two built cells' embodied rock, and rock
/// and soil are each conserved to the cell at every tick. Catches a replace that fills over
/// (or never digs) the old material, spoil lost or doubled, and a stone cell built without
/// paying its rock.
#[test]
fn a_replace_ends_in_its_material_and_the_dug_stock_is_accounted_for() {
    let mut sim = sim();
    let id = colonist(&mut sim, 16, 10);
    let st = store(&mut sim, 14, 4, 2);
    let dump: Vec<Cell> = (0..2).map(|k| [6 + k, FLOOR + 1, 24]).collect();
    dig::designate_dump(sim.fauna_mut(), dump.clone()).expect("a dump");
    let cells = [[20, FLOOR, 10], [21, FLOOR, 10]];
    let (rock0, soil0) = (census(&sim, Material::Rock), census(&sim, Material::Soil));
    plan_set(&mut sim, &cells, PlanTarget::Stone, None);
    let done = |sim: &Sim| cells.iter().all(|&c| at(sim, c) == Material::StoneWall);
    for _ in 0..RUN {
        sim.step();
        let t = sim.world().tick();
        assert_eq!(census(&sim, Material::Rock), rock0, "tick {t}: rock conserved");
        assert_eq!(census(&sim, Material::Soil), soil0, "tick {t}: soil conserved");
        if done(&sim) && idle(&sim, &[id]) {
            break;
        }
    }
    assert!(done(&sim), "replaced: {:?}", states(&sim));
    assert_eq!(dump.iter().filter(|&&c| at(&sim, c) == Material::Soil).count(), 2, "the two dug soil cells are in the dump");
    assert_eq!(store_rock(&sim, st), 0, "the store's two rock went into the fills");
    assert_eq!(embodied_rock(&sim), 2, "each built stone cell embodies its one rock");
    closes(&sim);
}

/// **Rules 5 and 6: a dig-and-fill plan whose stone comes from its own dig.** A 2 × 2 pit
/// (soil over rock) planned air and a two-high stone column planned elsewhere, the store
/// empty: the column first reads `missing_materials`, the pit's rock reaches the store and
/// builds it. Rock and soil are each conserved to the cell at every tick (world + stores +
/// hands + buildings + ops + loose); at the end the store is empty again, the column's two
/// cells embody the pit's two rock, the dump holds the pit's two soil, and the books close.
#[test]
fn mass_is_conserved_over_a_dig_and_fill_plan_whose_stone_comes_from_its_dig() {
    let mut sim = sim();
    let id = colonist(&mut sim, 16, 10);
    let st = store(&mut sim, 14, 4, 0);
    let dump: Vec<Cell> = (0..2).map(|k| [6 + k, FLOOR + 1, 24]).collect();
    dig::designate_dump(sim.fauna_mut(), dump.clone()).expect("a dump");
    let pit: Vec<Cell> = [10u32, 11].iter().flat_map(|&x| [[x, FLOOR, 18], [x, FLOOR - 1, 18]]).collect();
    let column = [[26, FLOOR + 1, 10], [26, FLOOR + 2, 10]];
    let (rock0, soil0) = (census(&sim, Material::Rock), census(&sim, Material::Soil));
    plan_set(&mut sim, &column, PlanTarget::Stone, None);
    assert_eq!(state_of(&sim, column[0]), ("blocked".to_string(), Some("missing_materials".to_string())), "no stone anywhere yet");
    plan_set(&mut sim, &pit, PlanTarget::Air, None);
    let done = |sim: &Sim| pit.iter().all(|&c| at(sim, c) == Material::Air) && column.iter().all(|&c| at(sim, c) == Material::StoneWall);
    for _ in 0..RUN {
        let before = snapshot(&sim, &column);
        sim.step();
        let t = sim.world().tick();
        never_in_the_air(&before, &sim, t);
        assert_eq!(census(&sim, Material::Rock), rock0, "tick {t}: rock conserved");
        assert_eq!(census(&sim, Material::Soil), soil0, "tick {t}: soil conserved");
        if done(&sim) && idle(&sim, &[id]) {
            break;
        }
    }
    assert!(done(&sim), "dug and built: {:?}", states(&sim));
    assert_eq!(store_rock(&sim, st), 0, "the pit's rock went into the column");
    assert_eq!(embodied_rock(&sim), 2);
    assert_eq!(dump.iter().filter(|&&c| at(&sim, c) == Material::Soil).count(), 2, "the pit's soil is in the dump");
    assert!(states(&sim).iter().all(|(_, s, _)| s == "done"), "{:?}", states(&sim));
    closes(&sim);
}

// ------------------------------------------------------------------ 7: spoil first

/// **Rule 7: spoil fills the plan's soil cells before a nearer dump.** Two floor soil cells
/// planned air with a dump two columns from them, and two soil fills planned across the world
/// in another piece: the dump never receives a cell, the far fills end soil. Catches a spoil
/// choice by distance alone, or one that looks only at its own piece's fills.
#[test]
fn spoil_fills_the_plans_soil_cells_before_a_nearer_dump() {
    let mut sim = sim();
    let id = colonist(&mut sim, 12, 14);
    store(&mut sim, 4, 4, 0);
    let digs = [[10, FLOOR, 16], [11, FLOOR, 16]];
    let dump: Vec<Cell> = (0..2).map(|k| [10 + k, FLOOR + 1, 18]).collect();
    dig::designate_dump(sim.fauna_mut(), dump.clone()).expect("a dump");
    let fills = [[36, FLOOR + 1, 26], [37, FLOOR + 1, 26]];
    let soil0 = census(&sim, Material::Soil);
    plan_set(&mut sim, &fills, PlanTarget::Soil, None);
    plan_set(&mut sim, &digs, PlanTarget::Air, None);
    let pieces: Vec<u64> = [digs[0], fills[0]].iter().map(|&c| colony::state(sim.fauna()).plan.pieces.iter().find(|p| p.cell(c).is_some()).expect("planned").id).collect();
    assert_ne!(pieces[0], pieces[1], "fixture: the fills are another piece's");
    let done = |sim: &Sim| digs.iter().all(|&c| at(sim, c) == Material::Air) && fills.iter().all(|&c| at(sim, c) == Material::Soil);
    for _ in 0..RUN {
        sim.step();
        let t = sim.world().tick();
        assert!(dump.iter().all(|&c| at(&sim, c) == Material::Air), "tick {t}: spoil went to the dump while the plan's soil fills were open");
        assert_eq!(census(&sim, Material::Soil), soil0, "tick {t}: soil conserved");
        if done(&sim) && idle(&sim, &[id]) {
            break;
        }
    }
    assert!(done(&sim), "dug and filled: {:?}", states(&sim));
    closes(&sim);
}

// ------------------------------------------------------------------ 8: world changes

/// **Rule 8 by another job: a built plan fill dug by a plain Dig order is built again.** A
/// stone fill is built; then a Dig order of no plan's making names it. The cell is dug (air
/// for a while), its rock goes back to the store, and the plan builds it again: it ends stone,
/// done, with rock conserved throughout. Catches a done cell the plan never looks at again.
#[test]
fn a_built_fill_dug_by_another_job_is_built_again() {
    let mut sim = sim();
    let id = colonist(&mut sim, 16, 10);
    store(&mut sim, 14, 4, 4);
    let cell = [20, FLOOR + 1, 10];
    plan_set(&mut sim, &[cell], PlanTarget::Stone, None);
    for _ in 0..RUN {
        sim.step();
        if at(&sim, cell) == Material::StoneWall && idle(&sim, &[id]) {
            break;
        }
    }
    assert_eq!(at(&sim, cell), Material::StoneWall, "fixture: the fill is built");
    let rock0 = census(&sim, Material::Rock);
    dig::designate_dig(sim.fauna_mut(), vec![cell]).expect("a plain dig");
    let mut was_air = false;
    for _ in 0..RUN {
        sim.step();
        assert_eq!(census(&sim, Material::Rock), rock0, "tick {}: rock conserved", sim.world().tick());
        was_air |= at(&sim, cell) == Material::Air;
        if was_air && at(&sim, cell) == Material::StoneWall && idle(&sim, &[id]) {
            break;
        }
    }
    assert!(was_air, "fixture: the plain dig dug it");
    assert_eq!(at(&sim, cell), Material::StoneWall, "rebuilt to the plan: {:?}", states(&sim));
    assert_eq!(state_of(&sim, cell).0, "done");
    closes(&sim);
}

/// **Rule 8 with no job at all: a built plan fill the world loses is built again.** A stone
/// fill is built; then the world turns it to air by a command no colony job made (standing in
/// for an animal or water). The plan re-opens the cell and builds it again from the store.
/// Catches a plan building whose cell stays marked built when the world no longer holds it.
///
/// Fails at 529bab64 (a defect, kept): the cell reads `fill` but no Build order opens (the
/// plan building's cell is still `built`).
#[test]
fn a_built_fill_the_world_loses_is_built_again() {
    let mut sim = sim();
    let id = colonist(&mut sim, 16, 10);
    store(&mut sim, 14, 4, 4);
    let cell = [20, FLOOR + 1, 10];
    plan_set(&mut sim, &[cell], PlanTarget::Stone, None);
    for _ in 0..RUN {
        sim.step();
        if at(&sim, cell) == Material::StoneWall && idle(&sim, &[id]) {
            break;
        }
    }
    assert_eq!(at(&sim, cell), Material::StoneWall, "fixture: the fill is built");
    set_world(&mut sim, cell, Material::Air);
    for _ in 0..RUN {
        sim.step();
        if at(&sim, cell) == Material::StoneWall && idle(&sim, &[id]) {
            break;
        }
    }
    assert_eq!(at(&sim, cell), Material::StoneWall, "rebuilt to the plan: {:?}; orders {:?}", states(&sim), colony::state(sim.fauna()).designations.list);
}

// ------------------------------------------------------------------ 9: only touched pieces

/// **Rule 9: a piece far from a change is not re-derived.** Two pieces at opposite ends of the
/// world, no colonist: A's cell planned air and already air (done), B's a floor soil cell
/// planned air (one Dig order). B's cell's target is then rewritten in the saved plan state
/// to soil, without telling the plan — so a re-derivation of B, and only that, would close
/// B's Dig order. The world then puts rock in A's cell: A's piece opens a Dig on it (a
/// re-derivation happened), B's Dig order is untouched. As the control, an edit touching B
/// re-derives it and its Dig order goes.
#[test]
fn a_piece_far_from_a_change_is_not_re_derived() {
    let mut sim = sim();
    let a = [4, FLOOR + 1, 4];
    let b = [40, FLOOR, 24];
    plan_set(&mut sim, &[a], PlanTarget::Air, None);
    plan_set(&mut sim, &[b], PlanTarget::Air, None);
    for _ in 0..3 {
        sim.step();
    }
    let piece_of = |sim: &Sim, c: Cell| colony::state(sim.fauna()).plan.pieces.iter().find(|p| p.cell(c).is_some()).expect("planned").id;
    let (pa, pb) = (piece_of(&sim, a), piece_of(&sim, b));
    assert_ne!(pa, pb, "fixture: two pieces");
    let digs_of = |sim: &Sim, p: u64| -> Vec<(u64, Vec<Cell>)> {
        colony::state(sim.fauna())
            .designations
            .list
            .iter()
            .filter(|d| d.plan == Some(p) && d.status != colony::Status::Done)
            .filter_map(|d| match &d.kind {
                DesignationKind::Dig { cells } => Some((d.id, cells.clone())),
                _ => None,
            })
            .collect()
    };
    let b_orders = digs_of(&sim, pb);
    assert_eq!(b_orders.len(), 1, "fixture: B's one Dig order");
    assert!(digs_of(&sim, pa).is_empty(), "fixture: A is done");
    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        let piece = s.plan.pieces.iter_mut().find(|p| p.id == pb).expect("B");
        piece.cells.iter_mut().find(|c| c.cell == b).expect("B's cell").target = PlanTarget::Soil;
    }
    set_world(&mut sim, a, Material::Rock);
    for _ in 0..3 {
        sim.step();
    }
    assert!(digs_of(&sim, pa).iter().any(|(_, c)| c.contains(&a)), "A re-derived: a Dig on its changed cell");
    assert_eq!(digs_of(&sim, pb), b_orders, "B, far from the change, is not re-derived");
    // The control: an edit touching B re-derives it (its cell now matches the world).
    sim.with_layers_mut(|world, _, fauna| plan::set_dots(fauna, &world.view(), &[b], 2)).expect("re-dotted");
    assert!(digs_of(&sim, pb).is_empty(), "control: a re-derived B closes its Dig order");
}

// ------------------------------------------------------------------ 10: clear mid-dig

/// **Rule 10: clearing cells mid-dig stops the dig on them.** A row of six floor soil cells
/// planned air; once some are dug and at least three are still soil, all six are cleared from
/// the plan. No cell solid at the clear is dug afterwards, no plan order is left open, the
/// colonist ends idle with nothing in its hands, and the books close.
///
/// Fails at 529bab64 (a defect, kept): the colonist's claimed Dig order is kept with all six
/// cells (`plan::sync` closes an order a colonist holds without emptying it), so it digs
/// every cleared cell.
#[test]
fn clearing_cells_mid_dig_stops_the_dig_on_them() {
    let mut sim = sim();
    let id = colonist(&mut sim, 12, 10);
    store(&mut sim, 6, 4, 0);
    dig::designate_dump(sim.fauna_mut(), (0..8).map(|k| [4 + k, FLOOR + 1, 26]).collect()).expect("a dump");
    let row: Vec<Cell> = (0..6).map(|k| [16 + k, FLOOR, 12]).collect();
    plan_set(&mut sim, &row, PlanTarget::Air, None);
    let soil = |sim: &Sim| row.iter().copied().filter(|&c| at(sim, c) == Material::Soil).collect::<Vec<_>>();
    let mut cleared = None;
    for _ in 0..RUN {
        sim.step();
        let left = soil(&sim);
        if left.len() < row.len() && left.len() >= 3 {
            cleared = Some(left);
            break;
        }
    }
    let left = cleared.expect("fixture: the dig got part way");
    let change = sim.with_layers_mut(|world, _, fauna| plan::clear(fauna, &world.view(), &row)).expect("cleared");
    assert_eq!(change.cells, row.len() as u32);
    for _ in 0..RUN {
        sim.step();
        for &c in &left {
            assert_eq!(at(&sim, c), Material::Soil, "tick {}: cleared cell {c:?} dug after the clear", sim.world().tick());
        }
        if idle(&sim, &[id]) {
            break;
        }
    }
    assert!(idle(&sim, &[id]), "the colonist lets the dig go");
    let s = colony::state(sim.fauna());
    assert!(s.plan.is_empty(), "{:?}", s.plan.pieces);
    assert!(!s.designations.list.iter().any(|d| d.plan.is_some() && d.status != colony::Status::Done), "{:?}", s.designations.list);
    closes(&sim);
}

// ------------------------------------------------------------------ 11: saves

fn reload(sim: &Sim) -> Sim {
    let world = World::load(&sim.world().save()).expect("the world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the animals load");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    loaded
}

/// Each piece's open orders: `(piece, digs, builds)`.
fn plan_orders(sim: &Sim) -> Vec<(u64, usize, usize)> {
    let s = colony::state(sim.fauna());
    s.plan
        .pieces
        .iter()
        .map(|p| {
            let mine = s.designations.list.iter().filter(|d| d.plan == Some(p.id) && d.status != colony::Status::Done);
            let (dig, build): (Vec<_>, Vec<_>) = mine.partition(|d| matches!(d.kind, DesignationKind::Dig { .. }));
            (p.id, dig.len(), build.len())
        })
        .collect()
}

/// **Rule 11: a save mid-work loads and the work finishes.** A pit and a stone column in one
/// piece are part worked, saved and loaded: the loaded colony has the same open orders per
/// piece (none opened again by the load's re-derivation), never more than one Dig and one
/// Build order a piece, and it finishes the plan with rock conserved and the books closed.
#[test]
fn a_save_mid_work_loads_and_the_work_finishes() {
    let mut sim = sim();
    let id = colonist(&mut sim, 16, 10);
    store(&mut sim, 14, 4, 4);
    dig::designate_dump(sim.fauna_mut(), (0..4).map(|k| [4 + k, FLOOR + 1, 26]).collect()).expect("a dump");
    let pit = [[18, FLOOR, 10], [19, FLOOR, 10]];
    let column = [[21, FLOOR + 1, 12], [21, FLOOR + 2, 12]];
    plan_set(&mut sim, &pit, PlanTarget::Air, None);
    plan_set(&mut sim, &column, PlanTarget::Stone, None);
    let mut part = false;
    for _ in 0..RUN {
        sim.step();
        if pit.iter().any(|&c| at(&sim, c) == Material::Air) {
            part = true;
            break;
        }
    }
    assert!(part, "fixture: part worked");
    let before = plan_orders(&sim);
    let mut loaded = reload(&sim);
    loaded.step();
    assert_eq!(plan_orders(&loaded), before, "the same open orders per piece after the load");
    let rock0 = census(&loaded, Material::Rock);
    let done = |s: &Sim| pit.iter().all(|&c| at(s, c) == Material::Air) && column.iter().all(|&c| at(s, c) == Material::StoneWall);
    for _ in 0..RUN {
        loaded.step();
        for (p, digs, builds) in plan_orders(&loaded) {
            assert!(digs <= 1 && builds <= 1, "tick {}: piece {p} has {digs} Dig and {builds} Build orders", loaded.world().tick());
        }
        assert_eq!(census(&loaded, Material::Rock), rock0, "tick {}: rock conserved", loaded.world().tick());
        if done(&loaded) && idle(&loaded, &[id]) {
            break;
        }
    }
    assert!(done(&loaded), "the loaded colony finishes the plan: {:?}", states(&loaded));
    closes(&loaded);
}

fn entries(v: &mut Value) -> &mut Vec<(Value, Value)> {
    match v {
        Value::Map(m) => m,
        other => panic!("fixture: not a map: {other:?}"),
    }
}

/// Remove every `plan` key from every map in `v`; how many it removed.
fn strip_plan(v: &mut Value) -> usize {
    let mut n = 0;
    match v {
        Value::Map(m) => {
            let before = m.len();
            m.retain(|(k, _)| k.as_text() != Some("plan"));
            n += before - m.len();
            for (_, x) in m.iter_mut() {
                n += strip_plan(x);
            }
        }
        Value::Array(a) => {
            for x in a.iter_mut() {
                n += strip_plan(x);
            }
        }
        _ => {}
    }
    n
}

/// **Rule 11: a save from before the plan loads with none.** A colony with a Dump order and
/// no plan is saved; every `plan` key (the colony's and its orders') is taken out of its
/// payload, as a build before the plan layer wrote it; it loads, with no plan and its order
/// naming no piece, and steps.
#[test]
fn a_save_from_before_the_plan_loads_with_none() {
    let mut sim = sim();
    colonist(&mut sim, 16, 10);
    dig::designate_dump(sim.fauna_mut(), vec![[30, FLOOR + 1, 20]]).expect("a dump");
    sim.step();
    let core = sim.fauna().save_core_only();
    let saved = sim.fauna().save();
    let (_, rest): (Value, &[u8]) = decode_prefix(&saved).expect("an envelope");
    let exts = cubarium_voxel_fauna::read_trailer(rest).expect("the trailer");
    let blob = exts.into_iter().find(|(n, _)| n == SAVE_NAME).expect("the colony's").1;
    let (mut colony_v, after): (Value, &[u8]) = decode_prefix(&blob).expect("the colony payload");
    assert!(after.is_empty());
    let n = strip_plan(&mut colony_v);
    assert!(n >= 2, "fixture: the save wrote the colony's plan and its order's ({n} keys)");
    assert!(entries(&mut colony_v).iter().all(|(k, _)| k.as_text() != Some("plan")));
    let mut bytes = core.to_vec();
    bytes.extend(cubarium_voxel_fauna::trailer(&[(SAVE_NAME.to_string(), encode(&colony_v))]));
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&bytes).expect("a save without the plan loads");
    let s = colony::state(&fauna);
    assert!(s.plan.is_empty());
    assert!(!s.designations.list.is_empty() && s.designations.list.iter().all(|d| d.plan.is_none()), "{:?}", s.designations.list);
    let world = World::load(&sim.world().save()).expect("the world");
    let mut loaded = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    for _ in 0..5 {
        loaded.step();
    }
}

// ------------------------------------------------------------------ 12: blueprints

/// **Rule 12: a shelter blueprint builds to completion beside a plan.** The plan holds one
/// cell, far off and already as planned (so the plan's upkeep runs every boundary and opens
/// nothing); a small stone shelter, supplied in full, is built by two crews to completion; the
/// planned cell is untouched and no plan order opens; the books close.
#[test]
fn a_shelter_blueprint_still_builds_to_completion_beside_a_plan() {
    let mut cfg = config(1);
    let s = &mut cfg.settlement;
    s.dig.crews = 2;
    s.dig.door = BuildCost { stock: BuildStock::Stone, qty: 1.0 };
    // A low room (one cell of headroom): the smallest shelter the blueprint makes, so the run
    // stays short.
    cfg.settlement.dig.shelter = ShelterShape { inner_x: 2, inner_z: 2, headroom: 1, door_width: 0 };
    let mut sim = sim_in(world_of(36, 22), cfg.clone());
    let ids = [colonist(&mut sim, 26, 8), colonist(&mut sim, 26, 12)];
    let planned = [32, FLOOR + 2, 18];
    let change = plan_set(&mut sim, &[planned], PlanTarget::Air, None);
    assert!(change.opened.is_empty() && !colony::state(sim.fauna()).plan.is_empty(), "fixture: a plan with nothing to do");
    let bp = blueprints::plan(&cfg, BuildingKind::Shelter, [12, FLOOR, 8], &sim.world().view());
    let b = blueprints::place(sim.fauna_mut(), bp).expect("placed");
    blueprints::grant_supply(sim.fauna_mut(), b).expect("supplied");
    let complete = |sim: &Sim| colony::state(sim.fauna()).buildings.get(b).is_some_and(|x| x.complete);
    let mut done = false;
    for _ in 0..20 * 60 * TICK_HZ as usize {
        sim.step();
        if complete(&sim) {
            done = true;
            break;
        }
    }
    assert!(done, "the shelter completes: {:?}", colony::state(sim.fauna()).buildings.get(b).map(|x| x.cells.iter().filter(|c| c.built).count()));
    assert!(ids.iter().all(|&id| sim.fauna().view().animal(id).is_some()), "no colonist is removed");
    assert_eq!(at(&sim, planned), Material::Air);
    assert!(!colony::state(sim.fauna()).designations.list.iter().any(|d| d.plan.is_some()), "no plan order");
    closes(&sim);
}

