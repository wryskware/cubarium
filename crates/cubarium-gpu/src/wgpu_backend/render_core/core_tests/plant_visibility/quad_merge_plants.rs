//! QUAD-MERGE: **a grown plant drawn from merged quads puts the same samples into the plant
//! layer as when each face is drawn alone.** A sample names its entry, its face and its place
//! on the face's crease grid; the shade lights it from those, so the picture follows.
//!
//! Oracle: the same frame with the level's quads dropped (each face drawn alone, as before
//! QUAD-MERGE), its faces in the same order: the samples the same but where a sample's middle
//! lies on an edge between two faces of a quad (which face takes it is a sub-pixel matter of
//! the rasteriser's edge rule), the picture likewise. The crown is a checker of two colours a
//! finest voxel, merged without regard to colour, so a sample naming the wrong face of its quad
//! shows the wrong colour; the plant sways 3 voxels, so a quad spanning two heights would shear.
//!
//! A child of `plant_visibility` (its audit fixture), GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec, quad_parts};
use crate::wgpu_backend::render_core::fine::PlantMorph;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// The grown plants' merge key (`cubarium::voxel::fine_plants::merge_key`): every voxel here
/// stays whole.
fn key(w: [u32; 2]) -> Option<u32> {
    Some(w[1] & 0xFC03_F000)
}

/// A tree at quarter voxels on its root cell's grid (anchor -0.5, as a grown plant's): a trunk
/// 0.5 x 2 x 0.5 world voxels and over it a crown 2 x 1 x 2, a checker of two colours; every
/// voxel in every state. With its levels' faces merged into quads within world voxels (`quads`)
/// or not, the faces in the merged order either way.
fn tree(quads: bool) -> Model {
    let mut cells = Vec::new();
    for y in 0..8 {
        for x in 1..3 {
            for z in 1..3 {
                cells.push(([x, y, z], 0u16, 0u8));
            }
        }
    }
    for y in 8..12 {
        for x in -2..6 {
            for z in -2..6 {
                cells.push(([x, y, z], 1 + ((x + y + z) & 1) as u16, 0u8));
            }
        }
    }
    let anchor = [-0.5, 0.0, -0.5];
    let mut m = Model::build(
        &ModelSpec { name: "quad-merge tree".into(), finest: 0.25, anchor, levels: 3, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.45, 0.3, 0.15], emit: None }, Colour { base: [0.2, 0.75, 0.3], emit: None }, Colour { base: [0.8, 0.3, 0.6], emit: None }],
    )
    .unwrap();
    for (k, l) in m.levels.iter_mut().enumerate() {
        for f in &mut l.faces {
            f[1] |= 0xF << 28;
        }
        let min = [0, 1, 2].map(|a| ((l.origin[a] - anchor[a]) / l.size).round() as i32);
        l.merge_quads(4 >> k, min, key);
        if !quads {
            l.quads.clear();
        }
    }
    m
}

fn grown(root: [f32; 3], quarter: u8) -> FineInstance {
    FineInstance {
        key: 0x0AD0,
        model: 0,
        place: FinePlace::Grown { root, quarter, plant: Some(0), exponent: 1.0, top: 3.0, morph: PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) } },
    }
}

/// The depth a sample's second word holds (its lowest seven bits are the crease and entry).
fn depth(word: u32) -> f32 {
    f32::from_bits(word & !127)
}

/// At noon, looking straight down, each non-emitting top texel asks for sun once.
/// A coarse cell above part of the crown tests that counting preserves IDs and depth.
#[test]
fn counted_grown_plants_keep_the_layer_and_count_sun_in_jobs_and_direct_shade() {
    let Some(mut audit) = Audit::new() else { return };
    audit.publish(&[stand(wood([20, 4, 10]), 0.0), stand(wood([21, 9, 10]), 0.0)]);
    let scene = FineScene {
        models: vec![tree(true)],
        instances: vec![grown([20.0, 4.0, 10.0], 0)],
        level: Some(0),
        ..Default::default()
    };
    audit.core.set_fine(&audit.rig.gpu, &audit.rig.r, Some(scene)).unwrap();
    let view = CoreCamera::orthographic([20.5, 6.5, 10.5], 0.0, 90.0, 8.0).view(PIC);
    for split in [true, false] {
        audit.core.set_split_plants(split);
        let plain = audit.frame(&view);
        assert!(plain.picked(0) && plain.picked(1));
        assert!(plain.samples.chunks_exact(8).any(|s| s[0] & 7 >= 6), "fine face in view");
        audit.core.set_counting(&audit.rig.gpu, true);
        let counted = audit.frame(&view);
        let n = audit.core.work_counts(&audit.rig.gpu).unwrap();
        audit.core.set_counting(&audit.rig.gpu, false);
        audit.compare("counted grown plant", &plain, &counted);
        assert!(n.plant_texels > 0);
        assert_eq!(n.plant_suns, n.plant_texels);
        assert_eq!(n.plant_job_suns, if split { n.plant_suns } else { 0 });
    }
    audit.finish();
}

