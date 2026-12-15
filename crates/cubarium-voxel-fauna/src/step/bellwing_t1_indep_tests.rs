//! **BELLWING-T1, the independent pass.** Three changes remove wasted per-bellwing work and
//! must change nothing a bellwing does or when it does it:
//!
//! 1. a perched flyer whose controller does not read its fan while perched casts no fan, and
//!    still reacts at once to a looming hunter, hunger ending its fed rest and rain starting
//!    or stopping, hanging from an underside as on a face; a tapped body or one in a dry run
//!    keeps its whole observation;
//! 2. a planned sip reads the plants once, with the same winner, stock, flowers and guard as
//!    before, in a world narrower than the guard's halo, at a seam, without the reach index,
//!    at a crown tied with a vine, and a plan made stale by an earlier body's take is redone;
//! 3. a flyer's flight cost is booked inside its respiration claim: the flight share of the
//!    books is the hand arithmetic of its configured costs, over a climb and a level flight.
//!
//! Item 1 is an A/B over the same scene with the branch's test switch (`FANLESS_OFF`: every
//! perched flyer casts its fan, as before) at one thread and at four; item 2 holds the planned
//! search to the old search the branch keeps for tests ([`super::super::sip_search_unfused`],
//! [`super::super::Region::reach`]) and to hand-derived answers, and steps one scene with plans
//! and without (`PLAN_OFF`); item 3 has no switch and is held to hand arithmetic. A child of
//! the act's tails tests, for their plan counter.

use std::cell::Cell;

use super::super::super::predation_fixture::*;
use super::super::super::windows::FANLESS_OFF;
use super::super::{Region, SipFound, sip_plan, sip_search_unfused};
use super::{PLAN_OFF, TURNS};
use crate::body::fan_casts;
use crate::flight::Shape;
use crate::{
    Actions, Animal, Command, DryScope, Fauna, FaunaConfig, Food, Founder, MobilityMode, PerchKind, Pose, Scripted,
    StartingStores, Steer,
};
use cubarium_voxel::weather::{DayClock, DayMode, RainMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, Topology, World};
use cubarium_voxel_flora::{
    Command as FloraCommand, Face, FaceDir, Flora, FloraConfig, Site, Species, SpurPhase, VineSeed,
};

const BW: Founder = Founder::Bellwing;
const V: f64 = 0.25;
const NORTH: f64 = 0.0;

// ------------------------------------------------------------------ item 1: the A/B harness

/// One scene: the worlds it may step on (the script picks one each tick), the plants, the
/// animals, and the bodies whose steer readout is recorded.
struct Scene {
    worlds: Vec<World>,
    flora: Flora,
    fauna: Fauna,
    watch: Vec<u64>,
}

/// What one tick left, compared between arms: the whole animal layer (its save), the plants,
/// the books, every controller's memory and the watched bodies' steer readouts.
struct Rec {
    save: Vec<u8>,
    plants: Vec<u8>,
    ledger: String,
    memories: String,
    steers: Vec<Option<Steer>>,
    /// The watched bodies' mode and perch kind (for the non-vacuity checks, not compared).
    modes: Vec<(MobilityMode, Option<PerchKind>)>,
}

/// Puts the comparison switch back however the run ends.
struct SwitchBack;

impl Drop for SwitchBack {
    fn drop(&mut self) {
        FANLESS_OFF.with(|c| c.set(false));
        PLAN_OFF.with(|c| c.set(false));
    }
}

/// The scene stepped `ticks` ticks at `threads`, with the fan skipped for perched hover-sip
/// bodies (`fanless`, the branch) or cast for every perched flyer (the old path). The script
/// runs before each tick and names the world to step on. Each tick's record and the fans cast
/// that tick (meaningful at one thread only: the count is per thread).
fn run(threads: usize, fanless: bool, ticks: u64, build: &dyn Fn() -> Scene, script: &dyn Fn(&mut Scene, u64) -> usize) -> (Vec<Rec>, Vec<u64>) {
    let _back = SwitchBack;
    FANLESS_OFF.with(|c| c.set(!fanless));
    let mut s = build();
    fan_casts::take();
    let mut recs = Vec::new();
    let mut casts = Vec::new();
    for t in 0..ticks {
        let w = script(&mut s, t);
        s.fauna.step_with(&s.worlds[w], &mut s.flora, threads);
        casts.push(fan_casts::take());
        recs.push(Rec {
            save: s.fauna.save(),
            plants: cubarium_voxel_flora::snapshot::encode(&s.flora),
            ledger: format!("{:?}", s.fauna.view().ledger),
            memories: format!("{:?}", s.fauna.controllers.memories()),
            steers: s.watch.iter().map(|&id| s.fauna.steer_of(id)).collect(),
            modes: s
                .watch
                .iter()
                .map(|&id| s.fauna.view().animal(id).map_or((MobilityMode::Ground, None), |a| (a.mobility.mode, a.mobility.perch.map(|p| p.kind))))
                .collect(),
        });
    }
    (recs, casts)
}

