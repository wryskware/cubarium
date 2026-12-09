//! CRAFT-SIM-TESTS (independent of the implementer's `colony_craft_sim.rs`, written without
//! reading it): the ship's goods, a building's parts, crafting orders and their saves, through
//! the sim's public API. Requirements (Wrysk, 2026-12-08), each number set here:
//! - the landing's store gets `landing.film_sheets` film and `landing.scrap_metal_pieces` scrap
//!   metal with the food; a colony saved before the goods gets them once on load, into its first
//!   store; a landed colony gets no more; a world with no colony gets no colony;
//! - a cistern's film is its liner area (the pit's floor, `inner_x × inner_z` faces, and its walls,
//!   `2 (inner_x + inner_z) × depth` faces, each `voxel_m²`) over `cistern.film_sheet_m2`, rounded
//!   up; a grill's grate is `wood_meat.grate_scrap` pieces; with none stored the site waits (its
//!   builder's job shows missing materials) and builds once brought; a knob of 0 takes none;
//! - orders: "make N" replaces any order, finishes after N and stays shown as made N, 0 left;
//!   "keep N" makes one whenever the stores and loose items hold fewer than N, and stops at N;
//!   cancel clears the order and stops the work; no work starts while no store has room;
//! - saves: an old building with no parts stays built and needs none; an old order (only
//!   `remaining`) reads as "make remaining".

use ciborium::value::Value;
use colony::jobs::craft;
use colony::{BioFood, Blocked, Building, BuildingKind, Cell, Goods, JobKind, LotKey, SiteCell, Stock};
use cubarium_voxel::statecodec::{decode_prefix, encode};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command, Config, Material, WaterBackend, World};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Temperament};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig, saved};

const V: f64 = 0.25;
const TOP: u32 = 5;
const STORE: Cell = [4, TOP, 4];
const WORKER: Cell = [5, TOP, 4];
const BENCH: Cell = [7, TOP, 3];
const GRILL: Cell = [8, TOP, 3];
const WOOD: LotKey = LotKey::Bio(BioFood::Wood);
const ROCK: LotKey = LotKey::Cells(Material::Rock as u8);
const FILM: u32 = 3;
const SCRAP: u32 = 5;
const GRATE: u32 = 3;

fn config() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.wild_thirst.on = false;
    let k = &mut cfg.settlement;
    k.thirst.on = false;
    k.sleep.go_below = 0.0;
    k.trip_margin = 0.0;
    k.store_cells = 100.0;
    k.wood_meat.scavenge_radius_m = 0.0;
    k.wood_meat.spear_s = 0.2;
    k.wood_meat.spear_wood = 0.5;
    k.wood_meat.spear_stone = 1;
    k.wood_meat.grate_scrap = GRATE;
    k.landing.film_sheets = FILM;
    k.landing.scrap_metal_pieces = SCRAP;
    k.landing.provisions_days = 0.5;
    cfg
}

/// The fast build knobs of the grill-ring probe (sixteen stone trips fit in a few hundred ticks).
fn build_config(grate: u32) -> FaunaConfig {
    let mut cfg = config();
    cfg.settlement.edit_period_s = 0.05;
    cfg.settlement.dig.build_s = 0.1;
    cfg.settlement.dig.walls.stone.work_s_per_unit = 0.1;
    cfg.settlement.wood_meat.grate_scrap = grate;
    cfg
}

fn set(world: &mut World, [x, y, z]: Cell, material: Material) {
    world.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
}

