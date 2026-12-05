//! BONDS-T1, the independent pass over stage 1's social core (the bond plan of 2026-12-04 §2
//! and the P1 row of §4): the bond table, the pedigree, the identified marks and the pack
//! read-out, through their own tables with no layer.
//!
//! Every expectation is worked by hand from the plan's rules, at explicit knobs chosen away
//! from the shipped ones (four slots, dyadic thresholds, a 100 s world day), so a rule that
//! reads a shipped default instead of its table lands somewhere else.

use crate::DT;
use crate::Social;
use crate::bonds::{BondKind, Bonds, Rules};
use crate::kin::{Kin, relatedness};
use crate::marks::{MarkCell, MarkClass, MarkField, class_of};
use crate::social::{Group, ReadOut, Seat, read_out};

const DAY_S: f64 = 100.0;

/// The knobs these tests depend on, each set here.
fn social() -> Social {
    Social {
        bond_slots: 4,
        familiar_after_days: 2.0,
        half_fade_days: 3.0,
        together_rest_weight: 3.0,
        familiar_level: 0.375,
        group_level: 0.625,
        bond_drop: 0.0625,
        pair_level: 0.6875,
        mark_cell_m: 3.0,
        mark_half_life_days: 1.5,
        mark_fresh: 0.125,
        ..Social::VEILHOUND
    }
}

fn rules() -> Rules {
    Rules { social: social(), day_s: DAY_S }
}

fn ticks(s: f64) -> u64 {
    (s / DT).round() as u64
}

/// Time together for the tests' lineage: 2 days of 100 s.
const F_S: f64 = 200.0;
/// A tie's half-life apart: 3 days of 100 s.
const H_S: f64 = 300.0;

fn close(a: f64, b: f64, what: &str) {
    assert!((a - b).abs() < 1e-6, "{what}: {a} vs {b}");
}

// ------------------------------------------------------------------------------- 1. growth

#[test]
fn a_tie_grows_by_the_update_rule_and_faster_resting_together() {
    let r = rules();
    assert_eq!(r.familiar_after_s(), F_S, "fixture: 2 days of 100 s");
    // Plain time together, a tenth of F at a time, no time between (no fade):
    // 0 + 0.1 (1 - 0) = 0.1, then 0.1 + 0.1 (1 - 0.1) = 0.19.
    let mut plain = Bonds::default();
    assert!(plain.grow(7, 0, &r, F_S / 10.0, 1.0, F_S));
    close(plain.strength(7, 0, &r), 0.1, "one step");
    assert!(plain.grow(7, 0, &r, F_S / 10.0, 1.0, F_S));
    close(plain.strength(7, 0, &r), 0.19, "two steps");
    // Resting together, weight 3: 0.3, then 0.3 + 0.3 (1 - 0.3) = 0.51.
    let mut resting = Bonds::default();
    let w = r.social.together_rest_weight;
    resting.grow(7, 0, &r, F_S / 10.0, w, F_S);
    close(resting.strength(7, 0, &r), 0.3, "one step resting");
    resting.grow(7, 0, &r, F_S / 10.0, w, F_S);
    close(resting.strength(7, 0, &r), 0.51, "two steps resting");
}

#[test]
fn growth_adds_to_the_faded_tie_not_the_stored_one() {
    let r = rules();
    let h = ticks(H_S);
    let mut t = Bonds::default();
    assert!(t.note(7, BondKind::Companion, 0.8, 1_000, &r, 0));
    // One half-fade apart it reads 0.4; half of F together then gives 0.4 + 0.5 (1 - 0.4) = 0.7
    // (from the stored 0.8 it would be 0.9).
    assert!(t.grow(7, 1_000 + h, &r, F_S / 2.0, 1.0, F_S));
    close(t.strength(7, 1_000 + h, &r), 0.7, "faded, then grown");
    assert_eq!(t.get(7, 1_000 + h, &r).unwrap().met, 1_000 + h, "met when grown");
}

