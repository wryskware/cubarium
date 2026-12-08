//! **TESTS-DEAD-RIVAL: the independent pass over DEAD-RIVAL** (Wrysk: "fix the hound displaying
//! at a dead rival").
//!
//! The requirement: a Veilhound whose rival dies in front of it stops its meeting at once (within
//! one decision) in every phase where it faces the rival; `rival_keep_s`, the hold for a rival no
//! longer sensed, keeps meaning a living rival that slipped out of sight; nothing is saved
//! differently and no decision of a hound whose rival is alive changes.
//!
//! The implementer's pass covers a death at the display (`bonds_display_indep_tests`) and a real
//! fight to the death (`bonds_meet_indep_tests`). This pass takes a death in the chase, another
//! body's remains beside a hound holding a living rival out of sight, two hounds meeting one rival
//! with a third pair beside them, the reach of "in front of it" either side of `meet_m`, and a
//! yielder whose rival dies (a report: the requirement covers the phases where the hound faces
//! its rival, and a yielder has turned away).
//!
//! "Within one decision" is read as the implementer's and the display pass's bound: one
//! controller period of the Veilhound plus two ticks (a decision comes at least once a period;
//! the death and the read of the memory each take a tick). A hold is checked as
//! `bonds_rival_tests` checks it: still named until `rival_keep_s` less two periods after the
//! last sensing, ended by `rival_keep_s` plus two periods. Every knob a case depends on is set
//! here; no shipped default is asserted. A child of `step`, on its predation fixture (a flat
//! plain 12 m round in x, 3 m deep).

use super::predation_fixture::{animal, animal_mut, clock_off, drive, introduce, EAST, SURFACE_Y, VOXEL_M, WEST};
use crate::bonds::BondKind;
use crate::pack::tactics::{MeetPhase, Meeting};
use crate::{Departure, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{World, DT};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const RING_M: f64 = 12.0;
const LANE_Z: f64 = 1.625;
/// Every case's `meet_m`.
const MEET_M: f64 = 3.0;

/// The knobs a case varies.
#[derive(Clone, Copy)]
struct Knobs {
    display_s: f64,
    keep_s: f64,
    yield_ratio: f64,
    chase_max_m: f64,
}

/// Meetings from `MEET_M`; touch within 1 m (so a chase stands out of touch over most of
/// `meet_m`); the chase at half way from cruise to sprint; each grown hound weighs 1 for itself
/// and for the other side (no den, young, age or meat); a wound of 0.5 halves resolve; a rival
/// met before moves it by half; a yielder keeps off 60 s, ended by a reserve under 0.3.
fn config(k: Knobs) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    let pk = c.founders[VH.index()].pack.as_mut().expect("the Veilhound has a pack table");
    pk.close_in_m = 1.0;
    pk.den_radius_m = 1.0;
    let t = &mut pk.tactics;
    t.meet_m = MEET_M;
    t.display_s = k.display_s;
    t.rival_keep_s = k.keep_s;
    t.yield_ratio = k.yield_ratio;
    t.chase_max_m = k.chase_max_m;
    t.chase_speed = 0.5;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_meat = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    t.resolve_wound_half = 0.5;
    t.rival_factor = 0.5;
    t.yield_keep_off_s = 60.0;
    t.border_cross_reserve = 0.3;
    c
}

fn fauna(k: Knobs) -> Fauna {
    let mut f = Fauna::new(config(k));
    f.set_births_enabled(false);
    f
}

fn put(f: &mut Fauna, id: u64, (x, z): (f64, f64), heading_rad: f64) {
    let mut a = f.body_mut(id);
    a.pose = crate::Pose { x, z, heading_rad, y_m: crate::surface_m(SURFACE_Y, VOXEL_M) };
    a.site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 };
}

/// A grown hound, no den, no bonds, on its own rules, temperament neutral, at `at` facing
/// `heading`, with an odour of its own (any two made here are strangers).
fn hound(f: &mut Fauna, w: &World, at: (f64, f64), heading: f64) -> u64 {
    let id = introduce(f, w, VH, StartingStores::FULL);
    crate::test_social::set_odour(f, id, crate::FOUNDING_GROUP_TAG | id);
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    animal_mut(f, id).temperament = crate::Temperament::NEUTRAL;
    put(f, id, at, heading);
    id
}

