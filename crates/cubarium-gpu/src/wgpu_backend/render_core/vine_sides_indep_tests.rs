//! PIC-TESTS (independent pass on VINE-PREP): the sides a vine copy draws.
//!
//! Requirement: a quad that can face the eye is always drawn (never a hole), for perspective
//! and parallel cameras, with the horizon's bend on, for copies on any lap of the world; and
//! a copy's kept owner ranges cut to its sides still select exactly the quads in both.
//!
//! The oracle of facing is worked from each quad's corners as `mesh_raster.wgsl`'s `vsVine`
//! places them (its two triangles, `uv` (0,0) (1,0) (1,1) and (0,0) (1,1) (0,1)), lowered by the
//! bend's law (`k max(0, d - flat)^2` at ground distance `d` from `bend.at`), and a triangle
//! faces the eye when the eye is on the side its winding points to, the winding's sense taken
//! as the unbent quad's outward normal (the raster culls back faces). A GPU check of the same
//! rule against pixels is in `core_tests/vine_sides_indep.rs`.
//!
//! Random cases come from a fixed-seed generator (no proptest in this crate); a failure names
//! its case number and the brick, eye and bend.
use super::*;
use crate::wgpu_backend::render_core::{CoreCamera, CoreView, Projection, horizon::Bend};

/// SplitMix64: small, fixed-seed, enough for bounded random cases.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn f(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn i(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }
}

const NORMALS: [[f64; 3]; 6] = [[0., 0., -1.], [0., 1., 0.], [0., 0., 1.], [-1., 0., 0.], [1., 0., 0.], [0., -1., 0.]];

fn word(q: [u32; 3], side: u32, level: u32) -> u32 {
    q[0] | q[1] << 6 | q[2] << 12 | side << 18 | level << 21
}

/// Every side of a few cubes, grouped by side as the bake groups them: the brick's corners at
/// level 0, a cube of each level, and random ones.
fn mesh(rng: &mut Rng) -> Vec<[u32; 2]> {
    let mut cubes = vec![([0u32, 0, 0], 0u32), ([63, 63, 63], 0), ([0, 63, 0], 0), ([56, 56, 56], 3), ([8, 0, 48], 3), ([30, 2, 60], 1), ([12, 40, 4], 2)];
    for _ in 0..4 {
        let level = rng.i(0, 3) as u32;
        let q = [0; 3].map(|_| rng.i(0, 63) as u32 & !((1 << level) - 1));
        cubes.push((q, level));
    }
    (0..6u32).flat_map(|k| cubes.iter().map(move |&(q, l)| [word(q, k, l), 7])).collect()
}

/// Whether quad `w` of the copy at `origin` faces the eye: perspective at `eye`, or (`None`)
/// parallel looking along `forward`.
fn faces(w: u32, origin: [i32; 3], eye: Option<[f64; 3]>, forward: [f64; 3], bend: &Bend) -> bool {
    let q = [w & 63, (w >> 6) & 63, (w >> 12) & 63];
    let k = ((w >> 18) & 7) as usize;
    let cube = 1u32 << ((w >> 21) & 3);
    let n = NORMALS[k];
    let a = (0..3).find(|&i| n[i] != 0.0).unwrap();
    let pos = n[a] > 0.0;
    let uv = [[0u32, 0], [1, 0], [1, 1], [0, 0], [1, 1], [0, 1]];
    let corner = |i: usize| {
        let mut c = q;
        if pos {
            c[a] += cube;
        }
        let (u, v) = (uv[i][0], uv[i][1]);
        c[(a + 1) % 3] += if pos { u } else { v } * cube;
        c[(a + 2) % 3] += if pos { v } else { u } * cube;
        let p: [f64; 3] = std::array::from_fn(|j| f64::from(origin[j]) + f64::from(c[j]) / 8.0);
        let e = ((p[0] - f64::from(bend.at[0])).hypot(p[2] - f64::from(bend.at[1])) - f64::from(bend.flat)).max(0.0);
        ([p[0], p[1] - f64::from(bend.k) * e * e, p[2]], p)
    };
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    (0..2).any(|t| {
        let [(v0, f0), (v1, f1), (v2, f2)] = [corner(3 * t), corner(3 * t + 1), corner(3 * t + 2)];
        let sense = dot(cross(sub(f1, f0), sub(f2, f0)), n).signum();
        let m = cross(sub(v1, v0), sub(v2, v0)).map(|x| x * sense);
        match eye {
            Some(e) => dot(m, sub(e, v0)) > 0.0,
            None => dot(m, forward) < 0.0,
        }
    })
}

