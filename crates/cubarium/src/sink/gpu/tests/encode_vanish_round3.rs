//! The mark packet read by the device keeps a running fade and settles the
//! changes of a paused edit, as required by the owner's decision.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel_flora::{Face, FaceDir, SpurPhase, VineSeed};

#[test]
fn vanish_encoder_vine_tile_changes_at_once_while_another_is_still_fading() {
    let c = Config { depth: 12, soil_hold_deg: 0.0, ..config(Topology::Ring) };
    let mut w = world(&c);
    let mut f = Flora::new(FloraConfig::default());
    let fauna = Fauna::new(FaunaConfig::default());
    let (a, b) = (Face::new(6, 3, 6, FaceDir::NegZ), Face::new(22, 3, 6, FaceDir::NegZ));
    for face in [a, b] {
        set(&mut w, face.x.into(), face.y, face.z, Material::Rock);
        f.seed_vine(&w, VineSeed {
            root: Site { x: face.x, y: 2, z: 5 }, first: face, reserve: 20.0, lineage: None,
        }).expect("fixture: a rooted face");
    }
    let mut cfg = voxel_cfg(&c);
    cfg.light.colour_fade_s = 2.0;
    cfg.light.emission = false;
    let mut encoder = Encoder::new(&cfg, models(&c)).unwrap();
    encoder.set_vine_tiles(true);
    let full = encoder.encode_since(&w.view(), f.view(), fauna.view(), 0.0, None);
    let word = |p: &Encoded, cell| {
        p.marks.cells.iter().position(|&c| c == cell).map(|i| p.marks.words[i])
    };
    let cell = |face: Face| ((face.z - 1) * c.height + face.y) * c.width + face.x;
    let (ca, cb) = (cell(a), cell(b));
    assert!(f.set_spur(a, SpurPhase::Flower, 0.1));
    let run = encoder.encode_since(&w.view(), f.view(), fauna.view(), 1.0, None);
    assert_ne!(word(&full, ca), word(&run, ca), "fixture: flowering changes the mark word");
    let swap = |p: &Encoded, cell, t| {
        p.glow.as_ref().expect("lit mark packet").at(t).1.into_iter()
            .find(|c| c.cell == cell).and_then(|c| c.vine)
    };
    let ongoing = swap(&run, ca, 2.0).expect("fixture: running tile has an old contribution halfway");
    assert!(ongoing.1 > 0.0 && ongoing.1 < 1.0);
    assert!(f.set_spur(b, SpurPhase::Flower, 0.1));
    encoder.still = true;
    let edit = encoder.encode_since(&w.view(), f.view(), fauna.view(), 2.0, None);
    assert_ne!(word(&full, cb), word(&edit, cb), "fixture: the edited tile changed");
    assert_eq!(swap(&edit, ca, 2.0), Some(ongoing), "the running fade kept its state");
    assert_eq!(swap(&edit, cb, 2.0), None, "the paused tile still draws its old contribution");
    assert_eq!(swap(&edit, ca, 3.01), None, "the running swap ends on its own clock");
}

#[test]
fn vanish_encoder_running_bite_keeps_mains_foliage_transition_window() {
    let c = config(Topology::Ring);
    let w = world(&c);
    let mut flora_cfg = FloraConfig::default();
    flora_cfg.founder_wood_fractions = [1.0; 5];
    // Exercise continuous cell thinning. A species with discrete foliage
    // models changes shape at its thresholds and keeps full per-layer fills.
    flora_cfg.species_mut(Species::Umbrellafrond).foliage_state_below.clear();
    let mut f = Flora::new(flora_cfg);
    let fauna = Fauna::new(FaunaConfig::default());
    let site = site(&w, 24, 3);
    seed(&mut f, &w, 24, 3, Species::Umbrellafrond, 1.0);
    let mut cfg = voxel_cfg(&c);
    cfg.light.colour_fade_s = 2.0;
    cfg.foliage_fade_s = 1.0;
    let mut enc = Encoder::new(&cfg, models(&c)).unwrap();
    let prior = enc.whole(&w.view(), f.view(), fauna.view(), FieldDelta::default(), 0.0);
    let original = prior.upserts.first().expect("fixture: original stand");
    f.take_foliage(site, 1.0e9).expect("fixture: bite removes edible foliage");
    let post = enc.encode_since(&w.view(), f.view(), fauna.view(), 1.0, None);
    let bitten = post.upserts.first().expect("a bite redraws the stand");
    assert_eq!(bitten.stand_id(), original.stand_id());
    assert_eq!(bitten.prev_fill, original.fill, "the running bite fades from the old foliage");
    assert!(bitten.fill.iter().zip(bitten.prev_fill).any(|(&new, old)| new < old));
    assert_eq!(bitten.bits & BIT_SETTLED, 0);
    // Main retains the old reads until max(foliage fade, colour fade) after
    // the edit. Check that this version's schedule has the same boundary.
    let before = enc.encode_since(&w.view(), f.view(), fauna.view(), 2.99, None);
    assert!(before.upserts.iter().all(|r| r.bits & BIT_SETTLED == 0));
    assert_eq!(enc.live[&bitten.slot].fade_end, Some(3.0));
    let after = enc.encode_since(&w.view(), f.view(), fauna.view(), 3.01, None);
    let r = after.upserts.iter().find(|r| r.slot == bitten.slot).expect("the fade settles");
    assert_ne!(r.bits & BIT_SETTLED, 0);
    assert_eq!(r.fill, r.prev_fill);
}
