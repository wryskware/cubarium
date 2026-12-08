//! **BONDS-T3: the independent pass over Veilhound meetings** (`/build/scratch/BONDS/plan-stage1.md`
//! §2 "Meeting ladder"; the brief's eleven requirements, numbered in each test's note).
//!
//! BONDS-RESOLVE (Wrysk 2026-12-05, "follow the wolves") overruled three of the requirements
//! as first written: own ground no longer counts (2), a hound needs no stake to chase or fight
//! (8), and the winner chases anywhere up to `chase_max_m` and strikes a hound it catches (3,
//! 5); a hunt in hand is never broken by a meeting, on any ground (4). Those cases now ask the
//! new rule; what each was otherwise for is kept.
//!
//! Every expectation is worked by hand from the ladder's rules on knobs each case sets itself:
//! a hound's resolve is the sum of `resolve_den` (its den within 2 × `den_radius_m`),
//! `resolve_young` (its own dependent young sensed) and `resolve_ally` for itself and per
//! packmate sensed (no age counts here: `resolve_old` 0), halved per `resolve_wound_half` of
//! wound and moved by ±`rival_factor` against a rival it beat or lost to; it yields under
//! `yield_ratio` × the other side, which it reads as `resolve_ally` per grown opponent sensed
//! (here every hound has the same size). Every temperament is neutral. No shipped default is
//! asserted; a knob a case depends on is set here. A child of `step`, sharing its predation
//! fixture (a flat plain 12 m round in x, 3 m deep).

use super::predation_fixture::{animal, animal_mut, clock_off, drive, introduce, place, EAST, SURFACE_Y, VOXEL_M, WEST};
use crate::bonds::{BondKind, Rules};
use crate::pack::tactics::{MeetPhase, Meeting, Tactics};
use crate::perception::{class, posture, Percept, Track, SIGHT};
use crate::test_social::{make_dependent, set_den, tie};
use crate::{Departure, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{World, DT};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const FULL: StartingStores = StartingStores::FULL;
const RING_M: f64 = 12.0;
const LANE_Z: f64 = 1.625;
/// A body id no body holds (a marker or a rival met before, absent now).
const ABSENT: u64 = 9_999_999;

/// The knobs every case starts from: the Veilhound awake always; meetings from 3 m; a 2 s
/// display; a chase of at most 3 m; a den counts within 2 m (radius 1 m); touch within 2.5 m;
/// the den and young are off (each case turns on what it needs) and age counts for nothing;
/// each grown hound weighs 1 (`resolve_ally`: itself, a packmate, an opponent), and a side
/// yields under 0.5 of the other; a wound of 0.5 halves resolve; a rival
/// met before moves it by half. Ties: familiar at 0.25, packmate at 0.5, gone under 0.05, and
/// slow to grow (5 world days) unless a case says otherwise.
fn config(edit: impl FnOnce(&mut Tactics, &mut crate::Pack, &mut crate::Social)) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    let mut pk = c.founders[VH.index()].pack.expect("the Veilhound has a pack table");
    let mut so = c.founders[VH.index()].social.expect("the Veilhound has a social table");
    let mut tac = pk.tactics;
    let t = &mut tac;
    t.meet_m = 3.0;
    t.display_s = 2.0;
    t.chase_max_m = 3.0;
    t.yield_ratio = 0.5;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    t.resolve_wound_half = 0.5;
    t.rival_factor = 0.5;
    pk.den_radius_m = 1.0;
    pk.close_in_m = 2.5;
    so.familiar_level = 0.25;
    so.group_level = 0.5;
    so.bond_drop = 0.05;
    so.familiar_after_days = 5.0;
    so.bond_near_m = 4.0;
    edit(&mut tac, &mut pk, &mut so);
    pk.tactics = tac;
    c.founders[VH.index()].pack = Some(pk);
    c.founders[VH.index()].social = Some(so);
    c
}

fn fauna(c: FaunaConfig) -> Fauna {
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    f
}

/// Body `id` on its own heuristic (the tactic and its ladder), its temperament neutral.
fn own_heuristic(f: &mut Fauna, id: u64) {
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    animal_mut(f, id).temperament = crate::Temperament::NEUTRAL;
}

/// A grown hound with no den and no bonds, on its heuristic, at `(x, LANE_Z)` facing `heading`.
fn hound(f: &mut Fauna, w: &World, x: f64, heading: f64) -> u64 {
    let id = introduce(f, w, VH, FULL);
    own_heuristic(f, id);
    place(f, id, x, LANE_Z, heading);
    id
}

/// The face under `x` on the lane (a den site).
fn site_at(x: f64) -> Site {
    Site { x: (x / VOXEL_M) as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M) as u32 }
}

/// `marker`'s fresh marks on every mark cell of the plain whose centre column lies in `[x0, x1)`.
fn mark_span(f: &mut Fauna, w: &World, marker: u64, x0: f64, x1: f64) {
    let cell = f.config().founder(VH).social.expect("social").mark_cell_m;
    let mut x = x0 + 0.5 * cell;
    while x < x1 {
        let mut z = 0.5 * cell;
        while z < 3.0 {
            let s = Site { x: (x / VOXEL_M) as u32, y: SURFACE_Y, z: (z / VOXEL_M) as u32 };
            crate::test_social::mark(f, &w.view(), s, marker);
            z += cell;
        }
        x += cell;
    }
}

/// `holder`'s own slot for `peer` written as `kind` at `strength` (one side only).
fn remember(f: &mut Fauna, holder: u64, peer: u64, kind: BondKind, strength: f64) {
    let r = Rules::of(f.config(), VH).expect("rules");
    let now = f.tick();
    f.lane(|cx| {
        cx.side.bonds.entry(holder).or_default().note(peer, kind, strength, now, &r, 0);
    });
}

/// `holder`'s tie to `peer` now, faded (0 with no slot).
fn strength(f: &Fauna, holder: u64, peer: u64) -> f64 {
    let r = Rules::of(f.config(), VH).expect("rules");
    f.side().bonds.get(&holder).map_or(0.0, |t| t.strength(peer, f.tick(), &r))
}

fn kind_of(f: &Fauna, holder: u64, peer: u64) -> Option<BondKind> {
    f.bonds_of(holder).iter().find(|b| b.peer == peer).map(|b| b.kind)
}

fn meet(f: &Fauna, id: u64) -> Meeting {
    f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
}

