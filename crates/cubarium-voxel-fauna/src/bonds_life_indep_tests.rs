//! **BONDS-T2, the independent pass over how Veilhounds live by bonds** (bond plan of
//! 2026-12-04 §2; the owner's "Bonded groups review" decisions): ties grow only near and calm;
//! mate choice by relatedness, never a parent and its own young; loners pair and settle;
//! conception needs a living, recently met mate and a den with no other brood; a mate's death
//! frees the survivor and the litter is still fed; care by place, own young first; no hound
//! removed for group size; calls heeded only from packmates; marks only on ground not foreign;
//! hounds leave their own dead; one world at one thread and at four.
//!
//! Every expectation is derived from those rules on hand-built cases, never from a run's
//! output. Every knob a case depends on is set here, away from the shipped values where the
//! case allows. A child of `step`, sharing the predation fixture.

use super::predation_fixture::{animal, animal_mut, clock_off, drive, introduce, place, EAST, SURFACE_Y, VOXEL_M, WEST};
use crate::bonds::{BondKind, Rules};
use crate::kin::{relatedness, Kin};
use crate::marks::MarkCell;
use crate::test_social::{detach, make_dependent, mark, set_den, tie};
use crate::{Activity, Fauna, FaunaConfig, Founder, Social, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{World, DT};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;

/// The plain is 48 voxels (12 m) round; a den near its middle.
fn den() -> Site {
    Site { x: 24, y: SURFACE_Y, z: 6 }
}

fn den_xz() -> (f64, f64) {
    crate::pack::centre(den(), VOXEL_M)
}

/// The Veilhound's social table for these cases (explicit; thresholds away from the shipped).
fn social() -> Social {
    Social {
        bond_near_m: 1.5,
        familiar_level: 0.3,
        group_level: 0.55,
        pair_level: 0.6,
        bond_drop: 0.01,
        half_fade_days: 1000.0,
        together_rest_weight: 3.0,
        kin_close_r: 0.25,
        kin_patience_days: 2.0,
        pair_check_s: 0.25,
        mate_recent_days: 2.0,
        orphan_days: 1000.0,
        den_forget_days: 1000.0,
        mark_cell_m: 1.0,
        mark_half_life_days: 2.0,
        mark_fresh: 0.25,
        mark_refresh_days: 0.5,
        ..Social::VEILHOUND
    }
}

/// Every lineage awake, the Veilhound's social table [`social`], no temperament on its social
/// dial (time to familiarity is the table's).
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    let p = &mut c.founders[VH.index()];
    p.social = Some(social());
    p.temperament.amplitude.social = 0.0;
    c
}

fn rules(f: &Fauna) -> Rules {
    Rules::of(f.config(), VH).expect("the Veilhound keeps bonds")
}

fn index(f: &Fauna, id: u64) -> usize {
    f.animals().iter().position(|a| a.id == id).expect("a body")
}

/// Body `a`'s tie to `b` as read now (0 with no slot).
fn tie_of(f: &Fauna, a: u64, b: u64) -> f64 {
    let r = rules(f);
    let now = f.tick();
    f.side().bonds.get(&a).and_then(|t| t.get(b, now, &r)).map_or(0.0, |s| s.read(now, &r))
}

/// Body `a`'s slot for `b` written at strength `s` as `kind` from both sides, met now.
fn tie_at(f: &mut Fauna, a: u64, b: u64, kind: BondKind, s: f64) {
    let r = rules(f);
    let now = f.tick();
    f.lane(|cx| {
        cx.side.bonds.entry(a).or_default().note(b, kind, s, now, &r, 0);
        cx.side.bonds.entry(b).or_default().note(a, kind, s, now, &r, 0);
    });
}

fn set_kin(f: &mut Fauna, id: u64, k: Kin) {
    f.lane(|cx| {
        cx.side.kin.insert(id, k);
    });
}

fn reserve_cap(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    crate::body::effective_config(&f.config, &a).reserve_of(a.body)
}

fn set_fed(f: &mut Fauna, id: u64, fraction: f64) {
    let cap = reserve_cap(f, id);
    animal_mut(f, id).reserve = fraction * cap;
}

/// The sense pass run once a tick for `ticks` ticks (every body senses once per stagger).
fn sense_for(f: &mut Fauna, w: &World, ticks: u64) {
    for _ in 0..ticks {
        f.tick += 1;
        crate::perception::sense_pass_on(f, &w.view(), false, 1.0, 1);
    }
}

fn hounds(f: &Fauna) -> Vec<u64> {
    f.animals().iter().filter(|a| a.founder == Some(VH)).map(|a| a.id).collect()
}

