//! FELLABLE-FLAG-TESTS (independent of the implementer's checks), through the public `Session`
//! API on a tiny hand-built world:
//! - a tree standing in turf (a crown over the sward, or a young tree still beneath it) offers
//!   fell when named, and a stroke or a box over it makes **one** fell order per tree, none for
//!   the turf; the turf named offers no fell;
//! - gather is unchanged: a ground cover's face and a lone glowcap holding dead wood still offer
//!   and take gather (fell offered on neither).
//! Expectations come from the brief's requirements (fell is a standing stand's `fellable` role;
//! gather is target-only), not from the implementation's output.

use std::time::Duration;

use colony::query::{ColonyReply, EditReply, JobsAtReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::{Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

const VOXEL_M: f64 = 0.25;
const Z: u32 = 4;
/// A grown vaulttree with a springturf beneath its crown.
const CROWN_OVER: u32 = 5;
/// A springturf with a young vaulttree still beneath it.
const BENEATH: u32 = 20;
/// A springturf alone, and a glowcap alone, each holding dead wood.
const TURF_ONLY: u32 = 12;
const GLOWCAP: u32 = 27;

fn site(x: u32) -> Site {
    Site { x, y: 1, z: Z }
}

fn plain() -> World {
    let mut config = Config { width: 32, height: 16, depth: 12, voxel_m: VOXEL_M, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..12 {
        for x in 0..32 {
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    world
}

fn dead_wood(flora: &mut Flora, at: Site) {
    assert!(flora.deposit_recycled(at, Deposit { kind: DepositKind::DeadWood, organic: 1.0, mineral: 0.01, energy: 1.0 }));
}

struct Ids {
    tree_over: u64,
    turf_under: u64,
    tree_under: u64,
    turf_over: u64,
}

/// The four faces, installed paused: (session, the two tree-in-turf faces' stand ids).
fn forest() -> (Session, Ids) {
    let world = plain();
    let mut flora = Flora::new(FloraConfig::default());
    let turf_wood = flora.config().species(Species::Springturf).wood_max;
    let young = 1.5 * flora.config().species(Species::Vaulttree).alive_min;
    flora.place_plant(&world, Species::Vaulttree, site(CROWN_OVER), PlantStage::Mature).unwrap();
    assert!(flora.apply(&world, FloraCommand::SeedBeneath { site: site(CROWN_OVER), species: Species::Springturf, wood: turf_wood }));
    flora.place_plant(&world, Species::Springturf, site(BENEATH), PlantStage::Mature).unwrap();
    assert!(flora.apply(&world, FloraCommand::SeedBeneath { site: site(BENEATH), species: Species::Vaulttree, wood: young }));
    flora.place_plant(&world, Species::Springturf, site(TURF_ONLY), PlantStage::Mature).unwrap();
    dead_wood(&mut flora, site(TURF_ONLY));
    assert!(flora.deposit_recycled(site(GLOWCAP), Deposit { kind: DepositKind::Litter, organic: 10.0, mineral: 0.1, energy: 10.0 }));
    flora.place_plant(&world, Species::Glowcap, site(GLOWCAP), PlantStage::Mature).unwrap();
    dead_wood(&mut flora, site(GLOWCAP));
    let v = flora.view();
    let top = |x| v.stand_at(site(x)).expect("fixture: a top plant");
    let under = |x| v.understorey_at(site(x)).expect("fixture: a plant beneath");
    let ids = Ids { tree_over: top(CROWN_OVER).id, turf_under: under(CROWN_OVER).id, tree_under: under(BENEATH).id, turf_over: top(BENEATH).id };
    assert_eq!(
        [top(CROWN_OVER).species, under(CROWN_OVER).species, top(BENEATH).species, under(BENEATH).species],
        [Species::Vaulttree, Species::Springturf, Species::Springturf, Species::Vaulttree],
        "fixture: the crown over its turf, the young tree beneath its turf"
    );
    let mut fauna = Fauna::new(Default::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    let exec = SimParams { threads: 1, ..Default::default() };
    let s = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    s.install(Prepared { world, flora, fauna, label: "fellable indep".into(), exec });
    s.command(Command::Pause);
    s.query("colony", &Value::Null).unwrap();
    (s, ids)
}

fn jobs(s: &Session, x: u32, stand: Option<u64>) -> Vec<String> {
    let mut args = json!({"cell": [x, 1, Z], "animal": -1});
    if let Some(id) = stand {
        args["stand"] = json!(id);
    }
    let r: JobsAtReply = serde_json::from_value(s.query("jobs_at", &args).unwrap()).unwrap();
    serde_json::from_value(serde_json::to_value(&r.jobs).unwrap()).unwrap()
}

fn edit(s: &Session, op: Value) -> EditReply {
    serde_json::from_value(s.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

/// The fell orders' columns, sorted (one entry per order).
fn fell_columns(s: &Session) -> Vec<u32> {
    let c: ColonyReply = serde_json::from_value(s.query("colony", &Value::Null).unwrap()).unwrap();
    let mut cols: Vec<u32> = c.designations.iter().filter(|d| d.kind == "fell").map(|d| (d.at.unwrap()[0] / VOXEL_M).floor() as u32).collect();
    cols.sort_unstable();
    cols
}

/// **A tree in turf is felled, the turf never.** Named by id, each tree offers fell and each
/// turf does not; the grown crown's own cell offers fell. A stroke over the two faces and the
/// turf-only face makes exactly one fell order on each tree's face (two in all, none for a
/// turf), and so does a box over the same columns.
/// Rejects: the young tree beneath its turf not found (the face's top stand read instead of the
/// named one); a turf ordered beside its tree because the tree on its face is fellable.
#[test]
fn a_stroke_or_box_over_trees_in_turf_orders_each_tree_once_and_no_turf() {
    let (s, ids) = forest();
    assert!(jobs(&s, CROWN_OVER, Some(ids.tree_over)).contains(&"fell".into()), "the crown over its turf offers fell");
    assert!(jobs(&s, BENEATH, Some(ids.tree_under)).contains(&"fell".into()), "the young tree beneath its turf offers fell");
    assert!(!jobs(&s, CROWN_OVER, Some(ids.turf_under)).contains(&"fell".into()), "the turf beneath a crown offers no fell");
    assert!(!jobs(&s, BENEATH, Some(ids.turf_over)).contains(&"fell".into()), "the turf over a young tree offers no fell");
    assert!(jobs(&s, CROWN_OVER, None).contains(&"fell".into()), "the crown's face picked on top offers fell");

    let at: Vec<_> = [CROWN_OVER, TURF_ONLY, BENEATH].iter().map(|&x| [x, 1, Z]).collect();
    let r = edit(&s, json!({"op":"paint","kind":"fell","at":at,"radius":0.0,"animals":[],"instant":true}));
    assert!(r.ok && r.count == 2, "one order per tree: {r:?}");
    assert_eq!(fell_columns(&s), [CROWN_OVER, BENEATH], "one fell order on each tree's face");
    s.close();

    let (s, _) = forest();
    let r = edit(
        &s,
        json!({"op":"designate","kind":"fell","box":{"x":[CROWN_OVER,BENEATH],"y":[1,1],"z":[Z,1]},"layer":"top","face":[0,1,0],"instant":true}),
    );
    assert!(r.ok && r.count == 2, "a box: one order per tree: {r:?}");
    assert_eq!(fell_columns(&s), [CROWN_OVER, BENEATH], "a box: one fell order on each tree's face");
    s.close();
}

/// **Gather is unchanged by the fell role.** A ground cover's face and a lone glowcap, each
/// holding dead wood, offer gather and no fell; a gather stroke over each makes its order.
/// Rejects gather lost on a stand without the fell role (gather routed through the fell check).
#[test]
fn gather_stays_on_ground_covers_and_glowcap() {
    let (s, _) = forest();
    assert_eq!(jobs(&s, TURF_ONLY, None), ["gather"], "the turf's face: gather, no fell");
    assert_eq!(jobs(&s, GLOWCAP, None), ["gather"], "the lone glowcap: gather, no fell");
    for x in [TURF_ONLY, GLOWCAP] {
        let r = edit(&s, json!({"op":"paint","kind":"gather","at":[[x,1,Z]],"radius":0.0,"animals":[],"instant":true}));
        assert!(r.ok && r.count == 1, "column {x}: a gather order: {r:?}");
    }
    s.close();
}
