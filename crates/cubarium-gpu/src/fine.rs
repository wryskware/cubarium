//! FINE-VOXEL trial (2026-10-23; Wrysk: "the voxel detail would basically keep roughly the
//! same sized voxels independent of the zoom. LoD falls out of that naturally"). A model is
//! authored at its finest voxel and drawn from a **level chain**: each level half the last's
//! resolution, down to the world's own voxel. Each instance draws the level whose voxel covers
//! about `target_px` pixels where it stands, and a change of level cross-fades on the frame
//! clock (nothing pops).
//!
//! This module is the CPU side, no device: the chain ([`Grid::downsample`]), each level's
//! faces ([`Grid::faces`]), a model's levels ([`Model::build`]) and the per-instance pick
//! ([`LodState`]). The pass that draws them is `wgpu_backend::render_core::fine`.
//!
//! **Levels line up.** A level-k voxel `i` (absolute index, any sign) holds the level-(k-1)
//! voxels `2i` and `2i + 1` on each axis, so a chain authored at the world voxel divided by
//! 2^n ends exactly on the world's grid.
//!
//! **Coverage.** Every voxel carries the share of the finest voxels inside it that are set
//! (exact: each level's is the mean of its eight children's, so no level drifts from the
//! finest); its colour and bone are the ones covering most of it. Which voxels a level draws
//! is its [`Fill`]: those whose share reaches a threshold, or (the **ball** rule) those with a
//! set finest voxel's middle within half their edge of their own middle: today's bake rule
//! (`bake_voxel_models.py`'s `voxelize`, a voxel set when its middle is inside the shape or
//! within half a voxel of its surface) applied to the finest model at that level's voxel, so
//! thin parts (legs, petals) stay at every level as today's bake keeps them.

use std::sync::Arc;

/// One level's voxels, dense over its box.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    /// The box's first voxel, in this level's (absolute) voxels.
    pub min: [i32; 3],
    pub dims: [u32; 3],
    /// Per voxel (x fastest, then y, then z): the share of finest voxels under it that are set.
    pub cover: Vec<f32>,
    /// Its palette index and rig bone (of what covers most of it).
    pub colour: Vec<u16>,
    pub bone: Vec<u8>,
}

/// The six faces in the figure pass's order (`figure.wgsl`'s `FACE_N`): -x, +x, -y, +y, -z, +z.
const N: [[i32; 3]; 6] = [[-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1]];
/// Each face's open-plane axes, as `figures::crease_masks` takes them (V toward the high edge).
const U: [[i32; 3]; 6] = [[0, 0, -1], [0, 0, 1], [1, 0, 0], [1, 0, 0], [1, 0, 0], [-1, 0, 0]];
const V: [[i32; 3]; 6] = [[0, 1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [0, 1, 0], [0, 1, 0]];
/// The crease mask's bits: open-plane neighbours at (du, dv), as `figures::crease_masks`.
const EDGES: [[i32; 2]; 8] = [[-1, 0], [1, 0], [0, -1], [0, 1], [-1, -1], [1, -1], [-1, 1], [1, 1]];

/// Bits a coordinate takes in a face's first word ([`Grid::faces`]): three coordinates, then
/// the face (3 bits) above them, 30 bits in all, so two bits are spare to widen again.
pub const COORD_BITS: u32 = 9;
/// The most voxels a level's box is along any axis: what [`COORD_BITS`] holds.
pub const MAX_DIM: u32 = 1 << COORD_BITS;
/// Where the face (`figure.wgsl`'s order, 0..6) sits in a face's first word.
pub const FACE_SHIFT: u32 = 3 * COORD_BITS;
/// The first word's voxel bits (the three coordinates, without the face).
pub const VOXEL_MASK: u32 = (1 << FACE_SHIFT) - 1;
/// The most a face's second word holds: 12 bits of colour, 6 of bone (8 of crease above).
pub const MAX_COLOURS: usize = 4096;
pub const MAX_BONES: u8 = 64;

/// Sum one to eight positive child weights by key in the front of the same buffer.
/// The largest total wins, with the smallest key on a tie.
fn heaviest<K: Copy + Ord>(pairs: &mut [(K, f32)]) -> K {
    let mut distinct = 1;
    for i in 1..pairs.len() {
        let (key, weight) = pairs[i];
        if let Some(pair) = pairs[..distinct].iter_mut().find(|p| p.0 == key) {
            pair.1 += weight;
        } else {
            pairs[distinct] = (key, weight);
            distinct += 1;
        }
    }
    let mut best = pairs[0];
    for &(key, weight) in &pairs[1..distinct] {
        if weight > best.1 || (weight == best.1 && key < best.0) {
            best = (key, weight);
        }
    }
    best.0
}

impl Grid {
    /// The finest level from its set voxels: (absolute index, palette index, bone). A voxel
    /// named twice keeps its first entry.
    pub fn from_cells(cells: impl IntoIterator<Item = ([i32; 3], u16, u8)>) -> Grid {
        let cells: Vec<_> = cells.into_iter().collect();
        if cells.is_empty() {
            return Grid { min: [0; 3], dims: [0; 3], cover: Vec::new(), colour: Vec::new(), bone: Vec::new() };
        }
        let mut lo = [i32::MAX; 3];
        let mut hi = [i32::MIN; 3];
        for (p, _, _) in &cells {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        let dims = [0, 1, 2].map(|a| (hi[a] - lo[a] + 1) as u32);
        let n = dims.iter().map(|&d| d as usize).product();
        let mut g = Grid { min: lo, dims, cover: vec![0.0; n], colour: vec![0; n], bone: vec![0; n] };
        for (p, c, b) in cells {
            let i = g.index(p).expect("inside its own box");
            if g.cover[i] == 0.0 {
                g.cover[i] = 1.0;
                g.colour[i] = c;
                g.bone[i] = b;
            }
        }
        g
    }

    /// The slot of absolute voxel `p`, if it is in the box.
    pub fn index(&self, p: [i32; 3]) -> Option<usize> {
        let mut at = [0usize; 3];
        for a in 0..3 {
            let d = p[a] - self.min[a];
            if d < 0 || d >= self.dims[a] as i32 {
                return None;
            }
            at[a] = d as usize;
        }
        Some(at[0] + self.dims[0] as usize * (at[1] + self.dims[1] as usize * at[2]))
    }

    fn at(&self, i: usize) -> [i32; 3] {
        let (dx, dy) = (self.dims[0] as usize, self.dims[1] as usize);
        [
            self.min[0] + (i % dx) as i32,
            self.min[1] + ((i / dx) % dy) as i32,
            self.min[2] + (i / (dx * dy)) as i32,
        ]
    }

    /// Whether voxel `p` is drawn at `threshold`.
    pub fn is_set(&self, p: [i32; 3], threshold: f32) -> bool {
        self.index(p).is_some_and(|i| self.cover[i] >= threshold && self.cover[i] > 0.0)
    }

    /// Which voxels are drawn at `threshold`, by slot.
    pub fn mask(&self, threshold: f32) -> Vec<bool> {
        // COVER-CHURN: both tests always made (no branch), so the walk vectorises.
        self.cover.iter().map(|&c| (c > 0.0) & (c >= threshold)).collect()
    }

    /// **The ball rule** for this level, `level` levels over `finest` (whose voxels are this
    /// level's divided by `2^level`, on the same aligned grid): by slot, whether a set finest
    /// voxel's middle lies within half this level's voxel edge of the voxel's middle.
    pub fn ball(&self, finest: &Grid, level: u32) -> Vec<bool> {
        // COVER-CHURN: at the finest level on the finest's own box every set voxel is its own
        // ball (its middle is the voxel's), so the rule is the set voxels themselves.
        if level == 0 && self.min == finest.min && self.dims == finest.dims {
            return finest.cover.iter().map(|&c| c > 0.0).collect();
        }
        let mut out = vec![false; self.cover.len()];
        let s = 1i64 << level;
        let r2 = (s * s) as f64 / 4.0;
        for i in 0..finest.cover.len() {
            if finest.cover[i] <= 0.0 {
                continue;
            }
            let p = finest.at(i);
            let q = p.map(|v| (i64::from(v)).div_euclid(s) as i32);
            let d2: f64 = (0..3)
                .map(|a| {
                    let d = (f64::from(p[a]) + 0.5) - (f64::from(q[a]) + 0.5) * s as f64;
                    d * d
                })
                .sum();
            if d2 <= r2
                && let Some(j) = self.index(q)
            {
                out[j] = true;
            }
        }
        out
    }

    /// SIZE-TRUE: by slot, whether the voxel (this level `level` levels over the finest, on
    /// the same aligned grid) is one of the body's box `lo..hi` (finest voxels on that grid;
    /// finest voxel `p` spans `p..p + 1`) rounded to this level's whole voxels: along each
    /// axis the `n` voxels, `n` the box's extent in them rounded to the nearest (halves up),
    /// at least one, that sit centred as nearly as the lattice allows on the box's middle
    /// (halves up). The bake's rule for the coarse model (`true_box` in
    /// `scripts/blender/bake_voxel_models.py`). With [`Grid::ball`], a level's extents round
    /// to the nearest whole voxels rather than up, and a box a whole number of the level's
    /// voxels long keeps that number wherever the lattice cuts it.
    pub fn within(&self, level: u32, lo: [f64; 3], hi: [f64; 3]) -> Vec<bool> {
        let s = f64::from(1u32 << level.min(31));
        let span: [(i64, i64); 3] = std::array::from_fn(|a| rounded_span(lo[a] / s, hi[a] / s));
        (0..self.cover.len())
            .map(|i| {
                let q = self.at(i);
                (0..3).all(|a| (span[a].0..span[a].1).contains(&i64::from(q[a])))
            })
            .collect()
    }

    /// How many voxels are drawn at `threshold`.
    pub fn count(&self, threshold: f32) -> usize {
        self.cover.iter().filter(|&&c| c > 0.0 && c >= threshold).count()
    }

    /// The finest voxels this level stands for in all (its covers summed, each times the
    /// finest voxels one of its voxels holds, `8^level`).
    pub fn covered(&self) -> f64 {
        self.cover.iter().map(|&c| f64::from(c)).sum()
    }

    /// **The next coarser level**: each voxel the mean cover of its eight children (an
    /// absent child is empty), the colour and bone of the children covering most of it.
    pub fn downsample(&self) -> Grid {
        if self.cover.is_empty() {
            return self.clone();
        }
        let lo = self.min.map(|v| v.div_euclid(2));
        // An odd minimum cuts the first pair down to one child, even below zero.
        let skip = self.min.map(|v| v.rem_euclid(2) as usize);
        let size = self.dims.map(|d| d as usize);
        let dims = [0, 1, 2].map(|a| (size[a] + skip[a]).div_ceil(2) as u32);
        let children = |a: usize, parent: usize| {
            let first = parent * 2;
            first.saturating_sub(skip[a])..(first + 2 - skip[a]).min(size[a])
        };
        let n = dims.iter().map(|&d| d as usize).product();
        let mut out = Grid { min: lo, dims, cover: vec![0.0; n], colour: vec![0; n], bone: vec![0; n] };
        let mut colours = [(0, 0.0); 8];
        let mut bones = [(0, 0.0); 8];
        // COVER-CHURN: each source row's first and last voxel with any cover word (`None`:
        // none; a span at least as wide as its covered voxels'). An output voxel whose children
        // are all empty stays empty, so only the outputs over a span are visited; the sums and
        // votes are made as before.
        let spans: Vec<Option<(usize, usize)>> = self.cover.chunks_exact(size[0]).map(|row| {
            if row.iter().fold(0, |any, w| any | w.to_bits()) == 0 {
                return None;
            }
            let first = row.iter().position(|w| w.to_bits() != 0)?;
            let last = row.iter().rposition(|w| w.to_bits() != 0)?;
            Some((first, last))
        }).collect();
        for z in 0..dims[2] as usize {
            for y in 0..dims[1] as usize {
                // A whole output row shares the same four (or fewer) source rows.
                // Visit children x fastest, then y, then z to keep the sum order.
                let mut rows = [0; 4];
                let mut row_count = 0;
                let mut covered: Option<(usize, usize)> = None;
                for cz in children(2, z) {
                    for cy in children(1, y) {
                        rows[row_count] = size[0] * (cy + size[1] * cz);
                        row_count += 1;
                        if let Some((a, b)) = spans[cy + size[1] * cz] {
                            covered = Some(covered.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b))));
                        }
                    }
                }
                let line = dims[0] as usize * (y + dims[1] as usize * z);
                let Some((first, last)) = covered else { continue };
                for x in (first + skip[0]) / 2..=(last + skip[0]) / 2 {
                    let j = line + x;
                    let xs = children(0, x);
                    let mut count = 0;
                    let mut sum = 0.0;
                    for &row in &rows[..row_count] {
                        for i in row + xs.start..row + xs.end {
                            let w = self.cover[i];
                            if w > 0.0 {
                                sum += w;
                                colours[count] = (self.colour[i], w);
                                bones[count] = (self.bone[i], w);
                                count += 1;
                            }
                        }
                    }
                    if count > 0 {
                        out.cover[j] = sum / 8.0;
                        out.colour[j] = heaviest(&mut colours[..count]);
                        out.bone[j] = heaviest(&mut bones[..count]);
                    }
                }
            }
        }
        out
    }

    /// **The faces to draw** at `threshold`: every face of a drawn voxel whose neighbour is
    /// not drawn or, with `by_bone`, is on another bone (a bending joint shows the voxel
    /// behind it, as the figure pass's rigged cells do). Each face is two words:
    ///
    /// - `x | y << 9 | z << 18 | face << 27` ([`pack_voxel`]), the voxel in the box (`min` at
    ///   0, [`COORD_BITS`] a coordinate, so a box up to [`MAX_DIM`] long) and the face in
    ///   `figure.wgsl`'s order;
    /// - `colour | bone << 12 | crease << 18`: its palette index, bone, and the occluders in
    ///   its open plane as `figures::crease_masks` gives them (the AO crease).
    ///
    /// `Err` when the box or the palette is past what a word holds.
    pub fn faces(&self, threshold: f32, by_bone: bool) -> Result<Vec<[u32; 2]>, String> {
        self.faces_of(&self.mask(threshold), by_bone)
    }

    /// [`Grid::faces`] of the voxels `drawn` names (by slot: [`Grid::mask`], [`Grid::ball`]).
    pub fn faces_of(&self, drawn: &[bool], by_bone: bool) -> Result<Vec<[u32; 2]>, String> {
        // COVER-CHURN: the same walk, without keeping each face's slot.
        self.faces_walk::<false>(drawn, |i, j| by_bone && self.bone[i] != self.bone[j], |_, _| true).map(|(faces, _)| faces)
    }

    /// [`Grid::faces_of`], and for each face the slot of the voxel it belongs to.
    pub fn faces_with_slots(&self, drawn: &[bool], by_bone: bool) -> Result<(Vec<[u32; 2]>, Vec<u32>), String> {
        self.faces_keeping(drawn, |i, j| by_bone && self.bone[i] != self.bone[j])
    }

    /// [`Grid::faces_with_slots`] keeping the face between drawn neighbours `i` and `j` (by
    /// slot) where `keep(i, j)` says so.
    pub fn faces_keeping(&self, drawn: &[bool], keep: impl Fn(usize, usize) -> bool) -> Result<(Vec<[u32; 2]>, Vec<u32>), String> {
        self.faces_walk::<true>(drawn, keep, |_, _| true)
    }

    /// COVER-CHURN: [`Grid::faces_of`] without the faces `face(local voxel, face)` refuses
    /// (made, then dropped, they come out the same).
    pub fn faces_of_where(&self, drawn: &[bool], by_bone: bool, face: impl Fn([u32; 3], u32) -> bool) -> Result<Vec<[u32; 2]>, String> {
        self.faces_walk::<false>(drawn, |i, j| by_bone && self.bone[i] != self.bone[j], face).map(|(faces, _)| faces)
    }

    /// [`Grid::faces_keeping`], keeping each face's slot when `SLOTS`.
    fn faces_walk<const SLOTS: bool>(&self, drawn: &[bool], keep: impl Fn(usize, usize) -> bool, face: impl Fn([u32; 3], u32) -> bool)
        -> Result<(Vec<[u32; 2]>, Vec<u32>), String> {
        if self.dims.iter().any(|&d| d > MAX_DIM) {
            return Err(format!("a level box {:?} is past {MAX_DIM} voxels", self.dims));
        }
        if drawn.len() != self.cover.len() {
            return Err(format!("{} drawn flags for {} voxels", drawn.len(), self.cover.len()));
        }
        // The scan uses the box as its limit. All three channels must span it,
        // including cells that were not selected for drawing.
        let slots = self.dims.iter().product::<u32>() as usize;
        if [self.cover.len(), self.colour.len(), self.bone.len()] != [slots; 3] {
            return Err(format!("incomplete voxel channels for a level box of {:?}", self.dims));
        }
        // One bit per box wall in N order. A step is in bounds if none of
        // the walls it crosses touch this voxel (both walls on a thin axis).
        fn sides(p: i32, lo: i32, hi: i32) -> u8 {
            u8::from(p == lo) | u8::from(p == hi) << 1
        }
        // Signed slots fit in 3 * COORD_BITS. The open plane shares both
        // tangential coordinates with the voxel, so its edges use the same walls.
        let [dx, dy, dz] = self.dims.map(|d| d as i32);
        let stride = |[x, y, z]: [i32; 3]| x + dx * (y + dy * z);
        let steps = std::array::from_fn::<_, 6, _>(|f| {
            let rim = EDGES.map(|[du, dv]| {
                let d = [0, 1, 2].map(|a| du * U[f][a] + dv * V[f][a]);
                let walls = sides(d[0], -1, 1) | sides(d[1], -1, 1) << 2 | sides(d[2], -1, 1) << 4;
                (stride(d), walls)
            });
            (stride(N[f]), rim)
        });
        let mut out = Vec::new();
        let mut slots = Vec::new();
        for z in 0..dz {
            for y in 0..dy {
                let row = stride([0, y, z]);
                // COVER-CHURN: a row with no drawn voxel has no face.
                if !drawn[row as usize..(row + dx) as usize].contains(&true) {
                    continue;
                }
                let yz = sides(y, 0, dy - 1) << 2 | sides(z, 0, dz - 1) << 4;
                for x in 0..dx {
                    let i = (row + x) as usize;
                    if !drawn[i] {
                        continue;
                    }
                    let (colour, bone) = (self.colour[i], self.bone[i]);
                    if colour as usize >= MAX_COLOURS || bone >= MAX_BONES {
                        return Err(format!("colour {colour} or bone {bone} is past a face word"));
                    }
                    let local = [x as u32, y as u32, z as u32];
                    let material = u32::from(colour) | u32::from(bone) << 12;
                    let walls = yz | sides(x, 0, dx - 1);
                    for (f, (step, rim)) in steps.iter().enumerate() {
                        let mut crease = 0;
                        // Outside the box the whole open plane is empty.
                        if walls & (1 << f) == 0 {
                            let j = row + x + step;
                            if drawn[j as usize] && !keep(i, j as usize) {
                                continue;
                            }
                            if !face(local, f as u32) {
                                continue;
                            }
                            for (bit, &(offset, crosses)) in rim.iter().enumerate() {
                                let set = walls & crosses == 0 && drawn[(j + offset) as usize];
                                crease |= u32::from(set) << bit;
                            }
                        } else if !face(local, f as u32) {
                            continue;
                        }
                        out.push([pack_voxel(local, f as u32), material | crease << 18]);
                        if SLOTS {
                            slots.push(i as u32);
                        }
                    }
                }
            }
        }
        Ok((out, slots))
    }

    /// The slot's voxel (absolute index).
    pub fn voxel(&self, slot: usize) -> [i32; 3] {
        self.at(slot)
    }
}