/// Rock to `TOP` on a 24 × 12 yard, endless noon, no rain or evaporation.
fn yard(cfg: FaunaConfig, voxel_m: f64) -> Sim {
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
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(cfg), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn ground([x, y, z]: Cell, v: f64) -> [f64; 3] {
    [(f64::from(x) + 0.5) * v, f64::from(y + 1) * v, (f64::from(z) + 0.5) * v]
}

fn worker(sim: &mut Sim, [x, y, z]: Cell) -> u64 {
    let id = sim.spawn_colonist_arriving(At::Face { x, y, z }, std::f64::consts::FRAC_PI_2, 1.0, 1.0).expect("place a colonist");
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

fn store_at(sim: &mut Sim, cell: Cell, v: f64) -> u64 {
    colony::place_store(sim.fauna_mut(), ground(cell, v), v, 1e4).expect("place a store")
}

/// Grant `stock` (booked as a dev grant) and put it in store `store`.
fn stock_store(sim: &mut Sim, store: u64, stock: Stock) {
    let at = colony::state(sim.fauna()).stores.get(store).expect("the store").at;
    let id = colony::place_item(sim.fauna_mut(), stock, at).expect("grant stock");
    let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
    let item = s.items.take(id).expect("the grant");
    let lots = &mut s.stores.get_mut(store).expect("the store").lots;
    match lots.iter_mut().find(|h| h.stock.key() == item.stock.stock.key()) {
        Some(h) => h.stock.merge(item.stock.stock).expect("one key"),
        None => {
            lots.push(item.stock);
            lots.sort_by_key(|h| h.stock.key());
        }
    }
}

fn wood(n: f64) -> Stock {
    Stock::bio(BioFood::Wood, Taken { organic: n, mineral: n * 0.1, energy: n * 10.0 })
}

/// Sheets or pieces of `g` in store `store`'s lot.
fn goods_in(sim: &Sim, store: u64, g: Goods) -> u32 {
    match colony::state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Goods(g))).map(|h| h.stock.clone()) {
        Some(Stock::Goods { goods, count }) => {
            assert_eq!(goods, g);
            count
        }
        Some(other) => panic!("the {g:?} lot holds {other:?}"),
        None => 0,
    }
}

/// Every sheet or piece of `g` the colony holds anywhere (stores, loose, sites, ops) and in hands.
fn goods_total(sim: &Sim, g: Goods) -> u32 {
    let state = colony::state(sim.fauna());
    let count = |s: &Stock| match s {
        Stock::Goods { goods, count } if *goods == g => *count,
        _ => 0,
    };
    let owned: u32 = state.stocks().map(|(_, h)| count(&h.stock)).sum();
    let hands: u32 = sim
        .fauna()
        .view()
        .animals
        .iter()
        .filter_map(|a| colony::colonist(sim.fauna(), a.id))
        .flat_map(|c| [c.2.load, c.2.spear])
        .flatten()
        .map(|h| count(&h.stock))
        .sum();
    owned + hands
}

fn stored_qty(sim: &Sim, store: u64, key: LotKey) -> f64 {
    colony::state(sim.fauna()).stores.get(store).and_then(|s| s.lot(key)).map_or(0.0, |h| h.stock.qty())
}

/// Every spear the colony has: in stores, loose, at sites, in ops, and in colonists' hands.
fn spears(sim: &Sim) -> u32 {
    let state = colony::state(sim.fauna());
    let n = |s: &Stock| if let Stock::Spears(v) = s { v.len() as u32 } else { 0 };
    let owned: u32 = state.stocks().map(|(_, h)| n(&h.stock)).sum();
    let hands: u32 = sim
        .fauna()
        .view()
        .animals
        .iter()
        .filter_map(|a| colony::colonist(sim.fauna(), a.id))
        .flat_map(|c| [c.2.load, c.2.spear])
        .flatten()
        .map(|h| n(&h.stock))
        .sum();
    owned + hands
}

fn building(sim: &Sim, id: u64) -> Building {
    colony::state(sim.fauna()).buildings.get(id).expect("the building").clone()
}

fn row(sim: &Sim, id: u64) -> colony::query::CraftingRow {
    craft::rows(sim.fauna(), &sim.world().view()).into_iter().find(|r| r.id == id).expect("a crafting row for the building")
}

