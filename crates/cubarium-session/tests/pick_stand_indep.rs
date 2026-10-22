//! PICK-STAND-TESTS: independent tests for what a pick names in `jobs_at` and `paint` (the
//! stand under the cursor, a vine's covered face), through the public `Session` API on a tiny
//! hand-built world. Expectations come from the brief's requirements 2–4 (a stand target
//! resolves by the same filters as today; a root cell's side is its wall; only a covered face
//! is the vine; `paint` takes `stands` by the same filters) and the world's own rules (a
//! store's room gates fell, fruit or beads gate gather), not from the implementation's output.
//!
//! A "crown pick" here is what the free camera returns over a tree's drawn crown: an air cell
//! above and beside the root column, with the stand's id. Which cells a stand draws is the
//! packer's business (crates/cubarium/tests/stand_pick_indep.rs).

use std::time::Duration;

use colony::query::{EditReply, JobsAtReply};
use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, Founder, Placed, Spot};
use cubarium_voxel_flora::{Face, FaceDir, Flora, FloraConfig, PlantStage, Site, Species, SpurPhase, VineSeed};
use cubarium_voxel_sim::colony;
use serde_json::{Value, json};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 12;
const VOXEL_M: f64 = 0.25;

/// Tree A's and tree B's root columns (both at z = 4, far apart on the ring).
const A: (u32, u32) = (5, 4);
const B: (u32, u32) = (20, 4);
/// An air cell above and beside A's root column: where A's crown is drawn.
const CROWN_A: [i64; 3] = [6, 5, 4];

/// A soil floor at y = 1; no night (day mode off), so the colony reads a fixed noon.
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

