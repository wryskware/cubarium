//! MAT-BUILT (colony P1): nothing establishes on a built wall or door. The germination
//! predicate refuses a built site for every species, whatever soil lies under it, and no vine
//! face is eligible on a built cell; the same ground left natural passes those gates' new
//! term (`ground_ok`). Expectations from the plan's rule (§2.6: plants can't root on either).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, FloraConfig, Site, Species, establishment_gates, face_eligible};

/// Bedrock, soil to y = 3, and on top at x = 2 a wall cell and at x = 4 a door cell (each
/// with soil under it), and at x = 6 a rock cell as the natural control, open air over all.
fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: 8,
        depth: 3,
        height: 10,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    for z in 0..3 {
        for x in 0..8 {
            w.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=3 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
        w.apply(WorldCommand::SetMaterial { x: 2, y: 4, z, material: Material::StoneWall });
        w.apply(WorldCommand::SetMaterial { x: 4, y: 4, z, material: Material::Door });
        w.apply(WorldCommand::SetMaterial { x: 6, y: 4, z, material: Material::Rock });
    }
    w
}

#[test]
fn no_species_establishes_on_a_wall_or_a_door() {
    let w = world();
    let view = w.view();
    let config = FloraConfig::default();
    for species in Species::ALL {
        let sc = config.species(species);
        for (x, built) in [(2u32, true), (4, true), (0, false)] {
            let y = if built { 4 } else { 3 };
            let site = Site { x, y, z: 1 };
            assert!(view.is_support(i64::from(x), y, 1), "the test site is a support face");
            let g = establishment_gates(&view, site, sc);
            assert_eq!(g.ground_ok, !built, "{species:?} at {site:?}");
            if built {
                assert!(!g.passes(), "{species:?} passes the gates on a built cell at {site:?}");
            }
        }
    }
}

#[test]
fn no_vine_face_is_eligible_on_a_built_cell() {
    let w = world();
    let view = w.view();
    for dir in [FaceDir::PosX, FaceDir::NegX] {
        assert!(!face_eligible(&view, Face::new(2, 4, 1, dir)), "a wall face {dir:?}");
        assert!(!face_eligible(&view, Face::new(4, 4, 1, dir)), "a door face {dir:?}");
    }
    // The same faces on a natural rock cell can carry cover: the test can see a refusal.
    for dir in [FaceDir::PosX, FaceDir::NegX] {
        assert!(face_eligible(&view, Face::new(6, 4, 1, dir)), "a rock face {dir:?}");
    }
}
