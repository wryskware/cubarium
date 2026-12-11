//! CAM-POSE-TESTS (independent pass): a loaded world opens where its save left the regular
//! (orbit) camera (Wrysk 2026-12-10, card 20261210-55wqs: "Open where you left it. A loaded
//! world shows the same view you had when it was saved (place, turn, tilt, zoom)").
//!
//! What a player sees is fixed by the eye, the look and the zoom: these tests compare the
//! reopened camera's eye and its forward and right directions with hand-worked ones in the
//! camera's own convention (yaw degrees from +z toward +x, pitch degrees below the horizon;
//! forward `[sin y cos p, -sin p, cos y cos p]`, right `[cos y, 0, -sin y]`, eye = focus -
//! forward * zoom), x taken round a ring's width and z round a torus's depth. Tolerances: a
//! hundredth of a voxel for an eye a few hundred voxels from the origin (f32 rotation round-off
//! is under a thousandth there) and 1e-4 for unit directions; the defects they guard against (a
//! wrong lap, a dropped turn or tilt, a refused pose that falls back to the framed view) are off
//! by voxels or degrees.
use super::*;
use cubarium_gpu::wgpu_backend::render_core::camera::{PITCH_FLOOR, ZOOM_MAX, ZOOM_MIN};

const DT: f32 = 1.0 / 60.0;

/// A `width x height x depth` world (a torus when `torus`, else a ring: x wraps, z has walls).
fn world(width: u32, height: u32, depth: u32, torus: bool) -> cubarium_gpu::voxel::VoxelParams {
    let cfg = crate::voxel::VoxelConfig::default();
    let projection = crate::voxel::project::Projection {
        s: 1, rise: 1, width, height, depth,
        raster_w: width as u16, raster_h: (height + depth) as u16, base: (height + depth) as i32, cropped: false,
    };
    let mut p = crate::sink::gpu::voxel::params_of(&cfg, projection, false);
    p.wrap_z = torus;
    p
}

fn fwd(yaw: f32, pitch: f32) -> [f32; 3] {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}

fn right(yaw: f32) -> [f32; 3] {
    let y = yaw.to_radians();
    [y.cos(), 0.0, -y.sin()]
}

fn pose(focus: [f32; 3], yaw: f32, pitch: f32, zoom: f32, slice: Option<i32>) -> OrbitPose {
    OrbitPose { focus, yaw_deg: yaw, pitch_deg: pitch, zoom, slice }
}

/// The hand-worked eye of `p`.
fn eye_of(p: &OrbitPose) -> [f32; 3] {
    let f = fwd(p.yaw_deg, p.pitch_deg);
    std::array::from_fn(|i| p.focus[i] - f[i] * p.zoom)
}

/// The distance from `a` to `b` in world `w`: x taken the short way round its width, and z
/// round its depth on a torus.
fn apart(a: [f32; 3], b: [f32; 3], w: &cubarium_gpu::voxel::VoxelParams) -> f32 {
    let lap = |d: f32, n: f32| d - (d / n).round() * n;
    let dx = lap(a[0] - b[0], w.width as f32);
    let dz = if w.wrap_z { lap(a[2] - b[2], w.depth as f32) } else { a[2] - b[2] };
    (dx * dx + (a[1] - b[1]).powi(2) + dz * dz).sqrt()
}

fn off(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f32::max)
}

/// `cam` shows what a camera at `eye`, looking `yaw`/`pitch` from `zoom` voxels back, shows.
fn assert_shows(cam: &CoreCamera, eye: [f32; 3], yaw: f32, pitch: f32, zoom: f32, w: &cubarium_gpu::voxel::VoxelParams, what: &str) {
    assert!(matches!(cam.projection, Projection::Perspective { .. }), "{what}: opens in perspective");
    let (f, r, _) = cam.basis();
    assert!(apart(cam.eye(), eye, w) <= 1e-2, "{what}: eye {:?}, want {eye:?} (off {})", cam.eye(), apart(cam.eye(), eye, w));
    assert!(off(f, fwd(yaw, pitch)) <= 1e-4, "{what}: looks {f:?}, want {:?}", fwd(yaw, pitch));
    assert!(off(r, right(yaw)) <= 1e-4, "{what}: right {r:?}, want {:?}", right(yaw));
    assert!((cam.zoom - zoom).abs() <= 1e-3 * zoom, "{what}: zoom {}, want {zoom}", cam.zoom);
}

