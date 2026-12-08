//! GRILL-MODEL-TESTS (independent): the grill fits the picked Fieldstone model, 5 x 5 world
//! cells. Expectations come from the requirements: a one-course ring of the 16 border cells
//! around an open 3 x 3 hearth, costing 16 stone cells; the cook stands outside the ring at its
//! front (low z); the colony reports a built grill as its own standing kind with its ring cells;
//! an older 3 x 3 grill (8 cells) loads unchanged and still cooks; a world opened from a save
//! shows its marks before the first step. Small worlds, explicit knobs, bounded steps.

use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_colony::{
    self as colony, BioFood, BuildingKind, Cell, JobKind, LotKey, Phase, SiteCell, Stock, Target, blueprints,
    jobs::craft,
    marks::{StandingKind, StandingMark},
};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};
use cubarium_voxel_sim::{Sim, SimConfig, edit::At, saved};
use std::collections::BTreeSet;

/// The floor's top solid layer: buildings stand on faces at this y, their cells one above.
const FLOOR: u32 = 1;

/// The 16 border cells of a 5 x 5 footprint whose low-x, low-z corner is (x0, z0), at height y.
fn ring5(x0: u32, y: u32, z0: u32) -> BTreeSet<Cell> {
    let mut out = BTreeSet::new();
    for x in x0..x0 + 5 {
        for z in z0..z0 + 5 {
            if x == x0 || x == x0 + 4 || z == z0 || z == z0 + 4 {
                out.insert([x, y, z]);
            }
        }
    }
    assert_eq!(out.len(), 16);
    out
}

/// The pre-change grill: the 8 border cells of a 3 x 3 footprint, listed by hand.
fn old_ring3(x0: u32, y: u32, z0: u32) -> Vec<Cell> {
    vec![
        [x0, y, z0],
        [x0, y, z0 + 1],
        [x0, y, z0 + 2],
        [x0 + 1, y, z0],
        [x0 + 1, y, z0 + 2],
        [x0 + 2, y, z0],
        [x0 + 2, y, z0 + 1],
        [x0 + 2, y, z0 + 2],
    ]
}

fn floored(width: u32, depth: u32, voxel_m: f64) -> World {
    let mut world = World::empty(Config { width, depth, height: 8, voxel_m, ..Default::default() });
    for z in 0..depth {
        for x in 0..width {
            world.apply(Command::SetMaterial { x: x.into(), y: FLOOR, z, material: Material::Soil });
        }
    }
    world
}

const SIM: SimConfig = SimConfig { threads: 1, overlap: false, water_every: 1 };

// --- Requirement 1: the blueprint --------------------------------------------------------

#[test]
fn a_planned_grill_is_a_sixteen_stone_ring_around_an_open_three_by_three_hearth() {
    // The app's 0.125 m voxel: the model is 0.625 m = 5 cells across.
    let world = floored(16, 16, 0.125);
    let mut config = FaunaConfig::default();
    // An explicit stone rate (not the tuned default): 1.25 cells of rock per stone-wall cell.
    config.settlement.dig.walls.stone.per_m3 = 1.25;
    let origin = [4, FLOOR, 5];
    let bp = blueprints::plan(&config, BuildingKind::Grill, origin, &world.view());

    let planned: BTreeSet<Cell> = bp.cells.iter().map(|c| c.cell).collect();
    assert_eq!(planned.len(), bp.cells.len(), "a cell listed twice");
    assert_eq!(planned, ring5(4, FLOOR + 1, 5), "the grill's cells are not the 5 x 5 ring's 16 border cells");
    for x in 5..8 {
        for z in 6..9 {
            assert!(!planned.contains(&[x, FLOOR + 1, z]), "hearth cell {:?} is built over", [x, FLOOR + 1, z]);
        }
    }
    assert!(bp.dig.is_empty(), "the hearth is dug: {:?}", bp.dig);
    assert!(bp.cells.iter().all(|c| c.material == Material::StoneWall && !c.built), "{:?}", bp.cells);

    // 16 stone cells at 1.25 each: 20 cells of rock in all, every one paid in rock.
    let mut total = 0.0;
    for c in &bp.cells {
        let (key, qty) = c.need.expect("every ring cell costs stone");
        assert_eq!(key, LotKey::Cells(Material::Rock as u8));
        total += qty;
    }
    assert_eq!(total, 20.0, "16 cells at 1.25 rock each");
}

// --- Requirement 2: where the cook stands --------------------------------------------------

