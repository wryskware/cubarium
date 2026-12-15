//! DIRT-PILE: nothing roots or seeds on or in a covered dirt pile (Wrysk, 2026-10-25: "a dirt
//! pile they cover so that stuff wont grow"), while the same soil uncovered (a dump's) takes
//! plants. The germination gates refuse a pile's top for every species, whatever soil lies
//! under it, and no vine face is eligible on a pile cell; the uncovered soil beside it passes the
//! ground term. Expectations from the rule, not from today's numbers.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Face, FaceDir, FloraConfig, Site, Species, establishment_gates, face_eligible};

/// Bedrock, soil to y = 3; on top at x = 2 a two-cell pile (y = 4, 5) and at x = 5 one cell of
/// plain soil (a dump's: uncovered), open air over all.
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
        w.apply(WorldCommand::SetMaterial { x: 2, y: 4, z, material: Material::DirtPile });
        w.apply(WorldCommand::SetMaterial { x: 2, y: 5, z, material: Material::DirtPile });
        w.apply(WorldCommand::SetMaterial { x: 5, y: 4, z, material: Material::Soil });
    }
    w
}

#[test]
fn no_species_establishes_on_a_pile_but_on_the_dumped_soil_beside_it() {
    let w = world();
    let view = w.view();
    let config = FloraConfig::default();
    for species in Species::ALL {
        let sc = config.species(species);
        for (site, covered) in [(Site { x: 2, y: 5, z: 1 }, true), (Site { x: 5, y: 4, z: 1 }, false)] {
            assert!(view.is_support(i64::from(site.x), site.y, 1), "the test site is a support face");
            let g = establishment_gates(&view, site, sc);
            assert_eq!(g.ground_ok, !covered, "{species:?} at {site:?}");
            if covered {
                assert!(!g.passes(), "{species:?} passes the gates on a pile at {site:?}");
            }
        }
    }
}

#[test]
fn no_vine_face_is_eligible_on_a_pile_cell() {
    let w = world();
    let view = w.view();
    for y in [4, 5] {
        for dir in [FaceDir::PosX, FaceDir::NegX] {
            assert!(!face_eligible(&view, Face::new(2, y, 1, dir)), "a pile face at y {y} {dir:?}");
        }
    }
    // The same faces on the uncovered soil cell can carry cover: the test can see a refusal.
    for dir in [FaceDir::PosX, FaceDir::NegX] {
        assert!(face_eligible(&view, Face::new(5, 4, 1, dir)), "a soil face {dir:?}");
    }
}
