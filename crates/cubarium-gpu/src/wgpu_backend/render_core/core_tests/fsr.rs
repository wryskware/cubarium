//! FSR-PORT: [`CoreLook::fsr`], AMD's FSR upscaler as Smooth's resolve (a switch left off).
//! Off, the frame goes through today's passes and gives today's picture; on, the picture has
//! the output size at each render scale (100, 67 and 50 %); switched back and forth between
//! frames, each resolve starts cold and gives its own cold picture again.
use super::*;
use super::temporal::{SETTINGS, rms};
use crate::wgpu_backend::render_core::{Primary, temporal::{FsrSettings, Settings, scene_size}};

const FSR: FsrSettings = FsrSettings { sharpness: 0., meters_per_voxel: 0.125, object_motion: false };

fn smooth(ratio: f32, fsr: Option<FsrSettings>) -> CoreLook {
    CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false,
        temporal: Some(Settings { render_ratio: ratio, ..SETTINGS }), fsr, ..CoreLook::default() }
}

/// Three frames of a still camera and the work counts of the last.
fn three(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook) -> (Vec<Shot>, [u32; 6], u32) {
    let shots = (0..3).map(|_| rig.shot(core, view, look)).collect();
    let counts = core.work_counts(&rig.gpu).unwrap();
    (shots, counts.temporal_reads, counts.scene_draws)
}

#[test]
fn switched_off_the_frame_is_todays_through_todays_passes() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let view = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.).view(PIC);
    let mut today = rig.core();
    today.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    today.set_counting(&rig.gpu, true);
    let (want, want_reads, want_draws) = three(&rig, &mut today, &view, smooth(1.5, None));
    assert!(want_reads[0] > 0 && want_draws == 1, "the game's resolve ran once a frame: {want_reads:?}");
    // A core that ran FSR, then switched off: the same three frames, bit for bit, and the same
    // work in the game's resolve (its pass ran, over the same pixels and history taps).
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core.set_counting(&rig.gpu, true);
    rig.shot(&mut core, &view, smooth(1.5, Some(FSR)));
    rig.shot(&mut core, &view, smooth(1.5, Some(FSR)));
    assert_eq!(core.work_counts(&rig.gpu).unwrap().temporal_reads, [0; 6], "FSR's frames run no game resolve");
    core.reset_history();
    let (got, reads, draws) = three(&rig, &mut core, &view, smooth(1.5, None));
    assert_eq!(core.temporal.as_ref().unwrap().fsr(), None);
    assert_eq!((reads, draws), (want_reads, want_draws));
    for (k, (a, b)) in want.iter().zip(&got).enumerate() {
        assert!(a.rgba == b.rgba && a.surface == b.surface, "frame {k} differs from today's");
    }
    // Without the temporal resolve (Off, Four samples) the field is ignored.
    for base in [CoreLook { temporal: None, upscale: 1.5, ..smooth(1., None) }, CoreLook { water: false, life: false, ..CoreLook::four_samples() }] {
        let a = rig.shot(&mut core, &view, base);
        let b = rig.shot(&mut core, &view, CoreLook { fsr: Some(FSR), ..base });
        assert!(a.rgba == b.rgba && a.surface == b.surface, "{:?}: FSR changed a frame without Smooth", base.primary);
    }
    rig.no_errors();
}

#[test]
fn fsr_draws_the_output_size_at_each_render_scale() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let view = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.).view(PIC);
    for ratio in [1., 1.5, 2.] {
        let own = rig.shot(&mut core, &view, smooth(ratio, None));
        let shot = rig.shot(&mut core, &view, smooth(ratio, Some(FSR)));
        assert_eq!(shot.rgba.len(), (PIC.0 * PIC.1 * 4) as usize, "at {ratio}");
        assert_eq!(shot.surface.len(), (PIC.0 * PIC.1) as usize, "at {ratio}");
        let t = core.targets.as_ref().unwrap();
        assert_eq!((t.size, t.output_size), (scene_size(PIC, ratio), PIC), "drawn at the scaled size, shown at the picture's");
        assert_eq!(core.temporal.as_ref().unwrap().fsr(), Some(FSR));
        // The cold frame is the same scene: near the game's own cold frame, not black.
        assert!(shot.rgba.chunks_exact(4).any(|p| p[..3] != [0, 0, 0]), "something drawn at {ratio}");
        let d = rms(&own.rgba, &shot.rgba);
        assert!(d < 24., "FSR's cold frame at {ratio} is far from the game's ({d:.1})");
        assert_eq!(own.surface, shot.surface, "picks at {ratio} are the same centred samples");
    }
    rig.no_errors();
}

#[test]
fn switching_back_and_forth_between_frames_recovers_each_resolve() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let view = cam.view(PIC);
    let other = CoreCamera { yaw_deg: cam.yaw_deg + 3., ..cam }.view(PIC);
    let (own, fsr) = (smooth(1.5, None), smooth(1.5, Some(FSR)));
    let own_cold = rig.shot(&mut core, &view, own);
    let fsr_cold = rig.shot(&mut core, &view, fsr);
    for round in 0..2 {
        // A few frames of each, moving, then back to the still camera and the other resolve:
        // its first frame is its cold frame again (a switch starts history afresh).
        for look in [own, fsr] {
            rig.shot(&mut core, &other, look);
            rig.shot(&mut core, &view, look);
        }
        let a = rig.shot(&mut core, &view, own);
        assert!(a.rgba == own_cold.rgba && a.surface == own_cold.surface, "round {round}: the game's resolve came back cold");
        let b = rig.shot(&mut core, &view, fsr);
        assert!(rms(&b.rgba, &fsr_cold.rgba) < 0.5, "round {round}: FSR came back cold ({:.2})", rms(&b.rgba, &fsr_cold.rgba));
        assert_eq!(b.surface, fsr_cold.surface, "round {round}");
    }
    rig.no_errors();
}
