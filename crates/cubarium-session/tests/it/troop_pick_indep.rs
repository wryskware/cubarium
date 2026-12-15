//! MYC-PAIR-TESTS (independent): a pick on a glowcap troop names it in `jobs_at`
//! (`design/glowcap-troops-plan-2026-12-14.md`, "What leaves": "names the troop under the pick
//! ('glowcap', its caps and its network's health as mass over capacity)").
//!
//! Hand-worked fixture: litter 0.05 kg on each face and `k_litter` 0.1 (no wood, no dark
//! capacity), so a face carries 5 g; the troop's network holds 2 g on one face, health 0.4.
//! Its caps are 16 g of explicit sizes (8 g, 4 g, 4 g): three caps (one centrepiece, then two of
//! the next size, `size_counts` 1, 2, ...).

use colony::query::JobsAtReply;
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_flora::{CapDraw, Deposit, DepositKind, Flora, FloraConfig, Site};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

const TROOP: Site = Site { x: 16, y: 1, z: 16 };
const BARE: Site = Site { x: 7, y: 1, z: 7 };

struct Fixture {
    session: Session,
    troop: u32,
    bare: u32,
    caps: Vec<CapDraw>,
}

fn fixture() -> Fixture {
    let mut config = Config { width: 32, height: 10, depth: 32, voxel_m: 0.125, soil_hold_deg: 0.0, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..32 {
        for x in 0..32 {
            world.apply(cubarium_voxel::Command::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            world.apply(cubarium_voxel::Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    let mut fc = FloraConfig { voxel_m: 0.125, ..Default::default() };
    fc.mycelium.k_litter = 0.1;
    fc.mycelium.k_wood = 0.0;
    fc.mycelium.dark_capacity_per_m2 = 0.0;
    fc.mycelium.cap_mass_kg = vec![0.001, 0.002, 0.004, 0.008];
    fc.mycelium.size_counts = vec![1, 2, 4, 4];
    fc.mycelium.troop_radius_m = [0.5, 0.5];
    let mut flora = Flora::new(fc);
    for z in 2..30 {
        for x in 2..30 {
            assert!(flora.deposit(Site { x, y: 1, z }, Deposit { kind: DepositKind::Litter, organic: 0.05, mineral: 0.0, energy: 0.0 }));
        }
    }
    let troop = flora.seed_troop(&world, TROOP, 0.002, 0.016).expect("fixture: a troop");
    let bare = flora.found_network(&world, BARE).expect("fixture: a network with no troop");
    assert!(flora.view().network(bare).unwrap().troop.is_none());
    let mut caps = Vec::new();
    flora.view().troop_caps(&mut caps);
    let mut fauna = cubarium_voxel_fauna::Fauna::new(Default::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "troop pick indep".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    Fixture { session, troop, bare, caps }
}

fn ask(session: &Session, args: Value) -> JobsAtReply {
    serde_json::from_value(session.query("jobs_at", &args).unwrap()).unwrap()
}

#[track_caller]
fn names_the_troop(r: &JobsAtReply, net: u32, what: &str) {
    assert_eq!(serde_json::to_value(r.target).unwrap(), json!("stand"), "{what}");
    assert_eq!(r.species.as_deref().map(str::to_lowercase).as_deref(), Some("glowcap"), "{what}");
    let t = r.troop.as_ref().unwrap_or_else(|| panic!("{what}: no troop named"));
    assert_eq!(t.net, net, "{what}");
    assert_eq!(t.caps, 3, "{what}: three caps standing");
    assert!((t.cap_kg - 0.016).abs() < 1e-12, "{what}: 16 g of caps, not {}", t.cap_kg);
    assert!((t.mass_kg - 0.002).abs() < 1e-12, "{what}: 2 g of mycelium, not {}", t.mass_kg);
    assert!((t.capacity_kg - 0.005).abs() < 1e-12, "{what}: 5 g of capacity, not {}", t.capacity_kg);
    assert!((t.health - 0.4).abs() < 1e-9, "{what}: health 2 g / 5 g, not {}", t.health);
}

/// **The pick names the troop from any cap's draw id (a negative `i64`, as Godot sends an id
/// past `i64::MAX`) and from any face it covers, with its health as mass over capacity.** A
/// face of the network with no troop, a cap draw id of that network, and a bare face name no
/// troop.
#[test]
fn a_pick_names_the_troop_by_any_cap_id_or_covered_face_with_mass_over_capacity() {
    let f = fixture();
    assert_eq!(f.caps.len(), 3, "fixture: 8 g + 2 x 4 g");
    for c in &f.caps {
        // The presenter's draw id (`stand::cap_draw_id`: the flora's id with bit 62 set), as
        // Godot's 64-bit signed integer.
        let draw = (c.id | 1 << 62) as i64;
        assert!(draw < -1, "fixture: a cap id past i64::MAX");
        let above = [i64::from(c.site.x), i64::from(c.site.y) + 1, i64::from(c.site.z)];
        let r = ask(&f.session, json!({"cell": above, "animal": -1, "stand": draw, "face": 0}));
        names_the_troop(&r, f.troop, &format!("cap id {draw}"));
        let r = ask(&f.session, json!({"cell": [c.site.x, c.site.y, c.site.z], "animal": -1, "stand": -1, "face": 1}));
        names_the_troop(&r, f.troop, &format!("covered face {:?}", c.site));
    }
    // The network with no troop: its face and a draw id naming it give no troop.
    let r = ask(&f.session, json!({"cell": [BARE.x, BARE.y, BARE.z], "animal": -1, "stand": -1, "face": 1}));
    assert!(r.troop.is_none(), "a troopless network's face names no troop");
    let ghost = ((1u64 << 63) | (1 << 62) | (u64::from(f.bare) << 8)) as i64;
    let r = ask(&f.session, json!({"cell": [BARE.x, BARE.y + 1, BARE.z], "animal": -1, "stand": ghost, "face": 0}));
    assert!(r.troop.is_none(), "a cap id of a network with no troop names none");
    let r = ask(&f.session, json!({"cell": [28, 1, 3], "animal": -1, "stand": -1, "face": 1}));
    assert!(r.troop.is_none(), "a bare face names no troop");
}
