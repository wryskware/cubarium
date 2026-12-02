use super::*;
use crate::voxel::ROLE_VINE_MARK;
use crate::wgpu_backend::render_core::{Primary, vine::CopyDraw};
use std::sync::Arc;

#[test]
fn counted_fine_vine_picks_its_plain_owner_and_disabling_restores_every_pixel() {
    let Some(mut rig) = rig_with_params(VoxelParams {
        plants: None,
        ..params()
    }) else {
        return;
    };
    let mut scene = Scene::empty();
    scene.solid(11, 5, 7, 2);
    scene.part(11, 5, 6, PART_CROWN_HEART);
    let colour = [0.1, 0.2, 0.7];
    rig.load_style(
        &scene,
        VoxelStyle::new(colour, colour, colour).with_role(ROLE_VINE_MARK),
    );
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core.set_counting(&rig.gpu, true);
    let view = CoreCamera::orthographic([11.5, 5.5, 6.5], 0., 0., 4.).view(PIC);
    let p = (PIC.0 * (PIC.1 / 2) + PIC.0 / 2) as usize;
    for samples in [1, 4] {
        let look = CoreLook {
            primary: Primary::Mesh { samples },
            stamped: true,
            haze: false,
            water: false,
            ..plain()
        };
        let plain = rig.shot(&mut core, &view, look);
        let pick = |s| (kind(s), s[0]);
        assert_eq!(pick(plain.surface[p]), (2, cell(11, 5, 6)));
        core.set_vine_draws(
            &rig.gpu,
            vec![CopyDraw {
                ranges: None,
                origin: [8, 0, 0],
                lap: (0, 0),
                weight_b: 0.,
                layers: [
                    Some(Arc::new(vec![[
                        26 | 42 << 6 | 52 << 12 | 2 << 21 | 2 << 23,
                        0,
                    ]])),
                    None,
                ],
            }],
        );
        let fine = rig.shot(&mut core, &view, look);
        assert_eq!(pick(fine.surface[p]), pick(plain.surface[p]));
        assert_eq!(crate::wgpu_backend::life_feed::plant_pick_slot(fine.surface[p]), None);
        assert!(core.visible_vine_pixels(&rig.gpu, &rig.r, &view, look, PIC).unwrap() > 0);
        assert_ne!(&fine.rgba[p * 4..p * 4 + 3], &plain.rgba[p * 4..p * 4 + 3]);
        assert!(core.work_counts(&rig.gpu).unwrap().fine_vine_pixels > 0);
        core.set_vine_draws(&rig.gpu, vec![]);
        let off = rig.shot(&mut core, &view, look);
        assert!(off.rgba == plain.rgba && off.surface == plain.surface);
        assert_eq!(core.work_counts(&rig.gpu).unwrap().fine_vine_pixels, 0);
    }
    rig.no_errors();
}

#[test]
fn held_and_staged_vine_buffers_share_one_byte_cap() {
    let Some(mut rig) = rig_with_params(params()) else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &Scene::empty().cells).unwrap();
    let held = Arc::new(vec![[0, 0]]);
    let staged = Arc::new(vec![[1, 0], [2, 0]]);
    let next = Arc::new(vec![[3, 0]]);
    let draw = || CopyDraw {
        origin: [0; 3], lap: (0, 0), ranges: None, weight_b: 0.,
        layers: [Some(held.clone()), None],
    };

    core.begin_vine_uploads(24);
    assert_eq!(core.upload_vine(&rig.gpu, &held, 8), (true, 8));
    assert_eq!(core.upload_vine(&rig.gpu, &staged, 8), (false, 8));
    core.set_vine_draws(&rig.gpu, vec![draw()]);

    // Eight bytes on screen plus a sixteen-byte allocation half written.
    core.begin_vine_uploads(24);
    assert_eq!(core.upload_vine(&rig.gpu, &next, 8), (false, 0));
    core.set_vine_draws(&rig.gpu, vec![draw()]); // the camera drops the staged request
    core.begin_vine_uploads(24);
    assert_eq!(core.upload_vine(&rig.gpu, &next, 8), (true, 8));
    rig.no_errors();
}

