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
            vec![CopyDraw { sides: crate::wgpu_backend::render_core::vine::ALL_SIDES,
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
        ).unwrap();
        let fine = rig.shot(&mut core, &view, look);
        assert_eq!(pick(fine.surface[p]), pick(plain.surface[p]));
        assert_eq!(crate::wgpu_backend::life_feed::plant_pick_slot(fine.surface[p]), None);
        assert!(core.visible_vine_pixels(&rig.gpu, &rig.r, &view, look, PIC).unwrap() > 0);
        assert_ne!(&fine.rgba[p * 4..p * 4 + 3], &plain.rgba[p * 4..p * 4 + 3]);
        assert!(core.work_counts(&rig.gpu).unwrap().fine_vine_pixels > 0);
        core.set_vine_draws(&rig.gpu, vec![]).unwrap();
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
    let draw = || CopyDraw { sides: crate::wgpu_backend::render_core::vine::ALL_SIDES,
        origin: [0; 3], lap: (0, 0), ranges: None, weight_b: 0.,
        layers: [Some(held.clone()), None],
    };

    core.begin_vine_uploads(24);
    assert_eq!(core.upload_vine(&rig.gpu, &held, 8), (true, 8));
    assert_eq!(core.upload_vine(&rig.gpu, &staged, 8), (false, 8));
    core.set_vine_draws(&rig.gpu, vec![draw()]).unwrap();

    // Eight bytes on screen plus a sixteen-byte allocation half written.
    core.begin_vine_uploads(24);
    assert_eq!(core.upload_vine(&rig.gpu, &next, 8), (false, 0));
    core.set_vine_draws(&rig.gpu, vec![draw()]).unwrap(); // the camera drops the staged request
    core.begin_vine_uploads(24);
    assert_eq!(core.upload_vine(&rig.gpu, &next, 8), (true, 8));
    rig.no_errors();
}

/// VINE-PICK: changes set only the copies named; a mesh the caller releases leaves the slab
/// (its bytes free for the cap) once no copy draws it: at once when none does, else when the
/// last copy drawing it goes.
#[test]
fn released_vine_meshes_leave_the_cap_when_no_copy_draws_them() {
    use crate::wgpu_backend::render_core::vine::CopyChange;
    let Some(mut rig) = rig_with_params(params()) else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &Scene::empty().cells).unwrap();
    let a = Arc::new(vec![[0, 0]]);
    let b = Arc::new(vec![[1, 0], [2, 0]]);
    let copy = |origin: [i32; 3], faces: &Arc<Vec<[u32; 2]>>| CopyDraw { sides: crate::wgpu_backend::render_core::vine::ALL_SIDES,
        origin, lap: (0, 0), ranges: None, weight_b: 0., layers: [Some(faces.clone()), None],
    };
    // Eight bytes drawn twice; sixteen more do not fit a cap of sixteen.
    core.begin_vine_uploads(16);
    assert_eq!(core.upload_vine(&rig.gpu, &a, 8), (true, 8));
    core.change_vine_draws(&rig.gpu, vec![CopyChange::Set(copy([0; 3], &a)), CopyChange::Set(copy([8, 0, 0], &a))], vec![]).unwrap();
    core.begin_vine_uploads(16);
    assert_eq!(core.upload_vine(&rig.gpu, &b, 16), (false, 0));
    // Released while a copy still draws it: it stays until that copy goes.
    core.change_vine_draws(&rig.gpu, vec![CopyChange::Gone([0; 3])], vec![a.clone()]).unwrap();
    assert_eq!(core.vine_meter().2.removed, 1);
    core.begin_vine_uploads(16);
    assert_eq!(core.upload_vine(&rig.gpu, &b, 16), (false, 0), "a mesh still drawn left the slab");
    core.change_vine_draws(&rig.gpu, vec![CopyChange::Gone([8, 0, 0])], vec![]).unwrap();
    core.begin_vine_uploads(16);
    assert_eq!(core.upload_vine(&rig.gpu, &b, 16), (true, 16), "a released mesh no copy draws kept its bytes");
    // A mesh uploaded but never drawn, released: gone at once.
    core.change_vine_draws(&rig.gpu, vec![], vec![b.clone()]).unwrap();
    core.begin_vine_uploads(16);
    assert_eq!(core.upload_vine(&rig.gpu, &Arc::new(vec![[3, 0], [4, 0]]), 16), (true, 16));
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
    let held = || CopyDraw { sides: crate::wgpu_backend::render_core::vine::ALL_SIDES,
        origin: [8, 0, 0], lap: (0, 0), ranges: None, weight_b: 0.,
        layers: [Some(old.clone()), None],
    };
    let view = CoreCamera::orthographic([12., 5.5, 6.5], 0., 0., 4.).view(PIC);
    let look = CoreLook { primary: Primary::Mesh { samples: 1 }, stamped: true,
        water: false, haze: false, ..plain() };
    core.set_vine_draws(&rig.gpu, vec![held()]).unwrap();
    let before = rig.shot(&mut core, &view, look);
    scene.part(13, 5, 6, PART_CROWN_HEART);
    rig.load_style(&scene, style);
    core.rebuild_bricks(&rig.gpu).unwrap();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    // No replacement bake has arrived on this draw.
    let waiting = rig.shot(&mut core, &view, look);
    core.set_vine_draws(&rig.gpu, vec![]).unwrap();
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
    let held = |ranges| CopyDraw { sides: crate::wgpu_backend::render_core::vine::ALL_SIDES,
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
    core.set_vine_draws(&rig.gpu, vec![held(None)]).unwrap();
    let before = rig.shot(&mut core, &view, look);
    assert!(!hits(&plain, 8).is_empty());
    assert!(hits(&before, 8).is_empty(), "the spill covers this cell");
    assert!(hits(&before, 7).len() < hits(&plain, 7).len(), "the spill replaces its source across the edge");

    scene.part(7, 5, 6, 0);
    rig.load_style(&scene, style);
    core.rebuild_bricks(&rig.gpu).unwrap();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core.set_vine_draws(&rig.gpu, vec![held(Some(Arc::new(vec![1..2])))]).unwrap();
    let after = rig.shot(&mut core, &view, look);
    assert!(hits(&after, 7).is_empty());
    assert_eq!(hits(&after, 8), hits(&plain, 8));
    assert!(!hits(&before, 9).is_empty());
    assert_eq!(hits(&after, 9), hits(&before, 9));
    rig.no_errors();
}

