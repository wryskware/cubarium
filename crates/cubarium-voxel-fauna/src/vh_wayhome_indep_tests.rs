//! Independent way-home checks on small constructed terrain and the real ground motor.
//! A terrain-graph face mask isolates one node beside a walkable component. The motor
//! still reads solid ground there; the consumers must bridge this graph/ground mismatch.
//! The separate walk-off arena ends in a cliff higher than the configured step down.
//! All geometry, movement and distance knobs used by the cases are explicit.

use super::*;
use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Species};

const VH: Founder = Founder::Chorister;
const V: f64 = 0.5;
const W: u32 = 32;
const D: u32 = 20;

fn site(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

fn set(w: &mut World, s: Site, material: Material) {
    w.apply(WorldCommand::SetMaterial {
        x: i64::from(s.x),
        y: s.y,
        z: s.z,
        material,
    });
}

fn ground(xs: std::ops::Range<u32>, zs: std::ops::Range<u32>) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 10,
        depth: D,
        voxel_m: V,
        seed: 17,
        ..VoxelConfig::default()
    });
    for z in zs {
        for x in xs.clone() {
            set(&mut w, site(x, 2, z), Material::Soil);
        }
    }
    w
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founding.clearance_margin_m = 0.0;
    c.route_clearance_m = 0.0;
    c.route_line_clearance_m = 0.1;
    c.life.wall_friction = 1.0;
    let p = &mut c.founders[VH.index()];
    p.active = Activity::Always;
    p.adult_length_m = 1.0;
    p.adult_width_m = 0.2;
    p.adult_height_m = 0.5;
    p.step_up_m = 0.0;
    p.step_down_m = 0.0;
    p.climbs_walls = false;
    p.cruise_body_lengths_per_s = 1.0;
    p.yaw_cap_rad_per_s = PI;
    p.core.maintenance_per_s = 0.0;
    p.motor_respiration_per_s = 0.0;
    let t = p.pack.as_mut().unwrap();
    t.pack_size = 1;
    t.rest_radius_m = 0.2;
    t.den_radius_m = 0.4;
    t.home_reserve_share = 1.0;
    t.pit_search_m = 2.0;
    t.route_swing_voxels = 0.25;
    t.tactics.retreat_m = 10.0;
    c
}

fn put(f: &mut Fauna, id: u64, s: Site, heading: f64) {
    let mut a = f.body_mut(id);
    a.site = s;
    (a.pose.x, a.pose.z) = centre(s, V);
    a.pose.y_m = crate::surface_m(s.y, V);
    a.pose.heading_rad = heading;
}

fn index(f: &Fauna, id: u64) -> usize {
    f.animals().iter().position(|a| a.id == id).unwrap()
}

fn found(w: &World, c: FaunaConfig, den: Site) -> (Fauna, u64, u64) {
    let mut f = Fauna::new(c);
    let pack = f
        .found_pack_sized(w, den, VH, StartingStores::FULL, 0.0, 1)
        .unwrap();
    let id = f
        .animals()
        .iter()
        .find(|a| a.pack.is_some_and(|m| !m.pup))
        .unwrap()
        .id;
    let teachers = f.config.teachers;
    f.controllers
        .set(id, crate::controller::heuristic(VH, teachers));
    f.set_births_enabled(false);
    (f, pack, id)
}

fn motor(w: &World, f: &mut Fauna, id: u64, act: Actions) -> f64 {
    let a = f.animals()[index(f, id)];
    let p = f.config.founder(VH);
    let g = p.body_at(a.body);
    let m = f.config.body_manifest(VH, a.body);
    let (mut pose, mut y) = (a.pose, a.site.y);
    let motion = crate::body::resolve_motion(
        &w.view(),
        &mut pose,
        &mut y,
        &m,
        &g,
        p.wade_depth_m(&g),
        p.step_limits(V),
        f.config.life.wall_friction,
        act,
    );
    let mut a = f.body_mut(id);
    a.pose = pose;
    a.site = site((pose.x / V).floor() as u32, y, (pose.z / V).floor() as u32);
    motion.delivered_forward
}

