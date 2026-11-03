// Independent behavioral checks from the ORBIT-PIVOT-TESTS brief; CPU only.
mod independent {
    use super::super::super::FreePick;
    use super::super::{FreeRig, PIVOT_SLOP_PX, SurfaceHit, Wraps, surface_point};
    use cubarium_gpu::wgpu_backend::render_core::CoreCamera;

    const SIZE: (u32, u32) = (1280, 720);
    const WRAPS: Wraps = Wraps { x: 2048, z: 0 };
    const PIVOT: [f32; 3] = [132.0, 13.0, 128.0];

    fn cameras() -> [CoreCamera; 2] {
        [
            CoreCamera::perspective([120.0, 28.0, 140.0], 17.0, 43.0, 55.0, 90.0),
            CoreCamera::orthographic([120.0, 28.0, 140.0], 17.0, 43.0, 100.0),
        ]
    }

    fn pixel(camera: CoreCamera, point: [f32; 3]) -> [f32; 3] {
        camera.view(SIZE).project(point, SIZE).unwrap()
    }

    fn holds_pixel(camera: CoreCamera, point: [f32; 3], wanted: [f32; 3]) {
        let actual = pixel(camera, point);
        for axis in 0..2 {
            assert!(
                (actual[axis] - wanted[axis]).abs() < 0.02,
                "pivot moved on axis {axis}: {wanted:?} -> {actual:?}"
            );
        }
    }

    #[test]
    fn pivot_independent_ease_release_landing_and_next_drag() {
        for camera in cameras() {
            let mut rig = FreeRig::new(camera);
            rig.ease_s = 0.3;
            let wanted = pixel(camera, PIVOT);
            rig.grab(Some(PIVOT), WRAPS);
            rig.drag_orbit(80.0, 19.0);
            assert_eq!(
                rig.current, camera,
                "the requested turn must ease, not snap"
            );
            rig.advance(rig.ease_s / 4.0, WRAPS);
            assert_ne!(rig.current, camera);
            assert_ne!(rig.current, rig.target);
            holds_pixel(rig.current, PIVOT, wanted);
            rig.drag_orbit(-23.0, -11.0);
            for _ in 0..3 {
                rig.advance(rig.ease_s / 4.0, WRAPS);
                holds_pixel(rig.current, PIVOT, wanted);
            }
            rig.let_go();
            assert!(rig.pivot.is_some(), "release must retain the easing pivot");
            for _ in 0..96 {
                rig.advance(rig.ease_s / 4.0, WRAPS);
                holds_pixel(rig.current, PIVOT, wanted);
                if rig.current != rig.target {
                    assert!(rig.pivot.is_some(), "pivot cleared before landing");
                }
            }
            assert_eq!(
                rig.current, rig.target,
                "the finite easing sequence must land"
            );
            assert!(
                rig.pivot.is_none(),
                "the released pivot must clear on landing"
            );
            let mut expected = rig.target;
            expected.orbit(31.0, -8.0);
            rig.drag_orbit(31.0, -8.0);
            assert_eq!(rig.target, expected, "the next drag turns about the focus");
        }
    }

    #[test]
    fn pivot_independent_sky_drag_equals_plain_orbit() {
        for camera in cameras() {
            let mut drag = FreeRig::new(camera);
            let mut plain = FreeRig::new(camera);
            drag.ease_s = 0.2;
            plain.ease_s = 0.2;
            drag.grab(Some(PIVOT), WRAPS);
            drag.grab(None, WRAPS);
            assert!(drag.pivot.is_none());
            for (yaw, pitch) in [(51.0, 12.0), (-95.0, -90.0), (430.0, 150.0)] {
                drag.drag_orbit(yaw, pitch);
                plain.orbit(yaw, pitch);
                assert_eq!(drag.target, plain.target);
                assert_eq!(drag.target.focus, camera.focus);
                for dt in [0.0, 0.02, 0.08, 0.4] {
                    assert_eq!(drag.advance(dt, WRAPS), plain.advance(dt, WRAPS));
                    assert_eq!(drag.current, plain.current);
                }
            }
            drag.let_go();
            drag.advance(1.0, WRAPS);
            plain.advance(1.0, WRAPS);
            assert_eq!(drag.current, plain.current);
        }
    }

    #[test]
    fn pivot_independent_keys_keep_focus_while_drag_holds_pivot() {
        for camera in cameras() {
            let mut rig = FreeRig::new(camera);
            rig.grab(Some(PIVOT), WRAPS);
            rig.drag_orbit(28.0, 6.0);
            let focus = rig.target.focus;
            let mut expected = rig.target;
            expected.orbit(-47.0, -15.0);
            rig.orbit(-47.0, -15.0);
            assert_eq!(rig.target, expected);
            assert_eq!(rig.target.focus, focus);
            assert_eq!(rig.pivot(), Some(PIVOT));
            rig.drag_orbit(13.0, 0.0);
            assert_ne!(
                rig.target.focus, focus,
                "the mouse still uses its held pivot"
            );
        }
    }

