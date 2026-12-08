//! ORDERS-SIM-A, the independent test-author pass: orders are offers (priority dots, take or
//! refuse), drone delivery, and the four "why not" states (not delivered, impossible,
//! interrupted, refused), held distinct.
//!
//! Expectations come from Wrysk's calls (2026-10-22, `design/colony-orders-brainstorm-2026-10-22.md`
//! "Wrysk's reactions", "Combined model") and the ORDERS-SIM-A brief's six requirements, not
//! from the implementation's output. Every order knob a test relies on is set here; the one test
//! that runs on the shipped order knobs (`OrderKnobs::default()`) checks the requirement that is
//! about them ("a fed, unafraid colonist takes a normal-dot offer exactly as before") and pins
//! none of their numbers.
//!
//! Fixtures: tiny flat dry worlds on the static schedule, controller-less colonists, dead-wood
//! gathers as the orders (the fixture shape is learned from `colony_orders.rs`).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{Delivery, DesignationKind, Interrupt, Refuse, Status, Undelivered};
use cubarium_voxel_colony::offer::{Burdens, weigh};
use cubarium_voxel_fauna::{
    Animal, BodySpec, Fauna, FaunaConfig, Founder, OrderKnobs, Placed, SettlementConfig, Spot, TICK_HZ, Temperament,
};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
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

/// The centre of site `(x, TOP, z)`, metres (where a drone flies a gather of it).
fn site_centre(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, (f64::from(TOP) + 0.5) * V, (f64::from(z) + 0.5) * V]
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

fn works(sim: &Sim, colonist: u64) -> Option<u64> {
    colony::colonist(sim.fauna(), colonist).and_then(|c| c.1.designation)
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

fn refusals(d: &colony::Designation) -> Vec<(u64, Refuse)> {
    d.refusals.iter().map(|r| (r.by, r.why)).collect()
}

/// One body to weigh offers for, with temperament `t`, and a config whose every lineage has
/// bold amplitude `amp`.
fn body_and_config(t: Temperament, amp: f64) -> (Animal, FaunaConfig) {
    let world = flat_world(16);
    let flora = Flora::new(FloraConfig::default());
    let mut config = FaunaConfig::default();
    for f in &mut config.founders {
        f.temperament.amplitude.bold = amp;
    }
    let mut fauna = Fauna::new(config.clone());
    let id = match fauna.place_body(&world, &flora, Founder::Browser, Spot::Face(Site { x: 4, y: TOP, z: 4 }), BodySpec::default()) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: a body: {other:?}"),
    };
    let mut body = *fauna.view().animal(id).expect("the body");
    body.temperament = t;
    (body, config)
}

// ---------------------------------------------------------------------------- the rule itself

