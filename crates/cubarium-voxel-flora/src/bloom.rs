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
//!   one half empty passes to the next axis. Split each box's share into connected parts,
//!   then repeatedly merge the undersized part with the least face into a touching part.
//!   Prefer a combined size below `2T`, then the most adjacency edges, then the least face.
//!   Every result is connected and holds at least `ceil(T/2)` faces. The upper bound is the
//!   patch size: merging can exceed `2T` when no touching recipient fits below it. This is
//!   a local preference, not a search for a globally optimal connected partition.
//! - A bloom is named by its least face (`Face`'s order): a covered face, so names are
//!   distinct, and an uncovered face, never a member, is a bloom of its own.
//!
//! **FRUIT-BUNCH** (Wrysk 2026-12-07: the vine's flowers and berries "just form like a grid";
//! "lets do 3", fewer and bigger, and "we can totally change the sim to match the new visual"):
//! a bloom flowers and fruits as a few big **bunches**, not on every face. Its bunches hang on
//! its **bunch spots** ([`bunch_spot`]: the wall's plane cut into squares of
//! [`BloomShape::bunch`] faces a side, one face of each picked by a hash of the square), and on
//! its name face when none of its faces is a spot, so every bloom has at least one. Each bunch
//! carries an equal share of the bloom's faces ([`BloomTree::carry`]: the bloom's faces over
//! its bunches), so the bloom's nectar and fruit are what its faces would have made one by one.
//! With blooms off every face is a bloom and a bunch of its own.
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
    /// FRUIT-BUNCH: the side, in faces, of the squares of a wall that hold one bunch spot each
    /// ([`bunch_spot`]); 0: no spots, one bunch a bloom (on its name face).
    pub bunch: u32,
}

impl BloomShape {
    /// Every face its own bloom.
    pub const OFF: BloomShape = BloomShape { target: 0.0, root: 1, bunch: 0 };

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

/// **FRUIT-BUNCH: whether `f` is a bunch spot** for squares of `side` faces: the plane of its
/// wall (the two axes along the face: `z` and `y` for a face looking along `x`, `x` and `y` for
/// one looking along `z`, `x` and `z` for an underside) cut into squares of `side` from the
/// origin, and of each square the one face a hash of the square picks (its direction, the
/// plane's depth and the square's place): about one spot a square, scattered, never in rows.
/// Every face at a side of 1; none at 0. A function of the face alone, so it needs no state.
pub fn bunch_spot(f: Face, side: u32) -> bool {
    if side == 0 {
        return false;
    }
    let (u, v, depth) = match f.dir {
        FaceDir::PosX | FaceDir::NegX => (f.z, f.y, f.x),
        FaceDir::PosZ | FaceDir::NegZ => (f.x, f.y, f.z),
        FaceDir::Down => (f.x, f.z, f.y),
    };
    let key = (u64::from(dir_byte(f.dir)) << 56) ^ (u64::from(depth) << 40) ^ (u64::from(u / side) << 20) ^ u64::from(v / side);
    let h = splitmix(key ^ 0xB0_4C4E);
    u64::from(u % side) == (h & 0xFFFF_FFFF) % u64::from(side) && u64::from(v % side) == (h >> 32) % u64::from(side)
}

/// SplitMix64's finaliser: a well-mixed 64-bit hash of `x`.
fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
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
    /// Cell adjacency, recorded during patch discovery and reused by the repair.
    neighbors: Vec<[u32; 26]>,
    box_of: Vec<usize>,
    owner: Vec<usize>,
    parts: Vec<Vec<u32>>,
    part_names: Vec<Face>,
    votes: Vec<usize>,
    /// FRUIT-BUNCH: per bloom name, its faces and its bunch spots.
    blooms: FxHashMap<Face, (u32, u32)>,
}

