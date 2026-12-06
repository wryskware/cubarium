//! HORIZON-TESTS (independent pass, 2026-12-06): the horizon's law, culling, refusals and two
//! pictures, with expectations from the requirements, not from the implementation's output.
//!
//! - The curve's law (requirement: "a point is drawn lowered by k max(0, d - flat)^2, d its
//!   horizontal distance from the camera's focus, k = 1 / (2R)"): a bounded property over
//!   random worlds, foci, settings and points, every curve option.
//! - Culling under a bend: a brute-force oracle samples each lap's slab, bends the samples by
//!   the law and projects them; any lap with a sample drawn inside the picture and inside the
//!   draw distance must be kept.
//! - The renderer refuses nonsense ranges.
//! - GPU: an animal (and its light) past the draw distance changes no pixel under any land's
//!   end; far out across the torus's seam, under the curves, an animal is drawn and named where
//!   the law puts it and a wall hides one behind it. GPU tests skip without an adapter.
//!
//! A child of `core_tests`, so it shares that module's rig and readbacks.
#![forbid(unsafe_code)]

use super::*;
use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
use crate::wgpu_backend::mesh_core::laps_2d;
use crate::wgpu_backend::render_core::horizon::{Horizon, LandEnd};
use crate::wgpu_backend::render_core::Primary;

/// xorshift64: the property's cases are fixed by the seed; a failure names its case index.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }
}

// --- the law (CPU) -------------------------------------------------------------------------------