/// **Requirement 2, the rule's laws**: more dots never turn a take into a refusal (an offer taken
/// at k dots is taken at k + 1, for any burdens and any temperament); with no burden every
/// colonist takes a normal offer; the dots matter (hand-worked: danger 0.5 is over the normal
/// allowance 0.4 and under one dot more, 0.6; likewise hunger and tiredness); the reason is
/// the burden furthest over; and the bold accept danger the shy do not.
#[test]
fn the_rule_reads_dots_monotonically_and_names_the_furthest_burden() {
    let knobs = OrderKnobs { danger_allow: 0.4, hunger_allow: 0.5, tired_allow: 0.6, ..order_knobs() };
    let amp = 0.5;
    let temperaments = [-1.0, -0.4, 0.0, 0.4, 1.0].map(|bold| Temperament { bold, ..Temperament::NEUTRAL });
    let grid: Vec<f64> = (0..=10).map(|k| f64::from(k) / 10.0).collect();
    for t in temperaments {
        let (body, config) = body_and_config(t, amp);
        assert_eq!(weigh(&knobs, &config, &body, NORMAL, Burdens::default()), None, "bold {}: no burden, a normal offer is taken", t.bold);
        for &danger in &grid {
            for &hunger in &grid {
                for &tired in &grid {
                    let b = Burdens { danger, hunger, tired };
                    for dots in 1..LEVELS {
                        if weigh(&knobs, &config, &body, dots, b).is_none() {
                            assert_eq!(
                                weigh(&knobs, &config, &body, dots + 1, b),
                                None,
                                "bold {}: {b:?} taken at {dots} dots but refused at {}",
                                t.bold,
                                dots + 1
                            );
                        }
                    }
                }
            }
        }
    }

    let (neutral, config) = body_and_config(Temperament::NEUTRAL, amp);
    let w = |dots, danger, hunger, tired| weigh(&knobs, &config, &neutral, dots, Burdens { danger, hunger, tired });
    assert_eq!(w(NORMAL, 0.5, 0.0, 0.0), Some(Refuse::Danger), "danger 0.5 over the normal 0.4");
    assert_eq!(w(NORMAL + 1, 0.5, 0.0, 0.0), None, "one dot more buys 0.6");
    assert_eq!(w(NORMAL, 0.0, 0.6, 0.0), Some(Refuse::Hunger), "hunger 0.6 over the normal 0.5");
    assert_eq!(w(NORMAL + 1, 0.0, 0.6, 0.0), None, "one dot more buys 0.7");
    assert_eq!(w(NORMAL, 0.0, 0.0, 0.7), Some(Refuse::Tired), "tiredness 0.7 over the normal 0.6");
    assert_eq!(w(NORMAL + 1, 0.0, 0.0, 0.7), None, "one dot more buys 0.8");
    assert_eq!(w(NORMAL, 0.45, 0.8, 0.0), Some(Refuse::Hunger), "hunger 0.3 over beats danger 0.05 over");
    assert_eq!(w(NORMAL, 0.9, 0.55, 0.0), Some(Refuse::Danger), "danger 0.5 over beats hunger 0.05 over");

    // Temperament: at amplitude ½, the bold's danger allowance at normal is above the neutral
    // 0.4 and the shy's below it. Danger 0.5: the boldest takes it, the neutral does not; danger
    // 0.3: the neutral takes it, the shyest does not.
    let (bold, config) = body_and_config(Temperament { bold: 1.0, ..Temperament::NEUTRAL }, amp);
    assert_eq!(weigh(&knobs, &config, &bold, NORMAL, Burdens { danger: 0.5, ..Burdens::default() }), None, "the bold accept more risk");
    let (shy, config) = body_and_config(Temperament { bold: -1.0, ..Temperament::NEUTRAL }, amp);
    assert_eq!(w(NORMAL, 0.3, 0.0, 0.0), None, "fixture: the neutral take danger 0.3");
    assert_eq!(weigh(&knobs, &config, &shy, NORMAL, Burdens { danger: 0.3, ..Burdens::default() }), Some(Refuse::Danger), "the shy accept less");
}

// ------------------------------------------------------------- take or refuse, in the colony

