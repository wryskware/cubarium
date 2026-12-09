//! **BONDS-CHASE: the chase starts the moment the loser breaks off, at a knob's pace** (Wrysk
//! 2026-12-06, in `design/veilhound.md`, "Meetings between packs and the chase": offered
//! "the chase starts the moment the loser breaks
//! off, at a speed set by a knob that starts at walking pace", "1 is fine").
//!
//! Expectations are worked by hand from the meeting rules on knobs set here (never a run's
//! output, never a shipped default): a hound's resolve is `resolve_ally` (1) for itself + 1 more
//! when old (`resolve_old`; old from `old_age` (3) × `independence_age_s` (1000 s), an arrival's
//! age read as its time here + `founder_age_min` (1) × 1000 s), × 0.5^(wound / 0.5); the other
//! side weighs the same per grown opponent; a side yields under `yield_ratio` (0.8) × the other.
//! The den and young count nothing; every temperament is neutral. The Veilhound's cruise is one
//! body length a second and its sprint 2.5 (`gait::sprint_forward`): the chase runs at
//! `1 + chase_speed × 1.5` times cruise. The world is a flat plain 96 m round in x (so neither
//! a 12 m chase nor a sprint wraps back onto the chaser) and 3 m deep. A child of `step`,
//! sharing its predation fixture's placements.

use super::predation_fixture::{animal, animal_mut, introduce, place, EAST, SURFACE_Y, VOXEL_M, WEST};
use crate::pack::tactics::{MeetPhase, Meeting, Tactics};
use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World, DT};
use cubarium_voxel_flora::{Flora, FloraConfig};

const VH: Founder = Founder::Chorister;
const FULL: StartingStores = StartingStores::FULL;
const RING_M: f64 = 96.0;
const LANE_Z: f64 = 1.625;
/// Where the winner stands, and the loser 4.5 m east of it: inside a 5 m meeting, out of touch
/// (2.5 m), so nothing in touch decides the opening.
const WIN_X: f64 = 20.125;
const LOSE_X: f64 = 24.625;
/// Lived here by an old hound: 2200 + 1000 s ≥ 3 × 1000 s.
const OLD_S: f64 = 2200.0;

/// A flat soil plain 96 m round (x) and 3 m deep, the day clock off (every rhythm awake).
fn long_plain(seed: u64) -> World {
    let (width, depth) = ((RING_M / VOXEL_M) as u32, 12u32);
    let mut w = World::empty(VoxelConfig { width, height: 8, depth, voxel_m: VOXEL_M, seed, day: DayClock { mode: DayMode::Off, ..DayClock::default() }, ..VoxelConfig::default() });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// The Veilhound awake always; meetings from 5 m, touch within 2.5 m; each grown hound 1 and an
/// old one 1 more; yields under 0.8; a wound of 0.5 halves resolve; wounds slow a body by
/// `1 − wound` and do not heal; the den, young and remembered rivals count nothing. `edit`
/// changes the tactics last (each case sets `display_s`, `chase_max_m` and `chase_speed`).
fn config(edit: impl FnOnce(&mut Tactics)) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    c.predation.wound_slow = 1.0;
    c.predation.wound_heal_per_s = 0.0;
    let pk = c.founders[VH.index()].pack.as_mut().expect("the Veilhound has a pack table");
    pk.independence_age_s = 1000.0;
    pk.founder_age_min = 1.0;
    pk.founder_age_max = 1.5;
    pk.den_radius_m = 1.0;
    pk.close_in_m = 2.5;
    let t = &mut pk.tactics;
    t.meet_m = 5.0;
    t.yield_ratio = 0.8;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 1.0;
    t.old_age = 3.0;
    t.resolve_wound_half = 0.5;
    t.rival_factor = 0.0;
    edit(t);
    c
}