/// Under every curve option, for random map sizes, foci, radii, play areas and points: nothing
/// within the play area round the focus moves at all; past it a point is lowered by exactly
/// `e^2 / (2R)` (e its ground distance past the play area, R the option's own radius: the deep
/// curve's for `curve-deep`, the plain curve's for `curve` and `curve-haze`), which grows
/// strictly with distance; only height changes, by an amount independent of height; and
/// unbending a bent point gives the point back. `today` and `haze` never bend.
///
/// Catches: a drop measured from the eye or the world origin instead of the focus; a play
/// area that still moves a little; the radii swapped between options; a drop that depends on
/// height or moves x/z; an inverse that is not one.
#[test]
fn the_curve_is_flat_round_the_focus_grows_past_it_and_unbends_under_every_curve() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let ends = [LandEnd::Curve, LandEnd::CurveDeep, LandEnd::CurveHaze];
    for case in 0..3000 {
        let side = rng.range(32.0, 2048.0);
        let focus = [rng.range(-4096.0, 4096.0), rng.range(-4096.0, 4096.0)];
        let h = Horizon {
            end: ends[case % 3],
            distance_worlds: rng.range(0.5, 4.0),
            band_worlds: rng.range(0.0, 0.5),
            limb_worlds: rng.range(0.0, 0.5),
            curve_worlds: rng.range(0.1, 6.0),
            deep_curve_worlds: rng.range(0.1, 6.0),
            flat_worlds: rng.range(0.0, 1.0),
        };
        let at = format!("case {case}: side {side}, focus {focus:?}, {h:?}");
        let radius = if h.end == LandEnd::CurveDeep { h.deep_curve_worlds } else { h.curve_worlds } * side;
        let flat = h.flat_worlds * side;
        let b = h.bend(side, focus);
        assert_eq!(b.at, focus, "{at}: measured from the focus");
        assert!(!b.is_flat(), "{at}: a curve option must bend");
        let point = |d: f32, theta: f32, y: f32| [focus[0] + d * theta.cos(), y, focus[1] + d * theta.sin()];
        let ground = |p: [f32; 3]| (f64::from(p[0]) - f64::from(focus[0])).hypot(f64::from(p[2]) - f64::from(focus[1]));

        // Inside the play area: not moved at all.
        let p = point(0.99 * flat * rng.unit(), rng.range(0.0, std::f32::consts::TAU), rng.range(-50.0, 300.0));
        assert_eq!(b.bent(p), p, "{at}: {p:?} lies {} from the focus, inside the play area of {flat}", ground(p));
        assert_eq!(b.drop(flat), 0.0, "{at}: the play area's edge");

        // Past it: e^2 / (2R), from the point's own ground distance (f64).
        for _ in 0..4 {
            let e = rng.range(1.0, 4.0 * side);
            let y = rng.range(-50.0, 300.0);
            let p = point(flat + e, rng.range(0.0, std::f32::consts::TAU), y);
            let e64 = (ground(p) - f64::from(flat)).max(0.0);
            let want = e64 * e64 / (2.0 * f64::from(radius));
            let got = f64::from(b.drop_at(p));
            // f32 positions round by about 1e-3 voxels out here: the drop's slope e/R times that,
            // and a few ulps of the drop itself.
            let tol = 1e-4 * want + 2e-3 * e64 / f64::from(radius) + 1e-5;
            assert!((got - want).abs() <= tol, "{at}: {p:?}, {e64} past the play area: drop {got}, the law gives {want}");
            let q = b.bent(p);
            assert_eq!((q[0], q[2]), (p[0], p[2]), "{at}: only height changes");
            assert!(q[1] < p[1], "{at}: past the play area a point is drawn lower");
            let higher = [p[0], p[1] + rng.range(1.0, 500.0), p[2]];
            assert_eq!(b.drop_at(higher), b.drop_at(p), "{at}: the drop does not depend on height");
            let back = b.unbent(q);
            let slack = 1e-5 * (f64::from(y.abs()) + want) + 1e-4;
            assert!((0..3).all(|i| f64::from((back[i] - p[i]).abs()) <= slack), "{at}: unbent(bent({p:?})) = {back:?}");
        }

        // Strictly growing with distance past the play area.
        let e1 = rng.range(0.5, 3.0 * side);
        let e2 = e1 + rng.range(0.5, side);
        assert!(b.drop(flat + e1) > 0.0 && b.drop(flat + e1) < b.drop(flat + e2), "{at}: drop({e1} past) {} vs drop({e2} past) {}", b.drop(flat + e1), b.drop(flat + e2));

        // Today and haze, with the same knobs: flat everywhere; today keeps the configured fade.
        for end in [LandEnd::Today, LandEnd::Haze] {
            let flat_end = Horizon { end, ..h }.bend(side, focus);
            let far = point(flat + 3.0 * side, 1.0, 7.0);
            assert_eq!(flat_end.bent(far), far, "{at}: {end:?} never bends");
        }
        let configured = (rng.range(0.0, 3.0) * side, rng.range(3.0, 5.0) * side);
        assert_eq!(Horizon { end: LandEnd::Today, ..h }.haze_depths(side, configured), configured, "{at}: today keeps the configured fade");
    }
}

// --- culling (CPU) -------------------------------------------------------------------------------

const DIMS: [f32; 3] = [512.0, 128.0, 512.0];
const CULL_SIZE: (u32, u32) = (480, 270);

/// The laps `view` keeps (the core's lap table and lap test) that have, by brute force, a
/// sample of their slab drawn (bent by `view.bend`, projected) inside the picture, in front
/// within the far plane, and within the draw distance of the eye: each such lap is drawn land
/// that culling dropped. Also counts the laps found in view at all (so the check is not empty).
fn culled_but_in_view(view: &CoreView, kept: &[(i32, i32)]) -> (Vec<String>, usize) {
    const N: usize = 24;
    let mut culled = Vec::new();
    let mut seen = 0;
    for kz in -6..=6 {
        for kx in -6..=6 {
            let hit = (0..N * N * 3).find_map(|i| {
                let (ix, iz, iy) = (i % N, (i / N) % N, i / (N * N));
                let p = [
                    (kx as f32 + (ix as f32 + 0.5) / N as f32) * DIMS[0],
                    DIMS[1] * iy as f32 * 0.5,
                    (kz as f32 + (iz as f32 + 0.5) / N as f32) * DIMS[2],
                ];
                if view.haze_full > 0.0 && (p[0] - view.eye[0]).hypot(p[2] - view.eye[2]) > view.haze_full {
                    return None;
                }
                let s = view.project_drawn(p, CULL_SIZE)?;
                let inside = (0.0..CULL_SIZE.0 as f32).contains(&s[0]) && (0.0..CULL_SIZE.1 as f32).contains(&s[1]) && (0.0..=1.0).contains(&s[2]);
                inside.then_some((p, s))
            });
            if let Some((p, s)) = hit {
                seen += 1;
                if !kept.contains(&(kx, kz)) {
                    culled.push(format!("lap ({kx}, {kz}) culled, but its point {p:?} is drawn at {s:?}"));
                }
            }
        }
    }
    (culled, seen)
}

