//! BONDS-T1, the independent pass over stage 1's social core on a real layer: founded groups
//! (§2 "Founding"), the social dial's reach on time to familiarity, a save round trip of bonds,
//! kin, dens and marks, and the read-outs leaving the layer as it was.
//!
//! The Veilhound's social table is set here (four slots, so a founded group of five fills
//! every table exactly; dyadic thresholds), and its social dial amplitude to 0.4, the ±40 %
//! the plan names. Nothing ticks: every check reads the layer as founding or a test wrote it.

use crate::bonds::{BondKind, Rules, familiar_after_s};
use crate::kin::relatedness;
use crate::marks::MarkCell;
use crate::social::{group_of, groups};
use crate::{Fauna, FaunaConfig, Founder, Social, StartingStores, Temperament};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::Site;

const HOUND: Founder = Founder::Chorister;
const AMPLITUDE: f64 = 0.4;

fn social() -> Social {
    Social {
        bond_slots: 4,
        familiar_after_days: 2.0,
        half_fade_days: 3.0,
        familiar_level: 0.375,
        group_level: 0.625,
        bond_drop: 0.0625,
        mark_cell_m: 3.0,
        mark_half_life_days: 1.5,
        mark_fresh: 0.125,
        ..Social::VEILHOUND
    }
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let f = &mut c.founders[HOUND.index()];
    f.social = Some(social());
    f.temperament.amplitude.social = AMPLITUDE;
    c
}

