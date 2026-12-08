//! BRUSH-REASON: an open, delivered order nobody takes carries the assignment pass's current
//! reason (`Designation::blocked`), cleared once a colonist takes it; a decline (danger) stays
//! in `refusals` and never sets `blocked`. Fixtures as in `colony_orders_indep.rs`.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{Blocked, DesignationKind, Refuse, Status};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Founder, OrderKnobs, Placed, SettlementConfig, Spot, Temperament};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, PlantPlaced, PlantStage, Site, Species};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
/// The dots these tests call normal (set on the knob, never read from its default).
const NORMAL: u8 = 3;
const LEVELS: u8 = 5;

fn flat_world(width: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width,
        height: 8,
        depth: DEPTH,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..width {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Order knobs chosen for these tests: five levels, normal 3, a fifth of the scale a dot, a
/// danger allowance an alert colonist's fear (½) is over at normal and under at normal + 1;
/// hunger and tiredness never in the way; no threat radius; drones at 1 m/s.
fn order_knobs() -> OrderKnobs {
    OrderKnobs {
        levels: LEVELS,
        normal: NORMAL,
        allow_per_dot: 0.2,
        danger_allow: 0.4,
        hunger_allow: 1.0,
        tired_allow: 1.0,
        danger_radius_m: 0.0,
        fled_memory_s: 0.0,
        drone_speed_mps: 1.0,
    }
}

/// Settlement knobs: no trip margin, quick gathering, no sleep trips; `orders` as given.
fn settlement(orders: OrderKnobs) -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.gather.wood_s_per_org = 0.1;
    k.sleep.go_below = 0.0;
    k.orders = orders;
    k
}

/// A static-schedule sim, `width` columns wide, of sated, controller-less, neutral colonists at
/// columns `at`.
fn colony_sim(width: u32, at: &[(u32, u32)], k: SettlementConfig) -> (Sim, Vec<u64>) {
    let world = flat_world(width);
    let flora = Flora::new(FloraConfig::default());
    let config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    let mut fauna = Fauna::new(config.clone());
    let mut ids = Vec::new();
    for &(x, z) in at {
        let spec = BodySpec { fullness: Some(1.0), ..BodySpec::default() };
        match fauna.place_body(&world, &flora, Founder::Browser, Spot::Face(Site { x, y: TOP, z }), spec) {
            Ok(Placed::Body { id, .. }) => ids.push(id),
            other => panic!("fixture: a sated body: {other:?}"),
        }
    }
    let doc = serde_json::to_value(&fauna).expect("the layer as a document");
    let mut fauna: Fauna = serde_json::from_value(doc).expect("the document reads");
    *fauna.config_mut() = config;
    let mut sim = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    for &id in &ids {
        sim.make_colonist(id).unwrap();
        sim.fauna_mut().body_mut(id).temperament = Temperament::NEUTRAL;
    }
    (sim, ids)
}

/// Column `(x, z)`'s centre on the ground's top face, metres.
fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

/// `organic` dead wood on site `(x, TOP, z)` and a gather order of it.
fn wood_order(sim: &mut Sim, x: u32, z: u32, organic: f64, dots: Option<u8>, instant: bool) -> u64 {
    let site = Site { x, y: TOP, z };
    let deposit = Deposit { kind: DepositKind::DeadWood, organic, mineral: organic * 0.01, energy: organic * 10.0 };
    assert!(sim.flora_mut().deposit_recycled(site, deposit), "fixture: wood on {site:?}");
    colony::offer(sim.fauna_mut(), DesignationKind::Gather { sites: vec![site] }, dots, instant).unwrap()
}

/// Colonist `id` kept alert (its fear reads ½), not fleeing: its own fear state.
fn frighten(sim: &mut Sim, id: u64) {
    sim.fauna_mut().body_mut(id).alert_ticks = 1_000_000;
}

fn designation(sim: &Sim, id: u64) -> colony::Designation {
    colony::state(sim.fauna()).designations.get(id).cloned().expect("the order")
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

/// A fell order with the only store at room 0 shows no_store_room while nobody takes it; once a
/// store with room appears a colonist takes it and the reason clears.
#[test]
fn a_fell_with_no_store_room_shows_it_and_clears_when_room_appears_and_it_is_taken() {
    let (mut sim, ids) = colony_sim(32, &[(6, 6)], settlement(order_knobs()));
    colony::place_store(sim.fauna_mut(), ground(2, 2), V, 0.0).unwrap();
    let site = Site { x: 10, y: TOP, z: 6 };
    let stand = match sim.edit(|e| e.place_plant(Species::Vaulttree, At::Face { x: site.x, y: site.y, z: site.z }, PlantStage::Mature)) {
        Ok(PlantPlaced::Stand { id }) => id,
        other => panic!("fixture: a stand: {other:?}"),
    };
    let d = colony::offer(sim.fauna_mut(), DesignationKind::Fell { stand, site }, None, true).unwrap();
    steps(&mut sim, 10);
    let o = designation(&sim, d);
    assert_eq!((o.status, o.blocked), (Status::Open, Some(Blocked::NoStoreRoom)), "{o:?}");
    colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).unwrap();
    steps(&mut sim, 5);
    let o = designation(&sim, d);
    assert_eq!(o.status, Status::Claimed(ids[0]), "{o:?}");
    assert_eq!(o.blocked, None, "taken: nothing blocks it");
}

/// With every colonist gone from the pass (none yet), a gather shows no_colonist_free; a
/// colonist made later takes it and the reason clears.
#[test]
fn no_colonist_shows_no_colonist_free_until_one_takes_it() {
    let (mut sim, _) = colony_sim(32, &[], settlement(order_knobs()));
    let d = wood_order(&mut sim, 8, 6, 1.0, None, true);
    steps(&mut sim, 5);
    assert_eq!(designation(&sim, d).blocked, Some(Blocked::NoColonistFree));
    let spec = BodySpec { fullness: Some(1.0), ..BodySpec::default() };
    let id = {
        let (world, flora, fauna) = (sim.world().clone(), sim.flora().clone(), sim.fauna_mut());
        match fauna.place_body(&world, &flora, Founder::Browser, Spot::Face(Site { x: 5, y: TOP, z: 6 }), spec) {
            Ok(Placed::Body { id, .. }) => id,
            other => panic!("fixture: a body: {other:?}"),
        }
    };
    sim.make_colonist(id).unwrap();
    sim.fauna_mut().body_mut(id).temperament = Temperament::NEUTRAL;
    steps(&mut sim, 5);
    let o = designation(&sim, d);
    assert_eq!(o.status, Status::Claimed(id), "{o:?}");
    assert_eq!(o.blocked, None);
}

/// A danger decline is a refusal, not an impossible order: `blocked` stays unset.
#[test]
fn a_danger_decline_stays_refused_and_sets_no_blocked() {
    let (mut sim, ids) = colony_sim(32, &[(4, 6)], settlement(order_knobs()));
    colony::place_store(sim.fauna_mut(), ground(20, 2), V, 100.0).unwrap();
    let d = wood_order(&mut sim, 8, 6, 1.0, None, true);
    frighten(&mut sim, ids[0]);
    steps(&mut sim, 10);
    let o = designation(&sim, d);
    assert_eq!(o.status, Status::Open);
    assert_eq!(o.refusals.iter().map(|r| (r.by, r.why)).collect::<Vec<_>>(), vec![(ids[0], Refuse::Danger)]);
    assert_eq!(o.blocked, None, "a refusal is not an impossible order");
}
