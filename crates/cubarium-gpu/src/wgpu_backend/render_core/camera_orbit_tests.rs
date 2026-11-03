//! ORBIT-PIVOT: turning the camera about a point holds that point on its pixel.
use super::{CoreCamera, PITCH_MAX, PITCH_MIN, Projection, Vec3};

const SIZE: (u32, u32) = (1920, 1080);

/// The point `t` voxels along pixel `q`'s ray.
fn on_ray(cam: &CoreCamera, q: [f32; 2], t: f32) -> Vec3 {
    let (o, d) = cam.view(SIZE).rays.at(q);
    [o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t]
}

/// Where `p` lands, pixels, worked in f64 from the camera's pose (not its f32 view matrix,
/// whose rounding at these distances is itself about a thousandth of a pixel).
fn pixel(cam: &CoreCamera, p: Vec3) -> [f64; 2] {
    let (y, t) = (f64::from(cam.yaw_deg).to_radians(), f64::from(cam.pitch_deg).to_radians());
    let f = [y.sin() * t.cos(), -t.sin(), y.cos() * t.cos()];
    let r = [y.cos(), 0.0, -y.sin()];
    let u = [f[1] * r[2] - f[2] * r[1], f[2] * r[0] - f[0] * r[2], f[0] * r[1] - f[1] * r[0]];
    let d: [f64; 3] = std::array::from_fn(|i| f64::from(p[i]) - f64::from(cam.focus[i]));
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (w, h) = (f64::from(SIZE.0), f64::from(SIZE.1));
    let zoom = f64::from(cam.zoom);
    let (x, y) = match cam.projection {
        Projection::Perspective { fov_y_deg } => {
            // From the eye, `zoom` back from the focus along forward.
            let th = (f64::from(fov_y_deg).to_radians() * 0.5).tan();
            let depth = dot(d, f) + zoom;
            (dot(d, r) / depth / th, dot(d, u) / depth / th)
        }
        Projection::Orthographic => (2.0 * dot(d, r) / zoom, 2.0 * dot(d, u) / zoom),
    };
    [(x * h / w + 1.0) * 0.5 * w, (1.0 - y) * 0.5 * h]
}

fn cameras() -> [CoreCamera; 2] {
    [
        CoreCamera::perspective([140.0, 20.0, 60.0], 25.0, 40.0, 35.0, 90.0),
        CoreCamera::orthographic([140.0, 20.0, 60.0], 25.0, 40.0, 70.0),
    ]
}

/// Off the picture's centre, near a corner, and at the centre.
const PIXELS: [[f32; 2]; 3] = [[310.5, 820.5], [1700.5, 150.5], [960.0, 540.0]];

const STEPS: [(f32, f32); 5] = [(12.0, 0.0), (0.0, 9.0), (-31.0, -14.0), (170.0, 6.0), (-4.0, 22.0)];

#[test]
fn orbit_about_holds_the_pivot_on_its_pixel() {
    for start in cameras() {
        for q in PIXELS {
            let pivot = on_ray(&start, q, 600.0 + 40.0);
            let want = pixel(&start, pivot);
            let (qx, qy) = (f64::from(q[0]), f64::from(q[1]));
            assert!((want[0] - qx).abs() < 1e-2 && (want[1] - qy).abs() < 1e-2, "the pivot starts at {q:?}: {want:?}");
            let mut cam = start;
            for (dyaw, dpitch) in STEPS {
                cam.orbit_about(pivot, dyaw, dpitch);
                let got = pixel(&cam, pivot);
                let err = (got[0] - want[0]).hypot(got[1] - want[1]);
                assert!(err < 1e-3, "{:?} at {q:?} after ({dyaw}, {dpitch}): {err} px off", start.projection);
            }
            assert_ne!(cam.yaw_deg, start.yaw_deg);
            assert_eq!(cam.zoom, start.zoom, "an orbit keeps the zoom");
        }
    }
}

#[test]
fn orbit_about_at_the_tilt_clamp_turns_only_as_far_as_the_tilt_allows() {
    for start in cameras() {
        let pivot = on_ray(&start, PIXELS[0], 640.0);
        let want = pixel(&start, pivot);
        for (dpitch, limit) in [(500.0, PITCH_MAX), (-500.0, PITCH_MIN)] {
            let mut cam = start;
            cam.orbit_about(pivot, 7.0, dpitch);
            assert_eq!(cam.pitch_deg, limit);
            // Pushing on past the clamp tilts nothing more and moves nothing.
            let held = cam;
            cam.orbit_about(pivot, 0.0, dpitch);
            assert_eq!(cam.pitch_deg, limit);
            for i in 0..3 {
                assert!((cam.focus[i] - held.focus[i]).abs() < 1e-3, "past the clamp the focus stays");
            }
            let got = pixel(&cam, pivot);
            let err = (got[0] - want[0]).hypot(got[1] - want[1]);
            assert!(err < 1e-3, "{:?} at the clamp {limit}: {err} px off", start.projection);
        }
    }
}

#[test]
fn orbit_about_the_focus_is_a_plain_orbit() {
    for start in cameras() {
        let (mut a, mut b) = (start, start);
        for (dyaw, dpitch) in STEPS {
            a.orbit(dyaw, dpitch);
            b.orbit_about(start.focus, dyaw, dpitch);
        }
        assert_eq!((a.yaw_deg, a.pitch_deg, a.zoom), (b.yaw_deg, b.pitch_deg, b.zoom));
        for i in 0..3 {
            assert!((a.focus[i] - b.focus[i]).abs() < 1e-4);
        }
    }
}

// Independent pass: expectations live separately from the implementation tests.
include!("camera_pivot_independent_tests.rs");
