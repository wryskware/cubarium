//! **VH-WAYHOME regression tests.** A Veilhound standing on a route-graph node with no edge,
//! a voxel off the component that holds its den, reads a way home from the ground its motor
//! walks ([`crate::pack::stand_node`]), and a hound lying up walks off the point it gave up at
//! only by steps its graph and motor admit, never pressing a cliff it cannot pass.
//!
//! The fixture is the ground seed 1's terrarium-wide world stood a hound on for two hours
//! (2026-10-27, save `m000532`: columns 159..=179 by rows 63..=79 around hound 179 at
//! (169, 41, 72)), every column's top copied, lowered 26 voxels, at the world's 0.125 m
//! voxel: a ramp rising one voxel a column toward +x and +z, broken by a cliff from row 73.
//! The shipped knobs stand except where a case sets one; no tuned number is asserted.

use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const V: f64 = 0.125;
/// The fixture's first column and row in the save, and how far its tops were lowered.
const X0: u32 = 159;
const Z0: u32 = 63;
const DROP: u32 = 26;

/// Each row's column tops (voxel y) as the save holds them, rows 63..=79 by columns 159..=179.
const TOPS: [[u32; 21]; 17] = [
    [28, 28, 28, 28, 28, 28, 28, 29, 30, 31, 32, 32, 33, 34, 35, 36, 37, 37, 39, 42, 43],
    [28, 28, 28, 28, 28, 29, 29, 30, 31, 32, 32, 33, 34, 35, 36, 37, 38, 40, 42, 42, 43],
    [29, 29, 29, 29, 29, 29, 30, 31, 32, 33, 33, 34, 35, 36, 37, 38, 39, 40, 42, 42, 43],
    [30, 29, 29, 29, 30, 30, 31, 32, 33, 34, 34, 35, 36, 37, 38, 39, 41, 42, 43, 43, 44],
    [31, 30, 30, 30, 31, 31, 32, 33, 34, 35, 35, 36, 37, 38, 39, 40, 41, 43, 44, 45, 45],
    [31, 31, 31, 31, 31, 32, 33, 34, 35, 36, 36, 37, 38, 39, 40, 41, 43, 44, 45, 46, 46],
    [32, 32, 32, 32, 32, 33, 34, 35, 36, 37, 38, 38, 39, 40, 41, 42, 44, 45, 46, 47, 47],
    [33, 32, 32, 33, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49],
    [34, 33, 33, 34, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50],
    [34, 34, 34, 35, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51],
    [35, 35, 35, 36, 37, 37, 38, 39, 40, 41, 42, 45, 49, 51, 52, 52, 52, 53, 53, 53, 53],
    [36, 36, 36, 37, 38, 38, 39, 40, 41, 47, 50, 51, 52, 54, 55, 55, 56, 56, 56, 56, 56],
    [37, 37, 37, 38, 39, 39, 41, 46, 51, 52, 54, 55, 56, 57, 58, 58, 59, 59, 59, 59, 59],
    [38, 38, 38, 39, 40, 42, 50, 52, 54, 55, 57, 58, 59, 59, 60, 61, 61, 61, 61, 61, 61],
    [39, 39, 39, 41, 49, 51, 54, 56, 57, 58, 59, 60, 60, 61, 61, 62, 62, 62, 62, 62, 62],
    [40, 41, 47, 51, 53, 55, 57, 58, 59, 59, 60, 61, 61, 62, 62, 63, 63, 63, 63, 64, 64],
    [47, 50, 52, 55, 57, 58, 59, 59, 60, 60, 61, 62, 62, 63, 63, 64, 64, 64, 65, 65, 65],
];

/// The fixture's face for the save's column `(x, z)`.
fn face(x: u32, z: u32) -> Site {
    Site { x: x - X0, y: TOPS[(z - Z0) as usize][(x - X0) as usize] - DROP, z: z - Z0 }
}