/// VINE-VRAM: **the vine's allocations failing on the core.** The scene of the first test (a
/// vine mark over a rock face), drawn plain and then with one fine copy, while the device
/// refuses first the copy table's growth, then a packed mesh's buffer:
/// - the table's growth hands its fault back from a scope of its own (nothing escapes to an
///   enclosing scope or the device's handler) and the valid table stays bound;
/// - a refused packed-mesh buffer raises its fault in the caller's scope;
/// - after either, the vines forgotten: a new epoch, and the next frame is the plain picture,
///   surface and colour, with nothing raised (no draw from an invalid buffer or table);
/// - with the allocations allowed again, the same copy draws fine detail as before;
/// and first, a refusal by the vine's own byte cap raises nothing and asks for no buffer.
/// Rejects a table installed although it could not be made (every later frame faulting), a
/// forget that leaves a refused buffer in the draw list, and an epoch that does not move.
#[test]
fn vine_allocations_that_fail_are_forgotten_and_the_core_draws_plain() {
    use std::sync::atomic::{AtomicU8, Ordering};
    let Some(mut rig) = rig_with_params(VoxelParams { plants: None, ..params() }) else { return };
    let mut scene = Scene::empty();
    scene.solid(11, 5, 7, 2);
    scene.part(11, 5, 6, PART_CROWN_HEART);
    let colour = [0.1, 0.2, 0.7];
    rig.load_style(&scene, VoxelStyle::new(colour, colour, colour).with_role(ROLE_VINE_MARK));
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let view = CoreCamera::orthographic([11.5, 5.5, 6.5], 0., 0., 4.).view(PIC);
    let p = (PIC.0 * (PIC.1 / 2) + PIC.0 / 2) as usize;
    let look = CoreLook { primary: Primary::Mesh { samples: 1 }, stamped: true, haze: false, water: false, ..plain() };
    let faces = Arc::new(vec![[26 | 42 << 6 | 52 << 12 | 2 << 21 | 2 << 23, 0]]);
    let draw = || CopyDraw { sides: crate::wgpu_backend::render_core::vine::ALL_SIDES, ranges: None, origin: [8, 0, 0], lap: (0, 0), weight_b: 0., layers: [Some(faces.clone()), None] };
    let plain = rig.shot(&mut core, &view, look);
    // A refusal by the vine's own byte cap is no fault and asks the device for nothing.
    core.begin_vine_uploads(4);
    let (refused, fault) = rig.gpu.scoped(|| core.upload_vine(&rig.gpu, &faces, 1 << 20));
    assert_eq!((refused, fault), ((false, 0), None), "a cap refusal");
    assert_eq!(rig.gpu.bytes_asked("vine packed quads"), None, "a cap refusal asked the device for a packed mesh");
    // 0: nothing fails; 1: the copy table; 2: packed meshes.
    let failing = Arc::new(AtomicU8::new(1));
    let fails = failing.clone();
    rig.gpu.set_fail_hook(Some(Arc::new(move |_, label: &str, _| match fails.load(Ordering::SeqCst) {
        1 => label == "vine copies and cell coverage",
        2 => label == "vine packed quads",
        _ => false,
    })));
    let plain_after = |rig: &Rig, core: &mut RenderCore, what: &str| {
        let (shot, fault) = rig.gpu.scoped(|| rig.shot(core, &view, look));
        assert_eq!(fault, None, "{what}: the frame after the vines were forgotten raised a fault");
        assert!(shot.rgba == plain.rgba && shot.surface == plain.surface, "{what}: the frame after the vines were forgotten is not the plain picture");
    };

    let epoch = core.vine_epoch();
    let (table, fault) = rig.gpu.scoped(|| core.set_vine_draws(&rig.gpu, vec![draw()]));
    assert!(table.is_err(), "a copy table that could not be made was installed");
    assert_eq!(fault, None, "the copy table's fault escaped its own scope");
    core.forget_vines();
    assert!(core.vine_epoch().is_some() && core.vine_epoch() != epoch, "forgetting the vines keeps their epoch");
    plain_after(&rig, &mut core, "copy table refused");

    failing.store(2, Ordering::SeqCst);
    let epoch = core.vine_epoch();
    let (_, fault) = rig.gpu.scoped(|| {
        core.begin_vine_uploads(1 << 20);
        let sent = core.upload_vine(&rig.gpu, &faces, 1 << 20);
        core.set_vine_draws(&rig.gpu, vec![draw()]).map(|_| sent)
    });
    assert!(fault.is_some(), "a refused packed-mesh buffer raised nothing in the caller's scope");
    core.forget_vines();
    assert_ne!(core.vine_epoch(), epoch);
    plain_after(&rig, &mut core, "packed mesh refused");

    failing.store(0, Ordering::SeqCst);
    core.set_vine_draws(&rig.gpu, vec![draw()]).unwrap();
    let fine = rig.shot(&mut core, &view, look);
    rig.gpu.set_fail_hook(None);
    assert_ne!(&fine.rgba[p * 4..p * 4 + 3], &plain.rgba[p * 4..p * 4 + 3], "fine detail is back once the allocations succeed");
    rig.no_errors();
}

