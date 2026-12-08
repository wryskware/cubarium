//! REAL-LIGHT: the real light on the render core's own picture, on the ray and the mesh
//! primary, with explicit light (`Look` set by hand: the sun's light and direction, no sky
//! light, exposure 1, no emitters), so a pixel's linear colour is its albedo times the gain
//! times the sun's light times N·L.
//!
//! Expectations, from the plain model (never the code's output):
//! - a face turned 60 degrees from the sun takes half the direct light it takes facing it;
//! - a face turned away from the sun takes none (black, with no sky light);
//! - a top far brighter than the display's white is drawn below white, and brighter light
//!   still draws it brighter (the tone curve bends instead of clipping).
//!
//! GPU tests skip without an adapter, as the crate's other GPU tests do.
#![forbid(unsafe_code)]

use super::*;
use crate::weather::{LightModel, Look};
use crate::wgpu_backend::render_core::Primary;

/// The wall's cells: x 4..36, y 2..6, at z = WALL_Z; the floor in front of it is read.
const WALL_Z: u32 = 14;

fn scene() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 4..36 {
        for y in 2..6 {
            s.solid(x, y, WALL_Z, 3);
        }
    }
    s
}

/// The sun toward `dir` (unit) at light `strength` (grey), nothing else lighting the world.
fn sun_only(p: &VoxelParams, dir: [f32; 3], strength: f32) -> Look {
    let mut l = crate::weather::noon(p);
    l.sun = dir;
    l.sun_strength = 1.0;
    l.light_model = LightModel::Real;
    l.real_sun = [strength; 3];
    l.real_sky = [0.0; 3];
    l.exposure = 1.0;
    l.flash_colour = [0.0; 3];
    l
}

fn linear(b: u8) -> f64 {
    let s = f64::from(b) / 255.0;
    if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

struct Read {
    rgba: Vec<u8>,
    /// Floor tops in front of the wall, clear of its shadow and of the picture's edges.
    floor: Vec<usize>,
    /// The wall's front faces (toward the camera, -z).
    front: Vec<usize>,
}

impl Read {
    fn mean_linear(&self, px: &[usize]) -> [f64; 3] {
        [0, 1, 2].map(|c| px.iter().map(|&p| linear(self.rgba[4 * p + c])).sum::<f64>() / px.len() as f64)
    }
    fn max_byte(&self, px: &[usize]) -> u8 {
        px.iter().flat_map(|&p| self.rgba[4 * p..4 * p + 3].iter().copied()).max().unwrap_or(0)
    }
}

/// One picture per light, on each primary.
fn shots(lights: &[([f32; 3], f32)]) -> Vec<(&'static str, Vec<Read>)> {
    let mut p = params();
    p.light_levels = 0;
    let Some(mut rig) = rig_with_params(p) else { return Vec::new() };
    let scene = scene();
    rig.load(&scene);
    let p = rig.r.params();
    // From the front, 45 degrees down: the floor's tops and the wall's front faces.
    let view = CoreCamera::orthographic([20.0, 3.0, 10.0], 0.0, 45.0, 30.0).view(PIC);
    let mut core = rig.core();
    let mut out = Vec::new();
    for (what, primary) in [("ray", Primary::Ray), ("mesh 1x", Primary::Mesh { samples: 1 })] {
        let look = CoreLook { primary, aa: Antialias::None, haze: false, water: false, life: false, ..CoreLook::default() };
        let mut reads = Vec::new();
        for &(dir, strength) in lights {
            rig.r.force_look_for_test(sun_only(&p, dir, strength));
            // A walk frame writes the frame's uniforms, which the core reads.
            rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
            if matches!(primary, Primary::Mesh { .. }) {
                core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
            }
            let shot = rig.shot(&mut core, &view, look);
            let (mut floor, mut front) = (Vec::new(), Vec::new());
            for (i, s) in shot.surface.iter().enumerate() {
                let (x, y, z) = (s[0] & 0xFFF, (s[0] >> 12) & 0x1FF, s[0] >> 21);
                if kind(*s) != 1 {
                    continue;
                }
                if face(*s) == 1 && y == 1 && (3..=9).contains(&z) && (8..=32).contains(&x) {
                    floor.push(i);
                } else if face(*s) == 0 && z == WALL_Z && (3..=4).contains(&y) && (8..=32).contains(&x) {
                    front.push(i);
                }
            }
            assert!(floor.len() >= 200, "{what}: {} floor pixels", floor.len());
            assert!(front.len() >= 50, "{what}: {} wall front pixels", front.len());
            reads.push(Read { rgba: shot.rgba, floor, front });
        }
        out.push((what, reads));
    }
    rig.no_errors();
    out
}

#[test]
fn a_face_turned_60_degrees_from_the_sun_takes_half_its_direct_light() {
    let up = [0.0, 1.0, 0.0];
    // 60 degrees from straight up, toward the camera: the floor's N·L is cos 60 = 1/2.
    let tilted = [0.0, 0.5, -(0.75f32).sqrt()];
    for (what, reads) in shots(&[(up, 1.0), (tilted, 1.0)]) {
        let full = reads[0].mean_linear(&reads[0].floor);
        let half = reads[1].mean_linear(&reads[1].floor);
        for c in 0..3 {
            assert!(full[c] > 0.03, "{what}: the floor facing the sun is dark ({full:?})");
            let r = half[c] / full[c];
            assert!((r - 0.5).abs() < 0.03, "{what}: channel {c} at 60 degrees takes {r:.3} of the light facing it ({half:?} against {full:?})");
        }
    }
}

#[test]
fn a_face_turned_away_from_the_sun_takes_none() {
    // From behind the wall, 30 degrees up: its front faces are turned away (N·L = -0.87);
    // from in front, the same faces are lit, so the faces read are the ones turned to it.
    let behind = [0.0, 0.5, (0.75f32).sqrt()];
    let before = [0.0, 0.5, -(0.75f32).sqrt()];
    for (what, reads) in shots(&[(behind, 1.0), (before, 1.0)]) {
        let away = reads[0].max_byte(&reads[0].front);
        assert!(away <= 1, "{what}: a face turned away from the sun drawn up to {away} of 255");
        let lit = reads[1].mean_linear(&reads[1].front);
        assert!(lit[1] > 0.05, "{what}: the same faces turned to the sun are dark ({lit:?})");
    }
}

#[test]
fn a_top_brighter_than_white_is_drawn_under_white_and_brighter_light_still_brightens_it() {
    let up = [0.0, 1.0, 0.0];
    // The floor's albedo times the gain is well over 0.2 in green: at 8 and 16 its linear
    // green is several times the display's white.
    for (what, reads) in shots(&[(up, 8.0), (up, 16.0)]) {
        for r in &reads {
            let top = r.max_byte(&r.floor);
            assert!(top < 255, "{what}: a top lit far past white clips to {top}");
        }
        let (a, b) = (reads[0].mean_linear(&reads[0].floor), reads[1].mean_linear(&reads[1].floor));
        assert!(b[1] > a[1], "{what}: twice the light did not brighten the top ({a:?} then {b:?})");
    }
}
