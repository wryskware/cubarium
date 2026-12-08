//! TEMPERAMENT's tests (design/handoffs/temperament-2026-10-18.md, "Tests"): the draws, the
//! inheritance, the guard rails, fixed for life, the old-save refusal, the helper's bounds and
//! the map's signs per species. Directions and bounds only: no test reads a shipped default,
//! a ratio or a population. Where a sign needs a knob switched on, the test sets it by hand.

use std::f64::consts::FRAC_PI_2;

use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

use crate::temperament::{Dials, Kind, Sign, Temperament, TemperamentTable, Trait, at_birth, effect, fresh};
use crate::testpass3_support::{introduce, plain};
use crate::{Clutch, Fauna, FaunaConfig, Founder, Species, StartingStores};

const BOLD: Temperament = Temperament { bold: 1.0, social: 0.0, restless: 0.0 };
const SHY: Temperament = Temperament { bold: -1.0, social: 0.0, restless: 0.0 };
const SOCIAL: Temperament = Temperament { bold: 0.0, social: 1.0, restless: 0.0 };
const LONER: Temperament = Temperament { bold: 0.0, social: -1.0, restless: 0.0 };
const RESTLESS: Temperament = Temperament { bold: 0.0, social: 0.0, restless: 1.0 };
const PATIENT: Temperament = Temperament { bold: 0.0, social: 0.0, restless: -1.0 };

fn in_range(t: Temperament) -> bool {
    [t.bold, t.social, t.restless].iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s))
}

/// A table at a hand-picked strength (not the shipped one).
fn table(amp: f64) -> TemperamentTable {
    let mut t = TemperamentTable::default();
    t.amplitude.bold = amp;
    t.amplitude.social = amp;
    t.amplitude.restless = amp;
    t
}

fn dials(scores: Temperament) -> Dials {
    Dials { scores, table: table(0.3) }
}

/// Every lineage's table set to `t`.
fn config_with(t: TemperamentTable) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].temperament = t;
    }
    c
}

// ------------------------------------------------------------------ founders

#[test]
fn founders_draw_in_range_and_not_all_alike() {
    let w = plain(64, 16, 24);
    let mut f = Fauna::new(FaunaConfig::default());
    for x in 0..30 {
        introduce(&mut f, &w, Founder::Browser, 2 + 2 * x, 4 + (x as u32 % 8));
    }
    assert_eq!(f.animals().len(), 30, "fixture: thirty founders");
    for a in f.animals() {
        assert!(in_range(a.temperament), "#{} {:?}", a.id, a.temperament);
    }
    for t in Trait::ALL {
        let first = f.animals()[0].temperament.score(t);
        assert!(f.animals().iter().any(|a| a.temperament.score(t) != first), "every founder scored {first} on {}", t.name());
        assert!(f.animals().iter().any(|a| a.temperament.score(t) > 0.0), "no founder on the + end of {}", t.name());
        assert!(f.animals().iter().any(|a| a.temperament.score(t) < 0.0), "no founder on the - end of {}", t.name());
    }
}

#[test]
fn a_fresh_draw_spans_the_range_and_is_keyed() {
    for id in 0..500u64 {
        let t = fresh(id, 7);
        assert!(in_range(t), "{t:?}");
        assert_eq!(t, fresh(id, 7), "the same id and salt draw the same scores");
    }
}

// ------------------------------------------------------------------ copying and the nudge

/// A pack of one Veilhound adult at a den, births off, its reserve deep enough for a litter.
fn pack_world() -> (cubarium_voxel::World, Fauna, u64) {
    let w = plain(48, 16, 24);
    let mut config = FaunaConfig::default();
    config.founding.clearance_margin_m = 0.0;
    (config.route_clearance_m, config.route_line_clearance_m) = (0.0, 0.0);
    let phys = &mut config.founders[Founder::Chorister.index()];
    phys.core.reserve_cap = 10.0;
    let pack = phys.pack.as_mut().expect("pack lineage");
    pack.pack_size = 1;
    pack.den_search_m = 12.0;
    pack.den_cover_m = 3.0;
    let mut fauna = Fauna::new(config);
    fauna.set_births_enabled(false);
    let den = Site { x: 20, y: 2, z: 8 };
    let pack = fauna.found_group(&w, den, Founder::Chorister, StartingStores::FULL, FRAC_PI_2, 1).first().copied().expect("one adult");
    (w, fauna, pack)
}