fn island_scene() -> (World, Fauna, u64, u64, Site) {
    let mut w = ground(2..28, 2..18);
    let stand = site(9, 2, 9);
    // A wall forces a real turn on the trip home, instead of a straight fallback.
    for z in 6..14 {
        for y in 3..10 {
            set(&mut w, site(13, y, z), Material::Rock);
        }
    }
    let den = site(18, 2, 9);
    let (mut f, pack, id) = found(&w, config(), den);
    put(&mut f, id, stand, FRAC_PI_2);
    let original = f.pack_routes(&w.view(), VH);
    let cache = f.pack_routes.get_mut(&VH.index()).unwrap();
    assert_eq!(
        cache.terrain.len(),
        original.faces.len(),
        "fixture: the dry terrain has no water-masked faces"
    );
    let keep: Vec<_> = original
        .faces
        .iter()
        .map(|s| ![site(8, 2, 9), site(10, 2, 9), site(9, 2, 8), site(9, 2, 10)].contains(s))
        .collect();
    cache.graph = std::sync::Arc::new(cache.terrain.graph(&keep));
    let graph = f.pack_routes(&w.view(), VH);
    let own = graph
        .face(stand)
        .expect("fixture: the isolated stand is a node");
    let home = graph.face(den).unwrap();
    assert_eq!(
        graph.neighbours(own).count(),
        0,
        "fixture: the stand has no edges"
    );
    assert_ne!(graph.components[own], graph.components[home]);
    let a = f.animals()[index(&f, id)];
    let p = f.config.founder(VH);
    let g = p.body_at(a.body);
    let next = site(10, 2, 10);
    assert_eq!(
        graph.components[graph.face(next).unwrap()],
        graph.components[home]
    );
    assert_eq!(
        crate::body::motor_walk(
            &w.view(),
            (a.pose.x, a.pose.z),
            centre(next, V),
            a.site.y,
            g.footprint_radius(),
            p.wade_depth_m(&g),
            g.headroom_voxels(V),
            p.step_limits(V), p.walk_gait(f.config.life.wall_friction)
        ),
        Some(next.y),
        "fixture: the motor walks one voxel diagonally onto the den's component"
    );
    (w, f, pack, id, den)
}

#[test]
fn island_adult_reads_and_walks_its_home_route() {
    let (w, mut f, _, id, den) = island_scene();
    let view = w.view();
    let a = f.animals()[index(&f, id)];
    let p = *f.config.founder(VH);
    let g = p.body_at(a.body);
    let (to, routed) =
        f.lane(|cx| way_home(cx, &view, VH, &a, &g, &p.active_hunter().unwrap(), den));
    assert!(
        routed,
        "the trip uses the connected route rather than a straight fallback"
    );
    assert_eq!(
        crate::body::motor_walk(
            &view,
            (a.pose.x, a.pose.z),
            to,
            a.site.y,
            g.footprint_radius(),
            p.wade_depth_m(&g),
            g.headroom_voxels(V),
            p.step_limits(V), p.walk_gait(f.config.life.wall_friction)
        ),
        Some(den.y),
        "the chosen homeward segment is walkable by this body"
    );
}

#[test]
fn island_adult_recognises_the_home_trip() {
    let (w, mut f, _, id, _) = island_scene();
    let i = index(&f, id);
    assert!(
        f.lane(|cx| must_walk_home(cx, i, &w.view())),
        "a rested adult can afford its reachable trip home"
    );
    crate::pack::warm_den_paths(&mut f);
    let a = f.animals()[i];
    assert!(
        crate::pack::den_way(&f, &a, &w.view()),
        "the adult senses its way home"
    );
}

#[test]
fn island_adult_census_uses_the_dens_component() {
    let (w, mut f, pack, id, _) = island_scene();
    crate::pack::warm_den_paths(&mut f);
    assert_eq!(
        crate::pack::den_reach_census(&f, &w.view()),
        vec![(pack, id, true, true, true)],
        "the adult's anchor and its den sense agree on the reachable component"
    );
}

#[test]
fn ordinary_node_keeps_the_direct_home_route() {
    let w = ground(2..28, 2..18);
    let den = site(18, 2, 9);
    let (mut f, _, id) = found(&w, config(), den);
    put(&mut f, id, site(9, 2, 9), FRAC_PI_2);
    let a = f.animals()[index(&f, id)];
    let p = *f.config.founder(VH);
    let i = index(&f, id);
    assert!(f.lane(|cx| must_walk_home(cx, i, &w.view())));
    assert_eq!(
        f.lane(|cx| way_home(
            cx,
            &w.view(),
            VH,
            &a,
            &p.body_at(a.body),
            &p.active_hunter().unwrap(),
            den
        )),
        (centre(den, V), true),
        "an unobstructed route still goes directly to the den"
    );
}

fn island_pup() -> (World, Fauna, u64, u64, Site) {
    let (w, mut f, pack, _, den) = island_scene();
    let pup = f
        .whelp(&w.view(), pack, 1)
        .expect("the breeder pays for one pup")[0];
    put(&mut f, pup, site(9, 2, 9), FRAC_PI_2);
    (w, f, pack, pup, den)
}

