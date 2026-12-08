//! PIC-TESTS (independent pass on VINE-PREP), on the GPU: a vine copy drawn with only the
//! sides `Sides` gives it is the same picture as the copy drawn with every side, for parallel
//! and perspective eyes all round it, close and far, flat and under the horizon's bend (no
//! hole where a side was left out); and a change of a copy's sides alone sets only its
//! arguments (no copy installed again, no weight written) and the arguments it left are no
//! longer drawn.
use super::*;
use crate::voxel::ROLE_VINE_MARK;
use crate::wgpu_backend::render_core::Primary;
use crate::wgpu_backend::render_core::horizon::{Horizon, LandEnd};
use crate::wgpu_backend::render_core::vine::{ALL_SIDES, CopyChange, CopyDraw, Sides};
use std::sync::Arc;

/// Every side of four cubes in the vine mark's cell (11, 5, 6), as a copy at x 8 holds it
/// (cell x 3 of its brick): two of level 2 (half a voxel), one of level 1 and one of level 0,
/// grouped by side as the bake groups them; tone 2, no pick offset.
fn quads() -> Arc<Vec<[u32; 2]>> {
    let cubes = [([24u32, 40, 48], 2u32), ([28, 44, 52], 2), ([26, 40, 52], 1), ([31, 47, 48], 0)];
    Arc::new((0..6u32).flat_map(|k| cubes.iter().map(move |&(q, l)| [q[0] | q[1] << 6 | q[2] << 12 | k << 18 | l << 21 | 2 << 23, 0])).collect())
}

fn copy(faces: &Arc<Vec<[u32; 2]>>, sides: u8) -> CopyDraw {
    CopyDraw { sides, origin: [8, 0, 0], lap: (0, 0), ranges: None, weight_b: 0., layers: [Some(faces.clone()), None] }
}

fn scene() -> Scene {
    let mut scene = Scene::empty();
    scene.solid(11, 5, 7, 2);
    scene.part(11, 5, 6, PART_CROWN_HEART);
    scene
}

#[test]
fn a_copy_drawn_with_its_sides_is_the_picture_drawn_with_every_side() {
    let Some(mut rig) = rig_with_params(VoxelParams { wrap_z: true, ..params() }) else { return };
    let blue = [0.1, 0.2, 0.7];
    let scene = scene();
    rig.load_style(&scene, VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK));
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let faces = quads();
    let focus = [11.5f32, 5.5, 6.5];
    let flat = CoreLook { primary: Primary::Mesh { samples: 1 }, stamped: true, water: false, haze: false, ..plain() };
    // A strong bend: radius 0.25 of the world (10 voxels), no flat middle.
    let bent = CoreLook { horizon: Horizon { end: LandEnd::CurveDeep, distance_vox: 60.0, deep_curve_vox: 10.0, flat_vox: 0.0, ..Horizon::TODAY }, ..flat };
    let mut views = Vec::new();
    for yaw in [0.0f32, 90.0, 150.0, 235.0, 320.0] {
        for pitch in [5.0f32, 35.0, 70.0] {
            views.push(("parallel", CoreCamera::orthographic(focus, yaw, pitch, 5.0).view(PIC)));
            for distance in [2.5f32, 6.0] {
                views.push(("perspective", CoreCamera::perspective(focus, yaw, pitch, 60.0, distance).view(PIC)));
            }
        }
    }
    let (mut culled, mut seen, mut bend_on) = (0, 0, 0);
    for (look_name, look) in [("flat", flat), ("bent", bent)] {
        for (i, (kind, view)) in views.iter().enumerate() {
            let sides = Sides::of(&core.vine_view(view, look)).of_brick([8, 0, 0]);
            bend_on += usize::from(!core.vine_view(view, look).bend.is_flat());
            core.set_vine_draws(&rig.gpu, vec![]).unwrap();
            let plain_shot = rig.shot(&mut core, view, look);
            core.set_vine_draws(&rig.gpu, vec![copy(&faces, ALL_SIDES)]).unwrap();
            let all = rig.shot(&mut core, view, look);
            core.set_vine_draws(&rig.gpu, vec![copy(&faces, sides)]).unwrap();
            let some = rig.shot(&mut core, view, look);
            seen += usize::from(all.surface != plain_shot.surface);
            culled += usize::from(sides != ALL_SIDES);
            assert!(some.surface == all.surface && some.rgba == all.rgba,
                "{look_name}, {kind} view {i} (eye {:?}, forward {:?}): sides {sides:06b} leave a hole", view.eye, view.forward);
        }
    }
    assert!(bend_on >= views.len(), "the bent look bends the vine view: {bend_on}");
    assert!(seen > views.len(), "the vine copy shows in only {seen} pictures");
    assert!(culled > views.len(), "sides left out in only {culled} pictures");
    rig.no_errors();
}

