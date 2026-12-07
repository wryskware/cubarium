//! **TESTS-DISPLAY: the independent pass over VEILHOUND-DISPLAY's simulation side**
//! ([`FaunaView::displaying`], [`FaunaView::displaying_ids`]).
//!
//! The requirement (the package brief): a Veilhound reads as displaying exactly while its
//! meeting stands at the display phase with a rival named; never before a meeting, never once
//! the phase has moved on (chase, fight, yield), never once the meeting is over, never for a
//! body that died; the in-tick views carry nothing; reading it changes nothing; nothing new is
//! saved, so a loaded world reads it from its own (saved) tactical memory.
//!
//! The implementer's own pass (`bonds_display_tests`) covers the standoff's display → fight on
//! one thread and the save bytes with and without the read on that scene. This pass takes the
//! other routes out of a display: one side yielding (its rival then chasing it off and the
//! meeting ending), a death mid-display, a save mid-display, and the layer's own in-tick view.
//!
//! Every knob a case depends on is set here (as `bonds_meet_indep_tests` sets them); no shipped
//! default is asserted. A child of `step`, sharing its predation fixture (a flat plain 12 m round
//! in x).

use super::predation_fixture::{animal_mut, clock_off, introduce, place, EAST, WEST};
use crate::pack::tactics::MeetPhase;
use crate::{Departure, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{World, DT};
use cubarium_voxel_flora::{Flora, FloraConfig};

const VH: Founder = Founder::Chorister;
const LANE_Z: f64 = 1.625;

/// Meetings from 3 m, a 2 s display, a chase of at most 3 m; each grown hound weighs 1 for
/// itself and for the other side (`resolve_ally` 1, no den, young or age), a side yields under
/// 0.8 of the other, a wound of 0.5 halves resolve. With these, two unhurt hounds both hold
/// (1 ≥ 0.8) and display; one wounded 0.26 reads 1 × 0.5^(0.26/0.5) ≈ 0.70 < 0.8 and yields
/// while the other holds (the hand-worked case of `bonds_meet_indep_tests::rival_case`).
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    let t = &mut c.founders[VH.index()].pack.as_mut().expect("the Veilhound has a pack table").tactics;
    t.meet_m = 3.0;
    t.display_s = 2.0;
    t.chase_max_m = 3.0;
    t.yield_ratio = 0.8;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    t.resolve_wound_half = 0.5;
    t.rival_factor = 0.5;
    c
}

/// A grown hound with no den and no bonds, on its own heuristic, temperament neutral, at
/// `(x, LANE_Z)` facing `heading`.
fn hound(f: &mut Fauna, w: &World, x: f64, heading: f64) -> u64 {
    let id = introduce(f, w, VH, StartingStores::FULL);
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    animal_mut(f, id).temperament = crate::Temperament::NEUTRAL;
    place(f, id, x, LANE_Z, heading);
    id
}

/// Two hounds 2 m apart, facing; B wounded `b_wound`.
fn pair(seed: u64, b_wound: f64) -> (World, Fauna, u64, u64) {
    let w = clock_off(seed);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let a = hound(&mut f, &w, 5.125, EAST);
    let b = hound(&mut f, &w, 7.125, WEST);
    animal_mut(&mut f, b).wound = b_wound;
    (w, f, a, b)
}

/// The definition, read from the hound's own tactical memory (the readout `Fauna::hound`): a
/// rival named and the phase the display.
fn at_display(f: &Fauna, id: u64) -> bool {
    f.hound(id).is_some_and(|h| h.meet.rival.is_some() && h.meet.phase == MeetPhase::Display)
}

fn phase(f: &Fauna, id: u64) -> MeetPhase {
    f.hound(id).map_or(MeetPhase::None, |h| h.meet.phase)
}

/// Every body's reading on the layer's view against its memory, and the copied ids against the
/// living bodies at display (ascending, no id of a body not alive).
fn check_tick(f: &Fauna, k: usize) {
    let view = f.view();
    let mut ids = Vec::new();
    view.displaying_ids(&mut ids);
    let mut want: Vec<u64> = view.animals.iter().map(|x| x.id).filter(|&id| at_display(f, id)).collect();
    want.sort_unstable();
    assert_eq!(ids, want, "tick {k}: the displaying ids are exactly the living bodies at their display, ascending");
    for x in view.animals {
        assert_eq!(view.displaying(x.id), at_display(f, x.id), "tick {k}: body {}'s reading against its memory ({:?})", x.id, phase(f, x.id));
    }
}

