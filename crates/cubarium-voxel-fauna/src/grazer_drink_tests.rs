//! **GRAZER-DRINK** (2026-12-11): a grazer stays clamped under its shield only while a hunter is
//! working at it. A hunter it sees lying still beside it (posture REST: awake, still, no strike,
//! not feeding) neither holds the hunker shut nor clamps it again, nor starts a flight or a
//! stand facing it, nor keeps a young one sheltering beside the hunkered adult; a hunter moving,
//! striking (a strike is active through its windup, lunge and recovery) or feeding in contact
//! still holds it shut.
//!
//! Every scene is built by hand with its own response knobs; expectations come from the rule
//! (the calm, the contact distance), not from tuned numbers.

use super::predation_fixture::*;
use crate::{Actions, Activity, Fauna, FaunaConfig, Founder, Hunker, SenseTable, StartingStores, State, Vigil, VigilMode, Vigilance};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig};

const GRAZER: Founder = Founder::Browser;
const VH: Founder = Founder::Chorister;
const CROP: Actions = Actions { forward: 0.0, turn: 0.0, feed: 1.0 };

/// Every lineage awake, remote senses every tick; a grazer that sees all round (still bodies
/// too), knows its kin, runs and orients from one pressing threat (as the shipped grazer does),
/// watches resting hunters, and hunkers in a herd with a calm of `calm_s` whatever its hunger.
fn config(calm_s: f64) -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    let g = &mut c.founders[GRAZER.index()];
    g.senses = SenseTable {
        live: true,
        sight_m: 6.0,
        sight_night_m: 6.0,
        sight_still_fraction: 1.0,
        sight_half_angle_deg: 180.0,
        kin_tracks: 4,
        ..SenseTable::default()
    };
    g.vigilance = Vigilance {
        mode: VigilMode::Herd,
        flee_start_m: 4.0,
        flee_stop_m: 5.0,
        calm_s: 0.5,
        group_min: 1,
        orient_s: 0.5,
        run_noise: 1.0,
        watch_calm: true,
        calm_margin_m: 3.0,
        calm_facing_deg: 30.0,
        ..Vigilance::default()
    };
    g.hunker = Hunker {
        enabled: true,
        herd_enabled: true,
        enter_m: 1.0,
        leave_m: 3.0,
        calm_s,
        hunger_calm_exp: 0.0,
        min_condition: 0.0,
        run_start_m: 4.0,
        catch_m: 0.0,
        shelter_seek_m: 3.0,
        shelter_margin_m: 0.1,
        ..crate::vigil::hunker_of(GRAZER)
    };
    c
}

/// A body of `kind` at `(x, z)` facing `heading`, standing still and awake (posture REST once
/// sensed), test-driven to stand.
fn body(f: &mut Fauna, w: &World, kind: Founder, x: f64, z: f64, heading: f64, adult: bool) -> u64 {
    let id = introduce(f, w, kind, StartingStores::FULL);
    let birth = f.config.founder(kind).core.birth_body;
    place(f, id, x, z, heading);
    drive(f, id, 0.0, false);
    let mut a = animal_mut(f, id);
    a.body = if adult { birth } else { 0.4 * birth };
    a.state = State::Resting;
    a.speed_m_s = 0.0;
    a.still_ticks = u64::MAX / 2;
    id
}

fn hunker(f: &mut Fauna, id: u64) {
    animal_mut(f, id).hunkered = true;
    let now = f.tick;
    f.side_mut(|s| {
        let v = &mut s.percepts.entry(id).or_default().vigil;
        v.hunkered = true;
        v.hunker_close = now;
    });
}

fn sense(f: &mut Fauna, w: &World) {
    f.tick += 1;
    crate::perception::sense_pass_on(f, &w.view(), false, 1.0, 1);
}

/// Its response to what it senses now, `None` when nothing holds it (it crops on).
fn respond(f: &mut Fauna, w: &World, flora: &Flora, id: u64) -> Option<Actions> {
    let i = f.animals().iter().position(|a| a.id == id).expect("alive");
    let want = crate::perception::Want { tremor: true, ..Default::default() };
    f.lane(|cx| crate::perception::refresh(cx, i, &w.view(), None, want));
    crate::vigil::respond(f, i, &w.view(), &flora.view(), CROP)
}

fn vigil(f: &Fauna, id: u64) -> Vigil {
    f.percept(id).map(|p| p.vigil).unwrap_or_default()
}

fn posture(f: &Fauna, id: u64) -> u8 {
    crate::perception::posture_of(&f.config, &animal(f, id))
}

/// What the hunter beside the grazer is doing.
#[derive(Clone, Copy, Debug)]
enum Hunter {
    /// Lying still, awake.
    Resting,
    /// Moving (as at a step).
    Moving,
    /// Still, a strike under way in this phase.
    Striking(crate::StrikePhase),
    /// Still, at a meal.
    Feeding,
}

fn set_hunter(f: &mut Fauna, id: u64, prey: u64, what: Hunter) {
    let cruise = f.config.manifest(VH).cruise_m_per_s;
    let mut a = animal_mut(f, id);
    let (x, z) = (a.pose.x, a.pose.z);
    a.strike = None;
    a.state = State::Resting;
    a.speed_m_s = 0.0;
    a.still_ticks = u64::MAX / 2;
    match what {
        Hunter::Resting => {}
        Hunter::Moving => {
            a.state = State::Walking;
            a.speed_m_s = cruise;
            a.still_ticks = 0;
        }
        Hunter::Striking(phase) => {
            a.strike = Some(crate::Strike { phase, ticks_left: u32::MAX / 2, prey, from_x: x, from_z: z, lure: false });
        }
        Hunter::Feeding => a.state = State::Cropping,
    }
}

