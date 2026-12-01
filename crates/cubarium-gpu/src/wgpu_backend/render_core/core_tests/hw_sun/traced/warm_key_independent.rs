//! WARM-KEY-TESTS: independent checks of WARM-KEY on the render core: the hardware sun's
//! pipelines compiled a mode at a time (`RtxPipelines::build_for`, `with_modes`), a mode not
//! compiled yet marching until it lands, and the first build of the structures spread over
//! frames (`set_hardware_sun_first_build`) with remeshes and a device fault on the way.
//!
//! Oracles: the march (RTX-APP's reference; on the stoppers' world the traced sun draws its
//! picture within the 10 pixels the hardware sun tests allow), a fresh whole build of the same
//! terrain on the same core (budget 0), and one picture that tells a traced frame from a
//! marched one: the stoppers' terrain alone in the meshes (no stop geometry) under the full
//! query (`SunPath::Hardware`), which drops the plants' shadows the march keeps
//! (`plant_shadows_land_on_terrain_under_the_hardware_plant_march`). Each test checks its own
//! fixture shows what it needs. Run with
//! `cargo nextest run -p cubarium-gpu --lib --features rtx -E 'test(warm_key_independent)'`.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::mesh_core::rtx::{MeshSun, RtxMode};
use crate::wgpu_backend::render_core::Primary;

