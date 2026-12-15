//! CULL-SIZE: the counted frame's practical cull tests and the oracle, on blocks with known
//! answers.
//!
//! A child of `core_tests`, GPU only; skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::wgpu_backend::render_core::fine::census::{CullTest, KINDS, TESTED_TERRAIN_CULL, TESTED_TILES};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene};

/// A solid box three world voxels a side (12 fine voxels of a quarter), two levels: its sphere
/// is 2.6 voxels round its middle (half the cube's diagonal).
fn block() -> Model {
    let cells = (0..12).flat_map(|x| (0..12).flat_map(move |y| (0..12).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: "block".into(), finest: 0.25, anchor: [0.0; 3], levels: 2, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.8, 0.6, 0.3], emit: None }],
    )
    .unwrap()
}

/// The floor (its top at y 2) and two roofs one cell thick at y 10 over z 2..17: a solid one
/// over x 5..17, and one over x 20..34 with a hole one cell wide at x 23, z 8.
fn scene() -> Scene {
    let mut s = Scene::empty().floor();
    for z in 2..17 {
        for x in (5..17).chain(20..34) {
            if (x, z) != (23, 8) {
                s.solid(x, 10, z, 2);
            }
        }
    }
    s
}

/// Heading 0 sets a block over x `pos - 3..pos`, z `pos..pos + 3`, y 2 to 5; its sphere's
/// middle is `pos + (-1.5, 1.5, 1.5)`.
fn at(key: u64, pos: [f32; 3]) -> FineInstance {
    FineInstance { key, model: 0, place: FinePlace::Building { pos, heading: 0.0 } }
}

/// **Hand-worked**: straight down through a parallel camera 64/3 voxels tall on the 96 x 64
/// picture (three pixels a voxel), over x 4..36 and z 4/3..68/3; its 8 x 8 tiles are 8/3 voxels
/// a side, their edges at x 4 + 8k/3 and z 4/3 + 8k/3. Each block's box is its sphere's (the
/// middle +- 2.6), the tile test's rectangle that box rounded out by two pixels (2/3 voxel).
///
/// - Under the solid roof (middle x 11, z 8): its rectangle (x 7.7..14.3, z 4.7..11.3) touches
///   the tiles over x 6.7..14.7, z 4..12, all under the roof: every test skips it.
/// - Under the roof with the hole (middle x 27, z 8): its rectangle touches the tile over
///   x 22.7..25.3, z 6.7..9.3, which holds the hole (x 23..24, z 8..9) and so the floor's depth:
///   no tile test skips it. The hole is outside its box (x 24.4..29.6), whose every pixel is
///   under the roof: the box test skips it.
/// - In the open (x 8.5..11.5, z 18..21): shown; nothing skips it.
/// - Past the picture's right edge (middle x 39.4): the lister keeps it (its sphere with the
///   lister's margin of a voxel, 3.6, reaches x 35.8), but its box (from x 36.8, its rectangle
///   from x 36.2) is off the picture: hidden, outside, and every test skips it. The world is 40
///   wide round its ring, so the block's copy on the lap before (middle x -0.6) is off the left
///   edge; the lister may keep that one too (its test is looser than the sphere's): each copy
///   listed is hidden, outside and skipped by every test.
fn blocks() -> Vec<FineInstance> {
    vec![at(100, [12.5, 2.0, 6.5]), at(101, [28.5, 2.0, 6.5]), at(102, [11.5, 2.0, 18.0]), at(103, [40.9, 2.0, 6.5])]
}

fn view() -> CoreView {
    CoreCamera::orthographic([20.0, 5.0, 12.0], 0.0, PITCH_MAX, 64.0 / 3.0).view(PIC)
}

#[test]
fn the_cull_tests_skip_the_blocks_their_rules_can_and_the_oracle_leaves_out_the_hidden_ones() {
    let Some(mut rig) = rig() else { return };
    rig.load(&scene());
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block()], ..Default::default() })).unwrap();
    core.set_fine_instances(blocks(), LodLook { fade_s: 0.0, ..LodLook::default() }, None);
    core.set_fine_oracle(true);
    let view = view();
    let look = CoreLook::four_samples();
    let before = rig.shot(&mut core, &view, look);
    let drawn = core.fine_stats().expect("fine stats");
    assert_eq!(drawn.oracle_skipped, 0, "nothing left out before a census");
    core.set_counting(&rig.gpu, true);
    let counted = rig.shot(&mut core, &view, look);
    let counts = core.work_counts(&rig.gpu).expect("work counts");
    core.set_counting(&rig.gpu, false);
    rig.no_errors();
    assert!(before.rgba == counted.rgba, "the census and its tests change no picture");

    let c = counts.fine_census.expect("a census with fine models");
    assert!(c.whole && c.measured_a, "{c:?}");
    assert_eq!(c.tested, TESTED_TILES, "the tile and box tests ran; no terrain cull without the plant feed");
    let b = &c.kinds[KINDS.iter().position(|&k| k == "building").unwrap()];
    // The copies of the block off the picture that the lister keeps (one or both).
    let off = b.entries.iter().sum::<u32>() - 3;
    assert!((1..=2).contains(&off), "the block off the picture is listed: {b:?}");
    assert_eq!((b.measured, b.hidden), (3 + off, 2 + off), "{b:?}");
    assert_eq!((b.hidden_outside, b.hidden_boxed), (off, 2 + off), "{b:?}");
    let face = b.hidden_faces / u64::from(2 + off);
    let skips = |n: u32| CullTest { skipped: n, skipped_faces: u64::from(n) * face, misses: 0, miss_faces: 0 };
    // Every block submits the same faces (each is seen from straight above).
    assert_eq!(b.hidden_faces, u64::from(2 + off) * face);
    assert_eq!(b.tile_terrain, skips(1 + off), "under the solid roof and off the picture");
    assert_eq!(b.tile_all, skips(1 + off), "under the solid roof and off the picture");
    assert_eq!(b.box_drawn, skips(2 + off), "every hidden block");
    assert_eq!(b.terrain_cull, CullTest::default());
    assert_eq!(c.tested & TESTED_TERRAIN_CULL, 0);
    assert!(c.oracle.on && c.oracle.hidden == b.hidden && c.oracle.hidden_faces == b.hidden_faces, "{:?}", c.oracle);

    // The oracle: the same picture with the hidden blocks' entries left out.
    let oracle = rig.shot(&mut core, &view, look);
    let left = core.fine_stats().expect("fine stats");
    rig.no_errors();
    assert_eq!(left.oracle_skipped, b.hidden, "{left:?}");
    assert_eq!(left.oracle_refused, 0);
    assert_eq!(left.faces, drawn.faces - b.hidden_faces, "the hidden blocks' draws have no instances");
    assert!(oracle.rgba == before.rgba, "the oracle's picture is the one counted");

    // Another camera is not the list counted: nothing is left out.
    let moved = CoreCamera::orthographic([21.0, 5.0, 12.0], 0.0, PITCH_MAX, 64.0 / 3.0).view(PIC);
    rig.shot(&mut core, &moved, look);
    assert_eq!(core.fine_stats().expect("fine stats").oracle_skipped, 0, "the oracle holds to the counted camera");
}
