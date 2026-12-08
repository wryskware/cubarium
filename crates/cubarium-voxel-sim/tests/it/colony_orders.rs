//! ORDERS-SIM-A: orders are offers (priority dots, take or refuse), drone delivery, and the four
//! "why not" states. The implementer's focused checks; an independent test-author pass follows.
//!
//! Tiny flat dry worlds on the static schedule, controller-less colonists, a dead-wood gather as
//! the order, explicit knobs: every allowance a test relies on is set here, never read from the
//! defaults.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{Delivery, DesignationKind, Interrupt, Refuse, Status, Undelivered};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig, Spot, Temperament};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
/// The dots the tests call normal (the knob is set to it).
const NORMAL: u8 = 3;

fn flat_world(width: u32) -> World {
    flat_world_under(width, cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() })
}

fn flat_world_under(width: u32, day: cubarium_voxel::weather::DayClock) -> World {
    let mut world = World::empty(VoxelConfig { width, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..width {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Knobs: no trip margin, quick work, no sleep trips; offers with five levels, normal 3, every
/// allowance named; drones at 1 m/s.
fn knobs() -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.gather.wood_s_per_org = 0.1;
    k.sleep.go_below = 0.0;
    let o = &mut k.orders;
    o.levels = 5;
    o.normal = NORMAL;
    o.allow_per_dot = 0.5;
    o.danger_allow = 0.25;
    o.hunger_allow = 1.0;
    o.tired_allow = 1.0;
    o.danger_radius_m = 0.0;
    o.drone_speed_mps = 1.0;
    k
}

/// A static-schedule sim of sated, controller-less colonists at columns `(x, z)`, each with a
/// neutral temperament (the dials' effect is not under test here).
fn colony_sim(at: &[(u32, u32)], k: SettlementConfig) -> (Sim, Vec<u64>) {
    let world = flat_world(32);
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

/// Dead wood on site `(x, TOP, z)` and a gather order of it; `instant` places it with no drone.
fn wood_order(sim: &mut Sim, x: u32, z: u32, dots: Option<u8>, instant: bool) -> u64 {
    let site = Site { x, y: TOP, z };
    assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 10.0 }));
    colony::offer(sim.fauna_mut(), DesignationKind::Gather { sites: vec![site] }, dots, instant).unwrap()
}

/// Colonist `id` frightened: kept alert (its fear reads ½), not fleeing.
fn frighten(sim: &mut Sim, id: u64) {
    sim.fauna_mut().body_mut(id).alert_ticks = 1_000_000;
}

fn designation(sim: &Sim, id: u64) -> colony::Designation {
    colony::state(sim.fauna()).designations.get(id).cloned().expect("the order")
}

fn works(sim: &Sim, colonist: u64) -> Option<u64> {
    colony::colonist(sim.fauna(), colonist).and_then(|c| c.1.designation)
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

/// **A normal offer is taken as before offers**: a fed, unafraid colonist takes the nearest
/// order at normal dots, and no refusal is kept.
#[test]
fn a_fed_unafraid_colonist_takes_a_normal_offer() {
    let (mut sim, ids) = colony_sim(&[(6, 6)], knobs());
    colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
    let d = wood_order(&mut sim, 10, 6, None, true);
    assert_eq!(designation(&sim, d).priority, NORMAL, "an order gets the normal dots");
    steps(&mut sim, 3);
    assert_eq!(works(&sim, ids[0]), Some(d), "taken");
    assert_eq!(designation(&sim, d).status, Status::Claimed(ids[0]));
    assert!(designation(&sim, d).refusals.is_empty());
}

/// **A frightened colonist refuses a normal offer and takes it at more dots**: its fear (½)
/// is over the normal danger allowance (0.25) and under one dot more (0.75). The refusal names
/// danger and its tick; raising the dots, the same colonist takes it and its refusal goes.
#[test]
fn a_frightened_colonist_refuses_a_normal_offer_and_takes_a_higher_one() {
    let (mut sim, ids) = colony_sim(&[(6, 6)], knobs());
    let me = ids[0];
    colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
    let d = wood_order(&mut sim, 10, 6, None, true);
    frighten(&mut sim, me);
    steps(&mut sim, 3);
    assert_eq!(colony::colonist(sim.fauna(), me).unwrap().3.fear, 0.5, "fixture: an alert colonist's fear");
    assert_eq!(works(&sim, me), None, "refused at normal dots");
    let o = designation(&sim, d);
    assert_eq!(o.status, Status::Open, "the order stays open");
    assert_eq!(o.refusals.len(), 1);
    assert_eq!((o.refusals[0].by, o.refusals[0].why), (me, Refuse::Danger));
    assert!(o.refusals[0].since <= o.refusals[0].last && o.refusals[0].last <= sim.world().tick());
    assert_eq!(colony::set_priority(sim.fauna_mut(), d, NORMAL + 1).unwrap(), NORMAL + 1);
    steps(&mut sim, 2);
    assert_eq!(works(&sim, me), Some(d), "taken at one dot more");
    assert!(designation(&sim, d).refusals.is_empty(), "its refusal is over once it takes the order");
}

/// **A hungry colonist refuses a normal offer and takes a higher one**: the hunger allowance is
/// set just under its own reading (its latch off), one dot buys more than the gap.
#[test]
fn a_hungry_colonist_refuses_a_normal_offer_and_takes_a_higher_one() {
    let (mut sim, ids) = colony_sim(&[(6, 6)], knobs());
    let me = ids[0];
    colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
    // Half its reserve gone, its stomach full: hungry by its reading, its eating latch off.
    let half = sim.fauna().view().animal(me).unwrap().reserve * 0.5;
    sim.fauna_mut().body_mut(me).reserve = half;
    steps(&mut sim, 1);
    let hunger = colony::colonist(sim.fauna(), me).unwrap().3.hunger;
    assert!(hunger > 0.1 && !sim.fauna().view().animal(me).unwrap().eating, "fixture: hungry ({hunger}), latch off");
    {
        let o = &mut sim.fauna_mut().config_mut().settlement.orders;
        o.hunger_allow = hunger - 0.1;
        o.allow_per_dot = 0.2;
    }
    let d = wood_order(&mut sim, 10, 6, None, true);
    steps(&mut sim, 2);
    assert_eq!(works(&sim, me), None, "refused at normal dots");
    let o = designation(&sim, d);
    assert_eq!(o.refusals.iter().map(|r| (r.by, r.why)).collect::<Vec<_>>(), vec![(me, Refuse::Hunger)]);
    colony::set_priority(sim.fauna_mut(), d, NORMAL + 1).unwrap();
    steps(&mut sim, 2);
    assert_eq!(works(&sim, me), Some(d), "taken at one dot more");
}

/// **A refused order goes to another colonist, and the refuser takes other work**: the nearer
/// colonist (frightened) refuses the normal order next to it and takes a five-dot order farther
/// off; the calm colonist takes the normal one.
#[test]
fn a_refused_order_goes_to_another_and_the_refuser_works_elsewhere() {
    let (mut sim, ids) = colony_sim(&[(6, 6), (20, 6)], knobs());
    let (shy, calm) = (ids[0], ids[1]);
    assert!(shy < calm, "fixture: the frightened colonist is weighed first");
    colony::place_store(sim.fauna_mut(), ground(14, 3), V, 100.0).unwrap();
    let near = wood_order(&mut sim, 8, 6, None, true);
    let far = wood_order(&mut sim, 12, 9, Some(5), true);
    frighten(&mut sim, shy);
    steps(&mut sim, 3);
    assert_eq!(works(&sim, shy), Some(far), "it takes the order whose dots buy its fear");
    assert_eq!(works(&sim, calm), Some(near), "the refused order goes to the other colonist");
    let o = designation(&sim, near);
    assert_eq!(o.refusals.iter().map(|r| (r.by, r.why)).collect::<Vec<_>>(), vec![(shy, Refuse::Danger)]);
}

/// **An order opens only when its drone arrives**: from the first store 2 m away at 1 m/s, it
/// arrives 40 ticks after it was placed (2 s at 20 Hz); before then nobody takes it and the
/// query reads not delivered, en route, with that tick. With no store, it is never delivered.
#[test]
fn an_order_opens_only_after_its_drone_arrives() {
    let (mut sim, ids) = colony_sim(&[(6, 6)], knobs());
    let me = ids[0];
    let site = Site { x: 10, y: TOP, z: 6 };
    let centre = [(f64::from(site.x) + 0.5) * V, (f64::from(site.y) + 0.5) * V, (f64::from(site.z) + 0.5) * V];
    colony::place_store(sim.fauna_mut(), [centre[0] - 2.0, centre[1], centre[2]], V, 100.0).unwrap();
    let placed = sim.world().tick();
    let d = wood_order(&mut sim, site.x, site.z, None, false);
    let eta = placed + 40;
    assert_eq!(designation(&sim, d).delivery, Delivery::Drone { eta });
    while sim.world().tick() + 1 < eta {
        sim.step();
        assert_eq!(works(&sim, me), None, "tick {}: not delivered, not taken", sim.world().tick());
        let row = colony::query::not_delivered(&designation(&sim, d), sim.world().tick()).expect("not delivered");
        assert_eq!((row.reason.as_str(), row.eta_tick), ("en_route", Some(eta)));
    }
    steps(&mut sim, 3);
    assert!(sim.world().tick() > eta);
    assert_eq!(colony::query::not_delivered(&designation(&sim, d), sim.world().tick()), None);
    assert_eq!(works(&sim, me), Some(d), "taken once delivered");

    let (mut sim, ids) = colony_sim(&[(6, 6)], knobs());
    let d = wood_order(&mut sim, 10, 6, None, false);
    assert_eq!(designation(&sim, d).delivery, Delivery::Failed(Undelivered::NoDroneOrigin));
    steps(&mut sim, 5);
    assert_eq!(works(&sim, ids[0]), None, "a drone with no origin never delivers");
    assert_eq!(colony::query::not_delivered(&designation(&sim, d), sim.world().tick()).map(|r| r.reason), Some("no_drone_origin".into()));
}

/// **An interrupted job reports its cause**: a colonist gathering an order whose body wants food
/// once it has delivered (its stomach emptied while it carries; its own latch on) lets the order
/// go, and the order reads interrupted (ate) by it, open again; taken again, the interruption is
/// over.
#[test]
fn an_interrupted_job_reports_its_cause_until_retaken() {
    let (mut sim, ids) = colony_sim(&[(6, 6)], knobs());
    let me = ids[0];
    colony::place_store(sim.fauna_mut(), ground(14, 6), V, 1000.0).unwrap();
    let site = Site { x: 10, y: TOP, z: 6 };
    // More wood than one load: the order has work left when its colonist lets it go.
    assert!(sim.flora_mut().deposit_recycled(site, Deposit { kind: DepositKind::DeadWood, organic: 1e4, mineral: 0.1, energy: 1e5 }));
    let d = colony::offer(sim.fauna_mut(), DesignationKind::Gather { sites: vec![site] }, None, true).unwrap();
    let mut emptied = false;
    for _ in 0..2000 {
        sim.step();
        let (_, job, carry, _) = colony::colonist(sim.fauna(), me).unwrap();
        if !emptied && carry.load.is_some() && job.designation == Some(d) {
            assert!(sim.fauna_mut().set_arrival_stomach(me, 0.0));
            sim.fauna_mut().body_mut(me).eating = true;
            emptied = true;
        }
        if emptied && job.designation.is_none() {
            break;
        }
    }
    assert!(emptied, "fixture: the colonist carried a load of the order");
    assert_eq!(works(&sim, me), None, "it let the order go");
    let o = designation(&sim, d);
    assert_eq!(o.status, Status::Open);
    let i = o.interrupted.expect("interrupted");
    assert_eq!((i.by, i.cause), (me, Interrupt::Ate));
    let (row, _) = colony::query::colonist_offers(&colony::state(sim.fauna()), me);
    assert_eq!(row.map(|r| (r.designation, r.cause)), Some((d, "ate".to_string())), "the colonist's row names it");
    // Fed again, it takes the order again: the interruption is over.
    assert!(sim.fauna_mut().set_arrival_stomach(me, 1.0));
    sim.fauna_mut().body_mut(me).eating = false;
    for _ in 0..20 {
        sim.step();
        if works(&sim, me) == Some(d) {
            break;
        }
    }
    assert_eq!(works(&sim, me), Some(d), "fixture: retaken");
    assert_eq!(designation(&sim, d).interrupted, None, "retaken: no longer interrupted");
}

/// HUNT-DANGER: a real colonist (its own lineage) at column (6, 6) with a store on its
/// ground, a Veilhound at (20, 6) and a grazer at (10, 6), neither driven. The day clock runs
/// from noon over a long day and the Veilhound's lineage is set nocturnal with no window, so
/// it sleeps there. With `danger_radius_m` 0 (the knobs) no sensed threat weighs: what weighs
/// is the quarry alone.
fn hunt_scene() -> (Sim, u64, u64, u64) {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Cycle, length_min: 1e6, start_hour: 12.0, ..Default::default() };
    let world = flat_world_under(32, day);
    let mut config = FaunaConfig { settlement: knobs(), ..FaunaConfig::default() };
    // Keep the quarry within the hunter's physical ability in this fixture.
    config.settlement.wood_meat.strike.power = 0.5;
    let vh = &mut config.founders[Founder::Chorister.index()];
    vh.active = cubarium_voxel_fauna::Activity::Nocturnal;
    vh.active_window = cubarium_voxel_fauna::ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    let me = sim.spawn_colonist(cubarium_voxel_sim::edit::At::Face { x: 6, y: TOP, z: 6 }, 0.0).expect("a colonist");
    sim.fauna_mut().body_mut(me).temperament = Temperament::NEUTRAL;
    colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).unwrap();
    let place = |sim: &mut Sim, founder: Founder, x: u32| match sim.edit(|e| {
        e.place_animal(founder, cubarium_voxel_sim::edit::At::Face { x, y: TOP, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })
    }) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("{founder:?}: {other:?}"),
    };
    let hound = place(&mut sim, Founder::Chorister, 20);
    let grazer = place(&mut sim, Founder::Browser, 10);
    (sim, me, hound, grazer)
}

