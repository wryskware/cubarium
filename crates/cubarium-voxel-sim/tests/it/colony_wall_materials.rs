//! **WALL-MATERIALS** (Wrysk's Q3, 2026-10-22: timber, stone and earth are all building
//! materials, each with its own advantages and costs): the implementer's focused checks, one per
//! mechanism. An independent test-author pass follows.
//!
//! - a shelter of each wall material is that material's world cells, paid in its own stock by the
//!   cell's volume (whole cells rounded along the blueprint; wood by the m³);
//! - a wall cell's build work is its material's work per unit times its cost;
//! - water wears a packed-earth cell back to soil in place, every cell of its spoil accounted
//!   for, and its Build designation opens again; a timber cell rots to air, its wood to the plants;
//! - dressed stone does not wear under the same water;
//! - a colonist inside a complete shelter carries that wall material's sleep cover, none outside.
//!
//! Tiny worlds at the shipped 0.125 m voxel; every cost, pace, life and saving is an explicit
//! test input, never a shipped value.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::jobs::{build, dig};
use cubarium_voxel_colony::{self as colony, blueprints, BioFood, BuildingKind, ColonyState, LotKey, Request, SiteCell, Status, Stock};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock, WallMaterial};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
/// The floor's support face: rock in `1..FLOOR`, soil on `FLOOR`.
const FLOOR: u32 = 3;
const H: u32 = 24;

fn world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: H,
        depth: d,
        voxel_m: V,
        rain_m_per_s: 0.0,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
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

/// A flush every tick, short explicit work, a wear pass every half second, explicit costs.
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
    }
    s.dig.walls.timber.per_m3 = 100.0;
    s.dig.walls.stone.per_m3 = 1.0;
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

