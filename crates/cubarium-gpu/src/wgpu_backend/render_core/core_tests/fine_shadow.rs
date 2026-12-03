//! MODELS-SHADOW: the fine models' sun map and the hidden cells on the device
//! (`render_core/fine_sun.rs`, `rcore.wgsl` `rcFineSun` / `rcHidden`).
//!
//! Oracles from the geometry, not from the picture: where a box's shadow must fall is worked
//! from the renderer's own sun vector (a point of the box at height `h` over the floor shades
//! the floor `h / L.y` along `-L`), and where it must not is the box's sun side. Each pixel
//! read is first checked to show the cell it is meant to (the core's surface output), so a
//! camera or projection slip fails loudly instead of passing. Brightness differences are
//! judged against the shadow's own contrast, never a pinned value.
//!
//! A child of `core_tests`, GPU only; skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::camera::transform;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary};

/// The floor's top (`Scene::floor`: bedrock at y 0, soil at y 1).
const GROUND: f32 = 2.0;

/// A box of `w x h x w` world voxels, at quarter-voxel fine voxels.
fn block(name: &str, w: i32, h: i32, colour: [f32; 3]) -> Model {
    let n = 4;
    let cells = (0..w * n).flat_map(move |x| (0..h * n).flat_map(move |y| (0..w * n).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: name.into(), finest: 0.25, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: colour, emit: None }],
    )
    .unwrap()
}

fn standing(key: u64, model: usize, at: [f32; 3]) -> FineInstance {
    // A quarter turn: the model's x and z along the world's (as the buildings stand).
    FineInstance { key, model, place: FinePlace::Building { pos: at, heading: std::f32::consts::FRAC_PI_2 } }
}

fn at_once() -> LodLook {
    LodLook { fade_s: 0.0, ..LodLook::default() }
}

/// The renderer's sun (unit, toward it).
fn sun(rig: &Rig) -> [f32; 3] {
    rig.r.look().sun
}

/// Where world point `p` lands in the picture (pixel index), if it does.
fn pixel(view: &CoreView, p: [f32; 3]) -> Option<usize> {
    let c = transform(&view.view_proj, p, 1.0);
    if c[3] <= 0.0 {
        return None;
    }
    let (x, y) = ((c[0] / c[3] + 1.0) * 0.5 * PIC.0 as f32, (1.0 - c[1] / c[3]) * 0.5 * PIC.1 as f32);
    (x >= 0.0 && y >= 0.0 && (x as u32) < PIC.0 && (y as u32) < PIC.1).then(|| y as usize * PIC.0 as usize + x as usize)
}

/// The cell a pixel's surface names (x on the first lap), or `None` for sky or a figure.
fn cell_at(shot: &Shot, p: usize) -> Option<[u32; 3]> {
    let s = shot.surface[p];
    let kind = (s[1] >> 11) & 3;
    if (s[1] & 7) == 7 || kind == 3 {
        return None;
    }
    Some([s[0] & 0xFFF, (s[0] >> 12) & 0x1FF, s[0] >> 21])
}

fn bright(shot: &Shot, p: usize) -> i32 {
    shot.rgba[4 * p..4 * p + 3].iter().map(|&c| i32::from(c)).sum()
}

/// The floor's top at `(x, z)`, its pixel, checked to show the floor there (a cell of it
/// within one of the point: a pixel spans a third of a voxel).
fn floor_pixel(view: &CoreView, shot: &Shot, x: f32, z: f32) -> usize {
    let p = pixel(view, [x, GROUND, z]).unwrap_or_else(|| panic!("floor point ({x}, {z}) is off the picture"));
    let c = cell_at(shot, p);
    let near = c.is_some_and(|c| c[1] == 1 && (c[0] as f32 + 0.5 - x).abs() <= 1.0 && (c[2] as f32 + 0.5 - z).abs() <= 1.0);
    assert!(near, "pixel {p} does not show the floor at ({x}, {z}): {c:?}");
    p
}

