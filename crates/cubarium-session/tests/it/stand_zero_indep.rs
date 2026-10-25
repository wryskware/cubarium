//! ORDERS-UI-LIVE-5-TESTS: independent tests for "stand id 0 is a real stand" (teammate
//! cubarium-b7's call after capture 4, where a fell stroke on Vaulttree 0 logged a null reply).
//! Through the public `Session` API, the brush's way (`query` for `jobs_at`; `edit_send` then
//! `take_reply` for `paint`), on a tiny hand-built world whose first placed tree gets id 0:
//! - `jobs_at` naming stand 0 at an air cell beside its root answers as it does for any other
//!   stand id there (the stand target, fell offered), while the same cell with no stand (−1)
//!   names nothing, so it is the id 0 that answers, not the cell;
//! - a `paint` fell stroke over that air cell with `stands: [0]` makes stand 0's order, as
//!   `stands: [b]` makes b's: the id is never read as "none";
//! - every paint reply, made or refused, is a JSON object (never null).
//!
//! Expectations come from the requirement and the world's rules (a standing non-cover stand
//! is a fell target; a fruitless tree has nothing to gather), not from the implementation.

use std::time::{Duration, Instant};

use colony::query::{ColonyReply, DesignationRow, EditReply, JobsAtReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Reply, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::{Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 12;
const VOXEL_M: f64 = 0.25;

/// Root columns: tree A placed first (id 0 in a fresh flora), tree B second, far apart.
const A: (u32, u32) = (5, 4);
const B: (u32, u32) = (20, 7);

/// An air cell above and beside a root column: where its crown is drawn, not on its column.
fn crown_of((x, z): (u32, u32)) -> [i64; 3] {
    [i64::from(x) + 1, 5, i64::from(z)]
}

/// A soil floor, two mature fruitless vaulttrees, paused; their stand ids (A's, B's).
fn two_trees() -> (Session, u64, u64) {
    let mut config = Config { width: W, height: H, depth: D, voxel_m: VOXEL_M, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..D {
        for x in 0..W {
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(Default::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    let mut ids = Vec::new();
    for (x, z) in [A, B] {
        flora.place_plant(&mut world, Species::Vaulttree, Site { x, y: 1, z }, PlantStage::Mature).unwrap();
        let s = flora.view().stand_at(Site { x, y: 1, z }).expect("fixture: a stand");
        assert_eq!(s.fruit, 0.0, "fixture: no fruit on ({x}, {z})");
        ids.push(s.id);
    }
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "stand zero indep".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    (session, ids[0], ids[1])
}

fn jobs_at(s: &Session, cell: [i64; 3], stand: i64) -> (Value, Value) {
    let r: JobsAtReply =
        serde_json::from_value(s.query("jobs_at", &json!({"cell": cell, "animal": -1, "stand": stand, "face": 4})).unwrap()).unwrap();
    (serde_json::to_value(r.target).unwrap(), serde_json::to_value(&r.jobs).unwrap())
}

/// The brush's way: send, then take the reply on later "frames" (bounded at 10 s).
fn paint(s: &Session, op: Value) -> Value {
    let ticket = s.edit_send(&json!({ "colony": op }));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match s.take_reply(ticket) {
            Reply::Pending => {
                assert!(Instant::now() < deadline, "paint ticket {ticket}: no reply in 10 s");
                std::thread::sleep(Duration::from_millis(2));
            }
            Reply::Ready(Ok(v)) => return v,
            other => panic!("paint ticket {ticket}: {other:?}"),
        }
    }
}

fn designations(s: &Session) -> Vec<DesignationRow> {
    serde_json::from_value::<ColonyReply>(s.query("colony", &Value::Null).unwrap()).unwrap().designations
}

/// Whether an order's place (metres) is on root column `col` (within a cell of its centre).
fn on_column(d: &DesignationRow, (x, z): (u32, u32)) -> bool {
    let at = d.at.expect("an order's place");
    (at[0] / VOXEL_M - (f64::from(x) + 0.5)).abs() < 1.0 && (at[2] / VOXEL_M - (f64::from(z) + 0.5)).abs() < 1.0
}

#[test]
fn stand_zero_answers_jobs_at_like_any_other_stand_id() {
    let (s, a, b) = two_trees();
    assert_eq!(a, 0, "fixture: the first stand placed in a fresh flora has id 0");
    assert_ne!(b, 0, "fixture: the control stand has a nonzero id");
    for (id, root) in [(a, A), (b, B)] {
        let cell = crown_of(root);
        let named = jobs_at(&s, cell, id as i64);
        assert_eq!(named.0, json!("stand"), "stand {id}: its crown pick names a stand: {named:?}");
        assert!(named.1.as_array().unwrap().contains(&json!("fell")), "stand {id}: fell is offered: {named:?}");
        // Control: the same air cell with no stand names no stand, so the id did the work.
        let none = jobs_at(&s, cell, -1);
        assert_ne!(none.0, json!("stand"), "no stand at {cell:?}: the cell alone names no stand: {none:?}");
    }
    s.close();
}

#[test]
fn a_stroke_naming_stand_zero_fells_stand_zero_as_any_id_fells_its_own() {
    let (s, a, b) = two_trees();
    assert_eq!(a, 0, "fixture: stand A has id 0");
    let mut seen = Vec::new();
    for (id, root, other) in [(a, A, B), (b, B, A)] {
        let raw = paint(
            &s,
            json!({"op": "paint", "kind": "fell", "at": [crown_of(root)], "radius": 0.0, "animals": [], "stands": [id], "instant": true}),
        );
        assert!(raw.is_object(), "stand {id}: the paint reply is an object: {raw}");
        let r: EditReply = serde_json::from_value(raw.clone()).unwrap();
        assert!(r.ok && r.count == 1 && r.ids.len() == 1, "stand {id}: one order made: {raw}");
        let all = designations(&s);
        let new: Vec<_> = all.iter().filter(|d| !seen.contains(&d.id)).collect();
        assert_eq!(new.len(), 1, "stand {id}: exactly one new order: {all:?}");
        assert_eq!(new[0].id, r.ids[0], "stand {id}: the reply's ids name the new order");
        assert_eq!(new[0].kind, "fell");
        assert!(on_column(new[0], root) && !on_column(new[0], other), "stand {id}: the order is its own tree's: {:?}", new[0].at);
        seen.push(new[0].id);
    }
    s.close();
}

#[test]
fn a_refused_stroke_naming_stand_zero_still_replies_an_object() {
    let (s, a, _) = two_trees();
    assert_eq!(a, 0, "fixture: stand A has id 0");
    // A fruitless tree has nothing to gather: the stroke is refused, with a reply.
    let raw = paint(
        &s,
        json!({"op": "paint", "kind": "gather", "at": [crown_of(A)], "radius": 0.0, "animals": [], "stands": [0], "instant": true}),
    );
    assert!(raw.is_object(), "a refused paint replies an object, never null: {raw}");
    let r: EditReply = serde_json::from_value(raw.clone()).unwrap();
    assert!(!r.ok && r.error.as_deref().is_some_and(|e| !e.is_empty()) && r.ids.is_empty(), "refused with a reason: {raw}");
    assert!(designations(&s).is_empty(), "a refused stroke makes no order");
    s.close();
}
