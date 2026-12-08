//! PLANT-CULL: the plant visibility pass's instances (one a plant cell, `rcore_plant.wgsl`'s
//! `rcPlantVert`) in fixed blocks of the cell list's own order, each with a box that holds
//! every position the vertex shader can give its cells, so a lap draws only the blocks whose
//! box may be in view. The order and each instance's `instance_index` are unchanged (the
//! ranges drawn ascend, adjacent ones merged), and a culled block has every vertex outside one
//! clip plane, so it puts no fragment in the layer: the picture is the same, sample for sample.
//!
//! **The bound** (lap 0; a lap adds its `k.z W` to x and, on a torus, `k.w D` to z). For a cell
//! at voxel `c` the shader places
//! `p = ctr + n h + U (ab.x - 0.5) 2h + V (0.5 - ab.y) 2h` with
//! - `ctr = c + 0.5`, its x moved by `tips[plant] * weight` (`plantBox`: the sway; `weight` is
//!   0..1, so the move is at most `max |tip|` times the block's largest weight),
//! - `h = 0.5 * plantScale <= 0.5` (`plantBox`: the grow-in or shrink-out),
//! - `n`, `U`, `V` unit axes (`lifeFaceN`, `plantFaceU`, `plantFaceV`), `ab` in `0..1`, except a
//!   drape cord's card (face 0 only, `U` = +x) whose `ab.x` spans `0.5 -+ cord_reach` when the
//!   reach is over 0.5 (`pc.t.w`).
//!
//! So y and z stay in the cell (`c .. c + 1`) and x in `c + 0.5 -+ (max(0.5, cord_reach) +
//! sway)`. Every cell is taken as a possible cord (the CPU does not know which voxels are), and
//! [`MARGIN`] covers the GPU's f32 rounding of those sums against the CPU's frustum test.

use std::ops::Range;

/// Cells a block (fixed: blocks are the list's order cut every this many cells).
pub const BLOCK: usize = 256;

/// World voxels added to every side of a block's box: far more than the f32 rounding of the
/// shader's sums (cell coordinates under 4096, lap offsets whole multiples of the world's size),
/// so a vertex the GPU puts in view is never one the CPU's test placed outside.
pub const MARGIN: f32 = 1.0;

/// One block of cells: their voxels' least and greatest coordinates (inclusive), the largest
/// share of its plant's tip a cell moves by, and the largest plant index (a tip read past the
/// tips uploaded is not bounded by them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantBlock {
    pub lo: [u32; 3],
    pub hi: [u32; 3],
    pub weight: f32,
    pub plant: u32,
}

/// The decoders of `plant.wgsl` (`plantCellAt`, `plantWeight`, `plantOf`).
fn cell_at(c: &[u32; 4]) -> [u32; 3] {
    [c[0] & 4095, (c[0] >> 12) & 1023, c[0] >> 22]
}
fn weight_of(c: &[u32; 4]) -> f32 {
    (c[1] >> 20) as f32 / 4095.0
}
fn plant_of(c: &[u32; 4]) -> u32 {
    c[1] & 0x7FFFF
}

/// The blocks of `cells` (the list as the cell buffer holds it), [`BLOCK`] cells each, the
/// last the remainder.
pub fn blocks(cells: &[[u32; 4]]) -> Vec<PlantBlock> {
    cells
        .chunks(BLOCK)
        .map(|chunk| {
            let mut b = PlantBlock { lo: [u32::MAX; 3], hi: [0; 3], weight: 0.0, plant: 0 };
            for c in chunk {
                let p = cell_at(c);
                for i in 0..3 {
                    b.lo[i] = b.lo[i].min(p[i]);
                    b.hi[i] = b.hi[i].max(p[i]);
                }
                b.weight = b.weight.max(weight_of(c));
                b.plant = b.plant.max(plant_of(c));
            }
            b
        })
        .collect()
}

/// The sway a frame's tips allow: the largest `|tip|` and how many tips there are, or an
/// unbounded sway where a tip is not finite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sway {
    pub tip: f32,
    pub tips: usize,
}