/// `(mode, count, made, remaining)` of the building's order row (none: no order).
fn order_of(sim: &Sim, id: u64) -> Option<(String, u32, u32, u32)> {
    row(sim, id).order.map(|o| (o.mode, o.count, o.made, o.remaining))
}

fn sim_config() -> SimConfig {
    SimConfig { threads: 1, overlap: false, water_every: 1 }
}

fn reload_with(sim: &Sim, fauna_save: &[u8]) -> Sim {
    let (world, flora, fauna) =
        saved::decode(&sim.world().save(), &cubarium_voxel_flora::snapshot::encode(sim.flora()), fauna_save, &[]).expect("load the saved simulation");
    let mut sim = Sim::new(world, flora, fauna, sim_config(), None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn reload(sim: &Sim) -> Sim {
    reload_with(sim, &sim.fauna().save())
}

/// The animal layer's save with top-level field `field` taken out of the colony's document: a
/// save written before that field existed.
fn save_without_colony_field(sim: &Sim, field: &str) -> Vec<u8> {
    let core = sim.fauna().save_core_only();
    let full = sim.fauna().save();
    let mut extensions = cubarium_voxel_fauna::read_trailer(&full[core.len()..]).expect("the save's extensions");
    let blob = &mut extensions.iter_mut().find(|(name, _)| name == colony::SAVE_NAME).expect("a colony in the save").1;
    let (mut document, rest): (Value, &[u8]) = decode_prefix(blob).expect("the colony's document");
    assert!(rest.is_empty());
    let Value::Map(ref mut entries) = document else { panic!("a named colony save") };
    let n = entries.len();
    entries.retain(|(key, _)| key.as_text() != Some(field));
    assert_eq!(entries.len() + 1, n, "fixture: the save held `{field}` and it was taken out");
    *blob = encode(&document);
    let mut bytes = core;
    bytes.extend(cubarium_voxel_fauna::trailer(&extensions));
    bytes
}

/// A grill blueprint at the app's voxel size with a stone store beside it and one builder.
fn grill_site(cfg: FaunaConfig) -> (Sim, u64, u64, u64) {
    let v = 0.125;
    let mut sim = yard(cfg, v);
    let beside = [GRILL[0] + 2, TOP, GRILL[2] - 2];
    let store = store_at(&mut sim, beside, v);
    stock_store(&mut sim, store, Stock::cells(Material::Rock, 32));
    let id = worker(&mut sim, beside);
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Grill, GRILL, &sim.world().view());
    let grill = colony::blueprints::place(sim.fauna_mut(), bp).expect("a grill blueprint");
    assert!(!building(&sim, grill).complete, "fixture: the grill starts as a blueprint");
    (sim, store, id, grill)
}

fn built_cells(sim: &Sim, id: u64) -> usize {
    building(sim, id).cells.iter().filter(|c| c.built).count()
}

const BUILD_LIMIT: usize = 700;

// ------------------------------------------------------------------ the ship's goods

/// **The landing brings the goods into its own store with the food**, by the knobs (3 and 5
/// here, not the shipped 2 and 6), and a reload of the landed colony adds none.
#[test]
fn the_landing_store_gets_the_ships_goods_and_a_landed_colony_gets_no_more_on_load() {
    let mut sim = yard(config(), V);
    let other = store_at(&mut sim, STORE, V);
    let landing = store_at(&mut sim, [12, TOP, 8], V);
    sim.provision_landing(landing, 2).expect("land");
    assert_eq!((goods_in(&sim, landing, Goods::Film), goods_in(&sim, landing, Goods::ScrapMetal)), (FILM, SCRAP), "the landing's store");
    assert_eq!((goods_in(&sim, other, Goods::Film), goods_in(&sim, other, Goods::ScrapMetal)), (0, 0), "the other store");
    assert!(stored_qty(&sim, landing, LotKey::Bio(BioFood::Meat)) > 0.0, "fixture: the food landed with them");
    let loaded = reload(&reload(&sim));
    assert_eq!((goods_total(&loaded, Goods::Film), goods_total(&loaded, Goods::ScrapMetal)), (FILM, SCRAP), "a landed colony gets no more on load");
}

/// **A colony saved before the goods existed gets them once, into its first store.** Two stores,
/// no landing; the save's colony document has no `ship_goods_landed` field (as one written before
/// CRAFT-SIM). Loaded: the first (older) store holds 3 film and 5 scrap metal, the other none;
/// loaded again (and stepped, and loaded again): still 3 and 5 in all.
#[test]
fn a_colony_saved_before_the_goods_gets_them_once_into_its_first_store() {
    let mut sim = yard(config(), V);
    let first = store_at(&mut sim, STORE, V);
    let second = store_at(&mut sim, [12, TOP, 8], V);
    assert!(first < second, "fixture: the first store is the older");
    assert_eq!((goods_total(&sim, Goods::Film), goods_total(&sim, Goods::ScrapMetal)), (0, 0), "fixture: no goods before the load");
    let old = save_without_colony_field(&sim, "ship_goods_landed");
    let mut loaded = reload_with(&sim, &old);
    assert_eq!((goods_in(&loaded, first, Goods::Film), goods_in(&loaded, first, Goods::ScrapMetal)), (FILM, SCRAP), "the first store");
    assert_eq!((goods_in(&loaded, second, Goods::Film), goods_in(&loaded, second, Goods::ScrapMetal)), (0, 0), "the second store");
    advance(&mut loaded, 5, |_| false);
    let again = reload(&reload(&loaded));
    assert_eq!((goods_total(&again, Goods::Film), goods_total(&again, Goods::ScrapMetal)), (FILM, SCRAP), "never twice");
}

/// **A world with no colony gets nothing on load** (no store, no colonist): loaded, it holds no
/// goods and no store; a landing after that brings its goods as any landing does, once.
#[test]
fn a_world_with_no_colony_gets_no_goods_on_load() {
    let sim = yard(config(), V);
    assert!(colony::state(sim.fauna()).stores.0.is_empty(), "fixture: no colony");
    let mut loaded = reload(&sim);
    let state = colony::state(loaded.fauna());
    assert!(state.stores.0.is_empty() && state.buildings.0.is_empty() && state.items.0.is_empty(), "loading made no store, building or item");
    assert_eq!((goods_total(&loaded, Goods::Film), goods_total(&loaded, Goods::ScrapMetal)), (0, 0), "no goods");
    let landing = store_at(&mut loaded, STORE, V);
    loaded.provision_landing(landing, 1).expect("land");
    let again = reload(&loaded);
    assert_eq!((goods_in(&again, landing, Goods::Film), goods_in(&again, landing, Goods::ScrapMetal)), (FILM, SCRAP), "the later landing's goods, once");
}

// ------------------------------------------------------------------ parts: film and grate

/// **A cistern's film is its liner area over a sheet's area, rounded up.** A 2 × 2 pit 3 deep at
/// 0.25 m: floor 4 faces + walls 2 × (2 + 2) × 3 = 24 faces, 28 × 0.0625 = 1.75 m². At 0.5 m² a
/// sheet: 3.5, so 4 (not 3 rounded down, not 5 counting the wall corners' 12 cells); at 0.4:
/// 4.375, so 5; at 1.75: exactly 1 (no extra sheet); at 0: no film.
#[test]
fn a_cisterns_film_is_its_liner_area_over_the_sheet_area_rounded_up() {
    for (per_sheet, want) in [(0.5, Some(4.0)), (0.4, Some(5.0)), (1.75, Some(1.0)), (0.0, None)] {
        let mut cfg = config();
        let c = &mut cfg.settlement.cistern;
        (c.inner_x, c.inner_z, c.depth, c.film_sheet_m2) = (2, 2, 3, per_sheet);
        let mut sim = yard(cfg, V);
        let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, [10, TOP, 3], &sim.world().view());
        let liner = bp.cells.iter().filter(|c| c.material == Material::Liner).count();
        assert_eq!(liner, 28, "fixture: the pit is lined on its floor and walls, not its corners");
        let id = colony::blueprints::place(sim.fauna_mut(), bp).expect("a cistern blueprint");
        let film: Vec<f64> = building(&sim, id).parts.iter().filter(|p| p.need.0 == LotKey::Goods(Goods::Film)).map(|p| p.need.1).collect();
        assert_eq!(film, want.into_iter().collect::<Vec<_>>(), "film sheets at {per_sheet} m² a sheet");
        let others = building(&sim, id).parts.iter().filter(|p| p.need.0 != LotKey::Goods(Goods::Film)).count();
        assert_eq!(others, 0, "a cistern needs no other part");
    }
}

