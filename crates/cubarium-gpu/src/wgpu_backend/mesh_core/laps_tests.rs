//! WRAP-RENDER: the 2D laps ([`super::laps_2d`]) against hand-worked frusta, the ring's laps
//! unchanged, the torus slots' table, and the ≥ 1 px rule ([`super::px_reach`]).
//!
//! The oracle for a torus's laps is the frustum's own corners, not the plane enumeration
//! `laps_2d` does: the eight corners (the picture's four corner rays at the near plane and at
//! the reach), each of the twelve edges between them cut by the slab `y` in `0..h`; the x and z
//! extents of what is left are those of the frustum cut by the slab (a convex polytope's
//! extents are its vertices', and every vertex lies on a frustum edge or is a frustum corner).

use super::super::render_core::camera::{CoreCamera, NEAR};
use super::super::render_core::CoreView;
use super::{Laps, TORUS_LAPS, lap_entry, lap_table, laps, laps_2d, px_reach, LAP_STRIDE, LAPS};

const SIZE: (u32, u32) = (320, 180);
const WORLD: [f32; 3] = [64.0, 32.0, 64.0];

fn add(a: [f32; 3], b: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] + s * b[0], a[1] + s * b[1], a[2] + s * b[2]]
}

/// The frustum's eight corners: `(qx, qy, far)` bits.
fn corners(view: &CoreView) -> [[f32; 3]; 8] {
    let r = &view.rays;
    let (w, h) = (SIZE.0 as f32, SIZE.1 as f32);
    let parallel = r.dir_x == [0.0; 3] && r.dir_y == [0.0; 3];
    std::array::from_fn(|i| {
        let q = [if i & 1 == 0 { 0.0 } else { w }, if i & 2 == 0 { 0.0 } else { h }];
        let o = add(add(r.origin, r.origin_x, q[0]), r.origin_y, q[1]);
        let d = add(add(r.dir, r.dir_x, q[0]), r.dir_y, q[1]);
        // Perspective: view depth s along the unnormalised ray (its forward part is 1), NEAR
        // to the reach. Parallel: t along the unit direction, 0 to the reach.
        let s = match (parallel, i & 4 == 0) {
            (false, true) => NEAR,
            (false, false) => r.reach,
            (true, true) => 0.0,
            (true, false) => r.reach,
        };
        add(o, d, s)
    })
}

/// The laps the frustum cut by the slab `y` in `0..h` meets, by its edges.
fn laps_by_edges(view: &CoreView, [w, h, d]: [f32; 3], what: &str) -> Laps {
    let c = corners(view);
    let mut pts = Vec::new();
    for i in 0..8usize {
        for bit in [1, 2, 4] {
            let j = i | bit;
            if j == i {
                continue;
            }
            let (a, b) = (c[i], c[j]);
            for p in [a, b] {
                if (0.0..=h).contains(&p[1]) {
                    pts.push(p);
                }
            }
            for y in [0.0, h] {
                let t = (y - a[1]) / (b[1] - a[1]);
                if (0.0..=1.0).contains(&t) {
                    pts.push(add(a, [b[0] - a[0], b[1] - a[1], b[2] - a[2]], t));
                }
            }
        }
    }
    assert!(!pts.is_empty(), "the view misses the slab");
    let ext = |k: usize| pts.iter().map(|p| p[k]).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let ((x0, x1), (z0, z1)) = (ext(0), ext(2));
    // Not on a lap boundary, so the f32 corners and the f64 planes cannot round apart.
    for (v, n) in [(x0, w), (x1, w), (z0, d), (z1, d)] {
        let f = (v / n).fract().abs();
        assert!(what == "full zoom" || (f > 0.01 && f < 0.99), "{what}: a fixture extent {v} sits on a lap boundary of {n}");
    }
    let range = |lo: f32, hi: f32, n: f32| {
        let a = (lo / n).floor() as i32;
        a..((hi / n).floor() as i32 + 1).max(a)
    };
    Laps { x: range(x0, x1, w), z: range(z0, z1, d) }
}

fn views() -> Vec<(&'static str, CoreView)> {
    vec![
        ("close, mid-world", CoreCamera::perspective([40.0, 10.0, 40.0], 30.0, 40.0, 60.0, 60.0).view(SIZE)),
        ("at the corner where both seams meet", CoreCamera::perspective([2.0, 6.0, 3.0], 20.0, 50.0, 60.0, 40.0).view(SIZE)),
        ("high, near straight down", CoreCamera::perspective([33.0, 0.0, 29.0], 10.0, 80.0, 60.0, 300.0).view(SIZE)),
        ("low, toward the far laps", CoreCamera::perspective([20.0, 8.0, 50.0], 135.0, 15.0, 60.0, 80.0).view(SIZE)),
        ("orthographic", CoreCamera::orthographic([30.0, 4.0, 34.0], 60.0, 45.0, 140.0).view(SIZE)),
    ]
}