fn alive(f: &Fauna, id: u64) -> bool {
    f.view().animal(id).is_some()
}

fn wound(f: &Fauna, id: u64) -> f64 {
    f.view().animal(id).map_or(f64::INFINITY, |a| a.wound)
}

fn striking(f: &Fauna, id: u64) -> bool {
    f.view().animal(id).is_some_and(|a| a.strike.is_some())
}

fn strikes(f: &Fauna) -> u64 {
    f.ledger.strikes_by_founder[VH.index()]
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dz) = crate::pose::wrapped_delta(a.0, a.1, b.0, b.1, cubarium_voxel::WrapM::ring(RING_M, f64::INFINITY));
    (dx * dx + dz * dz).sqrt()
}

fn pos(f: &Fauna, id: u64) -> (f64, f64) {
    let a = animal(f, id);
    (a.pose.x, a.pose.z)
}

/// A dependent young of the Veilhound (a small body; its mother `mother`, which need not be a
/// body here), standing still at `x` (a stand-still controller keeps it where the case puts it).
fn pup(f: &mut Fauna, w: &World, x: f64, mother: Option<u64>) -> u64 {
    let id = introduce(f, w, VH, StartingStores { body: 0.3, reserve: 0.0 });
    match mother {
        Some(m) => make_dependent(f, id, m),
        None => f.lane(|cx| {
            let i = cx.animals.binary_search_by_key(&id, |a| a.id).expect("a body");
            cx.animals[i].mother = Some(ABSENT);
        }),
    }
    place(f, id, x, LANE_Z, EAST);
    drive(f, id, 0.0, false);
    assert!(crate::social::dependent(f.config(), &animal(f, id)), "fixture: a dependent young");
    id
}

// ------------------------------------------------------------------ 1. order

/// **Requirement 1: display comes first; no strike before the display time.** A resident at its
/// den (den 1 + itself 1 = 2) and a grown stranger 1.5 m off at its own den (den 1 + itself 1);
/// each weighs the other at 1 × 0.5, so neither yields and, in touch (2.5 m), they reach a
/// fight. Each one's first meeting step is a display;
/// it neither chases nor starts a strike before it has displayed; and no strike starts until
/// `display_s` after its own meeting began. A fight is reached (not a vacuous case).
#[test]
fn display_comes_before_any_chase_or_strike_and_no_strike_before_the_display_time() {
    let w = clock_off(301);
    let mut f = fauna(config(|t, _, _| {
        t.resolve_den = 1.0;
    }));
    let res = f.found_group(&w, site_at(2.125), VH, FULL, EAST, 1)[0];
    own_heuristic(&mut f, res);
    place(&mut f, res, 2.125, LANE_Z, EAST);
    let stranger = hound(&mut f, &w, 3.625, WEST);
    set_den(&mut f, stranger, Some(site_at(3.625)));
    let display_s = f.config().founder(VH).pack.unwrap().tactics.display_s;
    let mut flora = Flora::new(FloraConfig::default());
    let pair = [(res, stranger), (stranger, res)];
    let mut first_phase = [None; 2];
    let mut displayed = [false; 2];
    let mut struck = [false; 2];
    for _ in 0..400 {
        f.step_with(&w, &mut flora, 1);
        for (j, &(me, other)) in pair.iter().enumerate() {
            let m = meet(&f, me);
            if m.rival == Some(other) && m.phase != MeetPhase::None && first_phase[j].is_none() {
                first_phase[j] = Some(m.phase);
            }
            displayed[j] |= m.phase == MeetPhase::Display;
            if m.phase == MeetPhase::Chase {
                assert!(displayed[j], "tick {}: {me} chases before it displayed", f.tick());
            }
            if striking(&f, me) && !struck[j] {
                struck[j] = true;
                assert!(displayed[j], "tick {}: {me} strikes before it displayed", f.tick());
                let shown = f.tick().saturating_sub(m.since) as f64 * DT;
                assert!(shown >= display_s - 1e-9, "{me} starts a strike {shown} s into its meeting, under the {display_s} s display");
            }
        }
    }
    assert_eq!(first_phase, [Some(MeetPhase::Display); 2], "each one's meeting opens with a display");
    assert!(struck.iter().any(|&s| s) && strikes(&f) > 0, "the two reach a fight (not a vacuous case)");
}

