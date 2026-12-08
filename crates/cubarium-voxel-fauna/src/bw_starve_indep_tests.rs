//! **BW-STARVE-FIX, independent checks** (written from the brief's requirements, not from
//! `underside_loop_tests.rs`).
//!
//! - A perched flyer's takeoff that its own tick's motion would refuse and set back on
//!   the same perch at the same place is neither taken nor paid; a takeoff that moves it,
//!   leaves it airborne or lands it on another perch is taken and paid.
//! - The hover-sip teacher, once it has hung from cover its `Air.overhead` does not read,
//!   does not answer a blocked flight by climbing; once it has flown on unblocked, it does
//!   again.
//!
//! Fixtures: a rock slab (an overhang's underside, not a crown) over a pocket closed by a
//! wall, a wall on a ground face, open air under and beside the slab, and a ceiling one
//! body height over the ground. The bellwing's height and band are set explicitly
//! (a 0.25 m body, a 1.5 m band) so the geometry is the fixture's, not a default's.

use super::*;
use crate::controller::{BodyActions, Response};
use crate::flight::Shape;
use crate::{Controller, HoverSip, TeacherConfig};

/// The fixture's body height: one voxel.
const H: f64 = V;
/// The slab: rock at `y = 5` over columns 4..=11, its underside at 1.25 m.
const SLAB_BOTTOM: f64 = 1.25;
/// The low ceiling: rock at `y = 4` over columns 15..=18, its underside at 1.0 m, one body
/// height over the ground's surface (0.75 m).
const LOW_BOTTOM: f64 = 1.0;

/// A 20 × 12 × 8 plain with the slab over columns 4..=11, a wall at column 12 from the
/// ground up, and the low ceiling over columns 15..=18.
fn pocket_world() -> World {
    let mut world = plain(20, 12, 8);
    rock(&mut world, 4..=11, 5..=5);
    rock(&mut world, 12..=12, 3..=11);
    rock(&mut world, 15..=18, 4..=4);
    world
}

fn bellwing_fauna() -> Fauna {
    let mut config = crate::larva::insect_config();
    let p = &mut config.founders[BW.index()];
    p.adult_height_m = H;
    p.flight.as_mut().expect("a flyer").band_max_m = 1.5;
    Fauna::new(config)
}

fn takeoffs(fauna: &Fauna) -> u64 {
    fauna.view().ledger.takeoffs
}

/// A full bellwing at `(x_m, z_m)` facing east, brought onto a perch from `y_m` at `lift`.
fn perched(world: &World, flora: &mut Flora, x_m: f64, z_m: f64, y_m: f64, lift: f64) -> (Fauna, u64) {
    let mut fauna = bellwing_fauna();
    let id = aloft(&mut fauna, world, x_m, z_m, y_m, EAST, StartingStores::FULL);
    assert!((Shape::of(fauna.config().founder(BW), &bellwing_flight(&fauna), animal(&fauna, id).body).h - H).abs() < 1e-12);
    fly(&mut fauna, id, 0.0, 0.0, lift);
    let n = settle(&mut fauna, world, flora, id);
    assert_eq!(mode(&fauna, id), MobilityMode::Perched, "fixture: perched in {n} ticks");
    (fauna, id)
}

/// **Requirement 1: a takeoff that goes nowhere is not taken and not paid.** Hanging from
/// the slab's underside pressed against the wall, held forward and up; and on the ground
/// pressed against the same wall, held forward and down. Each order asks for a takeoff
/// (forward, from either perch) that the tick's motion refuses and sets back where it
/// was. After five ticks of pressing (any first slide to the wall is a real move), 20
/// held ticks take no takeoff, cost nothing beyond basal upkeep, and leave the perch and
/// the pose as they were.
#[test]
fn a_refused_takeoff_against_a_wall_is_neither_taken_nor_paid() {
    let world = pocket_world();
    let r = 0.375 / 2.0;
    assert!((bellwing_flight(&bellwing_fauna()).span_m / 2.0 - r).abs() < 1e-12, "fixture: the span is 0.375 m");
    let (_, z) = centre(10, 4);
    let x = 12.0 * V - r - 0.005;
    for (kind, start_y, settle_lift, held_lift) in [
        (PerchKind::Underside, SLAB_BOTTOM - H - 0.1, 1.0, 1.0),
        (PerchKind::Face, SURFACE + 0.05, -1.0, -1.0),
    ] {
        let mut flora = Flora::new(FloraConfig::default());
        let (mut fauna, id) = perched(&world, &mut flora, x, z, start_y, settle_lift);
        assert_eq!(perch_kind(&fauna, id), Some(kind), "fixture: the {kind:?} perch");
        fly(&mut fauna, id, 0.7, 0.0, held_lift);
        steps(&mut fauna, &world, &mut flora, 5);
        let before = animal(&fauna, id);
        assert_eq!(before.mobility.mode, MobilityMode::Perched, "{kind:?}: perched after pressing");
        assert_eq!(before.mobility.perch.map(|p| p.kind), Some(kind), "{kind:?}: on the same kind of perch");
        let t0 = takeoffs(&fauna);
        let extra = beyond_basal(&mut fauna, &world, &mut flora, 20);
        let a = animal(&fauna, id);
        assert_eq!(takeoffs(&fauna) - t0, 0, "{kind:?}: no takeoff taken");
        assert!(extra.abs() < 1e-15, "{kind:?}: nothing paid beyond basal, paid {extra}");
        assert_eq!(a.mobility.mode, MobilityMode::Perched, "{kind:?}: still perched");
        assert_eq!(a.mobility.perch, before.mobility.perch, "{kind:?}: on the same perch");
        assert!(
            (a.pose.x - before.pose.x).abs() < 1e-9 && (a.pose.z - before.pose.z).abs() < 1e-9 && (a.pose.y_m - before.pose.y_m).abs() < 1e-12,
            "{kind:?}: where it was, {:?} then {:?}",
            before.pose,
            a.pose
        );
        if kind == PerchKind::Underside {
            assert!((a.pose.y_m - (SLAB_BOTTOM - H)).abs() < ON, "hanging under the slab: {}", a.pose.y_m);
        }
    }
}

