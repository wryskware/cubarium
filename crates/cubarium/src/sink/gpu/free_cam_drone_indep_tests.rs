//! DRONE-TESTS (independent pass): the free camera flown like a first-person drone (Wrysk
//! 2026-12-09: "At your own eye. The view turns in place like a head or an FPV drone, and
//! nothing slides sideways as you turn").
//!
//! Expectations come from that requirement and hand-worked geometry in the camera's own
//! convention (yaw degrees from +z toward +x, pitch degrees below the horizon; forward
//! `[sin y cos p, -sin p, cos y cos p]`, right level `[cos y, 0, -sin y]`). Tolerances: an eye
//! that "stays put" is held to a few thousandths of a voxel asked and a few hundredths drawn
//! (f32 rotation round-off at coordinates of a few hundred); the defects they guard against
//! (a turn about the focus or a pressed point, a lift of the drawn eye) move it by voxels.
use super::*;
use cubarium_gpu::wgpu_backend::render_core::camera::{PITCH_FLOOR, PITCH_MAX};

const DT: f32 = 1.0 / 60.0;
const WIDTH: u32 = 512;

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

/// A perspective rig whose eye is at `eye`, looking `yaw`/`pitch`, focus `zoom` ahead; free.
fn rig_at(eye: [f32; 3], yaw: f32, pitch: f32, zoom: f32) -> FreeRig {
    let mut cam = CoreCamera::perspective([0.0; 3], yaw, 30.0, FOV_Y_DEG, zoom);
    cam.pitch_deg = pitch;
    let f = fwd(yaw, pitch);
    cam.focus = std::array::from_fn(|i| eye[i] + f[i] * zoom);
    let mut r = FreeRig::new(cam);
    r.ease_s = 0.1;
    r
}

/// A rig already flying as a drone, eye at `eye`.
fn drone_at(eye: [f32; 3], yaw: f32, pitch: f32) -> FreeRig {
    let mut r = rig_at(eye, yaw, pitch, DRONE_REACH);
    assert!(r.set_drone(true), "a free perspective rig takes drone mode");
    assert!(r.drone);
    r
}

#[test]
fn drone_every_turn_pivots_on_the_asked_eye() {
    let eye = [256.0, 60.0, 256.0];
    let mut r = drone_at(eye, 0.0, 20.0);
    r.drone_turn(30.0, 10.0, false);
    assert_at(r.target.eye(), eye, 2e-3, "drone_turn");
    r.orbit(-50.0, 5.0);
    assert_at(r.target.eye(), eye, 2e-3, "orbit (keys)");
    r.drag_orbit(20.0, -10.0);
    assert_at(r.target.eye(), eye, 2e-3, "drag_orbit");
    assert!((r.target.yaw_deg - 0.0).abs() < 1e-3, "turns add up: yaw {}", r.target.yaw_deg);
    assert!((r.target.pitch_deg - 25.0).abs() < 1e-3, "tilts add up: pitch {}", r.target.pitch_deg);
    // The look is still DRONE_REACH ahead of the eye along the new forward (the focus turned
    // round the eye, not the eye round the focus).
    let f = fwd(r.target.yaw_deg, r.target.pitch_deg);
    assert_at(r.target.focus, std::array::from_fn(|i| eye[i] + f[i] * DRONE_REACH), 2e-3, "focus ahead of the eye");
}

#[test]
fn drone_tilt_reaches_pitch_floor_and_no_further() {
    let eye = [256.0, 60.0, 256.0];
    let mut r = drone_at(eye, 0.0, 20.0);
    // The orbit camera's lowest tilt is left at today's PITCH_MIN, so a drone using it (rather
    // than PITCH_FLOOR) stops at +5 and fails here.
    assert!(r.lowest() > PITCH_FLOOR);
    r.drone_turn(0.0, -200.0, true);
    assert_eq!(r.target.pitch_deg, PITCH_FLOOR, "a hard look up stops at PITCH_FLOOR");
    assert_at(r.target.eye(), eye, 2e-3, "eye at the floor");
    r.drone_turn(0.0, -5.0, true);
    assert_eq!(r.target.pitch_deg, PITCH_FLOOR, "never past it");
    r.drone_turn(0.0, 300.0, true);
    assert_eq!(r.target.pitch_deg, PITCH_MAX, "a hard look down stops straight down");
    assert_at(r.target.eye(), eye, 2e-3, "eye straight down");
}

