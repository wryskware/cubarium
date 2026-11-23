//! **ROUTE-WALK: the walking route graph links the ground the motor walks**
//! (`design/handoffs/route-walk-2026-10-13.md`).
//!
//! In seed 9 of the Veilhound clone world a strip a voxel deep between the depth edge and a
//! wall, a little wider than the adult's disc, had no route-graph node: the graph judged
//! every face with the disc grown by the founding's clearance margin, at the face's centre,
//! while the motor walks the bare disc. Hounds walked the strip both ways; the graph cut the
//! den off from the basin beside it.
//!
//! The fixtures: a straight corridor between two walls, the narrowest odd number of columns
//! the lineage's bare disc fits (so its centre line runs on column centres), with a step
//! down halfway; and one a column narrower than the disc. The lines' clearance
//! (`FaunaConfig::route_line_clearance_m`) is set, from the geometry, so the grown disc does
//! not fit the corridor, as the founding's margin did not fit the strip. No shipped default
//! is asserted: each case takes its widths from the config's body and step.

use crate::{Actions, Activity, Command, Fauna, FaunaConfig, Founder, RouteGraph, Scripted, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use std::f64::consts::FRAC_PI_2;

const V: f64 = 0.125;
const WIDTH: u32 = 64;
const DEPTH: u32 = 32;
const HEIGHT: u32 = 24;
/// The floor's support layer west of the step.
const FLOOR: u32 = 4;
/// The corridor's columns, west and east ends, and the first column of the step down.
const XA: u32 = 24;
const XB: u32 = 40;
const XM: u32 = 32;
/// The corridor's first row.
const Z0: u32 = 12;
/// The seal's columns, across the whole strip.
const SEAL: std::ops::RangeInclusive<u32> = 54..=58;
const EAST: f64 = FRAC_PI_2;
const WEST: f64 = -FRAC_PI_2;

/// Every lineage awake; the walking graph on the bare disc; the lines' disc grown a quarter
/// voxel past a corridor `cols` wide.
fn config(f: Founder, cols: u32) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for g in Founder::ALL {
        c.founders[g.index()].active = Activity::Always;
    }
    let r = c.founder(f).adult_body().footprint_radius();
    c.route_clearance_m = 0.0;
    c.route_line_clearance_m = (0.5 * f64::from(cols) * V - r).max(0.0) + 0.25 * V;
    c
}

/// The narrowest odd column count the bare disc of `f`'s adult fits across, with room.
fn fit_cols(c: &FaunaConfig, f: Founder) -> u32 {
    let r = c.founder(f).adult_body().footprint_radius();
    let mut n = (2.0 * r / V).floor() as u32 + 1;
    if n % 2 == 0 {
        n += 1;
    }
    assert!(f64::from(n) * V > 2.0 * r + 1e-6, "fixture: the corridor has room for the disc");
    n
}

