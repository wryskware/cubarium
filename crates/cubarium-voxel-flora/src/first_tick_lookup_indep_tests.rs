//! **FIRST-TICK-TESTS (independent pass): an unindexed cover's face map answers what the scan
//! of its records answered, and never goes stale.**
//!
//! A decoded cover holds its face records but not its working index until the plants' next
//! step; FIRST-TICK reads its face lookups from a face → slot map built on the first read.
//! The oracle everywhere is the scan the old path ran, written here from the public records in
//! slot order (`Cover::iter`): the slot of a face is the first record holding it, a face no
//! record holds has none. Checked over every face of the world's box (each voxel's six faces,
//! covered or not) after the reads that build the map, after edits that add, remove and re-add
//! faces, on a clone of an unindexed layer edited on one side and read on the other, on a layer
//! decoded twice, on an empty layer, and from eight threads reading a fresh layer at once.
//! No tuned number is asserted.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

use crate::{CoveredFace, Face, FaceDir, Flora, FloraConfig, Site, SpurPhase, VineId};

const W: u32 = 12;
const D: u32 = 6;
const H: u32 = 8;

/// A soil plain (`y = 1..=2`) with two rock blocks (`y = 3..=5`, `z = 2..=3`) at `x = 4` and
/// `x = 9`: walls on every side of each for a vine.
fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: 0.25,
        seed: 11,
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
    for x in [4i64, 9] {
        for y in 3..=5u32 {
            for z in 2..=3u32 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
    w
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

/// Cover the faces `vine` can reach from what it holds (repeated sweeps of the box), at most
/// `budget`.
fn grow(flora: &mut Flora, world: &World, vine: VineId, budget: usize) -> usize {
    let mut added = 0;
    loop {
        let before = added;
        for f in every_face() {
            if added < budget && flora.cover_face(world, vine, f, 1.0) {
                added += 1;
            }
        }
        if added == before {
            return added;
        }
    }
}

const ROOT_A: Site = Site { x: 3, y: 2, z: 2 };
const ROOT_B: Site = Site { x: 8, y: 2, z: 2 };

/// Two vines over the two blocks (the first held to a dozen faces, so it can still spread),
/// every fourth face in flower.
fn flora(world: &World) -> (Flora, VineId, VineId) {
    let mut flora = Flora::new(FloraConfig::default());
    let a = flora.paint_vine(world, ROOT_A, 1.0).expect("fixture: a vine at the first block");
    let b = flora.paint_vine(world, ROOT_B, 1.0).expect("fixture: a vine at the second block");
    let (na, nb) = (grow(&mut flora, world, a, 12), grow(&mut flora, world, b, usize::MAX));
    assert!(na >= 8 && nb >= 8, "fixture: both vines spread ({na}, {nb})");
    let faces: Vec<Face> = flora.cover.iter().map(|c| c.face).collect();
    for f in faces.iter().copied().step_by(4) {
        assert!(flora.set_spur(f, SpurPhase::Flower, 0.01), "fixture: a flower on {f:?}");
    }
    // Several covered faces of one voxel (a map keyed by the voxel, not the face, would
    // answer one record for all of them).
    let mut per_voxel = std::collections::BTreeMap::<(u32, u32, u32), usize>::new();
    for f in &faces {
        *per_voxel.entry((f.x, f.y, f.z)).or_default() += 1;
    }
    assert!(per_voxel.values().any(|&n| n >= 3), "fixture: a voxel with three or more covered faces");
    (flora, a, b)
}

fn round_trip(flora: &Flora) -> Flora {
    crate::snapshot::decode_unindexed(&crate::snapshot::encode(flora)).expect("decodes")
}

/// The scan the old path ran: the first record holding `f`, in slot order.
fn scan(records: &[CoveredFace], f: Face) -> Option<usize> {
    records.iter().position(|c| c.face == f)
}

/// Every lookup of the box against the scan of `flora`'s records. On an unindexed layer the
/// slot itself is read too (`bloom_slots` is the face's own slot there).
fn assert_scan(flora: &Flora, when: &str) {
    let cover = &flora.cover;
    let records: Vec<CoveredFace> = cover.iter().copied().collect();
    let unindexed = !cover.lookup_state().0;
    for f in every_face() {
        let want = scan(&records, f);
        assert_eq!(cover.face(f).copied(), want.map(|s| records[s]), "{when}: face {f:?}");
        if unindexed {
            assert_eq!(cover.bloom_slots(f), want.into_iter().collect::<Vec<_>>(), "{when}: slot of {f:?}");
        }
    }
}

/// **Edits after the map was built, on the layer and on its clone, never read a stale map.**
/// A decoded layer is read whole (the map built), cloned and decoded a second time; then one
/// vine is cleared on the layer (its faces gone, others swapped into their slots), the clone
/// gains a face, and the cleared vine is painted again on the layer. After each step both
/// sides answer their own records' scan: a removed face is not found, an added one is, a face
/// removed and covered again answers its current slot, and an edit on one side changes
/// nothing on the other.
#[test]
fn edits_after_the_first_reads_and_on_a_clone_never_read_a_stale_face_map() {
    let world = world();
    let (flora, a, b) = flora(&world);
    let b_faces: Vec<Face> = flora.cover.iter().filter(|c| c.owner == b).map(|c| c.face).collect();

    let mut layer = round_trip(&flora);
    assert_eq!(layer.cover.lookup_state(), (false, None), "fixture: decoded, unindexed, no map");
    assert_scan(&layer, "decoded");
    assert!(matches!(layer.cover.lookup_state(), (false, Some(_))), "the reads built the map");

    // A clone of the unindexed layer with its map, and the same bytes decoded twice.
    let mut copy = layer.clone();
    assert_scan(&copy, "clone");
    let twice = round_trip(&layer);
    assert_eq!(crate::snapshot::encode(&twice), crate::snapshot::encode(&flora), "decoded twice: the same layer");
    assert_scan(&twice, "decoded twice");

    // Remove a whole vine from the layer: its faces leave, later faces swap into their slots.
    assert_eq!(layer.clear_vines_at(ROOT_B), 1, "the second vine cleared");
    for &f in &b_faces {
        assert!(layer.cover.face(f).is_none(), "a removed face {f:?} is not found");
    }
    assert_scan(&layer, "after the removal");
    // The clone did not see it: still unindexed, every face of the cleared vine still there.
    assert!(!copy.cover.lookup_state().0, "the clone is still unindexed");
    for &f in &b_faces {
        assert_eq!(copy.cover.face(f).map(|c| c.owner), Some(b), "the clone keeps {f:?}");
    }
    assert_scan(&copy, "the clone after the layer's removal");

    // The clone gains a face the layer lacks.
    let added = every_face()
        .into_iter()
        .find(|&f| copy.cover.face(f).is_none() && copy.clone().cover_face(&world, a, f, 1.0))
        .expect("fixture: a face the first vine can still cover");
    assert!(copy.cover_face(&world, a, added, 1.0));
    assert_eq!(copy.cover.face(added).map(|c| c.owner), Some(a), "an added face is found");
    assert_scan(&copy, "the clone after an addition");
    assert!(layer.cover.face(added).is_none(), "the layer did not gain the clone's face");
    assert_scan(&layer, "the layer after the clone's addition");

    // Paint the cleared vine again on the layer: its faces come back in new slots.
    let b2 = layer.paint_vine(&world, ROOT_B, 1.0).expect("the second block takes a vine again");
    grow(&mut layer, &world, b2, usize::MAX);
    let back: Vec<Face> = b_faces.iter().copied().filter(|&f| layer.cover.face(f).is_some()).collect();
    assert!(back.len() >= 2, "fixture: faces of the cleared vine covered again ({})", back.len());
    for &f in &back {
        assert_eq!(layer.cover.face(f).map(|c| c.owner), Some(b2), "{f:?} answers its new owner");
    }
    assert_scan(&layer, "after covering the cleared faces again");
    // The twice-decoded layer, never edited, still answers the original.
    assert_scan(&twice, "decoded twice, after the others' edits");
    assert!(!twice.cover.lookup_state().0);
}

/// **Eight threads making the first reads of a fresh layer at once** get the scan's answer
/// for every face, and leave one map behind that later reads keep using.
#[test]
fn first_reads_from_eight_threads_at_once_answer_the_scan() {
    let world = world();
    let (flora, ..) = flora(&world);
    let layer = round_trip(&flora);
    assert_eq!(layer.cover.lookup_state(), (false, None), "fixture: no map before the reads");
    let records: Vec<CoveredFace> = layer.cover.iter().copied().collect();
    let faces = every_face();
    const THREADS: usize = 8;
    let start = std::sync::Barrier::new(THREADS);
    let answers: Vec<Vec<(Face, Option<usize>)>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..THREADS)
            .map(|k| {
                let (layer, faces, start) = (&layer, &faces, &start);
                s.spawn(move || {
                    start.wait();
                    // Each thread starts at its own place in the box.
                    let n = faces.len();
                    (0..n)
                        .map(|i| faces[(i + k * n / THREADS) % n])
                        .map(|f| (f, layer.cover.bloom_slots(f).first().copied()))
                        .collect()
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().expect("a reader thread")).collect()
    });
    for (k, got) in answers.iter().enumerate() {
        assert_eq!(got.len(), faces.len());
        for &(f, slot) in got {
            assert_eq!(slot, scan(&records, f), "thread {k}: slot of {f:?}");
        }
    }
    let (built, map) = layer.cover.lookup_state();
    assert!(!built && map.is_some(), "one map after the concurrent reads");
    assert_scan(&layer, "after the concurrent reads");
    assert_eq!(layer.cover.lookup_state().1, map, "later reads keep the same map");
}

/// **An empty layer, decoded**: no face is found, and its blooms are each face alone.
#[test]
fn an_empty_decoded_layer_finds_no_face() {
    let layer = round_trip(&Flora::new(FloraConfig::default()));
    assert_eq!(layer.cover.face_count(), 0);
    for f in every_face() {
        assert!(layer.cover.face(f).is_none(), "{f:?}");
        assert!(layer.cover.bloom_slots(f).is_empty(), "{f:?}");
        assert_eq!(layer.cover.bloom_of(f), f);
    }
}
