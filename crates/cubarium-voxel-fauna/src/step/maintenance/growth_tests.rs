//! Explicit budgets: growth reserves, brood overlap, and size-scaled intake.

use super::{digest, grow, gut_bite};
use crate::step::predation_fixture::{animal, animal_mut, clock_off, introduce};
use crate::{Fauna, FaunaConfig, Food, Founder, StartingStores, DT};
use cubarium_voxel_flora::Taken;

const LINEAGE: Founder = Founder::Blind;

fn fixture(floor: f64, reserve: f64, brood: f64, rate: f64, max: f64) -> (Fauna, u64) {
    fixture_born(floor, reserve, brood, rate, max, max)
}

/// [`fixture`] with its `birth_body` (the body of 2.0 is young below it, adult at or
/// over it).
fn fixture_born(floor: f64, reserve: f64, brood: f64, rate: f64, max: f64, birth: f64) -> (Fauna, u64) {
    let mut config = FaunaConfig::default();
    let p = &mut config.founders[LINEAGE.index()];
    p.core.body_min = 0.1;
    p.core.body_max = max;
    p.core.birth_body = birth;
    p.core.birth_cost = 0.2;
    p.core.reproduction.egg_organic = 0.2;
    p.core.reserve_cap = 0.5;
    p.core.growth_max_per_s = rate;
    p.core.growth_reserve_floor = floor;
    p.gut.mass_exponent = 1.0;
    let mut fauna = Fauna::new(config);
    let world = clock_off(97);
    let id = introduce(
        &mut fauna,
        &world,
        LINEAGE,
        StartingStores {
            body: 2.0 / max,
            reserve: 0.0,
        },
    );
    {
        let mut a = animal_mut(&mut fauna, id);
        a.body = 2.0;
        a.reserve = reserve;
        a.reproduction.brood = brood;
    }
    (fauna, id)
}

fn one_growth(fauna: &mut Fauna) {
    fauna.with_bodies(|core, bodies| {
        grow(core, bodies, 1);
    });
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-12, "got {got}, want {want}");
}

#[test]
fn zero_floor_is_the_old_growth_rule_with_rate_room_and_brood_limits() {
    // Each case activates a different old limit; over-cap endowments retain the old
    // fullness clamp. These numbers belong to the fixture, not the live presets.
    for (reserve, brood, rate, max) in [
        (0.8, 0.0, 0.1, 10.0),
        (1.6, 0.2, 0.1, 10.0),
        (0.8, 0.0, 100.0 / DT, 2.1),
        (0.8, 0.7, 100.0 / DT, 10.0),
    ] {
        let (mut fauna, id) = fixture(0.0, reserve, brood, rate, max);
        let before = animal(&fauna, id);
        let cap = fauna.config.founder(LINEAGE).core.reserve_of(before.body);
        let old = (rate * DT * (reserve / cap).min(1.0))
            .min(max - before.body)
            .min(reserve - brood);
        one_growth(&mut fauna);
        let after = animal(&fauna, id);
        close(after.body - before.body, old);
        close(after.reserve, reserve - old);
        close(after.body + after.reserve, before.body + before.reserve);
        close(after.mineral, before.mineral);
        close(after.energy, before.energy);
    }
}

#[test]
fn growth_stalls_at_or_below_the_floor_and_resumes_above_it() {
    let floor = 0.4;
    for reserve in [0.2, 0.4] {
        let (mut fauna, id) = fixture(floor, reserve, 0.0, 0.1, 10.0);
        let before = animal(&fauna, id);
        one_growth(&mut fauna);
        let stalled = animal(&fauna, id);
        close(stalled.body, before.body);
        close(stalled.reserve, before.reserve);
        animal_mut(&mut fauna, id).reserve = 0.7;
        one_growth(&mut fauna);
        let resumed = animal(&fauna, id);
        let expected = 0.1 * DT * ((0.7 - floor) / (1.0 - floor));
        close(resumed.body - before.body, expected);
        assert!(
            resumed.reserve >= floor * fauna.config.founder(LINEAGE).core.reserve_of(resumed.body)
        );
    }
}

#[test]
fn growth_preserves_the_final_bodys_buffer_and_overlaps_it_with_brood() {
    let floor = 0.5;
    // A brood inside the buffer adds no separate hold; a larger brood remains held.
    for brood in [0.0, 0.2, 0.75] {
        let (mut fauna, id) = fixture(floor, 0.9, brood, 100.0 / DT, 10.0);
        let before = animal(&fauna, id);
        one_growth(&mut fauna);
        let after = animal(&fauna, id);
        let final_floor = floor * fauna.config.founder(LINEAGE).core.reserve_of(after.body);
        assert!(after.reserve + 1e-12 >= final_floor);
        assert!(after.reserve + 1e-12 >= brood);
        let built = if brood > final_floor {
            before.reserve - brood
        } else {
            (before.reserve - floor) / (1.0 + floor * 0.5)
        };
        close(after.body - before.body, built);
        close(after.body + after.reserve, before.body + before.reserve);
        // A second tick cannot nibble through either hold.
        one_growth(&mut fauna);
        close(animal(&fauna, id).reserve, after.reserve);
    }
}

#[test]
fn a_floor_of_one_disables_growth_even_with_an_over_cap_endowment() {
    let (mut fauna, id) = fixture(1.0, 2.0, 0.0, 100.0 / DT, 10.0);
    let before = animal(&fauna, id);
    one_growth(&mut fauna);
    let after = animal(&fauna, id);
    close(after.body, before.body);
    close(after.reserve, before.reserve);
}

