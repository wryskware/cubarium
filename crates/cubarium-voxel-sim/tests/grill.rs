use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_colony::{self as colony, BioFood, BuildingKind, Held, Lot, LotKey, Stock, jobs::craft};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Food, ecs::colony_lane};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::{Sim, SimConfig, edit::At};

fn scene() -> (Sim, u64) {
    let mut world = World::empty(Config { width: 16, depth: 16, height: 8, voxel_m: 0.25, ..Default::default() });
    for z in 0..16 {
        for x in 0..16 {
            world.apply(Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut sim = Sim::new(
        world,
        Flora::new(FloraConfig::default()),
        Fauna::new(FaunaConfig::default()),
        SimConfig { threads: 1, overlap: false, water_every: 1 },
        None,
    );
    let id = sim.spawn_colonist(At::Face { x: 7, y: 1, z: 7 }, 0.0).unwrap();
    (sim, id)
}

#[test]
fn raw_meat_waits_until_hungry_and_yields_half_a_cooked_bite() {
    let (mut sim, id) = scene();
    let k = &mut sim.fauna_mut().config_mut().settlement.wood_meat;
    k.raw_share = 0.5;
    k.raw_fullness = 0.15;
    let food = Taken { organic: 0.01, mineral: 0.001, energy: 0.05 };
    let raw = Stock::bio(BioFood::Meat, food);
    let meal = Stock::Meal { parts: vec![Lot { food: BioFood::Meat, amount: food }], cooked: true };
    let store = colony::place_store(sim.fauna_mut(), [1.9, 0.5, 1.9], 0.25, 10.0).unwrap();
    let mut pantry = colony::state(sim.fauna()).stores.get(store).unwrap().clone();
    pantry.lots.push(Held { id: 10, stock: raw });
    let pick =
        |sim: &Sim, s: &colony::Store| colony::jobs::eat::edible_for(s, sim.fauna().view().animal(id).unwrap(), sim.fauna().config());
    sim.fauna_mut().set_arrival_stomach(id, 0.2);
    assert_eq!(pick(&sim, &pantry), None);
    let took = colony_lane(sim.fauna_mut().ecs_mut(), |lane| lane.feed_raw(id, food));
    assert_eq!(took, Taken::default());
    sim.fauna_mut().set_arrival_stomach(id, 0.1);
    assert_eq!(pick(&sim, &pantry), Some(LotKey::Bio(BioFood::Meat)));
    pantry.lots.push(Held { id: 11, stock: meal });
    assert_eq!(pick(&sim, &pantry), Some(LotKey::Meal { cooked: true }));
    let before = *sim.fauna().view().animal(id).unwrap();
    let took = colony_lane(sim.fauna_mut().ecs_mut(), |lane| lane.feed_raw(id, food));
    assert_eq!(took, food);
    let after = sim.fauna().view().animal(id).unwrap();
    assert!((after.stomach.organic() - before.stomach.organic() - food.organic * 0.5).abs() < 1e-12);
    assert!((after.bowel.organic - before.bowel.organic - food.organic * 0.5).abs() < 1e-12);
    sim.fauna_mut().set_arrival_stomach(id, 0.0);
    colony_lane(sim.fauna_mut().ecs_mut(), |lane| lane.feed(id, Food::Carrion, food));
    assert_eq!(sim.fauna().view().animal(id).unwrap().stomach.organic(), food.organic);
}

#[test]
fn counted_orders_survive_save_and_refuse_wrong_stations() {
    let (mut sim, _) = scene();
    let place = |sim: &mut Sim, kind| colony::place_building(sim.fauna_mut(), kind, [6, 1, 6], vec![], 0.0).unwrap();
    let rack = place(&mut sim, BuildingKind::HuntersRack);
    let bench = place(&mut sim, BuildingKind::Workbench);
    let grill = place(&mut sim, BuildingKind::Grill);
    assert!(craft::order(sim.fauna_mut(), rack, 1).is_err());
    assert!(craft::order(sim.fauna_mut(), grill, 0).is_err());
    craft::order(sim.fauna_mut(), bench, u32::MAX).unwrap();
    // CRAFT-SIM: an order replaces the last (the colony window's contract): nothing sums.
    craft::order(sim.fauna_mut(), bench, 1).unwrap();
    craft::order(sim.fauna_mut(), grill, 2).unwrap();
    craft::order(sim.fauna_mut(), grill, 5).unwrap();
    let s = colony::state(sim.fauna());
    let save = colony::codec::ColonySave::of(&s, vec![]);
    let round: colony::codec::ColonySave = serde_json::from_slice(&serde_json::to_vec(&save).unwrap()).unwrap();
    assert_eq!(round.buildings.get(grill).unwrap().craft.remaining, 5);
    assert_eq!(round.buildings.get(bench).unwrap().craft.remaining, 1);
}

#[test]
fn a_store_splits_whole_spears_with_their_original_materials() {
    let tool = |n| colony::stock::Spear { wood: Taken { organic: n, ..Default::default() }, stone: 1, parcels: vec![] };
    let mut tools = Stock::Spears(vec![tool(1.0), tool(2.0)]);
    assert_eq!(tools.split(0.5), None);
    let first = tools.split(1.0).unwrap();
    assert_eq!(first.cell_count(), Some((Material::Rock, 1)));
    assert_eq!(first.taken(&FloraConfig::default()).organic, 1.0);
    assert_eq!(tools.taken(&FloraConfig::default()).organic, 2.0);
    tools.merge(first).unwrap();
    assert_eq!(tools.cell_count(), Some((Material::Rock, 2)));
}

#[test]
fn the_cook_draws_from_the_cistern_and_stops_at_one_portion() {
    let (mut sim, id) = scene();
    let at = [1.875, 0.5, 1.875];
    let store = colony::place_store(sim.fauna_mut(), at, 0.25, 10.0).unwrap();
    let grill = colony::place_building(sim.fauna_mut(), BuildingKind::Grill, [7, 1, 7], vec![], 0.0).unwrap();
    let origin = [5, 1, 8];
    colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, origin, vec![], 0.0).unwrap();
    // A filled cell inside the cistern, the only free water in this world.
    for (x, z) in [(6, 9), (8, 9), (7, 8), (7, 10)] {
        sim.world_mut().apply(Command::SetMaterial { x, y: 1, z, material: Material::Bedrock });
    }
    sim.world_mut().apply(Command::SetMaterial { x: 7, y: 1, z: 9, material: Material::Air });
    sim.world_mut().apply(Command::AddWater { x: 7, y: 1, z: 9, volume_m3: 0.015 });
    // Keep this test short. The end-to-end run uses the default work times.
    let k = &mut sim.fauna_mut().config_mut().settlement;
    k.wood_meat.cook_s = 0.05;
    k.cistern.fill_s = 0.05;
    sim.fauna_mut().set_arrival_stomach(id, 1.0);
    let k = sim.fauna().config().settlement;
    for (food, qty) in [(BioFood::Wood, k.wood_meat.meal_wood), (BioFood::Meat, k.units.meal)] {
        colony::place_item(sim.fauna_mut(), Stock::bio(food, Taken { organic: 2.0 * qty, ..Default::default() }), at).unwrap();
    }
    craft::order(sim.fauna_mut(), grill, 1).unwrap();
    for _ in 0..180 {
        sim.step();
    }
    let state = colony::state(sim.fauna());
    let b = state.buildings.get(grill).unwrap();
    assert_eq!(b.craft.remaining, 0, "inputs {:?}; job {:?}", b.craft.inputs, colony::colonist(sim.fauna(), id));
    assert!((state.ledger.water_cooked_m3 - k.wood_meat.meal_water_m3).abs() < 1e-12);
    assert_eq!(state.ledger.burned_out.organic, k.wood_meat.meal_wood);
    let meal = state.stores.get(store).unwrap().lot(LotKey::Meal { cooked: true }).unwrap();
    assert!((meal.stock.qty() - k.units.meal).abs() < 1e-12);
}