/// The camera looks along +z (parallel): the copy's -z faces face it, its +z faces do not.
/// Changing a copy's sides alone (to +z only, back, then +z and +x) installs nothing and
/// writes no weight, one copy's sides each time, and draws exactly the picture of the copy set
/// afresh with those sides: the arguments it left are not drawn. (The copy's coverage of the
/// plain mark stays, so the reference is a fresh copy, not the plain picture.)
#[test]
fn a_change_of_sides_alone_sets_only_the_arguments_and_frees_the_old() {
    let Some(mut rig) = rig_with_params(params()) else { return };
    let blue = [0.1, 0.2, 0.7];
    let scene = scene();
    rig.load_style(&scene, VoxelStyle::new(blue, blue, blue).with_role(ROLE_VINE_MARK));
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let faces = quads();
    let view = CoreCamera::orthographic([12., 5.5, 6.5], 0., 0., 4.).view(PIC);
    let look = CoreLook { primary: Primary::Mesh { samples: 1 }, stamped: true, water: false, haze: false, ..plain() };
    let (minus_z, plus_z) = (1u8 << 0, 1u8 << 2);
    // The pictures of the copy set afresh with each sides.
    let fresh = |core: &mut RenderCore, sides: u8| {
        core.set_vine_draws(&rig.gpu, vec![]).unwrap();
        core.set_vine_draws(&rig.gpu, vec![copy(&faces, sides)]).unwrap();
        rig.shot(core, &view, look)
    };
    let front = fresh(&mut core, minus_z);
    let back = fresh(&mut core, plus_z);
    let back_x = fresh(&mut core, plus_z | 1 << 4);
    assert!(front.surface != back.surface, "the fixture: the -z faces draw, the +z faces do not");
    core.set_vine_draws(&rig.gpu, vec![]).unwrap();
    core.set_vine_draws(&rig.gpu, vec![copy(&faces, minus_z)]).unwrap();
    let (built, _) = core.vine_builds();
    for (step, sides, want) in [(1, plus_z, &back), (2, minus_z, &front), (3, plus_z | 1 << 4, &back_x)] {
        core.change_vine_draws(&rig.gpu, vec![CopyChange::Set(copy(&faces, sides))], vec![]).unwrap();
        let (_, _, n) = core.vine_meter();
        assert_eq!((n.installed, n.weights, n.removed, n.sides), (0, 0, 0, 1), "step {step}: sides {sides:06b}: {n:?}");
        let shot = rig.shot(&mut core, &view, look);
        assert!(shot.surface == want.surface && shot.rgba == want.rgba, "step {step}: sides {sides:06b} draw otherwise than set afresh");
    }
    assert_eq!(core.vine_builds().0, built + 3, "each change is a change");
    // The same sides again change nothing.
    core.change_vine_draws(&rig.gpu, vec![CopyChange::Set(copy(&faces, plus_z | 1 << 4))], vec![]).unwrap();
    let (_, _, n) = core.vine_meter();
    assert_eq!((n.installed, n.weights, n.sides), (0, 0, 0), "the same sides again: {n:?}");
    rig.no_errors();
}