/// **A grill waits for its grate, then goes up using exactly its scrap metal.** No scrap stored:
/// its builder's job shows missing materials and no stone goes up. Five pieces brought to the
/// store: it is built, and the store keeps 5 − 3 (the grate, 3 here; the shipped value is 2),
/// with none lost or made.
#[test]
fn a_grill_waits_for_its_grate_then_builds_using_exactly_its_scrap() {
    let (mut sim, store, id, grill) = grill_site(build_config(GRATE));
    let mut missing = false;
    for _ in 0..200 {
        sim.step();
        missing |= colony::colonist(sim.fauna(), id).is_some_and(|c| c.1.blocked == Some(Blocked::MissingMaterials));
    }
    assert!(missing, "the builder's job shows the materials missing");
    assert_eq!(built_cells(&sim, grill), 0, "no stone goes up without the grate");
    stock_store(&mut sim, store, Stock::goods(Goods::ScrapMetal, 5));
    let built = advance(&mut sim, BUILD_LIMIT, |s| building(s, grill).complete);
    assert!(built, "with the grate brought the grill goes up: {} of {} cells", built_cells(&sim, grill), building(&sim, grill).cells.len());
    assert_eq!(goods_in(&sim, store, Goods::ScrapMetal), 5 - GRATE, "the store keeps what the grate did not use");
    assert_eq!(goods_total(&sim, Goods::ScrapMetal), 5, "scrap metal is neither lost nor made");
}