#[test]
fn drone_is_refused_locked_or_orthographic_and_lock_or_ortho_turn_it_off() {
    let eye = [256.0, 60.0, 256.0];

    let mut r = rig_at(eye, 0.0, 30.0, 100.0);
    r.lock(30.0);
    let before = r.target;
    assert!(!r.set_drone(true), "refused while locked");
    assert!(!r.drone);
    assert_eq!(r.target, before, "a refused drone leaves the camera alone");

    let mut r = rig_at(eye, 0.0, 30.0, 100.0);
    r.set_perspective(false);
    assert!(!r.set_drone(true), "refused orthographic");
    assert!(!r.drone);

    let mut r = drone_at(eye, 0.0, 30.0);
    r.lock(30.0);
    assert!(!r.drone, "locking ends drone mode");

    let mut r = drone_at(eye, 0.0, 30.0);
    r.set_perspective(false);
    assert!(!r.drone, "going orthographic ends drone mode");
}

#[test]
fn drone_entry_keeps_both_eyes_and_looks_and_brings_a_far_focus_to_reach() {
    // Asked and drawn cameras differ (mid-ease), both with focuses further than the reach.
    let mut r = FreeRig::new(CoreCamera::perspective([256.0, 20.0, 256.0], 30.0, 40.0, FOV_Y_DEG, 200.0));
    r.current = CoreCamera::perspective([250.0, 22.0, 260.0], 10.0, 35.0, FOV_Y_DEG, 120.0);
    let (t0, c0) = (r.target, r.current);
    assert!(r.set_drone(true));
    for (name, before, after) in [("asked", t0, r.target), ("drawn", c0, r.current)] {
        assert_at(after.eye(), before.eye(), 5e-3, &format!("{name} eye kept (no picture jump)"));
        assert_eq!((after.yaw_deg, after.pitch_deg), (before.yaw_deg, before.pitch_deg), "{name} look kept");
        assert!((after.zoom - DRONE_REACH).abs() < 1e-3, "{name} zoom {} brought to the reach", after.zoom);
        let f = fwd(before.yaw_deg, before.pitch_deg);
        let want: [f32; 3] = std::array::from_fn(|i| before.eye()[i] + f[i] * DRONE_REACH);
        assert_at(after.focus, want, 5e-3, &format!("{name} focus DRONE_REACH ahead of the eye"));
    }

    // A focus already nearer than the reach stays where it is.
    let mut r = rig_at([256.0, 60.0, 256.0], 0.0, 30.0, 20.0);
    let before = r.target;
    assert!(r.set_drone(true));
    assert_eq!(r.target, before, "a near focus is kept");
}

#[test]
fn drone_exit_brings_an_upward_look_down_to_the_orbit_lowest_about_the_eye() {
    let eye = [256.0, 60.0, 256.0];
    let mut r = drone_at(eye, 15.0, 20.0);
    r.pitch_min = -10.0; // explicit: the orbit camera may look 10 degrees up
    r.drone_turn(0.0, -45.0, false); // pitch -25: above what the orbit allows
    assert!(r.set_drone(false));
    assert!(!r.drone);
    assert!((r.target.pitch_deg - r.lowest()).abs() < 1e-3, "pitch {} comes to lowest {}", r.target.pitch_deg, r.lowest());
    assert!((r.target.yaw_deg - 15.0).abs() < 1e-3, "yaw kept");
    assert_at(r.target.eye(), eye, 2e-3, "the tilt down turns about the eye");

    // A look the orbit camera allows is left exactly as it is.
    let mut r = drone_at(eye, 15.0, 20.0);
    let before = r.target;
    assert!(r.set_drone(false));
    assert_eq!(r.target, before, "an allowed look is untouched");
}

#[test]
fn drone_drag_ignores_the_pressed_point() {
    let eye = [256.0, 60.0, 256.0];
    let mut r = drone_at(eye, 0.0, 20.0);
    let pressed = [300.0, 0.0, 330.0];
    r.grab(Some(pressed), WIDTH);
    assert_ne!(r.pivot(), Some(pressed), "the pressed point is not held as a pivot");
    r.drag_orbit(45.0, 10.0);
    assert_at(r.target.eye(), eye, 2e-3, "a drag turns about the eye, not the pressed point");
    assert!((r.target.yaw_deg - 45.0).abs() < 1e-3 && (r.target.pitch_deg - 30.0).abs() < 1e-3);
}

#[test]
fn drone_drawn_eye_stays_put_through_the_ease_of_a_turn() {
    let eye = [256.0, 60.0, 256.0];
    let mut r = drone_at(eye, 0.0, 20.0);
    r.orbit(60.0, -15.0);
    for frame in 0..60 {
        r.advance(DT, WIDTH);
        if frame == 0 {
            assert!(r.current.yaw_deg > 1.0 && r.current.yaw_deg < 59.0, "the drawn turn eases (yaw {})", r.current.yaw_deg);
        }
        assert_at(r.current.eye(), eye, 2e-2, &format!("drawn eye at frame {frame}"));
    }
    assert!((r.current.yaw_deg - 60.0).abs() < 0.05 && (r.current.pitch_deg - 5.0).abs() < 0.05, "the ease lands");
}