/// The law: the two arms' worlds are the same, tick by tick.
fn same(a: &[Rec], b: &[Rec], what: &str) {
    assert_eq!(a.len(), b.len());
    for (t, (x, y)) in a.iter().zip(b).enumerate() {
        assert!(x.save == y.save, "{what}, tick {t}: the animals differ with the fan skipped");
        assert!(x.plants == y.plants, "{what}, tick {t}: the plants differ with the fan skipped");
        assert_eq!(x.ledger, y.ledger, "{what}, tick {t}: the books");
        assert_eq!(x.memories, y.memories, "{what}, tick {t}: the controllers' memories");
        assert_eq!(x.steers, y.steers, "{what}, tick {t}: the steer readouts");
    }
}

/// The A/B at one thread and at four; returns the one-thread cast arm's records and both
/// arms' fan counts at one thread `(cast, fanless)`.
fn ab(ticks: u64, build: &dyn Fn() -> Scene, script: &dyn Fn(&mut Scene, u64) -> usize) -> (Vec<Rec>, Vec<u64>, Vec<u64>) {
    let (cast1, cast_fans) = run(1, false, ticks, build, script);
    let (skip1, skip_fans) = run(1, true, ticks, build, script);
    same(&cast1, &skip1, "1 thread");
    let (cast4, _) = run(4, false, ticks, build, script);
    let (skip4, _) = run(4, true, ticks, build, script);
    same(&cast4, &skip4, "4 threads");
    (cast1, cast_fans, skip_fans)
}

fn perched(r: &Rec, k: usize) -> bool {
    r.modes[k].0 == MobilityMode::Perched
}

/// The first tick at or after `from` on which watched body `k` is not perched.
fn leaves(recs: &[Rec], k: usize, from: usize) -> Option<usize> {
    (from..recs.len()).find(|&t| !perched(&recs[t], k))
}

/// The arms differ where they should: while watched body `k` sat perched (perched after the
/// tick before, so the controller stage saw it perched), the old path cast fans and the
/// branch cast none (the watched body is each scene's only flyer). Returns those ticks.
fn arms_differ(recs: &[Rec], cast: &[u64], skipped: &[u64], k: usize) -> usize {
    let ticks: Vec<usize> = (1..recs.len()).filter(|&t| perched(&recs[t - 1], k)).collect();
    assert!(!ticks.is_empty(), "fixture: the body sits perched");
    let old: u64 = ticks.iter().map(|&t| cast[t]).sum();
    let new: u64 = ticks.iter().map(|&t| skipped[t]).sum();
    assert!(old > 0, "the old path cast fans for a perched bird ({} perched ticks)", ticks.len());
    assert_eq!(new, 0, "the branch cast a fan for a perched bird");
    ticks.len()
}

/// A fed bellwing (stomach full of nectar, eating latch off) `up_m` over the plain at `x` on
/// the lane, on its own heuristic: it comes down and rests.
fn fed_bellwing(fauna: &mut Fauna, world: &World, x: f64, z: f64, y_m: f64) -> u64 {
    assert!(fauna.apply(
        world,
        Command::IntroduceAloft { pose: Pose { x, z, heading_rad: NORTH, y_m }, founder: BW, stores: StartingStores::FULL },
    ));
    let id = fauna.view().ledger.births - 1;
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::controller::heuristic(BW, teachers)));
    feed_full(fauna, id);
    id
}

fn feed_full(fauna: &mut Fauna, id: u64) {
    let k = fauna.config().founder(BW).gut.capacity(animal(fauna, id).body);
    let mut a = animal_mut(fauna, id);
    a.stomach = crate::Stomach::default();
    a.stomach.pools[Food::Nectar.index()] = crate::Taken { organic: k, mineral: 0.0, energy: 0.0 };
    a.eating = false;
}

fn starve(fauna: &mut Fauna, id: u64) {
    let mut a = animal_mut(fauna, id);
    a.stomach = crate::Stomach::default();
}

/// Remote senses every tick, the bellwing (and the lanternjaw) always awake.
fn awake_config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    c.founders[BW.index()].active = crate::Activity::Always;
    c.founders[Founder::Lanternjaw.index()].active = crate::Activity::Always;
    c
}

