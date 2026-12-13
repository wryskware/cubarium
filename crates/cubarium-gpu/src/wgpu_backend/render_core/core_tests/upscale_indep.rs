//! AA-SETTINGS, the independent pass: the render scale under Off and Four samples, from the
//! requirement (brief "What to build" 2): the scene drawn at the scaled size and a plain
//! bilinear pass bringing it to the output size; at 100 % no extra pass and today's picture
//! exactly. Expectations are hand-worked (bilinear taps, scene sizes) or relations between
//! frames of this run (a state revisited draws the same picture), never stored output.
use super::*;
use crate::wgpu_backend::render_core::{Antialias, Primary, temporal::Settings};

/// The settings page's choices as the free camera's look carries them (LightConfig::
/// apply_antialiasing's contract, restated): Off is the one-sample mesh with no image filter
/// and no blending over frames; Four samples is the four-sample mesh; either takes the scale
/// as `upscale`. Smooth is the temporal resolve at the ratio, `upscale` left at 1.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode { Off, Smooth, Four }

fn look_for(base: CoreLook, mode: Mode, ratio: f32) -> CoreLook {
    let four = CoreLook::four_samples();
    match mode {
        Mode::Off => CoreLook { primary: Primary::Mesh { samples: 1 }, aa: Antialias::None, temporal: None, upscale: ratio, ..base },
        Mode::Four => CoreLook { primary: four.primary, aa: four.aa, temporal: None, upscale: ratio, ..base },
        Mode::Smooth => CoreLook { primary: Primary::Mesh { samples: 1 },
            temporal: Some(Settings { render_ratio: ratio, ..temporal::SETTINGS }), upscale: 1.0, ..base },
    }
}

fn is_sky(t: [u32; 4]) -> bool {
    (t[1] >> 11) & 3 == 0 || t[1] & 7 == 7
}