impl Scratch {
    /// Repair the BSP's pieces without crossing a patch boundary. Component identifiers
    /// are scratch only: every choice uses size, adjacency counts and least faces.
    fn repair(&mut self, target: f64) {
        self.box_of.resize(self.faces.len(), usize::MAX);
        self.owner.clear();
        self.owner.resize(self.faces.len(), usize::MAX);
        self.part_names.clear();
        for (b, &(lo, hi)) in self.pieces.iter().enumerate() {
            for &i in &self.patch[lo..hi] {
                self.box_of[i as usize] = b;
            }
        }
        // A box can hold several disconnected parts of the same connected patch.
        for &start in &self.patch {
            if self.owner[start as usize] != usize::MAX {
                continue;
            }
            let p = self.part_names.len();
            self.part_names.push(self.faces[start as usize].1);
            if p == self.parts.len() {
                self.parts.push(Vec::new());
            }
            self.parts[p].clear();
            self.queue.clear();
            self.queue.push(start);
            self.owner[start as usize] = p;
            while let Some(i) = self.queue.pop() {
                self.parts[p].push(i);
                self.part_names[p] = self.part_names[p].min(self.faces[i as usize].1);
                for &j in self.neighbors[i as usize]
                    .iter()
                    .take_while(|&&j| j != u32::MAX)
                {
                    if self.box_of[j as usize] == self.box_of[start as usize]
                        && self.owner[j as usize] == usize::MAX
                    {
                        self.owner[j as usize] = p;
                        self.queue.push(j);
                    }
                }
            }
        }
        let count = self.part_names.len();
        self.votes.resize(count, 0);
        let minimum = (target / 2.0).ceil() as usize;
        loop {
            let Some(src) = (0..count)
                .filter(|&p| !self.parts[p].is_empty() && self.parts[p].len() < minimum)
                .min_by_key(|&p| self.part_names[p])
            else {
                break;
            };
            self.votes.fill(0);
            for &i in &self.parts[src] {
                for &j in self.neighbors[i as usize]
                    .iter()
                    .take_while(|&&j| j != u32::MAX)
                {
                    let dst = self.owner[j as usize];
                    if dst != src {
                        self.votes[dst] += 1;
                    }
                }
            }
            let dst = (0..count)
                .filter(|&p| self.votes[p] > 0)
                .min_by_key(|&p| {
                    (
                        (self.parts[src].len() + self.parts[p].len()) as f64 >= 2.0 * target,
                        std::cmp::Reverse(self.votes[p]),
                        self.part_names[p],
                    )
                })
                .expect("an undersized part of a cut connected patch has a neighbor");
            // Only touching connected parts merge. Each merge removes one part, so this
            // terminates; the whole patch is >= 2T and cannot itself be undersized.
            self.part_names[dst] = self.part_names[dst].min(self.part_names[src]);
            while let Some(i) = self.parts[src].pop() {
                self.owner[i as usize] = dst;
                self.parts[dst].push(i);
            }
        }
    }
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
    /// FRUIT-BUNCH: the faces whose share the bunch on each slot's face carries; 0 where
    /// no bunch hangs ([`BloomTree::carry`]).
    carry: Vec<f64>,
    changed_slots: Vec<u32>,
    scratch: Scratch,
}

impl Default for BloomTree {
    fn default() -> BloomTree {
        BloomTree::new(BloomShape::OFF)
    }
}

impl BloomTree {
    fn new(shape: BloomShape) -> BloomTree {
        BloomTree { shape, members: FxHashMap::default(), names: Vec::new(), carry: Vec::new(), changed_slots: Vec::new(), scratch: Scratch::default() }
    }

    pub(crate) fn shape(&self) -> BloomShape {
        self.shape
    }

    /// The bloom of the face in `slot`.
    pub(crate) fn name(&self, slot: usize) -> Option<Face> {
        self.names.get(slot).copied()
    }

    /// **FRUIT-BUNCH: the faces the bunch on `slot`'s face carries** (the module doc): its
    /// bloom's faces over the bloom's bunches when a bunch hangs there, so a bloom's bunches
    /// carry its faces between them; 0 on a face with none (or past the end). 1 for every face
    /// with blooms off.
    pub(crate) fn carry(&self, slot: usize) -> f64 {
        self.carry.get(slot).copied().unwrap_or(0.0)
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
        self.carry = vec![1.0; faces.len()];
        if !shape.on() {
            return;
        }
        for (s, &f) in faces.iter().enumerate() {
            let cell = self.cell(f);
            self.members.entry(cell).or_default().push(s as u32);
        }
        let cells: Vec<Cell> = self.members.keys().copied().collect();
        for cell in cells {
            self.regroup(cell, |s| faces[s as usize], false);
        }
    }

