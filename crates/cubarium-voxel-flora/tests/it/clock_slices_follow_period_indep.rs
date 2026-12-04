//! CLOCK-3X independent tests: **the slice count follows the period**.
//!
//! The requirement: at a play speed whose plant period is `E`, the slice count is
//! `plant_slices` (held to `1..=step_every`) scaled by `E / step_every`, rounded to nearest and
//! held to `1..=E`; `plant_slices = 1` is the whole step at every speed. Through any sequence of
//! play-speed changes every plant is visited once a period once a schedule has settled and is
//! charged exactly the ticks since its own last visit; a new schedule waits for the running
//! traversal; a save at any moment, a waiting change included, continues as the unsaved world.
//!
//! Observations (all public): the current schedule's slice count is the length of
//! [`cubarium_voxel_flora::Flora::spread_census`]; visits and charged spans are the stands' and
//! vines' `last_step_tick` and the ledgers `stand_clock_independent`'s `Sim::tick` checks on
//! every tick (growth clock, induced defence, propagation request, vine `dry_s`, field defence).
//! Expected slice counts below are worked by hand from the requirement, never computed by a
//! copy of the law.

use super::stand_clock_independent::{FIELD, NURSERY, Sim, TURF, VINE_ROOTS, WIDTH, decayed, layer, near};
use cubarium_voxel_flora::{Command, FloraConfig, Site};

/// Speeds standing for each tier (1x, 2x, 3x).
const S1: f64 = 1.0;
const S2: f64 = 2.0;
const S3: f64 = 3.0;

fn clocked(e1: u32, e2: u32, e3: u32, slices: u32, tile: u32, field: bool) -> FloraConfig {
    let mut c = layer(e1, slices, tile, field);
    c.step_every_2x = e2;
    c.step_every_3x = e3;
    c
}

fn tier(speed: f64) -> usize {
    if speed >= 3.0 { 2 } else if speed >= 2.0 { 1 } else { 0 }
}

/// Visits per stand (by index) and per vine (by index), as ticks.
#[derive(Default)]
struct Visits {
    stands: Vec<Vec<u64>>,
    vines: Vec<Vec<u64>>,
}

/// One tick of `sim` with the ledgers checked, recording which bodies moved their stamp and
/// that every visit charges a positive span (the new stamp is later than the old one).
fn tick_recording(sim: &mut Sim, v: &mut Visits, bound: u64, what: &str) -> Vec<u64> {
    let before_s: Vec<u64> = sim.stands.iter().map(|s| s.stamp).collect();
    let before_v: Vec<u64> = sim.vines.iter().map(|v| v.2).collect();
    let stamps = sim.tick(bound, what);
    let t = sim.flora.tick();
    v.stands.resize(sim.stands.len(), Vec::new());
    v.vines.resize(sim.vines.len(), Vec::new());
    for (i, s) in sim.stands.iter().enumerate() {
        let old = before_s.get(i).copied().unwrap_or(s.born);
        if s.stamp != old {
            assert!(s.stamp > old && s.stamp == t, "{what}: stand at x={} charged a span {old}..{} on t={t}", s.x, s.stamp);
            v.stands[i].push(t);
        }
    }
    for (j, vine) in sim.vines.iter().enumerate() {
        let old = before_v.get(j).copied().unwrap_or(vine.1);
        if vine.2 != old {
            assert!(vine.2 > old && vine.2 == t, "{what}: vine {} charged a span {old}..{} on t={t}", vine.0, vine.2);
            v.vines[j].push(t);
        }
    }
    stamps
}

