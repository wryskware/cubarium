//! NO-WILD-CARRION (independent tests; Wrysk 2026-10-24: "they shouldnt be eating rotting
//! food... most meat that they eat should really be from hunting"). On the real sim path, with
//! the shipped colonist:
//!
//! - a hungry colonist with a carcass at its feet and no store food never bites it by its own
//!   rules, whether a colony manages it (an empty store: the colony leaves it idle so its body
//!   forages) or not (a bare colonist body) — and the same scene with the ground-carrion switch
//!   on does bite, so the scene can feed;
//! - meat the colony feeds it from a store still reaches its gut's carrion pool, while the
//!   carcass beside it stays whole;
//! - it still picks fruit by its own rules.
//!
//! The colony's own scavenge pass is set off (`scavenge_radius_m` 0) and carrion does not rot
//! (`carrion_decomposition` 0), so a ground pool changes only by a bite. Tiny flat worlds.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, place_store, state, BioFood, Dest, Job, LotKey, Phase, Stock};
use cubarium_voxel_fauna::{Activity, BodySpec, Fauna, FaunaConfig, Food, Founder, Placed, Spot};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Species, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

const TOP: u32 = 2;
const V: f64 = 0.25;
const W: u32 = 32;
const D: u32 = 12;
/// The colonist's column.
const AT: (u32, u32) = (12, 6);
/// Carcass cells this far around the colonist's column, every way.
const R: u32 = 3;

