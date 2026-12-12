//! DRONE-THIRD: the drone seen from behind. The drone is where the first-person eye is; the
//! chase camera stands `CHASE_BACK` voxels behind it along its look and `CHASE_UP` voxels up,
//! looking the same way, and terrain between the two pulls it in toward the drone. Expectations
//! are hand-worked in the camera's convention (forward `[sin y cos p, -sin p, cos y cos p]`).
use super::*;

const DT: f32 = 1.0 / 60.0;
const LAP: u32 = 1 << 14;
const CLEAR: Collide = Collide::Clear { clearance: clear::EYE_CLEARANCE };

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

fn assert_at(got: [f32; 3], want: [f32; 3], tol: f32, what: &str) {
    assert!(dist(got, want) <= tol, "{what}: got {got:?}, want {want:?} (off by {})", dist(got, want));
}

/// A drone at `eye` looking `yaw`, level, its camera drawn where asked.
fn flying(eye: [f32; 3], yaw: f32) -> FreeRig {
    let mut cam = CoreCamera::perspective([0.0; 3], yaw, 0.0, FOV_Y_DEG, DRONE_REACH);
    cam.pitch_deg = 0.0;
    let f = [yaw.to_radians().sin(), 0.0, yaw.to_radians().cos()];
    cam.focus = std::array::from_fn(|i| eye[i] + f[i] * DRONE_REACH);
    let mut r = FreeRig::new(cam);
    r.ease_s = 0.1;
    assert!(r.set_drone(true));
    r
}

fn settle(r: &mut FreeRig, ground: impl Fn(i32, i32) -> Option<f32> + Copy) {
    for _ in 0..240 {
        r.advance_over(DT, LAP, CLEAR, ground);
    }
}

fn open(_: i32, _: i32) -> Option<f32> {
    None
}

#[test]
fn third_person_is_a_drone_view_and_each_flight_starts_in_first() {
    let mut r = flying([100.0, 60.0, 100.0], 90.0);
    assert!(!r.third, "drone mode starts in first person");
    assert_eq!(r.drone_at(), None, "no drone drawn in first person");
    assert!(r.set_third(true));
    assert!(r.drone_at().is_some());
    assert!(r.set_drone(false));
    assert!(!r.third && r.drone_at().is_none(), "leaving drone mode leaves third person");
    assert!(!r.set_third(true), "an orbit camera has no third person");
    assert!(r.set_drone(true));
    assert!(!r.third, "the next flight starts in first person again");
}

#[test]
fn the_chase_camera_sits_behind_and_over_the_drone() {
    // Facing +x, level: behind is -x.
    let eye = [100.0, 60.0, 100.0];
    let mut r = flying(eye, 90.0);
    assert!(r.set_third(true));
    settle(&mut r, open);
    let (at, yaw) = r.drone_at().unwrap();
    assert_at(at, eye, 1e-3, "the drone is where the first-person eye is");
    assert!((yaw - 90.0).abs() < 1e-3);
    let cam = r.camera();
    assert_at(cam.eye(), [100.0 - CHASE_BACK, 60.0 + CHASE_UP, 100.0], 1e-3, "the chase eye");
    assert_eq!(cam.yaw_deg, r.current.yaw_deg, "facing the drone's way");
    // The whole drone (0.46 m tall: 1.84 voxels each side of its centre) is in the picture,
    // 2° clear of its edges, and its centre is under the picture's middle (angles below the
    // view's centre; the picture spans FOV_Y_DEG / 2 each way).
    let (f, _, u) = cam.basis();
    let ce = cam.eye();
    let below = |dy: f32| {
        let d: [f32; 3] = std::array::from_fn(|i| eye[i] - ce[i] + if i == 1 { dy } else { 0.0 });
        let along: f32 = (0..3).map(|i| d[i] * f[i]).sum();
        let up: f32 = (0..3).map(|i| d[i] * u[i]).sum();
        -(up / along).atan().to_degrees()
    };
    let (top, mid, bottom) = (below(1.84), below(0.0), below(-1.84));
    let edge = FOV_Y_DEG / 2.0 - 2.0;
    assert!(top > -edge && bottom < edge && mid > 0.0, "the drone in frame, centred under the middle: top {top}°, centre {mid}°, bottom {bottom}° below the view's centre");
    assert!(r.set_third(false));
    assert_eq!(r.camera(), r.current, "first person: the eye itself");
}

#[test]
fn turning_and_flying_carry_the_drone_and_its_camera_together() {
    let eye = [100.0, 60.0, 100.0];
    let mut r = flying(eye, 0.0);
    r.set_third(true);
    settle(&mut r, open);
    // A quarter turn about the drone: it stays put, the camera swings round behind it.
    r.drone_turn(90.0, 0.0, false);
    settle(&mut r, open);
    assert_at(r.drone_at().unwrap().0, eye, 0.01, "turning leaves the drone where it is");
    assert_at(r.camera().eye(), [100.0 - CHASE_BACK, 60.0 + CHASE_UP, 100.0], 0.01, "the camera behind it after the turn");
    // Ten voxels forward (now +x): the drone goes there and the camera with it.
    r.drone_fly(0.0, 0.0, 10.0, None);
    settle(&mut r, open);
    assert_at(r.drone_at().unwrap().0, [110.0, 60.0, 100.0], 0.01, "flying moves the drone");
    assert_at(r.camera().eye(), [110.0 - CHASE_BACK, 60.0 + CHASE_UP, 100.0], 0.01, "and the camera follows");
}

#[test]
fn terrain_behind_pulls_the_camera_in_and_it_eases_back_out() {
    // The drone at x 100, facing +x, 10 up; a wall of columns 40 high at x 84..=87 behind it.
    // The eye's box (half EYE_CLEARANCE, 4) touches the wall once its middle is under x 92:
    // along the boom (-12, 3.2)/|.| that is 8 / (12 / 12.42) = 8.28 voxels out.
    let wall = |x: i32, _: i32| (84..88).contains(&x).then_some(40.0);
    let eye = [100.0, 10.0, 100.0];
    let mut r = flying(eye, 90.0);
    r.set_third(true);
    settle(&mut r, wall);
    let boom = (CHASE_BACK * CHASE_BACK + CHASE_UP * CHASE_UP).sqrt();
    let cam = r.camera().eye();
    let terrain = clear::Columns(wall);
    let rule = Clearance::new(Some(&terrain), clear::EYE_CLEARANCE, i32::MAX >> 1);
    assert!(rule.clear(cam), "the camera never ends in the terrain's clearance: {cam:?}");
    assert!((cam[0] - 92.0).abs() < 0.05, "pulled in to where its box meets the wall: x {}", cam[0]);
    assert!(((cam[1] - 10.0) / (100.0 - cam[0]) - CHASE_UP / CHASE_BACK).abs() < 1e-3, "still on the line to the drone: {cam:?}");
    let pulled = dist(cam, eye);
    assert!(pulled < boom - 3.0, "nearer than the whole boom ({pulled} of {boom})");
    // The wall gone: one frame lets it out only part of the way; a few seconds, all of it.
    r.advance_over(DT, LAP, CLEAR, open);
    let one = dist(r.camera().eye(), eye);
    assert!(one > pulled + 1e-3 && one < boom - 1.0, "eased out, not snapped: {pulled} -> {one} of {boom}");
    settle(&mut r, open);
    assert!((dist(r.camera().eye(), eye) - boom).abs() < 1e-3, "back to the whole boom");
}
