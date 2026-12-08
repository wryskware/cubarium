// Independent expectations from the 2026-10-26 juvenile growth brief.
// Only these three stages run: no controller, upkeep, feeding world or long simulation.
use super::super::{digest, grow, gut_bite};
use crate::{DT, Fauna, FaunaConfig, Food, Founder, Species};
use cubarium_voxel_flora::{Site, Taken};

const LINEAGE: Founder = Founder::Blind;

fn close(actual: f64, expected: f64) {
    let tolerance = 1e-11 * expected.abs().max(1e-20);
    assert!(
        actual.is_finite() && (actual - expected).abs() <= tolerance,
        "actual {actual:.17e}, expected {expected:.17e}, tolerance {tolerance:.3e}"
    );
}

// All ecological inputs relevant to these stages are explicit, including both knobs.
fn body(floor: f64, exponent: f64, structure: f64, reserve: f64, growth_per_tick: f64) -> Fauna {
    let mut config = FaunaConfig::default();
    let p = &mut config.founders[LINEAGE.index()];
    p.core.body_min = 1e-14;
    p.core.body_max = 8.0;
    p.core.birth_body = 6.0;
    p.core.reserve_cap = 2.0;
    p.core.growth_reserve_floor = floor;
    p.core.growth_max_per_s = growth_per_tick / DT;
    p.core.bite_half_stock = 0.0;
    p.gut.mass_exponent = exponent;
    p.gut.stomach_k = 0.5;
    p.gut.bite_per_body_s = 0.0001;
    p.gut.digestion_s = [256.0 * DT; Food::COUNT];
    p.bite_spill_fraction = 0.0;
    p.yield_by_food = [0.5; Food::COUNT];
    p.protein_digestibility = [1.0; Food::COUNT];
    let mut fauna = Fauna::new(config);
    let world = crate::testpass3_support::plain(8, 8, 8);
    assert!(fauna.introduce_body(
        &world,
        Site { x: 4, y: 2, z: 4 },
        Species::Frondgrazer,
        Some(LINEAGE),
        structure,
        Some(reserve.min(2.0 * structure)),
        0.0
    ));
    let id = fauna.animals()[0].id;
    let mut a = fauna.body_mut(id);
    a.reserve = reserve;
    a.stomach.pools = [Taken::default(); Food::COUNT];
    a.eating = true;
    drop(a);
    fauna
}

fn grow_once(fauna: &mut Fauna) {
    fauna.with_bodies(|core, bodies| {
        grow(core, bodies, 1);
    });
}

#[test]
fn growth_rate_follows_the_fraction_above_the_floor() {
    for floor in [0.25, 0.5, 0.8] {
        for fullness in [0.0_f64, 0.2, 0.25, 0.5, 0.625, 0.75, 1.0, 1.25] {
            let mut fauna = body(floor, 0.75, 2.0, 4.0 * fullness, 0.04);
            let expected = 0.04 * ((fullness.min(1.0) - floor) / (1.0 - floor)).clamp(0.0, 1.0);
            grow_once(&mut fauna);
            close(fauna.animals()[0].body, 2.0 + expected);
            close(fauna.animals()[0].reserve, 4.0 * fullness - expected);
        }
    }
}

#[test]
fn the_floor_binds_against_capacity_after_growth() {
    for floor in [0.25, 0.5, 0.75] {
        let mut fauna = body(floor, 0.75, 2.0, 3.75, 100.0);
        grow_once(&mut fauna);
        let a = &fauna.animals()[0];
        assert!(a.body > 2.0, "the available surplus must build structure");
        // A deliberately abundant rate must spend all and only the available surplus.
        close(a.reserve, floor * 2.0 * a.body);
        close(a.body + a.reserve, 5.75);
    }
}

#[test]
fn reserves_at_or_below_the_floor_do_not_build() {
    for reserve in [0.0, 0.6, 1.99, 2.0] {
        let mut fauna = body(0.5, 0.75, 2.0, reserve, 100.0);
        let ledger = **fauna.ledger;
        grow_once(&mut fauna);
        assert_eq!(fauna.animals()[0].body, 2.0);
        assert_eq!(fauna.animals()[0].reserve, reserve);
        assert_eq!(**fauna.ledger, ledger);
    }
}

