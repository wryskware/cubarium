//! **VEILHOUND-DISPLAY: a meeting's display, read out for the presenter** ([`FaunaView::displaying`]):
//! a Veilhound whose tactical memory stands at a meeting's display (a rival named, the phase
//! [`MeetPhase::Display`]) reads as displaying on the layer's view, and every other body does
//! not; the ids a presenter copies out ([`FaunaView::displaying_ids`], [`Displays::Ids`]) say the
//! same; reading it changes nothing in the world. And a measurement for the owner: how still a
//! displaying body is (the pose driver puts moving above the display).
//!
//! The scenes are BONDS P4's (`bonds_p4_tests`): the small plain (12 m round in x), a
//! meeting from 3 m, three seconds of display, a yield under 0.8 of the other side. A child of
//! `step`, sharing its predation fixture.

use super::predation_fixture::{animal, animal_mut, clock_off, drive, introduce, place, EAST, WEST};
use crate::pack::tactics::MeetPhase;
use crate::{Displays, Fauna, FaunaConfig, FaunaView, Founder, StartingStores};
use cubarium_voxel::{World, DT};
use cubarium_voxel_flora::{Flora, FloraConfig};

const VH: Founder = Founder::Chorister;
const RING_M: f64 = 12.0;

/// BONDS P4's knobs (its `config`): awake always, a meeting from 3 m, three seconds of display,
/// a yield under 0.8 of the other side, a chase of at most 4 m.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    let t = &mut c.founders[VH.index()].pack.as_mut().expect("the Veilhound has a pack table").tactics;
    t.meet_m = 3.0;
    t.display_s = 3.0;
    t.yield_ratio = 0.8;
    t.chase_max_m = 4.0;
    t.resolve_den = 0.5;
    t.resolve_young = 1.0;
    t.resolve_ally = 0.5;
    t.resolve_old = 0.0;
    t.resolve_wound_half = 0.5;
    t.rival_factor = 0.5;
    c
}

/// A grown hound with no den and no bonds, on its own heuristic (the tactic and its meeting
/// ladder), its temperament neutral, at `(x, 1.625)` facing `heading`.
fn hound(f: &mut Fauna, w: &World, x: f64, heading: f64) -> u64 {
    let id = introduce(f, w, VH, StartingStores::FULL);
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    animal_mut(f, id).temperament = crate::Temperament::NEUTRAL;
    place(f, id, x, 1.625, heading);
    id
}

/// BONDS P4's standoff: two lone hounds 2 m apart, facing, equal resolve (neither yields): they
/// display, then fight.
fn standoff(seed: u64) -> (World, Fauna, u64, u64) {
    let w = clock_off(seed);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let a = hound(&mut f, &w, 5.125, EAST);
    let b = hound(&mut f, &w, 7.125, WEST);
    (w, f, a, b)
}

/// The requirement, read from the hound's own memory: its meeting names `rival` (any rival when
/// `None`) and stands at the display.
fn at_display(f: &Fauna, id: u64) -> bool {
    f.hound(id).is_some_and(|h| h.meet.rival.is_some() && h.meet.phase == MeetPhase::Display)
}

/// **A hound at its meeting's display reads as displaying; one not at it does not.** The
/// standoff's two hounds, and a third standing still well away (a stand-still controller: its
/// tactic never runs, so it never meets). Every tick, each body's reading on the layer's view
/// is its memory's (a rival named at [`MeetPhase::Display`]), the ids copied out list exactly the
/// displaying bodies in ascending order, and a view carrying those ids reads the same. Not
/// vacuous: each hound of the pair reads displaying at some tick and, once its fight begins,
/// not; the third never does.
#[test]
fn a_hound_at_its_meetings_display_reads_as_displaying_and_no_other_body_does() {
    let (w, mut f, a, b) = standoff(83);
    let c = introduce(&mut f, &w, VH, StartingStores::FULL);
    place(&mut f, c, 11.125, 1.625, EAST);
    drive(&mut f, c, 0.0, false);
    let mut flora = Flora::new(FloraConfig::default());
    let (mut shown, mut after) = ([false; 2], [false; 2]);
    let mut ids = Vec::new();
    for k in 0..400 {
        f.step_with(&w, &mut flora, 1);
        let view = f.view();
        view.displaying_ids(&mut ids);
        let copied = FaunaView { displays: Displays::Ids(&ids), ..view };
        for &id in &[a, b, c] {
            let want = at_display(&f, id);
            assert_eq!(view.displaying(id), want, "tick {k}: body {id}'s reading against its memory ({:?})", f.hound(id).map(|h| h.meet.phase));
            assert_eq!(copied.displaying(id), want, "tick {k}: body {id}, the copied ids");
        }
        let mut want_ids: Vec<u64> = view.animals.iter().map(|x| x.id).filter(|&id| at_display(&f, id)).collect();
        want_ids.sort_unstable();
        assert_eq!(ids, want_ids, "tick {k}: the copied ids are the displaying bodies, ascending");
        for (j, &id) in [a, b].iter().enumerate() {
            shown[j] |= view.displaying(id);
            after[j] |= shown[j] && !view.displaying(id) && f.hound(id).is_some_and(|h| h.meet.phase == MeetPhase::Fight);
        }
        assert!(!view.displaying(c), "tick {k}: the hound standing apart never displays");
    }
    assert_eq!(shown, [true; 2], "fixture: both hounds of the standoff displayed");
    assert_eq!(after, [true; 2], "fixture: both went on to a fight, and read not displaying there");
    // A view that carries none reads none.
    let none = FaunaView { displays: Displays::None, ..f.view() };
    assert!([a, b, c].iter().all(|&id| !none.displaying(id)));
}

