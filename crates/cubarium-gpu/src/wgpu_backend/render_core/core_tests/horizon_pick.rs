//! HORIZON: picking under the curve. The app picks from the core's surface output (the cell
//! the pixel shows), so a bend that moves where cells are drawn must keep that output naming
//! the cell drawn at each pixel. Oracle: the named top-face texel, lowered by the bend's own
//! law (`horizon::Bend::bent`, measured from the focus) and projected by the view, covers the
//! pixel it was read from; flat, it covers it unbent. Skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::horizon::{Bend, Horizon, LandEnd};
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

/// The laps searched each way for a named texel's copy: every copy short of the view's far
/// plane (the zoom plus [`camera::REACH_PAST_FOCUS`] from the eye), and one more.
fn laps(zoom: f32) -> i32 {
    use crate::wgpu_backend::render_core::camera::REACH_PAST_FOCUS;
    ((zoom + REACH_PAST_FOCUS) / WORLD.0.min(WORLD.2) as f32).ceil() as i32 + 1
}

/// How far (voxels, up or down) the drawn floor may lie from the bend's law. The raster bends
/// each vertex of a greedy face (at most one chunk, [`mesher::CHUNK`] voxels, a side; two
/// triangles) and draws the flat triangle between, so a point inside is drawn at the
/// interpolated drop, not its own. For a drop whose second derivative is at most `2k` in any
/// direction (`k max(0, r - flat)^2`), the interpolant's error at a point of a triangle is at most
/// `k (R^2 - |x - c|^2) <= k R^2`, R the triangle's circumradius: half the face's diagonal.
fn facet(bend: Bend) -> f32 {
    use crate::wgpu_backend::mesh_core::mesher::CHUNK;
    if bend.is_flat() { 0.0 } else { bend.k * 0.5 * (CHUNK * CHUNK) as f32 }
}

/// Every checked top-face pixel: whether its named texel, drawn by `bend` on its nearest lap,
/// covers it (the pixel's centre within the texel's projected footprint: the centre's miss at
/// most its farthest corner's, plus `slack` px for raster rounding, plus how far the facet
/// error of [`facet`] moves the texel on the picture there).
struct Landed {
    checked: usize,
    /// (px, py) of each pixel whose named texel does not cover it.
    misses: Vec<(u32, u32)>,
}

fn landed(view: &CoreView, zoom: f32, shot: &Shot, bend: Bend, slack: f32) -> Landed {
    let laps = laps(zoom);
    let s = 4.0f32; // face texels a voxel side (`params().s`)
    let h = 0.5 / s;
    let sag = facet(bend);
    let mut out = Landed { checked: 0, misses: Vec::new() };
    for py in 0..SIZE.1 {
        for px in 0..SIZE.0 {
            let got = shot.surface[(py * SIZE.0 + px) as usize];
            if kind(got) != 1 || face(got) != 1 {
                continue;
            }
            out.checked += 1;
            let c = got[0];
            let (cx, cy, cz) = ((c & 0xFFF) as f32, ((c >> 12) & 0x1FF) as f32, (c >> 21) as f32);
            let (du, dv) = texel(got);
            let local = [cx + (du as f32 + 0.5) / s, cy + 1.0, cz + 1.0 - (dv as f32 + 0.5) / s];
            let q = [px as f32 + 0.5, py as f32 + 0.5];
            // The nearest lap's texel: its centre's miss less what it may miss by.
            let mut best = f32::INFINITY;
            for kz in -laps..=laps {
                for kx in -laps..=laps {
                    let p = [local[0] + kx as f32 * WORLD.0 as f32, local[1], local[2] + kz as f32 * WORLD.2 as f32];
                    let b = bend.bent(p);
                    let Some(at) = view.project(b, SIZE) else { continue };
                    let d = (at[0] - q[0]).hypot(at[1] - q[1]);
                    // (a texel's footprint and the facet error are a few px at most: another lap)
                    if d > 40.0 {
                        continue;
                    }
                    let px_of = |w: [f32; 3]| view.project(w, SIZE).map_or(f32::INFINITY, |k| (k[0] - at[0]).hypot(k[1] - at[1]));
                    let reach = [[-h, -h], [-h, h], [h, -h], [h, h]].iter()
                        .map(|o| px_of(bend.bent([p[0] + o[0], p[1], p[2] + o[1]])))
                        .fold(0.0f32, f32::max);
                    let sag_px = if sag > 0.0 { px_of([b[0], b[1] - sag, b[2]]).max(px_of([b[0], b[1] + sag, b[2]])) } else { 0.0 };
                    best = best.min(d - reach - sag_px);
                }
            }
            if best > slack {
                out.misses.push((px, py));
            }
        }
    }
    out
}

/// The floor's top row in each picture column (the limb: where the floor meets the sky).
fn limb(shot: &Shot) -> Vec<Option<u32>> {
    (0..SIZE.0).map(|px| (0..SIZE.1).find(|&py| kind(shot.surface[(py * SIZE.0 + px) as usize]) == 1)).collect()
}

