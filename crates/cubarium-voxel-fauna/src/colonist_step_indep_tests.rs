use crate::body::{WaterRule, motor_walk, resolve_motion_in};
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

#[test]
fn equal_limits_do_not_read_the_replay_gait() {
    let c = FaunaConfig::default();
    for f in [Founder::Browser, Founder::Seedporter] {
        let p = c.founder(f);
        let step = p.step_limits(V);
        assert_eq!(step.up, step.down);
        let body = p.adult_body();
        let mut alternate = *p;
        alternate.cruise_body_lengths_per_s *= 2.1;
        let mut stopped = *p;
        stopped.cruise_body_lengths_per_s = 0.0;
        let gaits = [p.walk_gait(c.life.wall_friction), alternate.walk_gait(0.0), stopped.walk_gait(1.0)];
        for rise in [0, step.up, step.up + 1] {
            let world = ground(Topology::Torus, |x, _| FLOOR + if x >= X { rise } else { 0 });
            let view = world.view();
            let mut walked = 0;
            for x in X - 2..X + 2 {
                let y = if x < X { FLOOR } else { FLOOR + rise };
                for z in Z - 1..=Z + 1 {
                    let from = centre(site(x, y, z));
                    for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, 1)] {
                        let to = (from.0 + f64::from(dx) * V, from.1 + f64::from(dz) * V);
                        let run = |gait| motor_walk(&view, from, to, y, body.footprint_radius(),
                            p.wade_depth_m(&body), body.headroom_voxels(V), step, gait);
                        let expected = run(gaits[0]);
                        walked += usize::from(expected.is_some());
                        for gait in &gaits[1..] {
                            assert_eq!(run(*gait), expected, "{f:?} rise={rise}, {from:?} to {to:?}");
                        }
                    }
                }
            }
            assert!(walked > 0, "the grid must include a walkable segment");
        }
    }
}

fn check_plain_risers(c: &FaunaConfig, founder: Founder) {
    let step = c.founder(founder).step_limits(V);
    let pace = cruise(c, founder);
    let mut failures = Vec::new();
    for (going_up, limit) in [(true, step.up), (false, step.down)] {
        for (rise, want) in [(limit, true), (limit + 1, false)] {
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
fn the_colonist_motor_takes_plain_rises_and_drops_within_its_directional_limits() {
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
fn route_walk_requires_the_requested_endpoint() {
    let world = ground(Topology::Ring, |_, _| FLOOR);
    let c = colonist_config();
    let p = c.founder(COL);
    let body = p.adult_body();
    let r = body.footprint_radius();
    let from = (V * 2.5, r);
    // Each tick's clamp is less than a nanometre off-line; over the segment
    // it accumulates to a miss. The ring wall fixes the lowest possible z.
    let to = (from.0 + 4.0 * V, r - 3e-9);
    assert_eq!(motor_walk(&world.view(), from, to, FLOOR, r, p.wade_depth_m(&body),
        body.headroom_voxels(V), p.step_limits(V), p.walk_gait(c.life.wall_friction)), None);
}

#[test]
fn straight_route_walk_refuses_a_wall_slide_even_if_it_recovers_the_endpoint() {
    let mut world = ground(Topology::Ring, |_, _| FLOOR);
    for y in FLOOR + 1..=FLOOR + 6 {
        world.apply(Command::SetMaterial { x: i64::from(X), y, z: 4, material: Material::Rock });
    }
    let c = colonist_config();
    let p = c.founder(COL);
    let body = p.adult_body();
    let r = body.footprint_radius();
    let from = (f64::from(X) * V - r - 0.004, 4.5 * V);
    // The outside corner deflects the body toward the ring wall. The ring wall
    // can then cancel the lateral displacement, so endpoint alone is insufficient.
    let to = (f64::from(X + 3) * V, r);
    assert_eq!(motor_walk(&world.view(), from, to, FLOOR, r, p.wade_depth_m(&body),
        body.headroom_voxels(V), p.step_limits(V), p.walk_gait(c.life.wall_friction)), None);
}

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
fn wide_clearance_does_not_offer_a_shelf_a_cruise_walk_refuses() {
    let mut c = colonist_config();
    c.route_line_clearance_m = c.route_clearance_m;
    let p = &mut c.founders[COL.index()];
    p.cruise_body_lengths_per_s = 0.3 * V / DT / p.adult_length_m;
    let seam = scenes(&c).swap_remove(2);
    let (a, b) = seam.pairs[0];
    let (arrived, pose, y) = held_walk(&seam.world, &c, COL, cruise(&c, COL), a, b, 0.0);
    assert!(!arrived, "the gait should stop at the lip, reached {pose:?} layer {y}");
    let graph = cached_graph(&seam.world, &c);
    assert!(graph.face(a).is_some() && graph.face(b).is_some());
    assert!(!linked(&graph, a, b) && !linked(&graph, b, a));
}
