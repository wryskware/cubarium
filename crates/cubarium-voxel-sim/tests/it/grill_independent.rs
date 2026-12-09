//! Independent integration tests for the 2026-12-07/08 grill requirements.

use colony::jobs::craft;
use colony::{BioFood, Building, BuildingKind, Cell, Held, JobKind, Lot, LotKey, Refuse, Status, Stock};
use cubarium_voxel::statecodec;
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command, Config, Material, WaterBackend, World};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{ActiveWindow, Activity, BodySpec, Fauna, FaunaConfig, Founder, Placed, TICK_HZ, Temperament};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig, saved};

const V: f64 = 0.25;
const TOP: u32 = 5;
const STORE: Cell = [4, TOP, 4];
const WORKER: Cell = [5, TOP, 4];
const GRILL: Cell = [8, TOP, 3];
const CISTERN: Cell = [10, TOP, 6];
const MEAT: LotKey = LotKey::Bio(BioFood::Meat);
const WOOD: LotKey = LotKey::Bio(BioFood::Wood);
const ROCK: LotKey = LotKey::Cells(Material::Rock as u8);
const JUG_M3: f64 = 0.005; // 5 L, the jug specified by the requirement.
const LIMIT: usize = 300;
const ROUND_TRIPS: usize = 480; // 24 sim seconds for jobs with several trips.

fn config() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.wild_thirst.on = false;
    let k = &mut cfg.settlement;
    k.thirst.on = false;
    k.sleep.go_below = 0.0;
    k.trip_margin = 0.0;
    k.wood_meat.scavenge_radius_m = 0.0;
    k.wood_meat.meal_wood = 0.7;
    k.wood_meat.meal_water_m3 = JUG_M3; // Fixture recipe, one full jug per meal.
    k.wood_meat.cook_s = 0.2;
    k.wood_meat.spear_s = 0.2;
    k.cistern.fill_s = 0.2;
    k.cistern.inner_x = 2;
    k.cistern.inner_z = 2;
    k.cistern.depth = 3;
    cfg
}

fn set(world: &mut World, [x, y, z]: Cell, material: Material) {
    world.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
}

fn yard(cfg: FaunaConfig) -> Sim {
    yard_at_scale(cfg, V)
}

fn yard_at_scale(cfg: FaunaConfig, voxel_m: f64) -> Sim {
    let day = DayClock { mode: DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..DayClock::default() };
    let mut world = World::empty(Config {
        width: 24,
        height: (12.0 * V / voxel_m).ceil() as u32,
        depth: 12,
        voxel_m,
        day,
        water_backend: WaterBackend::Cpu,
        evaporation_m_per_s: 0.0,
        rain_m_per_s: 0.0,
        closed_water_budget: true,
        ..Config::default()
    });
    for z in 0..12 {
        for x in 0..24 {
            for y in 1..=TOP {
                set(&mut world, [x, y, z], Material::Rock);
            }
        }
    }
    let mut sim = Sim::new(
        world,
        Flora::new(FloraConfig::default()),
        Fauna::new(cfg),
        SimConfig { threads: 1, overlap: false, water_every: 1 },
        None,
    );
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn at([x, y, z]: Cell) -> At {
    At::Face { x, y, z }
}

fn ground([x, y, z]: Cell) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(y + 1) * V, (f64::from(z) + 0.5) * V]
}

fn worker(sim: &mut Sim, cell: Cell, fullness: f64) -> u64 {
    let id = sim
        .spawn_colonist_arriving(at(cell), std::f64::consts::FRAC_PI_2, 1.0, fullness)
        .expect("place a colonist");
    sim.fauna_mut().body_mut(id).temperament = Temperament::NEUTRAL;
    id
}

fn advance(sim: &mut Sim, limit: usize, mut done: impl FnMut(&Sim) -> bool) -> bool {
    for _ in 0..limit {
        sim.step();
        if done(sim) {
            return true;
        }
    }
    false
}

fn store(sim: &mut Sim) -> u64 {
    colony::place_store(sim.fauna_mut(), ground(STORE), V, 1e4).expect("place a store")
}

