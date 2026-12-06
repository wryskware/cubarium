//! **BONDS stage 1, P4's own tests** (`/build/scratch/BONDS/plan-stage1.md` §2 "Meeting
//! ladder", §4 P4; the owner's decisions of the bonded-groups review, and BONDS-RESOLVE's of
//! 2026-12-05: numbers and old hounds decide, own ground does not, no stake is needed): a
//! stranger on its own marked ground meets display before any strike and yields to a resident
//! at its den; the side with less resolve yields without a fight; equal resolve reaches a fight
//! whose wound comes through the normal strike path, and the more wounded then yields; a
//! dependant is never struck; one thread and four give the same world through a meeting.
//!
//! Expectations come from the ladder's rules worked by hand on the knobs set here (never from a
//! run's output): resolve is `resolve_den` near its den + `resolve_young` with its own
//! dependant sensed + `resolve_ally` for itself and per packmate sensed (no hound here is old:
//! `resolve_old` 0), and a side yields under `yield_ratio` × (`resolve_ally` per grown
//! opponent sensed, × its length over its own). Every body's temperament is neutral, so no
//! dial moves a case off its sum. A child of `step`, sharing its predation fixture.

use super::predation_fixture::{animal, animal_mut, clock_off, introduce, place, EAST, SURFACE_Y, VOXEL_M, WEST};
use crate::bonds::BondKind;
use crate::pack::tactics::{MeetPhase, Meeting};
use crate::test_social::{make_dependent, set_den, tie};
use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const FULL: StartingStores = StartingStores::FULL;
/// The plain is 12 m round in x and 3 m deep in z.
const RING_M: f64 = 12.0;

/// The Veilhound awake always, its meeting knobs set here: a meeting from 3 m (under half the
/// 12 m ring, so a hound can walk out of one), three seconds of display (a hound that yields
/// at once has got up, turned and walked off well within it), a yield under 0.8 of the
/// other side, a chase of at most 4 m (straight-line distances on the ring never pass 6 m), own
/// young 1, den and each grown hound (itself, a packmate, an opponent) 0.5, age counting for
/// nothing, resolve halved at a wound of 0.5, a rival met before ±0.5.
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

fn fauna() -> Fauna {
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    f
}

/// Body `id` on its own heuristic (the tactic and its ladder), its temperament neutral.
fn own_heuristic(f: &mut Fauna, id: u64) {
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    animal_mut(f, id).temperament = crate::Temperament::NEUTRAL;
}

/// A grown hound with no den and no bonds, on its heuristic, at `(x, z)` facing `heading`.
fn hound(f: &mut Fauna, w: &World, x: f64, z: f64, heading: f64) -> u64 {
    let id = introduce(f, w, VH, FULL);
    own_heuristic(f, id);
    place(f, id, x, z, heading);
    id
}

/// `marker`'s fresh marks on every mark cell whose centre column lies in `[x0, x1)` metres,
/// both rows of the plain.
fn mark_span(f: &mut Fauna, w: &World, marker: u64, x0: f64, x1: f64) {
    let cell = f.config().founder(VH).social.expect("social").mark_cell_m;
    let mut x = x0 + 0.5 * cell;
    while x < x1 {
        for z in [0.5 * cell, 1.5 * cell] {
            let s = Site { x: (x / VOXEL_M) as u32, y: SURFACE_Y, z: ((z.min(2.9)) / VOXEL_M) as u32 };
            crate::test_social::mark(f, &w.view(), s, marker);
        }
        x += cell;
    }
}

fn meet(f: &Fauna, id: u64) -> Meeting {
    f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
}

fn rival_kind(f: &Fauna, holder: u64, peer: u64) -> Option<BondKind> {
    f.bonds_of(holder).iter().find(|b| b.peer == peer).map(|b| b.kind)
}

fn strikes(f: &Fauna) -> u64 {
    f.ledger.strikes_by_founder[VH.index()]
}

