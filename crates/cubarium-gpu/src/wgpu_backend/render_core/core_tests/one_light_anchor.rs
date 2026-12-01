//! ONE-LIGHT-4: the one-light anchor (`[light] one_light_anchor`), an anchor's light on
//! screen or off, the shadow-edge exchange's independence of the 8 x 8 thread groups, and
//! the blend pixels that met one texel.
//!
//! Oracles by hand: the wall's shadow edge on the floor from the fixture's sun, each MSAA
//! sample's floor texel from the view's own rays at the standard sample positions, and the
//! old rule drawn in the same test where a picture must move with the camera.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::OneLightAnchor;
use crate::wgpu_backend::mesh_core::ShadeCap;
use crate::wgpu_backend::render_core::{Primary, SunPath, WorkCounts};

/// The floor's top plane (soil at y 1, open above).
const FLOOR_TOP: f64 = 2.0;

const MS4: [[f64; 2]; 4] = [[0.375, 0.125], [0.875, 0.375], [0.125, 0.625], [0.625, 0.875]];
const MS8: [[f64; 2]; 8] = [
    [0.5625, 0.3125], [0.4375, 0.6875], [0.8125, 0.5625], [0.3125, 0.1875],
    [0.1875, 0.8125], [0.0625, 0.4375], [0.6875, 0.9375], [0.9375, 0.0625],
];

fn positions(samples: u32) -> &'static [[f64; 2]] {
    if samples == 4 { &MS4 } else { &MS8 }
}

fn look(samples: u32) -> CoreLook {
    CoreLook {
        primary: Primary::Mesh { samples },
        stamped: false,
        life: false,
        haze: false,
        water: false,
        aa: Antialias::None,
        sun: SunPath::March,
        ..CoreLook::default()
    }
}

fn one_light_rig() -> Option<Rig> {
    rig_with_params(VoxelParams { shade_cap_texels: 1, shade_cap_under_px: 1.0, one_light_full_px: 0.8, ..params() })
}

/// The floor and a wall right round the ring at z 12, y 2..4 (its top at y 5).
fn wall() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 0..W {
        for y in 2..5 {
            s.solid(x, y, 12, 2);
        }
    }
    s
}

/// `wall` with a pillar, a low block and a step (diagonal shadow edges, creases, side faces).
fn busy() -> Scene {
    let mut s = wall();
    for y in 2..7 {
        s.solid(8, y, 5, 2);
    }
    for (x, z) in [(20, 17), (21, 17), (20, 18)] {
        for y in 2..4 {
            s.solid(x, y, z, 2);
        }
    }
    for z in 4..9 {
        s.solid(30, 2, z, 3);
        s.solid(31, 2, z, 3);
    }
    s
}

/// Where the wall's top edge (y 5, back face z 13) throws its shadow on the floor: points of
/// the floor with z under this are in shade, by hand from the fixture's sun.
fn shadow_edge_z() -> f64 {
    let sun = params().sun.map(f64::from);
    13.0 + (5.0 - FLOOR_TOP) * -sun[2] / sun[1]
}

/// The floor point picture point `q` shows (x, z), straight down.
fn floor_point(view: &CoreView, q: [f64; 2]) -> [f64; 2] {
    let (o, d) = view.rays.at([q[0] as f32, q[1] as f32]);
    let t = (FLOOR_TOP - f64::from(o[1])) / f64::from(d[1]);
    [f64::from(o[0]) + t * f64::from(d[0]), f64::from(o[2]) + t * f64::from(d[2])]
}

/// The floor texel of a point: (cell x, cell z, texel along x, texel along z), or `None`
/// within a thousandth of a texel of a texel edge (a coin toss for a sample there).
fn texel_of(p: [f64; 2]) -> Option<[i64; 4]> {
    let (tx, tz) = (p[0] * 4.0, p[1] * 4.0);
    let edge = |v: f64| !(1e-3..=1.0 - 1e-3).contains(&(v - v.floor()));
    if edge(tx) || edge(tz) {
        return None;
    }
    Some([p[0].floor() as i64, p[1].floor() as i64, tx.floor() as i64, tz.floor() as i64])
}

fn draw(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook, size: (u32, u32), rule: Option<OneLightAnchor>) -> (Vec<u8>, Vec<[f32; 4]>, WorkCounts) {
    match rule {
        Some(a) => {
            core.use_configured_shade_cap();
            core.set_one_light_anchor(Some(a));
        }
        None => core.set_shade_cap(ShadeCap::default().for_height(size.1)),
    }
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    let t = core.targets.as_ref().unwrap();
    let lin = read_raw(&rig.gpu, &t.final_.texture, 8)
        .chunks_exact(8)
        .map(|c| std::array::from_fn(|i| f16_to_f32(u16::from_le_bytes([c[2 * i], c[2 * i + 1]]))))
        .collect();
    (rgba, lin, core.work_counts(&rig.gpu).expect("work counts"))
}