/// Ends every run the same way: a one-tick clock, after which every body has been visited on
/// the last tick, so (with the ledgers checked every tick) each has been charged every tick of
/// its life exactly once.
fn settle_on_one_tick(sim: &mut Sim, bound: u64, what: &str) {
    sim.change(|c| {
        c.step_every = 1;
        c.step_every_2x = 1;
        c.step_every_3x = 1;
        c.plant_slices = 1;
    });
    let end = sim.flora.tick() + bound + 1;
    while sim.flora.tick() < end {
        sim.tick(bound, what);
    }
    for s in &sim.stands {
        assert_eq!(s.stamp, end, "{what}: stand at x={} (born {}) not visited on the last tick of a one-tick clock", s.x, s.born);
    }
    for &(id, _, last) in &sim.vines {
        assert_eq!(last, end, "{what}: vine {id} not visited on the last tick of a one-tick clock");
    }
}

// ------------------------------------------------------------------------------- (a) the law

/// The slice count each speed adopts, read off the census once the schedule has had time to
/// land (two of the longest periods). Each row is `(step_every, 2x, 3x, plant_slices)` and the
/// expected `[1x, 2x, 3x]` counts, worked by hand.
#[test]
fn slice_count_law_hand_worked_table() {
    #[rustfmt::skip]
    let rows: [((u32, u32, u32, u32), [u32; 3], &str); 9] = [
        ((4, 6, 12, 4), [4, 6, 12], "one slice a tick at every speed: 4*6/4 = 6, 4*12/4 = 12"),
        ((40, 40, 120, 40), [40, 40, 120], "the motivating case: 40 over 40, 120 over 120"),
        ((4, 7, 11, 3), [3, 5, 8], "3*7/4 = 5.25 -> 5, 3*11/4 = 8.25 -> 8: counts that do not divide the period"),
        ((9, 5, 13, 5), [5, 3, 7], "5*5/9 = 2.78 -> 3 (a floor gives 2), 5*13/9 = 7.22 -> 7 (a ceiling gives 8)"),
        ((7, 9, 10, 3), [3, 4, 4], "3*9/7 = 3.86 -> 4 (floor 3), 3*10/7 = 4.29 -> 4 (ceiling 5)"),
        ((12, 4, 6, 12), [12, 4, 6], "shorter periods scale down: 12*4/12 = 4, 12*6/12 = 6"),
        ((4, 8, 12, 9), [4, 8, 12], "the 1x count is held to step_every first: 9 -> 4, then 4*8/4 = 8, 4*12/4 = 12"),
        ((10, 1, 2, 2), [2, 1, 1], "a share under half a slice still steps: 2*1/10 = 0.2 and 2*2/10 = 0.4 are held up to 1"),
        ((4, 12, 6, 1), [1, 1, 1], "1 is the whole step at every speed (scaling would give 3 and 1.5 -> 2)"),
    ];
    for ((e1, e2, e3, slices), want, why) in rows {
        let longest = u64::from(e1.max(e2).max(e3));
        for (speed, expect) in [S1, S2, S3].into_iter().zip(want) {
            let what = format!("({e1}, {e2}, {e3}) over {slices} at {speed}x ({why})");
            let mut sim = Sim::new(clocked(e1, e2, e3, slices, 0, false));
            sim.flora.apply_play_speed(speed);
            for _ in 0..2 * longest + 1 {
                sim.tick(2 * longest - 1, &what);
            }
            let got = sim.flora.spread_census(&sim.world).0.len() as u32;
            assert_eq!(got, expect, "{what}: {got} slices adopted");
        }
    }
}

// --------------------------------------------------------- (b) the per-plant ledger, speeds

/// The speed changes of (b) and (e): `(request before tick, speed)`.
const REQUESTS: [(u64, f64); 6] = [(11, S3), (12, S2), (61, S3), (111, S1), (112, S3), (170, S1)];
const END: u64 = 220;

