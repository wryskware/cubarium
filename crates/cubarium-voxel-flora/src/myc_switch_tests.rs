//! MYC-SWITCH's own checks (package 4): rule 9 on bare ground and the schema 49 refusal. The independent tests are a separate pass.
//!
//! Fixture: an 8 x 8 torus at 0.125 m, two rows of wet soil on bedrock (faces at `y = 2`);
//! columns `x < 4` roofed with rock at `y = 5` (dark), the rest under open sky.

use crate::snapshot::{SCHEMA, decode_in_world, encode};
use crate::{Flora, FloraConfig, Site};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const N: u32 = 8;
const V: f64 = 0.125;

fn world(roofed: bool) -> World {
    let mut w = World::empty(VoxelConfig { width: N, height: 8, depth: N, voxel_m: V, seed: 31, ..VoxelConfig::default() });
    let fc = w.config().materials.field_capacity(Material::Soil) * w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..N {
        for x in 0..i64::from(N) {
            w.apply(WorldCommand::SetMaterial { x, y: 0, z, material: Material::Bedrock });
            for y in 1..=2 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
            if roofed && x < 4 {
                w.apply(WorldCommand::SetMaterial { x, y: 5, z, material: Material::Rock });
            }
        }
    }
    w
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

/// **Rule 9 on bare ground is what founding finds there.** On a world with nothing laid, the
/// bare-face test holds for some face exactly when `found_mycelium` founds a network: under
/// the rock roof it does, under open sky it does not.
#[test]
fn the_bare_ground_test_answers_whether_rule_9_founds() {
    for roofed in [true, false] {
        let w = world(roofed);
        let c = FloraConfig::for_voxel_size(V);
        let view = w.view();
        let any = (0..N).flat_map(|z| (0..N).map(move |x| site(x, z))).any(|s| crate::mycelium_founds_bare(&c, &view, s));
        let mut f = Flora::in_world(&w, c);
        let founded = f.found_mycelium(&w);
        assert_eq!(any, founded > 0, "roofed {roofed}: {founded} networks");
        assert_eq!(any, roofed, "fixture: only the roof makes dark faces");
        // Every face a network holds is a dark one: nothing else has capacity on bare ground.
        for g in f.view().ground.iter().filter(|g| g.myc > 0.0) {
            assert!(g.site.x < 4, "a network on a lit face {:?}", g.site);
        }
    }
}

/// **A schema 49 save is refused by name**: the message names both schemas and loads nothing.
#[test]
fn a_schema_49_flora_save_is_refused_by_name() {
    assert_eq!(SCHEMA, 50);
    let w = world(false);
    let f = Flora::in_world(&w, FloraConfig::for_voxel_size(V));
    let old = cubarium_voxel::statecodec::retag(&encode(&f), 49).expect("a named envelope");
    let err = format!("{:#}", decode_in_world(&old, &w).err().expect("a schema 49 save is refused"));
    assert!(err.contains("schema 49") && err.contains("schema 50"), "{err}");
}