fn closes(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the books close: {r:?}");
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

/// Cells of `m` the colony holds anywhere: store lots, loose items, building cells, hands.
fn held(sim: &Sim, m: Material) -> u64 {
    let s = state(sim);
    let of = |st: &Stock| st.cell_count().filter(|(k, _)| *k == m).map_or(0, |(_, n)| u64::from(n));
    let stores: u64 = s.stores.0.iter().flat_map(|st| st.lots.iter()).map(|h| of(&h.stock)).sum();
    let loose: u64 = s.items.0.iter().map(|i| of(&i.stock.stock)).sum();
    let cells: u64 = s.buildings.0.iter().flat_map(|b| b.cells.iter()).filter_map(|c| c.stock.as_ref()).map(|h| of(&h.stock)).sum();
    stores + loose + cells
}

// ------------------------------------------------------------------ 1. its own stock

/// **A shelter of each wall material is its material and pays its own stock by the cell's
/// volume.** Planned on flat ground with explicit costs — timber 100 units of wood a m³, stone
/// 1 cell of rock a cell, earth 1.5 cells of spoil a cell: every wall and roof cell is that
/// material's world material and needs that material's lot (wood, dug rock, dug soil); a wood
/// cell needs 100 × 0.125³ = 0.1953125 units; a cells cost is whole cells, 1 or 2 for earth,
/// summing to round(1.5 × n) over its n wall cells; stone costs 1 a cell; the door cells keep
/// the door's cost. Catches: a wall material ignored (stone everywhere), a stock crossed, a
/// cost not scaled by the volume, cells costs that drift from their total.
#[test]
fn each_wall_material_is_its_own_cells_paid_in_its_own_stock() {
    let cfg = config();
    let w = world(48, 32);
    let origin = [10, FLOOR, 10];
    for wall in WallMaterial::ALL {
        let bp = blueprints::plan_with(&cfg, BuildingKind::Shelter, origin, &w.view(), wall);
        let walls: Vec<&SiteCell> = bp.cells.iter().filter(|c| c.material != Material::Door).collect();
        let doors: Vec<&SiteCell> = bp.cells.iter().filter(|c| c.material == Material::Door).collect();
        assert!(walls.len() > 100 && !doors.is_empty(), "{wall:?}: a shelter's walls, roof and doorway ({} walls, {} doors)", walls.len(), doors.len());
        for c in &walls {
            assert_eq!(c.material, wall.material(), "{wall:?}: a wall cell of another material");
        }
        for c in &doors {
            assert_eq!(c.need, Some((LotKey::Cells(Material::Rock as u8), 1.0)), "{wall:?}: the door keeps its own cost");
        }
        let n = walls.len() as f64;
        match wall {
            WallMaterial::Timber => {
                for c in &walls {
                    let (key, q) = c.need.expect("a timber cell costs wood");
                    assert_eq!(key, LotKey::Bio(BioFood::Wood));
                    assert!((q - 100.0 * V * V * V).abs() <= 1e-12, "a timber cell costs {q}");
                }
            }
            WallMaterial::Stone => {
                for c in &walls {
                    assert_eq!(c.need, Some((LotKey::Cells(Material::Rock as u8), 1.0)));
                }
            }
            WallMaterial::Earth => {
                let mut total = 0.0;
                for c in &walls {
                    let (key, q) = c.need.expect("an earth cell costs spoil");
                    assert_eq!(key, LotKey::Cells(Material::Soil as u8));
                    assert!(q == 1.0 || q == 2.0, "an earth cell costs whole cells, 1 or 2: {q}");
                    total += q;
                }
                assert_eq!(total, (1.5 * n).round(), "{n} earth cells at 1.5 a cell");
            }
        }
    }
}

// ------------------------------------------------------------------ 2. build time

/// **A wall cell's build work is its material's work per unit × its cost; a door's is
/// `build_s`.** Explicit paces: timber 3 s a unit of wood, stone 5 s a cell, earth 2 s a cell,
/// `build_s` 0.7 s. A timber cell of 0.4 units is 1.2 s, a stone cell of 1 is 5 s, an earth
/// cell of 2 is 4 s, a door 0.7 s. Catches: one pace for every wall, work not scaled by the
/// cost, a door paced as a wall.
#[test]
fn a_wall_cells_build_work_is_its_pace_times_its_cost() {
    let mut cfg = config();
    let k = &mut cfg.settlement.dig;
    k.walls.timber.work_s_per_unit = 3.0;
    k.walls.stone.work_s_per_unit = 5.0;
    k.walls.earth.work_s_per_unit = 2.0;
    k.build_s = 0.7;
    let at = [1, 1, 1];
    let cases = [
        (Material::TimberWall, Some((LotKey::Bio(BioFood::Wood), 0.4)), 1.2),
        (Material::StoneWall, Some((LotKey::Cells(Material::Rock as u8), 1.0)), 5.0),
        (Material::EarthWall, Some((LotKey::Cells(Material::Soil as u8), 2.0)), 4.0),
        (Material::Door, Some((LotKey::Cells(Material::Rock as u8), 1.0)), 0.7),
    ];
    for (m, need, want) in cases {
        let got = build::work_s(&cfg.settlement, &SiteCell::new(at, m, need));
        assert!((got - want).abs() <= 1e-12, "{m:?}: {got} s, want {want}");
    }
}

// ------------------------------------------------------------------ 3, 4. wear

/// A world with a one-cell pond: the wall cell at `CELL`, a pocket of water beside it at
/// `POND` (rock round it and under it), 0.9 full.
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

/// One built wall cell of `m` costing `need`, built through the flush from granted supply.
fn built_cell(sim: &mut Sim, m: Material, need: (LotKey, f64)) -> u64 {
    let bp = blueprints::Blueprint { kind: BuildingKind::Shelter, origin: [CELL[0], FLOOR, CELL[2] - 1], cells: vec![SiteCell::new(CELL, m, Some(need))], at: [0.0; 3], dig: Vec::new() };
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    assert_eq!(blueprints::grant_supply(sim.fauna_mut(), b), Ok(1));
    dig::request_op(sim.fauna_mut(), Request::Build { cell: CELL, material: m, blueprint: b }, None, [0.0; 3]).unwrap();
    for _ in 0..10 {
        sim.step();
    }
    assert_eq!(material(sim, CELL), m, "the cell was built");
    assert!(state(sim).buildings.get(b).is_some_and(|b| b.complete), "built and complete");
    b
}

fn seconds(sim: &mut Sim, s: f64) {
    for _ in 0..(s * f64::from(TICK_HZ)).round() as u64 {
        sim.step();
    }
}

/// **Water against a packed-earth cell wears it back to soil, in place, and every cell of its
/// spoil is accounted for.** An earth cell rammed from 2 cells of spoil stands beside a pond
/// 0.9 full; its flow life is 2 s, soaking ignored, a wear pass every 0.5 s: it wears 0.45 a
/// second, so it stands after 1 s and is soil by 4 s. Then: the cell is soil (no earth wall
/// left in the world), the building cell unbuilt, marked worn, holding nothing, the building
/// incomplete and its Build designation open again; the world gained one soil cell and the
/// colony holds the other loose, so world soil + held soil is what it was; the books close.
/// Catches: wear that never happens or happens at once, a worn cell vanishing to air, spoil
/// lost or doubled, a repair never offered.
#[test]
fn water_wears_an_earth_cell_back_to_soil_and_its_spoil_is_conserved() {
    let mut cfg = config();
    cfg.settlement.dig.walls.earth.flow_life_s = 2.0;
    let mut sim = sim_of(pond_world(), cfg);
    let b = built_cell(&mut sim, Material::EarthWall, (LotKey::Cells(Material::Soil as u8), 2.0));
    let soil0 = in_world(&sim, Material::Soil) + held(&sim, Material::Soil);
    assert_eq!(held(&sim, Material::Soil), 2, "the cell embodies its two spoil cells");
    fill_pond(&mut sim);
    seconds(&mut sim, 1.0);
    assert_eq!(material(&sim, CELL), Material::EarthWall, "it stands after 1 s (0.45 of its life)");
    seconds(&mut sim, 3.0);
    assert_eq!(material(&sim, CELL), Material::Soil, "worn back to soil by 4 s");
    assert_eq!(in_world(&sim, Material::EarthWall), 0);
    let s = state(&sim);
    let bd = s.buildings.get(b).expect("the building stays");
    let c = bd.cell(CELL).expect("its cell stays");
    assert!(!c.built && c.worn && c.stock.is_none(), "unbuilt, worn, empty: {c:?}");
    assert!(!bd.complete, "a worn building is incomplete");
    assert!(
        s.designations.list.iter().any(|d| d.kind == colony::DesignationKind::Build { blueprint: b } && d.status == Status::Open),
        "its Build designation is open again"
    );
    assert_eq!(in_world(&sim, Material::Soil) + held(&sim, Material::Soil), soil0, "soil in the world + soil held is unchanged");
    assert_eq!(held(&sim, Material::Soil), 1, "the second spoil cell lies loose");
    closes(&sim);
}

/// **A timber cell rots to air and its wood goes to the plants.** Under the same pond, flow life
/// 2 s: by 4 s the cell is air, unbuilt and not worn (nothing fills it), and the colony's books
/// show the cell's whole wood handed to the plants (`to_flora` up by it) or still held loose.
/// Catches: rotted wood that vanishes, a timber cell left as soil.
#[test]
fn a_timber_cell_rots_to_air_and_its_wood_returns_to_the_plants() {
    let mut cfg = config();
    cfg.settlement.dig.walls.timber.flow_life_s = 2.0;
    let mut sim = sim_of(pond_world(), cfg);
    let wood = 0.25;
    let b = built_cell(&mut sim, Material::TimberWall, (LotKey::Bio(BioFood::Wood), wood));
    let to0 = colony::ledger(sim.fauna()).to_flora.organic;
    fill_pond(&mut sim);
    seconds(&mut sim, 4.0);
    assert_eq!(material(&sim, CELL), Material::Air, "rotted away");
    let s = state(&sim);
    let c = s.buildings.get(b).and_then(|b| b.cell(CELL)).cloned().expect("its cell stays");
    assert!(!c.built && !c.worn && c.stock.is_none(), "unbuilt, not worn in place: {c:?}");
    let loose: f64 = s.items.0.iter().filter(|i| i.stock.stock.key() == LotKey::Bio(BioFood::Wood)).map(|i| i.stock.stock.qty()).sum();
    let returned = colony::ledger(sim.fauna()).to_flora.organic - to0;
    assert!((returned + loose - wood).abs() <= 1e-12, "the wood: {returned} to the plants + {loose} loose, of {wood}");
    closes(&sim);
}

/// **Dressed stone does not wear.** A stone cell beside the same pond with the stone wall's
/// shipped lives (Wrysk's call: stone is the most durable; the brief: none at game time scales)
/// stands unworn after 10 s. Catches: stone wearing at earth's rate, wear read off the wrong row.
#[test]
fn a_stone_cell_beside_water_does_not_wear() {
    let mut cfg = config();
    cfg.settlement.dig.walls.stone = FaunaConfig::default().settlement.dig.walls.stone;
    cfg.settlement.dig.walls.stone.work_s_per_unit = 0.1;
    cfg.settlement.dig.walls.earth.flow_life_s = 2.0;
    let mut sim = sim_of(pond_world(), cfg);
    let b = built_cell(&mut sim, Material::StoneWall, (LotKey::Cells(Material::Rock as u8), 1.0));
    fill_pond(&mut sim);
    seconds(&mut sim, 10.0);
    assert_eq!(material(&sim, CELL), Material::StoneWall);
    let c = state(&sim).buildings.get(b).and_then(|b| b.cell(CELL)).cloned().expect("its cell");
    assert!(c.built && c.wear == 0.0, "unworn: {c:?}");
    closes(&sim);
}

// ------------------------------------------------------------------ 5. comfort

/// A world with a complete shelter of `m` round `(6..=11, 6..=11)`: walls one cell thick, ten
/// high, a roof; its building record complete. Its inside is `7..=10`.
fn shelter_world(m: Material) -> (World, Vec<SiteCell>) {
    let mut w = world(32, 24);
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

fn cover_inside(m: Material, saving: [f64; 3]) -> (f64, f64) {
    let mut cfg = config();
    cfg.settlement.dig.walls.timber.sleep_saving = saving[0];
    cfg.settlement.dig.walls.stone.sleep_saving = saving[1];
    cfg.settlement.dig.walls.earth.sleep_saving = saving[2];
    let (w, cells) = shelter_world(m);
    let mut sim = sim_of(w, cfg);
    let inside = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 8 }, 0.0).expect("a colonist inside");
    let outside = sim.spawn_colonist(At::Face { x: 20, y: FLOOR, z: 16 }, 0.0).expect("a colonist outside");
    colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, [8, FLOOR, 5], cells, 0.0).unwrap();
    seconds(&mut sim, 0.5);
    let cover = |id| sim.fauna().view().animal(id).expect("alive").founder_state.sleep_cover;
    assert_eq!(cover(outside), 0.0, "{m:?}: no cover in the open");
    (cover(inside), cover(outside))
}

