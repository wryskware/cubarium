//! **FRUIT-RAIN, the independent pass** (FRUIT-TESTS; brief
//! `/build/scratch/ECO-REBALANCE/fruit-rain/tests-brief.md`). The rule: a fruiting stand sets
//! new fruit only while its roots have water; the fruit already set still ripens; flowers and
//! nectar are untouched; the crop comes back with the rains; the thresholds are knobs.
//!
//! A child of `step`, so a case grows one stand tick by tick with a root read built by hand.
//! The drink's `moisture` (the income ramp) is held at 1 in every arm, so only the new rule's
//! read (`available`) differs. Every expected value is the same stand with the rule off (both
//! thresholds 0) or a threshold set here; no shipped number is pinned.

use super::*;
use crate::study::{Start, start_stand};
use crate::{CropPhase, FloraConfig, Ground, Species, Stand};

/// Full sun, mid-day, no night budget.
fn day() -> Climate {
    Climate { daylight: 1.0, upkeep: 1.0, night: 1.0, to_dawn_s: None, draw_key: 11, dt: crate::DT }
}

/// The species that hang fruit in `c`.
fn fruiting(c: &FloraConfig) -> Vec<Species> {
    let v: Vec<Species> = Species::ALL.into_iter().filter(|&sp| c.species(sp).fruit_per_s > 0.0 && c.species(sp).fruit_cap > 0.0).collect();
    assert!(!v.is_empty(), "fixture: a fruiting species");
    v
}

fn with_thresholds(c: &FloraConfig, dry: f64, wet: f64) -> FloraConfig {
    let mut c = c.clone();
    for sp in Species::ALL {
        let s = c.species_mut(sp);
        s.fruit_dry_water = dry;
        s.fruit_wet_water = wet;
    }
    c
}

fn off(c: &FloraConfig) -> FloraConfig {
    with_thresholds(c, 0.0, 0.0)
}

/// An adult with a full reserve, no fruit or nectar, its rest over, idle.
fn adult(c: &FloraConfig, sp: Species) -> (Stand, Ground) {
    let sc = c.species(sp);
    let mut s = start_stand(c, sp, Start::Adult);
    assert!(s.profile_stage >= 1, "fixture: an adult");
    s.reserve = sc.reserve_cap * s.wood;
    s.fruit = 0.0;
    s.nectar = 0.0;
    s.fruit_rest_s = 0.0;
    s.crop = crate::Crop::default();
    let g = Ground::new(s.site, 1.0);
    (s, g)
}

/// An adult whose crop sets on its next tick (flowers closing now, or idle with no flowering
/// stage), visited once.
fn at_set(c: &FloraConfig, sp: Species) -> (Stand, Ground) {
    let (mut s, g) = adult(c, sp);
    if c.species(sp).flower_s > 0.0 {
        s.crop = crate::Crop { phase: CropPhase::Flower, flower_left_s: 0.5 * crate::DT, visits: 1, to_make: 0.0 };
    }
    (s, g)
}

/// One tick at root `available` water.
fn tick(c: &FloraConfig, s: &mut Stand, g: &mut Ground, available: f64) -> Booked {
    let drink = Drink { moisture: 1.0, available, ..Drink::default() };
    let mut book = Booked::default();
    let died = grow_stand(c, s, g, 1.0, day(), drink, Substrate::default(), &mut book);
    assert!(!died, "fixture: the stand lives");
    book
}

fn bits(s: &Stand) -> [u64; 5] {
    [s.fruit.to_bits(), s.reserve.to_bits(), s.nectar.to_bits(), s.crop.to_make.to_bits(), s.fruit_rest_s.to_bits()]
}