/// **Requirements 1–3 and 5 (refused)**: each colonist weighs offers by its own state. A
/// frightened colonist (its own alert state) refuses the normal order next to it; the
/// refusal is recorded once, by it, for danger, with ticks; the order stays open and a calm
/// colonist takes it; the refuser is free to take a farther order whose dots buy its fear. The
/// query reads the refused order as refused, by that colonist, and not as not delivered,
/// impossible or interrupted; the calm colonist has no refusal. Dots placed and set are held to
/// 1..=levels.
#[test]
fn a_refusal_is_the_refusers_own_and_leaves_the_order_and_the_refuser_free() {
    let (mut sim, ids) = colony_sim(32, &[(4, 6), (12, 6)], settlement(order_knobs()));
    let (shy, calm) = (ids[0], ids[1]);
    assert!(shy < calm, "fixture: the pass weighs the frightened colonist first");
    colony::place_store(sim.fauna_mut(), ground(20, 2), V, 100.0).unwrap();
    // Nearest to both, normal dots. A little farther from the shy colonist (and farther still
    // from the calm one), more dots than its fear needs.
    let near = wood_order(&mut sim, 8, 6, 1.0, None, true);
    let far = wood_order(&mut sim, 2, 10, 1.0, Some(NORMAL + 1), true);
    assert_eq!(designation(&sim, near).priority, NORMAL, "no dots given: normal");
    assert_eq!(designation(&sim, far).priority, NORMAL + 1);
    frighten(&mut sim, shy);
    steps(&mut sim, 3);
    assert_eq!(colony::colonist(sim.fauna(), shy).unwrap().3.fear, 0.5, "fixture: the shy colonist's own fear reads ½");
    assert_eq!(colony::colonist(sim.fauna(), calm).unwrap().3.fear, 0.0, "fixture: the calm colonist's reads 0");

    assert_eq!(works(&sim, shy), Some(far), "the refuser takes other work its state accepts");
    assert_eq!(works(&sim, calm), Some(near), "the refused order stays open for the calm colonist");
    let n = designation(&sim, near);
    assert_eq!(n.status, Status::Claimed(calm));
    assert_eq!(refusals(&n), vec![(shy, Refuse::Danger)], "one refusal, by the frightened colonist only");
    let now = sim.world().tick();
    assert!(n.refusals[0].since <= n.refusals[0].last && n.refusals[0].last <= now, "the refusal's ticks: {:?} at {now}", n.refusals[0]);
    assert!(designation(&sim, far).refusals.is_empty(), "the order it took has no refusal");

    // The four states stay apart: refused is not impossible, not delivered or interrupted.
    let rows = colony::query::refused(&n);
    assert_eq!(rows.iter().map(|r| (r.designation, r.by, r.why.as_str())).collect::<Vec<_>>(), vec![(near, shy, "danger")]);
    assert_eq!(n.blocked, None, "a refusal is not an impossible order");
    assert_eq!(colony::query::not_delivered(&n, now), None, "a placed-instantly order is delivered");
    assert_eq!(colony::query::interrupted(&n), None);
    let state = colony::state(sim.fauna());
    let (shy_interrupted, shy_refused) = colony::query::colonist_offers(&state, shy);
    assert_eq!(shy_interrupted, None);
    assert_eq!(shy_refused.iter().map(|r| (r.designation, r.why.as_str())).collect::<Vec<_>>(), vec![(near, "danger")]);
    let (calm_interrupted, calm_refused) = colony::query::colonist_offers(&state, calm);
    assert!(calm_interrupted.is_none() && calm_refused.is_empty(), "the calm colonist refused nothing");

    // Dots are held to 1..=levels, through placement and the priority API.
    assert_eq!(colony::set_priority(sim.fauna_mut(), near, 0).unwrap(), 1);
    assert_eq!(designation(&sim, near).priority, 1);
    assert_eq!(colony::set_priority(sim.fauna_mut(), near, LEVELS + 4).unwrap(), LEVELS);
    assert_eq!(designation(&sim, near).priority, LEVELS);
    let top = wood_order(&mut sim, 20, 10, 1.0, Some(LEVELS + 7), true);
    assert_eq!(designation(&sim, top).priority, LEVELS);

    // Alone, with the refused order open and still the nearest every tick, the frightened
    // colonist still takes the farther order its state accepts.
    let (mut sim, ids) = colony_sim(32, &[(4, 6)], settlement(order_knobs()));
    let shy = ids[0];
    colony::place_store(sim.fauna_mut(), ground(20, 2), V, 100.0).unwrap();
    let near = wood_order(&mut sim, 6, 6, 1.0, None, true);
    let far = wood_order(&mut sim, 12, 10, 1.0, Some(NORMAL + 1), true);
    frighten(&mut sim, shy);
    steps(&mut sim, 4);
    assert_eq!(works(&sim, shy), Some(far), "a refusal does not keep it from other work");
    let n = designation(&sim, near);
    assert_eq!((n.status, refusals(&n)), (Status::Open, vec![(shy, Refuse::Danger)]), "refused, open");
}