/// A plain like the fixture's, `width` voxels round (0.25 m), the day clock off.
fn wide_plain(width: u32) -> World {
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material};
    let mut w = World::empty(VoxelConfig {
        width,
        height: 8,
        depth: 12,
        voxel_m: VOXEL_M,
        seed: 91,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..12 {
        for x in 0..i64::from(width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

// ------------------------------------------------------------------ 1. ties grow near and calm

/// **A tie grows only while two hounds are near and calm** (plan §2 "Update rule"; decision:
/// ties come from time together). Two unbonded grown hounds facing each other on a 40 m ring,
/// the sense pass alone run over the same eight sensings each:
/// - 1 m apart (inside `bond_near_m` 1.5), awake: both gain a tie;
/// - 3 m apart: each senses the other (a kin track) but they are not near: no tie;
/// - 15 m apart, beyond every sense range set (6 m): no tie;
/// - 1 m apart, both resting (light rest, so they still sense): a tie, larger than awake
///   (`together_rest_weight` 3);
/// - 1 m apart, one fleeing (its flight running): neither gains, the fleeing one included.
///
/// Growth per sensing is set to 5 % of the way (`familiar_after` 20 sensing intervals).
#[test]
fn a_tie_grows_only_between_calm_hounds_near_each_other() {
    let w = wide_plain(160);
    let mut c = config();
    let stagger = c.perception.stagger_ticks();
    let s = c.founders[VH.index()].social.as_mut().unwrap();
    s.familiar_after_days = 20.0 * stagger as f64 * DT / c.life.ecological_day_s;
    let senses = &mut c.founders[VH.index()].senses;
    senses.sight_m = 6.0;
    senses.sight_night_m = 6.0;
    senses.hearing_m = 6.0;
    senses.tremor_m = 6.0;
    c.founders[VH.index()].rest.rest_sense = 1.0;
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Arm {
        Awake,
        Resting,
        Fleeing,
    }
    // (a's tie to b, b's tie to a, whether a tracked b at the last sensing).
    let run = |d_m: f64, arm: Arm| -> (f64, f64, bool) {
        let mut f = Fauna::new(c.clone());
        f.set_births_enabled(false);
        let a = introduce(&mut f, &w, VH, StartingStores::FULL);
        let b = introduce(&mut f, &w, VH, StartingStores::FULL);
        place(&mut f, a, 10.0, 1.5, EAST);
        place(&mut f, b, 10.0 + d_m, 1.5, WEST);
        for id in [a, b] {
            let mut x = animal_mut(&mut f, id);
            x.pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
            x.emergency = false;
            if arm == Arm::Resting {
                x.state = crate::State::Asleep;
                x.doze.light = true;
            }
        }
        if arm == Arm::Fleeing {
            f.side_mut(|s| s.percepts.entry(a).or_default().vigil.fleeing = true);
        }
        assert_eq!((tie_of(&f, a, b), tie_of(&f, b, a)), (0.0, 0.0), "fixture: strangers");
        sense_for(&mut f, &w, 8 * stagger);
        let tracked = f.side().percepts.get(&a).is_some_and(|p| p.track(b).is_some());
        (tie_of(&f, a, b), tie_of(&f, b, a), tracked)
    };
    let (ab, ba, seen) = run(1.0, Arm::Awake);
    assert!(seen, "fixture: a senses b at 1 m");
    assert!(ab > 0.0 && ba > 0.0, "near and calm: both gain ({ab}, {ba})");
    let (ab3, ba3, seen3) = run(3.0, Arm::Awake);
    assert!(seen3, "fixture: at 3 m b is still a sensed kin track");
    assert_eq!((ab3, ba3), (0.0, 0.0), "sensed but beyond bond_near_m: no tie");
    let (ab15, ba15, seen15) = run(15.0, Arm::Awake);
    assert!(!seen15, "fixture: at 15 m b is beyond sensing");
    assert_eq!((ab15, ba15), (0.0, 0.0), "never within sensing: no tie");
    let (abr, bar, seenr) = run(1.0, Arm::Resting);
    assert!(seenr, "fixture: in light rest a still senses b");
    assert!(abr > 0.0 && bar > 0.0, "resting together: both gain ({abr}, {bar})");
    assert!(abr > ab && bar > ba, "resting together grows faster than awake: rest ({abr}, {bar}), awake ({ab}, {ba})");
    let (abf, baf, seenf) = run(1.0, Arm::Fleeing);
    assert!(seenf, "fixture: the fleeing one senses its neighbour");
    assert_eq!((abf, baf), (0.0, 0.0), "one fleeing: neither gains in that time");
}

// ------------------------------------------------------------------ 2. pairing

/// **Mate choice: the least related first, before tie strength; a relative at or above
/// `kin_close_r` only after the patience time, and then the least related of them** (decision
/// 2 follow-up, plan question 2). Hounds `a` and five suitors, pedigrees hand-built from two
/// grandparents `g1`, `g2` with two children `p1`, `p2`:
/// `a` = p1 × x; full sibling `s` = p1 × x (r ½); half sibling `h` = p1 × z (¼); first cousin
/// `c` = p2 × y (⅛); `u` a founder (0). `u` is tied at 0.65 (just over `pair_level` 0.6), the
/// rest at 1.
#[test]
fn mate_choice_ranks_by_relatedness_before_tie_strength_and_waits_for_close_kin() {
    let w = clock_off(81);
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let ids: Vec<u64> = (0..5).map(|_| introduce(&mut f, &w, VH, StartingStores::FULL)).collect();
    let (a, s, h, c, u) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
    let syn = |n: u64| (1u64 << 61) | (0x700 + n);
    let (g1, g2, p1, p2, x, y, z) = (syn(1), syn(2), syn(3), syn(4), syn(5), syn(6), syn(7));
    let kp1 = Kin::of_birth(p1, (g1, None), Some((g2, None)));
    let kp2 = Kin::of_birth(p2, (g1, None), Some((g2, None)));
    let ka = Kin::of_birth(a, (p1, Some(&kp1)), Some((x, None)));
    let ks = Kin::of_birth(s, (p1, Some(&kp1)), Some((x, None)));
    let kh = Kin::of_birth(h, (p1, Some(&kp1)), Some((z, None)));
    let kc = Kin::of_birth(c, (p2, Some(&kp2)), Some((y, None)));
    for (id, k) in [(a, ka), (s, ks), (h, kh), (c, kc), (u, Kin::founder(u))] {
        set_kin(&mut f, id, k);
    }
    // The pedigree table (plan §2 "Relatedness"), as a fixture check.
    assert_eq!(relatedness(a, &ka, s, &ks), 0.5, "fixture: full siblings");
    assert_eq!(relatedness(a, &ka, h, &kh), 0.25, "fixture: half siblings");
    assert_eq!(relatedness(a, &ka, c, &kc), 0.125, "fixture: first cousins");
    assert_eq!(relatedness(a, &ka, u, &Kin::founder(u)), 0.0, "fixture: unrelated");
    for &o in &[s, h, c] {
        tie(&mut f, a, o, BondKind::Companion);
    }
    tie_at(&mut f, a, u, BondKind::Companion, 0.65);
    let first = |f: &Fauna| crate::bonded::first_choice(f, a);
    assert_eq!(first(&f), Some(u), "the unrelated suitor first, though its tie is the weakest");
    detach(&mut f, u);
    assert_eq!(first(&f), Some(c), "a cousin (under kin_close_r) needs no patience");
    detach(&mut f, c);
    assert_eq!(first(&f), None, "only close kin, before patience: no choice");
    let day_s = rules(&f).day_s;
    animal_mut(&mut f, a).age_ticks = (2.0 * day_s / DT).ceil() as u64 + 1;
    assert_eq!(first(&f), Some(h), "after patience: the half sibling before the full sibling");
    detach(&mut f, h);
    // BONDS-ODOUR (Wrysk 2026-12-06): siblings never pair; it was a preference before.
    assert_eq!(first(&f), None, "with no one else, still not the full sibling (a ban, not a preference)");
}

/// **A parent and its own young never pair, however long they wait; an unrelated newcomer
/// is taken at once** (plan question 2). A founded group of three (the pair `p`, `q` and
/// their grown young `y` by pedigree); `q` dies of age in a step. Then `p` and `y`, tied at
/// full strength and both past the patience time, step through many pair checks: no pairing.
/// An unrelated hound tied to both joins: one pairing, with it.
#[test]
fn a_widowed_parent_never_pairs_with_its_own_young_and_pairs_with_a_newcomer() {
    let w = clock_off(82);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let g = f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 3);
    assert_eq!(g.len(), 3, "fixture: a group of three");
    let (p, q, y) = (g[0], g[1], g[2]);
    assert_eq!(crate::bonded::living_mate(&f, p), Some(q), "fixture: p and q are mates");
    assert_eq!(f.kin_of(y).map(|k| k.parents), Some([p, q]), "fixture: y is their young");
    let age = animal(&f, q).age_ticks;
    animal_mut(&mut f, q).lifespan_ticks = age + 2;
    for _ in 0..10 {
        f.step_with(&w, &mut flora, 1);
    }
    assert!(f.view().animal(q).is_none(), "fixture: q died of age");
    assert_eq!(crate::bonded::living_mate(&f, p), None, "the widow's mate slot is cleared");
    assert!(f.bonds_of(p).iter().all(|b| b.peer != q), "no slot names the dead");
    let patient = (2.0 * rules(&f).day_s / DT).ceil() as u64 + 1;
    for id in [p, y] {
        animal_mut(&mut f, id).age_ticks = patient;
        drive(&mut f, id, 0.0, false);
    }
    tie(&mut f, p, y, BondKind::Companion);
    let before = f.ledger.pairings;
    for _ in 0..40 {
        f.step_with(&w, &mut flora, 1);
    }
    assert_eq!(f.ledger.pairings, before, "a parent and its young never pair");
    assert_eq!((crate::bonded::living_mate(&f, p), crate::bonded::living_mate(&f, y)), (None, None));
    let n = introduce(&mut f, &w, VH, StartingStores::FULL);
    let (x, z) = den_xz();
    place(&mut f, n, x + 0.5, z, WEST);
    drive(&mut f, n, 0.0, false);
    tie(&mut f, n, p, BondKind::Companion);
    tie(&mut f, n, y, BondKind::Companion);
    for _ in 0..20 {
        f.step_with(&w, &mut flora, 1);
    }
    assert_eq!(f.ledger.pairings, before + 1, "one pairing, with the newcomer");
    let m = crate::bonded::living_mate(&f, n).expect("the newcomer is paired");
    assert!(m == p || m == y, "the newcomer's mate is one of them: {m}");
    assert!(crate::bonded::living_mate(&f, if m == p { y } else { p }).is_none());
}

/// **Loners that meet on unmarked ground pair and settle a den there** (decision 2: loners can
/// form their own pack where there is room). Two denless, unbonded grown hounds held side by
/// side, awake and calm, with a fast `familiar_after`: within a bounded run their ties pass
/// `pair_level`, they pair, and the lower id holds a den within `den_search_m` of where it
/// stands, on a face no other body has freshly marked.
#[test]
fn loners_that_meet_on_unmarked_ground_pair_and_settle_a_den_there() {
    let w = clock_off(83);
    let mut c = config();
    let stagger = c.perception.stagger_ticks();
    c.founders[VH.index()].social.as_mut().unwrap().familiar_after_days = 10.0 * stagger as f64 * DT / c.life.ecological_day_s;
    c.founders[VH.index()].pack.as_mut().unwrap().den_search_m = 3.0;
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let a = introduce(&mut f, &w, VH, StartingStores::FULL);
    let b = introduce(&mut f, &w, VH, StartingStores::FULL);
    let (lo, hi) = (a.min(b), a.max(b));
    place(&mut f, lo, 6.0, 1.5, EAST);
    place(&mut f, hi, 6.75, 1.5, WEST);
    for id in [a, b] {
        drive(&mut f, id, 0.0, false);
    }
    assert_eq!((f.den_of(a), f.den_of(b)), (None, None), "fixture: loners hold no den");
    let mut settled = None;
    for _ in 0..600 {
        f.step_with(&w, &mut flora, 1);
        if crate::bonded::living_mate(&f, lo) == Some(hi) && f.den_of(lo).is_some() {
            settled = f.den_of(lo);
            break;
        }
    }
    let den = settled.expect("the two loners paired and the lower settled a den");
    let (dx, dz) = crate::pack::centre(den, VOXEL_M);
    let me = animal(&f, lo);
    let d = ((dx - me.pose.x).powi(2) + (dz - me.pose.z).powi(2)).sqrt();
    assert!(d <= 3.0 + 1e-9, "the den is within den_search_m of it: {d} m");
    // BONDS-ODOUR: marks name packs by key; the pair's own are the keys of their odours.
    let own: Vec<u64> = [lo, hi].iter().filter_map(|&id| f.odour_of(id).and_then(|o| o.key())).collect();
    let others: Vec<u64> = f.fresh_markers_at(VH, den, &w.view()).into_iter().filter(|m| !own.contains(m)).collect();
    assert!(others.is_empty(), "the den is on ground no other body marked: {others:?}");
}

// ------------------------------------------------------------------ 3. litters

/// A breeding config: conception at once for a carrier able to (no hold beyond 1.5 s, no
/// litter interval, no condition floor, any time of year), a one-second gestation.
fn breeding_config() -> FaunaConfig {
    let mut c = config();
    let p = &mut c.founders[VH.index()];
    let pk = p.pack.as_mut().unwrap();
    pk.litter_interval_s = 0.0;
    pk.breed_reserve_fraction = 0.0;
    p.core.reserve_cap = 10.0;
    p.core.reproduction = crate::Reproduction {
        surplus_floor: 0.0,
        surplus_hold_s: 1.5,
        gestation_s: 1.0,
        birth_interval_s: 0.05,
        litters_per_year: 0,
        breeding_after_dry_days: 0.0,
        breeding_phase: 0.0,
        breeding_window: 1.0,
        ..p.core.reproduction
    };
    c
}

/// A founded pair at [`den`], held on the den, `lo` fed to 0.6 of its cap and `hi` to 0.95:
/// the world, the fauna and the two ids (lower first).
fn breeding_pair(c: FaunaConfig, seed: u64) -> (World, Fauna, u64, u64) {
    let w = clock_off(seed);
    let mut f = Fauna::new(c);
    let g = f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 2);
    assert_eq!(g.len(), 2, "fixture: a pair");
    let (lo, hi) = (g[0].min(g[1]), g[0].max(g[1]));
    let (x, z) = den_xz();
    place(&mut f, lo, x - 0.25, z, EAST);
    place(&mut f, hi, x + 0.25, z, WEST);
    for (id, fed) in [(lo, 0.6), (hi, 0.95)] {
        drive(&mut f, id, 0.0, false);
        set_fed(&mut f, id, fed);
    }
    (w, f, lo, hi)
}

/// Step at most `max` ticks; the tick count and the bodies carrying when a gestation opened.
fn until_conceived(f: &mut Fauna, w: &World, max: u32) -> Option<(u32, Vec<u64>)> {
    let mut flora = Flora::new(FloraConfig::default());
    let opened = f.ledger.gestations_opened;
    for t in 1..=max {
        f.step_with(w, &mut flora, 1);
        if f.ledger.gestations_opened > opened {
            let carrying = f.animals().iter().filter(|a| a.reproduction.escrow.is_some()).map(|a| a.id).collect();
            return Some((t, carrying));
        }
    }
    None
}

/// **Conception needs a living mate met recently and the shared den, the better fed carrying;
/// one litter per den at a time** (plan question 1, 3, 4), through the stepped births lane:
/// - the pair conceives, and the carrier is the better fed (the higher id here, so a "lower id
///   carries" rule fails);
/// - its mate dead (of age, in a step): the widow does not conceive in twice that time;
/// - its mate not met within `mate_recent_days` (set to 0.5 s; the mate held 8 m away, out of
///   every sense, its den still the same): no conception;
/// - a second mated pair holding the same den, with a dependent young of the first carrier
///   there: no one conceives.
#[test]
fn conception_needs_a_living_recent_mate_at_a_shared_den_with_no_brood() {
    let c = breeding_config();
    let (w, mut f, lo, hi) = breeding_pair(c.clone(), 84);
    let (t, carrying) = until_conceived(&mut f, &w, 200).expect("control: the pair conceives");
    assert_eq!(carrying, vec![hi], "the better fed carries");
    let wait = 2 * t + 40;

    let (w, mut f, lo2, hi2) = breeding_pair(c.clone(), 84);
    assert_eq!((lo2, hi2), (lo, hi), "fixture: the same pair");
    let age = animal(&f, lo).age_ticks;
    animal_mut(&mut f, lo).lifespan_ticks = age + 2;
    let got = until_conceived(&mut f, &w, wait);
    assert!(f.view().animal(lo).is_none(), "fixture: the mate died");
    assert_eq!(got, None, "a widow does not conceive");

    let mut stale = c.clone();
    stale.founders[VH.index()].social.as_mut().unwrap().mate_recent_days = 0.5 / stale.life.ecological_day_s;
    let senses = &mut stale.founders[VH.index()].senses;
    senses.sight_m = 3.0;
    senses.sight_night_m = 3.0;
    senses.hearing_m = 3.0;
    senses.tremor_m = 3.0;
    let (w, mut f, lo, _) = breeding_pair(stale, 84);
    let (x, z) = den_xz();
    place(&mut f, lo, x - 6.0, z, EAST);
    assert_eq!(until_conceived(&mut f, &w, wait), None, "a mate not met recently");

    let (w, mut f, lo, hi) = breeding_pair(c.clone(), 84);
    let young = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
    make_dependent(&mut f, young, hi);
    place(&mut f, young, x, z + 0.25, EAST);
    drive(&mut f, young, 0.0, false);
    let m = introduce(&mut f, &w, VH, StartingStores::FULL);
    let n = introduce(&mut f, &w, VH, StartingStores::FULL);
    tie(&mut f, m, n, BondKind::Mate);
    for (k, id) in [m, n].into_iter().enumerate() {
        set_den(&mut f, id, Some(den()));
        place(&mut f, id, x + 0.5 * k as f64, z - 0.25, EAST);
        drive(&mut f, id, 0.0, false);
        set_fed(&mut f, id, 0.95);
    }
    assert!(crate::social::dependent(f.config(), &animal(&f, young)), "fixture: a dependent young at the den");
    assert_eq!(until_conceived(&mut f, &w, wait), None, "a second pair at a den holding a litter does not conceive (nor does the first)");
    let _ = lo;
}

/// **At a mate's death the survivor's slot is cleared, it can pair again, and the litter
/// already born is still raised** (plan question 3). A founded pair at its den with a
/// dependent young of `q` (the carrier); `q` dies of age in a step. The survivor `p`, at the
/// den, feeds the begging young (provisioning by place, not by parentage), and an unrelated
/// grown hound tied to `p` is `p`'s first choice.
#[test]
fn after_a_mates_death_the_survivor_can_pair_again_and_still_feeds_the_litter() {
    let mut c = config();
    let pk = c.founders[VH.index()].pack.as_mut().unwrap();
    pk.provision_rate_per_s = 0.01;
    pk.provision_reserve_fraction = 0.25;
    pk.provision_efficiency = 1.0;
    pk.den_radius_m = 2.0;
    let w = clock_off(85);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let g = f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 2);
    let (p, q) = (g[0], g[1]);
    let young = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
    make_dependent(&mut f, young, q);
    let age = animal(&f, q).age_ticks;
    animal_mut(&mut f, q).lifespan_ticks = age + 2;
    for _ in 0..10 {
        f.step_with(&w, &mut flora, 1);
    }
    assert!(f.view().animal(q).is_none(), "fixture: q died");
    assert_eq!(crate::bonded::living_mate(&f, p), None, "the survivor's mate slot is cleared");
    let n = introduce(&mut f, &w, VH, StartingStores::FULL);
    tie(&mut f, p, n, BondKind::Companion);
    assert_eq!(crate::bonded::first_choice(&f, p), Some(n), "the survivor can pair again");
    // The young at the den, begging; the survivor there with reserve to give.
    let (x, z) = den_xz();
    place(&mut f, p, x, z, EAST);
    place(&mut f, young, x + 0.25, z, WEST);
    place(&mut f, n, x + 6.0, z, WEST);
    set_fed(&mut f, p, 1.0);
    {
        let mut y = animal_mut(&mut f, young);
        y.stomach = crate::Stomach::default();
        y.reserve = 0.0;
        y.eating = true;
    }
    {
        let mut a = animal_mut(&mut f, p);
        a.stomach = crate::Stomach::default();
    }
    assert!(crate::social::dependent(f.config(), &animal(&f, young)), "fixture: still dependent");
    assert_eq!(f.den_of(p), Some(den()), "fixture: the survivor's den");
    let before = animal(&f, young).reserve;
    let view = w.view();
    f.lane(|cx| crate::pack::upkeep(cx, &view));
    assert!(animal(&f, young).reserve > before, "the survivor feeds the dead carrier's young");
}

// ------------------------------------------------------------------ 4. care

/// A grown hound founded at [`den`] holding it, with full reserve and an empty stomach (so it
/// gives from reserve); `own` its dependent young and `other` an unrelated one (another
/// hound's, that hound far away), both at the den, begging, stomachs empty, at the given
/// reserve fractions.
fn den_with_two_young(c: FaunaConfig, own_fed: f64, other_fed: f64) -> (World, Fauna, u64, u64, u64) {
    let w = clock_off(86);
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let giver = f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 1)[0];
    let stranger = introduce(&mut f, &w, VH, StartingStores::FULL);
    let own = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
    let other = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.0 });
    make_dependent(&mut f, own, giver);
    make_dependent(&mut f, other, stranger);
    set_den(&mut f, other, Some(den()));
    let (x, z) = den_xz();
    place(&mut f, giver, x, z, EAST);
    place(&mut f, own, x + 0.25, z, WEST);
    place(&mut f, other, x - 0.25, z, EAST);
    place(&mut f, stranger, x + 5.5, z, WEST);
    set_fed(&mut f, giver, 1.0);
    animal_mut(&mut f, giver).stomach = crate::Stomach::default();
    for (id, fed) in [(own, own_fed), (other, other_fed)] {
        set_fed(&mut f, id, fed);
        let mut y = animal_mut(&mut f, id);
        y.stomach = crate::Stomach::default();
        y.eating = true;
    }
    (w, f, giver, own, other)
}