fn set_inheritance(fauna: &mut Fauna, f: Founder, nudge_sd: f64, fresh_share: f64, inherit: bool) {
    let t = &mut fauna.config_mut().founders[f.index()].temperament;
    t.nudge_sd = nudge_sd;
    t.fresh_share = fresh_share;
    t.inherit = inherit;
}

#[test]
fn a_litter_pup_copies_its_mother_exactly_without_nudge_or_fresh_blood() {
    let (w, mut fauna, pack) = pack_world();
    set_inheritance(&mut fauna, Founder::Chorister, 0.0, 0.0, true);
    let mother = Temperament { bold: 0.7, social: -0.35, restless: 0.55 };
    fauna.body_mut(fauna.animals()[0].id).temperament = mother;
    let pups = fauna.whelp(&w.view(), pack, 3).expect("the breeder pays for a litter");
    assert_eq!(pups.len(), 3);
    for id in pups {
        let pup = fauna.animals().iter().find(|a| a.id == id).expect("the pup is in the world");
        assert_eq!(pup.temperament, mother, "pup #{id}");
    }
}

#[test]
fn a_hatchling_copies_its_clutch_exactly_without_nudge_or_fresh_blood() {
    let w = plain(48, 16, 24);
    let mut flora = Flora::new(FloraConfig::default());
    let f = Founder::Blind;
    let mut config = FaunaConfig::default();
    config.founders[f.index()].core.reproduction.incubation_s = 0.0;
    let mut fauna = Fauna::new(config);
    set_inheritance(&mut fauna, f, 0.0, 0.0, true);
    let layer = Temperament { bold: -0.6, social: 0.25, restless: -0.9 };
    let sc = fauna.config.founder(f).core;
    let organic = 2.0 * sc.reproduction.egg_organic.max(sc.body_min);
    fauna.clutches.push(Clutch {
        site: Site { x: 10, y: 2, z: 8 },
        count: 2,
        organic,
        mineral: sc.n_tissue * organic,
        energy: sc.energy_density * organic,
        laid_tick: 0,
        lineage: f,
        dormancy: None,
        wet_ticks: 0,
        dry_ticks: 0,
        face: None,
        temperament: Some(layer),
    });
    for _ in 0..4 {
        fauna.step(&w, &mut flora);
        if fauna.clutches.is_empty() {
            break;
        }
    }
    assert!(fauna.clutches.is_empty(), "fixture: the clutch hatched");
    let young: Vec<_> = fauna.animals().iter().filter(|a| a.founder == Some(f)).collect();
    assert_eq!(young.len(), 2, "fixture: two hatchlings");
    for a in young {
        assert_eq!(a.temperament, layer, "hatchling #{}", a.id);
    }
}

#[test]
fn the_shared_newborn_construction_copies_the_scores_it_is_given() {
    // The newborn construction every birth shares, from a mother's (or a clutch's) scores.
    let mut fauna = Fauna::new(FaunaConfig::default());
    set_inheritance(&mut fauna, Founder::Browser, 0.0, 0.0, true);
    let mother = Temperament { bold: 0.1, social: 0.9, restless: -0.2 };
    let site = Site { x: 1, y: 2, z: 1 };
    let n = fauna.lane(|cx| crate::step::newborn(
        cx,
        (Species::Frondgrazer, Some(Founder::Browser)),
        (site, crate::Pose::at_site(site, 0.25)),
        0.01,
        Taken { organic: 0.02, mineral: 0.001, energy: 0.1 },
        100.0,
        Some(mother),
    ));
    assert_eq!(n.temperament, mother);
}

fn births(fauna: &mut Fauna, f: Founder, mother: Temperament, n: usize) -> Vec<Temperament> {
    (0..n)
        .map(|k| {
            let site = Site { x: (k % 40) as u32, y: 2, z: (k / 40) as u32 % 20 };
            fauna.lane(|cx| crate::step::newborn(
                cx,
                (Species::Frondgrazer, Some(f)),
                (site, crate::Pose::at_site(site, 0.25)),
                0.01,
                Taken { organic: 0.02, mineral: 0.001, energy: 0.1 },
                100.0,
                Some(mother),
            ))
            .temperament
        })
        .collect()
}

