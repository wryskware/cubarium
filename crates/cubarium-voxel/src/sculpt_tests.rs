//! MAP-SCULPT's own checks on the brush core (contract §9): the footprint on both
//! topologies, the column rules (bedrock and built cells, the ceiling), the stroke residual,
//! paint, the logged batch and the fade's books.
use super::*;
use crate::{CellEdit, Command, Material, World, Wrap, fixture};
use rustc_hash::{FxHashMap, FxHashSet};

/// The integer points `(dx, dz)` with `dx² + dz² ≤ r²` and `dz` in `dz_range`: counted by
/// hand, apart from the code under test.
fn disc_points(r: i64, dz_lo: i64) -> usize {
    let mut n = 0;
    for dz in dz_lo..=r {
        for dx in -r..=r {
            if dx * dx + dz * dz <= r * r {
                n += 1;
            }
        }
    }
    n
}

#[test]
fn a_torus_footprint_at_the_corner_crosses_both_seams_once_each_column() {
    let wrap = Wrap::torus(16, 16);
    let fp = footprint(wrap, &[(0, 0)], 3, Falloff::Flat);
    assert_eq!(fp.columns.len(), disc_points(3, -3), "the disc's integer points: 29");
    let cols: FxHashSet<(u32, u32)> = fp.columns.iter().map(|&(x, z, _)| (x, z)).collect();
    assert_eq!(cols.len(), fp.columns.len(), "each column once");
    for want in [(15, 15), (13, 0), (0, 13), (3, 0), (0, 3), (14, 14)] {
        assert!(cols.contains(&want), "{want:?} lies within 3 of the corner across the seams");
    }
    assert!(!cols.contains(&(13, 13)), "(-3, -3) is outside the disc");
    assert!(fp.columns.iter().all(|&(_, _, w)| w == 1.0));
    // Sorted in the world's column order.
    assert!(fp.columns.windows(2).all(|p| (p[0].1, p[0].0) < (p[1].1, p[1].0)));
    // Two overlapping samples: still each column once, the union only.
    let two = footprint(wrap, &[(0, 0), (1, 0)], 3, Falloff::Flat);
    let set: FxHashSet<(u32, u32)> = two.columns.iter().map(|&(x, z, _)| (x, z)).collect();
    assert_eq!(set.len(), two.columns.len());
    assert!(set.is_superset(&cols));
}

#[test]
fn a_ring_footprint_is_clipped_at_the_wall() {
    let wrap = Wrap::ring(16, 16);
    let fp = footprint(wrap, &[(0, 0)], 3, Falloff::Flat);
    assert_eq!(fp.columns.len(), disc_points(3, 0), "only the rows inside the wall");
    assert!(fp.columns.iter().all(|&(_, z, _)| z <= 3));
    assert!(fp.columns.iter().any(|&(x, _, _)| x == 15), "x still wraps on a ring");
}

#[test]
fn the_smooth_falloff_is_one_at_the_sample_and_drops_the_rim() {
    let wrap = Wrap::torus(32, 32);
    let fp = footprint(wrap, &[(10, 10)], 4, Falloff::Smooth);
    let w = |x: u32, z: u32| fp.columns.iter().find(|c| (c.0, c.1) == (x, z)).map(|c| c.2);
    assert_eq!(w(10, 10), Some(1.0));
    assert!(w(12, 10).unwrap() < w(11, 10).unwrap() && w(11, 10).unwrap() < 1.0);
    assert_eq!(w(14, 10), None, "w = 0 at d = r is not in the footprint");
    assert!(fp.columns.iter().all(|&(_, _, w)| w > 0.0 && w <= 1.0));
    let zero = footprint(wrap, &[(5, 6)], 0, Falloff::Smooth);
    assert_eq!(zero.columns, vec![(5, 6, 1.0)]);
}

/// A 6×12×6 torus: bedrock row 0, rock rows 1–2, soil row 3 (top 3), air above.
fn layered() -> World {
    fixture::shaped(fixture::torus(6, 12, 6), |_, y, _| match y {
        1 | 2 => Material::Rock,
        3 => Material::Soil,
        _ => Material::Air,
    })
}

fn amounts(fp: &Footprint, a: f32) -> FxHashMap<(u32, u32), f32> {
    fp.columns.iter().map(|&(x, z, _)| ((x, z), a)).collect()
}