fn care_config() -> FaunaConfig {
    let mut c = config();
    let pk = c.founders[VH.index()].pack.as_mut().unwrap();
    pk.provision_reserve_fraction = 0.25;
    pk.provision_efficiency = 1.0;
    pk.provision_scramble = false;
    pk.den_radius_m = 2.0;
    c
}

/// **Adults at a den feed the dependants there, their own first** (plan §2 "Adoption"): a
/// tick's ration that fills a tenth of its own young's room all goes to its own young, though
/// the unrelated young is hungrier (a "hungriest first" order would feed it); with its own
/// young sated (not begging, no room), the unrelated one is fed.
#[test]
fn an_adult_feeds_its_own_young_before_a_hungrier_unrelated_one() {
    let probe = den_with_two_young(care_config(), 0.5, 0.1);
    let room = 0.5 * reserve_cap(&probe.1, probe.3);
    let body = animal(&probe.1, probe.2).body;
    let mut c = care_config();
    c.founders[VH.index()].pack.as_mut().unwrap().provision_rate_per_s = 0.1 * room / (body * DT);
    let (w, mut f, _, own, other) = den_with_two_young(c.clone(), 0.5, 0.1);
    let before = (animal(&f, own).reserve, animal(&f, other).reserve);
    let view = w.view();
    f.lane(|cx| crate::pack::upkeep(cx, &view));
    let got = (animal(&f, own).reserve - before.0, animal(&f, other).reserve - before.1);
    assert!(got.0 > 0.0, "its own young is fed: {got:?}");
    assert_eq!(got.1, 0.0, "the ration all went to its own young first: {got:?}");
    // Its own young full and quiet: the unrelated one is fed.
    let (w, mut f, _, own, other) = den_with_two_young(c, 1.0, 0.1);
    animal_mut(&mut f, own).eating = false;
    let before = animal(&f, other).reserve;
    let view = w.view();
    f.lane(|cx| crate::pack::upkeep(cx, &view));
    assert!(animal(&f, other).reserve > before, "then the unrelated young at the den is fed");
}

