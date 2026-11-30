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
