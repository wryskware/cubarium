//! VIEW-DISTANCE (Wrysk, 2026-12-07): the view reaches a fixed distance in metres before the
//! haze is full, on any map, and nothing is iterated for map copies past it. Mechanism checks
//! on the CPU, with explicit numbers (a 96 m distance on 0.125 m voxels: 768 voxels); no
//! default is pinned.
#![forbid(unsafe_code)]

use super::*;
use crate::particles::{Class, Emitter, EmitterId, Kind, Packet, Schedule};
use crate::wgpu_backend::mesh_core::{haze_reach, laps_2d};
use crate::wgpu_backend::render_core::horizon::{Horizon, LandEnd};
use crate::wgpu_backend::render_core::life::raster_sun::{Frame, SHIFTS};
use crate::wgpu_backend::render_core::particles::{ParticleBook, ParticleLook, evaluate_in, kind_index};
use crate::wgpu_backend::render_core::SunPath;

const VOXEL_M: f64 = 0.125;
const METRES: f32 = 96.0;
const SIZE: (u32, u32) = (1920, 1080);

fn horizon() -> Horizon {
    Horizon::from_metres(LandEnd::CurveHaze, [METRES, 32.0, 9.6, 128.0, 48.0, 16.0], VOXEL_M)
}

/// `cam`'s view under [`horizon`], as a frame draws it.
fn view(cam: CoreCamera) -> CoreView {
    let h = horizon();
    let mut v = cam.view(SIZE);
    v.haze_full = h.haze_depths((0.0, 0.0)).1;
    v.bend = h.bend(v.bend.at);
    v
}

/// Level, raised and steep looks from points across a map of `side`, every way round.
fn cameras(side: f32) -> Vec<CoreCamera> {
    let mut out = Vec::new();
    for (fx, fz) in [(0.5, 0.5), (0.02, 0.97), (0.3, 0.8)] {
        for yaw in [0.0, 37.0, 135.0, 250.0] {
            for (pitch, zoom) in [(-10.0, 600.0), (5.0, 139.0), (26.6, 388.0), (60.0, 28.0)] {
                out.push(CoreCamera::perspective([fx * side, 60.0, fz * side], yaw, pitch, 35.0, zoom));
            }
        }
    }
    out
}

/// The nearest ground distance from the eye to copy `(kx, kz)` of a map `dims`.
fn nearest(v: &CoreView, [w, _, d]: [f32; 3], kx: i32, kz: i32) -> f32 {
    let (x0, z0) = (kx as f32 * w, kz as f32 * d);
    let px = v.eye[0].clamp(x0, x0 + w);
    let pz = v.eye[2].clamp(z0, z0 + d);
    (px - v.eye[0]).hypot(pz - v.eye[2])
}

