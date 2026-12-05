//! HORIZON: picking under the curve. The app picks from the core's surface output (the cell
//! the pixel shows), so a bend that moves where cells are drawn must keep that output naming
//! the cell drawn at each pixel. Oracle: the named top-face texel's centre, lowered by the
//! bend's own law (`horizon::bent`) and projected by the view, lands on the pixel it was read
//! from; flat, it lands there unbent. Skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::horizon::{self, Horizon, LandEnd};
use crate::wgpu_backend::render_core::Primary;

const WORLD: (u32, u32, u32) = (64, 16, 64);
const SIZE: (u32, u32) = (192, 112);

fn torus_rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { width: WORLD.0, height: WORLD.1, depth: WORLD.2, raster_w: WORLD.0 * 4, raster_h: 320, wrap_z: true, ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// Bedrock and soil everywhere: the floor's top at y 2.
fn floor() -> Scene {
    let (w, h, d) = WORLD;
    let n = (w * h * d) as usize;
    let mut s = Scene { cells: vec![VoxelTexel::default(); n], sky: vec![255; n] };
    for z in 0..d {
        for x in 0..w {
            for (y, m) in [(0, 1u8), (1, 3)] {
                let i = VoxelStaging::index(w, h, x, y, z);
                s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
                s.sky[i] = 0;
            }
        }
    }
    s
}

/// The pixels whose named top-face texel, drawn by `bend` from the view's eye on its nearest
/// lap, lands within `tol` px of the pixel, and how many top-face pixels were checked; and
/// how many of those land more than `far` px away unbent.
fn landed(view: &CoreView, shot: &Shot, k: f32, tol: f32, far: f32) -> (usize, usize, usize) {
    let s = 4.0f32; // face texels a voxel side (`params().s`)
    let (mut ok, mut checked, mut moved) = (0, 0, 0);
    for py in 0..SIZE.1 {
        for px in 0..SIZE.0 {
            let got = shot.surface[(py * SIZE.0 + px) as usize];
            if kind(got) != 1 || face(got) != 1 {
                continue;
            }
            checked += 1;
            let c = got[0];
            let (cx, cy, cz) = ((c & 0xFFF) as f32, ((c >> 12) & 0x1FF) as f32, (c >> 21) as f32);
            let (du, dv) = texel(got);
            let local = [cx + (du as f32 + 0.5) / s, cy + 1.0, cz + 1.0 - (dv as f32 + 0.5) / s];
            let q = [px as f32 + 0.5, py as f32 + 0.5];
            let miss = |bend: f32| {
                let mut best = f32::INFINITY;
                for kz in -3..=3 {
                    for kx in -3..=3 {
                        let p = [local[0] + kx as f32 * WORLD.0 as f32, local[1], local[2] + kz as f32 * WORLD.2 as f32];
                        if let Some(at) = view.project(horizon::bent(p, view.eye, bend), SIZE) {
                            best = best.min((at[0] - q[0]).hypot(at[1] - q[1]));
                        }
                    }
                }
                best
            };
            if miss(k) <= tol {
                ok += 1;
            }
            if miss(0.0) > far {
                moved += 1;
            }
        }
    }
    (ok, checked, moved)
}

#[test]
fn under_the_curve_the_surface_names_the_cell_drawn_at_each_pixel() {
    let Some(mut rig) = torus_rig() else { return };
    let scene = floor();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    // A low look across the floor: the ground runs from under the eye to the curved limb.
    let mut cam = CoreCamera::perspective([32.0, 2.0, 32.0], 20.0, 12.0, 35.0, 24.0);
    cam.pitch_deg = 12.0;
    let view = cam.view(SIZE);
    for (end, want_moved) in [(LandEnd::Today, false), (LandEnd::CurveDeep, true)] {
        // A strong curve on this small map (radius 32 voxels), the draw distance well out.
        let h = Horizon { end, distance_worlds: 3.0, deep_curve_worlds: 0.5, ..Horizon::default() };
        let look = CoreLook { primary: Primary::Mesh { samples: 1 }, aa: Antialias::None, life: false, water: false, horizon: h, ..CoreLook::default() };
        let (rgba, _) = core.render(&rig.gpu, &rig.r, &view, look, SIZE).expect("core frame");
        let shot = Shot { rgba, surface: core.read_surface(&rig.gpu).expect("surface") };
        let k = core.bend(h);
        assert_eq!(k > 0.0, want_moved, "{end:?}: bend {k}");
        let (ok, checked, moved) = landed(&view, &shot, k, 1.5, 3.0);
        eprintln!("{end:?}: {ok} of {checked} top-face pixels land on their pixel; {moved} would land over 3 px away unbent");
        assert!(checked > 2000, "{end:?}: the floor must fill much of the view ({checked})");
        assert!(ok as f32 >= 0.98 * checked as f32, "{end:?}: {ok} of {checked} pixels name the cell drawn there");
        if want_moved {
            assert!(moved as f32 > 0.3 * checked as f32, "the curve must move much of the floor ({moved} of {checked})");
        }
    }
    rig.no_errors();
}
