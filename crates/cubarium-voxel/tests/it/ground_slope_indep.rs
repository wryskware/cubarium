//! VINE-SLOPE-TESTS, independent pass: **the ground's real slope at a face**
//! (`VoxelView::ground_slope_deg`, `design/flora.md` "Latticevine", Wrysk 2026-12-14).
//!
//! The requirement: the solid/air field blurred over a ball of radius 3 voxels round the face
//! centre, the angle of its gradient from straight up: 0 level, 90 a wall, above 90 an
//! overhang. The expectations here come from geometry, not from the code:
//!
//! - exact symmetry cases (a wall, a flat ceiling) read exactly 90 and 180;
//! - a mirrored world reads the same angle, an upside-down world reads `180 - a`, and a world
//!   moved along the ring's `x` (across the seam) reads the same: the definition has those
//!   symmetries whatever the ball's cells, so a sign, axis, base or wrap slip breaks them;
//! - a staircase drawing a planar ramp of gradient `1/run` reads about `atan(1/run)`. A
//!   continuous-ball reference of the requirement's definition, sampled finely, puts a 1:2
//!   stair's riser at 26.7 and its treads at 26.4 (the drawn slope 26.57), and the period
//!   means of runs 1 to 4 within 0.5 of `atan(1/run)`. The estimator samples the ball at its
//!   110 cell centres instead, and that sampling alone moves a single face's reading by up to
//!   about 5.5 degrees, risers steeper and treads gentler (a cell-centre model of the same
//!   ball, worked separately: a 1:2 riser 32.0, its treads 23.0, the 1:4 middle treads 8.9;
//!   the period means stay within 2 of the drawn slope). So 6 degrees a face and 3 degrees
//!   a period mean: wide enough for the sampling, narrow enough that a swapped axis or sign
//!   fails (the symmetry cases above catch a half-voxel slip in the ball exactly).
//!
//! Worlds are rings 9 deep and every face sits on `z = 4`, so the ball never leaves the world
//! in `z` and the profile reads as an extrusion, the reference's setting.

use cubarium_voxel::{CellEdit, Config, Material, World};

const DEPTH: u32 = 9;
const ZC: u32 = 4;

/// A ring `w × h × DEPTH` with every cell where `solid(x, y)` rock, the same on every `z`.
fn profile(w: u32, h: u32, solid: impl Fn(u32, u32) -> bool) -> World {
    let mut world = World::empty(Config { width: w, height: h, depth: DEPTH, voxel_m: 0.25, seed: 5, rain_m_per_s: 0.0, ..Config::default() });
    let mut edits = Vec::new();
    for x in 0..w {
        for y in 0..h {
            if solid(x, y) {
                for z in 0..DEPTH {
                    edits.push(CellEdit { x: i64::from(x), y, z, material: Material::Rock });
                }
            }
        }
    }
    world.apply_batch(&edits);
    world
}

fn slope(w: &World, x: u32, y: u32, n: (i64, i64, i64)) -> f64 {
    w.view().ground_slope_deg(x, y, ZC, n).unwrap_or_else(|| panic!("a slope at ({x}, {y}) looking {n:?}"))
}

const NEG_X: (i64, i64, i64) = (-1, 0, 0);
const POS_X: (i64, i64, i64) = (1, 0, 0);
const POS_Y: (i64, i64, i64) = (0, 1, 0);
const NEG_Y: (i64, i64, i64) = (0, -1, 0);

/// A staircase rising east from `x0` in steps one voxel high and `run` deep: the column at
/// `x >= x0` solid to row `base + (x - x0) / run`, level at `base` west of `x0`.
fn stair_height(x: u32, x0: u32, base: u32, run: u32) -> u32 {
    if x < x0 { base } else { base + (x - x0) / run }
}

#[test]
fn a_wall_eight_tall_reads_ninety_on_both_faces_mid_depth() {
    // Rock x in 8..16, rows 0..=12; probe row 8, whose ball (rows 5..=11) holds only wall and
    // open air: the field is symmetric up-down, so the gradient is level, exactly 90.
    let w = profile(24, 16, |x, y| y <= 1 || ((8..16).contains(&x) && y <= 12));
    let west = slope(&w, 8, 8, NEG_X);
    let east = slope(&w, 15, 8, POS_X);
    assert!((west - 90.0).abs() < 1e-9, "west face {west}");
    assert!((east - 90.0).abs() < 1e-9, "east face {east}");
}

#[test]
fn a_flat_ceiling_reads_straight_down_and_level_ground_straight_up() {
    // A floor to row 2 and a roof from row 10 up, all round x and across z: the underside's
    // ball holds air only below the roof, the floor's air only above it.
    let w = profile(24, 16, |_, y| y <= 2 || y >= 10);
    let under = slope(&w, 11, 10, NEG_Y);
    let top = slope(&w, 11, 2, POS_Y);
    assert!((under - 180.0).abs() < 1e-9, "a ceiling's underside {under}");
    assert!(top.abs() < 1e-9, "level ground {top}");
}