/// **Requirement 1 (yield, chase, the meeting's end): a hound reads as displaying only while
/// its meeting stands at the display.** A holds and B (wounded) yields at once. Before any step
/// neither has a meeting and neither reads displaying. Every tick after, each reading is its
/// memory's (rival named, phase Display). Not vacuous: A is seen displaying and then, in the
/// same meeting, in a chase or a fight (not displaying there); B is seen yielding and never
/// reads displaying while it yields; A's meeting is seen over (no rival) after its display,
/// and it reads not displaying then.
#[test]
fn a_hound_reads_displaying_only_at_its_display_through_a_yield_a_chase_and_the_meetings_end() {
    let (w, mut f, a, b) = pair(901, 0.26);
    let view = f.view();
    assert!(!view.displaying(a) && !view.displaying(b), "before any meeting neither displays");
    let mut ids = vec![a, b];
    view.displaying_ids(&mut ids);
    assert!(ids.is_empty(), "before any meeting no ids (and the list is cleared first)");
    let mut flora = Flora::new(FloraConfig::default());
    let (mut a_shown, mut a_moved_on, mut b_yielded, mut a_over) = (false, false, false, false);
    for k in 0..600 {
        f.step_with(&w, &mut flora, 1);
        check_tick(&f, k);
        let v = f.view();
        a_shown |= v.displaying(a);
        if a_shown && matches!(phase(&f, a), MeetPhase::Chase | MeetPhase::Fight) {
            assert!(!v.displaying(a), "tick {k}: A in its {:?} reads not displaying", phase(&f, a));
            a_moved_on = true;
        }
        if phase(&f, b) == MeetPhase::Yield {
            assert!(!v.displaying(b), "tick {k}: B yielding reads not displaying");
            b_yielded = true;
        }
        if a_moved_on && f.hound(a).is_some_and(|h| h.meet.rival.is_none()) {
            assert!(!v.displaying(a), "tick {k}: A's meeting over, it reads not displaying");
            a_over = true;
        }
    }
    assert!(a_shown, "fixture: A displayed");
    assert!(b_yielded, "fixture: B yielded");
    assert!(a_moved_on, "fixture: A went from its display to a chase or a fight");
    assert!(a_over, "fixture: A's meeting ended");
}