/// Requirement 1: every view inside the world reopens as it was: the same eye, look and zoom,
/// drawn at once (no ease from anywhere else). A bounded grid over the ring's corners, faces
/// and middle, every quarter of a turn, the tilt from the horizon setting's lowest to straight
/// down, and the zoom's whole range.
#[test]
fn every_view_inside_the_world_reopens_as_it_was() {
    let ring = world(128, 64, 48, false);
    let mut n = 0;
    for x in [0.0, 0.5, 63.3, 127.9] {
        for y in [0.0, 10.0, 64.0, 300.0] {
            for z in [0.0, 0.1, 24.0, 47.9, 48.0] {
                for yaw in [0.0, 89.5, 180.0, 359.9] {
                    for pitch in [PITCH_FLOOR, 5.0, 45.0, 90.0] {
                        for zoom in [ZOOM_MIN, 37.2, 900.0, ZOOM_MAX] {
                            let p = pose([x, y, z], yaw, pitch, zoom, Some(20));
                            let what = format!("{p:?}");
                            let cam = p.camera_in(&ring).unwrap_or_else(|| panic!("{what}: a view inside the world reopens"));
                            assert_shows(&cam, eye_of(&p), yaw, pitch, zoom, &ring, &what);
                            assert_eq!(cam.slice, Some(20), "{what}: the slice is kept");
                            let rig = FreeRig::new(cam);
                            assert_eq!(rig.current, rig.target, "{what}: drawn at once, no ease");
                            n += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(n, 4 * 4 * 5 * 4 * 4 * 4);
}

/// Requirement 8: on a ring (x wraps) and a torus (x and z wrap) a view saved near or past the
/// seam, on any lap, opens looking at the same place.
#[test]
fn a_view_near_or_past_the_seam_opens_on_the_same_place() {
    let ring = world(128, 64, 48, false);
    let torus = world(96, 32, 80, true);
    let cases: [(&str, &cubarium_gpu::voxel::VoxelParams, [f32; 3]); 12] = [
        ("ring, just short of the seam", &ring, [127.75, 12.0, 20.0]),
        ("ring, on the seam", &ring, [128.0, 12.0, 20.0]),
        ("ring, just past the seam", &ring, [128.25, 12.0, 20.0]),
        ("ring, a lap on", &ring, [128.0 + 41.0, 12.0, 20.0]),
        ("ring, just before zero", &ring, [-0.25, 12.0, 20.0]),
        ("ring, laps back", &ring, [-2.0 * 128.0 - 7.5, 12.0, 20.0]),
        ("torus, z just short of the seam", &torus, [10.0, 8.0, 79.75]),
        ("torus, z just past the seam", &torus, [10.0, 8.0, 80.25]),
        ("torus, z just before zero", &torus, [10.0, 8.0, -0.25]),
        ("torus, z laps on", &torus, [10.0, 8.0, 3.0 * 80.0 + 4.0]),
        ("torus, both past their seams", &torus, [96.5, 8.0, 80.5]),
        ("torus, both before zero", &torus, [-3.0, 8.0, -5.0]),
    ];
    for (what, w, focus) in cases {
        for (yaw, pitch, zoom) in [(0.0, 30.0, 40.0), (215.0, 12.0, 150.0), (-30.0, 70.0, 6.0)] {
            let p = pose(focus, yaw, pitch, zoom, None);
            let cam = p.camera_in(w).unwrap_or_else(|| panic!("{what} {p:?}: a view at the seam reopens"));
            assert_shows(&cam, eye_of(&p), yaw, pitch, zoom, w, &format!("{what} {p:?}"));
            assert!(cam.focus.iter().all(|v| v.is_finite()), "{what}: a finite focus");
        }
    }
}

/// Requirements 1 and 8 through the rig's own moves: a view reached by turning, tilting,
/// zooming, dragging and panning (across a torus's seams too), however the rig holds it,
/// reopens showing what its asked camera shows.
#[test]
fn a_view_the_player_moved_to_reopens_as_it_was() {
    for (what, w) in [("ring", world(128, 64, 48, false)), ("torus", world(96, 32, 80, true))] {
        let wraps = Wraps::of(w.width, w.depth, w.wrap_z);
        let mut rig = FreeRig::new(CoreCamera::perspective([64.0, 37.5, 13.0], 0.0, 26.565, FOV_Y_DEG, 66.1));
        let moves: [(&str, &dyn Fn(&mut FreeRig)); 7] = [
            ("keys turn and tilt", &|r| r.orbit(55.0, 14.0)),
            ("zoom in", &|r| r.zoom_by(0.6)),
            ("pan right and forward", &|r| r.pan_views(0.25, 0.15)),
            ("drag about a pressed point", &|r| {
                r.grab(Some([70.0, 20.0, 30.0]), wraps);
                r.drag_orbit(-35.0, 6.0);
                r.let_go();
            }),
            ("pan far right, round x's seam", &|r| r.pan_views(3.0, 0.0)),
            ("pan back, under z's zero", &|r| r.pan_views(0.0, -1.5)),
            ("slice and zoom out", &|r| {
                r.set_slice(Some(30));
                r.zoom_by(2.5);
            }),
        ];
        for (step, m) in moves {
            m(&mut rig);
            for _ in 0..30 {
                rig.advance(DT, wraps);
            }
            let t = rig.target;
            // A ring's z has walls: a pan past them is not a place in the world; stay inside.
            if !w.wrap_z && !(0.0..=w.depth as f32).contains(&t.focus[2]) {
                continue;
            }
            let label = format!("{what}, after {step}: {t:?}");
            let p = rig.orbit_pose().unwrap_or_else(|| panic!("{label}: the regular view keeps a pose"));
            let cam = p.camera_in(&w).unwrap_or_else(|| panic!("{label}: {p:?} reopens"));
            assert_shows(&cam, t.eye(), t.yaw_deg, t.pitch_deg, t.zoom, &w, &label);
            assert_eq!(cam.slice, t.slice, "{label}: the slice is kept");
        }
    }
}

/// Requirement 7: saved in the drone view, the world opens in the regular view at the pose the
/// regular camera would have on leaving the drone view. On a ring, the app's opening view has
/// its eye in front of the near wall looking in; a drone turned in place there, or flown up to
/// the far wall facing it, is a view of the world the player had, and leaving the drone view
/// there gives a regular camera, so the save must reopen it (not the framed view).
#[test]
fn a_drone_view_on_a_ring_reopens_where_leaving_it_would_be() {
    let ring = world(128, 64, 48, false);
    // The app's framed opening view of a 128 x 64 x 48 ring (its focus inside, its eye ~46
    // voxels in front of the near wall), then turned 40 degrees in place in the drone view.
    let mut turned = FreeRig::new(CoreCamera::perspective([64.0, 37.5, 13.0], 0.0, 26.565, FOV_Y_DEG, 66.1));
    assert!(turned.set_drone(true));
    turned.drone_turn(40.0, 0.0, false);
    // Inside the ring (eye at z ~10.5), flown 18 voxels on toward its far wall, facing it.
    let mut at_wall = FreeRig::new(CoreCamera::perspective([64.0, 30.0, 40.0], 0.0, 10.0, FOV_Y_DEG, 30.0));
    assert!(at_wall.set_drone(true));
    at_wall.drone_fly(0.0, 0.0, 18.0, None);
    assert!((0.0..48.0).contains(&at_wall.target.eye()[2]), "the set-up's eye is inside the ring");
    for (what, rig) in [("turned in place at the opening view", turned), ("inside, facing the far wall", at_wall)] {
        let mut left = rig;
        left.set_drone(false);
        let t = left.target;
        let p = rig.orbit_pose().unwrap_or_else(|| panic!("{what}: the drone view keeps a pose"));
        let cam = p.camera_in(&ring).unwrap_or_else(|| {
            panic!("{what}: saved at {p:?} (the eye at {:?}, what leaving the drone view shows), it must reopen there, not on the framed view", t.eye())
        });
        assert_shows(&cam, t.eye(), t.yaw_deg, t.pitch_deg, t.zoom, &ring, what);
    }
}

/// Requirement 1: a view the wheel brought nearer than the keys' nearest zoom (the wheel zooms
/// toward what the middle shows, and an eye already nearer, as in foliage, is left there) is
/// still the player's view, and reopens there.
#[test]
fn a_view_the_wheel_brought_close_reopens_there() {
    let ring = world(128, 64, 48, false);
    let wraps = Wraps::of(128, 48, false);
    let mut rig = FreeRig::new(CoreCamera::perspective([60.0, 20.0, 24.0], 30.0, 40.0, FOV_Y_DEG, 20.0));
    let shown = rig.current;
    // The middle of the picture shows a leaf 2.5 voxels from the eye; one wheel notch in.
    rig.zoom_to_ground_near(shown, 2.5, 0.8, wraps, ZOOM_MIN);
    for _ in 0..30 {
        rig.advance(DT, wraps);
    }
    let t = rig.target;
    assert!(t.zoom < ZOOM_MIN, "the set-up reaches a zoom under ZOOM_MIN in play: {}", t.zoom);
    let p = rig.orbit_pose().expect("the regular view keeps a pose");
    let cam = p.camera_in(&ring).unwrap_or_else(|| panic!("saved at {p:?}, a view the player had, it must reopen there"));
    assert_shows(&cam, t.eye(), t.yaw_deg, t.pitch_deg, t.zoom, &ring, "wheel-close view");
}

/// Requirement 5: a kept view that cannot be a view of this world is not opened (the world
/// opens framed): one not finite in any number, or with no zoom at all.
#[test]
fn a_pose_with_a_number_not_finite_is_refused() {
    let ring = world(128, 64, 48, false);
    let ok = pose([40.0, 20.0, 30.0], 10.0, 30.0, 50.0, None);
    assert!(ok.camera_in(&ring).is_some());
    for (what, p) in [
        ("focus y infinite", OrbitPose { focus: [40.0, f32::INFINITY, 30.0], ..ok }),
        ("focus z not a number", OrbitPose { focus: [40.0, 20.0, f32::NAN], ..ok }),
        ("focus x minus infinity", OrbitPose { focus: [f32::NEG_INFINITY, 20.0, 30.0], ..ok }),
        ("tilt not a number", OrbitPose { pitch_deg: f32::NAN, ..ok }),
        ("turn not a number", OrbitPose { yaw_deg: f32::NAN, ..ok }),
        ("zoom infinite", OrbitPose { zoom: f32::INFINITY, ..ok }),
        ("zoom not a number", OrbitPose { zoom: f32::NAN, ..ok }),
        ("zoom zero", OrbitPose { zoom: 0.0, ..ok }),
        ("zoom negative", OrbitPose { zoom: -50.0, ..ok }),
    ] {
        assert_eq!(p.camera_in(&ring), None, "{what}");
    }
}
