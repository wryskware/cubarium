//! DRONE-ZOOM (Wrysk, card 20261210-xjpuf: "switching from regular to drone like changes how
//! the scene is rendered. and it persists too when you switch back until you change the zoom
//! level"). Drone mode changes how the camera moves, not how the world is drawn: at the switch
//! either way the drawn camera (its eye, look and focus depth, so the haze, the glow's size,
//! the view's reach and the bend's centre) is the same, and leaving gives the orbit camera back
//! the zoom it had on entering, its focus that far out along the look from where the eye is now.
//!
//! Expectations are hand-worked in the camera's convention (yaw from +z toward +x, pitch below
//! the horizon; forward `[sin y cos p, -sin p, cos y cos p]`). Tolerances are f32 round-off at
//! coordinates of a few hundred voxels; the defect (the zoom cut to DRONE_REACH) moves the focus
//! by hundreds of voxels.
use super::*;
use cubarium_gpu::wgpu_backend::render_core::camera::REACH_PAST_FOCUS;

const DT: f32 = 1.0 / 60.0;
const WIDTH: u32 = 512;
const SIZE: (u32, u32) = (640, 360);

fn fwd(yaw: f32, pitch: f32) -> [f32; 3] {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

fn assert_at(got: [f32; 3], want: [f32; 3], tol: f32, what: &str) {
    assert!(dist(got, want) <= tol, "{what}: got {got:?}, want {want:?} (off by {})", dist(got, want));
}

/// The same drawn camera: eye, look, zoom and focus.
fn assert_same(got: CoreCamera, want: CoreCamera, what: &str) {
    assert_at(got.eye(), want.eye(), 2e-3, &format!("{what}: eye"));
    assert_at(got.focus, want.focus, 2e-3, &format!("{what}: focus"));
    assert!((got.zoom - want.zoom).abs() < 1e-3, "{what}: zoom {} vs {}", got.zoom, want.zoom);
    assert!((got.yaw_deg - want.yaw_deg).abs() < 1e-3 && (got.pitch_deg - want.pitch_deg).abs() < 1e-3,
        "{what}: look {}/{} vs {}/{}", got.yaw_deg, got.pitch_deg, want.yaw_deg, want.pitch_deg);
}

/// An orbit camera 300 voxels from its ground focus (well past DRONE_REACH), landed.
fn orbit() -> FreeRig {
    let mut r = FreeRig::new(CoreCamera::perspective([200.0, 0.0, 200.0], 30.0, 35.0, FOV_Y_DEG, 300.0));
    r.ease_s = 0.1;
    r
}

fn settle(r: &mut FreeRig) {
    for _ in 0..240 {
        r.advance(DT, WIDTH);
    }
}

#[test]
fn entering_the_drone_draws_the_same_view_at_the_same_focus_depth() {
    let mut r = orbit();
    let before = r.camera();
    let view0 = before.view(SIZE);
    assert!(r.set_drone(true));
    // The flight's own focus comes in (its limits measure from it) ...
    assert!((r.target.zoom - DRONE_REACH).abs() < 1e-3 && (r.current.zoom - DRONE_REACH).abs() < 1e-3);
    // ... but the world is drawn exactly as before.
    let drawn = r.camera();
    assert_same(drawn, before, "drawn on entering");
    let view = drawn.view(SIZE);
    assert!((view.camera_focus_depth.unwrap() - 300.0).abs() < 1e-2, "focus depth {:?}", view.camera_focus_depth);
    assert!((view.rays.reach - (300.0 + REACH_PAST_FOCUS)).abs() < 1e-2, "reach {}", view.rays.reach);
    assert!((view.bend.at[0] - 200.0).abs() < 2e-3 && (view.bend.at[1] - 200.0).abs() < 2e-3, "bend at {:?}", view.bend.at);
    assert_eq!(view.camera_focus_depth.is_some(), view0.camera_focus_depth.is_some());
    // Eased frames in place change nothing either.
    settle(&mut r);
    assert_same(r.camera(), before, "drawn after landing in the drone view");
}

#[test]
fn leaving_without_flying_gives_the_orbit_camera_back() {
    let mut r = orbit();
    let (t0, c0) = (r.target, r.current);
    assert!(r.set_drone(true));
    settle(&mut r);
    assert!(r.set_drone(false));
    assert_same(r.target, t0, "asked camera after leaving");
    assert_same(r.current, c0, "drawn camera after leaving");
    assert_same(r.camera(), c0, "drawn after leaving");
}

#[test]
fn leaving_after_a_flight_keeps_the_eye_and_look_with_the_old_zoom_out_along_it() {
    let mut r = orbit();
    assert!(r.set_drone(true));
    r.drone_turn(25.0, -5.0, false);
    r.drone_fly(10.0, 3.0, 20.0, None);
    settle(&mut r);
    let eye = r.target.eye();
    let (yaw, pitch) = (r.target.yaw_deg, r.target.pitch_deg);
    assert!((yaw - 55.0).abs() < 1e-3 && (pitch - 30.0).abs() < 1e-3, "set-up look {yaw}/{pitch}");
    // Flying, the world is drawn from the flown eye along the flown look, 300 out.
    let flying = r.camera();
    assert!((flying.zoom - 300.0).abs() < 1e-3, "drawn zoom while flying {}", flying.zoom);
    assert_at(flying.eye(), eye, 2e-3, "drawn eye while flying");
    assert!(r.set_drone(false));
    let f = fwd(55.0, 30.0);
    assert!((r.target.zoom - 300.0).abs() < 1e-3, "zoom given back: {}", r.target.zoom);
    assert_at(r.target.eye(), eye, 2e-3, "the eye stays where it was flown");
    assert_at(r.target.focus, std::array::from_fn(|i| eye[i] + f[i] * 300.0), 2e-2, "focus 300 out along the look");
    assert_same(r.camera(), flying, "the picture at the switch back");
}

#[test]
fn entering_mid_ease_keeps_each_camera_s_own_zoom() {
    let mut r = orbit();
    r.current = CoreCamera::perspective([190.0, 0.0, 205.0], 20.0, 33.0, FOV_Y_DEG, 150.0);
    let (t0, c0) = (r.target, r.current);
    assert!(r.set_drone(true));
    assert_same(r.camera(), c0, "drawn on entering mid-ease");
    assert!(r.set_drone(false));
    assert_same(r.target, t0, "asked camera given back");
    assert_same(r.current, c0, "drawn camera given back");
}

#[test]
fn the_chase_camera_draws_at_the_zoom_entered_at() {
    let mut r = orbit();
    assert!(r.set_drone(true));
    settle(&mut r);
    assert!(r.set_third(true));
    r.advance(DT, WIDTH);
    let (chase, _) = FreeRig::chase_of(&r.current, None, None);
    let drawn = r.camera();
    assert!((drawn.zoom - 300.0).abs() < 1e-3, "chase drawn zoom {}", drawn.zoom);
    assert_at(drawn.eye(), chase.eye(), 2e-3, "the chase camera's eye");
    assert!((drawn.yaw_deg - chase.yaw_deg).abs() < 1e-3 && (drawn.pitch_deg - chase.pitch_deg).abs() < 1e-3, "its look");
}

#[test]
fn locking_from_the_drone_takes_the_picture_of_the_zoom_entered_at() {
    let mut r = orbit();
    assert!(r.set_drone(true));
    r.lock(35.0);
    assert!(!r.drone);
    // Orthographic at once, the picture's height at the focus kept: the orbit camera's at 300.
    let h = 2.0 * 300.0 * (FOV_Y_DEG.to_radians() * 0.5).tan();
    assert!((r.target.zoom - h).abs() < 1e-2, "picture height {} vs {h}", r.target.zoom);
    assert_eq!(r.ease_s, EASE_S, "the orbit's ease, not the drone's");
}

#[test]
fn a_near_focus_is_drawn_and_given_back_as_it_was() {
    let mut r = FreeRig::new(CoreCamera::perspective([200.0, 0.0, 200.0], 30.0, 35.0, FOV_Y_DEG, 20.0));
    let before = r.target;
    assert!(r.set_drone(true));
    assert_eq!(r.camera(), before, "a focus nearer than the reach is drawn untouched");
    assert!(r.set_drone(false));
    assert_eq!(r.target, before);
}