/// The quads a copy with `sides` draws (the whole mesh's runs).
fn drawn(faces: &[[u32; 2]], sides: u8) -> Vec<u32> {
    let mut out = Vec::new();
    side_runs(side_bounds(faces).as_ref(), faces.len() as u32, None, sides, |r| out.extend(r));
    out
}

/// A random view near `near`: a perspective eye somewhere round it (sometimes inside or beside
/// the brick) or a parallel camera; the bend on for half of them.
fn view(rng: &mut Rng, near: [f64; 3]) -> CoreView {
    let yaw = rng.f(0.0, 360.0) as f32;
    let pitch = rng.f(-30.0, 89.0) as f32;
    let reach = if rng.i(0, 3) == 0 { 10.0 } else { 120.0 };
    let eye: [f64; 3] = std::array::from_fn(|i| near[i] + rng.f(-reach, reach));
    let (y, p) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    let f = [y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()];
    let mut v = if rng.i(0, 2) == 0 {
        CoreCamera::orthographic(eye.map(|v| v as f32), yaw, pitch, rng.f(8.0, 200.0) as f32).view((320, 180))
    } else {
        let zoom = rng.f(5.0, 200.0);
        let cam = CoreCamera {
            focus: std::array::from_fn(|i| (eye[i] + f[i] * zoom) as f32),
            yaw_deg: yaw,
            pitch_deg: pitch,
            zoom: zoom as f32,
            projection: Projection::Perspective { fov_y_deg: rng.f(30.0, 90.0) as f32 },
            slice: None,
        };
        cam.view((320, 180))
    };
    if rng.i(0, 1) == 0 {
        let at = [near[0] + rng.f(-300.0, 300.0), near[2] + rng.f(-300.0, 300.0)].map(|v| v as f32);
        v.bend = Bend { at, k: rng.f(1.0 / 2000.0, 1.0 / 60.0) as f32, flat: rng.f(0.0, 80.0) as f32 };
    }
    v
}

/// The property: random bricks on any of five laps of a world 64, 256 or 512 round (x and z),
/// random eyes and bends, both projections; every quad that faces the eye is in the copy's
/// draw. The case is exercised: some sides are left out, and some quads face the eye only
/// through the bend.
#[test]
fn every_quad_that_can_face_the_eye_is_drawn_on_every_lap() {
    let mut rng = Rng(0x5eed_51de);
    let (mut left_out, mut bent_only, mut parallel, mut laps) = (0u64, 0u64, 0u64, 0u64);
    for case in 0..1500 {
        let width = [64, 256, 512][rng.i(0, 2) as usize];
        let lap = (rng.i(-2, 2), rng.i(-2, 2));
        laps += u64::from(lap != (0, 0));
        let origin = [8 * rng.i(0, width / 8 - 1) + lap.0 * width, 8 * rng.i(-2, 10), 8 * rng.i(0, width / 8 - 1) + lap.1 * width];
        let faces_list = mesh(&mut rng);
        let near: [f64; 3] = std::array::from_fn(|i| f64::from(origin[i]) + 4.0);
        let v = view(&mut rng, near);
        let perspective = v.rays.dir_x != [0.0; 3];
        parallel += u64::from(!perspective);
        let eye = perspective.then(|| v.eye.map(f64::from));
        let forward = v.forward.map(f64::from);
        let sides = Sides::of(&v).of_brick(origin);
        left_out += u64::from(6 - sides.count_ones());
        let d = drawn(&faces_list, sides);
        for (i, f) in faces_list.iter().enumerate() {
            if faces(f[0], origin, eye, forward, &v.bend) {
                assert!(d.contains(&(i as u32)),
                    "case {case}: quad {:#x} (side {}) of the copy at {origin:?} faces the eye and is not drawn: sides {sides:06b}, eye {:?}, forward {:?}, bend {:?}",
                    f[0], (f[0] >> 18) & 7, v.eye, v.forward, v.bend);
                if !v.bend.is_flat() {
                    bent_only += u64::from(!faces(f[0], origin, eye, forward, &Bend::default()));
                }
            }
        }
    }
    assert!(left_out > 1500, "nearly every side drawn: {left_out} left out");
    assert!(bent_only > 0, "no quad faces the eye only through the bend: the bend is not exercised");
    assert!(parallel > 200 && laps > 1000, "parallel {parallel}, off the first lap {laps}");
}