/// The app draws through the eye's clearance (`COLLIDE`). With no terrain anywhere near, the
/// clearance has nothing to lift the eye over, so a drone looking above the horizon must still
/// turn in place as drawn.
#[test]
fn drone_drawn_eye_stays_put_looking_up_under_the_apps_clearance() {
    let eye = [256.0, 100.0, 256.0];
    let mut r = drone_at(eye, 0.0, 20.0);
    r.drag_orbit(0.0, -40.0); // pitch -20: twenty degrees above the horizon
    r.let_go();
    assert_at(r.target.eye(), eye, 2e-3, "asked eye");
    // Every frame is checked; the report names the worst one and where the ease ended.
    let mut worst = (0.0_f32, 0, [0.0; 3], 0.0);
    for frame in 0..60 {
        r.advance_over(DT, WIDTH, COLLIDE, |_, _| None);
        let off = dist(r.current.eye(), eye);
        if off > worst.0 {
            worst = (off, frame, r.current.eye(), r.current.pitch_deg);
        }
    }
    assert!(worst.0 <= 5e-2, "drawn eye left {eye:?}: worst {} voxels at frame {} (eye {:?}, pitch {}); after 60 frames eye {:?}, pitch {}",
        worst.0, worst.1, worst.2, worst.3, r.current.eye(), r.current.pitch_deg);
}

#[test]
fn drone_fly_moves_the_eye_right_up_and_along_the_look() {
    // Yaw 90, pitch 30: forward [cos30, -sin30, 0] = [0.866, -0.5, 0], right [0, 0, -1].
    let eye = [256.0, 60.0, 256.0];
    let cases: [((f32, f32, f32), [f32; 3]); 3] = [
        ((2.0, 0.0, 0.0), [0.0, 0.0, -2.0]),
        ((0.0, 3.0, 0.0), [0.0, 3.0, 0.0]),
        ((0.0, 0.0, 4.0), [4.0 * 0.866_025_4, -2.0, 0.0]),
    ];
    for ((right, up, forward), d) in cases {
        let mut r = drone_at(eye, 90.0, 30.0);
        let before = r.target;
        r.drone_fly(right, up, forward, None);
        let want = std::array::from_fn(|i| eye[i] + d[i]);
        assert_at(r.target.eye(), want, 2e-3, &format!("fly ({right}, {up}, {forward})"));
        assert_eq!((r.target.yaw_deg, r.target.pitch_deg, r.target.zoom), (before.yaw_deg, before.pitch_deg, before.zoom),
            "flying keeps the look and the zoom");
    }
}

#[test]
fn drone_fly_never_ends_in_terrain() {
    // Flat land: every column solid up to level 10 (cells 0..=9).
    let ground = |_: i32, _: i32| Some(10.0_f32);
    let terrain = clear::Columns(ground);
    let rule = Clearance::new(Some(&terrain), clear::EYE_CLEARANCE, 256);
    let eye = [256.0, 30.0, 256.0];
    for (up, forward) in [(0.0, 100.0), (-50.0, 0.0)] {
        // Forward at 30 degrees down would take the eye to y = -20; straight down to y = -20.
        let mut r = drone_at(eye, 0.0, 30.0);
        r.drone_fly(0.0, up, forward, Some(&rule));
        let e = r.target.eye();
        assert!(rule.clear(e), "fly (up {up}, forward {forward}): eye {e:?} inside the terrain's clearance");
        assert!(e[1] >= 10.0 + clear::EYE_CLEARANCE - 1e-2, "eye {e:?} at least the clearance over the land");
        assert_eq!((r.target.yaw_deg, r.target.pitch_deg), (0.0, 30.0), "look kept");
    }
}

#[test]
fn drone_fly_stays_a_voxel_under_the_cloud_floor_without_pushing_down() {
    let floor = 80.0;
    let mut r = drone_at([256.0, 60.0, 256.0], 0.0, 30.0);
    r.cloud_floor = Some((floor, Bend::default()));
    r.drone_fly(0.0, 50.0, 0.0, None);
    let y = r.target.eye()[1];
    assert!(y <= floor - 1.0 + 1e-3, "eye y {y} rose past floor - 1 = {}", floor - 1.0);
    assert!(y >= floor - 1.0 - 1e-2, "eye y {y} should rise as far as floor - 1");

    // Already above the limit: not pushed down, and no higher.
    let mut r = drone_at([256.0, 85.0, 256.0], 0.0, 30.0);
    r.cloud_floor = Some((floor, Bend::default()));
    r.drone_fly(0.0, 5.0, 0.0, None);
    assert!((r.target.eye()[1] - 85.0).abs() < 1e-3, "above the limit: no rise ({})", r.target.eye()[1]);
    r.drone_fly(3.0, 0.0, 0.0, None);
    assert!((r.target.eye()[1] - 85.0).abs() < 1e-3, "above the limit: a sideways fly is not pushed down ({})", r.target.eye()[1]);
}