/// **An unrelated abandoned dependant at a den survives where an unfed one starves** (decision
/// 3: abandoned young are taken in). A dependant whose carrier is gone (removed from the world),
/// at a den, its reserve all but spent and `pup_starves_on_empty` on; stepped with an adult
/// holding that den beside it, and without. Unfed it starves within a bounded run; fed it is
/// alive at the same tick.
#[test]
fn an_abandoned_dependant_at_a_den_survives_where_an_unfed_one_starves() {
    let mut c = care_config();
    let pk = c.founders[VH.index()].pack.as_mut().unwrap();
    pk.pup_starves_on_empty = true;
    pk.provision_rate_per_s = 0.05;
    let run = |with_adult: bool| -> (World, Fauna, u64) {
        let (w, mut f, giver, own, other) = den_with_two_young(c.clone(), 1.0, 0.0);
        let stranger = animal(&f, other).mother.expect("fixture: a carrier");
        f.remove_body(stranger).expect("the carrier is gone");
        f.remove_body(own).expect("only the abandoned young");
        if !with_adult {
            f.remove_body(giver).expect("no adult");
        } else {
            drive(&mut f, giver, 0.0, false);
        }
        drive(&mut f, other, 0.0, false);
        let cap = reserve_cap(&f, other);
        {
            let mut y = animal_mut(&mut f, other);
            y.reserve = 1e-6 * cap;
            y.fuel = 0.0;
        }
        (w, f, other)
    };
    let (w, mut unfed, pup) = run(false);
    let mut flora = Flora::new(FloraConfig::default());
    let mut died = None;
    for t in 1..=400u32 {
        unfed.step_with(&w, &mut flora, 1);
        if unfed.view().animal(pup).is_none() {
            died = Some(t);
            break;
        }
    }
    let died = died.expect("fixture: unfed, the abandoned young starves");
    assert!(unfed.ledger.pups_starved >= 1, "it starved");
    let (w, mut fed, pup) = run(true);
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..(2 * died + 20) {
        fed.step_with(&w, &mut flora, 1);
    }
    assert!(fed.view().animal(pup).is_some(), "an adult at its den keeps the abandoned young alive (unfed it died at tick {died})");
}

