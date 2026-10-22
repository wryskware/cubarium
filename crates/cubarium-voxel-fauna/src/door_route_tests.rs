//! **DOOR-ROUTE** (implementer's checks; `design/colony-p1-plan-2026-10-21.md` §2.6.1,
//! §3's DOOR-ROUTE row): a door is solid to every lineage but the colonist's, which passes it
//! by the one predicate its route graph and its motor read (`crate::passage_view`).
//!
//! The fixture is a soil plain around the ring cut by two full-height walls: one with a
//! doorway, one shut. The two sides meet only through the doorway, so whether a lineage's
//! graph joins them, and whether its body gets across, follows from the doorway's material
//! alone: open air lets everyone through, a door only the colonist, a wall no one.
//!
//! The route oracle is the monolithic build (`RouteTerrain::oracle_for_walking`), independent
//! of the shared L0 and of the splice, on the view the lineage reads: the world as it is for a
//! wild lineage, the door-open view for the colonist. Nothing tuned is pinned; every
//! expectation comes from the geometry.

use super::predation_fixture::drive;
use crate::{Activity, Fauna, FaunaConfig, Founder, Pose, RouteExport, RouteGraph, RouteTerrain, Spot, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const V: f64 = 0.25;
const W: u32 = 48;
const D: u32 = 12;
const H: u32 = 12;
/// The ground's top layer: every face of the plain.
const G: u32 = 1;
/// The wall with the doorway, and the wall with none.
const DOOR_X: u32 = 16;
const SHUT_X: u32 = 36;
/// The doorway: rows `G + 1..=DOOR_TOP` (1.5 m) over columns `DOOR_Z` (1.5 m) of the wall.
const DOOR_Z: std::ops::Range<u32> = 3..9;
const DOOR_TOP: u32 = 7;
/// A face on each side, and the doorway's floor.
const EAST_FACE: Site = Site { x: 26, y: G, z: 6 };
const WEST_FACE: Site = Site { x: 6, y: G, z: 6 };
const DOORSTEP: Site = Site { x: DOOR_X, y: G, z: 6 };
/// A lone door cell on the west side's plain.
const POST: Site = Site { x: 42, y: G + 1, z: 6 };

const COL: Founder = Founder::Colonist;
const VH: Founder = Founder::Chorister;

fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
}

/// The plain, its walls, the doorway of `doorway` and the door post.
fn world_with(doorway: Material) -> World {
    built(doorway, Material::Door)
}

/// The plain, its walls, the doorway of `doorway` and the post's cell of `post`.
fn built(doorway: Material, post: Material) -> World {
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, seed: 7, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            set(&mut world, x, 0, z, Material::Bedrock);
            set(&mut world, x, G, z, Material::Soil);
        }
        for y in G + 1..H {
            for x in [DOOR_X, SHUT_X] {
                let m = if x == DOOR_X && DOOR_Z.contains(&z) && y <= DOOR_TOP { doorway } else { Material::StoneWall };
                set(&mut world, x, y, z, m);
            }
        }
    }
    // A free-standing door post with open air over it: a one-cell step for a wild lineage,
    // open ground (no face on its top) for the colonist.
    set(&mut world, POST.x, POST.y, POST.z, post);
    world.step_with(1);
    world
}

/// Every doorway cell set to `m`, one edit each.
fn set_doorway(world: &mut World, m: Material) {
    for z in DOOR_Z {
        for y in G + 1..=DOOR_TOP {
            set(world, DOOR_X, y, z, m);
        }
    }
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c
}

/// The colonist, the Veilhound, a walker that does not climb and one that does.
fn lineages(c: &FaunaConfig) -> Vec<Founder> {
    let mut who = vec![COL, VH, Founder::Browser];
    if let Some(climber) = Founder::ALL.into_iter().find(|&k| k != Founder::Loftstrider && c.founder(k).climbs_walls && c.founder(k).flight.is_none()) {
        who.push(climber);
    }
    who
}

