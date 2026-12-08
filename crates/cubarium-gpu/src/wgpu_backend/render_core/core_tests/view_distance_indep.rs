//! VIEW-DISTANCE-TESTS (independent pass, 2026-12-07). Requirement (Wrysk): the view reaches a
//! fixed distance in metres before the haze is full, on any map and at any voxel size; the map
//! copies (laps) drawn are those that distance reaches. CPU only, explicit numbers (40 m on
//! 0.125 and 0.25 m voxels; never the defaults).
//!
//! The oracle is point sampling, independent of the lap rectangle's box arithmetic: a ground
//! point of some copy that is nearer the eye than the haze distance and that the camera sees
//! where it is drawn (lowered by the bend, then projected) must belong to a kept copy; no kept
//! copy lies wholly past the distance. Maps are not square, so a swapped x/z shows.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::mesh_core::laps_2d;
use crate::wgpu_backend::render_core::camera::transform;
use crate::wgpu_backend::render_core::horizon::{Horizon, LandEnd};

const SIZE: (u32, u32) = (1280, 720);
const METRES: f32 = 40.0;

/// The test's horizon in metres (40 m draw distance; fades, radii and the flat area its own
/// explicit values) on `voxel_m` voxels.
fn horizon(end: LandEnd, voxel_m: f64) -> Horizon {
    Horizon::from_metres(end, [METRES, 10.0, 3.0, 60.0, 30.0, 4.0], voxel_m)
}

/// `cam` as a frame under `h` draws it.
fn view_under(cam: &CoreCamera, h: Horizon) -> CoreView {
    let mut v = cam.view(SIZE);
    v.haze_full = h.haze_depths((0.0, 0.0)).1;
    v.bend = h.bend(v.bend.at);
    v
}

/// Ground distance from `eye` to the nearest point of copy `(kx, kz)` of a `w x d` map.
fn nearest(eye: [f32; 3], w: f32, d: f32, kx: i32, kz: i32) -> f32 {
    let (x0, z0) = (kx as f32 * w, kz as f32 * d);
    (eye[0].clamp(x0, x0 + w) - eye[0]).hypot(eye[2].clamp(z0, z0 + d) - eye[2])
}

/// Whether world point `p`, drawn where the view's bend puts it, falls inside the picture and
/// between the near and far planes (with a hair of margin, so float ties never decide).
fn seen(v: &CoreView, p: [f32; 3]) -> bool {
    let c = transform(&v.view_proj, v.bend.bent(p), 1.0);
    let m = 1e-4 * c[3];
    c[3] > 0.0 && c[0].abs() < c[3] - m && c[1].abs() < c[3] - m && c[2] > m && c[2] < c[3] - m
}

/// Cameras with the eye near a map edge, near a corner and mid-map, level, raised and steep,
/// several ways round, close in and further out.
fn cameras([w, h, d]: [f32; 3]) -> Vec<CoreCamera> {
    let mut out = Vec::new();
    for focus in [[1.5, 0.5 * h, 0.5 * d], [w - 1.0, 0.4 * h, 1.0], [0.5 * w, 0.5 * h, 0.5 * d]] {
        for yaw in [0.0, 70.0, 160.0, 290.0] {
            for (pitch, zoom) in [(5.0, 30.0), (26.6, 120.0), (60.0, 30.0)] {
                out.push(CoreCamera::perspective(focus, yaw, pitch, 35.0, zoom));
            }
        }
    }
    out
}

/// **Every copy holding a seen point nearer than the haze distance is drawn; no drawn copy
/// lies wholly past it**: 40 m on 0.125 m voxels (320) and 0.25 m voxels (160), on a small
/// map (96 x 160: several copies each way inside the distance) and a big one (1500 x 900: one
/// or two), flat (`haze`) and bent (`curve-haze`), with the eye near an edge and a corner.
///
/// Catches: the lap rectangle cut at the distance from the wrong eye axis or measured in map
/// widths (a far copy that is still within 40 m dropped, or one past it kept); an off-by-one at
/// the rectangle's far side (`ceil`/`floor`, the strict edge); the bend's room below the slab
/// lost when the rectangle is cut, so bent copies near the distance vanish.
#[test]
fn view_distance_indep_seen_ground_within_the_distance_is_in_a_drawn_copy() {
    let mut demanded = 0usize;
    let mut demanded_far = 0usize;
    for voxel_m in [0.125f64, 0.25] {
        let full = (f64::from(METRES) / voxel_m) as f32;
        for dims @ [w, h, d] in [[96.0f32, 48.0, 160.0], [1500.0, 64.0, 900.0]] {
            for end in [LandEnd::Haze, LandEnd::CurveHaze] {
                let hz = horizon(end, voxel_m);
                for cam in cameras(dims) {
                    let v = view_under(&cam, hz);
                    assert!((v.haze_full - full).abs() < 1e-3, "{voxel_m} m voxels: haze full at {} voxels, not {full}", v.haze_full);
                    let kept: Vec<(i32, i32)> = laps_2d(&v, dims, true, 0.0).in_view(&v, dims, 0.0).collect();
                    let tag = format!("{voxel_m} m voxels, map {w}x{d}, {end:?}, {cam:?}");
                    for &(kx, kz) in &kept {
                        let n = nearest(v.eye, w, d, kx, kz);
                        assert!(n < full + 1e-3, "{tag}: copy {kx},{kz} kept with its nearest ground {n} past {full}");
                    }
                    // Every copy the distance can touch, plus one each way.
                    let span = |e: f32, s: f32| ((e - full) / s).floor() as i32 - 1..=((e + full) / s).floor() as i32 + 1;
                    let (ex, ez) = ((v.eye[0] / w).floor() as i32, (v.eye[2] / d).floor() as i32);
                    for kz in span(v.eye[2], d) {
                        for kx in span(v.eye[0], w) {
                            let (x0, z0) = (kx as f32 * w, kz as f32 * d);
                            let mut need = false;
                            'grid: for i in 0..=8 {
                                for j in 0..=8 {
                                    let (x, z) = (x0 + w * i as f32 / 8.0, z0 + d * j as f32 / 8.0);
                                    // Keep off the copy's own edges: a shared edge belongs to both.
                                    let (x, z) = (x.clamp(x0 + 0.01, x0 + w - 0.01), z.clamp(z0 + 0.01, z0 + d - 0.01));
                                    if (x - v.eye[0]).hypot(z - v.eye[2]) >= full - 0.01 {
                                        continue;
                                    }
                                    if [0.0, 0.5 * h, h].iter().any(|&y| seen(&v, [x, y, z])) {
                                        need = true;
                                        break 'grid;
                                    }
                                }
                            }
                            if need {
                                demanded += 1;
                                if (kx - ex).abs() >= 2 || (kz - ez).abs() >= 2 {
                                    demanded_far += 1;
                                }
                                assert!(kept.contains(&(kx, kz)),
                                    "{tag}: copy {kx},{kz} has seen ground nearer than {full} voxels (nearest {}) and is not drawn; kept {kept:?}",
                                    nearest(v.eye, w, d, kx, kz));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(demanded > 500, "the oracle demanded only {demanded} copies: the cases see too little");
    assert!(demanded_far > 50, "only {demanded_far} demanded copies lie two or more laps from the eye's");
}