fn wound(f: &Fauna, id: u64) -> f64 {
    f.view().animal(id).map_or(f64::INFINITY, |a| a.wound)
}

// ------------------------------------------------------------------ display first

/// **A stranger meets display before any strike, and yields to a resident at its den, on the
/// stranger's own ground**: yields here come under 1.5 × the other side. A resident at its den
/// (resolve 0.5 + itself 0.5 = 1, not under 1.5 × 0.5) and a lone stranger 2 m off on ground
/// all of its own marks (itself 0.5, under 1.5 × 0.5: where it stands counts for nothing). The
/// resident displays; the stranger yields at once and writes the resident a rival it lost to;
/// the resident never fights from its display (BONDS-CHASE: it chases the stranger the moment
/// it breaks off, and a strike can only be a catch in that chase, after the display began) and
/// takes no wound; once the stranger has walked out of the meeting the resident holds it as a
/// rival it beat.
#[test]
fn a_stranger_yields_to_a_resident_at_its_den_on_its_own_ground_after_display_without_a_strike() {
    let w = clock_off(81);
    let mut c = config();
    c.founders[VH.index()].pack.as_mut().expect("pack").tactics.yield_ratio = 1.5;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let den = Site { x: 8, y: SURFACE_Y, z: 6 };
    let res = f.found_group(&w, den, VH, FULL, EAST, 1)[0];
    own_heuristic(&mut f, res);
    place(&mut f, res, 2.125, 1.625, EAST);
    let stranger = hound(&mut f, &w, 4.125, 1.625, WEST);
    mark_span(&mut f, &w, stranger, 0.0, RING_M);
    let mut flora = Flora::new(FloraConfig::default());
    let (mut displayed, mut yielded, mut struck) = (None, None, None);
    for k in 0..400 {
        f.step_with(&w, &mut flora, 1);
        if displayed.is_none() && meet(&f, res).phase == MeetPhase::Display && meet(&f, res).rival == Some(stranger) {
            displayed = Some(k);
        }
        if yielded.is_none() && meet(&f, stranger).phase == MeetPhase::Yield {
            yielded = Some(k);
        }
        if struck.is_none() && strikes(&f) > 0 {
            struck = Some(k);
        }
        assert_ne!(meet(&f, res).phase, MeetPhase::Yield, "tick {k}: the resident never yields");
        let m = meet(&f, res);
        assert!(m.phase != MeetPhase::Fight || (m.chased && yielded.is_some()), "tick {k}: the resident fights other than as a catch in its chase");
    }
    let displayed = displayed.expect("the resident displays at the stranger");
    assert!(yielded.is_some(), "the stranger yields");
    assert!(struck.is_none_or(|s| s > displayed), "display before any strike");
    assert_eq!(wound(&f, res), 0.0, "the resident is not wounded: the weaker side yields without a fight");
    assert_eq!(rival_kind(&f, stranger, res), Some(BondKind::Rival { won: false }), "the stranger remembers a rival it lost to");
    assert_eq!(rival_kind(&f, res, stranger), Some(BondKind::Rival { won: true }), "the resident remembers a rival it beat");
}

// ------------------------------------------------------------------ the weaker yields

