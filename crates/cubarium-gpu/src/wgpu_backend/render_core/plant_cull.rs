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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plants::{pack_cell, pack_faces};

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
