//! CAM-COLLIDE: the eye's clearance and the rig that keeps the drawn camera to it. Worlds are
//! column tops built by hand; every expectation is worked from the geometry: the clearance is
//! the open box of half-size `C` round the eye, so over ground whose top face is at `g` the eye
//! may come down to `g + C`, and beside a wall whose face is at `x = w` out to `w - C`.
use super::clear::{Clearance, Columns, EYE_CLEARANCE as C, EyeTerrain};
use super::*;

/// Flat ground, top face y = 8.
fn flat(_x: i32, _z: i32) -> Option<f32> {
    Some(8.0)
}

/// Ground at 8, and a mesa 30 tall over x in 40..60, z in 0..64 (its west face at x = 40).
fn mesa(x: i32, z: i32) -> Option<f32> {
    Some(if (40..60).contains(&x) && (0..64).contains(&z) { 30.0 } else { 8.0 })
}

fn rule<'a>(t: &'a dyn EyeTerrain, top: i32) -> Clearance<'a> {
    Clearance::new(Some(t), C, top)
}

/// Every cell the box round `p` overlaps, one at a time (the reference the rule must agree with).
fn clear_by_cells(ground: &impl Fn(i32, i32) -> Option<f32>, p: [f32; 3], top: i32) -> bool {
    let lo = |v: f32| (v - C).floor() as i32;
    let hi = |v: f32| (v + C).ceil() as i32 - 1;
    for x in lo(p[0])..=hi(p[0]) {
        for z in lo(p[2])..=hi(p[2]) {
            for y in lo(p[1])..=hi(p[1]) {
                // Overlapping (by more than a hair) the cell's unit cube on every axis.
                let over = |c: i32, v: f32| (c as f32) < v + C - 1e-3 && (c + 1) as f32 > v - C + 1e-3;
                if !(over(x, p[0]) && over(y, p[1]) && over(z, p[2])) {
                    continue;
                }
                if y < 0 || (y < top && ground(x, z).is_some_and(|g| (y as f32) < g)) {
                    return false;
                }
            }
        }
    }
    true
}

#[test]
fn the_eye_clears_flat_ground_by_the_clearance_and_rises_to_it() {
    let t = Columns(flat);
    let r = rule(&t, 1000);
    assert!(r.clear([3.0, 8.0 + C, 3.0]), "flush on the ground's face is clear");
    assert!(!r.clear([3.0, 8.0 + C - 0.01, 3.0]), "a hundredth lower touches it");
    assert_eq!(r.rise([3.0, 2.0, 3.0]), 8.0 + C, "from inside the ground straight up to its face plus the clearance");
    assert_eq!(r.rise([3.0, 20.0, 3.0]), 20.0, "clear already: no rise");
    // Under level 0 is ground: with no terrain at all the eye stays C over level 0.
    let none = Clearance::new(None, C, 1000);
    assert_eq!(none.rise([0.0, -3.0, 0.0]), C);
}

#[test]
fn beside_a_cliff_the_eye_keeps_the_clearance_out_from_its_face_and_rises_over_its_top() {
    let t = Columns(mesa);
    let r = rule(&t, 1000);
    assert!(r.clear([40.0 - C, 12.0, 10.0]), "C out from the face");
    assert!(!r.clear([40.0 - C + 0.01, 12.0, 10.0]));
    assert_eq!(r.rise([40.0 - C + 0.5, 12.0, 10.0]), 30.0 + C, "nearer than C, over the top");
    assert!(r.clear([39.0, 30.0 + C, 10.0]) && !r.clear([39.0, 30.0 + C - 0.01, 10.0]));
}

#[test]
fn the_slicer_hides_what_it_cuts_from_the_rule() {
    let t = Columns(mesa);
    // Levels 12 and up hidden: the mesa above them no longer blocks, the ground still does.
    let cut = rule(&t, 12);
    assert!(cut.clear([45.0, 16.0, 10.0]), "inside the hidden part of the mesa");
    assert!(!rule(&t, 1000).clear([45.0, 16.0, 10.0]));
    assert!(!cut.clear([45.0, 15.9, 10.0]), "still C over the cut top, level 12");
}

