//! ORBIT-PIVOT: an orbit drag turns the camera about the surface point under its press, the
//! point holding its pixel on the drawn picture all through the ease.
use super::super::FreePick;
use super::*;

const SIZE: (u32, u32) = (1600, 900);
const DT: f32 = 1.0 / 60.0;

/// Where `p` lands on `cam`'s picture, pixels, worked in f64 from the camera's pose.
fn pixel(cam: &CoreCamera, p: [f32; 3]) -> [f64; 2] {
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
            let th = (f64::from(fov_y_deg).to_radians() * 0.5).tan();
            let depth = dot(d, f) + zoom;
            (dot(d, r) / depth / th, dot(d, u) / depth / th)
        }
        Projection::Orthographic => (2.0 * dot(d, r) / zoom, 2.0 * dot(d, u) / zoom),
    };
    [(x * h / w + 1.0) * 0.5 * w, (1.0 - y) * 0.5 * h]
}

fn off(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// A perspective and an orthographic free rig, and a view depth that lands near the focus.
fn rigs() -> [(FreeRig, f32); 2] {
    let focus = [140.0, 12.0, 70.0];
    [
        (FreeRig::new(CoreCamera::perspective(focus, 20.0, 35.0, FOV_Y_DEG, 120.0)), 130.0),
        (FreeRig::new(CoreCamera::orthographic(focus, 20.0, 35.0, 90.0)), 610.0),
    ]
}

/// Off the picture's centre, low and left.
const PRESS: (u32, u32) = (310, 640);

/// The drag's turns, degrees a frame: a turn, a tilt, both, back, and a tilt into the clamp.
fn turns() -> Vec<(f32, f32)> {
    let mut v = vec![(1.5, 0.0); 20];
    v.extend([(0.0, 0.8); 15]);
    v.extend([(-2.0, -0.6); 15]);
    v.extend([(0.5, 6.0); 15]);
    v
}

#[test]
fn a_surface_point_lies_on_its_pixel_at_its_view_depth() {
    for (r, depth) in rigs() {
        let cam = r.current;
        let p = surface_point(&cam, SIZE, PRESS, depth).expect("a surface");
        let at = pixel(&cam, p);
        assert!(off(at, [PRESS.0 as f64 + 0.5, PRESS.1 as f64 + 0.5]) < 1e-2, "{:?}: {at:?}", cam.projection);
        let view = cam.view(SIZE);
        let along: f32 = (0..3).map(|i| (p[i] - view.eye[i]) * view.forward[i]).sum();
        assert!((along - depth).abs() < 1e-3, "{:?}: view depth {along} for {depth}", cam.projection);
        assert_eq!(surface_point(&cam, SIZE, PRESS, f32::INFINITY), None);
        assert_eq!(surface_point(&cam, SIZE, PRESS, -1.0), None);
    }
}

#[test]
fn a_drag_about_the_pivot_holds_it_on_its_pixel_through_the_ease_and_after_letting_go() {
    let wraps = Wraps::of(512, 512, true);
    for (mut r, depth) in rigs() {
        let p = surface_point(&r.current, SIZE, PRESS, depth).unwrap();
        let want = pixel(&r.current, p);
        r.grab(Some(p), wraps);
        assert_eq!(r.pivot(), Some(p));
        let mut worst = 0.0f64;
        for (dyaw, dpitch) in turns() {
            r.drag_orbit(dyaw, dpitch);
            r.advance(DT, wraps);
            // The drawn focus may have been moved a lap; the pivot moved with it.
            let at = wraps.nearest(r.current.focus, p);
            worst = worst.max(off(pixel(&r.current, at), want));
            worst = worst.max(off(pixel(&r.target, wraps.nearest(r.target.focus, p)), want));
        }
        assert_eq!(r.target.pitch_deg, cubarium_gpu::wgpu_backend::render_core::camera::PITCH_MAX, "the drag tilted into the clamp");
        r.let_go();
        assert_eq!(r.pivot(), None, "let go, the drag holds no pivot");
        let mut frames = 0;
        while r.current != r.target {
            r.advance(DT, wraps);
            worst = worst.max(off(pixel(&r.current, wraps.nearest(r.current.focus, p)), want));
            frames += 1;
            assert!(frames < 600, "the drawn camera lands");
        }
        assert!(worst < 1e-2, "{:?}: the pivot strayed {worst} px", r.current.projection);
        // Landed and let go: the next drag with no pivot turns about the focus.
        let mut plain = r;
        r.drag_orbit(10.0, 0.0);
        plain.target.orbit(10.0, 0.0);
        assert_eq!(r.target, plain.target);
    }
}

#[test]
fn no_pivot_turns_about_the_focus_as_before() {
    for (r, _) in rigs() {
        let (mut a, mut b) = (r, r);
        a.grab(None, 512);
        assert_eq!(a.pivot(), None);
        for (dyaw, dpitch) in turns() {
            a.drag_orbit(dyaw, dpitch);
            b.orbit(dyaw, dpitch);
            a.advance(DT, 512);
            b.advance(DT, 512);
            assert_eq!(a, b);
        }
    }
}

#[test]
fn a_pivot_a_lap_away_holds_its_pixel_on_a_ring_and_a_torus() {
    for (wraps, lap) in [(Wraps::from(512), [512.0, 0.0, 0.0]), (Wraps::of(512, 384, true), [-512.0, 0.0, 384.0])] {
        for (mut r, depth) in rigs() {
            let p = surface_point(&r.current, SIZE, PRESS, depth).unwrap();
            let want = pixel(&r.current, p);
            r.grab(Some([p[0] + lap[0], p[1], p[2] + lap[2]]), wraps);
            for (dyaw, dpitch) in turns() {
                r.drag_orbit(dyaw, dpitch);
                r.advance(DT, wraps);
            }
            let got = pixel(&r.target, wraps.nearest(r.target.focus, p));
            assert!(off(got, want) < 1e-2, "{wraps:?} {:?}: {} px", r.target.projection, off(got, want));
            assert!((r.target.focus[1] - 12.0).abs() > 1.0, "the focus moved off its height: a turn about the pivot");
        }
    }
}

#[test]
fn locked_or_following_there_is_no_pivot() {
    let (r, depth) = rigs()[0];
    let p = surface_point(&r.current, SIZE, PRESS, depth).unwrap();
    let mut locked = r;
    locked.lock(30.0);
    let before = locked.target;
    locked.grab(Some(p), 512);
    locked.drag_orbit(20.0, 10.0);
    assert_eq!((locked.pivot(), locked.target), (None, before), "locked: no pivot, no orbit");

    let mut follow = r;
    follow.grab(Some(p), 512);
    follow.look_at([150.0, 10.0, 80.0], 512);
    assert_eq!(follow.pivot(), None, "following: the orbit turns about the animal");

    let mut lock_mid_drag = r;
    lock_mid_drag.grab(Some(p), 512);
    lock_mid_drag.lock(30.0);
    assert_eq!(lock_mid_drag.pivot(), None);
}

fn pick(at: (u32, u32), depth: Option<f32>) -> FreePick {
    let cam = rigs()[0].0.current;
    FreePick {
        at,
        hit: depth.map(|depth| SurfaceHit { cell: [1, 2, 3], face: 1, kind: 1, material: 0, depth, plant_slot: None }),
        animal: None,
        stand: None,
        cam,
        size: SIZE,
        tag: 7,
    }
}

#[test]
fn a_pick_names_the_pivot_only_for_its_own_pixel() {
    let p = pick(PRESS, Some(130.0));
    let point = surface_point(&p.cam, SIZE, PRESS, 130.0);
    assert!(point.is_some());
    assert_eq!(p.pivot_for(PRESS), Some(point), "its own pixel: the surface point");
    assert_eq!(p.pivot_for((PRESS.0 + PIVOT_SLOP_PX, PRESS.1 - PIVOT_SLOP_PX)), Some(point), "within the slop");
    assert_eq!(p.pivot_for((PRESS.0 + PIVOT_SLOP_PX + 1, PRESS.1)), None, "another pixel says nothing");
    assert_eq!(p.pivot_for((PRESS.0, PRESS.1 + 40)), None);
    assert_eq!(pick(PRESS, None).pivot_for(PRESS), Some(None), "sky: no pivot, and that is an answer");
}

// Independent pass: expectations live separately from the implementation tests.
include!("free_cam_pivot_independent_tests.rs");
