//! CAM-COLLIDE, the independent pass (no GPU). Requirement (Wrysk, 2026-12-02: "its possible to
//! move the camera into mountains or mesas; theres no ground collision"), as the parent fixed
//! it: the DRAWN perspective eye is clear when the open box of half-size
//! [`EYE_CLEARANCE`] round it overlaps no solid cell at or under the slicer's visible level and
//! nothing under level 0; water and plants never block. The camera yields by rising: the drawn
//! camera goes straight up keeping turn, tilt and distance, the asked camera (`target`) is not
//! changed by the rule, and the drawn one comes back down when the terrain allows. One
//! nearness rule for the wheel, an orbit and a pan (R2); the wheel counts a plant the middle
//! shows (R4); orthographic, locked, `Lift` and `Off` as before (R5).
//!
//! Every expectation is hand-worked on small hand-built worlds: column worlds (every cell
//! under a column's top is solid) and real [`PickMap`]s built from bits laid out here. The
//! box check ([`inside`]) is written cell by cell, independently of the rule's own query.
use super::free_cam::clear::{EYE_CLEARANCE, EyeTerrain};
use super::free_cam::Wraps;
use super::*;
use cubarium_gpu::wgpu_backend::render_core::camera::{PITCH_MIN, Projection as Lens, Vec3, ZOOM_MIN};

/// The clearance, under its requirement name.
const C: f32 = EYE_CLEARANCE;
const CLEAR: Collide = Collide::Clear { clearance: EYE_CLEARANCE };
const FRAME: f32 = 1.0 / 60.0;
const SIZE: (u32, u32) = (800, 600);
/// How far (voxels, along every axis at once) the open box may meet a cell and still count as
/// clear in [`inside`]: a box stopped flush on a face is legal, and an eye computed in `f32` at
/// coordinates under 300 is good to about 3e-5 voxels. 2e-3 voxels is a quarter millimetre.
const SLACK: f32 = 2e-3;

// --- the independent box check ---------------------------------------------------------------

/// The deepest blocking cell the open box of half-size `C` round `eye` overlaps by more than
/// [`SLACK`] on every axis, and by how much; `None` when the eye is clear. `block(x, y, z)`
/// names the blocking cells (the caller wraps laps and applies the slice).
fn inside(eye: Vec3, block: &dyn Fn(i32, i32, i32) -> bool) -> Option<([i32; 3], f32)> {
    let lo = eye.map(|v| (v - C).floor() as i32);
    let hi = eye.map(|v| (v + C).ceil() as i32);
    let over = |p: f32, i: i32| (p + C).min(i as f32 + 1.0) - (p - C).max(i as f32);
    let mut worst: Option<([i32; 3], f32)> = None;
    for x in lo[0]..hi[0] {
        for y in lo[1]..hi[1] {
            for z in lo[2]..hi[2] {
                let depth = over(eye[0], x).min(over(eye[1], y)).min(over(eye[2], z));
                if depth > SLACK && block(x, y, z) && worst.is_none_or(|w| depth > w.1) {
                    worst = Some(([x, y, z], depth));
                }
            }
        }
    }
    worst
}

/// The lowest height at or over `eye` at which [`inside`] finds nothing, for worlds with no
/// overhangs: over every column the box's footprint overlaps (by more than [`SLACK`]), the
/// top of its highest blocking cell plus `C`; and `C` over level 0.
fn lowest_clear(eye: Vec3, block: &dyn Fn(i32, i32, i32) -> bool) -> f32 {
    let foot = |p: f32| {
        let (lo, hi) = ((p - C).floor() as i32, (p + C).ceil() as i32);
        (lo..hi).filter(move |&i| (p + C).min(i as f32 + 1.0) - (p - C).max(i as f32) > SLACK)
    };
    let mut h = eye[1].max(C);
    for x in foot(eye[0]) {
        for z in foot(eye[2]) {
            if let Some(y) = (0..256).rev().find(|&y| block(x, y, z)) {
                h = h.max(y as f32 + 1.0 + C);
            }
        }
    }
    h
}

/// The levels the slicer shows: cells at `y <` this (`slice`: the highest visible level).
fn visible(slice: Option<i32>) -> i32 {
    slice.map_or(i32::MAX, |l| (l + 1).max(1))
}

fn assert_clear(eye: Vec3, block: &dyn Fn(i32, i32, i32) -> bool, what: &dyn Fn() -> String) {
    assert!(eye.iter().all(|v| v.is_finite()), "{}: the drawn eye is not finite: {eye:?}", what());
    if let Some((cell, depth)) = inside(eye, block) {
        panic!("{}: the drawn eye {eye:?} has its box {depth} voxels into blocking cell {cell:?}", what());
    }
}

// --- hand-built column worlds ----------------------------------------------------------------

/// The mixed world, a torus `N` round: ground at 6; a mesa; a thin tall ridge one voxel thick;
/// a pit narrower than the eye's box with its floor at level 0; a stair-stepped cliff (a level
/// up every two voxels in x) ending in a shelf.
const N: i32 = 128;
fn mixed_top(x: i32, z: i32) -> f32 {
    let (x, z) = (x.rem_euclid(N), z.rem_euclid(N));
    if (16..48).contains(&x) && (16..48).contains(&z) {
        24.0
    } else if x == 64 && (8..56).contains(&z) {
        40.0
    } else if (84..87).contains(&x) && (20..23).contains(&z) {
        0.0
    } else if (72..120).contains(&z) && (70..110).contains(&x) {
        6.0 + ((x - 70) / 2) as f32
    } else if (72..120).contains(&z) && (110..126).contains(&x) {
        26.0
    } else {
        6.0
    }
}

/// A column world: the top of column `(x, z)` on any lap (the closure wraps its own laps).
type Top = fn(i32, i32) -> f32;

fn columns_block(top: Top, slice: Option<i32>) -> impl Fn(i32, i32, i32) -> bool {
    let vis = visible(slice);
    move |x, y, z| y < 0 || (y < vis && (y as f32) < top(x, z))
}

