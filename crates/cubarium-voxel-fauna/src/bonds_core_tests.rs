//! BONDS stage 1's core on a real layer: a founded group's bonds, pedigree and dens, the
//! read-out over two founded groups, and a save round trip of bonds, kin, dens and marks.

use crate::bonds::{BondKind, Rules};
use crate::kin::relatedness;
use crate::marks::MarkCell;
use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::Site;

const VEILHOUND: Founder = Founder::Chorister;

/// A flat soil plain 12 m around and 3 m deep at 0.25 m, its support faces at `y = 2`, the day
/// clock off.
fn plain() -> World {
    let (width, depth) = (48u32, 12u32);
    let mut w = World::empty(VoxelConfig {
        width,
        height: 8,
        depth,
        voxel_m: 0.25,
        seed: 417,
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

fn two_groups() -> (Fauna, Vec<u64>, Vec<u64>, Site, Site) {
    let world = plain();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (d1, d2) = (Site { x: 8, y: 2, z: 6 }, Site { x: 30, y: 2, z: 6 });
    let g1 = fauna.found_group(&world, d1, VEILHOUND, StartingStores::FULL, 0.0, 4);
    let g2 = fauna.found_group(&world, d2, VEILHOUND, StartingStores::FULL, 0.0, 3);
    assert_eq!((g1.len(), g2.len()), (4, 3), "both groups fit on soil");
    (fauna, g1, g2, d1, d2)
}

#[test]
fn a_founded_group_is_an_unrelated_mated_pair_with_its_grown_young_on_one_den() {
    let (fauna, g1, g2, d1, d2) = two_groups();
    let kin = |id: u64| *fauna.side().kin.get(&id).expect("every founder has a pedigree");
    let r = |a: u64, b: u64| relatedness(a, &kin(a), b, &kin(b));
    let (p, q) = (g1[0], g1[1]);
    assert_eq!(r(p, q), 0.0, "the pair is unrelated");
    for &h in &g1[2..] {
        assert_eq!(kin(h).parents, [p, q], "a helper is the pair's young");
        assert_eq!(r(h, p), 0.5);
    }
    assert_eq!(r(g1[2], g1[3]), 0.5, "helpers are full siblings");
    for &a in &g1 {
        for &b in &g2 {
            assert_eq!(r(a, b), 0.0, "founders of two groups are unrelated");
        }
    }
    for &id in &g1 {
        assert_eq!(fauna.den_of(id), Some(d1));
    }
    for &id in &g2 {
        assert_eq!(fauna.den_of(id), Some(d2));
    }
    let rules = Rules::of(fauna.config(), VEILHOUND).unwrap();
    for a in fauna.animals() {
        assert!(!crate::social::dependent(fauna.config(), a), "no founder reads as dependent");
    }
    let bonds = fauna.bonds_of(p);
    assert_eq!(bonds.len(), 3);
    assert_eq!(bonds.iter().find(|b| b.peer == q).unwrap().kind, BondKind::Mate);
    assert!(bonds.iter().all(|b| b.strength >= rules.social.group_level));
    assert_eq!(fauna.bonds_of(g1[2]).iter().find(|b| b.peer == p).unwrap().kind, BondKind::Parent);
    assert_eq!(fauna.bonds_of(p).iter().find(|b| b.peer == g1[2]).unwrap().kind, BondKind::Young);
}

#[test]
fn the_read_out_finds_the_two_founded_groups() {
    let (fauna, g1, g2, _, _) = two_groups();
    let out = crate::social::groups(&fauna);
    assert_eq!(out.groups.len(), 2, "{out:?}");
    assert_eq!(out.groups[0].pairs, vec![(g1[0], g1[1])]);
    assert_eq!(out.groups[0].grown, g1);
    assert_eq!(out.groups[1].grown, g2);
    assert!(out.loners.is_empty() && out.strays.is_empty());
    assert_eq!(crate::social::group_of(&fauna, g2[2]), Some(g2[0]));
}

#[test]
fn a_save_keeps_bonds_kin_dens_and_marks() {
    let (mut fauna, g1, _, d1, _) = two_groups();
    let rules = Rules::of(fauna.config(), VEILHOUND).unwrap();
    let tick = fauna.tick;
    fauna.core_mut().marks.lay(&rules, MarkCell(7), &crate::odour::Odour::of_key(g1[0]), tick);
    fauna.core_mut().marks.lay(&rules, MarkCell(7), &crate::odour::Odour::of_key(g1[1]), tick);
    let loaded = crate::snapshot::decode(&crate::snapshot::encode(&fauna)).expect("it loads");
    for a in fauna.animals() {
        assert_eq!(loaded.side().bonds.get(&a.id), fauna.side().bonds.get(&a.id));
        assert_eq!(loaded.side().kin.get(&a.id), fauna.side().kin.get(&a.id));
    }
    assert_eq!(loaded.den_of(g1[0]), Some(d1));
    assert_eq!(loaded.marks, fauna.marks);
    assert_eq!(loaded.marks.read(&rules, MarkCell(7), tick).count(), 2);
}