/// **Requirement 1 (the display's form, plan §2: "stand, face, regroup howl"): a displaying
/// hound stands facing the other.** A with nothing (itself 1) and B at its den (den 1 +
/// itself 1), each weighing the other at 1 and yielding under 0.8 of it, so both hold their
/// display; they start 2 m apart, each facing the other. On every tick either is at its
/// display (before 2 s pass, so nothing follows it), it stays within 0.25 m of where it stood
/// and its heading within 45 degrees of the bearing to the other.
#[test]
fn a_displaying_hound_stands_facing_the_other() {
    let w = clock_off(305);
    let mut f = fauna(config(|t, _, _| {
        t.resolve_den = 1.0;
        t.yield_ratio = 0.8;
    }));
    let a = hound(&mut f, &w, 5.125, EAST);
    let b = hound(&mut f, &w, 7.125, WEST);
    set_den(&mut f, b, Some(site_at(7.125)));
    let start = [pos(&f, a), pos(&f, b)];
    let mut flora = Flora::new(FloraConfig::default());
    let mut displayed = 0;
    for _ in 0..38 {
        f.step_with(&w, &mut flora, 1);
        for (j, (me, other)) in [(a, b), (b, a)].into_iter().enumerate() {
            if meet(&f, me).phase != MeetPhase::Display {
                continue;
            }
            displayed += 1;
            let (m, o) = (animal(&f, me), animal(&f, other));
            let (dx, dz) = crate::pose::wrapped_delta(m.pose.x, m.pose.z, o.pose.x, o.pose.z, cubarium_voxel::WrapM::ring(RING_M, f64::INFINITY));
            let off = (m.pose.heading_rad - dx.atan2(dz) + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            assert!(off.abs() <= 45f64.to_radians(), "tick {}: {me} at its display faces {:.0} degrees off the other", f.tick(), off.to_degrees());
            assert!(dist(start[j], pos(&f, me)) <= 0.25, "tick {}: {me} at its display walked {} m", f.tick(), dist(start[j], pos(&f, me)));
        }
    }
    assert!(displayed > 20, "fixture: both displayed ({displayed} hound-ticks)");
}

// ------------------------------------------------------------------ 2. resolve

#[derive(Clone, Copy, Debug)]
enum Stake {
    OwnGround,
    Den,
    DenFar,
    Young,
    Packmate,
    WeakTie,
    DenWounded,
}

/// One meeting at display, yields under 1.5 × the other side: hound A at 5.125 m facing east
/// with only `stake` (its knob at `knob`; a young or a third hound stands ahead of it, to its
/// side, in its sight), hound B 2 m east facing it with nothing. Stepped 1.5 s (under the 2 s
/// display, so nothing past a display, a yield or the chase of one breaking off can happen).
/// Returns whether A yielded, whether B yielded, and whether either fought other than as a
/// catch in a chase (BONDS-CHASE: the chase begins the moment the other breaks off, so a catch
/// in touch may strike the one that yields; a fight from the display may not happen).
fn resolve_case(seed: u64, stake: Stake, knob: f64) -> (bool, bool, bool) {
    let w = clock_off(seed);
    let mut f = fauna(config(|t, _, _| {
        t.yield_ratio = 1.5;
        match stake {
            Stake::Den | Stake::DenFar | Stake::DenWounded => t.resolve_den = knob,
            Stake::Young => t.resolve_young = knob,
            Stake::OwnGround | Stake::Packmate | Stake::WeakTie => {}
        }
    }));
    let a = hound(&mut f, &w, 5.125, EAST);
    let b = hound(&mut f, &w, 7.125, WEST);
    match stake {
        Stake::OwnGround => mark_span(&mut f, &w, a, 0.0, RING_M),
        Stake::DenWounded => {
            set_den(&mut f, a, Some(site_at(5.125)));
            animal_mut(&mut f, a).wound = 0.6;
        }
        Stake::Den => set_den(&mut f, a, Some(site_at(5.125))),
        Stake::DenFar => set_den(&mut f, a, Some(site_at(0.125))),
        Stake::Young => {
            let y = pup(&mut f, &w, 5.625, Some(a));
            place(&mut f, y, 5.625, 2.5, EAST);
        }
        Stake::Packmate | Stake::WeakTie => {
            // Ahead of A and to its side, facing back at it, standing still: in A's sight.
            let c = hound(&mut f, &w, 5.625, WEST);
            place(&mut f, c, 5.625, 2.5, WEST);
            drive(&mut f, c, 0.0, false);
            if matches!(stake, Stake::Packmate) {
                tie(&mut f, a, c, BondKind::Companion);
            } else {
                remember(&mut f, a, c, BondKind::Companion, 0.3);
                remember(&mut f, c, a, BondKind::Companion, 0.3);
            }
        }
    }
    let mut flora = Flora::new(FloraConfig::default());
    let (mut ya, mut yb, mut fought) = (false, false, false);
    for _ in 0..30 {
        f.step_with(&w, &mut flora, 1);
        ya |= meet(&f, a).phase == MeetPhase::Yield;
        yb |= meet(&f, b).phase == MeetPhase::Yield;
        fought |= [a, b].into_iter().any(|id| {
            let m = meet(&f, id);
            m.phase == MeetPhase::Fight && !m.chased
        });
    }
    (ya, yb, fought)
}

/// **Requirement 2: the den, the young and a packmate each raise resolve, own ground does not,
/// a wound lowers it, and the side with more resolve holds while the other yields without a
/// fight.** Against one grown opponent (weighed 1; yield under 1.5) a hound with nothing but
/// itself (1) yields. Given one thing more worth 1 — its den where it stands, its own
/// dependent young beside it, one packmate beside it — it holds (2 ≥ 1.5) and the opponent,
/// with only itself, yields (1 < 1.5; against the packmate pair, 1 < 3); nobody fights from the
/// display (a catch in the chase of the one breaking off may strike, BONDS-CHASE). Each
/// is checked against its own control: the same den or young with its knob at 0, a den 5 m off
/// (beyond 2 × the 1 m radius), the third hound held at 0.3 (under the 0.5 packmate level: an
/// opponent, not an ally: 1 < 1.5 × 2), the den with a wound of 0.6 (2 × 0.5^1.2 ≈ 0.87 <
/// 1.5), and ground all of its own marks (worth nothing: 1 < 1.5).
#[test]
fn each_stake_raises_resolve_a_wound_lowers_it_and_the_stronger_side_holds() {
    let holds = [(Stake::Den, 1.0), (Stake::Young, 1.0), (Stake::Packmate, 0.0)];
    for (k, &(stake, knob)) in holds.iter().enumerate() {
        let (ya, yb, s) = resolve_case(310 + k as u64, stake, knob);
        assert!(!ya, "{stake:?}: with this stake worth 1 the hound holds");
        assert!(yb, "{stake:?}: the opponent with no resolve yields");
        assert!(!s, "{stake:?}: the weaker yields without a fight from the display");
    }
    let yields = [(Stake::OwnGround, 0.0), (Stake::Den, 0.0), (Stake::DenFar, 1.0), (Stake::Young, 0.0), (Stake::WeakTie, 0.0), (Stake::DenWounded, 1.0)];
    for (k, &(stake, knob)) in yields.iter().enumerate() {
        let (ya, _, _) = resolve_case(320 + k as u64, stake, knob);
        assert!(ya, "{stake:?} (knob {knob}): without that stake's resolve the hound yields");
    }
}

/// One meeting at display between A and B, each with nothing but itself (resolve 1), each
/// weighing the other at 1 and yielding under 0.8 of it, so neither yields unless a memory or
/// a wound moves it. `before` writes what each holds;
/// `b_wound` is B's wound. Stepped 1.5 s (within the 2 s display). Whether A and B yielded.
fn rival_case(seed: u64, b_wound: f64, before: impl FnOnce(&mut Fauna, u64, u64)) -> (bool, bool) {
    let w = clock_off(seed);
    let mut f = fauna(config(|t, _, _| {
        t.yield_ratio = 0.8;
    }));
    let a = hound(&mut f, &w, 5.125, EAST);
    let b = hound(&mut f, &w, 7.125, WEST);
    animal_mut(&mut f, b).wound = b_wound;
    before(&mut f, a, b);
    let mut flora = Flora::new(FloraConfig::default());
    let (mut ya, mut yb) = (false, false);
    for _ in 0..30 {
        f.step_with(&w, &mut flora, 1);
        ya |= meet(&f, a).phase == MeetPhase::Yield;
        yb |= meet(&f, b).phase == MeetPhase::Yield;
    }
    (ya, yb)
}

/// **Requirement 2: a hound that lost to a rival yields to that rival sooner, the winner holds,
/// and another stranger gets no such effect.** With nothing remembered both hold (1 ≥ 0.8).
/// A holding B as a rival it lost to reads 1 × 0.5 < 0.8 and yields at display while B holds;
/// A holding a different hound (absent) as one it lost to holds against B. B wounded 0.26
/// (1 × 0.5^0.52 ≈ 0.70 < 0.8) yields; the same B holding A as a rival it beat reads
/// 0.70 × 1.5 ≈ 1.05 and holds.
#[test]
fn a_hound_that_lost_yields_to_that_rival_sooner_and_the_winner_holds() {
    let lost = BondKind::Rival { won: false };
    let won = BondKind::Rival { won: true };
    assert_eq!(rival_case(330, 0.0, |_, _, _| {}), (false, false), "nothing remembered: both hold their display");
    assert_eq!(rival_case(331, 0.0, |f, a, b| remember(f, a, b, lost, 0.5)), (true, false), "A lost to B before: A yields at display, B holds");
    assert_eq!(rival_case(332, 0.0, |f, a, _| remember(f, a, ABSENT, lost, 0.5)), (false, false), "A lost to another hound: against B it holds");
    assert_eq!(rival_case(333, 0.26, |_, _, _| {}), (false, true), "B wounded: B yields");
    assert_eq!(rival_case(334, 0.26, |f, a, b| remember(f, b, a, won, 0.5)), (false, false), "B wounded but it beat A before: B holds");
}

// ------------------------------------------------------------------ 3. the chase

/// A resident at its den (den 1 + itself 1 = 2) and a lone stranger 4.5 m east (itself 1), out of
/// touch (2.5 m), so the resident's display does not end with the stranger still turning within
/// reach of it; yields under 1.5 × the other side, so the stranger yields at once and breaks off
/// east, away from it, and the resident holds; met from 5 m with a 0.5 s display (so the one
/// breaking off is still in the meeting when the display ends; BONDS-CHASE: the chase begins as
/// it breaks off). The ground: `marks` lays the resident's marks
/// on `[0, 6)` (its ground ends 0.875 m east of it) or, with `false`, an absent hound's over
/// the whole ring (foreign to both). Stepped 30 s; per tick the resident's phase, meeting start
/// and position.
fn chase_run(seed: u64, marks: bool) -> (Vec<(MeetPhase, u64, (f64, f64))>, u64, bool) {
    let w = clock_off(seed);
    let mut f = fauna(config(|t, _, so| {
        t.resolve_den = 1.0;
        t.yield_ratio = 1.5;
        t.display_s = 0.5;
        t.meet_m = 5.0;
        // Mark cells 2 m wide: the resident's marks on `[0, 6)` end at 6 m.
        so.mark_cell_m = 2.0;
    }));
    let res = hound(&mut f, &w, 5.125, EAST);
    set_den(&mut f, res, Some(site_at(5.125)));
    let stranger = hound(&mut f, &w, 9.625, WEST);
    // BONDS-PATROL: the resident sated, so it holds its den rather than patrolling (hungry)
    // off the marked lane onto ground it would mark its own.
    sate(&mut f, res);
    if marks {
        mark_span(&mut f, &w, res, 0.0, 6.0);
    } else {
        mark_span(&mut f, &w, ABSENT, 0.0, RING_M);
    }
    let mut flora = Flora::new(FloraConfig::default());
    let mut trace = Vec::new();
    let mut yielded = false;
    for _ in 0..600 {
        f.step_with(&w, &mut flora, 1);
        let m = meet(&f, res);
        yielded |= meet(&f, stranger).phase == MeetPhase::Yield;
        trace.push((m.phase, m.since, pos(&f, res)));
    }
    (trace, f.ledger.meeting_chases, yielded)
}

/// **Requirement 3 (BONDS-RESOLVE: "chase anywhere up to the limit"): the chase happens on any
/// ground, once a meeting, and ends within `chase_max_m` of where it began.** The same resident
/// and yielding stranger: on ground foreign to both the resident chases; with its own marks
/// only up to 6 m it chases off them (a chasing pose east of 6.25 m); each time it enters the
/// chase at most once per meeting, and while chasing it is never farther from where the chase
/// began than 3 m plus two ticks of its own largest step (the decision is taken before the
/// tick's move, and the first chasing pose is seen one move after it began).
#[test]
fn a_chase_runs_on_any_ground_once_and_within_the_chase_distance() {
    for (seed, marks) in [(340, false), (341, true)] {
        let (trace, chases, yielded) = chase_run(seed, marks);
        assert!(yielded, "fixture (marks {marks}): the stranger yields");
        assert!(trace.iter().any(|t| t.0 == MeetPhase::Chase) && chases > 0, "marks {marks}: the resident chases the one that yields");
        if marks {
            let off = trace.iter().filter(|t| t.0 == MeetPhase::Chase).map(|t| (t.2).0).fold(f64::NEG_INFINITY, f64::max);
            assert!(off > 6.25, "the chase runs off the resident's own ground (east of 6 m): its farthest chasing pose is at x {off}");
        }
        let step = trace.windows(2).map(|p| dist(p[0].2, p[1].2)).fold(0.0, f64::max);
        let max_m = 3.0;
        let mut entries: Vec<u64> = Vec::new();
        let mut start = None;
        for (k, &(phase, since, at)) in trace.iter().enumerate() {
            // A chase goes on through a fight (a catch) and back: one chase.
            let went_on = k > 0 && matches!(trace[k - 1].0, MeetPhase::Chase | MeetPhase::Fight) && trace[k - 1].1 == since;
            if phase == MeetPhase::Chase {
                if !entries.contains(&since) {
                    entries.push(since);
                    start = Some(at);
                } else if !went_on {
                    let s0 = start.expect("the first chase's start");
                    let gap: Vec<String> = trace[..k].iter().rev().take_while(|t| t.0 != MeetPhase::Chase).map(|t| format!("{:?}", t.0)).collect();
                    panic!("marks {marks}, tick {k}: a second chase in the meeting begun at tick {since}, {} m from where the first began, after {} ticks of {:?}", dist(s0, at), gap.len(), gap.last());
                }
                let d = dist(start.expect("a chase start"), at);
                assert!(d <= max_m + 2.0 * step, "marks {marks}, tick {k}: {d} m from where the chase began (at most {max_m} m + {} m)", 2.0 * step);
            }
        }
    }
}

// ------------------------------------------------------------------ 4. a hunt in hand

/// What a hound sees of body `id` now: a sight track as the senses write it.
fn seen(f: &Fauna, me: u64, id: u64, cls: u8) -> Track {
    let (m, o) = (animal(f, me), animal(f, id));
    Track {
        known: true,
        id,
        lineage: o.founder.expect("a lineage").index() as u8,
        class: cls,
        modes: SIGHT,
        x: o.pose.x,
        z: o.pose.z,
        y_m: o.pose.y_m,
        site: (o.site.x, o.site.y, o.site.z),
        grounded: true,
        d_m: dist((m.pose.x, m.pose.z), (o.pose.x, o.pose.z)),
        size_m: crate::body_of(f.config(), &o).expect("a body").length_m,
        tick: f.tick(),
        heading: o.pose.heading_rad,
        posture: posture::ACTIVE,
        ..Track::default()
    }
}

/// Hound `me`'s record holds exactly what it sees of `bodies`, on ground its own or unmarked.
fn sees(f: &mut Fauna, me: u64, bodies: &[(u64, u8)], own_ground: bool) {
    let tracks: Vec<Track> = bodies.iter().map(|&(id, c)| seen(f, me, id, c)).collect();
    let mut p = Percept::default();
    p.tracks[..tracks.len()].copy_from_slice(&tracks);
    p.n = tracks.len() as u8;
    p.tick = f.tick();
    p.ground.own = if own_ground { 1.0 } else { 0.0 };
    f.side_mut(|s| {
        s.percepts.insert(me, p);
    });
}

/// One sample of hound `me`'s tactic, its senses fixed by the case.
fn decide(f: &mut Fauna, w: &World, flora: &Flora, me: u64) -> crate::controller::Actions {
    let i = f.animals().iter().position(|a| a.id == me).expect("a body");
    f.lane(|cx| crate::pack::tactics::tactic(cx, i, &w.view(), &flora.view(), false, 1.0, crate::controller::Actions::REST, None)).expect("a pack body samples")
}

/// **Requirement 4 (BONDS-RESOLVE: where it stands no longer counts in a meeting): a hound
/// committed to a prey chase, on its own ground or not, keeps to the hunt's rules; a stranger
/// appearing starts no meeting for it.** A hungry hound commits to a lone standing loftstrider
/// calf. Then a grown stranger appears 1.5 m off (inside `meet_m`): on its own ground and on
/// unmarked ground the hound decides exactly as its twin that does not see the stranger (the
/// same action and the same memory, no meeting). The control: the same hound with its hunt
/// cleared from its memory meets the stranger (the stranger is one it would meet).
#[test]
fn a_committed_chase_is_not_broken_by_a_stranger_on_any_ground() {
    let w = clock_off(350);
    let flora = Flora::new(FloraConfig::default());
    let mut c = config(|_, _, _| {});
    let ls = Founder::Loftstrider;
    c.founders[ls.index()].active = crate::Activity::Always;
    c.founders[ls.index()].agility = 0.0;
    c.founders[ls.index()].vigilance.mode = crate::VigilMode::None;
    let mut f = fauna(c);
    f.world_geometry = Some((RING_M, VOXEL_M));
    let h = introduce(&mut f, &w, VH, StartingStores { body: 1.0, reserve: 0.6 });
    own_heuristic(&mut f, h);
    place(&mut f, h, 2.0, LANE_Z, EAST);
    animal_mut(&mut f, h).eating = true;
    let calf = introduce(&mut f, &w, ls, FULL);
    let max = f.config().founder(ls).core.body_max;
    animal_mut(&mut f, calf).body = 0.2 * max;
    place(&mut f, calf, 6.0, LANE_Z, EAST);
    drive(&mut f, calf, 0.0, false);
    let stranger = hound(&mut f, &w, 0.5, EAST);
    let period = cubarium_voxel::ticks_at_least_one(f.config().manifest(VH).controller_period_s);
    let mut committed = false;
    for _ in 0..8 {
        sees(&mut f, h, &[(calf, class::PREY)], true);
        decide(&mut f, &w, &flora, h);
        let m = f.side().hounds[&h];
        if m.committed && m.target == Some(calf) {
            committed = true;
            break;
        }
        f.tick += period;
    }
    assert!(committed, "fixture: the hound commits to the calf: {:?}", f.side().hounds.get(&h));
    f.tick += period;
    let mut free = f.clone();
    for own in [true, false] {
        let mut g = f.clone();
        let mut twin = f.clone();
        sees(&mut g, h, &[(calf, class::PREY), (stranger, class::KIN)], own);
        sees(&mut twin, h, &[(calf, class::PREY)], own);
        let (act, act_twin) = (decide(&mut g, &w, &flora, h), decide(&mut twin, &w, &flora, h));
        assert_eq!(meet(&g, h), Meeting::default(), "own ground {own}: the stranger starts no meeting");
        assert_eq!(g.ledger.meetings, 0, "own ground {own}: no meeting counted");
        assert_eq!(
            format!("{act:?} {:?}", g.side().hounds.get(&h)),
            format!("{act_twin:?} {:?}", twin.side().hounds.get(&h)),
            "own ground {own}: the hunt goes on as if the stranger were not there"
        );
    }
    free.side_mut(|s| {
        let m = s.hounds.get_mut(&h).expect("its memory");
        m.committed = false;
        m.target = None;
    });
    sees(&mut free, h, &[(calf, class::PREY), (stranger, class::KIN)], false);
    decide(&mut free, &w, &flora, h);
    assert_eq!(meet(&free, h).rival, Some(stranger), "control: with no hunt in hand the stranger starts a meeting");
}

// ------------------------------------------------------------------ 5. who is never struck

/// Two hounds 2 m apart with nothing but themselves (resolve 1 each against 1 × 0.5), in
/// touch: they reach a fight.
fn standoff(seed: u64, edit: impl FnOnce(&mut Tactics, &mut crate::Pack, &mut crate::Social)) -> (World, Fauna, u64, u64) {
    let w = clock_off(seed);
    let mut f = fauna(config(edit));
    let a = hound(&mut f, &w, 5.125, EAST);
    let b = hound(&mut f, &w, 7.125, WEST);
    (w, f, a, b)
}

/// **Requirement 5: a dependent young standing between two fighting adults is never struck**,
/// and is no one's meeting: a young of neither (its mother not among them) stands still between
/// the two of [`standoff`]. It takes no wound and no one names it in a meeting, while the grown
/// strike each other.
#[test]
fn a_dependent_young_between_two_fighting_adults_is_never_struck() {
    let (w, mut f, a, b) = standoff(360, |_, _, _| {});
    let young = pup(&mut f, &w, 6.125, None);
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..1200 {
        f.step_with(&w, &mut flora, 1);
        assert!(alive(&f, young) && wound(&f, young) == 0.0, "tick {}: the young is never struck", f.tick());
        for id in [a, b] {
            assert_ne!(meet(&f, id).rival, Some(young), "tick {}: {id} never meets the young", f.tick());
        }
    }
    assert!(strikes(&f) > 0, "the grown fought (not a vacuous case)");
    assert_eq!(f.harm_tally().young_wounds[VH.index()][VH.index()], 0, "no young wound booked");
}

/// A resident at its den (den 1 + itself 1 = 2) with hound `other` standing still 1.5 m east
/// of it in touch, facing `heading`; `other` has broken off (its meeting a yield to the
/// resident) when `yielded`. Stepped 15 s; whether `other` was struck (wounded or a strike booked).
fn turned_away_case(seed: u64, heading: f64, yielded: bool) -> bool {
    let w = clock_off(seed);
    let mut f = fauna(config(|t, _, _| {
        t.resolve_den = 1.0;
    }));
    let res = hound(&mut f, &w, 5.125, EAST);
    set_den(&mut f, res, Some(site_at(5.125)));
    let other = hound(&mut f, &w, 6.625, heading);
    drive(&mut f, other, 0.0, false);
    if yielded {
        f.side_mut(|s| {
            s.hounds.entry(other).or_default().meet = Meeting { rival: Some(res), phase: MeetPhase::Yield, ..Meeting::default() };
        });
    }
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..300 {
        f.step_with(&w, &mut flora, 1);
    }
    wound(&f, other) > 0.0 || strikes(&f) > 0
}

/// **Requirement 5 (BONDS-RESOLVE: the winner "strikes a hound it catches"): a hound in touch
/// past the display is struck, broken off and turned away or facing.** The resident holds and,
/// past its display, stands in touch with a hound that broke off and stands turned away
/// (heading straight away from it): it is struck; so is the same hound facing the resident.
#[test]
fn a_hound_in_touch_past_the_display_is_struck_turned_away_or_not() {
    assert!(turned_away_case(361, EAST, true), "the yielded hound turned away, caught in touch, is struck");
    assert!(turned_away_case(362, WEST, false), "one that faces the resident in touch is struck");
}

// ------------------------------------------------------------------ 6, 7. a fight to the death

/// Hound `id` sated: its stomach full of carrion, its reserve full, its hunger latch off.
fn sate(f: &mut Fauna, id: u64) {
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let k = f.config.founder(VH).gut.capacity(a.body);
    let mut m = animal_mut(f, id);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()].organic = k;
    m.reserve = cap;
    m.eating = false;
}

