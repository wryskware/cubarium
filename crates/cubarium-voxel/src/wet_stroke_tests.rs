//! WET-STROKE: a cell raised under standing water hands its water to the nearest void with
//! room, shell by shell in equal shares ([`crate::water`]'s `spill_to_nearest_void`), across
//! both torus seams like any neighbour, and the books close on it. Expectations worked by
//! hand from that rule.
use crate::{CellEdit, Material, fixture};

#[test]
fn a_cell_raised_under_water_at_the_corner_spills_across_both_seams_and_the_books_close() {
    // 8 × 8 × 8 torus, bedrock rows 0–1, 1.5 cells of still water in every column: row 2
    // full, row 3 half.
    let mut w = fixture::flat(fixture::torus(8, 8, 8), 1);
    for z in 0..8 {
        for x in 0..8 {
            fixture::pour(&mut w, x, z, 1.5);
        }
    }
    let before = w.books();
    // Bedrock in the corner column's full row-2 cell: no pore space, so its whole cell of
    // water (V) leaves. Shell 1 is its four row-2 neighbours (full; two across the seams)
    // and (0, 3, 0) (half): the half cell takes V/5, then its last 0.3 V. Shell 2's cells
    // with room are the four row-3 cells two steps away — (1,3,0), (0,3,1) and, across the
    // x and z seams, (7,3,0) and (0,3,7), half full each — and (0, 4, 0), empty: 13 cells,
    // 0.5 V/13 to each, then the 4 V/13 left in five equal parts. Each of the five ends 0.1 V
    // up.
    let committed = w.apply_batch(&[CellEdit { x: 0, y: 2, z: 0, material: Material::Bedrock }]);
    assert_eq!(committed.changed, 1);
    let c = w.config().clone();
    let free = |x: i64, y: u32, z: u32| w.view().free[c.index(x, y, z)];
    let close = |got: f64, want: f64, at: &str| assert!((got - want).abs() < 1e-12, "{at}: {got} cells, want {want}");
    close(free(0, 2, 0), 0.0, "the raised cell");
    close(free(0, 3, 0), 1.0, "above the raised cell");
    for (x, z, at) in [(1, 0, "+x"), (0, 1, "+z"), (7, 0, "-x across the seam"), (0, 7, "-z across the seam")] {
        close(free(x, 3, z), 0.6, at);
    }
    close(free(0, 4, 0), 0.1, "two above");
    // Nothing else moved: the diagonal cells and the corner across both seams.
    for (x, z) in [(1, 1), (7, 7), (7, 1), (1, 7)] {
        close(free(x, 3, z), 0.5, "a diagonal neighbour's row 3");
        close(free(x, 2, z), 1.0, "a diagonal neighbour's row 2");
    }
    let after = w.books();
    let scale = before.total_m3.abs().max(1e-30);
    assert!((after.total_m3 - before.total_m3).abs() / scale < 1e-12, "{before:?} -> {after:?}");
    assert!((after.free_m3 - before.free_m3).abs() / scale < 1e-12, "the water stays free water");
    assert_eq!(after.displaced_out_m3, before.displaced_out_m3, "room was near: nothing displaced out");
}

#[test]
fn a_cell_with_no_room_anywhere_books_its_water_as_displaced() {
    // A sealed 1-cell pocket: bedrock all round one void cell holding a full cell of water.
    // Raising it leaves the water nowhere to go: all of it is `displaced_out`, and the books
    // still close (the ledger counts it out).
    let mut w = fixture::flat(fixture::torus(4, 6, 4), 4);
    w.apply_batch(&[CellEdit { x: 1, y: 2, z: 1, material: Material::Air }]);
    let v = w.config().voxel_volume();
    assert!((w.apply(crate::Command::AddWater { x: 1, y: 2, z: 1, volume_m3: v }) - v).abs() < 1e-15);
    let before = w.books();
    w.apply_batch(&[CellEdit { x: 1, y: 2, z: 1, material: Material::Bedrock }]);
    let after = w.books();
    assert!((after.displaced_out_m3 - before.displaced_out_m3 - v).abs() < 1e-15 * v.max(1.0));
    assert!((after.residual_m3 - before.residual_m3).abs() < 1e-12 * before.total_m3.abs().max(v));
}