/// 1x -> 3x -> 2x -> 3x -> 1x -> 3x -> 1x with changes mid-traversal and back to back (3x
/// then 2x on consecutive ticks, the 2x waiting; 1x then 3x, the 3x waiting), on a stand in
/// every column and a
/// rooted vine. Two configs: periods 4/6/12 over 4 slices at 1x (4, 6, 12 slices: one slice a
/// tick), and 4/7/11 over 3 (3, 5, 8 slices: counts that do not divide their periods).
///
/// Every tick: each body's ledgers equal the ticks it has lived as of its last visit
/// (`Sim::tick`), and every visit charges a positive span. Settled (the last three periods of
/// each long phase, which start more than one longest traversal after its request): every
/// stand is visited once a period, and a period's visits fall on exactly as many distinct
/// ticks as the hand-worked slice count (bands of 12 columns cut into at most 12 slices leave
/// none empty, and distinct slices of a period at most its length fall on distinct ticks).
#[test]
fn every_plant_is_charged_its_lived_ticks_through_one_three_two_three_one_x() {
    for ((e1, e2, e3, slices), counts) in [((4u32, 6u32, 12u32, 4u32), [4usize, 6, 12]), ((4, 7, 11, 3), [3, 5, 8])] {
        let periods = [u64::from(e1), u64::from(e2), u64::from(e3)];
        let longest = periods[2].max(periods[1]);
        let bound = 2 * longest - 1;
        let what = format!("({e1}, {e2}, {e3}) over {slices}");
        let mut sim = Sim::new(clocked(e1, e2, e3, slices, 0, false));
        for x in NURSERY {
            sim.born(x);
        }
        assert_eq!(sim.stands.len(), WIDTH as usize, "fixture: a stand on every column");
        // (request before tick, speed); the phases checked settled: (speed, first, last tick).
        let settled: [(f64, u64, u64); 4] = [(S2, 12, 60), (S3, 61, 110), (S3, 112, 169), (S1, 170, END)];
        let mut v = Visits::default();
        for t in 1..=END {
            for &(at, speed) in &REQUESTS {
                if at == t {
                    sim.flora.apply_play_speed(speed);
                }
            }
            tick_recording(&mut sim, &mut v, bound, &format!("{what} t={t}"));
        }
        for (speed, from, to) in settled {
            let e = periods[tier(speed)];
            assert!(to - 3 * e >= from + longest, "fixture: the {speed}x phase is long enough to settle");
            for (i, visits) in v.stands.iter().enumerate() {
                let tail: Vec<u64> = visits.iter().copied().filter(|&t| t > to - 3 * e && t <= to).collect();
                assert_eq!(tail.len(), 3, "{what} {speed}x: stand at x={} visited on {tail:?} in the last three periods of {e}", sim.stands[i].x);
                assert!(tail.windows(2).all(|w| w[1] - w[0] == e), "{what} {speed}x: stand at x={} visits {tail:?} not {e} apart", sim.stands[i].x);
            }
            let mut ticks: Vec<u64> = v.stands.iter().flatten().copied().filter(|&t| t > to - e && t <= to).collect();
            ticks.sort_unstable();
            ticks.dedup();
            assert_eq!(ticks.len(), counts[tier(speed)], "{what} {speed}x: the last period's visits fall on ticks {ticks:?}");
        }
        assert!(v.vines.iter().all(|vv| vv.len() >= 10), "{what}: the vine was visited through the run: {:?}", v.vines);
        settle_on_one_tick(&mut sim, bound, &what);
    }
}

// ------------------------------------------------------------- (c) births while a change waits