/// At the game's 45-degree view under `curve-deep` (several zooms and turns), and tilted to
/// the upward limit (10 degrees above level) under `curve-haze`, no lap with land drawn in
/// the picture within the draw distance is culled. The settings are explicit test values on a
/// 512 map (radii 0.75 and 2 widths, play area 0.25, draw distance 1.5).
///
/// Discriminates: the same views culled as if flat (the lap table and lap test of a view
/// without the bend) drop laps that the bend brings into the picture from above its top, in
/// at least one view: a cull that ignored the bend fails.
#[test]
fn no_lap_drawn_in_view_within_the_draw_distance_is_culled_under_a_curve() {
    let h = |end| Horizon {
        end,
        distance_worlds: 1.5,
        band_worlds: 0.5,
        limb_worlds: 0.15,
        curve_worlds: 2.0,
        deep_curve_worlds: 0.75,
        flat_worlds: 0.25,
    };
    let mut views = Vec::new();
    for zoom in [28.0, 200.0, 600.0] {
        for yaw in [0.0, 33.0, 135.0, 250.0] {
            views.push((h(LandEnd::CurveDeep), CoreCamera::perspective([256.0, 60.0, 256.0], yaw, 45.0, 35.0, zoom)));
        }
    }
    for zoom in [28.0, 200.0] {
        for yaw in [0.0, 70.0, 200.0] {
            views.push((h(LandEnd::CurveHaze), CoreCamera::perspective([256.0, 100.0, 256.0], yaw, -10.0, 35.0, zoom)));
        }
    }
    let mut failures = Vec::new();
    let mut flat_failures = 0;
    for (h, cam) in views {
        let mut view = cam.view(CULL_SIZE);
        view.haze_full = h.haze_depths(DIMS[0], (640.0, 1152.0)).1;
        view.bend = h.bend(DIMS[0], view.bend.at);
        let what = format!("{:?} pitch {} yaw {} zoom {}", h.end, cam.pitch_deg, cam.yaw_deg, cam.zoom);
        let kept: Vec<_> = laps_2d(&view, DIMS, true, 0.0).in_view(&view, DIMS, 0.0).collect();
        let (culled, seen) = culled_but_in_view(&view, &kept);
        assert!(seen > 0, "{what}: no lap in view at all (the view misses the land)");
        failures.extend(culled.into_iter().map(|c| format!("{what}: {c}")));
        let flat = CoreView { bend: crate::wgpu_backend::render_core::horizon::Bend { k: 0.0, ..view.bend }, ..view };
        let flat_kept: Vec<_> = laps_2d(&flat, DIMS, true, 0.0).in_view(&flat, DIMS, 0.0).collect();
        flat_failures += culled_but_in_view(&view, &flat_kept).0.len();
    }
    eprintln!("a cull that ignored the bend would drop {flat_failures} drawn laps over these views");
    assert!(flat_failures > 0, "the views must include land that only the bend brings into the picture");
    assert!(failures.is_empty(), "{} laps culled while drawn in view:\n{}", failures.len(), failures.join("\n"));
}

// --- refusals (CPU) ------------------------------------------------------------------------------

