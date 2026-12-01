use super::*;
use crate::wgpu_backend::render_core::{Primary, temporal::Settings};

#[test]
fn temporal_colour_accumulates_while_surface_and_probe_stay_centred() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let view = cam.view(PIC);
    let off = CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false, ..CoreLook::default() };
    let settings = Settings { period: 8, history: 0.7, clamp: 1., flat_history: 1.,
        depth_tolerance: 0.02, cut_distance: 10., cut_angle: 20. };
    let on = CoreLook { temporal: Some(settings), ..off };
    let today = CoreLook { primary: Primary::Mesh { samples: 4 }, ..off };
    let original = rig.shot(&mut core, &view, today);
    let expected = rig.shot(&mut core, &view, off);
    let first = rig.shot(&mut core, &view, on);
    assert_eq!(expected.rgba, first.rgba, "cold resolve uses the centre sample");
    let mut changed = false;
    for _ in 0..4 {
        let next = rig.shot(&mut core, &view, on);
        changed |= next.rgba != first.rgba;
        assert!(next.surface == expected.surface, "every surface word stays centred");
        let (x,y) = (PIC.0/2, PIC.1/2);
        assert_eq!(core.read_surface_at(&rig.gpu,x,y).unwrap(), Some(expected.surface[(y*PIC.0+x) as usize]));
    }
    assert!(changed, "the sample position must change the resolved colour across voxel edges");
    let reset = rig.shot(&mut core, &view, CoreLook { camera_epoch: 1, ..on });
    assert!(reset.rgba == expected.rgba, "an explicit focus cut drops every old pixel");
    let restored = rig.shot(&mut core, &view, off);
    assert!(restored.rgba == expected.rgba && restored.surface == expected.surface);
    let restored_app = rig.shot(&mut core, &view, today);
    assert!(restored_app.rgba == original.rgba && restored_app.surface == original.surface,
        "returning to the four-sample mesh restores every colour and surface word");
    // Warm history again before each invalidation. The independent centre render is the oracle.
    for event in ["resize","jump","world rebind","load"] {
        for _ in 0..3 { rig.shot(&mut core, &view, on); }
        let mut size = PIC;
        let mut after = view;
        match event {
            "resize" => size = (PIC.0+3,PIC.1-1),
            "jump" => after = CoreCamera { yaw_deg: cam.yaw_deg+48., ..cam }.view(size),
            "world rebind" => core.rebind(&rig.gpu, &rig.r),
            _ => {
                let new_world = Scene::empty().floor();
                rig.load(&new_world);
                core.rebind(&rig.gpu, &rig.r);
                let mut enc = rig.gpu.encoder("reload world");
                core.record_tiles(&rig.gpu, &mut enc, None);
                rig.gpu.queue.submit([enc.finish()]);
                core.sync_meshes(&rig.gpu,&rig.r,&new_world.cells).unwrap();
            }
        }
        let fresh = core.render(&rig.gpu,&rig.r,&after,on,size).unwrap().0;
        let reference = core.render(&rig.gpu,&rig.r,&after,off,size).unwrap().0;
        assert!(fresh == reference, "{event} leaked history");
    }
    rig.no_errors();
}