    /// Count `f`, newly covered in the next slot (`face_of(slot)`: the face in a slot, the new
    /// one included).
    pub(crate) fn push(&mut self, f: Face, face_of: impl Fn(u32) -> Face) {
        let slot = self.names.len() as u32;
        self.changed_slots.clear();
        self.changed_slots.push(slot);
        self.names.push(f);
        self.carry.push(1.0);
        if !self.shape.on() {
            return;
        }
        let cell = self.cell(f);
        self.members.entry(cell).or_default().push(slot);
        self.regroup(cell, face_of, true);
    }

    /// Uncount `f` in `slot`, as the cover swaps its last record into `slot` (`face_of`
    /// reads the slots before the swap).
    pub(crate) fn swap_remove(&mut self, slot: u32, f: Face, face_of: impl Fn(u32) -> Face) {
        let last = self.names.len() as u32 - 1;
        self.changed_slots.clear();
        self.changed_slots.push(slot);
        if last != slot { self.changed_slots.push(last); }
        self.names.swap_remove(slot as usize);
        self.carry.swap_remove(slot as usize);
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
        self.regroup(cell, |s| if s == slot && slot != last { face_of(last) } else { face_of(s) }, true);
    }

    /// Slots whose face or bloom name changed in the last insertion or removal.
    pub(crate) fn changed_slots(&self) -> &[u32] { &self.changed_slots }