#[test]
fn a_tie_never_exceeds_one() {
    let r = rules();
    let mut t = Bonds::default();
    // A step far past F at the largest weight would overshoot (30 × (1 - s)).
    for n in 0..50u64 {
        assert!(t.grow(7, n, &r, 10.0 * F_S, r.social.together_rest_weight, F_S));
        let s = t.strength(7, n, &r);
        assert!(s.is_finite() && s <= 1.0, "step {n}: {s}");
    }
    close(t.strength(7, 49, &r), 1.0, "saturated");
    // No time to familiarity at all, and an event asking more than 1.
    assert!(t.grow(8, 0, &r, 1.0, 1.0, 0.0));
    assert!(t.strength(8, 0, &r) <= 1.0);
    assert!(t.note(9, BondKind::Companion, 2.5, 0, &r, 0));
    assert!(t.strength(9, 0, &r) <= 1.0);
}

#[test]
fn apart_a_tie_halves_per_half_fade_and_never_grows() {
    let r = rules();
    let (met, h) = (1_000, ticks(H_S));
    let mut t = Bonds::default();
    t.note(3, BondKind::Companion, 0.8, met, &r, 0);
    close(t.strength(3, met + h / 2, &r), 0.8 / 2f64.sqrt(), "half a half-fade");
    close(t.strength(3, met + h, &r), 0.4, "one half-fade");
    close(t.strength(3, met + 2 * h, &r), 0.2, "two");
    close(t.strength(3, met + 3 * h, &r), 0.1, "three");
    // Four half-fades: 0.05, under bond_drop (0.0625): the slot is free and reads as none.
    assert_eq!(t.strength(3, met + 4 * h, &r), 0.0);
    assert!(t.get(3, met + 4 * h, &r).is_none());
    // Read only, never met again: it never rises.
    let mut last = f64::INFINITY;
    for k in 0..40 {
        let s = t.strength(3, met + k * h / 8, &r);
        assert!(s <= last, "it rose apart at {k}/8 half-fades");
        last = s;
    }
}

// ------------------------------------------------------------------------- 2. care ties

#[test]
fn a_dependent_young_care_tie_holds_at_group_level_however_long_apart() {
    let r = rules();
    let (met, h) = (500, ticks(H_S));
    let until = met + 1_000 * h;
    for kind in [BondKind::Young, BondKind::Parent] {
        let mut t = Bonds::default();
        t.note(9, kind, 0.9, met, &r, until);
        // A strong tie reads its own strength, not the floor: a quarter half-fade apart,
        // 0.9 × 0.5^0.25 ≈ 0.757, above group_level (0.625).
        close(t.strength(9, met + h / 4, &r), 0.9 * 0.5f64.powf(0.25), "a care tie fades above the floor like any other");
        // A thousand half-fades apart, up to the last dependent tick: at least group_level, and live.
        for now in [met + 10 * h, met + 999 * h, until - 1] {
            assert!(t.strength(9, now, &r) >= r.social.group_level, "{kind:?} at {now}");
            assert!(t.get(9, now, &r).is_some(), "{kind:?} live at {now}");
        }
        // Independent: the hold is gone; 1000 half-fades apart it reads as none.
        assert_eq!(t.strength(9, until, &r), 0.0, "{kind:?} at independence");
        assert!(t.get(9, until + 1, &r).is_none());
    }
}

#[test]
fn after_independence_a_care_tie_fades_as_a_companion_tie_does() {
    let r = rules();
    let h = ticks(H_S);
    let until = 50_000;
    // Met at strength 0.9 one tick before the young's independence.
    let mut care = Bonds::default();
    care.note(9, BondKind::Young, 0.9, until - 1, &r, until);
    let mut friend = Bonds::default();
    friend.note(9, BondKind::Companion, 0.9, until - 1, &r, 0);
    for k in [1, 2, 3] {
        let now = until - 1 + k * h;
        close(care.strength(9, now, &r), friend.strength(9, now, &r), "same history, same read");
        close(care.strength(9, now, &r), 0.9 * 0.5f64.powi(k as i32), "halved per half-fade");
    }
    // A care tie written with no dependent (care_until 0, a grown helper's) is never held.
    let mut grown = Bonds::default();
    grown.note(9, BondKind::Young, 0.9, 0, &r, 0);
    close(grown.strength(9, 2 * h, &r), 0.225, "a grown young's care tie fades");
}

