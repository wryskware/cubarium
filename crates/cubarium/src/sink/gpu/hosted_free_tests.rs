//! RCG-TESTS: independent checks of the app's free camera (RC-GODOT) that need no GPU:
//! the rig's easing, the slicer's stepping, today's framing, the surface texel's decode and
//! the highest solid level. Expectations come from the contract (rc-godot brief), today's
//! projection (`crate::voxel::project`) and the layout `shaders/rcore.wgsl` documents.
use super::free_cam::{FreeRig, SurfaceHit, step_slice, today_framing};
use super::*;
use cubarium_gpu::wgpu_backend::render_core::Projection as CoreProjection;

#[path = "hosted_rb_untangle_cpu_tests.rs"]
mod rb_untangle;

const RING: u32 = 1000;

fn rig_at(focus: [f32; 3], yaw: f32) -> FreeRig {
    let mut r = FreeRig::new(CoreCamera::perspective(focus, yaw, 30.0, free_cam::FOV_Y_DEG, 80.0));
    r.ease_s = 0.1;
    r
}

/// The short signed way from `a` to `b`, degrees, in (-180, 180].
fn yaw_gap(a: f32, b: f32) -> f32 {
    let d = (b - a).rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

/// The short signed way from `a` to `b` round a ring `w` wide.
fn ring_gap(a: f32, b: f32, w: f32) -> f32 {
    let d = (b - a).rem_euclid(w);
    if d > w * 0.5 { d - w } else { d }
}

/// Every eased quantity's signed distance still to go: focus x (round the ring), y, z, yaw
/// (the short way), pitch, ln zoom.
fn gaps(r: &FreeRig) -> [f32; 6] {
    let (t, c) = (r.target, r.current);
    [
        ring_gap(c.focus[0], t.focus[0], RING as f32),
        t.focus[1] - c.focus[1],
        t.focus[2] - c.focus[2],
        yaw_gap(c.yaw_deg, t.yaw_deg),
        t.pitch_deg - c.pitch_deg,
        t.zoom.ln() - c.zoom.ln(),
    ]
}

#[test]
fn the_ease_closes_every_gap_without_overshoot_and_lands_exactly() {
    let mut r = rig_at([500.0, 10.0, 20.0], 40.0);
    r.orbit(130.0, 35.0); // yaw 170, pitch 65
    r.zoom_by(3.0);
    r.target.pan(37.0, -12.0);
    r.target.focus[1] = 3.0;
    let start = gaps(&r);
    assert!(start.iter().all(|g| g.abs() > 0.1), "every quantity starts away: {start:?}");
    // Uneven frames, a long hitch (the presenter caps dt at 0.25 s) among them.
    let dts = [1.0 / 60.0, 1.0 / 144.0, 0.25, 1.0 / 30.0, 0.004];
    let mut prev = start;
    let mut landed = false;
    for i in 0..400 {
        r.advance(dts[i % dts.len()], RING);
        let g = gaps(&r);
        for k in 0..6 {
            assert!(g[k] == 0.0 || g[k].signum() == start[k].signum(), "quantity {k} overshot at step {i}: {g:?}");
            assert!(g[k].abs() <= prev[k].abs() + 1e-5, "quantity {k} moved away at step {i}: {:?} -> {g:?}", prev);
        }
        prev = g;
        if r.current == r.target {
            landed = true;
            break;
        }
    }
    assert!(landed, "the drawn camera lands on the asked one exactly: {:?} vs {:?}", r.current, r.target);
    assert!(!r.advance(1.0 / 60.0, RING), "a landed camera reports no move");
}

/// An exponential ease is frame-rate independent: two half frames go as far as one whole.
#[test]
fn the_ease_goes_as_far_in_two_half_frames_as_in_one_frame() {
    let start = {
        let mut r = rig_at([300.0, 10.0, 20.0], 10.0);
        r.orbit(60.0, 20.0);
        r.zoom_by(0.25);
        r.target.pan(40.0, 25.0);
        r.target.focus[1] = 2.0;
        r
    };
    let (mut one, mut two) = (start, start);
    one.advance(1.0 / 30.0, RING);
    two.advance(1.0 / 60.0, RING);
    two.advance(1.0 / 60.0, RING);
    let (a, b) = (one.current, two.current);
    for i in 0..3 {
        assert!((a.focus[i] - b.focus[i]).abs() < 1e-3, "focus {i}: {} vs {}", a.focus[i], b.focus[i]);
    }
    assert!((a.yaw_deg - b.yaw_deg).abs() < 1e-3, "yaw: {} vs {}", a.yaw_deg, b.yaw_deg);
    assert!((a.pitch_deg - b.pitch_deg).abs() < 1e-3, "pitch: {} vs {}", a.pitch_deg, b.pitch_deg);
    assert!((a.zoom / b.zoom - 1.0).abs() < 1e-4, "zoom: {} vs {}", a.zoom, b.zoom);
    // And it really moved part way (not a snap, not standing still).
    let g = gaps(&one);
    let g0 = gaps(&start);
    for k in 0..6 {
        assert!(g[k].abs() < g0[k].abs() * 0.95 && g[k].abs() > g0[k].abs() * 0.05, "quantity {k} part way: {g:?} of {g0:?}");
    }
}

#[test]
fn no_time_moves_nothing_and_a_zero_ease_snaps() {
    let mut r = rig_at([100.0, 5.0, 5.0], 0.0);
    r.orbit(45.0, 10.0);
    let before = r.current;
    assert!(!r.advance(0.0, RING), "dt 0 does not move");
    assert!(!r.advance(-0.5, RING), "a negative dt does not move");
    assert_eq!(r.current, before);
    r.ease_s = 0.0;
    assert!(r.advance(1.0 / 60.0, RING));
    assert_eq!(r.current, r.target, "ease 0 lands in one frame");
}

#[test]
fn yaw_takes_the_short_way_round_in_both_directions() {
    for (from, turn) in [(350.0f32, 20.0f32), (10.0, -20.0), (170.0, 20.0), (190.0, -20.0)] {
        let mut r = rig_at([100.0, 5.0, 5.0], from);
        r.orbit(turn, 0.0);
        let to = r.target.yaw_deg;
        for i in 0..400 {
            r.advance(1.0 / 60.0, RING);
            let y = r.current.yaw_deg;
            // Within the 20° arc between them, never the 340° one.
            let along = yaw_gap(from, y);
            assert!(along * turn.signum() >= -1e-4 && along.abs() <= 20.0 + 1e-3, "{from} -> {to}, step {i}: drawn {y}");
            assert!((0.0..360.0).contains(&y), "drawn yaw kept in [0, 360): {y}");
        }
        assert_eq!(r.current.yaw_deg, to, "{from} -> {to} lands");
    }
}

/// A pan back across x = 0 eases backward over the seam: the drawn focus stays on the first
/// lap, never runs forward round the ring, and the asked focus moves to the same lap.
#[test]
fn a_pan_back_across_the_seam_eases_the_short_way() {
    let mut r = rig_at([5.0, 5.0, 5.0], 0.0);
    r.target.pan(-20.0, 0.0); // asked x -15: 985 on the first lap
    let mut prev = ring_gap(r.current.focus[0], r.target.focus[0], RING as f32);
    assert!((prev + 20.0).abs() < 1e-3, "asked 20 voxels back: {prev}");
    for i in 0..400 {
        r.advance(1.0 / 60.0, RING);
        let x = r.current.focus[0];
        assert!((0.0..RING as f32).contains(&x), "drawn focus on the first lap at step {i}: {x}");
        assert!(x <= 5.0 + 1e-3 || x >= 985.0 - 1e-3, "drawn focus between 985 and 5 the short way, step {i}: {x}");
        let gap = r.target.focus[0] - x;
        assert!(gap.abs() <= 20.0 + 1e-3, "the asked focus is kept beside the drawn one (no lap apart), step {i}: gap {gap}");
        let g = ring_gap(x, r.target.focus[0], RING as f32);
        assert!(g <= 1e-4 && g.abs() <= prev.abs() + 1e-4, "closing backward, step {i}: {prev} -> {g}");
        prev = g;
    }
    assert!((r.current.focus[0] - 985.0).abs() < 1e-2, "landed at 985: {}", r.current.focus[0]);
}

#[test]
fn the_slice_shows_at_once_not_eased() {
    let mut r = rig_at([100.0, 5.0, 5.0], 0.0);
    r.set_slice(Some(12));
    assert_eq!((r.target.slice, r.current.slice), (Some(12), Some(12)));
    assert_eq!(r.camera().view((64, 48)).slice, Some(12), "the drawn view hides above 12 now");
    r.set_slice(None);
    assert_eq!(r.camera().slice, None);
}

// ---- the slicer -------------------------------------------------------------------------

/// The level shown as a number (None shows everything: above any level).
fn shown(s: Option<i32>) -> i64 {
    s.map_or(i64::MAX, i64::from)
}

#[test]
fn slicer_steps_by_hand() {
    let top = 30;
    assert_eq!(step_slice(None, -1, top), Some(29), "the first step down cuts the highest solid level");
    assert_eq!(step_slice(Some(29), -1, top), Some(28), "a later step cuts one more level");
    assert_eq!(step_slice(None, -4, top), Some(26), "four steps at once");
    assert_eq!(step_slice(Some(2), -5, top), Some(0), "clamped at the floor");
    assert_eq!(step_slice(Some(0), -1, top), Some(0), "the floor holds");
    assert_eq!(step_slice(Some(28), 1, top), Some(29), "a step up shows one more level");
    assert_eq!(step_slice(Some(29), 1, top), None, "stepping up past the cut shows everything");
    assert_eq!(step_slice(Some(10), 100, top), None, "a long step up shows everything");
    assert_eq!(step_slice(None, 1, top), None, "everything shown stays so");
    assert_eq!(step_slice(None, 0, top), None);
    assert_eq!(step_slice(Some(7), 0, top), Some(7), "no step, no change");
}

/// Laws over every start at or below the top: more steps never show less, a step down from
/// a cut never shows everything, down-then-up returns where it started (away from the floor),
/// and a level is never below 0 nor a cut at or above the top (showing all is `None`).
#[test]
fn slicer_laws() {
    for top in [1, 2, 7, 40] {
        let starts: Vec<Option<i32>> = std::iter::once(None).chain((0..top).map(Some)).collect();
        for &s in &starts {
            let mut last = i64::MIN;
            for steps in -8..=8 {
                let n = step_slice(s, steps, top);
                assert!(shown(n) >= last, "top {top} from {s:?}: {steps} steps shows less than {} steps", steps - 1);
                last = shown(n);
                if let Some(l) = n {
                    assert!((0..top).contains(&l), "top {top} from {s:?} by {steps}: level {l}");
                }
                if steps < 0 {
                    assert!(n.is_some(), "top {top} from {s:?}: a step down never shows everything");
                }
            }
            // Down k then up k comes back, when the way down did not reach the floor.
            for k in 1..4 {
                if s.unwrap_or(top) - k >= 0 {
                    let down = step_slice(s, -k, top);
                    assert_eq!(step_slice(down, k, top), s, "top {top} from {s:?}: down {k} then up {k}");
                }
            }
        }
    }
}

/// DEFECT (RCG-TESTS, 2026-10-20): with the cut above the highest solid level (set through
/// `free_set_slice`, or after the world's top falls), a step down shows everything (`None`)
/// rather than cutting: the Alt+wheel step down does nothing visible and drops the cut.
/// Expected either "first step cuts the highest solid level" (Some(top - 1)) or "one level"
/// (Some(level - 1)); never None.
#[test]
fn defect_a_step_down_from_a_cut_above_the_top_never_shows_everything() {
    let top = 30;
    let n = step_slice(Some(top + 5), -1, top);
    assert!(n.is_some(), "a step down from Some({}) with top {top} gave {n:?}", top + 5);
}

// ---- today's framing --------------------------------------------------------------------

fn world(width: u32, height: u32, depth: u32) -> cubarium_voxel::Config {
    cubarium_voxel::Config { width, height, depth, ..Default::default() }
}

/// The focus is the world point today's view draws at the picture's middle: the centre of a
/// voxel's front face (today's `front_rect`), at that face's depth.
#[test]
fn todays_framing_focuses_on_the_point_todays_view_draws_at_the_middle() {
    for (tilt, px, cell) in [(30.0, 4, (3u32, 2u32, 5u32)), (40.0, 6, (11, 7, 2)), (20.0, 5, (0, 0, 9))] {
        let p = crate::voxel::project::Projection::new(tilt, px, 0, &world(16, 8, 10)).unwrap();
        let (col, row, w, h) = p.front_rect(i64::from(cell.0), cell.1, cell.2);
        let centre = [col as f32 + w as f32 * 0.5, row as f32 + h as f32 * 0.5];
        let size = (1280, 720);
        let today_tilt = (p.rise as f32).atan2(p.s as f32).to_degrees();
        let c = today_framing(p.s, p.rise, p.base, centre, Some(cell.2 as f32), p.depth, today_tilt, 50.0, size);
        let want = [cell.0 as f32 + 0.5, cell.1 as f32 + 0.5, cell.2 as f32];
        for i in 0..3 {
            assert!((c.focus[i] - want[i]).abs() < 1e-4, "tilt {tilt} s {px}: focus {:?}, want {want:?}", c.focus);
        }
        // Turned and tilted as today's camera: it looks along today's view ray (0, -rise, s).
        let (f, _, _) = c.basis();
        let n = ((p.rise * p.rise + p.s * p.s) as f32).sqrt();
        let today = [0.0, -(p.rise as f32) / n, p.s as f32 / n];
        for i in 0..3 {
            assert!((f[i] - today[i]).abs() < 1e-4, "forward {f:?} along today's ray {today:?}");
        }
        // `across` voxels span the picture's width at the focus, centred on it.
        let v = c.view(size);
        let (_, right, _) = c.basis();
        let at = |k: f32| v.project([c.focus[0] + right[0] * k, c.focus[1] + right[1] * k, c.focus[2] + right[2] * k], size).unwrap();
        let (mid, l, r) = (at(0.0), at(-25.0), at(25.0));
        assert!((mid[0] - 640.0).abs() < 0.5 && (mid[1] - 360.0).abs() < 0.5, "focus at the middle: {mid:?}");
        assert!(l[0].abs() < 0.5 && (r[0] - 1280.0).abs() < 0.5, "50 voxels edge to edge: {l:?} {r:?}");
        assert!(matches!(c.projection, CoreProjection::Perspective { .. }));
    }
}

#[test]
fn todays_framing_without_a_ground_depth_takes_the_strips_middle_and_stays_above_the_floor() {
    let p = crate::voxel::project::Projection::new(30.0, 4, 0, &world(16, 8, 10)).unwrap();
    let (s, rise, base) = (p.s, p.rise, p.base);
    // The front face of (3, 2, 5), seen with no ground: z = depth / 2 = 5, the same point.
    let centre = [14.0, (base - 12 - 10 + 2) as f32];
    for ground in [None, Some(f32::NAN), Some(f32::INFINITY)] {
        let c = today_framing(s, rise, base, centre, ground, 10, 30.0, 40.0, (800, 600));
        assert!((c.focus[2] - 5.0).abs() < 1e-5 && (c.focus[1] - 2.5).abs() < 1e-4, "{ground:?}: {:?}", c.focus);
    }
    // A raster row at the floor line seen deep: the ray is under the floor there; the focus
    // is held at level 0, not below the world.
    let c = today_framing(s, rise, base, [14.0, base as f32], Some(9.0), 10, 30.0, 40.0, (800, 600));
    assert_eq!(c.focus[1], 0.0, "{:?}", c.focus);
    assert!(c.focus.iter().all(|v| v.is_finite()));
}

// ---- the surface texel ------------------------------------------------------------------

/// The texel as `shaders/rcore.wgsl`'s header documents it, built independently.
#[allow(clippy::too_many_arguments)]
fn texel(cell: [u32; 3], face: u32, du: u32, dv: u32, kind: u32, material: u32, bands: u32, depth: f32) -> [u32; 4] {
    [
        cell[0] | cell[1] << 12 | cell[2] << 21,
        face | du << 3 | dv << 7 | kind << 11 | material << 13 | bands << 15,
        depth.to_bits(),
        0,
    ]
}

#[test]
fn a_surface_texel_decodes_every_field_at_its_extremes_without_crosstalk() {
    // Every field at its largest at once: masks too wide or too narrow show here.
    let t = texel([4095, 511, 2047], 5, 15, 15, 1, 3, 31, 1234.5);
    assert_eq!(
        SurfaceHit::decode(t),
        Some(SurfaceHit { cell: [4095, 511, 2047], face: 5, kind: 1, material: 3, depth: 1234.5, plant_slot: None })
    );
    // RF-SWITCH 3: a kind-2 pixel's bits from 13 are its plant slot plus one, never a material.
    let mut p = texel([4095, 511, 2047], 5, 15, 15, 2, 0, 0, 1234.5);
    p[1] |= 77 << cubarium_gpu::wgpu_backend::life_feed::PLANT_PICK_SHIFT;
    let hit = SurfaceHit::decode(p).unwrap();
    assert_eq!((hit.kind, hit.material, hit.plant_slot), (2, 0, Some(76)));
    // One field at a time at its largest, the rest small: no field leaks into another.
    let cases = [
        ([4095, 1, 1], 0, 0, 0, 1, 0, 0),
        ([1, 511, 1], 0, 0, 0, 1, 0, 0),
        ([1, 1, 2047], 0, 0, 0, 1, 0, 0),
        ([1, 1, 1], 4, 0, 0, 1, 0, 0),
        ([1, 1, 1], 0, 15, 0, 1, 0, 0),
        ([1, 1, 1], 0, 0, 15, 1, 0, 0),
        ([1, 1, 1], 0, 0, 0, 2, 0, 0),
        ([1, 1, 1], 0, 0, 0, 1, 3, 0),
        ([1, 1, 1], 0, 0, 0, 1, 0, 31),
    ];
    for (cell, face, du, dv, kind, material, bands) in cases {
        let hit = SurfaceHit::decode(texel(cell, face, du, dv, kind, material, bands, 0.25)).unwrap();
        let material = if kind == 2 { 0 } else { material };
        assert_eq!(hit, SurfaceHit { cell, face, kind, material, depth: 0.25, plant_slot: None }, "{cell:?} face {face} du {du} dv {dv} kind {kind} mat {material} bands {bands}");
    }
}

#[test]
fn the_sky_texel_and_a_kindless_texel_are_no_hit() {
    // The core writes the sky as (0, 7).
    assert_eq!(SurfaceHit::decode([0, 7, 1e30f32.to_bits(), 0]), None);
    assert_eq!(SurfaceHit::decode(texel([3, 4, 5], 7, 0, 0, 0, 0, 0, 1e30)), None);
    // Kind 0 is sky whatever the face says.
    assert_eq!(SurfaceHit::decode(texel([3, 4, 5], 1, 0, 0, 0, 0, 0, 3.0)), None);
    // A real hit at cell 0 and face 0 (the front) is not mistaken for sky.
    assert!(SurfaceHit::decode(texel([0, 0, 0], 0, 0, 0, 1, 0, 0, 3.0)).is_some());
}

// ---- the highest solid level ------------------------------------------------------------

fn map(w: u32, h: u32, d: u32, solid: &[(u32, u32, u32)]) -> PickMap {
    let proj = crate::voxel::project::Projection::new(30.0, 2, 0, &world(w, h, d)).unwrap();
    let mut bits = vec![0u64; ((w * h * d) as usize).div_ceil(64)];
    for &(x, y, z) in solid {
        // The world's own order: (y · depth + z) · width + x.
        let i = ((y * d + z) * w + x) as usize;
        bits[i / 64] |= 1 << (i % 64);
    }
    PickMap::new(&proj, Arc::new(bits), &[], 0)
}

/// Every voxel alone in worlds whose layers straddle 64-bit words (15 a layer), fill one
/// word exactly (64), and span several words (90): its own level is the top.
#[test]
fn the_top_solid_level_is_the_level_of_the_one_solid_voxel_wherever_it_is() {
    for (w, h, d) in [(5, 7, 3), (8, 4, 8), (10, 5, 9)] {
        for y in 0..h {
            for z in 0..d {
                for x in 0..w {
                    let m = map(w, h, d, &[(x, y, z)]);
                    assert_eq!(top_solid(&m), y as i32, "{w}x{h}x{d}: only ({x}, {y}, {z}) solid");
                }
            }
        }
    }
}

#[test]
fn the_top_solid_level_is_the_highest_of_several_and_0_for_none() {
    assert_eq!(top_solid(&map(5, 7, 3, &[])), 0, "no solid voxel");
    let m = map(5, 7, 3, &[(0, 0, 0), (4, 2, 2), (1, 5, 0), (3, 1, 1)]);
    assert_eq!(top_solid(&m), 5);
    let mut full = Vec::new();
    for y in 0..4 {
        for z in 0..9 {
            for x in 0..10 {
                full.push((x, y, z));
            }
        }
    }
    assert_eq!(top_solid(&map(10, 5, 9, &full)), 3, "solid through level 3");
}

/// WRAP-APP: on a torus `ground` reads z round the seam (the camera's collision over it); on a
/// ring a column past the walls has none.
#[test]
fn the_ground_wraps_in_z_on_a_torus_and_ends_at_a_rings_walls() {
    let (w, h, d) = (6, 5, 4);
    let solid = [(2, 3, 3), (2, 1, 0)];
    let ring = map(w, h, d, &solid);
    assert_eq!(ring.ground(2, 3), Some(4.0));
    assert_eq!(ring.ground(2, -1), None, "off the ring's front");
    assert_eq!(ring.ground(2, 4), None, "off the ring's back");
    let torus = map(w, h, d, &solid).wrapping_z(true);
    assert_eq!(torus.ground(2, -1), Some(4.0), "z -1 is row 3");
    assert_eq!(torus.ground(8, 4), Some(2.0), "x 8, z 4 are column (2, 0)");
    assert_eq!(torus.ground(2 - 6, 3 - 8), torus.ground(2, 3), "whole laps either way");
    assert_eq!(torus.wraps(), free_cam::Wraps { x: 6, z: 4 });
}

#[test]
fn free_camera_wheel_ground_ends_at_the_strip_and_respects_the_slice() {
    // On the next z lap the same column contains cells at y=1 and y=6.
    let ring = map(8, 12, 4, &[(3, 1, 2), (3, 6, 2)]);
    let size = (401, 301);
    let mut cam = CoreCamera::perspective([3.5, 0.0, 6.5], 0.0, 90.0, 40.0, 10.0);
    assert_eq!(ring.middle_ground(cam, size, cubarium_gpu::wgpu_backend::render_core::horizon::Bend::default()), None);
    let torus = ring.wrapping_z(true);
    assert_eq!(torus.middle_ground(cam, size, cubarium_gpu::wgpu_backend::render_core::horizon::Bend::default()), Some(3.0));
    cam.set_slice(Some(1));
    assert_eq!(torus.middle_ground(cam, size, cubarium_gpu::wgpu_backend::render_core::horizon::Bend::default()), Some(8.0));
}
