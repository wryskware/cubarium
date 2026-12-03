//! **TEST-PASS (independent), SIM3X-LAKE: lake floor seepage on the slow water clock.**
//!
//! The requirement (SIM-3X brief, study section C2): the lake floor drain runs once per
//! slow water period and moves in that one call the water the period's seepage moves; the
//! seepage per second of world time is the every-step rule's (`slow_water_every` 1 is that
//! rule) for any period and any coarse water stride; water leaving the lake equals water
//! entering the aquifer per call, a lake loses only what it holds and an aquifer gives only
//! what it holds; the sill weir still runs on every water step; and the clock is the world's
//! tick, so a save between two calls continues with nothing skipped or doubled.
//!
//! Expectations are worked by hand on a tiny bedrock fixture with 1 m cells: eight lake
//! columns (4 x 2), the lake half a cell deep on the bedrock floor (surface 1.5 m), the
//! aquifer empty (table 0 m, 0.35 porosity over 8 m², 2.8 m³ per metre of head), no rain,
//! evaporation, spring, stream, soil or outlet, so the aquifer moves only by seepage. The
//! tests never read the seepage phase: which ticks carry a call is observed (the aquifer
//! moves on them and on no other).

use super::{outlet, outlet_over};
use crate::{Command, Config, DT, World};

/// The lake's floor row (bedrock below it).
const FLOOR_Y: u32 = 1;

fn lake(every: u32, k: f64, fill: f64) -> World {
    let mut w = World::empty(Config {
        width: 4,
        height: 5,
        depth: 2,
        voxel_m: 1.0,
        seed: 7,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        aquifer_porosity: 0.35,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        slow_water_every: every,
        water_backend: crate::WaterBackend::Cpu,
        ..Config::default()
    });
    w.config.lake_drain_m2_per_s = k;
    for z in 0..2 {
        for x in 0..4u32 {
            let got = w.apply(Command::AddWater { x: i64::from(x), y: FLOOR_Y, z, volume_m3: fill });
            assert_eq!(got, fill, "fixture: the lake cell took its water");
            w.lake_drain.push((x, FLOOR_Y, z));
        }
    }
    w
}

/// Free water in the world, m³ (1 m cells: the sum of the fills).
fn free_m3(w: &World) -> f64 {
    w.free.iter().sum::<f64>() * w.config.voxel_volume()
}

/// Call the outlet phase tick by tick (outlet closed, so it can only seep) until a call moves
/// the aquifer; returns the lake and aquifer just before that call. Panics past `limit` ticks.
fn outlet_until_seepage(w: &mut World, limit: u64) -> (f64, f64) {
    for _ in 0..limit {
        let (lake, aquifer) = (free_m3(w), w.aquifer_m3);
        outlet(w);
        if w.aquifer_m3 != aquifer {
            return (lake, aquifer);
        }
        w.advance_tick();
    }
    panic!("no seepage call in {limit} ticks");
}