/// **Requirement 2, "exactly as before"**, on the shipped order knobs: a fed, unafraid colonist
/// takes the nearest of two normal-dot orders, as the assignment pass did before offers, and
/// nobody refuses anything.
#[test]
fn on_the_shipped_order_knobs_a_fed_unafraid_colonist_takes_the_nearest_normal_order() {
    let (mut sim, ids) = colony_sim(32, &[(6, 6)], settlement(OrderKnobs::default()));
    let me = ids[0];
    colony::place_store(sim.fauna_mut(), ground(14, 2), V, 100.0).unwrap();
    let far = wood_order(&mut sim, 20, 6, 1.0, None, true);
    let near = wood_order(&mut sim, 10, 6, 1.0, None, true);
    steps(&mut sim, 3);
    let needs = colony::colonist(sim.fauna(), me).unwrap().3;
    assert_eq!(needs.fear, 0.0, "fixture: unafraid");
    assert!(!sim.fauna().view().animal(me).unwrap().eating, "fixture: fed (its eating latch off)");
    assert_eq!(works(&sim, me), Some(near), "the nearest normal order is taken");
    assert!(designation(&sim, near).refusals.is_empty() && designation(&sim, far).refusals.is_empty(), "nothing refused");
}

// ------------------------------------------------------------------------------ drones

/// **Requirement 4**: a drone's ETA is the straight-line distance from the drone origin (the
/// colony's store) over the drone speed. Hand-worked: 2 m at 1 m/s is 2 s, 4 m at 1 m/s is 4 s,
/// √16.25 m at 2 m/s is about 2 s, each times the tick rate. Each order is not delivered
/// (en route, with its ETA) and taken by nobody until its drone arrives, and taken once it has.
#[test]
fn a_drones_eta_scales_with_distance_and_speed_and_the_order_opens_on_arrival() {
    let (mut sim, ids) = colony_sim(64, &[(4, 6)], settlement(order_knobs()));
    let me = ids[0];
    // The store 2 m and 4 m off the two sites' centres along x, level with them.
    let a = site_centre(12, 6);
    let b = site_centre(20, 6);
    assert_eq!(b[0] - a[0], 2.0, "fixture: site b is 2 m beyond site a");
    colony::place_store(sim.fauna_mut(), [a[0] - 2.0, a[1], a[2]], V, 100.0).unwrap();
    let hz = f64::from(TICK_HZ);
    let ticks = |s: f64| s * hz;
    let eta = |sim: &Sim, d: u64| match designation(sim, d).delivery {
        Delivery::Drone { eta } => eta,
        other => panic!("order {d}: a drone delivery, got {other:?}"),
    };
    // Within one tick of the hand-worked arrival (a flight rounds to whole ticks).
    let close = |got: u64, want: f64, what: &str| assert!((got as f64 - want).abs() <= 1.0, "{what}: eta {got}, want {want}");

    let placed = sim.world().tick() as f64;
    let near = wood_order(&mut sim, 12, 6, 1.0, None, false);
    let far = wood_order(&mut sim, 20, 6, 1.0, None, false);
    close(eta(&sim, near), placed + ticks(2.0), "2 m at 1 m/s");
    close(eta(&sim, far), placed + ticks(4.0), "4 m at 1 m/s");
    sim.fauna_mut().config_mut().settlement.orders.drone_speed_mps = 2.0;
    let quick = wood_order(&mut sim, 20, 8, 1.0, None, false);
    let qb = site_centre(20, 8);
    assert_eq!((qb[0] - a[0] + 2.0, qb[2] - a[2]), (4.0, 0.5), "fixture: 4 m along x and 0.5 m along z");
    close(eta(&sim, quick), placed + ticks((16.0f64 + 0.25).sqrt() / 2.0), "√16.25 m at 2 m/s");
    sim.fauna_mut().config_mut().settlement.orders.drone_speed_mps = 1.0;

    let first = eta(&sim, near).min(eta(&sim, quick));
    while sim.world().tick() + 1 < first {
        sim.step();
        let now = sim.world().tick();
        assert_eq!(works(&sim, me), None, "tick {now}: nothing delivered, nothing taken");
        for d in [near, far, quick] {
            let row = colony::query::not_delivered(&designation(&sim, d), now).expect("not delivered");
            assert_eq!((row.reason.as_str(), row.eta_tick), ("en_route", Some(eta(&sim, d))), "order {d} at {now}");
            let s = row.eta_s.expect("an ETA in seconds");
            assert!((s - (eta(&sim, d) - now) as f64 / hz).abs() < 1e-9, "order {d}: {s} s to go at {now}");
        }
    }
    steps(&mut sim, 4);
    let now = sim.world().tick();
    assert!(now > eta(&sim, near), "fixture: past the near drone's arrival");
    assert_eq!(colony::query::not_delivered(&designation(&sim, near), now), None, "arrived: delivered");
    assert!(colony::query::not_delivered(&designation(&sim, far), now).is_some(), "the far drone still flies");
    assert_eq!(works(&sim, me), Some(near), "the nearest delivered order is taken once its drone is in");
}

