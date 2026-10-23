//! WRAP-RENDER: the free camera on a torus (the world wrapping in z as well as x, `WRAP_Z`).
//!
//! - A torus world and its copy rolled by whole cells both ways, seen through the camera moved by
//!   the same roll, draw the same picture: on the ray primary and on the mesh primary, with the
//!   water and the animals on, the water and an animal straddling the z seam (a seam the passes
//!   handled wrong shows there: a missing lap, a texel fetched off the world, a figure or water
//!   quad on the wrong copy). Expectation from the topology alone: a torus has no place, so a roll
//!   changes nothing but where the camera stands. Tolerance: float ties at cell edges (the moved
//!   camera's rays are not bit-identical), at most 1% of pixels past 2 sRGB steps. The haze is
//!   on, by view depth from the camera's own focus: the fixtures' rule (by world z, `Rig::core`)
//!   and the default's focus (the centre ray's crossing of the strip's middle, z = D / 2) are
//!   both anchored to world z, which a torus doesn't have.
//! - Rays cross the z seam on a torus and stop at it on a ring: a view at `z = 2` looking toward
//!   -z meets the back rows (`z ≥ D - 4`) on the torus and none on the ring.
//!
//! GPU tests: skipped without an adapter, run through labd.
#![forbid(unsafe_code)]

use super::super::{MESH_4X, Primary};
use super::*;
use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};

