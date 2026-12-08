//! LANDING-PROVISIONS (the implementer's focused checks; an independent test pass follows).
//! - **Provisions**: a landing's store holds `landing.provisions_days` world days of the party's
//!   meat, sized from the colonist's awake upkeep at its gut's meat yield, at most the store's
//!   room, booked `landed_in`; the colony's books close with the import.
//! - **Hungry colonists eat it** from the store.
//! - **The trap fix**: hungry with no food in any store, a colonist takes an open hunt or
//!   butcher order (food work) instead of idling, even with a hunger allowance of 0; with only
//!   other work open (a dead-wood gather) it waits, and a sated colonist takes that work.
//!
//! Tiny flat dry worlds, the day clock off, real colonists; every knob a test relies on is set
//! here.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, BioFood, DesignationKind, JobKind, LotKey};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Food, Founder, Placed, Temperament};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.25;
const TOP: u32 = 2;
const DAY_MIN: f64 = 120.0;

fn flat_world() -> World {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, length_min: DAY_MIN, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: 32, height: 8, depth: 12, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..12 {
        for x in 0..32 {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Knobs: provisions of `days`, no automatic scavenge order, no sleep trips, no trip margin, every
/// offer allowance named.
fn config(days: f64, hunger_allow: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let k = &mut c.settlement;
    k.landing.provisions_days = days;
    k.wood_meat.scavenge_radius_m = 0.0;
    k.sleep.go_below = 0.0;
    k.trip_margin = 0.0;
    k.gather.wood_s_per_org = 0.1;
    k.orders.danger_allow = 0.25;
    k.orders.danger_radius_m = 0.0;
    k.orders.hunger_allow = hunger_allow;
    k.orders.tired_allow = 1.0;
    c
}

fn sim_with(c: FaunaConfig) -> Sim {
    let mut flora = FloraConfig::default();
    flora.carrion_decomposition = 0.0;
    Sim::new(flat_world(), Flora::new(flora), Fauna::new(c), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn meat(sim: &Sim, store: u64) -> f64 {
    colony::state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(BioFood::Meat))).map_or(0.0, |h| h.stock.qty())
}

/// A hungry colonist at column `(x, 6)`: its reserve low, its stomach empty, its latch on.
fn hungry(sim: &mut Sim, x: u32) -> u64 {
    let me = sim.spawn_colonist_arriving(At::Face { x, y: TOP, z: 6 }, 0.0, 0.3, 0.0).expect("a colonist");
    let mut b = sim.fauna_mut().body_mut(me);
    b.temperament = Temperament::NEUTRAL;
    b.eating = true;
    me
}

fn job(sim: &Sim, id: u64) -> colony::Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

fn grazer(sim: &mut Sim, x: u32) -> u64 {
    match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x, y: TOP, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("a grazer: {other:?}"),
    }
}

/// The colony's books against what it holds, and every layer's residual: all close.
fn books_close(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    for (what, v) in [("colony", r.colony), ("fauna", r.fauna), ("flora", r.flora)] {
        assert!(v.iter().all(|x| x.abs() < 1e-9), "{what} residual {v:?}");
    }
    let held = colony::holdings(sim.fauna(), sim.flora().config()).taken;
    let want = colony::ledger(sim.fauna()).expected();
    assert!((held.organic - want.organic).abs() < 1e-9 && (held.mineral - want.mineral).abs() < 1e-9 && (held.energy - want.energy).abs() < 1e-6, "held {held:?} against the books {want:?}");
}

/// **A landing's store holds the party's provisions, booked as an import.** Three colonists,
/// 1.5 days of a 120-minute day: the colonist's awake upkeep (`maintenance_per_s × body_max`)
/// over 1.5 × 7200 s at its meat yield, times 3, is the meat lot and `landed_in`; nothing is a
/// dev grant, and the books close.
#[test]
fn a_landing_stores_its_partys_provisions_booked_landed_in() {
    let mut sim = sim_with(config(1.5, 1.0));
    let store = colony::place_store(sim.fauna_mut(), ground(6, 6), V, 1e6).unwrap();
    let phys = *sim.fauna().config().founder(Founder::Colonist);
    let per_day = phys.core.maintenance_per_s * phys.core.body_max * (DAY_MIN * 60.0) / phys.yield_by_food[Food::Carrion.index()];
    let want = per_day * 1.5 * 3.0;
    assert!(want > 0.0, "fixture: a positive need");
    let got = sim.provision_landing(store, 3).unwrap();
    assert!((got.organic - want).abs() < 1e-9 * want, "{} against {want}", got.organic);
    assert!((meat(&sim, store) - want).abs() < 1e-9 * want, "the store's meat lot");
    let l = colony::ledger(sim.fauna());
    assert_eq!(l.landed_in, got, "booked landed_in");
    assert_eq!(l.granted_in.organic, 0.0, "not a dev grant");
    assert!(got.mineral > 0.0 && got.energy > 0.0, "meat carries mineral and energy: {got:?}");
    books_close(&sim);
}

/// **Provisions never overfill the store**: a store with room for 0.5 kg holds 0.5 kg.
#[test]
fn provisions_stop_at_the_stores_room() {
    let mut sim = sim_with(config(1.5, 1.0));
    let store = colony::place_store(sim.fauna_mut(), ground(6, 6), V, 0.5).unwrap();
    let got = sim.provision_landing(store, 3).unwrap();
    assert!((got.organic - 0.5).abs() < 1e-9, "{got:?}");
    assert!((meat(&sim, store) - 0.5).abs() < 1e-9);
    books_close(&sim);
}

/// **Hungry colonists eat the provisions** from the store at their feet: they take eat jobs,
/// the meat lot falls, `eaten_out` rises by what left it, and the books close.
#[test]
fn hungry_colonists_eat_the_landing_provisions() {
    let mut sim = sim_with(config(1.5, 1.0));
    let ids = [hungry(&mut sim, 6), hungry(&mut sim, 8)];
    let store = colony::place_store(sim.fauna_mut(), ground(7, 6), V, 1e6).unwrap();
    sim.provision_landing(store, 2).unwrap();
    let before = meat(&sim, store);
    let mut ate = [false; 2];
    for _ in 0..600 {
        sim.step();
        for (k, id) in ids.iter().enumerate() {
            ate[k] |= job(&sim, *id).kind == JobKind::Eat;
        }
        if ate.iter().all(|a| *a) && colony::ledger(sim.fauna()).eaten_out.organic > 0.0 {
            break;
        }
    }
    assert!(ate.iter().all(|a| *a), "each hungry colonist took an eat job");
    let eaten = colony::ledger(sim.fauna()).eaten_out.organic;
    assert!(eaten > 0.0, "they ate");
    assert!((before - meat(&sim, store) - eaten).abs() < 1e-9, "what left the store is what they ate");
    books_close(&sim);
}

/// A hungry colonist at (6, 6), an empty store (no provisions) at (3, 6): a colony with no food.
fn no_food(hunger_allow: f64) -> (Sim, u64) {
    let mut sim = sim_with(config(0.0, hunger_allow));
    let me = hungry(&mut sim, 6);
    let store = colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).unwrap();
    assert_eq!(sim.provision_landing(store, 1).unwrap().organic, 0.0, "fixture: no provisions");
    (sim, me)
}

fn taken_within(sim: &mut Sim, me: u64, d: u64, ticks: u32) -> bool {
    for _ in 0..ticks {
        sim.step();
        if job(sim, me).designation == Some(d) {
            return true;
        }
    }
    false
}

/// **The trap fix, a hunt**: hungry with no food stored, it takes the open hunt of a grazer (not
/// a threat to it), its hunger allowance 0 notwithstanding.
#[test]
fn a_hungry_colonist_with_no_food_takes_a_hunt() {
    let (mut sim, me) = no_food(0.0);
    // Keep the quarry within the hunter's physical ability in this fixture.
    sim.fauna_mut().config_mut().settlement.wood_meat.strike.power = 0.5;
    let prey = grazer(&mut sim, 12);
    let d = colony::offer(sim.fauna_mut(), DesignationKind::Hunt { animal: prey }, None, true).unwrap();
    assert!(taken_within(&mut sim, me, d, 20), "the hunt is taken: job {:?}", job(&sim, me));
    assert_eq!(job(&sim, me).kind, JobKind::Hunt);
}

/// **The trap fix, a butcher**: hungry with no food stored, it takes the open butcher order on a
/// dead body (REMAINS: its record).
#[test]
fn a_hungry_colonist_with_no_food_takes_a_butcher_order() {
    let (mut sim, me) = no_food(0.0);
    let site = Site { x: 12, y: TOP, z: 6 };
    let v = sim.world().config().voxel_m;
    let remains = sim.fauna_mut().lay_remains(site, Founder::Browser, 50.0, 0.0, v).expect("a body is laid");
    let d = colony::offer(sim.fauna_mut(), DesignationKind::Butcher { remains, site }, None, true).unwrap();
    assert!(taken_within(&mut sim, me, d, 20), "the butcher order is taken: job {:?}", job(&sim, me));
    assert_eq!(job(&sim, me).kind, JobKind::Butcher);
}

/// **Other work stays closed to the hungry**: with only a dead-wood gather open (hunger
/// allowance 1, so no offer rule refuses it), a hungry colonist with no food waits; a sated
/// colonist in the same scene takes the order.
#[test]
fn a_hungry_colonist_with_no_food_leaves_other_work() {
    let (mut sim, me) = no_food(1.0);
    let site = Site { x: 10, y: TOP, z: 6 };
    assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 10.0 }));
    let d = colony::offer(sim.fauna_mut(), DesignationKind::Gather { sites: vec![site] }, None, true).unwrap();
    for _ in 0..20 {
        sim.step();
        assert_ne!(job(&sim, me).designation, Some(d), "a hungry colonist leaves the wood");
    }
    assert!(sim.fauna().view().animal(me).is_some_and(|a| a.eating), "fixture: still hungry");
    let sated = sim.spawn_colonist(At::Face { x: 14, y: TOP, z: 6 }, 0.0).expect("a sated colonist");
    sim.fauna_mut().body_mut(sated).temperament = Temperament::NEUTRAL;
    assert!(taken_within(&mut sim, sated, d, 20), "a sated colonist takes it: job {:?}", job(&sim, sated));
}