// ------------------------------------------------------------------------- 3. a full table

/// Four slots: a weak mate (above bond_drop, under familiar_level), a dependent young, and two
/// friends at `f3` and `f4`.
fn full(f3: f64, f4: f64) -> Bonds {
    let r = rules();
    let mut t = Bonds::default();
    assert!(t.note(1, BondKind::Mate, 0.1, 0, &r, 0));
    assert!(t.note(2, BondKind::Young, 0.07, 0, &r, 1_000_000));
    assert!(t.note(3, BondKind::Companion, f3, 0, &r, 0));
    assert!(t.note(4, BondKind::Companion, f4, 0, &r, 0));
    assert_eq!(t.slots().len(), 4);
    t
}

fn keeps_mate_and_young(t: &Bonds, now: u64, when: &str) {
    let r = rules();
    assert_eq!(t.mate(now, &r), Some(1), "{when}: the mate's slot stays");
    assert_eq!(t.get(2, now, &r).map(|b| b.kind), Some(BondKind::Young), "{when}: the dependent young's slot stays");
    assert!(t.slots().len() <= 4, "{when}: never more than bond_slots");
}

#[test]
fn mate_and_dependent_young_slots_survive_any_crowd_of_newcomers() {
    let r = rules();
    let mut t = full(0.9, 0.2);
    // Newcomers by time together, each taking the weakest slot under familiar_level.
    for p in 100..130 {
        assert!(t.grow(p, 1, &r, F_S / 100.0, 1.0, F_S), "newcomer {p} finds the weak slot");
        assert!(t.slots().iter().any(|b| b.peer == p));
        keeps_mate_and_young(&t, 1, "growth");
        assert!(t.get(3, 1, &r).is_some(), "the strong friend stays");
    }
    // Newcomers by care events: they take unprotected slots whatever they read, then find none.
    for p in 200..220 {
        t.note(p, BondKind::Young, 1.0, 2, &r, 1_000_000);
        keeps_mate_and_young(&t, 2, "care events");
    }
    assert!(t.get(3, 2, &r).is_none(), "the friend gave way to a care event");
    // Newcomers by pairing writes elsewhere and contests never take a protected slot either.
    for p in 300..310 {
        t.note(p, BondKind::Rival { won: true }, 1.0, 3, &r, 0);
        t.note(p, BondKind::Companion, 1.0, 3, &r, 0);
        keeps_mate_and_young(&t, 3, "rivals and companions");
    }
}

#[test]
fn a_newcomer_replaces_the_weakest_slot_only_below_familiar_level() {
    let r = rules();
    let level = r.social.familiar_level;
    // The weakest unprotected slot at exactly familiar_level is kept (read at the tick it was
    // written, so it has not faded).
    let mut t = full(0.9, level);
    let before = t.clone();
    assert!(!t.grow(50, 0, &r, F_S / 10.0, 1.0, F_S), "growth");
    assert!(!t.note(51, BondKind::Companion, 0.9, 0, &r, 0), "a companion event");
    assert!(!t.note(52, BondKind::Rival { won: false }, 0.9, 0, &r, 0), "a contest");
    assert_eq!(t, before, "nothing written");
    // Just under it, the newcomer takes that slot and no other.
    let mut t = full(0.9, level - 0.01);
    assert!(t.grow(50, 0, &r, F_S / 10.0, 1.0, F_S));
    let peers: Vec<u64> = t.slots().iter().map(|b| b.peer).collect();
    assert!(peers.contains(&50) && !peers.contains(&4) && peers.contains(&3), "{peers:?}");
    keeps_mate_and_young(&t, 0, "one newcomer");
}

