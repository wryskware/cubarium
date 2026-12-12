//! DRONE-ZOOM, the independent pass (Wrysk, card 20261210-xjpuf): switching the free camera to
//! the drone view and back changes how the camera moves, never how the world is drawn, and the
//! orbit camera comes back at the zoom it had on entering. What is drawn keys on
//! [`FreeRig::camera`]: its focus depth ([`focus_depth`]), its view's reach and its bend's
//! centre. These cover the paths the implementer's tests leave out: third person at the
//! switch, repeated switching, saving in flight, the orthographic switch, a near focus flown,
//! the clearance's offset across the switch, and a torus's zoom limit after leaving.
//!
//! Expectations are hand-worked in the camera's convention (yaw from +z toward +x, pitch below
//! the horizon; forward `[sin y cos p, -sin p, cos y cos p]`). Tolerances are f32 round-off at
//! coordinates of a few hundred voxels; the defects aimed at move the focus by tens to hundreds.
use super::*;
use cubarium_gpu::wgpu_backend::render_core::camera::REACH_PAST_FOCUS;
use cubarium_gpu::wgpu_backend::render_core::sky::focus_depth;

const DT: f32 = 1.0 / 60.0;
const WIDTH: u32 = 512;
const SIZE: (u32, u32) = (640, 360);

fn fwd(yaw: f32, pitch: f32) -> [f32; 3] {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}

