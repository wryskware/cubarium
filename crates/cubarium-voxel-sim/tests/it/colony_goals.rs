//! GOAL-LINE: the demo's five staged goals, through the sim's public API (Wrysk, 2026-12-07/08,
//! `design/demo-loop-checklist-2026-12-07.md` rows 3 and 22). Every expectation comes from the
//! requirement, with the knobs each case sets here (never the shipped defaults):
//! - in order: a store and a cistern built; a grill built; spears, `spears_per_colonist` per
//!   colonist at landing, rounded up; the stores' food and the cisterns' water for the landing
//!   party over `dry_share` of the first dry season's days (food: the colonist's upkeep a world
//!   day at its meat yield, fruit at its fruit yield; water: `drink_m3_per_day` each); the first
//!   dry season ended with a colonist standing;
//! - each shows once the one before is done; one already met when it comes up is done at once;
//! - the dry season coming first leaves goals 1 to 4 as they are, and goal 5 then ticks as soon
//!   as it comes up; a season that ends with no colonist leaves goal 5 open;
//! - the first dry season is the one running or next when the colonists land;
//! - the goals are saved with the colony, and a save without them loads at goal 1 and is
//!   checked again at once.
//!
//! The clock: a 2 s world day (40 ticks), the first dry season from day 2 for 1 day (ticks 80 to
//! 120), every 3 days. Static mode: no water moves, so poured water stays where it is put.

use cubarium_voxel::weather::{Climate, DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, BioFood, BuildingKind, ColonyState, Held, Lot, Stock, Store};
use cubarium_voxel_colony::goals::{Goal, Goals};
use cubarium_voxel_colony::stock::Spear;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Food, Founder};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig, saved};

const V: f64 = 0.25;
const W: u32 = 40;
const DEPTH: u32 = 16;
const TOP: u32 = 5;
const H: u32 = 12;
const Z: u32 = 8;
/// The world day, seconds: 40 ticks at 20 Hz.
const DAY_S: f64 = 2.0;
/// The first dry season, world days from founding, and its length.
const PHASE_DAYS: f64 = 2.0;
const LEN_DAYS: f64 = 1.0;
const TICKS_PER_DAY: u64 = 40;
/// Knobs the cases set (not the shipped 1.0 and 0.5).
const SPEARS_PER: f64 = 0.6;
const SHARE: f64 = 0.25;
const DRINK: f64 = 0.004;
const MAINT: f64 = 2e-4;
const MEAT_YIELD: f64 = 0.5;
const FRUIT_YIELD: f64 = 0.8;

fn climate(len_step_days: f64) -> Climate {
    let mut c = Climate::default();
    c.dry_season = true;
    c.dry_season_phase_days = PHASE_DAYS;
    c.dry_season_every_days = 3.0;
    c.dry_season_len_days = LEN_DAYS;
    c.dry_season_len_step_days = len_step_days;
    c.dry_season_len_max_days = 10.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let k = &mut c.settlement;
    k.goals.spears_per_colonist = SPEARS_PER;
    k.goals.dry_share = SHARE;
    k.thirst.on = false;
    k.thirst.drink_m3_per_day = DRINK;
    k.sleep.go_below = 0.0;
    k.latrine.max_hold_days = 1e9;
    k.latrine.urgent_after_s = 1e9;
    k.landing.provisions_days = 0.0;
    k.cistern.inner_x = 2;
    k.cistern.inner_z = 2;
    k.cistern.depth = 3;
    let p = &mut c.founders[Founder::Colonist.index()];
    p.core.maintenance_per_s = MAINT;
    p.yield_by_food[Food::Carrion.index()] = MEAT_YIELD;
    p.yield_by_food[Food::Fruit.index()] = FRUIT_YIELD;
    p.bowel.threshold_body = 1e6;
    c
}