#[test]
fn the_rule_agrees_with_every_cell_checked_one_by_one() {
    let ground = |x: i32, z: i32| -> Option<f32> {
        // A rough field: steps and pillars, hashed from the column.
        let h = (x.wrapping_mul(73) ^ z.wrapping_mul(151)).rem_euclid(23);
        Some(if h > 18 { 20.0 + h as f32 } else { (h / 3) as f32 })
    };
    let t = Columns(ground);
    let mut seed = 12345u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    for top in [1000, 15] {
        let r = rule(&t, top);
        for _ in 0..400 {
            let p = [next() * 40.0 - 20.0, next() * 50.0 - 2.0, next() * 40.0 - 20.0];
            assert_eq!(r.clear(p), clear_by_cells(&ground, p, top), "at {p:?}, top {top}");
            let up = r.rise(p);
            assert!(up >= p[1] && clear_by_cells(&ground, [p[0], up, p[2]], top), "rise at {p:?} to {up}");
            // The lowest: a hundredth lower (but not under where it started) is not clear.
            if up > p[1] + 0.02 {
                assert!(!clear_by_cells(&ground, [p[0], up - 0.01, p[2]], top), "rise at {p:?} to {up} is not the lowest");
            }
            // A sweep from a clear point ends clear, and passes through nothing on the way: every
            // point of its three straight legs is clear (checked a fiftieth of the way apart).
            let from = [p[0], up, p[2]];
            let to = [next() * 40.0 - 20.0, next() * 50.0 - 2.0, next() * 40.0 - 20.0];
            let end = r.sweep(from, to);
            assert!(clear_by_cells(&ground, end, top), "sweep {from:?} -> {to:?} ended at {end:?}");
            let corners = [from, [end[0], from[1], from[2]], [end[0], from[1], end[2]], end];
            for leg in corners.windows(2) {
                for i in 0..=50 {
                    let s = i as f32 / 50.0;
                    let q = std::array::from_fn(|k| leg[0][k] + (leg[1][k] - leg[0][k]) * s);
                    assert!(clear_by_cells(&ground, q, top), "sweep {from:?} -> {to:?} passed through {q:?}");
                }
            }
        }
    }
}

#[test]
fn a_sweep_into_a_wall_stops_at_its_face_and_climbs_by_as_much_as_it_was_stopped() {
    let t = Columns(mesa);
    let r = rule(&t, 1000);
    // From x 10 at the ground's clearance, asked 30 east: it goes 26 to C short of the face at
    // 40, and the 4 it was stopped it climbs.
    let end = r.sweep([10.0, 12.0, 10.0], [40.0, 12.0, 10.0]);
    assert!((end[0] - (40.0 - C)).abs() < 1e-4 && (end[1] - 16.0).abs() < 1e-4 && end[2] == 10.0, "{end:?}");
    // Asked down at the same time: it does not go down while it is stopped.
    let end = r.sweep([10.0, 12.0, 10.0], [40.0, 9.0, 10.0]);
    assert!((end[1] - 16.0).abs() < 1e-4, "{end:?}");
    // Over the top, it goes across.
    let end = r.sweep([30.0, 40.0, 10.0], [50.0, 40.0, 10.0]);
    assert_eq!(end, [50.0, 40.0, 10.0]);
    // Down onto the mesa it stops C over its top.
    let end = r.sweep([50.0, 40.0, 10.0], [50.0, 0.0, 10.0]);
    assert!((end[1] - (30.0 + C)).abs() < 1e-4, "{end:?}");
}

#[test]
fn reach_along_a_line_stops_where_the_box_first_touches() {
    let t = Columns(flat);
    let r = rule(&t, 1000);
    let straight = r.reach([5.0, 40.0, 5.0], [0.0, -1.0, 0.0], 100.0);
    assert!((straight - (40.0 - 8.0 - C)).abs() < 0.01, "{straight}");
    let s = 30f32.to_radians();
    let tilted = r.reach([5.0, 40.0, 5.0], [0.0, -s.sin(), s.cos()], 200.0);
    assert!((tilted - (40.0 - 8.0 - C) / s.sin()).abs() < 0.02, "{tilted}");
    assert_eq!(r.reach([5.0, 40.0, 5.0], [0.0, -1.0, 0.0], 10.0), 10.0, "short of the ground: the whole way");
    let t = Columns(mesa);
    let r = rule(&t, 1000);
    let level = r.reach([10.0, 12.0, 10.0], [1.0, 0.0, 0.0], 100.0);
    assert!((level - (40.0 - C - 10.0)).abs() < 0.01, "{level}");
}

