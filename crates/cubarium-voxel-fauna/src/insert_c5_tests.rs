//! ECS-C-TESTS-5: independent tests for ASTRA-FIX-2 D3 (raw insertion keeps the id
//! allocator), `design/7_Research/astra-fauna-ecs-phase-c-review-2026-10-20.md`, "tests that
//! would catch these" 3. Oracles are the stated rules, worked by hand:
//! - a raw body at or above the next id (`ledger.births`) moves the allocator one past it,
//!   the skipped ids counting introduced, so `births − introduced == born`;
//! - the next **natural birth** then takes a fresh id above every raw one, and a save → load
//!   holds (a load refuses a max id not below `births`);
//! - `u64::MAX` is refused before anything changes;
//! - a raw body below the allocator (an id given out before, now gone) re-enters at its own id
//!   and moves nothing; its stores are booked introduced either way.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig};
use fixture::*;

fn ids(f: &Fauna) -> Vec<u64> {
    f.animals().iter().map(|a| a.id).collect()
}

/// A browser that conceives at once and carries four ticks (a birth within a few ticks), plus a
/// blind body to copy for raw insertion; their ids.
fn breeding_layer() -> (World, Flora, Fauna, u64, u64) {
    let w = clock_off(21);
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
        c.founders[f.index()].temperament = crate::TemperamentTable::inert();
    }
    let r = &mut c.founders[Founder::Browser.index()].core;
    r.reserve_cap = 10.0;
    r.reproduction.surplus_hold_s = crate::DT;
    r.reproduction.surplus_share = 1.0;
    r.reproduction.gestation_s = 4.0 * crate::DT;
    let mut f = Fauna::new(c);
    let teachers = f.config.teachers;
    let mother = introduce(&mut f, &w, Founder::Browser, StartingStores::FULL);
    place(&mut f, mother, 4.0, LANE_Z, EAST);
    assert!(f.set_controller(mother, crate::heuristic(Founder::Browser, teachers)));
    let blind = introduce(&mut f, &w, Founder::Blind, StartingStores::FULL);
    place(&mut f, blind, 8.0, LANE_Z, EAST);
    f.settle();
    (w, Flora::new(FloraConfig::default()), f, mother, blind)
}

fn books_hold(f: &Fauna, how: &str) {
    assert_eq!(f.ledger.births - f.ledger.introduced, f.ledger.born, "{how}: births − introduced == born");
}

/// **Raw bodies at exactly `births` (n), then at the new `births + 5` (n+6), then a natural
/// birth**: the allocator ends at n+7 with seven ids counted introduced (n and n+6 placed,
/// n+1..=n+5 skipped), the newborn takes an id above both, ids stay unique and rising, and the
/// save loads before and after the birth.
#[test]
fn raw_bodies_at_and_past_the_allocator_then_a_birth_takes_a_fresh_id() {
    let (w, mut flora, mut f, mother, blind) = breeding_layer();
    let tpl = animal(&f, blind);
    let n = f.ledger.births;
    let introduced = f.ledger.introduced;
    let born = f.ledger.born;
    let mut a = tpl;
    a.id = n;
    f.insert_body(a);
    assert_eq!(f.ledger.births, n + 1, "past the raw body at the next id");
    let mut b = tpl;
    b.id = f.ledger.births + 5;
    assert_eq!(b.id, n + 6);
    f.insert_body(b);
    assert_eq!(f.ledger.births, n + 7, "past the raw body five ids on");
    assert_eq!(f.ledger.introduced - introduced, 7, "two placed, five skipped: each id counted once");
    assert_eq!(f.ledger.born, born, "no birth booked");
    books_hold(&f, "after the raw bodies");
    Fauna::load(&f.save()).expect("the save with the raw bodies loads");

    let before = ids(&f);
    let mut newborn = None;
    for _ in 0..40 {
        f.step_with(&w, &mut flora, 1);
        if f.ledger.born > born {
            newborn = ids(&f).into_iter().find(|id| !before.contains(id));
            break;
        }
    }
    let newborn = newborn.expect("fixture: the browser gave birth");
    assert!(f.view().animal(mother).is_some(), "fixture: the mother stands");
    assert!(newborn > n + 6, "the newborn's id {newborn} is above the raw bodies' (≤ {})", n + 6);
    let all = ids(&f);
    assert!(all.windows(2).all(|p| p[0] < p[1]), "ids unique and rising: {all:?}");
    assert!(all.contains(&n) && all.contains(&(n + 6)), "the raw bodies stand: {all:?}");
    assert!(f.ledger.births > *all.last().unwrap(), "the allocator is past every id");
    books_hold(&f, "after the birth");
    Fauna::load(&f.save()).expect("the save after the birth loads");
}

/// **`u64::MAX` is refused before anything changes**: the panic leaves the books, the roster
/// and the save as they were.
#[test]
fn the_last_id_is_refused_before_any_change() {
    let (_, _, mut f, _, blind) = breeding_layer();
    let mut a = animal(&f, blind);
    a.id = u64::MAX;
    let (save, roster, books) = (f.save(), ids(&f), format!("{:?}", f.ledger));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.insert_body(a)));
    assert!(r.is_err(), "the last id is refused");
    assert_eq!(format!("{:?}", f.ledger), books, "the books unchanged");
    assert_eq!(ids(&f), roster, "the roster unchanged");
    assert!(f.save() == save, "the save unchanged");
}

/// **A raw body below the allocator re-enters at its own id and moves nothing**: a removed
/// body put back raw takes its old id, `births` and `introduced` stay, its stores are booked
/// introduced, the books hold and the save loads.
#[test]
fn a_raw_body_below_the_allocator_reenters_at_its_id() {
    let (_, _, mut f, mother, blind) = breeding_layer();
    let a = animal(&f, mother);
    f.remove_body(mother).unwrap();
    let (births, introduced, organic_in) = (f.ledger.births, f.ledger.introduced, f.ledger.introduced_organic_in);
    f.insert_body(a);
    assert_eq!(ids(&f), vec![mother, blind], "back at its own id");
    assert_eq!(f.ledger.births, births, "the allocator unmoved");
    assert_eq!(f.ledger.introduced, introduced, "no id newly introduced");
    let added = a.stored_organic();
    assert!(added > 0.0, "fixture: the body holds organic stores");
    assert!((f.ledger.introduced_organic_in - organic_in - added).abs() <= 1e-9 * added, "its stores booked introduced");
    books_hold(&f, "after the re-entry");
    Fauna::load(&f.save()).expect("the save loads");
}
