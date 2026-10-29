//! **BW-STARVE-FIX, independent checks: the webmodel's growth floor is a young body's, as
//! the sim's is.** `laws::grow` and `laws::hunger` on hand-worked cases (the same rule the
//! sim's own checks in `step/maintenance/growth_floor_indep_tests.rs` are worked from), and
//! one law anchor against the sim itself: an adult that shrank under `body_max` with its
//! reserve under the floor regrows in both, by the same amount.

use super::*;

/// A body of 2.0 with `reserve_cap` 0.5 (cap 1.0, so fullness is the reserve), `body_max`
/// 10, floor 0.5 and rate 0.1 / s, all set here.
fn species(birth_body: f64) -> cubarium_voxel_fauna::SpeciesConfig {
    let mut sc = FaunaConfig::default().founder(Founder::Blind).core;
    sc.body_max = 10.0;
    sc.birth_body = birth_body;
    sc.reserve_cap = 0.5;
    sc.growth_reserve_floor = 0.5;
    sc.growth_max_per_s = 0.1;
    sc
}

/// Over `dt` = 1 s: young (floor 0.5) builds 0.1·clamp((fullness − 0.5)/0.5, 0, 1) and
/// reads hunger 1 − (reserve − 0.5)⁺; any other body builds 0.1·fullness and reads
/// 1 − reserve.
#[test]
fn the_models_growth_floor_holds_for_young_bodies_only() {
    for (what, birth, reserve, built, hunger) in [
        ("adult at birth_body, below floor", 2.0, 0.3, 0.03, 0.7),
        ("shrunken adult, below floor", 1.5, 0.3, 0.03, 0.7),
        ("shrunken adult, at floor", 1.5, 0.5, 0.05, 0.5),
        ("shrunken adult, above floor", 1.5, 0.8, 0.08, 0.2),
        ("young, below floor", 5.0, 0.3, 0.0, 1.0),
        ("young, at floor", 5.0, 0.5, 0.0, 1.0),
        ("young, above floor", 5.0, 0.8, 0.06, 0.7),
    ] {
        let sc = species(birth);
        let mut b = Body { body: 2.0, reserve, ..Body::default() };
        let got_hunger = laws::hunger(&sc, &b);
        assert!((got_hunger - hunger).abs() < 1e-12, "{what}: hunger {got_hunger}, want {hunger}");
        let organic = b.organic();
        let got = laws::grow(&sc, &mut b, 1.0);
        assert!((got - built).abs() < 1e-12, "{what}: built {got}, want {built}");
        assert!((b.body - 2.0 - built).abs() < 1e-12 && (b.organic() - organic).abs() < 1e-12, "{what}: out of the reserve");
    }
}

/// **Law anchor: a shrunken adult under its floor regrows as the sim's does.** A litter
/// eater at three quarters of `body_max` (over its `birth_body`, half of it) with a
/// reserve at a fifth of its cap and a floor of 0.9 set here: the sim builds structure in
/// 300 ticks (it would build none until near full were the floor held), and the model
/// from the same start builds the same within the existing anchors' 5 %.
#[test]
fn a_shrunken_adult_below_the_floor_regrows_in_the_model_as_in_the_sim() {
    let mut cfg = FaunaConfig::default();
    let f = Founder::Blind;
    {
        let sc = &mut cfg.founders[f.index()].core;
        sc.growth_reserve_floor = 0.9;
        sc.birth_body = 0.5 * sc.body_max;
    }
    let stores = StartingStores { body: 0.75, reserve: 0.2 };
    let ticks = 300;
    let s = sim_run(&cfg, f, stores, ticks);
    let sc = cfg.founder(f).core;
    assert!(s.start.0 >= sc.birth_body && s.start.0 < sc.body_max, "fixture: an adult under body_max ({})", s.start.0);
    assert!(s.start.1 < 0.9 * sc.reserve_of(s.start.0), "fixture: its reserve under the floor");
    assert!(s.growth > 0.0, "the sim's adult regrows under the floor");
    let (m, b) = model_run(&cfg, f, s.start, ticks);
    let l = &m.ledger[f.index()];
    assert!(close(l.flows.growth, s.growth, 0.05), "growth model {} sim {}", l.flows.growth, s.growth);
    assert!(close(b.body, s.end_body, 0.01), "body model {} sim {}", b.body, s.end_body);
}