/// PRESENTER-LEAN: the same copies asked again keep the draws, rows and table they were built
/// into (no build, the same picture); a fade weight that moves, another mesh or no copies
/// build afresh.
#[test]
fn the_same_vine_copies_again_keep_their_draws_and_a_change_builds_afresh() {
    let Some(mut rig) = rig_with_params(params()) else { return };
    let blue = [0.1, 0.2, 0.7];
    let style = VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK);
    let mut scene = Scene::empty();
    scene.solid(11, 5, 7, 2);
    scene.part(11, 5, 6, PART_CROWN_HEART);
    rig.load_style(&scene, style);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let a = Arc::new(vec![[26 | 42 << 6 | 52 << 12 | 2 << 21, 0]]);
    let b = Arc::new(vec![[26 | 42 << 6 | 52 << 12 | 2 << 21, 0]]);
    let copy = |layers: [Option<Arc<Vec<[u32; 2]>>>; 2], weight_b| CopyDraw { sides: crate::wgpu_backend::render_core::vine::ALL_SIDES, origin: [8, 0, 0], lap: (0, 0), ranges: None, weight_b, layers };
    let view = CoreCamera::orthographic([12., 5.5, 6.5], 0., 0., 4.).view(PIC);
    let look = CoreLook { primary: Primary::Mesh { samples: 1 }, stamped: true, water: false, haze: false, ..plain() };
    let plain_shot = rig.shot(&mut core, &view, look);
    let (built, kept) = core.vine_builds();
    core.set_vine_draws(&rig.gpu, vec![copy([Some(a.clone()), None], 0.)]).unwrap();
    assert_eq!(core.vine_builds(), (built + 1, kept));
    let first = rig.shot(&mut core, &view, look);
    assert!(first.surface != plain_shot.surface, "the vine copy draws");
    core.set_vine_draws(&rig.gpu, vec![copy([Some(a.clone()), None], 0.)]).unwrap();
    assert_eq!(core.vine_builds(), (built + 1, kept + 1), "the same copy is kept");
    let again = rig.shot(&mut core, &view, look);
    assert!(again.rgba == first.rgba && again.surface == first.surface, "a kept list draws the same picture");
    // A fade under way (its weight moves each frame), another mesh, nothing: built afresh.
    core.set_vine_draws(&rig.gpu, vec![copy([Some(a.clone()), Some(b.clone())], 0.25)]).unwrap();
    core.set_vine_draws(&rig.gpu, vec![copy([Some(a.clone()), Some(b.clone())], 0.5)]).unwrap();
    core.set_vine_draws(&rig.gpu, vec![copy([Some(b.clone()), None], 0.)]).unwrap();
    assert_eq!(core.vine_builds(), (built + 4, kept + 1));
    core.set_vine_draws(&rig.gpu, vec![]).unwrap();
    assert_eq!(core.vine_builds(), (built + 5, kept + 1));
    let off = rig.shot(&mut core, &view, look);
    assert!(off.rgba == plain_shot.rgba && off.surface == plain_shot.surface, "no copies: the plain picture");
    rig.no_errors();
}

