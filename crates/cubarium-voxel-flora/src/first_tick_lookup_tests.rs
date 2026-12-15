//! **FIRST-TICK: a loaded vine cover answers face lookups from one map, as the scan did.**
//!
//! A decoded cover holds its faces but not its working index until the plants' next step
//! builds it ([`Cover::face`] and [`Cover::bloom_slots`] then fell back to a scan of every face
//! per lookup: on World 5, 17 s of the animals' first tick after a load). The lookup of an
//! unindexed layer now reads a face map built on its first read. The oracle is that scan,
//! written here from the face records; the map must answer it for every face of the world's
//! box (covered or not), be built once however many reads follow, leave the unindexed layer's
//! blooms as they were (each face its own), and be dropped when the plants' step indexes the
//! layer. No tuned number is asserted.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

use crate::{CoveredFace, Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineId};

const W: u32 = 16;
const D: u32 = 8;
const H: u32 = 8;

/// A soil plain two rows deep with a rock block across the ring seam and one in the middle:
/// walls on every side for the vines.
fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: 0.25,
        seed: 7,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        soil_hold_deg: 0.0, ..VoxelConfig::default()
    });
    let pore = cubarium_voxel::Materials::DEFAULT.field_capacity(Material::Soil);
    let cap = w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=2u32 {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: pore * cap });
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    for (xs, zs) in [([15i64, 0], 2..=5u32), ([7, 8], 3..=4)] {
        for x in xs {
            for y in 3..=5u32 {
                for z in zs.clone() {
                    w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
    }
    w
}

/// Grow `vine` over every face it can reach, at most `budget`.
fn grow(flora: &mut Flora, world: &World, vine: VineId, budget: usize) -> usize {
    let mut added = 0;
    loop {
        let mut any = false;
        for x in 0..W {
            for y in 2..H {
                for z in 0..D {
                    for dir in FaceDir::ALL {
                        if added < budget && flora.cover_face(world, vine, Face::new(x, y, z, dir), 1.0) {
                            added += 1;
                            any = true;
                        }
                    }
                }
            }
        }
        if !any || added >= budget {
            return added;
        }
    }
}

/// Every face of the world's box, covered or not.
fn every_face() -> Vec<Face> {
    let mut out = Vec::new();
    for x in 0..W {
        for y in 0..H {
            for z in 0..D {
                for dir in FaceDir::ALL {
                    out.push(Face::new(x, y, z, dir));
                }
            }
        }
    }
    out
}

/// `cover`'s face lookups against the scan of its records, for every face of the box.
fn assert_lookups_scan(flora: &Flora, when: &str) {
    let cover = &flora.cover;
    let records: Vec<CoveredFace> = cover.iter().copied().collect();
    for f in every_face() {
        let want = records.iter().position(|c| c.face == f);
        assert_eq!(cover.face(f).copied(), want.map(|s| records[s]), "{when}: face {f:?}");
        if !cover.lookup_state().0 {
            // An unindexed layer's blooms: each face its own, its own slot alone.
            assert_eq!(cover.bloom_slots(f), want.into_iter().collect::<Vec<_>>(), "{when}: bloom slots of {f:?}");
            assert_eq!(cover.bloom_of(f), f, "{when}: bloom of {f:?}");
        }
    }
}

#[test]
fn a_decoded_cover_answers_face_lookups_as_a_scan_from_one_map_until_the_plants_index_it() {
    let mut world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let a = flora.paint_vine(&world, Site { x: 14, y: 2, z: 3 }, 1.0).expect("a vine at the seam block");
    let b = flora.paint_vine(&world, Site { x: 6, y: 2, z: 3 }, 1.0).expect("a vine at the middle block");
    let (na, nb) = (grow(&mut flora, &world, a, 40), grow(&mut flora, &world, b, 30));
    assert!(na >= 10 && nb >= 10, "fixture: both vines spread ({na}, {nb})");
    let faces: Vec<Face> = flora.cover.iter().map(|c| c.face).collect();
    for f in faces.iter().copied().step_by(4) {
        assert!(flora.set_spur(f, SpurPhase::Flower, 0.01), "fixture: a flower on {f:?}");
    }
    assert!(flora.cover.lookup_state().0, "fixture: the painted layer is indexed");

    let mut decoded = crate::snapshot::decode_unindexed(&crate::snapshot::encode(&flora)).expect("decodes");
    assert_eq!(decoded.cover, flora.cover, "the snapshot holds the cover");
    assert_eq!(decoded.cover.lookup_state(), (false, None), "decoded: not indexed, no map before a read");

    // One read builds the map; every later read answers from the same one.
    let _ = decoded.cover.face(faces[0]);
    let (built, map) = decoded.cover.lookup_state();
    assert!(!built && map.is_some(), "a read of the unindexed layer builds the map");
    assert_lookups_scan(&decoded, "decoded, unindexed");
    assert_eq!(decoded.cover.lookup_state(), (false, map), "the same map after every face of the box was read");

    // A clone of the unindexed layer answers the same.
    let copy = decoded.clone();
    assert_lookups_scan(&copy, "a clone of the unindexed layer");

    // The plants' step indexes the layer and drops the map; lookups still answer the scan.
    decoded.step(&mut world);
    assert_eq!(decoded.cover.lookup_state(), (true, None), "indexed after the plants' step, the map dropped");
    assert_lookups_scan(&decoded, "decoded, after the plants' step");
}
