//! LOD-TESTS: independent checks of RC-LOD (`design/render-architecture-2026-10-20.md` §1.5):
//! the far-zoom shade cap on the mesh primary's extra pass (`mesh_core::ShadeCap`,
//! `mesh_shade.wgsl` `extra`), the exact lap law (`mesh_core::laps`) and the plant pass's
//! one-box LOD (`rcore_plant.wgsl` `plantOneBox`).
//!
//! Oracles: a CPU ray-vs-slab enumeration over each view's pixels (for the laps); a face
//! texel's span in pixels worked by hand (a texel is `1 / s` voxels, a pixel `zoom / height`
//! voxels in parallel views and `2 depth tan(fov / 2) / height` at view depth `depth` in
//! perspective); the uncapped picture (`ShadeCap::OFF`) of the same tiny scene; and the
//! convex hull a pixel's colour must stay in when its samples only borrow colours. Never
//! recorded pictures. GPU tests skip without an adapter; pictures are at most 96 x 64.
//!
//! A child of `core_tests`, sharing its rig, scenes and readbacks.
#![forbid(unsafe_code)]

use super::*;
use crate::plants::{PlantMotion, PlantRec, SETTLED, pack_cell};
use crate::wgpu_backend::mesh_core::{ShadeCap, laps};
use crate::wgpu_backend::render_core::MESH_4X;
use crate::wgpu_backend::render_core::camera::NEAR;

// --- the lap law (CPU) -------------------------------------------------------------------------

/// Today's wide strip.
const STRIP: [f32; 3] = [640.0, 128.0, 96.0];

