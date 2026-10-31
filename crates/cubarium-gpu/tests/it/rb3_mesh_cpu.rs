//! Whole-volume classification, checked independently of upload density and GPU availability.
#![forbid(unsafe_code)]
use cubarium_gpu::wgpu_backend::mesh_core::{
    MeshPrep,
    mesher::{self, CHUNK, Solid},
};
use std::collections::BTreeSet;

#[test]
fn rb3_cpu_full_reload_ignores_water_wetness_and_colour() {
    let dims = [CHUNK * 2, 8, 8];
    for base in [[0, 0, 0, 0], [2, 0, 0, 0], [4, 0, 0, 1]] {
        for lane in [1, 2, 3] {
            let mut cells = vec![base; dims.iter().map(|&n| n as usize).product()];
            let mut prep = MeshPrep::new(dims, false, &cells);
            for value in [1, 83, 255] {
                for cell in &mut cells {
                    cell[lane] = value;
                }
                let changed = prep.reload_all(&cells);
                assert!(
                    changed.is_empty(),
                    "dense lane {lane}={value} remeshed unchanged classes"
                );
                assert!(*prep.classes() == Solid::from_cells(dims, &cells));
            }
        }
    }
}

#[test]
fn rb3_cpu_full_reload_meshes_exactly_changed_chunks_and_face_neighbours() {
    let dims = [CHUNK * 2 + 8; 3]; // Partial last chunks exercise seams too.
    for wrap_z in [false, true] {
        for cell in [[0, 5, 5], [5, 5, 0], [15, 15, 15], [16, 5, 5], [39, 5, 39]] {
            let mut cells = vec![[0; 4]; dims.iter().map(|&n| n as usize).product()];
            let mut prep = MeshPrep::new(dims, wrap_z, &cells);
            for material in [2, 0] {
                let [x, y, z] = cell;
                cells[((z * dims[1] + y) * dims[0] + x) as usize][0] = material;
                // Oracle: owning chunk plus chunks containing the six face-adjacent cells.
                let mut expected = BTreeSet::from([cell.map(|v| v / CHUNK)]);
                for axis in 0..3 {
                    for sign in [-1, 1] {
                        let mut neighbour = cell.map(i64::from);
                        neighbour[axis] += sign;
                        let n = i64::from(dims[axis]);
                        if axis == 0 || (axis == 2 && wrap_z) {
                            neighbour[axis] = neighbour[axis].rem_euclid(n);
                        }
                        if (0..n).contains(&neighbour[axis]) {
                            expected.insert(neighbour.map(|v| v as u32 / CHUNK));
                        }
                    }
                }
                let got = prep.reload_all(&cells);
                assert_eq!(
                    got.iter().map(|(c, _)| *c).collect::<BTreeSet<_>>(),
                    expected,
                    "full reload at {cell:?}, torus={wrap_z}"
                );
                let fresh = Solid::from_cells(dims, &cells).with_wrap_z(wrap_z);
                for (chunk, mesh) in got {
                    let want = mesher::mesh_chunk(&fresh, chunk);
                    assert_eq!(mesh.positions, want.positions);
                    assert_eq!(mesh.faces, want.faces);
                    assert_eq!(mesh.glyphs, want.glyphs);
                    assert_eq!(mesh.glyph_cells, want.glyph_cells);
                    assert_eq!(mesh.stop_cells, want.stop_cells);
                }
            }
        }
    }
}