fn flat_world(day: cubarium_voxel::weather::DayClock) -> World {
    let mut world = World::empty(VoxelConfig { width: W, height: 12, depth: D, voxel_m: V, seed: 7, day, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn clock_off() -> cubarium_voxel::weather::DayClock {
    cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() }
}

/// The shipped config with the colony's scavenge pass off and the colonist awake at every
/// hour (a resting body does not feed; its rhythm is not under test); `ground_carrion`
/// overrides the colonist's switch (`None`: as shipped).
fn config(ground_carrion: Option<bool>) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.settlement.wood_meat.scavenge_radius_m = 0.0;
    c.founders[Founder::Colonist.index()].active = Activity::Always;
    if let Some(on) = ground_carrion {
        c.founders[Founder::Colonist.index()].scavenge_carrion = on;
    }
    c
}

fn still_carrion() -> FloraConfig {
    let mut fc = FloraConfig::default();
    fc.carrion_decomposition = 0.0;
    fc
}

/// A sim whose bodies are driven by their lineages' heuristics, as the app's are.
fn sim_of(world: World, flora: Flora, mut fauna: Fauna) -> Sim {
    cubarium_voxel_sim::habitat::install_heuristics(&mut fauna);
    Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn near_sites() -> impl Iterator<Item = Site> {
    (AT.1 - R..=AT.1 + R).flat_map(|z| (AT.0 - R..=AT.0 + R).map(move |x| Site { x, y: TOP, z }))
}

/// A frondgrazer carcass (REMAINS: a dead body's record) on every face within `R` of the
/// colonist.
fn lay_carcasses(sim: &mut Sim) {
    for s in near_sites() {
        assert!(sim.fauna_mut().lay_remains(s, Founder::Browser, 1.0, 0.0, V).is_some());
    }
}

/// The carrion around the colonist: on the ground near it and on every dead body.
fn ground_carrion(sim: &Sim) -> f64 {
    let fv = sim.flora().view();
    let ground: f64 = near_sites().filter_map(|s| fv.ground_at(s)).map(|g| g.carrion).sum();
    ground + sim.fauna().view().remains.iter().map(|r| r.held.organic).sum::<f64>()
}

fn colonist_bites(sim: &Sim, food: Food) -> u64 {
    sim.fauna().view().ledger.bites_by_founder_food[Founder::Colonist.index()][food.index()]
}

fn gut_carrion(sim: &Sim, id: u64) -> f64 {
    sim.fauna().view().animal(id).expect("the colonist lives").stomach.pools[Food::Carrion.index()].organic
}

/// A hungry colonist (reserve low, stomach empty) at `AT`: spawned into the colony with an
/// empty store at its feet, or (`managed` false) a bare colonist body driven by its lineage's
/// heuristic that no colony knows.
fn hungry_colonist(config: FaunaConfig, managed: bool) -> (Sim, u64, Option<u64>) {
    let world = flat_world(clock_off());
    let flora = Flora::new(still_carrion());
    let at = At::Face { x: AT.0, y: TOP, z: AT.1 };
    if managed {
        let mut sim = sim_of(world, flora, Fauna::new(config));
        let me = sim.spawn_colonist_arriving(at, 0.0, 0.3, 0.0).expect("a colonist");
        let store = place_store(sim.fauna_mut(), ground(AT.0, AT.1), V, 1e6).expect("an empty store");
        assert!(colony::colonist(sim.fauna(), me).is_some(), "fixture: the colony manages it");
        (sim, me, Some(store))
    } else {
        let mut fauna = Fauna::new(config);
        let spec = BodySpec { fullness: Some(0.3), stomach: Some(0.0), ..BodySpec::default() };
        let me = match fauna.place_body(&world, &flora, Founder::Colonist, Spot::Face(Site { x: AT.0, y: TOP, z: AT.1 }), spec) {
            Ok(Placed::Body { id, .. }) => id,
            other => panic!("fixture: a colonist body: {other:?}"),
        };
        let teachers = fauna.config().teachers;
        assert!(fauna.set_controller(me, cubarium_voxel_fauna::heuristic(Founder::Colonist, teachers)));
        let sim = sim_of(world, flora, fauna);
        assert!(colony::colonist(sim.fauna(), me).is_none(), "fixture: no colony manages it");
        (sim, me, None)
    }
}

/// Steps the hungry colonist among the carcasses: (its carrion bites, ground carrion lost).
fn among_carcasses(config: FaunaConfig, managed: bool) -> (u64, f64) {
    let (mut sim, me, _) = hungry_colonist(config, managed);
    lay_carcasses(&mut sim);
    let before = ground_carrion(&sim);
    for _ in 0..200 {
        sim.fauna_mut().body_mut(me).eating = true;
        sim.step();
        if colonist_bites(&sim, Food::Carrion) > 0 {
            break;
        }
    }
    assert!(sim.fauna().view().animal(me).is_some(), "fixture: the colonist lives");
    (colonist_bites(&sim, Food::Carrion), before - ground_carrion(&sim))
}

#[test]
fn a_hungry_colonist_never_eats_the_carcass_at_its_feet_managed_or_not() {
    for managed in [true, false] {
        let (bites, lost) = among_carcasses(config(Some(true)), managed);
        assert!(bites > 0 && lost > 0.0, "fixture (managed {managed}): with ground carrion on, the same scene feeds it (bites {bites}, lost {lost})");
        let (bites, lost) = among_carcasses(config(None), managed);
        assert_eq!(bites, 0, "managed {managed}: the shipped colonist bites no carcass");
        assert_eq!(lost, 0.0, "managed {managed}: the carcass pools are untouched");
    }
}

/// **Stored meat still feeds it.** The shipped colonist, hungry, carcasses all round it, hauls a
/// meat lot into the store at its feet: the meat goes into its gut's carrion pool, the lot loses
/// what the colony booked eaten, and no carcass is touched — then or after the store runs dry
/// with it still hungry.
#[test]
fn a_hungry_colonist_eats_store_meat_and_leaves_the_carcasses_beside_it() {
    let (mut sim, me, store) = hungry_colonist(config(None), true);
    let store = store.expect("the store");
    lay_carcasses(&mut sim);
    let ground0 = ground_carrion(&sim);
    let gut0 = gut_carrion(&sim, me);
    let meat = 0.05;
    let sid = colony::give_carry(sim.fauna_mut(), me, Stock::bio(BioFood::Meat, Taken { organic: meat, mineral: 0.001, energy: 0.5 })).unwrap();
    sim.set_colonist_job(me, Job::haul(sid, Dest::Store(store)).at(Phase::Deliver, 0)).unwrap();
    let lot = |sim: &Sim| state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(BioFood::Meat))).map_or(0.0, |h| h.stock.qty());
    let mut stored: f64 = 0.0;
    for _ in 0..200 {
        sim.fauna_mut().body_mut(me).eating = true;
        sim.step();
        stored = stored.max(lot(&sim));
    }
    assert!(stored >= meat * (1.0 - 1e-12), "fixture: the meat was stored ({stored})");
    let eaten = colony::ledger(sim.fauna()).eaten_out.organic;
    assert!(eaten > 0.0, "it ate from the store");
    assert!(gut_carrion(&sim, me) > gut0, "the meat went into its gut's carrion pool");
    assert!((lot(&sim) - (meat - eaten)).abs() <= 1e-12, "the lot lost what was eaten ({} left, {eaten} eaten)", lot(&sim));
    assert_eq!(colonist_bites(&sim, Food::Carrion), 0, "no bite of ground carrion");
    assert_eq!(ground_carrion(&sim), ground0, "the carcasses are untouched");
}