/// [`standoff`] fought to a death: the wound does not lower resolve here (`resolve_wound_half`
/// a million: halving per million of wound), so neither yields; B starts wounded 0.9. Steps
/// until one dies (at most 2 minutes). Both start sated ([`sate`]). Returns the world, flora,
/// fauna, the survivor and the dead, and whether a strike was started by a hound whose hunger
/// latch (`eating`) was off.
fn fight_to_death(seed: u64) -> (World, Flora, Fauna, u64, u64, bool) {
    fight_to_death_with(seed, |_| {})
}

/// [`fight_to_death`] with the case's own edit of the tactics on top.
fn fight_to_death_with(seed: u64, edit: impl FnOnce(&mut Tactics)) -> (World, Flora, Fauna, u64, u64, bool) {
    let (w, mut f, a, b) = standoff(seed, |t, _, _| {
        t.resolve_wound_half = 1.0e6;
        edit(t);
    });
    animal_mut(&mut f, b).wound = 0.9;
    sate(&mut f, a);
    sate(&mut f, b);
    let mut flora = Flora::new(FloraConfig::default());
    let mut sated_strike = false;
    for _ in 0..2400 {
        f.step_with(&w, &mut flora, 1);
        for id in [a, b] {
            if striking(&f, id) && !animal(&f, id).eating {
                sated_strike = true;
            }
        }
        if !alive(&f, a) || !alive(&f, b) {
            let (s, d) = if alive(&f, a) { (a, b) } else { (b, a) };
            return (w, flora, f, s, d, sated_strike);
        }
    }
    panic!("fixture: the fight reaches a death in 2 minutes (wounds {} and {})", wound(&f, a), wound(&f, b));
}

