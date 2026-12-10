//! VH-AGES, independent pass (Wrysk 2026-12-08, `design/veilhound.md` "Arrival"): a share of
//! Veilhound founders arrive old, every body keeps its age since birth, a hound is old in
//! meetings by that age, and a save keeps it. Expectations come from the requirement: bands
//! are computed here from the knobs times the independence age, never from the code's own
//! band helper; every knob a case depends on is set by the case.
use crate::testpass3_support::plain;
use crate::{Animal, Command, Fauna, FaunaConfig, Founder, LifeConfig, Pack, StartingStores, draw_founder_life};

const VH: Founder = Founder::Chorister;
const HZ: f64 = crate::TICK_HZ as f64;

/// A lifespan law with a spread: Weibull shape 3, draws from half to twice the median.
fn spread_law() -> LifeConfig {
    LifeConfig { lifespan_shape: 3.0, lifespan_draw_min: 0.5, lifespan_draw_max: 2.0, arriving_age_min: 0.2, ..LifeConfig::default() }
}

/// A law under which every lifespan is exactly the median (least and longest draw both 1).
fn median_law() -> LifeConfig {
    LifeConfig { lifespan_shape: 3.0, lifespan_draw_min: 1.0, lifespan_draw_max: 1.0, ..LifeConfig::default() }
}

/// The Veilhound's pack table with the independence age, both bands and the old share set.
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

/// Where an arrival age (ticks) sits in a band given in independence ages: its fraction of
/// the way from the band's low end to its high end, or `None` outside it (half a tick of
/// rounding allowed at each end).
fn place_in(age_ticks: u64, indep_s: f64, band: (f64, f64)) -> Option<f64> {
    let (lo, hi) = (band.0 * indep_s, band.1 * indep_s);
    let s = age_ticks as f64 / HZ;
    let slack = 0.5 / HZ + 1e-9;
    (s >= lo - slack && s <= hi + slack).then(|| ((s - lo) / (hi - lo)).clamp(0.0, 1.0))
}

/// **Requirement 1.** At an old share of one third, about a third of 900 fixed ids arrive in
/// the old band (binomial: mean 300, sd sqrt(900 x 1/3 x 2/3) = 14.1; 229..371 is five sd, so a
/// share ignored, inverted (600) or applied as a half (450) fails). Both bands are in units of
/// the independence age (an unusual 700 s here), so an age taken as raw seconds or in medians
/// lands in neither. The old pick is independent of the age drawn in the band: old founders
/// reach the top third of the old band and young ones the bottom third of the young band (a
/// pick that reused the age's draw would put every old founder low and every young one high).
#[test]
fn a_third_of_founders_arrive_old_both_bands_in_independence_ages_and_spread_across_them() {
    let indep = 700.0;
    let (young, old) = ((1.0, 1.5), (3.0, 4.0));
    let p = pack(indep, young, old, 1.0 / 3.0);
    // A median long enough that no age is near the law's least draw.
    let median = 40.0 * indep;
    let life = spread_law();
    let (mut olds, mut young_low, mut young_high, mut old_low, mut old_high) = (0, 0, 0, 0, 0);
    for id in 0..900u64 {
        let l = draw_founder_life(&life, median, &p, id, 4242);
        match (place_in(l.age_ticks, indep, young), place_in(l.age_ticks, indep, old)) {
            (Some(f), None) => {
                young_low += usize::from(f < 1.0 / 3.0);
                young_high += usize::from(f > 2.0 / 3.0);
            }
            (None, Some(f)) => {
                olds += 1;
                old_low += usize::from(f < 1.0 / 3.0);
                old_high += usize::from(f > 2.0 / 3.0);
            }
            other => panic!("id {id}: age {} s is in (young, old) {other:?} of {indep} s independence ages", l.age_ticks as f64 / HZ),
        }
        assert!(l.lifespan_ticks >= 1, "id {id}: dead on arrival {l:?}");
    }
    assert!((229..=371).contains(&olds), "{olds} of 900 founders old at a share of 1/3");
    // About 100 of each third expected; a few dozen is far below that and far above zero.
    for (what, n) in [("young, low third", young_low), ("young, high third", young_high), ("old, low third", old_low), ("old, high third", old_high)] {
        assert!(n >= 30, "{what}: only {n} founders: the draws do not spread over the band");
    }
    // Deterministic in (id, salt).
    for id in [0u64, 17, 899] {
        assert_eq!(draw_founder_life(&life, median, &p, id, 4242), draw_founder_life(&life, median, &p, id, 4242));
    }
}

