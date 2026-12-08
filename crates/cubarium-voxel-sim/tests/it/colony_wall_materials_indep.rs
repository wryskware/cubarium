//! **WALL-MATERIALS-TESTS** (independent pass on WALL-MATERIALS; Wrysk's Q3, 2026-10-22: "all
//! options are valid building materials ... stone is the most durable but takes much longer.
//! wood is maybe the most comfortable, but also costs a lot of the world's ecology").
//!
//! Expectations come from the requirements and hand-worked fixtures, never from a run's output:
//! - a shelter planned in a material is that material's cells, paid in its own stock, the cost
//!   following the cell's volume (checked at two voxel sizes, so a cost tuned to one size fails);
//! - a timber wall built by a colonist from a store holding rock, spoil and wood takes only wood;
//! - a builder's time at a cell is its material's pace × the cell's cost (measured end to end
//!   through the job, against a reference run); with the shipped knobs stone is the slowest
//!   wall and earth the quickest (order only);
//! - each material wears by its own lives, only when wet; dressed stone with its shipped lives
//!   never wears; soaked earth wears back to soil with its water, spoil and books conserved, the
//!   worn cell leaves the building incomplete, and a colonist's rebuild restores it;
//! - a colonist asleep in a complete shelter pays less upkeep than one asleep in the open, by
//!   the material's cover share (sleep upkeep × basal × cover);
//! - a world with each material and a half-worn earth wall saves, loads and continues the same.
//!
//! Tiny worlds at the shipped 0.125 m voxel (one check also at 0.25 m); every cost, pace, life
//! and saving is an explicit test input unless a check says it reads a shipped order.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::jobs::{build, dig};
use cubarium_voxel_colony::{self as colony, blueprints, BioFood, BuildingKind, ColonyState, DesignationKind, Held, LotKey, Request, SiteCell, Status, Stock};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock, WallMaterial};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, State, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
/// The floor's support face: rock in `1..FLOOR`, soil on `FLOOR`.
const FLOOR: u32 = 3;
const H: u32 = 24;

fn world_at(w: u32, d: u32, voxel_m: f64) -> World {
    world_with(w, d, voxel_m, cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() })
}

fn world_with(w: u32, d: u32, voxel_m: f64, day: cubarium_voxel::weather::DayClock) -> World {
    let mut world = World::empty(VoxelConfig { width: w, height: H, depth: d, voxel_m, rain_m_per_s: 0.0, day, ..VoxelConfig::default() });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=FLOOR {
                let m = if y == FLOOR { Material::Soil } else { Material::Rock };
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
            }
        }
    }
    world
}

fn world(w: u32, d: u32) -> World {
    world_at(w, d, V)
}

/// A flush every tick, short explicit work, a wear pass every half second, no wear at all
/// unless a test sets a life, explicit costs.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 1.0 / f64::from(TICK_HZ);
    s.occupied_retry_s = 1.0;
    s.blocked_after_s = 1.0;
    s.dig.build_s = 0.1;
    s.dig.crews = 1;
    s.dig.door = BuildCost { stock: BuildStock::Stone, qty: 1.0 };
    s.dig.wear_period_s = 0.5;
    for w in [&mut s.dig.walls.timber, &mut s.dig.walls.stone, &mut s.dig.walls.earth] {
        w.work_s_per_unit = 0.1;
        w.soak_life_s = 0.0;
        w.flow_life_s = 0.0;
        w.sleep_saving = 0.0;
    }
    s.dig.walls.timber.per_m3 = 40.0;
    s.dig.walls.stone.per_m3 = 2.0;
    s.dig.walls.earth.per_m3 = 1.5;
    s.wood_meat.scavenge_radius_m = 0.0;
    c
}

fn sim_of(world: World, config: FaunaConfig) -> Sim {
    Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn state(sim: &Sim) -> ColonyState {
    colony::state(sim.fauna())
}

fn material(sim: &Sim, c: [u32; 3]) -> Material {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2])
}

fn closes(sim: &Sim, when: &str) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "{when}: the books close: {r:?}");
}

fn seconds(sim: &mut Sim, s: f64) {
    for _ in 0..(s * f64::from(TICK_HZ)).round() as u64 {
        sim.step();
    }
}

/// Cells of `m` a stock holds.
fn cells_of(stock: &Stock, m: Material) -> u64 {
    stock.cell_count().filter(|(k, _)| *k == m).map_or(0, |(_, n)| u64::from(n))
}

/// Wood (organic units) a stock holds.
fn wood_of(stock: &Stock) -> f64 {
    if stock.key() == LotKey::Bio(BioFood::Wood) { stock.qty() } else { 0.0 }
}