/// **A grate of 0 takes no scrap metal**: with none anywhere the grill goes up.
#[test]
fn a_grill_with_no_grate_builds_without_scrap_metal() {
    let (mut sim, _store, _id, grill) = grill_site(build_config(0));
    assert!(advance(&mut sim, BUILD_LIMIT, |s| building(s, grill).complete), "built: {} cells", built_cells(&sim, grill));
}

/// **Old buildings without parts stay built and need none.** A built grill and a grill
/// blueprint, both with no parts (as saved before CRAFT-SIM; an empty list is not written),
/// grate 3, no scrap anywhere: loaded, the built one is still built, and the blueprint goes up.
#[test]
fn old_buildings_without_parts_stay_built_and_need_none() {
    let (mut sim, _store, _id, grill) = grill_site(build_config(GRATE));
    let ring: Vec<SiteCell> = [[2, TOP + 1, 9], [3, TOP + 1, 9]]
        .into_iter()
        .map(|c| {
            set(sim.world_mut(), c, Material::StoneWall);
            SiteCell { built: true, ..SiteCell::new(c, Material::StoneWall, None) }
        })
        .collect();
    let old_built = colony::place_building(sim.fauna_mut(), BuildingKind::Grill, [2, TOP, 8], ring, 0.0).expect("a built grill");
    {
        let mut state = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        state.buildings.get_mut(grill).expect("the blueprint").parts.clear();
        // Its goods already had, so the load brings none and no scrap is anywhere.
        state.ship_goods_landed = true;
    }
    let mut loaded = reload(&sim);
    assert!(building(&loaded, old_built).complete, "the old built grill stays built");
    assert!(building(&loaded, grill).parts.is_empty(), "an old blueprint is given no parts on load");
    assert!(advance(&mut loaded, BUILD_LIMIT, |s| building(s, grill).complete), "the old blueprint goes up with no scrap: {} cells", built_cells(&loaded, grill));
    assert_eq!(goods_total(&loaded, Goods::ScrapMetal), 0, "no scrap from nowhere");
}

