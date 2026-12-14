//! HIDDEN-CULL: **the card's camera cull tests every fine entry by itself**: a cover brick, an
//! animal and a grown plant are each skipped when their box is wholly off the picture or behind
//! the terrain in every tile it touches, whatever record they are drawn in, and the picture is
//! the one drawn without the cull.
//!
//! Oracle: the same frame with the fine cull off (`set_cull_fine_plants(false)`): the picture
//! and the surface (picks) the same to the byte. What each culled record draws is read back
//! through the cull's list (camera instances are numbered in the scene's order, as the cover
//! test beside this one reads them) and compared with the hand-worked set below.
//!
//! A child of `plant_visibility` (its audit fixture, whose plant feed gives the cull its terrain
//! tiles), GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::fine_skin::{MeshVoxel, model_from_voxels_in};
use crate::frig::IDENTITY;
use crate::wgpu_backend::render_core::fine::PlantMorph;
use crate::wgpu_backend::render_core::fine::census::{KINDS, TESTED_TERRAIN_CULL};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary, meadow::GroundPaint};

/// A tree at quarter voxels centred on its root: a trunk 0.5 x 2 x 0.5 world voxels and a crown
/// 1.5 x 1 x 1.5 over it (x and z from -0.75 to 0.75 of the root's middle).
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
        &ModelSpec { name: "entry-cull tree".into(), finest: 0.25, anchor: [-0.75, 0.0, -0.75], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.45, 0.3, 0.15], emit: None }, Colour { base: [0.2, 0.75, 0.3], emit: None }],
    )
    .unwrap();
    for l in &mut m.levels {
        for f in &mut l.faces {
            f[1] |= 1 << 28;
        }
    }
    m
}

/// A cover tuft half a voxel wide and one tall (quarter voxels).
fn tuft() -> Model {
    Model::build(
        &ModelSpec { name: "entry-cull tuft".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..4).flat_map(|y| (0..2).map(move |x| ([x, y, 0], 0, y as u8)))),
        vec![Colour { base: [0.8, 0.8, 0.1], emit: None }],
    )
    .unwrap()
}

/// An animal: a skinned block 2 x 2 x 2 world voxels, every voxel bound to bone 0.
fn animal() -> Model {
    let voxels: Vec<MeshVoxel> = (0..8).flat_map(|x| (0..8).flat_map(move |y| (0..8).map(move |z| MeshVoxel {
        p: [x, y, z], srgb: [200, 90, 40], inf: [(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)],
    }))).collect();
    model_from_voxels_in("entry-cull animal", &voxels, 0.25, 1, None).unwrap()
}

fn grown(slot: u32, root: [f32; 3]) -> FineInstance {
    FineInstance {
        key: 0xEC00 + u64::from(slot),
        model: 0,
        place: FinePlace::Grown { root, quarter: 0, plant: Some(slot), exponent: 1.0, top: 3.0, morph: PlantMorph { handover: 1.0, ..PlantMorph::standing(0, [0; 4]) } },
    }
}

fn patch(key: u64, x: f32) -> FineInstance {
    FineInstance { key, model: 1, place: FinePlace::Meadow { pos: [x, 9.0, 23.0], layered: true, still: true } }
}

fn posed(key: u64, x: f32) -> FineInstance {
    FineInstance { key, model: 2, place: FinePlace::Posed { pos: [x, 8.0, 23.0], heading: 0.0, first: 0, count: 1 } }
}