/// Lineage `f`'s live walking graph on `world` by the monolithic build, on the view it reads.
fn oracle(c: &FaunaConfig, world: &World, f: Founder) -> RouteGraph {
    let view = world.view();
    let lv = crate::passage_view(&view, f == COL);
    let t = RouteTerrain::oracle_for_walking(&lv, c.founder(f), c.route_clearance_m, c.route_line_clearance_m);
    let mut keep = Vec::new();
    t.wadeable(&view, &mut keep);
    t.graph(&keep)
}

fn joined(g: &RouteGraph) -> bool {
    match (g.component_of(EAST_FACE), g.component_of(WEST_FACE)) {
        (Some(a), Some(b)) => a == b,
        _ => panic!("both sides' faces are nodes"),
    }
}

/// **Every lineage's graph follows the doorway through Air → Door → Wall → Door → Air**,
/// warmed for every lineage first and carried across each edit (one by one, and batched on
/// the pool under `RouteExport::Check`, whose own compare panics on a splice that differs from
/// the whole path): equal to the oracle at every step; the Veilhound's joins the two sides only
/// through open air, the colonist's through air or a door; the doorway's floor is a node of the
/// colonist's graph under a door and of no other lineage's.
#[test]
fn every_graph_follows_the_doorway_through_door_edits() {
    let c = config();
    let who = lineages(&c);
    let mut world = world_with(Material::Air);
    let mut one = Fauna::new(c.clone());
    one.set_route_export(RouteExport::Local);
    let mut batch = Fauna::new(c.clone());
    batch.set_route_export(RouteExport::Check);
    batch.pool_threads = 4;
    for (k, m) in [Material::Air, Material::Door, Material::StoneWall, Material::Door, Material::Air].into_iter().enumerate() {
        if k > 0 {
            set_doorway(&mut world, m);
        }
        let view = world.view();
        one.tick += 1;
        batch.tick += 1;
        batch.warm_routes(&view, &who);
        for &f in &who {
            let want = oracle(&c, &world, f);
            for (name, got) in [("one by one", one.routes(&view, f)), ("batched", batch.routes(&view, f))] {
                if let Some(why) = got.differs_from(&want) {
                    panic!("doorway {m:?}: {f:?}'s graph ({name}) differs from the oracle's: {why}");
                }
                assert!(got.labels_differ().is_none(), "doorway {m:?}: {f:?}'s graph ({name}) carries stale labels");
            }
            let open = m == Material::Air || (m == Material::Door && f == COL);
            assert_eq!(joined(&want), open, "doorway {m:?}: {f:?}'s graph joins the sides exactly when it can pass");
            assert_eq!(want.face(DOORSTEP).is_some(), open, "doorway {m:?}: {f:?} has a node on the doorway's floor exactly when it can pass");
            assert!(f != COL || want.face(POST).is_none(), "the colonist stands on no door's top");
        }
    }
    let (a, b) = (one.route_stats().terrain_spliced, batch.route_stats().terrain_spliced);
    assert!(a > 0 && b > 0, "the edits were carried by the splice ({a} one by one, {b} batched)");
}

