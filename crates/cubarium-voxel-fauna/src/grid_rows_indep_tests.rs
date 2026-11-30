//! **PATCH-FOLLOW, the independent pass: the slabbed rows are one sorted list.**
//!
//! [`Rows`] holds a sorted list split into slabs by x, with a prefix-sum tree of the slabs'
//! sizes. Whatever is done to it (a splice at any dense rank, a local insert or overwrite, a
//! width grown), every read must be what the same edit gives on one flat sorted `Vec`: the
//! rows in order, each rank, each slab's base and rows, a key's rank, a range copied, and the
//! rows streamed from a rank with their offsets in their slab. The flat `Vec::splice` is the
//! reference; nothing here reads the tree. Explicit small inputs and a fixed generator.

use super::Rows;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// A row: `(x, id, payload)`, ordered by `(x, id)`; the payload is what an overwrite changes.
type Row = (u32, u32, u32);

fn key(r: &Row) -> (u32, u32) {
    (r.0, r.1)
}

/// The flat reference beside the rows under test, and the width the slabs are cut at.
struct Model {
    rows: Rows<Row>,
    flat: Vec<Row>,
    width: usize,
}

impl Model {
    fn new(width: usize) -> Self {
        Model { rows: Rows::new(width), flat: Vec::new(), width }
    }

    fn slab_of(&self, x: u32) -> usize {
        (x as usize).min(self.width - 1)
    }

    /// A key strictly between `lo` and `hi` (either open), or `None` after a few tries.
    fn key_between(&self, rng: &mut Rng, lo: Option<(u32, u32)>, hi: Option<(u32, u32)>, xmax: u32) -> Option<(u32, u32)> {
        let (xlo, xhi) = (lo.map_or(0, |k| k.0), hi.map_or(xmax, |k| k.0));
        for _ in 0..16 {
            let k = (xlo + rng.below(u64::from(xhi - xlo + 1)) as u32, rng.below(1000) as u32);
            if lo.is_none_or(|l| l < k) && hi.is_none_or(|h| k < h) {
                return Some(k);
            }
        }
        None
    }

    /// Replace `old` rows from `rank` with up to `want` new rows that sort there.
    fn replace(&mut self, rng: &mut Rng, rank: usize, old: usize, want: usize, xmax: u32) {
        let lo = rank.checked_sub(1).map(|i| key(&self.flat[i]));
        let hi = self.flat.get(rank + old).map(key);
        let mut new: Vec<Row> = Vec::new();
        for _ in 0..want {
            if let Some(k) = self.key_between(rng, lo, hi, xmax) {
                new.push((k.0, k.1, rng.below(1 << 20) as u32));
            }
        }
        new.sort_by_key(key);
        new.dedup_by_key(|r| key(r));
        let width = self.width;
        self.rows.replace(rank, old, &new, |r| (r.0 as usize).min(width - 1) as u32);
        self.flat.splice(rank..rank + old, new);
    }

    /// Insert one row through the slab-local insert, at its sorted place.
    fn insert_local(&mut self, rng: &mut Rng, xmax: u32) {
        let Some(k) = self.key_between(rng, None, None, xmax) else { return };
        if self.flat.iter().any(|r| key(r) == k) {
            return;
        }
        let slab = self.slab_of(k.0);
        let offset = self.flat.iter().filter(|r| self.slab_of(r.0) == slab && key(r) < k).count();
        let row = (k.0, k.1, 7);
        self.rows.set_local(k.0, offset, row, true);
        let at = self.flat.partition_point(|r| key(r) < k);
        self.flat.insert(at, row);
    }

    /// Overwrite one row's payload, through the slab-local write or through a rank.
    fn overwrite(&mut self, rng: &mut Rng) {
        if self.flat.is_empty() {
            return;
        }
        let at = rng.below(self.flat.len() as u64) as usize;
        let payload = rng.below(1 << 20) as u32;
        let r = self.flat[at];
        if rng.below(2) == 0 {
            let slab = self.slab_of(r.0);
            let offset = self.flat[..at].iter().filter(|q| self.slab_of(q.0) == slab).count();
            self.rows.set_local(r.0, offset, (r.0, r.1, payload), false);
        } else {
            self.rows[at].2 = payload;
        }
        self.flat[at].2 = payload;
    }