#[test]
fn a_grown_plant_from_merged_quads_draws_the_same_samples_as_its_faces_alone() {
    let Some(mut audit) = Audit::new() else { return };
    let root = [20.0f32, 4.0, 10.0];
    audit.publish(&[stand(wood([20, 4, 10]), 3.0)]);
    let merged = tree(true);
    assert!(merged.levels[0].quads.len() * 2 < merged.levels[0].faces.len(), "fixture: the finest level merges ({} quads, {} faces)", merged.levels[0].quads.len(), merged.levels[0].faces.len());
    assert!(merged.levels[0].quads.iter().any(|&q| quad_parts(q).2 > 1), "fixture: a quad of several rows");
    for (level, quarter, yaw, pitch) in [(0u8, 0u8, 25.0f32, 30.0f32), (0, 1, -40.0, 45.0), (1, 2, 70.0, 20.0)] {
        let what = format!("level {level}, quarter {quarter}, yaw {yaw}");
        let view = perspective([20.5, 6.5, 10.5], yaw, pitch, 5.0);
        let mut shots = Vec::new();
        let mut drawn = Vec::new();
        for quads in [true, false] {
            audit
                .core
                .set_fine(&audit.rig.gpu, &audit.rig.r, Some(FineScene { models: vec![tree(quads)], instances: vec![grown(root, quarter)], level: Some(level), ..Default::default() }))
                .unwrap();
            let f = audit.frame(&view);
            let st = audit.core.fine_stats().expect("a fine pass");
            assert_eq!(st.plants_drawn, 1, "{what}: the plant is drawn fine ({st:?})");
            drawn.push(st.plant_faces);
            shots.push(f);
        }
        assert!(drawn[0] < drawn[1], "{what}: the quads draw fewer records ({} quads, {} faces)", drawn[0], drawn[1]);
        let (a, b) = (&shots[0], &shots[1]);
        assert!(a.picked(0), "{what}: the fine plant shows in the plant layer");
        let mut plant = 0usize;
        let mut other_face = 0usize;
        let (mut deeper, mut worst) = (0usize, 0.0f32);
        for (p, q) in a.samples.chunks_exact(8).zip(b.samples.chunks_exact(8)) {
            let w = |s: &[u8], k: usize| u32::from_le_bytes([s[4 * k], s[4 * k + 1], s[4 * k + 2], s[4 * k + 3]]);
            if p == q {
                plant += usize::from(w(p, 0) & 7 >= 6);
                continue;
            }
            plant += 1;
            let (pa, pb) = ((w(p, 0), w(p, 1) & 127), (w(q, 0), w(q, 1) & 127));
            if pa != pb {
                other_face += 1;
            } else {
                // The same face at a depth a little off: the world point a sample's depth is
                // measured at is interpolated across a quad's corners instead of its face's,
                // in floats, so it lands a sliver of a voxel apart.
                let (da, db) = (depth(w(p, 1)), depth(w(q, 1)));
                deeper += 1;
                worst = worst.max((da - db).abs());
            }
        }
        assert!(plant > 2000, "fixture: the plant fills the layer ({plant} samples)");
        // An edge between faces of a quad passes some sample middles within float error: a
        // few in a thousand, never a whole run (a face or a row named wrong is hundreds).
        assert!(other_face * 100 <= plant, "{what}: {other_face} of {plant} plant samples name another face");
        // Under a hundredth of the finest voxel (0.25).
        assert!(worst <= 0.0025, "{what}: {deeper} samples of the same face at another depth, by {worst} voxels at most");
        // The shade reads a sample's face alone, so only those samples can change a pixel.
        let px = a.image.rgba.chunks_exact(4).zip(b.image.rgba.chunks_exact(4)).filter(|(p, q)| p != q).count();
        assert!(px <= other_face, "{what}: {px} pixels differ, past the {other_face} samples naming another face");
        eprintln!("{what}: {} quads vs {} faces drawn; {other_face} of {plant} samples name another face, {deeper} another depth (by {worst} at most); {px} pixels differ", drawn[0], drawn[1]);
    }
    audit.finish();
}