/// A hunkered adult grazer and a Veilhound beside it, `0.8 × still_threat_near_m` off (in
/// contact), doing `what`; then `samples` senses and responses. Whether it was hunkered after
/// each.
fn hunkered_beside(what: Hunter, samples: u64) -> (Fauna, World, u64, u64, Vec<bool>) {
    let w = clock_off(701);
    let flora = Flora::new(FloraConfig::default());
    let calm_s = 1.0;
    let mut f = Fauna::new(config(calm_s));
    f.set_births_enabled(false);
    let near = f.config.predation.still_threat_near_m;
    let g = body(&mut f, &w, GRAZER, 3.0, LANE_Z, EAST, true);
    hunker(&mut f, g);
    let vh = body(&mut f, &w, VH, 3.0 + 0.8 * near, LANE_Z, WEST, true);
    set_hunter(&mut f, vh, g, what);
    let expect = match what {
        Hunter::Resting => crate::perception::posture::REST,
        _ => crate::perception::posture::ACTIVE,
    };
    assert_eq!(posture(&f, vh), expect, "fixture: the hunter's posture when {what:?}");
    let mut held = Vec::new();
    for _ in 0..samples {
        sense(&mut f, &w);
        respond(&mut f, &w, &flora, g);
        held.push(vigil(&f, g).hunkered && animal(&f, g).hunkered);
    }
    (f, w, g, vh, held)
}

fn calm_ticks(f: &Fauna) -> u64 {
    cubarium_voxel::ticks_at_least_one(f.config.founder(GRAZER).hunker.calm_s)
}

/// A hunkered grazer with a hunter lying still beside it, in contact, comes out once the calm
/// has run from the hunker's start, and stays out: it does not clamp again, flee, or stand
/// facing the hunter; nothing holds it from cropping.
#[test]
fn a_hunkered_grazer_beside_a_resting_hunter_opens_after_the_calm_and_stays_open() {
    let probe = Fauna::new(config(1.0));
    let calm = calm_ticks(&probe);
    let (mut f, w, g, vh, held) = hunkered_beside(Hunter::Resting, calm + 2);
    assert!(held[..(calm as usize - 1)].iter().all(|&h| h), "it stays down through the calm");
    assert!(!held.last().unwrap(), "after the calm it comes out beside the resting hunter");
    let flora = Flora::new(FloraConfig::default());
    for _ in 0..3 * calm {
        sense(&mut f, &w);
        let act = respond(&mut f, &w, &flora, g);
        let v = vigil(&f, g);
        assert!(!v.hunkered && !animal(&f, g).hunkered, "the resting hunter does not clamp it again");
        assert!(!v.fleeing, "nor start a flight");
        assert!(act.is_none(), "nothing holds it from cropping: {act:?}");
    }
    assert_eq!(posture(&f, vh), crate::perception::posture::REST, "the hunter lay still throughout");
}

/// The same scene with the hunter moving, striking (in each phase of a strike) or feeding
/// beside it: the hunker holds through three calms.
#[test]
fn a_hunter_moving_striking_or_feeding_beside_a_hunkered_grazer_keeps_it_shut() {
    let probe = Fauna::new(config(1.0));
    let calm = calm_ticks(&probe);
    use crate::StrikePhase::{Lunge, Recovery, Windup};
    for what in [Hunter::Moving, Hunter::Striking(Windup), Hunter::Striking(Lunge), Hunter::Striking(Recovery), Hunter::Feeding] {
        let (_, _, _, _, held) = hunkered_beside(what, 3 * calm);
        assert!(held.iter().all(|&h| h), "{what:?}: the hunker holds while the hunter works at it");
    }
}

/// A young grazer beside a hunkered adult, a hunter lying still in contact with both: while the
/// adult is down the young shelters at it; once the adult's calm has run it comes out, and the
/// young is held by nothing (no shelter, no flight) though the hunter still lies beside it.
#[test]
fn a_young_grazer_beside_a_hunkered_adult_and_a_resting_hunter_is_released_with_the_adult() {
    let w = clock_off(702);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config(1.0));
    f.set_births_enabled(false);
    let near = f.config.predation.still_threat_near_m;
    let a = 0.6 * near;
    let adult = body(&mut f, &w, GRAZER, 4.0, LANE_Z, EAST, true);
    hunker(&mut f, adult);
    let young = body(&mut f, &w, GRAZER, 4.0 - 2.0 * a, LANE_Z, EAST, false);
    let vh = body(&mut f, &w, VH, 4.0 - a, LANE_Z + a, WEST, true);
    for id in [adult, young] {
        let (dx, dz) = (animal(&f, id).pose.x - animal(&f, vh).pose.x, animal(&f, id).pose.z - animal(&f, vh).pose.z);
        assert!(dx.hypot(dz) < near, "fixture: the hunter is in contact with both");
    }
    sense(&mut f, &w);
    respond(&mut f, &w, &flora, adult);
    assert!(vigil(&f, adult).hunkered, "fixture: the adult is down");
    assert!(respond(&mut f, &w, &flora, young).is_some(), "while the adult is down the young shelters at it");
    let calm = calm_ticks(&f);
    for _ in 0..calm + 1 {
        sense(&mut f, &w);
        respond(&mut f, &w, &flora, adult);
    }
    assert!(!animal(&f, adult).hunkered, "the adult comes out beside the resting hunter");
    for _ in 0..2 * calm {
        sense(&mut f, &w);
        respond(&mut f, &w, &flora, adult);
        let act = respond(&mut f, &w, &flora, young);
        assert!(!animal(&f, adult).hunkered, "the adult stays out");
        assert!(!vigil(&f, young).fleeing && act.is_none(), "the young is held by nothing: {act:?}");
    }
}