/// **Requirement 2.** A founder is alive on arrival, with a whole lifespan longer than its
/// arrival age, even when its band lies past the law's longest life (2.5 to 3 medians under a
/// law that draws at most 2), and under the shipped law, pack table and Veilhound median (a
/// property of any config, not a pinned number).
#[test]
fn every_founder_is_alive_on_arrival_even_past_the_longest_life() {
    let check = |what: &str, life: &LifeConfig, median: f64, p: &Pack| {
        for id in 0..1500u64 {
            let l = draw_founder_life(life, median, p, id, 91);
            assert!(l.lifespan_ticks >= 1, "{what}, id {id}: no life left on arrival {l:?}");
            assert!(l.age_ticks + l.lifespan_ticks > l.age_ticks, "{what}, id {id}: {l:?}");
        }
    };
    let median = 10_000.0;
    // Independence age 1000 s: the old band 25 to 30 thousand seconds, past 2 medians.
    let past = pack(1_000.0, (1.0, 1.5), (25.0, 30.0), 1.0);
    check("old band past the longest life", &spread_law(), median, &past);
    for id in 0..50u64 {
        let l = draw_founder_life(&spread_law(), median, &past, id, 91);
        assert!(place_in(l.age_ticks, 1_000.0, (25.0, 30.0)).is_some(), "id {id}: its age is still its band's: {l:?}");
    }
    let shipped = FaunaConfig::default();
    let pk = shipped.founder(VH).pack.expect("the Veilhound has a pack table");
    check("the shipped config", &shipped.life, shipped.founder(VH).core.lifespan_median_s, &pk);
}

/// A layer whose Veilhound has independence age `indep`, the given bands and old share, a law
/// under which every lifespan is the median, and that median.
fn layer(indep: f64, young: (f64, f64), old: (f64, f64), share: f64, median: f64) -> Fauna {
    let mut c = FaunaConfig::default();
    c.life = median_law();
    let ph = &mut c.founders[VH.index()];
    ph.core.lifespan_median_s = median;
    let mut pk = ph.pack.expect("the Veilhound has a pack table");
    (pk.independence_age_s, pk.founder_age_min, pk.founder_age_max) = (indep, young.0, young.1);
    (pk.founder_old_age_min, pk.founder_old_age_max, pk.founder_old_share) = (old.0, old.1, share);
    ph.pack = Some(pk);
    Fauna::new(c)
}

fn hounds(f: &mut Fauna, n: i64) -> Vec<Animal> {
    let w = plain(16 * n as u32 + 8, 8, 8);
    for k in 0..n {
        let stores = StartingStores { body: 1.0, reserve: 0.5 };
        assert!(f.apply(&w, Command::IntroduceFounder { x: 6 + 16 * k, z: 3, founder: VH, stores, heading_rad: 0.0 }), "fixture: Veilhound {k}");
    }
    f.animals().to_vec()
}

/// **Requirements 1 and 2 through the layer.** Introduced Veilhound founders under a law
/// where every life is the median (5 independence ages): at share 1 each arrives with an age
/// in the old band (3 to 4 independence ages) and its whole lifespan is the median, so it is
/// 0.6 to 0.8 through its life on its first tick; at share 0 each arrives in the young band
/// (1 to 1.5) with the same whole lifespan. Its time here starts at 0 either way.
#[test]
fn introduced_founders_keep_their_band_age_and_a_whole_life_of_the_median() {
    let indep = 400.0;
    let median = 5.0 * indep;
    let median_ticks = median * HZ;
    for (share, band) in [(1.0, (3.0, 4.0)), (0.0, (1.0, 1.5))] {
        let mut f = layer(indep, (1.0, 1.5), (3.0, 4.0), share, median);
        for a in hounds(&mut f, 4) {
            assert_eq!(a.age_ticks, 0, "share {share}: time here starts at arrival");
            assert!(place_in(a.arrival_age_ticks, indep, band).is_some(), "share {share}, id {}: arrived at {} s", a.id, a.arrival_age_ticks as f64 / HZ);
            assert_eq!(a.age_since_birth_ticks(), a.arrival_age_ticks);
            let whole = a.whole_lifespan_ticks() as f64;
            assert!((whole - median_ticks).abs() <= 1.0, "share {share}, id {}: whole life {whole} ticks, the median is {median_ticks}", a.id);
            let lived = a.age_since_birth_ticks() as f64 / whole;
            assert!(lived >= band.0 / 5.0 - 1e-3 && lived <= band.1 / 5.0 + 1e-3, "share {share}, id {}: {lived} of its life lived on arrival", a.id);
        }
    }
}

