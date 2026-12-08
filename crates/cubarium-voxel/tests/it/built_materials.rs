//! MAT-BUILT (colony P1): the built `Wall` and `Door` materials in the voxel core.
//!
//! - every material, built ones included, carries its cell's water through a material change:
//!   nothing is lost or made, and with void room beside the cell nothing is booked out;
//! - a passage-class change (void, solid, door) moves the solid version: Air<->Door,
//!   Door<->Wall/Rock/Soil, while Wall<->Rock<->Soil does not;
//! - a door, like a wall, stops free water, where an open doorway lets it through.
//!
//! Expectations come from the plan's rules (`design/colony-p1-plan-2026-10-21.md` §2.6, §10
//! dispositions 5-6), not from running the code.

use cubarium_voxel::{Command, Config, Material, Passage, World};

fn tiny(width: u32, depth: u32, height: u32) -> World {
    World::empty(Config {
        width,
        depth,
        height,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        ..Config::default()
    })
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

#[test]
fn passage_classes_are_void_solid_and_door() {
    for m in Material::ALL {
        let want = match m {
            Material::Air => Passage::Void,
            Material::Door => Passage::Door,
            _ => Passage::Solid,
        };
        assert_eq!(m.passage(), want, "{m:?}");
        assert_eq!(m.is_solid(), m != Material::Air, "{m:?}: only air is void");
        assert_eq!(m.is_built(), matches!(m, Material::StoneWall | Material::TimberWall | Material::EarthWall | Material::Door | Material::DirtPile | Material::Liner), "{m:?}");
        assert_eq!(Material::from_name(m.name()), Some(m));
    }
}

/// The solid version moves exactly when an edit changes the passage class.
#[test]
fn a_door_built_or_taken_out_moves_the_solid_version() {
    let mut w = tiny(4, 1, 4);
    for x in 0..4 {
        set(&mut w, x, 0, 0, Material::Bedrock);
    }
    let steps = [
        (Material::Door, true),  // Air -> Door
        (Material::StoneWall, true),  // Door -> Wall
        (Material::Rock, false), // Wall -> Rock
        (Material::Soil, false), // Rock -> Soil
        (Material::Door, true),  // Soil -> Door
        (Material::Rock, true),  // Door -> Rock
        (Material::Door, true),  // Rock -> Door
        (Material::Air, true),   // Door -> Air
        (Material::StoneWall, true),  // Air -> Wall
        (Material::Air, true),   // Wall -> Air
    ];
    for (to, moves) in steps {
        let was = w.view().material_at(1, 1, 0);
        let v = w.solid_log().solid_version();
        set(&mut w, 1, 1, 0, to);
        let now = w.solid_log().solid_version();
        assert_eq!(now != v, moves, "{was:?} -> {to:?}: solid version {v} -> {now}");
        if moves {
            let cells: Vec<usize> = w.solid_log().since(v).expect("the ring holds the edit").collect();
            assert_eq!(cells, vec![w.config().index(1, 1, 0)], "{was:?} -> {to:?}");
        }
    }
}

/// Water through a cell that turns from each material to each other one, with a wet cell:
/// the world's residual stays at noise and nothing is booked out while void room is beside it.
#[test]
fn water_is_conserved_through_every_material_change() {
    for from in Material::ALL {
        for to in Material::ALL {
            if from == to {
                continue;
            }
            let mut w = tiny(5, 3, 5);
            for z in 0..3 {
                for x in 0..5 {
                    set(&mut w, x, 0, z, Material::Bedrock);
                }
            }
            // Wet the cell as air, then make it `from`: air keeps free water, a porous
            // material takes pore water, the rest goes to the void beside it.
            let v = w.config().voxel_volume();
            w.apply(Command::AddWater { x: 2, y: 1, z: 1, volume_m3: 0.8 * v });
            set(&mut w, 2, 1, 1, from);
            let before = w.view().stored_m3();
            assert!(before > 0.79 * v, "{from:?}: the water went somewhere ({before})");
            set(&mut w, 2, 1, 1, to);
            let after = w.view().stored_m3();
            assert!((after - before).abs() < 1e-9 * v, "{from:?} -> {to:?}: stored {before} -> {after}");
            assert!(w.view().water_residual().abs() < 1e-9 * v, "{from:?} -> {to:?}: residual {}", w.view().water_residual());
            assert_eq!(w.view().ledger.displaced_out, 0.0, "{from:?} -> {to:?}: water left the world with room beside the cell");
        }
    }
}

/// A channel one cell wide with a pool behind a gate column: a door gate (or a wall gate)
/// keeps the far side dry; an open gate (air) lets the water through.
#[test]
fn a_door_stops_free_water_as_a_wall_does() {
    let v = tiny(12, 1, 6).config().voxel_volume();
    let dry_beyond = |gate: Material| -> f64 {
        let mut w = tiny(12, 1, 6);
        for x in 0..12 {
            set(&mut w, x, 0, 0, Material::Bedrock);
        }
        for y in 1..6 {
            set(&mut w, 6, y, 0, gate);
            set(&mut w, 0, y, 0, Material::Bedrock);
            set(&mut w, 11, y, 0, Material::Bedrock);
        }
        for x in 1..6 {
            for y in 1..3 {
                w.apply(Command::AddWater { x, y, z: 0, volume_m3: v });
            }
        }
        for _ in 0..600 {
            w.step();
        }
        assert!(w.view().water_residual().abs() < 1e-9, "{gate:?}: residual {}", w.view().water_residual());
        (7..11).flat_map(|x| (1..6).map(move |y| (x, y))).map(|(x, y)| w.view().free_at(x, y, 0) * v).sum()
    };
    assert_eq!(dry_beyond(Material::Door), 0.0, "water passed a door");
    assert_eq!(dry_beyond(Material::StoneWall), 0.0, "water passed a wall");
    assert!(dry_beyond(Material::Air) > 0.5 * v, "the open channel never carried water: the test cannot see a leak");
}