#[test]
fn island_litter_keeps_its_reachable_den() {
    let (w, mut f, pack, pup, _) = island_pup();
    let graph = f.pack_routes(&w.view(), VH);
    let p = *f.config.founder(VH);
    let rec = *f.pack(pack).unwrap();
    let pups = [&f.animals()[index(&f, pup)]];
    assert!(
        crate::pack::litter_walks_home(&w.view(), &graph, rec.den, &pups, &p),
        "the litter on the isolated stand has a walking way home"
    );
    let flora = Flora::new(FloraConfig::default());
    f.tick = 0;
    assert_eq!(
        crate::pack::litter_den(
            &f,
            &w.view(),
            flora.config().species(Species::Glowcap),
            &graph,
            &rec,
            &p.pack.unwrap(),
            &p
        ),
        None,
        "a reachable litter does not move the den"
    );
}

#[test]
fn island_pup_has_a_walkable_homeward_segment() {
    let (w, mut f, _, pup, den) = island_pup();
    let a = f.animals()[index(&f, pup)];
    let p = *f.config.founder(VH);
    let g = p.body_at(a.body);
    let (to, routed) =
        f.lane(|cx| way_home(cx, &w.view(), VH, &a, &g, &p.active_hunter().unwrap(), den));
    assert!(routed);
    let (_, _, d) = gap(a.pose.x, a.pose.z, to.0, to.1, w.config().wrap_m());
    assert!(
        d > V,
        "the pup receives a real homeward segment, not the stand-ahead point"
    );
    assert_eq!(
        crate::body::motor_walk(
            &w.view(),
            (a.pose.x, a.pose.z),
            to,
            a.site.y,
            g.footprint_radius(),
            p.wade_depth_m(&g),
            g.headroom_voxels(V),
            p.step_limits(V), p.walk_gait(f.config.life.wall_friction)
        ),
        Some(den.y)
    );
}

fn rest(w: &World, f: &mut Fauna, id: u64, from: [f64; 2]) -> Actions {
    let i = index(f, id);
    let a = f.animals()[i];
    let p = *f.config.founder(VH);
    let t = p.pack.unwrap();
    let den = f.pack(a.pack.unwrap().pack).unwrap().den;
    // No usable reserve: this case exercises walking off, not a competing trip home.
    f.body_mut(id).reserve = 0.0;
    let mem = Hound {
        gave_up_at: from,
        ..Hound::default()
    };
    f.lane(|cx| {
        rest_off(
            cx,
            i,
            &w.view(),
            &t.tactics,
            &t,
            &p.active_hunter().unwrap(),
            &p.body_at(a.body),
            mem,
            den,
        )
    })
}

fn cliff() -> (World, Fauna, u64, [f64; 2]) {
    let w = ground(3..12, 3..12);
    let mut c = config();
    c.founders[VH.index()].adult_width_m = 0.2;
    let (mut f, _, id) = found(&w, c, site(6, 2, 6));
    put(&mut f, id, site(11, 2, 7), 0.0);
    f.body_mut(id).pose.x += 0.1875;
    (w, f, id, [5.625, 2.75])
}

fn sensed_kicker(f: &mut Fauna, id: u64, from: [f64; 2]) {
    let p = f.config.founder(VH);
    let size = (2.0 * p.pack.unwrap().tactics.kicker_length_ratio * p.adult_length_m)
        .max(f.config.founder(Founder::Loftstrider).adult_length_m);
    let mut percept = crate::perception::Percept::default();
    percept.n = 1;
    percept.tracks[0] = Track {
        known: true,
        id: 900,
        lineage: Founder::Loftstrider.index() as u8,
        class: class::PREY,
        x: from[0],
        z: from[1],
        size_m: size,
        tick: f.tick,
        ..Track::default()
    };
    f.side_mut(|side| {
        side.percepts.insert(id, percept);
    });
    let i = index(f, id);
    let t = f.config.founder(VH).pack.unwrap().tactics;
    assert!(
        retreat_from(
            f,
            i,
            &t,
            cubarium_voxel::WrapM::ring(f64::from(W) * V, f64::INFINITY)
        )
        .is_some(),
        "fixture: the unguarded sensed kicker selects the retreat branch"
    );
}