/// A torus's laps are the frustum's, cut by the slab in y alone, in both directions.
#[test]
fn torus_laps_are_the_frustum_cut_by_the_slab_in_y() {
    let mut met_both = false;
    for (what, view) in views() {
        let got = laps_2d(&view, WORLD, true, 0.0);
        let want = laps_by_edges(&view, WORLD, what);
        assert_eq!(got, want, "{what}");
        met_both |= got.x.len() > 1 && got.z.len() > 1;
    }
    assert!(met_both, "no fixture view meets more than one lap both ways");
}

/// At the corner where both seams meet, a close view sees the laps either side of both.
#[test]
fn a_view_over_the_corner_sees_laps_either_side_of_both_seams() {
    let view = CoreCamera::perspective([2.0, 6.0, 3.0], 20.0, 50.0, 60.0, 40.0).view(SIZE);
    let l = laps_2d(&view, WORLD, true, 0.0);
    assert!(l.x.contains(&-1) && l.x.contains(&0) && l.z.contains(&-1) && l.z.contains(&0), "{l:?}");
    // Every pair the rectangle holds is iterated once, x fastest.
    let pairs: Vec<_> = l.iter().collect();
    assert_eq!(pairs.len(), l.len());
    assert_eq!(pairs[0], (l.x.start, l.z.start));
    assert_eq!(pairs[1].1, l.z.start);
}

/// A ring's laps are exactly today's: one row in x, `laps`', at every margin.
#[test]
fn ring_laps_are_todays() {
    for (what, view) in views() {
        for margin in [0.0, 8.0, 48.0] {
            assert_eq!(laps_2d(&view, WORLD, false, margin), Laps { x: laps(&view, WORLD, margin), z: 0..1 }, "{what}, margin {margin}");
        }
    }
}

/// A view far out reaches past the laps the table holds: each axis is kept to them.
#[test]
fn torus_laps_stay_within_the_table() {
    let view = CoreCamera::perspective([32.0, 0.0, 32.0], 0.0, 70.0, 60.0, 4000.0).view(SIZE);
    let l = laps_2d(&view, [16.0, 8.0, 16.0], true, 0.0);
    assert_eq!((l.x.clone(), l.z.clone()), (-TORUS_LAPS..TORUS_LAPS, -TORUS_LAPS..TORUS_LAPS), "{l:?}");
}

/// A view whose reach ends above the slab meets no lap (a torus has no beside).
#[test]
fn a_view_from_past_its_reach_above_the_slab_meets_no_lap() {
    let view = CoreCamera::perspective([32.0, 3000.0, 32.0], 0.0, 60.0, 60.0, 10.0).view(SIZE);
    assert!(laps_2d(&view, WORLD, true, 0.0).is_empty(), "{:?}", laps_2d(&view, WORLD, true, 0.0));
}

/// The torus's slot of each pair is its entry in the table, the table holds the pair and the
/// slot (`rcLapsOf`'s inverse: `(slot % 64 - 32, slot / 64 - 32)`), and the ring's table is
/// today's (lap `i - LAPS` at entry `i`).
#[test]
fn the_lap_tables_name_each_lap_by_its_entry() {
    let t = lap_table(true);
    let n = 2 * TORUS_LAPS;
    assert_eq!(t.len(), (n * n) as usize * LAP_STRIDE as usize);
    let mut seen = std::collections::BTreeSet::new();
    for kz in -TORUS_LAPS..TORUS_LAPS {
        for kx in -TORUS_LAPS..TORUS_LAPS {
            let slot = Laps::slot(kx, kz);
            assert!(seen.insert(slot), "slot {slot} twice");
            assert_eq!(lap_entry(true, kx, kz), slot);
            assert_eq!(((slot as i32) % 64 - 32, (slot as i32) / 64 - 32), (kx, kz), "rcLapsOf's decode");
            let e: [f32; 4] = bytemuck::pod_read_unaligned(&t[slot as usize * LAP_STRIDE as usize..][..16]);
            assert_eq!(e, [kx as f32, kz as f32, slot as f32, 0.0]);
        }
    }
    assert!(seen.iter().all(|&s| s < 4096), "a slot past twelve bits");
    let r = lap_table(false);
    assert_eq!(r.len(), (2 * LAPS) as usize * LAP_STRIDE as usize);
    for lap in -LAPS..LAPS {
        let i = lap_entry(false, lap, 0) as usize;
        let e: [f32; 4] = bytemuck::pod_read_unaligned(&r[i * LAP_STRIDE as usize..][..16]);
        assert_eq!(e, [lap as f32, 0.0, 0.0, 0.0]);
    }
}