/// **Reading the display changes nothing**: the standoff stepped through its display and fight
/// twice from the same seed, once reading every body's display on the view (and copying the ids
/// out) every tick and once not; the saves are byte for byte the same.
#[test]
fn reading_the_display_leaves_the_world_as_it_was() {
    let run = |read: bool| -> (Vec<u8>, u64, u64) {
        let (w, mut f, _, _) = standoff(85);
        let mut flora = Flora::new(FloraConfig::default());
        let (mut ids, mut seen) = (Vec::new(), 0u64);
        for _ in 0..300 {
            f.step_with(&w, &mut flora, 1);
            if read {
                let view = f.view();
                view.displaying_ids(&mut ids);
                seen += view.animals.iter().filter(|x| view.displaying(x.id)).count() as u64;
            }
        }
        (f.save(), f.ledger.meetings, seen)
    };
    let (read, meetings, seen) = run(true);
    let (unread, _, _) = run(false);
    assert!(meetings > 0 && seen > 0, "fixture: a meeting with a display ({meetings} meetings, {seen} body-ticks displaying)");
    assert!(read == unread, "the same world with and without the read");
}

/// The share of display ticks each scene's displaying bodies are still, by the pose driver's
/// reading of drawn speed (`render.fine.walk_min_bl_s` 0.05 body lengths a second, smoothed over
/// `render.fine.speed_smooth_s` 0.25 s, walking until it falls under half that): (display
/// body-ticks, still ones, still at the raw tick speed).
fn display_stillness(f: &mut Fauna, w: &World, ticks: usize, mut before: impl FnMut(&mut Fauna)) -> (u64, u64, u64) {
    const WALK_MIN_BL_S: f64 = 0.05;
    const SMOOTH_S: f64 = 0.25;
    let mut flora = Flora::new(FloraConfig::default());
    let ring = cubarium_voxel::WrapM::ring(RING_M, f64::INFINITY);
    let mut track: std::collections::HashMap<u64, ((f64, f64), f64, bool)> = Default::default();
    let (mut n, mut still, mut raw_still) = (0u64, 0u64, 0u64);
    for _ in 0..ticks {
        before(f);
        f.step_with(w, &mut flora, 1);
        let view = f.view();
        for x in view.animals.iter().filter(|x| x.founder == Some(VH)) {
            let length = view.config.founder(VH).body_at(x.body).length_m;
            let now = (x.pose.x, x.pose.z);
            let (last, speed, walking) = track.get(&x.id).copied().unwrap_or((now, 0.0, false));
            let (dx, dz) = crate::pose::wrapped_delta(last.0, last.1, now.0, now.1, ring);
            let v = (dx * dx + dz * dz).sqrt() / DT;
            let speed = speed + (v - speed) * (1.0 - (-DT / SMOOTH_S).exp());
            let bl_s = speed / length;
            let walking = if walking { bl_s > 0.5 * WALK_MIN_BL_S } else { bl_s > WALK_MIN_BL_S };
            track.insert(x.id, (now, speed, walking));
            if view.displaying(x.id) {
                n += 1;
                still += u64::from(!walking);
                raw_still += u64::from(v / length <= WALK_MIN_BL_S);
            }
        }
    }
    (n, still, raw_still)
}

/// **Measurement for the owner, not a rule: how still is a displaying hound?** Two scenes: the
/// standoff (both standing 2 m apart when the meeting opens), and a walk-in (two hounds 5 m
/// apart driven toward each other at their cruise until 3.2 m apart, then handed to their own
/// heuristic, so the meeting opens on bodies in motion). Prints each scene's share of display
/// body-ticks the pose driver would read as still; asserts only that the display was seen.
#[test]
fn a_displaying_hound_is_still_most_of_its_display_measurement() {
    let (w, mut f, _, _) = standoff(83);
    let standoff = display_stillness(&mut f, &w, 200, |_| {});
    let w = clock_off(87);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let a = introduce(&mut f, &w, VH, StartingStores::FULL);
    let b = introduce(&mut f, &w, VH, StartingStores::FULL);
    for (id, x, h) in [(a, 2.125, EAST), (b, 7.125, WEST)] {
        place(&mut f, id, x, 1.625, h);
        animal_mut(&mut f, id).temperament = crate::Temperament::NEUTRAL;
        drive(&mut f, id, 1.0, false);
    }
    let mut handed = false;
    let walk_in = display_stillness(&mut f, &w, 300, |f| {
        if handed {
            return;
        }
        let (p, q) = (animal(f, a).pose, animal(f, b).pose);
        let (dx, dz) = crate::pose::wrapped_delta(p.x, p.z, q.x, q.z, cubarium_voxel::WrapM::ring(RING_M, f64::INFINITY));
        if (dx * dx + dz * dz).sqrt() <= 3.2 {
            let teachers = f.config.teachers;
            for id in [a, b] {
                f.controllers.set(id, crate::heuristic(VH, teachers));
            }
            handed = true;
        }
    });
    for (name, (n, still, raw)) in [("standoff", standoff), ("walk-in", walk_in)] {
        let share = |k: u64| if n == 0 { 0.0 } else { k as f64 / n as f64 };
        println!("veilhound-display {name}: display body-ticks {n}, still by the driver's reading {still} ({:.3}), still at the raw tick speed {raw} ({:.3})", share(still), share(raw));
        assert!(n > 0, "fixture {name}: a display was seen");
    }
    assert!(handed, "fixture: the walk-in hounds closed to 3.2 m");
}