#[test]
fn a_nudged_newborn_stays_in_range_even_from_a_mother_at_the_cap() {
    let mut fauna = Fauna::new(FaunaConfig::default());
    set_inheritance(&mut fauna, Founder::Browser, 3.0, 0.0, true);
    let top = Temperament { bold: 1.0, social: 1.0, restless: 1.0 };
    let pups = births(&mut fauna, Founder::Browser, top, 400);
    for t in &pups {
        assert!(in_range(*t), "{t:?}");
        assert!(t.bold <= 1.0 && t.social <= 1.0 && t.restless <= 1.0, "above +1: {t:?}");
    }
    assert!(pups.iter().any(|t| t.bold < 1.0), "a large nudge moves some pups off the cap");
    // A small nudge too.
    set_inheritance(&mut fauna, Founder::Browser, 0.2, 0.0, true);
    for t in births(&mut fauna, Founder::Browser, top, 200) {
        assert!(in_range(t), "{t:?}");
    }
}

#[test]
fn fresh_blood_and_inheritance_off_do_not_follow_the_mother() {
    let top = Temperament { bold: 1.0, social: 1.0, restless: 1.0 };
    for (share, inherit) in [(1.0, true), (0.0, false)] {
        let mut fauna = Fauna::new(FaunaConfig::default());
        set_inheritance(&mut fauna, Founder::Browser, 0.0, share, inherit);
        let pups = births(&mut fauna, Founder::Browser, top, 200);
        for t in Trait::ALL {
            assert!(
                pups.iter().any(|p| p.score(t) < 0.0),
                "fresh_share {share} inherit {inherit}: no pup of a +1 mother below 0 on {}",
                t.name()
            );
        }
        assert!(pups.iter().all(|p| in_range(*p)));
    }
    // With fresh blood off and no nudge, the same mother's pups are all copies.
    let mut fauna = Fauna::new(FaunaConfig::default());
    set_inheritance(&mut fauna, Founder::Browser, 0.0, 0.0, true);
    assert!(births(&mut fauna, Founder::Browser, top, 50).iter().all(|p| *p == top));
}

#[test]
fn a_birth_with_no_mother_draws_fresh() {
    let t = TemperamentTable { nudge_sd: 0.0, fresh_share: 0.0, ..TemperamentTable::default() };
    let pups: Vec<_> = (0..200u64).map(|id| at_birth(&t, None, id, 3)).collect();
    assert!(pups.iter().any(|p| p.bold < 0.0) && pups.iter().any(|p| p.bold > 0.0));
}

// ------------------------------------------------------------------ fixed for life

#[test]
fn scores_do_not_change_over_steps_or_a_save_and_load() {
    let w = plain(48, 16, 24);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (k, f) in [Founder::Browser, Founder::Loftstrider, Founder::Seedporter, Founder::Blind].into_iter().enumerate() {
        introduce(&mut fauna, &w, f, 6 + 9 * k as i64, 8);
    }
    let before: Vec<(u64, Temperament)> = fauna.animals().iter().map(|a| (a.id, a.temperament)).collect();
    for _ in 0..300 {
        fauna.step(&w, &mut flora);
    }
    for (id, t) in &before {
        if let Some(a) = fauna.animals().iter().find(|a| a.id == *id) {
            assert_eq!(a.temperament, *t, "#{id} changed over 300 ticks");
        }
    }
    assert!(fauna.animals().iter().any(|a| before.iter().any(|(id, _)| *id == a.id)), "fixture: a founder lived");
    let laid_tick = fauna.tick;
    fauna.clutches.push(Clutch {
        site: Site { x: 3, y: 2, z: 3 },
        count: 1,
        organic: 0.1,
        mineral: 0.005,
        energy: 0.5,
        laid_tick,
        lineage: Founder::Blind,
        dormancy: None,
        wet_ticks: 0,
        dry_ticks: 0,
        face: None,
        temperament: Some(Temperament { bold: 0.25, social: -0.5, restless: 0.75 }),
    });
    let back = Fauna::load(&fauna.save()).expect("a round trip");
    assert_eq!(
        back.animals().iter().map(|a| a.temperament).collect::<Vec<_>>(),
        fauna.animals().iter().map(|a| a.temperament).collect::<Vec<_>>()
    );
    assert_eq!(back.clutches.iter().map(|c| c.temperament).collect::<Vec<_>>(), fauna.clutches.iter().map(|c| c.temperament).collect::<Vec<_>>());
}

