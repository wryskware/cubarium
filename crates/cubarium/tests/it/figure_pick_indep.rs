//! FIGURE-PICK-TESTS: independent CPU checks of the free camera's figure pick, through the
//! public `SurfaceHit` and `FigurePick` interfaces (no device; the hosted path is checked on
//! the GPU in `sink/gpu/hosted_pick_tests.rs`).
//!
//! Oracles: the figure pass's texel layout as `rcore_figure.wgsl`'s composite writes it (x the
//! figure's frame index whole, y `3 << 11` alone), and hand-placed one-cell figures under a
//! projector that looks along +z (10 px a voxel, depth = z).

use std::sync::Arc;

use cubarium::sink::gpu::voxel::hosted::free_cam::SurfaceHit;
use cubarium::voxel::figure::{FigurePick, PickFigure};
use cubarium_gpu::figures::FigureVoxel;

/// **A figure texel names its whole frame index, across every bit field of the cell word;
/// terrain and stamped texels with the same word name no figure.** The composite stores the
/// index in the texel's x word, which the decoder splits into a 12/9/11-bit cell: indices just
/// past each split (4096, 2^21) must come back whole, not as their low 12 bits or with a
/// field shifted. Rejects an index read from the cell's x alone and a mis-shifted y or z field.
#[test]
fn a_figure_texel_names_its_whole_index_and_other_kinds_name_none() {
    for index in [0u32, 4095, 4096, 4097, (1 << 21) - 1, 1 << 21, (1 << 21) + 4097, 3_000_017] {
        let hit = SurfaceHit::decode([index, 3 << 11, 7.25f32.to_bits(), 0]).expect("a figure texel is a hit");
        assert_eq!(hit.kind, 3);
        assert_eq!(hit.figure(), Some(index as usize), "index {index}: {hit:?}");
        assert_eq!(hit.depth, 7.25);
        for kind in [1u32, 2] {
            let other = SurfaceHit::decode([index, kind << 11 | 1, 7.25f32.to_bits(), 0]).expect("a terrain or stamped texel is a hit");
            assert_eq!(other.figure(), None, "a kind-{kind} texel named a figure");
        }
    }
}

/// One-cell figures (a cell at the anchor, the model's frame the world's) on a ring 64 wide.
fn one_cell_figures(places: &[(u64, [f32; 3])]) -> FigurePick {
    let v = FigureVoxel { cell: 0, ..Default::default() };
    assert_eq!(v.offset(), [0, 0, 0], "fixture: a cell at the anchor");
    let figures = places
        .iter()
        .map(|&(id, pos)| PickFigure {
            id,
            first: 0,
            count: 1,
            pos,
            axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            centre: [0.0, 0.5, 0.0],
            radius: 1.0,
        })
        .collect();
    FigurePick { s: 4, rise: 2, base: 40, width: 64, figures, voxels: Arc::new(vec![v]) }
}

/// Looking along +z: x from picture x 50, y up from picture y 100, 10 px a voxel; depth z.
fn along_z(p: [f32; 3]) -> Option<([f32; 2], f32)> {
    Some(([50.0 + p[0] * 10.0, 100.0 - p[1] * 10.0], p[2]))
}

/// **The small-target pick never names a figure behind the surface, and passes over one to a
/// figure in front that is also within reach.** The surface under the cursor at depth 6 (a
/// figure may stand up to a voxel behind it: `in_front` = depth ≤ 7, as the hosted pick asks).
/// Figure 1 lands right on the cursor but at depth 9 (behind a wall there); figure 2 lands 4 px
/// off, inside the 6 px reach, at depth 5 (in front): the pick is figure 2. With figure 2 also
/// behind (depth 8) the pick is none. Rejects a pick that takes the nearest figure on screen
/// and only then asks whether it is in front (none, though figure 2 is in plain view), and one
/// that ignores the surface (figure 1, through the wall).
#[test]
fn a_near_pick_passes_over_a_figure_behind_the_surface_to_one_in_front() {
    let reach = |_: f32| 6.0;
    let in_front = |d: f32| d <= 6.0 + 1.0;
    let all = |_: [f32; 3], _: f32| true;
    // Cell centres (anchor half a voxel up): figure 1 (10, 2.5, 9) → (150, 75); figure 2
    // (10.4, 2.5, 5) → (154, 75).
    let pick = one_cell_figures(&[(1, [10.0, 2.0, 9.0]), (2, [10.4, 2.0, 5.0])]);
    assert_eq!(pick.near_on_screen(10.0, (150.0, 75.0), along_z, reach, in_front, all), Some(2));
    assert_eq!(pick.near_on_screen(10.0, (150.0, 75.0), along_z, reach, |_| true, all), Some(1), "fixture: figure 1 is the nearer on screen");
    let both_behind = one_cell_figures(&[(1, [10.0, 2.0, 9.0]), (2, [10.4, 2.0, 8.0])]);
    assert_eq!(both_behind.near_on_screen(10.0, (150.0, 75.0), along_z, reach, in_front, all), None, "a figure behind the surface named");
}