    #[test]
    fn pivot_independent_lap_selection_survives_ring_and_torus_seams() {
        for torus in [false, true] {
            let wraps = Wraps::of(128, 64, torus);
            let camera = CoreCamera::perspective([127.0, 20.0, 63.0], 0.0, 45.0, 60.0, 70.0);
            let local = [119.0, 8.0, 55.0];
            let remote = [-9.0, 8.0, if torus { 119.0 } else { 55.0 }];
            let wanted = pixel(camera, local);
            let mut rig = FreeRig::new(camera);
            rig.ease_s = 0.12;
            rig.grab(Some(remote), wraps);
            assert_eq!(
                rig.pivot(),
                Some(local),
                "take the pivot on the focus's lap"
            );
            let mut crossed = [false; 2];
            for yaw in [45.0, -90.0, 90.0, -90.0] {
                rig.drag_orbit(yaw, 0.0);
                for _ in 0..16 {
                    let previous = rig.pivot().unwrap();
                    rig.advance(rig.ease_s / 4.0, wraps);
                    let pivot = rig.pivot().unwrap();
                    crossed[0] |= (pivot[0] - previous[0]).abs() > 64.0;
                    crossed[1] |= (pivot[2] - previous[2]).abs() > 32.0;
                    assert!((0.0..128.0).contains(&rig.current.focus[0]));
                    if torus {
                        assert!((0.0..64.0).contains(&rig.current.focus[2]));
                    }
                    holds_pixel(rig.current, pivot, wanted);
                    holds_pixel(rig.target, pivot, wanted);
                }
            }
            assert!(crossed[0], "the test must actually cross an x seam");
            assert_eq!(crossed[1], torus, "only the torus must cross a z seam");
        }
    }

    #[test]
    fn pivot_independent_lock_and_follow_clear_active_drag() {
        for camera in cameras() {
            let mut locked = FreeRig::new(camera);
            locked.grab(Some(PIVOT), WRAPS);
            locked.drag_orbit(24.0, 8.0);
            locked.advance(0.01, WRAPS);
            locked.lock(37.0);
            assert!(locked.pivot.is_none());
            let pose = locked.target;
            locked.grab(Some(PIVOT), WRAPS);
            assert!(locked.pivot.is_none());
            locked.drag_orbit(70.0, -20.0);
            locked.orbit(-30.0, 5.0);
            assert_eq!(locked.target, pose);

            let mut following = FreeRig::new(camera);
            following.grab(Some(PIVOT), WRAPS);
            following.drag_orbit(24.0, 8.0);
            following.advance(0.01, WRAPS);
            let animal = [180.0, 20.0, 160.0];
            following.look_at(animal, WRAPS);
            assert!(following.pivot.is_none());
            assert_eq!(following.target.focus, animal);
            let mut expected = following.target;
            expected.orbit(-39.0, 14.0);
            following.drag_orbit(-39.0, 14.0);
            assert_eq!(following.target, expected);
        }
    }

    fn on_pixel_ray_at_depth(camera: CoreCamera, at: (u32, u32), depth: f32, point: [f32; 3]) {
        let view = camera.view(SIZE);
        let q = [at.0 as f32 + 0.5, at.1 as f32 + 0.5];
        let projected = view.project(point, SIZE).unwrap();
        for axis in 0..2 {
            assert!((projected[axis] - q[axis]).abs() < 0.01);
        }
        let (origin, direction) = view.rays.at(q);
        let offset: [f32; 3] = std::array::from_fn(|i| point[i] - origin[i]);
        let view_depth: f32 = (0..3).map(|i| offset[i] * view.forward[i]).sum();
        assert!(
            (view_depth - depth).abs() < 0.001,
            "view depth {view_depth} != {depth}"
        );
        let length = offset.iter().map(|v| v * v).sum::<f32>().sqrt();
        for axis in 0..3 {
            assert!((offset[axis] / length - direction[axis]).abs() < 0.0001);
        }
    }

    #[test]
    fn pivot_independent_surface_uses_pixel_centre_and_view_depth() {
        for camera in cameras() {
            for at in [(117, 539), (1030, 129)] {
                for depth in [23.0, 83.0] {
                    let point = surface_point(&camera, SIZE, at, depth).unwrap();
                    on_pixel_ray_at_depth(camera, at, depth, point);
                }
                for invalid in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, -3.0, 0.0] {
                    assert_eq!(surface_point(&camera, SIZE, at, invalid), None);
                }
            }
        }
    }

    #[test]
    fn pivot_independent_pick_slop_uses_pick_pixel_and_distinguishes_sky() {
        for camera in cameras() {
            let at = (400, 300);
            let depth = 83.0;
            let pick = FreePick {
                at,
                hit: Some(SurfaceHit {
                    cell: [3, 4, 5],
                    face: 1,
                    kind: 1,
                    material: 0,
                    depth,
                    plant_slot: None,
                }),
                animal: None,
                stand: None,
                cam: camera,
                size: SIZE,
                tag: 7,
            };
            let s = PIVOT_SLOP_PX;
            for press in [at, (at.0 + s, at.1 + s), (at.0 - s, at.1 - s)] {
                let point = pick.pivot_for(press).unwrap().unwrap();
                on_pixel_ray_at_depth(camera, at, depth, point);
                assert_ne!(
                    point,
                    [3.0, 4.0, 5.0],
                    "the pivot is not the picked cell's corner"
                );
            }
            for press in [
                (at.0 + s + 1, at.1),
                (at.0, at.1 + s + 1),
                (at.0 - s - 1, at.1),
                (at.0, at.1 - s - 1),
            ] {
                assert_eq!(pick.pivot_for(press), None);
            }
            let sky = FreePick { hit: None, ..pick };
            assert_eq!(sky.pivot_for(at), Some(None));
            assert_eq!(sky.pivot_for((at.0 + s + 1, at.1)), None);
        }
    }
}