/// A speed change is requested and, on the next tick, another: the second must wait at least
/// for the running traversal (on either reading of "running": the one in progress, or the one
/// the first change began). Stands, a second vine and ground-cover stocks born in that wait
/// are charged from their birth only: each newborn stand's ledgers equal the ticks since its
/// birth at every visit (`Sim::tick`), and a turf stock seeded and bitten with a stand in its
/// column on the same tick decays its defence for exactly the stand's charged ticks.
#[test]
fn plants_born_while_a_change_waits_are_charged_from_their_birth() {
    let (e1, e2, e3, slices) = (4, 6, 12, 4);
    let bound = 2 * 12 - 1;
    let mut sim = Sim::new(clocked(e1, e2, e3, slices, 0, true));
    // Turf born beside these stands (not FIELD, VINE_ROOTS or founder columns).
    let turf_births = [(4u32, 23u64), (10, 27)];
    let stand_births = [(1u32, 22u64), (4, 23), (7, 25), (10, 27), (9, 30)];
    let vine_birth = 24u64;
    let mut v = Visits::default();
    for t in 1..=90u64 {
        match t {
            21 => sim.flora.apply_play_speed(S3),
            22 => sim.flora.apply_play_speed(S1),
            _ => {}
        }
        for &(x, at) in &stand_births {
            if at == t {
                sim.born(x);
                assert_eq!(sim.stands.last().unwrap().born, t - 1, "fixture: born between ticks {} and {t}", t - 1);
            }
        }
        for &(x, at) in &turf_births {
            if at == t {
                let site = Site { x, y: 2, z: 1 };
                assert!(sim.flora.apply(&sim.world, Command::SeedOnFace { site, species: TURF, wood: 1.0 }), "fixture: turf at {site:?}");
                let all = -1_000_000i64..=1_000_000;
                assert!(sim.flora.take_field_foliage(site, TURF, 1e-6, &all).is_some(), "fixture: a bite of the turf at {site:?}");
            }
        }
        if t == vine_birth {
            sim.root_vine(VINE_ROOTS[1]);
        }
        tick_recording(&mut sim, &mut v, bound, &format!("births in a wait, t={t}"));
        for &(x, at) in &turf_births {
            if t >= at {
                let stand = sim.stands.iter().find(|s| s.x == x).unwrap();
                let site = Site { x, y: 2, z: 1 };
                let d = sim.flora.view().field.cell_at(site).and_then(|c| c.stock(TURF).map(|s| s.defence))
                    .unwrap_or_else(|| panic!("t={t}: the turf at {site:?} died"));
                let lived = stand.stamp - stand.born;
                assert!(
                    near(d, decayed(lived), 1e-9),
                    "t={t}: turf at x={x} born on {}: defence charged {:.3} ticks, the stand in its column {lived}",
                    at - 1,
                    super::stand_clock_independent::HALF * (0.5 / d).log2()
                );
            }
        }
    }
    for &(x, at) in &stand_births {
        let i = sim.stands.iter().position(|s| s.x == x).unwrap();
        assert!(v.stands[i].first().is_some_and(|&f| f >= at), "stand at x={x} born before {at}: first visit {:?}", v.stands[i].first());
    }
    assert!(!v.vines[1].is_empty(), "the vine rooted before {vine_birth} was visited");
    settle_on_one_tick(&mut sim, bound, "births in a wait");
}

// ------------------------------------------------------------------- (d) save while waiting

/// Two twins run the same speed changes (3x, then 1x on the next tick, which waits; later 2x)
/// with the field on and a stand born in the window. One is saved and loaded before tick `s`,
/// for every `s` across the window in which the second change waits and lands; from then on
/// the loaded twin must match the unsaved one tick by tick: the same stamps (the same visits),
/// both under the ledger checks, and the same saved bytes.
#[test]
fn a_save_on_any_tick_around_a_waiting_change_continues_as_the_unsaved_world() {
    let bound = 2 * 12 - 1;
    for s in 18..=40u64 {
        let what = format!("loaded before tick {s}");
        let config = clocked(4, 6, 12, 4, 0, true);
        let (mut a, mut b) = (Sim::new(config.clone()), Sim::new(config));
        for t in 1..=72u64 {
            for sim in [&mut a, &mut b] {
                match t {
                    20 => sim.flora.apply_play_speed(S3),
                    21 => sim.flora.apply_play_speed(S1),
                    45 => sim.flora.apply_play_speed(S2),
                    26 => sim.born(7),
                    _ => {}
                }
            }
            if t == s {
                a.reload();
            }
            let sa = a.tick(bound, &what);
            let sb = b.tick(bound, "the unsaved twin");
            assert_eq!(sa, sb, "{what}: t={t}: the stamps differ");
            if t >= s {
                assert!(
                    cubarium_voxel_flora::snapshot::encode(&a.flora) == cubarium_voxel_flora::snapshot::encode(&b.flora),
                    "{what}: t={t}: the saved layers differ"
                );
            }
        }
        settle_on_one_tick(&mut a, bound, &what);
    }
}