/// **Requirement 3.** A hound is old in meetings when its age since birth (arrival age plus
/// time here) reaches `old_age` independence ages, a tick either side: an arrival that
/// alone is past the line is old on its first tick; one a tick short is not, until a tick or
/// two here; two halves (neither alone past it) add up; and a founder with no stored arrival
/// age (an older save) counts only its time here, with nothing added for being a founder.
#[test]
fn old_in_meetings_is_age_since_birth_past_old_age_independence_ages() {
    let mut f = layer(50.0, (1.0, 1.5), (3.0, 4.0), 1.0, 1_000.0);
    let hound = hounds(&mut f, 1).remove(0);
    assert!(crate::mother_body(&hound).is_none(), "fixture: a founder, no real mother");
    let mut pk = f.config().founder(VH).pack.expect("the pack table");
    pk.tactics.old_age = 3.0;
    // The line: 3 x 50 s = 150 s.
    let line = (150.0 * HZ) as u64;
    let old_in = |pk: &Pack, arrival: u64, here: u64| {
        let b = Animal { arrival_age_ticks: arrival, age_ticks: here, ..hound.clone() };
        crate::pack::tactics::old_hound(pk, &pk.tactics, &b)
    };
    let old = |arrival: u64, here: u64| old_in(&pk, arrival, here);
    assert!(old(line + 1, 0), "arrived past the line: old on its first tick");
    assert!(!old(line - 1, 0), "arrived a tick short: not yet old");
    assert!(old(line - 1, 2), "a tick short on arrival, two ticks here: old");
    assert!(old(line / 2, line / 2 + 1), "half on arrival and half here add up");
    assert!(!old(line / 2, line / 2 - 1), "the halves a tick short");
    assert!(!old(0, line - 1), "a body with no arrival age a tick short of the line by its own age");
    assert!(old(0, line + 1), "a body with no arrival age old by its own age");
    // With no stored arrival age, nothing stands in for one: founder_age_min (1 x 50 s) is not
    // added, so 120 s here is under the 150 s line.
    assert!(!old(0, (120.0 * HZ) as u64), "a founder from an older save counts only its time here");
    // The line moves with the independence age, not seconds or ticks: doubled, it is 300 s.
    let doubled = Pack { independence_age_s: 100.0, ..pk };
    assert!(!old_in(&doubled, line + 1, 0) && old_in(&doubled, 2 * line + 1, 0), "the line is old_age independence ages");
}

/// **Requirement 5.** A save keeps each body's arrival age, a body born here (0) beside a
/// founder (a nonzero age) in one layer; and a body saved before the field existed (its
/// record without `arrival_age_ticks`) loads with 0.
#[test]
fn a_save_keeps_arrival_ages_and_a_record_without_one_loads_zero() {
    let mut f = layer(400.0, (1.0, 1.5), (3.0, 4.0), 1.0, 2_000.0);
    let bodies = hounds(&mut f, 3);
    let ids: Vec<u64> = bodies.iter().map(|a| a.id).collect();
    let set = [0u64, 12_345, 0];
    for (&id, &age) in ids.iter().zip(&set) {
        f.body_mut(id).arrival_age_ticks = age;
    }
    let back = crate::snapshot::decode(&crate::snapshot::encode(&f)).expect("the save loads");
    let got: Vec<u64> = ids.iter().map(|id| back.animals().iter().find(|a| a.id == *id).expect("kept").arrival_age_ticks).collect();
    assert_eq!(got, set);
    // One body's record, as a save holds it, with the field taken out.
    let mut record = serde_json::to_value(Animal { arrival_age_ticks: 777, ..bodies[0].clone() }).expect("a body serializes");
    let map = record.as_object_mut().expect("a body is a record of named fields");
    assert!(map.remove("arrival_age_ticks").is_some(), "fixture: the record names its arrival age");
    let old: Animal = serde_json::from_value(record).expect("a record without the field loads");
    assert_eq!(old.arrival_age_ticks, 0);
    assert_eq!(old.age_since_birth_ticks(), old.age_ticks);
}
