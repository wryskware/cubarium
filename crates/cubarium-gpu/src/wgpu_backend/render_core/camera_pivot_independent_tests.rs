// Independent behavioral checks from the ORBIT-PIVOT-TESTS brief.
mod independent {
    use super::super::{CoreCamera, PITCH_MAX, PITCH_MIN};

    const SIZE: (u32, u32) = (1280, 720);

    fn cameras() -> [CoreCamera; 2] {
        [
            CoreCamera::perspective([40.0, 18.0, 50.0], 23.0, 41.0, 55.0, 80.0),
            CoreCamera::orthographic([40.0, 18.0, 50.0], 23.0, 41.0, 96.0),
        ]
    }

    fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
        (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
    }

    fn same_pose(a: CoreCamera, b: CoreCamera) {
        assert!(distance(a.focus, b.focus) < 0.0001, "focus: {a:?} != {b:?}");
        assert_eq!(a.yaw_deg, b.yaw_deg);
        assert_eq!(a.pitch_deg, b.pitch_deg);
        assert_eq!(a.zoom, b.zoom);
        assert_eq!(a.projection, b.projection);
        assert_eq!(a.slice, b.slice);
    }

    #[test]
    fn pivot_independent_off_centre_pixel_and_rigid_distances() {
        let pivot = [54.0, 7.0, 44.0];
        for mut camera in cameras() {
            let start = camera;
            let pixel = camera.view(SIZE).project(pivot, SIZE).unwrap();
            assert!((pixel[0] - SIZE.0 as f32 / 2.0).abs() > 20.0);
            assert!((pixel[1] - SIZE.1 as f32 / 2.0).abs() > 20.0);
            assert!((0.0..SIZE.0 as f32).contains(&pixel[0]));
            assert!((0.0..SIZE.1 as f32).contains(&pixel[1]));
            for (yaw, pitch) in [(-17.0, 10.0), (98.0, -12.0), (-130.0, 21.0), (420.0, -7.0)] {
                let before = camera;
                camera.orbit_about(pivot, yaw, pitch);
                assert_eq!(camera.yaw_deg, (before.yaw_deg + yaw).rem_euclid(360.0));
                assert_eq!(camera.pitch_deg, before.pitch_deg + pitch);
                assert!(
                    distance(camera.focus, before.focus) > 0.1,
                    "a turn must actually move the focus"
                );
                let drawn = camera.view(SIZE).project(pivot, SIZE).unwrap();
                for axis in 0..2 {
                    assert!(
                        (drawn[axis] - pixel[axis]).abs() < 0.01,
                        "pixel moved: {pixel:?} -> {drawn:?}"
                    );
                }
                assert!(
                    (distance(camera.focus, pivot) - distance(start.focus, pivot)).abs() < 0.001
                );
                assert!(
                    (distance(camera.eye(), pivot) - distance(start.eye(), pivot)).abs() < 0.001
                );
                assert_eq!(camera.zoom, start.zoom);
            }
        }
    }

    #[test]
    fn pivot_independent_pitch_limits_discard_excess_rotation() {
        let pivot = [54.0, 7.0, 44.0];
        for start in cameras() {
            for (limit, sign) in [(PITCH_MIN, -1.0), (PITCH_MAX, 1.0)] {
                let allowed = limit - start.pitch_deg;
                let mut excess = start;
                excess.orbit_about(pivot, 19.0, allowed + sign * 70.0);
                let mut bounded = start;
                bounded.orbit_about(pivot, 19.0, allowed);
                same_pose(excess, bounded);
                assert_eq!(excess.pitch_deg, limit);
                let stopped = excess;
                for _ in 0..4 {
                    excess.orbit_about(pivot, 0.0, sign * 80.0);
                    same_pose(excess, stopped);
                }
            }
        }
    }
}