#[test]
fn lower_never_removes_bedrock_and_says_so() {
    let w = layered();
    let fp = footprint(w.config().wrap(), &[(2, 2)], 0, Falloff::Flat);
    let mut amount = amounts(&fp, 9.0);
    let plan = sculpt_edits(&w, &fp, SculptKind::Lower, &mut amount, &SculptConfig::default());
    let rows: Vec<u32> = plan.edits.iter().map(|e| e.y).collect();
    assert_eq!(rows, vec![3, 2, 1], "soil then rock, top down, and not row 0");
    assert!(plan.edits.iter().all(|e| e.material == Material::Air));
    assert_eq!(plan.skipped.floor, 1);
    assert_eq!(plan.shifts, vec![ColumnShift { x: 2, z: 2, old_top: Some(3), new_top: Some(0) }]);
}

#[test]
fn a_built_top_is_skipped_whole_by_every_kind() {
    let mut w = layered();
    w.apply_batch(&[CellEdit { x: 1, y: 4, z: 1, material: Material::StoneWall }]);
    let fp = footprint(w.config().wrap(), &[(1, 1)], 0, Falloff::Flat);
    for kind in [SculptKind::Raise, SculptKind::Lower, SculptKind::Flatten { target_y: 1 }, SculptKind::Smooth] {
        let mut amount = amounts(&fp, 3.0);
        let plan = sculpt_edits(&w, &fp, kind, &mut amount, &SculptConfig::default());
        assert!(plan.edits.is_empty(), "{kind:?} changed a built column");
        assert_eq!(plan.skipped.built, 1, "{kind:?}");
    }
    let plan = paint_edits(&w, &fp, Material::Rock, 3, &mut FxHashSet::default());
    assert!(plan.edits.is_empty());
    assert_eq!(plan.skipped.built, 1);
}

#[test]
fn raise_copies_rock_or_soil_and_stops_below_the_ceiling() {
    let w = layered();
    let fp = footprint(w.config().wrap(), &[(0, 0)], 0, Falloff::Flat);
    let cfg = SculptConfig { top_margin_cells: 2, ..SculptConfig::default() };
    let mut amount = amounts(&fp, 20.0);
    let plan = sculpt_edits(&w, &fp, SculptKind::Raise, &mut amount, &cfg);
    // Height 12: the top row a raise may fill is 12 − 1 − 2 = 9, from top 3.
    assert_eq!(plan.edits.iter().map(|e| e.y).collect::<Vec<_>>(), vec![4, 5, 6, 7, 8, 9]);
    assert!(plan.edits.iter().all(|e| e.material == Material::Soil), "a soil top raises soil");
    assert_eq!(plan.skipped.ceiling, 1);
    // A rock top raises rock.
    let mut r = layered();
    r.apply_batch(&[CellEdit { x: 0, y: 3, z: 0, material: Material::Rock }]);
    let mut amount = amounts(&fp, 2.0);
    let plan = sculpt_edits(&r, &fp, SculptKind::Raise, &mut amount, &cfg);
    assert!(plan.edits.iter().all(|e| e.material == Material::Rock) && plan.edits.len() == 2);
}

#[test]
fn the_stroke_residual_keeps_the_fraction_for_the_next_step() {
    let w = layered();
    let fp = footprint(w.config().wrap(), &[(3, 3)], 0, Falloff::Flat);
    let cfg = SculptConfig::default();
    let mut amount = amounts(&fp, 0.6);
    assert!(sculpt_edits(&w, &fp, SculptKind::Raise, &mut amount, &cfg).edits.is_empty());
    assert!((amount[&(3, 3)] - 0.6).abs() < 1e-6, "an owed 0.6 stays owed");
    *amount.get_mut(&(3, 3)).unwrap() += 0.6;
    let plan = sculpt_edits(&w, &fp, SculptKind::Raise, &mut amount, &cfg);
    assert_eq!(plan.edits.len(), 1, "1.2 owed: one cell");
    assert!((amount[&(3, 3)] - 0.2).abs() < 1e-5);
}

