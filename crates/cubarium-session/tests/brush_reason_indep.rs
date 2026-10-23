//! BRUSH-REASON-TESTS (independent of the implementer's checks): the box `designate` fell path
//! follows the brush's rule, through the public `Session` edit API: inside the box it marks the
//! standing fellable trees and leaves the fixture's non-fellable ground covers; stands outside
//! the box stay unmarked; a box with only non-fellable stands is refused. Expectations from the rule and
//! the hand-placed stands, not from the code's output.

use std::time::Duration;

use colony::query::{ColonyReply, EditReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::Fauna;
use cubarium_voxel_flora::{Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

const W: u32 = 32;
const D: u32 = 12;
const VOXEL_M: f64 = 0.25;

fn plain() -> World {
    let mut config = Config { width: W, height: 16, depth: D, voxel_m: VOXEL_M, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..D {
        for x in 0..W {
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    world
}

fn session_with(setup: impl FnOnce(&mut World, &mut Flora)) -> Session {
    let mut world = plain();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(Default::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    setup(&mut world, &mut flora);
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "brush reason indep".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

/// A mature stand of `species` at (x, z), asserting the fixture's role flag.
fn plant(world: &mut World, flora: &mut Flora, species: Species, x: u32, z: u32, cover: bool) {
    let site = Site { x, y: 1, z };
    flora.place_plant(world, species, site, PlantStage::Mature).unwrap();
    assert!(flora.view().stand_at(site).is_some(), "fixture: a stand at ({x}, {z})");
    assert_eq!(flora.config().species(species).ground_cover, cover, "fixture: {species:?}'s role");
}

fn edit(s: &Session, op: Value) -> EditReply {
    serde_json::from_value(s.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

/// The (x, z) columns of the open fell orders, sorted.
fn fell_columns(s: &Session) -> Vec<(u32, u32)> {
    let c: ColonyReply = serde_json::from_value(s.query("colony", &Value::Null).unwrap()).unwrap();
    assert!(c.designations.iter().all(|d| d.kind == "fell"), "{:?}", c.designations);
    let mut cols: Vec<(u32, u32)> = c
        .designations
        .iter()
        .map(|d| {
            let at = d.at.expect("a fell order has a place");
            ((at[0] / VOXEL_M).floor() as u32, (at[2] / VOXEL_M).floor() as u32)
        })
        .collect();
    cols.sort_unstable();
    cols
}

/// A box over a meadow of three ground-cover kinds with one tree in it, and a tree just outside
/// the box: the box marks the tree inside, exactly, and nothing else. A second box over only
/// ground covers is refused and adds nothing (a box is `x = [x0, len]` wrapped, `y`, `z`
/// inclusive: the first spans x 4..=12, z 2..=8; the second x 4..=7, z 3..=8). Rejects: the
/// box path marking every stand in it (turf included), or reaching beyond the box.
#[test]
fn a_box_fell_marks_only_the_trees_inside_it() {
    let s = session_with(|world, flora| {
        plant(world, flora, Species::Vaulttree, 8, 5, false);
        plant(world, flora, Species::Vaulttree, 20, 5, false);
        plant(world, flora, Species::Springturf, 5, 4, true);
        plant(world, flora, Species::Springturf, 11, 6, true);
        plant(world, flora, Species::Velvetpad, 6, 7, true);
        plant(world, flora, Species::Stonecushion, 10, 3, true);
    });
    let reply = edit(&s, json!({"op":"designate","kind":"fell","box":{"x":[4,9],"y":[1,1],"z":[2,8]},"layer":"slice","face":[0,1,0],"instant":true}));
    assert!(reply.ok, "{reply:?}");
    assert_eq!(fell_columns(&s), vec![(8, 5)], "only the tree inside the box: {reply:?}");

    let covers = edit(&s, json!({"op":"designate","kind":"fell","box":{"x":[4,4],"y":[1,1],"z":[3,8]},"layer":"slice","face":[0,1,0],"instant":true}));
    assert!(!covers.ok, "a box over ground covers alone fells nothing: {covers:?}");
    assert_eq!(fell_columns(&s), vec![(8, 5)], "the refused box added nothing");
    s.close();
}