/// Use the grant API to book the fixture stock, then place that lot inside the store.
fn stock_store(sim: &mut Sim, store: u64, stock: Stock) -> u64 {
    let at = colony::state(sim.fauna()).stores.get(store).expect("the store").at;
    let id = colony::place_item(sim.fauna_mut(), stock, at).expect("grant stock");
    let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
    let item = s.items.take(id).expect("the grant");
    let lots = &mut s.stores.get_mut(store).expect("the store").lots;
    lots.push(item.stock);
    lots.sort_by_key(|h| h.stock.key());
    id
}

fn portion(organic: f64) -> Taken {
    Taken { organic, mineral: organic * 0.1, energy: organic * 10.0 }
}

fn add_food(sim: &mut Sim, store: u64, food: BioFood, n: f64) {
    stock_store(sim, store, Stock::bio(food, portion(n)));
}

fn stored(sim: &Sim, store: u64, key: LotKey) -> Option<Stock> {
    colony::state(sim.fauna()).stores.get(store)?.lot(key).map(|h| h.stock.clone())
}

fn stored_qty(sim: &Sim, store: u64, key: LotKey) -> f64 {
    stored(sim, store, key).map_or(0.0, |s| s.qty())
}

fn completed(sim: &mut Sim, kind: BuildingKind, cell: Cell) -> u64 {
    colony::place_building(sim.fauna_mut(), kind, cell, Vec::new(), 0.0).expect("place completed fixture station")
}

fn building(sim: &Sim, id: u64) -> Building {
    colony::state(sim.fauna()).buildings.get(id).expect("the station").clone()
}

fn remaining(sim: &Sim, id: u64) -> u32 {
    building(sim, id).craft.remaining
}

fn close(actual: f64, expected: f64, what: &str) {
    assert!((actual - expected).abs() < 1e-9, "{what}: got {actual:.12}, expected {expected:.12}");
}

fn same_portion(actual: Taken, expected: Taken, what: &str) {
    close(actual.organic, expected.organic, &format!("{what} organic"));
    close(actual.mineral, expected.mineral, &format!("{what} mineral"));
    close(actual.energy, expected.energy, &format!("{what} energy"));
}

fn subtract(a: Taken, b: Taken) -> Taken {
    Taken { organic: a.organic - b.organic, mineral: a.mineral - b.mineral, energy: a.energy - b.energy }
}

fn books_close(sim: &Sim) {
    let residuals = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(residuals.out_of(1e-9), None, "the books close: {residuals:?}");
    close(sim.world().view().total_residual(), 0.0, "whole-world water residual");
}

fn cooked(sim: &Sim, worker: u64) -> Taken {
    let state = colony::state(sim.fauna());
    let carry = colony::colonist(sim.fauna(), worker).expect("the worker").2;
    let mut total = Taken::default();
    for held in state.stocks().map(|(_, h)| h).chain(carry.load.as_ref()) {
        if let Stock::Meal { cooked: true, parts } = &held.stock {
            for part in parts {
                assert_eq!(part.food, BioFood::Meat, "the grill serves cooked meat");
                total.organic += part.amount.organic;
                total.mineral += part.amount.mineral;
                total.energy += part.amount.energy;
            }
        }
    }
    total
}

fn add_water(sim: &mut Sim, [x, y, z]: Cell, m3: f64) {
    close(
        sim.world_mut().apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: m3 }),
        m3,
        "the fixture water fits",
    );
}

fn pond(sim: &mut Sim, walled: bool) -> Vec<Cell> {
    let mut cells = Vec::new();
    for z in 6..8 {
        for x in 10..12 {
            let cell = [x, TOP, z];
            set(sim.world_mut(), cell, Material::Air);
            add_water(sim, cell, V.powi(3));
            cells.push(cell);
        }
    }
    if walled {
        for y in TOP + 1..=TOP + 4 {
            for z in 5..=8 {
                for x in 9..=12 {
                    if x == 9 || x == 12 || z == 5 || z == 8 {
                        set(sim.world_mut(), [x, y, z], Material::StoneWall);
                    }
                }
            }
        }
    }
    cells
}

fn cistern(sim: &mut Sim) -> u64 {
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, CISTERN, &sim.world().view());
    for &cell in &bp.dig {
        set(sim.world_mut(), cell, Material::Air);
    }
    for c in &bp.cells {
        set(sim.world_mut(), c.cell, c.material);
    }
    let id = completed(sim, BuildingKind::Cistern, CISTERN);
    let cells = colony::blueprints::cistern_inside(&sim.fauna().config().settlement, CISTERN, sim.world().config());
    for cell in cells {
        add_water(sim, cell, V.powi(3) * 0.75);
    }
    id
}