#[test]
fn a_save_at_the_old_schema_is_refused() {
    let w = plain(32, 16, 24);
    let mut fauna = Fauna::new(FaunaConfig::default());
    introduce(&mut fauna, &w, Founder::Browser, 6, 8);
    // SAVE-103: the schema before the oldest this build reads (103 reads since 2026-12-08).
    let bytes = cubarium_voxel::statecodec::retag(&fauna.save(), crate::READS[0] - 1).expect("fixture: a named envelope");
    let err = format!("{:#}", Fauna::load(&bytes).expect_err("the schema before temperament"));
    assert!(err.contains("start a fresh world"), "{err}");
}

// ------------------------------------------------------------------ the helper

#[test]
fn the_helper_is_the_config_number_at_score_zero_or_amplitude_zero() {
    let c = FaunaConfig::default();
    let scores = [
        Temperament::NEUTRAL,
        Temperament { bold: 0.8, social: -0.6, restless: 0.4 },
        Temperament { bold: -1.0, social: 1.0, restless: -1.0 },
    ];
    for f in Founder::ALL {
        let p = c.founder(f);
        for (k, s) in scores.iter().enumerate() {
            // Score 0 at a non-zero amplitude, or any score at amplitude 0.
            let d = if k == 0 { Dials { scores: *s, table: table(0.7) } } else { Dials { scores: *s, table: TemperamentTable::inert() } };
            let name = f.name();
            if let Some(pk) = p.pack {
                assert_eq!(d.tactics(&pk.tactics), pk.tactics, "{name} tactics");
            }
            assert_eq!(d.vigilance(&p.vigilance), p.vigilance, "{name} vigilance");
            assert_eq!(d.hunker(&p.hunker), p.hunker, "{name} hunker");
            assert_eq!(d.defence(&p.defence), p.defence, "{name} defence");
            assert_eq!(d.herding(&p.herding), p.herding, "{name} herding");
            assert_eq!(d.young(&p.young), p.young, "{name} young");
            assert_eq!(d.nursing(&p.nursing), p.nursing, "{name} nursing");
            if let Some(g) = p.glider {
                assert_eq!(d.glider(&g), g, "{name} glider");
            }
            if let Some(h) = p.hunter {
                assert_eq!(d.hunter(&h), h, "{name} hunter");
            }
            if let Some(fl) = p.flight {
                assert_eq!(d.flight(&fl), fl, "{name} flight");
            }
            assert_eq!(d.rhythm(&p.rhythm), p.rhythm, "{name} rhythm");
            assert_eq!(d.cadence(&p.cadence), p.cadence, "{name} cadence");
            assert_eq!(d.rest(&p.rest), p.rest, "{name} rest");
            assert_eq!(d.hunt(&c.hunt), c.hunt, "{name} hunt");
            let gf = p.give_up_fraction.unwrap_or(c.teachers.give_up_fraction);
            assert_eq!(d.give_up_fraction(gf), gf, "{name} give-up fraction");
        }
    }
    for base in [-2.0, 0.0, 0.3, 17.0] {
        for s in [-1.0, -0.2, 0.0, 0.6, 1.0] {
            assert_eq!(effect(base, Kind::Mul, 0.0, Sign::Up, s), base);
            assert_eq!(effect(base, Kind::Add(0.5), 0.0, Sign::Down, s), base);
        }
        assert_eq!(effect(base, Kind::Mul, 0.4, Sign::Up, 0.0), base);
        assert_eq!(effect(base, Kind::Add(0.5), 0.4, Sign::Up, 0.0), base);
    }
}