fn torus(n: i32) -> Wraps {
    Wraps::of(n as u32, n as u32, true)
}

/// One frame of the rig over a column world under the clearance.
fn step_columns(r: &mut FreeRig, dt: f32, w: Wraps, top: Top) {
    r.advance_over(dt, w, CLEAR, |x, z| Some(top(x, z)));
}

/// A perspective camera whose eye is at `eye`, turned `yaw`, tilted `pitch`, `zoom` back.
fn eye_at(eye: Vec3, yaw: f32, pitch: f32, zoom: f32) -> CoreCamera {
    let f = forward(yaw, pitch);
    let focus = std::array::from_fn(|i| eye[i] + f[i] * zoom);
    CoreCamera::perspective(focus, yaw, pitch, free_cam::FOV_Y_DEG, zoom)
}

/// Hand-worked: forward of a camera turned `yaw` from +z toward +x, tilted `pitch` down.
fn forward(yaw: f32, pitch: f32) -> Vec3 {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()]
}

fn lap(d: f32, n: u32) -> f32 {
    if n == 0 { d } else { d - n as f32 * (d / n as f32).round() }
}

/// `a` and `b` the same point on some lap, within `tol` on every axis.
fn same_point(a: Vec3, b: Vec3, w: Wraps, tol: f32) -> bool {
    lap(b[0] - a[0], w.x).abs() < tol && (b[1] - a[1]).abs() < tol && lap(b[2] - a[2], w.z).abs() < tol
}

/// The asked camera as the rule must leave it: only whole-lap shifts of its focus allowed.
fn assert_asked_kept(before: &CoreCamera, after: &CoreCamera, w: Wraps, what: &str) {
    assert!(same_point(before.focus, after.focus, w, 1e-3), "{what}: the rule moved the asked focus {:?} -> {:?}", before.focus, after.focus);
    assert!(before.yaw_deg == after.yaw_deg && before.pitch_deg == after.pitch_deg && before.zoom == after.zoom,
        "{what}: the rule changed the asked turn, tilt or distance: {before:?} -> {after:?}");
}

/// A small seeded generator (SplitMix64), so a failure names its seed.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn f(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * ((self.next() >> 40) as f32 / (1u64 << 24) as f32)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// How far along `cam`'s middle ray the first blocking cell is (a fine march; the wheel's "seen
/// ground"), within 300 voxels.
fn march(cam: &CoreCamera, block: &dyn Fn(i32, i32, i32) -> bool) -> Option<f32> {
    let (e, f) = (cam.eye(), forward(cam.yaw_deg, cam.pitch_deg));
    (1..3000).map(|i| i as f32 * 0.1).find(|&t| {
        let p: Vec3 = std::array::from_fn(|i| e[i] + f[i] * t);
        block(p[0].floor() as i32, p[1].floor() as i32, p[2].floor() as i32)
    })
}

/// R1's gestures, mixed at random for `frames` frames, checking the drawn eye after every
/// frame. `step` advances the rig one frame; `block(slice)` names the blocking cells;
/// `top(x, z)` is roughly the terrain's height (where to put pivots, animals and jumps);
/// `span` the x and z range jumps land in.
fn mixed_gestures(seed: u64, frames: usize, w: Wraps, span: [(f32, f32); 2], start: CoreCamera,
    top: &dyn Fn(i32, i32) -> f32, block: &dyn Fn(Option<i32>) -> Box<dyn Fn(i32, i32, i32) -> bool>,
    step: &mut dyn FnMut(&mut FreeRig, f32)) {
    let mut rng = Rng(seed);
    let mut r = FreeRig::new(start);
    let (mut gesture, mut left) = (0u64, 0u32);
    let (mut q, mut qv) = ([0.0f32; 2], [0.0f32; 2]);
    let (mut animal, mut av) = ([0.0f32; 3], [0.0f32; 3]);
    let mut keys = (0.0f32, 0.0f32);
    // How many frames asked for an eye the rule must refuse, and held the drawn one up: a
    // run that never pressed into the terrain would prove nothing.
    let (mut asked_in, mut held) = (0usize, 0usize);
    let names = ["wheel", "orbit drag", "Q/E keys", "pan drag", "movement keys", "Home jump", "following", "slicer", "wheel to the seen ground"];
    for frame in 0..frames {
        if left == 0 {
            r.let_go();
            r.pan_let_go();
            gesture = rng.below(names.len() as u64);
            left = 10 + rng.below(110) as u32;
            let f = r.target.focus;
            match gesture {
                1 => {
                    let (x, z) = (f[0] + rng.f(-12.0, 12.0), f[2] + rng.f(-12.0, 12.0));
                    r.grab(Some([x, top(x.floor() as i32, z.floor() as i32), z]), w);
                }
                3 => {
                    q = [rng.f(100.0, 700.0), rng.f(150.0, 550.0)];
                    qv = [rng.f(-8.0, 8.0), rng.f(-8.0, 8.0)];
                    r.pan_grab(q, None, SIZE, w);
                }
                4 => keys = (rng.f(-1.0, 1.0), rng.f(-1.0, 1.0)),
                5 => {
                    let (x, z) = (rng.f(span[0].0, span[0].1), rng.f(span[1].0, span[1].1));
                    r.target.focus = [x, top(x.floor() as i32, z.floor() as i32) + rng.f(-10.0, 12.0), z];
                    r.target.yaw_deg = rng.f(0.0, 360.0);
                    r.target.pitch_deg = rng.f(PITCH_MIN, 70.0);
                    r.target.zoom = rng.f(ZOOM_MIN, 60.0);
                }
                6 => {
                    let (x, z) = (rng.f(span[0].0, span[0].1), rng.f(span[1].0, span[1].1));
                    animal = [x, 0.0, z];
                    av = [rng.f(-0.4, 0.4), 0.0, rng.f(-0.4, 0.4)];
                }
                7 => {
                    let slice = (rng.below(3) > 0).then(|| rng.below(30) as i32);
                    r.set_slice(slice);
                }
                _ => {}
            }
        }
        left -= 1;
        match gesture {
            0 => {
                if rng.below(4) == 0 {
                    r.zoom_by(rng.f(0.6, 1.3));
                }
            }
            1 => r.drag_orbit(rng.f(-4.0, 4.0), rng.f(-3.0, 1.0)),
            2 => r.orbit(if seed % 2 == 0 { 2.0 } else { -2.0 }, 0.0),
            3 => {
                q = [(q[0] + qv[0]).clamp(0.0, 800.0), (q[1] + qv[1]).clamp(0.0, 600.0)];
                r.pan_to(q, SIZE);
            }
            4 => r.pan_views(keys.0 * 0.01, keys.1 * 0.01),
            6 => {
                animal = std::array::from_fn(|i| animal[i] + av[i]);
                let y = top(animal[0].floor() as i32, animal[2].floor() as i32) + 0.5;
                r.look_at([animal[0], y, animal[2]], w);
            }
            8 => {
                if rng.below(6) == 0 {
                    let shown = r.current;
                    if let Some(d) = march(&shown, &*block(shown.slice)) {
                        r.zoom_to_ground_near(shown, d, 0.8, w, ZOOM_MIN);
                    }
                }
            }
            _ => {}
        }
        let dt = [1.0 / 144.0, FRAME, 1.0 / 30.0][rng.below(3) as usize];
        step(&mut r, dt);
        let c = r.current;
        assert_clear(c.eye(), &*block(c.slice), &|| format!("seed {seed}, frame {frame}, during the {}", names[gesture as usize]));
        asked_in += usize::from(inside(r.target.eye(), &*block(r.target.slice)).is_some());
        held += usize::from(c.eye()[1] > r.target.eye()[1] + 0.5);
    }
    assert!(asked_in > frames / 10 && held > frames / 10, "fixture, seed {seed}: the gestures pressed into the terrain on {asked_in} frames and held the eye up on {held} of {frames}");
}