#[test]
fn colonist_builds_the_grills_stone_ring() {
    let mut cfg = config();
    cfg.settlement.edit_period_s = 0.05;
    cfg.settlement.dig.build_s = 0.1;
    cfg.settlement.dig.walls.stone.work_s_per_unit = 0.1;
    // At the app's scale with stone stock beside the grill, all sixteen trips fit in the probe.
    let v = 0.125;
    let mut sim = yard_at_scale(cfg, v);
    let [x, y, z] = [GRILL[0] + 2, TOP, GRILL[2] - 2];
    let stock_at = [(f64::from(x) + 0.5) * v, f64::from(y + 1) * v, (f64::from(z) + 0.5) * v];
    let store = colony::place_store(sim.fauna_mut(), stock_at, v, 1e4).unwrap();
    stock_store(&mut sim, store, Stock::cells(Material::Rock, 32));
    // CRAFT-SIM: its grate's scrap metal, from the ship's stock.
    stock_store(&mut sim, store, Stock::goods(colony::Goods::ScrapMetal, 3));
    worker(&mut sim, [x, y, z], 1.0);
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Grill, GRILL, &sim.world().view());
    let grill = colony::blueprints::place(sim.fauna_mut(), bp).expect("order grill construction");
    assert!(!building(&sim, grill).complete, "the grill starts as a building order");
    let built = advance(&mut sim, ROUND_TRIPS, |s| building(s, grill).complete);
    let b = building(&sim, grill);
    assert!(built, "colonists finish building the grill: {} of {} cells built ({:?})",
        b.cells.iter().filter(|c| c.built).count(), b.cells.len(),
        colony::state(sim.fauna()).designations.list);
    assert_eq!(b.cells.len(), 16);
    assert_eq!(b.parts.iter().filter_map(|p| p.stock.as_ref()).map(|h| h.stock.qty()).sum::<f64>(), 2.0, "the grate's scrap metal stays in it");
    close(stored_qty(&sim, store, LotKey::Goods(colony::Goods::ScrapMetal)), 1.0, "the grate took two pieces from the store");
    let view = sim.world().view();
    let stones: Vec<_> = building(&sim, grill)
        .cells
        .iter()
        .map(|c| c.cell)
        .filter(|&[x, y, z]| view.material_at(i64::from(x), y, z) == Material::StoneWall)
        .collect();
    let bounds = |axis: usize| {
        let mut coords = stones.iter().map(|c: &Cell| c[axis]);
        let first = coords.next().expect("the finished grill places stones in the world");
        coords.fold((first, first), |(lo, hi), n| (lo.min(n), hi.max(n)))
    };
    let ((west, east), (north, south)) = (bounds(0), bounds(2));
    let middle = [(west + east) / 2, (north + south) / 2];
    assert!(
        east - west >= 2 && south - north >= 2
            && stones.iter().all(|c| [c[0], c[2]] != middle)
            && stones.iter().any(|c| c[0] == west && c[2] == middle[1])
            && stones.iter().any(|c| c[0] == east && c[2] == middle[1])
            && stones.iter().any(|c| c[0] == middle[0] && c[2] == north)
            && stones.iter().any(|c| c[0] == middle[0] && c[2] == south),
        "the grill has a stone ring around an open centre: {stones:?}",
    );
    books_close(&sim);
}