#[test]
fn a_multiplicative_knob_stays_within_its_amplitude() {
    for amp in [0.0, 0.1, 0.4, 0.75, 1.0] {
        for base in [0.01, 1.0, 25.0] {
            for k in 0..=40 {
                let s = -1.0 + 0.05 * f64::from(k);
                for sign in [Sign::Up, Sign::Down] {
                    let v = effect(base, Kind::Mul, amp, sign, s);
                    assert!(v >= base * (1.0 - amp) - 1e-12 && v <= base * (1.0 + amp) + 1e-12, "{base} at {s} amp {amp}: {v}");
                }
            }
            // A score out of range is clamped first.
            assert!(effect(base, Kind::Mul, amp, Sign::Up, 5.0) <= base * (1.0 + amp) + 1e-12);
        }
    }
    // Through the tables too: a body anywhere in range keeps every mapped number in bounds.
    let c = FaunaConfig::default();
    let tac = c.founder(Founder::Chorister).pack.expect("pack").tactics;
    for k in 0..=20 {
        let s = -1.0 + 0.1 * f64::from(k);
        let d = Dials { scores: Temperament { bold: s, social: s, restless: -s }, table: table(0.4) };
        let t = d.tactics(&tac);
        assert!(t.test_m >= tac.test_m * 0.6 - 1e-12 && t.test_m <= tac.test_m * 1.4 + 1e-12);
        assert!(t.commit_s >= tac.commit_s * 0.6 - 1e-12 && t.commit_s <= tac.commit_s * 1.4 + 1e-12);
        // Two traits on one knob (bold up, restless down; here both push the same way at the
        // ends): still within the one amplitude, never compounded.
        assert!(t.give_up_stall_s >= tac.give_up_stall_s * 0.6 - 1e-12 && t.give_up_stall_s <= tac.give_up_stall_s * 1.4 + 1e-12, "{s}: {}", t.give_up_stall_s);
    }
}

// ------------------------------------------------------------------ signs, per species

#[test]
fn a_bold_hound_gives_up_later_and_tests_from_farther() {
    let c = FaunaConfig::default();
    let mut tac = c.founder(Founder::Chorister).pack.expect("pack").tactics;
    (tac.test_m, tac.give_up_stall_s) = (5.0, 20.0);
    let (bold, shy) = (dials(BOLD).tactics(&tac), dials(SHY).tactics(&tac));
    assert!(bold.give_up_stall_s > shy.give_up_stall_s);
    assert!(bold.test_m > shy.test_m);
    // At the give-up rule's read site: a stall between the two limits ends the shy hound's
    // chase and not the bold one's.
    let stalled = 0.5 * (bold.give_up_stall_s + shy.give_up_stall_s);
    let me = crate::pack::tactics::Me { x: 0.0, z: 0.0, len: 1.0, wound: 0.0, hunger: 0.0, spent: 0.0, body: 1.0, usable: 1.0 };
    let value = 10.0 + tac.give_up_value.abs() + bold.give_up_value.abs() + shy.give_up_value.abs();
    assert_eq!(crate::pack::tactics::give_up(&shy, &me, value, stalled), Some(crate::pack::tactics::GiveUp::Stalled));
    assert_eq!(crate::pack::tactics::give_up(&bold, &me, value, stalled), None);
}

#[test]
fn a_hounds_other_dials_point_the_mapped_ways() {
    let c = FaunaConfig::default();
    let mut tac = c.founder(Founder::Chorister).pack.expect("pack").tactics;
    (tac.give_up_wound, tac.wound_cost, tac.follow_m, tac.commit_s) = (0.3, 0.5, 3.0, 30.0);
    let (bold, shy) = (dials(BOLD).tactics(&tac), dials(SHY).tactics(&tac));
    assert!(bold.commit_value < shy.commit_value, "a bold hound starts a chase on less");
    assert!(bold.give_up_value < shy.give_up_value, "and gives up on less");
    assert!(bold.give_up_wound > shy.give_up_wound);
    assert!(bold.wound_cost < shy.wound_cost);
    assert!(dials(SOCIAL).tactics(&tac).follow_m < dials(LONER).tactics(&tac).follow_m);
    let (restless, patient) = (dials(RESTLESS).tactics(&tac), dials(PATIENT).tactics(&tac));
    assert!(restless.commit_s < patient.commit_s);
    assert!(restless.give_up_stall_s < patient.give_up_stall_s);
}