// ------------------------------------------------------------------ 5. no size limit

/// **No hound is removed or dispersed for group size, at any size** (plan question 5): twelve
/// grown hounds and four young coming of age on one den, dispersal on at `group_max` 1 at
/// independence and `pack_size` 2; every body is still in the world after the young come of
/// age, and no dispersal is booked.
#[test]
fn no_hound_is_removed_from_a_large_group() {
    let mut c = config();
    let p = &mut c.founders[VH.index()];
    p.dispersal = crate::Dispersal { enabled: true, group_max: 1, at: crate::DispersalAt::Independent };
    p.herding.comfort_m = 3.0;
    let pk = p.pack.as_mut().unwrap();
    pk.pack_size = 2;
    pk.independence_age_s = 4.0 * DT;
    let w = clock_off(87);
    let mut flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let grown: Vec<u64> = (0..12).map(|_| introduce(&mut f, &w, VH, StartingStores::FULL)).collect();
    crate::test_social::make_group(&mut f, &grown, den(), true);
    let young: Vec<u64> = (0..4).map(|_| introduce(&mut f, &w, VH, StartingStores { body: 0.6, reserve: 0.5 })).collect();
    for &y in &young {
        make_dependent(&mut f, y, grown[0]);
        animal_mut(&mut f, y).age_ticks = 1;
    }
    let (x, z) = den_xz();
    for (k, &id) in grown.iter().chain(&young).enumerate() {
        place(&mut f, id, x - 2.0 + 0.25 * k as f64, z, EAST);
    }
    let all = hounds(&f);
    assert_eq!(all.len(), 16, "fixture: sixteen hounds");
    for _ in 0..10 {
        f.step_with(&w, &mut flora, 1);
    }
    assert!(young.iter().all(|&y| !crate::social::dependent(f.config(), &animal(&f, y))), "fixture: the young came of age");
    assert_eq!(hounds(&f), all, "every hound is still in the world");
    assert_eq!(f.ledger.dispersed_by_founder[VH.index()], 0, "no dispersal booked");
}