#[test]
fn a_saved_three_by_three_grill_loads_and_cooks_its_order() {
    let mut sim = yard(config());
    let store = store(&mut sim);
    let cook = worker(&mut sim, WORKER, 1.0);
    let [x, y, z] = GRILL;
    // The old blueprint had only its 3 × 3 ring in the saved building record.
    let mut ring = Vec::new();
    for dx in 0..3 {
        for dz in 0..3 {
            if (dx, dz) == (1, 1) {
                continue;
            }
            let cell = [x + dx, y + 1, z + dz];
            set(sim.world_mut(), cell, Material::StoneWall);
            ring.push(colony::SiteCell {
                built: true, ..colony::SiteCell::new(cell, Material::StoneWall, None)
            });
        }
    }
    let grill = colony::place_building(sim.fauna_mut(), BuildingKind::Grill, GRILL, ring.clone(), 0.0).unwrap();
    add_food(&mut sim, store, BioFood::Wood, 8.0);
    add_food(&mut sim, store, BioFood::Meat, 32.0);
    pond(&mut sim, false);
    craft::order(sim.fauna_mut(), grill, 1).unwrap();

    let mut loaded = reload(&sim);
    assert_eq!(building(&loaded, grill).cells, ring);
    let marks = loaded.colony_marks();
    let standing = marks.standing.iter().find(|m| m.id == grill).unwrap();
    assert_eq!(standing.kind, colony::marks::StandingKind::Grill);
    assert!(standing.built);
    assert_eq!(standing.cells, ring.iter().map(|c| c.cell).collect::<Vec<_>>());
    assert!(advance(&mut loaded, LIMIT, |s| remaining(s, grill) == 0), "the saved meal order must finish");
    close(cooked(&loaded, cook).organic, loaded.fauna().config().settlement.units.meal, "one cooked meal");
}

fn ordered_meals(use_cistern: bool) {
    let mut sim = yard(config());
    let store = store(&mut sim);
    let id = worker(&mut sim, WORKER, 1.0);
    let grill = completed(&mut sim, BuildingKind::Grill, GRILL);
    add_food(&mut sim, store, BioFood::Wood, 8.0);
    add_food(&mut sim, store, BioFood::Meat, 32.0);
    let (tank, pool) = if use_cistern { (Some(cistern(&mut sim)), Vec::new()) } else { (None, pond(&mut sim, false)) };
    let source = |s: &Sim| {
        let view = s.world().view();
        if let Some(tank) = tank {
            let c = colony::cisterns(s.fauna(), &view).into_iter().find(|c| c.building == tank).expect("the cistern");
            assert!(c.complete, "the fixture cistern holds water");
            c.m3
        } else {
            pool.iter().map(|&[x, y, z]| view.free_at(i64::from(x), y, z) * V.powi(3)).sum()
        }
    };
    let raw = |s: &Sim| stored(s, store, MEAT).expect("spare raw meat").taken(s.flora().config());
    let water = |s: &Sim| s.world().view().total_water_m3() + colony::holdings(s.fauna(), s.flora().config()).m3;
    let (raw_before, wood_before, whole_before) = (raw(&sim), stored_qty(&sim, store, WOOD), water(&sim));
    let mut control = reload(&sim);
    advance(&mut sim, 60, |_| false);
    advance(&mut control, 60, |_| false);
    same_portion(raw(&sim), raw_before, "raw store without an order");
    close(stored_qty(&sim, store, WOOD), wood_before, "wood store without an order");
    close(cooked(&sim, id).organic, 0.0, "no autonomous meals");
    close(colony::ledger(sim.fauna()).water_cooked_m3, 0.0, "no autonomous cooking water");
    assert!(source(&sim) >= 2.0 * JUG_M3, "the source has enough for two meals");
    if use_cistern {
        // In a fork, prove the same colonist can reach this cistern using the ordinary drink job.
        let mut drinking = reload(&sim);
        let mut cfg = drinking.fauna().config().clone();
        cfg.settlement.thirst.on = true;
        let thirst = cfg.settlement.thirst.drink_days * cfg.settlement.thirst.drink_m3_per_day;
        drinking.fauna_mut().replace_config(cfg).expect("enable drinking for the reach check");
        drinking.fauna_mut().body_mut(id).thirst_m3 = thirst * 1.1;
        assert!(
            advance(&mut drinking, LIMIT, |s| colony::ledger(s.fauna()).water_drunk_m3 > 0.0),
            "fixture: the cook can reach and drink from this cistern",
        );
        assert!(source(&drinking) < source(&sim), "fixture: the drinking water came from the cistern");
    }

    craft::order(sim.fauna_mut(), grill, 2).expect("order two meals on the grill");
    let mut largest_jug: f64 = 0.0;
    let mut previous = 2;
    let mut first_portion = Taken::default();
    let finished = advance(&mut sim, ROUND_TRIPS, |s| {
        control.step();
        close(water(s), whole_before, "water in the closed world and the colony during cooking");
        let carry = colony::colonist(s.fauna(), id).expect("the cook").2;
        if let Some(Held { stock: Stock::Water { m3 }, .. }) = carry.load {
            largest_jug = largest_jug.max(m3);
        }
        let left = remaining(s, grill);
        if left < previous {
            assert_eq!(left, previous - 1, "the order advances one meal at a time");
            let served = cooked(s, id);
            assert!(served.organic > first_portion.organic, "each meal adds cooked meat");
            same_portion(subtract(raw_before, raw(s)), served, "raw meat leaving the store matches the cooked meat");
            let recipe = &s.fauna().config().settlement.wood_meat;
            let ledger = colony::ledger(s.fauna());
            close(ledger.burned_out.organic, f64::from(2 - left) * recipe.meal_wood, "wood burned at each completed meal");
            close(ledger.water_cooked_m3, f64::from(2 - left) * recipe.meal_water_m3, "water used at each completed meal");
            if left == 1 {
                first_portion = served;
            }
            previous = left;
        }
        left == 0
    });
    let left = remaining(&sim, grill);
    let drawn = colony::ledger(sim.fauna()).water_from_world_m3;
    assert!(finished, "the ordered meals finish using reachable water (cistern: {use_cistern}, meals left: {left}, water drawn: {drawn} m³)");
    close(largest_jug, JUG_M3, "the cook carries a full 5 L jug");
    let k = &sim.fauna().config().settlement.wood_meat;
    close(wood_before - stored_qty(&sim, store, WOOD), 2.0 * k.meal_wood, "wood taken from the store");
    close(colony::ledger(sim.fauna()).burned_out.organic, 2.0 * k.meal_wood, "wood burned as fuel");
    close(source(&control) - source(&sim), 2.0 * k.meal_water_m3, "water taken from its source");
    close(colony::ledger(sim.fauna()).water_cooked_m3, 2.0 * k.meal_water_m3, "water used for cooking");
    close(water(&sim), whole_before, "water in the closed world and the colony");
    books_close(&sim);

    let served = cooked(&sim, id);
    advance(&mut sim, 60, |_| false);
    same_portion(cooked(&sim, id), served, "the grill stops after the requested meals");
}