#[test]
fn a_bold_loftstrider_moves_off_a_calm_hound_later_and_guards_harder() {
    let c = FaunaConfig::default();
    let mut d = c.founder(Founder::Loftstrider).defence;
    (d.keep_m, d.w_guard, d.w_move_off, d.charge_m) = (8.0, 3.0, 2.0, 4.0);
    let (bold, shy) = (dials(BOLD).defence(&d), dials(SHY).defence(&d));
    assert!(bold.keep_m < shy.keep_m);
    assert!(bold.w_guard > shy.w_guard);
    assert!(bold.w_move_off < shy.w_move_off);
    assert!(bold.charge_m > shy.charge_m);
    let mut v = c.founder(Founder::Loftstrider).vigilance;
    (v.flee_start_m, v.flee_stop_m, v.calm_margin_m) = (6.0, 12.0, 3.0);
    let (bv, sv) = (dials(BOLD).vigilance(&v), dials(SHY).vigilance(&v));
    assert!(bv.flee_start_m < sv.flee_start_m && bv.flee_stop_m < sv.flee_stop_m);
    assert!(bv.flee_stop_m >= bv.flee_start_m && sv.flee_stop_m >= sv.flee_start_m, "the stop stays beyond the start");
    assert!(bv.calm_margin_m < sv.calm_margin_m);
}

#[test]
fn a_social_body_keeps_closer_to_its_kin() {
    let c = FaunaConfig::default();
    for f in [Founder::Browser, Founder::Loftstrider, Founder::Seedporter] {
        let mut h = c.founder(f).herding;
        (h.comfort_m, h.pull) = (4.0, 0.5);
        let (social, loner) = (dials(SOCIAL).herding(&h), dials(LONER).herding(&h));
        assert!(social.comfort_m < loner.comfort_m, "{}", f.name());
        assert!(social.pull > loner.pull, "{}", f.name());
    }
}

#[test]
fn a_loner_young_roams_and_strays_farther() {
    let c = FaunaConfig::default();
    for f in [Founder::Loftstrider, Founder::Seedporter] {
        let mut y = c.founder(f).young;
        (y.roam_m, y.excursion_m, y.excursion_per_h) = (10.0, 20.0, [1.0, 4.0]);
        let (social, loner) = (dials(SOCIAL).young(&y), dials(LONER).young(&y));
        assert!(social.roam_m < loner.roam_m, "{}", f.name());
        assert!(social.excursion_m < loner.excursion_m, "{}", f.name());
        assert!(social.excursion_per_h[0] < loner.excursion_per_h[0] && social.excursion_per_h[1] < loner.excursion_per_h[1]);
        let mut n = c.founder(f).nursing;
        n.leash_m = 3.0;
        assert!(dials(SOCIAL).nursing(&n).leash_m < dials(LONER).nursing(&n).leash_m);
    }
    let mut g = c.founder(Founder::Seedporter).glider.expect("the seedporter glides");
    g.check_search_m = 16.0;
    assert!(dials(SOCIAL).glider(&g).check_search_m < dials(LONER).glider(&g).check_search_m, "a loner checks trees farther off");
}

#[test]
fn a_restless_lanternjaw_waits_in_ambush_less() {
    let mut h = FaunaConfig::default().hunt;
    (h.patch_wait_s, h.patrol_give_up_s, h.patrol_explore) = (25.0, 60.0, 0.2);
    let (restless, patient) = (dials(RESTLESS).hunt(&h), dials(PATIENT).hunt(&h));
    assert!(restless.patch_wait_s < patient.patch_wait_s);
    assert!(restless.patrol_give_up_s < patient.patrol_give_up_s);
    assert!(dials(SOCIAL).hunt(&h).patrol_explore < dials(LONER).hunt(&h).patrol_explore, "a loner explores more");
    let mut hunter = FaunaConfig::default().founder(Founder::Lanternjaw).hunter.expect("a hunter");
    hunter.prey_max_ratio = 1.5;
    assert!(dials(BOLD).hunter(&hunter).prey_max_ratio > dials(SHY).hunter(&hunter).prey_max_ratio);
}

