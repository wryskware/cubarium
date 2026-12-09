//! CRAFT-SIM: the ship's goods, a building's parts, crafting orders and the colony window's
//! reads, at the colony layer (no sim: a bare fauna with the world's geometry).

use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};

use crate::jobs::craft;
use crate::stock::{Goods, Item, LotKey, Stock};
use crate::{BuildingKind, ColonyState, Geometry, Held, SiteCell};

fn fauna(world: &World, config: FaunaConfig) -> Fauna {
    let mut fauna = Fauna::new(config);
    crate::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(Geometry::new(world.config()));
    fauna
}

fn world(voxel_m: f64) -> World {
    World::empty(Config { width: 24, height: 16, depth: 24, voxel_m, ..Default::default() })
}

fn state(f: &Fauna) -> ColonyState {
    crate::state(f)
}

fn put(f: &mut Fauna, store: u64, stock: Stock) {
    let mut s = f.ecs_mut().resource_mut::<ColonyState>();
    let id = s.ids.take();
    let lots = &mut s.stores.get_mut(store).unwrap().lots;
    match lots.iter_mut().find(|h| h.stock.key() == stock.key()) {
        Some(h) => h.stock.merge(stock).unwrap(),
        None => lots.push(Held { id, stock }),
    }
    lots.sort_by_key(|h| h.stock.key());
}

#[test]
fn goods_count_whole_and_name_themselves_as_the_window_does() {
    let mut film = Stock::goods(Goods::Film, 3);
    assert_eq!(film.item(), Item::Film);
    assert_eq!(film.qty(), 3.0);
    assert_eq!(film.measure(), crate::stock::Measure::Cells);
    // Whole sheets only: 1.9 asked is one sheet.
    let part = film.split(1.9).unwrap();
    assert_eq!((part.qty(), film.qty()), (1.0, 2.0));
    film.merge(part).unwrap();
    assert_eq!(film.qty(), 3.0);
    assert!(film.merge(Stock::goods(Goods::ScrapMetal, 1)).is_err(), "film and scrap metal are two lots");
    assert_eq!(Item::ScrapMetal.name(), "scrap metal");
    assert_eq!(serde_json::to_value(Item::ScrapMetal).unwrap(), "scrap metal");
    assert_eq!(serde_json::to_value(Item::Film).unwrap(), "film");
    let t = Stock::goods(Goods::ScrapMetal, 4).taken(&Default::default());
    assert_eq!((t.organic, t.mineral, t.energy), (0.0, 0.0, 0.0), "goods carry no booked currency");
}

#[test]
fn a_cistern_needs_its_liner_area_in_sheets_and_a_grill_its_grate() {
    let k = FaunaConfig::default().settlement;
    let liner = |n: usize| (0..n).map(|i| SiteCell::new([i as u32, 0, 0], Material::Liner, None)).collect::<Vec<_>>();
    // Today's pit: a 3 x 3 floor and 4 courses of walls, 57 faces.
    let faces = 3 * 3 + 2 * (3 + 3) * 4;
    let film = |cells: &[SiteCell], v: f64, k: &cubarium_voxel_fauna::SettlementConfig| crate::blueprints::parts(k, BuildingKind::Cistern, cells, v);
    // 57 x 0.125^2 = 0.89 m2: one sheet.
    assert_eq!(film(&liner(faces), 0.125, &k)[0].need, (LotKey::Goods(Goods::Film), 1.0));
    // 57 x 0.25^2 = 3.56 m2: four.
    assert_eq!(film(&liner(faces), 0.25, &k)[0].need, (LotKey::Goods(Goods::Film), 4.0));
    // Exactly one sheet's area is one sheet.
    assert_eq!(film(&liner(64), 0.125, &k)[0].need.1, 1.0);
    let mut free = k;
    free.cistern.film_sheet_m2 = 0.0;
    assert!(film(&liner(faces), 0.125, &free).is_empty(), "a knob of 0 takes no film");
    let stone = vec![SiteCell::new([0, 0, 0], Material::StoneWall, None)];
    assert!(film(&stone, 0.125, &k).is_empty(), "no liner, no film");
    let grate = crate::blueprints::parts(&k, BuildingKind::Grill, &stone, 0.125);
    assert_eq!(grate[0].need, (LotKey::Goods(Goods::ScrapMetal), 2.0));
    assert!(crate::blueprints::parts(&k, BuildingKind::Workbench, &stone, 0.125).is_empty());
}

