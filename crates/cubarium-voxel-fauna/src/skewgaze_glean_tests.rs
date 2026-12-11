//! SKEWGAZE-GLEAN: a hungry skewgaze perched on leaves gleans the settled rimlings straight below
//! it, gives up on a pod it cannot close on and hunts another, and hunts while starving with room
//! in its stomach.
//!
//! Expectations come from the brief's rule and the knobs (bill reach, glean depth, catch cooldown,
//! give-up and skip times), on a hand-built scene: each geometry is placed at a stated share of a
//! knob, and the clocks are read from the knobs, so no shipped default is pinned. Decisions are
//! driven through the bird's own steering on the frozen view ([`steer_own`]); a claim on a pod is
//! what a catch is at the decision (the act's serial pass takes the head, as the existing hunting
//! tests show).

use crate::pods::{AgeBin, PodBins, PodState, RimlingPod};
use crate::skewgaze::steer_own;
use crate::{Animal, Command, Fauna, FaunaConfig, Food, Founder, Perch, PerchAnchor, PerchKind, Pose, StartingStores, Steer};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Config as VoxelConfig, DT, Topology, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const SG: Founder = Founder::Skewgaze;

/// A 16 m torus of air at 0.25 m, the day clock off; no plants (the steering reads the perch's
/// kind, not its plant).
fn scene() -> (World, Flora, Fauna) {
    let world = World::empty(VoxelConfig {
        width: 64,
        height: 64,
        depth: 64,
        voxel_m: 0.25,
        topology: Topology::Torus,
        seed: 5,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    let flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let mut fauna = Fauna::new(FaunaConfig::default());
    fauna.set_births_enabled(false);
    (world, flora, fauna)
}

fn body(fauna: &Fauna, id: u64) -> Animal {
    *fauna.animals().iter().find(|a| a.id == id).expect("the body")
}

/// A lone skewgaze, its feet at `feet`, perched on a crown top when `perched`, its eating latch on.
fn bird(fauna: &mut Fauna, world: &World, feet: (f64, f64, f64), perched: bool) -> u64 {
    let pose = Pose { x: feet.0, y_m: feet.1, z: feet.2, heading_rad: 0.0 };
    assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: SG, stores: StartingStores::FULL }), "fixture: a skewgaze placed");
    let id = fauna.view().ledger.births - 1;
    let mut b = fauna.body_mut(id);
    b.pose = pose;
    b.eating = true;
    b.emergency = false;
    b.mobility.perch = perched.then_some(Perch { kind: PerchKind::CrownTop, anchor: PerchAnchor::Stand { site: Site { x: 32, y: 24, z: 32 }, layer: 0 } });
    id
}

/// Its mouth: the body's middle.
fn mouth(fauna: &Fauna, id: u64) -> (f64, f64, f64) {
    let a = body(fauna, id);
    let h = crate::body_of(fauna.config(), &a).expect("a body plan").height_m;
    (a.pose.x, a.pose.y_m + 0.5 * h, a.pose.z)
}

fn dist(a: (f64, f64, f64), b: (f64, f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2) + (a.2 - b.2).powi(2)).sqrt()
}

const SETTLED: PodState = PodState::Settled { host: crate::larva::LarvaHost::Stand(1) };
const FLYING: PodState = PodState::Flying { goal: None };

