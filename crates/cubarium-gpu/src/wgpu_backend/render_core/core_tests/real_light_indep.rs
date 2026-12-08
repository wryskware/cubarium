//! REAL-LIGHT-TESTS: the light model's switch on the render core's own picture, on the ray
//! and the mesh primary. The same hand-set `Look` (the sun's light and direction, no sky
//! light, exposure 1) is drawn under each model; only `light_model` differs.
//!
//! Expectations, from the owner's description of the two lights (never the code's output):
//! - real: a floor top with the sun 60 degrees off straight up takes about half the light it
//!   takes with the sun overhead (N·L), and more of the real sun's light draws it brighter;
//! - lean (the old light, still selectable): no facing-the-sun term, so the same two suns
//!   light the top alike, and the real sun's light is not read at all.
//!
//! GPU tests skip without an adapter, as the crate's other GPU tests do.
#![forbid(unsafe_code)]

use super::*;
use crate::weather::{LightModel, Look};
use crate::wgpu_backend::render_core::Primary;

fn look(p: &VoxelParams, model: LightModel, dir: [f32; 3], real_sun: f32) -> Look {
    let mut l = crate::weather::noon(p);
    l.sun = dir;
    l.sun_strength = 1.0;
    l.light_model = model;
    l.real_sun = [real_sun; 3];
    l.real_sky = [0.0; 3];
    l.exposure = 1.0;
    l.flash_colour = [0.0; 3];
    l
}

fn linear(b: u8) -> f64 {
    let s = f64::from(b) / 255.0;
    if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

/// The mean linear green of the open floor's tops, per primary, for each look.
fn floor_green(looks: &[(LightModel, [f32; 3], f32)]) -> Vec<(&'static str, Vec<f64>)> {
    let mut p = params();
    p.light_levels = 0;
    let Some(mut rig) = rig_with_params(p) else { return Vec::new() };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let p = rig.r.params();
    let view = CoreCamera::orthographic([20.0, 3.0, 10.0], 0.0, 45.0, 30.0).view(PIC);
    let mut core = rig.core();
    let mut out = Vec::new();
    for (what, primary) in [("ray", Primary::Ray), ("mesh 1x", Primary::Mesh { samples: 1 })] {
        let cl = CoreLook { primary, aa: Antialias::None, haze: false, water: false, life: false, ..CoreLook::default() };
        let mut means = Vec::new();
        for &(model, dir, real_sun) in looks {
            rig.r.force_look_for_test(look(&p, model, dir, real_sun));
            rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
            if matches!(primary, Primary::Mesh { .. }) {
                core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
            }
            let shot = rig.shot(&mut core, &view, cl);
            let px: Vec<usize> = shot
                .surface
                .iter()
                .enumerate()
                .filter(|(_, s)| {
                    let (x, y, z) = (s[0] & 0xFFF, (s[0] >> 12) & 0x1FF, s[0] >> 21);
                    kind(**s) == 1 && face(**s) == 1 && y == 1 && (4..=16).contains(&z) && (8..=32).contains(&x)
                })
                .map(|(i, _)| i)
                .collect();
            assert!(px.len() >= 200, "{what}: {} floor pixels", px.len());
            let g = px.iter().map(|&i| linear(shot.rgba[4 * i + 1])).sum::<f64>() / px.len() as f64;
            means.push(g);
        }
        out.push((what, means));
    }
    rig.no_errors();
    out
}

#[test]
fn only_the_real_light_dims_a_top_the_sun_shines_on_at_60_degrees_and_reads_the_real_sun() {
    let up = [0.0, 1.0, 0.0];
    let tilted = [0.0, 0.5, -(0.75f32).sqrt()]; // 60 degrees off straight up
    let shots = floor_green(&[
        (LightModel::Real, up, 0.5),
        (LightModel::Real, tilted, 0.5),
        (LightModel::Real, up, 1.0),
        (LightModel::Lean, up, 0.5),
        (LightModel::Lean, tilted, 0.5),
        (LightModel::Lean, up, 1.0),
    ]);
    if shots.is_empty() {
        eprintln!("real_light_indep: no adapter, skipped");
    }
    for (what, g) in shots {
        eprintln!("real_light_indep {what}: floor green {g:?}");
        assert!(g[0] > 0.02 && g[3] > 0.02, "{what}: a sunlit floor is dark: {g:?}");
        let real = g[1] / g[0];
        assert!((0.35..0.65).contains(&real), "{what}: real light at 60 degrees keeps {real:.3} of overhead ({g:?})");
        assert!(g[2] > 1.3 * g[0], "{what}: twice the real sun did not brighten the real-lit top ({g:?})");
        let lean = g[4] / g[3];
        assert!((0.9..1.1).contains(&lean), "{what}: lean light at 60 degrees keeps {lean:.3} of overhead ({g:?})");
        assert!((g[5] - g[3]).abs() <= 0.02 * g[3], "{what}: lean light read the real sun's strength ({g:?})");
    }
}
