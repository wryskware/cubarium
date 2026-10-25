//! BRUSH-REASON: an order nobody can take shows why (`DesignationRow.blocked`, the latest
//! assignment pass's reason, cleared once it is taken), and the box `designate` fell path
//! follows the brush's rule (`colony::jobs::fell::target`: standing and fellable). Through the
//! public `Session` API on a tiny hand-built world (fixtures as in `brush_target.rs`).

use std::time::{Duration, Instant};

use colony::query::{ColonyReply, EditReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, Founder, Placed, Spot};
use cubarium_voxel_flora::{Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 12;
const VOXEL_M: f64 = 0.25;

fn plain() -> World {
    let mut config = Config { width: W, height: H, depth: D, voxel_m: VOXEL_M, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..D {
        for x in 0..W {
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    world
}

fn session_with(cfg: FloraConfig, setup: impl FnOnce(&mut World, &mut Flora, &mut Fauna)) -> Session {
    let mut world = plain();
    let mut flora = Flora::new(cfg);
    let mut fauna = Fauna::new(Default::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    setup(&mut world, &mut flora, &mut fauna);
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "brush target".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 1, z }
}

fn colonist(world: &World, flora: &Flora, fauna: &mut Fauna, x: u32, z: u32) {
    let Placed::Body { id, .. } = fauna.place_body(world, flora, Founder::Colonist, Spot::Face(site(x, z)), Default::default()).unwrap() else {
        panic!("fixture: a colonist at ({x}, {z})")
    };
    colony::make_colonist(fauna, id).unwrap();
}

/// A stand of `species` at (x, z); its id. Asserts the fixture's role flag.
fn plant(world: &mut World, flora: &mut Flora, species: Species, x: u32, z: u32, cover: bool) -> u64 {
    flora.place_plant(world, species, site(x, z), PlantStage::Mature).unwrap();
    let s = flora.view().stand_at(site(x, z)).expect("fixture: a stand");
    assert_eq!(flora.config().species(species).ground_cover, cover, "fixture: {species:?}'s role");
    s.id
}

fn paint(s: &Session, op: Value) -> EditReply {
    serde_json::from_value(s.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

fn colony_reply(s: &Session) -> ColonyReply {
    serde_json::from_value(s.query("colony", &Value::Null).unwrap()).unwrap()
}

fn step(s: &Session, n: u32) {
    let target = s.status().tick + u64::from(n);
    s.command(Command::Step(n));
    let deadline = Instant::now() + Duration::from_secs(30);
    while s.status().tick < target {
        assert!(Instant::now() < deadline, "stepping {n} ticks never reached tick {target}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn row(s: &Session) -> colony::query::DesignationRow {
    let c = colony_reply(s);
    assert_eq!(c.designations.len(), 1, "{:?}", c.designations);
    c.designations[0].clone()
}

/// Goal 2: a box fell over two trees standing in turf designates the trees only.
#[test]
fn a_box_fell_over_trees_in_turf_designates_only_the_trees() {
    let mut trees = Vec::new();
    let s = session_with(FloraConfig::default(), |world, flora, _| {
        trees.push(plant(world, flora, Species::Vaulttree, 5, 4, false));
        trees.push(plant(world, flora, Species::Vaulttree, 11, 4, false));
        plant(world, flora, Species::Springturf, 7, 4, true);
        plant(world, flora, Species::Velvetpad, 8, 5, true);
        plant(world, flora, Species::Stonecushion, 9, 3, true);
    });
    let reply = paint(&s, json!({"op":"designate","kind":"fell","box":{"x":[3,11],"y":[1,1],"z":[2,5]},"layer":"slice","face":[0,1,0],"instant":true}));
    assert!(reply.ok && reply.count == 2, "one order per tree: {reply:?}");
    let c = colony_reply(&s);
    assert_eq!(c.designations.len(), 2);
    assert!(c.designations.iter().all(|d| d.kind == "fell"));
    let turf = paint(&s, json!({"op":"designate","kind":"fell","box":{"x":[7,3],"y":[1,1],"z":[3,3]},"layer":"slice","face":[0,1,0],"instant":true}));
    assert!(!turf.ok, "a box over turf alone fells nothing: {turf:?}");
    s.close();
}

/// Goal 1: with no colonist the order shows no_colonist_free; a colonist who arrives and
/// takes it clears it.
#[test]
fn no_colonist_shows_no_colonist_free_until_one_arrives_and_takes_it() {
    let s = session_with(FloraConfig::default(), |world, flora, fauna| {
        plant(world, flora, Species::Vaulttree, 5, 4, false);
        colony::place_store(fauna, [1.625, 0.5, 1.625], VOXEL_M, 100.0).unwrap();
    });
    let reply = paint(&s, json!({"op":"paint","kind":"fell","at":[[5,1,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(reply.ok && reply.count == 1, "{reply:?}");
    step(&s, 5);
    let d = row(&s);
    assert_eq!((d.status.as_str(), d.blocked.as_deref()), ("open", Some("no_colonist_free")), "{d:?}");
    let spawn = paint(&s, json!({"op":"spawn","at":[2.0, 0.5, 2.0],"n":1}));
    assert!(spawn.ok, "{spawn:?}");
    let mut taken = None;
    for _ in 0..60 {
        step(&s, 5);
        let d = row(&s);
        if d.by.is_some() {
            taken = Some(d);
            break;
        }
    }
    let d = taken.expect("the arriving colonist takes the fell");
    assert_eq!(d.blocked, None, "taken: nothing blocks it {d:?}");
    s.close();
}

/// Goal 1: with a store that has no room, the fell order shows no_store_room.
#[test]
fn a_fell_with_a_full_store_shows_no_store_room() {
    let s = session_with(FloraConfig::default(), |world, flora, fauna| {
        plant(world, flora, Species::Vaulttree, 5, 4, false);
        colonist(world, flora, fauna, 7, 6);
        colony::place_store(fauna, [1.625, 0.5, 1.625], VOXEL_M, 0.0).unwrap();
    });
    let reply = paint(&s, json!({"op":"paint","kind":"fell","at":[[5,1,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(reply.ok && reply.count == 1, "{reply:?}");
    step(&s, 20);
    let d = row(&s);
    assert_eq!((d.status.as_str(), d.by, d.blocked.as_deref()), ("open", None, Some("no_store_room")), "{d:?}");
    s.close();
}
