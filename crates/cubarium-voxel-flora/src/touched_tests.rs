//! The change list (FAUNA-MAPS M2, [`crate::Touched`]): what a take or a deposit lists, and
//! when the log begins afresh.

use crate::{Deposit, DepositKind, Flora, FloraConfig, Site};

fn flora() -> Flora {
    Flora::new(FloraConfig::default())
}

#[test]
fn a_deposit_lists_its_site_and_a_copy_is_a_new_log() {
    let mut f = flora();
    let at = f.touched().cursor();
    let site = Site { x: 3, y: 1, z: 4 };
    assert!(f.deposit(site, Deposit { kind: DepositKind::Litter, organic: 0.5, mineral: 0.01, energy: 1.0 }));
    let since = f.touched().since(at).expect("the same log");
    assert_eq!(since.ground, &[site]);
    assert!(since.stands.is_empty() && since.faces.is_empty());
    // A take of a pool on a site with no entry lists nothing.
    let end = f.touched().cursor();
    assert!(f.take_litter(Site { x: 9, y: 1, z: 9 }, 0.1).is_none());
    assert!(f.touched().since(end).expect("the same log").is_empty());
    let copy = f.clone();
    assert!(copy.touched().since(end).is_none(), "a copy's log is not the original's");
}

#[test]
fn a_crown_refresh_begins_the_log_afresh() {
    let mut f = flora();
    let at = f.touched().cursor();
    f.refresh_crowns(None);
    assert!(f.touched().since(at).is_none());
    let at = f.touched().cursor();
    f.decompose_dead_pools();
    assert!(f.touched().since(at).is_none(), "an unlisted change restarts the log");
}

/// SIGHT-PUSH: a listed ground face is published on the sight list only when its pile's whole
/// voxels move once the log knows the piles, and always while it does not (a new log).
#[test]
fn a_pile_is_published_when_it_crosses_a_voxel_and_always_while_unknown() {
    let mut f = flora();
    let site = Site { x: 3, y: 1, z: 4 };
    let v = f.config.voxel_m;
    // The litter one voxel tall over one face: v · v² of pile at the litter's bulk density.
    let voxel = v * v * v * f.config.litter_bulk_density_kg_m3 / f.config.litter_kg_per_unit;
    let litter = |organic: f64| Deposit { kind: DepositKind::Litter, organic, mineral: 0.0, energy: 0.0 };
    assert!(!f.touched().piles_known(), "a new log knows no piles");
    let at = f.touched().cursor();
    assert!(f.deposit(site, litter(0.1 * voxel)));
    assert_eq!(f.touched().since(at).unwrap().sight_ground, &[site], "unknown: published whatever its height");
    f.sync_piles();
    assert!(f.touched().piles_known());
    let at = f.touched().cursor();
    assert!(f.deposit(site, litter(0.5 * voxel)));
    assert!(f.touched().since(at).unwrap().sight_ground.is_empty(), "0.6 of a voxel blocks nothing: no move");
    assert!(f.deposit(site, litter(0.45 * voxel)));
    assert_eq!(f.touched().since(at).unwrap().sight_ground, &[site], "1.05 voxels: one whole voxel");
    let at = f.touched().cursor();
    assert!(f.deposit(site, litter(0.5 * voxel)));
    assert!(f.touched().since(at).unwrap().sight_ground.is_empty(), "1.55 voxels: still one");
    assert!(f.take_litter(site, 0.6 * voxel).is_some());
    assert_eq!(f.touched().since(at).unwrap().sight_ground, &[site], "0.95 of a voxel: none again");
    f.refresh_crowns(None);
    assert!(!f.touched().piles_known(), "a new log forgets the piles");
}

#[path = "sight_publication_indep_tests.rs"]
mod sight_publication_indep;