#[test]
fn planned_vine_uploads_match_split_writes_and_last_copy_release() {
    use crate::wgpu_backend::render_core::vine::{ALL_SIDES, CopyChange, Faces};
    let Some(mut rig) = rig_with_params(VoxelParams { plants: None, ..params() }) else { return };
    let mut scene = Scene::empty();
    for x in [11, 13] {
        scene.solid(x, 5, 7, 2);
        scene.part(x, 5, 6, PART_CROWN_HEART);
    }
    let blue = [0.1, 0.2, 0.7];
    rig.load_style(&scene, VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK));
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let front = 42 << 6 | 52 << 12 | 2 << 21 | 2 << 23;
    let pair = Arc::new(vec![[26 | front, 0], [42 | front, 0]]);
    let other = Arc::new(vec![[26 | front, 0]]);
    let copy = |origin| CopyChange::Set(CopyDraw {
        origin, lap: (0, 0), ranges: None, weight_b: 0., sides: ALL_SIDES,
        layers: [Some(pair.clone()), None],
    });
    let view = CoreCamera::orthographic([12.5, 5.5, 6.5], 0., 0., 4.).view(PIC);
    let look = CoreLook { primary: Primary::Mesh { samples: 1 }, stamped: true,
        water: false, haze: false, ..plain() };

    let mut visible = Vec::new();
    for planned in [false, true] {
        let frame = |core: &mut RenderCore, requests: &[(&Faces, usize)]| -> Vec<_> {
            if planned {
                let mut plan = core.plan_vine_uploads(16).unwrap();
                let sent = requests.iter().map(|&(f, b)| plan.upload(f, b)).collect();
                assert!(core.apply_vine_uploads(&rig.gpu, plan));
                sent
            } else {
                core.begin_vine_uploads(16);
                requests.iter().map(|&(f, b)| core.upload_vine(&rig.gpu, f, b)).collect()
            }
        };
        // No budget reserves nothing. The first eight bytes reserve the whole pair.
        assert_eq!(frame(&mut core, &[(&other, 0), (&pair, 8), (&other, 8)]),
            [(false, 0), (false, 8), (false, 0)]);
        core.set_vine_draws(&rig.gpu, vec![]).unwrap();
        assert_eq!(frame(&mut core, &[(&other, 8), (&pair, 16), (&pair, 8)]),
            [(false, 0), (true, 8), (true, 0)]);
        core.change_vine_draws(&rig.gpu, vec![copy([0; 3]), copy([8, 0, 0])], vec![]).unwrap();
        core.change_vine_draws(&rig.gpu, vec![CopyChange::Gone([0; 3])], vec![pair.clone()]).unwrap();
        assert_eq!(frame(&mut core, &[(&other, 8)]), [(false, 0)]);
        rig.shot(&mut core, &view, look);
        visible.push(core.visible_vine_pixels(&rig.gpu, &rig.r, &view, look, PIC).unwrap());

        core.change_vine_draws(&rig.gpu, vec![CopyChange::Gone([8, 0, 0])], vec![]).unwrap();
        assert_eq!(frame(&mut core, &[(&other, 8)]), [(true, 8)]);
        core.change_vine_draws(&rig.gpu, vec![], vec![other.clone()]).unwrap();
        assert_eq!(frame(&mut core, &[(&pair, 16)]), [(true, 16)]);
        core.forget_vines();
    }
    assert!(visible[0] > 0, "the surviving copy must show fine geometry");
    assert_eq!(visible[1], visible[0], "split writes changed the visible geometry");
    rig.no_errors();
}

#[test]
fn planned_vine_uploads_after_forget_cannot_restore_old_meshes() {
    let Some(mut rig) = rig_with_params(params()) else { return };
    let scene = Scene::empty();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let faces = Arc::new(vec![[0, 0], [1, 0]]);
    let mut stale = core.plan_vine_uploads(16).unwrap();
    assert_eq!(stale.upload(&faces, 8), (false, 8));
    core.forget_vines();
    assert!(!core.apply_vine_uploads(&rig.gpu, stale));
    assert_eq!(rig.gpu.bytes_asked("vine packed quads"), None);

    let mut fresh = core.plan_vine_uploads(16).unwrap();
    assert_eq!(fresh.upload(&faces, 16), (true, 16), "the old half must be sent again");
    assert!(core.apply_vine_uploads(&rig.gpu, fresh));
    core.begin_vine_uploads(16);
    assert_eq!(core.upload_vine(&rig.gpu, &faces, 0), (true, 0));
    rig.no_errors();
}