#[test]
fn walk_off_takes_the_farthest_side_route_and_finishes() {
    for kicker in [false, true] {
        let (w, mut f, id, from) = cliff();
        let start = f.animals()[index(&f, id)];
        let memory_point = if kicker {
            sensed_kicker(&mut f, id, from);
            [start.pose.x, start.pose.z + 2.0]
        } else {
            from
        };
        // A fixed straight-away hold reaches the cliff and keeps asking for a refused step.
        let p = f.config.founder(VH);
        let g = p.body_at(start.body);
        let m = f.config.body_manifest(VH, start.body);
        let (mut straight, mut y) = (start.pose, start.site.y);
        straight.heading_rad = (straight.x - from[0]).atan2(straight.z - from[1]);
        let mut refusals = 0;
        for _ in 0..40 {
            let motion = crate::body::resolve_motion(
                &w.view(),
                &mut straight,
                &mut y,
                &m,
                &g,
                p.wade_depth_m(&g),
                p.step_limits(V),
                f.config.life.wall_friction,
                Actions {
                    forward: 1.0,
                    turn: 0.0,
                    feed: 0.0,
                },
            );
            refusals = if motion.delivered_forward < 1e-6 {
                refusals + 1
            } else {
                0
            };
        }
        assert!(
            refusals > 3,
            "fixture: straight away runs into a cliff the motor refuses"
        );
        let distance = |a: Animal| gap(a.pose.x, a.pose.z, from[0], from[1], w.config().wrap_m()).2;
        let graph = f.pack_routes(&w.view(), VH);
        let far = |s| {
            let (x, z) = centre(s, V);
            gap(x, z, from[0], from[1], w.config().wrap_m()).2
        };
        assert!(
            far(site(11, 2, 8)) > far(site(10, 2, 7)) && far(site(10, 2, 7)) > far(site(11, 2, 7)),
            "fixture: the side route is farther than a second eligible neighbour"
        );
        let own = graph.face(site(11, 2, 7)).unwrap();
        assert!(
            graph
                .neighbours(own)
                .any(|j| graph.faces[j] == site(10, 2, 7))
        );
        let first = rest(&w, &mut f, id, memory_point);
        assert!(
            first.forward > 0.0 && first.turn < 0.0 && first.turn > -1.0,
            "the farthest neighbour is along +z beside the cliff, not the nearer eligible -x neighbour: {first:?}"
        );
        let mut blocked = 0;
        let mut stopped = false;
        for _ in 0..160 {
            let act = rest(&w, &mut f, id, memory_point);
            if act == Actions::REST {
                stopped = true;
                break;
            }
            let moved = motor(&w, &mut f, id, act);
            blocked = if act.forward > 0.0 && moved < 1e-6 {
                blocked + 1
            } else {
                0
            };
            assert!(
                blocked <= 3,
                "walk-off kept pushing a refused heading for {blocked} samples"
            );
        }
        let end = f.animals()[index(&f, id)];
        assert!(
            distance(end) > distance(start) + V,
            "the hound moves farther from its give-up point"
        );
        assert!(stopped, "the walk ends at the side path's farthest node");
        for _ in 0..4 {
            assert_eq!(
                rest(&w, &mut f, id, memory_point),
                Actions::REST,
                "a finished walk stays finished"
            );
        }
    }
}

#[test]
fn equal_distance_neighbour_does_not_restart_a_finished_walk() {
    let w = ground(8..16, 8..9);
    let mut c = config();
    c.founders[VH.index()].adult_width_m = 0.2;
    let (mut f, _, id) = found(&w, c, site(12, 2, 8));
    put(&mut f, id, site(8, 2, 8), FRAC_PI_2);
    // The endpoint and its sole neighbour are equally far from this bisector point.
    let from = [4.5, 3.25];
    let graph = f.pack_routes(&w.view(), VH);
    let own = graph.face(site(8, 2, 8)).unwrap();
    let neighbours: Vec<_> = graph.neighbours(own).collect();
    assert_eq!(neighbours.len(), 1);
    let (x, z) = graph.centre(neighbours[0]);
    assert_eq!(
        gap(4.25, 4.25, from[0], from[1], w.config().wrap_m()).2,
        gap(x, z, from[0], from[1], w.config().wrap_m()).2
    );
    for _ in 0..4 {
        assert_eq!(
            rest(&w, &mut f, id, from),
            Actions::REST,
            "no strictly farther neighbour: rest without oscillation or a straight fallback"
        );
    }
}

#[test]
fn retreat_distance_stops_the_walk_even_with_a_farther_neighbour() {
    let (w, mut f, id, from) = cliff();
    let a = f.animals()[index(&f, id)];
    let d = gap(a.pose.x, a.pose.z, from[0], from[1], w.config().wrap_m()).2;
    for retreat in [d, d - 0.1] {
        std::sync::Arc::make_mut(&mut f.config).founders[VH.index()]
            .pack
            .as_mut()
            .unwrap()
            .tactics
            .retreat_m = retreat;
        assert_eq!(
            rest(&w, &mut f, id, from),
            Actions::REST,
            "at or beyond retreat_m there is no walk-off"
        );
    }
}