/// A rig on a device with ray queries, its core with no hardware sun handed in; `None`
/// (skipped) without one.
fn bare_rig(scene: &Scene) -> Option<(Rig, RenderCore)> {
    allow_ray_queries(true);
    let opened = Gpu::open();
    allow_ray_queries(false);
    let gpu = match opened {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    if !gpu.ray_queries() {
        eprintln!("skipped: the device has no ray queries");
        return None;
    }
    let mut rig = leafy_rig(gpu);
    load_leafy(&mut rig, scene);
    let core = rig.core();
    Some((rig, core))
}

/// The stoppers' world with only its terrain (material) cells: the plants are in the volume
/// for the march, in no mesh for the trace.
fn terrain_only(scene: &Scene) -> Scene {
    let mut t = scene.clone();
    for c in t.cells.iter_mut() {
        if c.material() == 0 {
            *c = VoxelTexel::default();
        }
    }
    t
}

fn one_sample(look: CoreLook) -> CoreLook {
    CoreLook { primary: Primary::Mesh { samples: 1 }, ..look }
}

/// **A mode whose pipelines are not compiled marches until they land, then traces; the mode
/// compiled first is kept; and a set with the new mode handed in while whole structures
/// stand is traced from the next frame.** Pipelines for the 4x full query alone; its frame
/// traces (the fixture: unlike the march, plant shadows gone). A 1x frame then lacks its mode
/// (`hardware_sun_missing`) and draws the march's 1x picture, untraced. The 1x mode compiled
/// on demand (`with_modes`) and handed in: the next 1x frame traces (not the march's picture),
/// and a 4x frame still traces its first picture. Last, from a fresh start: the 4x set alone,
/// one 4x frame (whole structures), the set with both handed in, a 1x frame: it must trace the
/// 1x picture traced before (the doc of `set_hardware_sun`: "structures already made draw with
/// the new set"). Rejects a lazy set that drops a mode it had, a missing mode drawn half-traced
/// or failing, a landed mode never picked up, and shade passes left from the older set.
#[test]
fn warm_key_independent_a_mode_compiled_later_marches_until_it_lands_then_traces() {
    // The whole world in the volume (the march's plants), the meshes made from its terrain.
    let world = stoppers();
    let scene = terrain_only(&world);
    let Some((rig, mut core)) = bare_rig(&world) else { return };
    let (_, view) = &views()[1];
    let four = RtxMode { sun: MeshSun::Hardware, multisampled: true };
    let one = RtxMode { sun: MeshSun::Hardware, multisampled: false };
    let (hw4, hw1) = (mesh(SunPath::Hardware), one_sample(mesh(SunPath::Hardware)));
    let only4 = RtxPipelines::build_for(&rig.gpu, core.mesh_pipelines(), &[four]).expect("the 4x mode's pipelines");
    assert!(only4.has(four) && !only4.has(one), "the fixture: one mode compiled ({:?})", only4.modes());
    core.set_hardware_sun(&rig.gpu, only4.clone()).unwrap();
    core.set_hardware_sun_first_build(0);
    let m4 = mesh_shot(&rig, &mut core, &scene, view, mesh(SunPath::March));
    let m1 = mesh_shot(&rig, &mut core, &scene, view, one_sample(mesh(SunPath::March)));
    let t4 = mesh_shot(&rig, &mut core, &scene, view, hw4);
    assert!(core.hardware_sun_drawn(), "the compiled mode's frame did not trace");
    let lost = differing(&t4, &m4);
    assert!(lost >= 30, "fixture: the traced 4x picture differs from the march at only {lost} pixels: traced and marched frames cannot be told apart");

    assert_eq!(core.hardware_sun_missing(&hw1), Some(one), "the 1x mode is not compiled");
    let waiting = mesh_shot(&rig, &mut core, &scene, view, hw1);
    assert!(!core.hardware_sun_drawn(), "a frame of a mode not compiled says it traced");
    let d = differing(&waiting, &m1);
    assert!(d <= 10, "a frame of a mode not compiled differs from the march at {d} pixels");

    let both = only4.with_modes(&rig.gpu, &[one]).expect("the 1x mode compiled on demand");
    assert!(both.has(four) && both.has(one), "the set with the 1x mode added lost a mode: {:?}", both.modes());
    core.set_hardware_sun(&rig.gpu, both.clone()).unwrap();
    assert_eq!(core.hardware_sun_missing(&hw1), None, "the 1x mode handed in, still missing");
    let t1 = mesh_shot(&rig, &mut core, &scene, view, hw1);
    assert!(core.hardware_sun_drawn(), "the landed 1x mode did not trace");
    let d = differing(&t1, &m1);
    assert!(d >= 30, "the landed 1x mode draws the march's picture (it differs at only {d} pixels; the traced 4x one at {lost})");
    let again4 = mesh_shot(&rig, &mut core, &scene, view, hw4);
    let d = differing(&again4, &t4);
    assert!(core.hardware_sun_drawn() && d <= 10, "after the 1x mode landed the 4x frame traces {} and differs from its first picture at {d} pixels", core.hardware_sun_drawn());

    core.reset_hardware_sun();
    core.set_hardware_sun(&rig.gpu, only4).unwrap();
    let _ = mesh_shot(&rig, &mut core, &scene, view, hw4);
    assert!(core.hardware_sun_drawn(), "the fixture: whole structures under the 4x set");
    core.set_hardware_sun(&rig.gpu, both).unwrap();
    let late1 = mesh_shot(&rig, &mut core, &scene, view, hw1);
    let (to_traced, to_march) = (differing(&late1, &t1), differing(&late1, &m1));
    assert!(
        core.hardware_sun_drawn() && to_traced <= 10,
        "a mode handed in while the structures stand: traced {}, {to_traced} pixels from the traced 1x picture, {to_march} from the march's",
        core.hardware_sun_drawn()
    );
    rig.no_errors();
}

/// **A chunk remeshed during a spread first build is made again before the sun is traced
/// against it.** At one terrain quad a frame (a chunk a frame, in chunk order), the first frame
/// makes chunk 0 (x and z under 16); then a wall goes up in chunk 0, and the build goes on to its
/// end. The remeshed chunk rejoins the queue (the chunks left do not fall on the edit's frame),
/// and the frame that finishes draws a fresh whole build's picture of the walled terrain (same
/// core, budget 0) within 10 pixels. The fixture: the wall shades at least 30 floor pixels in
/// view (the march with and without it), so a terrain BLAS of chunk 0 left from before the wall
/// would lose them. Rejects remeshes dropped during the first build, and a TLAS built over a
/// stale BLAS.
#[test]
fn warm_key_independent_a_chunk_remeshed_during_a_spread_first_build_is_made_again() {
    let a = stoppers();
    let Some((mut rig, mut core)) = traced_rig(&a) else { return };
    let (_, view) = &views()[1];
    let mut c = a.clone();
    for x in 8..14 {
        for y in 2..6 {
            c.solid(x, y, 12, 2);
        }
    }
    let march_a = mesh_shot(&rig, &mut core, &a, view, mesh(SunPath::March));
    core.set_hardware_sun_first_build(1);
    let _ = mesh_shot(&rig, &mut core, &a, view, mesh(SunPath::Hardware));
    let first = core.hardware_sun_build().expect("a build");
    assert!(first.pending >= 2 && first.blas == 1 && !core.hardware_sun_drawn(), "the fixture: one chunk made, more to come, untraced ({first:?})");

    load_leafy(&mut rig, &c);
    core.update_tiles(&rig.gpu, &[TileBox { x: 8..14, z: 12..13 }]).unwrap();
    let (mut frames, mut after_edit) = (0, None);
    let traced = loop {
        let pic = mesh_shot(&rig, &mut core, &c, view, mesh(SunPath::Hardware));
        let b = core.hardware_sun_build().expect("a build");
        frames += 1;
        assert!(frames <= 64, "the first build does not end ({b:?})");
        after_edit.get_or_insert(b.pending);
        if b.pending == 0 {
            assert!(core.hardware_sun_drawn(), "the frame that finished did not trace");
            break pic;
        }
        assert!(!core.hardware_sun_drawn(), "frame {frames} after the edit: traced with {} chunks left", b.pending);
    };
    let march_c = mesh_shot(&rig, &mut core, &c, view, mesh(SunPath::March));
    let shadow = (0..march_c.surface.len()).filter(|&p| march_c.surface[p] == march_a.surface[p] && step(&march_a.rgba, &march_c.rgba, p) > 4).count();
    assert!(shadow >= 30, "fixture: the wall shades only {shadow} pixels of what was in view before it");
    core.reset_hardware_sun();
    core.set_hardware_sun_first_build(0);
    let fresh = mesh_shot(&rig, &mut core, &c, view, mesh(SunPath::Hardware));
    assert!(core.hardware_sun_drawn(), "the fresh whole build did not trace");
    let d = differing(&traced, &fresh);
    assert!(d <= 10, "the spread build's finished picture differs from a fresh whole build at {d} pixels (from the march at {}): a stale BLAS", differing(&traced, &march_c));
    let after_edit = after_edit.expect("a frame");
    assert!(after_edit >= first.pending, "the remeshed chunk did not rejoin the queue: {after_edit} chunks left after the edit's frame, {} before it", first.pending);
    rig.no_errors();
}

/// **A device fault in the middle of a spread first build fails the next frame (as
/// `check_alive` reports it) and never traces.** One quad a frame, one frame in, the device
/// faulted: the next frame's sync or render is an error naming the fault, not a hang, a panic
/// or a picture traced against half-built structures.
#[test]
fn warm_key_independent_a_device_fault_mid_first_build_fails_the_frame() {
    let scene = stoppers();
    let Some((rig, mut core)) = traced_rig(&scene) else { return };
    let (_, view) = &views()[0];
    core.set_hardware_sun_first_build(1);
    let _ = mesh_shot(&rig, &mut core, &scene, view, mesh(SunPath::Hardware));
    let b = core.hardware_sun_build().expect("a build");
    assert!(b.pending > 0, "the fixture: the build is spread ({b:?})");
    rig.gpu.fault("WARM-KEY-TESTS: injected in a first build");
    let err = match core.sync_meshes(&rig.gpu, &rig.r, &scene.cells) {
        Err(e) => e,
        Ok(_) => match core.render(&rig.gpu, &rig.r, view, mesh(SunPath::Hardware), PIC) {
            Err(e) => e,
            Ok(_) => panic!("a frame on a faulted device succeeded (traced {})", core.hardware_sun_drawn()),
        },
    };
    assert!(format!("{err:#}").contains("faulted"), "the frame failed for another reason: {err:#}");
    assert!(!core.hardware_sun_drawn(), "traced after the fault");
}
