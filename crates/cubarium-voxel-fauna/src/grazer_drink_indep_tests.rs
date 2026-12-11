//! **TESTS-GRAZER** (2026-12-11): an independent pass on GRAZER-DRINK. A grazer (a lineage that
//! hunkers) is held only by a hunter working at it. A hunter it sees lying still beside it
//! (awake, posture REST, not moving, neither heard nor felt) does not press it; one that
//! moves, strikes, feeds, or is heard or felt still does, and a hunter that stops resting
//! presses again at once. A lineage that does not hunker keeps FEAR-2's contact rule.
//!
//! The cases are not the implementer's (`grazer_drink_tests`): which senses make a lying
//! hunter count (read off a hand-built record), sleeping and dozing hunters beside the
//! grazer, a hunter that turns back to work after the grazer has opened, a strike with rests
//! between its lunges, and the rule left alone for a herd lineage without a hunker. Every
//! distance is set from the predation table's `still_threat_near_m` (the contact distance),
//! every hold from the hunker's calm set here; no tuned number is pinned. Temperament is
//! zeroed (today's rules) so no dial moves a distance.

use super::predation_fixture::*;
use crate::perception::{class, posture, Track, HEARING, SIGHT, TREMOR};
use crate::{Actions, Activity, Fauna, FaunaConfig, Founder, Hunker, SenseTable, StartingStores, State, StrikePhase, Vigil, VigilMode, Vigilance};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig};

const GRAZER: Founder = Founder::Browser;
/// The field case's hunter: lanternjaws resting at the bank.
const LJ: Founder = Founder::Lanternjaw;
const CROP: Actions = Actions { forward: 0.0, turn: 0.0, feed: 1.0 };
/// The hunker's calm in these scenes, seconds.
const CALM_S: f64 = 1.0;

/// Every lineage awake; remote senses every tick. The grazer sees all round, still bodies
/// too, watches resting hunters (FEAR: `watch_calm`, as the shipped grazer does), runs and
/// faces from one pressing threat, and hunkers (`hunker`: on or off) at a threat within
/// twice the contact distance, out after `CALM_S` with none pressing within four times it.
fn config(hunker: bool) -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.perception.remote_hz = f64::from(crate::TICK_HZ);
    let near = c.predation.still_threat_near_m;
    assert!(near > 0.0, "fixture: a contact distance");
    let g = &mut c.founders[GRAZER.index()];
    g.senses = SenseTable {
        live: true,
        sight_m: 20.0 * near,
        sight_night_m: 20.0 * near,
        sight_still_fraction: 1.0,
        sight_half_angle_deg: 180.0,
        kin_tracks: 4,
        ..SenseTable::default()
    };
    g.vigilance = Vigilance {
        mode: VigilMode::Herd,
        flee_start_m: 6.0 * near,
        flee_stop_m: 8.0 * near,
        calm_s: CALM_S,
        group_min: 1,
        orient_s: CALM_S,
        run_noise: 1.0,
        watch_calm: true,
        calm_margin_m: 6.0 * near,
        calm_facing_deg: 30.0,
        ..Vigilance::default()
    };
    g.hunker = Hunker {
        enabled: hunker,
        herd_enabled: true,
        enter_m: 2.0 * near,
        leave_m: 4.0 * near,
        calm_s: CALM_S,
        hunger_calm_exp: 0.0,
        min_condition: 0.0,
        run_start_m: 6.0 * near,
        catch_m: 0.0,
        escape_probe_m: 0.0,
        ..crate::vigil::hunker_of(GRAZER)
    };
    c
}

fn calm_ticks() -> u64 {
    cubarium_voxel::ticks_at_least_one(CALM_S)
}

/// A grown body of `kind` at `(x, LANE_Z)` facing `heading`, awake, lying still for long.
fn body(f: &mut Fauna, w: &World, kind: Founder, x: f64, heading: f64) -> u64 {
    let id = introduce(f, w, kind, StartingStores::FULL);
    let birth = f.config.founder(kind).core.birth_body;
    place(f, id, x, LANE_Z, heading);
    drive(f, id, 0.0, false);
    let mut a = animal_mut(f, id);
    a.body = birth;
    a.temperament = Default::default();
    a.state = State::Resting;
    a.speed_m_s = 0.0;
    a.still_ticks = u64::MAX / 2;
    a.strike = None;
    id
}

fn hunker(f: &mut Fauna, id: u64, since: u64) {
    animal_mut(f, id).hunkered = true;
    f.side_mut(|s| {
        let v = &mut s.percepts.entry(id).or_default().vigil;
        v.hunkered = true;
        v.hunker_close = since;
    });
}

