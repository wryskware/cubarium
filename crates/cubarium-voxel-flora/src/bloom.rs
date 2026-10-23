//! **Latticevine blooms** (POLLINATION-2, Wrysk 2026-10-22: "one bloom spans about 30 faces
//! and one sip pollinates the cluster"): which covered faces flower together as one bloom.
//!
//! A bloom is the covered faces of one direction in one box of a binary space partition,
//! split until a box holds about [`crate::cover::VineConfig::faces_per_bloom`] faces however
//! thickly the vines cover the rock:
//!
//! - The world is laid out in cubes `root` voxels a side from the origin (the largest power
//!   of two within [`crate::cover::VineConfig::bloom_span_m`]): no bloom is wider.
//! - A box splits in two across `x`, then `y`, then `z`, round and round, down to single
//!   voxels. It splits when its two halves' mean count is nearer the target than its own
//!   count, on a log scale: with `c` faces, `k` halves holding any, and target `T`, when
//!   `c² > T² · k`. A box holding about `T` stays whole, a box holding a few times more splits;
//!   a box holding fewer never splits (its halves would only be smaller).
//! - The bloom of a face is the box where its splitting stops; its name is the face of the
//!   same direction at that box's low corner (boxes are disjoint, so names are distinct).
//!
//! The partition is a function of the cover alone (counts of covered faces per box), so it is
//! never saved and needs no draw. It is kept up to date face by face: covering or clearing a
//! face changes the counts of its own boxes only, so only blooms in its root cube can change,
//! and only when the face's own box changes (its depth or its corner; then the root cube's faces
//! are re-read).
//! Blooms stay put as a vine grows except where a box crosses its split line.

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

/// A box of the partition: direction, depth below the root, and its index on each axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Node {
    dir: u8,
    depth: u8,
    ix: u32,
    iy: u32,
    iz: u32,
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

/// Halvings of each axis at `depth`: `x` splits first, then `y`, then `z`.
fn halvings(depth: u32) -> (u32, u32, u32) {
    ((depth + 2) / 3, (depth + 1) / 3, depth / 3)
}

/// The partition's counts, the root cubes' members and each slot's bloom, kept in step with
/// the cover's face records (slot for slot).
#[derive(Clone, Debug)]
pub(crate) struct BloomTree {
    shape: BloomShape,
    /// Covered faces per box, every depth (absent: none).
    counts: FxHashMap<Node, u32>,
    /// Storage slots of the covered faces in each root cube (depth 0 boxes).
    members: FxHashMap<Node, Vec<u32>>,
    /// The bloom of the face in each slot.
    names: Vec<Face>,
}

impl Default for BloomTree {
    fn default() -> BloomTree {
        BloomTree::new(BloomShape::OFF)
    }
}

impl BloomTree {
    fn new(shape: BloomShape) -> BloomTree {
        BloomTree { shape, counts: FxHashMap::default(), members: FxHashMap::default(), names: Vec::new() }
    }

    pub(crate) fn shape(&self) -> BloomShape {
        self.shape
    }

    /// The bloom of the face in `slot`.
    pub(crate) fn name(&self, slot: usize) -> Option<Face> {
        self.names.get(slot).copied()
    }

    fn max_depth(&self) -> u32 {
        3 * self.shape.bits()
    }

    fn node(&self, f: Face, depth: u32) -> Node {
        let b = self.shape.bits();
        let (hx, hy, hz) = halvings(depth);
        Node { dir: dir_byte(f.dir), depth: depth as u8, ix: f.x >> (b - hx), iy: f.y >> (b - hy), iz: f.z >> (b - hz) }
    }

    fn count(&self, n: &Node) -> u32 {
        self.counts.get(n).copied().unwrap_or(0)
    }

    /// **The bloom `f` falls in** under the current counts: the low-corner face of the box
    /// where splitting stops on `f`'s path; `f` itself when off.
    pub(crate) fn resolve(&self, f: Face) -> Face {
        self.leaf(f).1
    }

