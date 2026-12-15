//! MYC-DRAW (implementer checks): a pick on a glowcap troop names it in `jobs_at`: "glowcap",
//! its caps, and its network's health as mycelium over capacity. The pick comes either as a
//! drawn cap's draw id (what the free camera returns over a cap: `CapDraw::id` with bit 62 set,
//! which Godot hands over as a negative `i64`) or as a face the troop covers.

use colony::query::JobsAtReply;
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_flora::{CapDraw, Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

const HOME: Site = Site { x: 16, y: 1, z: 16 };

fn session() -> (Session, u32, Vec<CapDraw>, f64) {
    let mut config = Config { width: 32, height: 10, depth: 32, voxel_m: 0.125, soil_hold_deg: 0.0, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..32 {
        for x in 0..32 {
            world.apply(cubarium_voxel::Command::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(cubarium_voxel::Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut flora = Flora::new(FloraConfig { voxel_m: 0.125, ..Default::default() });
    for z in 4..28 {
        for x in 4..28 {
            assert!(flora.deposit(Site { x, y: 1, z }, Deposit { kind: DepositKind::Litter, organic: 0.05, mineral: 0.0, energy: 0.0 }));
        }
    }
    let net = flora.found_network(&world, HOME).expect("fixture: a network");
    let peak = flora.config().mycelium.troop_max_kg;
    assert!(flora.pose_troop(&world, net, peak, 0.95 * peak, 0.0));
    let mut caps = Vec::new();
    flora.view().troop_caps(&mut caps);
    let sums = flora.view().network_sums(net).expect("fixture: its sums");
    assert!(sums.capacity > 0.0);
    let health = sums.mass / sums.capacity;
    let mut fauna = cubarium_voxel_fauna::Fauna::new(Default::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "troop pick".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    (session, net, caps, health)
}

fn ask(session: &Session, args: Value) -> JobsAtReply {
    serde_json::from_value(session.query("jobs_at", &args).unwrap()).unwrap()
}

#[test]
fn a_picked_cap_or_covered_face_names_its_troop() {
    let (session, net, caps, health) = session();
    assert!(caps.len() >= 2, "fixture: a troop of several caps, not {}", caps.len());
    let cap = caps[caps.len() - 1];
    // The draw id as Godot sends it: an `i64`, negative past `i64::MAX`.
    let draw_id = (cap.id | 1 << 62) as i64;
    assert!(draw_id < -1);
    let above = [i64::from(cap.site.x), i64::from(cap.site.y) + 1, i64::from(cap.site.z)];
    for r in [
        ask(&session, json!({"cell": above, "animal": -1, "stand": draw_id, "face": 0})),
        ask(&session, json!({"cell": [HOME.x, HOME.y, HOME.z], "animal": -1, "stand": -1, "face": 1})),
    ] {
        assert_eq!(serde_json::to_value(r.target).unwrap(), json!("stand"));
        assert_eq!(r.species.as_deref().map(str::to_lowercase).as_deref(), Some("glowcap"));
        let t = r.troop.expect("the troop is named");
        assert_eq!(t.net, net);
        assert_eq!(t.caps as usize, caps.len());
        assert!((t.health - health).abs() < 1e-9, "health {} against {health}", t.health);
        assert!(r.jobs.is_empty());
    }
    // A bare face outside the troop names no troop.
    let r = ask(&session, json!({"cell": [2, 1, 2], "animal": -1, "stand": -1, "face": 1}));
    assert!(r.troop.is_none());
}