#[test]
fn a_one_in_two_ramp_reads_about_twenty_seven_degrees_on_risers_and_treads() {
    let drawn = 0.5f64.atan().to_degrees();
    let (x0, base, run) = (6u32, 3u32, 2u32);
    let w = profile(32, 20, |x, y| y <= stair_height(x, x0, base, run));
    // Probe the third and fourth steps: the ball (3 voxels) stays on the ramp and under the
    // top of the world (row 19).
    for m in 3..=4u32 {
        let xr = x0 + run * m;
        let yr = base + m; // the riser's voxel, the step's new top
        let riser = slope(&w, xr, yr, NEG_X);
        assert!((riser - drawn).abs() < 6.0, "step {m}: riser at ({xr}, {yr}) reads {riser}, drawn {drawn}");
        for t in 0..run {
            let tread = slope(&w, xr + t, yr, POS_Y);
            assert!((tread - drawn).abs() < 6.0, "step {m}: tread at ({}, {yr}) reads {tread}, drawn {drawn}", xr + t);
        }
    }
}

#[test]
fn a_steeper_drawn_ramp_reads_steeper_period_by_period() {
    // Runs 4, 3, 2, 1: the mean over one period (the riser and its treads) within 3 degrees
    // of atan(1/run), and each mean steeper than the last.
    let mut last = -1.0;
    for run in [4u32, 3, 2, 1] {
        let drawn = (1.0 / f64::from(run)).atan().to_degrees();
        let (x0, base) = (4u32, 3u32);
        let w = profile(40, 24, |x, y| y <= stair_height(x, x0, base, run));
        let m = 4u32;
        let (xr, yr) = (x0 + run * m, base + m);
        let mut sum = slope(&w, xr, yr, NEG_X);
        for t in 0..run {
            sum += slope(&w, xr + t, yr, POS_Y);
        }
        let mean = sum / f64::from(run + 1);
        assert!((mean - drawn).abs() < 3.0, "run {run}: period mean {mean}, drawn {drawn}");
        assert!(mean > last, "run {run}: mean {mean} not steeper than the gentler ramp's {last}");
        last = mean;
    }
}

#[test]
fn a_mirrored_ramp_reads_the_same_on_its_east_facing_risers() {
    // The same 1:2 stair rising west: its risers face +x. The definition is mirror-symmetric,
    // so each riser reads exactly what its mirror image reads.
    let (x0, base, run, w_) = (6u32, 3u32, 2u32, 32u32);
    let east = profile(w_, 20, |x, y| y <= stair_height(x, x0, base, run));
    let west = profile(w_, 20, |x, y| y <= stair_height(w_ - 1 - x, x0, base, run));
    for m in 2..=4u32 {
        let (xr, yr) = (x0 + run * m, base + m);
        let a = slope(&east, xr, yr, NEG_X);
        let b = slope(&west, w_ - 1 - xr, yr, POS_X);
        assert!((a - b).abs() < 1e-9, "step {m}: rising east {a}, its mirror {b}");
        let ta = slope(&east, xr + 1, yr, POS_Y);
        let tb = slope(&west, w_ - 2 - xr, yr, POS_Y);
        assert!((ta - tb).abs() < 1e-9, "step {m}: tread {ta}, its mirror {tb}");
    }
}

#[test]
fn an_upside_down_ramp_is_an_overhang_reading_one_eighty_less_the_ramp() {
    // The 1:2 stair flipped top to bottom (row y -> h - 1 - y): every face looking along x
    // keeps its normal and reads 180 minus its ramp angle; a tread becomes an underside.
    let (x0, base, run, h) = (6u32, 3u32, 2u32, 24u32);
    let up = profile(32, h, |x, y| y <= stair_height(x, x0, base, run));
    let down = profile(32, h, |x, y| h - 1 - y <= stair_height(x, x0, base, run));
    for m in 2..=4u32 {
        let (xr, yr) = (x0 + run * m, base + m);
        let a = slope(&up, xr, yr, NEG_X);
        let b = slope(&down, xr, h - 1 - yr, NEG_X);
        assert!(b > 90.0, "step {m}: the flipped riser overhangs, {b}");
        assert!((a + b - 180.0).abs() < 1e-9, "step {m}: ramp {a}, flipped {b}");
        let ta = slope(&up, xr, yr, POS_Y);
        let tb = slope(&down, xr, h - 1 - yr, NEG_Y);
        assert!((ta + tb - 180.0).abs() < 1e-9, "step {m}: tread {ta}, underside {tb}");
    }
}

#[test]
fn a_ramp_reads_the_same_moved_round_the_ring_across_the_x_seam() {
    // The same stair, its riser at x = 10 and moved 21 voxels round a 24-wide ring so the
    // riser sits at x = 7 and the ball straddles the seam (x = 4..=9 reads 23, 0, ...).
    let (w_, run) = (24u32, 2u32);
    // A periodic stair: up `run`-deep steps over 12 columns then a cliff back down (far
    // from the probes).
    let h = |x: u32| 3 + (x % 12) / run;
    let here = profile(w_, 20, |x, y| y <= h(x));
    let shift = 21u32;
    let moved = profile(w_, 20, |x, y| y <= h((x + w_ - shift) % w_));
    for (x, y, n) in [(4u32, 5u32, NEG_X), (5, 5, POS_Y), (6, 6, NEG_X), (2, 4, NEG_X)] {
        let a = slope(&here, x, y, n);
        let b = slope(&moved, (x + shift) % w_, y, n);
        assert!((a - b).abs() < 1e-9, "({x}, {y}) {n:?}: {a} here, {b} moved across the seam");
    }
}