fn f16_to_f32(bits: u16) -> f32 {
    let (s, e, m) = (bits >> 15, (bits >> 10) & 31, f32::from(bits & 1023));
    let v = match e {
        0 => m * 2f32.powi(-24),
        31 => f32::INFINITY,
        _ => (1.0 + m / 1024.0) * 2f32.powi(i32::from(e) - 15),
    };
    if s == 1 { -v } else { v }
}

/// Straight down at 0.8 px a texel (one light everywhere, the exchange exactly off) over the
/// wall, whose shadow edge crosses the floor faces at z 14 at `shadow_edge_z` (14.56), so
/// their two +z texel rows are in the sun and their two -z rows (the central texel's among
/// them) in shade. Every pixel whose samples all met one face at z 14 is judged lit or in
/// shade (its green past the middle of the exact picture's lit and shaded floor):
/// - "face": in shade, as the face's central texel is, wherever the pixel is on the face,
///   and also where that texel is off the picture (a view whose last column ends at
///   z 14.6, so only the face's lit rows show);
/// - "texel": as the texel under the pixel's centre is.
///   The exact rule's pixels wholly in the faces' sunlit rows or wholly in their shaded rows
///   are checked against the hand edge first (the control). Rejects an anchor light taken from anything but its world texel (on screen or
///   off) and a texel anchor that does not follow the pixel's centre.
#[test]
fn each_anchor_lights_a_half_lit_face_from_its_own_texel_on_screen_or_off() {
    let Some(mut rig) = one_light_rig() else { return };
    rig.load(&wall());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let edge = shadow_edge_z();
    assert!((14.25..14.75).contains(&edge), "the fixture's shadow edge is at z {edge}, not inside the z 14 faces' second row");
    let lit_texel = |t: [i64; 4]| (t[3] as f64 + 0.5) / 4.0 > edge;
    let mut problems = Vec::new();
    let mids = [4u32, 8].map(|samples| (samples, cut_mid(&rig, &mut core, samples)));
    // (picture size, focus, what): the whole faces, and faces cut by the picture's last
    // column at z 14.6 (32 columns of 0.3125 voxels: z 14.6 to 24.6).
    for (size, focus, cut) in [((64u32, 64u32), [20.0f32, 2.0, 16.0], false), ((32, 32), [20.0, 2.0, 19.6], true)] {
        for (samples, mid_cut) in mids {
            for shift in [[0.0f32, 0.0], [0.0, 0.25], [0.0, 0.5], [0.4, 0.65]] {
                let height = size.1 as f32 / (4.0 * 0.8);
                let base = CoreCamera::orthographic(focus, 90.0, 90.0, height).view(size);
                let moved: Vec3 = std::array::from_fn(|i| focus[i] + shift[0] * base.rays.origin_x[i] + shift[1] * base.rays.origin_y[i]);
                let view = CoreCamera::orthographic(moved, 90.0, 90.0, height).view(size);
                let look = look(samples);
                let (_, exact, _) = draw(&rig, &mut core, &view, look, size, None);
                let pixels: Vec<(usize, Vec<[i64; 4]>, Option<[i64; 4]>)> = (0..size.1)
                    .flat_map(|y| (0..size.0).map(move |x| (x, y)))
                    .filter_map(|(x, y)| {
                        let ts: Option<Vec<_>> = positions(samples).iter().map(|s| texel_of(floor_point(&view, [f64::from(x) + s[0], f64::from(y) + s[1]]))).collect();
                        let centre = texel_of(floor_point(&view, [f64::from(x) + 0.5, f64::from(y) + 0.5]));
                        ts.map(|ts| ((y * size.0 + x) as usize, ts, centre))
                    })
                    .collect();
                let tag = format!("{size:?} at {focus:?}, {samples}x, moved {shift:?}");
                if !cut {
                    // The control: exact pixels wholly in the z 14 faces' sunlit rows, and wholly
                    // in their shaded rows, show the two levels: the hand edge is the exact rule's.
                    for y in 0..size.1 {
                        for x in 0..size.0 {
                            let z = floor_point(&view, [f64::from(x) + 0.5, f64::from(y) + 0.5])[1];
                            let g = exact[(y * size.0 + x) as usize][1];
                            let want = if (edge + 0.17..14.83).contains(&z) { mid_cut.1 } else if (14.17..edge - 0.17).contains(&z) { mid_cut.2 } else { continue };
                            assert!((g - want).abs() < 0.03, "{tag}: the exact rule's pixel at z {z:.3} has green {g}, not the hand edge's level {want}");
                        }
                    }
                }
                for anchor in [OneLightAnchor::Face, OneLightAnchor::Texel] {
                    let (_, new, counts) = draw(&rig, &mut core, &view, look, size, Some(anchor));
                    assert!(counts.one_light_pixels > 0 && counts.one_light_blend == 0, "{tag}: not all one light: {counts:?}");
                    let mut seen = 0;
                    for (i, ts, centre) in &pixels {
                        let face = (ts[0][0], ts[0][1]);
                        if face.1 != 14 || ts.iter().any(|t| (t[0], t[1]) != face) {
                            continue;
                        }
                        let want_lit = match anchor {
                            // The central texel (du 2, dv 2): dv counts from the face's +z edge.
                            OneLightAnchor::Face => lit_texel([face.0, 14, 4 * face.0 + 2, 4 * 14 + 1]),
                            OneLightAnchor::Texel => match centre {
                                Some(c) if (c[0], c[1]) == face => lit_texel(*c),
                                _ => continue,
                            },
                        };
                        // In the cut view the exact levels come from the whole view's.
                        let got_lit = new[*i][1] > mid_cut.0;
                        seen += 1;
                        if got_lit != want_lit {
                            problems.push(format!("{tag}, {anchor:?}: pixel {i} on face {face:?} (centre texel {centre:?}) is {} but its anchor texel is {}", if got_lit { "lit" } else { "in shade" }, if want_lit { "lit" } else { "in shade" }));
                        }
                    }
                    if seen < 8 {
                        problems.push(format!("{tag}, {anchor:?}: only {seen} pixels on one z 14 face judged"));
                    }
                }
            }
        }
    }
    core.set_one_light_anchor(None);
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems[..problems.len().min(12)].join("\n"));
    rig.no_errors();
}