/// Every holder of a stock, summed by `f`: store lots, loose items, building cells, pending
/// ops and the colonists' hands.
fn held_by(sim: &Sim, f: impl Fn(&Stock) -> f64) -> f64 {
    let s = state(sim);
    let stores: f64 = s.stores.0.iter().flat_map(|st| st.lots.iter()).map(|h| f(&h.stock)).sum();
    let loose: f64 = s.items.0.iter().map(|i| f(&i.stock.stock)).sum();
    let cells: f64 = s.buildings.0.iter().flat_map(|b| b.cells.iter()).filter_map(|c| c.stock.as_ref()).map(|h| f(&h.stock)).sum();
    let ops: f64 = s.ops.0.values().filter_map(|o| o.stock.as_ref()).map(|h| f(&h.stock)).sum();
    let hands: f64 = colony::colonists(sim.fauna()).iter().filter_map(|(id, _)| colony::colonist(sim.fauna(), *id)).filter_map(|c| c.2.load).map(|h| f(&h.stock)).sum();
    stores + loose + cells + ops + hands
}

fn held(sim: &Sim, m: Material) -> u64 {
    held_by(sim, |s| cells_of(s, m) as f64) as u64
}

/// Cells of `m` in the world, by a scan.
fn in_world(sim: &Sim, m: Material) -> u64 {
    let c = sim.world().config();
    let v = sim.world().view();
    let mut n = 0;
    for z in 0..c.depth {
        for y in 0..c.height {
            for x in 0..c.width {
                n += u64::from(v.material_at(i64::from(x), y, z) == m);
            }
        }
    }
    n
}

/// Every store of water the world owns (free, pore, aquifer, atmosphere), m³.
fn water_in_world(sim: &Sim) -> f64 {
    sim.world().view().total_water_m3()
}

fn cell_of(sim: &Sim, b: u64, c: [u32; 3]) -> SiteCell {
    state(sim).buildings.get(b).and_then(|b| b.cell(c)).cloned().expect("the building's cell")
}

fn cells_need(m: Material) -> LotKey {
    LotKey::Cells(m as u8)
}

/// One wall cell of `m` at `cell` costing `need`, placed as a one-cell shelter, granted its
/// supply and built through the flush (no colonist), complete.
fn built_cell(sim: &mut Sim, cell: [u32; 3], m: Material, need: (LotKey, f64)) -> u64 {
    let bp = blueprints::Blueprint { kind: BuildingKind::Shelter, origin: [cell[0], FLOOR, cell[2] - 1], cells: vec![SiteCell::new(cell, m, Some(need))], at: [0.0; 3], dig: Vec::new() };
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    assert_eq!(blueprints::grant_supply(sim.fauna_mut(), b), Ok(1));
    dig::request_op(sim.fauna_mut(), Request::Build { cell, material: m, blueprint: b }, None, [0.0; 3]).unwrap();
    for _ in 0..10 {
        sim.step();
    }
    assert_eq!(material(sim, cell), m, "fixture: the cell was built");
    assert!(state(sim).buildings.get(b).is_some_and(|b| b.complete), "fixture: built and complete");
    b
}

// ------------------------------------------------------------------ 1, 2. its own cells and stock