/// A grown arrival with no den and no bonds, on its own heuristic, its temperament neutral, at
/// `x` on the lane facing `heading`, having lived `lived_s` here, wounded `wound`, sated (a full
/// stomach and reserve, so hunger moves nobody).
fn hound(f: &mut Fauna, w: &World, x: f64, heading: f64, lived_s: f64, wound: f64) -> u64 {
    let id = introduce(f, w, VH, FULL);
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    place(f, id, x, LANE_Z, heading);
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let k = f.config.founder(VH).gut.capacity(a.body);
    let arrival = arrival_ticks(&f.config);
    let mut m = animal_mut(f, id);
    m.temperament = crate::Temperament::NEUTRAL;
    let lived = (lived_s / DT).round() as u64;
    m.lifespan_ticks = m.lifespan_ticks.max(lived + 1_000_000);
    m.age_ticks = lived;
    // VH-AGES: its age on arrival the young band's least, as these cases read it.
    m.arrival_age_ticks = arrival;
    m.wound = wound;
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()].organic = k;
    m.reserve = cap;
    m.eating = false;
    id
}

fn meet(f: &Fauna, id: u64) -> Meeting {
    f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
}

fn gap(f: &Fauna, a: u64, b: u64) -> f64 {
    let (p, q) = (animal(f, a), animal(f, b));
    let (dx, dz) = crate::pose::wrapped_delta(p.pose.x, p.pose.z, q.pose.x, q.pose.z, cubarium_voxel::WrapM::ring(RING_M, f64::INFINITY));
    (dx * dx + dz * dz).sqrt()
}

/// What a meeting between `winner` and `loser` did, stepped `s` seconds.
#[derive(Debug, Default)]
struct Run {
    /// The tick the loser first stood at a yield.
    yielded: Option<u64>,
    /// The tick the winner first stood at a chase, and how far into its meeting that was (s).
    chased: Option<(u64, f64)>,
    /// The gap between them when the winner's chase began, and the least gap while it chased
    /// (at a chase or a catch inside it).
    gap_at_chase: Option<f64>,
    least_chase_gap: f64,
    /// The winner stood at a fight inside its chase (a catch).
    caught: bool,
    /// The farthest the winner got from where its chase began while chasing (m).
    chase_run_m: f64,
    strikes: u64,
    loser_wound: f64,
}

fn run(f: &mut Fauna, w: &World, s: f64, winner: u64, loser: u64) -> Run {
    let mut flora = Flora::new(FloraConfig::default());
    let wound0 = animal(f, loser).wound;
    let mut out = Run { least_chase_gap: f64::INFINITY, ..Run::default() };
    for _ in 0..(s / DT).round() as usize {
        f.step_with(w, &mut flora, 1);
        let now = f.tick();
        let (mw, ml) = (meet(f, winner), meet(f, loser));
        if ml.phase == MeetPhase::Yield {
            out.yielded = out.yielded.or(Some(now));
        }
        let Some(_) = f.view().animal(loser) else { break };
        if mw.chased && matches!(mw.phase, MeetPhase::Chase | MeetPhase::Fight) {
            let g = gap(f, winner, loser);
            if out.chased.is_none() {
                out.chased = Some((now, now.saturating_sub(mw.since) as f64 * DT));
                out.gap_at_chase = Some(g);
            }
            out.least_chase_gap = out.least_chase_gap.min(g);
            out.caught |= mw.phase == MeetPhase::Fight;
            let a = animal(f, winner);
            let (dx, dz) = crate::pose::wrapped_delta(mw.chase_from[0], mw.chase_from[1], a.pose.x, a.pose.z, cubarium_voxel::WrapM::ring(RING_M, f64::INFINITY));
            out.chase_run_m = out.chase_run_m.max((dx * dx + dz * dz).sqrt());
        }
    }
    out.strikes = f.ledger.strikes_by_founder[VH.index()];
    out.loser_wound = f.view().animal(loser).map_or(f64::INFINITY, |a| a.wound) - wound0;
    out
}