/// **Requirement 4, no origin**: placed with no store, the colony has no drone origin, so the
/// order stays not delivered and says why, even once a store (and so somewhere to gather to)
/// exists; it is neither taken nor read as refused or impossible.
#[test]
fn with_no_drone_origin_an_order_is_never_delivered_and_says_why() {
    let mut k = settlement(order_knobs());
    k.blocked_after_s = 0.0;
    let (mut sim, ids) = colony_sim(32, &[(6, 6)], k);
    let d = wood_order(&mut sim, 10, 6, 1.0, None, false);
    assert_eq!(designation(&sim, d).delivery, Delivery::Failed(Undelivered::NoDroneOrigin));
    colony::place_store(sim.fauna_mut(), ground(14, 6), V, 100.0).unwrap();
    // A delivered gather farther off than the undelivered one: the colonist takes it.
    let control = wood_order(&mut sim, 6, 11, 1.0, None, true);
    steps(&mut sim, 3);
    assert_eq!(works(&sim, ids[0]), Some(control), "the nearer, undelivered order is not offered");
    steps(&mut sim, 40);
    assert_eq!(designation(&sim, d).status, Status::Open, "never taken");
    let o = designation(&sim, d);
    let row = colony::query::not_delivered(&o, sim.world().tick()).expect("not delivered");
    assert_eq!((row.reason.as_str(), row.eta_tick), ("no_drone_origin", None));
    assert!(o.refusals.is_empty(), "not delivered is not refused");
    assert_eq!(o.blocked, None, "not delivered is not impossible");
}

// ------------------------------------------------------------------- interrupted, and saves

/// Steps until colonist `me` works order `d` (at most `n`), whether it does.
fn until_working(sim: &mut Sim, me: u64, d: u64, n: u32) -> bool {
    for _ in 0..n {
        if works(sim, me) == Some(d) {
            return true;
        }
        sim.step();
    }
    works(sim, me) == Some(d)
}

/// A save of `sim`, loaded into a new static-schedule sim with config `config`.
fn reload(sim: &Sim, config: &FaunaConfig) -> Sim {
    let (world, flora, mut fauna) = cubarium_voxel_sim::saved::decode(
        &sim.world().save(),
        &cubarium_voxel_flora::snapshot::encode(sim.flora()),
        &sim.fauna().save(),
        &[],
    )
    .expect("the save loads");
    *fauna.config_mut() = (*config).clone();
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    loaded
}