fn intake(body: f64, exponent: f64) -> (f64, f64) {
    let (mut fauna, id) = fixture(0.0, 0.0, 0.0, 0.0, 10.0);
    let p = &mut fauna.config_mut().founders[LINEAGE.index()];
    p.gut.mass_exponent = exponent;
    p.gut.stomach_k = 0.2;
    p.gut.bite_per_body_s = 0.01;
    p.gut.digestion_s = [4.0; Food::COUNT];
    p.core.bite_half_stock = 0.0;
    p.bite_spill_fraction = 0.0;
    let phys = *p;
    {
        let mut a = animal_mut(&mut fauna, id);
        a.body = body;
        a.eating = true;
    }
    let bite = gut_bite(&animal(&fauna, id), &phys, Food::Litter, DT, 1.0, 1e6);
    let organic = 0.5 * phys.gut.capacity(body);
    animal_mut(&mut fauna, id).stomach.pools[Food::Litter.index()] = Taken {
        organic,
        mineral: organic,
        energy: 2.0 * organic,
    };
    fauna.with_bodies(|core, bodies| digest(core, bodies, 1));
    (bite, fauna.ledger.digested_by_founder[LINEAGE.index()])
}

#[test]
fn three_quarter_exponent_keeps_adult_intake_and_increases_half_size_intake_per_body() {
    let adult_old = intake(10.0, 1.0);
    let adult_new = intake(10.0, 0.75);
    close(adult_new.0, adult_old.0);
    close(adult_new.1, adult_old.1);
    let half_old = intake(5.0, 1.0);
    let half_new = intake(5.0, 0.75);
    assert!(half_new.0 / 5.0 > half_old.0 / 5.0);
    assert!(half_new.1 / 5.0 > half_old.1 / 5.0);
    assert!(half_new.0 / 5.0 > adult_new.0 / 10.0);
    assert!(half_new.1 / 5.0 > adult_new.1 / 10.0);
    // Sublinear total intake still gives the half-size body a smaller absolute meal.
    assert!(half_new.0 < adult_new.0);
    assert!(half_new.1 < adult_new.1);
}

// BW-STARVE-FIX's independent checks: the floor is a young body's.
#[path = "growth_floor_indep_tests.rs"]
mod growth_floor_indep;

// Independently authored checks; expectations come from the juvenile growth brief.
mod independent_juvenile {
    include!("independent_juvenile_tests.rs");
}

/// YOUNG-GROWTH: hunger reads the reserve above what a body holds back. A young body
/// (the fixture's body 2 under its birth_body 10, cap 1) at its floor reads empty, at a
/// full reserve half sated; the brood and the floor overlap (the larger holds); a body at
/// its birth_body keeps the old reading, as does a floor of zero.
#[test]
fn the_growth_buffer_does_not_sate_a_young_body() {
    use super::hunger;
    for (floor, reserve, brood, adult, want) in [
        (0.5, 0.5, 0.0, false, 1.0),
        (0.5, 1.0, 0.0, false, 0.5),
        (0.5, 0.75, 0.0, false, 0.75),
        (0.5, 0.8, 0.7, false, 0.9),
        (0.5, 0.8, 0.2, false, 0.7),
        (0.0, 0.5, 0.0, false, 0.5),
        (0.5, 0.5, 0.0, true, 0.5),
        (0.5, 0.2, 0.0, false, 1.0),
    ] {
        let (fauna, id) = fixture(floor, reserve, brood, 0.1, 10.0);
        let mut sc = fauna.config.founder(LINEAGE).core;
        if adult {
            sc.birth_body = 2.0;
        }
        let a = animal(&fauna, id);
        close(hunger(&a, &sc), want);
    }
}

/// **Only a young body holds the growth floor** (BW-STARVE-FIX; Wrysk 2026-10-26:
/// juveniles keep a buffer). Floor 0.4, a body of 2.0 under `body_max` 10 at a fifth of
/// its reserve cap (reserve 0.2 of cap 1.0): an adult (its `birth_body` 1.0, an adult
/// that shrank) regrows at the floorless rate, `growth_max_per_s · DT · 0.2`; a young
/// one (`birth_body` 10) builds nothing, as below its floor before. Hunger reads the same
/// split: the young's buffer does not sate, the adult's reserve does.
#[test]
fn an_adult_under_body_max_regrows_below_the_floor_and_a_young_holds_it() {
    let (floor, reserve, rate) = (0.4, 0.2, 0.1);
    let (mut adult, a_id) = fixture_born(floor, reserve, 0.0, rate, 10.0, 1.0);
    let (mut young, y_id) = fixture_born(floor, reserve, 0.0, rate, 10.0, 10.0);
    let cap = adult.config.founder(LINEAGE).core.reserve_of(2.0);
    close(cap, 1.0);
    one_growth(&mut adult);
    one_growth(&mut young);
    close(animal(&adult, a_id).body - 2.0, rate * DT * reserve / cap);
    close(animal(&young, y_id).body, 2.0);
    close(animal(&young, y_id).reserve, reserve);
    let sc_a = adult.config.founder(LINEAGE).core;
    let sc_y = young.config.founder(LINEAGE).core;
    assert!(!sc_a.holds_growth_floor(2.0) && sc_y.holds_growth_floor(2.0));
    close(super::hunger(&animal(&young, y_id), &sc_y), 1.0);
    let a = animal(&adult, a_id);
    close(super::hunger(&a, &sc_a), 1.0 - a.reserve / sc_a.reserve_of(a.body));
}