    /// Name every face of `cell` afresh: its patches, each one bloom or cut by its own
    /// partition (the module doc).
    fn regroup(&mut self, cell: Cell, face_of: impl Fn(u32) -> Face, track: bool) {
        let Some(m) = self.members.get(&cell) else {
            return;
        };
        let target = self.shape.target;
        let bits = self.shape.bits();
        let mut set_name = |slot: u32, name: Face| {
            let was = &mut self.names[slot as usize];
            if track && *was != name { self.changed_slots.push(slot); }
            *was = name;
        };
        let mut sc = std::mem::take(&mut self.scratch);
        sc.faces.clear();
        sc.faces.extend(m.iter().map(|&s| (s, face_of(s))));
        sc.at.clear();
        for (i, &(_, f)) in sc.faces.iter().enumerate() {
            sc.at.insert((f.x, f.y, f.z), i as u32);
        }
        let n = sc.faces.len();
        sc.neighbors.clear();
        sc.neighbors.resize(n, [u32::MAX; 26]);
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
                let mut neighbor_count = 0;
                for dx in -1i64..=1 {
                    for dy in -1i64..=1 {
                        for dz in -1i64..=1 {
                            if dx == 0 && dy == 0 && dz == 0 {
                                continue;
                            }
                            let (x, y, z) = (
                                i64::from(f.x) + dx,
                                i64::from(f.y) + dy,
                                i64::from(f.z) + dz,
                            );
                            if x < 0 || y < 0 || z < 0 {
                                continue;
                            }
                            if let Some(&j) = sc.at.get(&(x as u32, y as u32, z as u32)) {
                                sc.neighbors[i as usize][neighbor_count] = j;
                                neighbor_count += 1;
                                if !sc.seen[j as usize] {
                                    sc.seen[j as usize] = true;
                                    sc.queue.push(j);
                                }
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
                sc.repair(target);
                for &i in &sc.patch {
                    set_name(sc.faces[i as usize].0, sc.part_names[sc.owner[i as usize]]);
                }
                continue;
            }
            for &(lo, hi) in &sc.pieces {
                let piece = &sc.patch[lo..hi];
                let name = piece.iter().map(|&i| sc.faces[i as usize].1).min().expect("a piece holds a face");
                for &i in piece {
                    set_name(sc.faces[i as usize].0, name);
                }
            }
        }
        // FRUIT-BUNCH: the cell's bunches afresh, bloom by bloom (every bloom lies in one cell).
        let side = self.shape.bunch;
        sc.blooms.clear();
        for &(s, f) in &sc.faces {
            let e = sc.blooms.entry(self.names[s as usize]).or_insert((0, 0));
            e.0 += 1;
            e.1 += u32::from(bunch_spot(f, side));
        }
        for &(s, f) in &sc.faces {
            let name = self.names[s as usize];
            let (n, spots) = sc.blooms[&name];
            self.carry[s as usize] = if spots > 0 {
                if bunch_spot(f, side) { f64::from(n) / f64::from(spots) } else { 0.0 }
            } else if f == name {
                f64::from(n)
            } else {
                0.0
            };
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

    #[test]
    fn a_disconnected_box_share_is_repaired_into_connected_blooms() {
        // The bottom half of this U contains two separate five-face arms. The BSP
        // keeps them together at T=10; they must become separate connected blooms.
        let mut faces: Vec<_> = (3..10)
            .flat_map(|y| [3, 11].map(move |z| Face::new(3, y, z, FaceDir::NegX)))
            .chain((3..=11).map(|z| Face::new(3, 10, z, FaceDir::NegX)))
            .collect();
        let connected = |part: &[Face]| {
            let mut reached = vec![part[0]];
            let mut k = 0;
            while k < reached.len() {
                let f = reached[k];
                for &g in part {
                    if f.x.abs_diff(g.x) <= 1
                        && f.y.abs_diff(g.y) <= 1
                        && f.z.abs_diff(g.z) <= 1
                        && !reached.contains(&g)
                    {
                        reached.push(g);
                    }
                }
                k += 1;
            }
            reached.len() == part.len()
        };
        let indexed: Vec<_> = faces
            .iter()
            .enumerate()
            .map(|(i, &f)| (i as u32, f))
            .collect();
        let mut idx: Vec<_> = (0..faces.len() as u32).collect();
        let mut boxes = Vec::new();
        cut(&indexed, &mut idx, 0, 0, 4, 10.0, &mut boxes);
        assert!(boxes.iter().any(|&(lo, hi)| {
            !connected(
                &idx[lo..hi]
                    .iter()
                    .map(|&i| faces[i as usize])
                    .collect::<Vec<_>>(),
            )
        }));
        for target in [10.0, 10.5] {
            let shape = BloomShape { target, root: 16, bunch: 0 };
            let mut tree = BloomTree::default();
            tree.rebuild(shape, &faces);
            let mut groups: FxHashMap<Face, Vec<Face>> = FxHashMap::default();
            for (i, &f) in faces.iter().enumerate() {
                groups.entry(tree.name(i).unwrap()).or_default().push(f);
            }
            for (&name, part) in &groups {
                assert!(connected(part), "disconnected bloom: {part:?}");
                assert!(part.len() >= (target / 2.0).ceil() as usize);
                assert_eq!(name, *part.iter().min().unwrap());
                if target == 10.0 {
                    assert!((part.len() as f64) < 2.0 * target);
                }
            }
            faces.reverse();
            tree.rebuild(shape, &faces);
            for (i, &f) in faces.iter().enumerate() {
                let name = tree.name(i).unwrap();
                assert!(
                    groups[&name].contains(&f),
                    "reordering changed the partition"
                );
            }
        }
    }

    /// Time only regrouping after adding/removing one face in a 256-face cell.
    #[test]
    #[ignore = "micro-timing: run explicitly with --ignored --nocapture"]
    fn regroup_change_cost() {
        let shape = BloomShape {
            target: 10.0,
            root: 16,
            bunch: 0,
        };
        let mut faces: Vec<_> = (0..16)
            .flat_map(|y| (0..16).map(move |z| Face::new(3, y, z, FaceDir::NegX)))
            .collect();
        let removed = faces.pop().unwrap();
        let mut tree = BloomTree::default();
        tree.rebuild(shape, &faces);
        let changes = 20_000;
        let start = std::time::Instant::now();
        for _ in 0..changes / 2 {
            faces.push(removed);
            tree.push(removed, |s| faces[s as usize]);
            tree.swap_remove(255, removed, |s| faces[s as usize]);
            faces.pop();
            std::hint::black_box(&tree);
        }
        println!(
            "256-face cell, T=10: {:.3} us/change ({changes} changes)",
            start.elapsed().as_secs_f64() * 1e6 / f64::from(changes)
        );
    }

    /// **Kept face by face, the blooms are what a fresh cut gives.** Covering and clearing
    /// faces one at a time (a fixed pseudo-random walk over a few walls and directions, slots
    /// swapped as the cover swaps them) leaves every slot named as a rebuild from the same faces
    /// names it, after every step; and the root cubes' members are the faces in them.
    #[test]
    fn kept_face_by_face_the_blooms_match_a_fresh_cut() {
        let shape = BloomShape { target: 6.0, root: 8, bunch: 0 };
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
