//! **The beacons' spatial index on a spread plant step** (PLANT-SPREAD E).
//!
//! A spread plant step ([`cubarium_voxel_flora::FloraConfig::plant_slices`]) changes one
//! slice's beacons every tick. The median-split tree ([`super::light`]'s `BeaconNode`) has
//! no patch: rebuilt every tick it cost a whole-world build per slice. This index has a
//! fixed shape instead: square cells of [`CELL`] columns, each holding its beacons' indices
//! ascending, under a quadtree of the cells whose nodes carry the same bounds the tree's do
//! (the box of their beacons, the largest and the summed flower share). Its shape depends
//! only on where the beacons are, so a slice's change patches the cells it touched and the
//! nodes over them, and the patched index is the one a build from the same beacons makes,
//! node for node ([`BeaconGrid::same_as`]).
//!
//! The queries are the tree's: every bound is the same kind of upper bound, so the nearby
//! sets and the strongest sources (ties by index) are exactly the tree's; only the order a
//! floor test sums its sources in differs, as it would between two trees.
//!
//! Measurement of speed, not ecology: nothing an animal reads changes with the cell size.
use crate::light::{Beacon, BeaconKind, BeaconOrder};

/// Columns per cell side.
pub(crate) const CELL: u32 = 8;

/// One node's bounds: the box of its beacons (metres, at the flower's height), the largest
/// and the summed flower share, and how many beacons it holds (0: empty, skipped).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Agg {
    pub(crate) lo: [f64; 3],
    pub(crate) hi: [f64; 3],
    pub(crate) max_share: f64,
    pub(crate) sum_share: f64,
    pub(crate) count: u32,
}

const EMPTY: Agg = Agg {
    lo: [f64::INFINITY; 3],
    hi: [f64::NEG_INFINITY; 3],
    max_share: 0.0,
    sum_share: 0.0,
    count: 0,
};

impl Agg {
    /// The node's box's distance from `p`, on the ring as `BeaconNode::distance` reads it.
    pub(crate) fn distance(&self, p: (f64, f64, f64), ring: cubarium_voxel::WrapM) -> f64 {
        let gap = |v: f64, axis: usize| (self.lo[axis] - v).max(0.0).max(v - self.hi[axis]);
        let x = p.0.rem_euclid(ring.x_m);
        let dx = gap(x, 0).min(gap(x - ring.x_m, 0)).min(gap(x + ring.x_m, 0));
        let dy = gap(p.1, 1);
        let dz = if ring.z_m > 0.0 {
            let z = p.2.rem_euclid(ring.z_m);
            gap(z, 2).min(gap(z - ring.z_m, 2)).min(gap(z + ring.z_m, 2))
        } else {
            gap(p.2, 2)
        };
        (dx * dx + dy * dy + dz * dz).sqrt()
    }
}

/// The cells and the quadtree over them (module note).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct BeaconGrid {
    pub(crate) order: Vec<BeaconOrder>,
    cell_m: f64,
    /// Per level, its node grid's size; level 0 is the cells, the last a single root.
    dims: Vec<(usize, usize)>,
    levels: Vec<Vec<Agg>>,
    /// Per cell (`z * nx + x`), its beacons, ascending.
    cells: Vec<Vec<u32>>,
}

impl BeaconGrid {
    /// The index of `list` with each flower's share in `scent` (1 where it has none), on a
    /// world of `width × depth` columns of `voxel_m`.
    #[cfg(test)]
    pub(crate) fn build(list: &[Beacon], scent: &[f64], width: u32, depth: u32, voxel_m: f64) -> BeaconGrid {
        BeaconGrid::build_live(list, scent, None, width, depth, voxel_m)
    }

    /// [`BeaconGrid::build`] where `live[i] == u32::MAX` marks entry `i` out of the bounds
    /// (BEACON-PATCH: a beacon dropped out since the list was built is filed in its cell but
    /// bounds nothing, so the nodes are the ones a build from the live entries alone makes).
    pub(crate) fn build_live(list: &[Beacon], scent: &[f64], live: Option<&[u32]>, width: u32, depth: u32, voxel_m: f64) -> BeaconGrid {
        let cell_m = f64::from(CELL) * voxel_m;
        let nx = (width.div_ceil(CELL) as usize).max(1);
        let nz = (depth.div_ceil(CELL) as usize).max(1);
        let mut dims = vec![(nx, nz)];
        while dims.last().is_some_and(|&(x, z)| x > 1 || z > 1) {
            let (x, z) = *dims.last().expect("a level");
            dims.push((x.div_ceil(2), z.div_ceil(2)));
        }
        let mut g = BeaconGrid {
            order: Vec::new(),
            cell_m,
            levels: dims.iter().map(|&(x, z)| vec![EMPTY; x * z]).collect(),
            dims,
            cells: vec![Vec::new(); nx * nz],
        };
        for (i, b) in list.iter().enumerate() {
            let c = g.cell_of(b);
            g.cells[c].push(i as u32);
        }
        let all: Vec<usize> = (0..g.cells.len()).collect();
        g.refresh(list, scent, live, all);
        g
    }

