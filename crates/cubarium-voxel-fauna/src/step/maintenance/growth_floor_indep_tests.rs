//! **BW-STARVE-FIX, independent checks: the growth floor is a young body's** (Wrysk
//! 2026-10-26, design/ecology-balance.md, "Meals, reserves, growth and healing":
//! juveniles keep a buffer). A body under `birth_body`
//! and `body_max` holds `growth_reserve_floor` of its reserve back from growth, and that
//! buffer does not sate it; any other body grows from its whole reserve at the rate its
//! fullness gives, and its whole reserve sates it.
//!
//! The parent fixture: a body of 2.0, `reserve_cap` 0.5 (so a cap of 1.0 and fullness is
//! the reserve), `body_max` 10, no brood. Floor 0.5 and rate 0.1 / s are this file's, set
//! explicitly. Expectations are hand-worked from the rule:
//! - young (floor 0.5): built = 0.1·DT·clamp((fullness − 0.5)/0.5, 0, 1), hunger =
//!   1 − (reserve − 0.5·cap)⁺/cap;
//! - adult (floor 0): built = 0.1·DT·fullness, hunger = 1 − reserve/cap.

use super::super::hunger;
use super::{animal, close, fixture_born, one_growth, LINEAGE};
use crate::DT;

const FLOOR: f64 = 0.5;
const RATE: f64 = 0.1;
const MAX: f64 = 10.0;

/// (birth_body, reserve, built, hunger) for the body of 2.0, hand-worked.
fn cases() -> [(&'static str, f64, f64, f64, f64); 7] {
    [
        // Adults: one exactly at its birth_body, and one that shrank to 2.0 from a larger
        // body (its birth_body 1.5).
        ("adult at birth_body, below floor", 2.0, 0.3, RATE * DT * 0.3, 0.7),
        ("shrunken adult, below floor", 1.5, 0.3, RATE * DT * 0.3, 0.7),
        ("shrunken adult, at floor", 1.5, 0.5, RATE * DT * 0.5, 0.5),
        ("shrunken adult, above floor", 1.5, 0.8, RATE * DT * 0.8, 0.2),
        // Young: below, at and above the floor.
        ("young, below floor", 5.0, 0.3, 0.0, 1.0),
        ("young, at floor", 5.0, 0.5, 0.0, 1.0),
        ("young, above floor", 5.0, 0.8, RATE * DT * 0.6, 0.7),
    ]
}

/// **Only a young body holds the growth floor; an adult under `body_max` grows from any
/// reserve.** One growth step builds exactly the hand-worked structure, out of the
/// reserve (body + reserve conserved).
#[test]
fn growth_holds_the_floor_for_young_bodies_only() {
    for (what, birth, reserve, built, _) in cases() {
        let (mut fauna, id) = fixture_born(FLOOR, reserve, 0.0, RATE, MAX, birth);
        let before = animal(&fauna, id);
        assert!((fauna.config.founder(LINEAGE).core.reserve_of(before.body) - 1.0).abs() < 1e-12, "fixture: cap 1");
        one_growth(&mut fauna);
        let after = animal(&fauna, id);
        assert!((after.body - before.body - built).abs() < 1e-12, "{what}: built {}, want {built}", after.body - before.body);
        close(after.body + after.reserve, before.body + before.reserve);
    }
}

/// **`hunger` holds the floor back from sating for exactly the bodies growth holds it
/// for.** The hand-worked readings, and for each case: growth refuses to build from a
/// reserve at the floor exactly when hunger reads that reserve as empty.
#[test]
fn hunger_holds_the_floor_for_the_same_bodies_as_growth() {
    for (what, birth, reserve, _, want) in cases() {
        let (fauna, id) = fixture_born(FLOOR, reserve, 0.0, RATE, MAX, birth);
        let sc = fauna.config.founder(LINEAGE).core;
        let got = hunger(&animal(&fauna, id), &sc);
        assert!((got - want).abs() < 1e-12, "{what}: hunger {got}, want {want}");
    }
    for birth in [1.5, 2.0, 2.0 + 1e-9, 5.0] {
        let (mut fauna, id) = fixture_born(FLOOR, FLOOR, 0.0, RATE, MAX, birth);
        let sc = fauna.config.founder(LINEAGE).core;
        let empty = hunger(&animal(&fauna, id), &sc) == 1.0;
        one_growth(&mut fauna);
        let stalled = animal(&fauna, id).body == 2.0;
        assert_eq!(stalled, empty, "birth_body {birth}: growth stalled {stalled}, hunger read empty {empty}");
        assert_eq!(stalled, birth > 2.0, "birth_body {birth}: young exactly when under birth_body");
    }
}