/// **Fruit already set ripens as before when the roots dry after the set.** A crop set on wet
/// roots, then 40 ticks on bone-dry roots: with the rule on, the stand's hanging fruit, the
/// fruit still to make, its reserve and its crop phase are exactly those of the same stand
/// with the rule off, and the fruit kept growing. Catches a rule that cuts or slows the
/// making of a set crop, drops it, or ends it when the soil dries.
#[test]
fn fruit_set_on_wet_roots_keeps_ripening_when_the_roots_dry() {
    let mut c = FloraConfig::default();
    for sp in Species::ALL {
        // The crop does not fall inside the window (its own clock, not this rule).
        c.species_mut(sp).fruit_drop_s = 1e9;
    }
    for sp in fruiting(&c) {
        let (mut s, mut g) = at_set(&c, sp);
        let set = tick(&c, &mut s, &mut g, 1.0);
        assert!(set.crop_set.is_some_and(|x| x.1 > 0.0), "{sp:?}: fixture: a crop sets on wet roots");
        assert_eq!(s.crop.phase, CropPhase::Fruit);
        let (mut on, mut g_on) = (s.clone(), g.clone());
        let (mut ref_, mut g_ref) = (s.clone(), g.clone());
        let start_fruit = s.fruit;
        let (mut made_on, mut made_ref) = (0.0, 0.0);
        for k in 0..40 {
            made_on += tick(&c, &mut on, &mut g_on, 0.0).made;
            made_ref += tick(&off(&c), &mut ref_, &mut g_ref, 0.0).made;
            assert_eq!(bits(&on), bits(&ref_), "{sp:?}, dry tick {k}: the set crop is the rule-off crop");
            assert_eq!(on.crop.phase, ref_.crop.phase, "{sp:?}, dry tick {k}");
        }
        assert_eq!(on.crop.phase, CropPhase::Fruit, "{sp:?}: the crop still hangs");
        assert_eq!(made_on, made_ref);
        assert!(on.fruit > start_fruit, "{sp:?}: fixture: the fruit kept ripening ({start_fruit} -> {})", on.fruit);
    }
}

/// **Flowers open and make nectar on dry roots as on wet.** An idle adult of each flowering
/// fruiter on bone-dry roots for 20 ticks (well inside its flowering): its flowers open and
/// its nectar, reserve and crop are exactly those of the same stand with the rule off.
/// Catches a rule that keeps a dry stand from flowering or cuts its nectar.
#[test]
fn a_dry_stand_flowers_and_makes_nectar_as_before() {
    let c = FloraConfig::default();
    let flowering: Vec<Species> = fruiting(&c).into_iter().filter(|&sp| c.species(sp).flower_s > 0.0).collect();
    assert!(!flowering.is_empty(), "fixture: a flowering fruiter");
    for sp in flowering {
        let sc = c.species(sp);
        assert!(21.0 * crate::DT < sc.flower_s, "{sp:?}: fixture: the window is inside the flowering");
        let (s, g) = adult(&c, sp);
        let (mut on, mut g_on) = (s.clone(), g.clone());
        let (mut ref_, mut g_ref) = (s, g);
        for k in 0..20 {
            let b_on = tick(&c, &mut on, &mut g_on, 0.0);
            let b_ref = tick(&off(&c), &mut ref_, &mut g_ref, 0.0);
            assert_eq!(on.crop.phase, CropPhase::Flower, "{sp:?}, tick {k}: a dry stand flowers");
            assert_eq!(bits(&on), bits(&ref_), "{sp:?}, tick {k}: nectar and reserve as with the rule off");
            assert_eq!(b_on.nectar, b_ref.nectar);
        }
        if sc.nectar_per_s > 0.0 {
            assert!(on.nectar > 0.0, "{sp:?}: the dry stand's flowers hold nectar");
        }
    }
}