fn sense(f: &mut Fauna, w: &World) {
    f.tick += 1;
    crate::perception::sense_pass_on(f, &w.view(), false, 1.0, 1);
}

/// Its response to its record as it stands (no new sensing).
fn respond(f: &mut Fauna, w: &World, flora: &Flora, id: u64) -> Option<Actions> {
    let i = f.animals().iter().position(|a| a.id == id).expect("alive");
    crate::vigil::respond(f, i, &w.view(), &flora.view(), CROP)
}

/// Its tremor refreshed, then its response (as the step does).
fn refresh_respond(f: &mut Fauna, w: &World, flora: &Flora, id: u64) -> Option<Actions> {
    let i = f.animals().iter().position(|a| a.id == id).expect("alive");
    let want = crate::perception::Want { tremor: true, ..Default::default() };
    f.lane(|cx| crate::perception::refresh(cx, i, &w.view(), None, want));
    respond(f, w, flora, id)
}

fn vigil(f: &Fauna, id: u64) -> Vigil {
    f.percept(id).map(|p| p.vigil).unwrap_or_default()
}

fn down(f: &Fauna, id: u64) -> bool {
    vigil(f, id).hunkered && animal(f, id).hunkered
}

fn tracks_threat(f: &Fauna, who: u64, of: u64) -> bool {
    f.percept(who).is_some_and(|p| p.tracks().iter().any(|t| t.id == of && t.class == class::THREAT))
}

/// **Which senses make a hunter lying beside a grazer press it.** The grazer's record holds
/// one hunter, written by hand, and nothing else; the grazer responds to it twice: open
/// (does it clamp down, or stand or run?) and hunkered with its calm already run (does the
/// hunter hold it shut?). Seen lying still and awake in contact: neither. Seen so but also
/// heard or felt, only heard or felt, seen still at work (a strike or a meal), or seen moving:
/// both, as before GRAZER-DRINK. Heard while lying still beyond contact (where hearing pressed
/// before): both.
#[test]
fn which_senses_make_a_hunter_lying_beside_a_grazer_press_it() {
    let w = clock_off(811);
    let flora = Flora::new(FloraConfig::default());
    let probe = Fauna::new(config(true));
    let near = probe.config.predation.still_threat_near_m;
    let calm = calm_ticks();
    struct Case {
        what: &'static str,
        modes: u8,
        posture: u8,
        moving: bool,
        d: f64,
        presses: bool,
    }
    let contact = 0.8 * near;
    let cases = [
        Case { what: "seen lying still, awake, in contact", modes: SIGHT, posture: posture::REST, moving: false, d: contact, presses: false },
        Case { what: "seen lying still and heard", modes: SIGHT | HEARING, posture: posture::REST, moving: false, d: contact, presses: true },
        Case { what: "seen lying still and felt", modes: SIGHT | TREMOR, posture: posture::REST, moving: false, d: contact, presses: true },
        Case { what: "only heard", modes: HEARING, posture: posture::ACTIVE, moving: false, d: contact, presses: true },
        Case { what: "only felt", modes: TREMOR, posture: posture::ACTIVE, moving: false, d: contact, presses: true },
        Case { what: "seen still, at work (a strike or a meal)", modes: SIGHT, posture: posture::ACTIVE, moving: false, d: contact, presses: true },
        Case { what: "seen moving", modes: SIGHT, posture: posture::ACTIVE, moving: true, d: contact, presses: true },
        Case { what: "seen lying still and heard, beyond contact", modes: SIGHT | HEARING, posture: posture::REST, moving: false, d: 1.5 * near, presses: true },
    ];
    for c in &cases {
        for hunkered in [false, true] {
            let mut f = Fauna::new(config(true));
            f.set_births_enabled(false);
            f.tick = 10 * calm;
            let g = body(&mut f, &w, GRAZER, 3.0, EAST);
            let a = animal(&f, g);
            let now = f.tick;
            // The hunter east of it, facing it (FEAR's facing rule never calms it).
            let t = Track {
                known: true,
                id: 9_001,
                class: class::THREAT,
                lineage: LJ.index() as u8,
                modes: c.modes,
                posture: c.posture,
                moving: c.moving,
                x: a.pose.x + c.d,
                z: a.pose.z,
                y_m: a.pose.y_m,
                heading: WEST,
                tick: now,
                ..Default::default()
            };
            f.side_mut(|s| {
                let p = s.percepts.entry(g).or_default();
                p.tick = now;
                p.n = 1;
                p.tracks[0] = t;
                p.vigil = Vigil::default();
            });
            if hunkered {
                hunker(&mut f, g, now - calm - 1);
            }
            let act = respond(&mut f, &w, &flora, g);
            let v = vigil(&f, g);
            let label = if hunkered { "hunkered, its calm run" } else { "open" };
            assert_eq!(down(&f, g), c.presses, "{} ({label}): hunkered after = presses ({})", c.what, c.presses);
            if !c.presses {
                assert!(!v.fleeing && act.is_none(), "{} ({label}): no flight, no stand facing it: {act:?}", c.what);
            }
        }
    }
}