/// A face's first word: voxel `local` in its level's box (each coordinate under [`MAX_DIM`])
/// and its face `face` (0..6), as [`Grid::faces`] lays them out.
pub fn pack_voxel(local: [u32; 3], face: u32) -> u32 {
    local[0] | local[1] << COORD_BITS | local[2] << (2 * COORD_BITS) | face << FACE_SHIFT
}

/// The voxel in its level's box a face's first word names ([`pack_voxel`]).
pub fn word_voxel(word: u32) -> [u32; 3] {
    [0, 1, 2].map(|a| (word >> (a * COORD_BITS)) & (MAX_DIM - 1))
}

/// The face (`figure.wgsl`'s order) a face's first word names ([`pack_voxel`]).
pub fn word_face(word: u32) -> u32 {
    (word >> FACE_SHIFT) & 7
}

/// **FINE-DIRS: the order a level's faces are kept in, by direction** (faces numbered as
/// [`word_face`]: 0 -x, 1 +x, 2 -y, 3 +y, 4 -z, 5 +z): -x, +y, -z, +x, +z, -y. A voxel engine
/// draws only the directions a model's faces can show the eye; seen from above (the game's
/// camera, and the sun) that is +y, one of the x pair and one of the z pair, and in this order
/// two of those four sets are one run of faces and the other two are two runs (of all 720
/// orders, none takes fewer runs over the four, nor fewer at most).
pub const DIR_ORDER: [u32; 6] = [0, 3, 4, 1, 5, 2];

/// Each face's place in [`DIR_ORDER`].
pub const DIR_RANK: [u32; 6] = {
    let mut rank = [0; 6];
    let mut j = 0;
    while j < 6 {
        rank[DIR_ORDER[j] as usize] = j as u32;
        j += 1;
    }
    rank
};

/// Every direction (a bit a face number, as [`word_face`]).
pub const ALL_DIRS: u8 = 0b11_1111;

/// Whether `faces` are in [`DIR_ORDER`].
pub fn by_direction(faces: &[[u32; 2]]) -> bool {
    faces.windows(2).all(|w| DIR_RANK[word_face(w[0][0]) as usize % 6] <= DIR_RANK[word_face(w[1][0]) as usize % 6])
}

/// **FINE-DIRS: where each direction's faces start** in a level kept in [`DIR_ORDER`]: entry
/// `j` is the first face of direction `DIR_ORDER[j]`, entry 6 the face count.
pub fn direction_spans(faces: &[[u32; 2]]) -> [u32; 7] {
    let mut count = [0u32; 6];
    for f in faces {
        count[DIR_RANK[word_face(f[0]) as usize % 6] as usize] += 1;
    }
    let mut spans = [0u32; 7];
    for j in 0..6 {
        spans[j + 1] = spans[j] + count[j];
    }
    spans
}

/// **FINE-DIRS: the runs of faces a draw submits** of a level with `spans`
/// ([`direction_spans`]) when it shows the directions in `mask` (a bit a face number): each a
/// range of the level's faces. A direction with no faces never splits a run.
pub fn direction_runs(spans: &[u32; 7], mask: u8) -> impl Iterator<Item = std::ops::Range<u32>> + '_ {
    let mut j = 0;
    std::iter::from_fn(move || {
        while j < 6 {
            let shown = |j: usize| mask >> DIR_ORDER[j] & 1 == 1;
            if !shown(j) || spans[j] == spans[j + 1] {
                j += 1;
                continue;
            }
            let start = spans[j];
            while j < 6 && (shown(j) || spans[j] == spans[j + 1]) {
                j += 1;
            }
            return Some(start..spans[j]);
        }
        None
    })
}

/// QUAD-MERGE: bits of a quad word ([`pack_quad`]) naming its first face (in its level).
pub const QUAD_FIRST_BITS: u32 = 22;
/// QUAD-MERGE: the most voxels a quad spans along either of its face's axes.
pub const QUAD_MAX: u32 = 32;

/// **QUAD-MERGE: a quad's word**: its first face `first` (in its level's faces, under
/// 2^[`QUAD_FIRST_BITS`]) and its span, `w` voxels along its face's U axis and `h` along its V
/// (1..=[`QUAD_MAX`] each): `first | (w - 1) << 22 | (h - 1) << 27`. Its faces are the level's
/// `first..first + w * h`, row by row along V, each row along U.
pub fn pack_quad(first: u32, w: u32, h: u32) -> u32 {
    first | (w - 1) << QUAD_FIRST_BITS | (h - 1) << (QUAD_FIRST_BITS + 5)
}

/// QUAD-MERGE: a quad word's first face and span ([`pack_quad`]).
pub fn quad_parts(q: u32) -> (u32, u32, u32) {
    (q & ((1 << QUAD_FIRST_BITS) - 1), (q >> QUAD_FIRST_BITS & 31) + 1, (q >> (QUAD_FIRST_BITS + 5)) + 1)
}

/// QUAD-MERGE: where each direction's quads start ([`direction_spans`] of the faces each quad
/// begins with).
pub fn quad_spans(faces: &[[u32; 2]], quads: &[u32]) -> [u32; 7] {
    let firsts: Vec<[u32; 2]> = quads.iter().map(|&q| faces.get(quad_parts(q).0 as usize).copied().unwrap_or([0; 2])).collect();
    direction_spans(&firsts)
}

