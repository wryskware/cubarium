//! AA-SETTINGS: [`CoreLook::upscale`]. Above 1 the scene is drawn at the scaled size and
//! brought to the picture's size by a bilinear read; at 1 nothing is added; under the temporal
//! resolve the field is ignored. Expectations from the bilinear rule worked by hand.
use super::*;
use crate::wgpu_backend::render_core::{Primary, temporal::Settings};

/// One sample a pixel, no temporal resolve (the Settings page's Off).
fn off() -> CoreLook {
    CoreLook { primary: Primary::Mesh { samples: 1 }, aa: crate::wgpu_backend::render_core::Antialias::None,
        water: false, life: false, ..CoreLook::default() }
}

#[test]
fn half_scale_is_the_half_size_scene_read_bilinearly() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let (low, full) = ((48, 32), (96, 64));
    let reference = core.render(&rig.gpu, &rig.r, &cam.view(low), off(), low).unwrap().0;
    let words = core.read_surface(&rig.gpu).unwrap();
    let up = core.render(&rig.gpu, &rig.r, &cam.view(full), CoreLook { upscale: 2., ..off() }, full).unwrap().0;
    let surface = core.read_surface(&rig.gpu).unwrap();
    assert_eq!(up.len(), 96 * 64 * 4);
    let t = core.targets.as_ref().unwrap();
    assert_eq!((t.size, t.output_size), (low, full), "drawn at the scaled size, shown at the picture's");
    // Output pixel x's centre sits at scene x/2 + 0.25: its bilinear neighbours are scene
    // columns floor((x - 1) / 2) and the next (clamped at the edges).
    let pair = |x: u32, n: u32| {
        let a = (x as i32 - 1).div_euclid(2).max(0) as u32;
        (a, (a + 1).min(n - 1))
    };
    let (mut flat, mut blended, mut nearest_differs) = (0, 0, false);
    for y in 0..64u32 {
        for x in 0..96u32 {
            let p = (x + 96 * y) as usize;
            // The surface (picks) is the nearest scene sample, as under the temporal resolve.
            assert_eq!(surface[p], words[(x / 2 + 48 * (y / 2)) as usize], "surface at {x},{y}");
            let (xs, ys) = (pair(x, 48), pair(y, 32));
            let taps = [(xs.0, ys.0), (xs.1, ys.0), (xs.0, ys.1), (xs.1, ys.1)].map(|(sx, sy)| (sx + 48 * sy) as usize);
            for c in 0..3 {
                let v = taps.map(|s| reference[4 * s + c]);
                let (lo, hi) = (*v.iter().min().unwrap(), *v.iter().max().unwrap());
                let got = up[4 * p + c];
                assert!(got + 2 >= lo && got <= hi.saturating_add(2), "pixel {x},{y} channel {c}: {got} outside {v:?}");
                if lo == hi { flat += 1; assert!(got.abs_diff(lo) <= 1, "flat pixel {x},{y}: {got} vs {lo}"); } else { blended += 1; }
            }
            let near = (x / 2 + 48 * (y / 2)) as usize;
            nearest_differs |= up[4 * p..4 * p + 3] != reference[4 * near..4 * near + 3];
        }
    }
    assert!(flat > 0 && blended > 0, "the view has flat areas ({flat}) and edges ({blended})");
    assert!(nearest_differs, "bilinear, not the nearest scene pixel");
    rig.no_errors();
}

#[test]
fn full_scale_adds_nothing_and_the_temporal_resolve_ignores_the_field() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let view = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.).view(PIC);
    let four = CoreLook { water: false, life: false, ..CoreLook::four_samples() };
    core.set_counting(&rig.gpu, true);
    let today = rig.shot(&mut core, &view, four);
    assert!(core.upscale.is_none(), "no upscale at 100 %");
    // Scaled, then back: the 100 % frame is today's again, bit for bit, through one draw.
    let scaled = rig.shot(&mut core, &view, CoreLook { upscale: 1.5, ..four });
    assert!(core.upscale.is_some());
    let t = core.targets.as_ref().unwrap();
    assert_eq!((t.size, t.output_size), ((64, 43), PIC), "four samples drawn at 67 %");
    assert_eq!(core.work_counts(&rig.gpu).unwrap().scene_draws, 1, "the scene is drawn once");
    assert_ne!(scaled.rgba, today.rgba);
    let back = rig.shot(&mut core, &view, four);
    assert!(core.upscale.is_none(), "the upscale's picture is let go at 100 %");
    assert!(back.rgba == today.rgba && back.surface == today.surface, "100 % is today's picture");
    let t = core.targets.as_ref().unwrap();
    assert_eq!((t.size, t.output_size), (PIC, PIC));
    // Under the temporal resolve its own ratio decides; the field changes nothing.
    let smooth = CoreLook { primary: Primary::Mesh { samples: 1 }, temporal: Some(Settings { render_ratio: 1.5, ..temporal::SETTINGS }), ..four };
    core.reset_history();
    let a = rig.shot(&mut core, &view, smooth);
    assert!(core.upscale.is_none());
    core.reset_history();
    let b = rig.shot(&mut core, &view, CoreLook { upscale: 2., ..smooth });
    assert!(a.rgba == b.rgba && a.surface == b.surface, "Smooth ignores the upscale field");
    rig.no_errors();
}

#[test]
fn scaled_frames_draw_the_atmosphere_at_the_picture_size() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.set_sky(SkyLook::default());
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let view = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.).view(PIC);
    for look in [CoreLook { upscale: 1.5, ..off() }, CoreLook { upscale: 2., ..CoreLook::four_samples() }] {
        let shot = rig.shot(&mut core, &view, look);
        assert_eq!(shot.rgba.len(), (PIC.0 * PIC.1 * 4) as usize);
        let t = core.targets.as_ref().unwrap();
        assert_eq!(t.output_size, PIC, "{:?}", look.primary);
        assert!(t.size.0 < PIC.0 && t.size.1 < PIC.1, "{:?}: drawn at {:?}", look.primary, t.size);
        assert!(shot.rgba.chunks_exact(4).any(|p| p[..3] != [0, 0, 0]), "something drawn");
    }
    rig.no_errors();
}