/// **A looming hunter rouses a perched, resting bellwing on the same tick with or without
/// its fan.** A fed bellwing comes down and rests on the plain; a lanternjaw held still 4 m
/// off is walked at it from tick 100. The bird must leave its perch after the approach
/// begins and not before (a control run with the hunter held still keeps it perched to the
/// end), and the worlds are the same tick by tick in both arms at one thread and four.
#[test]
fn a_looming_hunter_rouses_a_perched_bellwing_on_the_same_tick() {
    const LOOM_FROM: u64 = 100;
    const TICKS: u64 = 150;
    const BIRD_X: f64 = 2.0;
    let build = || {
        let world = clock_off(23);
        let mut fauna = Fauna::new(awake_config());
        let bird = fed_bellwing(&mut fauna, &world, BIRD_X, LANE_Z, SURFACE_M + 0.3);
        let lj = introduce(&mut fauna, &world, Founder::Lanternjaw, StartingStores::FULL);
        place(&mut fauna, lj, BIRD_X + 4.0, LANE_Z, WEST);
        animal_mut(&mut fauna, lj).pose.y_m = SURFACE_M;
        drive(&mut fauna, lj, 0.0, false);
        Scene { worlds: vec![world], flora: Flora::new(FloraConfig::default()), fauna, watch: vec![bird, lj] }
    };
    let script = |approach: bool| {
        move |s: &mut Scene, t: u64| {
            let lj = s.watch[1];
            if approach && t >= LOOM_FROM {
                let x = (BIRD_X + 4.0 - 0.1 * (t - LOOM_FROM) as f64).max(BIRD_X + 0.3);
                place(&mut s.fauna, lj, x, LANE_Z, WEST);
                let mut body = animal_mut(&mut s.fauna, lj);
                body.pose.y_m = SURFACE_M;
                body.still_ticks = 0;
                body.speed_m_s = 2.0;
            }
            0
        }
    };
    let (recs, cast, skipped) = ab(TICKS, &build, &script(true));
    let down = (0..recs.len()).find(|&t| perched(&recs[t], 0)).expect("the fed bird comes down");
    assert!(down < 60, "it perches early (tick {down})");
    assert!((down..LOOM_FROM as usize).all(|t| perched(&recs[t], 0)), "it rests until the hunter moves");
    assert_eq!(recs[LOOM_FROM as usize - 1].steers[0], Some(Steer::FedRest), "resting fed before the approach");
    let up = leaves(&recs, 0, LOOM_FROM as usize).expect("the approaching hunter rouses it");
    eprintln!("BELLWING-T1 indep: hunter approach from tick {LOOM_FROM}, the bird left on tick {up}");
    arms_differ(&recs[..LOOM_FROM as usize], &cast, &skipped, 0);
    // Control: the hunter held still, the bird stays down (so it was the approach).
    let (still, _) = run(1, true, TICKS, &build, &script(false));
    assert!(perched(&still[TICKS as usize - 1], 0), "control: with the hunter still the bird stays perched");
}

/// A plain of `width` × 24 × 8 at 0.25 m, soil at `y = 1..=2` (surface 0.75 m), clock off;
/// with `sky`, its atmosphere holds water so it can rain.
fn open_plain(width: u32, sky: bool) -> World {
    let mut c = VoxelConfig {
        width,
        height: 24,
        depth: 8,
        voxel_m: V,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    };
    if sky {
        c.closed_water_budget = true;
        c.initial_atmosphere_m3 = 0.5;
    }
    let mut w = World::empty(c);
    for z in 0..8 {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// **A bellwing hanging from an underside, resting fed, drops off when hunger ends its rest,
/// on the same tick with or without its fan.** A full-grown umbrellafrond at column 8; a
/// bellwing under its lowest slab (column 10) rises into it on a scripted lift until it hangs,
/// then is fed and handed to its heuristic: it hangs resting, its stomach is emptied at tick
/// 60, and it must let go after that and not before.
#[test]
fn a_hanging_bellwing_lets_go_on_the_same_tick() {
    const HUNGRY_AT: u64 = 60;
    const TICKS: u64 = 120;
    let build = || {
        let world = open_plain(20, false);
        let mut flora = Flora::new(FloraConfig::default());
        let wood = flora.config().species(Species::Umbrellafrond).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x: 8, z: 4, species: Species::Umbrellafrond, wood }), "fixture: the frond");
        let mut fauna = Fauna::new(awake_config());
        assert!(fauna.apply(
            &world,
            Command::IntroduceAloft { pose: Pose { x: 10.5 * V, z: 4.5 * V, heading_rad: NORTH, y_m: 0.75 + 0.3 }, founder: BW, stores: StartingStores::FULL },
        ));
        let id = fauna.view().ledger.births - 1;
        assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]).lifting(1.0))));
        let mut n = 0;
        while animal(&fauna, id).mobility.mode != MobilityMode::Perched && n < 200 {
            fauna.step_with(&world, &mut flora, 1);
            n += 1;
        }
        let a = animal(&fauna, id);
        assert_eq!(a.mobility.perch.map(|p| p.kind), Some(PerchKind::Underside), "fixture: it hangs from the slab ({n} ticks)");
        let teachers = fauna.config().teachers;
        assert!(fauna.set_controller(id, crate::controller::heuristic(BW, teachers)));
        feed_full(&mut fauna, id);
        Scene { worlds: vec![world], flora, fauna, watch: vec![id] }
    };
    let script = |s: &mut Scene, t: u64| {
        if t == HUNGRY_AT {
            let id = s.watch[0];
            starve(&mut s.fauna, id);
        }
        0
    };
    let (recs, cast, skipped) = ab(TICKS, &build, &script);
    assert!(
        (0..HUNGRY_AT as usize).all(|t| recs[t].modes[0] == (MobilityMode::Perched, Some(PerchKind::Underside))),
        "it hangs, resting fed, until its stomach is emptied"
    );
    let n = arms_differ(&recs[..HUNGRY_AT as usize], &cast, &skipped, 0);
    assert!(n > 30, "a real rest under the slab: {n} ticks");
    let off = leaves(&recs, 0, HUNGRY_AT as usize).expect("hungry, it lets go of the underside");
    eprintln!("BELLWING-T1 indep: hanging bird hungry at {HUNGRY_AT}, let go on tick {off}");
}