/// **Per world second, at a fixed head, the batched seepage is the every-step rule's.** A
/// world at period `every` and a twin at period 1 (the every-step rule) run the same ticks at
/// coarse water stride `stride` for a length that is not a whole number of periods. The head
/// (1.5 m) stays fixed to a few parts per million (the seepage is micro-litres), so per
/// water step the twin moves k * 1.5 * DT * stride (worked by hand), and the batched world:
/// - seeps only on water steps, exactly `every` water steps apart, the first within one period;
/// - moves on each call `every` of the twin's steps (relative 1e-4: head drift only);
/// - ends within one period's seepage of the twin (the length not dividing by the period).
///
/// Defects caught: the per-step amount applied once a period (1/every of the flow), a period
/// timed in ticks rather than water steps (k too small by the stride, or, at a stride sharing
/// a factor with the period, never on a water step: (4, 2) and (6, 3)), a covered time that
/// forgets the stride, a call skipped or doubled, a first call held back past a period.
#[test]
fn seepage_per_world_second_matches_the_every_step_rule_for_any_period_and_stride() {
    const K: f64 = 1e-6;
    for (every, stride) in [(20u32, 1u32), (7, 3), (4, 2), (6, 3), (6, 1)] {
        let label = format!("period {every}, stride {stride}");
        let mut b = lake(every, K, 0.5);
        let mut r = lake(1, K, 0.5);
        b.set_water_every(stride);
        r.set_water_every(stride);
        let steps = 5 * every + every / 2 + 1;
        assert_ne!(steps % every, 0, "{label}: the length must not be whole periods");
        let mut calls: Vec<(u64, f64)> = Vec::new();
        for _ in 0..u64::from(steps * stride) {
            let (tick, before) = (b.tick, b.aquifer_m3);
            b.step_with(1);
            r.step_with(1);
            let gain = b.aquifer_m3 - before;
            assert!(gain >= 0.0, "{label}: tick {tick}: the aquifer lost {gain} under a lake above it");
            if gain > 0.0 {
                calls.push((tick, gain));
            }
        }
        let per_step = r.aquifer_m3 / f64::from(steps);
        let hand = K * 1.5 * DT * f64::from(stride);
        assert!((per_step / hand - 1.0).abs() < 1e-4, "{label}: the every-step rule moved {per_step} m³ a step, by hand {hand}");
        assert!(!calls.is_empty(), "{label}: no seepage at all in {steps} water steps");
        let span = u64::from(every * stride);
        for &(tick, gain) in &calls {
            assert_eq!(tick % u64::from(stride), 0, "{label}: seepage on tick {tick}, not a water step");
            let want = f64::from(every) * per_step;
            assert!((gain / want - 1.0).abs() < 1e-4, "{label}: tick {tick}: one call moved {gain} m³, a period of steps moves {want}");
        }
        assert!(calls[0].0 < span, "{label}: the first call came on tick {}, after a whole period", calls[0].0);
        for pair in calls.windows(2) {
            assert_eq!(pair[1].0 - pair[0].0, span, "{label}: calls on ticks {} and {}", pair[0].0, pair[1].0);
        }
        let apart = (b.aquifer_m3 - r.aquifer_m3).abs();
        assert!(apart <= f64::from(every) * per_step * (1.0 + 1e-4), "{label}: the batched seepage stands {apart} m³ off the every-step rule's");
    }
}

/// **The aquifer gives only what it holds.** The table stands at 3 m (porosity 0.01: 0.24 m³
/// in the store) over a lake at 1.5 m, and the floor conducts so freely (k 1000 m²/s) that
/// one period asks hundreds of cubic metres up through each column. The lake may gain at most
/// the 0.24 m³ the store holds, the store never goes negative, and what the lake gains is
/// what the store lost. Defect caught: each column capped at the store as it stood before the
/// call (every column takes the whole store again: the aquifer far below zero).
#[test]
fn reverse_seepage_takes_no_more_than_the_aquifer_holds() {
    let mut w = lake(20, 0.0, 0.5);
    w.config.aquifer_porosity = 0.01;
    let store = 0.01 * 8.0 * 3.0;
    w.aquifer_m3 = store;
    assert!((w.aquifer_head_m() - 3.0).abs() < 1e-12, "fixture: the table stands at 3 m");
    w.config.lake_drain_m2_per_s = 1e3;
    let (lake0, aquifer0) = outlet_until_seepage(&mut w, 20);
    let gained = free_m3(&w) - lake0;
    let lost = aquifer0 - w.aquifer_m3;
    assert!(w.aquifer_m3 >= -1e-15, "the aquifer went to {} m³", w.aquifer_m3);
    assert!(gained <= store + 1e-12, "the lake gained {gained} m³ from a store of {store}");
    // The heads meet before the store is empty: the lake rises x / 8 while the table falls
    // x / 0.08, so 1.5 + x / 8 = 3 - x / 0.08 at x = 1.5 / 12.625 = 0.118812 m³. A floor this
    // free reaches that meeting within the period, and may not pass it (the heads never cross).
    let meet = 1.5 / 12.625;
    assert!(gained <= meet + 1e-9, "the lake gained {gained} m³, past the {meet} at which the heads meet");
    assert!(gained > 0.9 * meet, "fixture: the store pushed up to the meeting (gained {gained} of {meet})");
    assert!((gained - lost).abs() <= 1e-12, "lake gained {gained}, aquifer lost {lost}");
    assert!(w.free.iter().all(|&f| (0.0..=1.0).contains(&f)), "a fill outside a cell");
}