/// **A shelter planned in each material is that material's cells, paid in its own stock, the
/// cost following the cell's volume.** Explicit costs: timber 40 wood units a m³, stone 2 dug
/// rock cells a cell, earth 1.5 spoil cells a cell; the door 1 stone. Planned on flat ground at
/// two voxel sizes, 0.125 m and 0.25 m (8× the volume). Hand-worked: a timber cell costs
/// 40 × V³ wood (0.078125 at 0.125 m, 0.625 at 0.25 m: 8× apart) and never a cells stock; a
/// stone cell exactly 2 rock cells; an earth cell whole spoil cells, the shelter's total within
/// half a cell of 1.5 × its cells; a dug cell is the wall cell's own volume, so a cells cost per
/// cell does not change with the voxel. Every wall and roof cell is the picked material and the
/// doors stay doors in the same places whatever the pick.
/// Catches: the pick ignored (stone everywhere), a stock crossed (timber paying stone or spoil),
/// a wood cost not scaled by the volume (or scaled by the area), a cells cost that drifts from
/// its knob's total.
#[test]
fn a_planned_shelter_is_its_picked_material_paid_in_its_own_stock_by_volume() {
    let cfg = config();
    let mut per_cell_wood = Vec::new();
    for voxel_m in [V, 2.0 * V] {
        let w = world_at(48, 32, voxel_m);
        let origin = [10, FLOOR, 10];
        let mut doors_by_pick = Vec::new();
        for wall in WallMaterial::ALL {
            let bp = blueprints::plan_with(&cfg, BuildingKind::Shelter, origin, &w.view(), wall);
            let (doors, walls): (Vec<&SiteCell>, Vec<&SiteCell>) = bp.cells.iter().partition(|c| c.material == Material::Door);
            assert!(!walls.is_empty() && !doors.is_empty(), "{wall:?} at {voxel_m} m: walls and a doorway");
            assert!(walls.iter().all(|c| c.material == wall.material()), "{wall:?} at {voxel_m} m: every wall and roof cell is the pick");
            doors_by_pick.push(doors.iter().map(|c| c.cell).collect::<Vec<_>>());
            let n = walls.len() as f64;
            let needs: Vec<(LotKey, f64)> = walls.iter().map(|c| c.need.expect("a wall cell has a cost")).collect();
            match wall {
                WallMaterial::Timber => {
                    assert!(needs.iter().all(|(k, _)| *k == LotKey::Bio(BioFood::Wood)), "timber pays wood only: {:?}", needs.iter().find(|(k, _)| *k != LotKey::Bio(BioFood::Wood)));
                    let want = 40.0 * voxel_m.powi(3);
                    for (_, q) in &needs {
                        assert!((q - want).abs() <= 1e-12 * want, "a timber cell at {voxel_m} m costs {q}, want {want}");
                    }
                    let total: f64 = needs.iter().map(|(_, q)| q).sum();
                    assert!((total - want * n).abs() <= 1e-9 * total, "the timber shelter's total {total}, want {}", want * n);
                    per_cell_wood.push(want);
                }
                WallMaterial::Stone => {
                    assert!(needs.iter().all(|&(k, q)| k == cells_need(Material::Rock) && q == 2.0), "stone: 2 rock cells a cell");
                }
                WallMaterial::Earth => {
                    assert!(needs.iter().all(|&(k, q)| k == cells_need(Material::Soil) && q >= 1.0 && q == q.round()), "earth: whole spoil cells");
                    let total: f64 = needs.iter().map(|(_, q)| q).sum();
                    assert!((total - 1.5 * n).abs() <= 0.5, "{n} earth cells at 1.5 a cell: {total}");
                }
            }
        }
        assert!(doors_by_pick.windows(2).all(|p| p[0] == p[1]), "the doorway is the same whatever the wall");
    }
    assert!((per_cell_wood[1] / per_cell_wood[0] - 8.0).abs() <= 1e-12, "a doubled voxel is 8× the wood");
}

/// **A timber wall built by a colonist from a store holding rock, spoil and wood takes only
/// wood**, its cost exactly. A two-cell timber blueprint costing 0.2 wood a cell; the store
/// holds 6 rock cells, 6 spoil cells and 1.0 wood. After the build: rock and spoil in the store
/// untouched (6 and 6), wood held anywhere 1.0 (0.4 of it embodied in the two cells), the cells
/// timber in the world, the books close. Catches: a timber cell fetching stone or spoil, or a
/// build that takes more or less wood than its cost.
#[test]
fn a_timber_wall_built_from_a_mixed_store_takes_only_wood() {
    let mut sim = sim_of(world(40, 24), config());
    let me = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    let store = colony::place_store(sim.fauna_mut(), [10.5 * V, f64::from(FLOOR + 1) * V, 6.5 * V], V, 1000.0).unwrap();
    {
        let flora = FloraConfig::default();
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>();
        for (m, n) in [(Material::Rock, 6u32), (Material::Soil, 6)] {
            let id = s.ids.take();
            s.stores.get_mut(store).unwrap().lots.push(Held { id, stock: Stock::cells(m, n) });
            s.ledger.cells_granted_in[m as usize] += u64::from(n);
        }
        let wood = Stock::bio(BioFood::Wood, Taken { organic: 1.0, mineral: 0.0, energy: 0.0 });
        let t = wood.taken(&flora);
        s.ledger.grant(t);
        let id = s.ids.take();
        s.stores.get_mut(store).unwrap().lots.push(Held { id, stock: wood });
        s.stores.get_mut(store).unwrap().lots.sort_by_key(|h| h.stock.key());
    }
    let wall = [[18, FLOOR + 1, 12], [19, FLOOR + 1, 12]];
    let need = Some((LotKey::Bio(BioFood::Wood), 0.2));
    let bp = blueprints::Blueprint { kind: BuildingKind::Shelter, origin: [18, FLOOR, 11], cells: wall.iter().map(|&c| SiteCell::new(c, Material::TimberWall, need)).collect(), at: [18.5 * V, f64::from(FLOOR + 1) * V, 11.5 * V], dig: Vec::new() };
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    for _ in 0..4000 {
        sim.step();
        if state(&sim).buildings.get(b).is_some_and(|b| b.complete) && colony::colonist(sim.fauna(), me).is_some_and(|c| c.2.load.is_none()) {
            break;
        }
    }
    assert!(
        state(&sim).buildings.get(b).is_some_and(|b| b.complete),
        "fixture: the timber wall was built: {:?}; job {:?}; designations {:?}",
        state(&sim).buildings.get(b).map(|b| b.cells.clone()),
        colony::colonist(sim.fauna(), me).map(|c| (c.1, c.2.load)),
        state(&sim).designations.list
    );
    for c in wall {
        assert_eq!(material(&sim, c), Material::TimberWall);
    }
    let s = state(&sim);
    let in_store = |m: Material| s.stores.get(store).unwrap().lots.iter().map(|h| cells_of(&h.stock, m)).sum::<u64>();
    assert_eq!((in_store(Material::Rock), in_store(Material::Soil)), (6, 6), "no stone or spoil left the store");
    assert_eq!((held(&sim, Material::Rock), held(&sim, Material::Soil)), (6, 6), "no stone or spoil moved anywhere");
    let embodied: f64 = s.buildings.get(b).unwrap().cells.iter().filter_map(|c| c.stock.as_ref()).map(|h| wood_of(&h.stock)).sum();
    assert!((embodied - 0.4).abs() <= 1e-12, "two cells embody 0.4 wood: {embodied}");
    assert!((held_by(&sim, wood_of) - 1.0).abs() <= 1e-12, "the wood is all still held");
    closes(&sim, "built");
}