/// Body `id` killed now (a Veilhound's kill), its remains left where it stands.
fn kill(f: &mut Fauna, w: &World, flora: &mut Flora, id: u64) {
    let j = f.animals().iter().position(|x| x.id == id).expect("fixture: alive before the kill");
    f.lane(|cx| super::act::kill(cx, flora, j, Departure::Killed { by: VH }, Some(&w.view())));
    assert!(f.view().animal(id).is_none(), "fixture: body {id} is dead");
}

fn meet(f: &Fauna, id: u64) -> Meeting {
    f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
}

/// Its meeting still names `rival` (a meeting on: a phase).
fn names(f: &Fauna, id: u64, rival: u64) -> bool {
    let m = meet(f, id);
    m.rival == Some(rival) && m.phase != MeetPhase::None
}

fn kind_of(f: &Fauna, holder: u64, peer: u64) -> Option<BondKind> {
    f.bonds_of(holder).iter().find(|b| b.peer == peer).map(|b| b.kind)
}

fn alive(f: &Fauna, id: u64) -> bool {
    f.view().animal(id).is_some()
}

fn pos(f: &Fauna, id: u64) -> (f64, f64) {
    let a = animal(f, id);
    (a.pose.x, a.pose.z)
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dz) = crate::pose::wrapped_delta(a.0, a.1, b.0, b.1, cubarium_voxel::WrapM::ring(RING_M, f64::INFINITY));
    (dx * dx + dz * dz).sqrt()
}

fn remains_at(f: &Fauna, id: u64) -> (f64, f64) {
    f.view().remains.iter().find(|r| r.id == id).map(|r| (r.pose.x, r.pose.z)).expect("fixture: the dead lies as remains")
}

fn period(f: &Fauna) -> f64 {
    f.config.manifest(VH).controller_period_s
}

/// One decision: a controller period and two ticks, in ticks.
fn decision_ticks(f: &Fauna) -> usize {
    (period(f) / DT).ceil() as usize + 2
}

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

/// Steps until hound `id`'s meeting no longer names `rival`, at most `bound` ticks; the ticks
/// taken (`None`: still named after `bound`).
fn ends_within(f: &mut Fauna, w: &World, flora: &mut Flora, id: u64, rival: u64, bound: usize) -> Option<usize> {
    for n in 0..=bound {
        if !names(f, id, rival) {
            return Some(n);
        }
        if n < bound {
            f.step_with(w, flora, 1);
        }
    }
    None
}

/// Its memory holds nothing of dead `rival`: no tie and no yield record naming it.
fn keeps_nothing_of(f: &Fauna, id: u64, rival: u64, when: &str) {
    assert_eq!(kind_of(f, id, rival), None, "{when}: no tie to the dead hound");
    assert_eq!(meet(f, id).kept_record(rival), None, "{when}: no keep-off record naming the dead hound");
}

// ------------------------------------------------------------------ 1, 5. a death in the chase