fn ground() -> World {
    let mut world = World::empty(VoxelConfig {
        width: TOPS[0].len() as u32,
        height: 48,
        depth: TOPS.len() as u32,
        voxel_m: V,
        seed: 1,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for (z, row) in TOPS.iter().enumerate() {
        for (x, &top) in row.iter().enumerate() {
            for y in 1..=top - DROP {
                world.apply(WorldCommand::SetMaterial { x: x as i64, y, z: z as u32, material: Material::Soil });
            }
        }
    }
    world
}

/// The hound's face: the edgeless node it stood on, and where on it it stood (metres).
fn hound_face() -> Site {
    face(169, 72)
}
const HOUND_XZ: (f64, f64) = ((169.04 - X0 as f64) * V, (72.72 - Z0 as f64) * V);
/// Its den: a face of the ramp's own component, 4 columns down the ramp.
fn den() -> Site {
    face(165, 70)
}

/// One hungry grown Veilhound founded at the den, under its heuristic, moved onto the
/// hound's face. Returns the fauna and its id.
fn scene(config: FaunaConfig, world: &World) -> (Fauna, u64) {
    let mut fauna = Fauna::new(config);
    fauna.set_births_enabled(false);
    fauna.found_group(world, den(), VH, StartingStores::FULL, 0.0, 1).first().copied().expect("a pack of one");
    let id = fauna.animals().iter().find(|a| a.founder == Some(VH)).expect("the hound").id;
    let teachers = fauna.config.teachers;
    fauna.controllers.set(id, crate::controller::heuristic(VH, teachers));
    let s = hound_face();
    {
        let mut a = fauna.body_mut(id);
        a.site = s;
        (a.pose.x, a.pose.z) = HOUND_XZ;
        a.pose.y_m = crate::surface_m(s.y, V);
        a.eating = true;
    }
    fauna.pack_routes.clear();
    (fauna, id)
}

fn config() -> FaunaConfig {
    let mut config = FaunaConfig::default();
    config.founders[VH.index()].active = Activity::Always;
    config
}

fn index(fauna: &Fauna, id: u64) -> usize {
    fauna.animals().iter().position(|a| a.id == id).expect("a live body")
}

/// The fixture holds the blocked geometry: the hound's face is a node with no edge, and a
/// node a column off it lies in the den's component.
fn assert_fixture(fauna: &mut Fauna, world: &World) {
    let graph = fauna.pack_routes(&world.view(), VH);
    let own = graph.face(hound_face()).expect("fixture: the hound's face is a node");
    assert_eq!(graph.neighbours(own).count(), 0, "fixture: the hound's node has no edge");
    let den_k = graph.components[graph.face(den()).expect("fixture: the den is a node")];
    assert_ne!(graph.components[own], den_k, "fixture: the hound's own node is not in the den's component");
    let beside = [face(168, 72), face(169, 71)];
    assert!(beside.iter().any(|&s| graph.face(s).is_some_and(|j| graph.components[j] == den_k)), "fixture: a node a column off is in the den's component");
}

/// Defect: a hound on an edgeless node read its walking component as that one node, holding
/// no den: no trip home, no way home (seed 1, both grown hounds). Fed, out of phase, with the
/// reserve for the trip, it walks home on its route.
#[test]
fn a_hound_on_an_edgeless_node_beside_its_dens_component_walks_home() {
    let world = ground();
    let (mut fauna, id) = scene(config(), &world);
    assert_fixture(&mut fauna, &world);
    let view = world.view();
    let i = index(&fauna, id);
    assert!(fauna.lane(|cx| crate::pack::must_walk_home(cx, i, &view)), "it has a trip home it can afford");
    let phys = *fauna.config.founder(VH);
    let a = fauna.animals()[i];
    let h = phys.active_hunter().unwrap();
    let ((x, z), routed) = fauna.lane(|cx| crate::pack::way_home(cx, &view, VH, &a, &phys.body_at(a.body), &h, den()));
    assert!(routed, "its way home is on its route graph, not the straight line to its den: sent to ({x:.3}, {z:.3})");
}

/// Defect: lying up with no trip home it can afford, a hound walked straight off the point it
/// gave up at, and with a cliff across that heading pressed it for good (seed 1's hound 179:
/// forward 1, motor refused, two hours). Over twenty seconds of the sim it never stands
/// pressed: it walks off by steps its motor takes, or it rests.
#[test]
fn a_hound_lying_up_never_presses_the_cliff_it_would_walk_off_into() {
    let world = ground();
    let mut config = config();
    // No trip home is affordable, so the walk off the give-up point is what it does.
    config.founders[VH.index()].pack.as_mut().expect("a pack table").home_reserve_share = 0.0;
    let (mut fauna, id) = scene(config, &world);
    assert_fixture(&mut fauna, &world);
    let tac = fauna.config.founder(VH).pack.unwrap().tactics;
    // Lying up (its wound at the lie-up threshold, laid up already), given up 5 m behind it:
    // the straight walk off heads up the ramp into the cliff (as hound 179's did).
    let (x, z) = HOUND_XZ;
    let gave_up_at = [x + 0.61, z - 4.97];
    assert!(4.97f64.hypot(0.61) < tac.retreat_m, "the case needs the point inside retreat_m");
    fauna.body_mut(id).wound = tac.lie_up_wound;
    fauna.side_mut(|s| {
        s.lying_up.insert(id, crate::side::On);
        s.hounds.insert(id, crate::Hound { gave_up_at, gave_up_tick: 1, ..Default::default() });
    });
    let mut flora = Flora::new(FloraConfig::default());
    let ticks = 20 * u64::from(crate::TICK_HZ);
    let min_s = 5.0;
    let mut worst = 0;
    for _ in 0..ticks {
        fauna.step(&world, &mut flora);
        worst = worst.max(fauna.stuck_by_founder(min_s)[VH.index()]);
    }
    let a = fauna.animals()[index(&fauna, id)];
    assert!(fauna.side().lying_up.contains_key(&id), "it is still lying up (the case is the walk off)");
    assert_eq!(worst, 0, "never pressed and still for {min_s} s; ended at ({:.2}, {:.2}) holding {:?}", a.pose.x, a.pose.z, a.founder_state.held);
}