// ------------------------------------------------------------------ 3. build time

/// Ticks for one colonist to build one supplied wall cell of `m` costing `q` under `cfg`, from
/// the blueprint's placing. The same geometry every run, so travel and the flush cost the same.
fn ticks_to_build(cfg: &FaunaConfig, m: Material, need: (LotKey, f64)) -> u64 {
    let mut sim = sim_of(world(32, 20), cfg.clone());
    sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    let cell = [12, FLOOR + 1, 10];
    let bp = blueprints::Blueprint { kind: BuildingKind::Shelter, origin: [12, FLOOR, 9], cells: vec![SiteCell::new(cell, m, Some(need))], at: [12.5 * V, f64::from(FLOOR + 1) * V, 9.5 * V], dig: Vec::new() };
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    assert_eq!(blueprints::grant_supply(sim.fauna_mut(), b), Ok(1));
    for t in 1..=2000u64 {
        sim.step();
        if material(&sim, cell) == m {
            return t;
        }
    }
    panic!("{m:?} costing {need:?} was never built");
}

/// **A builder's time at a cell is its material's pace × the cell's cost**, end to end through
/// the build job. Paces: stone 0.05 s a unit (the reference), earth 1 s a cell, timber 3 s a
/// unit of wood. Against the reference run (a stone cell of 1, 0.05 s of work), hand-worked
/// extra time: an earth cell of 1 spoil 0.95 s, of 2 spoil 1.95 s (twice the cost, twice the
/// work), a timber cell of 0.5 wood 1.45 s; within two ticks (the flush and the work count each
/// round to a tick). Catches: one pace for every material (`build_s` or stone's), work not
/// scaled by the cost, a job that ignores the computed work.
#[test]
fn a_builders_time_is_its_materials_pace_times_the_cells_cost() {
    let mut cfg = config();
    let k = &mut cfg.settlement.dig;
    k.walls.stone.work_s_per_unit = 0.05;
    k.walls.earth.work_s_per_unit = 1.0;
    k.walls.timber.work_s_per_unit = 3.0;
    k.build_s = 0.05;
    let hz = f64::from(TICK_HZ);
    let reference = ticks_to_build(&cfg, Material::StoneWall, (cells_need(Material::Rock), 1.0)) as f64;
    for (m, need, extra_s) in [
        (Material::EarthWall, (cells_need(Material::Soil), 1.0), 0.95),
        (Material::EarthWall, (cells_need(Material::Soil), 2.0), 1.95),
        (Material::TimberWall, (LotKey::Bio(BioFood::Wood), 0.5), 1.45),
    ] {
        let got = ticks_to_build(&cfg, m, need) as f64 - reference;
        assert!((got - extra_s * hz).abs() <= 2.0, "{m:?} costing {need:?}: {got} ticks beyond the reference, want {}", extra_s * hz);
    }
}

/// **With the shipped knobs stone is the slowest wall and earth the quickest** (Wrysk: "stone
/// ... takes much longer"; earth the cheap, quick wall), order only: a shelter planned in each
/// material on the same ground at the shipped voxel, its wall cells' total work
/// (`build::work_s`) orders stone > timber > earth. Catches: the shipped paces or costs
/// inverting the order the call sets.
#[test]
fn with_the_shipped_knobs_stone_builds_slowest_and_earth_quickest() {
    let cfg = FaunaConfig::default();
    let w = world(64, 48);
    let work = |wall: WallMaterial| -> f64 {
        let bp = blueprints::plan_with(&cfg, BuildingKind::Shelter, [10, FLOOR, 10], &w.view(), wall);
        bp.cells.iter().filter(|c| c.material != Material::Door).map(|c| build::work_s(&cfg.settlement, c)).sum()
    };
    let (stone, timber, earth) = (work(WallMaterial::Stone), work(WallMaterial::Timber), work(WallMaterial::Earth));
    assert!(stone > timber && timber > earth && earth > 0.0, "shelter work: stone {stone} s, timber {timber} s, earth {earth} s");
}