/// **The side with less resolve yields without a fight, and the den counts**: the den worth 1
/// here. A lone resident with no den on ground all its own (itself 0.5: its ground counts for
/// nothing) meets three bonded strangers (0.5 × 3 = 1.5 against it: its 0.5 is under 0.8 × 1.5
/// = 1.2): it yields and writes a rival it lost to. Within the display no stranger chases or
/// fights before the resident has yielded, and a stranger fights only as a catch in its chase
/// (BONDS-CHASE: the chase begins the moment the resident breaks off). The same resident with
/// its den where it stands (1 + 0.5 = 1.5, not under 1.2) holds its display instead: nobody
/// chases, fights or strikes.
#[test]
fn the_side_with_less_resolve_yields_without_a_fight() {
    for with_den in [false, true] {
        let w = clock_off(82);
        let mut c = config();
        c.founders[VH.index()].pack.as_mut().expect("pack").tactics.resolve_den = 1.0;
        let mut f = Fauna::new(c);
        f.set_births_enabled(false);
        let res = hound(&mut f, &w, 2.125, 1.625, EAST);
        if with_den {
            set_den(&mut f, res, Some(Site { x: 8, y: SURFACE_Y, z: 6 }));
        }
        let gang: Vec<u64> = [(4.125, 1.625), (4.375, 1.125), (4.375, 2.125)].iter().map(|&(x, z)| hound(&mut f, &w, x, z, WEST)).collect();
        for (k, &x) in gang.iter().enumerate() {
            for &y in &gang[k + 1..] {
                tie(&mut f, x, y, BondKind::Companion);
            }
        }
        mark_span(&mut f, &w, res, 0.0, RING_M);
        let mut flora = Flora::new(FloraConfig::default());
        let mut yielded = false;
        let mut displayed = false;
        // The one it yields to, read while it yields: a hound that yields walks out of `meet_m`
        // within the display and its meeting ends (BONDS-GORGE: well-stocked strangers no
        // longer patrol after it and hold it in range), so the end of the window need not
        // still hold it.
        let mut yielded_to = None;
        // The display's length: the step at which the stronger may first chase.
        let display_ticks = (f.config().founder(VH).pack.unwrap().tactics.display_s / crate::DT) as usize;
        for k in 0..display_ticks {
            f.step_with(&w, &mut flora, 1);
            let m = meet(&f, res);
            yielded |= m.phase == MeetPhase::Yield;
            if m.phase == MeetPhase::Yield {
                yielded_to = yielded_to.or(m.rival);
            }
            displayed |= m.phase == MeetPhase::Display;
            for &g in &gang {
                let mg = meet(&f, g);
                if matches!(mg.phase, MeetPhase::Chase | MeetPhase::Fight) {
                    assert!(yielded && mg.chased, "with den {with_den}, tick {k}: a stranger chases or fights within the display before the resident broke off ({:?})", mg.phase);
                }
            }
        }
        if with_den {
            assert_eq!(strikes(&f), 0, "with den {with_den}: no strike");
        }
        if with_den {
            assert!(!yielded && displayed, "with its den the resident stands its display (yielded {yielded}, displayed {displayed})");
        } else {
            assert!(yielded, "without its den the resident yields");
            let rival = yielded_to.expect("it yields to one");
            assert!(gang.contains(&rival), "its rival is one of the strangers");
            assert_eq!(rival_kind(&f, res, rival), Some(BondKind::Rival { won: false }), "it remembers a rival it lost to");
        }
    }
}

// ------------------------------------------------------------------ the fight

/// Two lone hounds 2 m apart (in touch: within `close_in_m`), no den, no young, no ground of
/// their own (resolve itself 0.5 each against 0.5 × 0.8): the world and the two ids.
fn standoff(seed: u64) -> (World, Fauna, u64, u64) {
    let w = clock_off(seed);
    let mut f = fauna();
    let a = hound(&mut f, &w, 5.125, 1.625, EAST);
    let b = hound(&mut f, &w, 7.125, 1.625, WEST);
    (w, f, a, b)
}

