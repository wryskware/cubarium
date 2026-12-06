//! HORIZON-TESTS (independent pass, 2026-12-06): the free camera across the new tilt range over
//! uneven land. Requirement: across the tilt range the eye never ends inside terrain or below
//! the ground it orbits; at 5 degrees and steeper the rig behaves exactly as before the change.
//! The land is a bowl: flat round the focus, rising 0.6 a voxel past 6 voxels from it, so the
//! ground behind the focus, where a low tilt swings the eye, is higher than the focus.

use super::*;
use cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MIN;
use cubarium_gpu::wgpu_backend::render_core::horizon::LandEnd;

const FOCUS: [f32; 3] = [256.0, 10.0, 256.0];

/// The top of column (x, z): 10 within 6 voxels of the focus, rising 0.6 a voxel beyond.
fn bowl(x: i32, z: i32) -> Option<f32> {
    let r = (x as f32 + 0.5 - FOCUS[0]).hypot(z as f32 + 0.5 - FOCUS[2]);
    Some(FOCUS[1] + 0.6 * (r - 6.0).max(0.0))
}

/// A 512 x 64 x 512 torus's params as the app makes them, its horizon settings as given.
fn torus(end: LandEnd, pitch_min: f32) -> cubarium_gpu::voxel::VoxelParams {
    let cfg = crate::voxel::VoxelConfig::default();
    let (width, height, depth) = (512, 64, 512);
    let projection = crate::voxel::project::Projection {
        s: 1, rise: 1, width, height, depth,
        raster_w: width as u16, raster_h: (height + depth) as u16, base: (height + depth) as i32, cropped: false,
    };
    let mut p = crate::sink::gpu::voxel::params_of(&cfg, projection, false);
    p.wrap_z = true;
    p.horizon.end = end;
    p.camera_pitch_min_deg = pitch_min;
    p
}

/// The drawn camera after the rig, opened at 45 degrees, is turned to `yaw` and tilted to
/// `pitch` and given ten seconds over the bowl with CAM-COLLIDE on.
fn settle(p: &cubarium_gpu::voxel::VoxelParams, yaw: f32, pitch: f32, zoom: f32) -> CoreCamera {
    let size = (1920, 1080);
    let wraps = Wraps::of(p.width, p.depth, p.wrap_z);
    let terrain = clear::Columns(bowl);
    let mut r = FreeRig::new(CoreCamera::perspective(FOCUS, 0.0, 45.0, FOV_Y_DEG, zoom));
    r.advance_framed(1.0 / 60.0, wraps, COLLIDE, bowl, Some(&terrain), size, p);
    r.orbit(yaw, pitch - 45.0);
    for _ in 0..600 {
        r.advance_framed(1.0 / 60.0, wraps, COLLIDE, bowl, Some(&terrain), size, p);
    }
    r.current
}

/// From 45 degrees down to the upward limit the app allows (10 above level), at two distances
/// and three turns: the drawn eye is never inside its own column of the bowl, and never lower
/// than the focus it orbits. At 5 degrees and steeper the drawn camera is the one the rig
/// draws with the settings from before the horizon (`today`, lowest tilt 5).
///
/// Catches: an eye swung down behind the focus into rising land (a floor measured only from
/// the focus's own height); a low-tilt rule that also moves the camera at today's tilts.
#[test]
fn over_rising_land_no_tilt_puts_the_eye_in_the_ground_and_todays_tilts_are_unchanged() {
    let now = torus(LandEnd::CurveHaze, -10.0);
    let before = torus(LandEnd::Today, PITCH_MIN);
    let mut bad = Vec::new();
    for zoom in [28.0, 80.0] {
        for yaw in [0.0, 135.0, 250.0] {
            for pitch in [45.0, 20.0, 5.0, 2.0, 0.0, -5.0, -10.0] {
                let at = format!("zoom {zoom} yaw {yaw} pitch {pitch}");
                let cam = settle(&now, yaw, pitch, zoom);
                let eye = cam.eye();
                let ground = bowl(eye[0].floor() as i32, eye[2].floor() as i32).unwrap();
                if !(eye[1] >= ground) {
                    bad.push(format!("{at}: the eye at {eye:?} is inside its column, whose top is {ground}"));
                }
                if !(eye[1] >= FOCUS[1]) {
                    bad.push(format!("{at}: the eye at {eye:?} is below the ground it orbits ({})", FOCUS[1]));
                }
                if pitch >= PITCH_MIN {
                    let old = settle(&before, yaw, pitch, zoom);
                    let (a, b) = (cam.eye(), old.eye());
                    if (0..3).any(|i| (a[i] - b[i]).abs() > 1e-3) || (cam.pitch_deg - old.pitch_deg).abs() > 1e-3 {
                        bad.push(format!("{at}: drawn eye {a:?} pitch {} differs from before the horizon: {b:?} pitch {}", cam.pitch_deg, old.pitch_deg));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} cases:\n{}", bad.len(), bad.join("\n"));
}