// ------------------------------------------------------------------ 4. wear

/// A wall cell at `CELL` with a one-cell pocket beside it at `POND` (rock round and under it).
const CELL: [u32; 3] = [8, FLOOR + 1, 8];
const POND: [u32; 3] = [9, FLOOR + 1, 8];

fn pond_world() -> World {
    let mut w = world(24, 16);
    for c in [[10, FLOOR + 1, 8], [9, FLOOR + 1, 7], [9, FLOOR + 1, 9], [9, FLOOR, 8]] {
        w.apply(WorldCommand::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Rock });
    }
    w
}

fn fill_pond(sim: &mut Sim) {
    let full = sim.world().config().voxel_volume();
    sim.world_mut().apply(WorldCommand::AddWater { x: i64::from(POND[0]), y: POND[1], z: POND[2], volume_m3: 0.9 * full });
}

fn need_of(m: Material) -> (LotKey, f64) {
    match m {
        Material::TimberWall => (LotKey::Bio(BioFood::Wood), 0.25),
        Material::StoneWall => (cells_need(Material::Rock), 1.0),
        _ => (cells_need(Material::Soil), 2.0),
    }
}

/// One cell of `m` beside the pond (filled when `wet`) under `cfg`, after `s` seconds:
/// (the world's material there, the cell's record).
fn after(cfg: &FaunaConfig, m: Material, wet: bool, s: f64) -> (Material, SiteCell) {
    let mut sim = sim_of(pond_world(), cfg.clone());
    let b = built_cell(&mut sim, CELL, m, need_of(m));
    if wet {
        fill_pond(&mut sim);
    }
    seconds(&mut sim, s);
    closes(&sim, &format!("{m:?} wet {wet}"));
    (material(&sim, CELL), cell_of(&sim, b, CELL))
}

/// **Each material wears by its own lives, and only when wet; dressed stone never.**
/// - Dry (the pond empty, no rain, the cell's pores empty) with every life 1 s: after 10 s the
///   earth and timber cells stand with no wear at all.
/// - Under the pond (0.9 full), earth's flow life 2 s and timber's 0 (never): after 6 s the
///   earth cell is soil and the timber cell stands unworn; with the lives swapped the timber
///   cell is air and the earth cell stands unworn.
/// - Dressed stone with its shipped lives (Wrysk: the most durable), earth and timber at 0.5 s:
///   after 20 s under the pond it stands, wear 0.
/// Catches: earth (or timber) wearing dry, a cell worn by another material's lives, stone
/// wearing at all.
#[test]
fn each_material_wears_by_its_own_lives_only_when_wet_and_stone_never() {
    // Dry.
    let mut dry = config();
    for w in [&mut dry.settlement.dig.walls.earth, &mut dry.settlement.dig.walls.timber] {
        w.soak_life_s = 1.0;
        w.flow_life_s = 1.0;
    }
    for m in [Material::EarthWall, Material::TimberWall] {
        let (now, c) = after(&dry, m, false, 10.0);
        assert!(now == m && c.built && c.wear == 0.0, "{m:?} dry: {now:?}, {c:?}");
    }
    // Wet, each by its own row.
    let mut earth_only = config();
    earth_only.settlement.dig.walls.earth.flow_life_s = 2.0;
    let mut timber_only = config();
    timber_only.settlement.dig.walls.timber.flow_life_s = 2.0;
    let (e, ec) = after(&earth_only, Material::EarthWall, true, 6.0);
    assert!(e == Material::Soil && !ec.built, "earth by its own 2 s life: {e:?}, {ec:?}");
    let (t, tc) = after(&earth_only, Material::TimberWall, true, 6.0);
    assert!(t == Material::TimberWall && tc.built && tc.wear == 0.0, "timber with life 0 under earth's 2 s: {t:?}, {tc:?}");
    let (t, tc) = after(&timber_only, Material::TimberWall, true, 6.0);
    assert!(t == Material::Air && !tc.built, "timber by its own 2 s life: {t:?}, {tc:?}");
    let (e, ec) = after(&timber_only, Material::EarthWall, true, 6.0);
    assert!(e == Material::EarthWall && ec.built && ec.wear == 0.0, "earth with life 0 under timber's 2 s: {e:?}, {ec:?}");
    // Stone, shipped lives.
    let mut stone = config();
    let shipped = FaunaConfig::default().settlement.dig.walls.stone;
    stone.settlement.dig.walls.stone.soak_life_s = shipped.soak_life_s;
    stone.settlement.dig.walls.stone.flow_life_s = shipped.flow_life_s;
    for w in [&mut stone.settlement.dig.walls.earth, &mut stone.settlement.dig.walls.timber] {
        w.soak_life_s = 0.5;
        w.flow_life_s = 0.5;
    }
    let (s, sc) = after(&stone, Material::StoneWall, true, 20.0);
    assert!(s == Material::StoneWall && sc.built && sc.wear == 0.0, "stone under the pond: {s:?}, {sc:?}");
}

