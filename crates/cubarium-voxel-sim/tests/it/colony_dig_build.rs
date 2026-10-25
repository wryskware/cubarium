//! J-DIG-BUILD (implementer's checks; the independent test pass is a test-author's): a colonist
//! digs a designation's cells into stone for a store, a dig under a standing body waits and is
//! refused instead of unlisting the body, and a crew builds a small shelter from stored stone.
//! Each checks the colony's books close (cells exact, the cross-layer equalities). Tiny flat
//! worlds at the shipped 0.125 m voxel, the work times and the flush period set short here
//! (explicit inputs, never the shipped values).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{blueprints, jobs::dig, place_store, BuildingKind, Stock};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
const W: u32 = 48;
const D: u32 = 32;
/// The floor's support face: rock below, soil on top.
const FLOOR: u32 = 3;

fn world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 24,
        depth: D,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=FLOOR {
                let m = if y == FLOOR { Material::Soil } else { Material::Rock };
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
            }
        }
    }
    world
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 0.05;
    s.occupied_retry_s = 1.0;
    s.dig.dig_rock_s = 0.2;
    s.dig.dig_soil_s = 0.1;
    s.dig.build_s = 0.1;
    s.dig.walls.stone.work_s_per_unit = 0.1;
    s.dig.dump_s = 0.05;
    s.dig.load_cells = 8;
    s.dig.shelter = cubarium_voxel_fauna::settlement::ShelterShape { inner_x: 2, inner_z: 2, headroom: 3, door_width: 2 };
    c
}

fn sim() -> Sim {
    Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config()), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn material(sim: &Sim, c: [u32; 3]) -> Material {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2])
}

fn closes(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the colony's books close");
}

fn alive(sim: &Sim, id: u64) -> bool {
    sim.fauna().view().animals.iter().any(|a| a.id == id)
}

/// **A dig designation becomes stone in a store**: two soil and two rock cells beside the
/// colonist are dug (air after), the rock reaches the store as cells, the soil is set down or
/// carried (no dump here), keeping the designation blocked, and every cell is accounted for.
#[test]
fn a_dig_becomes_stone_in_the_store() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    let store = place_store(sim.fauna_mut(), [(10.0 + 0.5) * V, f64::from(FLOOR + 1) * V, (6.0 + 0.5) * V], V, 100.0).unwrap();
    let cells = vec![[14, FLOOR, 10], [15, FLOOR, 10], [14, FLOOR - 1, 10], [15, FLOOR - 1, 10]];
    let d = dig::designate_dig(sim.fauna_mut(), cells.clone()).unwrap();
    for _ in 0..1200 {
        sim.step();
        if cells.iter().all(|&c| material(&sim, c) == Material::Air) && cubarium_voxel_colony::colonist(sim.fauna(), id).is_some_and(|(_, j, c, _)| j.kind == cubarium_voxel_colony::JobKind::Idle && c.load.is_none()) {
            break;
        }
    }
    for &c in &cells {
        assert_eq!(material(&sim, c), Material::Air, "cell {c:?} dug");
    }
    let state = cubarium_voxel_colony::state(sim.fauna());
    assert_eq!(state.designations.get(d).map(|d| d.status), Some(cubarium_voxel_colony::Status::Open));
    assert_eq!(state.designations.get(d).and_then(|d| d.blocked), Some(cubarium_voxel_colony::Blocked::NoStoreRoom));
    let stone: u32 = state.stores.get(store).unwrap().lots.iter().filter_map(|h| h.stock.cell_count()).filter(|(m, _)| *m == Material::Rock).map(|(_, n)| n).sum();
    assert_eq!(stone, 2, "both rock cells in the store");
    assert!(alive(&sim, id));
    closes(&sim);
}

/// **A dig under a standing body drops it to the floor below**: the body is never unlisted (the
/// smoke's "removed"); it stands on the face under the dug cell, and the dig committed.
#[test]
fn a_dig_under_a_standing_body_drops_it() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 20, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    sim.step();
    let a = sim.fauna().view().animals.iter().find(|a| a.id == id).copied().unwrap();
    let under = [a.site.x, a.site.y, a.site.z];
    let m = material(&sim, under);
    let op = cubarium_voxel_colony::request_cell(sim.fauna_mut(), under, m, Material::Air, None).unwrap();
    for _ in 0..5 {
        sim.step();
        assert!(alive(&sim, id), "the body stands");
    }
    let r = cubarium_voxel_colony::take_receipt(sim.fauna_mut(), op).expect("settled");
    assert!(matches!(r.outcome, cubarium_voxel_colony::Outcome::Committed(_)));
    assert_eq!(material(&sim, under), Material::Air);
    let after = sim.fauna().view().animals.iter().find(|a| a.id == id).copied().unwrap();
    assert_eq!(after.site.y, under[1] - 1, "on the face below");
    assert_eq!(sim.fauna().view().ledger.deaths_by_cause[3], 0, "nothing removed");
    closes(&sim);
}

