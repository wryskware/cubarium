//! COVER-CULL: **ground cover is skipped by the card's cull at one sample too**. A settled cover
//! brick wholly off the picture is skipped in every view (its box needs the wind's bound, not
//! the depth); behind the terrain it is skipped on the mesh path at four samples and, under the
//! card's cull of every entry, at one; a brick touching a tile with a vine pixel is drawn.
//!
//! Oracle: the same frames with the fine cull off (`set_cull_fine_plants(false)`): every
//! picture and surface the same to the byte, over a moving camera whose frames carry the vine
//! tiles one picture to the next (under `CUBARIUM_SHADE_COST=feedback` the figures' own requests
//! do). What the culled records draw is read back through the cull's list and compared with the
//! hand-worked sets below.
//!
//! A child of `plant_visibility` (its audit fixture, whose plant feed gives the cull its terrain
//! tiles), GPU only; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
use crate::frig::IDENTITY;
use crate::voxel::{PART_CROWN_HEART, ROLE_VINE_MARK};
use crate::wgpu_backend::render_core::fine::census::{KINDS, TESTED_TERRAIN_CULL};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary, meadow::GroundPaint};

/// A cover tuft half a voxel wide and one tall (quarter voxels).
fn tuft() -> Model {
    Model::build(
        &ModelSpec { name: "cover-cull tuft".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..4).flat_map(|y| (0..2).map(move |x| ([x, y, 0], 0, y as u8)))),
        vec![Colour { base: [0.8, 0.8, 0.1], emit: None }],
    )
    .unwrap()
}

fn patch(key: u64, x: f32) -> FineInstance {
    FineInstance { key, model: 0, place: FinePlace::Meadow { pos: [x, 9.0, 23.0], layered: true, still: true } }
}

/// The camera instances `records` draw, through the cull's list; sorted.
fn kept(records: &[[u32; 5]], list: &[u32]) -> Vec<u32> {
    let mut out: Vec<u32> = records.iter().flat_map(|a| (a[4]..a[4] + a[1]).map(|i| list[i as usize])).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The fixture: a wall of terrain (x 0..22, every height, at z 3) between a parallel camera
/// looking along +z from z -2 (12 voxels wide over x 14..26, 8 tall over y 6..14, eight pixels a
/// voxel: one 8x8 depth tile a voxel) and a row of still cover tufts at z 23, x 15, 16, 17, 23,
/// 24, 25 and 26.75 (camera instances 0 to 6). Vines: a column of vine cells at x 14 (y 8..10)
/// on the wall's face (z 2), and a sheet of them standing alone past the wall's end (x 22..24,
/// y 7..11, z 2) with nothing behind it: a figure behind a vine tests against what lies beyond
/// it, so the tufts at 23 and 24 show through the sheet.
fn fixture() -> Option<Audit> {
    let mut audit = Audit::new()?;
    if !audit.rig.gpu.device.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE) {
        eprintln!("skipped: no indirect first instance");
        audit.finish();
        return None;
    }
    if !crate::wgpu_backend::life_feed::entry_cull_on() {
        eprintln!("skipped: CUBARIUM_FINE_ENTRY_CULL=0 keeps today's cull");
        audit.finish();
        return None;
    }
    // The coarse cells below the picture give the cull its terrain tiles.
    audit.publish(&[Plant {
        cells: (0..PIC.0.div_ceil(8)).flat_map(|x| (0..PIC.1.div_ceil(8)).map(move |z| wood([x, 0, z]))).collect(),
        tip: 0.0,
    }]);
    let mut scene = Scene::empty();
    for x in 0..22 {
        for y in 0..H {
            scene.solid(x, y, 3, 2);
        }
    }
    for y in 8..=10 {
        scene.part(14, y, 2, PART_CROWN_HEART);
    }
    for x in 22..=24 {
        for y in 7..=11 {
            scene.part(x, y, 2, PART_CROWN_HEART);
        }
    }
    scene.solid(21, 8, 23, 3);
    let blue = [0.1, 0.2, 0.7];
    audit.rig.load_style(&scene, VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK));
    let gpu = &audit.rig.gpu;
    audit.core.rebuild_bricks(gpu).unwrap();
    audit.core.sync_meshes(gpu, &audit.rig.r, &scene.cells).unwrap();
    audit.core.set_meadow(gpu, &[GroundPaint { site: [21, 8, 23], rgba: 0xff338833 }], None, true).unwrap();
    let fine = FineScene {
        models: vec![tuft()],
        instances: vec![patch(1, 15.0), patch(2, 16.0), patch(3, 17.0), patch(4, 23.0), patch(5, 24.0), patch(6, 25.0), patch(7, 26.75)],
        level: Some(0),
        ..Default::default()
    };
    audit.core.set_fine(gpu, &audit.rig.r, Some(fine)).unwrap();
    audit.core.set_fine_poses(vec![IDENTITY]);
    audit.core.set_fine_shadows(false);
    Some(audit)
}

fn look(primary: Primary) -> CoreLook {
    CoreLook { primary, life: true, water: false, haze: false, ..plain() }
}

/// The instances layer A's culled records drew in the last picture (none where it was not culled).
fn drawn(audit: &Audit) -> Option<Vec<u32>> {
    let gpu = &audit.rig.gpu;
    let (cover, offset, bytes) = audit.core.culled_cover_args()?;
    let list = read_words(gpu, audit.core.culled_remap()?, 4 * 16).unwrap();
    let words = read_words(gpu, cover, offset + bytes).unwrap();
    let records: Vec<[u32; 5]> = words[offset as usize / 4..].chunks_exact(5).map(|a| <[u32; 5]>::try_from(a).unwrap()).collect();
    Some(kept(&records, &list))
}