/// **Soaked earth walls wear back to soil with their water, spoil and books conserved; a worn
/// cell leaves the building incomplete and a colonist's rebuild restores it at its own cost.**
/// A two-cell earth wall, each cell rammed from 2 spoil cells, its pores then filled (no free
/// water against it); earth's soak life 1 s, flow life 0; a store holding 4 spoil cells and a
/// colonist near (a load of 8 cells). Hand-worked:
/// - worn: both cells soil in place; each record unbuilt and worn; the building incomplete; the
///   colony's `cells_unbuilt` for earth up by 2; a Build designation open again; world soil +
///   held spoil unchanged (one cell of each back in place, one loose); the world's water (every
///   store it owns) unchanged within 1e-9 of a cell's volume; the books close.
/// - rebuilt from the store (wear switched off once worn; gameplay: the builder fetches what the worn cells lack, one cell
///   each, its own soil rammed again for the other): both cells earth wall, built, not worn,
///   each embodying exactly its cost of 2 spoil; the building complete; no Build designation
///   open; world soil + held spoil still unchanged; the books close.
/// Catches: soak ignored, wear making or losing soil or water, a worn cell left built in the
/// books (or the building left complete), a repair never offered, a worn cell that cannot be
/// rebuilt in its own soil, a rebuild that charges more (or less) than the cell's cost.
#[test]
fn soaked_earth_wears_to_soil_conserving_everything_and_a_rebuild_restores_it() {
    let mut cfg = config();
    cfg.settlement.dig.walls.earth.soak_life_s = 1.0;
    cfg.settlement.dig.load_cells = 8;
    let mut sim = sim_of(world(24, 16), cfg);
    let me = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 5 }, 0.0).expect("a colonist");
    let cells = [CELL, [CELL[0] + 1, CELL[1], CELL[2]]];
    let need = Some((cells_need(Material::Soil), 2.0));
    let bp = blueprints::Blueprint { kind: BuildingKind::Shelter, origin: [CELL[0], FLOOR, CELL[2] - 1], cells: cells.iter().map(|&c| SiteCell::new(c, Material::EarthWall, need)).collect(), at: [0.0; 3], dig: Vec::new() };
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    assert_eq!(blueprints::grant_supply(sim.fauna_mut(), b), Ok(2));
    for c in cells {
        dig::request_op(sim.fauna_mut(), Request::Build { cell: c, material: Material::EarthWall, blueprint: b }, None, [0.0; 3]).unwrap();
        sim.step();
    }
    seconds(&mut sim, 0.2);
    assert!(state(&sim).buildings.get(b).is_some_and(|b| b.complete), "fixture: built and complete");
    let store = colony::place_store(sim.fauna_mut(), [4.5 * V, f64::from(FLOOR + 1) * V, 4.5 * V], V, 1000.0).unwrap();
    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>();
        let id = s.ids.take();
        s.stores.get_mut(store).unwrap().lots.push(Held { id, stock: Stock::cells(Material::Soil, 4) });
        s.ledger.cells_granted_in[Material::Soil as usize] += 4;
    }
    // Soak them: each cell's pores full, through a material swap that keeps the cell's water.
    let vol = sim.world().config().voxel_volume();
    let pores = sim.world().config().materials.pore_capacity(Material::EarthWall);
    assert!(pores > 0.0, "fixture: earth walls hold pore water");
    for c in cells {
        let (x, y, z) = (i64::from(c[0]), c[1], c[2]);
        sim.world_mut().apply(WorldCommand::SetMaterial { x, y, z, material: Material::Air });
        sim.world_mut().apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.999 * pores * vol });
        sim.world_mut().apply(WorldCommand::SetMaterial { x, y, z, material: Material::EarthWall });
        assert!(sim.world().view().pore_at(x, y, z) > 0.99, "fixture: soaked");
    }
    let soil0 = in_world(&sim, Material::Soil) + held(&sim, Material::Soil);
    let water0 = water_in_world(&sim);
    let unbuilt0 = colony::ledger(sim.fauna()).cells_unbuilt[Material::EarthWall as usize];
    // Worn.
    for _ in 0..(20 * TICK_HZ) {
        sim.step();
        if cells.iter().all(|&c| material(&sim, c) != Material::EarthWall) {
            break;
        }
    }
    for c in cells {
        assert_eq!(material(&sim, c), Material::Soil, "{c:?} worn back to soil in place within 20 s");
        let sc = cell_of(&sim, b, c);
        assert!(!sc.built && sc.worn, "unbuilt and worn in the books: {sc:?}");
    }
    let s = state(&sim);
    assert!(!s.buildings.get(b).unwrap().complete, "a worn building is incomplete");
    assert_eq!(colony::ledger(sim.fauna()).cells_unbuilt[Material::EarthWall as usize], unbuilt0 + 2, "booked unbuilt");
    assert!(s.designations.list.iter().any(|d| d.kind == DesignationKind::Build { blueprint: b } && d.status == Status::Open), "a repair is offered");
    assert_eq!(in_world(&sim, Material::Soil) + held(&sim, Material::Soil), soil0, "spoil: world + held unchanged");
    let water1 = water_in_world(&sim);
    assert!((water1 - water0).abs() <= 1e-9 * vol, "water: {water0} m³ before, {water1} after");
    closes(&sim, "worn");
    // Rebuilt: wear off from here (the rammed soil is still wet), so the rebuild alone is read.
    sim.fauna_mut().config_mut().settlement.dig.walls.earth.soak_life_s = 0.0;
    let mut done = false;
    for _ in 0..6000 {
        sim.step();
        if state(&sim).buildings.get(b).is_some_and(|b| b.complete) && colony::colonist(sim.fauna(), me).is_some_and(|c| c.2.load.is_none()) {
            done = true;
            break;
        }
    }
    let rebuilt: Vec<SiteCell> = cells.iter().map(|&c| cell_of(&sim, b, c)).collect();
    assert!(done, "the colonist rebuilt the worn cells: {rebuilt:?}, job {:?}", colony::colonist(sim.fauna(), me).map(|c| c.1));
    for (c, sc) in cells.iter().zip(&rebuilt) {
        assert_eq!(material(&sim, *c), Material::EarthWall, "{c:?} rammed again");
        let spoil = sc.stock.as_ref().map(|h| cells_of(&h.stock, Material::Soil));
        assert!(sc.built && !sc.worn && sc.wear == 0.0 && spoil == Some(2), "{c:?} built, not worn, embodying its cost of 2 spoil: {sc:?}");
    }
    let s = state(&sim);
    assert!(!s.designations.list.iter().any(|d| d.kind == DesignationKind::Build { blueprint: b } && d.status == Status::Open), "no repair left open");
    assert_eq!(in_world(&sim, Material::Soil) + held(&sim, Material::Soil), soil0, "spoil: world + held unchanged");
    closes(&sim, "rebuilt");
}

