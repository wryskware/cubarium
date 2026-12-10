//! **FRUIT-RAIN on a vine face** (brief `/build/scratch/ECO-REBALANCE/fruit-rain/brief.md`):
//! when a flower closes, the vine sets its part of the bunch scaled by a ramp over its own
//! water ([`Vine::water`]): nothing at or below `fruit_dry_water`, all at or above
//! `fruit_wet_water`. What it does not set stays in its reserve. A child of `cover`, so a
//! case steps one face once with the vine's water it builds by hand; every expected value is
//! read from the config or from the same face with the rule off.

use super::*;
use cubarium_voxel::{Config as VoxelConfig, World};

/// One face whose flower closes this step, its vine's reserve after and the beads set.
fn close(vc: &VineConfig, water: f64) -> (f64, f64) {
    let world = World::empty(VoxelConfig { width: 4, height: 4, depth: 4, voxel_m: 0.25, seed: 3, ..VoxelConfig::default() });
    let view = world.view();
    let pass = FacePass {
        vc,
        view: &view,
        tick: 10,
        bloom_tick: 10,
        world_seed: 1,
        rest_mean: 1000.0,
        flowering: true,
        blooms_on: false,
        nectar_amount: 0.01,
        fruit_amount: 0.02,
        wheel: 1,
        thr: 0.0,
        listing: false,
        prod: 1.0,
    };
    let face = Face::new(1, 1, 1, FaceDir::NegX);
    let mut f = CoveredFace {
        face,
        owner: 1,
        leafiness: 1.0,
        rooted: false,
        spur: SpurPhase::Flower,
        spur_timer_s: 0.5 * crate::DT,
        visits: 1,
        nectar: 0.0,
        fruit: 0.0,
    };
    let a = VineAux { span: 1, faces: 1, ..VineAux::default() };
    let mut reserve = 1.0;
    let mut ledger = FloraLedger::default();
    let mut litter = Vec::new();
    let mut sink = FacesDirect { e: vc.energy_density, ledger: &mut ledger, litter: &mut litter };
    let mut litter_at = None;
    let root = Site { x: 1, y: 0, z: 1 };
    face_step(&pass, &mut f, &mut reserve, false, water, root, &a, true, face, 0.0, || 1.0, &mut litter_at, &mut sink);
    assert_eq!(f.spur, SpurPhase::Fruit, "fixture: the flower closed");
    assert!(
        (ledger.fruit_set[0] + ledger.fruit_set[1] - f.fruit).abs() <= 1e-15,
        "the ledger books the beads hung"
    );
    (reserve, f.fruit)
}

/// **Watered, dry and half-dry**: at `fruit_wet_water` the face sets what it set with the
/// rule off; at `fruit_dry_water` it sets nothing and the vine keeps what the watered vine
/// paid for its beads (the beads and their respired overhead); half-way it sets half.
#[test]
fn a_vine_face_sets_by_its_vines_water() {
    let vc = VineConfig::default();
    let (dry, wet) = (vc.fruit_dry_water, vc.fruit_wet_water);
    assert!(0.0 <= dry && dry < wet && wet <= 1.0, "a ramp on the available-water scale");
    let off = VineConfig { fruit_dry_water: 0.0, fruit_wet_water: 0.0, ..vc.clone() };
    let (_, full) = close(&off, wet);
    assert!(full > 0.0, "fixture: the face sets with the rule off");

    let (r_wet, b_wet) = close(&vc, wet);
    assert_eq!(b_wet, full, "watered sets as before");
    assert_eq!(close(&vc, 1.0).1, full, "wetter still sets in full");

    let (r_dry, b_dry) = close(&vc, dry);
    assert_eq!(b_dry, 0.0, "dry sets nothing");
    let paid = vc.fruit_cost.max(1.0) * b_wet;
    assert!((r_dry - r_wet - paid).abs() <= 1e-15, "the dry vine keeps {} of the {paid} paid", r_dry - r_wet);
    assert_eq!(close(&vc, 0.0).1, 0.0, "an empty box sets nothing");

    let half = close(&vc, 0.5 * (dry + wet)).1;
    assert!((half - 0.5 * full).abs() <= 1e-15, "half-dry sets half: {half} of {full}");
}