/// **Requirement 6: a contest strike goes through the ordinary strike and wound path, and needs
/// no hunger.** Two sated hounds (full stomach and reserve, the hunger latch off) fight to a death: the
/// strikes are booked as Veilhound strikes and hits, the wound in the harm tally as a hound's on
/// a hound, and the dead lies as a body killed by a Veilhound with a carcass record, as a prey
/// struck to death does.
#[test]
fn a_contest_strike_takes_the_ordinary_strike_path_and_needs_no_hunger() {
    let (_, _, f, _, dead, sated) = fight_to_death(370);
    assert!(sated, "a strike was started by a hound with its hunger latch off");
    assert!(strikes(&f) > 0 && f.ledger.hits_by_founder[VH.index()] > 0, "strikes and hits booked");
    assert!(f.harm_tally().wounds[VH.index()][VH.index()] > 0, "a hound's wound on a hound in the harm tally");
    let r = f.view().remains.iter().find(|r| r.id == dead).cloned().expect("the dead hound lies as remains");
    assert_eq!(r.cause, Departure::Killed { by: VH }, "killed by a Veilhound, as a struck prey is");
}

/// **Requirement 7: a hound killed in a contest is left.** After [`fight_to_death`] the survivor
/// is made hungry (no reserve) and the world runs on 60 s: no Veilhound eats from the dead
/// hound (no carrion taken by the lineage, none from a hound's body), it is not moved (dragged
/// or cached), and no hound holds it as a feast or target.
#[test]
fn a_hound_killed_in_a_contest_is_left() {
    let (w, mut flora, mut f, survivor, dead, _) = fight_to_death(371);
    let at = f.view().remains.iter().find(|r| r.id == dead).map(|r| (r.pose.x, r.pose.z)).expect("remains");
    let eaten0 = f.ledger.eaten_carrion_by_founder[VH.index()];
    let of_hound0 = f.ledger.eaten_carrion_by_founder_prey[VH.index()][VH.index()];
    animal_mut(&mut f, survivor).reserve = 0.0;
    animal_mut(&mut f, survivor).eating = true;
    let mut hungry = false;
    for _ in 0..1200 {
        f.step_with(&w, &mut flora, 1);
        hungry |= f.view().animal(survivor).is_some_and(|a| a.eating);
        if let Some(r) = f.view().remains.iter().find(|r| r.id == dead) {
            assert!(dist(at, (r.pose.x, r.pose.z)) < 1e-9, "tick {}: the dead hound is not moved", f.tick());
        }
        for (id, h) in f.side().hounds.iter() {
            assert!(h.feast != Some(dead) && h.target != Some(dead), "tick {}: hound {id} holds the dead hound as a meal", f.tick());
        }
    }
    assert!(hungry, "fixture: the survivor is hungry");
    assert_eq!(f.ledger.eaten_carrion_by_founder_prey[VH.index()][VH.index()], of_hound0, "no Veilhound eats a hound's body");
    assert_eq!(f.ledger.eaten_carrion_by_founder[VH.index()], eaten0, "no Veilhound eats carrion at all (the dead hound is the only carcass)");
}