// ------------------------------------------------------------------ 6. calls

/// **A regroup howl is heeded from a packmate and not from a stranger or a known neighbour; a
/// hunt cue is heard the same way** (decision 1: calls carry identity, recognised through the
/// hearer's own bonds). A founded hound `h`; within 2 m of it a packmate (tied both ways at 1),
/// a neighbour (a companion at 0.4, under `group_level`) and a stranger (no tie). Each, alone,
/// howls (and gives a hunt cue) through the call path; the hearer hears it, and its tactic
/// remembers the howl's point only for the packmate's.
#[test]
fn a_regroup_howl_is_heeded_from_a_packmate_and_not_from_a_neighbour_or_stranger() {
    let kinds = crate::calls::kinds_of(VH);
    let howl = kinds.iter().position(|k| *k == "regroup_howl").expect("the Veilhound howls");
    let cue = kinds.iter().position(|k| *k == "hunt_cue").expect("the Veilhound cues");
    let mut c = config();
    c.founders[VH.index()].pack.as_mut().unwrap().tactics.heed_howl = true;
    let calls = &mut c.founders[VH.index()].calls;
    calls.range_m = 10.0;
    calls.keep_s = 30.0;
    let w = clock_off(88);
    let flora = Flora::new(FloraConfig::default());
    // (relation of the howl as heard, of the cue as heard, the hearer's remembered howl tick).
    let run = |who: &str| -> (u8, u8, u64) {
        let mut f = Fauna::new(c.clone());
        f.set_births_enabled(false);
        let h = f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 1)[0];
        let o = introduce(&mut f, &w, VH, StartingStores::FULL);
        let (x, z) = den_xz();
        place(&mut f, h, x, z, EAST);
        place(&mut f, o, x + 2.0, z, WEST);
        for id in [h, o] {
            animal_mut(&mut f, id).pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
        }
        match who {
            "packmate" => tie(&mut f, h, o, BondKind::Companion),
            "neighbour" => tie_at(&mut f, h, o, BondKind::Companion, 0.4),
            _ => {}
        }
        f.tick = 100;
        let view = w.view();
        let i = index(&f, o);
        let sent = f.lane(|cx| crate::calls::emit(cx, i, howl) && crate::calls::emit(cx, i, cue));
        assert!(sent, "fixture: {who} calls");
        f.lane(|cx| crate::calls::hear(cx, &view));
        let rec = |k: usize| crate::calls::heard(&f, h).iter().find(|r| usize::from(r.kind) == k).map(|r| r.relation);
        let (rh, rc) = (rec(howl).expect("fixture: the howl is heard"), rec(cue).expect("fixture: the cue is heard"));
        let hi = index(&f, h);
        let _ = f.lane(|cx| crate::pack::tactics::tactic(cx, hi, &view, &flora.view(), false, 1.0, crate::Actions::REST, None));
        let mem = f.side().hounds.get(&h).map_or(0, |m| m.howl_tick);
        (rh, rc, mem)
    };
    let (rh, rc, mem) = run("packmate");
    assert_eq!((rh, rc), (crate::calls::PACKMATE, crate::calls::PACKMATE), "a packmate's voice");
    assert!(mem > 0, "a packmate's howl is heeded");
    for who in ["neighbour", "stranger"] {
        let (rh, rc, mem) = run(who);
        let want = if who == "neighbour" { crate::calls::NEIGHBOUR } else { crate::calls::STRANGER };
        assert_eq!((rh, rc), (want, want), "a {who}'s voice");
        assert!(!crate::calls::from_own(&crate::calls::CallRecord { relation: rh, ..Default::default() }), "a {who}'s call is not its group's");
        assert_eq!(mem, 0, "a {who}'s howl is ignored");
    }
}

