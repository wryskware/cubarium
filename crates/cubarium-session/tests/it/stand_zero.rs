//! ORDERS-UI-LIVE-5: stand id 0 is a real stand, never "none". Capture 4's fell stroke pressed
//! on a Vaulttree whose stand id was 0 (`"stand":0` in the pick) and the drive logged a null
//! reply. Through the public `Session` API, as the HUD's brush sends it (`edit_send`, then
//! `take_reply`): the stand-0 pick offers fell, a stroke naming stand 0 makes its fell order
//! (and no other stand's), and the reply is an object with the order's id.

use std::time::{Duration, Instant};

use colony::query::{ColonyReply, EditReply, JobsAtReply};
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

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

/// Two trees far apart; their stand ids, the first placed first.
fn session_with_two_trees() -> (Session, u64, u64) {
    let mut config = Config { width: W, height: H, depth: D, voxel_m: 0.25, ..Default::default() };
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
    for (x, z) in [(5, 4), (20, 7)] {
        flora.place_plant(&mut world, Species::Vaulttree, site(x, z), PlantStage::Mature).unwrap();
        ids.push(flora.view().stand_at(site(x, z)).expect("fixture: a stand").id);
    }
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "stand zero".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    (session, ids[0], ids[1])
}

/// The brush's way: send now, take the reply on a later "frame" (bounded).
fn send_and_take(s: &Session, cmd: &Value) -> Value {
    let ticket = s.edit_send(cmd);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match s.take_reply(ticket) {
            Reply::Pending => {
                assert!(Instant::now() < deadline, "no reply for ticket {ticket}");
                std::thread::sleep(Duration::from_millis(2));
            }
            Reply::Ready(Ok(v)) => return v,
            other => panic!("the paint's ticket {ticket} gave {other:?}"),
        }
    }
}

#[test]
fn stand_zero_is_a_real_stand_its_pick_offers_fell_and_a_stroke_naming_it_fells_it() {
    let (s, first, second) = session_with_two_trees();
    assert_eq!(first, 0, "fixture: the first stand placed in a fresh flora has id 0");
    assert_ne!(second, 0);

    // The pick names stand 0 at a cell away from its site (a crown cell above another column):
    // the stand, not the cell, answers.
    let r: JobsAtReply =
        serde_json::from_value(s.query("jobs_at", &json!({"cell": [12, 6, 9], "animal": -1, "stand": 0, "face": 0})).unwrap()).unwrap();
    assert_eq!(serde_json::to_value(&r.target).unwrap(), json!("stand"));
    assert!(serde_json::to_value(&r.jobs).unwrap().as_array().unwrap().contains(&json!("fell")), "stand 0 offers fell: {:?}", r.jobs);

    // A fell stroke whose footprint holds no stand, naming stand 0: one order, stand 0's.
    let raw = send_and_take(
        &s,
        &json!({"colony": {"op": "paint", "kind": "fell", "at": [[12, 6, 9]], "radius": 0.0, "animals": [], "stands": [0], "instant": true}}),
    );
    assert!(raw.is_object(), "the paint reply is an object, never null: {raw}");
    let reply: EditReply = serde_json::from_value(raw.clone()).unwrap();
    assert!(reply.ok && reply.count == 1, "{raw}");
    assert_eq!(reply.ids.len(), 1, "{raw}");
    let c: ColonyReply = serde_json::from_value(s.query("colony", &Value::Null).unwrap()).unwrap();
    assert_eq!(c.designations.len(), 1);
    let d = &c.designations[0];
    assert_eq!(d.kind, "fell");
    assert_eq!(Some(d.id), reply.id, "the reply's id is the order's");
    // The order stands at stand 0's site (5, 4), not the second tree's (20, 7).
    let at = d.at.expect("the order's place");
    assert!((at[0] / 0.25 - 5.5).abs() < 1.0 && (at[2] / 0.25 - 4.5).abs() < 1.0, "the order is stand 0's tree: {at:?}");
    s.close();
}
