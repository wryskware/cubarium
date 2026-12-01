//! The mark packet read by the device keeps a running fade and settles the
//! changes of a paused edit, as required by the owner's decision.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel_flora::{Face, FaceDir, SpurPhase, VineSeed};

#[test]
fn vanish_encoder_vine_tile_changes_at_once_while_another_is_still_fading() {
    let c = Config { depth: 12, ..config(Topology::Ring) };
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
