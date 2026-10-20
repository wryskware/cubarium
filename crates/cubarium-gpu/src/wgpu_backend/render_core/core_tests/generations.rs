//! ASTRA D2: a pass that sat out while the core's targets were replaced rebinds to the new
//! ones. One core is driven through sizes A -> B -> A with the pass under test idle in between
//! (another primary drawn, or the water, life or sky turned off), then the pass draws again at
//! A through a changed view; its picture and surface must be a fresh core's at that view.
//! Rejects a pass whose cache was keyed on size alone (or on a one-frame "made anew" flag),
//! which writes or reads the textures of the abandoned allocation.
#![forbid(unsafe_code)]

use super::*;
use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
use super::super::MESH_4X;
use super::super::Primary;

const A: (u32, u32) = (96, 64);
const B: (u32, u32) = (64, 48);

/// [`sparse`]'s pillars and corners standing in a shallow pool (free water in the open cells
/// of y 2 over x 6..34, z 4..20), so every pass has something to draw.
fn wet_sparse() -> Scene {
    let mut s = sparse();
    for z in 4..20 {
        for x in 6..34 {
            if s.sky[idx(x, 2, z)] == 255 {
                s.cells[idx(x, 2, z)] = VoxelTexel([0, 255, 0, 0]);
            }
        }
    }
    s
}

/// Three one-voxel animals among the pillars.
fn animals(rig: &mut Rig) {
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    let figures = [[12.5f32, 3.0, 9.5], [21.5, 2.0, 14.5], [37.5, 4.0, 6.5]]
        .iter()
        .enumerate()
        .map(|(i, &pos)| FigureInstance {
            id: i as u64 + 1,
            a: FigureTile {
                first: 0,
                count: 1,
                pos,
                axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                centre: [0.0, 0.5, 0.0],
                radius: 1.0,
                pose: [0.0; 4],
                palette: 0,
                bones: None,
            },
            b: None,
            weight_b: 0.0,
            alpha: 1.0,
            highlight: 0.0,
        })
        .collect();
    rig.r.set_figures(FigureFrame {
        figures,
        palette: vec![PaletteEntry { base: [0.8, 0.2, 0.6], emit: None }],
        ..Default::default()
    });
}

fn first_view(size: (u32, u32)) -> CoreView {
    CoreCamera::perspective([20.0, 4.0, 12.0], 30.0, 40.0, 40.0, 60.0).view(size)
}

fn last_view() -> CoreView {
    CoreCamera::perspective([18.0, 4.0, 11.0], 143.0, 55.0, 36.0, 60.0).view(A)
}

fn full(primary: Primary) -> CoreLook {
    CoreLook { primary, aa: Antialias::None, haze: false, life: true, water: true, ..CoreLook::default() }
}

fn sky(on: bool) -> SkyLook {
    SkyLook { on, haze: HazeRule::WorldZ, ..SkyLook::default() }
}

/// One frame (meshes synced first, as the app does) at `size`: its picture and surface.
fn draw(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Shot {
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    let surface = core.read_surface(&rig.gpu).expect("surface");
    Shot { rgba, surface }
}

/// Run `steps` (look, size, sky on) on one core, then `last` at A through [`last_view`];
/// compare with a fresh core's single `last` frame.
fn check(rig: &Rig, scene: &Scene, what: &str, steps: &[(CoreLook, (u32, u32), bool)], last: (CoreLook, bool)) -> Option<String> {
    let mut core = rig.core();
    for &(look, size, on) in steps {
        core.set_sky(sky(on));
        draw(rig, &mut core, scene, &first_view(size), look, size);
    }
    core.set_sky(sky(last.1));
    let reused = draw(rig, &mut core, scene, &last_view(), last.0, A);
    let mut fresh_core = rig.core();
    fresh_core.set_sky(sky(last.1));
    let fresh = draw(rig, &mut fresh_core, scene, &last_view(), last.0, A);
    let px = |s: &Shot| (0..s.surface.len()).filter(|&p| s.rgba[4 * p..4 * p + 3] != fresh.rgba[4 * p..4 * p + 3]).count();
    let surf = reused.surface.iter().zip(&fresh.surface).filter(|(a, b)| a != b).count();
    (px(&reused) > 0 || surf > 0).then(|| format!("{what}: {} pixels and {surf} surface words differ from a fresh core", px(&reused)))
}

#[test]
fn a_pass_idle_while_the_core_targets_were_replaced_draws_as_a_fresh_core() {
    let Some(mut rig) = rig() else { return };
    let scene = wet_sparse();
    animals(&mut rig);
    rig.load(&scene);
    let dry = |p: Primary| CoreLook { life: false, water: false, ..full(p) };
    let mut wrong = Vec::new();
    // The mesh sat out A -> B -> A under the ray primary (Astra's sequence).
    wrong.extend(check(&rig, &scene, "mesh after Ray B, Ray A", &[(full(MESH_4X), A, false), (full(Primary::Ray), B, false), (full(Primary::Ray), A, false)], (full(MESH_4X), false)));
    // The water and the life passes sat out A -> B -> A, on either primary.
    for p in [Primary::Ray, MESH_4X] {
        // Each alone (the other off throughout), then both.
        for (name, on) in [("water", CoreLook { life: false, ..full(p) }), ("life", CoreLook { water: false, ..full(p) }), ("water and life", full(p))] {
            wrong.extend(check(&rig, &scene, &format!("{name} on {p:?}"), &[(on, A, false), (dry(p), B, false), (dry(p), A, false)], (on, false)));
        }
    }
    // The sky passes sat out A -> B -> A.
    wrong.extend(check(&rig, &scene, "sky", &[(full(Primary::Ray), A, true), (full(Primary::Ray), B, false), (full(Primary::Ray), A, false)], (full(Primary::Ray), true)));
    assert!(wrong.is_empty(), "{wrong:#?}");
    rig.no_errors();
}