/// **Requirement 2: a takeoff into open air is taken and paid.** Dropping off the slab's
/// underside away from the wall (down, no forward), and lifting off the open ground beside
/// the slab (up, no forward): neither moves horizontally, so a trial that read "no
/// horizontal move" as "goes nowhere" would hold both. Each is one paid takeoff in one
/// tick, airborne, its height changed the way it was asked.
#[test]
fn a_takeoff_into_open_air_is_taken_and_paid() {
    let world = pocket_world();
    for (what, column, start_y, settle_lift, go_lift) in [
        ("off the underside", 7u32, SLAB_BOTTOM - H - 0.1, 1.0, -1.0),
        ("off the ground", 1, SURFACE + 0.05, -1.0, 1.0),
    ] {
        let mut flora = Flora::new(FloraConfig::default());
        let (x, z) = centre(column, 4);
        let (mut fauna, id) = perched(&world, &mut flora, x, z, start_y, settle_lift);
        let before = animal(&fauna, id);
        fly(&mut fauna, id, 0.0, 0.0, go_lift);
        let t0 = takeoffs(&fauna);
        let extra = beyond_basal(&mut fauna, &world, &mut flora, 1);
        let a = animal(&fauna, id);
        assert_eq!(takeoffs(&fauna) - t0, 1, "{what}: one takeoff taken");
        assert!(extra > 0.0, "{what}: the takeoff was paid ({extra})");
        assert_eq!(a.mobility.mode, MobilityMode::Fly, "{what}: airborne");
        assert!(go_lift * (a.pose.y_m - before.pose.y_m) > 0.0, "{what}: height {} then {}", before.pose.y_m, a.pose.y_m);
    }
}

/// **Requirement 2: a takeoff that lands it on another perch at the same place is taken
/// and paid.** On the ground under the low ceiling, one body height over the surface, it
/// is held up: its tick's motion goes nowhere and rises nowhere, but comes to rest on the
/// ceiling's underside, not on the ground face it left. That is one paid takeoff, and it
/// hangs there; held up from an underside it asks for no other.
#[test]
fn a_takeoff_onto_another_perch_in_place_is_taken_and_paid() {
    let world = pocket_world();
    let mut flora = Flora::new(FloraConfig::default());
    let (x, z) = centre(16, 4);
    let (mut fauna, id) = perched(&world, &mut flora, x, z, SURFACE, -1.0);
    let before = animal(&fauna, id);
    assert_eq!(perch_kind(&fauna, id), Some(PerchKind::Face), "fixture: on the ground");
    assert!((before.pose.y_m + H - LOW_BOTTOM).abs() < 1e-12, "fixture: its top touches the ceiling");
    fly(&mut fauna, id, 0.0, 0.0, 1.0);
    let t0 = takeoffs(&fauna);
    let extra = beyond_basal(&mut fauna, &world, &mut flora, 3);
    let a = animal(&fauna, id);
    assert_eq!(takeoffs(&fauna) - t0, 1, "one takeoff to the ceiling");
    assert!(extra > 0.0, "paid ({extra})");
    assert_eq!(a.mobility.mode, MobilityMode::Perched);
    assert_eq!(perch_kind(&fauna, id), Some(PerchKind::Underside), "it hangs from the ceiling");
    assert!((a.pose.y_m - before.pose.y_m).abs() < 1e-12, "at the same height");
}

// ------------------------------------------------------------- the hover-sip teacher

/// The bellwing manifest's slots the teacher reads.
struct Slots {
    len: usize,
    selfm: usize,
    air: usize,
}

