//! CAM (Wrysk, 2026-12-01: "panning should feel 1:1 with the mouse movement at all zoom
//! levels"): how far the ground under the cursor moves on the picture for a drag, and the
//! ground at the picture's middle for the keys.
use super::{CoreCamera, Vec3, first_solid};

const SIZE: (u32, u32) = (1920, 1080);

/// Where the ray through picture point `q` of `cam` meets the level ground `y = ground`
/// (`None`: it never does, ahead of it).
fn ground_at(cam: &CoreCamera, q: [f32; 2], ground: f32) -> Option<Vec3> {
    let (o, d) = cam.view(SIZE).rays.at(q);
    if d[1].abs() < 1e-6 {
        return None;
    }
    let t = (ground - o[1]) / d[1];
    (t > 0.0).then(|| [o[0] + d[0] * t, ground, o[2] + d[2] * t])
}

fn cams(zoom: f32, pitch: f32, focus_y: f32) -> [(&'static str, CoreCamera); 2] {
    [
        ("persp", CoreCamera::perspective([200.0, focus_y, 200.0], 30.0, pitch, 35.0, zoom)),
        ("ortho", CoreCamera::orthographic([200.0, focus_y, 200.0], 30.0, pitch, zoom)),
    ]
}

/// The picture distance the ground point under `q0` moved, over the cursor's `n` pixels,
/// along the drag (`axis` 0 across, 1 down), after `pan` moved the camera.
fn drag_ratio(cam: &CoreCamera, q0: [f32; 2], axis: usize, n: f32, pan: impl Fn(&mut CoreCamera, [f32; 2])) -> Option<f32> {
    let p = ground_at(cam, q0, 0.0)?;
    // Only ground the picture draws (within its reach).
    let (o, _, reach) = cam.ray(q0, SIZE);
    if (0..3).map(|i| (p[i] - o[i]).powi(2)).sum::<f32>().sqrt() > reach {
        return None;
    }
    let mut d = [0.0; 2];
    d[axis] = n;
    let mut moved = *cam;
    pan(&mut moved, d);
    let a = cam.view(SIZE).project(p, SIZE)?;
    let b = moved.view(SIZE).project(p, SIZE)?;
    Some((b[axis] - a[axis]) / n)
}

/// Today's measurement (CAM step 1), printed: run with `--ignored --nocapture`.
#[test]
#[ignore]
fn measure_pan_ratios() {
    let size = SIZE;
    for focus_y in [0.0f32, 30.0, -10.0] {
        for pitch in [10.0f32, 35.0, 60.0, 90.0] {
            for zoom in [4.0f32, 16.0, 64.0, 256.0, 1024.0, 4096.0] {
                for (name, cam) in cams(zoom, pitch, focus_y) {
                    if cam.eye()[1] <= 0.5 && name == "persp" {
                        continue;
                    }
                    let today = |c: &mut CoreCamera, d: [f32; 2]| c.pan_pixels(d[0], d[1], size);
                    let mut row = format!("focus_y {focus_y:>5} pitch {pitch:>4} zoom {zoom:>6} {name}: drag");
                    for q in [[960.0, 540.0], [960.0, 270.0], [960.0, 810.0]] {
                        let x = drag_ratio(&cam, q, 0, 100.0, today);
                        let y = drag_ratio(&cam, q, 1, 100.0, today);
                        row += &format!(" q{:>4}: x {} y {}", q[1], fmt(x), fmt(y));
                    }
                    // Keys: 0.01 picture heights right; the middle ground's picture move.
                    let mid = ground_at(&cam, [960.0, 540.0], 0.0);
                    let mut moved = cam;
                    moved.pan(0.01 * cam.picture_height(), 0.0);
                    let key = mid.and_then(|p| {
                        let a = cam.view(size).project(p, size)?;
                        let b = moved.view(size).project(p, size)?;
                        Some((a[0] - b[0]) / size.1 as f32 / 0.01)
                    });
                    row += &format!(" | keys {}", fmt(key));
                    // CAM's: the drag holds the point pressed on; the keys scale at the middle's ground.
                    let held = |c: &mut CoreCamera, q0: [f32; 2], d: [f32; 2]| {
                        if let Some(p) = ground_at(c, q0, 0.0) {
                            c.hold_under(p, [q0[0] + d[0], q0[1] + d[1]], size);
                        }
                    };
                    row += " || after: drag";
                    for q in [[960.0, 540.0], [960.0, 270.0], [960.0, 810.0]] {
                        let x = drag_ratio(&cam, q, 0, 100.0, |c, d| held(c, q, d));
                        let y = drag_ratio(&cam, q, 1, 100.0, |c, d| held(c, q, d));
                        row += &format!(" q{:>4}: x {} y {}", q[1], fmt(x), fmt(y));
                    }
                    let key = mid.and_then(|p| {
                        let depth = middle_depth(&cam, 0.0)?;
                        let mut moved = cam;
                        moved.pan(0.01 * cam.picture_height_at(depth), 0.0);
                        let a = cam.view(size).project(p, size)?;
                        let b = moved.view(size).project(p, size)?;
                        Some((a[0] - b[0]) / size.1 as f32 / 0.01)
                    });
                    row += &format!(" | keys {}", fmt(key));
                    println!("{row}");
                }
            }
        }
    }
}

fn fmt(v: Option<f32>) -> String {
    v.map_or("  n/a".into(), |v| format!("{v:5.2}"))
}

/// The view depth of the level ground `y = ground` at the picture's middle, as the app marches
/// it ([`first_solid`] through a world whose cells under `ground` are solid).
fn middle_depth(cam: &CoreCamera, ground: f32) -> Option<f32> {
    let (o, d, reach) = cam.ray([SIZE.0 as f32 * 0.5, SIZE.1 as f32 * 0.5], SIZE);
    // A world 64 levels tall standing on level -100, its ground `ground` high.
    let lift = 100.0;
    let o = [o[0], o[1] + lift, o[2]];
    first_solid(o, d, reach, 200, |_, y, _| (y as f32) < ground + lift).0
}

/// Every camera the drag is checked at: perspective and orthographic, near and far, low and
/// steep, the focus on the ground (y 0), well above it and under it.
fn every_camera() -> Vec<CoreCamera> {
    let mut out = Vec::new();
    for focus_y in [0.0f32, 30.0, -10.0] {
        for pitch in [10.0f32, 35.0, 60.0, 90.0] {
            for zoom in [4.0f32, 16.0, 64.0, 512.0, 4096.0] {
                for (name, cam) in cams(zoom, pitch, focus_y) {
                    // A perspective eye under the ground sees none of it.
                    if name == "persp" && cam.eye()[1] <= 0.5 {
                        continue;
                    }
                    out.push(cam);
                }
            }
        }
    }
    out
}

#[test]
fn a_drag_keeps_the_ground_pressed_on_under_the_cursor() {
    // Wrysk: "panning should feel 1:1 with the mouse movement at all zoom levels". Pressed on
    // the ground at q0 and dragged to q1, the ground point pressed on lands at q1.
    let mut checked = 0;
    for cam in every_camera() {
        for (q0, q1) in [([960.0, 540.0], [1160.0, 420.0]), ([500.0, 300.0], [700.0, 380.0]), ([1500.0, 900.0], [1300.0, 700.0])] {
            let Some(p) = ground_at(&cam, q0, 0.0) else { continue };
            // Ground the drag can reach: q1's ray comes down to the ground too, within the
            // distance the picture draws (past it, nothing is shown there to hold).
            let (o, _, reach) = cam.ray(q1, SIZE);
            let drawn = |g: Vec3| (0..3).map(|i| (g[i] - o[i]).powi(2)).sum::<f32>().sqrt() <= reach;
            if !ground_at(&cam, q1, 0.0).is_some_and(drawn) {
                continue;
            }
            let mut moved = cam;
            assert!(moved.hold_under(p, q1, SIZE), "{cam:?}: no move for {q0:?} -> {q1:?}");
            let at = moved.view(SIZE).project(p, SIZE).unwrap();
            // A thousandth of the picture: f32 rounding over a few thousand voxels.
            let tol = 1.0 + 1e-3 * SIZE.0 as f32;
            assert!((at[0] - q1[0]).abs() < tol && (at[1] - q1[1]).abs() < tol, "{cam:?}: pressed at {q0:?}, dragged to {q1:?}, the ground landed at {at:?}");
            // Only the focus moves, over its own level.
            assert_eq!((moved.focus[1], moved.yaw_deg, moved.pitch_deg, moved.zoom), (cam.focus[1], cam.yaw_deg, cam.pitch_deg, cam.zoom));
            checked += 1;
        }
    }
    assert!(checked > 100, "only {checked} drags checked");
}

#[test]
fn a_drag_follows_a_point_off_the_focus_level_too() {
    // A hilltop 40 above a focus on the ground, and a pit 20 under it: the point pressed on
    // stays under the cursor whatever its height.
    for cam in [CoreCamera::perspective([0.0, 0.0, 0.0], 70.0, 40.0, 35.0, 120.0), CoreCamera::orthographic([0.0, 0.0, 0.0], 70.0, 40.0, 120.0)] {
        for level in [40.0, -20.0] {
            let q0 = [800.0, 500.0];
            let p = ground_at(&cam, q0, level).unwrap();
            let mut moved = cam;
            assert!(moved.hold_under(p, [1000.0, 650.0], SIZE));
            let at = moved.view(SIZE).project(p, SIZE).unwrap();
            assert!((at[0] - 1000.0).abs() < 0.5 && (at[1] - 650.0).abs() < 0.5, "{at:?}");
        }
    }
}

#[test]
fn a_drag_past_the_horizon_leaves_the_camera() {
    // Low and near, the top of the picture looks above the horizon: ground pressed on cannot
    // come under a cursor there, and the camera stays.
    let cam = CoreCamera::perspective([0.0, 0.0, 0.0], 0.0, 5.0, 35.0, 30.0);
    let p = ground_at(&cam, [960.0, 900.0], 0.0).unwrap();
    let mut moved = cam;
    assert!(!moved.hold_under(p, [960.0, 10.0], SIZE));
    assert_eq!(moved, cam);
}

#[test]
fn the_keys_cross_the_middle_ground_at_one_rate_at_every_zoom() {
    // 0.01 picture heights of pan move the ground at the picture's middle 0.01 picture heights
    // across the picture, the focus on the ground or off it, near or far.
    for cam in every_camera() {
        let Some(p) = ground_at(&cam, [960.0, 540.0], 0.0) else { continue };
        let Some(depth) = middle_depth(&cam, 0.0) else { continue };
        let mut moved = cam;
        moved.pan(0.01 * cam.picture_height_at(depth), 0.0);
        let (a, b) = (cam.view(SIZE).project(p, SIZE).unwrap(), moved.view(SIZE).project(p, SIZE).unwrap());
        let across = (a[0] - b[0]) / SIZE.1 as f32;
        assert!((across - 0.01).abs() < 2e-4, "{cam:?}: the middle ground crossed {across} picture heights");
    }
}

#[test]
fn the_cell_walk_meets_the_first_solid_cell() {
    // Ground: every cell under level 10. Straight down from 50: 40 to the ground.
    let ground = |_: i32, y: i32, _: i32| y < 10;
    let (t, _) = first_solid([3.5, 50.0, 3.5], [0.0, -1.0, 0.0], 1000.0, 64, ground);
    assert!((t.unwrap() - 40.0).abs() < 1e-4, "{t:?}");
    // At 45 degrees down: 40 down is 40 along too.
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let (t, _) = first_solid([3.5, 50.0, 3.5], [s, -s, 0.0], 1000.0, 64, ground);
    assert!((t.unwrap() - 40.0 * std::f32::consts::SQRT_2).abs() < 1e-3, "{t:?}");
    // A wall at x = 5 (every level under 30), met level at height 20 from x 0.5: 4.5 along.
    let wall = |x: i32, y: i32, _: i32| y < 10 || (x == 5 && y < 30);
    let (t, _) = first_solid([0.5, 20.0, 0.5], [1.0, 0.0, 0.0], 1000.0, 64, wall);
    assert!((t.unwrap() - 4.5).abs() < 1e-4, "{t:?}");
    // From above the world, entering at its top: the top level is walked, not skipped.
    let roof = |_: i32, y: i32, _: i32| y == 63;
    let (t, _) = first_solid([0.5, 100.0, 0.5], [0.0, -1.0, 0.0], 1000.0, 64, roof);
    assert!((t.unwrap() - 36.0).abs() < 1e-4, "{t:?}");
    // Nothing solid: the floor under level 0 is the ground; looking up, nothing; out of reach,
    // nothing.
    let air = |_: i32, _: i32, _: i32| false;
    assert!((first_solid([0.5, 20.0, 0.5], [0.0, -1.0, 0.0], 1000.0, 64, air).0.unwrap() - 20.0).abs() < 1e-4);
    assert_eq!(first_solid([0.5, 20.0, 0.5], [0.0, 1.0, 0.0], 1000.0, 64, ground).0, None);
    assert_eq!(first_solid([3.5, 50.0, 3.5], [0.0, -1.0, 0.0], 30.0, 64, ground).0, None);
}

#[test]
fn the_cell_walk_visits_one_cell_a_step() {
    // Straight down 40 levels to the ground: about 41 cells, not a sample every fraction.
    let (_, visited) = first_solid([3.5, 50.0, 3.5], [0.0, -1.0, 0.0], 1000.0, 64, |_, y, _| y < 10);
    assert!(visited <= 42, "{visited} cells for a 40-level fall");
}