impl Sway {
    pub fn of(tips: &[f32]) -> Self {
        let tip = tips.iter().fold(0.0f32, |m, t| if t.is_finite() { m.max(t.abs()) } else { f32::INFINITY });
        Self { tip, tips: tips.len() }
    }
}

impl PlantBlock {
    /// The box (world voxels) every vertex of the block's cells lies in on the lap offset by
    /// `offset` (`k.z W`, 0, and on a torus `k.w D`), or `None` where it cannot be bounded (a
    /// plant past the tips, a sway or reach that is not finite): such a block is always drawn.
    pub fn bounds(&self, offset: [f32; 3], sway: Sway, cord_reach: f32) -> Option<([f32; 3], [f32; 3])> {
        if self.plant as usize >= sway.tips || !sway.tip.is_finite() || !cord_reach.is_finite() {
            return None;
        }
        let ex = cord_reach.max(0.5) + sway.tip * self.weight + MARGIN;
        let lo = [
            self.lo[0] as f32 + 0.5 - ex + offset[0],
            self.lo[1] as f32 - MARGIN + offset[1],
            self.lo[2] as f32 - MARGIN + offset[2],
        ];
        let hi = [
            self.hi[0] as f32 + 0.5 + ex + offset[0],
            self.hi[1] as f32 + 1.0 + MARGIN + offset[1],
            self.hi[2] as f32 + 1.0 + MARGIN + offset[2],
        ];
        Some((lo, hi))
    }
}

/// The instance ranges of `n` cells to draw: each block `visible` names, ascending, adjacent
/// ones merged into one range (block `b` is cells `b BLOCK .. min((b + 1) BLOCK, n)`).
pub fn ranges(n: u32, mut visible: impl FnMut(usize) -> bool) -> Vec<Range<u32>> {
    let mut out: Vec<Range<u32>> = Vec::new();
    for b in 0..(n as usize).div_ceil(BLOCK) {
        if !visible(b) {
            continue;
        }
        let (s, e) = ((b * BLOCK) as u32, (((b + 1) * BLOCK) as u32).min(n));
        match out.last_mut() {
            Some(last) if last.end == s => last.end = e,
            _ => out.push(s..e),
        }
    }
    out
}