fn slots() -> Slots {
    let m = BW.manifest();
    let at = |name: &str| m.modules.iter().find(|x| x.name == name).unwrap_or_else(|| panic!("no {name}")).offset;
    Slots { len: m.inputs(), selfm: at("Self"), air: at("Air") }
}

/// Explicit reflex numbers: a refused motor under 0.5, cover under 0.5 overhead is low,
/// the search height 0.5 (the observation's altitude, so holding height asks no lift).
fn teacher_config() -> TeacherConfig {
    TeacherConfig {
        motor_refused: 0.5,
        bellwing_roost_ceiling: 0.5,
        bellwing_wander_forward: 0.6,
        bellwing_cruise_altitude: 0.5,
        bellwing_altitude_gain: 2.0,
        escape_samples: 2,
        escape_creep: 0.3,
        feed_gate: 0.2,
        ..TeacherConfig::default()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Sample {
    /// Hanging from an underside (perched, hanging), overhead reading clear.
    Hanging,
    /// Aloft mid-band, overhead reading clear, the motor delivering.
    Open,
    /// The same, the motor refused: a wall ahead.
    Blocked,
}

fn observation(s: &Slots, sample: Sample) -> Vec<f64> {
    let mut o = vec![0.0; s.len];
    o[s.selfm + 7] = if sample == Sample::Blocked { 0.0 } else { 1.0 };
    o[s.selfm + 8] = 0.5;
    o[s.selfm + 9] = 1.0;
    o[s.air + 2] = 1.0;
    if sample == Sample::Hanging {
        o[s.air] = 1.0;
        o[s.air + 1] = 1.0;
    }
    o
}

/// One decision: the teacher re-plans every five samples, so feed it five and return the
/// first answer (the decision; the other four hold it). Returns (forward, turn, lift).
fn decide(c: &mut HoverSip, s: &Slots, sample: Sample) -> (f64, f64, f64) {
    let o = observation(s, sample);
    let first = c.drive(&o);
    for _ in 0..4 {
        c.drive(&o);
    }
    match first {
        Response::Body(a, BodyActions { lift, .. }) => (a.forward, a.turn, lift),
        Response::Bounded(a) => (a.forward, a.turn, 0.0),
        Response::Logits(_) => unreachable!("a teacher answers bounded"),
    }
}

/// The blocked climb: on at the wander's forward, up at full lift, no turn.
fn is_climb(cfg: &TeacherConfig, (forward, turn, lift): (f64, f64, f64)) -> bool {
    forward == cfg.bellwing_wander_forward && turn == 0.0 && lift == 1.0
}

/// **Requirement 3: having hung from cover it can't see, blocked under it, it turns out
/// rather than climbing back in.** A teacher that never hung climbs a blocked flight with
/// clear overhead (the control: the observations do read "blocked, room to rise"). One that
/// has just hung there and dropped off, blocked twice running, turns instead.
#[test]
fn after_hanging_a_blocked_hover_sip_teacher_turns_out_instead_of_climbing() {
    let cfg = teacher_config();
    let s = slots();
    let mut fresh = HoverSip::with_config(cfg);
    let open = decide(&mut fresh, &s, Sample::Open);
    assert!(!is_climb(&cfg, open), "control: unblocked, it does not climb");
    let climb = decide(&mut fresh, &s, Sample::Blocked);
    assert!(is_climb(&cfg, climb), "control: never hung, blocked, it climbs: {climb:?}");

    let mut c = HoverSip::with_config(cfg);
    let (forward, _, lift) = decide(&mut c, &s, Sample::Hanging);
    assert!(lift < 0.0 && forward > 0.0, "fixture: from the underside it drops off ahead");
    for k in 0..2 {
        let got = decide(&mut c, &s, Sample::Blocked);
        assert!(!is_climb(&cfg, got), "blocked {k}: it climbed back into the cover it hung from: {got:?}");
        assert!(got.1 != 0.0, "blocked {k}: it turns out: {got:?}");
    }
}

/// **Requirement 3: once it has flown on unblocked, a later obstacle in the open makes it
/// climb.** After the hang and a blocked turn, four unblocked decisions (it creeps, then
/// wanders on), then a wall: it climbs.
#[test]
fn after_flying_on_unblocked_the_hover_sip_teacher_climbs_a_later_obstacle() {
    let cfg = teacher_config();
    let s = slots();
    let mut c = HoverSip::with_config(cfg);
    decide(&mut c, &s, Sample::Hanging);
    assert!(!is_climb(&cfg, decide(&mut c, &s, Sample::Blocked)), "fixture: roofed, it turns");
    let mut flew = false;
    for _ in 0..4 {
        let (forward, _, _) = decide(&mut c, &s, Sample::Open);
        flew |= forward > 0.0;
    }
    assert!(flew, "fixture: it flew on");
    let got = decide(&mut c, &s, Sample::Blocked);
    assert!(is_climb(&cfg, got), "flown on, a wall in the open: it climbs, got {got:?}");
}