/// The exact rule's floor green in the sun (z 15.5 to 19) and in the wall's shade (z 13.2 to
/// 0.4 short of the edge), from the whole-face view: (their middle, sun, shade).
fn cut_mid(rig: &Rig, core: &mut RenderCore, samples: u32) -> (f32, f32, f32) {
    let size = (64u32, 64u32);
    let view = CoreCamera::orthographic([20.0, 2.0, 16.0], 90.0, 90.0, size.1 as f32 / 3.2).view(size);
    let (_, exact, _) = draw(rig, core, &view, look(samples), size, None);
    let edge = shadow_edge_z();
    let (mut sun, mut shade) = (Vec::new(), Vec::new());
    for y in 0..size.1 {
        for x in 0..size.0 {
            let z = floor_point(&view, [f64::from(x) + 0.5, f64::from(y) + 0.5])[1];
            if (15.5..19.0).contains(&z) { sun.push(exact[(y * size.0 + x) as usize][1]) }
            if (13.2..edge - 0.4).contains(&z) { shade.push(exact[(y * size.0 + x) as usize][1]) }
        }
    }
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let (lit, dark) = (mean(&sun), mean(&shade));
    assert!(lit - dark > 0.05, "{samples}x: the exact rule shows no wall shadow on the floor ({lit} against {dark})");
    (0.5 * (lit + dark), lit, dark)
}