/// **A hound whose rival dies in the chase, near it, ends its meeting within a decision and keeps
/// nothing of the dead.** A holds (1 against 1, yields under 0.8 of it) and B, wounded 0.26,
/// reads 1 × 0.5^0.52 ≈ 0.70 < 0.8 and yields at once (the hand-worked case of
/// `bonds_meet_indep_tests::rival_case`); A chases it (up to 6 m). B is killed the first tick A
/// stands in the chase with B out of touch (1 m) and within 2.5 m, inside `meet_m`: the body
/// lies in front of the chaser. `rival_keep_s` is 10 s, so a hold cannot pass for an end. B
/// was seen turned away (the chase's own start), which before the fix wrote the dead as a
/// rival beaten: after the end A holds no tie to B and no keep-off record naming it, and made
/// hungry for 5 s more it neither eats a hound's body nor meets the dead again.
#[test]
fn a_veilhound_whose_rival_dies_in_the_chase_near_it_ends_its_meeting_within_a_decision_and_keeps_nothing_of_it() {
    let w = clock_off(4101);
    let mut f = fauna(Knobs { display_s: 2.0, keep_s: 10.0, yield_ratio: 0.8, chase_max_m: 6.0 });
    let a = hound(&mut f, &w, (5.125, LANE_Z), EAST);
    let b = hound(&mut f, &w, (7.125, LANE_Z), WEST);
    animal_mut(&mut f, b).wound = 0.26;
    let mut flora = Flora::new(FloraConfig::default());
    let mut caught = false;
    for _ in 0..ticks(20.0) {
        f.step_with(&w, &mut flora, 1);
        if !alive(&f, b) {
            break;
        }
        let m = meet(&f, a);
        let d = dist(pos(&f, a), pos(&f, b));
        if m.rival == Some(b) && m.phase == MeetPhase::Chase && d > 1.0 && d <= MEET_M - 0.5 {
            caught = true;
            break;
        }
    }
    assert!(caught, "fixture: A stands in the chase with B alive, out of touch and within 2.5 m ({:?}, B alive {})", meet(&f, a), alive(&f, b));
    assert!(meet(&f, a).away, "fixture: A last saw B turned away (the end arm's old reason to write a win)");
    kill(&mut f, &w, &mut flora, b);
    assert!(dist(remains_at(&f, b), pos(&f, a)) <= MEET_M, "fixture: B lies within meet_m of A");
    let bound = decision_ticks(&f);
    let ended = ends_within(&mut f, &w, &mut flora, a, b, bound);
    assert!(ended.is_some(), "A's meeting ends within {bound} ticks of its rival's death in the chase (still {:?})", meet(&f, a));
    keeps_nothing_of(&f, a, b, "at the end");
    let eaten0 = f.ledger.eaten_carrion_by_founder_prey[VH.index()][VH.index()];
    animal_mut(&mut f, a).reserve = 0.0;
    animal_mut(&mut f, a).eating = true;
    for _ in 0..ticks(5.0) {
        f.step_with(&w, &mut flora, 1);
        assert_ne!(meet(&f, a).rival, Some(b), "tick {}: A meets the dead hound again", f.tick());
        keeps_nothing_of(&f, a, b, &format!("tick {}", f.tick()));
    }
    assert_eq!(f.ledger.eaten_carrion_by_founder_prey[VH.index()][VH.index()], eaten0, "A does not eat the hound it chased (a hound killed in a contest is left)");
}

// ------------------------------------------------------------------ 2, 6. the hold on a living rival

/// A at 5.125 m facing east, B 2 m in front facing it, driven standing (it runs no tactic); a
/// 30 s display, so A stands facing B. A third hound C is killed before the first step, its
/// remains left 1 m in front of A and 0.875 m off the lane (within `meet_m` of A). Once A names B,
/// B is put 2 m behind A, out of its senses (`bonds_rival_tests`: there it is), and the world
/// steps `keep_s + 1` s on `threads`. Per tick from then, whether A's meeting names B; C's
/// remains and A's place; the save at the end.
fn living_rival_behind(seed: u64, keep_s: f64, threads: usize) -> (Vec<bool>, (f64, f64), (f64, f64), Vec<u8>) {
    let w = clock_off(seed);
    let mut f = fauna(Knobs { display_s: 30.0, keep_s, yield_ratio: 0.5, chase_max_m: 3.0 });
    let a = hound(&mut f, &w, (5.125, LANE_Z), EAST);
    let b = hound(&mut f, &w, (7.125, LANE_Z), WEST);
    let c = hound(&mut f, &w, (6.125, LANE_Z + 0.875), WEST);
    drive(&mut f, b, 0.0, false);
    f.set_pool_threads(threads);
    let mut flora = Flora::new(FloraConfig::default());
    kill(&mut f, &w, &mut flora, c);
    let remains = remains_at(&f, c);
    for _ in 0..ticks(1.0) {
        f.step_with(&w, &mut flora, threads);
        if names(&f, a, b) {
            break;
        }
    }
    assert!(names(&f, a, b), "fixture: A meets B ({:?})", meet(&f, a));
    put(&mut f, b, (3.125, LANE_Z), EAST);
    let mut named = Vec::new();
    for _ in 0..ticks(keep_s + 1.0) {
        f.step_with(&w, &mut flora, threads);
        named.push(names(&f, a, b));
    }
    let at = pos(&f, a);
    (named, remains, at, f.save())
}

