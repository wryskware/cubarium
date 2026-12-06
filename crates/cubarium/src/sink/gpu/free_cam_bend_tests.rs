//! HORIZON-CURVE: the camera's ground-holding gestures follow the curve. Under a bend the land
//! past the play area is drawn lower than it is, and the bend is measured from the focus, which
//! these gestures move. Each test takes a point far out (where the drop is tens of voxels),
//! does the gesture, and asks where that point is DRAWN afterwards (the view under the bend
//! measured from the new focus, `CoreView::project_drawn`). Each also checks that the flat
//! rule would have missed by pixels, so the tests can tell the two apart.

use super::*;
use cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN;

const SIZE: (u32, u32) = (800, 600);
/// R 1024 (a 512 map's `curve`), play area 128 round the focus.
const SHAPE: Bend = Bend { at: [0.0, 0.0], k: 0.5 / 1024.0, flat: 128.0 };
const LEVEL: f32 = 10.0;

fn wraps() -> Wraps {
    Wraps::of(1 << 14, 1 << 14, true)
}

/// A look along +z over level 10, 20 degrees down from 300 back: row 160 of 600 meets the
/// drawn ground about 255 voxels past the focus, drawn 8 lower (worked by hand from the law;
/// rows above about 150 see past the curved horizon).
fn camera() -> CoreCamera {
    CoreCamera::perspective([0.0, LEVEL, 0.0], 0.0, 20.0, FOV_Y_DEG, 300.0)
}

/// Where `cam` draws world point `p`, picture pixels.
fn drawn_at(cam: &CoreCamera, p: [f32; 3]) -> [f32; 2] {
    let view = cam.view(SIZE).with_bend(SHAPE.centred([cam.focus[0], cam.focus[2]]));
    let s = view.project_drawn(p, SIZE).expect("in front");
    [s[0], s[1]]
}

/// The world point of level 10 drawn under pixel `q` of `cam`.
fn ground_under(cam: &CoreCamera, q: [f32; 2]) -> [f32; 3] {
    cam.level_point_bent(q, SIZE, LEVEL, SHAPE.centred([cam.focus[0], cam.focus[2]])).expect("the ground is drawn there")
}

fn far(cam: &CoreCamera, p: [f32; 3]) -> f32 {
    SHAPE.centred([cam.focus[0], cam.focus[2]]).drop_at(p)
}

fn miss(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[test]
fn a_pan_drag_keeps_the_far_point_pressed_on_drawn_under_the_cursor() {
    let mut r = FreeRig::new(camera());
    r.bend = SHAPE;
    let press = [400.0, 160.0];
    let p = ground_under(&r.target, press);
    assert!(far(&r.target, p) > 5.0, "the press is far out, where the land is drawn {} lower", far(&r.target, p));
    r.pan_grab_from(r.target, press, Some(p), SIZE, wraps());
    let mut flat = r.target;
    for q in [[430.0, 165.0], [380.0, 158.0], [400.0, 162.0]] {
        r.pan_to(q, SIZE);
        let at = drawn_at(&r.target, p);
        assert!(miss(at, q) < 0.5, "cursor {q:?}: the point is drawn at {at:?}");
        assert!(flat.hold_under(p, q, SIZE));
    }
    // The flat rule puts the point's own place, not its drawn place, under the cursor.
    assert!(miss(drawn_at(&flat, p), [400.0, 162.0]) > 2.0, "the flat rule must miss: {:?}", drawn_at(&flat, p));
}

#[test]
fn a_sky_press_holds_the_focus_level_drawn_under_it() {
    let mut r = FreeRig::new(camera());
    r.bend = SHAPE;
    let press = [400.0, 160.0];
    r.pan_grab_from(r.target, press, None, SIZE, wraps());
    let p = r.pan_point().expect("the press ray meets the drawn level");
    assert!(far(&r.target, p) > 5.0);
    assert!(miss(drawn_at(&r.target, p), press) < 0.5, "held where it is drawn: {:?}", drawn_at(&r.target, p));
    assert!((p[1] - LEVEL).abs() < 1e-3, "on the focus's level: {p:?}");
}

#[test]
fn an_orbit_tilt_about_a_far_pivot_keeps_its_pixel() {
    let mut r = FreeRig::new(camera());
    r.bend = SHAPE;
    let press = [400.0, 160.0];
    let p = ground_under(&r.target, press);
    assert!(far(&r.target, p) > 5.0);
    let drawn = SHAPE.centred([0.0, 0.0]).bent(p);
    r.grab(Some(drawn), wraps());
    for (dyaw, dpitch) in [(0.0, 25.0), (10.0, 0.0), (-5.0, -10.0)] {
        r.drag_orbit(dyaw, dpitch);
        let at = drawn_at(&r.target, p);
        assert!(miss(at, press) < 0.5, "after ({dyaw}, {dpitch}): drawn at {at:?}");
    }
    // A tilt about the drawn pivot alone, without following the drop, drifts.
    let mut plain = camera();
    // (A 25-degree tilt brings the focus about 27 voxels nearer the pivot: its drop falls by
    // about 3 voxels, some 5 pixels there.)
    plain.orbit_about_within(drawn, 0.0, 25.0, -10.0);
    assert!(miss(drawn_at(&plain, p), press) > 2.0, "the uncorrected tilt must drift: {:?}", drawn_at(&plain, p));
}

#[test]
fn a_wheel_notch_on_far_ground_makes_its_world_point_the_focus() {
    // The focus 67 over the ground, 15 degrees down: the middle ray passes it and comes down
    // about 250 voxels further on, where the ground is drawn some 7 lower.
    let shown = CoreCamera::perspective([0.0, LEVEL + 67.0, 0.0], 0.0, 15.0, FOV_Y_DEG, 100.0);
    let (o, d, reach) = shown.ray([SIZE.0 as f32 * 0.5, SIZE.1 as f32 * 0.5], SIZE);
    let bend = SHAPE.centred([0.0, 0.0]);
    let t = bend.ray_meets_level(o, d, LEVEL, 0.0, reach).expect("the middle shows the drawn ground");
    let world = bend.unbent([o[0] + d[0] * t, o[1] + d[1] * t, o[2] + d[2] * t]);
    assert!(bend.drop_at(world) > 5.0, "far out: {world:?}");
    let mut r = FreeRig::new(shown);
    r.bend = SHAPE;
    r.zoom_to_ground_near(shown, t, 1.0, wraps(), ZOOM_MIN);
    let f = r.target.focus;
    assert!((0..3).all(|i| (f[i] - world[i]).abs() < 1e-2), "the focus {f:?} is the world point {world:?}");
    let mid = [SIZE.0 as f32 * 0.5, SIZE.1 as f32 * 0.5];
    assert!(miss(drawn_at(&r.target, world), mid) < 0.5, "and it keeps the middle");
}