/// Where the ray `(o, dir)` (unit) is inside the slab `0 <= y <= h`, `0 <= z <= d` for
/// `t0 <= t <= t1`.
fn clip(o: Vec3, dir: Vec3, h: f32, d: f32, (mut t0, mut t1): (f32, f32)) -> Option<(f32, f32)> {
    for (hi, oa, da) in [(h, o[1], dir[1]), (d, o[2], dir[2])] {
        if da == 0.0 {
            if oa < 0.0 || oa > hi {
                return None;
            }
        } else {
            let (a, b) = ((0.0 - oa) / da, (hi - oa) / da);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
    }
    (t0 <= t1).then_some((t0, t1))
}

/// The laps rays of a grid over `view`'s picture (its border and corners included) pass
/// through inside the slab `[w, h, d]`, each ray from the near plane (depth `NEAR`; 0 for
/// parallel rays, which start on their own plane) to `far(dir)`. x is monotone along a ray,
/// so every lap between where it enters and leaves is met; a ray grazing a lap by under a
/// thousandth of a voxel is not counted. The rows are fine (a sixth of a pixel): a shallow
/// far view meets a slab cut low by the slicer in a band a fraction of a degree tall.
fn laps_met(view: &CoreView, size: (u32, u32), [w, h, d]: [f32; 3], perspective: bool, far: impl Fn(Vec3) -> f32) -> std::collections::BTreeSet<i32> {
    const N: u32 = 48;
    let rows = size.1 * 6;
    let mut met = std::collections::BTreeSet::new();
    for j in 0..=rows {
        for i in 0..=N {
            let q = [size.0 as f32 * i as f32 / N as f32, size.1 as f32 * j as f32 / rows as f32];
            let (o, dir) = view.rays.at(q);
            let near = if perspective { NEAR / dot(dir, view.forward) } else { 0.0 };
            let Some((t0, t1)) = clip(o, dir, h, d, (near, far(dir))) else { continue };
            let (a, b) = (o[0] + dir[0] * t0, o[0] + dir[0] * t1);
            let (lo, hi) = (a.min(b), a.max(b));
            for lap in ((lo + 1e-3) / w).floor() as i32..=((hi - 1e-3) / w).floor() as i32 {
                met.insert(lap);
            }
        }
    }
    met
}

/// Views from along the ring both ways and across it, steep and shallow, both projections,
/// close, overview and the farthest zoom, focused either side of the seam and mid-lap.
fn lap_views() -> Vec<(String, CoreView, bool)> {
    const SIZE: (u32, u32) = (192, 108);
    let mut v = Vec::new();
    for yaw in [0.0f32, 45.0, 90.0, 180.0, 300.0] {
        for pitch in [5.0f32, 30.0, 90.0] {
            for zoom in [60.0f32, 600.0, ZOOM_MAX] {
                for fx in [2.0f32, 320.0, 638.0] {
                    let focus = [fx, 40.0, 48.0];
                    let at = format!("yaw {yaw} pitch {pitch} zoom {zoom} focus x {fx}");
                    v.push((format!("perspective {at}"), CoreCamera::perspective(focus, yaw, pitch, 35.0, zoom).view(SIZE), true));
                    v.push((format!("parallel {at}"), CoreCamera::orthographic(focus, yaw, pitch, zoom).view(SIZE), false));
                }
            }
        }
    }
    v
}

/// `laps` with no margin (as the mesh raster calls it) holds every lap a ray of the view
/// meets inside the slab, and nothing past one lap beyond what the view's frustum (near and
/// far planes, the rays' ends) meets: in both projections, across the seam, with the slicer's
/// top as the slab's height (the mesh passes `top`). Rejects a lap law that drops the near or
/// far laps, rounds toward zero at the seam (lap -1 lost), ignores the slicer's top in the
/// wrong direction, or returns every lap (`-LAPS..LAPS`) regardless of the view.
#[test]
fn laps_hold_every_lap_a_ray_meets_and_little_more_with_no_margin() {
    const SIZE: (u32, u32) = (192, 108);
    let mut bad = Vec::new();
    let mut seen_negative = false;
    for (what, view, perspective) in lap_views() {
        for top in [STRIP[1], 20.0, 1.0] {
            let world = [STRIP[0], top, STRIP[2]];
            let got = laps(&view, world, 0.0);
            let reach = view.rays.reach;
            let met = laps_met(&view, SIZE, world, perspective, |_| reach);
            // The frustum's far plane is at depth `reach`: a perspective ray off the axis
            // runs to `reach / cos` before it.
            let fwd = view.forward;
            let frustum = laps_met(&view, SIZE, world, perspective, |d| if perspective { reach / dot(d, fwd) } else { reach });
            let missing: Vec<_> = met.iter().filter(|l| !got.contains(l)).collect();
            let (lo, hi) = (frustum.first().copied().unwrap_or(0), frustum.last().copied().unwrap_or(-1));
            let extra: Vec<_> = got.clone().filter(|l| *l < lo - 1 || *l > hi + 1).collect();
            seen_negative |= met.first().is_some_and(|l| *l < 0);
            if !missing.is_empty() || !extra.is_empty() {
                bad.push(format!("{what} top {top}: rays meet {met:?} (frustum {frustum:?}), laps {got:?}"));
            }
        }
    }
    assert!(seen_negative, "no view met a lap left of the seam: the seam case is idle");
    assert!(bad.is_empty(), "{} of {} views wrong, e.g.\n{}", bad.len(), lap_views().len() * 3, bad[..bad.len().min(6)].join("\n"));
}

/// A view that meets no part of the slab draws no lap: a parallel view straight down beside
/// the strip (z 5000, the strip 0..96), and a perspective view straight down from so high
/// that its far plane (depth `reach`) stops 100 voxels above the strip's top. The same
/// perspective view over a strip tall enough to reach does meet laps, so the emptiness is the
/// slab's bound, not a view `laps` cannot handle.
#[test]
fn laps_are_empty_for_a_view_that_misses_the_slab() {
    const SIZE: (u32, u32) = (192, 108);
    let beside = CoreCamera::orthographic([320.0, 40.0, 5000.0], 0.0, 90.0, 60.0).view(SIZE);
    assert!(laps_met(&beside, SIZE, STRIP, false, |_| beside.rays.reach).is_empty(), "the oracle: rays beside the strip");
    assert!(laps(&beside, STRIP, 0.0).is_empty(), "beside the strip: laps {:?}", laps(&beside, STRIP, 0.0));

    // Eye at y 1428 + 60; reach 60 + 1200: the far plane at y 228, 100 over the top.
    let high = CoreCamera::perspective([320.0, STRIP[1] + 1300.0, 48.0], 0.0, 90.0, 35.0, 60.0).view(SIZE);
    let far = |d: Vec3| high.rays.reach / dot(d, high.forward);
    assert!(laps_met(&high, SIZE, STRIP, true, far).is_empty(), "the oracle: rays from high above");
    assert!(laps(&high, STRIP, 0.0).is_empty(), "from high above: laps {:?}", laps(&high, STRIP, 0.0));
    let tall = [STRIP[0], 400.0, STRIP[2]];
    assert!(!laps_met(&high, SIZE, tall, true, |_| high.rays.reach).is_empty(), "the oracle: a tall strip");
    assert!(!laps(&high, tall, 0.0).is_empty(), "the same view over a strip 400 tall draws nothing");
}

// --- the shade cap (GPU) -------------------------------------------------------------------------

/// The mesh primary at 4x, terrain alone, no haze or refine: the extra pass's own picture.
fn mesh_look() -> CoreLook {
    CoreLook {
        primary: MESH_4X,
        stamped: false,
        life: false,
        haze: false,
        water: false,
        aa: Antialias::None,
        ..CoreLook::default()
    }
}

/// A face texel's span in pixels in a parallel view `height` voxels tall on a picture `rows`
/// tall, `s` texels a voxel: a texel is `1 / s` voxels, a pixel `height / rows`.
fn texel_px_parallel(s: u32, height: f32, rows: u32) -> f32 {
    rows as f32 / (s as f32 * height)
}

/// The same in perspective at view depth `depth`: a pixel spans `2 depth tan(fov / 2) / rows`.
fn texel_px_perspective(s: u32, fov_y_deg: f32, depth: f32, rows: u32) -> f32 {
    rows as f32 / (s as f32 * 2.0 * depth * (fov_y_deg.to_radians() * 0.5).tan())
}

fn frame(rig: &Rig, core: &mut RenderCore, view: &CoreView, cap: ShadeCap) -> Shot {
    core.set_shade_cap(cap);
    rig.shot(core, view, mesh_look())
}

/// Pixels whose RGBA8 colour differs.
fn differing(a: &Shot, b: &Shot) -> Vec<usize> {
    (0..a.surface.len()).filter(|&p| a.rgba[4 * p..4 * p + 4] != b.rgba[4 * p..4 * p + 4]).collect()
}

/// A cap that always holds once `texels` are shaded (the span test passes everywhere), its
/// samples borrowing from any coloured texel (class matching off).
fn hard(texels: u32) -> ShadeCap {
    ShadeCap { texels, under_px: 1.0e9, any_face: true, plants_under_px: 0.0, classes: false }
}

/// Where every face texel spans more pixels than `under_px`, the cap changes no pixel; just
/// past the texels' span it changes some. A parallel view straight down (faces square to the
/// rays), 32 voxels tall on 64 rows, 4 texels a voxel: texels span 0.5 px by hand. A one-texel
/// hard cap at 0.45 px leaves the uncapped picture and surface byte for byte; at 0.55 px it
/// does not (the check is not idle). Rejects a span measured in voxels rather than texels, a
/// flipped comparison, or a cap that engages regardless of the span.
#[test]
fn the_cap_changes_nothing_where_texels_span_more_than_under_px() {
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    let height = 32.0;
    let span = texel_px_parallel(rig.r.params().s, height, PIC.1);
    let view = CoreCamera::orthographic([20.0, 4.0, 12.0], 0.0, 90.0, height).view(PIC);
    let off = frame(&rig, &mut core, &view, ShadeCap::OFF);
    let again = frame(&rig, &mut core, &view, ShadeCap::OFF);
    assert!(differing(&off, &again).is_empty(), "two uncapped frames differ: the comparisons below mean nothing");
    let above = frame(&rig, &mut core, &view, ShadeCap { under_px: span * 0.9, ..hard(1) });
    let d = differing(&off, &above);
    assert!(d.is_empty(), "texels span {span} px, cap under {} px: {} pixels changed, e.g. {:?}", span * 0.9, d.len(), &d[..d.len().min(6)]);
    assert!(off.surface == above.surface, "the cap changed the surface");
    let below = frame(&rig, &mut core, &view, ShadeCap { under_px: span * 1.1, ..hard(1) });
    assert!(!differing(&off, &below).is_empty(), "texels span {span} px, cap under {} px: nothing changed", span * 1.1);
    rig.no_errors();
}

/// The span is taken at each pixel's main texel's depth. A perspective view (fov 40, 64 rows,
/// 4 texels a voxel) from 24 voxels at pitch 30 over pillars, whose depths run either side of
/// where a texel spans one pixel (depth 22 by hand); a one-texel cap under 1 px. Every pixel
/// whose main texel (the surface's depth) spans 1.02 px or more is the uncapped pixel byte for
/// byte, and some under 0.98 px are not. Rejects a span taken at another depth (the far
/// samples', the focus', a scaled one) or along the ray rather than the view axis.
#[test]
fn the_cap_holds_by_the_span_at_each_pixels_main_texel_depth() {
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    let s = rig.r.params().s;
    let fov = 40.0;
    let view = CoreCamera::perspective([20.0, 4.0, 12.0], 200.0, 30.0, fov, 24.0).view(PIC);
    let off = frame(&rig, &mut core, &view, ShadeCap::OFF);
    let capped = frame(&rig, &mut core, &view, ShadeCap { under_px: 1.0, ..hard(1) });
    let (mut wide, mut narrow, mut narrow_changed) = (0, 0, 0);
    let mut wrong = Vec::new();
    for p in 0..off.surface.len() {
        let k = off.surface[p];
        if kind(k) != 1 {
            continue;
        }
        let depth = f32::from_bits(k[2]);
        let px = texel_px_perspective(s, fov, depth, PIC.1);
        let changed = off.rgba[4 * p..4 * p + 4] != capped.rgba[4 * p..4 * p + 4];
        if px >= 1.02 {
            wide += 1;
            if changed {
                wrong.push((p % PIC.0 as usize, p / PIC.0 as usize, depth, px));
            }
        } else if px < 0.98 {
            narrow += 1;
            narrow_changed += usize::from(changed);
        }
    }
    assert!(wide >= 200 && narrow >= 200, "the view is not split by the span: {wide} wide, {narrow} narrow pixels");
    assert!(narrow_changed > 0, "no pixel under 0.98 px changed: the cap is idle");
    assert!(wrong.is_empty(), "{} of {wide} pixels whose main texel spans >= 1.02 px changed (x, y, depth, px), e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
    rig.no_errors();
}

/// Mean and 99th percentile of |a - b| per RGB channel, of 255.
fn parity(a: &Shot, b: &Shot) -> (f64, u8) {
    let mut d: Vec<u8> = (0..a.surface.len()).flat_map(|p| (0..3).map(move |c| (p, c))).map(|(p, c)| a.rgba[4 * p + c].abs_diff(b.rgba[4 * p + c])).collect();
    let mean = d.iter().map(|&x| f64::from(x)).sum::<f64>() / d.len() as f64;
    d.sort_unstable();
    (mean, d[(d.len() * 99) / 100])
}

/// The default cap against the uncapped picture on far views of `scene`: the views, and
/// for each, how many pixels changed, the mean and the p99.
fn default_cap_parity(scene: &Scene, views: &[(&str, CoreView)]) -> Option<Vec<(String, usize, f64, u8)>> {
    let mut rig = rig()?;
    rig.load(scene);
    let mut core = rig.core();
    let mut out = Vec::new();
    for (what, view) in views {
        let off = frame(&rig, &mut core, view, ShadeCap::OFF);
        let capped = frame(&rig, &mut core, view, ShadeCap::default());
        let (mean, p99) = parity(&capped, &off);
        out.push((what.to_string(), differing(&off, &capped).len(), mean, p99));
    }
    rig.no_errors();
    Some(out)
}

/// Far views: texels span 0.4 px (parallel, 40 voxels on 64 rows) or 0.3-0.5 px (perspective).
fn far_views() -> Vec<(&'static str, CoreView)> {
    vec![
        ("parallel pitch 45", CoreCamera::orthographic([20.0, 4.0, 12.0], 30.0, 45.0, 40.0).view(PIC)),
        ("parallel straight down", CoreCamera::orthographic([20.0, 4.0, 12.0], 0.0, 90.0, 40.0).view(PIC)),
        ("perspective", CoreCamera::perspective([1.0, 4.0, 12.0], 200.0, 30.0, 40.0, 70.0).view(PIC)),
    ]
}

/// On far views of plain terrain (the floor and one pillar six cells tall) the shipped cap
/// stays within §1.5's bound of the uncapped picture (mean 0.5/255, p99 4/255 per channel),
/// and changes some pixel (it is live there). Rejects (narrowly: p99 5 in perspective) a cap
/// whose samples borrow the farthest coloured texel on their face rather than the nearest.
#[test]
fn the_default_cap_stays_within_the_bound_on_plain_far_terrain() {
    let mut scene = Scene::empty().floor();
    for y in 2..8 {
        scene.solid(20, y, 12, 2);
    }
    let Some(rows) = default_cap_parity(&scene, &far_views()) else { return };
    for (what, changed, mean, p99) in rows {
        eprintln!("{what}: {changed} pixels changed, mean {mean:.3}/255, p99 {p99}");
        assert!(changed > 0, "{what}: the default cap changed nothing");
        assert!(mean <= 0.5 && p99 <= 4, "{what}: capped vs uncapped mean {mean:.3}/255, p99 {p99}/255 (bound 0.5, 4)");
    }
}

/// DEFECT (LOD-TESTS, 2026-10-20): §1.5's bound ("the capped picture stays within mean
/// 0.5/255 and p99 4/255 of the uncapped one") does not hold for the shipped cap on
/// edge-dense far terrain. On `sparse()` (the floor, 25 single cells on brick corners and 24
/// pillars in a 40 x 24 ring), far views at 96 x 64 give: parallel pitch 45 (texels 0.4 px)
/// 702 of 6144 pixels changed, mean 0.75, p99 15, max 30; straight down mean 0.45, p99 6, max
/// 32; perspective mean 0.60, p99 12, max 28. Same-face-only three texels: p99 12 / 6 / 11;
/// §1.5's two texels: p99 19 / 11 / 20. On the floor and one pillar the same views pass
/// (p99 0-2; the test above). The error is the fourth sample taking its nearest coloured
/// texel's colour where it was an edge band or a shadow edge (a sample is a quarter of the
/// pixel: 30/255 is a 120/255 texel swapped); the as-built parity (p99 <= 2) was measured
/// on 1080p views of generated terrain, where few pixels have four distinct texels. Either
/// the bound is meant per typical picture (then this test should go) or the cap needs to keep
/// band/shadow texels. Minimal repro: this test. FIXED (LOD-EDGES): a capped sample borrows
/// only a texel of its own class (material, edge bands, sun reached), else it is shaded.
#[test]
fn the_default_cap_stays_within_the_bound_on_edge_dense_far_terrain() {
    let Some(rows) = default_cap_parity(&sparse(), &far_views()) else { return };
    for (what, changed, mean, p99) in &rows {
        eprintln!("{what}: {changed} pixels changed, mean {mean:.3}/255, p99 {p99}");
    }
    let over: Vec<_> = rows.iter().filter(|r| r.2 > 0.5 || r.3 > 4).collect();
    assert!(over.is_empty(), "capped vs uncapped past the bound (view, changed, mean, p99): {over:?}");
}

/// `OFF` shades every texel: it is the picture of a cap that holds everywhere but can never
/// bind (as many texels as the 4x raster has samples, so at most that many to shade), byte for
/// byte, on a far view where caps of fewer texels do change pixels. Rejects shading order or
/// counting that changes a pixel before the cap is reached (an off-by-one in the count, the
/// main texel counted twice), and an `OFF` that caps. (`OFF` against main's extra pass from
/// before RC-LOD, ae6782e6, was checked once by LOD-TESTS: these two views, the far straight-
/// down one and the views of the tests above give the same picture and surface bytes.)
#[test]
fn off_is_the_picture_of_a_cap_that_cannot_bind() {
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    for view in [
        CoreCamera::orthographic([20.0, 4.0, 12.0], 30.0, 45.0, 40.0).view(PIC),
        CoreCamera::perspective([1.0, 4.0, 12.0], 200.0, 30.0, 40.0, 70.0).view(PIC),
    ] {
        let off = frame(&rig, &mut core, &view, ShadeCap::OFF);
        for n in [4, 8] {
            let d = differing(&off, &frame(&rig, &mut core, &view, hard(n)));
            assert!(d.is_empty(), "a hard cap of {n} texels changed {} pixels, e.g. {:?}", d.len(), &d[..d.len().min(6)]);
        }
        assert!(!differing(&off, &frame(&rig, &mut core, &view, hard(2))).is_empty(), "a hard cap of 2 changed nothing: the view is idle");
    }
    rig.no_errors();
}

/// A colour texture (rgba16f, linear), a pixel at a time.
fn rgba16f(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<[f32; 4]> {
    let f16 = |b: u16| -> f32 {
        let (s, e, m) = (b >> 15, (b >> 10) & 31, f32::from(b & 1023));
        let v = match e {
            0 => m * 2f32.powi(-24),
            31 => f32::NAN,
            _ => (1.0 + m / 1024.0) * 2f32.powi(i32::from(e) - 15),
        };
        if s == 1 { -v } else { v }
    };
    read_raw(gpu, texture, 8)
        .chunks_exact(8)
        .map(|c| std::array::from_fn(|i| f16(u16::from_le_bytes([c[2 * i], c[2 * i + 1]]))))
        .collect()
}

/// The pixels whose final colour lies outside (beyond f16 rounding) the per-channel range of
/// the main-texel colours of their 3 x 3 neighbourhood: where some sample took a colour no
/// pixel there shaded as its main texel.
fn outside_neighbours(centre: &[[f32; 4]], fin: &[[f32; 4]]) -> Vec<(i32, i32, usize, f32, f32, f32)> {
    let (w, h) = (PIC.0 as i32, PIC.1 as i32);
    let mut out = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let p = (y * w + x) as usize;
            for c in 0..3 {
                let (mut lo, mut hi) = (f32::MAX, f32::MIN);
                for j in -1..=1 {
                    for i in -1..=1 {
                        let q = ((y + j).clamp(0, h - 1) * w + (x + i).clamp(0, w - 1)) as usize;
                        lo = lo.min(centre[q][c]);
                        hi = hi.max(centre[q][c]);
                    }
                }
                let tol = 1e-3 * hi.abs().max(lo.abs()) + 1e-5;
                let v = fin[p][c];
                if v < lo - tol || v > hi + tol {
                    out.push((x, y, c, v, lo, hi));
                }
            }
        }
    }
    out
}

/// With one texel and `any_face`, a capped pixel shades no texel past its main one: each
/// other sample takes a neighbour's main texel or the nearest coloured texel of the pixel,
/// so every final colour is a mean of main-texel colours of its 3 x 3 neighbourhood and lies
/// in their range. Straight-down views (parallel and perspective) of the floor and pillars:
/// tops at several heights (other face planes), and in perspective the pillars' sides; no
/// sample sees the sky. Uncapped, some pixel falls outside that range: the fixture can tell a
/// shaded texel from a borrowed one.
#[test]
fn one_texel_with_any_face_shades_nothing_past_the_main_texel() {
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    for (what, view) in [
        ("parallel", CoreCamera::orthographic([20.0, 4.0, 12.0], 0.0, 90.0, 20.0).view(PIC)),
        ("perspective", CoreCamera::perspective([20.0, 2.0, 12.0], 0.0, 90.0, 40.0, 30.0).view(PIC)),
    ] {
        frame(&rig, &mut core, &view, hard(1));
        let t = core.targets.as_ref().unwrap();
        let (centre, fin) = (rgba16f(&rig.gpu, &t.colour.texture), rgba16f(&rig.gpu, &t.final_.texture));
        assert!(fin.iter().all(|c| c[3] == 1.0), "{what}: a sample met the sky; the range check assumes none");
        let out = outside_neighbours(&centre, &fin);
        assert!(out.is_empty(), "{what}: {} channels outside their neighbours' main texels (x, y, c, colour, lo, hi), e.g. {:?}", out.len(), &out[..out.len().min(6)]);

        frame(&rig, &mut core, &view, ShadeCap::OFF);
        let t = core.targets.as_ref().unwrap();
        let (centre, fin) = (rgba16f(&rig.gpu, &t.colour.texture), rgba16f(&rig.gpu, &t.final_.texture));
        assert!(!outside_neighbours(&centre, &fin).is_empty(), "{what}: uncapped, every pixel is in range: the fixture is idle");
    }
    rig.no_errors();
}

// --- the plants' one box (GPU) -----------------------------------------------------------------

/// The core's rig with the plant pass (the renderer draws plants as models).
fn plant_rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { plants: Some(PlantMotion::default()), ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// The floor and a 4 x 4 block of dry trunk cells at y 2..4 (x 18..22, z 10..14), every cell
/// in the plant pass's list (plant 0, settled).
fn plant_block(rig: &mut Rig, part: u8) {
    let mut s = Scene::empty().floor();
    let mut cells = Vec::new();
    for y in 2..4 {
        for z in 10..14 {
            for x in 18..22 {
                s.part(x, y, z, part);
                cells.push(pack_cell([x, y, z], 0, 0.0, false, SETTLED, 0));
            }
        }
    }
    rig.key += 1;
    let p = rig.r.params();
    let ok = rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&s.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&s.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = VoxelStyle::new([0.7, 0.2, 0.1], [0.7, 0.2, 0.1], [0.7, 0.2, 0.1]);
        let list = st.plants.expect("the plant pass's list");
        list.cells = cells;
        list.plants = vec![PlantRec::default()];
    });
    assert!(ok, "no staging slot free");
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

/// The plants' one box changes nothing where plant texels span more pixels than its
/// threshold: a parallel view at pitch 45, 12 voxels on 64 rows, 4 texels a voxel (a texel
/// spans 4/3 px of the pixel's footprint by hand, `rcore_plant.wgsl`'s measure). At 0.9 of
/// that span the picture and surface are the LOD-off ones byte for byte; at 1.1 of it the
/// surface's plant texels change (the cell's samples take its first sample's texel), so the
/// check is not idle. Rejects a span in voxels, a flipped comparison, or a one box that groups
/// texels whatever the span. (With the tests' empty textures a plant face's texels shade
/// alike, so the one box shows in the surface, not the picture.)
#[test]
fn the_plants_one_box_changes_nothing_above_its_threshold() {
    let Some(mut rig) = plant_rig() else { return };
    plant_block(&mut rig, PART_TRUNK);
    let mut core = rig.core();
    let height = 12.0;
    let span = texel_px_parallel(rig.r.params().s, height, PIC.1);
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 30.0, 45.0, height).view(PIC);
    let look = CoreLook { life: true, stamped: false, haze: false, water: false, aa: Antialias::None, ..CoreLook::default() };
    let mut shot = |under: f32| {
        core.set_shade_cap(ShadeCap { plants_under_px: under, ..ShadeCap::OFF });
        rig.shot(&mut core, &view, look)
    };
    let off = shot(0.0);
    assert!(off.surface.iter().filter(|k| kind(**k) == 2).count() >= 200, "too few pixels meet a plant cell: the fixture is idle");
    let above = shot(span * 0.9);
    let d = differing(&off, &above);
    assert!(d.is_empty(), "plant texels span {span} px, one box under {} px: {} pixels changed, e.g. {:?}", span * 0.9, d.len(), &d[..d.len().min(6)]);
    assert!(off.surface == above.surface, "the one box above its threshold changed the surface");
    let below = shot(span * 1.1);
    let moved = (0..off.surface.len()).filter(|&p| kind(off.surface[p]) == 2 && off.surface[p] != below.surface[p]).count();
    assert!(moved > 0, "plant texels span {span} px, one box under {} px: no plant pixel's surface changed", span * 1.1);
    rig.no_errors();
}