#[test]
fn a_birth_feeding_or_pairing_write_finds_a_place_in_a_full_table_of_friends() {
    let r = rules();
    // Birth: the carrier's young tie, in a table of a mate, a dependent and two strong friends.
    let mut t = full(0.9, 0.8);
    assert!(t.note(60, BondKind::Young, 1.0, 1, &r, 1_000_000), "birth write");
    assert_eq!(t.get(60, 1, &r).map(|b| b.kind), Some(BondKind::Young));
    assert!(t.get(4, 1, &r).is_none() && t.get(3, 1, &r).is_some(), "the weakest friend gave way");
    keeps_mate_and_young(&t, 1, "after a birth");
    // Feeding: the young's parent tie, its table full of strong friends.
    let mut young = Bonds::default();
    for p in 1..=4 {
        young.note(p, BondKind::Companion, 0.8 + 0.01 * p as f64, 0, &r, 0);
    }
    assert!(young.note(70, BondKind::Parent, 0.0, 1, &r, 1_000_000), "feeding write");
    assert_eq!(young.get(70, 1, &r).map(|b| b.kind), Some(BondKind::Parent));
    assert!(young.get(1, 1, &r).is_none(), "the weakest friend gave way");
    // Pairing: a mate slot, in a table full of strong friends.
    let mut single = young.clone();
    single.forget(70);
    single.note(71, BondKind::Companion, 0.99, 1, &r, 0);
    assert_eq!(single.slots().len(), 4);
    assert!(single.note(72, BondKind::Mate, r.social.pair_level, 2, &r, 0), "pairing write");
    assert_eq!(single.mate(2, &r), Some(72));
}

// ------------------------------------------------------------------------- 4. relatedness

/// A hand-built family. Founders 1-6. 10 and 11 are full siblings of 1 and 2, carried by
/// different parents; 12 is 3's with 1 (half sibling of 10 and 11). 20 is 4's, sired by 10;
/// 21 is carried by 11 and sired by 5 (first cousin of 20 through the other side).
fn family() -> Vec<(u64, Kin)> {
    let f = Kin::founder;
    let (k1, k2, k3, k4, k5) = (f(1), f(2), f(3), f(4), f(5));
    let k10 = Kin::of_birth(10, (1, Some(&k1)), Some((2, Some(&k2))));
    let k11 = Kin::of_birth(11, (2, Some(&k2)), Some((1, Some(&k1))));
    let k12 = Kin::of_birth(12, (3, Some(&k3)), Some((1, Some(&k1))));
    let k20 = Kin::of_birth(20, (4, Some(&k4)), Some((10, Some(&k10))));
    let k21 = Kin::of_birth(21, (11, Some(&k11)), Some((5, Some(&k5))));
    vec![(1, k1), (2, k2), (3, k3), (4, k4), (5, k5), (6, f(6)), (10, k10), (11, k11), (12, k12), (20, k20), (21, k21)]
}

fn r_of(fam: &[(u64, Kin)], a: u64, b: u64) -> f64 {
    let k = |id: u64| fam.iter().find(|(i, _)| *i == id).unwrap().1;
    relatedness(a, &k(a), b, &k(b))
}

#[test]
fn relatedness_follows_the_pedigree_table_both_ways() {
    let fam = family();
    let cases: [(u64, u64, f64, &str); 14] = [
        (1, 10, 0.5, "carrier and young"),
        (2, 10, 0.5, "sire and young"),
        (10, 20, 0.5, "sire and young, next generation"),
        (10, 11, 0.5, "full siblings, carriers swapped"),
        (10, 12, 0.25, "half siblings"),
        (11, 12, 0.25, "half siblings through the other slot"),
        (1, 20, 0.25, "grandparent through the sire"),
        (2, 21, 0.25, "grandparent through the carrier"),
        (11, 20, 0.25, "full aunt or uncle"),
        (10, 21, 0.25, "full aunt or uncle, the other way"),
        (20, 21, 0.125, "first cousins"),
        (1, 2, 0.0, "unrelated founders"),
        (4, 5, 0.0, "unrelated founders"),
        (3, 20, 0.0, "a half aunt's other parent"),
    ];
    for (a, b, want, what) in cases {
        assert_eq!(r_of(&fam, a, b), want, "{what}: r({a}, {b})");
    }
    // Symmetric in its arguments, over every pair of the family.
    for (a, _) in &fam {
        for (b, _) in &fam {
            assert_eq!(r_of(&fam, *a, *b), r_of(&fam, *b, *a), "r({a}, {b}) vs r({b}, {a})");
        }
    }
    // A founder shares nothing with any other body of the family but its own descendants.
    for (b, _) in &fam {
        if *b != 6 {
            assert_eq!(r_of(&fam, 6, *b), 0.0, "founder 6 and {b}");
        }
    }
}