/// **Rain starting and stopping over a perched bellwing changes nothing between the arms,
/// and it still takes off when the rain stops.** A fed bellwing comes down on the plain in
/// the dry; a downpour starts at tick 60 (the scene steps on a twin world where one falls);
/// its stomach is emptied at tick 90, in the rain, so it would leave but is grounded; the rain
/// stops at tick 130, and it must take off after that and not before.
#[test]
fn rain_starting_and_stopping_over_a_perched_bellwing() {
    const RAIN_ON: u64 = 60;
    const HUNGRY_AT: u64 = 90;
    const RAIN_OFF: u64 = 130;
    const TICKS: u64 = 190;
    let build = || {
        let dry = open_plain(16, true);
        let mut wet = open_plain(16, true);
        assert!(wet.force_rain(RainMode::Downpour), "fixture: a downpour");
        assert_eq!(wet.weather().mode(), RainMode::Downpour);
        assert_ne!(dry.weather().mode(), RainMode::Downpour);
        let mut fauna = Fauna::new(awake_config());
        let id = fed_bellwing(&mut fauna, &dry, 8.5 * V, 4.5 * V, 0.75 + 0.3);
        Scene { worlds: vec![dry, wet], flora: Flora::new(FloraConfig::default()), fauna, watch: vec![id] }
    };
    let script = |s: &mut Scene, t: u64| {
        if t == HUNGRY_AT {
            let id = s.watch[0];
            starve(&mut s.fauna, id);
        }
        usize::from((RAIN_ON..RAIN_OFF).contains(&t))
    };
    let (recs, cast, skipped) = ab(TICKS, &build, &script);
    let down = (0..recs.len()).find(|&t| perched(&recs[t], 0)).expect("the fed bird comes down");
    assert!(down < RAIN_ON as usize, "perched before the rain (tick {down})");
    assert!((down..RAIN_OFF as usize).all(|t| perched(&recs[t], 0)), "grounded through the rain though hungry");
    arms_differ(&recs[..RAIN_OFF as usize], &cast, &skipped, 0);
    let up = leaves(&recs, 0, RAIN_OFF as usize).expect("the rain over, the hungry bird takes off");
    eprintln!("BELLWING-T1 indep: rain {RAIN_ON}..{RAIN_OFF}, hungry at {HUNGRY_AT}, took off on tick {up}");
}

/// **A recorded body keeps its whole observation.** A fed bellwing coming down and resting
/// on the plain, with the action tap on, or with a dry run of every bellwing: the fans cast
/// each tick are the old path's (`FANLESS_OFF`), tick by tick, and while it rests perched they
/// are cast (the old path casts them there: the case is not vacuous). With the tap, every
/// sample taken resting fed holds a cast fan (the module's `valid` channel reads 1), and the
/// tapped streams of the two arms are the same.
#[test]
fn a_tapped_or_dry_run_perched_bellwing_keeps_its_fan() {
    let fan = {
        let m = FaunaConfig::default().manifest(BW);
        m.modules.iter().find(|m| m.name == "Fan(3, bloom/foliage/body)").map(|m| m.offset).expect("the bellwing's fan")
    };
    let arm = |recorded: &str, fanless: bool| {
        let _back = SwitchBack;
        FANLESS_OFF.with(|c| c.set(!fanless));
        let world = clock_off(31);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(awake_config());
        let id = fed_bellwing(&mut fauna, &world, 2.0, LANE_Z, SURFACE_M + 0.3);
        match recorded {
            "tap" => fauna.start_tap(),
            _ => fauna.dry_teach(BW, Some(DryScope::Every)),
        }
        fan_casts::take();
        let (mut casts, mut perched) = (Vec::new(), Vec::new());
        for _ in 0..80 {
            perched.push(animal(&fauna, id).mobility.mode == MobilityMode::Perched);
            fauna.step_with(&world, &mut flora, 1);
            casts.push(fan_casts::take());
        }
        let stream = fauna.take_tap().and_then(|tap| tap.stream(id).map(|s| format!("{s:?}")));
        (casts, perched, stream, id)
    };
    for recorded in ["tap", "dry"] {
        let (old, perched, old_stream, _) = arm(recorded, false);
        let (new, _, new_stream, _) = arm(recorded, true);
        assert_eq!(new, old, "{recorded}: the fans cast each tick are the old path's");
        let resting: u64 = (0..old.len()).filter(|&t| perched[t]).map(|t| new[t]).sum();
        let ticks = perched.iter().filter(|&&p| p).count();
        assert!(ticks > 30 && resting as usize >= ticks - 5, "{recorded}: perched {ticks} ticks, fans cast {resting}");
        assert_eq!(new_stream, old_stream, "{recorded}: the tapped stream");
    }
    // The tapped samples themselves.
    let _back = SwitchBack;
    let world = clock_off(31);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(awake_config());
    let id = fed_bellwing(&mut fauna, &world, 2.0, LANE_Z, SURFACE_M + 0.3);
    fauna.start_tap();
    for _ in 0..80 {
        fauna.step_with(&world, &mut flora, 1);
    }
    let tap = fauna.take_tap().expect("the tap");
    let mut seen = 0;
    for s in tap.stream(id).expect("the bird's stream") {
        if s.steer == Steer::FedRest {
            seen += 1;
            assert_eq!(s.observation[fan + 24], 1.0, "tick {}: the tapped observation holds a cast fan", s.tick);
        }
    }
    assert!(seen > 30, "tapped samples resting perched: {seen}");
}

// ------------------------------------------------------------------ item 2: planned sips