fn views(focus: [f32; 3]) -> [(&'static str, CoreView); 2] {
    [
        ("locked orthographic", CoreCamera::orthographic(focus, 0.0, PITCH_MAX, 30.0).view(PIC)),
        ("free perspective", CoreCamera::framing(focus, 30.0, 75.0, 35.0, 30.0, PIC).view(PIC)),
    ]
}

/// **A fine model darkens the floor on its sun's far side and not on its near side**, under
/// the ray primary and the mesh primary, from the locked orthographic camera and a free
/// perspective one. A 2 x 8 x 2 box stands on the floor; the floor where its point 4 voxels up
/// shades (`4 / L.y` along `-L` from it) is darker than without the box, and the floor 3
/// voxels toward the sun from its foot is as it was.
#[test]
fn a_fine_model_darkens_the_floor_on_the_suns_far_side_and_not_the_near_side() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let l = sun(&rig);
    assert!(l[1] > 0.3, "the fixture's sun is up: {l:?}");
    let foot = [12.0, GROUND, 12.0];
    let mid = [foot[0] + 1.0, GROUND + 4.0, foot[2] + 1.0];
    let far = [mid[0] - l[0] * 4.0 / l[1], mid[2] - l[2] * 4.0 / l[1]];
    let hl = (l[0] * l[0] + l[2] * l[2]).sqrt();
    let near = [foot[0] + 1.0 + 3.0 * l[0] / hl, foot[2] + 1.0 + 3.0 * l[2] / hl];
    let app = CoreLook { sun: crate::wgpu_backend::render_core::SunPath::March, ..CoreLook::four_samples() };
    for (primary, look) in [("ray", CoreLook::default()), ("mesh", CoreLook { primary: Primary::Mesh { samples: 4 }, ..CoreLook::default() }), ("mesh", app)] {
        for (name, v) in views([12.0, GROUND, 13.0]) {
            let mut core = rig.core();
            let shoot = |core: &mut RenderCore| if primary == "mesh" { super::mesh_glyphs::mesh_shot(&rig, core, &scene, &v, look) } else { rig.shot(core, &v, look) };
            let bare = shoot(&mut core);
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block("tall", 2, 8, [0.8, 0.8, 0.8])], ..Default::default() })).unwrap();
            core.set_fine_instances(vec![standing(1, 0, foot)], at_once(), Some(0));
            let with = shoot(&mut core);
            let st = core.fine_stats().unwrap();
            assert_eq!((st.instances, st.casters), (1, 1), "{primary} {name}: {st:?}");
            let pf = floor_pixel(&v, &with, far[0], far[1]);
            let pn = floor_pixel(&v, &with, near[0], near[1]);
            let (dark, lit) = (bright(&bare, pf) - bright(&with, pf), bright(&bare, pn) - bright(&with, pn));
            assert!(dark > 12, "{primary} {name}: the floor in the box's shadow is not darker ({dark})");
            assert!(lit.abs() * 4 <= dark, "{primary} {name}: the floor on the sun's side changed by {lit} (shadow {dark})");
            rig.no_errors();
        }
    }
}