fn along(eye: [f32; 3], f: [f32; 3], d: f32) -> [f32; 3] {
    std::array::from_fn(|i| eye[i] + f[i] * d)
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

fn assert_at(got: [f32; 3], want: [f32; 3], tol: f32, what: &str) {
    assert!(dist(got, want) <= tol, "{what}: got {got:?}, want {want:?} (off by {})", dist(got, want));
}

fn assert_near(got: f32, want: f32, tol: f32, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: got {got}, want {want}");
}

/// An orbit camera 300 voxels from its ground focus `[200, 100, 200]` (far past DRONE_REACH;
/// the ground 100 over the world's floor, as terrain is, so short flights leave the restored
/// focus over the floor and the floor's cap, `at_floor`, does not come in),
/// turned 30 and tilted 35 degrees.
fn orbit_at(zoom: f32) -> FreeRig {
    let mut r = FreeRig::new(CoreCamera::perspective([200.0, 100.0, 200.0], 30.0, 35.0, FOV_Y_DEG, zoom));
    r.ease_s = 0.1;
    r
}

fn settle(r: &mut FreeRig) {
    for _ in 0..240 {
        r.advance(DT, WIDTH);
    }
}

/// A `width x height x depth` world (a torus when `torus`, else a ring).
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

#[test]
fn third_person_at_the_switches_draws_at_the_entry_zoom_and_leaving_from_it_gives_it_back() {
    let mut r = orbit_at(300.0);
    assert_near(focus_depth(&r.camera()), 300.0, 1e-2, "focus depth before entering");
    assert!(r.set_drone(true));
    settle(&mut r);
    assert!(r.set_third(true));
    for _ in 0..30 {
        r.advance(DT, WIDTH);
    }
    // Seen from behind: the chase camera's eye and look, the orbit camera's depth and reach.
    let (chase, _) = FreeRig::chase_of(&r.current, None, None);
    let drawn = r.camera();
    assert_at(drawn.eye(), chase.eye(), 2e-3, "the chase camera's eye");
    assert_near(focus_depth(&drawn), 300.0, 1e-2, "focus depth seen from behind");
    assert_near(drawn.view(SIZE).rays.reach, 300.0 + REACH_PAST_FOCUS, 1e-2, "reach seen from behind");
    // Back to first person: the flight's own eye, still at the entry depth.
    assert!(r.set_third(false));
    let first = r.camera();
    assert_at(first.eye(), r.current.eye(), 2e-3, "first person's eye");
    assert_near(focus_depth(&first), 300.0, 1e-2, "focus depth back in first person");
    // Out again, turn and fly, then leave straight from third person.
    assert!(r.set_third(true));
    r.drone_turn(-20.0, 10.0, false);
    r.drone_fly(5.0, 0.0, 30.0, None);
    settle(&mut r);
    assert!(r.drone_at().is_some(), "set-up: seen from behind");
    let (eye, yaw, pitch) = (r.current.eye(), r.current.yaw_deg, r.current.pitch_deg);
    assert_near(yaw, 10.0, 1e-3, "set-up yaw");
    assert_near(pitch, 45.0, 1e-3, "set-up pitch");
    assert!(r.set_drone(false));
    assert!(!r.third && r.drone_at().is_none(), "leaving drops third person");
    assert_near(r.target.zoom, 300.0, 1e-3, "asked zoom given back");
    assert_near(r.current.zoom, 300.0, 1e-3, "drawn zoom given back");
    let left = r.camera();
    assert_at(left.eye(), eye, 2e-3, "the orbit camera's eye is the drone's");
    assert_at(left.focus, along(eye, fwd(10.0, 45.0), 300.0), 2e-2, "its focus 300 out along the look");
    assert_near(focus_depth(&left), 300.0, 1e-2, "focus depth after leaving from third person");
}

#[test]
fn switching_again_and_again_neither_drifts_nor_keeps_an_old_entry_zoom() {
    let mut r = orbit_at(300.0);
    let (t0, c0) = (r.target, r.current);
    // A repeated V in the same direction is nothing: the zoom kept is the orbit camera's.
    assert!(r.set_drone(true));
    assert!(r.set_drone(true));
    assert!(r.set_drone(false));
    assert!(r.set_drone(false));
    assert_near(r.target.zoom, 300.0, 1e-3, "zoom after a doubled entry");
    assert_at(r.target.focus, t0.focus, 2e-3, "focus after a doubled entry");
    // Twenty round trips with frames between: no creep in zoom, focus or eye.
    for _ in 0..20 {
        assert!(r.set_drone(true));
        for _ in 0..5 {
            r.advance(DT, WIDTH);
        }
        assert_near(focus_depth(&r.camera()), 300.0, 1e-2, "drawn depth in each flight");
        assert!(r.set_drone(false));
        for _ in 0..5 {
            r.advance(DT, WIDTH);
        }
    }
    assert_near(r.target.zoom, 300.0, 1e-3, "asked zoom after twenty trips");
    assert_near(r.current.zoom, 300.0, 1e-3, "drawn zoom after twenty trips");
    assert_at(r.target.focus, t0.focus, 1e-2, "asked focus after twenty trips");
    assert_at(r.current.eye(), c0.eye(), 1e-2, "drawn eye after twenty trips");
    // Zoomed in to 150 between flights: the next flight draws at 150 and gives back 150.
    r.zoom_by(0.5);
    settle(&mut r);
    assert_near(r.current.zoom, 150.0, 1e-2, "set-up: zoomed in");
    assert!(r.set_drone(true));
    assert_near(focus_depth(&r.camera()), 150.0, 1e-2, "the second entry's depth, not the first's");
    r.drone_fly(0.0, 0.0, 20.0, None);
    settle(&mut r);
    assert_near(focus_depth(&r.camera()), 150.0, 1e-2, "drawn depth flying the second time");
    assert!(r.set_drone(false));
    assert_near(r.target.zoom, 150.0, 1e-2, "asked zoom given back from the second entry");
    assert_near(r.current.zoom, 150.0, 1e-2, "drawn zoom given back from the second entry");
}

#[test]
fn a_save_taken_in_flight_reopens_at_the_entry_zoom_from_the_flown_eye() {
    let mut r = orbit_at(300.0);
    assert!(r.set_drone(true));
    r.drone_turn(20.0, -10.0, false);
    r.drone_fly(0.0, 0.0, 60.0, None);
    settle(&mut r);
    let eye = r.target.eye();
    let drawn = r.camera();
    let pose = r.orbit_pose().expect("flying keeps an orbit pose");
    // Reading the pose leaves the flight as it was.
    assert!(r.drone);
    assert_eq!(r.camera(), drawn, "reading the pose changes no picture");
    assert_near(pose.zoom, 300.0, 1e-3, "the pose's zoom is the entry zoom");
    assert_near(pose.yaw_deg, 50.0, 1e-3, "the pose's turn is the flown one");
    assert_near(pose.pitch_deg, 25.0, 1e-3, "the pose's tilt is the flown one");
    let want_focus = along(eye, fwd(50.0, 25.0), 300.0);
    assert_at(pose.focus, want_focus, 2e-2, "the pose's focus, 300 out along the flown look");
    // Reopened (the focus well inside a 512 x 128 x 512 ring: no lap to take), the same eye.
    assert!(want_focus[0] > 0.0 && want_focus[0] < 512.0 && want_focus[1] > 0.0, "set-up: focus in the world");
    let back = pose.camera_in(&world(512, 128, 512, false)).expect("the pose fits its world");
    assert_at(back.eye(), eye, 2e-2, "the reopened eye is the flown eye");
    assert_near(focus_depth(&back), 300.0, 1e-2, "the reopened camera's depth");
    // And the flight, still on, still gives the zoom back when left.
    assert!(r.set_drone(false));
    assert_near(r.target.zoom, 300.0, 1e-3, "leaving after the save");
}

#[test]
fn going_orthographic_from_a_flight_takes_the_picture_of_the_entry_zoom() {
    let mut r = orbit_at(300.0);
    assert!(r.set_drone(true));
    r.drone_turn(20.0, -10.0, false);
    r.drone_fly(0.0, 0.0, 60.0, None);
    settle(&mut r);
    let eye = r.target.eye();
    r.set_perspective(false);
    assert!(!r.drone, "orthographic leaves the drone view");
    assert!(matches!(r.target.projection, Projection::Orthographic));
    // The picture's height at a focus 300 out, not at DRONE_REACH (48 would give 30.3).
    let h = 2.0 * 300.0 * (FOV_Y_DEG.to_radians() * 0.5).tan();
    assert_near(r.target.zoom, h, 1e-2, "asked picture height");
    assert_near(r.current.zoom, h, 1e-2, "drawn picture height");
    assert_at(r.target.focus, along(eye, fwd(50.0, 25.0), 300.0), 2e-2, "focus 300 out along the flown look");
    // Back to perspective: the orbit camera at 300 again, and a new flight records 300.
    r.set_perspective(true);
    assert_near(r.target.zoom, 300.0, 1e-2, "perspective again at the entry zoom");
    assert!(r.set_drone(true));
    assert_near(focus_depth(&r.camera()), 300.0, 1e-2, "the next flight's depth");
}

#[test]
fn a_focus_nearer_than_the_reach_is_flown_and_given_back_at_its_own_zoom() {
    let mut r = orbit_at(20.0);
    assert!(r.set_drone(true));
    assert_near(r.target.zoom, 20.0, 1e-4, "a near focus is not pushed out to the reach");
    assert_near(focus_depth(&r.camera()), 20.0, 1e-3, "drawn at its own depth");
    r.drone_turn(-15.0, 10.0, false);
    r.drone_fly(3.0, 2.0, 25.0, None);
    settle(&mut r);
    assert_near(focus_depth(&r.camera()), 20.0, 1e-3, "drawn at its own depth in flight");
    let eye = r.target.eye();
    assert!(r.set_drone(false));
    assert_near(r.target.zoom, 20.0, 1e-4, "asked zoom given back");
    assert_near(r.current.zoom, 20.0, 1e-4, "drawn zoom given back");
    assert_at(r.target.eye(), eye, 2e-3, "the eye stays where it was flown");
    assert_at(r.target.focus, along(eye, fwd(15.0, 45.0), 20.0), 2e-3, "focus 20 out along the look");
}

#[test]
fn the_clearance_s_lift_carries_across_both_switches() {
    // Flat ground at 270 under an eye at about 272: CAM-COLLIDE lifts the drawn eye to keep
    // its clearance, as an offset on the eased camera. The switch must not drop that offset
    // (the drawn eye would sink by it on the next frame: the picture moves).
    const CLEAR: Collide = Collide::Clear { clearance: clear::EYE_CLEARANCE };
    let ground = |_: i32, _: i32| Some(270.0);
    let mut r = orbit_at(300.0);
    for _ in 0..240 {
        r.advance_over(DT, WIDTH, CLEAR, ground);
    }
    let lift = r.clearance_offset();
    assert!(lift[1] > 0.5, "set-up: the eye is held up, offset {lift:?}");
    let before = r.camera();
    assert!(r.set_drone(true));
    assert_eq!(r.clearance_offset(), lift, "entering keeps the offset");
    assert_at(r.camera().eye(), before.eye(), 2e-3, "drawn eye on entering");
    r.advance_over(DT, WIDTH, CLEAR, ground);
    assert_at(r.camera().eye(), before.eye(), 2e-2, "drawn eye a frame into the flight");
    let flying = r.camera();
    let held = r.clearance_offset();
    assert!(r.set_drone(false));
    assert_eq!(r.clearance_offset(), held, "leaving keeps the offset");
    assert_at(r.camera().eye(), flying.eye(), 2e-3, "drawn eye on leaving");
    assert_near(focus_depth(&r.camera()), 300.0, 1e-2, "drawn depth on leaving");
    r.advance_over(DT, WIDTH, CLEAR, ground);
    assert_at(r.camera().eye(), flying.eye(), 2e-2, "drawn eye a frame after leaving");
}

#[test]
fn leaving_on_a_torus_with_a_zoom_past_its_limit_stays_finite_and_on_the_world() {
    // A torus 512 round and 128 high, its zoom limit set here (not the config's): no limit at
    // or under 32 degrees, a fixed one (about 500 voxels: a 473-voxel haze radius over the
    // steep corner slope, less the focus's height) at 73 and steeper.
    let mut p = world(512, 128, 512, true);
    p.horizon.end = cubarium_gpu::wgpu_backend::render_core::horizon::LandEnd::Today;
    p.torus_haze_start_worlds = 1.1;
    p.torus_zoom_low_pitch_deg = 32.0;
    p.torus_zoom_steep_pitch_deg = 73.0;
    p.torus_zoom_haze_fraction = 0.84;
    let size = (1600, 900);
    let wraps = Wraps::of(512, 512, true);
    let frame = |r: &mut FreeRig| {
        r.advance_over_torus(DT, wraps, Collide::Off, |_, _| None, size, &p);
    };
    let ceiling = |c: &CoreCamera| c.torus_zoom_max(size, 512.0, haze_start_worlds(&p), p.torus_zoom_low_pitch_deg,
        p.torus_zoom_steep_pitch_deg, p.torus_zoom_haze_fraction);
    // A shallow orbit 1000 out (allowed under 32 degrees).
    let mut r = FreeRig::new(CoreCamera::perspective([256.0, 0.0, 256.0], 0.0, 20.0, FOV_Y_DEG, 1000.0));
    r.ease_s = 0.1;
    for _ in 0..240 {
        frame(&mut r);
    }
    assert_near(r.current.zoom, 1000.0, 1e-2, "set-up: the shallow orbit keeps 1000");
    // A long flight across both laps, then a look steeply down: 1000 is past the limit there.
    // Level first, then 40 legs of 30 ahead, 15 right and 5 down: the eye from about 342 to
    // about 142 high, over a thousand voxels on (both laps crossed).
    assert!(r.set_drone(true));
    r.drone_turn(0.0, -20.0, false);
    for _ in 0..40 {
        r.drone_fly(15.0, -5.0, 30.0, None);
        frame(&mut r);
    }
    r.drone_turn(0.0, 75.0, false);
    for _ in 0..240 {
        frame(&mut r);
    }
    assert_near(r.current.pitch_deg, 75.0, 1e-2, "set-up: looking steeply down");
    let flown = r.camera();
    assert!(flown.eye().iter().chain(&flown.focus).all(|v| v.is_finite()), "flying: finite {flown:?}");
    assert!(1000.0 > ceiling(&r.current), "set-up: 1000 is past the steep limit {}", ceiling(&r.current));
    let eye = r.current.eye();
    assert!(r.set_drone(false));
    eprintln!("left at eye {eye:?}: target {:?}", r.target);
    for _ in 0..240 {
        frame(&mut r);
    }
    let c = r.current;
    eprintln!("settled: eye {:?} focus {:?} zoom {} pitch {} ceiling {}", c.eye(), c.focus, c.zoom, c.pitch_deg, ceiling(&c));
    assert!(c.eye().iter().chain(&c.focus).chain([&c.zoom, &c.yaw_deg, &c.pitch_deg]).all(|v| v.is_finite()),
        "settled camera finite: {c:?}");
    assert!(c.zoom <= ceiling(&c) + 0.01, "the limit holds after leaving: {} vs {}", c.zoom, ceiling(&c));
    assert!((0.0..512.0).contains(&c.focus[0]) && (0.0..512.0).contains(&c.focus[2]), "focus on the first lap: {:?}", c.focus);
    // Found failing (DRONE-ZOOM): left looking 75 degrees down from 142 high, the focus goes
    // 1000 out along the look, 824 under the floor; the torus limit then pulls the zoom to
    // about 500 about that focus and the eye sinks to about -340, under the world.
    assert!(c.eye()[1] >= 0.0, "the eye above the world's floor: {:?} (left at {eye:?})", c.eye());
    assert!((0.0..=128.0).contains(&c.focus[1]), "focus within the world's height: {:?}", c.focus);
}