impl Level {
    /// **QUAD-MERGE: its faces merged into quads**, as any voxel game merges a mesh's faces:
    /// faces of one direction in one plane that touch, and whose `key` is the same (`None`: the
    /// face is never merged), into one rectangle each, greedily (each quad as wide along its
    /// face's U axis as it goes, then as many whole rows along V). A quad never crosses a
    /// multiple of `block` voxels on any axis (the box's first voxel is absolute voxel `min`),
    /// nor [`QUAD_MAX`]; a side face's (normal along x or z) spans one row of one height (V is
    /// up), a top or bottom face's both ways. The faces are put in their quads' order (each
    /// quad's in a row, [`pack_quad`]), still by direction; a quad of one face is a quad too.
    /// Nothing changes for a skinned level, one not by direction, or when no two faces merge.
    pub fn merge_quads(&mut self, block: u32, min: [i32; 3], key: impl Fn([u32; 2]) -> Option<u32>) {
        self.quads.clear();
        let n = self.faces.len();
        if n == 0 || !self.skin.is_empty() || !by_direction(&self.faces) || n >= 1 << QUAD_FIRST_BITS {
            return;
        }
        // QUAD-MERGE-2: built where the plant models are built (off the frame, but on the
        // path from a camera move to a plant drawn fine), so a dense lookup a plane at a time,
        // each key once: the same quads as a map of every face, at a fraction of the cost.
        let dims = self.dims.map(|d| d as usize);
        if self.faces.iter().any(|f| {
            let c = word_voxel(f[0]);
            (0..3).any(|a| c[a] as usize >= dims[a])
        }) {
            return;
        }
        let block = i64::from(block.max(1));
        let spans = direction_spans(&self.faces);
        let keys: Vec<Option<u32>> = self.faces.iter().map(|&f| key(f)).collect();
        let at = |i: usize| word_voxel(self.faces[i][0]).map(|x| x as usize);
        let axis = |a: [i32; 3]| a.iter().position(|&x| x != 0).unwrap_or(0);
        // One plane's faces of one direction by place (face + 1; 0: none), emptied after it.
        let plane_cells = (0..3).map(|a| dims[(a + 1) % 3] * dims[(a + 2) % 3]).max().unwrap_or(0);
        let mut plane = vec![0u32; plane_cells];
        let mut order: Vec<u32> = Vec::with_capacity(n);
        let mut quads: Vec<u32> = Vec::new();
        let mut used = vec![false; n];
        let mut sorted: Vec<u64> = Vec::new();
        for j in 0..6 {
            let f = DIR_ORDER[j] as usize;
            let (ua, va, na) = (axis(U[f]), axis(V[f]), axis(N[f]));
            let (us, vs) = (i64::from(U[f][ua]), i64::from(V[f][va]));
            // By plane, then along V, then along U (each as its axis runs), as one word each:
            // the plane, V and U places (9 bits each, past `MAX_DIM`), then the face (unique).
            let flip = |x: usize, step: i64| if step > 0 { x as u64 } else { u64::from(MAX_DIM) - 1 - x as u64 };
            sorted.clear();
            sorted.extend((spans[j] as usize..spans[j + 1] as usize).map(|i| {
                let c = at(i);
                let place = (c[na] as u64) << (2 * COORD_BITS) | flip(c[va], vs) << COORD_BITS | flip(c[ua], us);
                place << QUAD_FIRST_BITS | i as u64
            }));
            sorted.sort_unstable();
            let face_mask = (1u64 << QUAD_FIRST_BITS) - 1;
            let sorted: Vec<usize> = sorted.iter().map(|&x| (x & face_mask) as usize).collect();
            // A top or bottom face's quad takes whole rows along V too; a side face's is one row.
            let two_ways = f == 2 || f == 3;
            let du = dims[ua];
            // How many voxels on from `x` along axis `ax` (by `step`) stay in the box and the block.
            let reach = |x: usize, ax: usize, step: i64| -> i64 {
                let abs = i64::from(min[ax]) + x as i64;
                let (in_box, in_block) = if step > 0 {
                    (dims[ax] as i64 - 1 - x as i64, block - 1 - abs.rem_euclid(block))
                } else {
                    (x as i64, abs.rem_euclid(block))
                };
                in_box.min(in_block)
            };
            let mut s = 0;
            while s < sorted.len() {
                let depth = at(sorted[s])[na];
                let e = s + sorted[s..].iter().take_while(|&&i| at(i)[na] == depth).count();
                let faces = &sorted[s..e];
                for &i in faces {
                    let c = at(i);
                    plane[c[va] * du + c[ua]] = i as u32 + 1;
                }
                for &i in faces {
                    if used[i] {
                        continue;
                    }
                    let c = at(i);
                    let k = keys[i];
                    let most_w = (reach(c[ua], ua, us) + 1).min(i64::from(QUAD_MAX));
                    let most_h = if two_ways { (reach(c[va], va, vs) + 1).min(i64::from(QUAD_MAX)) } else { 1 };
                    // The face at `c + a U + b V` when it joins this quad (within `most_w`, `most_h`).
                    let join = |a: i64, b: i64| -> Option<usize> {
                        k?;
                        let (pu, pv) = ((c[ua] as i64 + a * us) as usize, (c[va] as i64 + b * vs) as usize);
                        let o = plane[pv * du + pu].checked_sub(1)? as usize;
                        (!used[o] && keys[o] == k).then_some(o)
                    };
                    let mut w = 1i64;
                    while w < most_w && join(w, 0).is_some() {
                        w += 1;
                    }
                    let mut h = 1i64;
                    while h < most_h && (0..w).all(|a| join(a, h).is_some()) {
                        h += 1;
                    }
                    quads.push(pack_quad(order.len() as u32, w as u32, h as u32));
                    let start = order.len();
                    for b in 0..h {
                        for a in 0..w {
                            let o = if a == 0 && b == 0 { i } else { join(a, b).expect("a face of the quad") };
                            order.push(o as u32);
                        }
                    }
                    for &o in &order[start..] {
                        used[o as usize] = true;
                    }
                }
                for &i in faces {
                    let c = at(i);
                    plane[c[va] * du + c[ua]] = 0;
                }
                s = e;
            }
        }
        if quads.len() == n {
            return;
        }
        self.faces = order.iter().map(|&i| self.faces[i as usize]).collect();
        self.quads = quads;
    }
}

/// One palette entry, linear light, and its glow if it emits.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Colour {
    pub base: [f32; 3],
    pub emit: Option<[f32; 3]>,
}

/// One level of a model, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// A voxel's edge, model units (world voxels).
    pub size: f32,
    /// The model-frame point of its box's first corner (face coordinate 0).
    pub origin: [f32; 3],
    pub dims: [u32; 3],
    /// Voxels drawn and faces ([`Grid::faces`]).
    pub voxels: usize,
    pub faces: Vec<[u32; 2]>,
    /// FINE-RIG Arm SKIN: per face (empty when the level is not skinned) its voxel's skin,
    /// [`crate::fine_skin::SkinRecord`] packed: joints, weights, weight gradients, 0.
    pub skin: Vec<[u32; 4]>,
    /// QUAD-MERGE: its faces merged into quads ([`Level::merge_quads`]; empty: none), a word
    /// each ([`pack_quad`]), in [`DIR_ORDER`]. The plant layer draws a grown plant from these.
    pub quads: Vec<u32>,
}

impl Level {
    /// The bytes its faces (their skin, and QUAD-MERGE its quads) take on the device.
    pub fn bytes(&self) -> usize {
        self.faces.len() * 8 + self.quad_slots() * 8 + self.skin.len() * 16
    }

    /// QUAD-MERGE: the face slots (two words each) its quads take, two to a slot.
    pub fn quad_slots(&self) -> usize {
        self.quads.len().div_ceil(2)
    }

    /// **FINE-DIRS: its faces put in [`DIR_ORDER`]**, each direction's in the order they had
    /// (their skin records with them). Nothing moves when they already are; QUAD-MERGE: faces
    /// that move drop the quads (which name them by place).
    pub fn sort_by_direction(&mut self) {
        if by_direction(&self.faces) {
            return;
        }
        self.quads.clear();
        // COVER-CHURN: the stable sort by direction as one counting pass: each face goes to
        // the next place of its direction's span, so each direction keeps its faces' order.
        let rank = |f: &[u32; 2]| DIR_RANK[word_face(f[0]) as usize % 6] as usize;
        let spans = direction_spans(&self.faces);
        let mut next = [0usize; 6];
        for j in 0..6 {
            next[j] = spans[j] as usize;
        }
        let mut order = vec![0u32; self.faces.len()];
        for (i, f) in self.faces.iter().enumerate() {
            let r = rank(f);
            order[next[r]] = i as u32;
            next[r] += 1;
        }
        self.faces = order.iter().map(|&i| self.faces[i as usize]).collect();
        if self.skin.len() == order.len() {
            self.skin = order.iter().map(|&i| self.skin[i as usize]).collect();
        }
    }
}

/// Which voxels a level draws (see the module).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    /// Those whose cover reaches this share (0..1].
    Cover(f32),
    /// Those with a set finest voxel's middle within half their edge of their middle.
    Ball,
}

/// How a model's chain is made.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelSpec {
    pub name: String,
    /// The finest voxel's edge, model units (a world voxel divided by a power of two).
    pub finest: f32,
    /// The model-frame point where absolute voxel index 0 begins, at every level.
    pub anchor: [f32; 3],
    /// Levels to make, the finest first (at least 1).
    pub levels: usize,
    /// Which voxels each level draws.
    pub fill: Fill,
    /// Whether its parts move by bones (faces between bones are kept).
    pub rigged: bool,
}

/// A model's geometry can be owned by the builder's cache, the presenter
/// and the render core at the same time. Share the complete chain, including face and skin data.
/// Builders edit the levels in place until a reader shares them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Levels(Arc<Vec<Level>>);

impl From<Vec<Level>> for Levels {
    fn from(levels: Vec<Level>) -> Self { Self(Arc::new(levels)) }
}

impl std::ops::Deref for Levels {
    type Target = Vec<Level>;
    fn deref(&self) -> &Vec<Level> { &self.0 }
}

impl std::ops::DerefMut for Levels {
    fn deref_mut(&mut self) -> &mut Vec<Level> { Arc::make_mut(&mut self.0) }
}

impl<'a> IntoIterator for &'a Levels {
    type Item = &'a Level;
    type IntoIter = std::slice::Iter<'a, Level>;
    fn into_iter(self) -> Self::IntoIter { self.iter() }
}

impl<'a> IntoIterator for &'a mut Levels {
    type Item = &'a mut Level;
    type IntoIter = std::slice::IterMut<'a, Level>;
    fn into_iter(self) -> Self::IntoIter { self.iter_mut() }
}

impl IntoIterator for Levels {
    type Item = Level;
    type IntoIter = std::vec::IntoIter<Level>;
    fn into_iter(self) -> Self::IntoIter { Arc::unwrap_or_clone(self.0).into_iter() }
}

/// A model's level chain and palette.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub name: String,
    pub finest: f32,
    pub rigged: bool,
    pub levels: Levels,
    pub palette: Vec<Colour>,
    /// A sphere round every level's voxels, model frame (culling).
    pub centre: [f32; 3],
    pub radius: f32,
    /// The highest point of the finest level over the frame's y = 0, model units (a plant's
    /// sway measures heights against it).
    pub top: f32,
}

impl Model {
    /// The chain from the finest level: `spec.levels` levels, each [`Grid::downsample`] of the
    /// last, each drawn by `spec.fill`.
    pub fn build(spec: &ModelSpec, finest: Grid, palette: Vec<Colour>) -> Result<Model, String> {
        Self::build_with_last_grid(spec, finest, palette).map(|(model, _)| model)
    }

    /// Build as in [`Self::build`], keeping the last grid's unthresholded coverage so a
    /// caller can continue the chain with a different fill without widening the bounds.
    pub fn build_with_last_grid(spec: &ModelSpec, finest: Grid, palette: Vec<Colour>) -> Result<(Model, Grid), String> {
        Self::build_with_last_grid_where(spec, finest, palette, |_, _, _, _| true)
    }

    /// COVER-CHURN: [`Self::build_with_last_grid`] without the faces `face(level, the level
    /// box's first voxel, local voxel, face)` refuses: the model it makes is the full one with
    /// those faces dropped from its levels (their order and every other face as they were),
    /// made without working out the dropped faces' creases.
    pub fn build_with_last_grid_where(spec: &ModelSpec, finest: Grid, palette: Vec<Colour>,
        face: impl Fn(usize, [i32; 3], [u32; 3], u32) -> bool) -> Result<(Model, Grid), String> {
        let fill_ok = match spec.fill {
            Fill::Cover(t) => t > 0.0 && t <= 1.0,
            Fill::Ball => true,
        };
        if spec.levels == 0 || !fill_ok || !(spec.finest > 0.0) {
            return Err(format!("{}: levels {}, fill {:?}, finest {}", spec.name, spec.levels, spec.fill, spec.finest));
        }
        if palette.len() > MAX_COLOURS {
            return Err(format!("{}: {} colours", spec.name, palette.len()));
        }
        let mut levels = Vec::with_capacity(spec.levels);
        let mut coarse = None;
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let mut top = 0.0f32;
        for k in 0..spec.levels {
            let grid = coarse.as_ref().unwrap_or(&finest);
            let size = spec.finest * (1u32 << k) as f32;
            let origin = [0, 1, 2].map(|a| spec.anchor[a] + grid.min[a] as f32 * size);
            let drawn = match spec.fill {
                Fill::Cover(t) => grid.mask(t),
                Fill::Ball => grid.ball(&finest, k as u32),
            };
            let faces = grid.faces_of_where(&drawn, spec.rigged, |local, f| face(k, grid.min, local, f))
                .map_err(|e| format!("{} level {k}: {e}", spec.name))?;
            for a in 0..3 {
                lo[a] = lo[a].min(origin[a]);
                hi[a] = hi[a].max(origin[a] + grid.dims[a] as f32 * size);
            }
            if k == 0 {
                top = origin[1] + grid.dims[1] as f32 * size;
            }
            let mut level = Level { size, origin, dims: grid.dims, voxels: drawn.iter().map(|&d| usize::from(d)).sum(), faces, skin: Vec::new(), quads: Vec::new() };
            level.sort_by_direction();
            levels.push(level);
            if k + 1 < spec.levels {
                coarse = Some(grid.downsample());
            }
        }
        let centre = [0, 1, 2].map(|a| 0.5 * (lo[a] + hi[a]));
        let radius = 0.5 * ((hi[0] - lo[0]).powi(2) + (hi[1] - lo[1]).powi(2) + (hi[2] - lo[2]).powi(2)).sqrt();
        let model = Model { name: spec.name.clone(), finest: spec.finest, rigged: spec.rigged, levels: levels.into(), palette, centre, radius, top };
        Ok((model, coarse.unwrap_or(finest)))
    }

