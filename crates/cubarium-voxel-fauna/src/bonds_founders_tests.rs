//! BONDS-FOUNDERS (Wrysk 2026-12-05): a grown Veilhound founder arrives a young adult, its
//! age in the band `[founder_age_min, founder_age_max] × independence_age_s`; every other
//! lineage keeps the steady population's draw. Every body starts at `age_ticks` 0, so a
//! founder's age shows as its newborn lifespan draw less its remaining span.
use crate::testpass3_support::plain;
use crate::{Command, Fauna, FaunaConfig, Founder, StartingStores, draw_lifespan_ticks, lifespan_salt};
use cubarium_voxel::World;

const VH: Founder = Founder::Chorister;

/// A config whose Veilhound has an explicit independence age and founder band (multiples).
fn config(independence_s: f64, lo: f64, hi: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let p = c.founders[VH.index()].pack.as_mut().expect("the Veilhound has a pack table");
    p.independence_age_s = independence_s;
    p.founder_age_min = lo;
    p.founder_age_max = hi;
    // VH-AGES: every founder in the young band here (the old share has its own cases).
    p.founder_old_share = 0.0;
    c
}

/// A founder placed at column `(x, z)` with structure `body` (a fraction of its maximum).
fn place(fauna: &mut Fauna, w: &World, f: Founder, x: i64, z: u32, body: f64) -> usize {
    let stores = StartingStores { body, reserve: 0.5 };
    assert!(fauna.apply(w, Command::IntroduceFounder { x, z, founder: f, stores, heading_rad: 0.0 }), "fixture: place {}", f.name());
    fauna.animals().len() - 1
}

/// Body `i`'s remaining span and the newborn whole lifespan the same `(id, salt)` draws, ticks.
fn spans(fauna: &Fauna, i: usize, founder: Founder) -> (f64, f64) {
    let a = &fauna.animals()[i];
    let median = fauna.config().founder(founder).core.lifespan_median_s;
    let whole = draw_lifespan_ticks(&fauna.config().life, median, a.id, lifespan_salt(a.site, 0), false);
    (a.lifespan_ticks as f64, whole as f64)
}

#[test]
fn every_grown_veilhound_founder_arrives_aged_inside_its_band() {
    let (indep, lo, hi) = (1_000.0, 2.0, 3.0);
    let w = plain(48, 4, 8);
    let mut fauna = Fauna::new(config(indep, lo, hi));
    let ticks = f64::from(crate::TICK_HZ);
    let mut ages = Vec::new();
    for k in 0..8 {
        let i = place(&mut fauna, &w, VH, 2 + 5 * k, 1, 1.0);
        let body = fauna.animals()[i].body;
        assert!(body >= fauna.config().founder(VH).core.birth_body, "fixture: a grown founder");
        let (left, whole) = spans(&fauna, i, VH);
        assert_eq!(fauna.animals()[i].age_ticks, 0, "an arrival's clock starts at 0");
        let age = whole - left;
        assert!(
            age >= lo * indep * ticks - 1.0 && age <= hi * indep * ticks + 1.0,
            "founder {k}: age {} s outside [{}, {}] s",
            age / ticks,
            lo * indep,
            hi * indep
        );
        ages.push(age);
    }
    // The age is drawn within the band, not pinned to one end of it.
    let spread = ages.iter().cloned().fold(f64::MIN, f64::max) - ages.iter().cloned().fold(f64::MAX, f64::min);
    assert!(spread > 0.1 * (hi - lo) * indep * ticks, "eight founders' ages spread only {} s", spread / ticks);
}

#[test]
fn a_zero_band_is_a_newborn_whole_life_and_the_knobs_move_the_age() {
    let w = plain(24, 4, 8);
    let mut zero = Fauna::new(config(1_000.0, 0.0, 0.0));
    let i = place(&mut zero, &w, VH, 4, 1, 1.0);
    let (left, whole) = spans(&zero, i, VH);
    assert!((left - whole).abs() <= 1.0, "band 0: remaining {left} vs the newborn's {whole}");

    // The same body (same id, site and tick) a band of exactly 4 independence ages later.
    let mut four = Fauna::new(config(1_000.0, 4.0, 4.0));
    let j = place(&mut four, &w, VH, 4, 1, 1.0);
    let (left4, whole4) = spans(&four, j, VH);
    assert_eq!(whole4, whole, "fixture: the same draw");
    let expect = 4.0 * 1_000.0 * f64::from(crate::TICK_HZ);
    assert!(((whole4 - left4) - expect).abs() <= 1.0, "age {} ticks, expected {expect}", whole4 - left4);
}

#[test]
fn a_veilhound_youngster_and_another_lineage_keep_their_draws() {
    let w = plain(24, 4, 8);
    // A band far out of the ordinary, to show it reaches nothing but a grown Veilhound.
    let mut fauna = Fauna::new(config(1_000.0, 7.0, 9.0));
    let g = place(&mut fauna, &w, Founder::Browser, 4, 1, 1.0);
    let a = &fauna.animals()[g];
    let median = fauna.config().founder(Founder::Browser).core.lifespan_median_s;
    assert!(a.body >= fauna.config().founder(Founder::Browser).core.birth_body, "fixture: a grown frondgrazer");
    let settled = draw_lifespan_ticks(&fauna.config().life, median, a.id, lifespan_salt(a.site, 0), true);
    assert_eq!(a.lifespan_ticks, settled, "a frondgrazer founder keeps the steady population's age");

    // A Veilhound placed under its birth body (a placed pup) draws a newborn's whole life.
    let p = place(&mut fauna, &w, VH, 14, 1, 0.3);
    assert!(fauna.animals()[p].body < fauna.config().founder(VH).core.birth_body, "fixture: under its birth body");
    let (left, whole) = spans(&fauna, p, VH);
    assert_eq!(left, whole, "a placed Veilhound pup lives a newborn's whole life");
}