// --- the rig -------------------------------------------------------------------------------

const FRAME: f32 = 1.0 / 60.0;
const SIZE: (u32, u32) = (800, 600);
const CLEAR: Collide = Collide::Clear { clearance: C };

fn cam(focus: [f32; 3], yaw: f32, pitch: f32, zoom: f32) -> CoreCamera {
    CoreCamera::perspective(focus, yaw, pitch, FOV_Y_DEG, zoom)
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|j| (a[j] - b[j]).powi(2)).sum::<f32>().sqrt()
}

/// Run `frames` frames over `ground` (x round a ring `lap` wide), checking each drawn eye
/// against the cells one by one, and that it never jumps: a frame moves the drawn eye at most
/// twice (a climb is as long as the move stopped) what the camera eased without the rule moves
/// its eye plus the ease's share of the way to the asked eye lifted clear (a voxel's more room
/// across: the most the rig holds it up by), and a hair for landing.
fn run_on(r: &mut FreeRig, ground: impl Fn(i32, i32) -> Option<f32> + Copy, frames: usize, lap: u32) -> Vec<[f32; 3]> {
    let k = 1.0 - (-FRAME / r.ease_s).exp();
    let mut eyes = vec![r.current.eye()];
    for i in 0..frames {
        let eye0 = r.current.eye();
        let top = r.target.slice.map_or(1000, |s| s + 1);
        let t = Columns(ground);
        let wide = Clearance { across: C + 1.0, ..Clearance::new(Some(&t), C, top) };
        let mut goal = r.target.eye();
        goal[1] = wide.rise(goal);
        let gap = dist(Wraps::from(lap).nearest(eye0, goal), eye0);
        // The camera eased without the rule: the drawn one less the offset, one frame on.
        let mut bare = *r;
        let off = r.clearance_offset();
        bare.current.focus = std::array::from_fn(|j| bare.current.focus[j] - off[j]);
        let bare0 = bare.current.eye();
        bare.advance(FRAME, lap);
        let bare_step = dist(Wraps::from(lap).nearest(bare0, bare.current.eye()), bare0);
        r.advance_over(FRAME, lap, CLEAR, ground);
        let e = r.current.eye();
        assert!(clear_by_cells(&ground, e, top), "frame {i}: the drawn eye {e:?} is nearer the terrain than {C}");
        let e_near = Wraps::from(lap).nearest(eye0, e);
        let step = (0..3).map(|j| (e_near[j] - eye0[j]).powi(2)).sum::<f32>().sqrt();
        // (A camera placed into the terrain rises out of it at once: the one jump.)
        if clear_by_cells(&ground, eye0, top) {
            let most = 2.0 * (bare_step + k * gap) + 0.05;
            assert!(step <= most, "frame {i}: the eye jumped {step} (at most {most}: eased {bare_step}, {gap} to go)");
        }
        eyes.push(e);
    }
    eyes
}

fn run(r: &mut FreeRig, ground: impl Fn(i32, i32) -> Option<f32> + Copy, frames: usize) -> Vec<[f32; 3]> {
    run_on(r, ground, frames, 1 << 14)
}