// --- R1: never inside ------------------------------------------------------------------------

#[test]
fn collide_the_drawn_eye_is_never_inside_through_mixed_gestures_over_mesa_ridge_pit_and_stairs() {
    assert!(3.0 < 2.0 * C, "fixture: the pit (3 wide) is narrower than the eye's box");
    let w = torus(N);
    let block = |slice: Option<i32>| -> Box<dyn Fn(i32, i32, i32) -> bool> { Box::new(columns_block(mixed_top, slice)) };
    for seed in [11u64, 12] {
        let start = CoreCamera::perspective([56.0, 6.0, 60.0], 30.0, 40.0, free_cam::FOV_Y_DEG, 40.0);
        mixed_gestures(seed, 2000, w, [(0.0, N as f32), (0.0, N as f32)], start, &mixed_top, &block,
            &mut |r, dt| step_columns(r, dt, w, mixed_top));
    }
}

/// A real pick map, `W` × `H` × `W`: ground levels 0..4; a mesa over the x seam (x 58..70 round
/// the ring, z 20..40) to level 14; a thin wall at x 1 (z 44..60) to level 24, just past the x
/// seam; on a torus also a
/// mesa over the z seam (x 20..30, z 58..70 round) to level 14.
const W: u32 = 64;
const H: u32 = 32;
fn map_solid(x: i32, y: i32, z: i32, torus: bool) -> bool {
    let (x, z) = (x.rem_euclid(W as i32), if torus { z.rem_euclid(W as i32) } else { z });
    if !(0..W as i32).contains(&z) || !(0..H as i32).contains(&y) {
        return false;
    }
    let xr = |a: i32, b: i32| (a..b).contains(&x) || (a..b).contains(&(x + W as i32));
    let zr = |a: i32, b: i32| (a..b).contains(&z) || (a..b).contains(&(z + W as i32));
    y < 4 || (xr(58, 70) && zr(20, 40) && y < 14) || (x == 1 && zr(44, 60) && y < 24) || (torus && xr(20, 30) && zr(58, 70) && y < 14)
}

fn pick_map(torus: bool) -> PickMap {
    let config = cubarium_voxel::Config { width: W, depth: W, height: H, ..Default::default() };
    let projection = Projection::new(30.0, 2, 0, &config).unwrap();
    let mut solid = vec![0u64; (W * W * H) as usize / 64];
    for y in 0..H {
        for z in 0..W {
            for x in 0..W {
                if map_solid(x as i32, y as i32, z as i32, torus) {
                    let i = ((y * W + z) * W + x) as usize;
                    solid[i / 64] |= 1 << (i % 64);
                }
            }
        }
    }
    PickMap::new(&projection, Arc::new(solid), &[], 0).wrapping_z(torus)
}

fn map_block(torus: bool, slice: Option<i32>) -> impl Fn(i32, i32, i32) -> bool {
    let vis = visible(slice);
    move |x, y, z| y < 0 || (y < vis && map_solid(x, y, z, torus))
}

fn step_map(r: &mut FreeRig, dt: f32, map: &PickMap) {
    r.advance_in(dt, map.wraps(), CLEAR, |x, z| map.ground(x, z), Some(map as &dyn EyeTerrain));
}