/// **A door-free world reads as before**: the door-open view answers every solidity query as
/// the world does (the same bits), the colonist's graph is the graph of its body with doors
/// solid, and its motor moves it exactly as the same motor with doors solid.
#[test]
fn a_world_without_doors_reads_alike_for_the_colonist() {
    let c = config();
    let world = built(Material::Air, Material::Rock);
    let view = world.view();
    let open = view.doors_open();
    assert!(!view.may_hold_doors(), "no door was ever placed");
    for z in 0..D {
        for x in 0..W {
            for y in 0..H {
                let xi = i64::from(x);
                assert_eq!(open.is_solid(xi, y, z), view.is_solid(xi, y, z), "({x}, {y}, {z})");
                assert_eq!(open.is_support(xi, y, z), view.is_support(xi, y, z), "({x}, {y}, {z})");
            }
        }
    }
    let mut fauna = Fauna::new(c.clone());
    let got = fauna.routes(&view, COL);
    let phys = c.founder(COL);
    let t = RouteTerrain::oracle_for_walking(&view, phys, c.route_clearance_m, c.route_line_clearance_m);
    let mut keep = Vec::new();
    t.wadeable(&view, &mut keep);
    assert!(got.differs_from(&t.graph(&keep)).is_none(), "the colonist's graph is its doors-solid graph");
    // The motor: its own manifest against the same manifest under a lineage that does not
    // pass doors, held forward with a turn for long enough to meet the wall.
    let mut solid = c.manifest(COL);
    solid.founder = Founder::Browser;
    assert!(!solid.founder.passes_doors());
    let tracks: Vec<Vec<(Pose, u32)>> = [c.manifest(COL), solid]
        .iter()
        .map(|man| walk(&c, &world, COL, man, east_of_door(), WEST_HEADING, 0.3, 120))
        .collect();
    assert_eq!(tracks[0], tracks[1], "the colonist's motion is the doors-solid motion");
}

const WEST_HEADING: f64 = -std::f64::consts::FRAC_PI_2;

/// A pose in front of the doorway on its east side, facing it.
fn east_of_door() -> Pose {
    Pose { x: (f64::from(DOOR_X) + 3.5) * V, z: 6.0 * V, heading_rad: WEST_HEADING, y_m: 0.0 }
}

/// `ticks` of the ground motor (`body::resolve_motion`) for lineage `f`'s adult under
/// `manifest`, from `pose`, holding full forward and `turn`: the pose and layer after each.
#[allow(clippy::too_many_arguments)]
fn walk(c: &FaunaConfig, world: &World, f: Founder, manifest: &crate::manifest::Manifest, pose: Pose, heading: f64, turn: f64, ticks: u32) -> Vec<(Pose, u32)> {
    let view = world.view();
    let phys = c.founder(f);
    let body = phys.adult_body();
    let mut pose = Pose { heading_rad: heading, ..pose };
    let mut y = G;
    (0..ticks)
        .map(|_| {
            crate::body::resolve_motion(
                &view,
                &mut pose,
                &mut y,
                manifest,
                &body,
                phys.wade_depth_m(&body),
                phys.step_limits(V),
                c.life.wall_friction,
                crate::Actions { forward: 1.0, turn, feed: 0.0 },
            );
            (pose, y)
        })
        .collect()
}

/// Whether a pose stands west of the doorway's wall (crossed it).
fn west_of_wall(p: &Pose) -> bool {
    p.x < f64::from(DOOR_X) * V
}

