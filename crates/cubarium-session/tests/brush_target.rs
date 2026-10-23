//! BRUSH-TARGET: the brush's verb comes from the target only. Fell offers on a standing stand
//! that is not a ground cover (`SpeciesConfig::ground_cover`, the role), whoever could take it;
//! gather on a site holding something to gather. Who takes an order (colonists, store room,
//! route) stays assignment's business: an order nobody can take waits open. Through the public
//! `Session` API on a tiny hand-built world.

use std::time::{Duration, Instant};

use colony::query::{ColonyReply, EditReply, JobsAtReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, Founder, Placed, Spot};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, PlantStage, Site, Species};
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

fn jobs_at(s: &Session, cell: [i64; 3]) -> (Value, Value) {
    let r: JobsAtReply = serde_json::from_value(s.query("jobs_at", &json!({"cell": cell, "animal": -1})).unwrap()).unwrap();
    (serde_json::to_value(r.target).unwrap(), serde_json::to_value(&r.jobs).unwrap())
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

/// Goal 2 + 3: a fell stroke over two trees standing in turf (springturf, velvetpad,
/// stonecushion: ground covers by role) makes fell orders for the trees only; a pick on a cover
/// offers no fell.
#[test]
fn a_fell_stroke_over_trees_in_turf_fells_only_the_trees() {
    let mut trees = Vec::new();
    let s = session_with(FloraConfig::default(), |world, flora, fauna| {
        trees.push(plant(world, flora, Species::Vaulttree, 5, 4, false));
        trees.push(plant(world, flora, Species::Vaulttree, 11, 4, false));
        plant(world, flora, Species::Springturf, 7, 4, true);
        plant(world, flora, Species::Velvetpad, 8, 5, true);
        plant(world, flora, Species::Stonecushion, 9, 3, true);
        colonist(world, flora, fauna, 8, 8);
        colony::place_store(fauna, [1.625, 0.5, 1.625], VOXEL_M, 100.0).unwrap();
    });
    for cover in [[7, 1, 4], [8, 1, 5], [9, 1, 3]] {
        let (target, jobs) = jobs_at(&s, cover);
        assert_eq!(target, json!("stand"), "{cover:?}");
        assert!(!jobs.as_array().unwrap().contains(&json!("fell")), "a ground cover offers no fell: {cover:?} {jobs}");
    }
    assert_eq!(jobs_at(&s, [5, 1, 4]).1, json!(["fell"]), "a tree offers fell");
    let reply = paint(&s, json!({"op":"paint","kind":"fell","at":[[8,1,4]],"radius":3.5,"animals":[],"instant":true}));
    assert!(reply.ok && reply.count == 2, "one order per tree, none for the covers: {reply:?}");
    let c = colony_reply(&s);
    assert_eq!(c.designations.len(), 2);
    assert!(c.designations.iter().all(|d| d.kind == "fell"));
    s.close();
}

/// Goal 1 + 3: with no colonist at all, a tree still offers fell and paint makes the order,
/// which waits open (nobody can take it).
#[test]
fn with_no_colonists_a_tree_still_offers_fell_and_paint_makes_the_order() {
    let s = session_with(FloraConfig::default(), |world, flora, _| {
        plant(world, flora, Species::Vaulttree, 5, 4, false);
    });
    assert_eq!(jobs_at(&s, [5, 1, 4]), (json!("stand"), json!(["fell"])));
    let reply = paint(&s, json!({"op":"paint","kind":"fell","at":[[5,1,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(reply.ok && reply.count == 1, "{reply:?}");
    step(&s, 20);
    let c = colony_reply(&s);
    assert_eq!(c.designations.len(), 1);
    assert_eq!((c.designations[0].kind.as_str(), c.designations[0].status.as_str(), c.designations[0].by), ("fell", "open", None));
    s.close();
}

/// Goal 1 + 3: with a store that has no room, the fell order is still made; assignment's
/// output gate keeps the colonist off it, so it waits open and untaken.
#[test]
fn with_a_full_store_the_fell_order_is_made_and_nobody_takes_it() {
    let s = session_with(FloraConfig::default(), |world, flora, fauna| {
        plant(world, flora, Species::Vaulttree, 5, 4, false);
        colonist(world, flora, fauna, 7, 6);
        colony::place_store(fauna, [1.625, 0.5, 1.625], VOXEL_M, 0.0).unwrap();
    });
    assert_eq!(jobs_at(&s, [5, 1, 4]).1, json!(["fell"]));
    let reply = paint(&s, json!({"op":"paint","kind":"fell","at":[[5,1,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(reply.ok && reply.count == 1, "{reply:?}");
    step(&s, 40);
    let c = colony_reply(&s);
    assert_eq!(c.designations.len(), 1);
    let d = &c.designations[0];
    assert_eq!((d.kind.as_str(), d.status.as_str(), d.by), ("fell", "open", None), "{d:?}");
    s.close();
}

/// Goal 2 + 3: a velvetpad holding something to gather offers gather only (a ground cover is
/// never felled), and a fell stroke over it makes nothing. A velvetpad stand never fruits (its
/// one-stage profile never reaches the fruiting stage `>= 1`), so what it holds here is dead
/// wood at its site: gather's own filter, fruit or wood.
#[test]
fn a_velvetpad_with_something_to_gather_offers_gather_only() {
    let s = session_with(FloraConfig::default(), |world, flora, fauna| {
        plant(world, flora, Species::Velvetpad, 6, 4, true);
        let deposit = Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 1.0 };
        assert!(flora.deposit_recycled(site(6, 4), deposit), "fixture: dead wood on the pad");
        assert!(flora.view().stand_at(site(6, 4)).is_some(), "fixture: the pad still stands");
        colonist(world, flora, fauna, 9, 6);
        colony::place_store(fauna, [1.625, 0.5, 1.625], VOXEL_M, 100.0).unwrap();
    });
    assert_eq!(jobs_at(&s, [6, 1, 4]), (json!("stand"), json!(["gather"])));
    let fell = paint(&s, json!({"op":"paint","kind":"fell","at":[[6,1,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(!fell.ok, "{fell:?}");
    let gather = paint(&s, json!({"op":"paint","kind":"gather","at":[[6,1,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(gather.ok && gather.count == 1, "{gather:?}");
    s.close();
}