/// The camera instances `records` draw (each a copy, numbered in the scene's order): their own
/// runs, or (`list`) the cull's list's; sorted.
fn instances(records: &[[u32; 5]], list: Option<&[u32]>) -> Vec<u32> {
    let mut out: Vec<u32> = records.iter().flat_map(|a| (a[4]..a[4] + a[1]).map(|i| list.map_or(i, |l| l[i as usize]))).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// **Hand-worked.** A wall (x 0..22, every height, at z 3) stands between a parallel camera
/// looking along +z from z -2 (12 voxels wide over x 14..26, 8 tall over y 6..14, eight pixels a
/// voxel) and a row of fine entries at z 23 (the grown plants at z 18). The cull rounds a box's
/// rectangle out by two pixels, a quarter voxel.
///
/// - Still cover tufts of one model (one record of many instances): those at x 15, 16 and 17
///   stand behind the wall (their boxes, a little over half a voxel past each side, lie over
///   x < 22 in every tile): skipped. Those at 23, 24 and 25 show: drawn. The one at 26.75 is
///   off the picture's right edge (its box from x 26.75, past 26 and the quarter voxel of
///   margin), though the lister keeps it: skipped.
/// - Skinned animals (their own records), 2 voxels a side: the one at x 16 is behind the wall
///   (its sphere's box, x 14.3..19.7 with the lister's margin of a voxel, lies over the wall in
///   every tile): skipped; the one at 24 shows: drawn.
/// - Grown plants: the one rooted at x 28 is off the picture (its crown from x 27.75): skipped.
///   The one rooted at 27 is off it at rest (from 26.75) but its tip carries its crown three
///   voxels toward -x, into the picture: drawn (its box holds the sway).
///
/// Then a perspective eye inside the shown animal's sphere box (the box crosses the near plane,
/// with corners behind the eye): the animal stays drawn, and the picture is the cull-off one.
#[test]
fn entry_cull_skips_each_hidden_or_off_picture_entry_and_draws_the_same_picture() {
    let Some(mut audit) = Audit::new() else { return };
    if !audit.rig.gpu.device.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE) {
        eprintln!("skipped: no indirect first instance");
        audit.finish();
        return;
    }
    if !crate::wgpu_backend::life_feed::entry_cull_on() {
        eprintln!("skipped: CUBARIUM_FINE_ENTRY_CULL=0 keeps today's cull");
        audit.finish();
        return;
    }
    // Slots 0 and 1 the grown plants (the second sways 3 voxels toward -x); the coarse cells
    // below the picture give the cull its terrain tiles (a cell a tile at least).
    audit.publish(&[
        stand(wood([28, 8, 18]), 0.0),
        stand(wood([27, 8, 18]), -3.0),
        Plant { cells: (0..PIC.0.div_ceil(8)).flat_map(|x| (0..PIC.1.div_ceil(8)).map(move |z| wood([x, 0, z]))).collect(), tip: 0.0 },
    ]);
    let mut wall = Scene::empty();
    for x in 0..22 {
        for y in 0..H {
            wall.solid(x, y, 3, 2);
        }
    }
    wall.solid(21, 8, 23, 3);
    audit.rig.load(&wall);
    let gpu = &audit.rig.gpu;
    audit.core.rebuild_bricks(gpu).unwrap();
    audit.core.sync_meshes(gpu, &audit.rig.r, &wall.cells).unwrap();
    audit.core.set_meadow(gpu, &[GroundPaint { site: [21, 8, 23], rgba: 0xff338833 }], None, true).unwrap();
    let scene = FineScene {
        models: vec![tree(), tuft(), animal()],
        instances: vec![
            grown(0, [28.0, 8.0, 18.0]), grown(1, [27.0, 8.0, 18.0]),
            patch(1, 15.0), patch(2, 16.0), patch(3, 17.0), patch(4, 23.0), patch(5, 24.0), patch(6, 25.0), patch(7, 26.75),
            posed(10, 16.0), posed(11, 24.0),
        ],
        level: Some(0),
        ..Default::default()
    };
    assert!(!scene.models[2].levels[0].skin.is_empty(), "fixture: the animal is skinned");
    audit.core.set_fine(gpu, &audit.rig.r, Some(scene)).unwrap();
    audit.core.set_fine_poses(vec![IDENTITY]);
    audit.core.set_fine_shadows(false);

    let frame = |audit: &mut Audit, view: &CoreView, cull: bool| {
        audit.core.reset_history();
        audit.core.set_cull_fine_plants(cull);
        let look = CoreLook { primary: Primary::Mesh { samples: 4 }, life: true, water: false, haze: false, ..plain() };
        audit.rig.shot(&mut audit.core, view, look)
    };
    // The records as listed and as the cull kept them: the plants' and layer A's, by instance.
    let culled = |audit: &Audit| {
        let gpu = &audit.rig.gpu;
        let records = |buffer: &wgpu::Buffer, from: u64, bytes: u64| -> Vec<[u32; 5]> {
            if bytes == 0 {
                return Vec::new();
            }
            let words = read_words(gpu, buffer, from + bytes).unwrap();
            words[from as usize / 4..].chunks_exact(5).map(|a| <[u32; 5]>::try_from(a).unwrap()).collect()
        };
        let fine = audit.core.fine.as_ref().unwrap();
        let (cover, offset, bytes) = audit.core.culled_cover_args().expect("layer A's records culled");
        // The plants' records come first in the same buffer (none where no plant is listed).
        let plant_bytes = audit.core.culled_plant_args().map_or(0, |(_, n)| n);
        let list = read_words(gpu, audit.core.culled_remap().expect("the entry cull's list"), 4 * 16).unwrap();
        let listed = |from, bytes| instances(&records(fine.camera_args(), from, bytes), None);
        let kept = |from, bytes| instances(&records(cover, from, bytes), Some(&list));
        ([listed(0, plant_bytes), listed(offset, bytes)], [kept(0, plant_bytes), kept(offset, bytes)])
    };
    let same = |label: &str, want: &Shot, got: &Shot| {
        assert!(want.rgba == got.rgba, "{label}: the picture changed with the cull");
        assert!(want.surface == got.surface, "{label}: the surface or a pick changed with the cull");
    };

    // The cull-off frame first: the cover walk settles the tufts into resident copies (a
    // patch not yet settled is drawn as an ordinary entry and kept whole).
    let view = parallel([20.0, 10.0, 18.0], false, 0.125);
    let off = frame(&mut audit, &view, false);
    assert!(audit.core.culled_remap().is_none(), "the cull-off frame reads no list");
    let on = frame(&mut audit, &view, true);
    let ([plants_listed, a_listed], [plants_kept, a_kept]) = culled(&audit);
    same("behind the wall", &off, &on);

    // Instances: grown plants 0 and 1, tufts 2-8 (x 15, 16, 17, 23, 24, 25, 26.75), animals 9
    // (x 16) and 10 (x 24).
    assert_eq!(plants_listed, [0, 1], "fixture: both grown plants are listed");
    assert_eq!(a_listed, (2..=10).collect::<Vec<_>>(), "fixture: every tuft and animal is listed, the one off the picture too");
    assert_eq!(a_kept, [5, 6, 7, 10], "layer A draws the shown tufts and animal alone");
    assert_eq!(plants_kept, [1], "the plant off the picture is skipped, the one its sway brings in is drawn");

    // The census counts what the cull now does: each tuft and animal by itself, none it
    // skips shown.
    audit.core.set_counting(&audit.rig.gpu, true);
    let counted = frame(&mut audit, &view, true);
    let counts = audit.core.work_counts(&audit.rig.gpu).expect("work counts");
    audit.core.set_counting(&audit.rig.gpu, false);
    same("the counted frame", &off, &counted);
    let c = counts.fine_census.expect("a census with fine models");
    assert_ne!(c.tested & TESTED_TERRAIN_CULL, 0, "the terrain cull was counted: {c:?}");
    let kind = |name| &c.kinds[KINDS.iter().position(|&k| k == name).unwrap()];
    for name in KINDS {
        assert_eq!(kind(name).terrain_cull.misses, 0, "{name}: the cull skips nothing shown: {:?}", kind(name));
    }
    assert_eq!(kind("cover").terrain_cull.skipped, 4, "three tufts behind the wall and one off the picture: {:?}", kind("cover"));
    assert_eq!(kind("animal").terrain_cull.skipped, 1, "the animal behind the wall: {:?}", kind("animal"));

    // The eye inside the shown animal's box: the box crosses the near plane.
    let near = perspective([25.0, 9.0, 24.0], 180.0, 0.0, 1.4);
    let off = frame(&mut audit, &near, false);
    let on = frame(&mut audit, &near, true);
    let (_, [_, a_kept]) = culled(&audit);
    same("the eye in the animal's box", &off, &on);
    assert!(a_kept.contains(&10), "the animal whose box crosses the near plane is drawn: {a_kept:?}");
    audit.finish();
}