/// 12 is a half sibling of 10, 20's sire: a half aunt or uncle, half the full one's 0.25.
/// Known failure at P1 (reads 0); P2 fixes `relatedness`.
#[test]
fn a_half_aunt_or_uncle_is_an_eighth() {
    let fam = family();
    assert_eq!(r_of(&fam, 12, 20), 0.125, "half aunt or uncle");
    assert_eq!(r_of(&fam, 20, 12), 0.125, "half aunt or uncle, symmetric");
}

// ------------------------------------------------------------------------------- 6. marks

fn table(ties: &[(u64, BondKind, f64)]) -> Bonds {
    let r = rules();
    let mut t = Bonds::default();
    for &(p, k, s) in ties {
        assert!(t.note(p, k, s, 0, &r, 0));
    }
    t
}

#[test]
fn one_mark_is_classed_by_each_reader_through_its_own_bonds() {
    let r = rules();
    let cell = MarkCell(42);
    let mut field = MarkField::default();
    field.lay(&r, cell, 5, 0);
    let now = 1;
    let packmate = table(&[(5, BondKind::Companion, 0.9)]);
    let rival = table(&[(5, BondKind::Rival { won: false }, 0.9)]);
    let acquaintance = table(&[(5, BondKind::Companion, 0.5)]);
    let other = table(&[(8, BondKind::Companion, 0.9)]);
    let readers: [(u64, Option<&Bonds>, MarkClass); 6] = [
        (5, None, MarkClass::Own),
        (6, Some(&packmate), MarkClass::Packmate),
        (7, Some(&rival), MarkClass::Neighbour),
        (8, Some(&acquaintance), MarkClass::Neighbour),
        (9, Some(&other), MarkClass::Stranger),
        (10, None, MarkClass::Stranger),
    ];
    for (reader, bonds, want) in readers {
        assert_eq!(class_of(&r, now, reader, bonds, 5), want, "reader {reader}");
        let g = field.classify(&r, cell, now, reader, bonds);
        let got = [g.own, g.packmate, g.neighbour, g.stranger];
        let at = match want {
            MarkClass::Own => 0,
            MarkClass::Packmate => 1,
            MarkClass::Neighbour => 2,
            MarkClass::Stranger => 3,
        };
        for (i, v) in got.iter().enumerate() {
            assert_eq!(*v > 0.0, i == at, "reader {reader}: {g:?}");
        }
        let own = matches!(want, MarkClass::Own | MarkClass::Packmate);
        assert_eq!((g.is_own(), g.is_foreign()), (own, !own), "reader {reader}: {g:?}");
    }
    // A packmate's tie faded under group_level is a neighbour's; under bond_drop a stranger's.
    let h = ticks(H_S);
    assert_eq!(class_of(&r, h, 6, Some(&packmate), 5), MarkClass::Neighbour, "0.45 one half-fade on");
    assert_eq!(class_of(&r, 4 * h, 6, Some(&packmate), 5), MarkClass::Stranger, "0.056 four on");
}

