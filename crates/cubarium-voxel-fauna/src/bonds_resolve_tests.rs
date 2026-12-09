//! **BONDS-RESOLVE: Veilhound meetings are decided the wolf way** (Wrysk 2026-12-05, in
//! `design/veilhound.md`, "Follow the wolves", "Meetings between packs and the chase":
//! "follow the wolves", "no stake needed", "chase anywhere up to the
//! limit like wolves do"; the evidence: in 121 Yellowstone encounters an extra wolf and an
//! extra old wolf each raised the odds of winning, home ground did not).
//!
//! Every expectation is worked by hand from the meeting rules on knobs set here: a hound's
//! resolve is `resolve_ally` (1) for itself and per grown packmate sensed, + `resolve_old` (1)
//! for each of those that is old (its age at or past `old_age` (3) × `independence_age_s`
//! (1000 s), an arrival's age read as the time it has lived here + `founder_age_min` (1) ×
//! `independence_age_s`); the den and young count nothing here. The other side is the same
//! weight per grown opponent sensed (every hound here has the same size). A side yields under
//! `yield_ratio` (0.8) × the other side. Every temperament is neutral. A child of `step`,
//! sharing its predation fixture (a flat plain 12 m round in x, 3 m deep). The fifth focused
//! case, two hounds away from any den or young escalating, is requirement 8 of
//! `bonds_meet_indep_tests.rs`.

use super::predation_fixture::{animal, animal_mut, clock_off, introduce, place, EAST, SURFACE_Y, VOXEL_M, WEST};
use crate::bonds::BondKind;
use crate::pack::tactics::{MeetPhase, Meeting, Tactics};
use crate::test_social::tie;
use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{World, DT};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const FULL: StartingStores = StartingStores::FULL;
const RING_M: f64 = 12.0;
const LANE_Z: f64 = 1.625;
const INDEPENDENCE_S: f64 = 1000.0;

/// The Veilhound awake always; meetings from 3 m, a 2 s display, a chase of at most 3 m, touch
/// within 2.5 m; each grown hound 1 and an old one 1 more, old from 3 × 1000 s, an arrival at
/// least 1 × 1000 s old when it came; the den and young worth nothing; yields under 0.8 of the
/// other side; a wound of 0.5 halves resolve; a rival met before moves it by half; marks in 2 m
/// cells. `edit` changes the tactics last.
fn config(edit: impl FnOnce(&mut Tactics)) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = crate::Activity::Always;
    let pk = c.founders[VH.index()].pack.as_mut().expect("the Veilhound has a pack table");
    pk.independence_age_s = INDEPENDENCE_S;
    pk.founder_age_min = 1.0;
    pk.founder_age_max = 1.5;
    pk.den_radius_m = 1.0;
    pk.close_in_m = 2.5;
    let t = &mut pk.tactics;
    t.meet_m = 3.0;
    t.display_s = 2.0;
    t.chase_max_m = 3.0;
    t.yield_ratio = 0.8;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 1.0;
    t.old_age = 3.0;
    t.resolve_wound_half = 0.5;
    t.rival_factor = 0.5;
    edit(t);
    c.founders[VH.index()].social.as_mut().expect("the Veilhound has a social table").mark_cell_m = 2.0;
    c
}

fn fauna(c: FaunaConfig) -> Fauna {
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    f
}

/// A grown arrival with no den and no bonds, on its own heuristic, its temperament neutral, at
/// `(x, z)` facing `heading`, having lived `lived_s` here.
fn hound(f: &mut Fauna, w: &World, x: f64, z: f64, heading: f64, lived_s: f64) -> u64 {
    let id = introduce(f, w, VH, FULL);
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    place(f, id, x, z, heading);
    let arrival = arrival_ticks(&f.config);
    let mut a = animal_mut(f, id);
    a.temperament = crate::Temperament::NEUTRAL;
    let lived = (lived_s / DT).round() as u64;
    a.lifespan_ticks = a.lifespan_ticks.max(lived + 1_000_000);
    a.age_ticks = lived;
    // VH-AGES: its age on arrival the young band's least, as these cases read it.
    a.arrival_age_ticks = arrival;
    id
}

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