#[test]
fn a_placed_grill_blueprint_holds_its_grate_and_a_cancel_sets_it_down() {
    let w = world(0.125);
    let mut f = fauna(&w, FaunaConfig::default());
    let bp = crate::blueprints::plan(f.config(), BuildingKind::Grill, [5, 1, 6], &w.view());
    let id = crate::blueprints::place(&mut f, bp).unwrap();
    let b = state(&f).buildings.get(id).unwrap().clone();
    assert_eq!(b.part_short(), Some((LotKey::Goods(Goods::ScrapMetal), 2.0)));
    // The dev grant fills the part too; a cancel with nothing built sets it down loose.
    crate::blueprints::grant_supply(&mut f, id).unwrap();
    assert_eq!(state(&f).buildings.get(id).unwrap().part_short(), None);
    crate::blueprints::cancel(&mut f, id, 0.125).unwrap();
    let s = state(&f);
    assert!(s.buildings.get(id).is_none());
    let scrap: f64 = s.items.0.iter().filter(|i| i.stock.stock.key() == LotKey::Goods(Goods::ScrapMetal)).map(|i| i.stock.stock.qty()).sum();
    assert_eq!(scrap, 2.0);
}

#[test]
fn an_old_save_building_without_parts_reads_as_needing_none() {
    let w = world(0.125);
    let mut f = fauna(&w, FaunaConfig::default());
    let id = crate::place_building(&mut f, BuildingKind::Grill, [5, 1, 6], vec![SiteCell::new([5, 2, 6], Material::StoneWall, None)], 0.0).unwrap();
    let mut v = serde_json::to_value(state(&f).buildings.get(id).unwrap()).unwrap();
    assert!(v.get("parts").is_none(), "no parts, nothing written");
    v.as_object_mut().unwrap().remove("parts");
    let b: crate::Building = serde_json::from_value(v).unwrap();
    assert!(b.parts.is_empty() && b.part_short().is_none());
}

#[test]
fn the_landing_brings_film_and_scrap_metal_with_the_food() {
    let w = world(0.125);
    let mut f = fauna(&w, FaunaConfig::default());
    let store = crate::place_store(&mut f, [1.0, 0.25, 1.0], 0.125, 1e4).unwrap();
    crate::provision(&mut f, store, 3, 600.0).unwrap();
    let s = state(&f);
    let lot = |key| s.stores.get(store).unwrap().lot(key).map(|h| h.stock.qty());
    assert_eq!(lot(LotKey::Goods(Goods::Film)), Some(2.0));
    assert_eq!(lot(LotKey::Goods(Goods::ScrapMetal)), Some(6.0));
    assert!(lot(LotKey::Bio(crate::BioFood::Meat)).is_some());
    // With no food to bring the goods still come.
    let mut cfg = FaunaConfig::default();
    cfg.settlement.landing.provisions_days = 0.0;
    cfg.settlement.landing.film_sheets = 1;
    let mut f = fauna(&w, cfg);
    let store = crate::place_store(&mut f, [1.0, 0.25, 1.0], 0.125, 1e4).unwrap();
    crate::provision(&mut f, store, 3, 600.0).unwrap();
    assert_eq!(state(&f).stores.get(store).unwrap().lot(LotKey::Goods(Goods::Film)).map(|h| h.stock.qty()), Some(1.0));
}

#[test]
fn a_colony_saved_before_the_ship_goods_gets_them_once_on_load() {
    let w = world(0.125);
    let mut f = fauna(&w, FaunaConfig::default());
    let first = crate::place_store(&mut f, [1.0, 0.25, 1.0], 0.125, 1e4).unwrap();
    let second = crate::place_store(&mut f, [2.0, 0.25, 2.0], 0.125, 1e4).unwrap();
    // As a save from before reads: a colony with stores and no record of the goods.
    assert!(!state(&f).ship_goods_landed);
    f.ecs_mut().resource_mut::<ColonyState>().ship_goods_owed = true;
    crate::land_missing_ship_goods(&mut f);
    crate::land_missing_ship_goods(&mut f);
    let s = state(&f);
    let qty = |store: u64, key| s.stores.get(store).unwrap().lot(key).map(|h| h.stock.qty());
    assert_eq!(qty(first, LotKey::Goods(Goods::Film)), Some(2.0), "once, into the first store");
    assert_eq!(qty(first, LotKey::Goods(Goods::ScrapMetal)), Some(6.0));
    assert_eq!(qty(second, LotKey::Goods(Goods::Film)), None);
    assert!(s.ship_goods_landed);
    // A landed colony (the landing brought them) gets no more on load.
    let mut f = fauna(&w, FaunaConfig::default());
    let store = crate::place_store(&mut f, [1.0, 0.25, 1.0], 0.125, 1e4).unwrap();
    crate::provision(&mut f, store, 3, 600.0).unwrap();
    f.ecs_mut().resource_mut::<ColonyState>().ship_goods_owed = true;
    crate::land_missing_ship_goods(&mut f);
    assert_eq!(state(&f).stores.get(store).unwrap().lot(LotKey::Goods(Goods::Film)).map(|h| h.stock.qty()), Some(2.0));
    // A new colony that never landed (a store placed by hand) is owed nothing on load.
    let mut f = fauna(&w, FaunaConfig::default());
    let store = crate::place_store(&mut f, [1.0, 0.25, 1.0], 0.125, 1e4).unwrap();
    crate::land_missing_ship_goods(&mut f);
    assert_eq!(state(&f).stores.get(store).unwrap().lot(LotKey::Goods(Goods::Film)), None);
    // No colony yet: nothing is installed or granted.
    let mut f = Fauna::new(FaunaConfig::default());
    crate::land_missing_ship_goods(&mut f);
    assert!(f.ecs().get_resource::<ColonyState>().is_none());
}