/// The haze is full at the same distance in metres on a 256, 512 and 1024 map: the copies kept
/// are exactly those in the frustum with ground nearer than 96 m (768 voxels) on each, and the
/// lap rectangle never holds a copy wholly past it.
#[test]
fn the_haze_is_full_at_the_same_metres_on_every_map() {
    let full = METRES / VOXEL_M as f32;
    for side in [256.0f32, 512.0, 1024.0] {
        let dims = [side, 256.0, side];
        for cam in cameras(side) {
            let v = view(cam);
            assert!((v.haze_full - full).abs() < 1e-3, "side {side}: full at {} voxels", v.haze_full);
            // The rectangle's rows and columns: each within the distance of the eye on its axis
            // (its corners may still lie past it in the plane: `in_view` drops those).
            let rect = laps_2d(&v, dims, true, 0.0);
            let gap = |eye: f32, k: i32| (k as f32 * side - eye).max(eye - (k + 1) as f32 * side).max(0.0);
            for kx in rect.x.clone() {
                assert!(gap(v.eye[0], kx) < full + 1e-3, "side {side} {cam:?}: column {kx} wholly past {METRES} m");
            }
            for kz in rect.z.clone() {
                assert!(gap(v.eye[2], kz) < full + 1e-3, "side {side} {cam:?}: row {kz} wholly past {METRES} m");
            }
            let kept: Vec<_> = rect.in_view(&v, dims, 0.0).collect();
            // Every copy the frustum alone keeps (no haze: its far plane) with ground nearer than
            // the distance is kept; none past it is. (Both flat: the bend's room below the
            // slab grows with the reach, so a bent frustum-only set holds more copies.)
            let flat = CoreView { bend: crate::wgpu_backend::render_core::horizon::Bend::default(), ..v };
            let flat_kept: Vec<_> = laps_2d(&flat, dims, true, 0.0).in_view(&flat, dims, 0.0).collect();
            let bare = CoreView { haze_full: 0.0, ..flat };
            for (kx, kz) in laps_2d(&bare, dims, true, 0.0).in_view(&bare, dims, 0.0) {
                let near = nearest(&v, dims, kx, kz);
                if near < full - 1e-3 {
                    assert!(flat_kept.contains(&(kx, kz)), "side {side} {cam:?}: lap {kx},{kz} within {METRES} m dropped");
                }
            }
            for &(kx, kz) in &kept {
                assert!(nearest(&v, dims, kx, kz) < full + 1e-3, "side {side} {cam:?}: lap {kx},{kz} past {METRES} m kept");
            }
        }
    }
}

/// The laps a view iterates are what the distance needs: never more copies a side than a
/// circle of the distance can touch (`ceil(2 R / side) + 1`; 4 on a 512 map at 96 m, 3 with
/// the eye mid-map), whatever the frustum's own far plane reaches.
#[test]
fn the_lap_rectangle_is_what_the_distance_needs() {
    let full = METRES / VOXEL_M as f32;
    for side in [256.0f32, 512.0, 1024.0] {
        let most = (2.0 * full / side).ceil() as usize + 1;
        let dims = [side, 256.0, side];
        for cam in cameras(side) {
            let rect = laps_2d(&view(cam), dims, true, 0.0);
            assert!(rect.x.len() <= most && rect.z.len() <= most, "side {side} {cam:?}: {rect:?} past {most} a side");
        }
    }
    // An eye mid-map on a 512 map: the 3 x 3 tile round it.
    let cam = CoreCamera::perspective([256.0, 60.0, 256.0], 0.0, 0.0, 35.0, 0.5);
    let mut v = view(cam);
    v.eye = [256.0, v.eye[1], 256.0];
    let rect = laps_2d(&v, [512.0, 256.0, 512.0], true, 0.0);
    assert!(rect.x.start >= -1 && rect.x.end <= 2 && rect.z.start >= -1 && rect.z.end <= 2, "{rect:?}");
}

fn sun(elevation_deg: f32, azimuth_deg: f32) -> [f32; 3] {
    let (e, a) = (elevation_deg.to_radians(), azimuth_deg.to_radians());
    [e.cos() * a.cos(), e.sin(), e.cos() * a.sin()]
}

const RASTER: SunPath = SunPath::Raster { terrain_ray: false, draw_only: false, coarse: true, small: false };

