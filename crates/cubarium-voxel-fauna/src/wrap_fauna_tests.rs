//! **WRAP-FAUNA: animals on a torus** (`design/wrap-both-ways-plan-2026-10-23.md` §5.1's FAUNA
//! checks), end to end on a flat torus plain: a walker crosses the z seam and the corner with a
//! continuous pose; its route takes the seam, not the long way; a strike and the prey's answer,
//! what a body senses and the scent it reads are the same with the scene translated across the
//! seam as away from it. Expectations come from the topology alone (a translation of a uniform
//! torus changes nothing); no tuned number is pinned.
//!
//! These read the port half's files (body motion, the A* bound, senses, scent, the strike: the
//! WRAP-FAUNA-PORT package) as much as the route half's, so they are ignored until both halves
//! are merged; run them with `--run-ignored all` then (in a debug build, §1.3).

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod predation_fixture;

use predation_fixture::{HUNTING, animal, animal_mut, drive};
use crate::{Command, Controller, Fauna, FaunaConfig, Founder, Pose, Response, ScentChannel, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World, WrapM};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use std::sync::{Arc, Mutex};

const V: f64 = 0.25;
/// The plain's support face: soil at `y = 1..=2`.
const FLOOR: u32 = 2;
const N: u32 = 48;

/// A flat soil plain `N × N` at 0.25 m on a torus, the clock off.
fn torus_plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: N,
        height: 12,
        depth: N,
        voxel_m: V,
        topology: Topology::Torus,
        seed: 5,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..N {
        for x in 0..i64::from(N) {
            for y in 1..=FLOOR {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn wrap_m(world: &World) -> WrapM {
    world.config().wrap_m()
}

fn introduce(fauna: &mut Fauna, world: &World, f: Founder, stores: StartingStores) -> u64 {
    assert!(fauna.apply(world, Command::IntroduceFounder { x: 8, z: 6, founder: f, stores, heading_rad: 0.0 }), "introducing a {}", f.name());
    fauna.animals().last().expect("just introduced").id
}

/// Put body `id` at `(x, z)` (any lap: put on the world first) facing `heading`.
fn place(fauna: &mut Fauna, world: &World, id: u64, (x, z): (f64, f64), heading: f64) {
    let (x, z) = wrap_m(world).canon(x, z).expect("a torus takes any place");
    let mut a = animal_mut(fauna, id);
    a.pose = Pose { x, z, heading_rad: heading, y_m: f64::from(FLOOR + 1) * V };
    a.site = Site { x: (x / V).floor() as u32, y: FLOOR, z: (z / V).floor() as u32 };
}

/// A walker driven straight on across the z seam (and, heading diagonally from near the far
/// corner, across both seams): every tick's move, the short way, is a step no longer than its
/// pace allows (no teleport); the pose stays on the world; and it ends across the seam, having
/// come the short way.
#[test]
#[ignore = "needs WRAP-FAUNA-PORT merged"]
fn a_walker_crosses_the_z_seam_and_the_corner_with_a_continuous_pose() {
    let world = torus_plain();
    let m = wrap_m(&world);
    let side = f64::from(N) * V;
    for (start, heading, what) in [((6.0, side - 0.4), 0.0, "the z seam"), ((side - 0.4, side - 0.4), std::f64::consts::FRAC_PI_4, "the corner")] {
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(FaunaConfig::default());
        let id = introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
        place(&mut fauna, &world, id, start, heading);
        drive(&mut fauna, id, 1.0, false);
        let mut prev = animal(&fauna, id).pose;
        let mut travel = (0.0, 0.0);
        for t in 0..240 {
            fauna.step_with(&world, &mut flora, 1);
            let p = animal(&fauna, id).pose;
            assert!((0.0..side).contains(&p.x) && (0.0..side).contains(&p.z), "{what}: tick {t}: on the world ({}, {})", p.x, p.z);
            let (dx, dz) = m.delta((prev.x, prev.z), (p.x, p.z));
            assert!((dx * dx + dz * dz).sqrt() < 0.25, "{what}: tick {t}: a step of ({dx}, {dz}) m");
            travel = (travel.0 + dx, travel.1 + dz);
            prev = p;
        }
        // Its unwrapped way, summed tick by tick, carried it past the seam (from 0.4 m short).
        assert!(travel.1 > 0.6, "{what}: it walked on in +z across the seam ({travel:?})");
        if heading > 0.0 {
            assert!(travel.0 > 0.6, "{what}: and in +x across the x seam ({travel:?})");
        }
        // Where it ended is where that way, taken round the torus, lands.
        let end = animal(&fauna, id).pose;
        let landed = m.canon(start.0 + travel.0, start.1 + travel.1).expect("on the torus");
        let (ex, ez) = m.delta(landed, (end.x, end.z));
        assert!(ex.abs() < 1e-6 && ez.abs() < 1e-6, "{what}: it ended where its steps lead, not elsewhere ({ex}, {ez})");
    }
}

/// The walking route from a node on row 1 to one on row `N - 2` is three steps through the
/// seam, not `N - 3` the long way.
#[test]
#[ignore = "needs WRAP-FAUNA-PORT merged"]
fn the_route_takes_the_seam_not_the_long_way() {
    let world = torus_plain();
    let view = world.view();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let g = fauna.routes(&view, Founder::Browser);
    let at = |z: u32| g.face(Site { x: 20, y: FLOOR, z }).expect("a node");
    let path = g.path(at(1), at(N - 2), 8).expect("a short route");
    assert_eq!(path.len(), 4, "three steps: {:?}", path.iter().map(|&i| g.faces[i]).collect::<Vec<_>>());
    assert!(path.iter().any(|&i| g.faces[i].z == 0) && path.iter().any(|&i| g.faces[i].z == N - 1), "through rows 0 and N - 1");
    assert!(g.reaches(at(1), at(N - 2), 3), "reached within three steps");
}

/// What a strike scene does, read relative to the striker: (hits, dodges, the prey alive, the
/// prey's offset from the striker the short way, and the striker's travel), after the strike
/// and three seconds of both answering it.
fn strike_scene(world: &World, lane_z: f64) -> (u64, u64, bool, (f64, f64), (f64, f64)) {
    let m = wrap_m(world);
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = predation_fixture::hunting_config();
    for f in [Founder::Lanternjaw, Founder::Browser] {
        c.founders[f.index()].active = crate::Activity::Always;
    }
    let mut fauna = Fauna::new(c);
    let striker = introduce(&mut fauna, world, Founder::Lanternjaw, HUNTING);
    let prey = introduce(&mut fauna, world, Founder::Browser, StartingStores::FULL);
    place(&mut fauna, world, striker, (6.0, lane_z), 0.0);
    place(&mut fauna, world, prey, (6.0, lane_z + 0.8), 0.0);
    drive(&mut fauna, striker, 0.0, false);
    let start = animal(&fauna, striker).pose;
    let i = fauna.animals().iter().position(|a| a.id == striker).expect("alive");
    fauna.lane(|cx| crate::step::start_strike(cx, i, prey));
    for _ in 0..(3 * cubarium_voxel::TICK_HZ as u32) {
        fauna.step_with(world, &mut flora, 1);
    }
    let l = &fauna.ledger;
    let k = Founder::Lanternjaw.index();
    let alive = fauna.animals().iter().any(|a| a.id == prey);
    let s = animal(&fauna, striker).pose;
    let off = if alive {
        let p = animal(&fauna, prey).pose;
        m.delta((s.x, s.z), (p.x, p.z))
    } else {
        (0.0, 0.0)
    };
    (l.hits_by_founder[k], l.dodges_by_founder[k], alive, off, m.delta((start.x, start.z), (s.x, s.z)))
}

/// A strike whose capsule straddles the z seam, and the prey's answer to it, come out as the
/// same strike far from the seam: the same hit and dodge, the prey alive or not alike, and
/// the two bodies where they were relative to each other (float dust apart).
#[test]
#[ignore = "needs WRAP-FAUNA-PORT merged"]
fn a_strike_and_the_preys_answer_across_the_seam_are_the_strike_far_from_it() {
    let world = torus_plain();
    let side = f64::from(N) * V;
    let across = strike_scene(&world, side - 0.4);
    let away = strike_scene(&world, 0.5 * side - 0.4);
    assert_eq!((across.0, across.1, across.2), (away.0, away.1, away.2), "hits, dodges, the prey alive");
    for (a, b, what) in [(across.3, away.3, "the prey's offset"), (across.4, away.4, "the striker's travel")] {
        assert!((a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6, "{what}: {a:?} across vs {b:?} away");
    }
}

/// A controller recording every observation it is handed, standing still.
struct Recorder(Arc<Mutex<Vec<Vec<f64>>>>);

impl Controller for Recorder {
    fn drive(&mut self, observation: &[f64]) -> Response {
        self.0.lock().expect("one writer").push(observation.to_vec());
        Response::Bounded(crate::Actions::REST)
    }
    fn reset(&mut self) {}
}

/// An observer with a hunter a metre ahead of it, `base` the observer's z: every observation it
/// was handed over two seconds, and the hunter's scent at the faces of the rows about it.
fn sensed_scene(world: &World, base: f64) -> (Vec<Vec<f64>>, Vec<f64>) {
    let mut flora = Flora::new(FloraConfig::default());
    let mut c = FaunaConfig::default();
    for f in [Founder::Lanternjaw, Founder::Browser] {
        c.founders[f.index()].active = crate::Activity::Always;
    }
    let mut fauna = Fauna::new(c);
    let observer = introduce(&mut fauna, world, Founder::Browser, StartingStores::FULL);
    let hunter = introduce(&mut fauna, world, Founder::Lanternjaw, HUNTING);
    place(&mut fauna, world, observer, (6.0, base), 0.0);
    place(&mut fauna, world, hunter, (6.0, base + 1.0), std::f64::consts::PI);
    drive(&mut fauna, hunter, 0.0, false);
    let seen = Arc::new(Mutex::new(Vec::new()));
    fauna.controllers.set(observer, Box::new(Recorder(seen.clone())));
    for _ in 0..(2 * cubarium_voxel::TICK_HZ as u32) {
        fauna.step_with(world, &mut flora, 1);
    }
    let view = world.view();
    let row0 = ((base + 1.0) / V).floor() as i64;
    let cfg = world.config().wrap();
    let mut scent = Vec::new();
    for dz in -6..=6 {
        let z = cfg.z(row0 + dz).expect("a torus row");
        for x in 20u32..28 {
            scent.push(fauna.scent_level(&view, ScentChannel::Hunter, Site { x, y: FLOOR, z }));
        }
    }
    let obs = seen.lock().expect("done").clone();
    (obs, scent)
}

/// What a body senses, and the scent a hunter lays about it, are the same with the scene
/// across the z seam as far from it: each observation equal entry by entry (float dust apart),
/// the scent at the corresponding faces equal.
#[test]
#[ignore = "needs WRAP-FAUNA-PORT merged"]
fn senses_and_scent_are_the_same_across_the_seam_as_far_from_it() {
    let world = torus_plain();
    let side = f64::from(N) * V;
    let (obs_a, scent_a) = sensed_scene(&world, side - 0.4);
    let (obs_b, scent_b) = sensed_scene(&world, 0.5 * side - 0.4);
    assert!(!obs_a.is_empty() && obs_a.len() == obs_b.len(), "observations: {} vs {}", obs_a.len(), obs_b.len());
    for (k, (a, b)) in obs_a.iter().zip(&obs_b).enumerate() {
        assert_eq!(a.len(), b.len(), "observation {k}: its length");
        for (j, (p, q)) in a.iter().zip(b).enumerate() {
            assert!((p - q).abs() <= 1e-6 * (1.0 + p.abs()), "observation {k}, entry {j}: {p} across vs {q} away");
        }
    }
    assert!(scent_b.iter().any(|&s| s > 0.0), "fixture: the hunter laid scent");
    for (k, (p, q)) in scent_a.iter().zip(&scent_b).enumerate() {
        assert!((p - q).abs() <= 1e-9 * (1.0 + p.abs()), "scent at face {k}: {p} across vs {q} away");
    }
}