#[test]
fn prey_dials_point_the_mapped_ways() {
    let c = FaunaConfig::default();
    // The frondgrazer: flight, hunker and many eyes.
    let mut v = c.founder(Founder::Browser).vigilance;
    (v.flee_start_m, v.flee_stop_m, v.scan_kin_gain) = (4.0, 8.0, 0.25);
    assert!(dials(BOLD).vigilance(&v).flee_start_m < dials(SHY).vigilance(&v).flee_start_m);
    assert!(dials(SOCIAL).vigilance(&v).scan_kin_gain > dials(LONER).vigilance(&v).scan_kin_gain);
    let mut hk = c.founder(Founder::Browser).hunker;
    hk.enter_m = 2.5;
    assert!(dials(BOLD).hunker(&hk).enter_m > dials(SHY).hunker(&hk).enter_m);
    let gf = 0.05;
    assert!(dials(RESTLESS).give_up_fraction(gf) > dials(PATIENT).give_up_fraction(gf), "a restless grazer leaves a patch sooner");
    // The littershredder's startle.
    let mut s = c.founder(Founder::Blind).vigilance;
    (s.freeze_tremor, s.withdraw_tremor) = (0.015, 0.06);
    let (bold, shy) = (dials(BOLD).vigilance(&s), dials(SHY).vigilance(&s));
    assert!(bold.freeze_tremor > shy.freeze_tremor && bold.withdraw_tremor > shy.withdraw_tremor);
    // The bellwing's flush.
    let mut fl = c.founder(Founder::Bellwing).flight.expect("the bellwing flies");
    fl.flush_reaction_s = 0.05;
    assert!(dials(BOLD).flight(&fl).flush_reaction_s > dials(SHY).flight(&fl).flush_reaction_s);
}

#[test]
fn a_restless_body_rests_and_pauses_less() {
    let c = FaunaConfig::default();
    for f in Founder::ALL {
        let mut r = c.founder(f).rhythm;
        (r.rest_mean_h, r.rest_min_h) = (1.0, 0.25);
        let (restless, patient) = (dials(RESTLESS).rhythm(&r), dials(PATIENT).rhythm(&r));
        assert!(restless.rest_mean_h < patient.rest_mean_h, "{}", f.name());
        assert!(restless.rest_min_h <= restless.rest_mean_h, "the shortest bout stays under the mean");
        let mut cad = c.founder(f).cadence;
        (cad.cycle_s, cad.pause_min_s, cad.pause_max_s) = (10.0, 1.0, 3.0);
        let (rc, pc) = (dials(RESTLESS).cadence(&cad), dials(PATIENT).cadence(&cad));
        assert!(rc.pause_min_s < pc.pause_min_s && rc.pause_max_s < pc.pause_max_s, "{}", f.name());
        // At the pace's read: over many bouts the restless body stands paused for less time.
        let paused = |cd: &crate::Cadence| (0..20_000u64).filter(|&t| cd.at(5, 77, t).paused).count();
        assert!(paused(&rc) < paused(&pc), "{}", f.name());
        let mut rest = c.founder(f).rest;
        rest.deep_per_min = 0.5;
        assert!(dials(RESTLESS).rest(&rest).deep_per_min < dials(PATIENT).rest(&rest).deep_per_min);
    }
}

#[test]
fn a_body_of_no_lineage_and_a_neutral_body_read_todays_rules() {
    let c = FaunaConfig::default();
    let w = plain(32, 16, 24);
    let mut fauna = Fauna::new(config_with(TemperamentTable::default()));
    introduce(&mut fauna, &w, Founder::Loftstrider, 6, 8);
    let mut a = fauna.animals()[0];
    a.temperament = Temperament::NEUTRAL;
    let d = Dials::of(&c, &a);
    let p = c.founder(Founder::Loftstrider);
    assert_eq!(d.defence(&p.defence), p.defence);
    a.founder = None;
    a.temperament = BOLD;
    assert_eq!(Dials::of(&c, &a).defence(&p.defence), p.defence);
}

// ------------------------------------------------------------------ the readout

#[test]
fn the_trait_lines_name_each_living_lineage_once() {
    let w = plain(64, 16, 24);
    let mut fauna = Fauna::new(FaunaConfig::default());
    for x in 0..6 {
        introduce(&mut fauna, &w, Founder::Browser, 4 + 4 * x, 6);
    }
    introduce(&mut fauna, &w, Founder::Loftstrider, 40, 8);
    let lines = crate::temperament::lines(&fauna.animals(), "start");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines.iter().any(|l| l.contains(Founder::Browser.name()) && l.contains("n=6")), "{lines:?}");
    let t = crate::temperament::tally(&fauna.animals())[Founder::Browser.index()];
    assert_eq!(t.count, 6);
    for j in 0..3 {
        assert!((-1.0..=1.0).contains(&t.mean[j]) && t.sd[j] >= 0.0);
    }
}