#[test]
fn collide_on_a_pick_map_the_rule_holds_across_ring_and_torus_seams_and_off_a_rings_strip() {
    for torus in [false, true] {
        let map = pick_map(torus);
        let w = map.wraps();
        let top = move |x: i32, z: i32| (0..H as i32).rev().find(|&y| map_solid(x, y, z, torus)).map_or(0.0, |y| y as f32 + 1.0);
        let block = |slice: Option<i32>| -> Box<dyn Fn(i32, i32, i32) -> bool> { Box::new(map_block(torus, slice)) };
        // Jumps land round the seams, and on a ring off its strip too (z -16..80).
        let span = if torus { [(-12.0, 12.0), (-12.0, 12.0)] } else { [(-12.0, 12.0), (-16.0, 80.0)] };
        let start = CoreCamera::perspective([2.0, 4.0, 30.0], 270.0, 30.0, free_cam::FOV_Y_DEG, 30.0);
        mixed_gestures(if torus { 21 } else { 22 }, 1500, w, span, start, &top, &block, &mut |r, dt| step_map(r, dt, &map));

        // Hand-worked across the x seam: the asked eye inside the seam mesa at x = 0.4 (box x
        // -C+0.4..C+0.4, all within 58..70 round the ring), z 30.3, y 9: the drawn eye ends
        // straight over it at the mesa's top plus the clearance.
        assert!(C + 0.4 <= 5.0, "fixture: the box over x 0.4 stays inside the seam mesa (x 58..70 round)");
        let asked = eye_at([0.4, 9.0, 30.3], 90.0, 35.0, 12.0);
        let mut r = FreeRig::new(CoreCamera::perspective([10.0, 4.0, 10.0], 90.0, 35.0, free_cam::FOV_Y_DEG, 12.0));
        r.target = asked;
        for _ in 0..900 {
            step_map(&mut r, FRAME, &map);
        }
        let (e, a) = (r.current.eye(), r.target.eye());
        let case = if torus { "torus" } else { "ring" };
        assert!(same_point([e[0], 0.0, e[2]], [a[0], 0.0, a[2]], w, 1e-3), "{case}: the drawn eye {e:?} is not straight over the asked {a:?}");
        assert!((e[1] - (14.0 + C)).abs() < 2e-3, "{case}: over the seam mesa the drawn eye ends at {} (want its top 14 + the clearance)", e[1]);

        // The asked eye at x 62.5 on the first lap, y 10, z 50.3: its box (x 62.5 ± C) reaches
        // over the seam to the thin wall at x 1, which only the next lap's cells show. It ends
        // straight over the asked eye at the wall's top plus the clearance.
        assert!(C > 2.5 && C < 4.5, "fixture: the box over x 62.5 reaches x 1 past the seam and not the seam mesa's z");
        let asked = eye_at([62.5, 10.0, 50.3], 90.0, 35.0, 12.0);
        let mut r = FreeRig::new(CoreCamera::perspective([40.0, 4.0, 50.0], 90.0, 35.0, free_cam::FOV_Y_DEG, 12.0));
        r.target = asked;
        for frame in 0..900 {
            step_map(&mut r, FRAME, &map);
            assert_clear(r.current.eye(), &map_block(torus, None), &|| format!("{case}, to the wall past the seam, frame {frame}"));
        }
        let (e, a) = (r.current.eye(), r.target.eye());
        assert!(same_point([e[0], 0.0, e[2]], [a[0], 0.0, a[2]], w, 1e-3), "{case}: the drawn eye {e:?} is not straight over the asked {a:?}");
        assert!((e[1] - (24.0 + C)).abs() < 2e-3, "{case}: by the wall past the seam the drawn eye ends at {} (want its top 24 + the clearance)", e[1]);
    }
}

// --- R1/R3: arrival after far jumps ----------------------------------------------------------

/// Advance until the drawn camera stops (at most `most` frames), checking every frame's eye
/// and that the rule leaves the asked camera alone.
fn settle(r: &mut FreeRig, most: usize, w: Wraps, top: Top, what: &str) {
    for frame in 0..most {
        let (before, asked) = (r.current, r.target);
        step_columns(r, FRAME, w, top);
        assert_asked_kept(&asked, &r.target, w, what);
        assert_clear(r.current.eye(), &columns_block(top, r.current.slice), &|| format!("{what}, frame {frame}"));
        if r.current == before {
            return;
        }
    }
    panic!("{what}: the drawn camera was still moving after {most} frames");
}

fn assert_landed_on_asked(r: &FreeRig, w: Wraps, what: &str) {
    let (c, t) = (r.current, r.target);
    assert!(same_point(c.eye(), t.eye(), w, 1e-3), "{what}: the drawn eye {:?} stayed off the asked {:?}", c.eye(), t.eye());
    assert!((c.yaw_deg - t.yaw_deg).abs() < 1e-3 && (c.pitch_deg - t.pitch_deg).abs() < 1e-3 && (c.zoom - t.zoom).abs() < 1e-3,
        "{what}: the drawn turn, tilt or distance is not the asked: {c:?} vs {t:?}");
}

/// Straight over the asked eye at the lowest clear height, turn, tilt and distance kept.
fn assert_landed_over_asked(r: &FreeRig, w: Wraps, block: &dyn Fn(i32, i32, i32) -> bool, what: &str) {
    let (c, t) = (r.current, r.target);
    let (e, a) = (c.eye(), t.eye());
    let want = lowest_clear(a, block);
    assert!(want > a[1] + 0.5, "fixture {what}: the asked eye is not clear");
    assert!(same_point([e[0], 0.0, e[2]], [a[0], 0.0, a[2]], w, 1e-3), "{what}: the drawn eye {e:?} is not straight over the asked {a:?}");
    assert!((e[1] - want).abs() < 2e-3, "{what}: the drawn eye ends at height {} (the lowest clear is {want})", e[1]);
    assert!((c.yaw_deg - t.yaw_deg).abs() < 1e-3 && (c.pitch_deg - t.pitch_deg).abs() < 1e-3 && (c.zoom - t.zoom).abs() < 1e-3,
        "{what}: rising changed the turn, tilt or distance: {c:?} vs {t:?}");
}