#[test]
fn panning_into_a_mesa_climbs_its_face_and_settles_on_top_keeping_the_asked_camera() {
    // Low over the ground west of the mesa, looking east; the eye 12 over the ground's face.
    let start = cam([30.0, 8.0, 20.0], 90.0, 20.0, 12.0 / 20f32.to_radians().sin());
    let mut r = FreeRig::new(start);
    run(&mut r, mesa, 5);
    assert_eq!(r.current, start, "clear: drawn as asked");
    // The asked camera pans 50 east: its eye ends inside the mesa (x 47, 10 under its top).
    r.target.pan(0.0, 50.0);
    let asked = r.target;
    assert!(!clear_by_cells(&mesa, asked.eye(), 1000), "fixture: the asked eye is in the mesa");
    let eyes = run(&mut r, mesa, 240);
    assert_eq!(r.target, asked, "the asked camera is kept");
    let e = r.current.eye();
    let want = asked.eye();
    assert!((e[0] - want[0]).abs() < 0.01 && (e[2] - want[2]).abs() < 0.01, "over the asked eye: {e:?} vs {want:?}");
    assert!((e[1] - (30.0 + C)).abs() < 0.01, "C over the mesa's top: {e:?}");
    assert_eq!((r.current.yaw_deg, r.current.pitch_deg, r.current.zoom), (asked.yaw_deg, asked.pitch_deg, asked.zoom));
    // Climbing, it never went back down nor back west: no shake.
    for w in eyes.windows(2) {
        assert!(w[1][1] >= w[0][1] - 1e-4 && w[1][0] >= w[0][0] - 1e-4, "{:?} -> {:?}", w[0], w[1]);
    }
    // Settled, it stays.
    let before = r.current;
    assert!(!r.advance_over(FRAME, 1 << 14, CLEAR, mesa), "settled on top: nothing moves");
    assert_eq!(r.current, before);
    // Panned back west off the mesa, it comes down and lands on the asked camera exactly.
    r.target.pan(0.0, -50.0);
    run(&mut r, mesa, 600);
    assert_eq!(r.current, r.target);
}

#[test]
fn tilting_an_orbit_down_near_the_ground_lifts_the_drawn_camera_straight_up_by_what_it_needs() {
    let start = cam([20.0, 8.0, 20.0], 30.0, 60.0, 10.0);
    let mut r = FreeRig::new(start);
    run(&mut r, flat, 5);
    assert_eq!(r.current, start);
    r.orbit(0.0, -55.0);
    let asked = r.target;
    assert_eq!(asked.pitch_deg, 5.0);
    let eyes = run(&mut r, flat, 300);
    let e = r.current.eye();
    let want = asked.eye();
    assert!(want[1] < 8.0 + C, "fixture: the asked eye {want:?} is nearer the ground than C");
    assert!((e[1] - (8.0 + C)).abs() < 1e-3 && (e[0] - want[0]).abs() < 1e-3 && (e[2] - want[2]).abs() < 1e-3, "{e:?} vs {want:?}");
    assert_eq!((r.current.yaw_deg, r.current.pitch_deg, r.current.zoom), (30.0, 5.0, 10.0), "turn, tilt and distance as asked");
    // The height never dipped under the clearance on the way, and never bounced.
    let lowest = eyes.iter().fold(f32::MAX, |m, e| m.min(e[1]));
    assert!(lowest >= 8.0 + C - 1e-3);
    // Tilted back up, the lift goes and the drawn camera lands on the asked one.
    r.orbit(0.0, 55.0);
    run(&mut r, flat, 600);
    assert_eq!(r.current, r.target);
}

#[test]
fn a_far_move_across_a_mesa_goes_over_it_not_through() {
    // Home or following: the asked camera jumps from west of the mesa to east of it, low.
    let start = cam([20.0, 8.0, 20.0], 90.0, 10.0, 30.0);
    let mut r = FreeRig::new(start);
    run(&mut r, mesa, 2);
    r.target.focus[0] = 100.0;
    let eyes = run(&mut r, mesa, 900);
    assert!(eyes.iter().any(|e| e[1] >= 30.0 + C - 1e-3), "it went over the top");
    assert_eq!(r.current, r.target, "and landed east of it as asked");
}

/// Ground at 8, and a ridge 60 tall and 4 thick over x in 40..44, every z.
fn ridge(x: i32, _z: i32) -> Option<f32> {
    Some(if (40..44).contains(&x) { 60.0 } else { 8.0 })
}

#[test]
fn a_far_move_past_a_thin_ridge_climbs_it_and_arrives() {
    // The asked camera jumps 600 voxels east, low, to open ground: the eased eye crosses the
    // 4-voxel ridge inside one frame, so no frame ever asks the drawn eye into the ridge. It
    // must still go over (not through, and not wait west of it for ever).
    let start = cam([20.0, 8.0, 20.0], 90.0, 10.0, 30.0);
    let mut r = FreeRig::new(start);
    run(&mut r, ridge, 2);
    r.target.focus[0] = 620.0;
    let eyes = run(&mut r, ridge, 900);
    assert!(eyes.iter().any(|e| e[1] >= 60.0 + C - 1e-3), "it went over the ridge's top");
    assert_eq!(r.current, r.target, "and landed east of it as asked");
}