/// The ≥ 1 px rule: a voxel at view depth `t` is `1 / (t |dir_x|)` px across; a box whose
/// nearest point is nearer than `1 / |dir_x|` passes, one farther does not; parallel rays pass
/// everywhere.
#[test]
fn px_reach_keeps_boxes_a_voxel_of_which_is_still_a_pixel() {
    let view = CoreCamera::perspective([0.0, 0.0, 0.0], 0.0, 0.0, 60.0, 50.0).view(SIZE);
    let s = view.rays.dir_x.iter().map(|v| v * v).sum::<f32>().sqrt();
    let limit = 1.0 / s;
    let (e, f) = (view.rays.origin, view.forward);
    let at = |t: f32| add(e, f, t);
    let unit = |p: [f32; 3]| (p.map(|v| v - 0.5), p.map(|v| v + 0.5));
    let (lo, hi) = unit(at(0.9 * limit));
    assert!(px_reach(&view, lo, hi), "a voxel at 0.9 of the limit");
    let (lo, hi) = unit(at(1.1 * limit + 2.0));
    assert!(!px_reach(&view, lo, hi), "a voxel past the limit");
    // A box behind the eye reaching round it holds the eye's own depth: passes.
    let (lo, hi) = (at(-10.0).map(|v| v - 20.0), at(-10.0).map(|v| v + 20.0));
    assert!(px_reach(&view, lo, hi));
    let ortho = CoreCamera::orthographic([0.0; 3], 0.0, 30.0, 100.0).view(SIZE);
    let far = add(ortho.rays.origin, ortho.forward, 10_000.0);
    assert!(px_reach(&ortho, far, far.map(|v| v + 1.0)));
}

/// Full zoom, both presets, seam and mid-world focuses, and shallow through overhead views.
/// The oracle never clamps to the table: a cap that drops a visible lap must fail here.
#[test]
fn full_zoom_covers_512_and_256_torus_frusta() {
    use super::super::render_core::camera::{PITCH_MIN, ZOOM_MAX};
    for side in [256.0, 512.0, 1024.0] {
        let dims = [side, 128.0, side];
        for x in [0.5, side - 0.5] {
            for z in [0.5, side - 0.5] {
                for yaw in [0.0, 30.0, 90.0, 135.0, 180.0, 270.0] {
                    for pitch in [PITCH_MIN, 15.0, 35.0, 70.0, 90.0] {
                        let view = CoreCamera::perspective([x, 40.0, z], yaw, pitch, 60.0, ZOOM_MAX).view(SIZE);
                        assert_eq!(laps_2d(&view, dims, true, 0.0), laps_by_edges(&view, dims, "full zoom"), "side {side}, focus {x},{z}, yaw {yaw}, pitch {pitch}");
                    }
                }
            }
        }
    }
}

/// TORUS-VIS: 64-bit (`[u16; 4]`) sample packing round-trips losslessly across all allowed
/// torus worlds (`W, D <= 1024`, `H <= 256`, `kx, kz in -TORUS_LAPS..TORUS_LAPS`, `k in 0..6`,
/// `plane in 0..16`, `at in 0..=0xFFFF`).
#[test]
fn torus_visibility_64_bit_packing_round_trips_every_allowed_field() {
    let span = (2 * TORUS_LAPS) as i32;
    for &(cx, cy, cz) in &[(0u32, 0u32, 0u32), (1, 1, 1), (511, 127, 511), (512, 128, 512), (1023, 255, 1023)] {
        for kx in [-TORUS_LAPS, -16, -1, 0, 1, 15, TORUS_LAPS - 1] {
            for kz in [-TORUS_LAPS, -16, -1, 0, 1, 15, TORUS_LAPS - 1] {
                let slot = Laps::slot(kx, kz);
                assert!(slot < 4096);
                let cell = (cx & 0x3FF) | ((cy & 0xFF) << 10) | ((cz & 0x3FF) << 18) | ((slot >> 8) << 28);
                let lap_bits = (slot & 0xFF) << 8;
                for k in 0..6u32 {
                    for plane in [0u32, 1, 8, 15] {
                        for at in [0u32, 0x0102, 0x7F80, 0xFFFF] {
                            let v = [cell & 0xFFFF, cell >> 16, at, 1 | (k << 1) | (plane << 4) | lap_bits];
                            assert!(v.iter().all(|&x| x <= 0xFFFF), "overflows u16: {v:?}");
                            let dec_cell = v[0] | (v[1] << 16);
                            let dec_slot = ((v[3] >> 8) | ((dec_cell >> 28) << 8)) as i32;
                            assert_eq!((dec_slot % span - TORUS_LAPS, dec_slot / span - TORUS_LAPS), (kx, kz));
                            assert_eq!(dec_cell & 0x3FF, cx);
                            assert_eq!((dec_cell >> 10) & 0xFF, cy);
                            assert_eq!((dec_cell >> 18) & 0x3FF, cz);
                            assert_eq!((v[3] >> 1) & 7, k);
                            assert_eq!((v[3] >> 4) & 15, plane);
                            assert_eq!(v[2], at);
                        }
                    }
                }
            }
        }
    }
}