/// A flat soil plain 12 m by 3 m at 0.25 m voxels, support faces at `y = 2`, the day clock off.
fn plain() -> World {
    let (width, depth) = (48u32, 12u32);
    let mut w = World::empty(VoxelConfig {
        width,
        height: 8,
        depth,
        voxel_m: 0.25,
        seed: 9,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

const DEN_A: Site = Site { x: 6, y: 2, z: 6 };
const DEN_B: Site = Site { x: 34, y: 2, z: 5 };

/// A group of five at `DEN_A` and one of three at `DEN_B`.
fn founded() -> (Fauna, Vec<u64>, Vec<u64>) {
    let world = plain();
    let mut fauna = Fauna::new(config());
    let a = fauna.found_group(&world, DEN_A, HOUND, StartingStores::FULL, 0.0, 5);
    let b = fauna.found_group(&world, DEN_B, HOUND, StartingStores::FULL, 1.0, 3);
    assert_eq!((a.len(), b.len()), (5, 3), "fixture: both groups placed");
    (fauna, a, b)
}

#[test]
fn a_founded_group_is_an_unrelated_mated_pair_and_its_young_bonded_on_one_den() {
    let (fauna, a, b) = founded();
    let level = social().group_level;
    let kin = |id: u64| *fauna.side().kin.get(&id).expect("every founder has a pedigree");
    let r = |x: u64, y: u64| relatedness(x, &kin(x), y, &kin(y));
    let tie = |holder: u64, peer: u64| fauna.bonds_of(holder).into_iter().find(|t| t.peer == peer);
    for (g, den) in [(&a, DEN_A), (&b, DEN_B)] {
        let (p, q) = (g[0], g[1]);
        assert_eq!(r(p, q), 0.0, "the pair is unrelated");
        assert_eq!(tie(p, q).map(|t| t.kind), Some(BondKind::Mate));
        assert_eq!(tie(q, p).map(|t| t.kind), Some(BondKind::Mate));
        for &h in &g[2..] {
            let mut parents = kin(h).parents;
            parents.sort_unstable();
            assert_eq!(parents, [p.min(q), p.max(q)], "helper {h} is the pair's young by pedigree");
            assert_eq!((r(h, p), r(h, q)), (0.5, 0.5));
            assert_ne!(tie(h, p).map(|t| t.kind), Some(BondKind::Mate), "a helper is no one's mate");
        }
        for &x in g.iter() {
            assert_eq!(fauna.den_of(x), Some(den), "{x}'s den");
            let held = fauna.bonds_of(x);
            assert_eq!(held.len(), g.len() - 1, "{x} holds every other member: {held:?}");
            for &y in g.iter().filter(|&&y| y != x) {
                let t = tie(x, y).unwrap_or_else(|| panic!("{x} holds no tie to {y}"));
                assert!(t.strength >= level, "{x} -> {y}: {t:?}");
                assert!(!t.dependent_care, "a founder is grown: no tie held as a dependent's");
            }
        }
    }
    for a_ in fauna.animals() {
        assert!(!crate::social::dependent(fauna.config(), a_), "no founder reads as dependent");
    }
    for &x in &a {
        for &y in &b {
            assert_eq!(r(x, y), 0.0, "founders of two groups: {x} and {y}");
            assert!(tie(x, y).is_none() && tie(y, x).is_none(), "no tie across groups: {x} and {y}");
        }
    }
    let out = groups(&fauna);
    assert_eq!(out.groups.len(), 2, "{out:?}");
    assert_eq!((group_of(&fauna, a[4]), group_of(&fauna, b[2])), (Some(a[0].min(a[1])), Some(b[0].min(b[1]))));
}

#[test]
fn the_social_dial_moves_time_to_familiarity_by_at_most_its_amplitude() {
    let (mut fauna, a, _) = founded();
    // Dials: a[0] at the social end, a[1] at the other, a[2] neutral, a[3] past the end.
    let dial = [(a[0], 1.0), (a[1], -1.0), (a[2], 0.0), (a[3], 5.0)];
    fauna.each_body_mut(|x| {
        if let Some(&(_, s)) = dial.iter().find(|(id, _)| *id == x.id) {
            x.temperament = Temperament { social: s, ..Temperament::NEUTRAL };
        }
    });
    let config = fauna.config().clone();
    let base = social().familiar_after_days * config.life.ecological_day_s;
    let fa = |id: u64| {
        let x = fauna.animals().iter().find(|x| x.id == id).unwrap();
        familiar_after_s(&config, x).expect("the hound has a social table")
    };
    let (social_end, other_end, neutral, past) = (fa(a[0]), fa(a[1]), fa(a[2]), fa(a[3]));
    assert!((neutral - base).abs() < 1e-9 * base, "neutral: {neutral} vs {base}");
    assert!(social_end < base && other_end > base, "a social body bonds sooner: {social_end} {other_end}");
    let tol = 1e-9 * base;
    assert!(social_end >= (1.0 - AMPLITUDE) * base - tol, "social end within 40 %: {social_end}");
    assert!(other_end <= (1.0 + AMPLITUDE) * base + tol, "other end within 40 %: {other_end}");
    assert!(past >= (1.0 - AMPLITUDE) * base - tol, "a dial past its end is held at it: {past}");
}

/// The founded layer with more written in: a rival and a dependent young's care tie in one
/// table, five markers in one mark cell (one replaced), and a cell on the x seam.
fn written() -> (Fauna, Vec<u64>, Vec<u64>) {
    let (mut fauna, a, b) = founded();
    let rules = Rules::of(fauna.config(), HOUND).expect("the hound has rules");
    let now = fauna.tick;
    let holder = b[0];
    fauna.side_mut(|s| {
        let t = s.bonds.entry(holder).or_default();
        assert!(t.note(a[2], BondKind::Rival { won: true }, 0.5, now, &rules, 0));
        assert!(t.note(9_999, BondKind::Young, 0.3, now, &rules, now + 12_345));
    });
    let width_m = 12.0;
    let (cell, seam) = (MarkCell::at(2.0, 1.0, width_m, 3.0), MarkCell::at(11.5, 1.0, width_m, 3.0));
    let marks = &mut fauna.core_mut().marks;
    for (k, &m) in a.iter().enumerate() {
        marks.lay(&rules, cell, &crate::odour::Odour::of_key(m), now + 10 * k as u64);
    }
    marks.lay(&rules, seam, &crate::odour::Odour::of_key(b[1]), now + 3);
    marks.lay(&rules, seam, &crate::odour::Odour::of_key(b[2]), now + 4);
    let held = fauna.side().bonds.get(&holder).cloned().expect("the table");
    assert_eq!(held.slots().len(), 4, "fixture: two founders' ties, a rival and a care tie");
    (fauna, a, b)
}

#[test]
fn a_save_round_trip_keeps_bonds_kin_dens_and_marks() {
    let (fauna, _, b) = written();
    let loaded = Fauna::load(&fauna.save()).expect("it loads");
    assert_eq!(loaded.tick, fauna.tick);
    assert_eq!(loaded.animals().len(), fauna.animals().len());
    for x in fauna.animals() {
        let id = x.id;
        assert_eq!(loaded.side().bonds.get(&id), fauna.side().bonds.get(&id), "{id}'s bonds");
        assert_eq!(loaded.side().kin.get(&id), fauna.side().kin.get(&id), "{id}'s kin");
        assert!(fauna.side().kin.get(&id).is_some());
        assert_eq!(loaded.den_of(id), fauna.den_of(id), "{id}'s den");
        assert!(fauna.den_of(id).is_some());
        assert_eq!(loaded.bonds_of(id), fauna.bonds_of(id), "{id}'s bonds as read");
    }
    let care = loaded.side().bonds.get(&b[0]).unwrap().slots().iter().find(|t| t.peer == 9_999).copied();
    assert_eq!(care.map(|t| t.care_until), Some(fauna.tick + 12_345), "a care tie keeps its end");
    assert_eq!(loaded.marks, fauna.marks, "the mark field");
    assert_eq!(loaded.marks.len(), 2);
    assert_eq!(groups(&loaded), groups(&fauna));
}

#[test]
fn reading_bonds_and_groups_changes_nothing() {
    let (fauna, a, b) = written();
    let before = fauna.save();
    assert_eq!(fauna.save(), before, "fixture: a save is repeatable");
    let first = groups(&fauna);
    for id in a.iter().chain(&b).copied().chain([9_999, u64::MAX]) {
        let _ = fauna.bonds_of(id);
        let _ = group_of(&fauna, id);
        let _ = fauna.den_of(id);
    }
    assert_eq!(groups(&fauna), first, "the read-out twice");
    assert_eq!(fauna.save(), before, "the layer after the reads");
}