/// Kept owner ranges cut to the sides: the quads drawn are exactly those in a kept range whose
/// side is drawn, each once; a mesh not grouped by side is drawn whole whatever the sides; the
/// count the cap takes is the number drawn.
#[test]
fn owner_ranges_cut_to_sides_select_exactly_the_quads_in_both() {
    let mut rng = Rng(0x0dd5_1de5);
    for case in 0..2000 {
        let per: [u32; 6] = [0; 6].map(|_| rng.i(0, 5) as u32);
        let faces_list: Vec<[u32; 2]> = (0..6u32).flat_map(|k| (0..per[k as usize]).map(move |i| [word([i, 0, 0], k, 0), 0])).collect();
        let len = faces_list.len() as u32;
        // Sorted, disjoint ranges, some empty, or none (the whole mesh).
        let ranges: Option<Vec<std::ops::Range<u32>>> = (rng.i(0, 3) != 0).then(|| {
            let mut at = 0;
            let mut out = Vec::new();
            while at < len {
                let s = at + rng.i(0, 3) as u32;
                let e = (s + rng.i(0, 6) as u32).min(len);
                if s > len {
                    break;
                }
                out.push(s..e.max(s));
                at = e.max(s) + 1;
            }
            out
        });
        let sides = rng.i(0, 63) as u8;
        let side = |i: u32| (faces_list[i as usize][0] >> 18) & 7;
        let kept = |i: u32| ranges.as_ref().is_none_or(|r| r.iter().any(|r| r.contains(&i)));
        let by_hand: Vec<u32> = (0..len).filter(|&i| kept(i) && sides & (1 << side(i)) != 0).collect();
        let bounds = side_bounds(&faces_list);
        assert!(bounds.is_some(), "case {case}: a mesh grouped by side");
        let mut got = Vec::new();
        side_runs(bounds.as_ref(), len, ranges.as_deref(), sides, |r| got.extend(r));
        let mut sorted = got.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), got.len(), "case {case}: a quad drawn twice: {got:?}");
        assert_eq!(sorted, by_hand, "case {case}: sides {sides:06b}, per side {per:?}, ranges {ranges:?}");
        assert_eq!(side_quads(bounds.as_ref(), len, ranges.as_deref(), sides), by_hand.len() as u64, "case {case}: the count");
        // Not grouped (a side out of order): every kept quad, whatever the sides.
        if per.iter().filter(|&&n| n > 0).count() >= 2 {
            let mut mixed = faces_list.clone();
            mixed.reverse();
            assert_eq!(side_bounds(&mixed), None, "case {case}");
            let mut whole = Vec::new();
            side_runs(None, len, ranges.as_deref(), sides, |r| whole.extend(r));
            whole.sort_unstable();
            assert_eq!(whole, (0..len).filter(|&i| kept(i)).collect::<Vec<_>>(), "case {case}: ungrouped");
        }
    }
}