/// CAP-4K: the render core's unpinned shade cap scales `under_px` and `plants_under_px` by
/// `height / 1080` (`1.0` at 1080p, `4/3` at 1440p, `2.0` at 2160p), leaving 1080p unchanged.
#[test]
fn effective_cap_scales_across_1080_1440_2160_and_leaves_1080p_unchanged() {
    let base = ShadeCap::default();
    assert_eq!(base.for_height(1080), base);
    assert!((base.for_height(1440).under_px - 4.0 / 3.0).abs() < 1e-6);
    assert_eq!(base.for_height(2160).under_px, 2.0);
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    assert_eq!(core.effective_shade_cap(1080), base);
    assert!((core.effective_shade_cap(1440).under_px - 4.0 / 3.0).abs() < 1e-6);
    assert_eq!(core.effective_shade_cap(2160).under_px, 2.0);
    // At 1080p scaling, the effective cap equals `ShadeCap::default()` and draws byte-identically.
    let view = far_views().remove(0).1;
    let at_1080 = frame(&rig, &mut core, &view, base.for_height(1080));
    let at_default = frame(&rig, &mut core, &view, base);
    assert_eq!(at_1080.rgba, at_default.rgba, "1080p picture changed");
    assert_eq!(at_1080.surface, at_default.surface, "1080p surface changed");
    rig.no_errors();
}