    /// The depth of the box where `f`'s splitting stops, and its name. A box and its low
    /// half share a name, so a change of bloom is told by the depth as well.
    fn leaf(&self, f: Face) -> (u32, Face) {
        if !self.shape.on() {
            return (0, f);
        }
        let t2 = self.shape.target * self.shape.target;
        let max = self.max_depth();
        let mut depth = 0;
        while depth < max {
            let c = f64::from(self.count(&self.node(f, depth)));
            let child = self.node(f, depth + 1);
            let mut sibling = child;
            match depth % 3 {
                0 => sibling.ix ^= 1,
                1 => sibling.iy ^= 1,
                _ => sibling.iz ^= 1,
            }
            let k = u32::from(self.count(&child) > 0) + u32::from(self.count(&sibling) > 0);
            if c * c > t2 * f64::from(k) {
                depth += 1;
            } else {
                break;
            }
        }
        let b = self.shape.bits();
        let (hx, hy, hz) = halvings(depth);
        let corner = |q: u32, h: u32| (q >> (b - h)) << (b - h);
        (depth, Face { x: corner(f.x, hx), y: corner(f.y, hy), z: corner(f.z, hz), dir: f.dir })
    }

    fn bump(&mut self, f: Face, add: bool) {
        for depth in 0..=self.max_depth() {
            let n = self.node(f, depth);
            if add {
                *self.counts.entry(n).or_insert(0) += 1;
            } else if let Some(c) = self.counts.get_mut(&n) {
                *c -= 1;
                if *c == 0 {
                    self.counts.remove(&n);
                }
            }
        }
    }

    /// The slots of the covered faces in `f`'s root cube (empty when off).
    pub(crate) fn root_members(&self, f: Face) -> &[u32] {
        if !self.shape.on() {
            return &[];
        }
        self.members.get(&self.node(f, 0)).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Rebuilt from every covered face, in slot order.
    pub(crate) fn rebuild(&mut self, shape: BloomShape, faces: &[Face]) {
        *self = BloomTree::new(shape);
        if !shape.on() {
            self.names = faces.to_vec();
            return;
        }
        for (s, &f) in faces.iter().enumerate() {
            self.bump(f, true);
            self.members.entry(self.node(f, 0)).or_default().push(s as u32);
        }
        self.names = faces.iter().map(|&f| self.resolve(f)).collect();
    }

    /// Count `f`, newly covered in the next slot (`face_of(slot)`: the face in a slot, the new
    /// one included).
    pub(crate) fn push(&mut self, f: Face, face_of: impl Fn(u32) -> Face) {
        let slot = self.names.len() as u32;
        if !self.shape.on() {
            self.names.push(f);
            return;
        }
        let before = self.leaf(f);
        self.bump(f, true);
        self.members.entry(self.node(f, 0)).or_default().push(slot);
        let after = self.leaf(f);
        self.names.push(after.1);
        if before != after {
            self.reread_root(f, face_of);
        }
    }

    /// Uncount `f` in `slot`, as the cover swaps its last record into `slot` (`face_of`
    /// reads the slots before the swap).
    pub(crate) fn swap_remove(&mut self, slot: u32, f: Face, face_of: impl Fn(u32) -> Face) {
        let last = self.names.len() as u32 - 1;
        if self.shape.on() {
            let before = self.leaf(f);
            self.bump(f, false);
            let root = self.node(f, 0);
            if let Some(m) = self.members.get_mut(&root) {
                if let Some(i) = m.iter().position(|&s| s == slot) {
                    m.swap_remove(i);
                }
                if m.is_empty() {
                    self.members.remove(&root);
                }
            }
            if self.leaf(f) != before {
                self.reread_root(f, &face_of);
            }
            if slot != last {
                let moved = face_of(last);
                if let Some(m) = self.members.get_mut(&self.node(moved, 0))
                    && let Some(s) = m.iter_mut().find(|s| **s == last)
                {
                    *s = slot;
                }
            }
        }
        self.names.swap_remove(slot as usize);
    }

    fn reread_root(&mut self, f: Face, face_of: impl Fn(u32) -> Face) {
        let root = self.node(f, 0);
        let Some(m) = self.members.get(&root) else { return };
        let named: Vec<(u32, Face)> = m.iter().map(|&s| (s, self.resolve(face_of(s)))).collect();
        for (s, b) in named {
            self.names[s as usize] = b;
        }
    }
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
