//! DIRS-TESTS (independent pass over FINE-DIRS): **a swaying grown plant in the plant layer
//! draws the same with the cull by direction.** The grown plants go into the plant pass's
//! sample layer (`FinePass::draw_plants`), where each sample names its entry and its face; the
//! plant's crown is carried along the world's x by its tip, which only the device knows.
//!
//! Oracle: the same frame with the cull off (`dirs_cull`): the picture, the surface and the
//! plant layer's samples (entry and face of each) the same to the byte. The eye is put where
//! the sway decides the crown's side (the worked numbers are in `fine::dirs_indep`'s plant
//! test, which places the same plant): past the unswayed box's side, short of the swayed
//! crown's.
//!
//! A child of `plant_visibility` (its audit fixture), GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::wgpu_backend::render_core::fine::PlantMorph;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// A tree at quarter voxels, centred on its root's middle: a trunk 0.5 x 2 x 0.5 world voxels
/// and over it a crown 1.5 x 1 x 1.5 (its box from -0.75 to 0.75 along x and z), so a quarter
/// turn leaves its box where it was.
fn tree() -> Model {
    let mut cells = Vec::new();
    for y in 0..8 {
        for x in 2..4 {
            for z in 2..4 {
                cells.push(([x, y, z], 0u16, 0u8));
            }
        }
    }
    for y in 8..12 {
        for x in 0..6 {
            for z in 0..6 {
                cells.push(([x, y, z], 1u16, 0u8));
            }
        }
    }
    let mut m = Model::build(
        &ModelSpec { name: "dirs-indep tree".into(), finest: 0.25, anchor: [-0.75, 0.0, -0.75], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.45, 0.3, 0.15], emit: None }, Colour { base: [0.2, 0.75, 0.3], emit: None }],
    )
    .unwrap();
    // A grown plant's face word carries the states its voxel stands in (bits 28-31): every
    // voxel stands in state 0, the one `PlantMorph::standing` shows (a face in none is not drawn).
    for l in &mut m.levels {
        for f in &mut l.faces {
            f[1] |= 1 << 28;
        }
    }
    m
}

fn grown(slot: u32, root: [f32; 3], quarter: u8) -> FineInstance {
    FineInstance {
        key: 0xD150 + u64::from(slot),
        model: 0,
        place: FinePlace::Grown { root, quarter, plant: Some(slot), exponent: 1.0, top: 3.0, morph: PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) } },
    }
}

/// **A swaying grown plant in the plant layer draws the same with the cull, at every quarter
/// turn.** Plant 0 sways 3 voxels toward +x, plant 1 3 voxels toward -x; each stands one voxel
/// to the side of the eye's line, the eye level with its crown and 4 voxels off, so the crown's
/// side toward the eye is the one its sway turns to it (the unswayed box's side faces away).
/// Each plant alone, at each of the four quarter turns, drawn fine into the plant layer (it
/// picks its slot there): the picture, the surface and the plant layer's samples are the same
/// with the cull on and off.
/// Rejects a cull that frees only the model's own x axis for a sway (the plants turned a
/// quarter lose the crown's side), one that ignores the sway, and plant draws cut from
/// another draw's entries.
#[test]
fn dirs_indep_a_swaying_grown_plant_in_the_plant_layer_draws_the_same_with_the_cull() {
    let Some(mut audit) = Audit::new() else { return };
    // Root cells: plant 0 one voxel to the eye's -x, plant 1 one to its +x.
    let roots = [[19.0f32, 4.0, 10.0], [21.0, 4.0, 10.0]];
    audit.publish(&[stand(wood([19, 4, 10]), 3.0), stand(wood([21, 4, 10]), -3.0)]);
    let view = perspective([20.5, 6.5, 10.5], 0.0, 0.0, 4.5);
    assert!((view.eye[0] - 20.5).abs() < 1e-3 && (view.eye[1] - 6.5).abs() < 1e-3 && view.eye[2] < 9.0, "fixture: the eye at x 20.5, crown height, before the plants ({:?})", view.eye);
    let mut faces = (0u64, 0u64);
    for (slot, root) in roots.into_iter().enumerate() {
        for quarter in 0..4u8 {
            let what = format!("plant {slot}, quarter {quarter}");
            let mut shots = Vec::new();
            for cull in [true, false] {
                audit
                    .core
                    .set_fine(&audit.rig.gpu, &audit.rig.r, Some(FineScene { models: vec![tree()], instances: vec![grown(slot as u32, root, quarter)], level: Some(0), ..Default::default() }))
                    .unwrap();
                audit.core.fine.as_mut().unwrap().dirs_cull = cull;
                let f = audit.frame(&view);
                let st = audit.core.fine_stats().expect("a fine pass");
                assert_eq!(st.plants_drawn, 1, "{what}: the fixture's plant is drawn fine ({st:?})");
                assert!(st.plant_faces > 0, "{what}: drawn into the plant layer ({st:?})");
                if cull {
                    faces = (faces.0 + st.faces, faces.1 + st.faces_whole);
                }
                shots.push(f);
            }
            let (a, b) = (&shots[0], &shots[1]);
            assert!(b.picked(slot as u32), "{what}: the fixture's fine plant shows in the plant layer (it picks its slot)");
            let px =a.image.rgba.chunks_exact(4).zip(b.image.rgba.chunks_exact(4)).filter(|(p, q)| p != q).count();
            assert_eq!(px, 0, "{what}: {px} pixels differ with the cull on");
            let surface = a.image.surface.iter().zip(&b.image.surface).filter(|(p, q)| p != q).count();
            assert_eq!(surface, 0, "{what}: {surface} surface texels differ with the cull on");
            let samples = a.samples.chunks_exact(8).zip(b.samples.chunks_exact(8)).filter(|(p, q)| p != q).count();
            assert_eq!(samples, 0, "{what}: {samples} plant layer samples differ with the cull on");
        }
    }
    assert!(faces.0 < faces.1, "the cull is at work on the plants ({} of {} faces)", faces.0, faces.1);
    audit.finish();
}