#[test]
fn zero_floor_matches_the_legacy_fullness_rule() {
    for (structure, reserve, brood, allowance) in [
        (2.0, 0.0, 0.0, 0.25),
        (2.0, 1.2, 0.0, 0.25),
        (2.0, 4.0, 0.0, 0.25),
        (2.0, 6.0, 0.0, 0.25),
        (2.0, 1.0, 0.0, 20.0),
        (7.9, 15.8, 0.0, 2.0),
        (2.0, 2.0, 1.75, 2.0),
    ] {
        let mut fauna = body(0.0, 0.75, structure, reserve, allowance);
        let id = fauna.animals()[0].id;
        fauna.body_mut(id).reproduction.brood = brood;
        // The pre-floor rule, including its independent reserve, brood and adult bounds.
        let expected = (allowance * (reserve / (2.0 * structure)).min(1.0))
            .min(8.0 - structure)
            .min(reserve - brood);
        grow_once(&mut fauna);
        assert_eq!(fauna.animals()[0].body, structure + expected);
        assert_eq!(fauna.animals()[0].reserve, reserve - expected);
    }
}

#[test]
fn unit_floor_disables_growth_even_with_excess_reserve() {
    for reserve in [0.0, 2.0, 4.0, 6.0] {
        let mut fauna = body(1.0, 0.75, 2.0, reserve, 100.0);
        let ledger = **fauna.ledger;
        grow_once(&mut fauna);
        assert_eq!(fauna.animals()[0].body, 2.0);
        assert_eq!(fauna.animals()[0].reserve, reserve);
        assert_eq!(**fauna.ledger, ledger);
    }
}

#[test]
fn zero_capacity_keeps_growth_finite_and_bounded_by_reserve() {
    for floor in [0.0, 0.5, 1.0] {
        for reserve in [0.0, 0.75] {
            let mut fauna = body(floor, 0.75, 2.0, reserve, 100.0);
            fauna.config_mut().founders[LINEAGE.index()]
                .core
                .reserve_cap = 0.0;
            grow_once(&mut fauna);
            let a = &fauna.animals()[0];
            assert!(a.body.is_finite() && a.reserve.is_finite());
            assert!(a.body >= 2.0 && a.body <= 2.0 + reserve);
            assert!(a.reserve >= 0.0);
            close(a.body + a.reserve, 2.0 + reserve);
            if reserve == 0.0 || floor == 1.0 {
                assert_eq!(a.body, 2.0);
                assert_eq!(a.reserve, reserve);
            }
        }
    }
}

#[test]
fn brood_and_floor_overlap_and_each_can_limit_growth() {
    // Six total organic units; at floor 1/2 and reserve cap 2, the unconstrained
    // endpoint is three structure plus three reserve. A brood of 3.5 binds first.
    for (brood, expected_body) in [(0.0, 3.0), (1.0, 3.0), (3.5, 2.5), (4.0, 2.0)] {
        let mut fauna = body(0.5, 0.75, 2.0, 4.0, 100.0);
        let id = fauna.animals()[0].id;
        fauna.body_mut(id).reproduction.brood = brood;
        grow_once(&mut fauna);
        let a = &fauna.animals()[0];
        close(a.body, expected_body);
        close(a.body + a.reserve, 6.0);
        assert_eq!(a.reproduction.brood, brood);
        assert!(a.reserve >= brood);
        assert!(a.reserve >= 0.5 * 2.0 * a.body);
    }
}

#[test]
fn growth_stops_at_the_adult_size() {
    for floor in [0.0, 0.5] {
        for structure in [7.9, 8.0] {
            let reserve = 2.0 * structure;
            let mut fauna = body(floor, 0.75, structure, reserve, 100.0);
            grow_once(&mut fauna);
            let a = &fauna.animals()[0];
            assert_eq!(a.body, 8.0);
            close(a.body + a.reserve, structure + reserve);
            assert!(a.reserve >= floor * 2.0 * a.body);
        }
    }
}

#[test]
fn growth_only_relabels_reserve_and_leaves_flux_ledgers_unchanged() {
    let mut fauna = body(0.5, 0.75, 2.0, 3.5, 0.25);
    let id = fauna.animals()[0].id;
    {
        let mut a = fauna.body_mut(id);
        a.mineral = 0.73;
        a.energy = 17.0;
        a.fuel = 0.12;
        a.fuel_energy = 1.9;
        a.n_pool = 0.07;
        a.gut = Taken {
            organic: 0.11,
            mineral: 0.03,
            energy: 0.9,
        };
        a.bowel = Taken {
            organic: 0.05,
            mineral: 0.01,
            energy: 0.6,
        };
        a.stomach.pools[Food::Litter.index()] = Taken {
            organic: 0.2,
            mineral: 0.04,
            energy: 1.5,
        };
    }
    let before = fauna.animals()[0].clone();
    let mut expected_ledger = **fauna.ledger;
    grow_once(&mut fauna);
    let after = &fauna.animals()[0];
    let built = after.body - before.body;
    assert!(built > 0.0);
    close(before.reserve - after.reserve, built);
    close(after.body + after.reserve, before.body + before.reserve);
    assert_eq!(after.mineral, before.mineral);
    assert_eq!(after.energy, before.energy);
    assert_eq!(after.fuel, before.fuel);
    assert_eq!(after.fuel_energy, before.fuel_energy);
    assert_eq!(after.n_pool, before.n_pool);
    assert_eq!(after.gut, before.gut);
    assert_eq!(after.bowel, before.bowel);
    assert_eq!(after.stomach.pools, before.stomach.pools);
    // Only the diagnostic counter is allowed to change, never any matter/energy flux.
    expected_ledger.growth_by_founder[LINEAGE.index()] += built;
    assert_eq!(**fauna.ledger, expected_ledger);
}

