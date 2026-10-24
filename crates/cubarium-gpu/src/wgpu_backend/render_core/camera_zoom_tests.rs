use super::{CoreCamera, Projection, ZOOM_MAX, ZOOM_MIN};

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