/// A rig whose renderer is built for a torus (`wrap_z`).
fn torus_rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { wrap_z: true, ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// [`sparse`] with a pool across the z seam (free water in the open cells of y 2 over x 6..34,
/// z 20..24 and 0..4) and a pillar on each side of it.
fn seam_scene() -> Scene {
    let mut s = sparse();
    for z in (20..D).chain(0..4) {
        for x in 6..34 {
            if s.sky[idx(x, 2, z)] == 255 {
                s.cells[idx(x, 2, z)] = VoxelTexel([0, 255, 0, 0]);
            }
        }
    }
    for y in 2..9 {
        s.solid(30, y, D - 1, 2);
        s.solid(31, y, 0, 3);
    }
    s
}

/// `s` rolled by `(dx, dz)` cells: what was at `(x, z)` is at `(x + dx, z + dz)`, both wrapped.
fn rolled(s: &Scene, dx: u32, dz: u32) -> Scene {
    let mut out = s.clone();
    for z in 0..D {
        for y in 0..H {
            for x in 0..W {
                let (to, from) = (idx((x + dx) % W, y, (z + dz) % D), idx(x, y, z));
                out.cells[to] = s.cells[from];
                out.sky[to] = s.sky[from];
            }
        }
    }
    out
}

/// One-voxel animals, one straddling the z seam (its cell at z -0.5 .. 0.5), moved by the roll.
fn animals(rig: &mut Rig, dx: f32, dz: f32) {
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    let wrap = |p: [f32; 3]| [(p[0] + dx).rem_euclid(W as f32), p[1], (p[2] + dz).rem_euclid(D as f32)];
    let figures = [[12.5f32, 3.0, 9.5], [21.5, 3.0, 0.0], [37.5, 4.0, 23.5]]
        .iter()
        .enumerate()
        .map(|(i, &pos)| FigureInstance {
            id: i as u64 + 1,
            a: FigureTile {
                first: 0,
                count: 1,
                pos: wrap(pos),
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
    rig.r.set_figures(FigureFrame { figures, palette: vec![PaletteEntry { base: [0.8, 0.2, 0.6], emit: None }], ..Default::default() });
}

/// Views over the seam and away from it; each as a focus, so the rolled copy's moves with it.
fn wrap_views() -> Vec<(Vec3, f32, f32, bool)> {
    let mut v = Vec::new();
    for (i, yaw) in [0.0f32, 63.0, 180.0, 250.0].into_iter().enumerate() {
        let focus = [[20.0f32, 4.0, 0.5], [38.5, 4.0, 23.0], [20.0, 4.0, 12.0], [1.0, 4.0, 1.0]][i];
        for pitch in [25.0f32, 60.0] {
            v.push((focus, yaw, pitch, true));
            v.push((focus, yaw, pitch, false));
        }
    }
    v
}

fn camera((focus, yaw, pitch, persp): (Vec3, f32, f32, bool), shift: Vec3) -> CoreCamera {
    let f = add(focus, shift);
    if persp { CoreCamera::perspective(f, yaw, pitch, 40.0, 60.0) } else { CoreCamera::orthographic(f, yaw, pitch, 30.0) }
}

/// The core's sky for `camera`: off, as `Rig::core`'s, with the haze by view depth from the
/// camera's focus. A roll moves every texel's z, so a haze taken by world z (`Rig::core`'s
/// rule), or from where the centre ray meets z = D / 2 (the default's focus), changes with it;
/// the camera's own focus depth doesn't.
fn torus_sky(camera: &CoreCamera) -> SkyLook {
    SkyLook { on: false, haze: HazeRule::Distance, focus_depth: super::super::sky::focus_depth(camera), ..SkyLook::default() }
}

fn look(primary: Primary) -> CoreLook {
    CoreLook { primary, aa: Antialias::None, life: true, water: true, ..CoreLook::default() }
}

fn draw(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> Shot {
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, PIC).expect("core frame");
    let surface = core.read_surface(&rig.gpu).expect("surface");
    Shot { rgba, surface }
}

#[test]
fn a_torus_and_its_rolled_copy_draw_the_same_picture() {
    let Some(mut rig) = torus_rig() else { return };
    let (dx, dz) = (13u32, 7u32);
    let base = seam_scene();
    let mut shots: Vec<Vec<Shot>> = Vec::new();
    for (scene, shift) in [(base.clone(), [0.0; 3]), (rolled(&base, dx, dz), [dx as f32, 0.0, dz as f32])] {
        animals(&mut rig, shift[0], shift[2]);
        rig.load(&scene);
        let mut core = rig.core();
        let mut these = Vec::new();
        for primary in [Primary::Ray, MESH_4X] {
            for v in wrap_views() {
                let cam = camera(v, shift);
                core.set_sky(torus_sky(&cam));
                these.push(draw(&rig, &mut core, &scene, &cam.view(PIC), look(primary)));
            }
        }
        shots.push(these);
    }
    let n = PIC.0 as usize * PIC.1 as usize;
    let views = wrap_views().len();
    let (mut drawn, mut water, mut seam_animal) = (0, [0; 2], [0; 2]);
    for (i, (a, b)) in shots[0].iter().zip(&shots[1]).enumerate() {
        let off = (0..n).filter(|&p| step(&a.rgba, &b.rgba, p) > 2).count();
        let what = format!("{} view {}", if i < views { "ray" } else { "mesh" }, i % views);
        assert!(off * 100 <= n, "{what}: {off} of {n} pixels differ past 2 sRGB steps from the rolled copy's");
        drawn += a.surface.iter().filter(|s| kind(**s) != 0).count();
        // Not vacuous on either primary: the pool across the seam and the animal on it drawn.
        water[i / views] += a.surface.iter().filter(|s| s[3] >> 24 == 255).count();
        seam_animal[i / views] += a.surface.iter().filter(|s| kind(**s) == 3 && s[0] == 1).count();
    }
    assert!(drawn > n, "the views met almost nothing");
    assert!(water.iter().all(|&w| w > 0), "no water drawn (ray, mesh): {water:?}");
    assert!(seam_animal.iter().all(|&a| a > 0), "the animal on the seam was not drawn (ray, mesh): {seam_animal:?}");
    rig.no_errors();
}

/// The back rows (`z ≥ D - 4`) a view at `z = 2` looking toward -z meets.
fn back_rows_met(rig: &mut Rig) -> usize {
    let scene = sparse();
    rig.load(&scene);
    let mut core = rig.core();
    let view = CoreCamera::perspective([20.0, 4.0, 2.0], 180.0, 20.0, 40.0, 1.0).view(PIC);
    let mut n = 0;
    for primary in [Primary::Ray, MESH_4X] {
        let shot = draw(rig, &mut core, &scene, &view, CoreLook { primary, aa: Antialias::None, ..CoreLook::default() });
        n += shot.surface.iter().filter(|s| kind(**s) == 1 && s[0] >> 21 >= D - 4).count();
    }
    rig.no_errors();
    n
}

#[test]
fn rays_cross_the_z_seam_on_a_torus_and_stop_at_it_on_a_ring() {
    let Some(mut torus) = torus_rig() else { return };
    let crossed = back_rows_met(&mut torus);
    let Some(mut ring) = rig() else { return };
    let ring_met = back_rows_met(&mut ring);
    assert!(crossed > 50, "the torus's rays met {crossed} pixels of the back rows across the seam");
    assert_eq!(ring_met, 0, "the ring's rays met the back rows through its front edge");
}
