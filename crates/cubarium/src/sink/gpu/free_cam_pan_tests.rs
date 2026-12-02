//! CAM (Wrysk, 2026-12-01: "panning should feel 1:1 with the mouse movement at all zoom
//! levels"): a pan drag keeps the point pressed on under the cursor through the rig's ease,
//! across a ring's seam and in the locked view; the keys scale at the depth they are given.
use super::*;

const SIZE: (u32, u32) = (1600, 900);
const DT: f32 = 1.0 / 60.0;

/// Where `p` lands on `cam`'s picture, pixels.
fn pixel(cam: &CoreCamera, p: [f32; 3]) -> [f32; 2] {
    let q = cam.view(SIZE).project(p, SIZE).expect("in front");
    [q[0], q[1]]
}

/// Where the ray through `q` meets the level `y`.
fn level(cam: &CoreCamera, q: [f32; 2], y: f32) -> [f32; 3] {
    let (o, d, _) = cam.ray(q, SIZE);
    let t = (y - o[1]) / d[1];
    [o[0] + d[0] * t, y, o[2] + d[2] * t]
}

fn settle(r: &mut FreeRig, wraps: Wraps) {
    for _ in 0..240 {
        r.advance(DT, wraps);
    }
}

fn near(a: [f32; 2], b: [f32; 2]) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) < 0.5
}

fn rigs() -> [FreeRig; 2] {
    let focus = [140.0, 12.0, 70.0];
    [
        FreeRig::new(CoreCamera::perspective(focus, 20.0, 35.0, FOV_Y_DEG, 4.0)),
        FreeRig::new(CoreCamera::orthographic(focus, 20.0, 35.0, 4.0)),
    ]
}

#[test]
fn a_pan_drag_holds_a_point_off_the_focus_level_under_the_cursor() {
    // Zoomed all the way in on a focus 30 above the ground pressed on: the ground follows the
    // cursor, once the drawn camera has eased there.
    for mut r in rigs() {
        let wraps = Wraps::of(4096, 4096, true);
        let q0 = [800.0, 450.0];
        let ground = level(&r.camera(), q0, -18.0);
        r.pan_grab(q0, Some(ground), SIZE, wraps);
        for q in [[820.0, 470.0], [900.0, 520.0], [1100.0, 300.0]] {
            r.pan_to(q, SIZE);
            settle(&mut r, wraps);
            let at = pixel(&r.camera(), r.pan_point().unwrap());
            assert!(near(at, q), "{:?}: the ground pressed on is at {at:?}, the cursor at {q:?}", r.camera().projection);
        }
        r.pan_let_go();
        assert_eq!(r.pan_point(), None);
    }
}

#[test]
fn a_pan_drag_on_sky_holds_the_focus_level() {
    // No surface under the press: the focus's level under it is what follows the cursor.
    for mut r in rigs() {
        let wraps = Wraps::of(4096, 4096, true);
        let q0 = [600.0, 600.0];
        let p = level(&r.target, q0, r.target.focus[1]);
        r.pan_grab(q0, None, SIZE, wraps);
        r.pan_to([700.0, 500.0], SIZE);
        settle(&mut r, wraps);
        let held = r.pan_point().unwrap();
        assert!((0..3).all(|i| (held[i] - p[i]).abs() < 1e-2), "{held:?} vs {p:?}");
        assert!(near(pixel(&r.camera(), held), [700.0, 500.0]));
    }
}

#[test]
fn a_pan_drag_carries_on_across_a_rings_seam() {
    // A ring 256 round: a drag that carries the focus past the seam is wrapped onto the first
    // lap, and the point held moves with it: the drag goes on holding it under the cursor.
    let wraps = Wraps::of(256, 128, false);
    let mut r = FreeRig::new(CoreCamera::orthographic([250.0, 10.0, 60.0], 0.0, 90.0, 54.0));
    let q0 = [800.0, 450.0];
    r.pan_grab(q0, Some(level(&r.camera(), q0, 10.0)), SIZE, wraps);
    // Straight down, a picture height is 54 voxels: 400 px left carries the focus 24 voxels on.
    r.pan_to([400.0, 450.0], SIZE);
    settle(&mut r, wraps);
    assert!(r.camera().focus[0] < 256.0, "the focus stays on the first lap: {:?}", r.camera().focus);
    assert!(near(pixel(&r.camera(), r.pan_point().unwrap()), [400.0, 450.0]));
    r.pan_to([300.0, 450.0], SIZE);
    settle(&mut r, wraps);
    assert!(near(pixel(&r.camera(), r.pan_point().unwrap()), [300.0, 450.0]));
}

#[test]
fn a_pan_drag_holds_the_point_in_the_locked_view() {
    let wraps = Wraps::of(512, 512, true);
    let mut r = FreeRig::new(CoreCamera::perspective([100.0, 20.0, 100.0], 30.0, 40.0, FOV_Y_DEG, 60.0));
    r.lock(26.0);
    settle(&mut r, wraps);
    let q0 = [500.0, 300.0];
    let hill = level(&r.camera(), q0, 32.0);
    r.pan_grab(q0, Some(hill), SIZE, wraps);
    r.pan_to([900.0, 650.0], SIZE);
    settle(&mut r, wraps);
    assert!(near(pixel(&r.camera(), hill), [900.0, 650.0]));
}

#[test]
fn the_keys_scale_at_the_depth_given() {
    // 0.1 picture heights to the right at a depth twice the focus's moves the focus twice as
    // far as at the focus; no depth is today's pan at the focus.
    let cam = CoreCamera::perspective([0.0, 0.0, 0.0], 0.0, 90.0, FOV_Y_DEG, 50.0);
    let (mut a, mut b, mut c) = (FreeRig::new(cam), FreeRig::new(cam), FreeRig::new(cam));
    a.pan_views(0.1, 0.0);
    b.pan_views_at(0.1, 0.0, None);
    c.pan_views_at(0.1, 0.0, Some(100.0));
    assert_eq!(a.target, b.target);
    assert!((c.target.focus[0] - 2.0 * a.target.focus[0]).abs() < 1e-4, "{:?} vs {:?}", c.target.focus, a.target.focus);
}