/// **A crew builds a small shelter from stored stone**: every planned cell becomes its material,
/// the building completes, and the stone it took is embodied (held cells exact).
#[test]
fn a_crew_builds_a_shelter_from_stored_stone() {
    let mut sim = sim();
    let a = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 8 }, 0.0).expect("a colonist");
    let b = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 14 }, 0.0).expect("a colonist");
    let store = place_store(sim.fauna_mut(), [(14.0 + 0.5) * V, f64::from(FLOOR + 1) * V, (11.0 + 0.5) * V], V, 1000.0).unwrap();
    let bp = blueprints::plan(sim.fauna().config(), BuildingKind::Shelter, [20, FLOOR, 10], &sim.world().view());
    let n = bp.cells.len() as u32;
    assert!(n > 0);
    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<cubarium_voxel_colony::ColonyState>();
        let id = s.ids.take();
        s.stores.get_mut(store).unwrap().lots.push(cubarium_voxel_colony::Held { id, stock: Stock::cells(Material::Rock, n + 4) });
        s.ledger.cells_granted_in[Material::Rock as usize] += u64::from(n + 4);
    }
    let cells: Vec<([u32; 3], Material)> = bp.cells.iter().map(|c| (c.cell, c.material)).collect();
    let building = blueprints::place(sim.fauna_mut(), bp).unwrap();
    for _ in 0..4000 {
        sim.step();
        if cubarium_voxel_colony::state(sim.fauna()).buildings.get(building).is_some_and(|b| b.complete) {
            break;
        }
    }
    let state = cubarium_voxel_colony::state(sim.fauna());
    let bld = state.buildings.get(building).unwrap();
    let built = bld.cells.iter().filter(|c| c.built).count();
    let left: Vec<_> = bld.cells.iter().filter(|c| !c.built).map(|c| (c.cell, c.material, c.stock.as_ref().map(|h| h.stock.qty()))).collect();
    let jobs: Vec<_> = [a, b].iter().map(|&i| cubarium_voxel_colony::colonist(sim.fauna(), i).map(|(_, j, c, _)| (j, c.load.map(|h| h.stock.qty())))).collect();
    let pos: Vec<_> = sim.fauna().view().animals.iter().map(|x| (x.id, x.site, x.pose.x / V, x.pose.z / V, x.pose.heading_rad, x.state)).collect();
    assert!(bld.complete, "{built} of {n} cells built; left {left:?}; jobs {jobs:?}; at {pos:?}; designations {:?}", state.designations.list);
    for (c, m) in cells {
        assert_eq!(material(&sim, c), m, "cell {c:?}");
    }
    assert!(alive(&sim, a) && alive(&sim, b));
    closes(&sim);
}

/// Soil cells of the world (every column, the layers a dig or dump here can touch).
fn soil_in_world(sim: &Sim) -> u64 {
    let c = sim.world().config().clone();
    let mut n = 0;
    for z in 0..c.depth {
        for y in 0..=FLOOR + 2 {
            for x in 0..c.width {
                n += u64::from(sim.world().view().material_at(i64::from(x), y, z) == Material::Soil);
            }
        }
    }
    n
}

/// Soil cells the colony holds, every holder (stores, loose, blueprints, ops, hands).
fn soil_held(sim: &Sim) -> u64 {
    let h = cubarium_voxel_colony::holdings(sim.fauna(), sim.flora().config());
    u64::try_from(h.cells[Material::Soil as usize]).expect("never negative")
}