/// **DEAD-RIVAL: a hound whose rival died in its fight sees it dead and its meeting ends within a
/// decision.** After [`fight_to_death`] the dead hound lies where it fell, in touch of the
/// survivor (inside `meet_m`), and is no meal to it (hounds leave their own dead). Seeing the body
/// is not losing track of a rival that slipped away: the meeting ends within one controller period
/// of the Veilhound and two ticks, well inside `rival_keep_s` (set here to 10 s so that a hold
/// could not pass for an end), and no tie to the dead is written (the kill forgot it).
#[test]
fn a_hound_whose_rival_died_in_their_fight_ends_its_meeting_within_a_decision() {
    let (w, mut flora, mut f, survivor, dead, _) = fight_to_death_with(372, |t| t.rival_keep_s = 10.0);
    let at = f.view().remains.iter().find(|r| r.id == dead).map(|r| (r.pose.x, r.pose.z)).expect("the dead hound lies as remains");
    assert!(dist(at, pos(&f, survivor)) <= 3.0, "fixture: the body lies inside meet_m of the survivor");
    let bound = (f.config.manifest(VH).controller_period_s / DT).ceil() as usize + 2;
    let mut ended = None;
    for n in 0..=bound {
        if meet(&f, survivor).rival.is_none() {
            ended = Some(n);
            break;
        }
        f.step_with(&w, &mut flora, 1);
    }
    assert!(ended.is_some(), "the survivor's meeting ends within {bound} ticks of its rival's death (still {:?})", meet(&f, survivor));
    assert_eq!(kind_of(&f, survivor, dead), None, "no tie to the dead hound");
}