#[test]
fn collide_far_jumps_land_on_the_asked_camera_or_straight_over_it_at_the_lowest_clear_height() {
    let w = torus(N);
    let top: Top = mixed_top;
    let block = columns_block(mixed_top, None);
    // Looking -x (yaw 270), 30° down, 10 back: the eye is 10 cos 30 east of the focus and 5 up.
    let cam = |focus: Vec3| CoreCamera::perspective(focus, 270.0, 30.0, free_cam::FOV_Y_DEG, 10.0);
    let start = cam([44.37, 6.0, 30.41]); // eye x ≈ 53.0, y 11: clear between the mesa and the ridge
    assert!(inside(start.eye(), &block).is_none(), "fixture: the start is clear");

    // (a) A clear place beyond the thin ridge (x 64, to level 40): the eye x ≈ 89, y 11.
    let mut r = FreeRig::new(start);
    r.target = cam([80.37, 6.0, 30.41]);
    assert!(inside(r.target.eye(), &block).is_none(), "fixture: the destination is clear");
    settle(&mut r, 1200, w, top, "jump over the ridge");
    assert_landed_on_asked(&r, w, "jump over the ridge");

    // (b) The asked eye inside the mesa (x 41, y 19 under its top 24).
    let mut r = FreeRig::new(start);
    r.target = cam([32.37, 14.0, 32.41]);
    settle(&mut r, 1200, w, top, "jump into the mesa");
    assert_landed_over_asked(&r, w, &block, "jump into the mesa");

    // (c) The asked eye down a pit narrower than the box (x 85.5, y 3, z 21.5): it cannot go in.
    let mut r = FreeRig::new(start);
    r.target = eye_at([85.5, 3.0, 21.5], 270.0, 30.0, 10.0);
    settle(&mut r, 1200, w, top, "jump into the pit");
    assert_landed_over_asked(&r, w, &block, "jump into the pit");

    // (d) Back out to a clear place: the drawn camera comes down onto the asked one.
    r.target = cam([80.37, 6.0, 30.41]);
    settle(&mut r, 1200, w, top, "back out of the pit");
    assert_landed_on_asked(&r, w, "back out of the pit");

    // (e) A far jump (Home, or following an animal from afar) on a wide torus: flat ground at
    // 0 and one thin ridge to level 40 at x 512; the eye from x 500.3 to x 800.3, the ridge in
    // between, both ends clear. The drawn camera goes over the ridge and lands on the asked.
    const FAR: i32 = 1024;
    let far_ridge: Top = |x, _z| if x.rem_euclid(FAR) == 512 { 40.0 } else { 0.0 };
    let wf = torus(FAR);
    let mut r = FreeRig::new(eye_at([500.3, C + 0.5, 30.4], 90.0, 30.0, 10.0));
    r.target = eye_at([800.3, C + 0.5, 30.4], 90.0, 30.0, 10.0);
    settle(&mut r, 1200, wf, far_ridge, "a far jump over a thin ridge");
    assert_landed_on_asked(&r, wf, "a far jump over a thin ridge");
}

// --- R3: no pop, no shake --------------------------------------------------------------------

/// Slide the asked camera `frames` frames by `v` a frame (the whole camera, along x), checking
/// every frame: the drawn eye is clear; its height never goes down by more than 1e-3 (no bob);
/// and it moves (L1, voxels) no farther than the ease's share `k` of what separates it from
/// where the asked camera would put it (the asked eye lifted to its lowest clear height): the
/// ease closes `k` of the way a frame and a pop closes all of it. Returns the last height.
fn slide(r: &mut FreeRig, top: Top, frames: usize, v: f32, what: &str) -> f32 {
    let w = torus(N);
    // The ease's meaning: `ease_s` seconds close 1 - 1/e of the way; one frame closes k of it.
    r.ease_s = 0.12;
    let k = 1.0 - (-FRAME / r.ease_s).exp();
    let block = columns_block(top, None);
    let l1 = |a: Vec3, b: Vec3| lap(b[0] - a[0], w.x).abs() + (b[1] - a[1]).abs() + lap(b[2] - a[2], w.z).abs();
    let mut last = r.current.eye();
    for frame in 0..frames {
        r.target.focus[0] += v;
        let a = r.target.eye();
        let goal = [a[0], lowest_clear(a, &block), a[2]];
        let room = k * l1(last, goal);
        step_columns(r, FRAME, w, top);
        let e = r.current.eye();
        assert_clear(e, &block, &|| format!("{what}, frame {frame}"));
        let moved = l1(last, e);
        assert!(moved <= room + 2e-3, "{what}, frame {frame}: the drawn eye jumped {moved} ({last:?} -> {e:?}; the ease's share {room})");
        assert!(e[1] >= last[1] - 1e-3, "{what}, frame {frame}: the drawn eye went down {} (a bob)", last[1] - e[1]);
        last = e;
    }
    last[1]
}

#[test]
fn collide_sliding_up_stairs_pushing_into_a_wall_and_along_a_jagged_cliff_neither_pops_nor_shakes() {
    // (a) Stairs up in x: one level more every 6 voxels from x 20, to a shelf 10 levels up.
    let stairs: Top = |x, _z| {
        let x = x.rem_euclid(N);
        if x < 20 { 0.0 } else { ((x - 20) / 6 + 1).min(10) as f32 }
    };
    let mut r = FreeRig::new(eye_at([4.3, C + 0.5, 50.5], 90.0, 25.0, 20.0));
    let end = slide(&mut r, stairs, 1600, 0.05, "up the stairs");
    assert!((end - (10.0 + C)).abs() < 2e-3, "on the shelf the drawn eye is at {end} (want 10 + the clearance)");

    // (b) Pushing on into a wall 20 high from x 40 (all z), the asked eye going deep inside it.
    let wall: Top = |x, _z| if (40..120).contains(&x.rem_euclid(N)) { 20.0 } else { 0.0 };
    let mut r = FreeRig::new(eye_at([20.3, C + 0.5, 50.5], 90.0, 25.0, 20.0));
    let end = slide(&mut r, wall, 900, 0.05, "pushing into the wall");
    assert!((end - (20.0 + C)).abs() < 2e-3, "past the wall's face the drawn eye is at {end} (want 20 + the clearance)");

    // (c) Along a cliff 12 high whose face steps one voxel out (z >= 60) for 2 voxels of x and
    // back in (z >= 61) for more than the box is long, `period` round. The eye's box reaches
    // 0.5 into the near steps and stops 0.5 short of the far face: between near steps the box
    // alone would let it drop 12 levels and climb again at the next. It must not bob.
    let jagged: Top = |x, z| {
        let period = 4 + (2.0 * C).ceil() as i32;
        if z.rem_euclid(N) >= 60 + i32::from(x.rem_euclid(period) >= 2) { 12.0 } else { 0.0 }
    };
    let mut r = FreeRig::new(eye_at([10.3, C + 0.5, 60.5 - C], 90.0, 25.0, 20.0));
    r.ease_s = 0.12;
    for _ in 0..120 {
        step_columns(&mut r, FRAME, torus(N), jagged);
    }
    let held = r.current.eye()[1];
    assert!((held - (12.0 + C)).abs() < 2e-3, "fixture: by a near step the eye is held at the cliff's top: {held}");
    let end = slide(&mut r, jagged, 600, 0.05, "along the jagged cliff");
    assert!((end - held).abs() < 2e-3, "along the cliff the drawn eye moved from {held} to {end}");
}