// ------------------------------------------------------------------------- (e) field mass

/// The field's mass is charged by elapsed time alone. The turf here does nothing but pay
/// maintenance from its reserve (no assimilation, growth, shedding, propagation or curing; the
/// day clock off), and that debit is `maintenance * upkeep * wood * dt` a visit with wood
/// fixed: linear in `dt`, so any split of the same ticks into visits debits the same reserve,
/// up to rounding. The reference charges every tick (a one-tick clock); the runs at one speed
/// and through speed changes that change the slice count must end with the same reserve per
/// cell once everything is settled on a one-tick clock.
///
/// Tolerance: one cell-tick's debit `delta` (from the reference) is ~1e-5; a tick skipped or
/// charged twice moves a cell's reserve by a whole `delta`, and floating rounding over a few
/// hundred subtractions of O(1) values is ~1e-13, so `1e-3 * delta` separates the two by
/// orders of magnitude. The reference's own linearity (the debit to the end is twice the debit
/// to the middle) is checked as the premise.
#[test]
fn field_reserve_after_n_ticks_does_not_depend_on_the_speed_history() {
    let maintenance = 1e-3;
    let with_upkeep = |mut c: FloraConfig| {
        c.species_mut(TURF).maintenance = maintenance;
        c
    };
    let bound = 2 * 12 - 1;
    let end = END + bound + 1;
    assert_eq!(end % 2, 0, "fixture: an even end");
    let reserves = |sim: &Sim| -> Vec<f64> {
        FIELD.iter().map(|&x| sim.flora.view().field.cell_at(Site { x, y: 2, z: 1 }).unwrap().stock(TURF).unwrap().reserve).collect()
    };
    let run = |config: FloraConfig, requests: &[(u64, f64)], what: &str| -> Vec<f64> {
        let mut sim = Sim::new(config);
        for t in 1..=END {
            for &(at, speed) in requests {
                if at == t {
                    sim.flora.apply_play_speed(speed);
                }
            }
            sim.tick(bound, what);
        }
        settle_on_one_tick(&mut sim, bound, what);
        assert_eq!(sim.flora.tick(), end, "fixture: every run ends on one tick");
        reserves(&sim)
    };
    let mut half = Sim::new(with_upkeep(layer(1, 1, 0, true)));
    let start = reserves(&half);
    for _ in 0..end / 2 {
        half.tick(bound, "reference to the middle");
    }
    let middle = reserves(&half);
    let reference = run(with_upkeep(layer(1, 1, 0, true)), &[], "reference");
    let delta: Vec<f64> = start.iter().zip(&reference).map(|(s, r)| (s - r) / end as f64).collect();
    for (i, &d) in delta.iter().enumerate() {
        assert!(d > 1e-7 && reference[i] > 0.5 * start[i], "fixture: cell {i} pays maintenance from a reserve it keeps: start {}, end {}", start[i], reference[i]);
        let to_middle = start[i] - middle[i];
        assert!(((start[i] - reference[i]) - 2.0 * to_middle).abs() <= 1e-3 * d, "premise: the debit is linear in time ({} to the end, {to_middle} to the middle)", start[i] - reference[i]);
    }
    for (config, requests, what) in [
        (clocked(4, 6, 12, 4, 0, true), &[][..], "4/6/12 over 4 at 1x throughout"),
        (clocked(4, 6, 12, 4, 0, true), &REQUESTS[..], "4/6/12 over 4 through the speed changes of (b)"),
        (clocked(4, 7, 11, 3, 0, true), &REQUESTS[..], "4/7/11 over 3 through the speed changes of (b)"),
        (clocked(12, 12, 12, 3, 0, true), &[][..], "12 over 3 at 1x throughout"),
        (clocked(4, 12, 12, 1, 0, true), &[(5, S3)][..], "whole steps, 4 then 12"),
    ] {
        let got = run(with_upkeep(config), requests, what);
        for (i, (&g, &r)) in got.iter().zip(&reference).enumerate() {
            assert!((g - r).abs() <= 1e-3 * delta[i], "{what}: cell at x={}: reserve {g}, the every-tick reference {r} ({:.3} ticks apart)", FIELD[i], (g - r) / delta[i]);
        }
    }
}