// ------------------------------------------------------------------ 8, 9. who never contests

/// **Requirement 8 (BONDS-RESOLVE, Wrysk 2026-12-05: "no stake needed, follow the wolves"):
/// two hounds away from any den or young still escalate.** Two loners (no den, no young, on
/// unmarked ground; the den and young knobs on, worth 1 each, to show they are not what moves
/// them), 1.5 m apart (in touch, inside `meet_m`), each weighing itself 1 against the other's
/// 1 × 0.5, stepped 20 s — ten times the display: each displays first, then they fight (a fight
/// counted, strikes started, a hound wounded).
#[test]
fn hounds_away_from_any_den_or_young_still_escalate() {
    let w = clock_off(380);
    let mut f = fauna(config(|t, _, _| {
        t.resolve_den = 1.0;
        t.resolve_young = 1.0;
    }));
    let a = hound(&mut f, &w, 5.125, EAST);
    let b = hound(&mut f, &w, 6.625, WEST);
    let mut flora = Flora::new(FloraConfig::default());
    let mut displayed = [false; 2];
    for _ in 0..400 {
        f.step_with(&w, &mut flora, 1);
        for (j, id) in [a, b].into_iter().enumerate() {
            let p = meet(&f, id).phase;
            displayed[j] |= p == MeetPhase::Display;
            if matches!(p, MeetPhase::Chase | MeetPhase::Fight) {
                assert!(displayed[j], "tick {}: {id} at {p:?} before it displayed", f.tick());
            }
        }
    }
    assert!(f.ledger.meetings > 0 && displayed == [true; 2], "the two met and each displayed");
    assert!(f.ledger.meeting_fights > 0 && strikes(&f) > 0, "they escalate to a fight ({} fights, {} strikes)", f.ledger.meeting_fights, strikes(&f));
    assert!(wound(&f, a) > 0.0 || wound(&f, b) > 0.0, "a hound is wounded");
}

/// **Requirement 9: packmates never start a meeting with each other, whatever their resolve.**
/// Two hounds tied as packmates (full strength both ways), 1.5 m apart: once one at its den
/// (resolve 2) and the other wounded 0.8 (resolve 1 × 0.5^1.6 ≈ 0.33, under any weighing),
/// once both at their den (the standoff that makes strangers fight). Stepped 20 s: neither
/// ever names the other in a meeting, none is counted, nobody strikes.
#[test]
fn packmates_never_start_a_meeting_with_each_other() {
    for (k, weak) in [true, false].into_iter().enumerate() {
        let w = clock_off(390 + k as u64);
        let mut f = fauna(config(|t, _, _| {
            t.resolve_den = 1.0;
        }));
        let a = hound(&mut f, &w, 5.125, EAST);
        let c = hound(&mut f, &w, 6.625, WEST);
        tie(&mut f, a, c, BondKind::Companion);
        set_den(&mut f, a, Some(site_at(5.125)));
        if weak {
            animal_mut(&mut f, c).wound = 0.8;
        } else {
            set_den(&mut f, c, Some(site_at(6.625)));
        }
        let mut flora = Flora::new(FloraConfig::default());
        for _ in 0..400 {
            f.step_with(&w, &mut flora, 1);
            assert_ne!(meet(&f, a).rival, Some(c), "weak {weak}, tick {}: a meets its packmate", f.tick());
            assert_ne!(meet(&f, c).rival, Some(a), "weak {weak}, tick {}: c meets its packmate", f.tick());
        }
        assert_eq!((f.ledger.meetings, strikes(&f)), (0, 0), "weak {weak}: no meeting, no strike");
    }
}