/// **The body passes as the graph does**: held forward at the doorway, a Veilhound walks
/// through open air and is stopped by a door, as by a wall; a lunge-sized stride (the strike's
/// motion is this motor's, `step::act::advance_lunge`) stops at the door too; the colonist
/// walks through a door and is stopped by a wall. A flyer's body is blocked inside a door's
/// cells and not inside air's.
#[test]
fn a_door_stops_every_body_but_the_colonists() {
    let c = config();
    for m in [Material::Air, Material::Door, Material::StoneWall] {
        let world = world_with(m);
        for f in [COL, VH] {
            let open = m == Material::Air || (m == Material::Door && f == COL);
            let track = walk(&c, &world, f, &c.manifest(f), east_of_door(), WEST_HEADING, 0.0, 200);
            let crossed = track.iter().any(|(p, _)| west_of_wall(p));
            assert_eq!(crossed, open, "doorway {m:?}: {f:?} walks across exactly when it can pass (last {:?})", track.last());
            // One stride far longer than the doorway is deep, from just in front of it.
            let man = c.manifest(f);
            let r = c.founder(f).adult_body().footprint_radius();
            let start = Pose { x: (f64::from(DOOR_X) + 1.0) * V + r + 0.01, ..east_of_door() };
            let mut pose = start;
            let mut y = G;
            let body = c.founder(f).adult_body();
            crate::body::resolve_motion(
                &world.view(),
                &mut pose,
                &mut y,
                &man,
                &body,
                c.founder(f).wade_depth_m(&body),
                c.founder(f).step_limits(V),
                c.life.wall_friction,
                crate::Actions { forward: 4.0 * V / (man.cruise_m_per_s * crate::DT), turn: 0.0, feed: 0.0 },
            );
            assert_eq!(west_of_wall(&pose), open, "doorway {m:?}: {f:?}'s lunge-sized stride crosses exactly when it can pass ({pose:?})");
        }
        // A flyer: its body inside the doorway, just over the floor.
        let flyer = Founder::ALL.into_iter().find(|&k| c.founder(k).flight.is_some()).expect("a flying lineage");
        let phys = c.founder(flyer);
        let shape = crate::flight::Shape::of(phys, &phys.flight.expect("flies"), phys.core.body_max);
        let inside = crate::flight::blocked(&world.view(), shape, (f64::from(DOOR_X) + 0.5) * V, 6.0 * V, f64::from(G + 1) * V + 0.01);
        assert_eq!(inside, m != Material::Air, "doorway {m:?}: a {flyer:?} in the doorway is blocked exactly when the doorway is not air");
    }
}

/// **In the whole tick**: driven forward at a door, the colonist walks through it — standing on
/// the doorway's floor on the way, which step 1 keeps it on — and the Veilhound does not. The
/// doorway's floor is a place to put a colonist and not a Veilhound.
#[test]
fn in_the_tick_the_colonist_walks_through_a_door_and_the_hound_does_not() {
    let c = config();
    let world = world_with(Material::Door);
    for f in [COL, VH] {
        let mut fauna = Fauna::new(c.clone());
        let body = c.founder(f).core.body_max;
        assert_eq!(fauna.check_spot(&world, f, body, Spot::Face(DOORSTEP)).is_ok(), f == COL, "{f:?} on the doorway's floor");
        let start = Site { x: DOOR_X + 3, y: G, z: 6 };
        assert!(fauna.apply(&world, crate::Command::IntroduceFounderOnFace { site: start, founder: f, stores: StartingStores::FULL, heading_rad: WEST_HEADING }), "{f:?} placed");
        let id = fauna.animals().last().expect("placed").id;
        {
            let mut a = fauna.body_mut(id);
            a.pose = Pose { heading_rad: WEST_HEADING, ..east_of_door() };
        }
        drive(&mut fauna, id, 1.0, false);
        let mut flora = Flora::new(FloraConfig::default());
        let (mut crossed, mut on_step) = (false, false);
        for _ in 0..300 {
            fauna.step_with(&world, &mut flora, 1);
            let Some(a) = fauna.view().animal(id).copied() else {
                panic!("{f:?} left the world (on the doorway's floor: {on_step})");
            };
            on_step |= a.site.x == DOOR_X;
            if west_of_wall(&a.pose) {
                crossed = true;
                break;
            }
        }
        assert_eq!(crossed, f == COL, "{f:?} walks through the door exactly when it passes doors");
        assert_eq!(on_step, f == COL, "{f:?} stood on the doorway's floor on the way");
    }
}

/// The controller transports the planner's answer into the whole tick. It never
/// supplies a prescribed heading or stride: every action comes from walk_target.
struct RouteAnswer(crate::Actions);
impl crate::controller::Controller for RouteAnswer {
    fn drive(&mut self, _: &[f64]) -> crate::controller::Response {
        crate::controller::Response::Bounded(self.0)
    }
    fn reset(&mut self) {}
}