/// Open ground both ends, a corridor `cols` wide between walls from `XA` to `XB` (rows
/// `Z0..Z0 + cols`), its floor a voxel lower from `XM` east (the east plain with it).
fn corridor(c: &FaunaConfig, f: Founder, cols: u32) -> World {
    let step = c.founder(f).step_limits(V);
    assert!(step.up >= 1 && step.down >= 1, "fixture: a one-voxel step is within the lineage's step");
    let room = c.founder(f).adult_body().headroom_voxels(V);
    let mut w = World::empty(VoxelConfig {
        width: WIDTH,
        height: HEIGHT,
        depth: DEPTH,
        voxel_m: V,
        seed: 3,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    // Walls to the world's top (no face on them), and a seal across the strip far from the
    // corridor, so the ring's two plains meet only through it.
    let wall_top = HEIGHT - 1;
    assert!(FLOOR + room + step.up < wall_top, "fixture: the walls are past the lineage's step and headroom");
    for x in 0..WIDTH {
        let floor = if x >= XM { FLOOR - 1 } else { FLOOR };
        for z in 0..DEPTH {
            let in_walls = (XA..=XB).contains(&x) && (z < Z0 || z >= Z0 + cols);
            let top = if in_walls || SEAL.contains(&x) { wall_top } else { floor };
            for y in 1..=top {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
    w
}

fn floor_at(x: u32) -> u32 {
    if x >= XM { FLOOR - 1 } else { FLOOR }
}

fn centre_row(cols: u32) -> u32 {
    Z0 + cols / 2
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: floor_at(x), z }
}

/// **A corridor the bare disc fits is linked end to end on the walking graph, and was not
/// on the grown disc's.** Its centre row is nodes from end to end, in one component with
/// both plains; the graph on the lines' disc (as the founding's margin judged the strip)
/// holds none of it and leaves the plains apart. Straight lines still keep the lines' slack:
/// none crosses the corridor.
#[test]
fn a_corridor_the_body_walks_is_linked_on_the_walking_graph() {
    for f in [Founder::Chorister, Founder::Browser] {
        let c0 = FaunaConfig::default();
        let cols = fit_cols(&c0, f);
        let c = config(f, cols);
        let world = corridor(&c, f, cols);
        let view = world.view();
        let phys = c.founder(f);
        let zc = centre_row(cols);
        let g = c.walking_graph(&view, phys);
        let west = g.face(site(XA - 4, zc)).expect("fixture: the west plain is on the graph");
        let east = g.face(site(XB + 4, zc)).expect("fixture: the east plain is on the graph");
        for x in XA..=XB {
            let i = g.face(site(x, zc)).unwrap_or_else(|| panic!("{f:?}: the corridor's centre row is a node at x = {x}"));
            assert_eq!(g.components[i], g.components[west], "{f:?}: x = {x} is in the plains' component");
        }
        assert_eq!(g.components[west], g.components[east], "{f:?}: the corridor links the plains");
        let grown = RouteGraph::for_founder(&view, phys, c.route_line_clearance_m);
        assert!((XA..=XB).all(|x| grown.face(site(x, zc)).is_none()), "{f:?}: fixture: the grown disc stands nowhere in the corridor");
        assert_ne!(grown.component_of(site(XA - 4, zc)), grown.component_of(site(XB + 4, zc)), "{f:?}: fixture: the grown disc's graph leaves the plains apart");
        let (a, b) = (g.centre(west), g.centre(east));
        assert!(!g.walk_line(west, a, b), "{f:?}: no straight line through the corridor (the lines keep their slack)");
    }
}

/// **A gap narrower than the body stays unlinked.** A column narrower than the disc, the
/// corridor holds no node and the plains stay apart.
#[test]
fn a_gap_narrower_than_the_body_stays_unlinked() {
    for f in [Founder::Chorister, Founder::Browser] {
        let c0 = FaunaConfig::default();
        let r = c0.founder(f).adult_body().footprint_radius();
        let cols = (2.0 * r / V).ceil() as u32 - 1;
        assert!(cols >= 1 && f64::from(cols) * V < 2.0 * r, "fixture: the gap is narrower than the disc");
        let c = config(f, cols);
        let world = corridor(&c, f, cols);
        let view = world.view();
        let g = c.walking_graph(&view, c.founder(f));
        for x in XA..=XB {
            for z in Z0..Z0 + cols {
                assert!(g.face(site(x, z)).is_none(), "{f:?}: no node in the gap at ({x}, {z})");
            }
        }
        let zc = Z0 + cols / 2;
        let (w, e) = (g.component_of(site(XA - 4, zc)), g.component_of(site(XB + 4, zc)));
        assert!(w.is_some() && e.is_some(), "fixture: the plains are on the graph");
        assert_ne!(w, e, "{f:?}: the gap does not link the plains");
    }
}

/// **The motor walks every edge the fix adds.** Each edge of the walking graph that the
/// grown disc's graph lacks is walked by the motor's own walk from centre to centre, both
/// ways; and a body driven straight along the corridor's centre row, east and then west,
/// steps through it, down the step and up it again, end to end.
#[test]
fn the_motor_walks_every_edge_the_fix_adds() {
    let f = Founder::Browser;
    let c0 = FaunaConfig::default();
    let cols = fit_cols(&c0, f);
    let c = config(f, cols);
    let world = corridor(&c, f, cols);
    let view = world.view();
    let phys = c.founder(f);
    let body = phys.adult_body();
    let (r, room, step, wade) = (body.footprint_radius(), body.headroom_voxels(V), phys.step_limits(V), phys.wade_depth_m(&body));
    let g = c.walking_graph(&view, phys);
    let grown = RouteGraph::for_founder(&view, phys, c.route_line_clearance_m);
    let mut added = 0;
    for (i, &a) in g.faces.iter().enumerate() {
        for j in g.neighbours(i) {
            let b = g.faces[j];
            let old = grown.face(a).zip(grown.face(b)).is_some_and(|(p, q)| grown.neighbours(p).any(|k| k == q));
            if old {
                continue;
            }
            added += 1;
            let (pa, pb) = (g.centre(i), g.centre(j));
            // Local coordinates: no edge here crosses the ring's seam.
            assert_eq!(crate::body::motor_walk(&view, pa, pb, a.y, r, wade, room, step, phys.walk_gait(c.life.wall_friction)), Some(b.y), "the motor walks {a:?} -> {b:?}");
        }
    }
    assert!(added > 0, "fixture: the fix adds edges");
    // A body driven along the centre row.
    let zc = centre_row(cols);
    let z = (f64::from(zc) + 0.5) * V;
    let reach = f64::from(XB - XA + 6) * V;
    let m = c.manifest(f);
    let bound = (3.0 * reach / m.cruise_m_per_s / DT).ceil() as usize + 10 * m.cadence_ticks().max(1) as usize;
    for (from, heading, to) in [(XA - 3, EAST, XB + 3), (XB + 3, WEST, XA - 3)] {
        let mut fauna = Fauna::new(c.clone());
        fauna.set_births_enabled(false);
        let mut flora = Flora::new(FloraConfig::default());
        assert!(fauna.apply(&world, Command::IntroduceFounder { x: i64::from(from), z: zc, founder: f, stores: StartingStores::FULL, heading_rad: heading }));
        let id = fauna.animals().last().expect("just placed").id;
        {
            let mut a = fauna.body_mut(id);
            (a.pose.x, a.pose.z, a.pose.heading_rad) = ((f64::from(from) + 0.5) * V, z, heading);
        }
        assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 1.0, turn: 0.0, feed: 0.0 }]))));
        let target = (f64::from(to) + 0.5) * V;
        let mut through = false;
        for _ in 0..bound {
            fauna.step(&world, &mut flora);
            let a = fauna.animals().iter().find(|a| a.id == id).expect("the body");
            if (heading > 0.0 && a.pose.x >= target) || (heading < 0.0 && a.pose.x <= target) {
                through = true;
                break;
            }
        }
        let a = fauna.animals().iter().find(|a| a.id == id).expect("the body");
        assert!(through, "driven {} it walks the corridor end to end within {bound} ticks (at x = {:.3}, z = {:.3}, {:?})", if heading > 0.0 { "east" } else { "west" }, a.pose.x, a.pose.z, a.site);
    }
}