#[test]
fn sliding_along_a_jagged_cliff_does_not_bob() {
    // A diagonal cliff (a staircase of columns 30 tall): the asked eye runs parallel to it,
    // just within the clearance of its corners, so it is held over the cliff all the way.
    let stairs = |x: i32, z: i32| Some(if x + z >= 60 { 30.0 } else { 8.0 });
    let start = cam([20.0, 8.0, 20.0], 45.0, 15.0, 8.0);
    let mut r = FreeRig::new(start);
    // The asked eye at x + z = 52.5: the box (4 each way) reaches columns with x + z of 59 or 60
    // as the eye's fractions run, so on its own it touches the cliff at every other step; a
    // voxel's more room across always does.
    let e0 = start.eye();
    let shift = (52.5 - e0[0] - e0[2]) * 0.5;
    r.target.focus[0] += shift;
    r.target.focus[2] += shift;
    r.current = r.target;
    let along = |r: &mut FreeRig, frames: usize| -> Vec<f32> {
        (0..frames).map(|_| {
            // Along the cliff, a tenth of a voxel a frame.
            r.target.focus[0] += 0.1;
            r.target.focus[2] -= 0.1;
            run(r, stairs, 1);
            r.current.eye()[1]
        }).collect()
    };
    along(&mut r, 120);
    let mut heights = Vec::new();
    for _ in 0..240 {
        heights.extend(along(&mut r, 1));
    }
    let (lo, hi) = heights.iter().fold((f32::MAX, f32::MIN), |(a, b), &h| (a.min(h), b.max(h)));
    assert!(hi - lo < 0.05, "the height wandered {lo}..{hi}");
    assert!((lo - (30.0 + C)).abs() < 0.05, "held over the cliff: {lo}");
}

#[test]
fn a_pan_drag_stays_one_to_one_on_the_picture_while_held_up() {
    // Settled C over the mesa (the asked camera inside it), a drag holds the pressed point under
    // the cursor in the picture drawn.
    let start = cam([50.0, 8.0, 20.0], 0.0, 40.0, 10.0);
    let mut r = FreeRig::new(start);
    run(&mut r, mesa, 300);
    assert!(r.clearance_offset()[1] > 1.0, "fixture: held up");
    let press = [400.0, 300.0];
    let (o, d, _) = r.current.ray(press, SIZE);
    let t = (30.0 - o[1]) / d[1];
    let p = [o[0] + d[0] * t, 30.0, o[2] + d[2] * t];
    r.pan_grab(press, Some(p), SIZE, 1 << 14);
    let q = [460.0, 340.0];
    r.pan_to(q, SIZE);
    run(&mut r, mesa, 300);
    let at = r.current.view(SIZE).project(p, SIZE).unwrap();
    assert!((at[0] - q[0]).abs() < 0.05 && (at[1] - q[1]).abs() < 0.05, "the pressed point is at {at:?}, the cursor at {q:?}");
}

#[test]
fn the_slicer_lets_the_eye_down_into_what_it_hides_and_a_placed_camera_rises_at_once() {
    // The eye 16.7 up, inside the mesa (top 30) but above level 12 + C.
    let start = cam([50.0, 8.0, 20.0], 0.0, 60.0, 10.0);
    let mut r = FreeRig::new(start);
    r.set_slice(Some(11));
    run(&mut r, mesa, 300);
    // Hidden from level 12 up, the mesa no longer reaches the eye: drawn as asked.
    assert_eq!(r.current, r.target);
    assert!(r.current.eye()[1] < 30.0 && r.current.eye()[1] > 16.0);
    // The slicer lifted under a still camera: the mesa is drawn again around the eye, which
    // goes straight up out of it on the next frame (the one case the eye does not ease).
    r.set_slice(None);
    r.advance_over(FRAME, 1 << 14, CLEAR, mesa);
    let e = r.current.eye();
    assert!(clear_by_cells(&mesa, e, 1000) && (e[1] - (30.0 + C)).abs() < 1e-3, "{e:?}");
}

