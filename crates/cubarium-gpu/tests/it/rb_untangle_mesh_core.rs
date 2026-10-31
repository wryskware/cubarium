//! CPU-only mesh classification and exact face-neighbour coverage. No GPU is opened.
#![forbid(unsafe_code)]

use cubarium_gpu::wgpu_backend::mesh_core::{
    MeshPrep,
    mesher::{self, Solid},
};

fn index([w, h, _]: [u32; 3], [x, y, z]: [u32; 3]) -> usize {
    ((z * h + y) * w + x) as usize
}

#[test]
fn colour_water_and_wetness_never_reclass_or_remesh() {
    let dims = [24, 8, 8];
    let mut cells = vec![[0; 4]; (24 * 8 * 8) as usize];
    let at = index(dims, [9, 3, 4]);
    for base in [[0, 0, 0, 0], [2, 0, 0, 0], [4, 0, 0, 1]] {
        cells[at] = base;
        let mut mesh = MeshPrep::new(dims, false, &cells);
        let class = mesh.classes().class(9, 3, 4);
        // These are independent byte lanes, including changes on terrain and stamped wood.
        for lane in [1, 2, 3] {
            for value in [1, 127, 255] {
                cells[at][lane] = value;
                let changed = mesh.update(&cells, &[([8, 0, 0], [8, 8, 8])]);
                assert!(
                    changed.is_empty(),
                    "lane {lane}, value {value}: nonshape edit remeshed"
                );
                assert_eq!(mesh.classes().class(9, 3, 4), class);
            }
        }
    }
}

#[test]
fn terrain_edits_mesh_exactly_face_neighbours_including_seams() {
    let dims = [40, 40, 40]; // Last chunks are partial, so seam coverage isn't a power-of-two accident.
    let cases = [
        ([15, 5, 5], false, vec![[0, 0, 0], [1, 0, 0]]),
        ([16, 5, 5], false, vec![[0, 0, 0], [1, 0, 0]]),
        ([5, 15, 5], false, vec![[0, 0, 0], [0, 1, 0]]),
        ([5, 5, 15], false, vec![[0, 0, 0], [0, 0, 1]]),
        (
            [15, 15, 15],
            false,
            vec![[0, 0, 0], [1, 0, 0], [0, 1, 0], [0, 0, 1]],
        ),
        ([0, 5, 5], false, vec![[0, 0, 0], [2, 0, 0]]),
        ([5, 5, 0], true, vec![[0, 0, 0], [0, 0, 2]]),
        ([5, 5, 39], true, vec![[0, 0, 0], [0, 0, 2]]),
    ];
    for (cell, wrap_z, expected) in cases {
        let mut cells = vec![[0; 4]; (40 * 40 * 40) as usize];
        let mut mesh = MeshPrep::new(dims, wrap_z, &cells);
        for material in [2, 0] {
            // Both adding and removing terrain expose neighbour faces.
            cells[index(dims, cell)] = [material, 0, 0, 0];
            let changed = mesh.update(&cells, &[(cell.map(|v| v / 8 * 8), [8; 3])]);
            let got: Vec<_> = changed.iter().map(|(c, _)| *c).collect();
            assert_eq!(
                got, expected,
                "{cell:?}, wrap_z={wrap_z}: missing face neighbour or extra chunk"
            );
            let fresh = Solid::from_cells(dims, &cells).with_wrap_z(wrap_z);
            for (chunk, actual) in changed {
                let reference = mesher::mesh_chunk(&fresh, chunk);
                assert_eq!(
                    actual.positions, reference.positions,
                    "{cell:?} chunk {chunk:?}: stale geometry"
                );
                assert_eq!(actual.faces, reference.faces);
                assert_eq!(actual.glyphs, reference.glyphs);
                assert_eq!(actual.glyph_cells, reference.glyph_cells);
                assert_eq!(actual.stop_cells, reference.stop_cells);
            }
            assert!(
                mesh.update(&cells, &[(cell, [1; 3])]).is_empty(),
                "unchanged classes remeshed twice"
            );
        }
    }
}