// --- R3: pan stays 1:1 in the drawn camera while it is held up ------------------------------

/// Hand-worked pinhole: where `p` lands on `cam`'s picture (pixels, y down).
fn project(cam: &CoreCamera, p: Vec3) -> [f32; 2] {
    let Lens::Perspective { fov_y_deg } = cam.projection else { panic!("fixture: perspective") };
    let f = forward(cam.yaw_deg, cam.pitch_deg);
    let y = cam.yaw_deg.to_radians();
    let r = [y.cos(), 0.0, -y.sin()];
    let u = [f[1] * r[2] - f[2] * r[1], f[2] * r[0] - f[0] * r[2], f[0] * r[1] - f[1] * r[0]];
    let e: Vec3 = std::array::from_fn(|i| cam.focus[i] - f[i] * cam.zoom);
    let v: Vec3 = std::array::from_fn(|i| p[i] - e[i]);
    let dot = |a: Vec3, b: Vec3| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let th = (fov_y_deg.to_radians() * 0.5).tan();
    let aspect = SIZE.0 as f32 / SIZE.1 as f32;
    let (x, yy, z) = (dot(v, r), dot(v, u), dot(v, f));
    [(x / (z * th * aspect) * 0.5 + 0.5) * SIZE.0 as f32, (0.5 - yy / (z * th) * 0.5) * SIZE.1 as f32]
}

/// Where the ray through pixel `q` of `cam` meets the level `y = level`.
fn unproject(cam: &CoreCamera, q: [f32; 2], level: f32) -> Vec3 {
    let Lens::Perspective { fov_y_deg } = cam.projection else { panic!("fixture: perspective") };
    let f = forward(cam.yaw_deg, cam.pitch_deg);
    let y = cam.yaw_deg.to_radians();
    let r = [y.cos(), 0.0, -y.sin()];
    let u = [f[1] * r[2] - f[2] * r[1], f[2] * r[0] - f[0] * r[2], f[0] * r[1] - f[1] * r[0]];
    let th = (fov_y_deg.to_radians() * 0.5).tan();
    let aspect = SIZE.0 as f32 / SIZE.1 as f32;
    let (nx, ny) = ((q[0] / SIZE.0 as f32 - 0.5) * 2.0, (0.5 - q[1] / SIZE.1 as f32) * 2.0);
    let d: Vec3 = std::array::from_fn(|i| f[i] + r[i] * nx * th * aspect + u[i] * ny * th);
    let e: Vec3 = std::array::from_fn(|i| cam.focus[i] - f[i] * cam.zoom);
    let t = (level - e[1]) / d[1];
    assert!(t > 0.0, "fixture: the level is ahead under {q:?}");
    std::array::from_fn(|i| e[i] + d[i] * t)
}

#[test]
fn collide_a_pan_drag_holds_the_grabbed_point_under_the_cursor_in_the_drawn_camera_while_held_up() {
    // Flat ground to level 10; the asked eye 1 voxel over it, under the clearance: the drawn
    // camera is held up the whole drag.
    assert!(C > 1.5, "fixture: an eye 1 voxel over the ground is held up");
    let flat: Top = |_x, _z| 10.0;
    let w = torus(N);
    let mut r = FreeRig::new(eye_at([30.3, 11.0, 40.7], 20.0, 30.0, 25.0));
    // The hand-worked projection agrees with the camera's own (convention check).
    let probe = [36.0, 10.0, 70.0];
    let mine = project(&r.target, probe);
    let core = r.target.view(SIZE).project(probe, SIZE).unwrap();
    assert!((mine[0] - core[0]).abs() < 0.05 && (mine[1] - core[1]).abs() < 0.05, "fixture: projection {mine:?} vs {core:?}");
    for _ in 0..240 {
        step_columns(&mut r, FRAME, w, flat);
    }
    let q0 = [520.0, 380.0];
    let p = unproject(&r.current, q0, 10.0);
    r.pan_grab(q0, Some(p), SIZE, w);
    for i in 1..=30 {
        let q = [q0[0] - 7.0 * i as f32, q0[1] - 4.0 * i as f32];
        r.pan_to(q, SIZE);
        for _ in 0..120 {
            step_columns(&mut r, FRAME, w, flat);
        }
        let c = r.current;
        assert!(c.eye()[1] - r.target.eye()[1] > 0.5, "fixture, step {i}: the drawn camera is held up");
        let at = project(&c, w.nearest(c.focus, p));
        assert!((at[0] - q[0]).abs() < 0.05 && (at[1] - q[1]).abs() < 0.05, "step {i}: the grabbed point is drawn at {at:?}, the cursor is at {q:?}");
    }
}

// --- R2: one nearness rule -------------------------------------------------------------------

fn make_host(cam: CoreCamera, map: Arc<PickMap>) -> Hosted {
    let root = crate::manifest_dir().join("../..");
    let host = Hosted::new(HostedOptions { config: root.join("config/desktop/terrarium.toml"), root, screen: SIZE, fps: 30.0, highlight_mix: 0.0 }).expect("host");
    host.set_free(true);
    host.with_free(|fs| fs.rig = Some(FreeRig::new(cam)));
    *host.shared.pick.lock().unwrap() = Some(map);
    host
}