/// **A dug bank's spoil is conserved exactly through two-cell loads to a dump** (DIG-CLOSE).
/// Four soil cells are dug with a load of two cells; each load is dumped one cell an op, the
/// rest going back to the hands. Hand-worked: the world's soil plus the colony's soil is the
/// same before and after (no cell made or lost), the four dug cells are air, all four are in
/// the dump (nothing is left in the hands or loose once the colonist is idle), and the books
/// close. A committed dump that dropped the load's second cell would leave two dump cells empty
/// and two cells short.
#[test]
fn a_dug_bank_dumped_in_two_cell_loads_conserves_every_cell() {
    let mut config = config();
    config.settlement.dig.load_cells = 2;
    let mut sim = Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    let total = soil_in_world(&sim);
    let bank = vec![[14, FLOOR, 10], [15, FLOOR, 10], [14, FLOOR, 11], [15, FLOOR, 11]];
    let dump: Vec<[u32; 3]> = (0..4).map(|k| [8 + k, FLOOR + 1, 16]).collect();
    dig::designate_dig(sim.fauna_mut(), bank.clone()).unwrap();
    dig::designate_dump(sim.fauna_mut(), dump.clone()).unwrap();
    for _ in 0..3000 {
        sim.step();
        let idle = cubarium_voxel_colony::colonist(sim.fauna(), id).is_some_and(|(_, j, c, _)| j.kind == cubarium_voxel_colony::JobKind::Idle && c.load.is_none());
        if idle && bank.iter().all(|&c| material(&sim, c) == Material::Air) {
            break;
        }
        assert_eq!(soil_in_world(&sim) + soil_held(&sim), total, "soil conserved at tick {}", sim.world().tick());
    }
    for &c in &bank {
        assert_eq!(material(&sim, c), Material::Air, "bank cell {c:?} dug");
    }
    let dumped = dump.iter().filter(|&&c| material(&sim, c) == Material::Soil).count();
    assert_eq!(dumped, 4, "every dug cell is in the dump");
    assert_eq!(soil_held(&sim), 0, "nothing left in the hands or loose");
    assert_eq!(soil_in_world(&sim), total);
    closes(&sim);
}

#[test]
fn colony_dump_overflow_waits_in_hands_for_another_dump_cell() {
    let mut config = config();
    config.settlement.dig.load_cells = 2;
    config.settlement.sleep.go_below = 0.0;
    let mut sim = Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).unwrap();
    let total = soil_in_world(&sim);
    let bank = vec![[14, FLOOR, 10], [15, FLOOR, 10]];
    let first = [10, FLOOR + 1, 16];
    dig::designate_dig(sim.fauna_mut(), bank.clone()).unwrap();
    dig::designate_dump(sim.fauna_mut(), vec![first]).unwrap();
    let dumped = (0..400).any(|_| {
        sim.step();
        material(&sim, first) == Material::Soil
    });
    assert!(dumped, "fixture: the first dump cell filled");
    for _ in 0..40 {
        sim.step();
        assert_eq!(soil_in_world(&sim) + soil_held(&sim), total, "all soil is conserved");
        assert!(cubarium_voxel_colony::state(sim.fauna()).items.0.is_empty(), "overflow stays in hands, never at the colonist's feet");
        assert_eq!(cubarium_voxel_colony::colonist(sim.fauna(), id).unwrap().2.load.as_ref().and_then(|h| h.stock.cell_count()), Some((Material::Soil, 1)));
        closes(&sim);
    }
    let second = [11, FLOOR + 1, 16];
    dig::designate_dump(sim.fauna_mut(), vec![second]).unwrap();
    assert!((0..200).any(|_| { sim.step(); material(&sim, second) == Material::Soil }), "delivery resumes at the new dump cell");
    assert!(bank.iter().all(|&c| material(&sim, c) == Material::Air));
    assert_eq!(soil_held(&sim), 0);
    assert_eq!(soil_in_world(&sim), total);
    closes(&sim);
}

/// **A dump rises bottom up** (DIG-CLOSE; the dump designation's rule, "filled bottom up"): a
/// dump of two columns two cells high, one beside the dig and one four cells beyond it, gets
/// both first-course cells before either second-course cell, though the near column's second
/// cell is the shorter walk. Stacked by distance alone, a dump's near cells rose three high
/// before its far cells had a course and walled colonists into its pockets.
#[test]
fn a_dump_fills_its_lowest_course_first() {
    let mut config = config();
    config.settlement.dig.load_cells = 2;
    let mut sim = Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    let bank = vec![[10, FLOOR, 14], [11, FLOOR, 14]];
    let near = [[10, FLOOR + 1, 18], [10, FLOOR + 2, 18]];
    let far = [[14, FLOOR + 1, 18], [14, FLOOR + 2, 18]];
    dig::designate_dig(sim.fauna_mut(), bank.clone()).unwrap();
    dig::designate_dump(sim.fauna_mut(), vec![near[0], near[1], far[0], far[1]]).unwrap();
    let filled = |sim: &Sim| [near[0], near[1], far[0], far[1]].into_iter().filter(|&c| material(sim, c) == Material::Soil).collect::<Vec<_>>();
    for _ in 0..3000 {
        sim.step();
        if filled(&sim).len() >= 2 {
            break;
        }
    }
    let got = filled(&sim);
    assert_eq!(got.len(), 2, "both dug cells dumped: {got:?}");
    assert!(got.iter().all(|c| c[1] == FLOOR + 1), "the first course before the second: {got:?}");
    assert!(alive(&sim, id));
    closes(&sim);
}