/// **A living rival out of sight still gets the full hold, with another hound's remains in front
/// of the hound.** B slips 2 m behind A (alive, unsensed) with `rival_keep_s` 2 s; C's body lies
/// within `meet_m` of A. Another body's remains are not the rival dead: A's meeting names B at
/// every tick until 2 s less two periods, and has ended by 2 s plus two periods (the hold runs out
/// as before). Against the fixture: with no hold (`rival_keep_s` 0) A's meeting drops within the
/// first second (B behind is truly out of its senses).
#[test]
fn a_living_rival_out_of_sight_gets_the_full_hold_beside_another_hounds_remains() {
    let keep = 2.0;
    let (named, remains, at, _) = living_rival_behind(4201, keep, 1);
    assert!(dist(remains, at) <= MEET_M, "fixture: C's remains lie within meet_m of A ({} m)", dist(remains, at));
    let p = period(&fauna(Knobs { display_s: 30.0, keep_s: keep, yield_ratio: 0.5, chase_max_m: 3.0 }));
    let hold = ticks(keep - 2.0 * p);
    let lapse = named[..hold].iter().position(|&n| !n);
    assert_eq!(lapse, None, "A names B through the hold ({hold} ticks); it lapsed after {lapse:?} ticks");
    let end = ticks(keep + 2.0 * p).min(named.len() - 1);
    assert!(!named[end], "the hold runs out: A's meeting has ended {end} ticks after B slipped behind");
    let (named0, ..) = living_rival_behind(4201, 0.0, 1);
    assert!(named0.iter().any(|&n| !n), "fixture: with no hold, B behind A is out of its senses and the meeting drops");
}

/// **No side effect on the living, and deterministic: the same meeting scene with no rival dead
/// (B alive behind A, a third hound's remains in front, the hold run out), run twice from one
/// seed on two threads, gives the same save bytes.** (Behaviour with a living rival unchanged
/// from main is argued from the diff in the pass's report, not by a run across branches.)
#[test]
fn the_living_rival_scene_is_the_same_world_on_a_rerun() {
    let (n1, _, _, one) = living_rival_behind(4202, 2.0, 2);
    let (n2, _, _, two) = living_rival_behind(4202, 2.0, 2);
    assert!(n1.iter().any(|&n| n), "fixture: a meeting held");
    assert_eq!(n1, n2, "the same meeting, tick by tick");
    assert!(one == two, "the same save bytes from the same seed");
}

// ------------------------------------------------------------------ 3. two on one rival, a third pair beside

/// Body `id`'s meeting set to a display of `rival` begun now, last sensed where `rival` stands.
fn meeting_with(f: &mut Fauna, id: u64, rival: u64) {
    let now = f.tick();
    let (x, z) = pos(f, rival);
    f.side_mut(|s| {
        s.hounds.entry(id).or_default().meet = Meeting { rival: Some(rival), phase: MeetPhase::Display, since: now, seen: [x, z], seen_tick: now, ..Meeting::default() };
    });
}