fn rig(host: &Hosted) -> FreeRig {
    let mut out = None;
    host.with_free(|fs| out = fs.rig);
    out.expect("rig")
}

/// A pick map whose levels 0..`top` are solid everywhere (a torus `W` round, `H` high).
fn flat_map(top: u32) -> Arc<PickMap> {
    let config = cubarium_voxel::Config { width: W, depth: W, height: H, ..Default::default() };
    let projection = Projection::new(30.0, 2, 0, &config).unwrap();
    let mut solid = vec![0u64; (W * W * H) as usize / 64];
    solid[..(top * W * W) as usize / 64].fill(u64::MAX);
    Arc::new(PickMap::new(&projection, Arc::new(solid), &[], 0).wrapping_z(true))
}

/// A full wheel-in through the host on flat ground at level `top`, the app's frame rule
/// eased between notches: the drawn eye's lowest height over the ground.
fn wheel_in_lowest(pitch: f32, top: u32) -> f32 {
    let map = flat_map(top);
    let cam = CoreCamera::perspective([20.0, top as f32 + 2.0, 30.0], 40.0, pitch, free_cam::FOV_Y_DEG, 60.0);
    let host = make_host(cam, map.clone());
    let mut lowest = f32::MAX;
    for i in 0..300 {
        *host.shared.wheel_shown.lock().unwrap() = Some((rig(&host).current, SIZE));
        if i < 150 {
            host.free_wheel_zoom(0.8);
        }
        host.with_free(|fs| step_map(fs.rig.as_mut().unwrap(), FRAME, &*map));
        lowest = lowest.min(rig(&host).current.eye()[1] - top as f32);
    }
    lowest
}

#[test]
fn collide_the_wheel_an_orbit_tilted_down_and_a_pan_onto_a_plateau_come_equally_near_the_ground() {
    let tol = 5e-3;
    // The wheel: the eye stops where its box first touches the ground on the way to ZOOM_MIN
    // from the seen ground, whichever is first: C over it, or ZOOM_MIN sin t when that is higher.
    for pitch in [20.0f32, 50.0] {
        let lowest = wheel_in_lowest(pitch, 8);
        let want = C.max(ZOOM_MIN * pitch.to_radians().sin());
        assert!((lowest - want).abs() < tol, "wheel at {pitch}°: the eye's lowest is {lowest} over the ground (want {want})");
    }

    // An orbit drag about the ground at the focus, tilted all the way down: the asked eye,
    // `zoom` from the pivot at PITCH_MIN, is under the clearance.
    let ground: Top = |_x, _z| 8.0;
    let w = torus(N);
    let zoom = C.max(ZOOM_MIN) * 1.2;
    assert!(zoom * PITCH_MIN.to_radians().sin() < C, "fixture: tilted down the asked eye is under the clearance");
    let mut r = FreeRig::new(CoreCamera::perspective([40.0, 8.0, 40.0], 0.0, 60.0, free_cam::FOV_Y_DEG, zoom));
    r.grab(Some([40.0, 8.0, 40.0]), w);
    let mut lowest = f32::MAX;
    for i in 0..300 {
        if i < 60 {
            r.drag_orbit(0.0, -2.0);
        }
        step_columns(&mut r, FRAME, w, ground);
        lowest = lowest.min(r.current.eye()[1] - 8.0);
    }
    assert_eq!(r.target.pitch_deg, PITCH_MIN, "fixture: tilted all the way down");
    assert!((lowest - C).abs() < tol, "orbit: the eye's lowest is {lowest} over the ground (want the clearance {C})");

    // A pan from over low ground (level 2) onto a plateau (level 14, x >= 60): the asked eye
    // at 13 + C/2 is clear of the low ground and under the plateau's clearance.
    let plateau: Top = |x, _z| if (60..120).contains(&x.rem_euclid(N)) { 14.0 } else { 2.0 };
    let mut r = FreeRig::new(eye_at([30.3, 13.0 + 0.5 * C, 40.5], 90.0, 30.0, 20.0));
    let mut lowest = f32::MAX;
    for _ in 0..1200 {
        r.pan_views(0.0, 0.005);
        step_columns(&mut r, FRAME, w, plateau);
        let e = r.current.eye();
        if (60.0 + C + 1.0..120.0 - C - 1.0).contains(&e[0].rem_euclid(N as f32)) {
            lowest = lowest.min(e[1] - 14.0);
        }
    }
    assert!(lowest < f32::MAX, "fixture: the pan reached the plateau");
    assert!((lowest - C).abs() < tol, "pan: the eye's lowest over the plateau is {lowest} (want the clearance {C})");
}

// --- R4: the wheel counts a plant the middle shows -------------------------------------------

#[test]
fn collide_the_wheel_stops_zoom_min_short_of_a_plant_nearer_than_the_terrain() {
    let map = flat_map(8);
    let pitch = 35.0f32;
    let cam = CoreCamera::perspective([20.0, 20.0, 30.0], 0.0, pitch, free_cam::FOV_Y_DEG, 60.0);
    let (e, f) = (cam.eye(), forward(0.0, pitch));
    let ground_t = (e[1] - 8.0) / pitch.to_radians().sin();
    // A plant on the middle ray 20 voxels before the ground.
    let plant_t = ground_t - 20.0;
    let plant: Vec3 = std::array::from_fn(|i| e[i] + f[i] * plant_t);
    assert!((20.0 + ZOOM_MIN) * pitch.to_radians().sin() > C + 1.0, "fixture: ZOOM_MIN short of the plant the eye is well clear of the ground");
    let host = make_host(cam, map.clone());
    for i in 0..300 {
        let shown = rig(&host).current;
        let se = shown.eye();
        let d = (0..3).map(|k| (plant[k] - se[k]).powi(2)).sum::<f32>().sqrt();
        *host.shared.wheel_shown.lock().unwrap() = Some((shown, SIZE));
        *host.shared.wheel_seen.lock().unwrap() = Some(d);
        if i < 150 {
            host.free_wheel_zoom(0.8);
        }
        host.with_free(|fs| step_map(fs.rig.as_mut().unwrap(), FRAME, &*map));
    }
    let r = rig(&host);
    let w = map.wraps();
    assert!(same_point(r.target.focus, plant, w, 1e-2), "the wheel's focus {:?} is not the plant {plant:?}", r.target.focus);
    assert!((r.target.zoom - ZOOM_MIN).abs() < 1e-2, "a full wheel-in ends {} from the plant (want ZOOM_MIN)", r.target.zoom);
    let ce = r.current.eye();
    let d = (0..3).map(|k| (w.nearest(ce, plant)[k] - ce[k]).powi(2)).sum::<f32>().sqrt();
    assert!((d - ZOOM_MIN).abs() < 1e-2, "the drawn eye ends {d} from the plant");
}