/// The unhurt pair stepped to both at their display; then B is killed (a strike's death, its
/// remains left where it fell, 2 m in front of A). `after(n, fauna)` runs after each of the next
/// `ticks` steps.
fn death_mid_display(seed: u64, ticks: usize, mut after: impl FnMut(usize, &Fauna, u64, u64)) {
    let (w, mut f, a, b) = pair(seed, 0.0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut k = 0;
    while !(at_display(&f, a) && at_display(&f, b)) {
        assert!(k < 200, "fixture: both hounds at their display within 10 s");
        f.step_with(&w, &mut flora, 1);
        k += 1;
    }
    let j = f.animals().iter().position(|x| x.id == b).expect("B alive");
    f.lane(|cx| super::act::kill(cx, &mut flora, j, Departure::Killed { by: Founder::Lanternjaw }, Some(&w.view())));
    for n in 1..=ticks {
        f.step_with(&w, &mut flora, 1);
        assert!(f.view().animal(b).is_none(), "fixture: B is dead");
        after(n, &f, a, b);
    }
}

/// **Requirement 1 (death): no dead body reads as displaying.** Killed at its display, B is
/// never among the displaying ids nor reads displaying from the next tick on, every id listed
/// is a living body's, and every reading is its memory's.
#[test]
fn a_hound_killed_at_its_display_never_reads_displaying() {
    death_mid_display(903, 100, |n, f, _, b| {
        let v = f.view();
        assert!(!v.displaying(b), "{n} ticks after its death: the dead hound reads not displaying");
        let mut ids = Vec::new();
        v.displaying_ids(&mut ids);
        assert!(!ids.contains(&b), "{n} ticks after its death: the dead hound is not among the displaying ids ({ids:?})");
        assert!(ids.iter().all(|&id| v.animal(id).is_some()), "{n} ticks after: every displaying id is a living body ({ids:?})");
        check_tick(f, n);
    });
}

/// **Requirement 1 (its rival's death): a hound whose rival died stops displaying.** The same
/// death; A's display must end within one controller period of the Veilhound plus two ticks:
/// the meeting ends at A's next decision that sees the other dead (`tactics`: "Over: the other
/// went, seen turned away or dead"), and a decision comes at least once a controller period.
#[test]
#[ignore = "TESTS-DISPLAY finding: A never sees B's remains (its percept lists no carcass), so its meeting holds at the display for rival_keep_s (3 s) facing the dead rival; the view reports that memory faithfully"]
fn a_hound_whose_rival_died_at_the_display_stops_displaying_within_a_decision() {
    let mut ended = None;
    let mut bound = 0;
    death_mid_display(903, 100, |n, f, a, _| {
        bound = (f.config.manifest(VH).controller_period_s / DT).ceil() as usize + 2;
        if ended.is_none() && !f.view().displaying(a) {
            ended = Some(n);
        }
    });
    let ended = ended.unwrap_or(usize::MAX);
    assert!(ended <= bound, "A's display ends within a controller period and two ticks of its rival's death ({bound} ticks); it ended after {ended}");
}

/// **Requirement 3 (in-tick views): no rule can read the display.** With both hounds at their
/// display (the layer's view says so), the read surface the rules use inside a tick
/// (`See::with_view`, the layer's own view of its frozen rows) reads neither as displaying and
/// lists no ids.
#[test]
fn the_layers_own_view_inside_a_tick_carries_no_display() {
    let (w, mut f, a, b) = pair(905, 0.0);
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..200 {
        f.step_with(&w, &mut flora, 1);
        if at_display(&f, a) && at_display(&f, b) {
            break;
        }
    }
    assert!(f.view().displaying(a) && f.view().displaying(b), "fixture: both read displaying on the presenter's view");
    f.see().with_view(|v| {
        assert!(!v.displaying(a) && !v.displaying(b), "the rules' view reads no display");
        let mut ids = vec![a];
        v.displaying_ids(&mut ids);
        assert!(ids.is_empty(), "the rules' view lists no displaying ids");
    });
}

/// **Requirement 3 (no effect): reading the display every tick leaves the world as it was.** A
/// different scene and shape from the implementer's (the yield, the chase and the meeting's end,
/// on two threads, 25 s): stepped twice from one seed, once reading every body's display, the
/// ids and the hounds' memory every tick, once not; the saves are byte for byte the same.
#[test]
fn reading_the_display_through_a_yield_and_a_chase_on_two_threads_leaves_the_world_as_it_was() {
    let run = |read: bool| -> (Vec<u8>, u64, u64) {
        let (w, mut f, a, b) = pair(907, 0.26);
        let mut flora = Flora::new(FloraConfig::default());
        let (mut ids, mut seen) = (Vec::new(), 0u64);
        for _ in 0..500 {
            f.step_with(&w, &mut flora, 2);
            if read {
                let v = f.view();
                v.displaying_ids(&mut ids);
                seen += ids.len() as u64 + u64::from(v.displaying(a)) + u64::from(v.displaying(b));
            }
        }
        (f.save(), f.ledger.meeting_chases + f.ledger.meeting_fights, seen)
    };
    let (read, moved_on, seen) = run(true);
    let (unread, _, _) = run(false);
    assert!(seen > 0 && moved_on > 0, "fixture: a display seen ({seen}) and the meeting moved on ({moved_on} chases and fights)");
    assert!(read == unread, "the same world with and without the read");
}

/// **Requirement 4: a save made mid-display, loaded, reads the display from the loaded memory.**
/// The tactical memory is saved state (`side_table!`'s `saved` list holds `hounds`), so the
/// loaded layer's view must list the same displaying bodies as the layer it was saved from, and
/// each reading must be the loaded layer's own memory's. A save made before the meeting, loaded
/// after the original has reached its display, reads none (nothing carried from the later world).
#[test]
fn a_save_mid_display_loads_reading_its_own_memory_and_an_earlier_save_reads_none() {
    let (w, mut f, a, b) = pair(909, 0.0);
    let before = f.save();
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..200 {
        f.step_with(&w, &mut flora, 1);
        if at_display(&f, a) && at_display(&f, b) {
            break;
        }
    }
    let mut was = Vec::new();
    f.view().displaying_ids(&mut was);
    assert_eq!(was, {
        let mut v = vec![a, b];
        v.sort_unstable();
        v
    }, "fixture: both at their display when saved");
    let loaded = Fauna::load_in_world(&f.save(), &w).expect("the save loads");
    let mut got = Vec::new();
    loaded.view().displaying_ids(&mut got);
    assert_eq!(got, was, "the loaded layer lists the displaying bodies the saved one did");
    for id in [a, b] {
        assert!(at_display(&loaded, id), "the loaded memory holds body {id}'s display");
        assert_eq!(loaded.view().displaying(id), at_display(&loaded, id), "body {id}: the loaded view reads the loaded memory");
    }
    let earlier = Fauna::load_in_world(&before, &w).expect("the earlier save loads");
    let mut none = vec![a];
    earlier.view().displaying_ids(&mut none);
    assert!(none.is_empty(), "a save from before the meeting reads no display ({none:?})");
    assert!(!earlier.view().displaying(a) && !earlier.view().displaying(b));
}