// ------------------------------------------------------------------ 5. comfort

/// A world at midnight (the day clock on, starting at hour 0) with a shelter of `m` round
/// `(6..=11, 6..=11)`: walls one cell thick, ten high, a roof; its building cells built. Its
/// inside is `7..=10`.
fn shelter_world(m: Material) -> (World, Vec<SiteCell>) {
    let mut w = world_with(32, 24, V, cubarium_voxel::weather::DayClock { start_hour: 0.0, ..Default::default() });
    let mut cells = Vec::new();
    let (x0, x1, z0, z1, top) = (6u32, 11u32, 6u32, 11u32, FLOOR + 10);
    for x in x0..=x1 {
        for z in z0..=z1 {
            let edge = x == x0 || x == x1 || z == z0 || z == z1;
            let ys: Vec<u32> = if edge { (FLOOR + 1..=top + 1).collect() } else { vec![top + 1] };
            for y in ys {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
                let mut c = SiteCell::new([x, y, z], m, None);
                c.built = true;
                cells.push(c);
            }
        }
    }
    (w, cells)
}

/// Colonist upkeep paid over `s` seconds in a world with a colonist inside a shelter of `m`
/// (complete or not) at midnight, asleep throughout, `(respired, the colonist's basal × sleep_upkeep per
/// second)`.
fn asleep_paid(m: Material, complete: bool, saving: [f64; 3], s: f64) -> (f64, f64) {
    let mut cfg = config();
    cfg.settlement.dig.walls.timber.sleep_saving = saving[0];
    cfg.settlement.dig.walls.stone.sleep_saving = saving[1];
    cfg.settlement.dig.walls.earth.sleep_saving = saving[2];
    // A day-active colonist, at midnight: asleep.
    cfg.founders[Founder::Colonist.index()].active = cubarium_voxel_fauna::Activity::Diurnal;
    let (w, cells) = shelter_world(m);
    let mut sim = sim_of(w, cfg);
    let me = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 8 }, 0.0).expect("a colonist inside");
    let b = colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, [8, FLOOR, 5], cells, 0.0).unwrap();
    if !complete {
        sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>().buildings.get_mut(b).unwrap().complete = false;
    }
    seconds(&mut sim, 1.0);
    let a = *sim.fauna().view().animal(me).expect("alive");
    assert_eq!(a.state, State::Asleep, "fixture: asleep");
    let before = sim.fauna().view().ledger.respired_out;
    seconds(&mut sim, s);
    let a = *sim.fauna().view().animal(me).expect("alive");
    assert_eq!(a.state, State::Asleep, "fixture: still asleep");
    let phys = *sim.fauna().config().founder(Founder::Colonist);
    (sim.fauna().view().ledger.respired_out - before, phys.sleep_upkeep * phys.core.maintenance_per_s * a.body)
}