/// **Requirements 5 and 6**: a world holding a refusal, an order whose drone is still flying,
/// an order set to other dots, and an interrupted job (its colonist's body wanted food while it
/// carried a load of the order) saves and
/// loads to the same orders, and continues: the interruption reads "ate" in the colonist's row
/// and the order's, not as refused; fed and retaking the order, it clears; the drone order stays
/// not delivered until its ETA and is taken after; the old refusal stands.
#[test]
fn refusals_drones_dots_and_interruptions_survive_a_save_and_continue() {
    let k = settlement(OrderKnobs { drone_speed_mps: 0.5, ..order_knobs() });
    let (mut sim, ids) = colony_sim(64, &[(4, 6), (30, 6)], k);
    let (shy, eater) = (ids[0], ids[1]);
    let config = sim.fauna().config().clone();
    colony::place_store(sim.fauna_mut(), site_centre(36, 2), V, 1000.0).unwrap();
    // The eater's order: more wood than a load, so work is left when it lets the order go.
    let big = wood_order(&mut sim, 32, 6, 1e4, None, true);
    // Refused by the shy colonist (frightened, normal dots).
    let refused = wood_order(&mut sim, 6, 6, 1.0, None, true);
    frighten(&mut sim, shy);
    assert!(let_go_for_food(&mut sim, eater, big), "fixture: the eater carried a load of the order, then let it go");
    let i = designation(&sim, big).interrupted.expect("let go for food: interrupted");
    assert_eq!((i.by, i.cause), (eater, Interrupt::Ate));
    assert_eq!(refusals(&designation(&sim, refused)).first().copied(), Some((shy, Refuse::Danger)), "fixture: refused");
    // A drone order 6 m off at 0.5 m/s (12 s away), and dots set on the refused order.
    let flying = wood_order(&mut sim, 60, 2, 1.0, None, false);
    let Delivery::Drone { eta } = designation(&sim, flying).delivery else { panic!("fixture: a drone order") };
    assert!(eta > sim.world().tick() + 20, "fixture: the drone is far off");
    colony::set_priority(sim.fauna_mut(), refused, 2).unwrap();
    // Refused at 2 dots too, and still frightened: the refusal stands across the save.
    sim.step();

    let before = colony::state(sim.fauna()).designations.list.clone();
    let mut loaded = reload(&sim, &config);
    let after = colony::state(loaded.fauna()).designations.list.clone();
    assert_eq!(after, before, "the orders load as saved (dots, drones, refusals, interruption)");
    let r = after.iter().find(|d| d.id == refused).unwrap();
    assert_eq!((r.priority, refusals(r)), (2, vec![(shy, Refuse::Danger)]), "dots and the refusal kept");

    // It continues: the interruption reads ate, distinct from refused, in both rows.
    loaded.step();
    let state = colony::state(loaded.fauna());
    let (row, refused_rows) = colony::query::colonist_offers(&state, eater);
    assert_eq!(row.map(|r| (r.designation, r.cause)), Some((big, "ate".to_string())), "the eater's row");
    assert!(refused_rows.is_empty(), "interrupted is not refused");
    assert_eq!(colony::query::interrupted(&designation(&loaded, big)).map(|r| (r.by, r.cause)), Some((eater, "ate".to_string())));
    // Fed, it takes the order again: the interruption is over.
    assert!(loaded.fauna_mut().set_arrival_stomach(eater, 1.0));
    loaded.fauna_mut().body_mut(eater).eating = false;
    assert!(until_working(&mut loaded, eater, big, 20), "fed, it retakes the order");
    assert_eq!(designation(&loaded, big).interrupted, None, "retaken: no longer interrupted");
    assert!(loaded.world().tick() + 20 < eta, "fixture: the drone still flies");
    // The drone order opens at its ETA, not before: given dots that buy the shy colonist's fear,
    // nobody takes it while it flies, and the shy colonist (otherwise idle) takes it after.
    colony::set_priority(loaded.fauna_mut(), flying, NORMAL + 1).unwrap();
    while loaded.world().tick() + 1 < eta {
        loaded.step();
        let now = loaded.world().tick();
        assert!(colony::query::not_delivered(&designation(&loaded, flying), now).is_some(), "tick {now}: not before its ETA");
        assert_eq!(works(&loaded, shy), None, "tick {now}: nothing for the shy colonist yet");
    }
    assert!(until_working(&mut loaded, shy, flying, 6), "after its ETA the order is offered and taken");
    assert_eq!(refusals(&designation(&loaded, refused)).first().map(|r| r.0), Some(shy), "its old refusal stands");
}