#[test]
fn a_body_with_no_bonds_reads_every_other_mark_as_a_strangers() {
    let r = rules();
    let cell = MarkCell(7);
    let mut field = MarkField::default();
    for m in 1..=4 {
        field.lay(&r, cell, m, 0);
    }
    let empty = Bonds::default();
    for bonds in [None, Some(&empty)] {
        for m in 1..=4 {
            assert_eq!(class_of(&r, 1, 9, bonds, m), MarkClass::Stranger);
        }
        let g = field.classify(&r, cell, 1, 9, bonds);
        assert!(g.stranger > 0.0 && g.own == 0.0 && g.packmate == 0.0 && g.neighbour == 0.0, "{g:?}");
        assert!(g.is_foreign());
        // A marker reading with no bonds: its own mark is its own, the rest strangers'.
        let g = field.classify(&r, cell, 1, 2, bonds);
        assert!(g.own > 0.0 && g.stranger > 0.0 && g.packmate == 0.0 && g.neighbour == 0.0, "{g:?}");
    }
}

fn markers(field: &MarkField, cell: MarkCell, now: u64) -> Vec<u64> {
    let mut m: Vec<u64> = field.read(&rules(), cell, now).map(|(m, _)| m.marker).collect();
    m.sort_unstable();
    m
}

#[test]
fn a_cell_keeps_four_markers_a_fifth_replaces_the_most_faded_and_a_marker_refreshes_in_place() {
    let r = rules();
    let (cell, other) = (MarkCell(1), MarkCell(2));
    let mut field = MarkField::default();
    field.lay(&r, other, 9, 0);
    // Laid out of age order: 2 is the oldest though laid second.
    for (m, at) in [(1, 10), (2, 5), (3, 20), (4, 30)] {
        field.lay(&r, cell, m, at);
    }
    assert_eq!(markers(&field, cell, 40), vec![1, 2, 3, 4]);
    field.lay(&r, cell, 5, 40);
    assert_eq!(markers(&field, cell, 40), vec![1, 3, 4, 5], "the most faded (2) went");
    // The same marker again: its own entry, now fresh; nobody else's.
    field.lay(&r, cell, 3, 50);
    assert_eq!(markers(&field, cell, 50), vec![1, 3, 4, 5]);
    assert_eq!(field.laid_by(&r, cell, 3), Some(50));
    assert_eq!(field.read(&r, cell, 50).count(), 4);
    // The next newcomer takes the now most faded, 1 (laid at 10), not the refreshed 3.
    field.lay(&r, cell, 6, 60);
    assert_eq!(markers(&field, cell, 60), vec![3, 4, 5, 6]);
    assert_eq!(markers(&field, other, 60), vec![9], "another cell untouched");
}

#[test]
fn a_mark_stops_counting_when_its_half_life_and_freshness_say() {
    let r = rules();
    let cell = MarkCell(3);
    let mut field = MarkField::default();
    let laid = 1_000;
    field.lay(&r, cell, 5, laid);
    // Half-life 1.5 days of 100 s; fresh above 1/8, so for three half-lives, 450 s.
    let half = ticks(150.0);
    let fade = |now: u64| field.read(&r, cell, now).next().unwrap().1;
    close(fade(laid + half), 0.5, "one half-life");
    let own = |now: u64| field.classify(&r, cell, now, 5, None).own;
    assert!(own(laid + ticks(449.0)) > 0.0, "fresh just inside 450 s");
    assert_eq!(own(laid + ticks(451.0)), 0.0, "stale just past 450 s");
    assert!(field.read(&r, cell, laid + ticks(451.0)).count() == 1, "stale, not gone");
}

#[test]
fn a_mark_cell_is_a_column_that_wraps_in_x() {
    // 40 m round in x, 3 m cells: x = 1 is cell 0, as are 41 and -39; 4 is the next cell.
    let at = |x: f64, z: f64| MarkCell::at(x, z, 40.0, 3.0);
    assert_eq!(at(1.0, 5.0), at(41.0, 5.0));
    assert_eq!(at(1.0, 5.0), at(-39.0, 5.0));
    assert_eq!(at(39.5, 5.0), at(-0.5, 5.0), "the last cell, from either side of the seam");
    assert_ne!(at(1.0, 5.0), at(4.0, 5.0), "the next cell in x");
    assert_ne!(at(1.0, 5.0), at(1.0, 8.0), "the next cell in z");
    assert_eq!(at(0.1, 3.1), at(2.9, 5.9), "one 3 m cell");
}

// --------------------------------------------------------------------------- 7. read-out