/// Under every land's end, the cell the surface output names at a pixel is the one drawn there:
/// `today` sets the bar with the flat projection, and the curve meets the same bar with the
/// bent projection. The allowance: a pixel may miss only within [`LIMB_ROWS`] rows of the limb,
/// where a texel is a tenth of a pixel and the ground is seen at under two degrees, plus
/// [`STRAY`] pixels anywhere (raster rounding at a texel's edge). The check discriminates: the
/// curve's surface, judged by the flat projection (what a picking surface the bend left out
/// would name), misses at far more pixels.
#[test]
fn under_the_curve_the_surface_names_the_cell_drawn_at_each_pixel() {
    const LIMB_ROWS: u32 = 3;
    const STRAY: usize = 4;
    let Some(mut rig) = torus_rig() else { return };
    let scene = floor();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    // A low look across the floor: the ground runs from under the eye to the limb.
    let mut cam = CoreCamera::perspective([32.0, 2.0, 32.0], 20.0, 12.0, 35.0, 24.0);
    cam.pitch_deg = 12.0;
    let view = cam.view(SIZE);
    // Curves on this small map past 8 voxels round the focus, the draw distance well out:
    // radii of 4 and 2 worlds (256 and 128 voxels) drop the floor 30 to 60 voxels at 128 voxels
    // out, while its facets stay within a quarter and a half voxel of the law.
    for end in [LandEnd::Today, LandEnd::Curve, LandEnd::CurveDeep] {
        let h = Horizon { end, distance_worlds: 3.0, curve_worlds: 4.0, deep_curve_worlds: 2.0, flat_worlds: 0.125, ..Horizon::default() };
        let look = CoreLook { primary: Primary::Mesh { samples: 1 }, aa: Antialias::None, life: false, water: false, horizon: h, ..CoreLook::default() };
        let (rgba, _) = core.render(&rig.gpu, &rig.r, &view, look, SIZE).expect("core frame");
        let shot = Shot { rgba, surface: core.read_surface(&rig.gpu).expect("surface") };
        let bend = core.bend(h, view.bend.at);
        assert_eq!(bend.at, [32.0, 32.0], "measured from the focus");
        assert_eq!(bend.is_flat(), end == LandEnd::Today, "{end:?}: bend {bend:?}");
        let got = landed(&view, cam.zoom, &shot, bend, 0.75);
        let top = limb(&shot);
        let stray: Vec<_> = got.misses.iter().filter(|&&(px, py)| top[px as usize].is_none_or(|t| py >= t + LIMB_ROWS)).collect();
        eprintln!(
            "{end:?}: {} of {} top-face pixels miss their texel, {} of them off the limb {:?}",
            got.misses.len(), got.checked, stray.len(), &stray[..stray.len().min(8)]
        );
        assert!(got.checked > 2000, "{end:?}: the floor must fill much of the view ({})", got.checked);
        assert!(stray.len() <= STRAY, "{end:?}: {} pixels off the limb name a cell not drawn there: {stray:?}", stray.len());
        // The surface's depth is the DRAWN point's: along each pixel's ray it reaches the
        // floor as drawn, which unbent is the named cell's top (level 2), within the facet
        // error and a voxel's rounding. (A depth of the cell's own place would land the
        // point the drop times the ray's slope away: tens of voxels out here.)
        let sag = facet(bend);
        let mut off = Vec::new();
        for py in 0..SIZE.1 {
            for px in 0..SIZE.0 {
                let t = shot.surface[(py * SIZE.0 + px) as usize];
                if kind(t) != 1 || face(t) != 1 || top[px as usize].is_none_or(|l| py < l + LIMB_ROWS) {
                    continue;
                }
                let (o, d) = view.rays.at([px as f32 + 0.5, py as f32 + 0.5]);
                let along: f32 = (0..3).map(|i| d[i] * view.forward[i]).sum();
                let s = f32::from_bits(t[2]) / along;
                let w = bend.unbent([o[0] + d[0] * s, o[1] + d[1] * s, o[2] + d[2] * s]);
                if (w[1] - 2.0).abs() > 0.5 + sag {
                    off.push((px, py, w[1]));
                }
            }
        }
        assert!(off.len() <= STRAY, "{end:?}: {} pixels' depths put the floor off level 2: {:?}", off.len(), &off[..off.len().min(8)]);
        let at_limb = got.misses.len() - stray.len();
        let limb_px = top.iter().flatten().count() as u32 * LIMB_ROWS;
        assert!(at_limb as f32 <= 0.1 * limb_px as f32, "{end:?}: {at_limb} of the limb's {limb_px} pixels miss");
        if !bend.is_flat() {
            // The same surface judged as if the bend were left out of picking: it must fail
            // this test by far more than the allowance (a tenth of the floor, hundreds of times
            // STRAY).
            let flat = landed(&view, cam.zoom, &shot, Bend { k: 0.0, ..bend }, 0.75);
            eprintln!("{end:?}: judged flat, {} of {} miss", flat.misses.len(), got.checked);
            assert!(
                flat.misses.len() as f32 > 0.1 * got.checked as f32,
                "{end:?}: the curve must move much of the floor off its flat place ({} of {})", flat.misses.len(), got.checked
            );
        }
    }
    rig.no_errors();
}
