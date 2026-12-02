//! CAM-ZOOM, the independent pass, pure camera maths (Wrysk, 2026-12-02: "yah do 2 and 3").
//! Expectations come from the requirement and hand-worked geometry, not from the code:
//! - Part A: bringing the focus onto the ground seen at the middle of the picture moves
//!   nothing on the picture: the eye and every sightline stay, only the focus slides along
//!   the middle ray to the measured distance (`refocus`).
//! - Part B: the opening view of a wrapping world draws no part of it twice. With yaw 0 the
//!   picture's rows meet the ground plane y = 0 in lines of constant z, widest at the top
//!   row. So the picture's corner rays, projected onto y = 0 here, give the visible ground's
//!   x-span (two copies of a point a lap apart in x need a row at least a lap wide) and its
//!   z-span (copies a lap apart in z need the span to reach a lap). Higher levels have
//!   narrower, shorter sections, so y = 0 is the binding level. On a ring z has walls: only
//!   the strip z in [0, depth] is world, so the widest drawn world row is at
//!   z = min(top row, depth).
use cubarium_gpu::wgpu_backend::render_core::camera::{CoreCamera, Vec3, ZOOM_MIN};

const FOV: f32 = 35.0;
const SIZES: [(u32, u32); 4] = [(1920, 1080), (2560, 1440), (3840, 2160), (900, 1200)];
/// Opening tilts: today's elevation is atan(rise / s) (rise/s = 1/2 gives 26.57); every one
/// keeps the picture's top edge below the horizon at this field of view.
const TILTS: [f32; 3] = [26.57, 40.0, 62.0];

fn ground_hit(cam: &CoreCamera, q: [f32; 2], size: (u32, u32)) -> Vec3 {
    let (o, d, _) = cam.ray(q, size);
    assert!(d[1] < 0.0, "{cam:?}: the ray through {q:?} must come down to the ground");
    let t = -o[1] / d[1];
    [o[0] + t * d[0], 0.0, o[2] + t * d[2]]
}

/// The x-span of the ground the picture's row `v` sees, and that row's z.
fn row_span(cam: &CoreCamera, v: f32, size: (u32, u32)) -> (f32, f32) {
    let (l, r) = (ground_hit(cam, [0.0, v], size), ground_hit(cam, [size.0 as f32, v], size));
    assert!((l[2] - r[2]).abs() < 1e-2 * l[2].abs().max(1.0), "a row of a yaw-0 picture meets the ground at one z: {l:?} {r:?}");
    (r[0] - l[0], 0.5 * (l[2] + r[2]))
}

/// The visible ground's largest x-span (at the top row) and its z-span (bottom row to top).
fn torus_spans(cam: &CoreCamera, size: (u32, u32)) -> (f32, f32) {
    let h = size.1 as f32;
    let (top_w, top_z) = row_span(cam, 0.0, size);
    let (bottom_w, bottom_z) = row_span(cam, h, size);
    // The middle column's edge rays too: a picture whose rows were not level would show here.
    let mid_top = ground_hit(cam, [0.5 * size.0 as f32, 0.0], size);
    let mid_bottom = ground_hit(cam, [0.5 * size.0 as f32, h], size);
    assert!((mid_top[2] - top_z).abs() < 1e-2 * top_z.abs().max(1.0) && (mid_bottom[2] - bottom_z).abs() < 1e-2 * bottom_z.abs().max(1.0));
    (top_w.max(bottom_w), top_z - bottom_z)
}

/// A ring's widest drawn world row: at the top row, or at the back wall z = depth where the
/// top row looks past it (found by bisecting the rows; ground z falls as the row goes down).
fn ring_span(cam: &CoreCamera, size: (u32, u32), depth: f32) -> f32 {
    let (top_w, top_z) = row_span(cam, 0.0, size);
    if top_z <= depth {
        return top_w;
    }
    let (_, bottom_z) = row_span(cam, size.1 as f32, size);
    assert!(bottom_z < depth, "{cam:?}: the strip must be in the picture");
    let (mut lo, mut hi) = (0.0f32, size.1 as f32);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if row_span(cam, mid, size).1 > depth { lo = mid } else { hi = mid }
    }
    row_span(cam, 0.5 * (lo + hi), size).0
}