#[test]
fn flatten_and_smooth_move_toward_their_targets_by_at_most_the_amount() {
    let mut w = layered();
    // A spike at (2, 2): top 7.
    let spike: Vec<CellEdit> = (4..=7).map(|y| CellEdit { x: 2, y, z: 2, material: Material::Soil }).collect();
    w.apply_batch(&spike);
    let wrap = w.config().wrap();
    let one = footprint(wrap, &[(2, 2)], 0, Falloff::Flat);
    let cfg = SculptConfig { smooth_radius_cells: 1, ..SculptConfig::default() };
    let mut amount = amounts(&one, 2.0);
    let plan = sculpt_edits(&w, &one, SculptKind::Flatten { target_y: 3 }, &mut amount, &cfg);
    assert_eq!(plan.edits.len(), 2, "two of the four owed cells");
    let mut amount = amounts(&one, 10.0);
    let plan = sculpt_edits(&w, &one, SculptKind::Flatten { target_y: 3 }, &mut amount, &cfg);
    assert_eq!(plan.edits.len(), 4, "no further than the target");
    // Smooth: the 3×3 mean of tops (eight at 3, one at 7) rounds to 3 + 4/9 → 3.
    let mut amount = amounts(&one, 10.0);
    let plan = sculpt_edits(&w, &one, SculptKind::Smooth, &mut amount, &cfg);
    assert_eq!(plan.shifts, vec![ColumnShift { x: 2, z: 2, old_top: Some(7), new_top: Some(3) }]);
    // Flatten up: a column below the target rises to it.
    let low = footprint(wrap, &[(0, 0)], 0, Falloff::Flat);
    let mut amount = amounts(&low, 10.0);
    let plan = sculpt_edits(&w, &low, SculptKind::Flatten { target_y: 5 }, &mut amount, &cfg);
    assert_eq!(plan.edits.iter().map(|e| e.y).collect::<Vec<_>>(), vec![4, 5]);
}

#[test]
fn paint_sets_the_top_run_once_per_stroke_and_leaves_bedrock() {
    let w = layered();
    let fp = footprint(w.config().wrap(), &[(1, 1)], 0, Falloff::Flat);
    let mut painted = FxHashSet::default();
    let plan = paint_edits(&w, &fp, Material::Rock, 8, &mut painted);
    // Rows 3 (soil → rock) only: rows 1–2 are rock already, row 0 bedrock is left.
    assert_eq!(plan.edits, vec![CellEdit { x: 1, y: 3, z: 1, material: Material::Rock }]);
    assert_eq!(plan.skipped.bedrock, 1);
    let again = paint_edits(&w, &fp, Material::Soil, 8, &mut painted);
    assert!(again.edits.is_empty(), "a column is painted once per stroke");
    let fresh = paint_edits(&w, &fp, Material::Soil, 2, &mut FxHashSet::default());
    assert_eq!(fresh.edits, vec![CellEdit { x: 1, y: 2, z: 1, material: Material::Soil }], "depth 2: rows 3 and 2");
}

#[test]
fn the_logged_batch_gives_each_cell_its_first_was_and_last_now() {
    let mut w = layered();
    let (committed, log) = w.apply_batch_logged(&[
        CellEdit { x: 0, y: 4, z: 0, material: Material::Rock },
        CellEdit { x: 0, y: 4, z: 0, material: Material::Soil },
        CellEdit { x: 1, y: 3, z: 0, material: Material::Soil }, // already soil: no change
        CellEdit { x: 2, y: 3, z: 0, material: Material::Air },
    ]);
    assert_eq!(committed.changed, 2);
    let c = w.config();
    let mut want = vec![
        CellChange { cell: c.index(0, 4, 0) as u32, was: Material::Air, now: Material::Soil },
        CellChange { cell: c.index(2, 3, 0) as u32, was: Material::Soil, now: Material::Air },
    ];
    want.sort_by_key(|c| c.cell);
    assert_eq!(log, want);
    assert_eq!(std::mem::size_of::<CellChange>(), 8);
}

#[test]
fn material_snapshots_round_trip() {
    let w = layered();
    let m = w.view().material.to_vec();
    let packed = pack_material(&m);
    assert!(packed.len() < m.len());
    assert_eq!(unpack_material(&packed, m.len()).unwrap(), m);
    assert!(unpack_material(&packed, m.len() + 1).is_err());
}

#[test]
fn fade_water_takes_the_columns_free_water_and_the_books_close() {
    let mut w = layered();
    let cell = w.config().voxel_volume();
    for (x, z) in [(1, 1), (2, 1), (4, 4)] {
        w.apply(Command::AddWater { x, y: 4, z, volume_m3: 0.5 * cell });
        w.apply(Command::AddWater { x, y: 5, z, volume_m3: 0.25 * cell });
    }
    let before = w.books();
    let taken = w.fade_water(&[(1, 1), (2, 1), (9, 9)]);
    let after = w.books();
    assert!((taken - 1.5 * cell).abs() < 1e-12, "{taken}");
    assert!((before.total_m3 - taken - after.total_m3).abs() < 1e-12);
    assert!((after.residual_m3 - before.residual_m3).abs() < 1e-12, "booked as a withdrawal");
    let v = w.view();
    assert!(v.free[w.config().index(4, 4, 4)] > 0.0, "a column not listed keeps its water");
    assert_eq!(v.free[w.config().index(1, 4, 1)], 0.0);
}