/// **Every order of scale and mode changes at run time leaves exactly the picture that state
/// draws: back at Four samples 100 % it is the first 100 % frame, bit for bit, with no extra
/// pass; each scaled state revisited after a different predecessor is its first picture again;
/// and the sky, drawn at the picture's size, reads the scaled scene's sky share.** With the
/// atmosphere on (the app's sky), water and life on, a view with ground and sky.
/// Rejects: an upscale target or bind group kept across a scale change (a stale or
/// mis-sized picture, or a border left from the state before), the atmosphere still bound to
/// a dropped colour after the pass is let go, the plant or primary state of Off or Smooth
/// leaking into Four samples, a scale left in force at 100 %, and an upscale that drops the
/// alpha (sky share), which would paint the world's colour where the sky belongs.
#[test]
fn every_order_of_changes_draws_each_states_own_picture_and_100_percent_is_today() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.set_sky(SkyLook::default());
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    // Low pitch: ground below, sky above.
    let view = CoreCamera::perspective([20., 4., 12.], 30., 8., 50., 30.).view(PIC);
    let base = CoreLook::four_samples();
    // The filtered sun fills its cache over frames: draw 4 samples at 100 % until it holds still.
    let mut today = rig.shot(&mut core, &view, look_for(base, Mode::Four, 1.0));
    let mut still = false;
    for _ in 0..30 {
        let next = rig.shot(&mut core, &view, look_for(base, Mode::Four, 1.0));
        still = next.rgba == today.rgba && next.surface == today.surface;
        today = next;
        if still { break; }
    }
    assert!(still, "fixture: four samples at 100 % never held still");
    let sky = today.surface.iter().filter(|t| is_sky(**t)).count();
    assert!(sky > 300 && sky < today.surface.len() - 300, "fixture: the view shows ground and sky ({sky} sky pixels)");

    use Mode::{Four, Off, Smooth};
    let order = [
        (Off, 1.5), (Four, 2.0), (Smooth, 1.5), (Off, 2.0), (Four, 1.5), (Off, 1.0), (Smooth, 2.0),
        (Four, 1.0), (Four, 1.5), (Off, 2.0), (Off, 1.5), (Four, 2.0), (Off, 1.0), (Smooth, 1.0),
        (Four, 1.5), (Off, 1.5), (Four, 1.0),
    ];
    let mut first: Vec<((Mode, f32), Shot)> = vec![((Four, 1.0), today)];
    for (i, &(mode, ratio)) in order.iter().enumerate() {
        let when = format!("step {i}: {mode:?} at ratio {ratio} after {:?}", if i > 0 { Some(order[i - 1]) } else { None });
        let shot = rig.shot(&mut core, &view, look_for(base, mode, ratio));
        assert_eq!(shot.rgba.len(), (PIC.0 * PIC.1 * 4) as usize, "{when}: the picture's size");
        let t = core.targets.as_ref().unwrap();
        // Hand-worked scene sizes for 96 x 64: 1.5 gives 64 x 43 (42.67 rounded), 2 gives 48 x 32.
        let scene_at = if ratio == 1.0 { PIC } else if ratio == 1.5 { (64, 43) } else { (48, 32) };
        assert_eq!((t.size, t.output_size), (scene_at, PIC), "{when}: drawn at the scaled size, shown at the picture's");
        if mode != Smooth {
            assert_eq!(core.upscale.is_some(), ratio > 1.0, "{when}: the upscale pass exactly when scaled");
        } else {
            assert!(core.upscale.is_none(), "{when}: Smooth's own resolve scales, no upscale pass");
            continue;
        }
        match first.iter().find(|(k, _)| *k == (mode, ratio)) {
            Some((_, was)) => {
                let differ = shot.rgba.chunks_exact(4).zip(was.rgba.chunks_exact(4)).filter(|(a, b)| a != b).count();
                assert!(differ == 0 && shot.surface == was.surface,
                    "{when}: {differ} pixels differ from this state's first picture (surface same: {})", shot.surface == was.surface);
            }
            None => first.push(((mode, ratio), shot)),
        }
    }

    // The sky share through the upscale: deep inside the sky (no ground within 3 output
    // pixels at 100 %, past the bilinear footprint of a half-size scene), Off at 50 % shows
    // the sky Off at 100 % shows. Tolerance 2 of 255: the sky is drawn per output pixel from
    // the same rays; only rounding of a blended share of 1 can differ.
    let pic = |k: (Mode, f32)| &first.iter().find(|(s, _)| *s == k).unwrap().1;
    let (full, half) = (pic((Off, 1.0)), pic((Off, 2.0)));
    let (w, h) = (PIC.0 as i32, PIC.1 as i32);
    let deep = |x: i32, y: i32| (-3..=3).all(|dy| (-3..=3).all(|dx| {
        let (u, v) = ((x + dx).clamp(0, w - 1), (y + dy).clamp(0, h - 1));
        is_sky(full.surface[(u + w * v) as usize])
    }));
    let mut checked = 0;
    for y in 0..h {
        for x in 0..w {
            if !deep(x, y) { continue; }
            checked += 1;
            let p = 4 * (x + w * y) as usize;
            for c in 0..3 {
                assert!(full.rgba[p + c].abs_diff(half.rgba[p + c]) <= 2,
                    "sky pixel {x},{y} channel {c}: {} at 50 % vs {} at 100 %", half.rgba[p + c], full.rgba[p + c]);
            }
        }
    }
    assert!(checked > 100, "fixture: {checked} deep sky pixels");
    rig.no_errors();
}