/// A world `width` × `depth` × 14 at 0.25 m, soil at `y = 1..=3`, rock at column `wall_x`
/// over rows 4..=10 (every z), clock off, on `topology`.
fn walled(width: u32, depth: u32, wall_x: u32, topology: Topology) -> World {
    let mut world = World::empty(VoxelConfig {
        width,
        height: 14,
        depth,
        voxel_m: V,
        topology,
        seed: 9,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0,
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=3 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        for y in 4..=10 {
            world.apply(WorldCommand::SetMaterial { x: i64::from(wall_x), y, z, material: Material::Rock });
        }
    }
    world
}

/// A vine over the wall's west faces, rows `rows`, every z in `zs`, each face in flower
/// holding `nectar`; the plants stepped once. The faces in flower.
fn vine(world: &mut World, flora: &mut Flora, wall_x: u32, rows: std::ops::RangeInclusive<u32>, zs: &[u32], nectar: f64) -> Vec<Face> {
    let first = Face::new(wall_x, *rows.start(), zs[0], FaceDir::NegX);
    let id = flora
        .seed_vine(world, VineSeed { root: Site { x: wall_x - 1, y: 3, z: zs[0] }, first, reserve: 100.0, lineage: None })
        .expect("fixture: the vine");
    let mut faces = vec![first];
    for &z in zs {
        for y in rows.clone() {
            let f = Face::new(wall_x, y, z, FaceDir::NegX);
            if f != first && flora.cover_face(world, id, f, 1.0) {
                faces.push(f);
            }
        }
    }
    for &f in &faces {
        assert!(flora.set_spur(f, SpurPhase::Flower, nectar), "fixture: a flower");
    }
    flora.step(world);
    let fv = flora.view();
    faces.retain(|&f| fv.cover.face(f).is_some_and(|cf| cf.spur == SpurPhase::Flower && cf.nectar > 0.0));
    faces
}

fn nectar_flora() -> FloraConfig {
    let mut fc = FloraConfig::default();
    fc.bloomcrown.nectar_per_s = 1e-3;
    fc.bloomcrown.nectar_cap = 2e-3;
    fc.groundcover_field = false;
    fc
}

/// A hungry bellwing (latch on) with its body placed so its mouth is at `p`.
fn mouth_at(fauna: &mut Fauna, world: &World, p: (f64, f64, f64)) -> (Animal, Shape) {
    if fauna.animals().is_empty() {
        assert!(fauna.apply(
            world,
            Command::IntroduceAloft { pose: Pose { x: 0.5 * V, z: 1.5 * V, heading_rad: 0.0, y_m: 1.5 }, founder: BW, stores: StartingStores::FULL },
        ), "fixture: a bellwing to move about");
    }
    let mut a = fauna.animals()[0];
    let phys = fauna.config().founder(BW);
    let shape = Shape::of(phys, &phys.flight.expect("a flyer"), a.body);
    a.pose = Pose { x: p.0, z: p.2, heading_rad: 0.0, y_m: p.1 - 0.5 * shape.h };
    a.eating = true;
    a.stomach = crate::Stomach::default();
    (a, shape)
}

/// The planned sip at `a` against the old search and the old guard.
fn plan_vs_old(fauna: &Fauna, view: &cubarium_voxel::VoxelView<'_>, fv: &cubarium_voxel_flora::FloraView<'_>, a: &Animal, shape: Shape) -> (SipFound, Region) {
    let phys = fauna.config().founder(BW);
    let manifest = fauna.config().manifest(BW);
    let (found, region) = sip_plan(fv, view, a, &manifest, phys, shape, 1.0);
    let old = sip_search_unfused(fv, view, a, &manifest, phys, shape, 1.0);
    let p = crate::flight::mouth_point(a, shape);
    assert_eq!(found, old, "the planned sip at {p:?} is the old search's");
    let reach = shape.r + phys.body_at(a.body).mouth_reach_m;
    let guard = if matches!(old, SipFound::NotEating) { Region::none() } else { Region::reach(fv, view, p, reach) };
    assert_eq!(region, guard, "the planned guard at {p:?} is the old guard");
    (found, region)
}

/// **In a world narrower than the guard's halo, across both seams, with the reach index and
/// without it, the planned sip is the old one, and a vine sip's stock is its bloom's whole
/// pool.** A world 4 wide and 3 deep on a ring, 4 × 4 on a torus (the guard spans at least
/// 5 columns and 5 rows at the bellwing's reach: wider and deeper than the world): a rock wall at column 2 with a vine in flower
/// over its west faces on every row of z, and a flowering bloomcrown at column 0. Mouths swept
/// over the whole world (the x seam, the z seam or a ring's z walls, the crown's head, the
/// vine's faces). Every answer and guard equals the old search's; the sweep finds the vine,
/// the crown and nothing; at every vine sip the stock is the sum of the nectar of the flowers
/// of the bloom the faces share (hand-summed from the plants), and the flowers withdrawn from
/// are those flowers. Without the reach index (a hand-built view) the answers are the
/// indexed ones and the guard says the stands were all read.
#[test]
fn a_narrow_world_at_its_seams_plans_the_sip_it_always_did() {
    const W: u32 = 4;
    const WALL: u32 = 2;
    // A torus needs 4 rows; the guard spans at least 5 rows at this reach, deeper still.
    for (topology, depth) in [(Topology::Ring, 3u32), (Topology::Torus, 4)] {
        let mut world = walled(W, depth, WALL, topology);
        let mut flora = Flora::new(nectar_flora());
        let wood = 0.3 * flora.config().species(Species::Bloomcrown).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x: 0, z: 1, species: Species::Bloomcrown, wood }), "fixture: the bloomcrown");
        for _ in 0..60 {
            flora.step(&mut world);
        }
        let zs_vine: Vec<u32> = (0..depth).collect();
        let faces = vine(&mut world, &mut flora, WALL, 4..=6, &zs_vine, 2e-4);
        let (view, fv) = (world.view(), flora.view());
        assert!(faces.len() >= 6, "fixture: the vine flowers ({} faces)", faces.len());
        let bloom = fv.cover.bloom_of(faces[0]);
        assert!(faces.iter().all(|&f| fv.cover.bloom_of(f) == bloom), "fixture: one bloom over the wall");
        let pool: f64 = faces.iter().map(|&f| fv.cover.face(f).expect("covered").nectar).sum();
        let crown = fv.stands.iter().find(|s| s.species == Species::Bloomcrown).expect("fixture: the crown");
        assert!(crown.nectar > 0.0, "fixture: the crown holds nectar");
        let head = fv.profile_layers(crown).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("a head");
        let top = (head + 1) as f64 * V;
        let unindexed = cubarium_voxel_flora::FloraView { crowns: cubarium_voxel_flora::CrownCache::none(), ..flora.view() };

        let mut fauna = Fauna::new(FaunaConfig::default());
        let (mut vines, mut stands, mut misses, mut empty_guards, mut blind_finds) = (0, 0, 0, 0, 0);
        let (wm, dm) = (f64::from(W) * V, f64::from(depth) * V);
        let xs: Vec<f64> = (0..16).map(|i| f64::from(i) * wm / 16.0 + 1e-3).chain([wm - 1e-3, 2.0 * V - 0.06]).collect();
        let zs: Vec<f64> = [1e-3, 0.3 * V, 0.5 * V, V + 0.1, 2.0 * V - 0.02, 2.5 * V, dm - 1e-3].to_vec();
        let ys: Vec<f64> = [top + 0.02, top + 0.1, 4.5 * V, 5.5 * V, 6.8 * V].to_vec();
        for &x in &xs {
            for &z in &zs {
                for &y in &ys {
                    let (a, shape) = mouth_at(&mut fauna, &world, (x, y, z));
                    let (found, guard) = plan_vs_old(&fauna, &view, &fv, &a, shape);
                    if guard.cols.is_empty() && matches!(found, SipFound::Found(_)) {
                        blind_finds += 1;
                    }
                    match &found {
                        SipFound::Found(s) => match s.bloom {
                            crate::Bloom::Vine(_) => {
                                vines += 1;
                                assert!((s.stock - pool).abs() <= 1e-12 * pool, "the stock {} is the bloom's pool {pool}", s.stock);
                                if s.bite > 0.0 {
                                    let mut got = s.sipped.clone();
                                    got.sort_unstable();
                                    let mut want = faces.clone();
                                    want.sort_unstable();
                                    assert_eq!(got, want, "a vine sip draws on every flower of its bloom");
                                }
                            }
                            crate::Bloom::Stand(_) => stands += 1,
                        },
                        SipFound::Miss => misses += 1,
                        SipFound::NotEating => unreachable!("the latch is on"),
                    }
                    // The hand-built view: no index, the same answer, every stand read.
                    let (plain, region) = plan_vs_old(&fauna, &view, &unindexed, &a, shape);
                    assert_eq!(plain, found, "the unindexed search finds what the index finds");
                    // (A ring shallower than the halo can leave the old guard no row at all near
                    // its z walls; then it lists no stand, as it did. Counted, not required.)
                    if region.cols.is_empty() {
                        empty_guards += 1;
                    } else {
                        assert!(region.stands.is_none(), "without the index the guard reads every stand");
                    }
                }
            }
        }
        eprintln!("BELLWING-T1 indep narrow {topology:?}: vine {vines}, stand {stands}, miss {misses}, guards with no column {empty_guards} (unindexed), finds under a guard with no column {blind_finds}");
        assert!(vines > 0 && stands > 0 && misses > 0, "{topology:?}: the sweep finds the vine, the crown and nothing");
    }
}