/// The renderer's settings check (what `VoxelRenderer::new` runs on the app's params) takes a
/// sane horizon and refuses nonsense: a draw distance that is negative, zero or not finite, a
/// haze band or limb fade longer than the draw distance it ends at, a negative radius.
///
/// Catches: a nonsense value reaching the shaders, where a negative distance draws nothing
/// at all and a band longer than the distance silently becomes a fade from the eye.
#[test]
fn the_renderer_refuses_horizon_ranges_that_make_no_sense() {
    let sane = Horizon {
        end: LandEnd::CurveHaze,
        distance_worlds: 1.5,
        band_worlds: 0.5,
        limb_worlds: 0.15,
        curve_worlds: 2.0,
        deep_curve_worlds: 0.75,
        flat_worlds: 0.25,
    };
    let with = |horizon: Horizon| VoxelParams { horizon, wrap_z: true, ..params() };
    assert!(with(sane).validate().is_ok(), "a sane horizon is refused: {:?}", with(sane).validate());
    let bad = [
        ("a negative draw distance", Horizon { distance_worlds: -1.0, ..sane }),
        ("a zero draw distance", Horizon { distance_worlds: 0.0, ..sane }),
        ("a draw distance that is not a number", Horizon { distance_worlds: f32::NAN, ..sane }),
        ("a negative curve radius", Horizon { curve_worlds: -2.0, ..sane }),
        ("a haze band longer than the draw distance", Horizon { end: LandEnd::Haze, distance_worlds: 1.0, band_worlds: 2.0, ..sane }),
        ("a limb fade longer than the draw distance", Horizon { end: LandEnd::CurveHaze, distance_worlds: 1.0, limb_worlds: 1.5, ..sane }),
    ];
    let taken: Vec<_> = bad.iter().filter(|(_, h)| with(*h).validate().is_ok()).map(|(what, h)| format!("{what}: {h:?}")).collect();
    assert!(taken.is_empty(), "the renderer took {} nonsense horizons:\n{}", taken.len(), taken.join("\n"));
}

// --- the passes on the GPU -----------------------------------------------------------------------

const TW: (u32, u32, u32) = (64, 16, 64);

/// A 64 x 16 x 64 torus; today's own torus fade far out (4 to 5 widths), so `today` cuts
/// nothing these tests look at.
fn torus_rig() -> Option<Rig> {
    rig_with_params(VoxelParams {
        width: TW.0,
        height: TW.1,
        depth: TW.2,
        raster_w: TW.0 * 4,
        raster_h: 320,
        wrap_z: true,
        torus_haze_enabled: true,
        torus_haze_start_worlds: 4.0,
        torus_haze_ramp_worlds: 1.0,
        ..params()
    })
}

/// Bedrock and soil everywhere (the floor's top at y 2), and rock at `walls` (x, y, z).
fn torus_floor(walls: &[(u32, u32, u32)]) -> Scene {
    let (w, h, d) = TW;
    let n = (w * h * d) as usize;
    let mut s = Scene { cells: vec![VoxelTexel::default(); n], sky: vec![255; n] };
    let mut put = |x: u32, y: u32, z: u32, m: u8| {
        let i = VoxelStaging::index(w, h, x, y, z);
        s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
        s.sky[i] = 0;
    };
    for z in 0..d {
        for x in 0..w {
            put(x, 0, z, 1);
            put(x, 1, z, 3);
        }
    }
    for &(x, y, z) in walls {
        put(x, y, z, 2);
    }
    s
}

/// One-voxel animals standing at `at` (each fills x and z within half a voxel of its point and
/// y from it up one voxel), frame figure `i` at `at[i]`, glowing with `emit` if given.
fn animals(at: &[[f32; 3]], emit: Option<[f32; 3]>) -> FigureFrame {
    let figures = at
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
    FigureFrame { figures, palette: vec![PaletteEntry { base: [0.8, 0.2, 0.1], emit }], ..Default::default() }
}

fn one_voxel_model(rig: &mut Rig) {
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
}

