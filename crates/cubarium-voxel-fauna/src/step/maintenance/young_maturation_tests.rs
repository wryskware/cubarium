//! YOUNG-GROWTH-2: a fed young's time to breeding size follows the gut-limited budget.
//!
//! A young body whose stomach is held at a fixed fill pays upkeep, digests and grows each
//! tick (the maintenance, digestion and growth steps, in step order). With growth itself
//! never binding, its income per unit of body at size `x = body / body_max` is
//! `a · u · x^(e − 1)`, where `a` is the gut ceiling over upkeep times the fill and `e` the
//! gut's mass exponent, and each unit of structure carries `1 + floor · reserve_cap` of it
//! (the growth buffer grows with the cap). So, with `y = x^(1 − e)`:
//! `dy/dt = (1 − e) · u / (1 + floor · rc) · (a − y)`, and the time from `x0` to `xb` is
//! `(1 + φ) / ((1 − e) u) · ln((a − y0) / (a − yb))` (for `e = 1`,
//! `(1 + φ) ln(xb / x0) / (u (a − 1))`). These are the levers the young-growth budget
//! moves: the floor and the exponent. The knobs are the fixture's own, not the presets'.

use super::{digest, grow, maintenance};
use crate::step::predation_fixture::{animal, animal_mut, clock_off, introduce};
use crate::{Fauna, FaunaConfig, Food, Founder, StartingStores, DT};
use cubarium_voxel_flora::Taken;

const LINEAGE: Founder = Founder::Blind;
const BODY_MAX: f64 = 1.0;
const HATCH: f64 = 0.12;
const ADULT: f64 = 0.4;
const RESERVE_CAP: f64 = 0.5;
/// Upkeep per unit of body per second: fast, so a maturation takes minutes of fixture time.
const UPKEEP: f64 = 1.0e-3;
/// The gut ceiling at `body_max` over upkeep (the shipped lineages' 7).
const CEILING: f64 = 7.0;
const YIELD: f64 = 0.5;
const STOMACH_K: f64 = 0.2;

/// A young of `HATCH` holding exactly its growth buffer, under `floor` and `exponent`.
fn young(floor: f64, exponent: f64) -> (Fauna, u64) {
    let mut config = FaunaConfig::default();
    let p = &mut config.founders[LINEAGE.index()];
    p.core.body_min = 0.01;
    p.core.body_max = BODY_MAX;
    p.core.birth_body = ADULT;
    p.core.reserve_cap = RESERVE_CAP;
    p.core.maintenance_per_s = UPKEEP;
    // Growth itself never binds: the reserve above the buffer is built within a tick.
    p.core.growth_max_per_s = 1.0e3;
    p.core.growth_reserve_floor = floor;
    // No mineral budget: the yield binds every bite.
    p.core.n_tissue = 0.0;
    p.yield_by_food = [YIELD; Food::COUNT];
    p.gut.mass_exponent = exponent;
    p.gut.stomach_k = STOMACH_K;
    // A full stomach yields CEILING × upkeep per unit of body at body_max.
    p.gut.digestion_s = [STOMACH_K * YIELD / (CEILING * UPKEEP); Food::COUNT];
    let mut fauna = Fauna::new(config);
    let world = clock_off(41);
    let id = introduce(
        &mut fauna,
        &world,
        LINEAGE,
        StartingStores {
            body: HATCH / BODY_MAX,
            reserve: 0.0,
        },
    );
    {
        let mut a = animal_mut(&mut fauna, id);
        a.body = HATCH;
        a.reserve = floor * RESERVE_CAP * HATCH;
        a.fuel = 0.0;
    }
    (fauna, id)
}

/// Seconds until the young reaches `ADULT`, its stomach held at `fill` of capacity.
fn maturation_s(floor: f64, exponent: f64, fill: f64) -> f64 {
    let (mut fauna, id) = young(floor, exponent);
    let k = fauna.config.founder(LINEAGE).gut.stomach_k;
    for tick in 1..=2_000_000u64 {
        {
            let mut a = animal_mut(&mut fauna, id);
            let organic = fill * k * a.body;
            a.stomach.pools[Food::Litter.index()] = Taken {
                organic,
                mineral: 0.0,
                energy: 2.0 * organic,
            };
        }
        fauna.with_bodies(|core, bodies| {
            maintenance(core, bodies, 1);
            digest(core, bodies, 1);
            grow(core, bodies, 1);
        });
        if animal(&fauna, id).body >= ADULT {
            return tick as f64 * DT;
        }
    }
    panic!("floor {floor} exponent {exponent} fill {fill}: never reached {ADULT}");
}

/// The budget's closed form (module docs), seconds.
fn budget_s(floor: f64, exponent: f64, fill: f64) -> f64 {
    let a = CEILING * fill;
    let carry = 1.0 + floor * RESERVE_CAP;
    let (x0, xb) = (HATCH / BODY_MAX, ADULT / BODY_MAX);
    if exponent == 1.0 {
        return carry * (xb / x0).ln() / (UPKEEP * (a - 1.0));
    }
    let w = 1.0 - exponent;
    let (y0, yb) = (x0.powf(w), xb.powf(w));
    carry / (w * UPKEEP) * ((a - y0) / (a - yb)).ln()
}

#[test]
fn a_fed_young_reaches_breeding_size_on_the_gut_limited_budget() {
    // Two per cent: whole ticks, and the few ticks' lag of the reserve behind its buffer.
    for (floor, exponent, fill) in [
        (0.0, 1.0, 1.0),
        (0.5, 0.75, 1.0),
        (0.5, 0.75, 0.6),
        (0.25, 0.75, 1.0),
        (0.25, 0.5, 1.0),
        (0.25, 0.5, 0.6),
    ] {
        let got = maturation_s(floor, exponent, fill);
        let want = budget_s(floor, exponent, fill);
        assert!(
            (got / want - 1.0).abs() < 0.02,
            "floor {floor} exponent {exponent} fill {fill}: matured in {got:.1} s, budget {want:.1} s"
        );
    }
}

#[test]
fn a_lower_buffer_and_a_faster_young_gut_each_shorten_the_young_stage() {
    let today = maturation_s(0.5, 0.75, 0.9);
    let buffer = maturation_s(0.25, 0.75, 0.9);
    let gut = maturation_s(0.5, 0.5, 0.9);
    let both = maturation_s(0.25, 0.5, 0.9);
    assert!(
        buffer < today && gut < today,
        "today {today}, lower buffer {buffer}, faster gut {gut}"
    );
    assert!(
        both < buffer && both < gut,
        "both {both}, lower buffer {buffer}, faster gut {gut}"
    );
    // The buffer only changes what a unit of structure carries: the growth phases scale by
    // (1 + 0.25 rc) / (1 + 0.5 rc).
    let carry = (1.0 + 0.25 * RESERVE_CAP) / (1.0 + 0.5 * RESERVE_CAP);
    assert!(
        (buffer / today / carry - 1.0).abs() < 0.02,
        "ratio {} against {carry}",
        buffer / today
    );
}