fn meet(f: &Fauna, id: u64) -> Meeting {
    f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
}

fn strikes(f: &Fauna) -> u64 {
    f.ledger.strikes_by_founder[VH.index()]
}

fn pos(f: &Fauna, id: u64) -> (f64, f64) {
    let a = animal(f, id);
    (a.pose.x, a.pose.z)
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dz) = crate::pose::wrapped_delta(a.0, a.1, b.0, b.1, cubarium_voxel::WrapM::ring(RING_M, f64::INFINITY));
    (dx * dx + dz * dz).sqrt()
}

/// Steps `f` for `s` seconds; whether each of `ids` ever yielded. Every case steps inside the
/// 2 s display, so no hound fights from its display: a fight in it is only the catch of a
/// chase (BONDS-CHASE: the chase begins the moment the other breaks off), checked every tick.
fn run(f: &mut Fauna, w: &World, s: f64, ids: &[u64]) -> Vec<bool> {
    let mut flora = Flora::new(FloraConfig::default());
    let mut yielded = vec![false; ids.len()];
    for _ in 0..(s / DT).round() as usize {
        f.step_with(w, &mut flora, 1);
        for (j, &id) in ids.iter().enumerate() {
            let m = meet(f, id);
            yielded[j] |= m.phase == MeetPhase::Yield;
            assert!(m.phase != MeetPhase::Fight || m.chased, "tick {}: {id} fights inside its display with no chase begun", f.tick());
        }
    }
    yielded
}

// ------------------------------------------------------------------ numbers

/// **More hounds beat fewer, the ages equal.** A lone hound (5.125 m, facing east) meets a
/// packmate pair 2 m east of it (tied as companions, both facing it); all three arrived just
/// now (equal ages, none old). The lone one reads 1 against 1 + 1 = 2: 1 < 0.8 × 2, it yields;
/// each of the pair reads 1 + 1 = 2 against 1: it holds. Stepped 1.5 s, inside the 2 s display:
/// nobody fights from the display (BONDS-CHASE: the pair chase the lone one the moment it breaks
/// off, and a catch in touch may strike it, so strikes are not counted here). The control, the same meeting one against one (the second of the pair
/// absent): 1 against 1, neither yields.
#[test]
fn more_hounds_beat_fewer_with_equal_ages() {
    let w = clock_off(501);
    let mut f = fauna(config(|_| {}));
    let lone = hound(&mut f, &w, 5.125, LANE_Z, EAST, 0.0);
    let p1 = hound(&mut f, &w, 7.125, LANE_Z, WEST, 0.0);
    let p2 = hound(&mut f, &w, 7.375, 1.125, WEST, 0.0);
    tie(&mut f, p1, p2, BondKind::Companion);
    let y = run(&mut f, &w, 1.5, &[lone, p1, p2]);
    assert!(y[0], "the lone hound yields to the pair");
    assert!(!y[1] && !y[2], "neither of the pair yields ({y:?})");

    let w = clock_off(502);
    let mut f = fauna(config(|_| {}));
    let lone = hound(&mut f, &w, 5.125, LANE_Z, EAST, 0.0);
    let p1 = hound(&mut f, &w, 7.125, LANE_Z, WEST, 0.0);
    assert_eq!(run(&mut f, &w, 1.5, &[lone, p1]), vec![false, false], "control: one against one, neither yields");
}

// ------------------------------------------------------------------ age