// ---------------------------------------------------------------------- (f) tiles at 3x

/// Square tiles of columns (`plant_slice_tile` above 0) at 3x. On the 12 x 2 plot tiles of 2
/// make 6 tiles and tiles of 3 make 4, dealt round-robin to the slices (each slice gets as
/// many as any other, give or take one). Periods 4/6/12 over 4: at 1x four slices, all
/// holding a tile; at 3x twelve slices, so each tile is its own slice. Through 1x -> 3x -> 1x,
/// with a save and load of one twin while the 3x change waits: the ledgers hold every tick,
/// the twins agree, every stand is visited once a period when settled, and a settled period's
/// visits fall on as many ticks as there are non-empty slices.
#[test]
fn tiled_slices_follow_the_period_at_three_x() {
    for (tile, tiles) in [(2u32, 6usize), (3, 4)] {
        let what = format!("tiles of {tile}");
        let config = clocked(4, 6, 12, 4, tile, false);
        let (mut a, mut b) = (Sim::new(config.clone()), Sim::new(config));
        for sim in [&mut a, &mut b] {
            for x in NURSERY {
                sim.born(x);
            }
        }
        let bound = 2 * 12 - 1;
        let mut v = Visits::default();
        for t in 1..=110u64 {
            for sim in [&mut a, &mut b] {
                match t {
                    9 => sim.flora.apply_play_speed(S3),
                    10 => sim.flora.apply_play_speed(S1),
                    11 => sim.flora.apply_play_speed(S3),
                    61 => sim.flora.apply_play_speed(S1),
                    _ => {}
                }
            }
            if t == 10 {
                a.reload();
            }
            let sa = tick_recording(&mut a, &mut v, bound, &format!("{what}, loaded on 10"));
            let sb = b.tick(bound, &what);
            assert_eq!(sa, sb, "{what}: t={t}: the loaded twin's visits differ");
        }
        for (speed, from, to, e, slices) in [(S3, 11u64, 60u64, 12u64, tiles), (S1, 61, 110, 4, 4)] {
            assert!(to - 3 * e >= from + 12, "fixture: the {speed}x phase settles");
            for (i, visits) in v.stands.iter().enumerate() {
                let tail: Vec<u64> = visits.iter().copied().filter(|&t| t > to - 3 * e && t <= to).collect();
                assert_eq!(tail.len(), 3, "{what} {speed}x: stand at x={} visited on {tail:?} in the last three periods of {e}", a.stands[i].x);
                assert!(tail.windows(2).all(|w| w[1] - w[0] == e), "{what} {speed}x: stand at x={} visits {tail:?} not {e} apart", a.stands[i].x);
            }
            let mut ticks: Vec<u64> = v.stands.iter().flatten().copied().filter(|&t| t > to - e && t <= to).collect();
            ticks.sort_unstable();
            ticks.dedup();
            assert_eq!(ticks.len(), slices, "{what} {speed}x: the last period's visits fall on ticks {ticks:?}");
        }
        settle_on_one_tick(&mut a, bound, &what);
        settle_on_one_tick(&mut b, bound, &what);
    }
}