fn world(len_step_days: f64) -> World {
    let day = DayClock { mode: DayMode::Off, length_min: DAY_S / 60.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: DEPTH, voxel_m: V, day, climate: climate(len_step_days), ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn sim_of(world: World, fauna: Fauna) -> Sim {
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn sim(len_step_days: f64) -> Sim {
    sim_of(world(len_step_days), Fauna::new(config()))
}

fn land(sim: &mut Sim, n: u32) -> Vec<u64> {
    (0..n).map(|k| sim.spawn_colonist_arriving(At::Face { x: 20 + 2 * k, y: TOP, z: Z }, 0.0, 1.0, 1.0).expect("a colonist")).collect()
}

fn goals(sim: &Sim) -> Goals {
    colony::state(sim.fauna()).goals
}

fn steps(sim: &mut Sim, n: u64) {
    for _ in 0..n {
        sim.step();
    }
}

/// The tick `days` world days in.
fn day_tick(days: f64) -> u64 {
    (days * TICKS_PER_DAY as f64).round() as u64
}

/// Step until the world's tick reaches `tick`.
fn until(sim: &mut Sim, tick: u64) {
    while sim.world().tick() < tick {
        sim.step();
    }
}

fn building(sim: &mut Sim, kind: BuildingKind, x: u32) -> u64 {
    colony::place_building(sim.fauna_mut(), kind, [x, TOP, Z - 1], Vec::new(), 100.0).expect("a building")
}

fn store(sim: &mut Sim) -> u64 {
    colony::place_store(sim.fauna_mut(), [2.0, f64::from(TOP + 1) * V, 1.0], V, 1e6).expect("a store")
}

/// A built cistern on the floor face at column `x`: its pit dug and its walls in the world.
fn cistern(sim: &mut Sim, x: u32) -> u64 {
    let origin = [x, TOP, Z - 1];
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, origin, &sim.world().view());
    for c in &bp.dig {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Air });
    }
    for c in &bp.cells {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c.cell[0]), y: c.cell[1], z: c.cell[2], material: c.material });
    }
    colony::place_building(sim.fauna_mut(), BuildingKind::Cistern, origin, Vec::new(), 0.0).expect("a cistern")
}

/// Pour `m3` into the cistern at column `x`, lowest cells first.
fn pour(sim: &mut Sim, x: u32, mut m3: f64) {
    let inside = colony::blueprints::cistern_inside(&sim.fauna().config().settlement, [x, TOP, Z - 1], sim.world().config());
    let cell = V * V * V;
    for c in inside {
        if m3 <= 0.0 {
            break;
        }
        let put = m3.min(cell);
        sim.world_mut().apply(WorldCommand::AddWater { x: i64::from(c[0]), y: c[1], z: c[2], volume_m3: put });
        m3 -= put;
    }
    assert!(m3 <= 1e-15, "fixture: the cistern holds what is poured");
}

fn spear() -> Stock {
    Stock::Spears(vec![Spear { wood: Taken { organic: 0.1, mineral: 0.0, energy: 0.4 }, stone: 1, parcels: Vec::new() }])
}

/// Meat for `party` over `share` of `days`, from the requirement: the colonist's upkeep over a
/// world day at its meat yield.
fn food_need(sim: &Sim, party: f64, days: f64) -> f64 {
    let body = sim.fauna().config().founder(Founder::Colonist).core.body_max;
    MAINT * body * DAY_S / MEAT_YIELD * party * days * SHARE
}

fn water_need(party: f64, days: f64) -> f64 {
    DRINK * party * days * SHARE
}

/// Meat into store `s` (the landing's provisions op, sized by `provisions_days`).
fn stock_meat(sim: &mut Sim, s: u64, organic: f64, party: u32) {
    let per = colony::provisions_per_colonist(sim.fauna().config(), DAY_S) * f64::from(party);
    sim.fauna_mut().config_mut().settlement.landing.provisions_days = organic / per;
    let got = sim.provision_landing(s, party).expect("provisions");
    assert!((got.organic - organic).abs() < 1e-12 * organic.max(1.0), "fixture: {} in", got.organic);
}