/// A camera sequence drawn with the cull `on` or off: two pictures of the first view with the
/// cull off (the vine tiles settle the same way for both runs), then each view in turn, the
/// history carried; each picture, and what the culled records drew in it.
fn sequence(audit: &mut Audit, views: &[CoreView], primary: Primary, on: bool) -> Vec<(Shot, Option<Vec<u32>>)> {
    audit.core.reset_history();
    audit.core.set_cull_fine_plants(false);
    for _ in 0..2 {
        audit.rig.shot(&mut audit.core, &views[0], look(primary));
    }
    audit.core.set_cull_fine_plants(on);
    views.iter().map(|view| {
        let shot = audit.rig.shot(&mut audit.core, view, look(primary));
        (shot, drawn(audit))
    }).collect()
}

fn same_pictures(label: &str, off: &[(Shot, Option<Vec<u32>>)], on: &[(Shot, Option<Vec<u32>>)]) {
    for (i, ((want, _), (got, _))) in off.iter().zip(on).enumerate() {
        assert!(want.rgba == got.rgba, "{label}: picture {i} changed with the cull");
        assert!(want.surface == got.surface, "{label}: picture {i}'s surface or a pick changed with the cull");
    }
}

/// The views: the fixture's, then the camera sliding left and right by fractions of a voxel and
/// back (so a brick skipped in one picture is shown in the next, and the reverse).
fn views() -> Vec<CoreView> {
    [20.0, 19.4, 18.7, 21.3, 23.1, 20.0].into_iter().map(|x| parallel([x, 10.0, 18.0], false, 0.125)).collect()
}

/// **Hand-worked, mesh at one sample and at four.** Each tuft's box reaches a little over half a
/// voxel past its half voxel each side, and the cull rounds its rectangle out by a quarter voxel
/// more: the tuft at 15 touches the depth tiles of x 14..17, the one at 16 those of 15..18, the
/// one at 17 those of 16..19. The vine cells at x 14 mark that tile column (a figure behind them
/// tests against what lies beyond the vine).
///
/// - 16 and 17: behind the wall in every tile they touch, no vine pixel among them: skipped.
/// - 15: behind the wall too, but it touches the vine column: drawn (its fragments are discarded
///   there as without the cull).
/// - 23: behind the vine sheet in every tile it touches (x 22..25), nothing beyond: the terrain's
///   own depth there is the vine's, nearer than the tuft, yet the tuft shows through: drawn (a
///   tile with a vine pixel is the draw's). 24 and 25: partly or wholly in the open: drawn.
/// - 26.75: wholly off the picture's right edge: skipped.
///
/// The same at one sample as at four, and every picture of the sequence equals the cull-off one.
#[test]
fn cover_behind_the_terrain_is_skipped_at_one_sample_and_at_four_but_not_at_a_vine() {
    let Some(mut audit) = fixture() else { return };
    let views = views();
    for samples in [1, 4] {
        let primary = Primary::Mesh { samples };
        let off = sequence(&mut audit, &views, primary, false);
        assert!(off.iter().all(|(_, d)| d.is_none()), "{samples} samples: the cull-off pictures read no list");
        let on = sequence(&mut audit, &views, primary, true);
        same_pictures(&format!("{samples} samples"), &off, &on);
        assert_eq!(on[0].1.as_deref(), Some(&[0, 3, 4, 5][..]),
            "{samples} samples: layer A draws the tuft at the vine and the three in the open alone");
        assert_eq!(on[5].1, on[0].1, "{samples} samples: back at the first view, the same tufts drawn");
    }

    // The census counts what the cull now does at one sample: three tufts skipped (two behind
    // the wall, one off the picture), none of them shown.
    audit.core.reset_history();
    audit.core.set_cull_fine_plants(true);
    audit.core.set_counting(&audit.rig.gpu, true);
    audit.rig.shot(&mut audit.core, &views[0], look(Primary::Mesh { samples: 1 }));
    let counts = audit.core.work_counts(&audit.rig.gpu).expect("work counts");
    audit.core.set_counting(&audit.rig.gpu, false);
    let c = counts.fine_census.expect("a census with fine models");
    assert_ne!(c.tested & TESTED_TERRAIN_CULL, 0, "the terrain cull was counted: {c:?}");
    let cover = &c.kinds[KINDS.iter().position(|&k| k == "cover").unwrap()];
    assert_eq!(cover.terrain_cull.misses, 0, "the cull skips no shown tuft: {cover:?}");
    assert_eq!(cover.terrain_cull.skipped, 3, "two tufts behind the wall and one off the picture: {cover:?}");
    audit.finish();
}

/// **Hand-worked, the ray primary** (no terrain test for cover there): every tuft on the picture
/// is drawn, the wall's too; the one at 26.75, wholly off the picture, is skipped. The pictures
/// are the cull-off ones.
#[test]
fn cover_off_the_picture_is_skipped_where_the_terrain_test_is_not_used() {
    let Some(mut audit) = fixture() else { return };
    let views = views();
    let off = sequence(&mut audit, &views, Primary::Ray, false);
    let on = sequence(&mut audit, &views, Primary::Ray, true);
    same_pictures("the ray primary", &off, &on);
    assert_eq!(on[0].1.as_deref(), Some(&[0, 1, 2, 3, 4, 5][..]), "only the tuft off the picture is skipped");
    audit.finish();
}
