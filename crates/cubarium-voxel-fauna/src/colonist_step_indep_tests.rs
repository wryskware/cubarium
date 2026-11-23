use crate::body::{WaterRule, resolve_motion_in};
use crate::{Actions, Fauna, FaunaConfig, Founder, Pose, RouteGraph};
use cubarium_voxel::{Command, Config, DT, Material, Topology, World};
use cubarium_voxel_flora::Site;

const COL: Founder = Founder::Colonist;
const V: f64 = 0.125;
const WIDTH: u32 = 24;
const DEPTH: u32 = 16;
const FLOOR: u32 = 4;
const X: u32 = 8;
const Z: u32 = 8;

fn ground(topology: Topology, layer: impl Fn(u32, u32) -> u32) -> World {
    let mut world = World::empty(Config {
        width: WIDTH, depth: DEPTH, height: 28, voxel_m: V, topology,
        ..Config::default()
    });
    for x in 0..WIDTH {
        for z in 0..DEPTH {
            for y in 1..=layer(x, z) {
                world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
    world
}

fn colonist_config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let p = &mut c.founders[COL.index()];
    // The fixture has a radius of one column and two- and four-layer step limits.
    p.adult_width_m = 2.0 * V;
    p.step_up_m = 2.0 * V;
    p.step_down_m = 4.0 * V;
    c
}

fn cached_graph(world: &World, c: &FaunaConfig) -> std::sync::Arc<RouteGraph> {
    let mut fauna = Fauna::new(c.clone());
    let graph = fauna.routes(&world.view(), COL);
    assert!(std::sync::Arc::ptr_eq(&graph, &fauna.routes(&world.view(), COL)));
    graph
}

fn site(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

fn centre(site: Site) -> (f64, f64) {
    ((f64::from(site.x) + 0.5) * V, (f64::from(site.z) + 0.5) * V)
}

fn linked(graph: &RouteGraph, a: Site, b: Site) -> bool {
    graph.face(a).zip(graph.face(b)).is_some_and(|(i, j)| graph.neighbours(i).any(|n| n == j))
}

#[derive(Clone, Copy)]
struct Pace {
    name: &'static str,
    mass: f64,
    effort: f64,
}

fn cruise(c: &FaunaConfig, f: Founder) -> Pace {
    Pace { name: "cruise", mass: c.founder(f).core.body_max, effort: 1.0 }
}

fn paces(c: &FaunaConfig) -> [Pace; 8] {
    let adult = cruise(c, COL);
    let juvenile = c.founder(COL).core.body_min;
    [
        adult,
        Pace { name: "sprint", effort: crate::gait::sprint_forward(c, COL), ..adult },
        Pace { name: "youth", mass: juvenile, ..adult },
        Pace { name: "youth sprint", mass: juvenile, effort: crate::gait::sprint_forward(c, COL) },
        Pace { name: "wound 0.5", effort: 1.0 - c.predation.wound_slow * 0.5, ..adult },
        Pace { name: "recovery", effort: c.predation.recovery_speed, ..adult },
        // Hold the steering and escape speeds on the test heading to isolate stride.
        Pace { name: "steer 30 degrees", effort: (std::f64::consts::PI / 6.0).cos(), ..adult },
        Pace { name: "obstacle creep", effort: c.teachers.escape_creep, ..adult },
    ]
}

fn held_walk(world: &World, c: &FaunaConfig, founder: Founder, pace: Pace, a: Site, b: Site,
    offset: f64) -> (bool, Pose, u32) {
    let view = world.view();
    let wrap = view.config.wrap_m();
    let (x, z) = centre(a);
    let (dx, dz) = wrap.delta((x, z), centre(b));
    let distance = dx.hypot(dz);
    let heading = dx.atan2(dz);
    let mut pose = Pose {
        x: x + offset * dx / distance, z: z + offset * dz / distance,
        heading_rad: heading, y_m: crate::surface_m(a.y, V),
    };
    let mut y = a.y;
    let phys = c.founder(founder);
    let body = phys.body_at(pace.mass);
    let manifest = c.body_manifest(founder, pace.mass);
    let stride = manifest.cruise_m_per_s * pace.effort * DT;
    let ticks = ((distance - offset) / stride).ceil() as usize + 8;
    let held = Actions { forward: pace.effort, turn: 0.0, feed: 0.0 };
    for _ in 0..ticks {
        resolve_motion_in(&view, &mut pose, &mut y, &manifest, &body, phys.wade_depth_m(&body),
            phys.step_limits(V), c.life.wall_friction, held, WaterRule::of(phys));
        if y == b.y && pose.column_in(V, view.config.wrap()) == Some((i64::from(b.x), b.z)) {
            return (true, pose, y);
        }
    }
    (false, pose, y)
}

// Measure both support frames at the wrap lip. Changing the centre column
// and opening the disc's overlap with the tall riser are distinct events.
#[test]
fn shelf_lip_has_an_open_landing_on_the_higher_support() {
    let c = colonist_config();
    let seam = scenes(&c).swap_remove(2);
    let view = seam.world.view();
    let p = c.founder(COL);
    let body = p.adult_body();
    let r = body.footprint_radius();
    let room = body.headroom_voxels(V);
    let limits = p.step_limits(V);
    let lip = f64::from(WIDTH) * V;
    let z = centre(seam.pairs[0].0).1;
    for (dx, centre_y) in [(-V / 1024.0, FLOOR), (0.0, FLOOR + 1), (V / 1024.0, FLOOR + 1)] {
        let x = lip + dx;
        let column = (x / V).floor() as i64;
        assert_eq!(view.nearest_support(column, Z, FLOOR, limits.down, limits.up), Some(centre_y));
        assert_eq!(crate::body::pose_clear(&view, x, z, FLOOR, r, room, limits), dx <= 0.0);
        assert_eq!(crate::body::pose_penetration(&view, x, z, FLOOR, r, room, limits), dx.max(0.0));
        assert!(crate::body::pose_clear(&view, x, z, FLOOR + 1, r, room, limits));
    }
}

fn check_plain_risers(c: &FaunaConfig, founder: Founder) {
    let step = c.founder(founder).step_limits(V);
    let pace = cruise(c, founder);
    let mut failures = Vec::new();
    for going_up in [true, false] {
        let limit = if going_up { step.up } else { step.down };
        for rise in 1..=limit + 1 {
            // The landing disc still overlaps the solid ledge. From below,
            // that ledge must fit the up limit to count as ground.
            let want = rise <= limit && (going_up || rise <= step.up);
            let world = ground(Topology::Torus, |x, _| FLOOR + if x >= X { rise } else { 0 });
            let low = site(X - 1, FLOOR, Z);
            let high = site(X, FLOOR + rise, Z);
            let (a, b) = if going_up { (low, high) } else { (high, low) };
            let (arrived, pose, layer) = held_walk(&world, c, founder, pace, a, b, 0.0);
            if arrived != want {
                failures.push(format!("{a:?} to {b:?}: expected arrival {want}, ended at {pose:?}, layer {layer}"));
            }
        }
    }
    assert!(failures.is_empty(), "{founder:?} plain risers: {failures:?}");
}

#[test]
fn equal_limit_motors_take_plain_rises_and_drops_within_the_limit() {
    let c = FaunaConfig::default();
    for founder in [Founder::Browser, Founder::Seedporter] {
        check_plain_risers(&c, founder);
    }
}

#[test]
fn the_colonist_motor_requires_clear_landing_headroom_on_plain_risers() {
    check_plain_risers(&colonist_config(), COL);
}

struct Scene {
    name: &'static str,
    world: World,
    pairs: Vec<(Site, Site)>,
}

fn scenes(c: &FaunaConfig) -> Vec<Scene> {
    let mut x_shelf = Scene {
        name: "two-column x shelf",
        world: ground(Topology::Torus, |x, _| match x {
            X..=9 => FLOOR + 1, 10..=17 => FLOOR + 3, _ => FLOOR,
        }),
        pairs: vec![
            (site(X - 1, FLOOR, Z), site(X, FLOOR + 1, Z)),
            (site(X + 1, FLOOR + 1, Z), site(X + 2, FLOOR + 3, Z)),
        ],
    };
    // The three-layer return is within the colonist's down limit and exceeds its up limit.
    x_shelf.pairs.push((site(17, FLOOR + 3, Z), site(18, FLOOR, Z)));
    let z_shelf = Scene {
        name: "two-column z shelf",
        world: ground(Topology::Torus, |_, z| match z {
            Z..=9 => FLOOR + 1, 10..=13 => FLOOR + 3, _ => FLOOR,
        }),
        pairs: vec![
            (site(X, FLOOR, Z - 1), site(X, FLOOR + 1, Z)),
            (site(X, FLOOR, Z - 1), site(X + 1, FLOOR + 1, Z)),
            (site(X, FLOOR + 1, Z + 1), site(X + 1, FLOOR + 3, Z + 2)),
        ],
    };
    let seam = Scene {
        name: "shelf at x wrap",
        world: ground(Topology::Torus, |x, _| match x {
            0 => FLOOR + 1, 1..=7 => FLOOR + 3, 8..=15 => FLOOR + 1, _ => FLOOR,
        }),
        pairs: vec![
            (site(WIDTH - 1, FLOOR, Z), site(0, FLOOR + 1, Z)),
            (site(0, FLOOR + 1, Z), site(1, FLOOR + 3, Z)),
        ],
    };
    let mut wet = Scene {
        name: "wet foot of z shelf",
        world: ground(Topology::Torus, |_, z| match z {
            Z | 13 => FLOOR + 1, 9..=12 => FLOOR + 3, _ => FLOOR,
        }),
        pairs: vec![
            (site(X, FLOOR, Z - 1), site(X, FLOOR + 1, Z)),
            (site(X, FLOOR + 1, Z), site(X, FLOOR + 3, Z + 1)),
            (site(X, FLOOR, 14), site(X, FLOOR + 1, 13)),
            (site(X, FLOOR + 1, 13), site(X, FLOOR + 3, 12)),
        ],
    };
    let water_m = 0.5 * V;
    for x in 0..WIDTH {
        wet.world.apply(Command::AddWater { x: i64::from(x), y: FLOOR + 1, z: Z - 1, volume_m3: water_m * V * V });
    }
    let p = c.founder(COL);
    let depth = wet.world.view().water_depth_m(i64::from(X), FLOOR, Z - 1);
    assert!(depth > 0.0 && depth < p.wade_depth_m(&p.adult_body()));
    vec![x_shelf, z_shelf, seam, wet]
}

#[test]
fn rear_shelf_changes_support_only_after_crossing_in_either_direction() {
    let c = colonist_config();
    let scene = scenes(&c).pop().unwrap();
    let view = scene.world.view();
    let p = c.founder(COL);
    let body = p.adult_body();
    let mut manifest = c.manifest(COL);
    // Land the first tick exactly on the column plane in both directions.
    manifest.cruise_m_per_s = 0.5 * V / DT;
    let held = Actions { forward: 1.0, turn: 0.0, feed: 0.0 };
    let (low, shelf) = scene.pairs[2];
    for (from, to) in [(low, shelf), (shelf, low)] {
        let mut pose = Pose::at_site(from, V);
        pose.heading_rad = if from.z < to.z { 0.0 } else { std::f64::consts::PI };
        let mut y = from.y;
        for expected in [from, to] {
            let motion = resolve_motion_in(&view, &mut pose, &mut y, &manifest, &body,
                p.wade_depth_m(&body), p.step_limits(V), c.life.wall_friction, held, WaterRule::of(p));
            assert!(!motion.blocked);
            assert_eq!(y, expected.y);
            assert_eq!(pose.column_in(V, view.config.wrap()), Some((i64::from(expected.x), expected.z)));
        }
    }
}

#[test]
fn cached_colonist_edges_are_walkable_in_both_directions_at_cruise() {
    let c = colonist_config();
    let mut failures = Vec::new();
    let mut walked = 0;
    for scene in scenes(&c) {
        let graph = cached_graph(&scene.world, &c);
        let mut changed_layer = 0;
        for i in graph.nodes() {
            for j in graph.neighbours(i) {
                let (a, b) = (graph.faces[i], graph.faces[j]);
                assert!(linked(&graph, b, a), "the reverse goal field must see {b:?} to {a:?}");
                changed_layer += usize::from(a.y != b.y);
                walked += 1;
                let (arrived, pose, y) = held_walk(&scene.world, &c, COL, cruise(&c, COL), a, b, 0.0);
                if !arrived {
                    failures.push(format!("{} {a:?} to {b:?}, stopped ({:.9},{y},{:.9})", scene.name, pose.x, pose.z));
                }
            }
        }
        assert!(changed_layer > 0, "{} must have a ledge edge", scene.name);
    }
    println!("cruise checked {walked} directed cached edges");
    assert!(failures.is_empty(), "cruise, {} of {walked} edges failed, first: {:?}",
        failures.len(), failures.first());
}

// A diagonal approach is offered straight only if the graph allows that line.
// It can still reach the same destination by taking its two edges separately.
fn routes_to(graph: &RouteGraph, world: &World, a: Site, b: Site, offset: f64) -> (bool, bool) {
    let from = centre(a);
    let (dx, dz) = world.config().wrap_m().delta(from, centre(b));
    if dx == 0.0 || dz == 0.0 {
        let edge = linked(graph, a, b);
        return (edge, edge);
    }
    let Some((i, j)) = graph.face(a).zip(graph.face(b)) else { return (false, false) };
    let scale = offset / dx.hypot(dz);
    let start = (from.0 + scale * dx, from.1 + scale * dz);
    (graph.walk_line_to(i, start, centre(b), j), graph.path(i, j, 2).is_some())
}

fn check_pace(index: usize) {
    let c = colonist_config();
    let pace = paces(&c)[index];
    let speed = c.body_manifest(COL, pace.mass).cruise_m_per_s * pace.effort;
    let mut stalls = Vec::new();
    let mut missing = Vec::new();
    let mut tried = 0;
    for scene in scenes(&c) {
        let graph = cached_graph(&scene.world, &c);
        for (a, b) in scene.pairs {
            for (from, to) in [(a, b), (b, a)] {
                for offset in [0.0, -0.25 * V, 0.25 * V] {
                    let (arrived, pose, y) = held_walk(&scene.world, &c, COL, pace, from, to, offset);
                    let (direct, reachable) = routes_to(&graph, &scene.world, from, to, offset);
                    tried += 1;
                    let issue = || format!("{} {from:?} -> {to:?}, offset {offset:+.5} m, end ({:.9},{y},{:.9})",
                        scene.name, pose.x, pose.z);
                    if direct && !arrived {
                        stalls.push(issue());
                    }
                    if arrived && !reachable {
                        missing.push(issue());
                    }
                }
            }
        }
    }
    println!("{} {speed:.8} m/s, {tried} cases, {} stalls, {} missing", pace.name, stalls.len(), missing.len());
    for (kind, cases) in [("offered but stalled", &stalls), ("walked but missing", &missing)] {
        for case in cases {
            println!("{kind}: {case}");
        }
    }
    assert!(stalls.is_empty() && missing.is_empty(),
        "the colonist graph and live motor must agree at {} ({speed:.8} m/s), {} stalls and {} missing edges",
        pace.name, stalls.len(), missing.len());
}

#[test]
fn colonist_graph_agrees_at_cruise() { check_pace(0); }
#[test]
fn colonist_graph_agrees_at_sprint() { check_pace(1); }
#[test]
fn colonist_graph_agrees_at_youth_cruise() { check_pace(2); }
#[test]
fn colonist_graph_agrees_at_youth_sprint() { check_pace(3); }
#[test]
fn colonist_graph_agrees_while_wounded() { check_pace(4); }
#[test]
fn colonist_graph_agrees_in_strike_recovery() { check_pace(5); }
#[test]
fn colonist_graph_agrees_at_steering_effort() { check_pace(6); }
#[test]
fn colonist_graph_agrees_at_obstacle_creep() { check_pace(7); }

#[test]
fn the_wrap_shelf_is_linked_when_both_cruise_walks_can_take_it() {
    let c = colonist_config();
    let seam = scenes(&c).swap_remove(2);
    let (a, b) = seam.pairs[0];
    for (from, to) in [(a, b), (b, a)] {
        let (arrived, pose, y) = held_walk(&seam.world, &c, COL, cruise(&c, COL), from, to, 0.0);
        assert!(arrived, "{from:?} to {to:?}, stopped at {pose:?} layer {y}");
    }
    let graph = cached_graph(&seam.world, &c);
    assert!(linked(&graph, a, b) && linked(&graph, b, a));
}

#[test]
fn wide_clearance_cannot_select_between_two_landing_faces() {
    let mut c = colonist_config();
    c.route_line_clearance_m = c.route_clearance_m;
    c.founders[COL.index()].adult_height_m = V;
    // From layer 4 the two faces at 2 and 6 tie. The motor picks 6.
    // The edge owner at 2 can walk to 4. Only checking its reverse rejects the edge.
    let mut world = ground(Topology::Torus, |x, _| if x >= X { FLOOR } else { FLOOR - 2 });
    for z in 0..DEPTH {
        world.apply(Command::SetMaterial { x: i64::from(X - 1), y: FLOOR + 2, z, material: Material::Rock });
    }
    let graph = cached_graph(&world, &c);
    let a = site(X, FLOOR, Z);
    let lower = site(X - 1, FLOOR - 2, Z);
    let upper = site(X - 1, FLOOR + 2, Z);
    assert!(graph.face(lower).is_some());
    assert!(held_walk(&world, &c, COL, cruise(&c, COL), lower, a, 0.0).0);
    assert!(linked(&graph, a, upper) && linked(&graph, upper, a));
    assert!(!linked(&graph, a, lower) && !linked(&graph, lower, a));
}