/// **In order, and one already met when it comes up ticks at once.** The grill stands before
/// the cistern, so goal 1 and goal 2 tick together; spears count wherever they are; the stock
/// needs both the food and the water; goal 5 waits for the season's end.
#[test]
fn goals_tick_in_order_and_one_already_met_ticks_at_once() {
    let mut sim = sim(0.0);
    sim.step();
    assert_eq!(goals(&sim), Goals::default(), "nothing before the colonists land");
    land(&mut sim, 3);
    sim.step();
    let g = goals(&sim);
    assert_eq!((g.done, g.party, g.season, g.came_through), (0, 3, Some(0), None));
    assert_eq!(g.current(), Some(Goal::StoreAndCistern));

    building(&mut sim, BuildingKind::Grill, 4);
    let s = store(&mut sim);
    sim.step();
    assert_eq!(goals(&sim).done, 0, "a grill and a store, no cistern: goal 1 is open and goal 2 waits");
    cistern(&mut sim, 10);
    sim.step();
    assert_eq!(goals(&sim).current(), Some(Goal::Spears), "goal 1 done, the grill already standing: goal 2 at once");

    // ceil(0.6 x 3) = 2 spears: one loose, one in a colonist's hands.
    colony::place_item(sim.fauna_mut(), spear(), [3.0, 1.5, 3.0]).unwrap();
    sim.step();
    assert_eq!(goals(&sim).current(), Some(Goal::Spears), "one spear of two");
    let ids = colony::colonists(sim.fauna()).into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    colony::give_carry(sim.fauna_mut(), ids[0], spear()).unwrap();
    sim.step();
    assert_eq!(goals(&sim).current(), Some(Goal::Stocked), "two spears");

    let (food, water) = (food_need(&sim, 3.0, LEN_DAYS), water_need(3.0, LEN_DAYS));
    stock_meat(&mut sim, s, 0.95 * food, 3);
    pour(&mut sim, 10, 1.05 * water);
    sim.step();
    assert_eq!(goals(&sim).current(), Some(Goal::Stocked), "food short of {food}");
    stock_meat(&mut sim, s, 0.1 * food, 3);
    sim.step();
    assert_eq!(goals(&sim).current(), Some(Goal::DrySeason), "food and water both in");

    until(&mut sim, day_tick(PHASE_DAYS + LEN_DAYS) - 2);
    assert_eq!(goals(&sim).current(), Some(Goal::DrySeason), "the season has not ended");
    steps(&mut sim, 4);
    let g = goals(&sim);
    assert_eq!((g.done, g.came_through, g.current()), (5, Some(true), None), "ended with three colonists standing");
}

/// **The stock's water must be in a cistern, and food is counted at the colonist's yields.**
#[test]
fn the_stock_counts_cistern_water_and_food_at_the_colonists_yields() {
    let mut sim = sim(0.0);
    land(&mut sim, 2);
    let s = store(&mut sim);
    cistern(&mut sim, 10);
    building(&mut sim, BuildingKind::Grill, 4);
    // ceil(0.6 x 2) = 2 spears.
    colony::place_item(sim.fauna_mut(), spear(), [3.0, 1.5, 3.0]).unwrap();
    colony::place_item(sim.fauna_mut(), spear(), [3.5, 1.5, 3.0]).unwrap();
    let (food, water) = (food_need(&sim, 2.0, LEN_DAYS), water_need(2.0, LEN_DAYS));
    stock_meat(&mut sim, s, 1.1 * food, 2);
    pour(&mut sim, 10, 0.9 * water);
    sim.step();
    assert_eq!(goals(&sim).current(), Some(Goal::Stocked), "water short of {water}");
    pour(&mut sim, 10, 0.2 * water);
    sim.step();
    assert_eq!(goals(&sim).current(), Some(Goal::DrySeason));

    // Fruit counts at 0.8 / 0.5 of meat, a meal at its parts', wood and water not at all.
    let config = config();
    let lot = |organic| Taken { organic, mineral: 0.0, energy: 0.0 };
    let mut state = ColonyState::default();
    state.stores.0.push(Store {
        id: 1,
        colony: 0,
        building: 0,
        at: [0.0; 3],
        capacity: 1e6,
        capacity_cells: 1e6,
        lots: vec![
            Held { id: 2, stock: Stock::Bio { food: BioFood::Fruit, amount: lot(2.0) } },
            Held { id: 3, stock: Stock::Bio { food: BioFood::Wood, amount: lot(5.0) } },
            Held { id: 4, stock: Stock::Meal { parts: vec![Lot { food: BioFood::Meat, amount: lot(1.5) }], cooked: true } },
            Held { id: 5, stock: Stock::Water { m3: 3.0 } },
        ],
    });
    let want = 2.0 * FRUIT_YIELD / MEAT_YIELD + 1.5;
    assert!((colony::goals::stored_food(&state, &config) - want).abs() < 1e-12, "food {}", colony::goals::stored_food(&state, &config));
}