/// The exchange across shadow edges (0.5 px a texel, at full strength) reads each pixel's
/// neighbours wherever its 8 x 8 thread group ends: a parallel camera moved by whole pixels
/// (1, 0), (0, 1), (3, 5) and (7, 2) draws the same picture moved, for each anchor, at 4x and
/// 8x, straight down and oblique from either side over the busy fixture, on a 99 x 61
/// picture (its last groups partial). Pixels whose 3 x 3 neighbourhood leaves either picture
/// are not judged (the pixel past the picture's edge is not drawn), nor pixels next to one
/// where the old rule itself does not move (a sample on a mesh edge, the fixture's control).
/// The exchange must engage (`one_light_mixed`). Rejects any exchange that stops at a group's
/// edge (dashes every eight pixels along every shadow edge, standing on the screen).
#[test]
fn the_exchange_moves_with_the_camera_wherever_its_neighbours_are_drawn() {
    let Some(mut rig) = one_light_rig() else { return };
    rig.load(&busy());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let size = (99u32, 61u32);
    let (w, h) = size;
    let height = h as f32 / (4.0 * 0.5);
    let focus = [20.0f32, 3.0, 12.0];
    let mut problems = Vec::new();
    let mut mixed = 0;
    for anchor in [OneLightAnchor::Face, OneLightAnchor::Texel] {
        for (what, yaw, pitch) in [("straight down", 90.0f32, 90.0f32), ("oblique", 30.0, 45.0), ("oblique, the far side", 210.0, 45.0)] {
            for samples in [4u32, 8] {
                let look = look(samples);
                let at = |k: u32, m: u32| {
                    let base = CoreCamera::orthographic(focus, yaw, pitch, height).view(size);
                    let moved: Vec3 = std::array::from_fn(|i| focus[i] + k as f32 * base.rays.origin_x[i] + m as f32 * base.rays.origin_y[i]);
                    CoreCamera::orthographic(moved, yaw, pitch, height).view(size)
                };
                let (old0, _, _) = draw(&rig, &mut core, &at(0, 0), look, size, None);
                let (new0, _, c0) = draw(&rig, &mut core, &at(0, 0), look, size, Some(anchor));
                mixed += c0.one_light_mixed;
                for (k, m) in [(1u32, 0u32), (0, 1), (3, 5), (7, 2)] {
                    let (old, _, _) = draw(&rig, &mut core, &at(k, m), look, size, None);
                    let (new, _, _) = draw(&rig, &mut core, &at(k, m), look, size, Some(anchor));
                    let off = |a: &[u8], b: &[u8], x: u32, y: u32| diff(b, (y * w + x) as usize, a, ((y + m) * w + x + k) as usize) > 1;
                    let flips: Vec<(u32, u32)> = (0..h - m).flat_map(|y| (0..w - k).map(move |x| (x, y))).filter(|&(x, y)| off(&old0, &old, x, y)).collect();
                    assert!(flips.len() * 200 <= ((w - k) * (h - m)) as usize, "{what} moved ({k},{m}): the old rule does not move at {} pixels", flips.len());
                    let bad: Vec<(u32, u32)> = (1..h - m - 1)
                        .flat_map(|y| (1..w - k - 1).map(move |x| (x, y)))
                        .filter(|&(x, y)| off(&new0, &new, x, y) && !flips.iter().any(|f| f.0.abs_diff(x) <= 1 && f.1.abs_diff(y) <= 1))
                        .collect();
                    if !bad.is_empty() {
                        problems.push(format!("{anchor:?}, {what}, {samples}x, moved ({k},{m}): {} pixels do not move, e.g. {:?}", bad.len(), &bad[..bad.len().min(6)]));
                    }
                }
            }
        }
    }
    core.set_one_light_anchor(None);
    assert!(mixed > 0, "the exchange changed no pixel: the fixture does not judge it");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    rig.no_errors();
}

/// The blend (0.9 px a texel over flat floor, straight down at 4x): a pixel whose samples all
/// met one texel is shaded exactly in the first pass, never listed, never counted a blend
/// pixel; one whose samples met two or more is a blend pixel. By hand from the samples'
/// texels (pixels with a sample within a thousandth of a texel edge are left uncounted
/// either way). Rejects the band set without `known > 1` (the one-texel pixel mixed with the
/// shared light and listed for nothing).
#[test]
fn a_blend_pixel_that_met_one_texel_is_shaded_first_and_never_listed() {
    let Some(mut rig) = one_light_rig() else { return };
    rig.load(&Scene::empty().floor());
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let size = (64u32, 64u32);
    for anchor in [OneLightAnchor::Face, OneLightAnchor::Texel] {
        let view = CoreCamera::orthographic([20.0, 2.0, 12.3], 90.0, 90.0, size.1 as f32 / 3.6).view(size);
        let (_, _, counts) = draw(&rig, &mut core, &view, look(4), size, Some(anchor));
        let (mut one, mut many, mut unsure) = (0u32, 0u32, 0u32);
        for y in 0..size.1 {
            for x in 0..size.0 {
                let ts: Option<Vec<_>> = MS4.iter().map(|s| texel_of(floor_point(&view, [f64::from(x) + s[0], f64::from(y) + s[1]]))).collect();
                match ts {
                    Some(ts) if ts.iter().all(|t| t == &ts[0]) => one += 1,
                    Some(_) => many += 1,
                    None => unsure += 1,
                }
            }
        }
        assert!(one > 20, "{anchor:?}: only {one} one-texel pixels: the fixture does not judge it");
        let blend = counts.one_light_blend;
        assert!((many..=many + unsure).contains(&blend), "{anchor:?}: {blend} blend pixels, but {many} pixels met two or more texels ({one} one, {unsure} unsure): {counts:?}");
        assert!(counts.listed <= many + unsure, "{anchor:?}: {} pixels listed, more than the {many} (+{unsure}) that met two texels", counts.listed);
    }
    core.set_one_light_anchor(None);
    rig.no_errors();
}