/// An old hound at `WIN_X` facing east, a young one 4.5 m east facing it, both unhurt: the
/// young reads 1 against 2 (1 < 0.8 × 2) and yields at its first meeting step; the old reads 2
/// against 1 and holds.
fn lopsided(seed: u64, edit: impl FnOnce(&mut Tactics)) -> (World, Fauna, u64, u64) {
    let w = long_plain(seed);
    let mut f = Fauna::new(config(edit));
    f.set_births_enabled(false);
    let winner = hound(&mut f, &w, WIN_X, EAST, OLD_S, 0.0);
    let loser = hound(&mut f, &w, LOSE_X, WEST, 0.0, 0.0);
    (w, f, winner, loser)
}

/// **A lopsided meeting at a long display chases before the display would have ended.** The
/// display set to 60 s; stepped 20 s. The young yields; the old one chases, its chase beginning
/// at or after the young's yield and within the 20 s, under a third of the display. Control:
/// the same two of equal age (1 against 1, neither yields: 1 ≥ 0.8) stand at their display the
/// whole 20 s; neither chases.
#[test]
fn a_lopsided_meeting_chases_when_the_loser_breaks_off_not_when_the_display_ends() {
    let (w, mut f, winner, loser) = lopsided(901, |t| {
        t.display_s = 60.0;
        t.chase_max_m = 12.0;
        t.chase_speed = 0.0;
    });
    let r = run(&mut f, &w, 20.0, winner, loser);
    let yielded = r.yielded.expect("fixture: the young one yields");
    let (at, into) = r.chased.expect("the old one chases inside the 60 s display");
    assert!(at >= yielded, "the chase begins once the young has broken off (yield at tick {yielded}, chase at {at})");
    assert!(into < 20.0, "the chase begins {into} s into the meeting, long before the 60 s display ends");
    assert!(f.ledger.meeting_chases >= 1, "a chase counted");

    let w = long_plain(902);
    let mut f = Fauna::new(config(|t| {
        t.display_s = 60.0;
        t.chase_max_m = 12.0;
    }));
    f.set_births_enabled(false);
    let a = hound(&mut f, &w, WIN_X, EAST, 0.0, 0.0);
    let b = hound(&mut f, &w, LOSE_X, WEST, 0.0, 0.0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut displayed = false;
    for _ in 0..(20.0 / DT) as usize {
        f.step_with(&w, &mut flora, 1);
        for id in [a, b] {
            let p = meet(&f, id).phase;
            displayed |= p == MeetPhase::Display;
            assert!(!matches!(p, MeetPhase::Chase | MeetPhase::Fight | MeetPhase::Yield), "control, tick {}: {id} at {p:?} with neither side breaking off", f.tick());
        }
    }
    assert!(displayed && f.ledger.meeting_chases == 0, "control: the two display and nobody chases");
}

/// **At `chase_speed` 0 an unhurt hound breaking off at its sprint is not caught.** The
/// lopsided pair, a 1 s display, a 12 m chase at cruise; stepped 30 s. The old one chases (not a
/// vacuous case) and never closes to touch (2.5 m): the young, unhurt, outruns it at 2.5 against
/// 1 body length a second while it hears it; nothing is struck and the young takes no wound.
#[test]
fn at_chase_speed_zero_an_unhurt_sprinting_yielder_is_not_caught() {
    let (w, mut f, winner, loser) = lopsided(911, |t| {
        t.display_s = 1.0;
        t.chase_max_m = 12.0;
        t.chase_speed = 0.0;
    });
    let r = run(&mut f, &w, 30.0, winner, loser);
    assert!(r.yielded.is_some() && r.chased.is_some(), "fixture: the young yields and the old one chases ({r:?})");
    assert!(!r.caught && r.least_chase_gap > 2.5, "not caught: the least gap while chasing is {} m ({r:?})", r.least_chase_gap);
    assert_eq!((r.strikes, r.loser_wound), (0, 0.0), "nothing struck ({r:?})");
}

/// **At `chase_speed` 1 the chaser closes on a slower, wounded yielder.** Two hounds of equal
/// age; the one east wounded 0.5: resolve 1 × 0.5 = 0.5 < 0.8 × 1, it yields, and it runs at
/// (1 − 0.5) × 2.5 = 1.25 body lengths a second. A 1 s display, a 12 m chase; stepped 30 s.
/// At `chase_speed` 1 the chaser runs at its sprint, 2.5: the gap closes to touch (2.5 m) inside
/// the chase. Control at `chase_speed` 0 (cruise, 1 < 1.25): the gap never closes to touch.
#[test]
fn at_chase_speed_one_the_chaser_closes_on_a_wounded_yielder() {
    for (seed, speed, closes) in [(921, 1.0, true), (922, 0.0, false)] {
        let w = long_plain(seed);
        let mut f = Fauna::new(config(|t| {
            t.display_s = 1.0;
            t.chase_max_m = 12.0;
            t.chase_speed = speed;
        }));
        f.set_births_enabled(false);
        let winner = hound(&mut f, &w, WIN_X, EAST, 0.0, 0.0);
        let loser = hound(&mut f, &w, LOSE_X, WEST, 0.0, 0.5);
        let r = run(&mut f, &w, 30.0, winner, loser);
        assert!(r.yielded.is_some() && r.chased.is_some(), "chase_speed {speed}, fixture: the wounded one yields and is chased ({r:?})");
        assert_eq!(r.least_chase_gap <= 2.5, closes, "chase_speed {speed}: closes to touch {closes} (least gap {} m, {r:?})", r.least_chase_gap);
    }
}

/// **What a lopsided meeting does at the shipped meeting knobs** (a report, not a pin: it
/// asserts only that a meeting happened). The tactics at their code defaults; an old hound and
/// a young one 7 m apart facing each other (inside the default meeting distance), both unhurt
/// and sated; the old/young lopsidedness taken from the defaults' own `resolve_ally`,
/// `resolve_old` and `old_age`. Stepped 40 s; prints when the chase begins, how far it runs,
/// the least gap and whether anything is struck.
#[test]
fn report_a_lopsided_meeting_at_the_shipped_meeting_knobs() {
    let w = long_plain(931);
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    let pk = c.founders[VH.index()].pack.expect("pack");
    let old_s = pk.tactics.old_age * pk.independence_age_s + 10.0;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let winner = hound(&mut f, &w, WIN_X, EAST, old_s, 0.0);
    let loser = hound(&mut f, &w, WIN_X + 7.0, WEST, 0.0, 0.0);
    let len = f.config.founder(VH).body_at(animal(&f, winner).body).length_m;
    let r = run(&mut f, &w, 40.0, winner, loser);
    let t = pk.tactics;
    eprintln!(
        "SHIPPED meet_m {} display_s {} yield_ratio {} chase_max_m {} chase_speed {}; body {len:.2} m; yield at {:?} s, chase at {:?} s ({:?} s into the meeting), gap at chase {:?} m, least gap {:.2} m, caught {}, chase ran {:.2} m, strikes {}, loser wound {}",
        t.meet_m, t.display_s, t.yield_ratio, t.chase_max_m, t.chase_speed,
        r.yielded.map(|k| k as f64 * DT), r.chased.map(|c| c.0 as f64 * DT), r.chased.map(|c| c.1), r.gap_at_chase, r.least_chase_gap, r.caught, r.chase_run_m, r.strikes, r.loser_wound
    );
    assert!(f.ledger.meetings > 0, "a meeting happened");
}

/// VH-AGES: the young founder band's least age, ticks (`founder_age_min` × `independence_age_s`).
fn arrival_ticks(c: &crate::FaunaConfig) -> u64 {
    let pk = c.founder(crate::Founder::Chorister).pack.expect("the Veilhound has a pack table");
    (pk.founder_age_min * pk.independence_age_s / crate::DT).round() as u64
}