/// The sun map draws the map at most at the 3 x 3 shifts round it, at any sun; and every
/// caster height it keeps lands, for every texel of the window, on a shift it draws (so the
/// shadows have no edge at a fixed place on the map): a caster at height `y` read at window
/// offset `s` lies at `x0 + s + y a`, whose copy is `floor(.. / W)`.
#[test]
fn the_sun_map_draws_at_most_the_3x3_tile_and_every_kept_height_everywhere() {
    let (w, h, d) = (512u32, 256u32, 512u32);
    for elevation in [90.0f32, 60.0, 30.0, 14.0, 10.0, 7.0, 5.0] {
        for azimuth in [0.0f32, 20.0, 45.0, 90.0, 160.0, 225.0, 300.0] {
            let f = Frame::new(RASTER, (w, h, d), true, sun(elevation, azimuth)).expect("a raster frame");
            let Some(win) = f.window else { continue };
            let at = format!("sun {elevation} deg at {azimuth} deg");
            assert!(f.laps.iter().all(|&(x, z)| x.abs() <= SHIFTS && z.abs() <= SHIFTS), "{at}: {:?}", f.laps);
            for y in (0..=h).step_by(4).map(|y| y as f32) {
                if !f.in_band(y, y) {
                    continue;
                }
                for s in (0..64).map(|i| i as f32 * w as f32 / 64.0) {
                    let kx = ((win.x0 + s + y * win.a) / w as f32).floor() as i32;
                    let kz = ((win.z0 + s + y * win.b) / d as f32).floor() as i32;
                    assert!(f.laps.iter().any(|&(x, _)| x == kx) && f.laps.iter().any(|&(_, z)| z == kz),
                        "{at}: height {y} at offset {s} needs shift {kx},{kz}, drawn {:?}", f.laps);
                }
            }
        }
    }
    // A high sun keeps every height (no band): the cap only bites low.
    let noon = Frame::new(RASTER, (w, h, d), true, sun(60.0, 30.0)).unwrap();
    assert!(noon.band.is_none() && noon.in_band(0.0, 0.0) && noon.in_band(h as f32, h as f32));
    let low = Frame::new(RASTER, (w, h, d), true, sun(5.0, 0.0)).unwrap();
    assert!(low.band.is_some() && !low.in_band(0.0, 0.0), "a 5 degree sun along x cannot hold every height in 3 shifts");
}

/// The particle loop visits only kept laps: per alive particle, the copies of its emitter's
/// bound in the frustum and inside the haze, never the rest of the lap rectangle.
#[test]
fn the_particle_loop_visits_only_kept_laps() {
    let dims = [512.0f32, 256.0, 512.0];
    let mut kinds = [false; 6];
    kinds[kind_index(Kind::Probe)] = true;
    let mut book = ParticleBook::default();
    book.set_look(ParticleLook { on: true, max: 1 << 20, soft_share: 1.0, fade_s: 1.0, kinds, ..ParticleLook::default() });
    let anchor = [300.0, 62.0, 200.0];
    let emitter = Emitter {
        id: EmitterId(1),
        kind: Kind::Probe,
        class: Class::Event,
        seed: 7,
        schedule: Schedule::Once { life_s: 100.0 },
        start_s: 0.0,
        stop_s: None,
        weight: 1.0,
        anchor,
        to: [0.5, 0.5, 0.5],
        path: None,
        count: 32,
        size_vox: 0.4,
        bound_vox: 1.5,
        tone: 0,
    };
    // Admitted at once, its budget eased in by the second packet (as the particle tests do).
    book.take(&Packet { generation: 1, sim_s: 0.0, emitters: &[emitter], paths: &[] });
    book.take(&Packet { generation: 1, sim_s: 50.0, emitters: &[emitter], paths: &[] });
    let mut out = Vec::new();
    let mut checked = 0;
    for cam in cameras(512.0) {
        let v = view(cam);
        let c = evaluate_in(&book, &v, dims, true, &mut out);
        if c.alive == 0 {
            continue;
        }
        // The copies of the anchor's bound the haze reaches, by brute force (the kept laps are
        // among them: also in the frustum and a pixel across).
        let r = 1.5;
        let mut reached = 0;
        for kz in -6..=6 {
            for kx in -6..=6 {
                let a = [anchor[0] + kx as f32 * 512.0, anchor[1], anchor[2] + kz as f32 * 512.0];
                if haze_reach(&v, a.map(|q| q - r), a.map(|q| q + r)) {
                    reached += 1;
                }
            }
        }
        assert!(c.lap_visits <= c.alive * reached, "{cam:?}: {} visits for {} alive over {reached} copies in reach", c.lap_visits, c.alive);
        assert_eq!(c.lap_visits % c.alive, 0, "{cam:?}: every particle visits the same kept laps");
        checked += 1;
    }
    assert!(checked > 0, "no view saw the emitter alive");
}