/// **Per call, the water the lake loses is the water the aquifer gains, both ways at once.**
/// Four columns stand at 2.5 m (a full cell and half of the next) and four at 1.2 m, under a
/// table at 2.0 m: in one call the high columns seep down and the low ones are pushed up. No
/// column is emptied and the store is not exhausted (k 0.5 m²/s over a 1 s period moves
/// tenths of a cubic metre), so the books close to rounding. Defects caught: the receipts of
/// one direction dropped or counted twice when they are summed before the store is settled.
#[test]
fn a_call_conserves_between_lake_and_aquifer_with_flow_both_ways() {
    let mut w = lake(20, 0.0, 0.0);
    for z in 0..2 {
        for x in 0..4u32 {
            let i = w.config.index(i64::from(x), FLOOR_Y, z);
            if x < 2 {
                super::add_free(&mut w, i, 1.0);
                let above = w.config.index(i64::from(x), FLOOR_Y + 1, z);
                super::add_free(&mut w, above, 0.5);
            } else {
                super::add_free(&mut w, i, 0.2);
            }
        }
    }
    w.aquifer_m3 = 0.35 * 8.0 * 2.0;
    w.config.lake_drain_m2_per_s = 0.5;
    let total0 = free_m3(&w) + w.aquifer_m3;
    let (lake0, _) = outlet_until_seepage(&mut w, 20);
    // By hand, at the heads as the period begins: share 0.5 / 8 per column; down 4 x 0.0625
    // x 0.5 = 0.125, up 4 x 0.0625 x 0.8 = 0.2, a net gain of 0.075 m³ a second. The heads
    // relax toward each other through the period (the table falls as it gives), so the period
    // moves somewhat less than that starting rate, never more, and most of it.
    let net = free_m3(&w) - lake0;
    assert!(net <= 0.075 + 1e-9, "the lake's net gain {net} m³, over the starting rate's 0.075");
    assert!(net > 0.8 * 0.075, "the lake's net gain {net} m³, far under the starting rate's 0.075");
    let total = free_m3(&w) + w.aquifer_m3;
    assert!((total - total0).abs() <= 1e-12 * total0, "lake + aquifer {total0} -> {total}");
}

/// **The sill weir runs on every water step, seepage call or not.** An open sill (a cell of
/// its own, refilled to 0.8 before every step as an inflow would) passes the weir's discharge
/// 0.05 x 0.8^1.5 x 1 m³ on every step, the steps that carry the lake's seepage included,
/// while the seepage itself runs once per period. Defects caught: the weir skipped between
/// seepage calls, skipped or batched on them, or the seepage made to run with every weir step.
#[test]
fn the_sill_weir_passes_inflow_on_every_water_step_between_seepage_calls() {
    let every = 5u32;
    let mut w = lake(every, 1e-6, 0.5);
    w.config.outlet_m3_per_s = 10.0;
    w.config.outlet_weir_per_tick = 0.05;
    w.apply(Command::SetOutlet { open: true });
    let sill = (0u32, 3u32, 0u32);
    w.set_outlet_cell(Some(sill));
    let i = w.config.index(i64::from(sill.0), sill.1, sill.2);
    let weir = 0.05 * 0.8f64.powf(1.5) * w.config.voxel_volume();
    let mut seeped = Vec::new();
    for _ in 0..3 * every {
        let need = 0.8 - w.free[i];
        super::add_free(&mut w, i, need);
        let (out0, aquifer0, tick) = (w.ledger.outlet_out, w.aquifer_m3, w.tick);
        outlet(&mut w);
        let passed = w.ledger.outlet_out - out0;
        assert!((passed - weir).abs() < 1e-12, "tick {tick}: the weir passed {passed} m³, a weir at 0.8 passes {weir}");
        if w.aquifer_m3 != aquifer0 {
            seeped.push(tick);
        }
        w.advance_tick();
    }
    assert_eq!(seeped.len(), 3, "seepage calls on ticks {seeped:?} in three periods");
    assert!(seeped.windows(2).all(|p| p[1] - p[0] == u64::from(every)), "seepage calls on ticks {seeped:?}");
}