/// Two mated pairs, 1-2 and 3-4; helper 5 two-sided with 2 at `to_2` and with 3 at `to_3`;
/// 6 holds 1 at 0.9 but 1 holds nothing of it (one-sided); 7 and 4 are tied both ways under
/// group_level; 8 is a dependent young fed by 4, whose recorded mother (99) is no body here.
fn tables(to_2: f64, to_3: f64) -> Vec<(u64, bool, Bonds)> {
    let r = rules();
    let u = 1_000_000;
    let mut t: Vec<(u64, bool, Bonds)> = (1..=8).map(|id| (id, id == 8, Bonds::default())).collect();
    let mut tie = |a: u64, b: u64, k: BondKind, s: f64, care: u64| {
        assert!(t[(a - 1) as usize].2.note(b, k, s, 0, &r, care), "{a} holds {b}");
    };
    tie(1, 2, BondKind::Mate, 0.9, 0);
    tie(2, 1, BondKind::Mate, 0.9, 0);
    tie(3, 4, BondKind::Mate, 0.9, 0);
    tie(4, 3, BondKind::Mate, 0.9, 0);
    tie(5, 2, BondKind::Companion, to_2, 0);
    tie(2, 5, BondKind::Companion, to_2, 0);
    tie(5, 3, BondKind::Companion, to_3, 0);
    tie(3, 5, BondKind::Companion, to_3, 0);
    tie(6, 1, BondKind::Companion, 0.9, 0);
    tie(7, 4, BondKind::Companion, 0.5, 0);
    tie(4, 7, BondKind::Companion, 0.5, 0);
    tie(8, 4, BondKind::Parent, 1.0, u);
    tie(4, 8, BondKind::Young, 1.0, u);
    t
}

fn seats<'a>(t: &'a [(u64, bool, Bonds)], order: &[usize]) -> Vec<Seat<'a>> {
    order
        .iter()
        .map(|&i| {
            let (id, dependent, ref b) = t[i];
            Seat { id, dependent, mother: Some(99), bonds: Some(b), rules: rules() }
        })
        .collect()
}

fn group(label: u64, pair: (u64, u64), grown: &[u64], dependants: &[u64]) -> Group {
    Group { label, pairs: vec![pair], grown: grown.to_vec(), dependants: dependants.to_vec() }
}

#[test]
fn two_pairs_and_a_helper_tied_to_both_read_as_two_packs_with_loners_and_a_dependent() {
    let t = tables(0.7, 0.8);
    let want = ReadOut {
        groups: vec![group(1, (1, 2), &[1, 2], &[]), group(3, (3, 4), &[3, 4, 5], &[8])],
        loners: vec![6, 7],
        strays: vec![],
    };
    let ids: Vec<usize> = (0..t.len()).collect();
    let out = read_out(&seats(&t, &ids), 1);
    assert_eq!(out, want, "the helper joins its stronger pair; one-sided and weak ties make loners");
    // Any body order gives the same read-out.
    let n = t.len();
    let orders: Vec<Vec<usize>> = vec![
        ids.iter().rev().copied().collect(),
        (0..n).map(|i| (i + 3) % n).collect(),
        vec![7, 4, 0, 6, 2, 5, 1, 3],
        vec![4, 3, 2, 1, 0, 7, 6, 5],
    ];
    for order in orders {
        assert_eq!(read_out(&seats(&t, &order), 1), want, "order {order:?}");
    }
}

#[test]
fn a_helper_tied_equally_to_two_pairs_joins_the_lower_label_and_fuses_nothing() {
    let t = tables(0.7, 0.7);
    for order in [(0..8).collect::<Vec<usize>>(), (0..8).rev().collect()] {
        let out = read_out(&seats(&t, &order), 1);
        assert_eq!(out.groups.len(), 2, "{out:?}");
        assert_eq!(out.groups[0], group(1, (1, 2), &[1, 2, 5], &[]), "order {order:?}");
        assert_eq!(out.groups[1], group(3, (3, 4), &[3, 4], &[8]), "order {order:?}");
    }
}