/// Pixels whose colour differs by more than 2 of 255 in any channel.
fn differing(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 2)).count()
}

/// The yaw of the four quarter turns whose view looks most nearly along +z.
fn yaw_along_z(focus: Vec3, pitch: f32, zoom: f32, size: (u32, u32)) -> f32 {
    [0.0f32, 90.0, 180.0, 270.0]
        .into_iter()
        .max_by(|a, b| {
            let f = |y: f32| CoreCamera::perspective(focus, y, pitch, 35.0, zoom).view(size).forward[2];
            f(*a).total_cmp(&f(*b))
        })
        .unwrap()
}

/// Requirement: nothing is drawn beyond the draw distance under any option, the animals and
/// their light included. A glowing animal stands 48 voxels of ground ahead of the eye on a 64
/// torus, every copy of it in the picture farther than the draw distance of half a width (32
/// voxels); under `haze`, `curve`, `curve-deep` and `curve-haze` the frame with it equals the
/// frame without it. Control, the same option with the draw distance at 3 widths: the animal
/// shows (so it is in view, drawn, and not sunk by the curve: the radii here are large).
#[test]
fn past_the_draw_distance_an_animal_and_its_light_change_no_pixel_under_any_land_end() {
    const SIZE: (u32, u32) = (192, 112);
    let Some(mut rig) = torus_rig() else { return };
    one_voxel_model(&mut rig);
    let scene = torus_floor(&[]);
    rig.r.set_figures(FigureFrame::default());
    rig.load(&scene);
    let focus = [32.0, 2.0, 32.0];
    let cam = CoreCamera::perspective(focus, yaw_along_z(focus, 12.0, 24.0, SIZE), 12.0, 35.0, 24.0);
    let view = cam.view(SIZE);
    let fl = view.forward[0].hypot(view.forward[2]);
    let (fx, fz) = (view.forward[0] / fl, view.forward[2] / fl);
    let pos = [
        (view.eye[0] + fx * 48.0).rem_euclid(TW.0 as f32),
        2.0,
        (view.eye[2] + fz * 48.0).rem_euclid(TW.2 as f32),
    ];
    // The fixture: every copy within the draw distance (and a voxel) is out of the picture.
    for kz in -2..=2 {
        for kx in -2..=2 {
            let q = [pos[0] + 64.0 * kx as f32, 2.5, pos[2] + 64.0 * kz as f32];
            if (q[0] - view.eye[0]).hypot(q[2] - view.eye[2]) <= 33.0 {
                let s = view.project(q, SIZE);
                assert!(
                    s.is_none_or(|s| !(-4.0..SIZE.0 as f32 + 4.0).contains(&s[0]) || !(-4.0..SIZE.1 as f32 + 4.0).contains(&s[1]) || s[2] < 0.0),
                    "fixture: the copy at {q:?} is within the draw distance and in the picture at {s:?}"
                );
            }
        }
    }
    let mut core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
    core.set_sky(SkyLook::default());
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    let glow = Some([6.0, 3.0, 1.0]);
    let frame = |rig: &mut Rig, core: &mut RenderCore, h: Horizon, with: bool| -> Vec<u8> {
        rig.r.set_figures(if with { animals(&[pos], glow) } else { FigureFrame::default() });
        rig.load(&scene);
        let look = CoreLook { primary: Primary::Mesh { samples: 1 }, aa: Antialias::None, life: true, water: false, haze: true, horizon: h, ..CoreLook::default() };
        core.render(&rig.gpu, &rig.r, &view, look, SIZE).expect("core frame").0
    };
    for end in [LandEnd::Haze, LandEnd::Curve, LandEnd::CurveDeep, LandEnd::CurveHaze] {
        let h = Horizon {
            end,
            distance_worlds: 0.5,
            band_worlds: 0.25,
            limb_worlds: 0.1,
            curve_worlds: 8.0,
            deep_curve_worlds: 4.0,
            flat_worlds: 0.125,
        };
        let before = frame(&mut rig, &mut core, h, false);
        let with = frame(&mut rig, &mut core, h, true);
        let without = frame(&mut rig, &mut core, h, false);
        assert_eq!(differing(&before, &without), 0, "{end:?}: fixture: the same frame drawn twice differs");
        let near = Horizon { distance_worlds: 3.0, ..h };
        let near_with = frame(&mut rig, &mut core, near, true);
        let near_without = frame(&mut rig, &mut core, near, false);
        let shown = differing(&near_with, &near_without);
        let leaked = differing(&with, &without);
        eprintln!("{end:?}: the animal changes {shown} pixels within reach, {leaked} past the draw distance");
        assert!(shown >= 4, "{end:?}: control: with the draw distance at 3 widths the animal must show ({shown} pixels)");
        assert_eq!(leaked, 0, "{end:?}: an animal 48 voxels out, past the draw distance of 32, changes {leaked} pixels");
    }
    rig.no_errors();
}