/// **Two hounds each meeting the same rival both end when it dies; a third pair meeting nearby is
/// untouched.** B stands (driven) at (6, 1); A1 2 m west of it facing east, A2 2 m east facing
/// west, each at its display of B; C at (6, 2.5) at its display of D at (8.5, 2.5), and D of C
/// (a 30 s display: everyone stands). After 1 s, B is killed: its body lies 1.5 m from C and
/// 2.9 m from D, inside `meet_m` of both. A1 and A2 end their meetings with B within a decision
/// and hold no tie to it; C's and D's meetings name each other, the same meetings (begun at the
/// same tick), every tick for 2 s after the death.
#[test]
fn two_veilhounds_on_one_rival_both_end_at_its_death_and_a_pair_meeting_beside_it_is_untouched() {
    let w = clock_off(4301);
    let mut f = fauna(Knobs { display_s: 30.0, keep_s: 10.0, yield_ratio: 0.5, chase_max_m: 3.0 });
    let b = hound(&mut f, &w, (6.0, 1.0), WEST);
    let a1 = hound(&mut f, &w, (4.0, 1.0), EAST);
    let a2 = hound(&mut f, &w, (8.0, 1.0), WEST);
    let c = hound(&mut f, &w, (6.0, 2.5), EAST);
    let d = hound(&mut f, &w, (8.5, 2.5), WEST);
    drive(&mut f, b, 0.0, false);
    for (id, rival) in [(a1, b), (a2, b), (c, d), (d, c)] {
        meeting_with(&mut f, id, rival);
    }
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..ticks(1.0) {
        f.step_with(&w, &mut flora, 1);
    }
    for (id, rival) in [(a1, b), (a2, b), (c, d), (d, c)] {
        assert!(names(&f, id, rival), "fixture: {id} still meets {rival} after 1 s ({:?})", meet(&f, id));
    }
    let (c0, d0) = (meet(&f, c), meet(&f, d));
    kill(&mut f, &w, &mut flora, b);
    let lies = remains_at(&f, b);
    assert!(dist(lies, pos(&f, c)) <= MEET_M && dist(lies, pos(&f, d)) <= MEET_M, "fixture: B lies within meet_m of C and of D");
    let bound = decision_ticks(&f);
    let mut ended = [None; 2];
    for n in 0..ticks(2.0) {
        for (k, id) in [a1, a2].into_iter().enumerate() {
            if ended[k].is_none() && !names(&f, id, b) {
                ended[k] = Some(n);
            }
        }
        for (id, rival, m0) in [(c, d, c0), (d, c, d0)] {
            let m = meet(&f, id);
            assert!(names(&f, id, rival) && m.since == m0.since, "{n} ticks after B's death: {id}'s meeting with living {rival} goes on as it was ({m:?}, was {m0:?})");
        }
        f.step_with(&w, &mut flora, 1);
    }
    for (k, id) in [a1, a2].into_iter().enumerate() {
        assert!(ended[k].is_some_and(|n| n <= bound), "hound {id}'s meeting with dead B ends within {bound} ticks (ended after {:?})", ended[k]);
        assert_eq!(kind_of(&f, id, b), None, "hound {id} holds no tie to dead B");
    }
}

// ------------------------------------------------------------------ 4. the reach: just inside, just outside

/// A at its display of B (standing, driven) 2 m in front, `rival_keep_s` 2 s. B is moved to
/// `gap_m` straight in front of A and killed in the same moment (no tick between: A last sensed
/// it where it stood). Per tick after, whether A's meeting names B; the body's distance from A;
/// A's tie to B at the end.
fn death_at(seed: u64, gap_m: f64) -> (Vec<bool>, f64, Option<BondKind>, f64) {
    let keep = 2.0;
    let w = clock_off(seed);
    let mut f = fauna(Knobs { display_s: 30.0, keep_s: keep, yield_ratio: 0.5, chase_max_m: 3.0 });
    let a = hound(&mut f, &w, (5.125, LANE_Z), EAST);
    let b = hound(&mut f, &w, (7.125, LANE_Z), WEST);
    drive(&mut f, b, 0.0, false);
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..ticks(1.0) {
        f.step_with(&w, &mut flora, 1);
        if names(&f, a, b) {
            break;
        }
    }
    assert!(names(&f, a, b), "fixture: A meets B");
    let (x, z) = pos(&f, a);
    put(&mut f, b, (x + gap_m, z), WEST);
    kill(&mut f, &w, &mut flora, b);
    let lies = dist(remains_at(&f, b), pos(&f, a));
    let mut named = Vec::new();
    for _ in 0..ticks(keep + 1.0) {
        f.step_with(&w, &mut flora, 1);
        named.push(names(&f, a, b));
    }
    (named, lies, kind_of(&f, a, b), period(&f))
}