/// Whether body `id` rests.
fn rests(sim: &Sim, id: u64) -> bool {
    sim.fauna().view().animals.iter().find(|a| a.id == id).is_some_and(|a| a.rest.is_some())
}

/// **A hunt on a sleeping predator of colonists weighs as danger on the work** (danger 1):
/// a neutral, unafraid colonist refuses it at normal dots (allowance 0.25) and at one dot more
/// (0.75), for danger, and takes it at two more (1.25): the dots still buy the allowance.
#[test]
fn a_hunt_on_a_sleeping_predator_is_refused_for_danger_until_its_dots_cover_it() {
    let (mut sim, me, hound, _) = hunt_scene();
    let d = colony::jobs::hunt::designate(sim.fauna_mut(), hound).unwrap();
    steps(&mut sim, 3);
    assert!(rests(&sim, hound), "fixture: the Veilhound sleeps");
    assert_eq!(colony::colonist(sim.fauna(), me).unwrap().3.fear, 0.0, "fixture: the colonist is unafraid");
    assert_eq!(works(&sim, me), None, "refused at normal dots");
    let o = designation(&sim, d);
    assert_eq!(o.status, Status::Open);
    assert_eq!(o.refusals.iter().map(|r| (r.by, r.why)).collect::<Vec<_>>(), vec![(me, Refuse::Danger)]);
    colony::set_priority(sim.fauna_mut(), d, NORMAL + 1).unwrap();
    steps(&mut sim, 2);
    assert_eq!(works(&sim, me), None, "one dot more (0.75) is still under danger 1");
    colony::set_priority(sim.fauna_mut(), d, NORMAL + 2).unwrap();
    steps(&mut sim, 2);
    assert!(rests(&sim, hound), "fixture: the Veilhound still sleeps");
    assert_eq!(works(&sim, me), Some(d), "two dots more (1.25) cover it");
}

/// **A hunt on prey that cannot kill a colonist weighs as before**: the same colonist takes a
/// grazer hunt at normal dots, with no refusal, while the sleeping Veilhound lies nearby.
#[test]
fn a_hunt_on_harmless_prey_is_taken_at_normal_dots() {
    let (mut sim, me, _, grazer) = hunt_scene();
    let d = colony::jobs::hunt::designate(sim.fauna_mut(), grazer).unwrap();
    steps(&mut sim, 3);
    assert_eq!(works(&sim, me), Some(d), "taken");
    assert!(designation(&sim, d).refusals.is_empty());
}
