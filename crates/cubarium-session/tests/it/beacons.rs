//! BEACONS (ORDERS-SIM-B1), the implementer's checks through the session (an independent test
//! pass follows): the `beacon` edit flies by drone and the beacon opens its orders on arrival;
//! the colony query lists it in the orders' vocabulary; `beacon_set` and `beacon_move` change
//! its terms; `cancel` with its id removes it and closes its orders. A tiny plain, every knob a
//! check reads set here.

use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::colony;
use colony::query::{BeaconRow, ColonyReply, EditReply};
use serde_json::{Value, json};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 12;
const VOXEL_M: f64 = 0.25;
const DRONE_MPS: f64 = 5.0;

fn knobs() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.settlement.orders.drone_speed_mps = DRONE_MPS;
    cfg.settlement.beacons.scan_s = 0.0;
    cfg.settlement.beacons.gather_sites = 1;
    cfg.settlement.beacons.crew = 1;
    cfg
}

/// A soil floor at y = 1 over the plain, day clock off; dead wood on `wood` columns; a store
/// at the plain's corner.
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
    session.install(Prepared { world, flora, fauna, label: "beacons".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

fn edit(session: &Session, op: Value) -> EditReply {
    serde_json::from_value(session.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

fn colony_reply(session: &Session) -> ColonyReply {
    serde_json::from_value(session.query("colony", &Value::Null).unwrap()).unwrap()
}

fn row(session: &Session, id: u64) -> Option<BeaconRow> {
    colony_reply(session).beacons.into_iter().find(|b| b.id == id)
}

/// The sites of beacon `id`'s orders not done.
fn sites_of(session: &Session, id: u64) -> Vec<(u32, u32)> {
    let s = colony_reply(session);
    let open: Vec<u64> = s.designations.iter().filter(|d| d.beacon == Some(id) && d.status != "done").map(|d| d.id).collect();
    let mut out: Vec<(u32, u32)> = s
        .designations
        .iter()
        .filter(|d| open.contains(&d.id))
        .filter_map(|d| d.at)
        .map(|a| ((a[0] / VOXEL_M).floor() as u32, (a[2] / VOXEL_M).floor() as u32))
        .collect();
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

/// **Flown out like an order.** Without `instant` the beacon is not delivered while its drone
/// flies (the row's `not_delivered` is en route, from the store); it opens nothing before the
/// ETA and its nearest target's order once it has arrived.
#[test]
fn a_beacon_flies_by_drone_and_opens_its_orders_on_arrival() {
    let session = session_with(&[(10, 6), (12, 6)]);
    let r = edit(&session, json!({"op":"beacon","kind":"gather","at":[11,1,6],"radius":1.5,"until":{"done":4}}));
    assert!(r.ok, "{r:?}");
    let id = r.id.unwrap();
    let b = row(&session, id).expect("listed");
    assert_eq!((b.kind.as_str(), b.state.as_str(), b.crew, b.cell), ("gather", "not_delivered", 1, [11, 1, 6]));
    assert_eq!(b.until, Some(colony::Until::Done(4)));
    let nd = b.not_delivered.expect("en route");
    assert_eq!((nd.reason.as_str(), nd.from), ("en_route", Some([0.375, 0.5, 0.375])));
    let eta = nd.eta_tick.unwrap();
    step(&session, (eta - session.status().tick - 1) as u32);
    assert!(sites_of(&session, id).is_empty(), "nothing opens before it arrives");
    step(&session, 2);
    let b = row(&session, id).unwrap();
    assert!(b.not_delivered.is_none() && b.arrived_tick == Some(eta), "{b:?}");
    let sites = sites_of(&session, id);
    assert_eq!(sites.len(), 1, "its crew of one: {sites:?}");
    assert_eq!(b.state, "waiting", "nobody to take it: {b:?}");
    assert_eq!(b.why.as_deref(), Some("crew_full"));
}

/// **Set and move.** `beacon_set` raises the crew (both targets open) and clears the until;
/// `beacon_move` (instant) closes its open orders and works round the new centre.
#[test]
fn set_and_move_change_a_beacons_terms() {
    let session = session_with(&[(10, 6), (12, 6), (25, 6)]);
    let id = edit(&session, json!({"op":"beacon","kind":"gather","at":[11,1,6],"radius":1.5,"until":{"done":2},"instant":true})).id.unwrap();
    step(&session, 1);
    assert_eq!(sites_of(&session, id).len(), 1);
    let r = edit(&session, json!({"op":"beacon_set","id":id,"crew":2,"until":"never","priority":4}));
    assert!(r.ok, "{r:?}");
    step(&session, 1);
    assert_eq!(sites_of(&session, id), vec![(10, 6), (12, 6)]);
    let b = row(&session, id).unwrap();
    assert_eq!((b.crew, b.until, b.priority), (2, None, 4));
    assert!(colony_reply(&session).designations.iter().filter(|d| d.beacon == Some(id)).all(|d| d.priority == 4), "its orders carry its dots");
    assert!(edit(&session, json!({"op":"beacon_move","id":id,"at":[25,1,6],"instant":true})).ok);
    step(&session, 1);
    assert_eq!(sites_of(&session, id), vec![(25, 6)], "only round the new centre");
}

/// **Removal closes.** `cancel` with a beacon's id removes it and its orders not done.
#[test]
fn cancelling_a_beacon_removes_it_and_closes_its_orders() {
    let session = session_with(&[(10, 6), (12, 6)]);
    let id = edit(&session, json!({"op":"beacon","kind":"gather","at":[11,1,6],"radius":1.5,"crew":2,"instant":true})).id.unwrap();
    step(&session, 1);
    assert_eq!(sites_of(&session, id).len(), 2, "fixture: two orders open");
    let r = edit(&session, json!({"op":"cancel","id":id}));
    assert!(r.ok, "{r:?}");
    assert!(row(&session, id).is_none(), "the beacon is gone");
    assert!(sites_of(&session, id).is_empty(), "its orders closed");
    step(&session, 2);
    assert!(colony_reply(&session).designations.iter().all(|d| d.beacon != Some(id)), "and none reopen");
}

/// **Refused terms.** A crew of 0, a negative radius and a cell outside the world are errors.
#[test]
fn a_beacon_with_bad_terms_is_refused() {
    let session = session_with(&[]);
    for op in [
        json!({"op":"beacon","kind":"fell","at":[11,1,6],"radius":2.0,"crew":0}),
        json!({"op":"beacon","kind":"fell","at":[11,1,6],"radius":-1.0}),
        json!({"op":"beacon","kind":"fell","at":[40,1,6],"radius":2.0}),
    ] {
        let r = edit(&session, op.clone());
        assert!(!r.ok && r.error.is_some(), "{op}: {r:?}");
    }
}