#[test]
fn one_light_band_uses_target_pixels_and_is_continuous_at_both_ends() {
    use crate::wgpu_backend::mesh_core::one_light_band;
    let size = (128, 64);
    let weight = |view: CoreView, z: f32| {
        let [slope, bias] = one_light_band(&view, 4, 4, 1.0, 0.8);
        let t = (slope * z + bias).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let parallel = |height| CoreCamera::orthographic([0.0; 3], 0.0, 90.0, height).view(size);
    // 16 voxels x 4 texels at 64 rows is exactly one texel per pixel.
    assert_eq!(weight(parallel(16.0), 100.0), 0.0);
    assert_eq!(weight(parallel(18.0), 3.0), 0.5);
    assert_eq!(weight(parallel(20.0), 1.0), 1.0);
    let camera = CoreCamera::perspective([0.0; 3], 10.0, 30.0, 40.0, 40.0);
    let z = 8.0 / 20.0_f32.to_radians().tan();
    for scale in [1.0, 1.125, 1.25] {
        let w = weight(camera.view(size), z * scale);
        assert!((w - weight(parallel(16.0 * scale), z)).abs() < 1e-5);
        let mut turned = camera;
        turned.yaw_deg += 0.001;
        assert!((w - weight(turned.view(size), z * scale + 0.0001)).abs() < 0.001);
    }
}

/// `[light] one_light_full_px`: the blend's footprint is 0 where a texel spans one pixel and
/// 1 where it spans `full` pixels, for each full point; 0.8 is exactly the 4x band of before
/// (one more sample's share: four footprint units a texel per pixel).
#[test]
fn one_light_full_point_sets_where_the_blend_ends() {
    use crate::wgpu_backend::mesh_core::one_light_band;
    let size = (128, 64);
    // 16 voxels x 4 texels at 64 rows: a texel spans one pixel; at 16 / f voxels it spans f.
    let parallel = |height: f32| CoreCamera::orthographic([0.0; 3], 0.0, 90.0, height).view(size);
    for full in [0.8f32, 0.9, 0.95] {
        let fp = |height: f32| {
            let [slope, bias] = one_light_band(&parallel(height), 4, 4, 1.0, full);
            slope * 7.0 + bias
        };
        assert!(fp(16.0).abs() < 1e-4, "{full}: one pixel gave {}", fp(16.0));
        assert!((fp(16.0 / full) - 1.0).abs() < 1e-3, "{full}: the full point gave {}", fp(16.0 / full));
        assert!(fp(15.0) < 0.0 && fp(16.0 / full + 1.0) > 1.0);
    }
    let [_, bias] = one_light_band(&parallel(20.0), 4, 4, 1.0, 0.8);
    assert_eq!(bias, 4.0 * (4.0 * 20.0 / 64.0) - 4.0);
    assert_eq!(one_light_band(&parallel(20.0), 4, 4, 1.0, 0.0), [0.0; 2], "full 0: no one light");
}

#[test]
fn one_light_preserves_close_pixels_and_lists_no_subpixel_terrain() {
    let Some(mut rig) = rig_with_params(crate::voxel::VoxelParams { shade_cap_texels: 1, ..params() }) else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    for (height, far) in [(5.0, false), (40.0, true)] {
        let view = CoreCamera::orthographic([20.0, 4.0, 12.0], 20.0, 65.0, height).view(PIC);
        core.set_shade_cap(ShadeCap::default().for_height(PIC.1));
        let original = rig.shot(&mut core, &view, mesh_look());
        let baseline = core.work_counts(&rig.gpu).unwrap();
        core.use_configured_shade_cap();
        let new = rig.shot(&mut core, &view, mesh_look());
        let counts = core.work_counts(&rig.gpu).unwrap();
        assert_eq!(original.surface, new.surface, "picking changed");
        if far {
            let heads = core.meshes().unwrap().list_dispatches(&rig.gpu).unwrap();
            eprintln!("far: {} listed, {} planned jobs before; {} resolved in shade, indirect heads {heads:?}",
                      baseline.listed, baseline.jobs, counts.one_light_pixels);
            assert!(baseline.listed > 0);
            assert_eq!(heads, [[0, 0, 1, 0]; 2], "pixel and job dispatch arguments");
            assert!(counts.shade_suns <= PIC.0 * PIC.1, "more than one primary ray per pixel");
            assert_eq!(counts.one_light_pixels, baseline.listed);
            assert_eq!((counts.listed, counts.representative_reads, counts.jobs, counts.extra_suns), (0, 0, 0, 0));
        } else {
            assert_eq!(counts.one_light_pixels, 0);
            assert_eq!(counts.listed, baseline.listed);
            assert!(differing(&original, &new).is_empty());
        }
    }
    rig.no_errors();
}

/// ONE-LIGHT-3: `shade` marks the pixels `shadeOne` lights in the reuse keys, and a blend
/// pixel's shared light lies beside its list entry; neither may outlive its frame. So each
/// rule draws the same picture and surface whichever rule drew the frame before, in the
/// middle of the 0.8-1 px blend (an orthographic view: every texel spans 1 / 1.125 pixel,
/// weight one half) and well under 0.8 px. The blend lists its multi-texel pixels with a
/// shared light; under 0.8 px nothing is listed.
#[test]
fn one_light_frames_carry_nothing_into_the_next() {
    let Some(mut rig) = rig_with_params(crate::voxel::VoxelParams { shade_cap_texels: 1, ..params() }) else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let s = rig.r.params().s as f32;
    for (texels_a_pixel, blend) in [(1.125, true), (2.5, false)] {
        let view = CoreCamera::orthographic([20.0, 4.0, 12.0], 20.0, 65.0, PIC.1 as f32 * texels_a_pixel / s).view(PIC);
        let mut shots = Vec::new();
        for exact in [true, false, true, false] {
            if exact { core.set_shade_cap(ShadeCap::default().for_height(PIC.1)); } else { core.use_configured_shade_cap(); }
            shots.push(rig.shot(&mut core, &view, mesh_look()));
            let counts = core.work_counts(&rig.gpu).unwrap();
            if exact {
                assert_eq!((counts.one_light_pixels, counts.one_light_blend), (0, 0), "the exact rule took a shared light");
            } else if blend {
                assert!(counts.one_light_blend > 0 && counts.one_light_blend <= counts.listed, "blend: {counts:?}");
                assert_eq!(counts.one_light_pixels, 0, "a multi-texel pixel at weight 1/2 took the shared light alone");
            } else {
                assert_eq!((counts.listed, counts.one_light_blend), (0, 0), "far: {counts:?}");
                assert!(counts.one_light_pixels > 0);
            }
        }
        for (a, b, what) in [(0, 2, "exact"), (1, 3, "one light")] {
            assert!(differing(&shots[a], &shots[b]).is_empty(), "{what} after the other rule changed pixels ({texels_a_pixel} texels a pixel)");
            assert_eq!(shots[a].surface, shots[b].surface, "{what}: the surface changed");
        }
        assert!(!differing(&shots[0], &shots[1]).is_empty(), "the rules drew the same picture at {texels_a_pixel} texels a pixel");
    }
    rig.no_errors();
}

/// Uniformly lit soil has no light detail to lose. A cyan dot in each violet tile must
/// retain its sample coverage at every phase, even when all four samples meet different
/// texels. A pointwise one-code tolerance also bounds the amplitude of every normalized
/// Fourier coefficient of the residual by one code (triangle inequality).
#[test]
fn one_light_preserves_subpixel_specks_without_bands() {
    let p = VoxelParams { shade_cap_texels: 1, ..params() };
    let mut atlas = VoxelTextures::empty(p.s, p.rise);
    let slot = crate::voxel::TEXTURE_SLOTS.iter().position(|s| s.0 == "soil-top").unwrap();
    let (w, h) = atlas.face_size(slot);
    for variant in 0..crate::voxel::TEX_VARIANTS {
        let mut tile = [48, 12, 86, 255].repeat((w * h) as usize);
        let dot = (variant % w + w * (variant % h)) as usize;
        tile[4 * dot..4 * dot + 4].copy_from_slice(&[24, 246, 252, 255]);
        atlas.put(slot, variant, &tile).unwrap();
    }
    let gpu = Gpu::open().expect("speck coverage test needs a device");
    let r = VoxelRenderer::new(&gpu, p, &atlas).expect("speckled soil renderer");
    let target = Headless::new(&gpu, &r).unwrap();
    let mut rig = Rig { gpu, r, target, key: 0 };
    rig.load(&Scene::empty().floor());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    for offset in [0.0, 0.037] {
        let view = CoreCamera::orthographic([20.0 + offset, 2.0, 12.0], 17.0, 90.0, 32.0).view(PIC);
        core.set_shade_cap(ShadeCap::OFF);
        let exact = rig.shot(&mut core, &view, mesh_look());
        core.use_configured_shade_cap();
        let one = rig.shot(&mut core, &view, mesh_look());
        assert!(core.work_counts(&rig.gpu).unwrap().one_light_pixels > 0);
        let mut sums = [0i32; 3];
        let mut samples = 0;
        let (mut darkest, mut brightest) = (255u8, 0u8);
        // A central patch lies entirely on the flat floor, away from the world's edge.
        for y in 24..40 {
            for x in 24..72 {
                let i = 4 * (y * PIC.0 + x) as usize;
                darkest = darkest.min(exact.rgba[i + 1]);
                brightest = brightest.max(exact.rgba[i + 1]);
                for channel in 0..3 {
                    let delta = i32::from(one.rgba[i + channel]) - i32::from(exact.rgba[i + channel]);
                    sums[channel] += delta;
                    assert!(delta.abs() <= 1, "texel coverage changed at ({x},{y}) channel {channel}: {delta}");
                }
                samples += 1;
            }
        }
        assert!(brightest - darkest > 20, "the exact image must show speck contrast");
        assert!(sums.iter().all(|s| s.abs() * 4 <= samples), "mean drift exceeds 0.25 sRGB codes: {sums:?}/{samples}");
    }
    rig.no_errors();
}