    /// The device bytes of its faces, every level.
    pub fn bytes(&self) -> usize {
        self.levels.iter().map(Level::bytes).sum()
    }

    /// FINE-DIRS: every level's faces in [`DIR_ORDER`] ([`Level::sort_by_direction`]).
    pub fn sort_by_direction(&mut self) {
        // A prepared model is normally already in order. Avoid asking for
        // mutable access until we actually need to change a level.
        if let Some(first) = self.levels.iter().position(|l| !by_direction(&l.faces)) {
            self.levels[first..].iter_mut().for_each(Level::sort_by_direction);
        }
    }
}

// --- the pick -----------------------------------------------------------------------------

/// How the levels are picked and changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodLook {
    /// The on-screen voxel size aimed for, pixels.
    pub target_px: f32,
    /// How far past half a level the ideal must move before the drawn level changes
    /// (levels): a camera resting at a boundary does not flicker between two.
    pub hysteresis: f32,
    /// Seconds a change of level cross-fades over, on the frame clock.
    pub fade_s: f32,
}

impl Default for LodLook {
    fn default() -> LodLook {
        LodLook { target_px: 2.0, hysteresis: 0.25, fade_s: 0.4 }
    }
}

/// The level (0 the finest, fractional) whose voxel covers `target_px` pixels, where one model
/// unit spans `px_per_unit` pixels and the finest voxel is `finest` units.
pub fn ideal_level(px_per_unit: f32, finest: f32, target_px: f32) -> f32 {
    let finest_px = (px_per_unit * finest).max(1e-12);
    (target_px.max(1e-12) / finest_px).log2()
}

/// The hermite ease the figure pass's cross-fades use, 0..1 over 0..1.
fn ease(t: f64) -> f32 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
    (t * t * (3.0 - 2.0 * t)) as f32
}

/// One instance's level over time: the level it shows, and while a change fades, the one it
/// leaves and when the change began.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LodState {
    level: u8,
    from: Option<u8>,
    since: f64,
}

impl LodState {
    /// First sight: the nearest level to `ideal`, drawn at once (nothing to fade from).
    pub fn new(ideal: f32, levels: u8) -> LodState {
        LodState { level: Self::nearest(ideal, levels), from: None, since: f64::NEG_INFINITY }
    }

    fn nearest(ideal: f32, levels: u8) -> u8 {
        let last = f32::from(levels.max(1) - 1);
        let v = if ideal.is_finite() { ideal.clamp(0.0, last) } else { last };
        v.round() as u8
    }

    /// The level it shows (the one a fade is heading to).
    pub fn level(&self) -> u8 {
        self.level
    }

    /// The level a change leaves, until the next [`LodState::update`] after its fade ends
    /// (whether or not it still draws).
    pub fn leaving(&self) -> Option<u8> {
        self.from
    }

    /// Whether a change is still fading at `now`.
    pub fn fading(&self, now: f64, look: &LodLook) -> bool {
        self.from.is_some() && now >= self.since && now - self.since < f64::from(look.fade_s)
    }

    /// Move toward `ideal` at `now` (frame clock seconds). The level changes only once the
    /// ideal is more than half a level plus `look.hysteresis` from the shown one; then the
    /// change fades over `look.fade_s`, and no other starts until it ends.
    pub fn update(&mut self, ideal: f32, levels: u8, now: f64, look: &LodLook) {
        if self.from.is_some() && !self.fading(now, look) {
            self.from = None;
        }
        if self.from.is_some() {
            return;
        }
        let last = f32::from(levels.max(1) - 1);
        let want = if ideal.is_finite() { ideal.clamp(0.0, last) } else { last };
        if (want - f32::from(self.level)).abs() > 0.5 + look.hysteresis.max(0.0) {
            let next = Self::nearest(want, levels);
            if next != self.level {
                self.from = Some(self.level);
                self.level = next;
                self.since = now;
                if look.fade_s <= 0.0 {
                    self.from = None;
                }
            }
        }
    }

    /// What to draw at `now`: the level leaving (or the only one) and, while a change fades,
    /// the level arriving with its weight (0 → 1). The two weights sum to one.
    pub fn draw(&self, now: f64, look: &LodLook) -> (u8, Option<(u8, f32)>) {
        match self.from {
            Some(from) if self.fading(now, look) => {
                let w = ease((now - self.since) / f64::from(look.fade_s.max(1e-6)));
                (from, Some((self.level, w)))
            }
            _ => (self.level, None),
        }
    }
}

/// Levels per instance, by a key that stays the instance's from frame to frame.
#[derive(Clone, Debug, Default)]
pub struct LodBook {
    /// PIC-FINE: FxHash (a frame steps every instance's state; the order is never read).
    states: rustc_hash::FxHashMap<u64, LodState>,
}

impl LodBook {
    /// The instance `key`'s state after this frame's `ideal`.
    pub fn step(&mut self, key: u64, ideal: f32, levels: u8, now: f64, look: &LodLook) -> LodState {
        let s = self.states.entry(key).or_insert_with(|| LodState::new(ideal, levels));
        s.update(ideal, levels, now, look);
        *s
    }

    pub fn clear(&mut self) {
        self.states.clear();
    }

    /// Keep only the instances whose key `keep` accepts.
    pub fn retain(&mut self, mut keep: impl FnMut(u64) -> bool) {
        self.states.retain(|&k, _| keep(k));
    }

    /// The instance `key`'s state as it stands (not stepped).
    pub fn get(&self, key: u64) -> Option<LodState> {
        self.states.get(&key).copied()
    }
}

// --- a change of model and a first appearance (MODELS-WORLD) --------------------------------

/// **One instance's model over time**, so a switch of model never pops (MODELS-WORLD: a
/// building's candidate switched live): the model it shows and, while a switch cross-fades
/// (over the levels' `fade_s`, through the figure layers as a change of level does), the one it
/// leaves. A switch waits for a level fade in progress to end, and while it fades the level
/// holds; a second switch waits for the first to end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelSwap {
    shown: usize,
    from: Option<usize>,
    since: f64,
}

impl ModelSwap {
    /// First sight: model `model` at once.
    pub fn new(model: usize) -> ModelSwap {
        ModelSwap { shown: model, from: None, since: f64::NEG_INFINITY }
    }

    /// The model it shows (the one a switch heads to).
    pub fn shown(&self) -> usize {
        self.shown
    }

    /// The model a switch leaves, until the next [`ModelSwap::update`] after its fade ends
    /// (whether or not it still draws).
    pub fn leaving(&self) -> Option<usize> {
        self.from
    }

    /// Whether a switch is still fading at `now`.
    pub fn fading(&self, now: f64, look: &LodLook) -> bool {
        self.from.is_some() && now >= self.since && now - self.since < f64::from(look.fade_s)
    }

    /// Move toward `want` at `now`: a switch starts only when none fades and the instance's
    /// level is not fading (`level_fading`).
    pub fn update(&mut self, want: usize, level_fading: bool, now: f64, look: &LodLook) {
        if self.from.is_some() && !self.fading(now, look) {
            self.from = None;
        }
        if self.from.is_none() && !level_fading && want != self.shown {
            self.from = Some(self.shown);
            self.shown = want;
            self.since = now;
            if look.fade_s <= 0.0 {
                self.from = None;
            }
        }
    }

    /// What to draw at `now`: the model leaving (or the only one) and, while a switch fades, the
    /// model arriving with its weight (0 -> 1).
    pub fn draw(&self, now: f64, look: &LodLook) -> (usize, Option<(usize, f32)>) {
        match self.from {
            Some(from) if self.fading(now, look) => (from, Some((self.shown, ease((now - self.since) / f64::from(look.fade_s.max(1e-6)))))),
            _ => (self.shown, None),
        }
    }
}

/// **How far an instance has eased in**, 0 → 1 over `ease_s` from `since` (the frame clock
/// when it first appeared), by the levels' hermite ease; 1 at once for `ease_s` 0 or less.
pub fn appear(since: f64, now: f64, ease_s: f32) -> f32 {
    if ease_s <= 0.0 {
        return 1.0;
    }
    ease((now - since) / f64::from(ease_s))
}

// --- the rigged animals' drawing style ------------------------------------------------------

/// How a rigged fine animal is drawn (FINE-RIG, Wrysk 2026-10-24: both kept, switchable):
/// Arm SKIN's bending voxels (its level chain moved by the bones) or Arm LIVE's posed mesh
/// voxelised afresh each frame ([`crate::fine_live`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FineStyle {
    #[default]
    Skin,
    Live,
}

/// **The style a rig instance heads for** (LIVE-WARM): the one asked for, except that LIVE is
/// only asked once it can draw (`live_ready`: its pipelines compile off the frame path). Until
/// then a switch to LIVE keeps drawing SKIN and no fade starts; once it is ready the switch
/// cross-fades as any other ([`StyleFade::update`]). A switch never waits on a frame.
pub fn style_to_show(asked: FineStyle, live_ready: bool) -> FineStyle {
    if live_ready { asked } else { FineStyle::Skin }
}

/// **One instance's style over time**, so a switch never pops: the style it shows and, while
/// a switch cross-fades (over the levels' `fade_s`, on the frame clock, through the figure
/// layers as a change of level does), the one it leaves. A switch waits for a level fade in
/// progress to end, and while it fades the level holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StyleFade {
    shown: FineStyle,
    from: Option<FineStyle>,
    since: f64,
}

impl StyleFade {
    /// First sight: drawn in `style` at once.
    pub fn new(style: FineStyle) -> StyleFade {
        StyleFade { shown: style, from: None, since: f64::NEG_INFINITY }
    }

    /// The style it shows (the one a switch is heading to).
    pub fn shown(&self) -> FineStyle {
        self.shown
    }

    /// Whether a switch is still fading at `now`.
    pub fn fading(&self, now: f64, look: &LodLook) -> bool {
        self.from.is_some() && now >= self.since && now - self.since < f64::from(look.fade_s)
    }

    /// Move toward `want` at `now`: a switch starts only when none is fading and the instance's
    /// level is not fading (`level_fading`).
    pub fn update(&mut self, want: FineStyle, level_fading: bool, now: f64, look: &LodLook) {
        if self.from.is_some() && !self.fading(now, look) {
            self.from = None;
        }
        if self.from.is_none() && !level_fading && want != self.shown {
            self.from = Some(self.shown);
            self.shown = want;
            self.since = now;
            if look.fade_s <= 0.0 {
                self.from = None;
            }
        }
    }

    /// Drawn in `style` at once (an instance nobody sees).
    pub fn snap(&mut self, style: FineStyle) {
        *self = StyleFade::new(style);
    }

    /// What to draw at `now`: the style leaving (or the only one) and, while a switch fades, the
    /// style arriving with its weight (0 -> 1, the figure layers' mix as for a change of level).
    pub fn draw(&self, now: f64, look: &LodLook) -> (FineStyle, Option<(FineStyle, f32)>) {
        match self.from {
            Some(from) if self.fading(now, look) => (from, Some((self.shown, ease((now - self.since) / f64::from(look.fade_s.max(1e-6)))))),
            _ => (self.shown, None),
        }
    }
}

