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
