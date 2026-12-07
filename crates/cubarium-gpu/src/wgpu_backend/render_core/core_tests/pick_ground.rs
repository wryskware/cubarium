//! PICK-GROUND (the owner, 2026-12-07: a click on grass, moss or a building picks the ground
//! under it): `RenderCore::record_pick` / `read_pick_at` on the device.
//!
//! Oracle: the same view drawn without the model. A fine model that follows no figure (a
//! building, a fine plant, a free model) is not in the primary's walk, so the pick at a pixel
//! the model covers must answer what the bare frame's surface output holds there: the cell,
//! face, kind and material, at that surface's view depth (behind the model's own). The
//! picture's surface output keeps the model's texel (kind 3, a figure word of all ones), so
//! the picture's passes read what they did before.
//!
//! A child of `core_tests`, GPU only; skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary};

/// The floor's top (`Scene::floor`: bedrock at y 0, soil at y 1).
const GROUND: f32 = 2.0;

/// A box of `w x h x w` world voxels, at quarter-voxel fine voxels.
fn block(w: i32, h: i32) -> Model {
    let n = 4;
    let cells = (0..w * n).flat_map(move |x| (0..h * n).flat_map(move |y| (0..w * n).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: "box".into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: [0.8, 0.8, 0.8], emit: None }],
    )
    .unwrap()
}

/// The pixel's surface texel was written by the figure composite for a model that follows no
/// figure.
fn figureless(t: [u32; 4]) -> bool {
    (t[1] >> 11) & 3 == 3 && t[0] == u32::MAX
}

/// Kind, face, material (0 unless terrain) and cell of a surface texel; `None` for sky.
fn fields(t: [u32; 4]) -> Option<(u32, u32, u32, [u32; 3])> {
    let (kind, face) = ((t[1] >> 11) & 3, t[1] & 7);
    if kind == 0 || face == 7 {
        return None;
    }
    let material = if kind == 1 { (t[1] >> 13) & 3 } else { 0 };
    Some((kind, face, material, [t[0] & 0xFFF, (t[0] >> 12) & 0x1FF, t[0] >> 21]))
}

/// **The pick at a pixel a figureless fine model covers answers the ground the bare frame
/// shows there, at its depth; elsewhere the surface output's own texel.** A 2 x 8 x 2 box on
/// the floor, placed as a building, a fine plant and a free model, under the ray primary and
/// the mesh primary, from a locked orthographic camera and a free perspective one. Rejects a
/// pick of sky on the model (the fault), a pick at the model's own depth (a pivot floating on
/// it), and a pick that changes the picture's own surface output.
#[test]
fn a_pick_on_a_figureless_fine_model_answers_the_ground_the_bare_frame_shows() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let foot = [12.0, GROUND, 12.0];
    let places = [
        ("building", FinePlace::Building { pos: foot, heading: std::f32::consts::FRAC_PI_2 }),
        ("fine plant", FinePlace::Plant { root: [12.0, 1.0, 12.0], quarter: 0, plant: None, exponent: 1.0, top: 8.0 }),
        ("free model", FinePlace::Free { pos: foot, heading: 0.0 }),
    ];
    let views = [
        ("locked orthographic", CoreCamera::orthographic([12.0, GROUND, 13.0], 0.0, PITCH_MAX, 30.0).view(PIC)),
        ("free perspective", CoreCamera::framing([12.0, GROUND + 3.0, 13.0], 30.0, 45.0, 35.0, 30.0, PIC).view(PIC)),
    ];
    for (primary, look) in [("ray", CoreLook::default()), ("mesh", CoreLook { primary: Primary::Mesh { samples: 4 }, ..CoreLook::default() })] {
        for (place_name, place) in places {
            for (view_name, v) in &views {
                let what = format!("{primary} {place_name} {view_name}");
                let mut core = rig.core();
                let shoot = |core: &mut RenderCore| {
                    if primary == "mesh" {
                        core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
                    }
                    rig.shot(core, v, look)
                };
                let bare = shoot(&mut core);
                core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block(2, 8)], ..Default::default() })).unwrap();
                core.set_fine_instances(vec![FineInstance { key: 1, model: 0, place }], LodLook { fade_s: 0.0, ..LodLook::default() }, Some(0));
                let with = shoot(&mut core);
                let covered: Vec<usize> = (0..with.surface.len()).filter(|&p| figureless(with.surface[p])).collect();
                assert!(covered.len() >= 8, "{what}: fixture: the model covers {} pixels as a figureless fine texel", covered.len());
                // A spread of the covered pixels (every one costs a wait), and two the model
                // leaves bare.
                let step = covered.len().div_ceil(16);
                let sample: Vec<usize> = covered.iter().copied().step_by(step).collect();
                let open: Vec<usize> = (0..with.surface.len()).filter(|&p| !figureless(with.surface[p]) && fields(with.surface[p]).is_some()).step_by(97).take(2).collect();
                assert!(!open.is_empty(), "{what}: fixture: no bare floor in the picture");
                for &p in sample.iter().chain(&open) {
                    let (x, y) = (p as u32 % PIC.0, p as u32 / PIC.0);
                    let got = core.read_pick_at(&rig.gpu, &rig.r, x, y).unwrap().expect("a pixel of the picture");
                    let (drawn, want) = (with.surface[p], if figureless(with.surface[p]) { bare.surface[p] } else { with.surface[p] });
                    let depth = |t: [u32; 4]| f32::from_bits(t[2]);
                    match (fields(got), fields(want)) {
                        (None, None) => {}
                        (Some(g), Some(w)) => {
                            // The walk's centre ray is the ray primary's own; the mesh's
                            // rasterised samples may name the neighbouring cell on a cell
                            // boundary and its depth to rounding.
                            let (cells_ok, tol) = if primary == "ray" {
                                (g.3 == w.3, 1e-4)
                            } else {
                                (g.3[1] == w.3[1] && g.3[0].abs_diff(w.3[0]) <= 1 && g.3[2].abs_diff(w.3[2]) <= 1, 1e-2)
                            };
                            assert!(g.0 == w.0 && g.1 == w.1 && g.2 == w.2 && cells_ok, "{what}: pixel ({x}, {y}) picks {g:?}, the bare frame shows {w:?}");
                            let (dg, dw) = (depth(got), depth(want));
                            assert!((dg - dw).abs() <= tol * dw.abs().max(1.0), "{what}: pixel ({x}, {y}) picks depth {dg}, the bare frame's {dw}");
                            if figureless(drawn) {
                                assert!(dg > depth(drawn), "{what}: pixel ({x}, {y}): the pick's depth {dg} is not behind the model's {}", depth(drawn));
                            }
                        }
                        (g, w) => panic!("{what}: pixel ({x}, {y}) picks {g:?}, the bare frame shows {w:?}"),
                    }
                }
                // The picture's own surface output is the model's still.
                let again = core.read_surface(&rig.gpu).expect("surface");
                assert!(again == with.surface, "{what}: the picks changed the surface output");
                rig.no_errors();
            }
        }
    }
}
