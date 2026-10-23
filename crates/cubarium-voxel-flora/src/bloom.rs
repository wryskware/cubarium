//! **Latticevine blooms** (POLLINATION-2, Wrysk 2026-10-22: "one bloom spans about 30 faces
//! and one sip pollinates the cluster"): which covered faces flower together as one bloom.
//!
//! POLLINATION-3: a bloom is a piece of one **patch**: covered faces of one direction in one
//! root cube that touch (voxels within one step on every axis, edges and corners included).
//!
//! - The world is laid out in cubes `root` voxels a side from the origin (the largest power
//!   of two within [`crate::cover::VineConfig::bloom_span_m`]): no bloom is wider, no patch
//!   crosses a cube's side (nor the x seam, which is always one).
//! - A patch of fewer than twice the target [`crate::cover::VineConfig::faces_per_bloom`]
//!   faces is one bloom, however its faces lie against the grid.
//! - A bigger patch is cut by a binary space partition of its own faces (no other patch's
//!   faces count): boxes split in two across `x`, then `y`, then `z`, round and round, down to
//!   single voxels. A box of `c` faces whose halves hold `a` and `b` (both some) splits when
//!   `c` is at least twice the target `T`, or when the halves are nearer the target than the
//!   whole, face by face on a log scale: `a·|ln(a/T)| + b·|ln(b/T)| < c·|ln(c/T)|`. A box
//!   under `T` never splits; a sliver cut off a box of about `T` keeps it whole. A box with
//!   one half empty passes to the next axis. Every bloom of the patch is a box's share of it.
//! - A bloom is named by its least face (`Face`'s order): a covered face, so names are
//!   distinct, and an uncovered face, never a member, is a bloom of its own.
//!
//! The grouping is a function of the cover alone, so it is never saved and needs no draw. It
//! is kept up to date face by face: covering or clearing a face re-groups its own root cube's
//! faces of its direction (a few hundred at most), and only the patches touching the face can
//! change: a patch's blooms stay put as the vine grows except where a box's count crosses its
//! split, or patches join or part.

use rustc_hash::FxHashMap;

use crate::cover::{Face, FaceDir};

/// **How blooms are cut**: the target faces per bloom and the root cube's side in voxels
/// ([`crate::FloraConfig::vine_bloom_shape`]). Off (every face its own bloom) when the target
/// is not positive or the root is one voxel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BloomShape {
    /// Faces per bloom aimed at.
    pub target: f64,
    /// The root cube's side in voxels, a power of two.
    pub root: u32,
}

impl BloomShape {
    /// Every face its own bloom.
    pub const OFF: BloomShape = BloomShape { target: 0.0, root: 1 };

    /// Whether faces group at all.
    pub fn on(self) -> bool {
        self.target > 0.0 && self.target.is_finite() && self.root > 1
    }

    /// Halvings per axis from the root to a voxel.
    fn bits(self) -> u32 {
        self.root.trailing_zeros()
    }
}

/// One direction in one root cube: the faces grouped together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Cell {
    dir: u8,
    cx: u32,
    cy: u32,
    cz: u32,
}

fn dir_byte(d: FaceDir) -> u8 {
    match d {
        FaceDir::PosX => 0,
        FaceDir::NegX => 1,
        FaceDir::PosZ => 2,
        FaceDir::NegZ => 3,
        FaceDir::Down => 4,
    }
}

/// Reused buffers of a re-grouping (no meaning; never compared).
#[derive(Clone, Debug, Default)]
struct Scratch {
    faces: Vec<(u32, Face)>,
    at: FxHashMap<(u32, u32, u32), u32>,
    patch: Vec<u32>,
    seen: Vec<bool>,
    queue: Vec<u32>,
    pieces: Vec<(usize, usize)>,
}

/// The cells' members and each slot's bloom, kept in step with the cover's face records
/// (slot for slot).
#[derive(Clone, Debug)]
pub(crate) struct BloomTree {
    shape: BloomShape,
    /// Storage slots of the covered faces in each cell.
    members: FxHashMap<Cell, Vec<u32>>,
    /// The bloom of the face in each slot.
    names: Vec<Face>,
    scratch: Scratch,
}

impl Default for BloomTree {
    fn default() -> BloomTree {
        BloomTree::new(BloomShape::OFF)
    }
}

impl BloomTree {
    fn new(shape: BloomShape) -> BloomTree {
        BloomTree { shape, members: FxHashMap::default(), names: Vec::new(), scratch: Scratch::default() }
    }