/// **The crop comes back with the rain.** A lanternberry with a short flowering and rest (set
/// here) on dry roots flowers and closes twice without setting; then, its roots watered, it
/// flowers again and sets the full crop: the size the same stand sets at that tick with the
/// rule off. Catches a dry close that leaves the stand stuck (never flowering again, an
/// endless rest, a lasting cut).
#[test]
fn a_stand_too_dry_to_set_sets_a_full_crop_once_watered() {
    let sp = Species::Lanternberry;
    let mut c = FloraConfig::default();
    {
        let s = c.species_mut(sp);
        s.flower_s = 3.0 * crate::DT;
        s.fruit_rest_s = 2.0 * crate::DT;
        s.fruit_drop_s = 1e9;
        s.pollination_floor = 1.0;
    }
    let sc = c.species(sp).clone();
    assert!(sc.fruit_dry_water > 0.0 && sc.fruit_wet_water < 1.0, "fixture: a ramp inside 0..1");
    let (mut s, mut g) = adult(&c, sp);

    let mut dry_closes = 0;
    for k in 0..400 {
        let was = s.crop.phase;
        let b = tick(&c, &mut s, &mut g, 0.0);
        assert!(b.crop_set.is_none(), "dry tick {k}: no crop sets on dry roots");
        assert_ne!(s.crop.phase, CropPhase::Fruit, "dry tick {k}");
        if was == CropPhase::Flower && s.crop.phase == CropPhase::Idle {
            dry_closes += 1;
            if dry_closes == 2 {
                break;
            }
        }
    }
    assert_eq!(dry_closes, 2, "the dry stand flowered and closed twice within 400 ticks");

    let mut set = None;
    for k in 0..400 {
        let (before, g_before) = (s.clone(), g.clone());
        let b = tick(&c, &mut s, &mut g, 1.0);
        if let Some((_, size)) = b.crop_set {
            let (mut r, mut gr) = (before, g_before);
            let full = tick(&off(&c), &mut r, &mut gr, 1.0).crop_set.expect("the rule-off stand sets on the same tick").1;
            assert!(full > 0.0, "fixture: a crop worth setting");
            assert!((size - full).abs() <= 1e-12 * full, "watered tick {k}: the full crop sets: {size} of {full}");
            set = Some(size);
            break;
        }
    }
    assert!(set.is_some(), "the watered stand set a crop within 400 ticks");
    assert_eq!(s.crop.phase, CropPhase::Fruit);
}

/// **The ramp is the config's.** With the thresholds moved to 0.6 (none) and 0.9 (full),
/// roots at 0.5 (full under any ramp ending at or below 0.5) set nothing and rest, at 0.6
/// nothing, at 0.75 half the rule-off crop and at 0.9 all of it. Catches thresholds baked in
/// (or read from another table) and the two thresholds swapped.
#[test]
fn the_set_follows_the_configured_thresholds() {
    let (dry, wet) = (0.6, 0.9);
    let c = with_thresholds(&FloraConfig::default(), dry, wet);
    for sp in fruiting(&c) {
        let run = |config: &FloraConfig, available: f64| {
            let (mut s, mut g) = at_set(config, sp);
            let b = tick(config, &mut s, &mut g, available);
            (s, b.crop_set.map(|x| x.1))
        };
        for available in [0.5, dry] {
            let (s, got) = run(&c, available);
            assert_eq!(got, None, "{sp:?} at {available}: nothing sets at or below the configured dry line");
            assert_eq!(s.crop.phase, CropPhase::Idle, "{sp:?} at {available}");
            if c.species(sp).fruit_rest_s > 0.0 {
                assert!(s.fruit_rest_s > 0.0, "{sp:?} at {available}: the dry stand rests");
            }
        }
        for (available, share) in [(0.75, 0.5), (wet, 1.0)] {
            let full = run(&off(&c), available).1.expect("the rule-off stand sets");
            assert!(full > 0.0, "{sp:?}: fixture: a crop worth setting");
            let got = run(&c, available).1.expect("a crop sets above the dry line");
            assert!((got - share * full).abs() <= 1e-12 * full, "{sp:?} at {available}: {got} against {share} of {full}");
        }
    }
}