/// Steps `sim` until colonist `eater`, gathering order `big`, has carried a load of it and let
/// it go for food (its stomach emptied while it carries, its own eating latch on; the fixture
/// path is learned from `colony_orders.rs`). Whether it did.
fn let_go_for_food(sim: &mut Sim, eater: u64, big: u64) -> bool {
    let mut emptied = false;
    for _ in 0..2000 {
        sim.step();
        let (_, job, carry, _) = colony::colonist(sim.fauna(), eater).unwrap();
        if !emptied && carry.load.is_some() && job.designation == Some(big) {
            assert!(sim.fauna_mut().set_arrival_stomach(eater, 0.0));
            sim.fauna_mut().body_mut(eater).eating = true;
            emptied = true;
        }
        if emptied && job.designation.is_none() {
            return true;
        }
    }
    false
}

/// **Requirement 5, interrupted clears on a retake by anyone**: an order its colonist let go
/// for food reads interrupted (ate) by it; when another colonist takes the order, the
/// interruption is over (it describes the order's work, not the colonist that left it).
#[test]
fn an_interruption_clears_when_another_colonist_retakes_the_order() {
    let (mut sim, ids) = colony_sim(64, &[(30, 6), (44, 6)], settlement(order_knobs()));
    let (eater, other) = (ids[0], ids[1]);
    colony::place_store(sim.fauna_mut(), site_centre(36, 2), V, 1000.0).unwrap();
    let big = wood_order(&mut sim, 32, 6, 1e4, None, true);
    frighten(&mut sim, other);
    assert!(let_go_for_food(&mut sim, eater, big), "fixture: the eater let the order go");
    let i = designation(&sim, big).interrupted.expect("interrupted");
    assert_eq!((i.by, i.cause), (eater, Interrupt::Ate));
    // Now the eater is the frightened one (it refuses the normal order) and the other is calm.
    frighten(&mut sim, eater);
    sim.fauna_mut().body_mut(other).alert_ticks = 0;
    assert!(until_working(&mut sim, other, big, 20), "the other colonist takes the order");
    assert_eq!(designation(&sim, big).interrupted, None, "retaken by another: no longer interrupted");
    let state = colony::state(sim.fauna());
    assert_eq!(colony::query::colonist_offers(&state, eater).0, None, "the eater's row no longer reads it interrupted");
}

/// **Requirement 1, old saves**: a designation saved without the offer fields loads at the
/// normal dots, delivered, uninterrupted and unrefused.
#[test]
fn a_designation_saved_without_offer_fields_loads_at_normal_delivered() {
    let d = colony::Designation::new(9, DesignationKind::Gather { sites: vec![Site { x: 1, y: TOP, z: 1 }] }, 5, LEVELS, Delivery::Drone { eta: 99 });
    let mut doc = serde_json::to_value(&d).expect("a designation as a document");
    let map = doc.as_object_mut().expect("a map by field name");
    for field in ["priority", "delivery", "interrupted", "refusals"] {
        assert!(map.remove(field).is_some(), "fixture: the save names {field}");
    }
    let old: colony::Designation = serde_json::from_value(doc).expect("an old designation loads");
    assert_eq!(old.priority, OrderKnobs::default().normal_dots(), "normal dots");
    assert_eq!(old.delivery, Delivery::Instant, "delivered");
    assert!(old.delivery.delivered(0));
    assert_eq!((old.interrupted, old.refusals.len()), (None, 0));
    assert_eq!((old.id, old.since, old.kind), (d.id, d.since, d.kind), "the rest as saved");
}