/// **A save between two seepage calls continues the clock.** The world seeps, steps two more
/// ticks (period 7: between calls), is saved and loaded; the loaded world's next call comes a
/// whole period after the last one before the save (nothing skipped, nothing doubled), moves
/// a period's seepage, and every later call lands where the unbroken world's does.
#[test]
fn a_save_between_two_seepage_calls_continues_with_none_skipped_or_doubled() {
    const K: f64 = 1e-6;
    let every = 7u32;
    let mut a = lake(every, K, 0.5);
    let mut last = None;
    for _ in 0..every {
        let (tick, before) = (a.tick, a.aquifer_m3);
        a.step_with(1);
        if a.aquifer_m3 > before {
            last = Some(tick);
        }
    }
    let last = last.expect("a call in the first period");
    while a.tick <= last + 2 {
        a.step_with(1);
    }
    let mut c = World::load(&a.save()).expect("the save loads");
    let calls = |w: &mut World| {
        let mut out = Vec::new();
        for _ in 0..3 * every {
            let (tick, before) = (w.tick, w.aquifer_m3);
            w.step_with(1);
            if w.aquifer_m3 > before {
                out.push((tick, w.aquifer_m3 - before));
            }
        }
        out
    };
    let (unbroken, loaded) = (calls(&mut a), calls(&mut c));
    assert_eq!(loaded.len(), 3, "calls after the load: {loaded:?}");
    assert_eq!(loaded[0].0, last + u64::from(every), "the last call before the save was tick {last}");
    let period = K * 1.5 * DT * f64::from(every);
    for (&(t, got), &(u, want)) in loaded.iter().zip(&unbroken) {
        assert_eq!(t, u, "the loaded world seeps on tick {t}, the unbroken one on {u}");
        assert!((got / period - 1.0).abs() < 1e-4, "tick {t}: the loaded world moved {got} m³, a period moves {period}");
        assert!((got / want - 1.0).abs() < 1e-9, "tick {t}: loaded {got}, unbroken {want}");
    }
}

/// **A lake that relaxes toward its table within seconds moves per period what the period's
/// steps move.** k 0.8 m²/s (the desk terrarium's, inside the registry's 0.01..1 range) over
/// the fixture's 8 m² lake and 2.8 m³/m aquifer: the head 1.5 m decays with time constant
/// 1 / (0.8 (1/8 + 1/2.8)) = 2.6 s toward the level where the lake has lost 3.11 m³.
/// One second of it moves 3.11 (1 - e^(-1/2.6)) = 1.00 m³ exactly, and the every-step rule's
/// twenty 0.05 s steps 1.004 m³ (within 1 % of exact, worked by hand). The batched call must
/// move what those twenty steps move within 2 % (the every-step rule's own error twice over),
/// and must not carry the lake past the table it drains into. Defect caught: one step of the
/// whole period at the head frozen at its start ("the same per-step amount, applied less
/// often"), which moves k x 1.5 x 1 s = 1.2 m³, a fifth too much, and past equilibrium once
/// the period exceeds the time constant.
#[test]
fn a_fast_relaxing_lake_moves_per_period_what_the_periods_steps_move() {
    const K: f64 = 0.8;
    let every = 20u32;
    let mut batched = lake(every, K, 0.5);
    let mut steps = lake(1, K, 0.5);
    let (lake0, _) = outlet_until_seepage(&mut batched, u64::from(every));
    let moved = lake0 - free_m3(&batched);
    let lake1 = free_m3(&steps);
    outlet_over(&mut steps, every);
    let reference = lake1 - free_m3(&steps);
    let tau = 1.0 / (K * (1.0 / 8.0 + 1.0 / 2.8));
    let exact = 1.5 / (1.0 / 8.0 + 1.0 / 2.8) * (1.0 - (-(f64::from(every) * DT) / tau).exp());
    assert!((reference / exact - 1.0).abs() < 0.01, "fixture: twenty steps moved {reference} m³, exactly {exact}");
    println!("one period: batched {moved:.4} m³, twenty steps {reference:.4} m³, exact {exact:.4} m³");
    let surface = (f64::from(FLOOR_Y) + batched.free[batched.config.index(0, FLOOR_Y, 0)]) * batched.config.voxel_m;
    assert!(surface >= batched.aquifer_head_m() - 1e-12, "the lake ({surface} m) ended under the table it drains into ({} m)", batched.aquifer_head_m());
    assert!((moved / reference - 1.0).abs() < 0.02, "one batched call moved {moved} m³; the period's twenty steps move {reference} m³ (exact {exact})");
}