/// **A crown tied with a vine: the crown wins, in the planned search as in the old.** A
/// bloomcrown on the column beside a rock wall flowering with a vine; the mouth `δ` above the
/// crown's head (inside its column) and `δ` in front of the wall's face, both distances
/// exact in binary. At the tie the stand is the winner (a vine wins only when strictly
/// nearer); a 1/1024 m step toward the wall makes the vine nearer and the winner.
#[test]
fn a_crown_tied_with_a_vine_is_the_crown_in_the_plan() {
    const WALL: u32 = 10;
    const Z: u32 = 4;
    let mut world = walled(16, 8, WALL, Topology::Ring);
    let mut flora = Flora::new(nectar_flora());
    let wood = 0.23 * flora.config().species(Species::Bloomcrown).wood_max;
    assert!(flora.apply(&world, FloraCommand::Seed { x: i64::from(WALL) - 1, z: Z, species: Species::Bloomcrown, wood }), "fixture: the crown");
    for _ in 0..60 {
        flora.step(&mut world);
    }
    vine(&mut world, &mut flora, WALL, 4..=9, &[1, 2, 3, 4, 5, 6, 7], 2e-4);
    let (view, fv) = (world.view(), flora.view());
    let crown = fv.stands.iter().find(|s| s.species == Species::Bloomcrown).expect("fixture: the crown");
    assert!(crown.nectar > 0.0, "fixture: the crown holds nectar");
    let head = fv.profile_layers(crown).into_iter().filter(|l| l.kind.bears_foliage()).map(|l| l.cell).max().expect("a head");
    let top = (head + 1) as f64 * V;
    assert!(top + 0.1 < 10.0 * V && top > 4.0 * V, "fixture: the head ({top}) is in front of the vine's rows");
    let mut fauna = Fauna::new(FaunaConfig::default());
    let delta = 0.03125;
    let eps = 1.0 / 1024.0;
    let z = (f64::from(Z) + 0.5) * V;
    let wall_m = f64::from(WALL) * V;
    let (a, shape) = mouth_at(&mut fauna, &world, (wall_m - delta, top + delta, z));
    let reach = shape.r + fauna.config().founder(BW).body_at(a.body).mouth_reach_m;
    assert!(delta + eps < reach, "fixture: both within reach ({reach})");
    let winner = |found: &SipFound| match found {
        SipFound::Found(s) => Some(s.bloom),
        _ => None,
    };
    let (tie, _) = plan_vs_old(&fauna, &view, &fv, &a, shape);
    assert_eq!(winner(&tie), Some(crate::Bloom::Stand(crown.site)), "at the tie the crown wins");
    let (a, shape) = mouth_at(&mut fauna, &world, (wall_m - delta + eps, top + delta, z));
    let (nearer_vine, _) = plan_vs_old(&fauna, &view, &fv, &a, shape);
    assert!(matches!(winner(&nearer_vine), Some(crate::Bloom::Vine(_))), "a step toward the wall: the vine is nearer");
}