// --- R1: the slicer ---------------------------------------------------------------------------

#[test]
fn collide_levels_the_slicer_hides_do_not_block_and_raising_it_lifts_the_still_camera_out() {
    let ground: Top = |_x, _z| 20.0;
    let w = torus(N);
    // The asked eye at y 12.2 inside ground to level 20; its box reaches down to 12.5 - C.
    let asked = eye_at([40.3, 12.2, 40.6], 30.0, 40.0, 15.0);
    let bottom = (12.2 - C).floor() as i32; // the level the box's bottom is in
    assert!(bottom >= 1, "fixture: the box's bottom is over level 0");
    // Sliced so the box's bottom level shows: it blocks, and the eye rises over it.
    let mut r = FreeRig::new(asked);
    r.set_slice(Some(bottom));
    settle(&mut r, 900, w, ground, "the bottom level shown");
    assert_landed_over_asked(&r, w, &columns_block(ground, Some(bottom)), "the bottom level shown");
    assert!((r.current.eye()[1] - (bottom as f32 + 1.0 + C)).abs() < 2e-3, "over the slice's top: {:?}", r.current.eye());
    // One level lower, all the box's levels are hidden: the drawn camera comes down onto the asked.
    r.set_slice(Some(bottom - 1));
    settle(&mut r, 900, w, ground, "the box's levels hidden");
    assert_landed_on_asked(&r, w, "the box's levels hidden");
    // The slice raised under the still camera: every frame clear, ending over the ground's top.
    r.set_slice(None);
    settle(&mut r, 900, w, ground, "the slice raised");
    assert_landed_over_asked(&r, w, &columns_block(ground, None), "the slice raised");
    assert!((r.current.eye()[1] - (20.0 + C)).abs() < 2e-3, "{:?}", r.current.eye());
}

// --- R5: unchanged where the rule does not apply ----------------------------------------------

#[test]
fn collide_orthographic_locked_lift_and_off_are_left_as_they_were() {
    let mesa: Top = |x, z| if (20..60).contains(&x.rem_euclid(N)) && (20..60).contains(&z.rem_euclid(N)) { 24.0 } else { 2.0 };
    let w = torus(N);
    // The asked perspective camera 5° down, 15 back from a focus at y 20 over the mesa's
    // middle: its eye (≈ 32.8, 21.3, 27.7) is inside the mesa (under its top 24).
    let asked = CoreCamera::perspective([40.3, 20.0, 40.6], 30.0, 5.0, free_cam::FOV_Y_DEG, 15.0);
    assert!(asked.eye()[1] < 24.0 && mesa(asked.eye()[0] as i32, asked.eye()[2] as i32) == 24.0, "fixture: the asked eye is inside the mesa");
    let run = |r: &mut FreeRig, collide: Collide| {
        for _ in 0..600 {
            r.advance_over(FRAME, w, collide, |x, z| Some(mesa(x, z)));
        }
    };
    // Off: the eye goes where the camera puts it.
    let mut r = FreeRig::new(CoreCamera::perspective([40.0, 30.0, 10.0], 30.0, 40.0, free_cam::FOV_Y_DEG, 30.0));
    r.target = asked;
    run(&mut r, Collide::Off);
    assert_eq!(r.current, r.target, "Off: the drawn camera lands on the asked one, inside the mesa");
    assert_eq!(r.clearance_offset(), [0.0; 3]);
    // Lift: only the tilt is raised, to keep the eye a margin over the columns round it.
    let mut r = FreeRig::new(CoreCamera::perspective([40.0, 30.0, 10.0], 30.0, 40.0, free_cam::FOV_Y_DEG, 30.0));
    r.target = asked;
    run(&mut r, Collide::Lift { margin: 1.0 });
    let c = r.current;
    assert_eq!(r.target.pitch_deg, asked.pitch_deg, "Lift: the asked tilt is kept");
    assert!(c.pitch_deg > asked.pitch_deg, "Lift: the drawn view tilts steeper");
    assert_eq!((c.focus, c.yaw_deg, c.zoom), (r.target.focus, asked.yaw_deg, asked.zoom), "Lift moves nothing but the tilt");
    assert!(c.eye()[1] >= 24.0 + 1.0 - 1e-2, "Lift: the eye {:?} is a margin over the mesa", c.eye());
    assert_eq!(r.clearance_offset(), [0.0; 3], "Lift adds no clearance offset");
    // Orthographic and locked, under the clearance: no offset; the drawn camera is the asked.
    let mut r = FreeRig::new(CoreCamera::orthographic([40.0, 30.0, 10.0], 30.0, 40.0, 60.0));
    r.target = CoreCamera::orthographic(asked.focus, 30.0, 20.0, 60.0);
    run(&mut r, CLEAR);
    assert_eq!(r.current, r.target, "orthographic: no rule");
    assert_eq!(r.clearance_offset(), [0.0; 3]);
    let mut r = FreeRig::new(asked);
    r.lock(30.0);
    run(&mut r, CLEAR);
    assert_eq!(r.current.projection, Lens::Orthographic, "fixture: locked is orthographic");
    assert_eq!(r.current, r.target, "locked: no rule");
    assert_eq!(r.clearance_offset(), [0.0; 3]);
}
