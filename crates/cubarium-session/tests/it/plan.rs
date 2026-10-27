//! PLAN-LAYER (ORDERS-SIM-B2), the implementer's checks through the session (an independent
//! test pass follows): the `plan` edit opens its diff at once (no drone) and its orders name
//! their piece; `query("colony")` counts each piece's cells by state and `query("plan")` lists
//! the cells, sparse, by chunk; `plan_priority` re-dots the piece's orders; `plan_clear` removes
//! the open work; a box over the edit cap and a cell outside the world are refused. A tiny plain,
//! every knob a check reads set here.

use std::time::Duration;

use cubarium_observatory::Command;
use cubarium_session::{Prepared, Session, SessionOptions, SimParams};
use cubarium_voxel::{Config, Material, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::colony;
use colony::query::{ColonyReply, EditReply, PlanReply};
use serde_json::{Value, json};

const W: u32 = 32;
const H: u32 = 16;
const D: u32 = 12;
const VOXEL_M: f64 = 0.25;

fn knobs() -> FaunaConfig {
    let mut cfg = FaunaConfig::default();
    cfg.settlement.plan.piece_cols = 8;
    cfg.settlement.plan.crews = 1;
    cfg.settlement.plan.edit_max_cells = 64;
    cfg.settlement.orders.levels = 5;
    cfg.settlement.orders.normal = 3;
    cfg
}

/// A soil floor at y = 1 over the plain, day clock off, a store at the plain's corner; paused.
fn session() -> Session {
    let mut config = Config { width: W, height: H, depth: D, voxel_m: VOXEL_M, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..D {
        for x in 0..W {
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    let mut fauna = Fauna::new(knobs());
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    colony::place_store(&mut fauna, [0.375, 0.5, 0.375], VOXEL_M, 100.0).unwrap();
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora: Flora::new(FloraConfig::default()), fauna, label: "plan".into(), exec });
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

fn plan_reply(session: &Session, args: Value) -> PlanReply {
    serde_json::from_value(session.query("plan", &args).unwrap()).unwrap()
}

/// **The edit, the counts, the cells.** A box of two soil cells planned air and a listed air cell
/// planned stone open a Dig and a Build order at once, each naming the one piece; the piece reads
/// two to dig and one to fill (its stone is missing: none stored), and `query("plan")` lists the
/// three cells in their chunk.
#[test]
fn a_plan_edit_opens_its_diff_and_the_ai_sees_it() {
    let s = session();
    let r = edit(&s, json!({"op":"plan","box":{"x":[4,2],"y":[1,1],"z":[3,1]},"target":"air"}));
    assert!(r.ok && r.count == 2 && r.ids.len() == 1, "{r:?}");
    let r2 = edit(&s, json!({"op":"plan","cells":[[6,2,3]],"target":"stone","priority":4}));
    assert!(r2.ok && r2.count == 1 && r2.ids.len() == 1, "{r2:?}");
    let c = colony_reply(&s);
    assert_eq!(c.plan.len(), 1, "one piece: {:?}", c.plan);
    let piece = &c.plan[0];
    assert_eq!((piece.cells, piece.dig, piece.done), (3, 2, 0), "{piece:?}");
    assert_eq!(piece.blocked.get("missing_materials"), Some(&1), "{piece:?}");
    let orders: Vec<_> = c.designations.iter().filter(|d| d.plan == Some(piece.id)).collect();
    assert_eq!(orders.len(), 2, "a dig and a build: {orders:?}");
    let build = orders.iter().find(|d| d.kind == "build").expect("a build order");
    assert_eq!(build.priority, 4, "its fill's dots");
    let p = plan_reply(&s, Value::Null);
    let cells: Vec<_> = p.chunks.iter().flat_map(|ch| ch.cells.iter().map(|c| (c.cell, c.state.clone()))).collect();
    assert_eq!(cells.len(), 3, "{cells:?}");
    assert!(cells.contains(&([4, 1, 3], "dig".into())) && cells.contains(&([5, 1, 3], "dig".into())));
    let chunk = p.chunks[0].chunk;
    assert!(plan_reply(&s, json!({"chunks":[chunk + 1]})).chunks.is_empty(), "a chunk filter");
}

/// **Re-dot and clear.** `plan_priority` sets the piece's orders' dots; `plan_clear` empties the
/// plan and removes its open orders.
#[test]
fn priority_and_clear_change_the_plan() {
    let s = session();
    assert!(edit(&s, json!({"op":"plan","box":{"x":[4,2],"y":[1,1],"z":[3,1]},"target":"air"})).ok);
    let r = edit(&s, json!({"op":"plan_priority","cells":[[4,1,3]],"dots":5}));
    assert!(r.ok && r.count == 1, "{r:?}");
    let c = colony_reply(&s);
    assert!(c.designations.iter().filter(|d| d.plan.is_some()).all(|d| d.priority == 5), "{:?}", c.designations);
    let r = edit(&s, json!({"op":"plan_clear","box":{"x":[3,4],"y":[0,2],"z":[3,1]}}));
    assert!(r.ok && r.count == 2, "{r:?}");
    let c = colony_reply(&s);
    assert!(c.plan.is_empty(), "{:?}", c.plan);
    assert!(c.designations.iter().all(|d| d.plan.is_none()), "{:?}", c.designations);
}

/// **Refused.** A box over `plan.edit_max_cells`, a cell outside the world and an edit naming no
/// cells are errors that change nothing.
#[test]
fn bad_plan_edits_are_refused() {
    let s = session();
    for op in [
        json!({"op":"plan","box":{"x":[0,8],"y":[0,1],"z":[0,8]},"target":"air"}),
        json!({"op":"plan","cells":[[40,1,3]],"target":"soil"}),
        json!({"op":"plan","target":"soil"}),
    ] {
        let r = edit(&s, op.clone());
        assert!(!r.ok && r.error.is_some(), "{op}: {r:?}");
    }
    assert!(colony_reply(&s).plan.is_empty());
}