// Full-stomach digestion and an unconstrained bite from an empty stomach. Measure
// actual stage results, rather than asking throughput_factor for the expected ratio.
fn intake(exponent: f64, structure: f64) -> (f64, f64) {
    let mut fauna = body(0.5, exponent, structure, 0.0, 0.0);
    let phys = *fauna.config.founder(LINEAGE);
    let bite = gut_bite(&fauna.animals()[0], &phys, Food::Litter, 1.0, 1.0, 10.0);
    let capacity = 0.5 * structure;
    let id = fauna.animals()[0].id;
    fauna.body_mut(id).stomach.pools[Food::Litter.index()] = Taken {
        organic: capacity,
        mineral: capacity,
        energy: 2.0 * capacity,
    };
    fauna.with_bodies(|core, bodies| digest(core, bodies, 1));
    let digested = capacity - fauna.animals()[0].stomach.organic();
    close(fauna.ledger.digested.organic, digested);
    (bite, digested)
}

#[test]
fn adults_have_identical_bites_and_digestion_at_every_exponent() {
    let baseline = intake(1.0, 8.0);
    close(baseline.0, 0.0001 * 8.0);
    close(baseline.1, 0.5 * 8.0 / 256.0);
    for exponent in [0.5, 0.75, 0.9] {
        assert_eq!(intake(exponent, 8.0), baseline);
    }
}

#[test]
fn juveniles_follow_the_configured_body_power_for_bites_and_digestion() {
    for exponent in [0.6, 0.75, 1.0] {
        let adult = intake(exponent, 8.0);
        for fraction in [1.0_f64 / 16.0, 1.0 / 256.0, 1.0 / 65536.0] {
            let young_body = 8.0 * fraction;
            let young = intake(exponent, young_body);
            let isometric = intake(1.0, young_body);
            for (young_rate, adult_rate, linear_rate) in [
                (young.0, adult.0, isometric.0),
                (young.1, adult.1, isometric.1),
            ] {
                close(young_rate / adult_rate, fraction.powf(exponent));
                close(young_rate / linear_rate, fraction.powf(exponent - 1.0));
                assert!(young_rate < adult_rate);
                if exponent < 1.0 {
                    assert!(young_rate / young_body > adult_rate / 8.0);
                    assert!(young_rate > linear_rate);
                }
            }
        }
    }
}

#[test]
fn tiny_newborn_bites_respect_total_stomach_room() {
    for exponent in [0.6, 0.75, 1.0] {
        let structure = 8.0 / 65536.0;
        let mut fauna = body(0.5, exponent, structure, 0.0, 0.0);
        let id = fauna.animals()[0].id;
        let capacity = 0.5 * structure;
        for fill in [0.0, 0.75, 1.0] {
            let held = fill * capacity;
            {
                let mut a = fauna.body_mut(id);
                a.stomach.pools[Food::Litter.index()].organic = held / 2.0;
                a.stomach.pools[Food::Fruit.index()].organic = held / 2.0;
            }
            for spill in [0.0, 0.25] {
                let mut phys = *fauna.config.founder(LINEAGE);
                phys.bite_spill_fraction = spill;
                let a = &fauna.animals()[0];
                let bite = gut_bite(a, &phys, Food::Litter, 1e8, 1.0, 10.0);
                close(bite * (1.0 - spill), capacity - held);
                assert!(held + bite * (1.0 - spill) <= capacity);
            }
        }
    }
}

#[test]
fn extreme_newborn_digestion_never_withdraws_more_than_held() {
    let structure = 8e-12;
    let (_, digested) = intake(0.75, structure);
    // tau is now shorter than a tick: only the full stomach can be withdrawn.
    close(digested, 0.5 * structure);
}