/// **One old hound against one young hound of the same size: the young one yields.** Both
/// arrived grown at full stores (the same size). The old one has lived 2200 s here, so its age
/// reads 2200 + 1000 = 3200 s, at or past 3 × 1000 (old: it weighs 2); the young one has lived
/// 0 s (1000 s: not old, weighs 1). The young reads 1 against 2: 1 < 0.8 × 2, it yields; the old
/// reads 2 against 1 and holds. Stepped 1.5 s, inside the display: nobody fights from it (a
/// catch in the old one's chase may strike, BONDS-CHASE). The control: the same hound having
/// lived 1500 s (2500 s: not old): 1 against 1, neither yields, and nothing is struck. (The case also asks that
/// an arrival's age counts the least age it arrived at: 2200 s lived alone is under 3000.)
#[test]
fn one_old_hound_against_one_young_of_the_same_size_the_young_yields() {
    for (seed, lived, young_yields) in [(511, 2200.0, true), (512, 1500.0, false)] {
        let w = clock_off(seed);
        let mut f = fauna(config(|_| {}));
        let young = hound(&mut f, &w, 5.125, LANE_Z, EAST, 0.0);
        let old = hound(&mut f, &w, 7.125, LANE_Z, WEST, lived);
        assert_eq!(animal(&f, young).body, animal(&f, old).body, "fixture: the same size");
        let y = run(&mut f, &w, 1.5, &[young, old]);
        assert_eq!(y[0], young_yields, "lived {lived} s: the young one yields {young_yields}");
        assert!(!y[1], "lived {lived} s: the older one never yields");
        if !young_yields {
            assert_eq!(strikes(&f), 0, "lived {lived} s: no strike within the display");
        }
    }
}

// ------------------------------------------------------------------ the chase

/// **The chase runs off the winner's ground and stops at the limit.** The old hound of the case
/// above (weighs 2) at 5.125 m facing east, its own marks on `[0, 6)` only; a young one (weighs
/// 1) 4.5 m east on unmarked ground, facing it: out of touch (2.5 m), so the winner's display
/// does not open with the one breaking off still turning within reach of it. Met from 5 m with
/// a 0.5 s display; the young yields at once and breaks off east, away from the winner, and the
/// chase begins as it does (BONDS-CHASE). Both sated (nobody patrols).
/// Stepped 30 s: the winner chases;
/// a chasing pose lies east of 6.25 m (off its own ground); while chasing it is never farther
/// from where the chase began than 3 m plus two ticks of its own largest step (the decision is
/// taken before the tick's move); and once the chase has ended it does not chase again in the
/// same meeting.
#[test]
fn the_chase_runs_off_the_winners_ground_and_stops_at_the_limit() {
    let w = clock_off(521);
    let mut f = fauna(config(|t| {
        t.display_s = 0.5;
        t.meet_m = 5.0;
    }));
    let winner = hound(&mut f, &w, 5.125, LANE_Z, EAST, 2200.0);
    let loser = hound(&mut f, &w, 9.625, LANE_Z, WEST, 0.0);
    sate(&mut f, winner);
    sate(&mut f, loser);
    let cell = f.config().founder(VH).social.expect("social").mark_cell_m;
    let mut x = 0.5 * cell;
    while x < 6.0 {
        let mut z = 0.5 * cell;
        while z < 3.0 {
            crate::test_social::mark(&mut f, &w.view(), Site { x: (x / VOXEL_M) as u32, y: SURFACE_Y, z: (z / VOXEL_M) as u32 }, winner);
            z += cell;
        }
        x += cell;
    }
    let mut flora = Flora::new(FloraConfig::default());
    let mut trace: Vec<(MeetPhase, u64, (f64, f64))> = Vec::new();
    let mut yielded = false;
    for _ in 0..(30.0 / DT) as usize {
        f.step_with(&w, &mut flora, 1);
        yielded |= meet(&f, loser).phase == MeetPhase::Yield;
        let m = meet(&f, winner);
        trace.push((m.phase, m.since, pos(&f, winner)));
    }
    assert!(yielded, "fixture: the young one yields");
    let chasing: Vec<&(MeetPhase, u64, (f64, f64))> = trace.iter().filter(|t| t.0 == MeetPhase::Chase).collect();
    assert!(!chasing.is_empty() && f.ledger.meeting_chases > 0, "the winner chases");
    let east = chasing.iter().map(|t| (t.2).0).fold(f64::NEG_INFINITY, f64::max);
    assert!(east > 6.25, "the chase runs off the winner's own ground: its farthest chasing pose is at x {east}");
    let step = trace.windows(2).map(|p| dist(p[0].2, p[1].2)).fold(0.0, f64::max);
    let mut start: Option<(f64, f64)> = None;
    let mut entries: Vec<u64> = Vec::new();
    for (k, &(phase, since, at)) in trace.iter().enumerate() {
        if phase != MeetPhase::Chase {
            continue;
        }
        // A catch is a fight inside the chase: the chase going on through it is one chase.
        let went_on = k > 0 && matches!(trace[k - 1].0, MeetPhase::Chase | MeetPhase::Fight) && trace[k - 1].1 == since;
        if !entries.contains(&since) {
            entries.push(since);
            start = Some(at);
        } else {
            assert!(went_on, "tick {k}: a second chase in the meeting begun at tick {since}");
        }
        let d = dist(start.expect("a chase start"), at);
        assert!(d <= 3.0 + 2.0 * step, "tick {k}: {d} m from where the chase began (at most 3 m + {} m)", 2.0 * step);
    }
}