// ------------------------------------------------------------------ orders

/// A built workbench (no cells: a modelled one), a store of 8 wood and 8 rock, one worker.
fn bench_yard() -> (Sim, u64, u64, u64) {
    let mut sim = yard(config(), V);
    let store = store_at(&mut sim, STORE, V);
    let id = worker(&mut sim, WORKER);
    let bench = colony::place_building(sim.fauna_mut(), BuildingKind::Workbench, BENCH, Vec::new(), 0.0).expect("a workbench");
    stock_store(&mut sim, store, wood(8.0));
    stock_store(&mut sim, store, Stock::cells(Material::Rock, 8));
    (sim, store, id, bench)
}

const SPEAR_LIMIT: usize = 400;

/// **"make N" replaces the order, finishes after N and stays shown as made N, none left.** Make 5
/// then make 2: two spears and no more, and the row reads make, 2, made 2, 0 remaining (an
/// order added to the last would make 7).
#[test]
fn make_n_replaces_the_order_and_stays_shown_once_made() {
    let (mut sim, _store, _id, bench) = bench_yard();
    craft::order(sim.fauna_mut(), bench, 5).unwrap();
    craft::order(sim.fauna_mut(), bench, 2).unwrap();
    assert_eq!(order_of(&sim, bench), Some(("make".into(), 2, 0, 2)), "the second order replaced the first");
    assert!(advance(&mut sim, 2 * SPEAR_LIMIT, |s| spears(s) >= 2), "two spears made: {}", spears(&sim));
    advance(&mut sim, 200, |_| false);
    assert_eq!(spears(&sim), 2, "it stops after N");
    assert_eq!(order_of(&sim, bench), Some(("make".into(), 2, 2, 0)), "the finished order stays shown");
}

/// **"keep N" tops the stores up to N and stops; it starts again when they fall short.** Keep 2:
/// two spears in the store and no third; one taken out of the colony: the row shows 1 short, one
/// more is made (3 made since the order) and it stops at 2 again.
#[test]
fn keep_n_tops_the_store_up_to_n_and_stops() {
    let (mut sim, store, _id, bench) = bench_yard();
    craft::keep(sim.fauna_mut(), bench, 2).unwrap();
    assert_eq!(order_of(&sim, bench), Some(("keep".into(), 2, 0, 2)), "a keep order, 2 short");
    assert!(advance(&mut sim, 2 * SPEAR_LIMIT, |s| stored_qty(s, store, LotKey::Spear) >= 2.0), "the store reaches 2: {}", spears(&sim));
    advance(&mut sim, 250, |_| false);
    assert_eq!(spears(&sim), 2, "it stops at N");
    assert_eq!(order_of(&sim, bench), Some(("keep".into(), 2, 2, 0)));
    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        let lot = s.stores.get_mut(store).unwrap().lots.iter_mut().find(|h| h.stock.key() == LotKey::Spear).expect("the spear lot");
        let Stock::Spears(v) = &mut lot.stock else { panic!("a spear lot") };
        v.pop();
    }
    assert_eq!(order_of(&sim, bench), Some(("keep".into(), 2, 2, 1)), "one short now");
    assert!(advance(&mut sim, SPEAR_LIMIT, |s| stored_qty(s, store, LotKey::Spear) >= 2.0), "it tops the store up again");
    advance(&mut sim, 250, |_| false);
    assert_eq!(spears(&sim), 2, "and stops at N again");
    assert_eq!(order_of(&sim, bench), Some(("keep".into(), 2, 3, 0)));
}