// ------------------------------------------------------------------ 7. marks

/// **A hound lays marks only on ground not foreign to it, and only holding a den** (plan §2
/// "Marks"; decision 1; BONDS-ODOUR: marks carry the pack's odour; BONDS-ODOUR2: only a hound
/// with a mate marks, so `h` is the first of a founded pair, its mate off its cell). `h` awake
/// on its den cell, the sense pass run for two sensings, the cell:
/// - unmarked: its pack's mark is there (it laid it);
/// - freshly marked by a hound of another odour: foreign ground, no mark of its pack;
/// - freshly marked by a packmate (one odour): its own ground, its pack's mark is there;
/// - the same hound with no den, on unmarked ground: none.
#[test]
fn a_hound_marks_unmarked_or_own_ground_and_never_foreign_ground_or_without_a_den() {
    let w = clock_off(89);
    let c = config();
    let stagger = c.perception.stagger_ticks();
    // Whether `h`'s pack has a mark in `h`'s cell after the sensings.
    let run = |other_marks: Option<&str>, denless: bool| -> bool {
        let mut f = Fauna::new(c.clone());
        f.set_births_enabled(false);
        let pair = f.found_group(&w, den(), VH, StartingStores::FULL, EAST, 2);
        let (h, m) = (pair[0], pair[1]);
        let o = introduce(&mut f, &w, VH, StartingStores::FULL);
        let (x, z) = den_xz();
        place(&mut f, h, x, z, EAST);
        place(&mut f, m, x - 4.0, z, WEST);
        place(&mut f, o, x + 5.0, z, WEST);
        f.tick = 50;
        let site = animal(&f, h).site;
        assert!(crate::bonded::living_mate(&f, h) == Some(m), "fixture: h is mated");
        match other_marks {
            Some("packmate") => {
                tie(&mut f, h, o, BondKind::Companion);
                mark(&mut f, &w.view(), site, o);
            }
            Some(_) => {
                assert!(!crate::pack::packmate(&f, h, o), "fixture: another odour");
                mark(&mut f, &w.view(), site, o)
            }
            None => {}
        }
        if denless {
            set_den(&mut f, h, None);
        }
        sense_for(&mut f, &w, 2 * stagger);
        let r = rules(&f);
        let a = animal(&f, h);
        let cell = MarkCell::at(a.pose.x, a.pose.z, 48.0 * VOXEL_M, r.social.mark_cell_m);
        let smell = f.odour_of(h).expect("every hound carries an odour");
        f.marks.laid_by(&r, cell, &smell).is_some()
    };
    assert!(run(None, false), "unmarked ground: it marks");
    assert!(!run(Some("stranger"), false), "a stranger's fresh mark: foreign ground, no mark");
    assert!(run(Some("packmate"), false), "a packmate's fresh mark: its own ground, it marks");
    assert!(!run(None, true), "no den: no mark");
}