    pub(crate) fn shape(&self) -> BloomShape {
        self.shape
    }

    /// The bloom of the face in `slot`.
    pub(crate) fn name(&self, slot: usize) -> Option<Face> {
        self.names.get(slot).copied()
    }

    /// **The bloom an uncovered face falls in**: its own (no covered face is named by it).
    pub(crate) fn resolve(&self, f: Face) -> Face {
        f
    }

    fn cell(&self, f: Face) -> Cell {
        let b = self.shape.bits();
        Cell { dir: dir_byte(f.dir), cx: f.x >> b, cy: f.y >> b, cz: f.z >> b }
    }

    /// The slots of the covered faces of `f`'s direction in its root cube (empty when off).
    pub(crate) fn root_members(&self, f: Face) -> &[u32] {
        if !self.shape.on() {
            return &[];
        }
        self.members.get(&self.cell(f)).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Rebuilt from every covered face, in slot order.
    pub(crate) fn rebuild(&mut self, shape: BloomShape, faces: &[Face]) {
        *self = BloomTree::new(shape);
        self.names = faces.to_vec();
        if !shape.on() {
            return;
        }
        for (s, &f) in faces.iter().enumerate() {
            let cell = self.cell(f);
            self.members.entry(cell).or_default().push(s as u32);
        }
        let cells: Vec<Cell> = self.members.keys().copied().collect();
        for cell in cells {
            self.regroup(cell, |s| faces[s as usize]);
        }
    }

    /// Count `f`, newly covered in the next slot (`face_of(slot)`: the face in a slot, the new
    /// one included).
    pub(crate) fn push(&mut self, f: Face, face_of: impl Fn(u32) -> Face) {
        let slot = self.names.len() as u32;
        self.names.push(f);
        if !self.shape.on() {
            return;
        }
        let cell = self.cell(f);
        self.members.entry(cell).or_default().push(slot);
        self.regroup(cell, face_of);
    }

    /// Uncount `f` in `slot`, as the cover swaps its last record into `slot` (`face_of`
    /// reads the slots before the swap).
    pub(crate) fn swap_remove(&mut self, slot: u32, f: Face, face_of: impl Fn(u32) -> Face) {
        let last = self.names.len() as u32 - 1;
        self.names.swap_remove(slot as usize);
        if !self.shape.on() {
            return;
        }
        let cell = self.cell(f);
        if let Some(m) = self.members.get_mut(&cell) {
            if let Some(i) = m.iter().position(|&s| s == slot) {
                m.swap_remove(i);
            }
            if m.is_empty() {
                self.members.remove(&cell);
            }
        }
        if slot != last {
            let moved = face_of(last);
            if let Some(m) = self.members.get_mut(&self.cell(moved))
                && let Some(s) = m.iter_mut().find(|s| **s == last)
            {
                *s = slot;
            }
        }
        // The slots after the swap.
        self.regroup(cell, |s| if s == slot && slot != last { face_of(last) } else { face_of(s) });
    }

    /// Name every face of `cell` afresh: its patches, each one bloom or cut by its own
    /// partition (the module doc).
    fn regroup(&mut self, cell: Cell, face_of: impl Fn(u32) -> Face) {
        let Some(m) = self.members.get(&cell) else { return };
        let target = self.shape.target;
        let bits = self.shape.bits();
        let mut sc = std::mem::take(&mut self.scratch);
        sc.faces.clear();
        sc.faces.extend(m.iter().map(|&s| (s, face_of(s))));
        sc.at.clear();
        for (i, &(_, f)) in sc.faces.iter().enumerate() {
            sc.at.insert((f.x, f.y, f.z), i as u32);
        }
        let n = sc.faces.len();
        sc.seen.clear();
        sc.seen.resize(n, false);
        for start in 0..n {
            if sc.seen[start] {
                continue;
            }
            // The patch: every face touching one already in it.
            sc.patch.clear();
            sc.queue.clear();
            sc.seen[start] = true;
            sc.queue.push(start as u32);
            while let Some(i) = sc.queue.pop() {
                sc.patch.push(i);
                let f = sc.faces[i as usize].1;
                for dx in -1i64..=1 {
                    for dy in -1i64..=1 {
                        for dz in -1i64..=1 {
                            let (x, y, z) = (i64::from(f.x) + dx, i64::from(f.y) + dy, i64::from(f.z) + dz);
                            if x < 0 || y < 0 || z < 0 {
                                continue;
                            }
                            if let Some(&j) = sc.at.get(&(x as u32, y as u32, z as u32))
                                && !sc.seen[j as usize]
                            {
                                sc.seen[j as usize] = true;
                                sc.queue.push(j);
                            }
                        }
                    }
                }
            }
            sc.pieces.clear();
            let whole = sc.patch.len();
            if (whole as f64) < 2.0 * target {
                sc.pieces.push((0, whole));
            } else {
                cut(&sc.faces, &mut sc.patch, 0, 0, bits, target, &mut sc.pieces);
            }
            for &(lo, hi) in &sc.pieces {
                let piece = &sc.patch[lo..hi];
                let name = piece.iter().map(|&i| sc.faces[i as usize].1).min().expect("a piece holds a face");
                for &i in piece {
                    self.names[sc.faces[i as usize].0 as usize] = name;
                }
            }
        }
        self.scratch = sc;
    }
}

/// `x·|ln(x/T)|`: how far `x` faces in one bloom are from the target, face by face.
fn miss(x: usize, target: f64) -> f64 {
    let x = x as f64;
    x * (x / target).ln().abs()
}

/// Cut `idx` (indices into `faces`, the faces of one patch in one box at `depth`) into
/// pieces, appended to `out` as ranges of `idx` offset by `base` (the module doc's rule).
fn cut(faces: &[(u32, Face)], idx: &mut [u32], base: usize, depth: u32, bits: u32, target: f64, out: &mut Vec<(usize, usize)>) {
    let c = idx.len();
    if depth >= 3 * bits || c <= 1 {
        out.push((base, base + c));
        return;
    }
    // At `depth` the box halves across `x`, `y`, `z` in turn; the half is the bit below the
    // halvings already made on that axis.
    let shift = bits - (depth / 3 + 1);
    let high = |i: u32| {
        let f = faces[i as usize].1;
        let q = match depth % 3 {
            0 => f.x,
            1 => f.y,
            _ => f.z,
        };
        (q >> shift) & 1 == 1
    };
    let mut a = 0;
    for k in 0..c {
        if !high(idx[k]) {
            idx.swap(a, k);
            a += 1;
        }
    }
    let b = c - a;
    if a == 0 || b == 0 {
        return cut(faces, idx, base, depth + 1, bits, target, out);
    }
    if (c as f64) < 2.0 * target && miss(a, target) + miss(b, target) >= miss(c, target) {
        out.push((base, base + c));
        return;
    }
    let (lo, hi) = idx.split_at_mut(a);
    cut(faces, lo, base, depth + 1, bits, target, out);
    cut(faces, hi, base + a, depth + 1, bits, target, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **Kept face by face, the blooms are what a fresh cut gives.** Covering and clearing
    /// faces one at a time (a fixed pseudo-random walk over a few walls and directions, slots
    /// swapped as the cover swaps them) leaves every slot named as a rebuild from the same faces
    /// names it, after every step; and the root cubes' members are the faces in them.
    #[test]
    fn kept_face_by_face_the_blooms_match_a_fresh_cut() {
        let shape = BloomShape { target: 6.0, root: 8 };
        let mut tree = BloomTree::new(shape);
        let mut faces: Vec<Face> = Vec::new();
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let dirs = [FaceDir::PosX, FaceDir::NegZ, FaceDir::Down];
        for step in 0..1500 {
            let r = next();
            if faces.len() > 20 && r % 3 == 0 {
                let slot = (next() % faces.len() as u64) as u32;
                let f = faces[slot as usize];
                let snapshot = faces.clone();
                tree.swap_remove(slot, f, |s| snapshot[s as usize]);
                faces.swap_remove(slot as usize);
            } else {
                let f = Face::new((r >> 8) as u32 % 20, (r >> 16) as u32 % 12, (r >> 24) as u32 % 20, dirs[(r >> 32) as usize % 3]);
                if faces.contains(&f) {
                    continue;
                }
                faces.push(f);
                let snapshot = faces.clone();
                tree.push(f, |s| snapshot[s as usize]);
            }
            let mut fresh = BloomTree::default();
            fresh.rebuild(shape, &faces);
            for s in 0..faces.len() {
                assert_eq!(tree.name(s), fresh.name(s), "step {step}: slot {s} ({:?})", faces[s]);
            }
            assert_eq!(tree.names.len(), faces.len());
            for (s, &f) in faces.iter().enumerate() {
                assert!(tree.root_members(f).contains(&(s as u32)), "step {step}: slot {s} among its root cube's members");
            }
            let members: usize = tree.members.values().map(Vec::len).sum();
            assert_eq!(members, faces.len(), "step {step}: each face a member once");
        }
    }
}