#[test]
fn new_mark_in_a_held_brick_keeps_its_plain_pixels() {
    let Some(mut rig) = rig_with_params(params()) else { return };
    let blue = [0.1, 0.2, 0.7];
    let style = VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK);
    let mut scene = Scene::empty();
    scene.solid(11, 5, 7, 2);
    scene.solid(13, 5, 7, 2);
    scene.part(11, 5, 6, PART_CROWN_HEART);
    rig.load_style(&scene, style);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let old = Arc::new(vec![[26 | 42 << 6 | 52 << 12 | 2 << 21, 0]]);
    let held = || CopyDraw {
        origin: [8, 0, 0], lap: (0, 0), ranges: None, weight_b: 0.,
        layers: [Some(old.clone()), None],
    };
    let view = CoreCamera::orthographic([12., 5.5, 6.5], 0., 0., 4.).view(PIC);
    let look = CoreLook { primary: Primary::Mesh { samples: 1 }, stamped: true,
        water: false, haze: false, ..plain() };
    core.set_vine_draws(&rig.gpu, vec![held()]);
    let before = rig.shot(&mut core, &view, look);
    scene.part(13, 5, 6, PART_CROWN_HEART);
    rig.load_style(&scene, style);
    core.rebuild_bricks(&rig.gpu).unwrap();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    // No replacement bake has arrived on this draw.
    let waiting = rig.shot(&mut core, &view, look);
    core.set_vine_draws(&rig.gpu, vec![]);
    let plain = rig.shot(&mut core, &view, look);
    let mark = |hit: [u32; 4], x| kind(hit) == 2 && hit[0] == cell(x, 5, 6);
    assert!(before.surface.iter().any(|&hit| mark(hit, 11)));
    assert!(before.surface.iter().zip(&waiting.surface)
        .filter(|(hit, _)| mark(**hit, 11)).all(|(old, held)| old == held));
    let added = |s: &Shot| s.surface.iter().enumerate()
        .filter_map(|(p, &hit)| mark(hit, 13).then_some(p)).collect::<Vec<_>>();
    let expected = added(&plain);
    assert!(!expected.is_empty(), "the new mark is visible from this camera");
    let actual = added(&waiting);
    assert!(actual == expected, "new mark has {} of {} plain pixels", actual.len(), expected.len());
    rig.no_errors();
}

#[test]
fn filtering_a_held_vine_spill_restores_the_plain_cell_across_the_edge() {
    let Some(mut rig) = rig_with_params(params()) else { return };
    let blue = [0.1, 0.2, 0.7];
    let style = VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK);
    let mut scene = Scene::empty();
    for x in [7, 8, 9] {
        scene.solid(x, 5, 7, 2);
        scene.part(x, 5, 6, PART_CROWN_HEART);
    }
    rig.load_style(&scene, style);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let front = 42 << 6 | 52 << 12 | 1 << 21;
    let mesh = Arc::new(vec![[front, 7], [front | 8, 0]]);
    let held = |ranges| CopyDraw {
        origin: [8, 0, 0], lap: (0, 0), ranges, weight_b: 0.,
        layers: [Some(mesh.clone()), None],
    };
    let view = CoreCamera::orthographic([8.5, 5.5, 6.5], 0., 0., 4.).view(PIC);
    let look = CoreLook { primary: Primary::Mesh { samples: 1 }, stamped: true,
        water: false, haze: false, ..plain() };
    let hits = |shot: &Shot, x| shot.surface.iter().enumerate()
        .filter_map(|(p, &hit)| (kind(hit) == 2 && hit[0] == cell(x, 5, 6)).then_some(p))
        .collect::<Vec<_>>();
    let plain = rig.shot(&mut core, &view, look);
    core.set_vine_draws(&rig.gpu, vec![held(None)]);
    let before = rig.shot(&mut core, &view, look);
    assert!(!hits(&plain, 8).is_empty());
    assert!(hits(&before, 8).is_empty(), "the spill covers this cell");
    assert!(hits(&before, 7).len() < hits(&plain, 7).len(), "the spill replaces its source across the edge");

    scene.part(7, 5, 6, 0);
    rig.load_style(&scene, style);
    core.rebuild_bricks(&rig.gpu).unwrap();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core.set_vine_draws(&rig.gpu, vec![held(Some(Arc::new(vec![1..2])))]);
    let after = rig.shot(&mut core, &view, look);
    assert!(hits(&after, 7).is_empty());
    assert_eq!(hits(&after, 8), hits(&plain, 8));
    assert!(!hits(&before, 9).is_empty());
    assert_eq!(hits(&after, 9), hits(&before, 9));
    rig.no_errors();
}