/// **At a ratio that does not divide the picture and a picture that is no multiple of the
/// pass's 8 x 8 groups, every output pixel, the last row and column included, is the bilinear
/// read of the scene drawn at the scaled size.** 97 x 63 at 1.5: the scene is 65 x 42
/// (64.67 and 42 rounded). Output pixel x's centre is scene coordinate
/// u = (x + 0.5) * 65 / 97 - 0.5, between scene columns floor(u) and the next (clamped).
/// Rejects a dispatch or bounds check that leaves the right or bottom edge unwritten, a
/// mapping that assumes the nominal ratio (1.5) where the rounded sizes give 97/65 and 63/42,
/// and a half-pixel shift.
#[test]
fn an_odd_picture_at_two_thirds_is_the_scaled_scene_read_bilinearly_to_its_last_pixel() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    let (full, low) = ((97u32, 63u32), (65u32, 42u32));
    let off = CoreLook { water: false, life: false, ..look_for(CoreLook::default(), Mode::Off, 1.0) };
    // The scaled scene keeps the picture's frustum (97 / 63 is not 65 / 42's aspect): the
    // reference is the picture's camera with each pixel step stretched to a scene pixel's.
    let picture = cam.view(full);
    let mut scaled = picture;
    let (sx, sy) = (full.0 as f32 / low.0 as f32, full.1 as f32 / low.1 as f32);
    for k in 0..3 {
        scaled.rays.origin_x[k] *= sx;
        scaled.rays.dir_x[k] *= sx;
        scaled.rays.origin_y[k] *= sy;
        scaled.rays.dir_y[k] *= sy;
    }
    let reference = core.render(&rig.gpu, &rig.r, &scaled, off, low).unwrap().0;
    let up = core.render(&rig.gpu, &rig.r, &picture, CoreLook { upscale: 1.5, ..off }, full).unwrap().0;
    assert_eq!(up.len(), (full.0 * full.1 * 4) as usize);
    let t = core.targets.as_ref().unwrap();
    assert_eq!((t.size, t.output_size), (low, full));
    let taps = |p: u32, o: u32, s: u32| {
        let u = (p as f32 + 0.5) * s as f32 / o as f32 - 0.5;
        let a = (u.floor().max(0.0) as u32).min(s - 1);
        (a, (a + 1).min(s - 1))
    };
    let mut blended = 0;
    for y in 0..full.1 {
        for x in 0..full.0 {
            let ((x0, x1), (y0, y1)) = (taps(x, full.0, low.0), taps(y, full.1, low.1));
            let p = 4 * (x + full.0 * y) as usize;
            for c in 0..3 {
                let v = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(sx, sy)| reference[4 * (sx + low.0 * sy) as usize + c]);
                let (lo, hi) = (*v.iter().min().unwrap(), *v.iter().max().unwrap());
                if lo != hi { blended += 1; }
                let got = up[p + c];
                assert!(got + 2 >= lo && got <= hi.saturating_add(2), "pixel {x},{y} channel {c}: {got} outside the taps {v:?}");
            }
        }
    }
    assert!(blended > 100, "fixture: the view has edges ({blended})");
    rig.no_errors();
}

/// **The plan (top-down) view under a reduced scale: the picture's size, drawn as the plan
/// view draws at 100 % (as under Smooth, whose resolve the plan view also skips), through the
/// fade in and out; leaving it at 67 % gives back the scaled picture from before.** Rejects a
/// plan picture drawn into a scaled target with no pass to bring it up (a wrong size or a
/// corner of the picture), a scale that half applies during the fade, and an upscale state
/// left stale by the plan view.
#[test]
fn the_plan_view_under_a_reduced_scale_draws_at_the_picture_size_and_gives_the_scale_back() {
    use super::super::plan::{PlanLook, PlanTreatment};
    let Some(mut rig) = rig() else { return };
    let scene = mesh_glyphs::stamped_scene();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let view = CoreCamera::orthographic([20.5, 6.5, 12.5], 0.0, 30.0, 20.0).view(PIC);
    let treatment = PlanTreatment::Minimal;
    let plan = |amount: f32, look: CoreLook| CoreLook { plan: PlanLook { amount, treatment, style: treatment.style() }, ..look };
    for mode in [Mode::Four, Mode::Off] {
        let at = |ratio| look_for(CoreLook::four_samples(), mode, ratio);
        // Warm the filtered sun's cache, then the reference pictures.
        for _ in 0..8 { rig.shot(&mut core, &view, at(1.0)); }
        let plan_full = rig.shot(&mut core, &view, plan(1.0, at(1.0)));
        let scaled = rig.shot(&mut core, &view, at(1.5));
        assert_eq!(core.targets.as_ref().unwrap().size, (64, 43), "{mode:?}: fixture, drawn scaled outside the plan view");
        for amount in [0.5, 1.0, 0.5] {
            let shot = rig.shot(&mut core, &view, plan(amount, at(1.5)));
            let t = core.targets.as_ref().unwrap();
            assert_eq!((t.size, t.output_size), (PIC, PIC), "{mode:?} plan {amount}: the plan view at the picture's size");
            assert!(core.upscale.is_none(), "{mode:?} plan {amount}: no upscale pass");
            if amount == 1.0 {
                assert!(shot.rgba == plan_full.rgba && shot.surface == plan_full.surface, "{mode:?}: the plan view at 67 % is its 100 % picture");
            }
        }
        let back = rig.shot(&mut core, &view, at(1.5));
        assert_eq!(core.targets.as_ref().unwrap().size, (64, 43), "{mode:?}: scaled again out of the plan view");
        assert!(back.rgba == scaled.rgba && back.surface == scaled.surface, "{mode:?}: the scaled picture after the plan view is the one before");
    }
    rig.no_errors();
}
