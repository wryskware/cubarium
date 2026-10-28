//! **HELD-STILL, PIT's way out from beside the graph is held**: a pack adult wedged on a face
//! that is not a node of its route graph (pressed against a wall, a node within its footprint)
//! takes `out_of_pit`'s way out; the next interval's turn toward that way is delivered in full,
//! and the way out still holds, so the tactic's walk does not press it back into the wall. It
//! ends on a node face, and lapses once the tactic stops walking it.
//!
//! The probe case (`held_still_probe`, run 1028-115028 s1 from m871): a Veilhound in an
//! emergency alternated a fully delivered turn toward the way out with a refused walk into the
//! riser, and stood still for the whole window. Every case sets the config it relies on.

use super::*;
use crate::{Activity, Command, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::Site;
use std::f64::consts::FRAC_PI_2;

const CH: Founder = Founder::Chorister;
const V: f64 = 0.25;
const FLOOR: u32 = 2;
const EAST: f64 = FRAC_PI_2;
/// The wall's first column (solid from the floor to `WALL_TOP`).
const WALL_X: u32 = 40;
const WALL_TOP: u32 = 14;
const Z: u32 = 12;

/// Soil at `y = 1..=FLOOR` on 64 × 24 columns, and a wall at `x ≥ WALL_X`; the clock off.
fn world() -> World {
    let (width, depth) = (64u32, 24u32);
    let mut w = World::empty(VoxelConfig { width, height: 20, depth, voxel_m: V, seed: 5, day: DayClock { mode: DayMode::Off, ..DayClock::default() }, ..VoxelConfig::default() });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            let top = if x >= i64::from(WALL_X) { WALL_TOP } else { FLOOR };
            for y in 1..=top {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.teachers.motor_refused = 0.5;
    let pk = c.founders[CH.index()].pack.as_mut().unwrap();
    pk.pit_search_m = 4.0;
    pk.pack_size = 1;
    c
}

/// Stand body `id` at column `x` (row `Z`), facing east, its last interval's feedback
/// `delivered` of `attempted`.
fn stand(fauna: &mut Fauna, id: u64, x: u32, delivered: f64) {
    let mut a = fauna.body_mut(id);
    a.pose = Pose { x: (f64::from(x) + 0.5) * V, z: (f64::from(Z) + 0.5) * V, heading_rad: EAST, y_m: crate::surface_m(FLOOR, V) };
    a.site = Site { x, y: FLOOR, z: Z };
    a.founder_state.feedback.attempted_equivalent = 1.0;
    a.founder_state.feedback.delivered_equivalent = delivered;
}

#[test]
fn a_way_out_from_beside_the_graph_holds_through_its_turn_until_a_node_face() {
    let world = world();
    let view = world.view();
    let mut fauna = Fauna::new(config());
    fauna.set_births_enabled(false);
    assert!(fauna.apply(&world, Command::FoundPack { den: Site { x: 8, y: FLOOR, z: Z }, founder: CH, stores: StartingStores::FULL, heading_rad: EAST }));
    let id = fauna.animals().iter().find(|a| a.founder == Some(CH)).unwrap().id;
    let i = fauna.animals().iter().position(|b| b.id == id).unwrap();
    let period = fauna.config.manifest(CH).cadence_ticks().max(1);
    // Fixture: the column against the wall is beside the graph (no node of its own, a node
    // within the footprint), and one further from it is a node face.
    let graph = fauna.pack_routes(&view, CH);
    let a0 = *fauna.animals().iter().find(|a| a.id == id).unwrap();
    let geometry = fauna.config.founder(CH).body_at(a0.body);
    let (own_r, _) = node_radii(&geometry, &fauna.config.founder(CH).hunter.unwrap(), V);
    let site = |x| Site { x, y: FLOOR, z: Z };
    let xz = |x: u32| ((f64::from(x) + 0.5) * V, (f64::from(Z) + 0.5) * V);
    let beside = (20..WALL_X).rev().find(|&x| graph.face(site(x)).is_none() && graph.node_near(site(x), xz(x), own_r).is_some()).expect("fixture: a column beside the graph at the wall");
    let on = (20..beside).rev().find(|&x| graph.face(site(x)).is_some()).expect("fixture: a node face back from the wall");
    let walk = Actions { forward: 1.0, turn: 0.0, feed: 1.0 };

    // Wedged beside the graph: the walk into the wall is replaced by the way out.
    stand(&mut fauna, id, beside, 0.0);
    let out = fauna.lane(|cx| out_of_pit(cx, i, &view, walk)).expect("wedged beside the graph: a way out");
    assert_eq!(out.feed, 0.0, "the way out holds no feed");
    // Its next interval, a turn in place delivered in full: the way out still holds.
    fauna.tick += period;
    stand(&mut fauna, id, beside, 1.0);
    let held = fauna.lane(|cx| out_of_pit(cx, i, &view, walk));
    assert!(held.is_some_and(|o| o.feed == 0.0), "a delivered turn does not end the way out ({held:?})");
    // On a node face it ends: the tactic's walk stands.
    fauna.tick += period;
    stand(&mut fauna, id, on, 1.0);
    assert!(fauna.lane(|cx| out_of_pit(cx, i, &view, walk)).is_none(), "on a node face the walk stands");
    // Back beside the graph, not pressed, with no way out begun: the walk stands.
    fauna.tick += period;
    stand(&mut fauna, id, beside, 1.0);
    assert!(fauna.lane(|cx| out_of_pit(cx, i, &view, walk)).is_none(), "not wedged, no way out held: the walk stands");
    // A way out begun and then not walked for longer than its span lapses.
    stand(&mut fauna, id, beside, 0.0);
    assert!(fauna.lane(|cx| out_of_pit(cx, i, &view, walk)).is_some(), "wedged again: a way out");
    fauna.tick += 3 * period;
    stand(&mut fauna, id, beside, 1.0);
    assert!(fauna.lane(|cx| out_of_pit(cx, i, &view, walk)).is_none(), "a way out not walked lapses");
}

#[path = "held_still_contract_tests.rs"]
mod held_still_contract_tests;