// ------------------------------------------------------------------ food underfoot

/// **A fight happens with a carcass on the line.** Two sated young hounds of no pack 2 m apart
/// facing each other (each 1 against 1 × 0.8: both hold; in touch within 2.5 m, so past the 2 s
/// display they fight), a fresh loftstrider carcass on the ground halfway between them, with
/// `hunt.meal_first` on (a hunter whose mouth is over a usable carcass eats it rather than
/// strike a prey). Stepped 60 s: both reach the fight, strikes start, and a hound is wounded;
/// each hound counts at most one fight per meeting it began.
#[test]
fn a_fight_happens_with_a_carcass_on_the_line() {
    let w = clock_off(531);
    let mut c = config(|_| {});
    c.hunt.meal_first = true;
    let mut f = fauna(c);
    let a = hound(&mut f, &w, 5.125, LANE_Z, EAST, 0.0);
    let b = hound(&mut f, &w, 7.125, LANE_Z, WEST, 0.0);
    sate(&mut f, a);
    sate(&mut f, b);
    let kill = Site { x: (6.125 / VOXEL_M) as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M) as u32 };
    f.lay_remains(kill, Founder::Loftstrider, 3.0, 0.0, VOXEL_M).expect("a carcass");
    let mut flora = Flora::new(FloraConfig::default());
    let mut fought = [false; 2];
    for _ in 0..(60.0 / DT) as usize {
        f.step_with(&w, &mut flora, 1);
        for (j, id) in [a, b].into_iter().enumerate() {
            fought[j] |= meet(&f, id).phase == MeetPhase::Fight;
        }
    }
    let wounded = [a, b].iter().any(|&id| f.view().animal(id).is_none_or(|x| x.wound > 0.0));
    let l = &f.ledger;
    assert!(fought == [true; 2], "both reach the fight ({fought:?})");
    assert!(strikes(&f) > 0 && wounded, "strikes start and land over the carcass ({} strikes, {} withheld for the meal, wounded {wounded})", strikes(&f), l.hunt_strikes_withheld);
    assert!(l.meeting_fights <= l.meetings, "a fight is counted at most once a meeting ({} fights, {} meetings)", l.meeting_fights, l.meetings);
}

/// VH-AGES: the young founder band's least age, ticks (`founder_age_min` × `independence_age_s`).
fn arrival_ticks(c: &crate::FaunaConfig) -> u64 {
    let pk = c.founder(crate::Founder::Chorister).pack.expect("the Veilhound has a pack table");
    (pk.founder_age_min * pk.independence_age_s / crate::DT).round() as u64
}