/// **A colonist inside a complete shelter carries its wall material's sleep cover; outside, or
/// once the shelter is incomplete, none.** Explicit savings timber 0.3, stone 0.1, earth 0.2:
/// the colonist inside a timber shelter carries 0.3, inside stone 0.1, inside earth 0.2 (so the
/// rest it pays, a_sleepers_cover_cuts_its_sleep_upkeep_by_its_share in the animal layer, orders
/// timber < earth < stone < open); the one outside 0. A shelter made incomplete takes the cover
/// away. Catches: one cover for every material, cover in the open, cover from a broken shelter.
#[test]
fn a_colonist_inside_a_complete_shelter_carries_its_wall_materials_cover() {
    let saving = [0.3, 0.1, 0.2];
    let (timber, _) = cover_inside(Material::TimberWall, saving);
    let (stone, _) = cover_inside(Material::StoneWall, saving);
    let (earth, _) = cover_inside(Material::EarthWall, saving);
    assert_eq!((timber, stone, earth), (0.3, 0.1, 0.2), "each shelter's own cover");
    assert!(timber > earth && earth > stone && stone > 0.0, "the covers order the rest");
    // Incomplete: no cover.
    let mut cfg = config();
    cfg.settlement.dig.walls.timber.sleep_saving = 0.3;
    let (w, cells) = shelter_world(Material::TimberWall);
    let mut sim = sim_of(w, cfg);
    let me = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 8 }, 0.0).expect("a colonist inside");
    let b = colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, [8, FLOOR, 5], cells, 0.0).unwrap();
    seconds(&mut sim, 0.5);
    assert_eq!(sim.fauna().view().animal(me).unwrap().founder_state.sleep_cover, 0.3);
    sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>().buildings.get_mut(b).unwrap().complete = false;
    seconds(&mut sim, 0.5);
    assert_eq!(sim.fauna().view().animal(me).unwrap().founder_state.sleep_cover, 0.0, "an incomplete shelter covers no one");
}