#[test]
fn orders_replace_each_other_and_cancel_keeps_the_inputs() {
    let w = world(0.125);
    let mut f = fauna(&w, FaunaConfig::default());
    let grill = crate::place_building(&mut f, BuildingKind::Grill, [5, 1, 6], vec![], 0.0).unwrap();
    let store = crate::place_building(&mut f, BuildingKind::Store, [1, 1, 1], vec![], 10.0).unwrap();
    assert!(craft::keep(&mut f, store, 2).is_err(), "a store takes no order");
    assert!(craft::keep(&mut f, grill, 0).is_err(), "keep 0 is no order");
    assert!(craft::cancel(&mut f, grill).is_err(), "nothing to cancel");
    craft::order(&mut f, grill, 2).unwrap();
    craft::order(&mut f, grill, 3).unwrap();
    let o = state(&f).buildings.get(grill).unwrap().craft.clone();
    assert_eq!((o.remaining, o.count, o.keep, o.made), (3, 3, false, 0), "make 3 replaces make 2");
    craft::keep(&mut f, grill, 4).unwrap();
    let o = state(&f).buildings.get(grill).unwrap().craft.clone();
    assert_eq!((o.remaining, o.count, o.keep), (0, 4, true));
    {
        let mut s = f.ecs_mut().resource_mut::<ColonyState>();
        let id = s.ids.take();
        s.buildings.get_mut(grill).unwrap().craft.inputs.push(Held { id, stock: Stock::bio(crate::BioFood::Wood, Default::default()) });
    }
    craft::cancel(&mut f, grill).unwrap();
    let o = state(&f).buildings.get(grill).unwrap().craft.clone();
    assert!(!o.active() && !o.keep && o.count == 0);
    assert_eq!(o.inputs.len(), 1, "the inputs stay at the station");
    // An older save's order: only `remaining`.
    let old: craft::Order = serde_json::from_value(serde_json::json!({"remaining": 2, "inputs": []})).unwrap();
    assert!(old.active() && !old.keep);
    assert_eq!(old.n(), 2);
}

#[test]
fn a_keep_order_wants_work_while_the_stores_hold_fewer_than_n() {
    let w = world(0.125);
    let mut f = fauna(&w, FaunaConfig::default());
    let bench = crate::place_building(&mut f, BuildingKind::Workbench, [5, 1, 6], vec![], 0.0).unwrap();
    let store = crate::place_store(&mut f, [1.0, 0.25, 1.0], 0.125, 1e4).unwrap();
    craft::keep(&mut f, bench, 2).unwrap();
    let k = f.config().settlement;
    let wanted = |f: &Fauna| {
        let s = state(f);
        craft::wanted(&s, s.buildings.get(bench).unwrap(), &k)
    };
    assert!(wanted(&f));
    let spear = || Stock::Spears(vec![crate::stock::Spear { wood: Default::default(), stone: 1, parcels: vec![] }]);
    put(&mut f, store, spear());
    assert!(wanted(&f), "one of two");
    let rows = craft::rows(&f, &w.view());
    assert_eq!(rows[0].order.as_ref().unwrap().remaining, 1, "one short of two");
    put(&mut f, store, spear());
    assert!(!wanted(&f), "two of two: met");
    let rows = craft::rows(&f, &w.view());
    let o = rows[0].order.as_ref().unwrap();
    assert_eq!((o.mode.as_str(), o.count, o.remaining), ("keep", 2, 0));
    assert_eq!(rows[0].waiting, None, "a met order does not wait");
}

