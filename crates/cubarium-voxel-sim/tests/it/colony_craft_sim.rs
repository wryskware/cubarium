//! CRAFT-SIM: a grill's blueprint waits for its grate's scrap metal like a missing stone, and
//! the workbench's keep-N and cancel orders, in a running sim.

use colony::jobs::craft;
use colony::{BioFood, BuildingKind, Cell, Goods, JobKind, LotKey, Stock};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command, Config, Material, WaterBackend, World};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Temperament};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const TOP: u32 = 5;
const SCRAP: LotKey = LotKey::Goods(Goods::ScrapMetal);

fn config() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.wild_thirst.on = false;
    let k = &mut cfg.settlement;
    k.thirst.on = false;
    k.sleep.go_below = 0.0;
    k.trip_margin = 0.0;
    k.wood_meat.scavenge_radius_m = 0.0;
    k.edit_period_s = 0.05;
    k.dig.build_s = 0.1;
    k.dig.walls.stone.work_s_per_unit = 0.1;
    cfg
}

fn yard(cfg: FaunaConfig, v: f64) -> Sim {
    let day = DayClock { mode: DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..DayClock::default() };
    let mut world = World::empty(Config {
        width: 24,
        // Three metres of air and ground, whatever the voxel (a colonist must stand in it).
        height: (12.0 * 0.25 / v).ceil() as u32,
        depth: 16,
        voxel_m: v,
        day,
        water_backend: WaterBackend::Cpu,
        evaporation_m_per_s: 0.0,
        rain_m_per_s: 0.0,
        closed_water_budget: true,
        ..Config::default()
    });
    for z in 0..16 {
        for x in 0..24 {
            for y in 1..=TOP {
                world.apply(Command::SetMaterial { x, y, z, material: Material::Rock });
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

/// A granted stock put straight into store `store`.
fn stock_store(sim: &mut Sim, store: u64, stock: Stock) {
    let at = colony::state(sim.fauna()).stores.get(store).expect("the store").at;
    let id = colony::place_item(sim.fauna_mut(), stock, at).expect("grant stock");
    let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
    let item = s.items.take(id).expect("the grant");
    let lot = &mut s.stores.get_mut(store).expect("the store").lots;
    match lot.iter_mut().find(|h| h.stock.key() == item.stock.stock.key()) {
        Some(h) => h.stock.merge(item.stock.stock).unwrap(),
        None => lot.push(item.stock),
    }
    lot.sort_by_key(|h| h.stock.key());
}

fn stored(sim: &Sim, store: u64, key: LotKey) -> f64 {
    colony::state(sim.fauna()).stores.get(store).and_then(|s| s.lot(key)).map_or(0.0, |h| h.stock.qty())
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

#[test]
fn a_grill_waits_for_its_grates_scrap_metal_then_builds_with_it() {
    let v = 0.125;
    let mut sim = yard(config(), v);
    let grill_at = [8, TOP, 4];
    let near = [10, TOP, 2];
    let store = colony::place_store(sim.fauna_mut(), ground(near, v), v, 1e4).unwrap();
    stock_store(&mut sim, store, Stock::cells(Material::Rock, 32));
    let id = worker(&mut sim, near);
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Grill, grill_at, &sim.world().view());
    let grill = colony::blueprints::place(sim.fauna_mut(), bp).unwrap();
    let built = |s: &Sim| colony::state(s.fauna()).buildings.get(grill).unwrap().cells.iter().filter(|c| c.built).count();
    let mut missing = false;
    let mut seen = std::collections::BTreeSet::new();
    advance(&mut sim, 200, |s| {
        let (_, j, _, _) = colony::colonist(s.fauna(), id).unwrap();
        seen.insert(format!("{:?} {:?} {:?}", j.kind, j.phase, j.blocked));
        missing |= j.blocked == Some(colony::Blocked::MissingMaterials);
        false
    });
    assert_eq!(built(&sim), 0, "no stone goes up without the grate");
    assert!(missing, "the builder waits for missing materials: {seen:?} {:?}", colony::state(sim.fauna()).designations.list);
    assert_eq!(stored(&sim, store, LotKey::Cells(Material::Rock as u8)), 32.0, "no stone left the store");

    stock_store(&mut sim, store, Stock::goods(Goods::ScrapMetal, 6));
    let done = advance(&mut sim, 600, |s| colony::state(s.fauna()).buildings.get(grill).unwrap().complete);
    assert!(done, "with scrap metal stored the grill is built ({} cells)", built(&sim));
    let b = colony::state(sim.fauna()).buildings.get(grill).unwrap().clone();
    assert_eq!(b.part_short(), None);
    assert_eq!(b.parts[0].stock.as_ref().map(|h| h.stock.qty()), Some(2.0), "the grate embodies two pieces");
    assert_eq!(stored(&sim, store, SCRAP), 4.0, "two of six pieces were used");
}

/// A built workbench beside a store holding wood and stone for `spears`, and one colonist.
fn bench_yard(spear_s: f64, spears: u32) -> (Sim, u64, u64, u64) {
    let v = 0.25;
    let mut cfg = config();
    cfg.settlement.wood_meat.spear_s = spear_s;
    let mut sim = yard(cfg, v);
    let store = colony::place_store(sim.fauna_mut(), ground([4, TOP, 4], v), v, 1e4).unwrap();
    let k = sim.fauna().config().settlement.wood_meat;
    stock_store(&mut sim, store, Stock::bio(BioFood::Wood, Taken { organic: k.spear_wood * f64::from(spears), ..Default::default() }));
    stock_store(&mut sim, store, Stock::cells(Material::Rock, k.spear_stone * spears));
    let id = worker(&mut sim, [5, TOP, 4]);
    let bench = colony::place_building(sim.fauna_mut(), BuildingKind::Workbench, [7, TOP, 3], Vec::new(), 0.0).unwrap();
    (sim, store, bench, id)
}

#[test]
fn a_keep_order_tops_the_store_up_to_n_and_no_further() {
    let (mut sim, store, bench, _) = bench_yard(0.2, 6);
    craft::keep(sim.fauna_mut(), bench, 2).unwrap();
    assert!(advance(&mut sim, 600, |s| stored(s, store, LotKey::Spear) >= 2.0), "the workbench makes two spears");
    advance(&mut sim, 300, |_| false);
    assert_eq!(stored(&sim, store, LotKey::Spear), 2.0, "it stops at two");
    // One taken out of the store: it makes one more.
    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        let lot = s.stores.get_mut(store).unwrap().lots.iter_mut().find(|h| h.stock.key() == LotKey::Spear).unwrap();
        lot.stock.split(1.0).unwrap();
    }
    assert!(advance(&mut sim, 600, |s| stored(s, store, LotKey::Spear) >= 2.0), "it tops the store up again");
    advance(&mut sim, 300, |_| false);
    assert_eq!(stored(&sim, store, LotKey::Spear), 2.0);
    let o = colony::state(sim.fauna()).buildings.get(bench).unwrap().craft.clone();
    assert_eq!((o.keep, o.count, o.made), (true, 2, 3), "three made since the order was set");
}

#[test]
fn cancelling_drops_the_spear_being_made_and_keeps_its_inputs_at_the_bench() {
    let (mut sim, store, bench, id) = bench_yard(30.0, 3);
    craft::order(sim.fauna_mut(), bench, 3).unwrap();
    let working = advance(&mut sim, 1200, |s| {
        craft::rows(s.fauna(), &s.world().view()).iter().any(|r| r.id == bench && r.making.as_ref().is_some_and(|m| m.colonist == id && m.progress > 0.0))
    });
    assert!(working, "the colonist is at work on a spear");
    craft::cancel(sim.fauna_mut(), bench).unwrap();
    advance(&mut sim, 5, |_| false);
    let (_, job, _, _) = colony::colonist(sim.fauna(), id).unwrap();
    assert_ne!(job.kind, JobKind::Craft, "the work stops");
    let rows = craft::rows(sim.fauna(), &sim.world().view());
    let row = rows.iter().find(|r| r.id == bench).unwrap();
    assert!(row.order.is_none() && row.making.is_none() && row.waiting.is_none());
    let mut held = row.inputs_held.clone();
    held.sort();
    assert_eq!(held, vec!["stone".to_string(), "wood".to_string()], "the inputs stay at the bench");
    advance(&mut sim, 900, |_| false);
    assert_eq!(stored(&sim, store, LotKey::Spear), 0.0, "no spear is made after the cancel");
}