/// The world `setup` builds, installed paused; the colony query is the FIFO barrier.
fn session_with(setup: impl FnOnce(&mut World, &mut Flora, &mut Fauna)) -> Session {
    let mut world = plain();
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(Default::default());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    setup(&mut world, &mut flora, &mut fauna);
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora, fauna, label: "pick stand indep".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

fn colonist(world: &World, flora: &Flora, fauna: &mut Fauna, x: u32, z: u32) {
    let Placed::Body { id, .. } = fauna.place_body(world, flora, Founder::Colonist, Spot::Face(Site { x, y: 1, z }), Default::default()).unwrap() else {
        panic!("fixture: a colonist at ({x}, {z})")
    };
    colony::make_colonist(fauna, id).unwrap();
}

/// Two mature vaulttrees without fruit (A and B), a colonist and a store with `room` organic
/// units. Returns the stands' ids.
fn two_trees(room: f64) -> (Session, u64, u64) {
    let mut ids = (0, 0);
    let session = session_with(|world, flora, fauna| {
        for (x, z) in [A, B] {
            flora.place_plant(world, Species::Vaulttree, Site { x, y: 1, z }, PlantStage::Mature).unwrap();
        }
        let id = |(x, z): (u32, u32)| {
            let s = flora.view().stand_at(Site { x, y: 1, z }).expect("fixture: a stand");
            assert_eq!(s.fruit, 0.0, "fixture: no fruit, so gather has nothing on ({x}, {z})");
            s.id
        };
        ids = (id(A), id(B));
        assert_ne!(ids.0, ids.1);
        colonist(world, flora, fauna, 12, 6);
        colony::place_store(fauna, [1.625, 0.5, 1.625], VOXEL_M, room).unwrap();
    });
    (session, ids.0, ids.1)
}

fn ask(session: &Session, args: Value) -> JobsAtReply {
    serde_json::from_value(session.query("jobs_at", &args).unwrap()).unwrap()
}

fn said(r: &JobsAtReply) -> (Value, Value) {
    (serde_json::to_value(r.target).unwrap(), serde_json::to_value(&r.jobs).unwrap())
}

fn paint(session: &Session, op: Value) -> EditReply {
    serde_json::from_value(session.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap()
}

fn designations(session: &Session) -> Vec<colony::query::DesignationRow> {
    serde_json::from_value::<colony::query::ColonyReply>(session.query("colony", &Value::Null).unwrap()).unwrap().designations
}

/// Requirements 2 + 3: **the stand param never bypasses today's filters.** A crown pick of a
/// fruitless tree offers fell only while a store has room for its wood (the fell job's gate),
/// and never gather (nothing to gather); `paint` with the same stand makes a fell order exactly
/// when `jobs_at` offered fell, and never a gather order. An id that names no stand names
/// nothing (no stand target out of thin air).
#[test]
fn a_stand_pick_offers_and_paints_only_what_the_stands_filters_allow() {
    for room in [100.0, 0.0] {
        let (s, a, _) = two_trees(room);
        let crown = ask(&s, json!({"cell": CROWN_A, "animal": -1, "stand": a, "face": 4}));
        let fell = paint(&s, json!({"op":"paint","kind":"fell","at":[CROWN_A],"radius":0.0,"animals":[],"stands":[a],"instant":true}));
        let gather = paint(&s, json!({"op":"paint","kind":"gather","at":[CROWN_A],"radius":0.0,"animals":[],"stands":[a],"instant":true}));
        assert!(!gather.ok, "room {room}: a fruitless tree named by id still has nothing to gather: {gather:?}");
        if room > 0.0 {
            assert_eq!(said(&crown), (json!("stand"), json!(["fell"])), "room {room}");
            assert!(fell.ok && fell.count == 1, "room {room}: one fell order for the named stand: {fell:?}");
        } else {
            assert_eq!(said(&crown), (json!("stand"), json!([])), "room {room}: the store gate refuses fell");
            assert!(!fell.ok, "room {room}: the named stand is still gated: {fell:?}");
        }
        let kinds: Vec<String> = designations(&s).into_iter().map(|d| d.kind).collect();
        let want: Vec<String> = if room > 0.0 { vec!["fell".into()] } else { vec![] };
        assert_eq!(kinds, want, "room {room}: only the orders the filters allow were made");
        let unknown = ask(&s, json!({"cell": CROWN_A, "animal": -1, "stand": 999_999, "face": 4}));
        assert_eq!(said(&unknown), (json!("none"), json!([])), "room {room}: an id with no stand over air");
        s.close();
    }
}

/// Requirement 3: `paint`'s `stands` reach **the stand named**, wherever the stroke's cells
/// are: a stroke over A's crown air naming B fells B (the order sits at B's site, not A's);
/// the same stroke without `stands` resolves nothing (the crown's column holds no tree).
#[test]
fn paint_fells_the_stand_its_stands_name_and_without_them_nothing() {
    let (s, _, b) = two_trees(100.0);
    let none = paint(&s, json!({"op":"paint","kind":"fell","at":[CROWN_A],"radius":0.0,"animals":[],"instant":true}));
    assert!(!none.ok, "no stands, no tree in the stroke's column: {none:?}");
    let named = paint(&s, json!({"op":"paint","kind":"fell","at":[CROWN_A],"radius":0.0,"animals":[],"stands":[b],"instant":true}));
    assert!(named.ok && named.count == 1, "{named:?}");
    let rows = designations(&s);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let at = rows[0].at.expect("a fell order has a place");
    // Within a voxel or two of B's root voxel (x 20, z 4), far from A's (x 5): metres.
    let (bx, bz) = ((f64::from(B.0) + 0.5) * VOXEL_M, (f64::from(B.1) + 0.5) * VOXEL_M);
    assert!((at[0] - bx).abs() <= 2.0 * VOXEL_M && (at[2] - bz).abs() <= 2.0 * VOXEL_M, "the order is at B's site: {at:?} vs ({bx}, {bz})");
    s.close();
}

/// Requirement 2: **a side face of a stand's root cell is the wall, not the stand.** The root
/// cell's top face (1), or no face at all (the frozen payload), names the tree; each side and
/// the underside of the same cell is plain ground with no jobs.
#[test]
fn a_root_cells_side_face_is_its_wall_and_its_top_is_the_stand() {
    let (s, _, _) = two_trees(100.0);
    let root = [i64::from(A.0), 1, i64::from(A.1)];
    let top = ask(&s, json!({"cell": root, "animal": -1, "stand": -1, "face": 1}));
    assert_eq!(said(&top), (json!("stand"), json!(["fell"])), "the top face");
    let frozen = ask(&s, json!({"cell": root, "animal": -1}));
    assert_eq!(said(&frozen), (json!("stand"), json!(["fell"])), "no face, no stand: as before");
    for face in [0, 2, 3, 4, 5] {
        let side = ask(&s, json!({"cell": root, "animal": -1, "stand": -1, "face": face}));
        assert_eq!(said(&side), (json!("ground"), json!([])), "face {face} of the root cell");
    }
    s.close();
}

/// A rock wall at x = 12 (y 2..=8, every z: its column's top is y 8) with a latticevine up its
/// −x side at z = 4 (faces y 2..=5), beads only on (12, 4, 4)'s −x face.
fn vine_wall(world: &mut World, flora: &mut Flora) {
    for z in 0..D {
        for y in 2..=8 {
            world.apply(cubarium_voxel::Command::SetMaterial { x: 12, y, z, material: Material::Rock });
        }
    }
    let id = flora
        .seed_vine(world, VineSeed { root: Site { x: 11, y: 1, z: 4 }, first: Face::new(12, 2, 4, FaceDir::NegX), reserve: 100.0, lineage: None })
        .expect("fixture: the vine");
    for y in 3..=5 {
        assert!(flora.cover_face(world, id, Face::new(12, y, 4, FaceDir::NegX), 1.0), "fixture: cover y {y}");
    }
    assert!(flora.set_spur(Face::new(12, 4, 4, FaceDir::NegX), SpurPhase::Fruit, 1.0e-3), "fixture: beads");
}

/// Requirement 4: **only a covered face is the vine.** The beaded −x face of (12, 4, 4), four
/// cells below its column's top, is the vine with gather; the same cell's uncovered +x face is
/// the bare wall; the air cell on the wall's +x side (in front of the uncovered face) is not
/// the vine either, in `jobs_at` or in `paint`'s gather footprint, while the air cell on the
/// covered side gathers. A covered face without beads offers no gather (gather's own filter).
#[test]
fn only_a_covered_face_or_the_air_in_front_of_it_is_the_vine() {
    let s = session_with(|world, flora, _| vine_wall(world, flora));
    let face = |cell: [i64; 3], face: i64| ask(&s, json!({"cell": cell, "animal": -1, "stand": -1, "face": face}));
    assert_eq!(said(&face([12, 4, 4], 3)), (json!("vine"), json!(["gather"])), "the beaded face");
    assert_eq!(said(&face([12, 4, 4], 4)), (json!("ground"), json!([])), "the same cell's uncovered +x face");
    assert_eq!(said(&face([12, 3, 4], 3)).1, json!([]), "a covered face without beads has nothing to gather");
    let front = ask(&s, json!({"cell": [13, 4, 4], "animal": -1}));
    assert_ne!(said(&front).0, json!("vine"), "the air on the uncovered side");
    assert_eq!(said(&front).1, json!([]));
    let wrong_side = paint(&s, json!({"op":"paint","kind":"gather","at":[[13,4,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(!wrong_side.ok, "a stroke on the uncovered side gathers nothing: {wrong_side:?}");
    let right_side = paint(&s, json!({"op":"paint","kind":"gather","at":[[11,4,4]],"radius":0.0,"animals":[],"instant":true}));
    assert!(right_side.ok && right_side.count == 1, "the air in front of the beads: {right_side:?}");
    s.close();
}