/// **Cancel clears the order and stops the work.** Make 3; once one is made, cancel: the row has
/// no order and nobody making; at most the one under way at the cancel is finished (the sim's
/// choice), never the third; the worker leaves the bench; a second cancel is refused.
#[test]
fn cancel_clears_the_order_and_stops_the_work() {
    let (mut sim, _store, id, bench) = bench_yard();
    craft::order(sim.fauna_mut(), bench, 3).unwrap();
    assert!(advance(&mut sim, SPEAR_LIMIT, |s| order_of(s, bench).is_some_and(|o| o.2 >= 1)), "one made");
    let at_cancel = spears(&sim);
    craft::cancel(sim.fauna_mut(), bench).expect("cancel");
    assert_eq!(order_of(&sim, bench), None, "no order after the cancel");
    advance(&mut sim, 400, |_| false);
    assert!(spears(&sim) <= at_cancel + 1, "the work stopped: {} spears, {at_cancel} at the cancel", spears(&sim));
    let r = row(&sim, bench);
    assert!(r.order.is_none() && r.making.is_none(), "nothing ordered or being made: {r:?}");
    assert_ne!(colony::colonist(sim.fauna(), id).unwrap().1.kind, JobKind::Craft, "the worker left the bench");
    assert!(craft::cancel(sim.fauna_mut(), bench).is_err(), "nothing left to cancel");
}

/// **No work starts while no store has room for the product.** The store's cells room is all
/// taken by its 8 rock: a make-1 order waits `store_full`, nothing leaves the store, nothing is
/// brought to the bench; given room, the spear is made.
#[test]
fn no_work_starts_while_no_store_has_room_for_the_product() {
    let (mut sim, store, _id, bench) = bench_yard();
    let set_cells = |sim: &mut Sim, n: f64| {
        sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>().stores.get_mut(store).unwrap().capacity_cells = n;
    };
    set_cells(&mut sim, 8.0);
    craft::order(sim.fauna_mut(), bench, 1).unwrap();
    advance(&mut sim, 200, |_| false);
    let r = row(&sim, bench);
    assert_eq!(r.waiting.as_deref(), Some("store_full"), "{r:?}");
    assert!(r.inputs_held.is_empty() && r.making.is_none(), "nothing brought or begun: {r:?}");
    assert_eq!((stored_qty(&sim, store, WOOD), stored_qty(&sim, store, ROCK)), (8.0, 8.0), "nothing left the store");
    assert_eq!(spears(&sim), 0);
    set_cells(&mut sim, 20.0);
    assert!(advance(&mut sim, SPEAR_LIMIT, |s| spears(s) == 1), "with room the spear is made");
}

/// **An old order reads as "make remaining".** A building saved before CRAFT-SIM held only
/// `remaining` (the new fields are not written at zero, so this save is that save): loaded, the
/// row reads make 1, made 0, 1 remaining; it makes one and stops, shown made 1, 0 remaining.
#[test]
fn an_old_order_reads_as_make_remaining() {
    let (mut sim, _store, _id, bench) = bench_yard();
    sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>().buildings.get_mut(bench).unwrap().craft =
        craft::Order { remaining: 1, ..Default::default() };
    let mut loaded = reload(&sim);
    assert_eq!(order_of(&loaded, bench), Some(("make".into(), 1, 0, 1)));
    assert!(advance(&mut loaded, SPEAR_LIMIT, |s| spears(s) == 1), "the old order is worked");
    advance(&mut loaded, 200, |_| false);
    assert_eq!(spears(&loaded), 1, "and stops");
    assert_eq!(order_of(&loaded, bench), Some(("make".into(), 1, 1, 0)));
}