    /// Every read of the rows against the flat list.
    fn check(&self, rng: &mut Rng, what: &str) {
        let flat = &self.flat;
        assert_eq!(self.rows.len(), flat.len(), "{what}: the length");
        assert_eq!(self.rows.width(), self.width, "{what}: the width");
        assert!(self.rows.iter().eq(flat.iter()), "{what}: the rows in order\n{:?}\n{:?}", self.rows.iter().collect::<Vec<_>>(), flat);
        for (k, r) in flat.iter().enumerate() {
            assert_eq!(&self.rows[k], r, "{what}: the row at rank {k}");
        }
        for slab in 0..self.width {
            let base = flat.iter().filter(|r| self.slab_of(r.0) < slab).count();
            let rows: Vec<Row> = flat.iter().copied().filter(|r| self.slab_of(r.0) == slab).collect();
            let (b, got) = self.rows.slab_rows(slab);
            assert_eq!((b, got), (base, rows.as_slice()), "{what}: slab {slab}'s base and rows");
        }
        // A key's rank: present keys, and keys between them.
        for _ in 0..8 {
            let probe = match flat.get(rng.below(flat.len() as u64 + 1) as usize) {
                Some(r) if rng.below(2) == 0 => key(r),
                _ => (rng.below(self.width as u64 + 2) as u32, rng.below(1000) as u32),
            };
            let want = flat.partition_point(|r| key(r) < probe);
            assert_eq!(self.rows.rank(probe.0, |r| key(r) < probe), want, "{what}: the rank of {probe:?}");
        }
        if !flat.is_empty() {
            for _ in 0..4 {
                let a = rng.below(flat.len() as u64) as usize;
                let b = a + rng.below((flat.len() - a) as u64 + 1) as usize;
                assert_eq!(self.rows.copy_range(a..b), flat[a..b].to_vec(), "{what}: the copy of {a}..{b}");
                // Streamed from rank `a`: the rows from there, each with its offset in its slab.
                let want: Vec<(usize, Row)> = (a..flat.len())
                    .map(|k| (flat[..k].iter().filter(|r| self.slab_of(r.0) == self.slab_of(flat[k].0)).count(), flat[k]))
                    .collect();
                let got: Vec<(usize, Row)> = self.rows.from_rank(a).map(|(o, r)| (o, *r)).collect();
                assert_eq!(got, want, "{what}: the rows streamed from rank {a}");
            }
        }
    }
}

