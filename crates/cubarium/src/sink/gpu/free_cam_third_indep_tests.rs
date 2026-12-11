//! DRONE-THIRD, independent pass: the chase camera for a drone looking up or down, behind a
//! thin wall, and when terrain appears between it and the drone. Expectations come from the
//! requirement (behind the drone along its look, a little above, looking its way, the drone in
//! the picture; terrain pulls the camera in and it never goes through) and from the camera's
//! own projection (`CoreView::project`, pixel y down), not from the chase code.
use super::*;

const DT: f32 = 1.0 / 60.0;
const LAP: u32 = 1 << 14;
const CLEAR: Collide = Collide::Clear { clearance: clear::EYE_CLEARANCE };
const SIZE: (u32, u32) = (1280, 720);
/// The drone's half height, voxels (0.46 m tall at 0.125 m a voxel, as the third tests have it).
const HALF_TALL: f32 = 1.84;

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn len(a: [f32; 3]) -> f32 {
    dot(a, a).sqrt()
}

/// The first-person drone camera: eye at `eye`, looking `yaw`, `pitch` degrees below the horizon
/// (negative: up), its focus `DRONE_REACH` ahead as drone mode holds it.
fn drone_cam(eye: [f32; 3], yaw: f32, pitch: f32) -> CoreCamera {
    let mut c = CoreCamera::perspective([0.0; 3], yaw, 0.0, FOV_Y_DEG, DRONE_REACH);
    c.pitch_deg = pitch;
    c.zoom = DRONE_REACH;
    let (f, _, _) = c.basis();
    c.focus = std::array::from_fn(|i| eye[i] + f[i] * DRONE_REACH);
    c
}

/// Where a world point lands in the chase camera's picture.
fn on_screen(cam: &CoreCamera, p: [f32; 3]) -> [f32; 2] {
    let q = cam.view(SIZE).project(p, SIZE).unwrap_or_else(|| panic!("{p:?} is behind the camera"));
    [q[0], q[1]]
}

/// In the open, for a drone level, looking up as far as drone mode lets it, or down: the camera
/// faces the drone's way, stands behind it along its look (not off to a side), and the whole
/// drone is in the picture, horizontally centred. For a level or gently pitched look it sits
/// under the picture's middle.
#[test]
fn the_chase_camera_frames_a_drone_looking_up_or_down() {
    let eye = [200.0, 80.0, 200.0];
    for yaw in [0.0f32, 37.0, 135.0, 250.0] {
        for pitch in [cubarium_gpu::wgpu_backend::render_core::camera::PITCH_FLOOR, -10.0, 0.0, 20.0, 45.0, 70.0] {
            let drone = drone_cam(eye, yaw, pitch);
            let (cam, _) = FreeRig::chase_of(&drone, None, None);
            let what = format!("yaw {yaw}, pitch {pitch}");
            assert_eq!(cam.yaw_deg, yaw, "{what}: the camera looks the drone's way");
            let (f, r, _) = drone.basis();
            let back = sub(cam.eye(), eye);
            assert!(dot(back, f) < -0.5 * CHASE_BACK, "{what}: the camera is behind the drone along its look, got {back:?}");
            let flat = [f[0], 0.0, f[2]];
            assert!(dot(back, flat) < 0.0, "{what}: behind on the ground too, got {back:?}");
            assert!(dot(back, r).abs() < 1e-3, "{what}: not off to a side: {back:?}");
            // The drone's middle, top and bottom are all in the picture, with a margin.
            let [x, mid] = on_screen(&cam, eye);
            let [_, top] = on_screen(&cam, [eye[0], eye[1] + HALF_TALL, eye[2]]);
            let [_, bottom] = on_screen(&cam, [eye[0], eye[1] - HALF_TALL, eye[2]]);
            let hgt = SIZE.1 as f32;
            assert!((x - SIZE.0 as f32 / 2.0).abs() < 1.0, "{what}: centred across, x {x}");
            assert!(top > 0.05 * hgt && bottom < 0.95 * hgt, "{what}: the whole drone in frame, top y {top}, bottom y {bottom} of {hgt}");
            if pitch <= 20.0 {
                assert!(mid > hgt / 2.0, "{what}: the drone sits under the picture's middle, its middle at y {mid} of {hgt}");
            }
        }
    }
}

