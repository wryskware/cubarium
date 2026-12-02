use cubarium_gpu::wgpu_backend::render_core::camera::{
    CoreCamera, Vec3, PITCH_MAX, PITCH_MIN, ZOOM_MAX, ZOOM_MIN,
};

const SIZE: (u32, u32) = (800, 600);
// Subpixel, with room for f32 cancellation at large coordinates and low tilt.
const PIXEL_TOLERANCE: f32 = 0.05;

fn assert_pixel(camera: &CoreCamera, point: Vec3, pixel: [f32; 2]) {
    let actual = camera.view(SIZE).project(point, SIZE).expect("point went behind the camera");
    assert!(
        (actual[0] - pixel[0]).abs() < PIXEL_TOLERANCE
            && (actual[1] - pixel[1]).abs() < PIXEL_TOLERANCE,
        "{camera:?}, point {point:?}: expected {pixel:?}, projected {actual:?}"
    );
}

fn point_on_level(camera: &CoreCamera, pixel: [f32; 2], level: f32) -> Vec3 {
    let (origin, direction, _) = camera.ray(pixel, SIZE);
    let distance = (level - origin[1]) / direction[1];
    assert!(distance > 0.0, "fixture must press on terrain ahead of the eye");
    [origin[0] + distance * direction[0], level, origin[2] + distance * direction[2]]
}

#[test]
fn one_press_point_follows_an_entire_drag() {
    // Cover both endpoints and interior values. Row 300 and below see below the horizon
    // at every pitch. Off-axis presses and a crooked path exercise both screen axes.
    let path = [[740.0, 312.0], [103.0, 572.0], [691.0, 400.0], [337.0, 300.0]];
    let press = path[3];
    for zoom in [ZOOM_MIN, (ZOOM_MIN * ZOOM_MAX).sqrt(), ZOOM_MAX] {
        for pitch in [PITCH_MIN, 31.0, PITCH_MAX] {
            for yaw in [0.0, 127.0] {
                let focus = [2.0, 7.0, -3.0];
                let cameras = [
                    CoreCamera::perspective(focus, yaw, pitch, 54.0, zoom),
                    CoreCamera::orthographic(focus, yaw, pitch, zoom),
                ];
                for camera in cameras {
                    // At the smallest zoom and tilt the eye can be close to the focus
                    // level. Use a fraction of that clearance so all three planes are visible.
                    let gap = (camera.eye()[1] - focus[1]) / 4.0;
                    for level in [focus[1] - gap, focus[1], focus[1] + gap] {
                        let projection = camera.projection;
                        let mut camera = camera;
                        let point = point_on_level(&camera, press, level);
                        assert_pixel(&camera, point, press);
                        for pixel in path {
                            assert!(camera.hold_under(point, pixel, SIZE), "{camera:?}, {point:?}, {pixel:?}");
                            assert_pixel(&camera, point, pixel);
                        }
                        assert_eq!(camera.focus[1], focus[1]);
                        assert_eq!(camera.projection, projection);
                        assert_eq!((camera.yaw_deg, camera.pitch_deg, camera.zoom), (yaw, pitch, zoom));
                    }
                }
            }
        }
    }
}

#[test]
fn perspective_drag_recovers_from_the_horizon() {
    let mut camera = CoreCamera::perspective([0.0, 8.0, 0.0], 0.0, PITCH_MIN, 60.0, 32.0);
    let point = point_on_level(&camera, [400.0, 414.0], 0.0);
    assert!(camera.hold_under(point, [421.0, 435.0], SIZE));
    let before = camera;
    // At the horizon the upward image slope cancels the pitch. A cursor a
    // thousandth of a pixel below it would require a huge move; sky cannot hit y=0.
    let horizon = 300.0 * (1.0 - PITCH_MIN.to_radians().tan() / 30.0_f32.to_radians().tan());
    for row in [horizon + 0.001, horizon, horizon - 20.0] {
        camera.hold_under(point, [421.0, row], SIZE);
        assert_eq!(camera, before, "jump or non-finite state at row {row}");
    }
    let back = [378.0, 390.0];
    assert!(camera.hold_under(point, back, SIZE));
    assert_pixel(&camera, point, back);
}

#[test]
fn orthographic_drag_keeps_the_grabbed_point_in_the_depth_range() {
    let point = [0.0, 12.0, 0.0];
    let press = [400.0, 300.0];
    let cursor = [400.0, 330.0];
    // A locked 256 x 48 ring at a fixed-view scale of 2 px and rise of 1 px.
    // Locked::zoom_max caps height at width / aspect, and from above at the depth too.
    let side_pitch = 1.0_f32.atan2(2.0).to_degrees();
    let side_cap = 256.0 * SIZE.1 as f32 / SIZE.0 as f32;
    for (pitch, cap) in [(side_pitch, side_cap), (PITCH_MAX, side_cap.min(48.0))] {
        for zoom in [ZOOM_MIN, cap] {
            let mut camera = CoreCamera::orthographic(point, 0.0, pitch, zoom);
            assert_pixel(&camera, point, press);
            assert!(camera.hold_under(point, cursor, SIZE));
            assert_pixel(&camera, point, cursor);
            let projected = camera.view(SIZE).project(point, SIZE).unwrap();
            assert!(
                (0.0..=1.0).contains(&projected[2]),
                "{SIZE:?}, zoom {zoom}, pitch {pitch}: {point:?}, {press:?} -> {cursor:?}, clip depth {}",
                projected[2]
            );
        }
    }
}