/// **"In front of it" reaches `meet_m`: a rival dying just inside ends the meeting within a
/// decision; one dying just outside is held as one out of sight (`rival_keep_s`), then the meeting
/// ends; no tie to the dead either way.** The body 2.75 m and 3.25 m in front of A (`meet_m`
/// 3 m, a quarter metre either side). Inside: the meeting ends within a controller period and two
/// ticks. Outside: A's meeting names B until 2 s less two periods after the death and has ended
/// by 2 s plus two periods (the requirement keeps `rival_keep_s` for a rival not sensed; the
/// brief's reading of a body beyond `meet_m`).
#[test]
fn a_rival_dying_just_inside_meet_m_ends_the_meeting_at_once_and_just_outside_after_the_hold() {
    let (named, lies, tie, p) = death_at(4401, MEET_M - 0.25);
    assert!(lies < MEET_M, "fixture: the body lies inside meet_m ({lies} m)");
    let bound = (p / DT).ceil() as usize + 2;
    let ended = named.iter().position(|&n| !n);
    assert!(ended.is_some_and(|n| n < bound), "inside meet_m: the meeting ends within {bound} ticks of the death (ended after {ended:?})");
    assert_eq!(tie, None, "inside: no tie to the dead");

    let (named, lies, tie, p) = death_at(4402, MEET_M + 0.25);
    assert!(lies > MEET_M, "fixture: the body lies outside meet_m ({lies} m)");
    let hold = ticks(2.0 - 2.0 * p);
    assert_eq!(named[..hold].iter().position(|&n| !n), None, "outside meet_m: the hold applies ({hold} ticks)");
    let end = ticks(2.0 + 2.0 * p).min(named.len() - 1);
    assert!(!named[end], "outside meet_m: the meeting has ended by the hold and two periods ({end} ticks)");
    assert_eq!(tie, None, "outside: no tie to the dead");
}

// ------------------------------------------------------------------ 7. a yielder whose rival dies

/// **A yielder whose rival dies writes no tie to the dead, and its meeting ends.** B (wounded
/// 0.26) yields to A, which holds; A is killed the first tick B stands at its yield. The
/// requirement's "at once" is for the phases where a hound faces its rival, and a yielder has
/// turned away, so this asserts only what it clearly gives: B's meeting ends (within 20 s) and B
/// holds no tie to dead A. The ticks it takes and how long B's keep-off record of the dead lasts
/// are printed for the report.
#[test]
fn a_yielder_whose_rival_dies_ends_its_meeting_and_holds_no_tie_to_the_dead() {
    let w = clock_off(4501);
    let mut f = fauna(Knobs { display_s: 2.0, keep_s: 10.0, yield_ratio: 0.8, chase_max_m: 6.0 });
    let a = hound(&mut f, &w, (5.125, LANE_Z), EAST);
    let b = hound(&mut f, &w, (7.125, LANE_Z), WEST);
    animal_mut(&mut f, b).wound = 0.26;
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..ticks(10.0) {
        f.step_with(&w, &mut flora, 1);
        if meet(&f, b).phase == MeetPhase::Yield {
            break;
        }
    }
    assert!(meet(&f, b).phase == MeetPhase::Yield && alive(&f, a), "fixture: B yields to A ({:?})", meet(&f, b));
    let gap0 = dist(pos(&f, a), pos(&f, b));
    let seen = meet(&f, b).seen;
    kill(&mut f, &w, &mut flora, a);
    let bound = decision_ticks(&f);
    let ended = ends_within(&mut f, &w, &mut flora, b, a, ticks(20.0));
    let gone_at = dist(pos(&f, b), (seen[0], seen[1]));
    let mut kept_ticks = 0;
    while meet(&f, b).kept_record(a).is_some() && kept_ticks < ticks(70.0) {
        f.step_with(&w, &mut flora, 1);
        kept_ticks += 1;
    }
    eprintln!(
        "DEAD-RIVAL yielder report: A died {gap0:.2} m from yielding B; B's meeting ended {ended:?} ticks after (one decision is {bound}); B then stood {gone_at:.2} m from where it last sensed A; B's keep-off record of dead A lasted {kept_ticks} ticks more (yield_keep_off_s 60 s = {} ticks)",
        ticks(60.0)
    );
    assert!(ended.is_some(), "B's meeting with dead A ends ({:?})", meet(&f, b));
    assert_eq!(kind_of(&f, b, a), None, "B holds no tie to dead A");
}