#[test]
fn the_crafting_rows_say_what_a_workbench_waits_for() {
    let w = world(0.125);
    let mut f = fauna(&w, FaunaConfig::default());
    let bench = crate::place_building(&mut f, BuildingKind::Workbench, [5, 1, 6], vec![], 0.0).unwrap();
    // An unbuilt grill is listed too.
    let grill = crate::place_building(&mut f, BuildingKind::Grill, [12, 1, 6], vec![SiteCell::new([12, 2, 6], Material::StoneWall, None)], 0.0).unwrap();
    let rows = craft::rows(&f, &w.view());
    assert_eq!(rows.iter().map(|r| (r.id, r.kind.as_str(), r.built)).collect::<Vec<_>>(), vec![(bench, "workbench", true), (grill, "grill", false)]);
    let spear = &rows[0].recipes[0];
    assert_eq!(spear.key, "spear");
    let k = f.config().settlement;
    assert!((spear.work_min - k.wood_meat.spear_s / 60.0).abs() < 1e-12);
    assert_eq!(spear.takes.iter().map(|t| (t.item.as_str(), t.unit.as_str())).collect::<Vec<_>>(), vec![("wood", "item"), ("stone", "cell")]);
    let meal = &rows[1].recipes[0];
    assert_eq!(meal.takes.iter().map(|t| (t.item.as_str(), t.unit.as_str())).collect::<Vec<_>>(), vec![("meat", "item"), ("wood", "item"), ("water", "l")]);
    assert!((meal.takes[2].amount - k.wood_meat.meal_water_m3 * 1000.0).abs() < 1e-12);
    assert!(rows[0].order.is_none() && rows[0].waiting.is_none() && rows[0].making.is_none());

    craft::order(&mut f, bench, 2).unwrap();
    // No store at all: nowhere for a spear to go.
    assert_eq!(craft::rows(&f, &w.view())[0].waiting.as_deref(), Some("store_full"));
    let store = crate::place_store(&mut f, [1.0, 0.25, 1.0], 0.125, 1e4).unwrap();
    assert_eq!(craft::rows(&f, &w.view())[0].waiting.as_deref(), Some("no_wood"));
    put(&mut f, store, Stock::bio(crate::BioFood::Wood, cubarium_voxel_flora::Taken { organic: 5.0, ..Default::default() }));
    assert_eq!(craft::rows(&f, &w.view())[0].waiting.as_deref(), Some("no_stone"));
    put(&mut f, store, Stock::cells(Material::Rock, 3));
    let row = &craft::rows(&f, &w.view())[0];
    assert_eq!(row.waiting.as_deref(), Some("nobody_free"));
    let o = row.order.as_ref().unwrap();
    assert_eq!((o.recipe.as_str(), o.mode.as_str(), o.count, o.made, o.remaining), ("spear", "make", 2, 0, 2));
}

#[test]
fn building_at_finds_cells_and_modelled_footprints() {
    let w = world(0.125);
    let mut f = fauna(&w, FaunaConfig::default());
    let cfg = f.config().clone();
    let bp = crate::blueprints::plan(&cfg, BuildingKind::Grill, [5, 1, 6], &w.view());
    let grill = crate::blueprints::place(&mut f, bp).unwrap();
    let store = crate::place_building(&mut f, BuildingKind::Store, [14, 1, 14], vec![], 10.0).unwrap();
    let s = state(&f);
    let at = |c: [i64; 3]| crate::query::building_at(&s, &cfg, w.config(), c);
    // A ring stone, the open hearth over the ground and the ground under it: the grill.
    for c in [[5, 2, 6], [7, 2, 8], [7, 1, 8], [9, 1, 10]] {
        let r = at(c).unwrap_or_else(|| panic!("{c:?} is the grill's"));
        assert_eq!((r.id, r.kind.as_str(), r.crafting, r.store), (grill, "grill", true, false));
    }
    assert!(at([10, 1, 6]).is_none() && at([7, 1, 11]).is_none() && at([7, 6, 8]).is_none(), "outside its footprint");
    let r = at([14, 1, 14]).unwrap();
    assert_eq!((r.id, r.kind.as_str(), r.crafting, r.store), (store, "store", false, true));
    // x wraps.
    assert_eq!(at([5 + 24, 2, 6]).map(|r| r.id), Some(grill));
    assert!(at([0, -1, 0]).is_none() && at([0, 99, 0]).is_none());
}
