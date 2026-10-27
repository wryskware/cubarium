//! BEACONS-TESTS (ORDERS-SIM-B1), the independent pass through the session's colony edit and
//! query: removing a beacon (`cancel` with its id) leaves none of its orders open and none
//! reopening, and touches nothing else — another beacon's orders and a painted order stay
//! open, and a beacon removed while its drone flies never opens anything. Expectations from the
//! beacon spec, not from the implementation's output. A tiny plain; every knob a check reads
//! set here.

use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::colony;
use colony::query::{ColonyReply, DesignationRow, EditReply};
use serde_json::{Value, json};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 12;
const VOXEL_M: f64 = 0.25;

fn knobs() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.settlement.orders.drone_speed_mps = 5.0;
    cfg.settlement.beacons.scan_s = 0.0;
    cfg.settlement.beacons.gather_sites = 1;
    cfg.settlement.beacons.crew = 1;
    cfg.settlement.beacons.stale_s = 1e6;
    cfg.settlement.beacons.skip_s = 1e6;
    cfg
}

/// A soil floor at y = 1, day clock off, dead wood on `wood` columns, a store in the corner,
/// no colonist (nothing is taken), paused.
fn session_with(wood: &[(u32, u32)]) -> Session {
    let mut config = Config { width: W, height: H, depth: D, voxel_m: VOXEL_M, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..D {
        for x in 0..W {
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    for &(x, z) in wood {
        let deposit = Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 1.0 };
        assert!(flora.deposit_recycled(Site { x, y: 1, z }, deposit), "fixture: dead wood at ({x}, {z})");
    }
    let mut fauna = Fauna::new(knobs());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    colony::place_store(&mut fauna, [0.375, 0.5, 0.375], VOXEL_M, 100.0).unwrap();
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "beacons-indep".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

fn edit(session: &Session, op: Value) -> EditReply {
    serde_json::from_value(session.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

fn reply(session: &Session) -> ColonyReply {
    serde_json::from_value(session.query("colony", &Value::Null).unwrap()).unwrap()
}

fn column(d: &DesignationRow) -> Option<(u32, u32)> {
    d.at.map(|a| ((a[0] / VOXEL_M).floor() as u32, (a[2] / VOXEL_M).floor() as u32))
}

/// The columns of the orders not done that beacon `id` opened (`None`: orders of no beacon).
fn live_of(session: &Session, id: Option<u64>) -> Vec<(u32, u32)> {
    let mut out: Vec<_> = reply(session).designations.iter().filter(|d| d.beacon == id && d.status != "done").filter_map(column).collect();
    out.sort_unstable();
    out
}

fn step(session: &Session, n: u32) {
    let target = session.status().tick + u64::from(n);
    session.command(Command::Step(n));
    let deadline = Instant::now() + Duration::from_secs(30);
    while session.status().tick < target {
        assert!(Instant::now() < deadline, "stepping {n} ticks never reached tick {target}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// **Removal closes its orders and nothing else.** Beacon A round (7, 6) and beacon B round
/// (21, 6), each crew 2 over two wood sites, and a painted gather at (14, 6). Cancelling A: A
/// is no longer listed, no order of A is left open, none reopens on later boundaries; B's two
/// and the painted order stay open. A third beacon at (27, 6), flown by drone, cancelled while
/// in flight, never opens anything after its ETA. Rejects: a removal that leaves the beacon's
/// orders open, one that lets the beacon reopen them, one that cancels other beacons' or
/// painted orders, and one that lands a removed beacon's drone.
#[test]
fn removing_a_beacon_closes_its_orders_only_and_a_removed_drone_never_lands() {
    let session = session_with(&[(6, 6), (8, 6), (14, 6), (20, 6), (22, 6), (27, 6)]);
    let a = edit(&session, json!({"op":"beacon","kind":"gather","at":[7,1,6],"radius":1.5,"crew":2,"instant":true})).id.unwrap();
    let b = edit(&session, json!({"op":"beacon","kind":"gather","at":[21,1,6],"radius":1.5,"crew":2,"instant":true})).id.unwrap();
    let painted = edit(&session, json!({"op":"paint","kind":"gather","at":[[14,1,6]],"radius":0.0,"animals":[],"instant":true}));
    assert!(painted.ok, "fixture: the paint: {painted:?}");
    let flying = edit(&session, json!({"op":"beacon","kind":"gather","at":[27,1,6],"radius":1.5,"crew":1}));
    assert!(flying.ok, "fixture: the drone beacon: {flying:?}");
    let c = flying.id.unwrap();
    let eta = reply(&session).beacons.iter().find(|r| r.id == c).and_then(|r| r.not_delivered.as_ref()).and_then(|n| n.eta_tick).expect("fixture: in flight");
    step(&session, 1);
    assert_eq!(live_of(&session, Some(a)), vec![(6, 6), (8, 6)], "fixture: A's two open");
    assert_eq!(live_of(&session, Some(b)), vec![(20, 6), (22, 6)], "fixture: B's two open");
    assert_eq!(live_of(&session, None), vec![(14, 6)], "fixture: the painted order open");
    assert!(session.status().tick < eta, "fixture: C still flying");

    assert!(edit(&session, json!({"op":"cancel","id":a})).ok, "cancel A");
    assert!(edit(&session, json!({"op":"cancel","id":c})).ok, "cancel C in flight");
    let check = |when: &str| {
        let r = reply(&session);
        assert!(r.beacons.iter().all(|row| row.id != a && row.id != c), "{when}: A and C are not listed");
        assert!(r.designations.iter().all(|d| d.beacon != Some(a) || d.status == "done"), "{when}: no order of A is open or taken");
        assert!(r.designations.iter().all(|d| d.beacon != Some(c)), "{when}: C opened nothing");
        assert_eq!(live_of(&session, Some(b)), vec![(20, 6), (22, 6)], "{when}: B's orders untouched");
        assert_eq!(live_of(&session, None), vec![(14, 6)], "{when}: the painted order untouched");
        assert!(r.beacons.iter().any(|row| row.id == b), "{when}: B still listed");
    };
    check("at the cancel");
    step(&session, (eta - session.status().tick + 5) as u32);
    check("past C's eta");
}