#[test]
fn the_grill_is_worked_from_outside_its_front_edge() {
    let v = 0.125;
    let world = floored(16, 16, v);
    let origin = [4, FLOOR, 5];
    let bp = blueprints::plan(&FaunaConfig::default(), BuildingKind::Grill, origin, &world.view());
    let [x, y, z] = bp.at;
    let cell = [(x / v).floor() as i64, (y / v).floor() as i64, (z / v).floor() as i64];
    // The row just in front of the ring (z = 4), within the ring's span (x 4..=8), on the floor.
    assert_eq!(cell[2], 4, "the cook stands at z cell {} (the ring spans z 5..=9; front is 4)", cell[2]);
    assert!((4..=8).contains(&cell[0]), "the cook stands at x cell {}, not beside the ring (x 4..=8)", cell[0]);
    assert_eq!(cell[1], i64::from(FLOOR + 1), "the stand is not on the floor");
}

/// A colony world at 0.25 m: one colonist, a store and a cistern with one water cell (the only
/// free water) a few cells from the grill, and a built grill of `cells` (stone in the world too).
fn cooking_world(grill_origin: Cell, cells: &[Cell]) -> (Sim, u64, u64, u64) {
    let mut world = floored(16, 16, 0.25);
    for &[x, y, z] in cells {
        world.apply(Command::SetMaterial { x: x.into(), y, z, material: Material::StoneWall });
    }
    let mut config = FaunaConfig::default();
    // The cook must stand where the station says, not merely near it.
    config.settlement.reach_m = 0.1;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SIM, None);
    let id = sim.spawn_colonist(At::Face { x: 5, y: FLOOR, z: 3 }, 0.0).unwrap();
    // The store's floor cell is (6, 4).
    let store = colony::place_store(sim.fauna_mut(), [1.625, 0.5, 1.125], 0.25, 10.0).unwrap();
    // A cistern whose one filled cell is (3, 10), walled in by bedrock.
    let cistern = [1, FLOOR, 9];
    colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, cistern, vec![], 0.0).unwrap();
    for (x, z) in [(2, 10), (4, 10), (3, 9), (3, 11)] {
        sim.world_mut().apply(Command::SetMaterial { x, y: FLOOR, z, material: Material::Bedrock });
    }
    sim.world_mut().apply(Command::SetMaterial { x: 3, y: FLOOR, z: 10, material: Material::Air });
    sim.world_mut().apply(Command::AddWater { x: 3, y: FLOOR, z: 10, volume_m3: 0.015 });
    let site_cells = cells
        .iter()
        .map(|&c| SiteCell { built: true, ..SiteCell::new(c, Material::StoneWall, None) })
        .collect();
    let grill = colony::place_building(sim.fauna_mut(), BuildingKind::Grill, grill_origin, site_cells, 0.0).unwrap();
    (sim, id, store, grill)
}

/// Explicit short work times and a small water measure, so a meal takes a few seconds.
fn quick_cooking(sim: &mut Sim) {
    let k = &mut sim.fauna_mut().config_mut().settlement;
    k.wood_meat.cook_s = 0.05;
    k.wood_meat.meal_water_m3 = 0.003;
    k.cistern.fill_s = 0.05;
}

/// Order `n` meals at `grill`, lay out a little more raw meat and wood than they need at the
/// store, and run until `n` cooked meals are in the store (bounded). Every cell the cook stood
/// on while cooking.
fn cook(sim: &mut Sim, id: u64, store: u64, grill: u64, n: u32) -> Vec<Site> {
    sim.fauna_mut().set_arrival_stomach(id, 1.0);
    let k = sim.fauna().config().settlement;
    let at = colony::state(sim.fauna()).stores.get(store).unwrap().at;
    for (food, qty) in [(BioFood::Wood, k.wood_meat.meal_wood), (BioFood::Meat, k.units.meal)] {
        let amount = Taken { organic: f64::from(n + 1) * qty, ..Default::default() };
        colony::place_item(sim.fauna_mut(), Stock::bio(food, amount), at).unwrap();
    }
    craft::order(sim.fauna_mut(), grill, n).unwrap();
    let want = f64::from(n) * k.units.meal;
    let mut stood = Vec::new();
    for _ in 0..1200 {
        sim.step();
        let (_, job, ..) = colony::colonist(sim.fauna(), id).unwrap();
        if job.kind == JobKind::Craft
            && job.craft == Some(craft::Task::Work)
            && job.target == Some(Target::Workshop(grill))
            && matches!(job.phase, Phase::Work | Phase::Await)
        {
            stood.push(sim.fauna().view().animal(id).unwrap().site);
        }
        let state = colony::state(sim.fauna());
        let meals = state.stores.get(store).unwrap().lot(LotKey::Meal { cooked: true }).map_or(0.0, |h| h.stock.qty());
        if state.buildings.get(grill).unwrap().craft.remaining == 0 && meals >= want - 1e-12 {
            break;
        }
    }
    let state = colony::state(sim.fauna());
    let b = state.buildings.get(grill).unwrap();
    assert_eq!(
        b.craft.remaining,
        0,
        "inputs {:?}; job {:?}; cisterns {:?}; at {:?}",
        b.craft.inputs,
        colony::colonist(sim.fauna(), id),
        colony::cisterns(sim.fauna(), &sim.world().view()),
        sim.fauna().view().animal(id).unwrap().site
    );
    let meal = state.stores.get(store).unwrap().lot(LotKey::Meal { cooked: true }).expect("cooked meals in the store");
    assert!((meal.stock.qty() - want).abs() < 1e-12, "{} cooked, wanted {n} meals ({want})", meal.stock.qty());
    // Each meal burned its wood and boiled off its water.
    assert!((state.ledger.water_cooked_m3 - f64::from(n) * k.wood_meat.meal_water_m3).abs() < 1e-12);
    assert!((state.ledger.burned_out.organic - f64::from(n) * k.wood_meat.meal_wood).abs() < 1e-9);
    stood
}