/// **A plan made stale by an earlier body's take is redone against live stock.** Two hungry
/// bellwings hover at different faces of one vine bloom, holding a sip (scripted): each sip
/// draws on the bloom's whole pool, so the lower id's take moves what the higher id's plan
/// read. Stepped with plans and without (the serial search), at one thread and at four, the
/// animals, plants and books are the same every tick; plans are taken and plans are found
/// stale (counted), and the bellwings sip.
#[test]
fn a_plan_made_stale_by_an_earlier_take_is_redone() {
    const WALL: u32 = 12;
    let scene = || {
        let mut world = walled(24, 12, WALL, Topology::Ring);
        let mut flora = Flora::new(nectar_flora());
        let faces = vine(&mut world, &mut flora, WALL, 4..=7, &[2, 3, 4, 5, 6, 7, 8], 2e-4);
        let fv = flora.view();
        let mut config = FaunaConfig::default();
        config.founders[BW.index()].active = crate::Activity::Always;
        let mut fauna = Fauna::new(config);
        let mut ids = Vec::new();
        // Mouths at the face (row 4, z 3) and the face (row 6, z 7), each body moved out from
        // the wall until it fits.
        for (row, zc) in [(4u32, 3u32), (6, 7)] {
            let face = Face::new(WALL, row, zc, FaceDir::NegX);
            assert!(faces.contains(&face), "fixture: {face:?} in flower");
            let (y, z) = ((f64::from(row) + 0.5) * V, (f64::from(zc) + 0.5) * V);
            let fits = (1..=40).any(|k| {
                let x = f64::from(WALL) * V - 0.01 * f64::from(k);
                fauna.apply(&world, Command::IntroduceAloft { pose: Pose { x, z, heading_rad: 0.0, y_m: y - 0.05 }, founder: BW, stores: StartingStores::HUNGRY })
            });
            assert!(fits, "fixture: a bellwing at {face:?}");
            let id = fauna.view().ledger.births - 1;
            assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 1.0 }]).lifting(0.0))));
            fauna.body_mut(id).eating = true;
            ids.push(id);
        }
        assert!(ids[0] < ids[1]);
        let blooms: Vec<Face> = [Face::new(WALL, 4, 3, FaceDir::NegX), Face::new(WALL, 6, 7, FaceDir::NegX)].map(|f| fv.cover.bloom_of(f)).to_vec();
        assert_eq!(blooms[0], blooms[1], "fixture: both faces in one bloom");
        (world, flora, fauna)
    };
    let run = |threads: usize, plans: bool| {
        let _back = SwitchBack;
        let (world, mut flora, mut fauna) = scene();
        PLAN_OFF.with(|c| c.set(!plans));
        TURNS.with(|t| t.set((0, 0)));
        let mut out = Vec::new();
        for _ in 0..40 {
            fauna.step_with(&world, &mut flora, threads);
            out.push((fauna.save(), cubarium_voxel_flora::snapshot::encode(&flora), format!("{:?}", fauna.view().ledger)));
        }
        (out, fauna.view().ledger.bites, TURNS.with(Cell::get))
    };
    for threads in [1, 4] {
        let (serial, bites, none) = run(threads, false);
        let (planned, _, (taken, stale)) = run(threads, true);
        assert_eq!(none, (0, 0), "plans off: no plan");
        assert!(bites >= 4, "the bellwings sip ({bites} bites)");
        if threads == 1 {
            eprintln!("BELLWING-T1 indep stale: {taken} plans taken, {stale} stale");
            assert!(taken > 0, "plans are taken");
            assert!(stale > 0, "the later body's plan goes stale");
        }
        for (t, (a, b)) in serial.iter().zip(&planned).enumerate() {
            assert!(a.0 == b.0, "{threads} threads, tick {t}: the animals differ with plans");
            assert!(a.1 == b.1, "{threads} threads, tick {t}: the plants differ with plans");
            assert_eq!(a.2, b.2, "{threads} threads, tick {t}: the books differ with plans");
        }
    }
}