/// Spans may exceed a lap only by f32 rounding of rays a few thousand voxels long.
const OVER: f32 = 1e-3;
/// "As much of one copy as that allows": the binding span reaches its lap to within 1 %,
/// room for a small safety margin but not for a framing needlessly closer.
const REACH: f32 = 0.99;

fn unframed(focus: Vec3, tilt: f32, across: f32, size: (u32, u32)) -> CoreCamera {
    CoreCamera::framing(focus, 0.0, tilt, FOV, across, size)
}

fn assert_only_distance_changed(before: &CoreCamera, after: &CoreCamera) {
    assert_eq!((after.focus, after.yaw_deg, after.pitch_deg, after.projection, after.slice),
        (before.focus, before.yaw_deg, before.pitch_deg, before.projection, before.slice),
        "framing keeps focus, turn, tilt and lens (centred as today); only the distance changes");
    assert!(after.zoom <= before.zoom, "framing only ever comes closer: {} -> {}", before.zoom, after.zoom);
}

#[test]
fn camera_torus_opening_draws_one_lap_and_reaches_it() {
    // Square (the owner's world is 512 x 512),
    // wide and deep tori: each limit gets to bind.
    let mut skipped = 0;
    // A focus height in proportion to the world's smaller side (the owner's: 63 on 512).
    for (w, d, focus_y) in [(512u32, 512u32, 63.0f32), (512, 128, 12.0), (128, 512, 12.0)] {
        for size in SIZES {
            for tilt in TILTS {
                let before = unframed([w as f32 * 0.5, focus_y, d as f32 * 0.5], tilt, 2.5 * w.max(d) as f32, size);
                let (bw, bd) = torus_spans(&before, size);
                assert!(bw > w as f32 || bd > d as f32, "fixture: the unframed view must show the world twice");
                // With the focus high over the floor at a low tilt, even the closest zoom can
                // see more than a lap: distance alone cannot meet the requirement there (it
                // says to stop and show pictures, not what the code should do). Skip those.
                let closest = CoreCamera { zoom: ZOOM_MIN, ..before };
                let (cw, cd) = torus_spans(&closest, size);
                if cw > w as f32 || cd > d as f32 {
                    eprintln!("infeasible by distance: torus {w}x{d} at {size:?}, tilt {tilt}: closest spans x {cw} z {cd}");
                    skipped += 1;
                    continue;
                }
                let mut after = before;
                after.frame_one_lap(size, w, d, true);
                assert_only_distance_changed(&before, &after);
                let (sw, sd) = torus_spans(&after, size);
                let case = format!("torus {w}x{d} at {size:?}, tilt {tilt}: zoom {} -> {}, spans x {sw} z {sd}", before.zoom, after.zoom);
                assert!(sw <= w as f32 * (1.0 + OVER), "x drawn twice: {case}");
                assert!(sd <= d as f32 * (1.0 + OVER), "z drawn twice (a torus also wraps in depth): {case}");
                assert!((sw / w as f32).max(sd / d as f32) >= REACH, "needlessly close: {case}");
            }
        }
    }
    // 3 worlds x 4 sizes x 3 tilts = 36 cases; most must be checked, not skipped.
    assert!(skipped <= 6, "{skipped} of 36 cases infeasible: the fixture lost its coverage");
}

