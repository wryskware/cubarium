//! TRI-WHY: a counted frame's census of the fine entries finds the one wholly hidden.
//!
//! A child of `core_tests`, GPU only; skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::wgpu_backend::render_core::fine::census::KINDS;
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// A solid box three world voxels a side (12 fine voxels of a quarter), two levels.
fn block() -> Model {
    let cells = (0..12).flat_map(|x| (0..12).flat_map(move |y| (0..12).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: "block".into(), finest: 0.25, anchor: [0.0; 3], levels: 2, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.8, 0.6, 0.3], emit: None }],
    )
    .unwrap()
}

/// The floor and a roof one cell thick at y 10 over x 10..20, z 6..18.
fn scene() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 10..20 {
        for z in 6..18 {
            s.solid(x, 10, z, 2);
        }
    }
    s
}

/// Three blocks on the floor: one wholly under the roof (x 13 to 16), one half under its edge
/// at x 20 (x 18.5 to 21.5), one in the open (x 25 to 28). Heading 0 turns the model's x to the
/// world's +z and its z to the world's -x, so a block spans x `pos - 3` to `pos`, z `pos` to
/// `pos + 3`.
fn blocks() -> Vec<FineInstance> {
    [[16.0, 2.0, 10.5], [21.5, 2.0, 10.5], [28.0, 2.0, 10.5]]
        .into_iter()
        .enumerate()
        .map(|(i, pos)| FineInstance { key: 100 + i as u64, model: 0, place: FinePlace::Building { pos, heading: 0.0 } })
        .collect()
}

/// **Hand-worked**: straight down through a parallel camera 64/3 voxels tall on the 96 x 64
/// picture, three pixels a world voxel. A block's top is 3 x 3 voxels, 81 pixels in the open
/// (over 64); the half-covered one shows 1.5 x 3 voxels, about 40 (17 to 64); the one under
/// the roof none. Each picks level 1 (a half-voxel spans 1.5 pixels: 1 to 2).
#[test]
fn the_census_finds_the_block_under_the_roof_hidden_and_the_others_by_their_pixels() {
    let Some(mut rig) = rig() else { return };
    rig.load(&scene());
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block()], ..Default::default() })).unwrap();
    core.set_fine_instances(blocks(), LodLook { fade_s: 0.0, ..LodLook::default() }, None);
    let view = CoreCamera::orthographic([20.0, 5.0, 12.0], 0.0, PITCH_MAX, 64.0 / 3.0).view(PIC);
    let look = CoreLook::four_samples();
    let before = rig.shot(&mut core, &view, look);
    core.set_counting(&rig.gpu, true);
    let counted = rig.shot(&mut core, &view, look);
    let counts = core.work_counts(&rig.gpu).expect("work counts");
    core.set_counting(&rig.gpu, false);
    let after = rig.shot(&mut core, &view, look);
    rig.no_errors();
    assert!(before.rgba == counted.rgba && counted.rgba == after.rgba, "the census changes no picture");

    let c = counts.fine_census.expect("a census with fine models");
    assert!(c.whole && c.measured_a, "the whole list, layer A measured: {c:?}");
    assert_eq!(c.size, PIC);
    let b = &c.kinds[KINDS.iter().position(|&k| k == "building").unwrap()];
    assert_eq!(b.entries[1], 3, "three entries at level 1: {b:?}");
    assert_eq!(b.entries_by_voxel_px, [0, 0, 3, 0, 0, 0], "a level-1 voxel spans 1.5 pixels: {b:?}");
    assert_eq!((b.measured, b.hidden), (3, 1), "{b:?}");
    assert_eq!(b.hidden_faces, b.faces[1] / 3, "the hidden block's faces (each block submits the same)");
    assert_eq!(b.by_shown_px, [1, 0, 0, 1, 1], "none, about 40 and 81 pixels: {b:?}");
    assert_eq!((b.models, b.levels_min, b.levels_max, b.coarsest_min), (1, 2, 2, 0.5));
    // No other kind drew.
    for (k, kind) in KINDS.iter().zip(&c.kinds) {
        if *k != "building" {
            assert_eq!(kind.entries.iter().sum::<u32>(), 0, "{k}");
        }
    }
    // Off again: no census.
    assert!(core.work_counts(&rig.gpu).expect("work counts").fine_census.is_none(), "the census is forgotten when counting stops");
}