fn route_ticks(world: &World, f: Founder, ticks: usize) -> Vec<Pose> {
    try_route_ticks(world, f, ticks).expect("the walker is placed on its start face")
}

/// `route_ticks`, or `None` when the lineage can't be introduced on the start face (a
/// lineage that never stands on open ground).
fn try_route_ticks(world: &World, f: Founder, ticks: usize) -> Option<Vec<Pose>> {
    let mut fauna = Fauna::new(config());
    let start = Site { x: DOOR_X + 3, y: G, z: 6 };
    if !fauna.apply(world, crate::Command::IntroduceFounderOnFace {
        site: start, founder: f, stores: StartingStores::FULL, heading_rad: WEST_HEADING,
    }) {
        return None;
    }
    let id = fauna.animals().last().unwrap().id;
    let mut flora = Flora::new(FloraConfig::default());
    let mut poses = Vec::new();
    for _ in 0..ticks {
        let action = fauna.lane(|cx| super::glider::walk_target(
            cx, 0, &world.view(), &flora.view(), &[(0.0, 1, WEST_FACE)],
            f64::from(W) * V, 0.0,
        )).map_or(crate::Actions::REST, |(action, _)| action);
        fauna.controllers.set(id, Box::new(RouteAnswer(action)));
        fauna.step_with(world, &mut flora, 1);
        poses.push(fauna.view().animal(id).expect("route walker survives").pose);
    }
    Some(poses)
}

#[test]
fn route_driven_door_crossing_and_wall_controls() {
    for material in [Material::Air, Material::Door, Material::StoneWall] {
        let mut world = built(material, Material::Air);
        // Full-height opening: no roof or step can explain a refusal.
        for z in DOOR_Z {
            for y in G + 1..H {
                set(&mut world, DOOR_X, y, z, material);
            }
        }
        world.step_with(1);
        for f in [COL, VH] {
            let poses = route_ticks(&world, f, 300);
            let crossed = poses.iter().any(west_of_wall);
            assert_eq!(crossed, material == Material::Air || (material == Material::Door && f == COL),
                "route-driven crossing: material {material:?}, lineage {}, final {:?}", f.index(), poses.last());
        }
    }
}

#[test]
fn introduction_accepts_the_colonist_on_the_doorway_floor() {
    let world = world_with(Material::Door);
    for f in [COL, VH] {
        let mut fauna = Fauna::new(config());
        assert_eq!(fauna.apply(&world, crate::Command::IntroduceFounderOnFace {
            site: DOORSTEP, founder: f, stores: StartingStores::FULL, heading_rad: WEST_HEADING,
        }), f == COL);
    }
}

#[test]
fn keyless_current_and_fallback_routes_use_the_requested_lineage() {
    let world = world_with(Material::Door);
    let full = world.view();
    let mut view = cubarium_voxel::VoxelView::of_terrain(full.config, full.material, full.ledger);
    view.free = full.free;
    assert!(view.solid_cache_key().is_none());
    let mut fauna = Fauna::new(config());
    for f in [COL, VH] {
        assert_eq!(joined(&fauna.routes_current(&view, f).unwrap()), f == COL);
        assert_eq!(joined(&fauna.routes_any(&view, f)), f == COL);
    }
    // A different lineage's warmed graph must not become the fallback.
    fauna.routes(&full, VH);
    assert!(joined(&fauna.routes_any(&view, COL)));
}

/// Emit poses for the same test at the test-only baseline commit and implementation
/// commit. The lab job compares these lines exactly; no world hashes or tuned values.
#[test]
fn door_free_all_lineage_pose_trace() {
    let world = built(Material::Air, Material::Rock);
    for f in Founder::ALL {
        let Some(poses) = try_route_ticks(&world, f, 240) else { continue };
        for (tick, pose) in poses.iter().enumerate() {
            println!("DOOR_VIEW_POSE {} {tick} {pose:?}", f.index());
        }
    }
}