/// NEAREST-COPY: `ranges` (ascending, apart) without the cells `cuts` names (ascending, apart):
/// a lap's draws with the cells of the plants drawn fine on that lap left out.
pub fn without(ranges: Vec<Range<u32>>, cuts: &[Range<u32>]) -> Vec<Range<u32>> {
    if cuts.is_empty() {
        return ranges;
    }
    let mut out = Vec::with_capacity(ranges.len() + cuts.len());
    let mut c = 0;
    for r in ranges {
        let mut start = r.start;
        while c < cuts.len() && cuts[c].end <= start {
            c += 1;
        }
        let mut k = c;
        while start < r.end && k < cuts.len() && cuts[k].start < r.end {
            if cuts[k].start > start {
                out.push(start..cuts[k].start);
            }
            start = start.max(cuts[k].end);
            k += 1;
        }
        if start < r.end {
            out.push(start..r.end);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plants::{pack_cell, pack_faces};

    /// NEAREST-COPY: a lap's ranges lose exactly the cut cells: inside, across a range's ends,
    /// spanning several ranges, and none where nothing is cut.
    #[test]
    fn ranges_without_cuts_lose_exactly_the_cut_cells() {
        let cells = |rs: &[Range<u32>]| rs.iter().flat_map(|r| r.clone()).collect::<Vec<u32>>();
        let ranges = vec![0..10, 20..30, 40..50];
        let cuts = [2..4, 8..22, 25..26, 29..45, 60..70];
        let got = without(ranges.clone(), &cuts);
        let want: Vec<u32> = cells(&ranges).into_iter().filter(|i| !cuts.iter().any(|c| c.contains(i))).collect();
        assert_eq!(cells(&got), want);
        assert!(got.iter().all(|r| r.start < r.end), "no empty draw: {got:?}");
        assert_eq!(without(ranges.clone(), &[]), ranges);
        assert_eq!(without(vec![0..5], &[0..5]), Vec::<Range<u32>>::new());
    }

    /// `rcPlantVert`'s position for one cell, vertex and lap, transcribed from the shader:
    /// `plantBox` (centre, sway, scale), the lap's offset, the face's axes and the cord's span.
    fn shader_vertex(c: &[u32; 4], tip: f32, scale: f32, cord: bool, reach: f32, vertex: usize, off: [f32; 3]) -> Option<[f32; 3]> {
        const CORNER: [[f32; 2]; 6] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let k = vertex / 6;
        if scale <= 0.0 || (cord && k != 0) {
            return None;
        }
        let mut ab = CORNER[vertex % 6];
        let h = 0.5 * scale;
        let p = cell_at(c);
        let ctr = [
            p[0] as f32 + 0.5 + tip * weight_of(c) + off[0],
            p[1] as f32 + 0.5 + off[1],
            p[2] as f32 + 0.5 + off[2],
        ];
        let n: [i32; 3] = match k {
            0 => [0, 0, -1],
            1 => [0, 1, 0],
            2 => [0, 0, 1],
            3 => [-1, 0, 0],
            4 => [1, 0, 0],
            _ => [0, -1, 0],
        };
        let u = if n[1] != 0 {
            [1.0, 0.0, 0.0]
        } else if n[2] != 0 {
            [-n[2] as f32, 0.0, 0.0]
        } else {
            [0.0, 0.0, n[0] as f32]
        };
        let v = if n[1] != 0 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
        let span = if cord && reach > 0.5 { [0.5 - reach, 0.5 + reach] } else { [0.0, 1.0] };
        ab[0] = span[0] + (span[1] - span[0]) * ab[0];
        Some(std::array::from_fn(|i| {
            ctr[i] + n[i] as f32 * h + u[i] * (ab[0] - 0.5) * 2.0 * h + v[i] * (0.5 - ab[1]) * 2.0 * h
        }))
    }

    #[test]
    fn every_vertex_the_shader_places_lies_in_its_blocks_box() {
        // Two blocks: cells spread over the world, the root (weight 0) to the top (1),
        // settled and leaving, on plants 0..3.
        let mut cells = Vec::new();
        for i in 0..(BLOCK as u32 + 40) {
            let xyz = [(i * 37) % 4000, (i * 11) % 1000, (i * 53) % 1000];
            let weight = (i % 5) as f32 / 4.0;
            cells.push(pack_cell(xyz, i % 3, weight, i % 7 == 0, 0.0, pack_faces(0.2, 0.8, i % 2 == 0)));
        }
        let tips = [1.75f32, -2.5, 0.25];
        let sway = Sway::of(&tips);
        let bs = blocks(&cells);
        assert_eq!(bs.len(), 2);
        for reach in [0.0f32, 0.5, 1.3, 3.0] {
            for off in [[0.0; 3], [-4096.0, 0.0, 0.0], [8192.0, 0.0, -512.0]] {
                for (b, chunk) in bs.iter().zip(cells.chunks(BLOCK)) {
                    let (lo, hi) = b.bounds(off, sway, reach).unwrap();
                    for c in chunk {
                        let tip = tips[plant_of(c) as usize];
                        for scale in [1e-3f32, 0.5, 1.0] {
                            for cord in [false, true] {
                                for vertex in 0..36 {
                                    let Some(p) = shader_vertex(c, tip, scale, cord, reach, vertex, off) else { continue };
                                    // Inside even without the float margin (to a rounding's 1e-3).
                                    let e = MARGIN - 1e-3;
                                    for i in 0..3 {
                                        assert!(p[i] >= lo[i] + e && p[i] <= hi[i] - e, "{p:?} outside {lo:?}..{hi:?}");
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_block_that_cannot_be_bounded_is_always_drawn() {
        let cells = [pack_cell([1, 2, 3], 5, 1.0, false, 0.0, 0)];
        let b = blocks(&cells)[0];
        // Plant 5 has no tip among 3 uploaded: its read is not bounded by them.
        assert_eq!(b.bounds([0.0; 3], Sway::of(&[0.0; 3]), 0.5), None);
        assert!(b.bounds([0.0; 3], Sway::of(&[0.0; 6]), 0.5).is_some());
        assert_eq!(b.bounds([0.0; 3], Sway::of(&[0.0, f32::NAN, 0.0, 0.0, 0.0, 0.0]), 0.5), None);
        assert_eq!(b.bounds([0.0; 3], Sway::of(&[0.0; 6]), f32::INFINITY), None);
    }

    #[test]
    fn the_ranges_cover_exactly_the_visible_blocks_ascending_and_merged() {
        let n = (BLOCK * 5 + 10) as u32; // six blocks, the last 10 cells
        let seen = [true, true, false, true, false, true];
        let r = ranges(n, |b| seen[b]);
        let b = BLOCK as u32;
        assert_eq!(r, vec![0..2 * b, 3 * b..4 * b, 5 * b..n]);
        // Every instance once, in order, and only those of visible blocks.
        let drawn: Vec<u32> = r.iter().flat_map(|r| r.clone()).collect();
        let want: Vec<u32> = (0..n).filter(|&i| seen[i as usize / BLOCK]).collect();
        assert_eq!(drawn, want);
        assert_eq!(ranges(n, |_| true), vec![0..n]);
        assert!(ranges(n, |_| false).is_empty());
        assert!(ranges(0, |_| true).is_empty());
    }
}

/// PLANT-CULL independent checks. Expectations come from `rcPlantVert` / `plantBox` read by hand
/// (`rcore_plant.wgsl`, `plant.wgsl`), not from the bound's formula: a cell at voxel `c` draws at
/// `c + 0.5`, x moved by `tips[plant] * weight` (signed), half edge `h = 0.5 * scale <= 0.5`; a
/// drape card (face 0, across = +x) spans `ctr.x -+ 2 h reach` when `reach > 0.5`; a lap adds
/// `k.z W` to x and, on a torus, `k.w D` to z. The numbers below are worked from that.
#[cfg(test)]
mod independent_tests {
    use super::*;
    use crate::plants::pack_cell;
    use crate::wgpu_backend::mesh_core::in_view;
    use crate::wgpu_backend::render_core::Mat4;

    fn cell(xyz: [u32; 3], plant: u32, weight: f32) -> [u32; 4] {
        pack_cell(xyz, plant, weight, false, 0.0, 0)
    }

    /// The box contains the hand-worked hull (inclusive), with no reliance on its margin.
    fn assert_holds(b: ([f32; 3], [f32; 3]), lo: [f32; 3], hi: [f32; 3], what: &str) {
        for i in 0..3 {
            assert!(b.0[i] <= lo[i] && b.1[i] >= hi[i], "{what}: axis {i}: box {:?}..{:?} misses hull {lo:?}..{hi:?}", b.0, b.1);
        }
    }

    /// An orthographic view of the world box `lo..hi` (wgpu clip: x, y in -1..1, z in 0..1),
    /// column-major as `camera::transform` reads it.
    fn ortho(lo: [f32; 3], hi: [f32; 3]) -> Mat4 {
        let mut m = [[0.0f32; 4]; 4];
        for i in 0..2 {
            m[i][i] = 2.0 / (hi[i] - lo[i]);
            m[3][i] = -(hi[i] + lo[i]) / (hi[i] - lo[i]);
        }
        m[2][2] = 1.0 / (hi[2] - lo[2]);
        m[3][2] = -lo[2] / (hi[2] - lo[2]);
        m[3][3] = 1.0;
        m
    }

    /// The instance ranges one lap draws, composed as `Life::record` composes them (blocks,
    /// their bounds on the lap, `in_view`, an unboundable or missing block drawn).
    fn drawn(cells: &[[u32; 4]], tips: &[f32], reach: f32, off: [f32; 3], vp: &Mat4) -> Vec<Range<u32>> {
        let bs = blocks(cells);
        let sway = Sway::of(tips);
        ranges(cells.len() as u32, |b| {
            bs.get(b).and_then(|b| b.bounds(off, sway, reach)).is_none_or(|(lo, hi)| in_view(vp, lo, hi))
        })
    }

    #[test]
    fn the_box_holds_the_extreme_sway_both_ways_and_the_cord_card_on_any_lap() {
        // One block: A at (10, 20, 30) on plant 0, B at (12, 21, 30) on plant 2, both at the
        // plant's top (weight 1); plant 0 has the big tip, plant 2 (the block's largest plant
        // index) a small one of the other sign. Cord reach 3 (> 0.5, so the card widens).
        let cells = [cell([10, 20, 30], 0, 1.0), cell([12, 21, 30], 2, 1.0)];
        let b = blocks(&cells)[0];
        for tips in [[-5.0f32, 0.0, 0.1], [5.0, 0.0, -0.1]] {
            // Worked hull, scale 1 (h 0.5): A's centre x 10.5 -+ 5, its card -+ 3; B's 12.5 -+ 0.1,
            // card -+ 3. y over both cells 20..22; z 30..31 (the card sits on the front face, z 30).
            let x = if tips[0] < 0.0 { [10.5 - 5.0 - 3.0, 12.5 + 0.1 + 3.0] } else { [12.5 - 0.1 - 3.0, 10.5 + 5.0 + 3.0] };
            let sway = Sway::of(&tips);
            assert_holds(b.bounds([0.0; 3], sway, 3.0).unwrap(), [x[0], 20.0, 30.0], [x[1], 22.0, 31.0], "lap 0");
            // Lap x 2 on a 64-wide world, z lap -1 on a 64-deep torus: +128 in x, -64 in z.
            let got = b.bounds([128.0, 0.0, -64.0], sway, 3.0).unwrap();
            assert_holds(got, [x[0] + 128.0, 20.0, -34.0], [x[1] + 128.0, 22.0, -33.0], "lap (2, -1)");
            // Reach at or under 0.5 leaves every face's span 0..1: the cube itself, x ctr -+ 0.5.
            let x = if tips[0] < 0.0 { [5.0, 13.1] } else { [11.9, 16.0] };
            assert_holds(b.bounds([0.0; 3], sway, 0.5).unwrap(), [x[0], 20.0, 30.0], [x[1], 22.0, 31.0], "reach 0.5");
        }
    }

    #[test]
    fn a_block_out_of_view_at_rest_is_drawn_when_sway_cord_or_lap_bring_it_in() {
        // The view sees x 100..200, y 0..64, z 0..64.
        let vp = ortho([100.0, 0.0, 0.0], [200.0, 64.0, 64.0]);
        let at = |x: u32| [cell([x, 10, 10], 0, 1.0)];
        // Sway: a cell at x 90 with tip +12 draws at 102..103; at x 210 with -12 at 198..199.
        assert_eq!(drawn(&at(90), &[12.0], 0.0, [0.0; 3], &vp), vec![0..1], "swayed right into view");
        assert_eq!(drawn(&at(210), &[-12.0], 0.0, [0.0; 3], &vp), vec![0..1], "swayed left into view");
        // Cord: at x 96, reach 6, the card spans 96.5 -+ 6 = 90.5..102.5.
        assert_eq!(drawn(&at(96), &[0.0], 6.0, [0.0; 3], &vp), vec![0..1], "cord card reaches into view");
        // Lap: x 5 on a 64-wide ring is at 133..134 on lap 2 and 5..6 on lap 0.
        assert_eq!(drawn(&at(5), &[0.0], 0.0, [128.0, 0.0, 0.0], &vp), vec![0..1], "lap 2 in view");
        assert!(drawn(&at(5), &[0.0], 0.0, [0.0; 3], &vp).is_empty(), "lap 0 is far out of view");
        // At rest and far away (x 10, no sway, no reach): culled, so the test above is not vacuous.
        assert!(drawn(&at(10), &[0.0], 0.0, [0.0; 3], &vp).is_empty());
    }

    #[test]
    fn a_block_straddling_the_torus_seam_is_drawn_on_the_lap_that_shows_either_end() {
        // One block with cells at z 0 and z 63 on a 64-deep torus, both at x 150.
        let cells = [cell([150, 10, 0], 0, 0.0), cell([150, 10, 63], 0, 0.0)];
        // z lap -1 puts the z 63 cell at -1..0; z lap +1 puts the z 0 cell at 64..65.
        let before = ortho([100.0, 0.0, -0.8], [200.0, 64.0, -0.2]);
        assert_eq!(drawn(&cells, &[0.0], 0.0, [0.0, 0.0, -64.0], &before), vec![0..2]);
        let after = ortho([100.0, 0.0, 64.2], [200.0, 64.0, 64.8]);
        assert_eq!(drawn(&cells, &[0.0], 0.0, [0.0, 0.0, 64.0], &after), vec![0..2]);
        // The same view on a lap two away (z 128..192) sees neither end.
        assert!(drawn(&cells, &[0.0], 0.0, [0.0, 0.0, 128.0], &after).is_empty());
    }

    #[test]
    fn the_cells_either_side_of_a_block_boundary_cull_with_their_own_block() {
        // Cells 0..255 make block 0, 256 starts block 1: cell 255 at x 150, cell 256 at x 300,
        // the rest at x 0.
        let mut cells = vec![cell([0, 10, 10], 0, 0.0); BLOCK + 1];
        cells[BLOCK - 1] = cell([150, 10, 10], 0, 0.0);
        cells[BLOCK] = cell([300, 10, 10], 0, 0.0);
        let n = BLOCK as u32;
        let near = ortho([100.0, 0.0, 0.0], [200.0, 64.0, 64.0]);
        assert_eq!(drawn(&cells, &[0.0], 0.0, [0.0; 3], &near), vec![0..n], "cell 255 draws with block 0");
        let far = ortho([250.0, 0.0, 0.0], [350.0, 64.0, 64.0]);
        assert_eq!(drawn(&cells, &[0.0], 0.0, [0.0; 3], &far), vec![n..n + 1], "cell 256 alone in block 1");
    }

    #[test]
    fn unboundable_blocks_are_drawn_even_far_out_of_view() {
        let vp = ortho([100.0, 0.0, 0.0], [200.0, 64.0, 64.0]);
        let far = [cell([10, 10, 10], 2, 1.0)];
        // Plant 2 with exactly 2 tips uploaded reads past them; with 3 it is bounded (and culled).
        assert_eq!(drawn(&far, &[0.0, 0.0], 0.0, [0.0; 3], &vp), vec![0..1], "plant == tips uploaded");
        assert!(drawn(&far, &[0.0, 0.0, 0.0], 0.0, [0.0; 3], &vp).is_empty(), "plant < tips uploaded");
        // A non-finite tip anywhere, or reach.
        for tips in [[0.0, f32::NEG_INFINITY, 0.0], [f32::INFINITY, 0.0, 0.0], [0.0, 0.0, f32::NAN]] {
            assert_eq!(drawn(&far, &tips, 0.0, [0.0; 3], &vp), vec![0..1], "tips {tips:?}");
        }
        for reach in [f32::NAN, f32::NEG_INFINITY] {
            assert_eq!(drawn(&far, &[0.0; 3], reach, [0.0; 3], &vp), vec![0..1], "reach {reach}");
        }
    }

    #[test]
    fn ranges_for_every_visibility_mask_cover_its_cells_once_in_order_and_merged() {
        for blocks_n in 1..=6usize {
            for n in [(blocks_n - 1) * BLOCK + 1, blocks_n * BLOCK] {
                for mask in 0u32..(1 << blocks_n) {
                    let seen = |b: usize| mask & (1 << b) != 0;
                    let r = ranges(n as u32, seen);
                    let got: Vec<u32> = r.iter().flat_map(|r| r.clone()).collect();
                    let want: Vec<u32> = (0..n as u32).filter(|&i| seen(i as usize / BLOCK)).collect();
                    assert_eq!(got, want, "n {n} mask {mask:b}");
                    // Each range non-empty, and a gap between neighbours (touching ones merge).
                    assert!(r.iter().all(|r| r.start < r.end), "n {n} mask {mask:b}: {r:?}");
                    assert!(r.windows(2).all(|w| w[0].end < w[1].start), "n {n} mask {mask:b}: {r:?}");
                }
            }
        }
    }
}
