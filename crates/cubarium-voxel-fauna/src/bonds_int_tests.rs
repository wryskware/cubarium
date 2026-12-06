//! BONDS-INT: the public reads and the editor write added when P2 and P3 met: the pedigree
//! read ([`Fauna::kin_of`], [`Fauna::relatedness`]), the fresh-mark read
//! ([`Fauna::fresh_markers_at`]) and moving a held den ([`Fauna::move_den`]). Expectations come
//! from the bond plan's §2 (relatedness table, founding) and the readers' contracts.

use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::Site;

const VEILHOUND: Founder = Founder::Chorister;

/// A flat soil plain 12 m around and 3 m deep at 0.25 m, its support faces at `y = 2`.
fn plain() -> World {
    let (width, depth) = (48u32, 12u32);
    let mut w = World::empty(VoxelConfig {
        width,
        height: 8,
        depth,
        voxel_m: 0.25,
        seed: 418,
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

#[test]
fn the_pedigree_read_gives_the_founded_groups_relatedness() {
    let world = plain();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let g = fauna.found_group(&world, Site { x: 8, y: 2, z: 6 }, VEILHOUND, StartingStores::FULL, 0.0, 4);
    let h = fauna.found_group(&world, Site { x: 30, y: 2, z: 6 }, VEILHOUND, StartingStores::FULL, 0.0, 2);
    assert_eq!((g.len(), h.len()), (4, 2), "fixture: both groups fit");
    let (p, q) = (g[0], g[1]);
    assert_eq!(fauna.kin_of(g[2]).map(|k| k.parents), Some([p, q]), "a helper's parents are the pair");
    assert_eq!(fauna.relatedness(p, q), Some(0.0), "the founding pair is unrelated");
    assert_eq!(fauna.relatedness(g[2], p), Some(0.5), "helper and parent");
    assert_eq!(fauna.relatedness(g[2], g[3]), Some(0.5), "helpers are full siblings");
    assert_eq!(fauna.relatedness(g[2], g[2]), Some(1.0), "a body and itself");
    assert_eq!(fauna.relatedness(g[2], h[0]), Some(0.0), "two founded groups are unrelated");
    // A lineage with no social table keeps no pedigree.
    let before = fauna.animals().len();
    assert!(fauna.apply(&world, crate::Command::IntroduceFounderOnFace { site: Site { x: 20, y: 2, z: 6 }, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
    let grazer = fauna.animals().iter().find(|a| a.founder == Some(Founder::Browser)).expect("a grazer").id;
    assert_eq!(fauna.animals().len(), before + 1);
    assert_eq!(fauna.kin_of(grazer), None);
    assert_eq!(fauna.relatedness(grazer, p), None, "no pedigree, no relatedness");
}

#[test]
fn the_fresh_mark_read_names_the_markers_of_a_faces_cell() {
    let world = plain();
    let view = world.view();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let s = Site { x: 20, y: 2, z: 6 };
    assert!(fauna.fresh_markers_at(VEILHOUND, s, &view).is_empty(), "unmarked ground");
    crate::test_social::mark(&mut fauna, &view, s, 7);
    crate::test_social::mark(&mut fauna, &view, s, 9);
    let mut got = fauna.fresh_markers_at(VEILHOUND, s, &view);
    got.sort_unstable();
    assert_eq!(got, [7, 9], "both fresh marks of the cell");
    // A face in another mark cell (the cell is `mark_cell_m` wide; 0.25 m voxels) reads none.
    let cell_voxels = (fauna.config().founder(VEILHOUND).social.expect("a social table").mark_cell_m / 0.25).ceil() as u32;
    let far = Site { x: s.x + 2 * cell_voxels, ..s };
    assert!(fauna.fresh_markers_at(VEILHOUND, far, &view).is_empty(), "another cell");
    assert!(fauna.fresh_markers_at(Founder::Browser, s, &view).is_empty(), "a lineage with no social table reads none");
}

#[test]
fn moving_a_held_den_moves_every_holders_memory_and_nothing_else() {
    let world = plain();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let (d1, d2) = (Site { x: 8, y: 2, z: 6 }, Site { x: 30, y: 2, z: 6 });
    let g = fauna.found_group(&world, d1, VEILHOUND, StartingStores::FULL, 0.0, 3);
    let other = fauna.found_group(&world, d2, VEILHOUND, StartingStores::FULL, 0.0, 2);
    assert_eq!((g.len(), other.len()), (3, 2), "fixture: both groups fit");
    let bonds = |f: &Fauna, id: u64| f.bonds_of(id).into_iter().map(|b| (b.peer, b.kind, b.strength.to_bits())).collect::<Vec<_>>();
    let before: Vec<_> = g.iter().map(|&id| (fauna.animals().iter().find(|a| a.id == id).copied().expect("alive").pose, bonds(&fauna, id))).collect();
    let to = Site { x: 14, y: 2, z: 6 };
    let mut moved = fauna.move_den(d1, to);
    moved.sort_unstable();
    let mut want = g.clone();
    want.sort_unstable();
    assert_eq!(moved, want, "every holder of the old den, in id order");
    for (k, &id) in g.iter().enumerate() {
        assert_eq!(fauna.den_of(id), Some(to), "#{id} remembers the new face");
        let a = fauna.animals().iter().find(|a| a.id == id).copied().expect("the body is kept");
        assert_eq!(a.pose, before[k].0, "#{id} stays where it stands");
        assert_eq!(bonds(&fauna, id), before[k].1, "#{id} keeps its bonds");
    }
    for &id in &other {
        assert_eq!(fauna.den_of(id), Some(d2), "another group's den is untouched");
    }
    assert!(fauna.move_den(Site { x: 40, y: 2, z: 6 }, to).is_empty(), "a den no one holds moves no one");
}
