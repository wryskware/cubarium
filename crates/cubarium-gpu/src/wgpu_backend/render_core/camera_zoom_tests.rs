use super::{CoreCamera, PITCH_MAX, PITCH_MIN, Projection, ZOOM_MAX, ZOOM_MIN};

fn camera(projection: Projection, pitch: f32, focus_y: f32) -> CoreCamera {
    CoreCamera {
        focus: [-91.0, focus_y, 177.0],
        yaw_deg: 137.0,
        pitch_deg: pitch,
        zoom: ZOOM_MAX,
        projection,
        slice: None,
    }
}

/// Intersect actual frame rays with the ground, independently of the cap's math.
fn farthest_corner_ground_distance(camera: &CoreCamera, size: (u32, u32)) -> f32 {
    let rays = camera.view(size).rays;
    let eye = camera.eye();
    let mut farthest = 0.0_f32;
    for x in [0.0, size.0 as f32] {
        for y in [0.0, size.1 as f32] {
            let (origin, direction) = rays.at([x, y]);
            assert!(
                direction[1] < 0.0,
                "a steep-view frame corner must face the ground"
            );
            let distance = -origin[1] / direction[1];
            assert!(distance >= 0.0, "the ground must be in front of the camera");
            let dx = origin[0] + direction[0] * distance - eye[0];
            let dz = origin[2] + direction[2] * distance - eye[2];
            farthest = farthest.max(dx.hypot(dz));
        }
    }
    farthest
}

#[test]
fn torus_steep_zoom_keeps_frame_ground_inside_haze_start() {
    // Hand-built framing and knobs, including elevated focus and portrait views.
    // These cases stay geometrically feasible for the fixed orthographic eye depth.
    for projection in [
        Projection::Perspective { fov_y_deg: 44.0 },
        Projection::Perspective { fov_y_deg: 62.0 },
        Projection::Orthographic,
    ] {
        for size in [(1600, 900), (360, 800)] {
            for (world_width, haze_start, fraction) in [(320.0, 1.1, 0.83), (960.0, 0.9, 0.91)] {
                for focus_y in [0.0, 37.0] {
                    for pitch in [74.0, 82.0, 90.0] {
                        let mut camera = camera(projection, pitch, focus_y);
                        camera.zoom = camera.torus_zoom_max(
                            size,
                            world_width,
                            haze_start,
                            31.0,
                            74.0,
                            fraction,
                        );
                        let allowed = world_width * haze_start * fraction;
                        let actual = farthest_corner_ground_distance(&camera, size);
                        assert!(
                            actual <= allowed + allowed * 1e-4,
                            "frame ground {actual} exceeds safe haze radius {allowed}: {camera:?}, {size:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn torus_low_pitch_retains_global_zoom_reach() {
    for projection in [
        Projection::Perspective { fov_y_deg: 57.0 },
        Projection::Orthographic,
    ] {
        for pitch in [5.0, 19.0, 34.0] {
            let camera = camera(projection, pitch, 23.0);
            assert_eq!(
                camera.torus_zoom_max((1270, 740), 480.0, 1.4, 34.0, 77.0, 0.87),
                ZOOM_MAX
            );
        }
    }
}

#[test]
fn torus_zoom_cap_never_grows_as_pitch_steepens() {
    for projection in [
        Projection::Perspective { fov_y_deg: 53.0 },
        Projection::Orthographic,
    ] {
        for size in [(1500, 800), (640, 960)] {
            let mut previous = ZOOM_MAX;
            let mut changed = false;
            for pitch in 5..=90 {
                let camera = camera(projection, pitch as f32, 29.0);
                let cap = camera.torus_zoom_max(size, 420.0, 1.3, 27.0, 76.0, 0.86);
                assert!(cap.is_finite() && (ZOOM_MIN..=ZOOM_MAX).contains(&cap));
                assert!(
                    cap <= previous + 1e-4,
                    "cap increased at pitch {pitch}: {previous} -> {cap}"
                );
                changed |= cap < previous;
                previous = cap;
            }
            assert!(changed, "the steep cap must restrict zoom for this framing");
        }
    }
}

#[test]
fn torus_zoom_clamp_preserves_in_range_zoom_and_caps_excess() {
    for projection in [
        Projection::Perspective { fov_y_deg: 48.0 },
        Projection::Orthographic,
    ] {
        let size = (1440, 900);
        let mut camera = camera(projection, 90.0, 19.0);
        let cap = camera.torus_zoom_max(size, 540.0, 1.2, 29.0, 75.0, 0.88);
        assert!(cap > ZOOM_MIN && cap < ZOOM_MAX);
        camera.clamp_torus_zoom(size, 540.0, 1.2, 29.0, 75.0, 0.88);
        assert!((camera.zoom - cap).abs() < 1e-4);
        let inside = (ZOOM_MIN + cap) * 0.5;
        camera.zoom = inside;
        camera.clamp_torus_zoom(size, 540.0, 1.2, 29.0, 75.0, 0.88);
        assert_eq!(camera.zoom, inside);
    }
}

#[test]
fn refocusing_on_the_floor_keeps_the_eye_and_every_ray() {
    let size = (983, 711);
    for pitch in [PITCH_MIN, 30.0, 68.0, PITCH_MAX] {
        for focus_y in [-8.0, 0.0, 50.0] {
            let mut cam = CoreCamera::perspective([91.0, focus_y, -43.0], 83.0, pitch, 50.0, 128.0);
            let before = cam.view(size);
            let distance = before.eye[1] / -before.forward[1];
            cam.refocus(distance);
            assert!(cam.focus[1].abs() < 1e-4);
            for q in [[0.0, 0.0], [733.0, 497.0]] {
                let (eye, dir) = before.rays.at(q);
                let (e, d) = cam.view(size).rays.at(q);
                assert!(eye.into_iter().zip(e).all(|(a, b)| (a - b).abs() < 1e-4));
                assert_eq!(dir, d);
            }
            cam.zoom_by(0.0001);
            assert!((cam.eye()[1] / -before.forward[1] - ZOOM_MIN).abs() < 1e-3);
        }
    }
}

#[test]
fn opening_corners_cover_at_most_one_lap_and_use_the_limiting_axis() {
    let (w, d) = (512.0, 160.0);
    for size in [(1920, 1080), (2560, 1440), (3840, 2160), (900, 1200)] {
        for torus in [false, true] {
            let mut cam = CoreCamera::perspective([w / 2.0, 12.0, d / 2.0], 0.0, 45.0, 45.0, ZOOM_MAX);
            cam.frame_one_lap(size, w as u32, d as u32, torus);
            // Intersect corner rays with the floor. On a ring clip the far row
            // against z=depth, interpolating the trapezoid's edge at that row.
            let floor = |x, y| cam.level_point([x, y], size, 0.0).unwrap();
            let far = floor(size.0 as f32, 0.0);
            let near = floor(size.0 as f32, size.1 as f32);
            let z = if torus { far[2] } else { far[2].min(d) };
            let share = (z - near[2]) / (far[2] - near[2]);
            let span_x = 2.0 * (near[0] + share * (far[0] - near[0]) - w / 2.0);
            let span_z = far[2] - near[2];
            assert!(span_x <= w + 0.001 && (!torus || span_z <= d + 0.001));
            assert!((span_x - w).abs() < 0.001 || (torus && (span_z - d).abs() < 0.001));
        }
    }
}