/// Requirements: what is on screen agrees with what is picked far from the focus under the
/// curves, across the torus's seam; an animal behind a hill is hidden and one in front shows.
/// A rock wall 3 voxels high stands 44 voxels past the focus, on the next copy of the map
/// (world z 30, drawn at z 94: the view looks across the seam at z 64). One animal stands 2
/// voxels in front of it, one just behind it. Under `today`, `curve` (R 256) and `curve-deep`
/// (R 192), play area 8: the one behind is never named; the one in front is named at enough
/// pixels, and every one of them lies within its cube's footprint as the law draws it
/// (`CoreView::project_drawn` of its corners on that copy, under the core's bend, plus a pixel).
/// The law drops the far animal 2.2 and 2.9 voxels there, so an animal drawn without the bend
/// would stand that much above the wall's foot, over the top of the wall's drawn face for the
/// one behind, and outside the footprint for the one in front (checked: the two footprints are
/// apart).
#[test]
fn far_out_across_the_seam_an_animal_is_named_where_the_curve_draws_it_and_a_wall_hides_one_behind_it() {
    const SIZE: (u32, u32) = (384, 224);
    let Some(mut rig) = torus_rig() else { return };
    one_voxel_model(&mut rig);
    let walls: Vec<_> = (24..41).flat_map(|x| (2..5).map(move |y| (x, y, 30))).collect();
    let scene = torus_floor(&walls);
    let (behind, front) = ([32.5, 2.0, 32.5], [32.5, 2.0, 27.5]);
    rig.r.set_figures(animals(&[behind, front], None));
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
    let focus = [32.0, 2.0, 50.0];
    let cam = CoreCamera::perspective(focus, yaw_along_z(focus, 12.0, 24.0, SIZE), 12.0, 35.0, 24.0);
    let view = cam.view(SIZE);
    assert!(view.forward[2] > 0.9, "fixture: the view looks along +z ({:?})", view.forward);
    // The front animal's cube on copy (kx, kz) of the map; (0, 1) is the one past the seam,
    // 44 voxels past the focus. The animal repeats on every copy, so a named pixel may lie on
    // any copy drawn; the far one must be among them.
    let lap = TW.2 as f32;
    let footprint = |v: &CoreView, kx: i32, kz: i32| -> Option<[f32; 4]> {
        (0..8).try_fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, i| {
            let c = [
                front[0] - 0.5 + (i & 1) as f32 + lap * kx as f32,
                front[1] + ((i >> 1) & 1) as f32,
                front[2] - 0.5 + ((i >> 2) & 1) as f32 + lap * kz as f32,
            ];
            let s = v.project_drawn(c, SIZE).filter(|s| s[2] > 0.0)?;
            Some([b[0].min(s[0]), b[1].min(s[1]), b[2].max(s[0]), b[3].max(s[1])])
        })
    };
    let within = |fp: [f32; 4], px: f32, py: f32| px >= fp[0] - 1.0 && px <= fp[2] + 1.0 && py >= fp[1] - 1.0 && py <= fp[3] + 1.0;
    for (end, curve_worlds, deep_curve_worlds) in [(LandEnd::Today, 4.0, 2.0), (LandEnd::Curve, 4.0, 2.0), (LandEnd::CurveDeep, 4.0, 3.0)] {
        let h = Horizon { end, distance_worlds: 3.0, band_worlds: 0.5, limb_worlds: 0.1, curve_worlds, deep_curve_worlds, flat_worlds: 0.125 };
        let look = CoreLook { primary: Primary::Mesh { samples: 1 }, aa: Antialias::None, life: true, water: false, horizon: h, ..CoreLook::default() };
        let (_, _) = core.render(&rig.gpu, &rig.r, &view, look, SIZE).expect("core frame");
        let surface = core.read_surface(&rig.gpu).expect("surface");
        let bend = core.bend(h, view.bend.at);
        let drawn = view.with_bend(bend);
        let fp = footprint(&drawn, 0, 1).expect("the far copy is in front of the eye");
        // (every copy short of the far plane, zoom + 1200 voxels: 20 laps out)
        let copies: Vec<[f32; 4]> = (-1..=21).flat_map(|kz| (-14..=14).map(move |kx| (kx, kz))).filter_map(|(kx, kz)| footprint(&drawn, kx, kz)).collect();
        if end != LandEnd::Today {
            let drop = bend.drop_at([front[0], 2.0, front[2] + lap]);
            assert!(drop > 2.0, "{end:?}: fixture: the law drops the front animal {drop} voxels");
            // ...and it stays short of the curved horizon: the sight line from the eye to its
            // drawn top passes over the drawn floor (top at 2, lowered by the law) all the way.
            let top = bend.bent([front[0], 3.0, front[2] + lap]);
            let e = view.eye;
            let under = (1..98).map(|i| i as f32 / 100.0).find(|t| {
                let q = [e[0] + (top[0] - e[0]) * t, e[1] + (top[1] - e[1]) * t, e[2] + (top[2] - e[2]) * t];
                q[1] < 2.0 - bend.drop_at(q) + 0.05
            });
            assert!(under.is_none(), "{end:?}: fixture: the far animal lies past the curved horizon (the sight line meets the floor at {under:?} of the way)");
            let flat_fp = footprint(&view.with_bend(crate::wgpu_backend::render_core::horizon::Bend { k: 0.0, ..bend }), 0, 1).expect("in front");
            assert!(flat_fp[3] + 1.0 < fp[1] || fp[3] + 1.0 < flat_fp[1], "{end:?}: fixture: the bent footprint {fp:?} and the unbent {flat_fp:?} must be apart");
        }
        let (mut named_behind, mut named_far, mut stray) = (0, 0, Vec::new());
        for (i, s) in surface.iter().enumerate() {
            if kind(*s) != 3 {
                continue;
            }
            let (px, py) = ((i as u32 % SIZE.0) as f32 + 0.5, (i as u32 / SIZE.0) as f32 + 0.5);
            match s[0] {
                0 => named_behind += 1,
                1 => {
                    if within(fp, px, py) {
                        named_far += 1;
                    } else if !copies.iter().any(|&c| within(c, px, py)) {
                        stray.push((px, py));
                    }
                }
                other => panic!("{end:?}: a pixel names frame figure {other}, of two"),
            }
        }
        eprintln!("{end:?}: the far copy in front named at {named_far} pixels (footprint {fp:?}), the one behind at {named_behind}, {} on no copy", stray.len());
        assert_eq!(named_behind, 0, "{end:?}: the animal behind the wall is named at {named_behind} pixels");
        assert!(named_far >= 6, "{end:?}: the far copy in front of the wall is named at only {named_far} pixels within its drawn footprint {fp:?}");
        assert!(stray.is_empty(), "{end:?}: {} pixels name the front animal where no copy of it is drawn: {:?}", stray.len(), &stray[..stray.len().min(8)]);
    }
    rig.no_errors();
}