#[test]
fn across_the_seam_of_a_ring_the_rule_holds_on_every_lap() {
    // A wall of columns just past the seam of a ring 64 wide (x 0..4 on every lap).
    let wall = |x: i32, _z: i32| Some(if x.rem_euclid(64) < 4 { 30.0 } else { 8.0 });
    // Looking east (+x), the eye 6 behind the focus and 12 up (clear of the ground).
    let start = cam([50.0, 8.0 + 12.0 - 6.0 * 10f32.to_radians().sin(), 20.0], 90.0, 10.0, 6.0);
    let mut r = FreeRig::new(start);
    run_on(&mut r, wall, 5, 64);
    assert_eq!(r.current, start);
    // Panned 21 east the asked eye is at x 65 (lap 1's wall), its focus past the seam.
    r.target.pan(0.0, 21.0);
    let eyes = run_on(&mut r, wall, 300, 64);
    assert!(eyes.iter().all(|e| clear_by_cells(&wall, *e, 1000)));
    let e = r.current.eye();
    assert!(r.current.focus[0] < 64.0, "the drawn focus wrapped onto the first lap: {:?}", r.current.focus);
    assert!((e[1] - (30.0 + C)).abs() < 1e-3, "held over the wall across the seam: {e:?}");
}

#[test]
fn the_wheel_floor_stops_the_zoom_and_never_moves_an_eye_already_nearer() {
    let shown = cam([20.0, 8.0, 20.0], 0.0, 90.0, 40.0);
    let mut r = FreeRig::new(shown);
    r.zoom_to_ground_near(shown, 40.0, 0.5, Wraps::from(1 << 14), 10.0);
    assert_eq!(r.target.zoom, 20.0);
    r.zoom_to_ground_near(shown, 40.0, 0.1, Wraps::from(1 << 14), 10.0);
    assert_eq!(r.target.zoom, 10.0, "no nearer than the floor");
    let mut r = FreeRig::new(shown);
    r.zoom_to_ground_near(shown, 2.0, 0.5, Wraps::from(1 << 14), 4.0);
    assert_eq!(r.target.zoom, 2.0, "already nearer than the floor: the wheel in leaves it");
}

#[test]
fn orthographic_and_the_locked_view_are_left_alone() {
    let mut start = CoreCamera::orthographic([20.0, 8.0, 20.0], 0.0, 10.0, 30.0);
    start.zoom = 30.0;
    let mut r = FreeRig::new(start);
    run_free(&mut r, 60);
    assert_eq!(r.current, start);
}

fn run_free(r: &mut FreeRig, frames: usize) {
    for _ in 0..frames {
        r.advance_over(FRAME, 1 << 14, CLEAR, mesa);
    }
}

/// DRONE-FEEL: the eye's height above the ground straight under it, worked from the column tops.
#[test]
fn height_above_reads_the_column_under_the_eye() {
    use super::clear::height_above;
    let m = Columns(mesa);
    // Over flat ground (top face 8) at y 20: 12 above it.
    assert_eq!(height_above(Some(&m), [10.5, 20.0, 5.5], 64), 12.0);
    // Over the mesa (top face 30) at the same height: under it, so the scan starts inside the
    // mesa and finds level 19 solid: 20 - 20 = 0 (never under 0).
    assert_eq!(height_above(Some(&m), [45.5, 20.0, 5.5], 64), 0.0);
    // Over the mesa, high: 50 - 30.
    assert_eq!(height_above(Some(&m), [45.5, 50.0, 5.5], 64), 20.0);
    // Above the map's top: the scan starts at the top level; still 50 - 30.
    assert_eq!(height_above(Some(&m), [45.5, 50.0, 5.5], 40), 20.0);
    // A slicer hiding levels from 20 up: the mesa's visible top is level 19's top face (20).
    assert_eq!(height_above(Some(&m), [45.5, 50.0, 5.5], 20), 30.0);
    // No terrain: the height above the world's floor.
    assert_eq!(height_above(None, [45.5, 50.0, 5.5], 64), 50.0);
    // An empty column: the floor too.
    let none = Columns(|_x: i32, _z: i32| None::<f32>);
    assert_eq!(height_above(Some(&none), [3.0, 7.5, 3.0], 64), 7.5);
}
