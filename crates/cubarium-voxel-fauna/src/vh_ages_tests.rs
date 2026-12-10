//! VH-AGES (Wrysk 2026-12-08, `design/veilhound.md` "Arrival"): about a third of Veilhound
//! founders arrive old, and every body knows its age since birth. A founder keeps the age it
//! arrived at (`Animal::arrival_age_ticks`); its age since birth is that plus its time here,
//! and its whole lifespan that plus what it had left. Knobs are set by each case; nothing here
//! pins a shipped default.
use crate::testpass3_support::plain;
use crate::{
    ArrivalLife, Command, Fauna, FaunaConfig, Founder, LifeConfig, Pack, StartingStores, draw_arriving_life, draw_banded_life,
    draw_founder_life, draw_lifespan_ticks, lifespan_multiple, lifespan_quantile, lifespan_salt,
};

const VH: Founder = Founder::Chorister;
const TICKS: f64 = crate::TICK_HZ as f64;

/// A lifespan law with a spread (shape 3, draws from half to twice the median).
fn law() -> LifeConfig {
    LifeConfig { lifespan_shape: 3.0, lifespan_draw_min: 0.5, lifespan_draw_max: 2.0, arriving_age_min: 0.2, ..LifeConfig::default() }
}

/// The Veilhound's pack table with an explicit independence age, both bands and the old share.
fn pack(indep_s: f64, young: (f64, f64), old: (f64, f64), share: f64) -> Pack {
    Pack {
        independence_age_s: indep_s,
        founder_age_min: young.0,
        founder_age_max: young.1,
        founder_old_age_min: old.0,
        founder_old_age_max: old.1,
        founder_old_share: share,
        ..Pack::CHORISTER
    }
}

/// The band (in seconds) a founder's arrival age fell in: `true` old, `false` young; panics if
/// in neither (one tick of rounding allowed).
fn band_of(p: &Pack, life: ArrivalLife) -> bool {
    let age_s = life.age_ticks as f64 / TICKS;
    let inside = |(lo, hi): (f64, f64)| age_s >= lo - 1.0 / TICKS && age_s <= hi + 1.0 / TICKS;
    match (inside(p.founder_age_band_s_of(false)), inside(p.founder_age_band_s_of(true))) {
        (true, false) => false,
        (false, true) => true,
        other => panic!("age {age_s} s in the bands (young, old) {other:?} of {p:?}"),
    }
}

/// The old share decides how many founders draw the old band: none at 0, all at 1, and about
/// half at 0.5 (600 draws: 300 expected, binomial sd about 12, so 240..360 is five sd). The
/// draw is deterministic in (id, salt).
#[test]
fn the_old_share_picks_the_band_each_founder_arrives_in() {
    let life = law();
    let median = 50_000.0;
    let olds = |share: f64| {
        let p = pack(1_000.0, (1.0, 1.5), (3.0, 4.0), share);
        (0..600u64).filter(|&id| band_of(&p, draw_founder_life(&life, median, &p, id, 77))).count()
    };
    assert_eq!(olds(0.0), 0);
    assert_eq!(olds(1.0), 600);
    let half = olds(0.5);
    assert!((240..=360).contains(&half), "{half} of 600 old at share 0.5");
    let p = pack(1_000.0, (1.0, 1.5), (3.0, 4.0), 0.5);
    assert_eq!(draw_founder_life(&life, median, &p, 9, 4), draw_founder_life(&life, median, &p, 9, 4));
}

/// An old founder is alive on arrival however its newborn draw fell: its whole life is drawn
/// given that it reached its age, so it has more than its age, and the draws spread over the
/// law above that age. A band under the law's least draw (a young adult) leaves the whole life
/// exactly the newborn draw of the same (id, salt).
#[test]
fn a_founder_has_lived_to_its_arrival_age_and_a_young_band_keeps_the_newborn_draw() {
    let life = law();
    let median = 10_000.0;
    // 0.6 to 0.8 medians: above the least draw (0.5), so an unconditioned draw could end first.
    let (lo, hi) = (6_000.0, 8_000.0);
    let mut lefts = Vec::new();
    for id in 0..400u64 {
        let l = draw_banded_life(&life, median, lo, hi, id, 3);
        let age_s = l.age_ticks as f64 / TICKS;
        assert!(age_s >= lo - 1.0 / TICKS && age_s <= hi + 1.0 / TICKS, "id {id}: age {age_s} s");
        assert!(l.lifespan_ticks > 1, "id {id}: arrives with no life left ({l:?})");
        lefts.push(l.lifespan_ticks as f64 / TICKS);
    }
    let longest = lefts.iter().cloned().fold(0.0, f64::max);
    assert!(longest > 0.5 * median, "the whole lives spread above the age: longest left {longest} s");
    // Young band: 0.1 to 0.2 medians, under the least draw.
    for id in 0..50u64 {
        let l = draw_banded_life(&life, median, 1_000.0, 2_000.0, id, 5);
        let newborn = draw_lifespan_ticks(&life, median, id, 5, false);
        let whole = l.age_ticks + l.lifespan_ticks;
        assert!(whole.abs_diff(newborn) <= 1, "id {id}: whole {whole} vs newborn {newborn}");
    }
}