/// **A colonist asleep in a complete shelter pays less upkeep than one asleep with no shelter
/// over it, by the material's cover share.** Explicit savings timber 0.3, stone 0.1, earth
/// 0.2. Each colonist sleeps through 5 s inside a shelter of one material, once complete and
/// once incomplete (no cover: the open's upkeep). Hand-worked: the difference is
/// saving × sleep_upkeep × basal × 5 s (within 1 % — the body's basal moves a little as it
/// burns), so timber's colonist pays least, then earth's, then stone's. Catches: cover from the
/// wrong material, cover never reaching the upkeep, cover from an incomplete shelter.
#[test]
fn a_colonist_asleep_in_a_complete_shelter_pays_less_by_its_cover_share() {
    let saving = [0.3, 0.1, 0.2];
    let s = 5.0;
    let mut paid = Vec::new();
    for (m, share) in [(Material::TimberWall, 0.3), (Material::StoneWall, 0.1), (Material::EarthWall, 0.2)] {
        let (open, rate) = asleep_paid(m, false, saving, s);
        let (covered, _) = asleep_paid(m, true, saving, s);
        let want = share * rate * s;
        let got = open - covered;
        assert!((got - want).abs() <= 0.01 * want, "{m:?}: saved {got}, want {want} (open {open}, covered {covered})");
        paid.push(covered);
    }
    assert!(paid[0] < paid[2] && paid[2] < paid[1], "timber < earth < stone: {paid:?}");
}

// ------------------------------------------------------------------ 6. saves

/// **A world with each wall material and a half-worn earth wall saves, loads and continues the
/// same.** A stone and a timber cell (dry) and an earth cell beside the pond, earth's flow life
/// 4 s (0.9 full: 0.225 of its life a second): after 2 s it is about half worn. Saved and loaded
/// through the save codecs: the colony state (the cell's wear) loads back equal, and stepping
/// both 4 s more keeps the colony state, the animals and the world byte-equal every tick; at the
/// end the loaded world's earth cell is worn to soil and the other two stand. Catches: wear or
/// the worn flag lost or reset on load, a wall material saved as another.
#[test]
fn each_material_and_a_half_worn_earth_wall_save_load_and_continue_the_same() {
    let mut cfg = config();
    cfg.settlement.dig.walls.earth.flow_life_s = 4.0;
    let mut sim = sim_of(pond_world(), cfg);
    let stone = [4, FLOOR + 1, 4];
    let timber = [16, FLOOR + 1, 4];
    built_cell(&mut sim, stone, Material::StoneWall, need_of(Material::StoneWall));
    built_cell(&mut sim, timber, Material::TimberWall, need_of(Material::TimberWall));
    let earth = built_cell(&mut sim, CELL, Material::EarthWall, need_of(Material::EarthWall));
    fill_pond(&mut sim);
    seconds(&mut sim, 2.0);
    let wear = cell_of(&sim, earth, CELL).wear;
    assert!(wear > 0.2 && wear < 0.8, "fixture: half worn ({wear})");
    let world = World::load(&sim.world().save()).expect("the world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the animals load");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    assert_eq!(cell_of(&loaded, earth, CELL).wear, wear, "the wear loads back");
    assert_eq!(state(&loaded), state(&sim), "the colony state loads back");
    for (c, m) in [(stone, Material::StoneWall), (timber, Material::TimberWall), (CELL, Material::EarthWall)] {
        assert_eq!(material(&loaded, c), m, "{m:?} loads as itself");
    }
    for t in 0..(4 * TICK_HZ) {
        sim.step();
        loaded.step();
        assert!(state(&sim) == state(&loaded), "tick {t}: the colony state differs after the load");
        assert!(sim.fauna().save() == loaded.fauna().save(), "tick {t}: the animals differ after the load");
        assert!(sim.world().save() == loaded.world().save(), "tick {t}: the world differs after the load");
    }
    assert_eq!(material(&loaded, CELL), Material::Soil, "the loaded earth cell wore on");
    assert_eq!((material(&loaded, stone), material(&loaded, timber)), (Material::StoneWall, Material::TimberWall));
    closes(&loaded, "loaded");
}