/// **It still forages fruit.** The shipped colonist, hungry, with no store, one cell west of a
/// lanternberry hanging fruit at noon: its own rules eat fruit, and the stand's crop is what
/// went.
#[test]
fn a_hungry_colonist_picks_fruit_by_its_own_rules() {
    let mut world = flat_world(cubarium_voxel::weather::DayClock { start_hour: 12.0, ..Default::default() });
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: fc * cap });
            }
        }
    }
    let mut c = still_carrion();
    c.step_every = 1;
    let l = &mut c.lanternberry;
    l.flower_s = 0.0;
    l.fruit_per_s = 1e-3;
    l.fruit_cap = 2e-3;
    l.fruit_drop_s = 1e9;
    l.fruit_rest_s = 0.0;
    l.fruit_mineral_fraction = 0.01;
    l.propagule_rate = 0.0;
    l.transpiration_m_per_s = 0.0;
    // Its root box reads dry here (moisture 0) and water is not this test's question: water
    // never limits the set (FRUIT-RAIN off).
    l.fruit_dry_water = 0.0;
    l.fruit_wet_water = 0.0;
    let mut flora = Flora::new(c);
    let (sx, sz) = (AT.0 + 1, AT.1);
    let wood = flora.config().lanternberry.wood_max;
    assert!(flora.apply(&world, cubarium_voxel_flora::Command::Seed { x: i64::from(sx), z: sz, species: Species::Lanternberry, wood }));
    let site = Site { x: sx, y: TOP, z: sz };
    for _ in 0..2000 {
        if flora.view().stand_at(site).is_some_and(|s| s.fruit >= 2e-3 - 1e-12) {
            break;
        }
        flora.step(&mut world);
    }
    let crop = flora.view().stand_at(site).expect("fixture: the bush lives").fruit;
    assert!(crop >= 1.5e-3, "fixture: a crop hangs ({crop})");
    let mut sim = sim_of(world, flora, Fauna::new(config(None)));
    let me = sim.spawn_colonist_arriving(At::Face { x: AT.0, y: TOP, z: AT.1 }, 0.0, 0.3, 0.0).expect("a colonist");
    let mut ate = false;
    for _ in 0..400 {
        sim.fauna_mut().body_mut(me).eating = true;
        sim.step();
        if sim.fauna().view().ledger.eaten_by_founder_food[Founder::Colonist.index()][Food::Fruit.index()] > 0.0 {
            ate = true;
            break;
        }
    }
    assert!(ate, "a hungry colonist beside a fruiting stand eats its fruit");
    let left = sim.flora().view().stand_at(site).expect("the bush").fruit;
    assert!(left < crop, "the stand's crop went down ({crop} -> {left})");
}