fn assert_in_front(stood: &[Site], x0: u32, z0: u32, width: u32) {
    assert!(!stood.is_empty(), "the cook never worked the grill");
    for s in stood {
        assert!(s.z < z0, "the cook stood at {s:?}, not in front of the ring (z < {z0})");
        assert!(s.z + 1 >= z0, "the cook stood at {s:?}, not beside the ring's front (z = {})", z0 - 1);
        assert!(s.x + 1 >= x0 && s.x <= x0 + width, "the cook stood at {s:?}, off the ring's front (x {x0}..{})", x0 + width - 1);
    }
}

#[test]
fn an_order_of_two_at_a_built_five_by_five_grill_cooks_two_meals_from_its_front() {
    let origin = [8, FLOOR, 8];
    let ring: Vec<Cell> = ring5(8, FLOOR + 1, 8).into_iter().collect();
    let (mut sim, id, store, grill) = cooking_world(origin, &ring);
    quick_cooking(&mut sim);
    let stood = cook(&mut sim, id, store, grill, 2);
    assert_in_front(&stood, 8, 8, 5);
    // The hearth stays open: nothing was built inside the ring.
    for x in 9..12 {
        for z in 9..12 {
            assert!(!sim.world().view().material_at(x, FLOOR + 1, z).is_solid(), "hearth ({x}, {z}) filled");
        }
    }
}

// --- Requirements 3 and 5: marks, before the first step of a world opened from a save ------

fn reopen(sim: &Sim) -> Sim {
    let (world, flora, fauna) = saved::decode(
        &sim.world().save(),
        &cubarium_voxel_flora::snapshot::encode(sim.flora()),
        &sim.fauna().save(),
        &[],
    )
    .unwrap();
    Sim::new(world, flora, fauna, SIM, None)
}

#[test]
fn a_world_opened_from_a_save_reports_its_built_grill_as_a_grill_over_its_ring_before_any_step() {
    let origin = [8, FLOOR, 8];
    let ring: Vec<Cell> = ring5(8, FLOOR + 1, 8).into_iter().collect();
    let (sim, _, _, grill) = cooking_world(origin, &ring);
    let loaded = reopen(&sim);
    // No step: a world opened paused draws from these marks.
    let marks = loaded.colony_marks();
    let mark = marks.standing.iter().find(|m| m.id == grill).expect("the built grill has no standing mark");
    let mut cells = mark.cells.clone();
    cells.sort();
    assert_eq!(
        StandingMark { cells, ..mark.clone() },
        StandingMark { id: grill, kind: StandingKind::Grill, origin, built: true, cells: ring.clone() },
        "the grill must stand as a grill, built, over exactly its 16 ring cells"
    );
    assert!(marks.grills.iter().any(|g| g.id == grill && g.complete), "{:?}", marks.grills);
}

// --- Requirement 4: a save from before the 5 x 5 grill --------------------------------------

#[test]
fn an_old_three_by_three_grill_loads_with_its_eight_cells_and_still_cooks() {
    let origin = [8, FLOOR, 8];
    let old = old_ring3(8, FLOOR + 1, 8);
    let (before, _, _, grill) = cooking_world(origin, &old);
    let mut sim = reopen(&before);
    let cells_of = |sim: &Sim| -> Vec<(Cell, bool)> {
        colony::state(sim.fauna()).buildings.get(grill).unwrap().cells.iter().map(|c| (c.cell, c.built)).collect()
    };
    let mut want: Vec<(Cell, bool)> = old.iter().map(|&c| (c, true)).collect();
    want.sort();
    assert_eq!(cells_of(&sim), want, "the old grill's cells changed on load");
    assert!(colony::state(sim.fauna()).buildings.get(grill).unwrap().complete);

    quick_cooking(&mut sim);
    let id = colony::colonists(sim.fauna())[0].0;
    let store = colony::state(sim.fauna()).stores.0[0].id;
    let stood = cook(&mut sim, id, store, grill, 1);
    assert_in_front(&stood, 8, 8, 3);
    assert_eq!(cells_of(&sim), want, "cooking re-planned the old grill");
}