/// **A sleeping or dozing hunter beside a hunkered grazer lets it out as a resting one does**
/// (and none of them clamps it again): a lanternjaw in contact, facing the grazer, lying
/// awake, asleep, or in light rest. The grazer stays down until its calm has nearly run and is
/// out two samples after it, and stays out.
#[test]
fn a_sleeping_dozing_or_resting_hunter_beside_a_hunkered_grazer_lets_it_out_after_the_calm() {
    let w = clock_off(812);
    let flora = Flora::new(FloraConfig::default());
    let calm = calm_ticks();
    for (what, state, light, expect) in [
        ("lying awake", State::Resting, false, posture::REST),
        ("asleep", State::Asleep, false, posture::ASLEEP),
        ("dozing (light rest)", State::Asleep, true, posture::DOZE),
    ] {
        let mut f = Fauna::new(config(true));
        f.set_births_enabled(false);
        let near = f.config.predation.still_threat_near_m;
        let g = body(&mut f, &w, GRAZER, 3.0, EAST);
        let lj = body(&mut f, &w, LJ, 3.0 + 0.8 * near, WEST);
        {
            let mut a = animal_mut(&mut f, lj);
            a.state = state;
            a.doze.light = light;
        }
        assert_eq!(crate::perception::posture_of(&f.config, &animal(&f, lj)), expect, "fixture: {what}");
        let now = f.tick;
        hunker(&mut f, g, now);
        let mut out_at = None;
        for k in 1..=calm + 2 {
            sense(&mut f, &w);
            refresh_respond(&mut f, &w, &flora, g);
            if k == 1 {
                assert!(tracks_threat(&f, g, lj), "fixture: {what}: the grazer knows the hunter as a threat");
            }
            if !down(&f, g) && out_at.is_none() {
                out_at = Some(k);
            }
        }
        let out = out_at.unwrap_or_else(|| panic!("{what} in contact: the grazer comes out after its calm"));
        assert!(out + 2 >= calm, "{what}: it stayed down through the calm (out at sample {out} of a {calm}-tick calm)");
        for _ in 0..calm {
            sense(&mut f, &w);
            refresh_respond(&mut f, &w, &flora, g);
            assert!(!down(&f, g) && !vigil(&f, g).fleeing, "{what}: it is not clamped again nor sent running");
        }
    }
}

/// **A hunter that stops resting presses again at once.** A grazer has come out beside a
/// lanternjaw lying still in contact. The hunter then gets up and walks at it, or starts a
/// strike on it where it lies: at the very next sample the grazer is down again.
#[test]
fn a_resting_hunter_that_moves_at_or_strikes_an_opened_grazer_clamps_it_at_once() {
    let w = clock_off(813);
    let flora = Flora::new(FloraConfig::default());
    let calm = calm_ticks();
    for what in ["walks at it", "starts a strike"] {
        let mut f = Fauna::new(config(true));
        f.set_births_enabled(false);
        let near = f.config.predation.still_threat_near_m;
        let g = body(&mut f, &w, GRAZER, 3.0, EAST);
        let lj = body(&mut f, &w, LJ, 3.0 + 0.8 * near, EAST);
        let now = f.tick;
        hunker(&mut f, g, now);
        for _ in 0..calm + 2 {
            sense(&mut f, &w);
            refresh_respond(&mut f, &w, &flora, g);
        }
        assert!(!down(&f, g), "fixture ({what}): out beside the resting hunter");
        sense(&mut f, &w);
        refresh_respond(&mut f, &w, &flora, g);
        assert!(!down(&f, g), "fixture ({what}): still out");
        {
            let cruise = f.config.manifest(LJ).cruise_m_per_s;
            let mut a = animal_mut(&mut f, lj);
            a.pose.heading_rad = WEST;
            match what {
                "walks at it" => {
                    a.state = State::Walking;
                    a.speed_m_s = cruise;
                    a.still_ticks = 0;
                }
                _ => {
                    let (x, z) = (a.pose.x, a.pose.z);
                    a.strike = Some(crate::Strike { phase: StrikePhase::Windup, ticks_left: u32::MAX / 2, prey: g, from_x: x, from_z: z, lure: false });
                }
            }
        }
        sense(&mut f, &w);
        refresh_respond(&mut f, &w, &flora, g);
        assert!(down(&f, g), "a resting hunter that {what}: the grazer is down at the next sample");
    }
}