/// A pod of `count` heads at `pos` in `state`; its id.
fn pod(fauna: &mut Fauna, count: u32, pos: (f64, f64, f64), state: PodState) -> u64 {
    let n = f64::from(count);
    let p = RimlingPod {
        id: 0,
        pos: [pos.0, pos.1, pos.2],
        prev_pos: [pos.0, pos.1, pos.2],
        state,
        count,
        body: n * 2.0e-4,
        reserve: n * 0.6e-4,
        mineral: n * 1.5e-5,
        energy: n * 5.0e-3,
        ages: vec![AgeBin { count, born_s: 0.0 }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: 0.0,
        trip: Default::default(),
    };
    fauna.pods_mut().add(p).expect("fixture: a pod")
}

/// The frozen view's pod bins and claim maps as a tick builds them before deciding.
fn freeze(fauna: &mut Fauna, world: &World) {
    let view = world.view();
    let bins = PodBins::build(fauna.pods(), view.config.wrap_m(), 2.0, fauna.tick());
    fauna.core_mut().pod_bins = bins;
    let cfg = fauna.config().clone();
    let tick = fauna.tick();
    let maps = crate::nesting::claim_maps(&view, &cfg, fauna.animals().iter(), tick);
    fauna.core_mut().claims = maps;
}

/// Body `id`'s decision by day on a fresh frozen view, and the pods it claimed a head of (the
/// claims cleared after).
fn decide(fauna: &mut Fauna, world: &World, flora: &Flora, id: u64) -> (Option<(crate::controller::Actions, f64, Steer)>, Vec<u64>) {
    freeze(fauna, world);
    let view = world.view();
    let fv = flora.view();
    let out = crate::own::Own::run_id(fauna, id, |o| steer_own(o, &view, &fv, 1.0)).expect("the body decides");
    let claims = fauna.core().pod_catches.iter().map(|c| c.pod).collect();
    fauna.core_mut().pod_catches.clear();
    (out, claims)
}

/// Ticks a clock of `s` seconds runs, as the skewgaze counts them.
fn ticks(s: f64) -> u64 {
    cubarium_voxel::ticks_at_least_one(s.max(DT))
}

/// **A perched bird gleans a settled pod straight below, one head per catch cooldown**: on a crown
/// top with a settled pod half its bill reach off on the plane and 0.8 of the glean depth below
/// its feet (beyond its bill's 3D reach), it claims a head and sits still; one tick short of the
/// cooldown it claims nothing; at the cooldown it claims the next head.
#[test]
fn a_perched_bird_gleans_a_settled_pod_below_once_per_cooldown() {
    let (world, flora, mut fauna) = scene();
    let t = fauna.config().skewgaze;
    let feet = (8.0, 6.0, 8.0);
    let b = bird(&mut fauna, &world, feet, true);
    let below = (feet.0 + 0.5 * t.bill_reach_m, feet.1 - 0.8 * t.glean_depth_m, feet.2);
    let p = pod(&mut fauna, 5, below, SETTLED);
    assert!(dist(mouth(&fauna, b), below) > t.bill_reach_m, "fixture: beyond the bill's 3D reach, so only gleaning takes it");

    let (out, claims) = decide(&mut fauna, &world, &flora, b);
    assert_eq!(claims, vec![p], "one head gleaned");
    let (act, lift, steer) = out.expect("it hunts");
    assert_eq!(steer, Steer::Search);
    assert_eq!((act.forward, lift), (0.0, 0.0), "it sits still on its perch while gleaning");

    let cooldown = ticks(t.catch_cooldown_s);
    fauna.tick += cooldown - 1;
    let (_, claims) = decide(&mut fauna, &world, &flora, b);
    assert!(claims.is_empty(), "nothing inside the catch cooldown");
    fauna.tick += 1;
    let (_, claims) = decide(&mut fauna, &world, &flora, b);
    assert_eq!(claims, vec![p], "the next head at the cooldown");
}

/// **What gleaning does not reach**: from the same perch, a settled pod deeper than the glean
/// depth below its feet, one beyond its bill reach to the side, a flying pod within the glean
/// depth below, and (off its perch, in the air at the same point) a settled pod it would glean
/// from a perch: each is hunted (it steers at it) and none is claimed.
#[test]
fn a_pod_too_deep_off_to_the_side_flying_or_below_a_bird_in_the_air_is_not_gleaned() {
    let (world, flora, mut fauna) = scene();
    let t = fauna.config().skewgaze;
    let feet = (8.0, 6.0, 8.0);
    let (reach, depth) = (t.bill_reach_m, t.glean_depth_m);
    let cases = [
        ("deeper than the glean depth", (feet.0 + 0.5 * reach, feet.1 - 1.2 * depth, feet.2), SETTLED, true),
        ("beyond bill reach on the plane", (feet.0 + 1.5 * reach, feet.1 - 0.5 * depth, feet.2), SETTLED, true),
        ("flying", (feet.0 + 0.5 * reach, feet.1 - 0.5 * depth, feet.2), FLYING, true),
        ("below a bird in the air", (feet.0 + 0.5 * reach, feet.1 - 0.5 * depth, feet.2), SETTLED, false),
    ];
    let b = bird(&mut fauna, &world, feet, true);
    let perch = body(&fauna, b).mobility.perch;
    for (what, at, state, perched) in cases {
        fauna.body_mut(b).mobility.perch = if perched { perch } else { None };
        let p = pod(&mut fauna, 5, at, state);
        assert!(dist(mouth(&fauna, b), at) > reach, "fixture ({what}): beyond the bill's 3D reach");
        let (out, claims) = decide(&mut fauna, &world, &flora, b);
        assert!(claims.is_empty(), "{what}: not gleaned");
        assert_eq!(out.map(|o| o.2), Some(Steer::Search), "{what}: still hunted");
        fauna.pods_mut().remove(p).expect("the pod");
    }
}

/// **It gives up on a pod it cannot close on and hunts another**: perched over a settled pod too
/// deep to glean (the nearest pod) with a second pod farther off, and not moving, it keeps the
/// near pod one tick short of the give-up time, then skips it and hunts the far one; when the
/// skip ends (the far pod given up in turn meanwhile) it hunts the near one again.
#[test]
fn a_pod_not_closed_on_is_skipped_for_the_skip_time_and_another_hunted() {
    let (world, flora, mut fauna) = scene();
    let t = fauna.config().skewgaze;
    assert!(t.glean_give_up_s < t.glean_skip_s, "the knobs' relation this test reads: a skip outlasts a try");
    let feet = (8.0, 6.0, 8.0);
    let b = bird(&mut fauna, &world, feet, true);
    let near_at = (feet.0, feet.1 - 1.5 * t.glean_depth_m, feet.2);
    let far_at = (feet.0 + 3.0, feet.1, feet.2);
    let near = pod(&mut fauna, 5, near_at, SETTLED);
    let far = pod(&mut fauna, 5, far_at, SETTLED);
    let m = mouth(&fauna, b);
    assert!(dist(m, near_at) < dist(m, far_at), "fixture: the deep pod is the nearer");
    let target = |fauna: &Fauna| body(fauna, b).nesting.glean.map(|g| g.pod);

    let (out, claims) = decide(&mut fauna, &world, &flora, b);
    assert!(claims.is_empty());
    assert_eq!(out.map(|o| o.2), Some(Steer::Search));
    assert_eq!(target(&fauna), Some(near), "it hunts the nearer pod first");
    let t0 = fauna.tick();
    let give_up = ticks(t.glean_give_up_s);
    fauna.tick = t0 + give_up - 1;
    decide(&mut fauna, &world, &flora, b);
    assert_eq!(target(&fauna), Some(near), "not yet given up");
    fauna.tick = t0 + give_up;
    let (out, _) = decide(&mut fauna, &world, &flora, b);
    assert_eq!(target(&fauna), Some(far), "given up at the give-up time: it hunts the other pod");
    assert_eq!(out.map(|o| o.2), Some(Steer::Search));
    let tg = fauna.tick();
    let skip = ticks(t.glean_skip_s);
    fauna.tick = tg + skip - 1;
    let (_, claims) = decide(&mut fauna, &world, &flora, b);
    assert!(claims.is_empty());
    assert_ne!(target(&fauna), Some(near), "still skipped one tick before the skip ends");
    fauna.tick = tg + skip;
    decide(&mut fauna, &world, &flora, b);
    assert_eq!(target(&fauna), Some(near), "hunted again once its skip ends");
}

/// **A starving bird hunts with something in its gut**: its eating latch off, its emergency latch
/// on and its stomach half full, it claims a head of a pod at its mouth. With its stomach at the
/// full event it does not, and a fed bird (no emergency) with the latch off and a half-full
/// stomach does not either.
#[test]
fn a_starving_bird_with_room_in_its_stomach_hunts() {
    let (world, flora, mut fauna) = scene();
    let feet = (8.0, 6.0, 8.0);
    let b = bird(&mut fauna, &world, feet, false);
    let at = mouth(&fauna, b);
    let p = pod(&mut fauna, 5, at, FLYING);
    let gut = fauna.config().founder(SG).gut;
    let k = gut.capacity(body(&fauna, b).body);
    let cases = [("starving, half full", true, 0.5 * k, true), ("starving, full", true, gut.full_tolerance * k, false), ("fed, half full", false, 0.5 * k, false)];
    for (what, emergency, held, hunts) in cases {
        let mut a = fauna.body_mut(b);
        a.eating = false;
        a.emergency = emergency;
        a.nesting.catch_tick = None;
        a.stomach.pools[Food::Fruit.index()] = Taken { organic: held, mineral: 0.01 * held, energy: 17.0 * held };
        drop(a);
        let (_, claims) = decide(&mut fauna, &world, &flora, b);
        assert_eq!(claims == vec![p], hunts, "{what}");
    }
}