/// **A taller model shades a lower one behind it, and a model's own lit top stays lit.** A
/// 2 x 2 x 2 box stands where the 8-tall box's shadow falls at its top's height: its top is
/// darker with the tall box than without it. The tall box's own top (lit, nothing above it)
/// is as bright as the low box's top alone.
#[test]
fn a_taller_model_shades_a_lower_one_behind_it_and_a_lit_top_stays_lit() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let l = sun(&rig);
    let tall_at = [12.0, GROUND, 12.0];
    // The low box's top centre, 2 up, on the ray from the tall box's middle at 3.5 over it,
    // stepped half a voxel further from the tall box so the two never touch.
    let t = 3.5f32;
    let hl = (l[0] * l[0] + l[2] * l[2]).sqrt();
    let top = [13.0 - l[0] * t / l[1] - 0.5 * l[0] / hl, GROUND + 2.0, 13.0 - l[2] * t / l[1] - 0.5 * l[2] / hl];
    let low_at = [top[0] - 1.0, GROUND, top[2] - 1.0];
    for (name, v) in views([top[0], GROUND + 2.0, top[2]]) {
        let mut core = rig.core();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block("tall", 2, 8, [0.8, 0.8, 0.8]), block("low", 2, 2, [0.8, 0.8, 0.8])], ..Default::default() })).unwrap();
        let bare = rig.shot(&mut core, &v, CoreLook::default());
        core.set_fine_instances(vec![standing(2, 1, low_at)], at_once(), Some(0));
        let alone = rig.shot(&mut core, &v, CoreLook::default());
        core.set_fine_instances(vec![standing(1, 0, tall_at), standing(2, 1, low_at)], at_once(), Some(0));
        let both = rig.shot(&mut core, &v, CoreLook::default());
        let p = pixel(&v, top).expect("the low box's top is in the picture");
        assert_ne!(bright(&alone, p), bright(&bare, p), "{name}: pixel {p} does not show the low box");
        let shade = bright(&alone, p) - bright(&both, p);
        assert!(shade > 12, "{name}: the low box's top is not darker under the tall one ({shade})");
        // The tall box's top centre, where nothing stands over it.
        let q = pixel(&v, [13.0, GROUND + 8.0, 13.0]).expect("the tall box's top is in the picture");
        assert!(bright(&both, q) + 4 >= bright(&alone, p), "{name}: the tall box's lit top ({}) is darker than the low box's lit top alone ({})", bright(&both, q), bright(&alone, p));
        rig.no_errors();
    }
}

/// **A hidden cell draws in neither primary and casts no shadow, and stays in the world.** A
/// 6-tall solid pillar on the floor shades the floor down-sun of it; with its cells hidden the
/// pixel over its top shows the floor (the ray primary's walk and the mesh both pass it), the
/// floor in its shadow is as bright as with no pillar, and the core's list holds the cells.
#[test]
fn a_hidden_cell_draws_in_no_primary_and_casts_no_shadow() {
    let Some(mut rig) = rig() else { return };
    let plain = Scene::empty().floor();
    let mut pillar = plain.clone();
    for y in 2..8 {
        pillar.solid(20, y, 12, 2);
    }
    let cells: Vec<[u32; 3]> = (2..8).map(|y| [20, y, 12]).collect();
    rig.load(&plain);
    let l = sun(&rig);
    let up = 3.0f32;
    let shadow = [20.5 - l[0] * up / l[1], 12.5 - l[2] * up / l[1]];
    for (primary, look) in [("ray", CoreLook::default()), ("mesh", CoreLook { primary: Primary::Mesh { samples: 4 }, ..CoreLook::default() })] {
        for (name, v) in views([20.0, GROUND, 13.0]) {
            let shoot = |rig: &Rig, core: &mut RenderCore, scene: &Scene, hide: bool| {
                if primary == "mesh" {
                    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
                }
                core.set_hidden_cells(&rig.gpu, if hide { &cells } else { &[] }).unwrap();
                rig.shot(core, &v, look)
            };
            rig.load(&plain);
            let mut core = rig.core();
            let bare = shoot(&rig, &mut core, &plain, false);
            rig.load(&pillar);
            let mut core = rig.core();
            let shown = shoot(&rig, &mut core, &pillar, false);
            let hidden = shoot(&rig, &mut core, &pillar, true);
            assert_eq!(core.hidden_cells().len(), cells.len(), "{primary} {name}");
            let pf = floor_pixel(&v, &hidden, shadow[0], shadow[1]);
            let dark = bright(&bare, pf) - bright(&shown, pf);
            assert!(dark > 12, "{primary} {name}: the pillar casts no shadow to test against ({dark})");
            let left = bright(&bare, pf) - bright(&hidden, pf);
            assert!(left.abs() * 4 <= dark, "{primary} {name}: the hidden pillar still shades the floor ({left} of {dark})");
            let top = pixel(&v, [20.5, 8.0, 12.5]).expect("the pillar's top is in the picture");
            assert_eq!(cell_at(&shown, top).map(|c| c[1]), Some(7), "{primary} {name}: pixel {top} does not show the pillar's top");
            let seen = cell_at(&hidden, top).expect("the pillar's pixel shows a cell");
            assert!(!cells.contains(&seen), "{primary} {name}: the hidden pillar still draws ({seen:?})");
            rig.no_errors();
        }
    }
}