/// SIZE-TRUE: the whole voxels (indices `start..end`, voxel `q` spanning `q..q + 1`) that a
/// span `lo..hi` (in voxels) rounds to: `n` of them, the extent rounded to the nearest (halves
/// up), at least one, centred as nearly as whole voxels allow on its middle (halves up).
pub fn rounded_span(lo: f64, hi: f64) -> (i64, i64) {
    let n = ((hi - lo + 0.5).floor() as i64).max(1);
    let start = (0.5 * (lo + hi) - 0.5 * n as f64 + 0.5).floor() as i64;
    (start, start + n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(n: i32, at: [i32; 3]) -> Vec<([i32; 3], u16, u8)> {
        let mut v = Vec::new();
        for z in 0..n {
            for y in 0..n {
                for x in 0..n {
                    v.push(([at[0] + x, at[1] + y, at[2] + z], 1, 0));
                }
            }
        }
        v
    }

    /// SIZE-TRUE, hand-worked: a span rounds to the nearest whole voxels (halves up), at
    /// least one, centred on its middle (halves up); never more than the nearest count when it
    /// sits off the lattice, never none when it is thin.
    #[test]
    fn a_span_rounds_to_the_nearest_whole_voxels_centred_on_its_middle() {
        // 3 centred on 0: voxels -1, 0, 1.
        assert_eq!(rounded_span(-1.5, 1.5), (-1, 2));
        // 6 long, an eighth off the lattice (the frondgrazer at its world voxel): -3..3.
        assert_eq!(rounded_span(-2.875, 3.125), (-3, 3));
        // 6 long, half a voxel off the lattice: 6 (middles at both ends would make 7), the
        // middle 3.25 rounding up to the voxels 0..6 (middle 3).
        assert_eq!(rounded_span(0.25, 6.25), (0, 6));
        // 2.2 long, placed so that three voxel middles fall inside it: still 2, round 1.55.
        assert_eq!(rounded_span(0.45, 2.65), (1, 3));
        // Thinner than a voxel: the one voxel its middle is in.
        assert_eq!(rounded_span(0.0, 0.4), (0, 1));
        assert_eq!(rounded_span(-0.3, 0.1), (-1, 0));
    }

    #[test]
    fn a_coarse_voxel_holds_the_share_of_its_children_that_are_set() {
        // Three of the eight children of coarse voxel (0, 0, 0).
        let g = Grid::from_cells([([0, 0, 0], 1, 0), ([1, 0, 0], 1, 0), ([0, 1, 1], 1, 0)]);
        let c = g.downsample();
        assert_eq!(c.cover[c.index([0, 0, 0]).unwrap()], 3.0 / 8.0);
        assert!(!c.is_set([0, 0, 0], 0.5), "3 of 8 is under a half");
        assert!(c.is_set([0, 0, 0], 0.25), "and over a quarter");
        // Five of eight passes a half.
        let g = Grid::from_cells(cube(2, [0, 0, 0]).into_iter().take(5));
        assert!(g.downsample().is_set([0, 0, 0], 0.5));
    }

    #[test]
    fn coverage_is_kept_down_the_whole_chain() {
        // A ragged blob straddling negative and positive indices: the finest voxels each
        // level stands for never change.
        let mut cells = cube(5, [-3, 0, -2]);
        cells.extend(cube(3, [2, 4, 1]));
        cells.push(([9, 9, 9], 2, 0));
        let mut g = Grid::from_cells(cells.clone());
        let finest = g.covered();
        assert_eq!(finest, cells.len() as f64);
        for level in 1..5 {
            g = g.downsample();
            let stood_for = g.covered() * 8f64.powi(level);
            assert!((stood_for - finest).abs() < 1e-3, "level {level}: {stood_for} vs {finest}");
        }
    }

    #[test]
    fn levels_line_up_with_the_coarse_grid_at_negative_indices() {
        // Voxels -2 and -1 are coarse voxel -1; 0 and 1 are coarse 0.
        let g = Grid::from_cells([([-2, 0, 0], 1, 0), ([-1, 0, 0], 1, 0)]);
        let c = g.downsample();
        assert_eq!(c.min, [-1, 0, 0]);
        assert_eq!(c.cover[c.index([-1, 0, 0]).unwrap()], 2.0 / 8.0);
        assert!(c.index([0, 0, 0]).is_none());
    }

    #[test]
    fn a_coarse_voxel_takes_the_colour_covering_most_of_it() {
        let mut cells = vec![([0, 0, 0], 7, 3), ([1, 0, 0], 7, 3), ([0, 1, 0], 7, 3)];
        cells.push(([1, 1, 0], 9, 5));
        let c = Grid::from_cells(cells).downsample();
        let i = c.index([0, 0, 0]).unwrap();
        assert_eq!((c.colour[i], c.bone[i]), (7, 3));
    }

    #[test]
    fn downsample_clips_each_pair_to_the_box_and_leaves_holes_empty() {
        let empty = Grid::from_cells([]);
        assert_eq!(empty.downsample(), empty);
        // Each axis starts on the second child. The first parent has just
        // one child, the last has all eight. Leave the fourth parent empty.
        let mut cells = cube(3, [-1, -3, 1]);
        cells.retain(|&([x, y, z], _, _)| x < 0 || y < -2 || z > 1);
        let c = Grid::from_cells(cells.into_iter().map(|(p, _, _)| (p, 7, 3))).downsample();
        assert_eq!(c.min, [-1, -2, 0]);
        assert_eq!(c.dims, [2; 3]);
        assert_eq!(c.cover, [1., 2., 2., 0., 2., 4., 4., 8.].map(|v| v / 8.));
        assert_eq!(c.colour, [7, 7, 7, 0, 7, 7, 7, 7]);
        assert_eq!(c.bone, [3, 3, 3, 0, 3, 3, 3, 3]);
    }

    #[test]
    fn downsample_breaks_weighted_ties_for_colour_and_bone_independently() {
        // Colours 7 and 8 tie at 3/4 despite 8 having more children.
        // Bones 5 and 6 also tie at 3/4. No one child has the winning pair.
        let mut g = Grid {
            min: [0; 3], dims: [2; 3],
            cover: vec![0.5, 0.25, 0.25, 0.5, 0.25, 0.25, 0., 0.],
            colour: vec![9, 8, 8, 7, 7, 8, 0, 0],
            bone: vec![5, 5, 6, 6, 3, 3, 0, 0],
        };
        let c = g.downsample();
        assert_eq!(c.cover, [0.25]);
        assert_eq!((c.colour[0], c.bone[0]), (7, 5));

        // All eight keys fit, including a zero key arriving last.
        g.cover.fill(1.);
        g.colour = (0..8).rev().collect();
        g.bone = (0..8).collect();
        let c = g.downsample();
        assert_eq!((c.colour[0], c.bone[0]), (0, 0));
    }

    #[test]
    fn face_scan_rejects_a_box_larger_than_its_channels() {
        let mut grid = Grid::from_cells([([0; 3], 1, 0)]);
        grid.dims[0] = 2;
        assert!(grid.faces_with_slots(&[true], false).is_err());
        grid.cover.push(1.);
        assert!(grid.faces_with_slots(&[true; 2], false).is_err());
        grid.colour.push(2);
        assert!(grid.faces_with_slots(&[true; 2], true).is_err());
        grid.bone.push(0);
        assert_eq!(grid.faces_with_slots(&[true; 2], true).unwrap().0.len(), 10);
    }

    #[test]
    fn boundary_faces_have_no_crease_even_on_a_solid_box() {
        let g = Grid::from_cells(cube(3, [-1; 3]));
        let faces = g.faces(0.5, false).unwrap();
        assert_eq!(faces.len(), 6 * 9);
        assert!(faces.iter().all(|face| face[1] >> 18 == 0));
    }

    #[test]
    fn a_lone_occluder_sets_only_its_bit_even_on_a_thin_box() {
        for f in 0..6 {
            for (bit, [du, dv]) in EDGES.into_iter().enumerate() {
                let p = [0, 1, 2].map(|a| N[f][a] + du * U[f][a] + dv * V[f][a]);
                let g = Grid::from_cells([([0; 3], 1, 0), (p, 2, 0)]);
                let (faces, slots) = g.faces_with_slots(&g.mask(0.5), false).unwrap();
                // The cells meet at an edge or corner. Each contributes six
                // faces, lower slot first even when the origin is a mixed corner.
                let i = g.index([0; 3]).unwrap();
                let k = if i < g.index(p).unwrap() { f } else { 6 + f };
                assert_eq!(faces.len(), 12);
                assert_eq!((slots[k], word_face(faces[k][0])), (i as u32, f as u32));
                assert_eq!(faces[k][1] >> 18, 1 << bit, "face {f}, occluder {p:?}");
            }
        }
    }

    #[test]
    fn faces_are_the_open_ones_and_joints_between_bones_are_kept() {
        let one = Grid::from_cells([([0, 0, 0], 1, 0)]);
        assert_eq!(one.faces(0.5, false).unwrap().len(), 6);
        let two = Grid::from_cells([([0, 0, 0], 1, 0), ([1, 0, 0], 1, 0)]);
        assert_eq!(two.faces(0.5, false).unwrap().len(), 10, "the shared face is hidden");
        let jointed = Grid::from_cells([([0, 0, 0], 1, 0), ([1, 0, 0], 1, 1)]);
        assert_eq!(jointed.faces(0.5, true).unwrap().len(), 12, "a face between two bones stays");
        assert_eq!(jointed.faces(0.5, false).unwrap().len(), 10);
    }

    #[test]
    fn a_face_word_names_its_voxel_face_colour_bone_and_crease() {
        // A floor of two voxels and one standing on the first: the second's top (+y, face 3)
        // has the standing voxel beside it in its open plane at du = -1.
        let g = Grid::from_cells([([0, 0, 0], 4, 2), ([1, 0, 0], 5, 2), ([0, 1, 0], 4, 2)]);
        let faces = g.faces(0.5, false).unwrap();
        let top = faces
            .iter()
            .find(|w| word_voxel(w[0]) == [1, 0, 0] && word_face(w[0]) == 3)
            .expect("the second voxel's top is open");
        assert_eq!(top[1] & 4095, 5);
        assert_eq!((top[1] >> 12) & 63, 2);
        assert_eq!((top[1] >> 18) & 255, 1, "only the -u neighbour (bit 0) is set");
    }

    #[test]
    fn a_box_past_a_face_word_is_refused() {
        // 9 bits a coordinate: a box 512 long (0..=511) fits, 513 does not, on every axis.
        for a in 0..3 {
            let far = |d: i32| std::array::from_fn::<i32, 3, _>(|k| if k == a { d } else { 0 });
            let fits = Grid::from_cells([([0, 0, 0], 1, 0), (far(511), 1, 0)]);
            assert!(fits.faces(0.5, false).is_ok(), "axis {a}: a 512 box fits");
            let past = Grid::from_cells([([0, 0, 0], 1, 0), (far(512), 1, 0)]);
            let err = past.faces(0.5, false).expect_err("a 513 box is past a face word");
            assert!(err.contains("past 512 voxels"), "axis {a}: {err}");
        }
    }

    /// FINE-DIM: a box longer than 256 (the old 8 bits) builds its faces, and a face whose
    /// voxel is past 255 names that voxel, its face, colour, bone and crease, by the layout
    /// `x | y << 9 | z << 18 | face << 27` and `colour | bone << 12 | crease << 18`.
    #[test]
    fn a_box_longer_than_256_builds_faces_that_name_their_far_voxels() {
        for a in 0..3 {
            let at = |d: i32, up: i32| {
                let mut p = [0; 3];
                p[a] = d;
                // "Up" is the next axis round, so the crease neighbour is off the long axis.
                p[(a + 1) % 3] = up;
                p
            };
            // A long axis of 400 voxels: voxel 0, and at 398 a voxel with one standing on
            // its +up neighbour's side at 399 (the crease) and its last neighbour along a.
            let g = Grid::from_cells([(at(0, 0), 1, 0), (at(398, 0), 4095, 63), (at(399, 1), 2, 1)]);
            assert_eq!(g.dims[a], 400);
            let faces = g.faces(0.5, false).expect("a 400 box builds its faces");
            assert_eq!(faces.len(), 18, "three lone voxels, six faces each");
            // The far voxel's +up face: up axis (a+1)%3, positive, is face 2 * ((a+1)%3) + 1.
            let up_face = 2 * ((a + 1) % 3) as u32 + 1;
            let mut want = [0u32; 3];
            want[a] = 398;
            let word = faces.iter().find(|w| word_voxel(w[0]) == want && word_face(w[0]) == up_face).expect("the far voxel's up face");
            // By hand: 398 in the coordinate's 9 bits, the face at bit 27.
            assert_eq!(word[0], 398 << (9 * a as u32) | up_face << 27);
            assert_eq!(word[1] & 4095, 4095, "colour");
            assert_eq!((word[1] >> 12) & 63, 63, "bone");
            // Its open plane's neighbour at 399 one step up is the standing voxel: one of the
            // crease's four side bits (du or dv = +-1), and no corner bit.
            let crease = word[1] >> 18;
            assert_eq!(crease.count_ones(), 1, "one neighbour in the open plane: {crease:08b}");
            assert!(crease & 0x0F != 0, "an edge neighbour, not a corner: {crease:08b}");
            // The same voxel's other faces decode to the same place; nothing wraps to 398 - 256.
            assert_eq!(faces.iter().filter(|w| word_voxel(w[0]) == want).count(), 6);
            let mut wrapped = [0u32; 3];
            wrapped[a] = 398 - 256;
            assert!(faces.iter().all(|w| word_voxel(w[0]) != wrapped));
        }
    }

    #[test]
    fn the_shader_reads_the_face_word_as_fine_rs_packs_it() {
        let wgsl = include_str!("../shaders/rcore_fine.wgsl");
        for line in [
            format!("const FINE_COORD_BITS = {COORD_BITS}u;"),
            format!("const FINE_COORD_MASK = {}u;", MAX_DIM - 1),
            format!("const FINE_FACE_SHIFT = {FACE_SHIFT}u;"),
            format!("const FINE_QUAD_FIRST_BITS = {QUAD_FIRST_BITS}u;"),
        ] {
            assert!(wgsl.contains(&line), "rcore_fine.wgsl lacks `{line}`");
        }
        assert_eq!(pack_voxel([MAX_DIM - 1; 3], 5) & !VOXEL_MASK, 5 << FACE_SHIFT);
        assert_eq!(word_voxel(pack_voxel([511, 300, 7], 4)), [511, 300, 7]);
    }

    #[test]
    fn a_sorted_model_shares_its_geometry_and_an_edit_detaches_it() {
        let spec = ModelSpec { name: "patch".into(), finest: 0.25, anchor: [0.; 3], levels: 2, fill: Fill::Cover(0.5), rigged: false };
        let source = Model::build(&spec, Grid::from_cells(cube(4, [0; 3])), vec![Colour::default(); 2]).unwrap();
        let mut scene = source.clone();
        scene.sort_by_direction();
        assert!(Arc::ptr_eq(&scene.levels.0, &source.levels.0));
        let face = source.levels[0].faces[0];
        scene.levels[0].faces[0][1] ^= 1;
        assert_ne!(scene.levels[0].faces[0], face);
        assert_eq!(source.levels[0].faces[0], face);

        // An unsorted source may also be shared. Uploading it orders only
        // the copy being installed, leaving both source and other readers alone.
        let mut raw = source.clone();
        raw.levels[0].faces.reverse();
        let mut sorted = raw.clone();
        sorted.sort_by_direction();
        assert!(by_direction(&sorted.levels[0].faces));
        assert!(!by_direction(&raw.levels[0].faces));
        assert_eq!(source.levels[0].faces[0], face);
    }

    #[test]
    fn a_model_chain_halves_its_voxel_each_level_and_keeps_its_place() {
        let spec = ModelSpec { name: "t".into(), finest: 0.25, anchor: [-0.5, 0.0, -0.5], levels: 3, fill: Fill::Cover(0.5), rigged: false };
        let m = Model::build(&spec, Grid::from_cells(cube(8, [0, 0, 0])), vec![Colour::default(); 2]).unwrap();
        let sizes: Vec<f32> = m.levels.iter().map(|l| l.size).collect();
        assert_eq!(sizes, vec![0.25, 0.5, 1.0]);
        for l in &m.levels {
            assert_eq!(l.origin, [-0.5, 0.0, -0.5], "an 8-cube from index 0 starts at the anchor at every level");
            assert_eq!(l.dims[0] as f32 * l.size, 2.0, "and spans the same 2 units");
        }
        assert_eq!(m.levels[2].voxels, 8);
        assert_eq!(m.top, 2.0);
    }

    #[test]
    fn the_ball_rule_keeps_a_sheet_one_finest_voxel_thick_at_every_level() {
        // A 16 x 16 sheet in the y = 7 plane of a 16-cube box: each coarse voxel it passes holds
        // only a sliver (cover 1/2, 1/4, 1/8, 1/16 down the chain), which a share of a half
        // loses past level 1; the ball rule keeps the voxels whose middle it passes near.
        let mut cells: Vec<([i32; 3], u16, u8)> = Vec::new();
        for z in 0..16 {
            for x in 0..16 {
                cells.push(([x, 7, z], 1, 0));
            }
        }
        cells.push(([0, 0, 0], 1, 0));
        cells.push(([15, 15, 15], 1, 0));
        let finest = Grid::from_cells(cells);
        let mut g = finest.clone();
        for level in 1..=4u32 {
            g = g.downsample();
            let ball = g.ball(&finest, level);
            let s = 1 << level;
            // The coarse row holding y = 7, whose middle is within s/2 of it.
            let row = 7 / s;
            for z in 0..16 / s {
                for x in 0..16 / s {
                    let i = g.index([x, row, z]).unwrap();
                    assert!(ball[i], "level {level}: the sheet's voxel ({x}, {row}, {z})");
                }
            }
            if level >= 2 {
                assert!(g.mask(0.5).iter().zip(&ball).all(|(m, b)| !m || *b), "a half's voxels are the ball's too");
                assert!(!g.is_set([0, row, 0], 0.5), "level {level}: a half loses the sheet");
            }
        }
    }

    #[test]
    fn the_ball_rule_leaves_a_voxel_whose_only_set_child_is_in_its_corner() {
        // Level 2 (4-voxel edge): one finest voxel in the corner (its middle 1.5 * sqrt(3) from
        // the voxel's, past the radius 2) is not drawn; one by the middle is.
        let corner = Grid::from_cells([([0, 0, 0], 1, 0)]);
        let g = corner.downsample().downsample();
        assert_eq!(g.ball(&corner, 2), vec![false]);
        let middle = Grid::from_cells([([1, 2, 1], 1, 0)]);
        let g = middle.downsample().downsample();
        assert_eq!(g.ball(&middle, 2), vec![true]);
        // Level 1: every child's middle is within the radius (sqrt(3)/2 < 1).
        let g = corner.downsample();
        assert_eq!(g.ball(&corner, 1), vec![true]);
    }

    #[test]
    fn a_model_chain_by_the_ball_rule_draws_what_its_rule_names() {
        let spec = ModelSpec { name: "t".into(), finest: 0.25, anchor: [-0.5, 0.0, -0.5], levels: 3, fill: Fill::Ball, rigged: false };
        let m = Model::build(&spec, Grid::from_cells([([0, 0, 0], 1, 0)]), vec![Colour::default(); 2]).unwrap();
        // The lone corner voxel: drawn at level 0 and 1, not at level 2.
        assert_eq!(m.levels.iter().map(|l| l.voxels).collect::<Vec<_>>(), vec![1, 1, 0]);
        assert_eq!(m.levels[2].faces.len(), 0);
    }

    fn look() -> LodLook {
        LodLook { target_px: 2.0, hysteresis: 0.25, fade_s: 0.5 }
    }

    #[test]
    fn the_ideal_level_doubles_its_voxel_when_the_pixels_halve() {
        // The finest voxel at 2 px: level 0; at 1 px: level 1 (a voxel twice as big covers 2 px).
        assert!((ideal_level(8.0, 0.25, 2.0) - 0.0).abs() < 1e-6);
        assert!((ideal_level(4.0, 0.25, 2.0) - 1.0).abs() < 1e-6);
        assert!((ideal_level(16.0, 0.25, 2.0) + 1.0).abs() < 1e-6);
        assert!((ideal_level(8.0, 0.25, 4.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_camera_resting_at_a_boundary_does_not_flicker() {
        let l = look();
        let mut s = LodState::new(0.4, 4);
        assert_eq!(s.level(), 0);
        let mut t = 0.0;
        // The ideal wanders round the boundary between levels 0 and 1, within the margin.
        for k in 0..600 {
            let ideal = 0.5 + 0.2 * ((k as f32) * 0.37).sin();
            s.update(ideal, 4, t, &l);
            assert_eq!(s.level(), 0, "frame {k}: ideal {ideal}");
            t += 1.0 / 60.0;
        }
        // Past the margin it changes once, and stays while the ideal stays there.
        s.update(0.8, 4, t, &l);
        assert_eq!(s.level(), 1);
        for k in 0..120 {
            t += 1.0 / 60.0;
            s.update(0.8 + 0.1 * ((k as f32) * 0.5).sin(), 4, t, &l);
            assert_eq!(s.level(), 1);
        }
        // Coming back needs the ideal past the margin on the other side.
        s.update(0.3, 4, t + 1.0, &l);
        assert_eq!(s.level(), 1, "0.3 is within half a level and the margin of 1");
        s.update(0.2, 4, t + 2.0, &l);
        assert_eq!(s.level(), 0);
    }

    #[test]
    fn a_change_of_level_cross_fades_on_the_frame_clock() {
        let l = look();
        let mut s = LodState::new(0.0, 4);
        s.update(2.0, 4, 10.0, &l);
        assert_eq!(s.level(), 2);
        // At the start the leaving level is whole; the arriving one rises without a step.
        let (a, b) = s.draw(10.0, &l);
        assert_eq!((a, b.map(|b| b.0)), (0, Some(2)));
        assert_eq!(b.unwrap().1, 0.0);
        let mut last = 0.0f32;
        let mut t = 10.0;
        while t < 10.0 + f64::from(l.fade_s) {
            let (_, b) = s.draw(t, &l);
            let w = b.expect("fading").1;
            assert!((0.0..=1.0).contains(&w) && w >= last, "{w} after {last}");
            assert!(w - last < 0.1, "no step at 60 fps: {last} -> {w}");
            last = w;
            t += 1.0 / 60.0;
        }
        // Once it ends only the new level is drawn.
        assert_eq!(s.draw(10.0 + f64::from(l.fade_s), &l), (2, None));
    }

    #[test]
    fn no_second_change_starts_while_one_fades() {
        let l = look();
        let mut s = LodState::new(0.0, 4);
        s.update(1.0, 4, 0.0, &l);
        s.update(3.0, 4, 0.1, &l);
        assert_eq!(s.level(), 1, "the fade to 1 runs out first");
        s.update(3.0, 4, 0.6, &l);
        assert_eq!(s.level(), 3);
        // Ideals past either end draw the last or the first level.
        let mut far = LodState::new(9.0, 4);
        assert_eq!(far.level(), 3);
        far.update(-5.0, 4, 1.0, &l);
        assert_eq!(far.level(), 0);
    }

    #[test]
    fn a_style_switch_waits_for_a_level_fade_then_cross_fades_without_a_jump() {
        let l = LodLook { target_px: 2.0, hysteresis: 0.25, fade_s: 0.5 };
        let mut s = StyleFade::new(FineStyle::Skin);
        // Asked while the level fades: nothing starts.
        s.update(FineStyle::Live, true, 1.0, &l);
        assert_eq!(s.draw(1.0, &l), (FineStyle::Skin, None));
        // Then it starts at weight 0, rises, and lands on the new style alone.
        s.update(FineStyle::Live, false, 2.0, &l);
        let mut last = -1.0;
        for i in 0..=10 {
            let t = 2.0 + 0.05 * f64::from(i);
            s.update(FineStyle::Live, false, t, &l);
            match s.draw(t, &l) {
                (FineStyle::Skin, Some((FineStyle::Live, w))) => {
                    assert!(w >= last && (0.0..=1.0).contains(&w), "t {t}: weight {w} after {last}");
                    if i == 0 {
                        assert_eq!(w, 0.0, "a switch starts from the old style alone");
                    }
                    last = w;
                }
                other => assert!(t >= 2.5 && other == (FineStyle::Live, None), "t {t}: {other:?}"),
            }
        }
        assert_eq!(s.draw(2.6, &l), (FineStyle::Live, None));
        // Asked back mid-fade: the fade runs out first, then fades back.
        let mut s = StyleFade::new(FineStyle::Skin);
        s.update(FineStyle::Live, false, 0.0, &l);
        s.update(FineStyle::Skin, false, 0.2, &l);
        assert_eq!(s.draw(0.2, &l).1.map(|b| b.0), Some(FineStyle::Live));
        s.update(FineStyle::Skin, false, 0.6, &l);
        assert_eq!(s.draw(0.6, &l), (FineStyle::Live, Some((FineStyle::Skin, 0.0))));
    }

    #[test]
    fn a_model_switch_waits_for_a_level_fade_cross_fades_and_lands_on_the_new_model() {
        let l = LodLook { target_px: 2.0, hysteresis: 0.25, fade_s: 0.5 };
        let mut s = ModelSwap::new(3);
        s.update(7, true, 1.0, &l);
        assert_eq!(s.draw(1.0, &l), (3, None), "a level fading holds the switch");
        s.update(7, false, 2.0, &l);
        assert_eq!(s.draw(2.0, &l), (3, Some((7, 0.0))));
        let (_, mid) = s.draw(2.25, &l);
        assert!(mid.is_some_and(|(m, w)| m == 7 && w > 0.0 && w < 1.0), "{mid:?}");
        assert_eq!(s.draw(2.5, &l), (7, None));
        // Asked back mid-fade: the first runs out, then the second starts from weight 0.
        let mut s = ModelSwap::new(0);
        s.update(1, false, 0.0, &l);
        s.update(0, false, 0.2, &l);
        assert_eq!(s.shown(), 1);
        s.update(0, false, 0.6, &l);
        assert_eq!(s.draw(0.6, &l), (1, Some((0, 0.0))));
    }

    #[test]
    fn appearing_eases_from_nothing_to_whole() {
        assert_eq!(appear(1.0, 1.0, 0.5), 0.0);
        let mid = appear(1.0, 1.25, 0.5);
        assert!(mid > 0.0 && mid < 1.0);
        assert_eq!(appear(1.0, 1.5, 0.5), 1.0);
        assert_eq!(appear(1.0, 0.0, 0.5), 0.0, "before it appeared");
        assert_eq!(appear(1.0, 1.0, 0.0), 1.0, "no ease");
    }

    /// An uneven shape (a step, a hole, a lone voxel): every direction has faces, in
    /// different numbers.
    fn uneven() -> Grid {
        let mut cells = cube(3, [0, 0, 0]);
        cells.retain(|c| c.0 != [1, 1, 1] && c.0 != [2, 2, 2]);
        cells.push(([5, 0, 1], 2, 0));
        cells.push(([1, 3, 0], 3, 0));
        Grid::from_cells(cells)
    }

    /// FINE-DIRS: a sorted level holds every face it held (each with its own skin record), each
    /// direction's span holds exactly that direction's faces, the spans in [`DIR_ORDER`], each
    /// direction's faces in the order they had.
    #[test]
    fn a_level_by_direction_keeps_its_faces_and_each_span_holds_only_its_direction() {
        let g = uneven();
        let faces = g.faces(0.5, false).unwrap();
        assert!(!by_direction(&faces), "the fixture starts out of order");
        // A skin record naming its face (its first word), to see that it moves with it.
        let skin: Vec<[u32; 4]> = faces.iter().map(|f| [f[0], f[1], 7, 0]).collect();
        let mut level = Level { size: 1.0, origin: [0.0; 3], dims: g.dims, voxels: 0, faces: faces.clone(), skin, quads: Vec::new() };
        level.sort_by_direction();
        assert!(by_direction(&level.faces));
        let mut a = faces.clone();
        let mut b = level.faces.clone();
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b, "the same faces");
        assert!(level.faces.iter().zip(&level.skin).all(|(f, k)| k[0] == f[0] && k[1] == f[1]), "each skin record with its face");
        let spans = direction_spans(&level.faces);
        assert_eq!(spans[0], 0);
        assert_eq!(spans[6] as usize, faces.len());
        for (j, &dir) in DIR_ORDER.iter().enumerate() {
            let span = &level.faces[spans[j] as usize..spans[j + 1] as usize];
            let want: Vec<[u32; 2]> = faces.iter().copied().filter(|f| word_face(f[0]) == dir).collect();
            assert!(!want.is_empty(), "the fixture has faces of direction {dir}");
            assert_eq!(span, want.as_slice(), "direction {dir}: its faces, in their order");
        }
        let again = level.clone();
        level.sort_by_direction();
        assert_eq!(level, again, "a sorted level stays as it is");
    }

    /// FINE-DIRS: the model builder keeps every level by direction.
    #[test]
    fn a_built_model_keeps_every_level_by_direction() {
        let spec = ModelSpec { name: "u".into(), finest: 0.25, anchor: [0.0; 3], levels: 3, fill: Fill::Ball, rigged: false };
        let m = Model::build(&spec, uneven(), vec![Colour::default(); 4]).unwrap();
        assert!(m.levels.iter().all(|l| !l.faces.is_empty() && by_direction(&l.faces)));
    }

    /// FINE-DIRS: the runs a draw submits for any set of directions are exactly the faces of
    /// those directions, in order, apart (two runs never touch); seen from above (+y, one of
    /// each side pair) no set takes more than two runs.
    #[test]
    fn the_runs_of_a_set_of_directions_are_exactly_its_faces() {
        // Counts by place in DIR_ORDER, some directions empty.
        for counts in [[3u32, 1, 4, 1, 5, 9], [0, 2, 0, 3, 0, 1], [2, 0, 0, 0, 0, 2], [0; 6]] {
            let mut spans = [0u32; 7];
            for j in 0..6 {
                spans[j + 1] = spans[j] + counts[j];
            }
            let dir_of = |face: u32| DIR_ORDER[(0..6).find(|&j| face >= spans[j] && face < spans[j + 1]).unwrap()];
            for mask in 0..64u8 {
                let runs: Vec<_> = direction_runs(&spans, mask).collect();
                let got: Vec<u32> = runs.iter().flat_map(|r| r.clone()).collect();
                let want: Vec<u32> = (0..spans[6]).filter(|&f| mask >> dir_of(f) & 1 == 1).collect();
                assert_eq!(got, want, "mask {mask:06b}, counts {counts:?}");
                assert!(runs.iter().all(|r| r.start < r.end), "no empty run");
                assert!(runs.windows(2).all(|w| w[0].end < w[1].start), "runs apart: {runs:?}");
            }
        }
        let spans = [0, 1, 2, 3, 4, 5, 6];
        let bit = |d: u32| 1u8 << d;
        let mut runs: Vec<usize> = [0, 1]
            .iter()
            .flat_map(|&x| [4, 5].map(|z| direction_runs(&spans, bit(3) | bit(x) | bit(z)).count()))
            .collect();
        runs.sort_unstable();
        assert_eq!(runs, [1, 1, 2, 2]);
    }

    /// QUAD-MERGE: every face of a merged level once, each quad's faces those its word names
    /// (one direction, one plane, the quad's rectangle, one key, one block).
    fn check_quads(level: &Level, before: &[[u32; 2]], block: i64, min: [i32; 3], key: impl Fn([u32; 2]) -> Option<u32>) {
        let mut a = before.to_vec();
        let mut b = level.faces.clone();
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b, "the same faces");
        assert!(by_direction(&level.faces));
        let mut next = 0;
        for &q in &level.quads {
            let (first, w, h) = quad_parts(q);
            assert_eq!(first, next, "quads in their faces' order");
            next += w * h;
            let f0 = level.faces[first as usize];
            let (d, c0) = (word_face(f0[0]) as usize, word_voxel(f0[0]).map(i64::from));
            assert!(h == 1 || d == 2 || d == 3, "a side face's quad is one row");
            for bb in 0..h {
                for aa in 0..w {
                    let f = level.faces[(first + bb * w + aa) as usize];
                    assert_eq!(word_face(f[0]) as usize, d);
                    let want = [0, 1, 2].map(|x| c0[x] + i64::from(aa) * i64::from(U[d][x]) + i64::from(bb) * i64::from(V[d][x]));
                    assert_eq!(word_voxel(f[0]).map(i64::from), want, "row {bb}, place {aa} of the quad");
                    if w * h > 1 {
                        assert!(key(f).is_some() && key(f) == key(f0), "one key a quad");
                    }
                    let abs = |p: [i64; 3]| [0, 1, 2].map(|x| (i64::from(min[x]) + p[x]).div_euclid(block));
                    assert_eq!(abs(want), abs(c0), "one block a quad");
                }
            }
        }
        assert_eq!(next as usize, level.faces.len(), "every face in a quad");
        assert_eq!(quad_spans(&level.faces, &level.quads)[6] as usize, level.quads.len());
    }

    fn level_of(g: &Grid) -> Level {
        let mut l = Level { size: 1.0, origin: [0.0; 3], dims: g.dims, voxels: 0, faces: g.faces(0.5, false).unwrap(), skin: Vec::new(), quads: Vec::new() };
        l.sort_by_direction();
        l
    }

    /// QUAD-MERGE, worked: a 4 x 1 x 4 slab's 48 faces are 6 quads (its top and bottom 4 x 4,
    /// each side a row of 4); in blocks of 2 each 4 x 4 is four 2 x 2 and each row two, 16.
    #[test]
    fn a_slab_merges_into_a_quad_a_side_and_blocks_cut_them() {
        let g = Grid::from_cells((0..4).flat_map(|x| (0..4).map(move |z| ([x, 0, z], 0u16, 0u8))));
        for (block, want) in [(4u32, 6usize), (2, 16)] {
            let mut l = level_of(&g);
            let before = l.faces.clone();
            assert_eq!(before.len(), 48);
            l.merge_quads(block, g.min, |_| Some(0));
            assert_eq!(l.quads.len(), want, "block {block}");
            check_quads(&l, &before, i64::from(block), g.min, |_| Some(0));
        }
    }

    /// QUAD-MERGE: a column's side faces stand at four heights, so nothing merges and the level
    /// keeps no quads; nor does a face whose key is `None`, nor two of different keys.
    #[test]
    fn faces_at_two_heights_or_without_a_shared_key_stay_apart() {
        let column = Grid::from_cells((0..4).map(|y| ([0, y, 0], 0u16, 0u8)));
        let mut l = level_of(&column);
        let before = l.faces.clone();
        l.merge_quads(16, column.min, |_| Some(0));
        assert!(l.quads.is_empty() && l.faces == before, "a column of one voxel's width merges nothing");
        let g = Grid::from_cells((0..4).flat_map(|x| (0..4).map(move |z| ([x, 0, z], (x % 2) as u16, 0u8))));
        let by_colour = |f: [u32; 2]| Some(f[1] & 0xFFF);
        let mut l = level_of(&g);
        let before = l.faces.clone();
        l.merge_quads(4, g.min, by_colour);
        check_quads(&l, &before, 4, g.min, by_colour);
        // Columns of colour along x: the top and bottom each a 1 x 4 strip a colour column (along
        // their V, z), and each side row of four splits where its colour does.
        assert!(l.quads.len() > 6);
        let none_for_odd = |f: [u32; 2]| (f[1] & 1 == 0).then_some(0);
        let mut l = level_of(&g);
        l.merge_quads(4, g.min, none_for_odd);
        check_quads(&l, &before, 4, g.min, none_for_odd);
        for &q in &l.quads {
            let (first, w, h) = quad_parts(q);
            if w * h > 1 {
                assert!((first..first + w * h).all(|i| l.faces[i as usize][1] & 1 == 0), "a face keyed None stays alone");
            }
        }
    }

    /// QUAD-MERGE: a box that is not on the blocks' grid (its first voxel at -3) is cut where
    /// the absolute voxels cross a multiple of the block, and a quad word round-trips.
    #[test]
    fn blocks_are_counted_in_absolute_voxels() {
        let g = Grid::from_cells((-3..5).flat_map(|x| (0..2).map(move |z| ([x, 0, z], 0u16, 0u8))));
        assert_eq!(g.min[0], -3);
        let mut l = level_of(&g);
        let before = l.faces.clone();
        l.merge_quads(4, g.min, |_| Some(0));
        check_quads(&l, &before, 4, g.min, |_| Some(0));
        // Along x the box spans absolute -3..5: blocks -4..0, 0..4, 4..8, so the top is 3 quads.
        let top = quad_spans(&l.faces, &l.quads);
        let j = DIR_RANK[3] as usize;
        assert_eq!(top[j + 1] - top[j], 3);
        assert_eq!(quad_parts(pack_quad(123_456, 32, 7)), (123_456, 32, 7));
    }

    /// QUAD-MERGE-2: round 1's merge, a map of every face of a direction, kept as the
    /// reference the plane-at-a-time merge must match quad for quad.
    fn merge_by_map(l: &mut Level, block: u32, min: [i32; 3], key: impl Fn([u32; 2]) -> Option<u32>) {
        l.quads.clear();
        let n = l.faces.len();
        if n == 0 || !l.skin.is_empty() || !by_direction(&l.faces) || n >= 1 << QUAD_FIRST_BITS {
            return;
        }
        let block = i64::from(block.max(1));
        let dims = l.dims.map(i64::from);
        let spans = direction_spans(&l.faces);
        let mut order: Vec<u32> = Vec::with_capacity(n);
        let mut quads: Vec<u32> = Vec::new();
        let mut used = vec![false; n];
        for j in 0..6 {
            let f = DIR_ORDER[j] as usize;
            let (u, v) = (U[f].map(i64::from), V[f].map(i64::from));
            let dot = |c: [i64; 3], a: [i64; 3]| c[0] * a[0] + c[1] * a[1] + c[2] * a[2];
            let normal = N[f].iter().position(|&x| x != 0).unwrap_or(0);
            let range = spans[j] as usize..spans[j + 1] as usize;
            let at = |i: usize| word_voxel(l.faces[i][0]).map(i64::from);
            let mut index: std::collections::HashMap<[i64; 3], usize> = std::collections::HashMap::with_capacity(range.len());
            for i in range.clone() {
                index.insert(at(i), i);
            }
            let mut sorted: Vec<usize> = range.collect();
            sorted.sort_by_key(|&i| {
                let c = at(i);
                (c[normal], dot(c, v), dot(c, u))
            });
            let two_ways = f == 2 || f == 3;
            for &i in &sorted {
                if used[i] {
                    continue;
                }
                let c = at(i);
                let k = key(l.faces[i]);
                let cell = |p: [i64; 3]| [0, 1, 2].map(|a| (i64::from(min[a]) + p[a]).div_euclid(block));
                let home = cell(c);
                let join = |a: i64, b: i64| -> Option<usize> {
                    let p = [0, 1, 2].map(|x| c[x] + a * u[x] + b * v[x]);
                    if k.is_none() || (0..3).any(|x| p[x] < 0 || p[x] >= dims[x]) || cell(p) != home {
                        return None;
                    }
                    index.get(&p).copied().filter(|&o| !used[o] && key(l.faces[o]) == k)
                };
                let mut w = 1i64;
                while w < i64::from(QUAD_MAX) && join(w, 0).is_some() {
                    w += 1;
                }
                let mut h = 1i64;
                while two_ways && h < i64::from(QUAD_MAX) && (0..w).all(|a| join(a, h).is_some()) {
                    h += 1;
                }
                quads.push(pack_quad(order.len() as u32, w as u32, h as u32));
                let members: Vec<usize> = (0..h).flat_map(|b| (0..w).map(move |a| (a, b))).map(|(a, b)| if a == 0 && b == 0 { i } else { join(a, b).expect("a face of the quad") }).collect();
                for o in members {
                    used[o] = true;
                    order.push(o as u32);
                }
            }
        }
        if quads.len() == n {
            return;
        }
        l.faces = order.iter().map(|&i| l.faces[i as usize]).collect();
        l.quads = quads;
    }

    /// QUAD-MERGE-2: a blob of `count` random voxels in a `size`-voxel box (a fixed xorshift
    /// from `seed`), each a colour of four and its first voxel at `-off`.
    fn blob(seed: u64, size: i32, count: usize, off: i32) -> Grid {
        let mut x = seed.max(1);
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        Grid::from_cells((0..count).map(|_| {
            let r = next();
            let p = [0, 1, 2].map(|a| (r >> (a * 16) & 0xFFFF) as i32 % size - off);
            (p, (r >> 50 & 3) as u16, 0u8)
        }))
    }

    /// QUAD-MERGE-2: the plane-at-a-time merge gives round 1's quads and faces exactly, on
    /// blobs from sparse to solid, with faces that never merge, blocks of 1 to 32 and boxes off
    /// the blocks' grid.
    #[test]
    fn the_merge_matches_a_map_of_every_face() {
        let some_alone = |f: [u32; 2]| (f[1] & 3 != 3).then_some(f[1] & 1);
        let all = |_: [u32; 2]| Some(0);
        let mut merged = 0;
        for seed in 1..=12u64 {
            let size = [3, 5, 9, 17, 33][seed as usize % 5];
            let count = (size * size * size) as usize * [1, 3, 8][seed as usize % 3] / 4;
            let g = blob(seed, size, count, (seed % 7) as i32);
            for block in [1u32, 2, 4, 16, 32] {
                for key in [&some_alone as &dyn Fn([u32; 2]) -> Option<u32>, &all] {
                    let mut a = level_of(&g);
                    let before = a.faces.clone();
                    let mut b = a.clone();
                    a.merge_quads(block, g.min, key);
                    merge_by_map(&mut b, block, g.min, key);
                    assert_eq!((&a.quads, &a.faces), (&b.quads, &b.faces), "seed {seed} block {block}");
                    if a.quads.is_empty() {
                        assert_eq!(a.faces, before, "nothing merged, nothing moved");
                    } else {
                        merged += 1;
                        check_quads(&a, &before, i64::from(block), g.min, key);
                    }
                }
            }
        }
        assert!(merged > 60, "most cases merge something ({merged} of 120)");
    }

    /// QUAD-MERGE-2: what the merge costs on a level as large as an umbrellafrond's finest
    /// (`--ignored --nocapture`, a release build): round 1's map against the plane-at-a-time.
    #[test]
    #[ignore]
    fn merge_cost() {
        // 45k voxels scattered in a 160-voxel box: about 250k faces.
        let g = blob(7, 160, 45_000, 0);
        let l = level_of(&g);
        let key = |f: [u32; 2]| Some(f[1] & 3);
        let time = |f: &dyn Fn(&mut Level)| {
            let mut best = f64::MAX;
            for _ in 0..5 {
                let mut m = l.clone();
                let t = std::time::Instant::now();
                f(&mut m);
                best = best.min(t.elapsed().as_secs_f64() * 1e3);
            }
            best
        };
        let map = time(&|m| merge_by_map(m, 16, g.min, key));
        let plane = time(&|m| m.merge_quads(16, g.min, key));
        let mut m = l.clone();
        m.merge_quads(16, g.min, key);
        println!("merge_cost: {} faces, {} quads; best of 5: map {map:.1} ms, plane {plane:.1} ms", l.faces.len(), m.quads.len());
    }
}

#[cfg(test)]
mod coarse_tests {
    use super::*;

    #[test]
    fn cropped_rows_carry_fractional_votes_across_two_levels() {
        // The six occupied children under (-1, -1, -1) at the second level
        // hold 1, 2, 1, 4, 2, 1 finest cells. The far corner stands alone.
        let half = Grid::from_cells([
            ([-3, -3, -3], 9, 8),
            ([-2, -3, -3], 9, 7), ([-1, -3, -3], 9, 7),
            ([-3, -2, -3], 9, 3),
            ([-2, -2, -3], 8, 8), ([-1, -2, -3], 8, 8),
            ([-2, -1, -3], 8, 8), ([-1, -1, -3], 8, 8),
            ([-3, -3, -2], 2, 7), ([-3, -3, -1], 2, 7),
            ([-2, -3, -2], 2, 7),
            ([0, 2, 1], 6, 4),
        ]).downsample();
        assert_eq!((half.min, half.dims), ([-2; 3], [3, 4, 3]));

        // Colours 8 and 9 each cover four cells, bones 7 and 8 each cover
        // five. Neither counting children nor copying the largest works.
        let quarter = half.downsample();
        assert_eq!((quarter.min, quarter.dims), ([-1; 3], [2; 3]));
        assert_eq!(quarter.cover, [11., 0., 0., 0., 0., 0., 0., 1.].map(|n| n / 64.));
        assert_eq!(quarter.colour, [8, 0, 0, 0, 0, 0, 0, 6]);
        assert_eq!(quarter.bone, [7, 0, 0, 0, 0, 0, 0, 4]);
    }

    #[test]
    fn a_kept_joint_at_a_box_corner_still_has_interior_creases() {
        let grid = Grid::from_cells([
            ([-1, 0, 0], 1, 0), ([0, 0, 0], 2, 0),
            ([0, 0, 1], 2, 0), ([0, 1, 1], 2, 0), ([0, 1, 0], 2, 0),
        ]);
        let mut drawn = grid.mask(0.5);
        drawn[grid.index([0, 1, 0]).unwrap()] = false;
        let (faces, slots) = grid.faces_keeping(&drawn, |i, j| (i, j) == (0, 1)).unwrap();
        // Four cells, three shared sides, one side of the joint kept.
        assert_eq!(faces.len(), 4 * 6 - 3 * 2 + 1);
        assert_eq!(slots.len(), faces.len());
        let mut corner = Vec::new();
        for (face, slot) in faces.iter().zip(slots) {
            if slot == 0 {
                assert_eq!(word_voxel(face[0]), [0; 3]);
                corner.push((word_face(face[0]), face[1] >> 18));
            }
        }
        // On +X only +U and +U+V are drawn. The +V cell is masked.
        // +Y sees one diagonal, +Z sees -U and -U+V. Negative faces look out.
        corner.sort_unstable();
        assert_eq!(corner, [(0, 0), (1, 0x82), (2, 0), (3, 0x80), (4, 0), (5, 0x41)]);
    }
}

/// COVER-CHURN: the faster walks equal the plain ones they replace, on sparse random grids
/// (thin sheets over uneven ground in a tall box, as the ground cover's bricks are).
#[cfg(test)]
mod churn_tests {
    use super::*;

    /// Cells of a rumpled sheet: columns over `n x n`, each 0..=3 high on a ground that
    /// wanders up and down, from seed `seed`; colours and bones varied.
    fn sheet(seed: u64, n: i32, at: [i32; 3]) -> Vec<([i32; 3], u16, u8)> {
        let mut s = seed | 1;
        let mut next = move || { s ^= s << 13; s ^= s >> 7; s ^= s << 17; s };
        let mut cells = Vec::new();
        for z in 0..n {
            for x in 0..n {
                let r = next();
                let ground = ((x / 3 + z / 5) % 7) * 3 + (r % 3) as i32;
                for y in 0..(r >> 8) as i32 % 4 {
                    cells.push(([at[0] + x, at[1] + ground + y, at[2] + z], (next() % 9) as u16, (next() % 5) as u8));
                }
            }
        }
        cells
    }

    /// The downsample as it was: every output voxel visited.
    fn plain_downsample(g: &Grid) -> Grid {
        if g.cover.is_empty() {
            return g.clone();
        }
        let lo = g.min.map(|v| v.div_euclid(2));
        let skip = g.min.map(|v| v.rem_euclid(2) as usize);
        let size = g.dims.map(|d| d as usize);
        let dims = [0, 1, 2].map(|a| (size[a] + skip[a]).div_ceil(2) as u32);
        let children = |a: usize, parent: usize| {
            let first = parent * 2;
            first.saturating_sub(skip[a])..(first + 2 - skip[a]).min(size[a])
        };
        let n = dims.iter().map(|&d| d as usize).product();
        let mut out = Grid { min: lo, dims, cover: vec![0.0; n], colour: vec![0; n], bone: vec![0; n] };
        let mut colours = [(0, 0.0); 8];
        let mut bones = [(0, 0.0); 8];
        let mut j = 0;
        for z in 0..dims[2] as usize {
            for y in 0..dims[1] as usize {
                let mut rows = [0; 4];
                let mut row_count = 0;
                for cz in children(2, z) {
                    for cy in children(1, y) {
                        rows[row_count] = size[0] * (cy + size[1] * cz);
                        row_count += 1;
                    }
                }
                for x in 0..dims[0] as usize {
                    let xs = children(0, x);
                    let mut count = 0;
                    let mut sum = 0.0;
                    for &row in &rows[..row_count] {
                        for i in row + xs.start..row + xs.end {
                            let w = g.cover[i];
                            if w > 0.0 {
                                sum += w;
                                colours[count] = (g.colour[i], w);
                                bones[count] = (g.bone[i], w);
                                count += 1;
                            }
                        }
                    }
                    if count > 0 {
                        out.cover[j] = sum / 8.0;
                        out.colour[j] = heaviest(&mut colours[..count]);
                        out.bone[j] = heaviest(&mut bones[..count]);
                    }
                    j += 1;
                }
            }
        }
        out
    }

    /// The ball rule as it is for any level, at the finest.
    fn plain_ball0(g: &Grid) -> Vec<bool> {
        let mut out = vec![false; g.cover.len()];
        for i in 0..g.cover.len() {
            if g.cover[i] > 0.0 && let Some(j) = g.index(g.at(i)) {
                out[j] = true;
            }
        }
        out
    }

    #[test]
    fn the_skipping_downsample_and_the_finest_ball_equal_the_plain_ones() {
        for seed in 1..40u64 {
            // Odd and even, negative and positive corners.
            let at = [(seed as i32 % 5) - 3, (seed as i32 % 3) * 7 - 4, -(seed as i32 % 4)];
            let mut g = Grid::from_cells(sheet(seed, 9 + seed as i32 % 9, at));
            assert_eq!(g.ball(&g, 0), plain_ball0(&g), "seed {seed}");
            for level in 0..4 {
                let fast = g.downsample();
                assert_eq!(fast, plain_downsample(&g), "seed {seed} level {level}");
                g = fast;
            }
        }
    }

    #[test]
    fn the_counting_direction_order_is_the_stable_sort() {
        for seed in 1..20u64 {
            let g = Grid::from_cells(sheet(seed, 12, [0, 0, 0]));
            let mut faces = g.faces(0.5, true).expect("faces");
            // Shuffle the directions' runs into one another, keeping a voxel's faces in order.
            let third = faces.len() / 3;
            faces.rotate_left(third);
            let level = |faces: Vec<[u32; 2]>| Level { size: 1.0, origin: [0.0; 3], dims: g.dims, voxels: 0,
                skin: faces.iter().enumerate().map(|(i, _)| [i as u32; 4]).collect(), faces, quads: vec![1] };
            let mut fast = level(faces.clone());
            fast.sort_by_direction();
            let mut order: Vec<usize> = (0..faces.len()).collect();
            order.sort_by_key(|&i| DIR_RANK[word_face(faces[i][0]) as usize % 6]);
            assert_eq!(fast.faces, order.iter().map(|&i| faces[i]).collect::<Vec<_>>(), "seed {seed}");
            assert_eq!(fast.skin, order.iter().map(|&i| [i as u32; 4]).collect::<Vec<_>>(), "seed {seed}: skin follows");
            assert!(fast.quads.is_empty(), "moved faces drop the quads");
        }
    }

    #[test]
    fn faces_made_without_refused_ones_are_the_faces_with_those_dropped() {
        // Refuse every -y face on an even row, and a +x face here and there, at level 0 only.
        let refuse = |k: usize, min: [i32; 3], v: [u32; 3], f: u32| {
            k == 0 && ((f == 2 && (min[1] + v[1] as i32) % 2 == 0) || (f == 1 && v[0] % 3 == 0))
        };
        for seed in 1..20u64 {
            let g = Grid::from_cells(sheet(seed, 10, [-3, 5, 2]));
            let drawn = g.mask(0.3);
            let all = g.faces_of(&drawn, true).expect("faces");
            let some = g.faces_of_where(&drawn, true, |v, f| !refuse(0, g.min, v, f)).expect("faces");
            let want: Vec<_> = all.iter().copied().filter(|w| !refuse(0, g.min, word_voxel(w[0]), word_face(w[0]))).collect();
            assert_eq!(some, want, "seed {seed}");
            let spec = ModelSpec { name: "sheet".into(), finest: 0.125, anchor: [0.0; 3], levels: 3, fill: Fill::Cover(0.23), rigged: false };
            let palette = vec![Colour::default(); 9];
            let (full, last) = Model::build_with_last_grid(&spec, g.clone(), palette.clone()).expect("model");
            let (mut cut, cut_last) = Model::build_with_last_grid_where(&spec, g.clone(), palette, |k, min, v, f| !refuse(k, min, v, f)).expect("model");
            assert_eq!(last, cut_last);
            let mut want = full.clone();
            let min = g.min;
            want.levels[0].faces.retain(|w| !refuse(0, min, word_voxel(w[0]), word_face(w[0])));
            assert_eq!(cut.levels[1..], want.levels[1..], "seed {seed}: coarser levels untouched");
            assert_eq!(cut.levels[0], want.levels[0], "seed {seed}");
            cut.levels = want.levels.clone();
            assert_eq!(cut, want, "seed {seed}: bounds and palette");
        }
    }
}

// COVER-CHURN: the faster walks on hand-worked single, full and sparse grids (independent pass).
#[cfg(test)]
#[path = "fine_churn_indep.rs"]
mod churn_indep;