#[test]
fn camera_ring_opening_draws_one_lap_across_and_ignores_depth() {
    // The app's ring (256 x 48: the strip ends at its back wall long before the top row's
    // ground) and a deep ring (the top row's ground inside the strip).
    for (w, d) in [(256u32, 48u32), (1000, 2000)] {
        for size in SIZES {
            for tilt in TILTS {
                let before = unframed([w as f32 * 0.5, 10.0, d as f32 * 0.5], tilt, 2.5 * w as f32, size);
                assert!(ring_span(&before, size, d as f32) > w as f32, "fixture: the unframed ring shows twice");
                let mut after = before;
                after.frame_one_lap(size, w, d, false);
                assert_only_distance_changed(&before, &after);
                let span = ring_span(&after, size, d as f32);
                let (_, top_z) = row_span(&after, 0.0, size);
                let (_, bottom_z) = row_span(&after, size.1 as f32, size);
                let case = format!("ring {w}x{d} at {size:?}, tilt {tilt}: zoom {} -> {}, span {span}, ground z {bottom_z}..{top_z}", before.zoom, after.zoom);
                assert!(span <= w as f32 * (1.0 + OVER), "x drawn twice: {case}");
                assert!(span >= REACH * w as f32, "needlessly close (a ring's z has walls and never wraps): {case}");
            }
        }
    }
}

#[test]
fn camera_refocus_keeps_the_eye_and_every_sightline() {
    let size = (1280, 720);
    let probes = [[0.0, 0.0], [1280.0, 0.0], [0.0, 720.0], [1280.0, 720.0], [640.0, 360.0], [217.0, 611.0]];
    let ground = 8.0;
    // Focus hanging above the ground, below it (inside a hill), and on it.
    for focus_y in [ground + 30.0, ground - 6.0, ground] {
        for pitch in [7.0, 35.0, 71.0, 90.0] {
            for yaw in [0.0, 37.0, 200.0] {
                for zoom in [5.0, 60.0, 700.0] {
                    let before = CoreCamera::perspective([40.0, focus_y, -12.0], yaw, pitch, FOV, zoom);
                    let eye = before.eye();
                    let (s, c) = pitch.to_radians().sin_cos();
                    // The middle ray goes down at the tilt: it meets y = ground after
                    // (eye height over ground) / sin(tilt).
                    let t = (eye[1] - ground) / s;
                    if t <= 0.0 {
                        continue; // the eye itself is under the ground: no ground ahead
                    }
                    let mut after = before;
                    after.refocus(t);
                    let case = format!("focus y {focus_y}, pitch {pitch}, yaw {yaw}, zoom {zoom}, ground at {t}");
                    let a = after.eye();
                    for i in 0..3 {
                        assert!((a[i] - eye[i]).abs() < 1e-3 * (1.0 + t), "the eye moved: {case}: {eye:?} -> {a:?}");
                    }
                    assert!((after.focus[1] - ground).abs() < 1e-3 * (1.0 + t), "focus not on the ground: {case}: {:?}", after.focus);
                    // Hand-worked: the ground point is the eye plus t along forward.
                    let y = yaw.to_radians();
                    let want = [eye[0] + t * y.sin() * c, ground, eye[2] + t * y.cos() * c];
                    for i in 0..3 {
                        assert!((after.focus[i] - want[i]).abs() < 1e-3 * (1.0 + t), "focus off the middle ray: {case}: {:?} vs {want:?}", after.focus);
                    }
                    assert_eq!((after.yaw_deg, after.pitch_deg), (before.yaw_deg, before.pitch_deg), "{case}");
                    assert!((after.zoom - t).abs() < 1e-3 * (1.0 + t), "zoom is the eye's distance to the new focus: {case}");
                    for q in probes {
                        let (o0, d0, _) = before.ray(q, size);
                        let (o1, d1, _) = after.ray(q, size);
                        for i in 0..3 {
                            assert!((o0[i] - o1[i]).abs() < 1e-3 * (1.0 + t) && (d0[i] - d1[i]).abs() < 1e-5, "sightline through {q:?} moved: {case}");
                        }
                    }
                }
            }
        }
    }
    // The measured ground can be nearer than the wheel's closest zoom: the eye still stays.
    let before = CoreCamera::perspective([0.0, 10.0, 0.0], 0.0, 90.0, FOV, 2.0 * ZOOM_MIN);
    let mut after = before;
    after.refocus(0.5 * ZOOM_MIN);
    let (e0, e1) = (before.eye(), after.eye());
    assert!((0..3).all(|i| (e0[i] - e1[i]).abs() < 1e-4), "refocus closer than ZOOM_MIN moved the eye: {e0:?} -> {e1:?}");
}