/// **The dry season first: goals 1 to 4 stay as they are**, and goal 5, met when the season
/// ended with colonists standing, ticks as soon as it comes up.
#[test]
fn a_season_that_comes_first_leaves_the_goals_and_the_last_ticks_when_it_comes_up() {
    let mut sim = sim(0.0);
    land(&mut sim, 1);
    let s = store(&mut sim);
    until(&mut sim, day_tick(PHASE_DAYS + LEN_DAYS) + 2);
    let g = goals(&sim);
    assert_eq!((g.done, g.came_through), (0, Some(true)), "no goal moves, nothing fails");

    cistern(&mut sim, 10);
    building(&mut sim, BuildingKind::Grill, 4);
    colony::place_item(sim.fauna_mut(), spear(), [3.0, 1.5, 3.0]).unwrap();
    let f = 1.01 * food_need(&sim, 1.0, LEN_DAYS);
    stock_meat(&mut sim, s, f, 1);
    pour(&mut sim, 10, 1.01 * water_need(1.0, LEN_DAYS));
    sim.step();
    assert_eq!(goals(&sim).done, 5, "every goal met: all five in one boundary");
}

/// **A season that ends with no colonist leaves goal 5 open**, even for a later party.
#[test]
fn a_season_that_ends_with_no_colonist_leaves_the_last_goal_open() {
    let mut sim = sim(0.0);
    let ids = land(&mut sim, 2);
    sim.step();
    for id in ids {
        sim.edit(|e| e.remove_animal(id)).unwrap();
    }
    until(&mut sim, day_tick(PHASE_DAYS + LEN_DAYS) + 2);
    assert_eq!(goals(&sim).came_through, Some(false));
    land(&mut sim, 1);
    steps(&mut sim, 2);
    assert_eq!(goals(&sim).came_through, Some(false), "the outcome is the season's end's");
}

/// **The first dry season is the colony's**: landing in the wet after cycle 0 aims at cycle 1,
/// whose dry spell (2 days with a 1-day step) sizes the stock; landing inside a dry season aims
/// at that one.
#[test]
fn the_first_dry_season_is_the_one_running_or_next_at_landing() {
    let mut sim = sim(1.0);
    until(&mut sim, day_tick(PHASE_DAYS + 0.5) + 4);
    land(&mut sim, 1);
    sim.step();
    assert_eq!(goals(&sim).season, Some(0), "landed inside cycle 0's dry spell");

    let mut sim = sim_of(world(1.0), Fauna::new(config()));
    until(&mut sim, day_tick(PHASE_DAYS + LEN_DAYS) + 4);
    land(&mut sim, 1);
    let s = store(&mut sim);
    cistern(&mut sim, 10);
    building(&mut sim, BuildingKind::Grill, 4);
    colony::place_item(sim.fauna_mut(), spear(), [3.0, 1.5, 3.0]).unwrap();
    // Cycle 1's dry spell is 2 days: enough for 1 day is short.
    let f = 1.5 * food_need(&sim, 1.0, 1.0);
    stock_meat(&mut sim, s, f, 1);
    pour(&mut sim, 10, 1.5 * water_need(1.0, 1.0));
    sim.step();
    let g = goals(&sim);
    assert_eq!((g.season, g.current()), (Some(1), Some(Goal::Stocked)));
    let f = 0.6 * food_need(&sim, 1.0, 1.0);
    stock_meat(&mut sim, s, f, 1);
    pour(&mut sim, 10, 0.6 * water_need(1.0, 1.0));
    sim.step();
    assert_eq!(goals(&sim).current(), Some(Goal::DrySeason), "two days' share in");
}

/// **Saved with the colony; a save without them loads at goal 1 and is checked again at once**
/// (before any tick).
#[test]
fn goals_are_saved_and_a_save_without_them_is_checked_at_load() {
    let mut sim = sim(0.0);
    land(&mut sim, 3);
    store(&mut sim);
    cistern(&mut sim, 10);
    building(&mut sim, BuildingKind::Grill, 4);
    sim.step();
    let had = goals(&sim);
    assert_eq!(had.done, 2);

    let back = saved::decode_fauna(&sim.fauna().save()).expect("its own save loads");
    assert_eq!(colony::state(&back).goals, had, "saved as they were");

    sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>().goals = Goals::default();
    let back = saved::decode_fauna(&sim.fauna().save()).expect("a save without goals loads");
    assert_eq!(colony::state(&back).goals, Goals::default(), "fixture: a save from before");
    let loaded = sim_of(sim.world().clone(), back);
    let g = goals(&loaded);
    assert_eq!((g.done, g.party, g.season), (2, 3, Some(0)), "checked again at load, before a tick");
}