/// A thin wall behind the drone, the boom's far end in the open beyond it: the camera stays on
/// the drone's side, clear of the wall, on the line from the drone. A camera that only checked
/// where the boom ends would stand behind the wall, looking through it.
#[test]
fn a_thin_wall_behind_the_drone_stops_the_camera_on_the_drones_side() {
    // Column x 91 only, 200 high. The drone at x 100 faces +x; the boom ends at x 84 level and
    // x 86.1 pitched 30 either way, its box (half EYE_CLEARANCE = 4) clear of the wall there
    // (x 80..88, 82.1..90.1). On the drone's side the box must stay off cell 91..92: x >= 96.
    let wall = |x: i32, _: i32| (x == 91).then_some(200.0);
    let terrain = clear::Columns(wall);
    let rule = Clearance::new(Some(&terrain), clear::EYE_CLEARANCE, i32::MAX >> 1);
    let eye = [100.0, 60.0, 100.0];
    for pitch in [-30.0f32, 0.0, 30.0] {
        let drone = drone_cam(eye, 90.0, pitch);
        let (_, open_reach) = FreeRig::chase_of(&drone, None, None);
        let (cam, reach) = FreeRig::chase_of(&drone, Some(&rule), None);
        let at = cam.eye();
        let what = format!("pitch {pitch}");
        assert!(rule.clear(at), "{what}: the camera's eye is clear of the wall: {at:?}");
        assert!(at[0] >= 96.0 - 1e-3, "{what}: the camera stays on the drone's side of the wall (x >= 96), got x {}", at[0]);
        assert!(reach < open_reach - 1.0, "{what}: pulled in ({reach} of {open_reach})");
        // Every point between the drone and the camera is out of the wall.
        for k in 0..=100 {
            let t = k as f32 / 100.0;
            let p: [f32; 3] = std::array::from_fn(|i| eye[i] + (at[i] - eye[i]) * t);
            assert!(p[0].floor() as i32 != 91, "{what}: the line from the drone to the camera passes through the wall at {p:?}");
        }
        // Still on the boom's line: the same direction as in the open.
        let (open, _) = FreeRig::chase_of(&drone, None, None);
        let (d0, d1) = (sub(open.eye(), eye), sub(at, eye));
        let cosang = dot(d0, d1) / (len(d0) * len(d1));
        assert!(cosang > 1.0 - 1e-4, "{what}: on the line toward where the open boom ends: {d1:?} vs {d0:?}");
    }
}

/// The rig, settled in the open, then a thin wall rises between the drone and its camera: the
/// very next frame the camera is on the drone's side and clear (pulled in at once, not eased).
#[test]
fn terrain_appearing_between_pulls_the_camera_in_the_same_frame() {
    let eye = [100.0, 60.0, 100.0];
    let mut r = FreeRig::new(drone_cam(eye, 90.0, 0.0));
    r.ease_s = 0.1;
    assert!(r.set_drone(true));
    assert!(r.set_third(true));
    let open = |_: i32, _: i32| None;
    for _ in 0..240 {
        r.advance_over(DT, LAP, CLEAR, open);
    }
    let full = len(sub(r.camera().eye(), eye));
    assert!(r.camera().eye()[0] < 91.0, "settled in the open, the camera is out past where the wall will be: {:?}", r.camera().eye());

    let wall = |x: i32, _: i32| (x == 91).then_some(200.0);
    r.advance_over(DT, LAP, CLEAR, wall);
    let at = r.camera().eye();
    let terrain = clear::Columns(wall);
    let rule = Clearance::new(Some(&terrain), clear::EYE_CLEARANCE, i32::MAX >> 1);
    assert!(rule.clear(at), "the first frame with the wall, the camera's eye is clear: {at:?}");
    assert!(at[0] >= 96.0 - 1e-3, "the first frame with the wall, the camera is on the drone's side: x {}", at[0]);
    assert!(len(sub(at, eye)) < full, "and nearer the drone than the whole boom");
    let (d, _) = r.drone_at().expect("still in third person");
    assert!(len(sub(d, eye)) < 1e-3, "the wall does not move the drone: {d:?}");
}