/// **Equal resolve reaches a fight, its wound comes through the normal strike path, and the
/// more wounded yields**: in [`standoff`] neither yields; both display first; then they strike,
/// a hit lands as a hound's wound (booked by the normal wound path's harm tally, hound on
/// hound), and the first to yield after it is wounded and no less wounded than the other (its
/// resolve halved per 0.5 of wound: one hit of 0.7 takes 0.5 under 0.4).
#[test]
fn equal_resolve_reaches_a_fight_and_the_wound_comes_through_the_strike_path() {
    let (w, mut f, a, b) = standoff(83);
    let mut flora = Flora::new(FloraConfig::default());
    let mut displayed = [false; 2];
    let mut first_strike = None;
    let mut first_yield = None;
    for k in 0..1200 {
        f.step_with(&w, &mut flora, 1);
        for (j, &id) in [a, b].iter().enumerate() {
            displayed[j] |= meet(&f, id).phase == MeetPhase::Display;
        }
        if first_strike.is_none() && strikes(&f) > 0 {
            assert!(displayed[0] && displayed[1], "tick {k}: both displayed before the first strike");
            first_strike = Some(k);
        }
        if first_yield.is_none() {
            first_yield = [a, b].into_iter().find(|&id| meet(&f, id).phase == MeetPhase::Yield);
            if first_yield.is_some() {
                break;
            }
        }
    }
    assert!(first_strike.is_some(), "equal resolve reaches a fight");
    let tally = f.harm_tally();
    assert!(tally.wounds[VH.index()][VH.index()] > 0, "a hound's strike wounded a hound through the wound path");
    assert!(f.ledger.hits_by_founder[VH.index()] > 0, "the hit was booked where it landed");
    let loser = first_yield.expect("a rising wound makes one yield");
    let winner = if loser == a { b } else { a };
    assert!(wound(&f, loser) > 0.0 && wound(&f, loser) >= wound(&f, winner), "the more wounded yields ({} against {})", wound(&f, loser), wound(&f, winner));
    // BONDS-RIVAL-MEAT3: both yielding in that one tick is a draw, and a draw leaves neither a
    // rival it lost to or beat (the parent's rule on Wrysk's standing go, 2026-12-06).
    if meet(&f, winner).phase == MeetPhase::Yield {
        for (h, p) in [(loser, winner), (winner, loser)] {
            assert!(!matches!(rival_kind(&f, h, p), Some(BondKind::Rival { .. })), "a draw: {h} holds {p} as no rival ({:?})", rival_kind(&f, h, p));
        }
    } else {
        assert_eq!(rival_kind(&f, loser, winner), Some(BondKind::Rival { won: false }), "the loser remembers a rival it lost to");
    }
}

// ------------------------------------------------------------------ dependants

/// **A dependant is never struck**: whatever a meeting holds, the fight's strike rule never
/// names a dependent young ([`crate::pack::tactics::contest_rival`]); and in a fight between a
/// resident (its own dependant beside it) and a hound of the next ground, the young takes no
/// wound while the grown strike.
#[test]
fn a_dependant_is_never_struck() {
    let (w, mut f, res, other) = standoff(84);
    set_den(&mut f, res, Some(Site { x: 20, y: SURFACE_Y, z: 6 }));
    let pup = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
    make_dependent(&mut f, pup, res);
    own_heuristic(&mut f, pup);
    assert!(crate::social::dependent(f.config(), &animal(&f, pup)), "fixture: a dependant");
    place(&mut f, pup, 6.125, 1.375, EAST);
    // The guard: a fight held on the young names nobody; on a grown hound, that hound.
    let idx = |f: &Fauna, id: u64| f.animals().iter().position(|a| a.id == id).expect("a body");
    let mut held = f.clone();
    held.side_mut(|s| {
        s.hounds.entry(other).or_default().meet = Meeting { rival: Some(pup), phase: MeetPhase::Fight, ..Meeting::default() };
        s.hounds.entry(res).or_default().meet = Meeting { rival: Some(other), phase: MeetPhase::Fight, ..Meeting::default() };
    });
    assert_eq!(crate::pack::tactics::contest_rival(&held, idx(&held, other)), None, "a fight on a dependant names nobody");
    assert_eq!(crate::pack::tactics::contest_rival(&held, idx(&held, res)), Some(other), "a fight on a grown hound names it");
    // The fight, the young between them.
    let mut flora = Flora::new(FloraConfig::default());
    for k in 0..1200 {
        f.step_with(&w, &mut flora, 1);
        assert_eq!(wound(&f, pup), 0.0, "tick {k}: the dependant is never struck");
    }
    assert!(strikes(&f) > 0, "the grown fought (not a vacuous case)");
}