/// **Hand cases at the slabs' edges**: a splice that removes a slab's last row and inserts the
/// next slab's first in one call (the counts cancel), a slab emptied then refilled while its
/// neighbours stay, every change in the first slab only and in the last only, one splice that
/// crosses every slab, and a splice into an empty run of slabs between two full ones.
#[test]
fn hand_splices_at_slab_edges_read_as_one_sorted_list() {
    let mut rng = Rng(3);
    // Five slabs (not a power of two), three rows in each: x = slab, ids 10, 20, 30.
    let fill = |m: &mut Model| {
        let rows: Vec<Row> = (0..5u32).flat_map(|x| [10u32, 20, 30].map(|id| (x, id, 0))).collect();
        m.rows.replace(0, 0, &rows, |r| r.0);
        m.flat = rows;
    };
    let mut m = Model::new(5);
    fill(&mut m);
    m.check(&mut rng, "filled");
    // Slab 1's last row out, slab 2's new first row in, one call: the slab sizes move, the
    // total does not.
    let new = [(2u32, 5u32, 1u32)];
    m.rows.replace(5, 1, &new, |r| r.0);
    m.flat.splice(5..6, new);
    m.check(&mut rng, "a cancelling splice across the boundary of slabs 1 and 2");
    // The reverse: slab 2's first row out, a row at the end of slab 1 in.
    let new = [(1u32, 25u32, 2u32)];
    m.rows.replace(5, 1, &new, |r| r.0);
    m.flat.splice(5..6, new);
    m.check(&mut rng, "the reverse cancelling splice");
    // Slab 3 emptied, then refilled with other rows.
    let at = m.flat.iter().position(|r| r.0 == 3).unwrap();
    m.rows.replace(at, 3, &[], |r| r.0);
    m.flat.splice(at..at + 3, []);
    m.check(&mut rng, "slab 3 emptied");
    let new = [(3u32, 1u32, 3u32), (3, 2, 3), (3, 3, 3), (3, 4, 3)];
    m.rows.replace(at, 0, &new, |r| r.0);
    m.flat.splice(at..at, new);
    m.check(&mut rng, "slab 3 refilled");
    // Every change in the first slab only, then in the last only.
    let new = [(0u32, 1u32, 4u32), (0, 15, 4)];
    m.rows.replace(0, 2, &new, |r| r.0);
    m.flat.splice(0..2, new);
    m.check(&mut rng, "the first slab only");
    let n = m.flat.len();
    let new = [(4u32, 31u32, 5u32), (4, 32, 5), (4, 33, 5)];
    m.rows.replace(n - 1, 1, &new, |r| r.0);
    m.flat.splice(n - 1..n, new);
    m.check(&mut rng, "the last slab only");
    // One splice over every slab: all rows out, a row in each slab in.
    let n = m.flat.len();
    let new: Vec<Row> = (0..5u32).map(|x| (x, 500, 6)).collect();
    m.rows.replace(0, n, &new, |r| r.0);
    m.flat.splice(0..n, new.iter().copied());
    m.check(&mut rng, "a splice over every slab");
    // Slabs 1..4 emptied, then one row into slab 2 between the full slabs 0 and 4.
    m.rows.replace(1, 3, &[], |r| r.0);
    m.flat.splice(1..4, []);
    m.check(&mut rng, "slabs 1 to 3 empty");
    let new = [(2u32, 7u32, 7u32)];
    m.rows.replace(1, 0, &new, |r| r.0);
    m.flat.splice(1..1, new);
    m.check(&mut rng, "a row into an empty run of slabs");
    // Everything out, then back.
    let n = m.flat.len();
    m.rows.replace(0, n, &[], |r| r.0);
    m.flat.clear();
    m.check(&mut rng, "emptied");
    fill(&mut m);
    m.check(&mut rng, "refilled whole");
}

/// **Many splices with no rebuild between** (the prefix sums must not drift): at widths 1, 2,
/// 5, 8 and 13, two thousand random edits each (splices of up to six rows out and in at any
/// rank, local inserts and overwrites), every read checked after each. A last phase grows the
/// width (as the beacon list's bloom slabs do) and goes on editing in the new slabs.
#[test]
fn random_splices_without_a_rebuild_read_as_one_sorted_list() {
    for width in [1usize, 2, 5, 8, 13] {
        let mut rng = Rng(0x5eed ^ width as u64);
        let mut m = Model::new(width);
        let mut xmax = width as u32 - 1;
        for step in 0..2000u32 {
            if step == 1500 {
                // Grow the width; rows from now on may sit in the new slabs.
                let grown = width + 1 + rng.below(9) as usize;
                m.rows.ensure_width(grown);
                m.width = grown;
                xmax = grown as u32 - 1;
                m.check(&mut rng, &format!("width {width} grown to {grown}"));
            }
            match rng.below(10) {
                0..=5 => {
                    let rank = rng.below(m.flat.len() as u64 + 1) as usize;
                    let old = rng.below((m.flat.len() - rank).min(6) as u64 + 1) as usize;
                    // Inserting a little more than removing, so the list grows to a few hundred.
                    let want = rng.below(8) as usize;
                    m.replace(&mut rng, rank, old, want, xmax);
                }
                6..=7 => m.insert_local(&mut rng, xmax),
                _ => m.overwrite(&mut rng),
            }
            m.check(&mut rng, &format!("width {width} step {step}"));
        }
        assert!(m.flat.len() > 50, "fixture: the list grew ({} rows at width {width})", m.flat.len());
    }
}