    fn cell_of(&self, b: &Beacon) -> usize {
        let (nx, nz) = self.dims[0];
        let at = |v: f64, n: usize| ((v / self.cell_m).floor().max(0.0) as usize).min(n - 1);
        at(b.z, nz) * nx + at(b.x, nx)
    }

    /// The cells `dirty` (any order, repeats harmless) and every node over them, read
    /// again from their beacons.
    fn refresh(&mut self, list: &[Beacon], scent: &[f64], live: Option<&[u32]>, mut dirty: Vec<usize>) {
        dirty.sort_unstable();
        dirty.dedup();
        for &c in &dirty {
            let mut a = EMPTY;
            for &i in &self.cells[c] {
                let i = i as usize;
                if live.is_some_and(|l| l[i] == u32::MAX) {
                    continue;
                }
                let b = &list[i];
                let p = [b.x, b.y_m, b.z];
                for axis in 0..3 {
                    a.lo[axis] = a.lo[axis].min(p[axis]);
                    a.hi[axis] = a.hi[axis].max(p[axis]);
                }
                if b.kind == BeaconKind::Flower {
                    let share = scent.get(i).copied().unwrap_or(1.0).max(0.0);
                    a.max_share = a.max_share.max(share);
                    a.sum_share += share;
                }
                a.count += 1;
            }
            self.levels[0][c] = a;
        }
        for l in 1..self.levels.len() {
            let (cx, _) = self.dims[l - 1];
            let (px, _) = self.dims[l];
            let mut up: Vec<usize> = dirty.iter().map(|&c| (c / cx / 2) * px + (c % cx) / 2).collect();
            up.dedup();
            up.sort_unstable();
            up.dedup();
            for &n in &up {
                let a = self.children(l, n).fold(EMPTY, |mut a, k| {
                    let c = self.levels[l - 1][k];
                    if c.count > 0 {
                        for axis in 0..3 {
                            a.lo[axis] = a.lo[axis].min(c.lo[axis]);
                            a.hi[axis] = a.hi[axis].max(c.hi[axis]);
                        }
                        a.max_share = a.max_share.max(c.max_share);
                        a.sum_share += c.sum_share;
                        a.count += c.count;
                    }
                    a
                });
                self.levels[l][n] = a;
            }
            dirty = up;
        }
    }