// ------------------------------------------------------------------ item 3: flight's books

/// **A flyer's flight share of the books is the hand arithmetic of its configured costs.**
/// One bellwing aloft on a dry plain, every cost set by the test: maintenance `M` per second
/// per unit of body, hover factor 6, flight factor 4, climb work `C` per metre per unit of
/// body. It climbs on a scripted hover with full lift, then flies level at full forward.
/// Each tick past the first of each phase, the flight share grows by
/// `(factor − 1) · M · body · DT` (rain 0, so the shower multiplier is 1) plus, climbing,
/// `C · body · rise` (the rise read off its pose, and itself `lift_speed_fraction · cruise · DT`);
/// the motor respiration and the lineage's motor spend grow by the same; the books close.
#[test]
fn a_flyers_flight_books_are_its_configured_costs() {
    const M: f64 = 0.004;
    const HOVER: f64 = 6.0;
    const FLIGHT: f64 = 4.0;
    const C: f64 = 0.07;
    const LIFT_FRACTION: f64 = 0.5;
    let world = open_plain(32, false);
    let mut flora = Flora::new(FloraConfig::default());
    let mut config = FaunaConfig::default();
    {
        let p = &mut config.founders[BW.index()];
        p.active = crate::Activity::Always;
        p.core.maintenance_per_s = M;
        let f = p.flight.as_mut().expect("a flyer");
        f.hover_factor = HOVER;
        f.flight_factor = FLIGHT;
        f.climb_work_per_m = C;
        f.lift_speed_fraction = LIFT_FRACTION;
        f.shower_rain_reference_m_per_s = 1e-4;
    }
    let mut fauna = Fauna::new(config);
    assert!(fauna.apply(
        &world,
        Command::IntroduceAloft { pose: Pose { x: 4.0, z: 1.0, heading_rad: std::f64::consts::FRAC_PI_2, y_m: 0.75 + 0.5 }, founder: BW, stores: StartingStores::FULL },
    ));
    let id = fauna.view().ledger.births - 1;
    let cadence = BW.manifest().cadence_ticks() as usize;
    let body0 = animal(&fauna, id).body;
    let cruise = fauna.config().body_manifest(BW, body0).cruise_m_per_s;
    let mut checked = (0, 0);
    for (forward, lift, ticks) in [(0.0, 1.0, 16usize), (1.0, 0.0, 16)] {
        assert!(fauna.set_controller(id, Box::new(Scripted::new(vec![Actions { forward, turn: 0.0, feed: 0.0 }]).lifting(lift))));
        for k in 0..ticks {
            let before = animal(&fauna, id);
            let l0 = fauna.view().ledger.clone();
            fauna.step_with(&world, &mut flora, 1);
            let after = animal(&fauna, id);
            let l1 = fauna.view().ledger.clone();
            assert_eq!(after.mobility.mode, MobilityMode::Fly, "aloft throughout");
            if k < cadence {
                continue;
            }
            let body = after.body;
            assert_eq!(body, before.body, "the body pays from its fuel and reserve, its structure stays");
            let rise = after.pose.y_m - before.pose.y_m;
            if lift > 0.0 {
                let want_rise = lift * LIFT_FRACTION * cruise * DT;
                assert!((rise - want_rise).abs() <= 1e-12, "an unobstructed climb: {rise} against {want_rise}");
            } else {
                assert!(rise.abs() <= 1e-12, "level flight: {rise}");
            }
            let factor = HOVER + (FLIGHT - HOVER) * forward;
            let want = (factor - 1.0) * M * body * DT + if rise > 0.0 { C * body * rise } else { 0.0 };
            let flight = l1.respired_flight_out - l0.respired_flight_out;
            let motor = l1.respired_motor_out - l0.respired_motor_out;
            let lineage = l1.motor_by_founder[BW.index()] - l0.motor_by_founder[BW.index()];
            let tol = 1e-9 * want;
            assert!((flight - want).abs() <= tol, "forward {forward} lift {lift}: flight share {flight}, by hand {want}");
            assert!((motor - want).abs() <= tol, "the motor respiration grows by the flight: {motor} against {want}");
            assert!((lineage - want).abs() <= tol, "the lineage's motor spend grows by the flight: {lineage} against {want}");
            assert!(l1.heat_out > l0.heat_out, "the respiration's energy leaves as heat");
            if lift > 0.0 {
                checked.0 += 1;
            } else {
                checked.1 += 1;
            }
        }
    }
    assert!(checked.0 >= 8 && checked.1 >= 8, "ticks checked: {checked:?}");
    let av = fauna.view();
    for (name, got, want) in [
        ("organic", av.organic(), av.ledger.expected_organic()),
        ("mineral", av.mineral(), av.ledger.expected_mineral()),
        ("energy", av.energy(), av.ledger.expected_energy()),
    ] {
        assert!((got - want).abs() <= 1e-9 * got.abs().max(1.0), "the {name} books close: {got} against {want}");
    }
}