// ------------------------------------------------------------------ threads

/// **One thread and four give the same world through a meeting**: [`standoff`] built alike
/// (a clone would drop the heuristics) and stepped through its display and fight; the saves
/// match.
#[test]
fn a_meeting_gives_the_same_world_at_one_thread_and_at_four() {
    let run = |threads: usize| -> (Vec<u8>, u64, u64) {
        let (w, mut f, _, _) = standoff(85);
        f.set_pool_threads(threads);
        let mut flora = Flora::new(FloraConfig::default());
        for _ in 0..300 {
            f.step_with(&w, &mut flora, threads);
        }
        (f.save(), f.ledger.meetings, f.ledger.meeting_fights)
    };
    let (one, meetings, fights) = run(1);
    let (four, _, _) = run(4);
    assert!(meetings > 0 && fights > 0, "fixture: a meeting reached a fight ({meetings} meetings, {fights} fights)");
    assert!(one == four, "one thread and four give the same world");
}

// ------------------------------------------------------------------ the dead are not met

/// **A packmate that has died is never met as a stranger** (BONDS-SPLIT; the stage check of
/// 2026-12-04: in both one-group wide worlds the ledger counted exactly one meeting, and a
/// founder held the grown young that had died of age beside it as "a rival it beat"). A
/// founded pair, awake at their den 1 m apart, each sensing the other. One dies of age, and
/// its slot is forgotten at the death (decision 3), so through the survivor's own slots its
/// id now reads as a stranger's. The survivor's record still holds its last track of the dead
/// one, as a deep sleeper's does (it does not sense until it wakes). The tactic, sampled with
/// that record, starts no meeting: the dead are no one to contest. Its live mate's track in
/// the same record would be a packmate's and start none either, so the case asks only about
/// the dead.
#[test]
fn a_dead_packmate_is_never_met_as_a_stranger() {
    let w = clock_off(87);
    let flora = Flora::new(FloraConfig::default());
    let mut f = fauna();
    let den = Site { x: 8, y: SURFACE_Y, z: 6 };
    let pair = f.found_group(&w, den, VH, FULL, EAST, 2);
    let (live, dies) = (pair[0], pair[1]);
    for &id in &pair {
        own_heuristic(&mut f, id);
    }
    place(&mut f, live, 2.125, 1.625, EAST);
    place(&mut f, dies, 3.125, 1.625, WEST);
    let mut fl = Flora::new(FloraConfig::default());
    for _ in 0..40 {
        f.step_with(&w, &mut fl, 1);
    }
    let last = *f.percept(live).expect("the survivor senses");
    assert!(last.tracks().iter().any(|t| t.id == dies), "fixture: the survivor senses its mate before the death");
    {
        let mut a = animal_mut(&mut f, dies);
        a.lifespan_ticks = a.age_ticks + 1;
    }
    f.step_with(&w, &mut fl, 1);
    assert!(f.view().animal(dies).is_none(), "fixture: the mate died of age");
    assert!(f.bonds_of(live).iter().all(|b| b.peer != dies), "fixture: the dead mate's slot is forgotten");
    // Its record as it stood before the death, read now (a sleeper's last sensing).
    let now = f.tick();
    let mut p = last;
    p.tick = now;
    for t in p.tracks.iter_mut() {
        t.tick = now;
    }
    f.side_mut(|s| {
        s.percepts.insert(live, p);
    });
    let meetings = f.ledger.meetings;
    let i = f.animals().iter().position(|a| a.id == live).expect("the survivor");
    f.lane(|cx| crate::pack::tactics::tactic(cx, i, &w.view(), &flora.view(), false, 1.0, crate::controller::Actions::REST, None));
    assert_ne!(meet(&f, live).rival, Some(dies), "the survivor holds a meeting with its dead mate");
    assert_eq!(f.ledger.meetings, meetings, "no meeting begun");
}