// ------------------------------------------------------------------ 10. ties in a contest

/// **Requirement 10: ties do not grow between two hounds during their contest.** The
/// [`standoff`] with ties quick to grow (`familiar_after` 4 s: near and calm, a tie would pass
/// the 0.5 packmate level within the 2 s display and the fight's first seconds). From the first
/// tick either names the other in a meeting until both have left it (or 20 s), each one's tie
/// to the other never rises above what it was at the start or the contest's own write
/// (`familiar_level`, the rival record), whichever is higher; neither ever reads the other as
/// a packmate.
#[test]
fn ties_do_not_grow_between_two_hounds_in_their_contest() {
    let (w, mut f, a, b) = standoff(400, |_, _, s| s.familiar_after_days = 4.0 / 720.0);
    let familiar = f.config().founder(VH).social.unwrap().familiar_level;
    let mut flora = Flora::new(FloraConfig::default());
    let mut start: Option<[f64; 2]> = None;
    let mut contested = 0;
    for _ in 0..400 {
        f.step_with(&w, &mut flora, 1);
        let ma = meet(&f, a);
        let mb = meet(&f, b);
        let in_contest = (ma.rival == Some(b) && ma.phase != MeetPhase::None) || (mb.rival == Some(a) && mb.phase != MeetPhase::None);
        let now = [strength(&f, a, b), strength(&f, b, a)];
        if !in_contest {
            if start.is_some() {
                break;
            }
            continue;
        }
        contested += 1;
        let s0 = *start.get_or_insert(now);
        for (j, (me, other, m)) in [(a, b, ma), (b, a, mb)].into_iter().enumerate() {
            let cap = s0[j].max(familiar) + 1e-6;
            assert!(now[j] <= cap, "tick {}: {me}'s tie to {other} grew to {} in the contest (at most {cap}; it at {:?})", f.tick(), now[j], m.phase);
        }
    }
    assert!(contested as f64 * DT >= 2.0, "fixture: a contest of at least the display ({contested} ticks)");
}

/// **Requirement 10: rival ties are written on both sides, each on its own table.** The
/// [`standoff`] tilted towards A: its den where it stands, worth 3 within 6 m (radius 3 m: on
/// the 12 m ring, wherever the fight or a chase goes): A reads 3 + 1 = 4 against B's 1, so
/// any one wound that does not kill leaves A holding while B yields once its wound passes 0.5
/// (1 × 0.5^(w/0.5) < 0.5). They fight until one yields and both have left the
/// meeting. Each hound that yielded holds the other as a rival it lost to; one
/// that never yielded holds the other as a rival it beat. (The rules let a badly wounded
/// winner yield too; the fixture asks that one did not, so the check is not vacuous.)
#[test]
fn a_fight_ends_with_rival_ties_on_both_sides() {
    let (w, mut f, a, b) = standoff(401, |t, p, _| {
        t.resolve_den = 3.0;
        p.den_radius_m = 3.0;
    });
    set_den(&mut f, a, Some(site_at(5.125)));
    let mut ever = [false; 2];
    let mut flora = Flora::new(FloraConfig::default());
    let mut loser = None;
    for _ in 0..2400 {
        f.step_with(&w, &mut flora, 1);
        for (j, id) in [a, b].into_iter().enumerate() {
            ever[j] |= meet(&f, id).phase == MeetPhase::Yield;
        }
        if loser.is_none() {
            loser = [a, b].into_iter().find(|&id| meet(&f, id).phase == MeetPhase::Yield);
        }
        if loser.is_some() && meet(&f, a).phase == MeetPhase::None && meet(&f, b).phase == MeetPhase::None {
            break;
        }
    }
    let loser = loser.expect("one yields");
    let winner = if loser == a { b } else { a };
    assert!(alive(&f, loser) && alive(&f, winner), "fixture: both live");
    assert!(!ever[usize::from(winner == b)], "fixture: the other never yielded (yields: A {}, B {})", ever[0], ever[1]);
    assert_eq!(kind_of(&f, loser, winner), Some(BondKind::Rival { won: false }), "the loser holds a rival it lost to");
    assert_eq!(
        kind_of(&f, winner, loser),
        Some(BondKind::Rival { won: true }),
        "the winner holds a rival it beat (meetings: winner {:?}, loser {:?})",
        meet(&f, winner),
        meet(&f, loser)
    );
}

// ------------------------------------------------------------------ 11. threads

/// **Requirement 11: the same world at 1 and 4 threads stays identical through a meeting that
/// reaches a fight.** The [`standoff`] with company: a packmate beside A and a dependent young
/// of B behind it, built alike for each run and stepped 30 s; the saves match, and each run
/// reached a fight.
#[test]
fn a_meeting_with_company_is_the_same_world_at_one_and_four_threads() {
    let run = |threads: usize| -> (Vec<u8>, u64) {
        let (w, mut f, a, b) = standoff(410, |_, _, _| {});
        let mate = hound(&mut f, &w, 4.125, EAST);
        tie(&mut f, a, mate, BondKind::Companion);
        let young = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
        make_dependent(&mut f, young, b);
        own_heuristic(&mut f, young);
        place(&mut f, young, 8.125, LANE_Z, WEST);
        f.set_pool_threads(threads);
        let mut flora = Flora::new(FloraConfig::default());
        for _ in 0..600 {
            f.step_with(&w, &mut flora, threads);
        }
        (f.save(), f.ledger.meeting_fights)
    };
    let (one, fights_one) = run(1);
    let (four, fights_four) = run(4);
    assert!(fights_one > 0 && fights_four > 0, "fixture: each run reached a fight ({fights_one}, {fights_four})");
    assert!(one == four, "one thread and four give the same world");
}