fn step_scene(rise: u32, shelf: bool, second_rise: u32, axis: char, mirrored: bool) -> World {
    let height = |i: u32| match i {
        0..=11 => FLOOR,
        12 if shelf => FLOOR + rise,
        _ if shelf => FLOOR + rise + second_rise,
        _ => FLOOR + rise,
    };
    let mut world = World::empty(VoxelConfig {
        width: 24, depth: 24, height: 32, voxel_m: V,
        ..VoxelConfig::default()
    });
    for x in 0..24 {
        for z in 0..24 {
            let col = if axis == 'x' { x } else { z };
            for y in 1..=height(if mirrored { 23 - col } else { col }) {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
    world
}

/// Hold cruise against the riser. The point-to-point trial trims its final tick;
/// the held-action trial keeps walking for the full tick budget.
fn drive_to(world: &World, c: &FaunaConfig, founder: Founder, axis: char,
    start: (f64, f64), goal: (f64, f64), mut y: u32, stop_at_goal: bool) -> (crate::Pose, u32) {
    let phys = c.founder(founder);
    let m = c.manifest(founder);
    let body = phys.adult_body();
    let step = phys.step_limits(V);
    let delta = (goal.0 - start.0, goal.1 - start.1);
    let distance = delta.0.hypot(delta.1);
    let cruise = m.cruise_m_per_s * DT;
    let mut pose = crate::Pose {
        x: start.0, z: start.1, heading_rad: delta.0.atan2(delta.1), y_m: crate::surface_m(y, V),
    };
    // Retry from the contact pose left by bisection, even if a tick hit the riser.
    for _ in 0..(distance / cruise).ceil() as usize + 4 {
        let fraction_left = if axis == 'x' { (goal.0 - pose.x) / delta.0 } else { (goal.1 - pose.z) / delta.1 };
        let forward = if stop_at_goal { (fraction_left * distance / cruise).clamp(0.0, 1.0) } else { 1.0 };
        if forward * cruise < 1e-12 { break; }
        crate::body::resolve_motion_in(&world.view(), &mut pose, &mut y, &m, &body, phys.wade_depth_m(&body), step,
            c.life.wall_friction, Actions { forward, turn: 0.0, feed: 0.0 }, crate::body::WaterRule::of(phys));
    }
    (pose, y)
}

/// Compare a straight route request to the same held heading in the tick motor.
/// Also ask for the chord to the pose actually reached (which can include a wall slide).
#[test]
fn colonist_step_motor_and_route_probe() {
    let c = FaunaConfig::default();
    let mut disagreements = Vec::new();
    for founder in [Founder::Colonist, Founder::Browser] {
        let phys = c.founder(founder);
        let body = phys.adult_body();
        let r = body.footprint_radius();
        let room = body.headroom_voxels(V);
        let step = phys.step_limits(V);
        let wade = phys.wade_depth_m(&body);
        for rise in 1..=5 {
            for shelf in [false, true] {
                for (axis, diagonal, mirrored) in [('x', false, false), ('z', false, false), ('x', true, false),
                    ('x', false, true), ('z', false, true), ('x', true, true)] {
                    let world = step_scene(rise, shelf, step.up.max(1), axis, mirrored);
                    let view = world.view();
                    for sign in [1.0, -1.0] {
                        let from_y = if sign > 0.0 { FLOOR } else { FLOOR + rise };
                        let to_y = if sign > 0.0 { FLOOR + rise } else { FLOOR };
                        let edge = 12.0 * V;
                        let heading_sign = if mirrored { -sign } else { sign };
                        let normal = |d: f64| edge + heading_sign * d;
                        let across = 10.5 * V;
                        // An adjacent centre, a clear run-up, disc touching the face,
                        // and the last position on the starting side of the lip.
                        for (start_kind, back) in [("centre", 0.5 * V), ("run-up", 2.5 * V),
                            ("tangent", r), ("lip", 1e-9 * V)] {
                            if shelf && sign < 0.0 && back >= V { continue; }
                            let xz = |d: f64| {
                                let side = if diagonal { across + d + back } else { across };
                                if axis == 'x' { (normal(d), side) } else { (side, normal(d)) }
                            };
                            let (start, goal) = (xz(-back), xz(0.5 * V));
                            let (pose, y) = drive_to(&world, &c, founder, axis, start, goal, from_y, true);
                            let walk = |to| crate::body::motor_walk(&view, start, to, from_y, r, wade, room, step, phys.walk_gait(c.life.wall_friction));
                            let reached = (pose.x - goal.0).hypot(pose.z - goal.1) < 1e-8;
                            let intended = walk(goal);
                            let actual = walk((pose.x, pose.z));
                            if intended != reached.then_some(y) || actual != Some(y) || (reached && y != to_y) {
                                disagreements.push(format!("{founder:?} {axis} mirrored={mirrored} diagonal={diagonal} shelf={shelf} rise={rise} {start_kind}: {start:?}@{from_y} -> {goal:?}@{to_y}, live=({:.12},{:.12})@{y}, route={intended:?}, route to live={actual:?}", pose.x, pose.z));
                            }
                            let (held, held_y) = drive_to(&world, &c, founder, axis, start, goal, from_y, false);
                            let held_end = walk((held.x, held.z));
                            if held_end != Some(held_y) {
                                disagreements.push(format!("{founder:?} {axis} mirrored={mirrored} diagonal={diagonal} shelf={shelf} rise={rise} {start_kind}: {start:?}@{from_y}, full cruise to ({:.12},{:.12})@{held_y}, route={held_end:?}", held.x, held.z));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(disagreements.is_empty(), "\n{}", disagreements.join("\n"));
}

/// Check the direct edge in the cached graph the colony consumes. At this shelf both
/// centre-to-centre directions work. A slower approach can stop just short of the lip.
#[test]
fn colonist_step_shelf_enters_the_cached_graph_at_its_walkers_pace() {
    let f = Founder::Colonist;
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[f.index()];
    p.step_up_m = 2.0 * V;
    p.step_down_m = 4.0 * V;
    let world = step_scene(1, true, 2, 'x', false);
    let low = Site { x: 11, y: FLOOR, z: 10 };
    let shelf = Site { x: 12, y: FLOOR + 1, z: 10 };
    // Fix the physical case independent of retuning. A radius-wide landing, with the
    // lip reached exactly at full cruise only for the first pace.
    p.adult_width_m = 2.0 * V;
    for (stride, expected) in [(0.4 * V, true), (0.3 * V, false)] {
        let p = &mut c.founders[f.index()];
        p.cruise_body_lengths_per_s = stride / DT / p.adult_length_m;
        let mut fauna = Fauna::new(c.clone());
        let graph = fauna.routes(&world.view(), f);
        let (a, b) = (graph.face(low).unwrap(), graph.face(shelf).unwrap());
        let (start, goal) = (graph.centre(a), graph.centre(b));
        let (arrived, y) = drive_to(&world, &c, f, 'x', start, goal, low.y, true);
        assert_eq!((arrived.x - goal.0).abs() < 1e-8 && y == shelf.y, expected);
        for (from, to) in [(a, b), (b, a)] {
            assert_eq!(graph.neighbours(from).any(|j| j == to), expected, "stride={stride}");
            assert_eq!(graph.distances(to, 1).contains_key(&from), expected);
        }
    }
}