/// **A strike with rests between its lunges keeps the grazer shut**: in contact, a lanternjaw
/// lunges for one sample, then lies still for a little less than the calm, three times over;
/// the hunker holds throughout. After its last lunge it lies still: the grazer comes out
/// within two samples of a calm from that lunge, not before the calm has nearly run.
#[test]
fn a_hunter_resting_between_lunges_keeps_the_grazer_shut_until_a_calm_after_the_last() {
    let w = clock_off(814);
    let flora = Flora::new(FloraConfig::default());
    let calm = calm_ticks();
    assert!(calm >= 6, "fixture: a calm of several samples");
    let mut f = Fauna::new(config(true));
    f.set_births_enabled(false);
    let near = f.config.predation.still_threat_near_m;
    let g = body(&mut f, &w, GRAZER, 3.0, EAST);
    let lj = body(&mut f, &w, LJ, 3.0 + 0.8 * near, WEST);
    let now = f.tick;
    hunker(&mut f, g, now);
    let set = |f: &mut Fauna, lunging: bool| {
        let mut a = animal_mut(f, lj);
        let (x, z) = (a.pose.x, a.pose.z);
        a.strike = lunging.then_some(crate::Strike { phase: StrikePhase::Lunge, ticks_left: u32::MAX / 2, prey: g, from_x: x, from_z: z, lure: false });
    };
    for cycle in 0..3 {
        set(&mut f, true);
        sense(&mut f, &w);
        refresh_respond(&mut f, &w, &flora, g);
        assert!(down(&f, g), "cycle {cycle}: down at the lunge");
        set(&mut f, false);
        for k in 0..calm - 3 {
            sense(&mut f, &w);
            refresh_respond(&mut f, &w, &flora, g);
            assert!(down(&f, g), "cycle {cycle}: still down {k} samples into the rest between lunges");
        }
    }
    let mut out_at = None;
    for k in 1..=calm + 2 {
        sense(&mut f, &w);
        refresh_respond(&mut f, &w, &flora, g);
        if !down(&f, g) && out_at.is_none() {
            out_at = Some(k);
        }
    }
    let out = out_at.expect("lying still past a calm after its last lunge, it lets the grazer out");
    // Samples since the last lunge: the last cycle's rest, then these.
    let since = calm - 3 + out;
    assert!(since + 2 >= calm && since <= calm + 2, "the calm counts from the last lunge (out {since} samples after it, a {calm}-tick calm)");
}

/// **A herd lineage without a hunker keeps FEAR-2's contact rule**: the same grazer with its
/// hunker switched off, a lanternjaw lying awake in contact and facing away from it (so only
/// contact makes it a threat). It runs from it, as before GRAZER-DRINK; the same hunter
/// lying just beyond contact, facing away, is watched (no flight).
#[test]
fn without_a_hunker_a_hunter_lying_awake_in_contact_still_sends_a_herd_grazer_running() {
    let w = clock_off(815);
    let flora = Flora::new(FloraConfig::default());
    for (d_of_near, runs) in [(0.8, true), (1.5, false)] {
        let mut f = Fauna::new(config(false));
        f.set_births_enabled(false);
        let near = f.config.predation.still_threat_near_m;
        let g = body(&mut f, &w, GRAZER, 3.0, EAST);
        let lj = body(&mut f, &w, LJ, 3.0 + d_of_near * near, EAST);
        assert_eq!(crate::perception::posture_of(&f.config, &animal(&f, lj)), posture::REST, "fixture: lying awake");
        let mut fled = false;
        for _ in 0..3 {
            sense(&mut f, &w);
            refresh_respond(&mut f, &w, &flora, g);
            fled |= vigil(&f, g).fleeing;
            assert!(!down(&f, g), "no hunker: it never clamps");
        }
        assert!(tracks_threat(&f, g, lj) || !runs, "fixture: it knows the hunter in contact as a threat");
        assert_eq!(fled, runs, "a hunter lying awake facing away at {d_of_near} x contact: runs = {runs}");
    }
}
