//! **PLAN-LAYER-TESTS** (independent pass on PLAN-LAYER, ORDERS-SIM-B2), through the session's
//! colony edit and queries: **dots are kept per planned cell and carried by the piece's
//! orders.** From the brief: "each planned cell keeps its dots"; "every plan piece is an offer
//! with priority dots, like every other order". How a piece's mixed dots fold into one order
//! is not specified, so the order checks use pieces whose cells share their dots. Every knob
//! a check reads is set here.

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

/// A soil floor at y = 1, rock under it, pieces of 8 columns, five dot levels; paused, no
/// colonist (nothing works the orders while the dots are read).
fn session() -> Session {
    let mut cfg = FaunaConfig::default();
    cfg.settlement.plan.piece_cols = 8;
    cfg.settlement.plan.crews = 1;
    cfg.settlement.plan.edit_max_cells = 64;
    cfg.settlement.orders.levels = 5;
    cfg.settlement.orders.normal = 3;
    let mut config = Config { width: W, height: H, depth: D, voxel_m: VOXEL_M, ..Default::default() };
    config.day.mode = cubarium_voxel::weather::DayMode::Off;
    let mut world = World::empty(config);
    for z in 0..D {
        for x in 0..W {
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 0, z, material: Material::Rock });
            world.apply(cubarium_voxel::Command::SetMaterial { x: x.into(), y: 1, z, material: Material::Soil });
        }
    }
    let mut fauna = Fauna::new(cfg);
    colony::install(&mut fauna).unwrap();
    fauna.ecs_mut().insert_resource(colony::Geometry::new(world.config()));
    let exec = SimParams { threads: 1, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec: exec.clone(), ..Default::default() });
    session.install(Prepared { world, flora: Flora::new(FloraConfig::default()), fauna, label: "plan-dots".into(), exec });
    session.command(Command::Pause);
    session.query("colony", &Value::Null).unwrap();
    session
}

fn edit(s: &Session, op: Value) -> EditReply {
    let r: EditReply = serde_json::from_value(s.edit(&json!({ "colony": op }), Duration::from_secs(5)).unwrap()).unwrap();
    assert!(r.ok, "{op}: {r:?}");
    r
}

/// Each planned cell's dots, as `query("plan")` lists them.
fn cell_dots(s: &Session) -> Vec<([u32; 3], u8)> {
    let p: PlanReply = serde_json::from_value(s.query("plan", &Value::Null).unwrap()).unwrap();
    p.chunks.iter().flat_map(|c| c.cells.iter().map(|r| (r.cell, r.priority))).collect()
}

/// The dots of the open orders naming the piece that plans `cell`.
fn order_dots(s: &Session, cell: [u32; 3]) -> Vec<u8> {
    let p: PlanReply = serde_json::from_value(s.query("plan", &Value::Null).unwrap()).unwrap();
    let piece = p.chunks.iter().flat_map(|c| c.cells.iter()).find(|r| r.cell == cell).expect("planned").piece;
    let c: ColonyReply = serde_json::from_value(s.query("colony", &Value::Null).unwrap()).unwrap();
    c.designations.iter().filter(|d| d.plan == Some(piece)).map(|d| d.priority).collect()
}

/// **Dots per cell, carried by each piece's orders.** Piece A (two cells, 2 dots) and piece B
/// (two cells, 5 dots) are planned air; each cell lists its own dots and each piece's Dig order
/// carries its piece's. Re-dotting one of A's cells changes that cell only (A's other cell and
/// B keep theirs); a later edit planning another cell in A leaves A's earlier cells' dots as
/// they were; re-dotting all of A's cells to 4 moves A's order to 4 and leaves B's at 5.
/// Catches dots held per piece (one edit overwriting its neighbours'), dots lost on a later
/// edit, and orders that keep the dots they opened with.
#[test]
fn dots_are_kept_per_cell_and_carried_by_each_pieces_orders() {
    let s = session();
    let (a0, a1, a2) = ([2, 1, 3], [3, 1, 3], [4, 1, 3]);
    let (b0, b1) = ([20, 1, 3], [21, 1, 3]);
    edit(&s, json!({"op":"plan","cells":[a0, a1],"target":"air","priority":2}));
    edit(&s, json!({"op":"plan","box":{"x":[20,2],"y":[1,1],"z":[3,1]},"target":"air","priority":5}));
    let dots = cell_dots(&s);
    for (c, d) in [(a0, 2), (a1, 2), (b0, 5), (b1, 5)] {
        assert!(dots.contains(&(c, d)), "cell {c:?} at {d} dots: {dots:?}");
    }
    assert_eq!(order_dots(&s, a0), vec![2], "A's Dig order carries A's dots");
    assert_eq!(order_dots(&s, b0), vec![5], "B's Dig order carries B's dots");

    let r = edit(&s, json!({"op":"plan_priority","cells":[a0],"dots":4}));
    assert_eq!(r.count, 1);
    let dots = cell_dots(&s);
    for (c, d) in [(a0, 4), (a1, 2), (b0, 5), (b1, 5)] {
        assert!(dots.contains(&(c, d)), "after one re-dot, cell {c:?} at {d} dots: {dots:?}");
    }

    edit(&s, json!({"op":"plan","cells":[a2],"target":"air","priority":1}));
    let dots = cell_dots(&s);
    for (c, d) in [(a0, 4), (a1, 2), (a2, 1)] {
        assert!(dots.contains(&(c, d)), "after another edit in A, cell {c:?} at {d} dots: {dots:?}");
    }

    edit(&s, json!({"op":"plan_priority","box":{"x":[2,3],"y":[1,1],"z":[3,1]},"dots":4}));
    assert_eq!(order_dots(&s, a0), vec![4], "A's order follows its cells' new dots");
    assert_eq!(order_dots(&s, b0), vec![5], "B's order is untouched");
}