#[test]
fn ordered_meals_conserve_stock_and_pond_water() {
    ordered_meals(false);
}

#[test]
fn ordered_meals_conserve_stock_and_cistern_water() {
    ordered_meals(true);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shortage {
    Meat,
    Wood,
    ReachableWater,
}

fn shortage(missing: Shortage) {
    let mut sim = yard(config());
    let store = store(&mut sim);
    let id = worker(&mut sim, WORKER, 1.0);
    let grill = completed(&mut sim, BuildingKind::Grill, GRILL);
    if missing != Shortage::Wood {
        add_food(&mut sim, store, BioFood::Wood, 8.0);
    }
    if missing != Shortage::Meat {
        add_food(&mut sim, store, BioFood::Meat, 32.0);
    }
    pond(&mut sim, missing == Shortage::ReachableWater);
    let before = colony::holdings(sim.fauna(), sim.flora().config()).taken;
    let water_before = sim.world().view().total_water_m3();
    craft::order(sim.fauna_mut(), grill, 1).expect("place the meal order");
    advance(&mut sim, 100, |_| false);
    let stone = colony::place_item(sim.fauna_mut(), Stock::cells(Material::Rock, 1), ground([6, TOP, 4])).expect("loose stone to haul");
    assert!(
        advance(&mut sim, 160, |s| stored_qty(s, store, ROCK) == 1.0),
        "a blocked grill leaves the only colonist free to haul stone {stone} ({missing:?})",
    );
    assert_eq!(remaining(&sim, grill), 1, "the blocked order stays open ({missing:?})");
    close(cooked(&sim, id).organic, 0.0, "an incomplete recipe makes no meal");
    same_portion(colony::holdings(sim.fauna(), sim.flora().config()).taken, before, "blocked cooking consumes no meat or wood");
    let ledger = colony::ledger(sim.fauna());
    close(ledger.burned_out.organic, 0.0, "blocked cooking burns no wood");
    close(ledger.water_cooked_m3, 0.0, "blocked cooking uses no water");
    close(sim.world().view().total_water_m3() + colony::holdings(sim.fauna(), sim.flora().config()).m3, water_before, "blocked cooking loses no water");
    books_close(&sim);
}

#[test]
fn missing_meat_leaves_the_order_open_and_worker_free() {
    shortage(Shortage::Meat);
}

#[test]
fn missing_wood_leaves_the_order_open_and_worker_free() {
    shortage(Shortage::Wood);
}

#[test]
fn unreachable_pond_leaves_the_order_open_and_worker_free() {
    shortage(Shortage::ReachableWater);
}

fn feeding_scene(fullness: f64, threshold: f64, cooked: bool) -> (Sim, u64, u64) {
    let mut cfg = config();
    cfg.settlement.wood_meat.raw_fullness = threshold;
    cfg.settlement.wood_meat.raw_share = 0.5;
    let mut sim = yard(cfg);
    let store = store(&mut sim);
    let colonist = worker(&mut sim, STORE, fullness);
    let amount = portion(0.1);
    let stock = if cooked {
        Stock::Meal { parts: vec![Lot { food: BioFood::Meat, amount }], cooked: true }
    } else {
        Stock::bio(BioFood::Meat, amount)
    };
    stock_store(&mut sim, store, stock);
    (sim, colonist, store)
}

#[test]
fn raw_meat_is_left_alone_above_the_fullness_threshold() {
    let starting_fullness = 0.15;
    let (mut sim, id, store) = feeding_scene(starting_fullness, 0.05, false);
    let (mut cooked, _, _) = feeding_scene(starting_fullness, 0.05, true);
    let full = sim.fauna().view().animal(id).expect("the diner").stomach.organic() / starting_fullness;
    let threshold = sim.fauna().config().settlement.wood_meat.raw_fullness;
    for _ in 0..60 {
        sim.step();
        cooked.step();
        let fullness = sim.fauna().view().animal(id).expect("the diner").stomach.organic() / full;
        assert!(fullness > threshold, "the diner remains above the raw meat threshold");
        close(stored_qty(&sim, store, MEAT), 0.1, "a diner above the threshold leaves the raw meat in the store");
        close(colony::ledger(sim.fauna()).eaten_out.organic, 0.0, "no raw meat was eaten above the threshold");
    }
    assert!(colony::ledger(cooked.fauna()).eaten_out.organic > 0.0, "a diner this hungry would eat the same meat cooked");
}

fn food_energy(sim: &Sim, id: u64) -> f64 {
    let view = sim.fauna().view();
    let a = view.animal(id).expect("the diner is alive");
    a.stomach.total().energy + a.energy + a.fuel_energy
}

#[test]
fn a_hungry_colonist_gets_less_nourishment_from_raw_meat_and_stays_well() {
    // An empty stomach sits exactly on this fixture's cutoff until the first serving.
    let (mut raw, r, _) = feeding_scene(0.0, 0.0, false);
    let (mut cooked, c, _) = feeding_scene(0.0, 0.0, true);
    let starting = food_energy(&raw, r);
    close(food_energy(&cooked, c), starting, "the diners start with the same energy");
    assert!(
        advance(&mut raw, 100, |s| {
            cooked.step();
            colony::ledger(s.fauna()).eaten_out.organic > 0.0
                && colony::ledger(cooked.fauna()).eaten_out.organic > 0.0
        }),
        "a colonist at the raw-meat threshold eats each serving of meat",
    );
    let raw_energy = food_energy(&raw, r);
    let cooked_energy = food_energy(&cooked, c);
    assert!(cooked_energy > raw_energy, "the same portion cooked gives more nourishment: cooked={cooked_energy}, raw={raw_energy}");
    for _ in 0..90 {
        raw.step();
        cooked.step();
        let view = raw.fauna().view();
        let a = view.animal(r).expect("the raw-meat eater stays alive");
        close(a.wound, 0.0, "raw meat does not harm the diner");
    }
    books_close(&raw);
    books_close(&cooked);
}

fn sleeping_prey(cfg: &mut FaunaConfig, founder: Founder) {
    let f = &mut cfg.founders[founder.index()];
    f.active = Activity::Nocturnal;
    f.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
    f.opportunist = false;
    f.agility = 0.0;
    f.armour = 0.0;
    f.hunker.enabled = false;
    f.kick = None;
    f.counter = None;
}

fn prey(sim: &mut Sim, founder: Founder, cell: Cell) -> u64 {
    match sim.edit(|e| e.place_animal(founder, at(cell), BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        result => panic!("place {founder:?} as quarry: {result:?}"),
    }
}

fn hunt(sim: &mut Sim, quarry: u64) -> u64 {
    let dots = sim.fauna().config().settlement.orders.normal;
    colony::offer(sim.fauna_mut(), colony::DesignationKind::Hunt { animal: quarry }, Some(dots), true).expect("order a hunt")
}

fn killed(sim: &Sim, id: u64) -> bool {
    let view = sim.fauna().view();
    view.animal(id).is_none() && view.remains.iter().any(|r| r.id == id)
}

#[test]
fn a_workbench_spear_moves_from_store_to_hunter_and_changes_the_large_hunt() {
    const LARGE: Founder = Founder::Chorister;
    let mut cfg = config();
    cfg.settlement.orders.danger_allow = 0.4;
    cfg.settlement.orders.danger_radius_m = 0.0;
    // Speed up the comparison while retaining the live power of each weapon.
    let strike = &mut cfg.settlement.wood_meat.strike;
    strike.windup_s = 0.05;
    strike.lunge_s = 0.05;
    strike.recovery_s = 0.05;
    strike.cost_s = 0.0;
    // The resting quarry's potential counterattack makes a prolonged fight dangerous.
    sleeping_prey(&mut cfg, LARGE);
    let blow = cfg.founders[LARGE.index()].hunter.as_mut().expect("large prey is a predator");
    blow.prey[Founder::Colonist.index()] = true;
    blow.strike_power = 1.0;
    blow.windup_s = 2.0;
    blow.lunge_s = 0.1;
    blow.recovery_s = 2.0;
    let mut sim = yard(cfg);
    let store = store(&mut sim);
    let id = worker(&mut sim, WORKER, 1.0);
    let quarry = prey(&mut sim, LARGE, [8, TOP, 4]);
    let bench = completed(&mut sim, BuildingKind::Workbench, [7, TOP, 3]);
    add_food(&mut sim, store, BioFood::Wood, 8.0);
    stock_store(&mut sim, store, Stock::cells(Material::Rock, 8));
    let order = hunt(&mut sim, quarry);
    assert!(
        advance(&mut sim, 30, |s| {
            colony::state(s.fauna()).designations.get(order).is_some_and(|d| {
                d.status == Status::Open && d.refusals.iter().any(|r| r.by == id && r.why == Refuse::Danger)
            })
        }),
        "the bare-handed hunter refuses the large quarry on the odds",
    );
    assert!(sim.fauna().view().animal(quarry).is_some(), "the refused prey is alive");
    advance(&mut sim, 150, |_| false);
    assert!(stored(&sim, store, LotKey::Spear).is_none(), "an unordered workbench has made no spear");
    close(stored_qty(&sim, store, WOOD), 8.0, "an unordered workbench leaves its wood in the store");
    close(stored_qty(&sim, store, ROCK), 8.0, "an unordered workbench leaves its rock in the store");

    craft::order(sim.fauna_mut(), bench, 1).expect("order a spear at the workbench");
    assert!(advance(&mut sim, LIMIT, |s| stored_qty(s, store, LotKey::Spear) == 1.0), "the ordered workbench makes a spear and delivers it to the store");
    assert_eq!(remaining(&sim, bench), 0, "the single spear order is fulfilled");
    let k = &sim.fauna().config().settlement.wood_meat;
    close(8.0 - stored_qty(&sim, store, WOOD), k.spear_wood, "shaft wood leaves the store");
    close(8.0 - stored_qty(&sim, store, ROCK), f64::from(k.spear_stone), "head stone leaves the store");

    let mut carried = false;
    let mut hunted_with_spear = false;
    let dead = advance(&mut sim, LIMIT, |s| {
        let (_, job, carry, _) = colony::colonist(s.fauna(), id).expect("the hunter");
        if let Some(Held { stock: Stock::Spears(spears), .. }) = carry.spear {
            assert_eq!(spears.len(), 1, "one finished spear is held");
            close(stored_qty(s, store, LotKey::Spear), 0.0, "the held spear has left the store");
            carried = true;
            hunted_with_spear |= job.kind == JobKind::Hunt;
        }
        killed(s, quarry)
    });
    assert!(carried, "the hunter takes the finished spear from the store and holds it");
    assert!(hunted_with_spear, "the armed hunter accepts the same hunt");
    assert!(dead, "the armed colonist kills the large quarry");
    books_close(&sim);
}

#[test]
fn bare_hands_can_kill_the_smallest_huntable_lineage() {
    let mut cfg = config();
    // Adult land prey must meet the colony's minimum body share. This hunt uses the
    // smallest eligible lineage without a counter or a kick.
    let minimum = cfg.settlement.landing.ready.prey_min_body_share * cfg.founder(Founder::Colonist).core.body_max;
    let smallest = Founder::ALL
        .iter()
        .copied()
        .filter(|&f| {
            let phys = cfg.founder(f);
            f != Founder::Colonist && phys.flight.is_none() && phys.core.body_max >= minimum
                && phys.counter.is_none() && phys.kick.is_none()
        })
        .min_by(|&a, &b| cfg.founder(a).core.body_max.total_cmp(&cfg.founder(b).core.body_max))
        .expect("the roster has small huntable prey");
    sleeping_prey(&mut cfg, smallest);
    cfg.founders[smallest.index()].hunter = None;
    let mut sim = yard(cfg);
    store(&mut sim);
    let id = worker(&mut sim, WORKER, 1.0);
    let quarry = prey(&mut sim, smallest, [6, TOP, 4]);
    let order = hunt(&mut sim, quarry);
    // Give the unmodified strike a complete hunt, stopping at a refusal, kill or give-up.
    let hunt_ticks = (sim.fauna().config().settlement.wood_meat.hunt_give_up_s * f64::from(TICK_HZ)).ceil() as usize;
    let mut chased = false;
    let mut peak_wound: f64 = 0.0;
    advance(&mut sim, hunt_ticks + 1, |s| {
        let (_, job, carry, _) = colony::colonist(s.fauna(), id).expect("the hunter");
        assert!(carry.spear.is_none(), "the hunter has bare hands");
        chased |= job.kind == JobKind::Hunt;
        if let Some(a) = s.fauna().view().animal(quarry) {
            peak_wound = peak_wound.max(a.wound);
        }
        let state = colony::state(s.fauna());
        let declined = state.designations.get(order).is_some_and(|d| {
            d.status == Status::Open && (chased || !d.refusals.is_empty())
        });
        killed(s, quarry) || declined
    });
    let state = colony::state(sim.fauna());
    let outcome = state.designations.get(order).map(|d| (d.status, d.blocked, &d.refusals));
    assert!(chased, "a bare-handed colonist accepts the hunt for {smallest:?}: order {outcome:?}");
    assert!(killed(&sim, quarry), "a bare-handed colonist kills {smallest:?}, the smallest huntable lineage without a counter or kick (peak wound {peak_wound:.3})");
}

fn reload(sim: &Sim) -> Sim {
    reload_with_fauna_save(sim, &sim.fauna().save())
}

fn reload_with_fauna_save(sim: &Sim, fauna_save: &[u8]) -> Sim {
    let (world, flora, fauna) = saved::decode(
        &sim.world().save(),
        &cubarium_voxel_flora::snapshot::encode(sim.flora()),
        fauna_save,
        &[],
    ).expect("load the saved simulation");
    let mut sim = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

#[test]
fn saves_with_retired_bare_hand_power_follow_the_current_default() {
    let mut cfg = config();
    let current = FaunaConfig::default().settlement.wood_meat.strike.power;
    let retired = 0.5;
    assert_ne!(retired, current, "fixture: the retired strike power differs from the current default");
    cfg.settlement.wood_meat.strike.power = retired;
    let mut sim = yard(cfg);
    let id = worker(&mut sim, WORKER, 1.0);
    assert_eq!(sim.fauna().config().settlement.wood_meat.strike.power, retired);
    // A save from before the change did not mark its default power as an explicit override.
    let fauna_save = sim.fauna().save();
    let (mut envelope, extensions): (ciborium::Value, _) =
        statecodec::decode_prefix(&fauna_save).expect("decode the fauna save envelope");
    let ciborium::Value::Map(fields) = &mut envelope else { panic!("the fauna save is a map") };
    fields.retain(|(key, _)| key.as_text() != Some("explicit_retired"));
    let mut legacy_save = statecodec::encode(&envelope);
    legacy_save.extend_from_slice(extensions);
    let loaded = reload_with_fauna_save(&sim, &legacy_save);
    assert!(colony::colonist(loaded.fauna(), id).is_some(), "the saved colonist loads");
    assert_eq!(loaded.fauna().config().settlement.wood_meat.strike.power, current, "a save with the retired bare-hand power loads at the current default");
}