    /// Node `n` of level `l`'s children in level `l - 1`, in a fixed order.
    fn children(&self, l: usize, n: usize) -> impl Iterator<Item = usize> + '_ {
        let (cx, cz) = self.dims[l - 1];
        let (px, _) = self.dims[l];
        let (x, z) = (n % px, n / px);
        [(0, 0), (1, 0), (0, 1), (1, 1)]
            .into_iter()
            .map(move |(dx, dz)| (2 * x + dx, 2 * z + dz))
            .filter(move |&(x, z)| x < cx && z < cz)
            .map(move |(x, z)| z * cx + x)
    }

    /// After an edit of the list: every kept beacon renumbered by `remap` (old index → new,
    /// `u32::MAX` gone, ascending where kept), the beacons `added` (new indices) filed, and
    /// the shares of `rescored` (new indices) read again; `list` and `scent` are the list now.
    #[cfg(test)]
    pub(crate) fn patch(&mut self, list: &[Beacon], scent: &[f64], remap: Option<&[u32]>, added: &[u32], rescored: &[u32]) {
        self.patch_live(list, scent, None, remap, added, rescored);
    }

    /// [`BeaconGrid::patch`] with the entries out of the bounds marked ([`BeaconGrid::build_live`]);
    /// an entry dropping out or coming back is `rescored`.
    pub(crate) fn patch_live(&mut self, list: &[Beacon], scent: &[f64], live: Option<&[u32]>, remap: Option<&[u32]>, added: &[u32], rescored: &[u32]) {
        let mut dirty: Vec<usize> = Vec::new();
        if let Some(remap) = remap {
            for (c, cell) in self.cells.iter_mut().enumerate() {
                let before = cell.len();
                cell.retain_mut(|i| {
                    *i = remap[*i as usize];
                    *i != u32::MAX
                });
                if cell.len() != before {
                    dirty.push(c);
                }
            }
        }
        for &i in added {
            let c = self.cell_of(&list[i as usize]);
            let cell = &mut self.cells[c];
            let at = cell.partition_point(|&j| j < i);
            cell.insert(at, i);
            dirty.push(c);
        }
        dirty.extend(rescored.iter().map(|&i| self.cell_of(&list[i as usize])));
        self.refresh(list, scent, live, dirty);
    }

    pub(crate) fn unfile(&mut self, b: &Beacon, slot: u32, dirty: &mut Vec<usize>) {
        let col = self.cell_of(b);
        let cell = &mut self.cells[col];
        let at = cell.iter().position(|&i| i == slot).expect("beacon filed in its cell");
        cell.swap_remove(at);
        dirty.push(col);
    }

    pub(crate) fn file(&mut self, b: &Beacon, slot: u32, dirty: &mut Vec<usize>) {
        let col = self.cell_of(b);
        self.cells[col].push(slot);
        dirty.push(col);
    }

    pub(crate) fn mark(&self, b: &Beacon, dirty: &mut Vec<usize>) {
        dirty.push(self.cell_of(b));
    }

    pub(crate) fn refresh_ordered(&mut self, list: &[Beacon], scent: &[f64], live: &[u32], mut dirty: Vec<usize>) -> usize {
        dirty.sort_unstable();
        dirty.dedup();
        let count = dirty.len();
        for &c in &dirty {
            self.cells[c].sort_unstable_by_key(|&i| self.order[i as usize]);
        }
        self.refresh(list, scent, Some(live), dirty);
        count
    }

    /// Whether this is, node for node, the index a build from `list` and `scent` makes.
    #[cfg(test)]
    pub(crate) fn same_as(&self, list: &[Beacon], scent: &[f64], width: u32, depth: u32, voxel_m: f64) -> bool {
        self.same_as_live(list, scent, None, width, depth, voxel_m)
    }

    /// [`BeaconGrid::same_as`] with the entries out of the bounds marked ([`BeaconGrid::build_live`]).
    pub(crate) fn same_as_live(&self, list: &[Beacon], scent: &[f64], live: Option<&[u32]>, width: u32, depth: u32, voxel_m: f64) -> bool {
        let fresh = if self.order.is_empty() {
            BeaconGrid::build_live(list, scent, live, width, depth, voxel_m)
        } else {
            // Build independently in source order, then express its cell indices in the
            // storage slots used by the cache being checked.
            let mut slots: Vec<_> = (0..list.len()).collect();
            slots.sort_unstable_by_key(|&i| self.order[i]);
            let ordered: Vec<_> = slots.iter().map(|&i| list[i]).collect();
            let shares: Vec<_> = slots.iter().map(|&i| scent[i]).collect();
            let live: Vec<_> = slots.iter().map(|&i| live.unwrap()[i]).collect();
            let mut fresh = BeaconGrid::build_live(&ordered, &shares, Some(&live), width, depth, voxel_m);
            for i in fresh.cells.iter_mut().flatten() {
                *i = slots[*i as usize] as u32;
            }
            fresh
        };
        let bits = |a: &Agg| (a.lo.map(f64::to_bits), a.hi.map(f64::to_bits), a.max_share.to_bits(), a.sum_share.to_bits(), a.count);
        fresh.cells == self.cells
            && fresh.dims == self.dims
            && fresh.levels.iter().zip(&self.levels).all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(|(x, y)| bits(x) == bits(y)))
    }

    /// Test plumbing (BEACON-PATCH independent tests): each level's node grid size, the nodes,
    /// and each cell's entries, as they stand.
    #[cfg(test)]
    pub(crate) fn parts(&self) -> (&[(usize, usize)], &[Vec<Agg>], &[Vec<u32>]) {
        (&self.dims, &self.levels, &self.cells)
    }

    fn root(&self) -> Option<(usize, usize)> {
        let l = self.levels.len() - 1;
        (self.levels[l][0].count > 0).then_some((l, 0))
    }

    /// Every beacon whose node box lies within `radius` of `p` (a superset of those within
    /// it), as `BeaconNode::within` gives them: any order.
    pub(crate) fn within(&self, p: (f64, f64, f64), ring: cubarium_voxel::WrapM, radius: f64, out: &mut Vec<usize>) {
        self.within_height(p, ring, |_| radius, out);
    }

    /// A radius measured from the lowest emitter in each node (terrain sky fans).
    pub(crate) fn within_height(&self, p: (f64, f64, f64), ring: cubarium_voxel::WrapM, radius: impl Fn(f64) -> f64, out: &mut Vec<usize>) {
        let Some(root) = self.root() else { return };
        let mut stack = vec![root];
        while let Some((l, n)) = stack.pop() {
            let a = &self.levels[l][n];
            if a.count == 0 || a.distance(p, ring) > radius(a.lo[1]) {
                continue;
            }
            if l == 0 {
                out.extend(self.cells[n].iter().map(|&i| i as usize));
            } else {
                stack.extend(self.children(l, n).map(|k| (l - 1, k)));
            }
        }
    }

    /// The `limit` strongest sources over `threshold` by `score`, ties by index, pruned by
    /// `upper` (an upper bound of every score under a node), as `BeaconNode::strongest`.
    pub(crate) fn strongest(&self, upper: &impl Fn(&Agg) -> f64, score: &impl Fn(usize) -> f64, threshold: f64, limit: usize, out: &mut Vec<(f64, usize)>) {
        if let Some(root) = self.root() {
            self.strongest_in(root, upper, score, threshold, limit, out);
        }
    }

    fn strongest_in(&self, (l, n): (usize, usize), upper: &impl Fn(&Agg) -> f64, score: &impl Fn(usize) -> f64, threshold: f64, limit: usize, out: &mut Vec<(f64, usize)>) {
        let a = &self.levels[l][n];
        if a.count == 0 {
            return;
        }
        let bound = upper(a);
        if !(bound > threshold) || (out.len() == limit && bound < out.last().map_or(f64::NEG_INFINITY, |o| o.0)) {
            return;
        }
        if l == 0 {
            for &i in &self.cells[n] {
                let i = i as usize;
                let level = score(i);
                if !(level > threshold) {
                    continue;
                }
                out.push((level, i));
                out.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| if self.order.is_empty() { a.1.cmp(&b.1) } else { self.order[a.1].cmp(&self.order[b.1]) }));
                out.truncate(limit);
            }
            return;
        }
        let mut kids: Vec<(f64, usize)> = self
            .children(l, n)
            .filter(|&k| self.levels[l - 1][k].count > 0)
            .map(|k| (upper(&self.levels[l - 1][k]), k))
            .collect();
        // The strongest bound first (ties in the fixed order).
        kids.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, k) in kids {
            self.strongest_in((l - 1, k), upper, score, threshold, limit, out);
        }
    }

    /// Whether the sources over `threshold` sum to `floor`, refining the largest bound
    /// first, as `BeaconNode::reaches`.
    pub(crate) fn reaches(&self, upper: &impl Fn(&Agg) -> f64, score: &impl Fn(usize) -> f64, threshold: f64, floor: f64) -> bool {
        let Some(root) = self.root() else { return false };
        let root_bound = upper(&self.levels[root.0][root.1]);
        let mut pending = vec![(root, root_bound)];
        let mut remaining = root_bound;
        let mut total = 0.0;
        // Numerical slack, as the tree's.
        let slack = 1e-12 * root_bound.abs().max(1.0);
        while total < floor {
            if total + remaining + slack < floor {
                return false;
            }
            let Some(((l, n), bound)) = pending.pop() else { return false };
            remaining -= bound;
            if l == 0 {
                for &i in &self.cells[n] {
                    let level = score(i as usize);
                    if level > threshold {
                        total += level;
                    }
                }
            } else {
                let mut kids: Vec<(f64, usize)> = self
                    .children(l, n)
                    .filter(|&k| self.levels[l - 1][k].count > 0)
                    .map(|k| (upper(&self.levels[l - 1][k]), k))
                    .filter(|k| k.0 > 0.0)
                    .collect();
                // The largest bound pushed last, refined first.
                kids.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (b, k) in kids {
                    remaining += b;
                    pending.push(((l - 1, k), b));
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small deterministic stream (splitmix64): test inputs, not ecology.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
    }

    const W: u32 = 60;
    const D: u32 = 44;
    const V: f64 = 0.5;

    fn beacon(rng: &mut Rng) -> (Beacon, f64) {
        let kind = if rng.below(4) == 0 { BeaconKind::Glowcap } else { BeaconKind::Flower };
        let b = Beacon {
            kind,
            x: rng.unit() * f64::from(W) * V,
            z: rng.unit() * f64::from(D) * V,
            y_m: rng.unit() * 6.0,
            sky: 1.0,
            power: 1.0,
            moving: false,
            body: 0,
        };
        (b, if kind == BeaconKind::Flower { rng.unit() } else { 0.0 })
    }

    /// An edit of the list as a spread step makes one: entries dropped, others inserted
    /// among the kept (ascending), some shares changed.
    fn edit(rng: &mut Rng, list: &mut Vec<Beacon>, scent: &mut Vec<f64>) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
        let n = list.len();
        let mut remap = vec![u32::MAX; n];
        let (mut nl, mut ns, mut added) = (Vec::new(), Vec::new(), Vec::new());
        for i in 0..=n {
            if rng.below(12) == 0 {
                for _ in 0..1 + rng.below(3) {
                    let (b, q) = beacon(rng);
                    added.push(nl.len() as u32);
                    nl.push(b);
                    ns.push(q);
                }
            }
            if i < n && rng.below(10) != 0 {
                remap[i] = nl.len() as u32;
                nl.push(list[i]);
                ns.push(scent[i]);
            }
        }
        let mut rescored = Vec::new();
        for i in 0..nl.len() {
            if rng.below(15) == 0 && nl[i].kind == BeaconKind::Flower {
                ns[i] = rng.unit();
                rescored.push(i as u32);
            }
        }
        *list = nl;
        *scent = ns;
        (remap, added, rescored)
    }

    #[test]
    fn a_patched_index_is_the_one_a_build_makes() {
        for seed in 0..6 {
            let mut rng = Rng(seed);
            let (mut list, mut scent): (Vec<Beacon>, Vec<f64>) = (0..300).map(|_| beacon(&mut rng)).unzip();
            let mut g = BeaconGrid::build(&list, &scent, W, D, V);
            for step in 0..25 {
                let (remap, added, rescored) = edit(&mut rng, &mut list, &mut scent);
                g.patch(&list, &scent, Some(&remap), &added, &rescored);
                assert!(g.same_as(&list, &scent, W, D, V), "seed {seed} step {step}");
            }
            // Shares alone.
            let picked: Vec<u32> = (0..list.len() as u32).filter(|i| i % 7 == 0).collect();
            for &i in &picked {
                scent[i as usize] *= 0.5;
            }
            g.patch(&list, &scent, None, &[], &picked);
            assert!(g.same_as(&list, &scent, W, D, V), "seed {seed} shares");
        }
    }

    #[test]
    fn the_queries_answer_as_a_full_search_does() {
        let ring = cubarium_voxel::WrapM { x_m: f64::from(W) * V, z_m: f64::from(D) * V, depth_m: f64::from(D) * V };
        let mut rng = Rng(42);
        let (list, scent): (Vec<Beacon>, Vec<f64>) = (0..500).map(|_| beacon(&mut rng)).unzip();
        let g = BeaconGrid::build(&list, &scent, W, D, V);
        let dist = |p: (f64, f64, f64), b: &Beacon| {
            let (dx, dz) = ring.delta((p.0, p.2), (b.x, b.z));
            let dy = b.y_m - p.1;
            (dx * dx + dy * dy + dz * dz).sqrt()
        };
        // A decreasing kernel of distance, as the plume's.
        let level = |share: f64, r: f64| share / (1.0 + r * r);
        for _ in 0..200 {
            let p = (rng.unit() * f64::from(W) * V, rng.unit() * 6.0, rng.unit() * f64::from(D) * V);
            // Within: every beacon within the radius is among those given.
            let radius = rng.unit() * 6.0;
            let mut got = Vec::new();
            g.within(p, ring, radius, &mut got);
            for (i, b) in list.iter().enumerate() {
                if dist(p, b) <= radius {
                    assert!(got.contains(&i), "within misses {i}");
                }
            }
            // Strongest: the exact top by level, ties by index.
            let score = |i: usize| if list[i].kind == BeaconKind::Flower { level(scent[i], dist(p, &list[i])) } else { 0.0 };
            let threshold = 0.01;
            let limit = 1 + rng.below(6);
            let mut out = Vec::new();
            g.strongest(&|a: &Agg| level(a.max_share, a.distance(p, ring)), &score, threshold, limit, &mut out);
            let mut all: Vec<(f64, usize)> = (0..list.len()).map(|i| (score(i), i)).filter(|s| s.0 > threshold).collect();
            all.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            all.truncate(limit);
            assert_eq!(out, all);
            // Reaches: against the full sum, away from the floor's edge.
            let total: f64 = (0..list.len()).map(score).filter(|&l| l > threshold).sum();
            let floor = total * if rng.below(2) == 0 { 0.9 } else { 1.1 };
            let upper = |a: &Agg| {
                let r = a.distance(p, ring);
                if level(a.max_share, r) <= threshold { 0.0 } else { level(a.sum_share, r) }
            };
            assert_eq!(g.reaches(&upper, &score, threshold, floor), total >= floor, "reaches {total} {floor}");
        }
    }
}