// ------------------------------------------------------------------ 8. the dead

/// **Hounds do not eat hounds** (plan question 6): a hungry Veilhound on its own heuristic,
/// a dead Veilhound under its mouth and nothing else, steps 300 ticks: nothing is eaten and the
/// body lies where it was laid (its pose and site unchanged). The
/// same hound with a dead shredder there eats in that time (control); a hungry lanternjaw
/// over the dead Veilhound eats it.
#[test]
fn a_hungry_veilhound_does_not_eat_a_dead_veilhound_and_another_eater_does() {
    let w = clock_off(90);
    let mut c = config();
    c.hunt.meal_first = true;
    c.founders[VH.index()].hunter.as_mut().unwrap().leaves_own_dead = true;
    let lj = Founder::Lanternjaw;
    type Lies = Option<(Site, f64, f64)>;
    // (carrion eaten by `eater`'s lineage, where the body lay when laid and after).
    let run = |eater: Founder, dead: Founder| -> (f64, Lies, Lies) {
        let mut flora = Flora::new(FloraConfig::default());
        let mut f = Fauna::new(c.clone());
        f.set_births_enabled(false);
        let e = introduce(&mut f, &w, eater, StartingStores { body: 1.0, reserve: 0.3 });
        place(&mut f, e, 4.0, 1.5, EAST);
        {
            let mut a = animal_mut(&mut f, e);
            a.pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
            a.eating = true;
            a.stomach = crate::Stomach::default();
        }
        let teachers = f.config.teachers;
        f.controllers.set(e, crate::controller::heuristic(eater, teachers));
        let a = animal(&f, e);
        let g = f.config.founder(eater).body_at(a.body);
        let view = w.view();
        let cols = crate::body::mouth_columns(&view, &a.pose, &g);
        let (mx, mz) = cols[0];
        let site = Site { x: mx.rem_euclid(i64::from(view.config.width)) as u32, y: a.site.y, z: mz };
        let body = f.lay_remains(site, dead, 0.5, 0.0, VOXEL_M).expect("a body is laid");
        let lies = |f: &Fauna| f.view().remains.iter().find(|r| r.id == body).map(|r| (r.site, r.pose.x, r.pose.z));
        let laid = lies(&f);
        for _ in 0..300 {
            f.step_with(&w, &mut flora, 1);
        }
        let ate = f.ledger.eaten_carrion_by_founder[eater.index()];
        (ate, laid, lies(&f))
    };
    let (ate, laid, after) = run(VH, VH);
    assert_eq!(ate, 0.0, "a Veilhound does not eat a dead Veilhound");
    assert!(after.is_some(), "the body still lies there");
    assert_eq!(after, laid, "the body lies where it was laid");
    let (control, ..) = run(VH, Founder::Blind);
    assert!(control > 0.0, "control: the same hound eats a dead shredder in that time");
    let (other, ..) = run(lj, VH);
    assert!(other > 0.0, "a lanternjaw eats the dead Veilhound");
}

// ------------------------------------------------------------------ 10. threads

/// **The same world at one thread and at four stays identical through a pairing, a birth and a
/// death** (plan §4 P2): two unpaired grown companions at a shared den (so they pair, then
/// conceive and give birth under [`breeding_config`]) and a third hound that dies of age at
/// tick 30; 200 ticks at each thread count; the saves are equal byte for byte.
#[test]
fn one_and_four_threads_give_one_world_through_pairing_birth_and_death() {
    let w = clock_off(91);
    let mut base = Fauna::new(breeding_config());
    let a = introduce(&mut base, &w, VH, StartingStores::FULL);
    let b = introduce(&mut base, &w, VH, StartingStores::FULL);
    let old = introduce(&mut base, &w, VH, StartingStores::FULL);
    tie(&mut base, a, b, BondKind::Companion);
    let (x, z) = den_xz();
    for (k, &id) in [a, b, old].iter().enumerate() {
        set_den(&mut base, id, Some(den()));
        place(&mut base, id, x - 0.25 + 0.5 * k as f64, z, EAST);
        set_fed(&mut base, id, 0.9);
    }
    let age = animal(&base, old).age_ticks;
    animal_mut(&mut base, old).lifespan_ticks = age + 30;
    let run = |threads: usize| -> (Vec<u8>, u64, u64, bool) {
        let mut f = base.clone();
        f.set_pool_threads(threads);
        let mut flora = Flora::new(FloraConfig::default());
        for _ in 0..200 {
            f.step_with(&w, &mut flora, 1);
        }
        (f.save(), f.ledger.pairings, f.ledger.births, f.view().animal(old).is_none())
    };
    let (one, pairs, births, dead) = run(1);
    assert!(pairs >= 1 && births >= 1 && dead, "fixture: a pairing ({pairs}), a birth ({births}) and a death ({dead})");
    let (four, ..) = run(4);
    assert!(one == four, "one thread and four give the same world");
}
