//! DIG-PATH-TESTS: `edit_log::sky_reach` against the CPU sky fan it bounds
//! (`VoxelView::sky_visibility`: 17 rays from a face's top-face centre, quarter-voxel samples),
//! checking DIG-PATH's suspicion that `sky_reach(0) = 1` undercounts a 30-degree ray in the same
//! row (one can reach two cells out).
//!
//! Worked by hand: the fan starts on the face's top, one row above the face's own cell, and only
//! climbs, so no sample lands in the face's own row (`dy = 0` is never needed); a change one row
//! up (`dy = 1`) is met up to `floor(0.5 + √3) = 2` cells out, which `sky_reach(1) = 3` covers.
//! The renderer's slicer fan starts on the open cell's floor instead, a row lower: there a
//! same-row change two out is met, which DIG-PATH's own `skycut::reach(0)` covers
//! (`cubarium-gpu`'s `core_tests/dig_path.rs`). Expected values come from the fan's geometry
//! written out here, never from the code under test.

use cubarium_voxel::edit_log::{Edit, SkyCone, sky_reach};
use cubarium_voxel::{Config, Material, World};

/// The CPU fan's directions: the zenith, eight azimuths every 45 degrees at 60 and at 30 degrees.
fn fan() -> Vec<[f64; 3]> {
    let mut out = vec![[0.0, 1.0, 0.0]];
    for a in 0..8 {
        let phi = f64::from(a) * std::f64::consts::FRAC_PI_4;
        let (c, s) = (phi.cos(), phi.sin());
        out.push([0.5 * c, 0.75f64.sqrt(), 0.5 * s]);
        out.push([0.75f64.sqrt() * c, 0.5, 0.75f64.sqrt() * s]);
    }
    out
}

/// Every sample `(cell x, cell y, cell z)` of the fan from the top face of cell (0, 0, 0) (origin
/// (0.5, 1, 0.5)), up to row `rows`.
fn samples(rows: u32) -> Vec<(i64, i64, i64)> {
    let mut out = Vec::new();
    for d in fan() {
        for k in 1.. {
            let t = 0.25 * f64::from(k);
            let q = [0.5 + d[0] * t, 1.0 + d[1] * t, 0.5 + d[2] * t];
            if q[1] >= f64::from(rows + 1) {
                break;
            }
            out.push((q[0].floor() as i64, q[1].floor() as i64, q[2].floor() as i64));
        }
    }
    out
}

/// **No sample lands in the face's own row, and each row `dy` up is met no farther out (in x or
/// z) than `sky_reach(dy)`**, and at `dy = 1` exactly two cells out (the 30-degree rays).
#[test]
fn sky_reach_bounds_the_cpu_fan_row_by_row() {
    let s = samples(12);
    assert!(s.iter().all(|&(_, y, _)| y >= 1), "a sample lands in the face's own row");
    for dy in 1..=12i64 {
        let out = s.iter().filter(|&&(_, y, _)| y == dy).map(|&(x, _, z)| x.abs().max(z.abs())).max().unwrap();
        assert!(out <= sky_reach(dy as u32), "row {dy} up is met {out} cells out, past sky_reach = {}", sky_reach(dy as u32));
        if dy == 1 {
            assert_eq!(out, 2, "one row up, the 30-degree rays reach two cells out");
        }
    }
}

/// **The hand-worked case through the world's own walkers**: face (10, 2, 6)'s 30-degree +x ray,
/// at its 7th quarter step, is at (10.5 + 1.75 cos 30, 3 + 1.75 sin 30) = (12.016, 3.875): cell
/// (12, 3, 6), one row up and two out. `sky_rays_touch` sees it and `SkyCone` holds the face for
/// an edit there; a cell two out in the face's own row (12, 2, 6) is touched by no ray.
#[test]
fn a_cell_two_out_one_row_up_is_in_the_faces_cone_and_its_own_row_is_not() {
    let c = Config { width: 24, height: 8, depth: 12, ..Config::default() };
    let world = World::empty(c.clone());
    let view = world.view();
    let up = c.index(12, 3, 6) as u32;
    let same = c.index(12, 2, 6) as u32;
    assert!(view.sky_rays_touch(10, 2, 6, &[up], &[3]), "the face's fan does not touch (12, 3, 6)");
    assert!(!view.sky_rays_touch(10, 2, 6, &[same], &[2]), "a ray of the face touches its own row");
    let edit = Edit { cell: up, was: Material::Rock, now: Material::Air, version: 1 };
    assert!(SkyCone::of(&c, &[edit]).contains(10, 2, 6), "the edit's cone misses the face it reaches");
}