/// The quantile inverts the lifespan law: 0 at or under its least draw, 1 at or over its
/// most, and back to the quantile a lifespan was drawn at in between.
#[test]
fn the_lifespan_quantile_inverts_the_law() {
    let life = law();
    assert_eq!(lifespan_quantile(&life, 0.3), 0.0);
    assert_eq!(lifespan_quantile(&life, 0.5), 0.0);
    assert_eq!(lifespan_quantile(&life, 2.5), 1.0);
    assert_eq!(lifespan_quantile(&life, f64::NAN), 0.0);
    for q in [0.01, 0.2, 0.45, 0.5, 0.55, 0.8, 0.99] {
        let x = lifespan_multiple(&life, q);
        assert!((lifespan_quantile(&life, x) - q).abs() < 1e-9, "q {q}: x {x}");
    }
}

/// A steady population's arrival (another lineage) keeps its age too: its remaining life is
/// the one `draw_lifespan_ticks` gives an arrival, and its age is at least the law's least
/// arriving age.
#[test]
fn a_steady_population_arrival_keeps_its_age() {
    let life = law();
    let median = 10_000.0;
    for id in 0..100u64 {
        let l = draw_arriving_life(&life, median, id, 8);
        assert_eq!(l.lifespan_ticks, draw_lifespan_ticks(&life, median, id, 8, true), "id {id}");
        assert!(l.age_ticks as f64 / TICKS >= life.arriving_age_min * median - 1.0 / TICKS, "id {id}: {l:?}");
    }
}

/// A Veilhound founder introduced into a layer carries the age its draw gave it (its arrival
/// age and remaining life are the draw's, for its id and salt), counts as old in meetings by
/// that age from its first tick (`old_hound`), and a save keeps the age; a frondgrazer founder
/// carries its steady-population age.
#[test]
fn an_introduced_founder_carries_its_age_through_meetings_and_a_save() {
    let w = plain(48, 8, 8);
    let mut c = FaunaConfig::default();
    // Every Veilhound founder old, 3 to 4 independence ages; old in meetings from 3.
    let p = pack(1_000.0, (1.0, 1.5), (3.0, 4.0), 1.0);
    let mut pk = c.founders[VH.index()].pack.expect("the Veilhound has a pack table");
    (pk.independence_age_s, pk.founder_old_share, pk.founder_old_age_min, pk.founder_old_age_max) = (p.independence_age_s, 1.0, 3.0, 4.0);
    pk.tactics.old_age = 3.0;
    c.founders[VH.index()].pack = Some(pk);
    let mut f = Fauna::new(c);
    let stores = StartingStores { body: 1.0, reserve: 0.5 };
    assert!(f.apply(&w, Command::IntroduceFounder { x: 6, z: 3, founder: VH, stores, heading_rad: 0.0 }), "fixture: a Veilhound");
    assert!(f.apply(&w, Command::IntroduceFounder { x: 30, z: 3, founder: Founder::Browser, stores, heading_rad: 0.0 }), "fixture: a frondgrazer");
    let hound = f.animals()[0].clone();
    let grazer = f.animals()[1].clone();
    let median = f.config().founder(VH).core.lifespan_median_s;
    let drawn = draw_founder_life(&f.config().life, median, &pk, hound.id, lifespan_salt(hound.site, 0));
    assert_eq!((hound.arrival_age_ticks, hound.lifespan_ticks, hound.age_ticks), (drawn.age_ticks, drawn.lifespan_ticks, 0));
    assert!(band_of(&pk, drawn), "an old founder");
    assert_eq!(hound.age_since_birth_ticks(), hound.arrival_age_ticks);
    assert_eq!(hound.whole_lifespan_ticks(), hound.arrival_age_ticks + hound.lifespan_ticks);
    assert!(crate::pack::tactics::old_hound(&pk, &pk.tactics, &hound), "old from its arrival: {} s", hound.arrival_age_ticks as f64 / TICKS);
    // The same body born here (no arrival age) is not old at the same time here.
    let born = crate::Animal { arrival_age_ticks: 0, ..hound.clone() };
    assert!(!crate::pack::tactics::old_hound(&pk, &pk.tactics, &born));
    let gmedian = f.config().founder(Founder::Browser).core.lifespan_median_s;
    let gdrawn = draw_arriving_life(&f.config().life, gmedian, grazer.id, lifespan_salt(grazer.site, 0));
    assert_eq!((grazer.arrival_age_ticks, grazer.lifespan_ticks), (gdrawn.age_ticks, gdrawn.lifespan_ticks));
    let back = crate::snapshot::decode(&crate::snapshot::encode(&f)).expect("the save loads");
    let ages: Vec<u64> = back.animals().iter().map(|a| a.arrival_age_ticks).collect();
    assert_eq!(ages, [hound.arrival_age_ticks, grazer.arrival_age_ticks]);
}

/// The age helpers on hand-set bodies: since birth is arrival age plus time here; no lifespan
/// is no whole lifespan, whatever the arrival age.
#[test]
fn age_and_lifespan_since_birth_add_the_arrival_age() {
    let w = plain(24, 8, 8);
    let mut f = Fauna::new(FaunaConfig::default());
    assert!(f.apply(&w, Command::IntroduceFounder { x: 6, z: 3, founder: Founder::Browser, stores: StartingStores { body: 1.0, reserve: 0.5 }, heading_rad: 0.0 }));
    let a = crate::Animal { arrival_age_ticks: 500, age_ticks: 200, lifespan_ticks: 1_000, ..f.animals()[0].clone() };
    assert_eq!((a.age_since_birth_ticks(), a.whole_lifespan_ticks()), (700, 1_500));
    let none = crate::Animal { lifespan_ticks: 0, ..a.clone() };
    assert_eq!(none.whole_lifespan_ticks(), 0);
}
