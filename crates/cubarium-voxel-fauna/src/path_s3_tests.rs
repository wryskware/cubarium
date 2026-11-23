//! **PATH-S3: the shared L0 patched chunk by chunk on terrain edits**
//! (design/pathfinding-plan-2026-10-18.md §3, §9 S3), tested apart from the implementation.
//!
//! The oracle is a fresh whole build of the same lineages on the edited terrain
//! ([`RouteL0::build`], itself checked against the monolithic build by PATH-S2's tests),
//! compared after **every** update by `RouteGraph::differs_from` (nodes, index, rows in order,
//! lines, components, sizes, extents). The other expectations come from the plan, not the
//! code:
//!
//! - the changed mask is exactly the slots whose fresh graph differs from the one before;
//! - `unchanged_since` agrees with that mask after a patch, and is false for every earlier
//!   key after a whole build;
//! - a patch rebuilds exactly the chunks with a column within `R_L = ceil(max disc / v) + 1`
//!   (§3.2, x wrapped) of a flipped cell, `R_L` the widest lineage annotated;
//! - the fallbacks of §3.5 (overflowed log, a batch past the limit, another world) take the
//!   whole path;
//! - `Fauna::routes`: one patch per terrain change, lineages whose terrain graph did not move
//!   are kept (and read the new water), the live graph is the monolithic oracle's with water.
//!
//! Small worlds have a plan limit of zero chunks, so the L0-level tests patch with
//! `update_with_limit(usize::MAX)` (or a limit they name); the `Fauna` test uses a world of
//! four chunks and edits that dirty at most a quarter of them. Nothing tuned is pinned.
//! Randomness is seeded.

use std::collections::BTreeSet;
use std::sync::Arc;

use super::*;
use crate::{Activity, Fauna, FaunaConfig, Founder, RouteGraph, RouteTerrain};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const V: f64 = 0.125;

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
    fn pick<T: Copy>(&mut self, v: &[T]) -> T {
        v[self.below(v.len() as u64) as usize]
    }
}

fn s(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
}

fn solid(world: &World, x: u32, y: u32, z: u32) -> bool {
    world.view().is_solid(i64::from(x), y, z)
}

/// The highest solid layer of column `(x, z)`.
fn top(world: &World, x: u32, z: u32) -> u32 {
    (0..world.view().config.height).rev().find(|&y| solid(world, x, y, z)).expect("bedrock")
}

fn empty(w: u32, d: u32, h: u32, seed: u64) -> World {
    World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: V, seed, ..VoxelConfig::default() })
}

/// Flat ground: bedrock at 0, soil up to `g`.
fn flat(w: u32, d: u32, h: u32, g: u32) -> World {
    let mut world = empty(w, d, h, 1);
    for z in 0..d {
        for x in 0..w {
            for y in 0..=g {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    world.step_with(1);
    world
}

/// Seeded rolling ground (3 or 4 high) with, on a world at least 64 wide and 40 deep:
/// - a ridge to `y = 11` over `x 40..52`, `z 20..44` (across the chunk row border at 32);
/// - a cave: a rock roof at `y = 9` over `x 4..18`, `z 26..38` (across the row border), on
///   corner pillars;
/// - climbable walls 10 high on `x = 31` and `x = 32` (the chunk border between them) and on
///   `x = W - 1` (the seam beside `x = 0`), over `z 4..20`.
fn varied(seed: u64, w: u32, d: u32, h: u32) -> World {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x2545_F491);
    let mut world = empty(w, d, h, seed);
    for z in 0..d {
        for x in 0..w {
            let g = 3 + u32::from(rng.below(5) == 0);
            for y in 0..=g {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    for z in 20..44.min(d) {
        for x in 40..52 {
            for y in 1..=11 {
                set(&mut world, x, y, z, Material::Rock);
            }
        }
    }
    for z in 26..38.min(d) {
        for x in 4..18 {
            set(&mut world, x, 9, z, Material::Rock);
        }
    }
    for (x, z) in [(4, 26), (17, 26), (4, 37), (17, 37)] {
        for y in 1..9 {
            set(&mut world, x, y, z, Material::Rock);
        }
    }
    for x in [31, 32, w - 1] {
        for z in 4..20 {
            for y in 1..=10 {
                set(&mut world, x, y, z, Material::Rock);
            }
        }
    }
    world.step_with(1);
    world
}

fn lineages(c: &FaunaConfig, which: &[Founder]) -> Vec<Lineage> {
    which.iter().map(|&f| Lineage::of(c.founder(f), V, c.route_clearance_m, c.route_line_clearance_m, f64::INFINITY)).collect()
}

/// Every founder but the loftstrider (whose 28-layer headroom makes a fresh build per edit too
/// slow for a unit test; it has its own test and a stand-in with its disc).
fn small_founders() -> Vec<Founder> {
    Founder::ALL.into_iter().filter(|&f| f != Founder::Loftstrider).collect()
}

/// Four lineages covering the small shapes: the smallest disc with a wider line disc (tight
/// edges by the motor's walk), no step at all, a mid body, and the tallest small one with
/// the largest step.
fn some_founders() -> [Founder; 4] {
    [Founder::Blind, Founder::Bellwing, Founder::Browser, Founder::Chorister]
}

/// A stand-in with the loftstrider's discs (node and line, so its reach) on a low body: the
/// box width is the disc's, and the build stays cheap.
fn wide_disc(c: &FaunaConfig) -> Lineage {
    let loft = lineages(c, &[Founder::Loftstrider])[0];
    Lineage { room: 2, step: StepLimits { up: 2, down: 2 }, climb: 2, walls: false, ..loft }
}

/// The plan's dirty radius (§3.2): `ceil((r + max(clearance, line clearance)) / v) + 1`,
/// from the lineage's grown discs.
fn spec_reach(l: &Lineage) -> u32 {
    let rr = l.r_line.map_or(l.r, |rl| rl.max(l.r));
    (rr / V).ceil() as u32 + 1
}

/// The chunks with a column within `r` (Chebyshev, x wrapped, z clipped) of a column in `cols`.
fn spec_dirty(cols: &[(u32, u32)], r: u32, w: u32, d: u32) -> BTreeSet<usize> {
    let nx = w.div_ceil(CHUNK) as i64;
    let r = i64::from(r);
    let mut out = BTreeSet::new();
    for &(x, z) in cols {
        for dz in -r..=r {
            let zz = i64::from(z) + dz;
            if zz < 0 || zz >= i64::from(d) {
                continue;
            }
            for dx in -r..=r {
                let xx = (i64::from(x) + dx).rem_euclid(i64::from(w));
                out.insert(((zz / i64::from(CHUNK)) * nx + xx / i64::from(CHUNK)) as usize);
            }
        }
    }
    out
}

fn chunk_of(x: u32, z: u32, w: u32) -> usize {
    ((z / CHUNK) * w.div_ceil(CHUNK) + x / CHUNK) as usize
}

fn same(a: &RouteGraph, b: &RouteGraph, what: &str) {
    if let Some(d) = a.differs_from(b) {
        panic!("{what}: {d}");
    }
}

/// Each slot's terrain graph (every node, no water) read off `l0`.
fn graphs_of(view: &cubarium_voxel::VoxelView<'_>, l0: &RouteL0) -> Vec<RouteGraph> {
    (0..l0.l0.lineages.len()).map(|s| RouteTerrain::from_l0(view, &l0.l0, s, f64::INFINITY).whole()).collect()
}

/// What `g` has in chunk `k`: its nodes there and their neighbours, by site.
fn chunk_part(g: &RouteGraph, k: usize, w: u32) -> Vec<(Site, Vec<Site>)> {
    (0..g.faces.len())
        .filter(|&i| chunk_of(g.faces[i].x, g.faces[i].z, w) == k)
        .map(|i| {
            let mut n: Vec<Site> = g.neighbours(i).map(|j| g.faces[j]).collect();
            n.sort_by_key(|f| (f.x, f.y, f.z));
            (g.faces[i], n)
        })
        .collect()
}

/// A patched L0 and the fresh graphs of the terrain it last reflected.
struct Patched {
    l0: RouteL0,
    lins: Vec<Lineage>,
    prev: Vec<RouteGraph>,
}

impl Patched {
    fn new(world: &World, lins: Vec<Lineage>) -> Patched {
        let view = world.view();
        let l0 = RouteL0::build(&view, &lins, 1);
        let prev = graphs_of(&view, &l0);
        Patched { l0, lins, prev }
    }

    /// The widest annotated lineage's dirty radius.
    fn reach(&self) -> u32 {
        self.lins.iter().map(spec_reach).max().expect("a lineage")
    }

    /// Bring it to `world` (patching up to `limit` chunks), then check it against a fresh
    /// build, its changed mask against the graphs that moved, and `unchanged_since`.
    fn update(&mut self, world: &World, limit: usize, what: &str) -> RouteUpdate {
        let view = world.view();
        let was = self.l0.key().expect("a keyed world");
        let u = self.l0.update_with_limit(&view, 1, limit);
        let now = view.solid_cache_key().expect("a keyed world");
        assert_eq!(self.l0.key(), Some(now), "{what}: the L0 reflects the world's terrain");
        let want = graphs_of(&view, &RouteL0::build(&view, &self.lins, 1));
        let got = graphs_of(&view, &self.l0);
        assert_eq!(got.len(), want.len(), "{what}: every lineage kept");
        for (s, (g, w)) in got.iter().zip(&want).enumerate() {
            same(g, w, &format!("{what}: slot {s} against a fresh build"));
        }
        let moved: u16 = (0..want.len()).filter(|&s| self.prev[s].differs_from(&want[s]).is_some()).fold(0, |m, s| m | 1 << s);
        match u {
            RouteUpdate::Unchanged => {
                assert_eq!(was, now, "{what}: unchanged only on the same terrain");
                assert_eq!(moved, 0, "{what}");
            }
            RouteUpdate::Local { changed, .. } => {
                assert_eq!(changed, moved, "{what}: the changed mask is the lineages whose graph moved (got {changed:#b}, want {moved:#b})");
                for s in 0..want.len() {
                    assert_eq!(self.l0.unchanged_since(s, was), moved & 1 << s == 0, "{what}: slot {s} unchanged since the last terrain");
                }
            }
            RouteUpdate::Global(_) => {
                for s in 0..want.len() {
                    assert!(!self.l0.unchanged_since(s, was), "{what}: slot {s} after a whole build is not the graph of an earlier key");
                    assert!(self.l0.unchanged_since(s, now), "{what}: slot {s} is the graph of the key it was built on");
                }
            }
        }
        self.prev = want;
        u
    }

    /// [`Patched::update`] uncapped, which must patch and rebuild exactly the chunks the
    /// plan's box around `cols` covers.
    fn patch(&mut self, world: &World, cols: &[(u32, u32)], what: &str) -> u16 {
        let c = world.view().config;
        let want = spec_dirty(cols, self.reach(), c.width, c.depth).len();
        match self.update(world, usize::MAX, what) {
            RouteUpdate::Local { chunks, changed } => {
                assert_eq!(chunks, want, "{what}: chunks rebuilt, the box of radius {} around {cols:?}", self.reach());
                changed
            }
            u => panic!("{what}: uncapped, an edit of the same world patches ({u:?})"),
        }
    }
}

// ---------------------------------------------------------------------------------------
// The box is wide enough, per lineage.

/// A rock pillar from the ground to `top` on column `(x, z)`, raised or removed.
fn pillar(world: &mut World, x: u32, z: u32, g: u32, top: u32, up: bool) {
    for y in g + 1..=top {
        set(world, x, y, z, if up { Material::Rock } else { Material::Air });
    }
}

/// Pillars at distances `R + 2` down to 1 from chunk borders and from the seam, on a world 96
/// wide (three chunks across) and `d` deep (one chunk row), raised one distance an update,
/// nearest last (each pillar blocks discs the farther ones did not), then removed together.
/// `sides` gives, per distance, the pillar columns of one side and the chunks only they
/// dirty and that must be rebuilt: right of the border at 32 and left of the one at 64
/// together, then right and left of the seam. Every update against a fresh build, with
/// exactly the plan's chunks rebuilt. Returns the deepest distance at which a pillar moved
/// the graph in a chunk it needs (what the fixture probed).
fn pillars_by_borders(lins: Vec<Lineage>, d: u32, sides: &[(fn(u32, u32) -> Vec<u32>, &[usize])], what: &str) -> u32 {
    let (w, h, g) = (96, 16, 3);
    let mut world = flat(w, d, h, g);
    let mut p = Patched::new(&world, lins);
    let r = p.reach();
    let z = d / 2;
    let mut deepest = 0;
    for &(xs_at, needs) in sides {
        let mut raised = Vec::new();
        for dist in (1..=r + 2).rev() {
            let xs = xs_at(w, dist);
            let parts = |p: &Patched| -> Vec<Vec<_>> { needs.iter().map(|&k| p.prev.iter().map(|g| chunk_part(g, k, w)).collect()).collect() };
            let before = parts(&p);
            for &x in &xs {
                pillar(&mut world, x, z, g, h - 2, true);
            }
            let cols: Vec<(u32, u32)> = xs.iter().map(|&x| (x, z)).collect();
            p.patch(&world, &cols, &format!("{what}: pillars {xs:?} at distance {dist}"));
            if before != parts(&p) {
                deepest = deepest.max(dist);
            }
            raised.extend(cols);
        }
        for &(x, z) in &raised {
            pillar(&mut world, x, z, g, h - 2, false);
        }
        p.patch(&world, &raised, &format!("{what}: pillars {raised:?} removed"));
    }
    deepest
}

/// Right of the border at 32 (needs chunk 0) and left of the one at 64 (needs chunk 2).
fn by_inner_borders(_: u32, dist: u32) -> Vec<u32> {
    vec![31 + dist, 64 - dist]
}

/// Right of the seam (needs the last chunk, across it).
fn right_of_seam(_: u32, dist: u32) -> Vec<u32> {
    vec![dist - 1]
}

/// Left of the seam (needs chunk 0, across it).
fn left_of_seam(w: u32, dist: u32) -> Vec<u32> {
    vec![w - dist]
}

/// Each lineage group (lineages of one reach share an L0, so its box is theirs, not a wider
/// lineage's), every border and both sides of the seam. Catches a box narrower than a
/// lineage's reach (a node or edge in the clean neighbour chunk left as it was: the pillar
/// blocks its disc), a lost x wrap at the seam, and a box measured from the chunk rather
/// than the flipped column (the exact chunk count).
#[test]
fn pillars_by_borders_and_the_seam_small_lineages() {
    let c = FaunaConfig::default();
    let all = lineages(&c, &small_founders());
    let reaches: BTreeSet<u32> = all.iter().map(spec_reach).collect();
    assert!(reaches.len() >= 2, "fixture: lineages of more than one reach");
    for r in reaches {
        let group: Vec<Lineage> = all.iter().copied().filter(|l| spec_reach(l) == r).collect();
        let sides: [(fn(u32, u32) -> Vec<u32>, &[usize]); 3] = [(by_inner_borders, &[0, 2]), (right_of_seam, &[2]), (left_of_seam, &[0])];
        let deepest = pillars_by_borders(group, 12, &sides, &format!("reach {r}"));
        assert!(deepest >= 2, "fixture: a pillar beyond the next column moves reach {r}'s graph in the neighbour chunk (deepest {deepest})");
    }
}

/// The loftstrider's discs (reach 11, the widest) by the inner borders: the box reaches a
/// third of a chunk into the neighbour. The world is 20 deep, so its disc stands on two rows.
#[test]
fn pillars_by_borders_wide_disc() {
    let l = wide_disc(&FaunaConfig::default());
    let sides: [(fn(u32, u32) -> Vec<u32>, &[usize]); 1] = [(by_inner_borders, &[0, 2])];
    let deepest = pillars_by_borders(vec![l], 20, &sides, "wide disc");
    assert!(deepest + 3 >= spec_reach(&l), "fixture: pillars near the reach move the wide disc's graph in the neighbour chunk (deepest {deepest})");
}

/// The loftstrider's discs across the seam, both ways.
#[test]
fn pillars_by_the_seam_wide_disc() {
    let l = wide_disc(&FaunaConfig::default());
    let sides: [(fn(u32, u32) -> Vec<u32>, &[usize]); 2] = [(right_of_seam, &[2]), (left_of_seam, &[0])];
    let deepest = pillars_by_borders(vec![l], 20, &sides, "wide disc, seam");
    assert!(deepest + 3 >= spec_reach(&l), "fixture: pillars near the reach move the wide disc's graph across the seam (deepest {deepest})");
}

/// Pillars by a chunk corner on a 64 × 40 world (two chunks by two), nearest last: at
/// `(31 + d, 31 + d)` the row, column and diagonal neighbours need rebuilding, at
/// `(32 - d, 32 - d)` likewise towards the other side; then on the depth edges `z = 0` and
/// `z = D - 1`. Two small lineages of the widest small reach. Catches the box's z range (and
/// its clipping at the depth edges), and a box marked as a cross rather than a square.
#[test]
fn pillars_by_a_chunk_corner() {
    let c = FaunaConfig::default();
    let small = lineages(&c, &small_founders());
    let top_reach = small.iter().map(spec_reach).max().expect("lineages");
    let group: Vec<Lineage> = small.iter().copied().filter(|l| spec_reach(l) == top_reach).collect();
    // Two of them, the narrowest disc and the last (cost).
    let narrowest = *group.iter().min_by(|a, b| a.r.total_cmp(&b.r)).expect("a lineage");
    let lins = vec![narrowest, *group.last().expect("a lineage")];
    let (w, d, h, g) = (64, 40, 16, 3);
    let mut world = flat(w, d, h, g);
    let mut p = Patched::new(&world, lins);
    let r = p.reach();
    let mut moved_diagonal = 0;
    for (corner, diagonal) in [((|dist: u32| (31 + dist, 31 + dist)) as fn(u32) -> (u32, u32), 0usize), (|dist: u32| (32 - dist, 32 - dist), 3)] {
        let mut raised = Vec::new();
        for dist in (1..=r + 2).rev() {
            let (x, z) = corner(dist);
            let part = |p: &Patched| -> Vec<_> { p.prev.iter().map(|g| chunk_part(g, diagonal, w)).collect() };
            let before = part(&p);
            pillar(&mut world, x, z, g, h - 2, true);
            p.patch(&world, &[(x, z)], &format!("reach {r}: pillar ({x}, {z})"));
            moved_diagonal += usize::from(before != part(&p));
            raised.push((x, z));
        }
        for &(x, z) in &raised {
            pillar(&mut world, x, z, g, h - 2, false);
        }
        p.patch(&world, &raised, "corner pillars removed");
    }
    assert!(moved_diagonal >= 2, "fixture: pillars moved the graph in the diagonal chunk from both corners");
    for z in [0, d - 1] {
        for up in [true, false] {
            pillar(&mut world, 40, z, g, h - 2, up);
            p.patch(&world, &[(40, z)], &format!("pillar on the depth edge z = {z}"));
        }
    }
}

/// The loftstrider's discs across the chunk row border, on a world 16 wide (one partial chunk
/// across; the disc wraps the whole ring in x) and 46 deep: pillars at `z = 31 + d` need row
/// 0 rebuilt, at `z = 32 - d` row 1. The distances by the edge of the box (`R + 2` down to
/// `R - 1`) and 1 (cost: the x tests take every distance).
#[test]
fn pillars_by_the_row_border_wide_disc() {
    let l = wide_disc(&FaunaConfig::default());
    let (w, d, h, g) = (16, 46, 12, 3);
    let mut world = flat(w, d, h, g);
    let mut p = Patched::new(&world, vec![l]);
    let r = p.reach();
    let mut deepest = 0;
    for (at, need) in [((|dist: u32| 31 + dist) as fn(u32) -> u32, 0usize), (|dist: u32| 32 - dist, 1)] {
        let mut raised = Vec::new();
        for dist in (r - 1..=r + 2).rev().chain([1]) {
            let z = at(dist);
            let before = chunk_part(&p.prev[0], need, w);
            pillar(&mut world, 8, z, g, h - 2, true);
            p.patch(&world, &[(8, z)], &format!("wide disc: pillar on z = {z}"));
            if before != chunk_part(&p.prev[0], need, w) && dist > 1 {
                deepest = deepest.max(dist);
            }
            raised.push((8, z));
        }
        for &(x, z) in &raised {
            pillar(&mut world, x, z, g, h - 2, false);
        }
        p.patch(&world, &raised, "row border pillars removed");
    }
    assert!(deepest + 3 >= r, "fixture: pillars near the reach move the wide disc's graph across the row border (deepest {deepest})");
}

// ---------------------------------------------------------------------------------------
// Edit sequences.

/// The varied world (2 × 2 chunks), seeded random batches of one to four edits (dig a
/// column's top, fill over it, dig a pocket under the surface, hang a cell in the air), half
/// of them on chunk borders, corners and the seam; four small lineages, every other founder a
/// climber. Catches any edit shape the box, the renumbering of clean owners' edges into a
/// rebuilt chunk, or the key-order merge gets wrong.
#[test]
fn random_edit_batches_match_a_fresh_build_after_every_update() {
    let mut c = FaunaConfig::default();
    for (k, f) in Founder::ALL.into_iter().enumerate() {
        c.founders[f.index()].climbs_walls = k % 2 == 0;
    }
    let (w, d, h) = (64, 40, 20);
    let mut world = varied(7, w, d, h);
    let mut p = Patched::new(&world, lineages(&c, &some_founders()));
    let mut rng = Rng(41);
    let xs = [0, 1, 2, 29, 30, 31, 32, 33, 34, 61, 62, 63];
    let zs = [0, 1, 29, 30, 31, 32, 33, 34, 38, 39];
    let mut changed_any = 0u16;
    let mut stacked = 0;
    for round in 0..10 {
        let mut cols = Vec::new();
        for _ in 0..1 + rng.below(4) {
            let x = if rng.below(2) == 0 { rng.pick(&xs) } else { rng.below(u64::from(w)) as u32 };
            let z = if rng.below(2) == 0 { rng.pick(&zs) } else { rng.below(u64::from(d)) as u32 };
            let t = top(&world, x, z);
            match rng.below(4) {
                0 if t > 1 => set(&mut world, x, t, z, Material::Air),
                1 if t + 3 < h => set(&mut world, x, t + 1, z, Material::Soil),
                2 if t > 2 => {
                    let y = 1 + rng.below(u64::from(t - 1)) as u32;
                    let m = if solid(&world, x, y, z) { Material::Air } else { Material::Soil };
                    set(&mut world, x, y, z, m);
                }
                _ if t + 4 < h => {
                    let y = t + 2 + rng.below(u64::from(h - t - 3)) as u32;
                    let m = if solid(&world, x, y, z) { Material::Air } else { Material::Rock };
                    set(&mut world, x, y, z, m);
                    stacked += 1;
                }
                _ => set(&mut world, x, t, z, Material::Air),
            }
            cols.push((x, z));
        }
        changed_any |= p.patch(&world, &cols, &format!("round {round}: edits at {cols:?}"));
    }
    assert!(changed_any.count_ones() >= 2, "fixture: the edits moved several lineages' graphs ({changed_any:#b})");
    assert!(stacked > 0, "fixture: some cell hung in the air");
}

/// A tunnel carved through the ridge along z, crossing the chunk row border at 32, a few
/// cells a batch, then partly refilled: faces under a roof appear and vanish in a column
/// that keeps its top face. Catches a column's lower faces lost or renumbered wrongly in a
/// rebuilt chunk (an edge from a clean chunk into it pointing at the wrong face).
#[test]
fn a_tunnel_under_a_roof_matches_a_fresh_build() {
    let c = FaunaConfig::default();
    let (w, d, h) = (64, 48, 20);
    let mut world = varied(3, w, d, h);
    let mut p = Patched::new(&world, lineages(&c, &some_founders()));
    let (x0, x1) = (44, 48);
    let mut z = 20;
    let mut under_roof = false;
    while z < 44 {
        let mut cols = Vec::new();
        for zz in z..(z + 4).min(44) {
            for x in x0..x1 {
                for y in 2..=6 {
                    set(&mut world, x, y, zz, Material::Air);
                }
                cols.push((x, zz));
            }
        }
        p.patch(&world, &cols, &format!("tunnel to z {}", z + 4));
        under_roof |= p.prev.iter().any(|g| g.face(s(46, 1, 32)).is_some());
        z += 4;
    }
    assert!(under_roof, "fixture: some lineage walks the tunnel floor under the ridge");
    // A cave-in over the chunk border.
    let mut cols = Vec::new();
    for zz in 30..35 {
        for y in 2..=4 {
            set(&mut world, 46, y, zz, Material::Rock);
        }
        cols.push((46, zz));
    }
    p.patch(&world, &cols, "cave-in");
}

/// Climbers on walls across a chunk border (x = 31 | 32) and across the seam (x = 63 | 0):
/// walls lowered, notched, raised and cut through. Catches climb edges (which a clean chunk
/// owns into a rebuilt one, in four directions) renumbered or kept wrongly.
#[test]
fn climber_walls_across_a_border_and_the_seam_match_a_fresh_build() {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].climbs_walls = true;
    }
    let (w, d, h) = (64, 40, 20);
    let mut world = varied(5, w, d, h);
    let mut p = Patched::new(&world, lineages(&c, &some_founders()));
    let climbs = |p: &Patched| p.prev.iter().map(|g| (0..g.faces.len()).map(|i| g.neighbours(i).filter(|&j| g.faces[i].y.abs_diff(g.faces[j].y) > 4).count()).sum::<usize>()).sum::<usize>();
    assert!(climbs(&p) > 0, "fixture: climbs onto the walls");
    let mut edits: Vec<(Vec<(u32, u32, u32)>, Material)> = vec![
        // Lower x = 32 by three over z 10..14.
        ((10..14).flat_map(|z| (8..=10).map(move |y| (32, y, z))).collect(), Material::Air),
        // A notch in x = 31.
        (vec![(31, 10, 16), (31, 9, 16)], Material::Air),
        // Raise x = 31 by two over z 6..8.
        ((6..8).flat_map(|z| (11..=12).map(move |y| (31, y, z))).collect(), Material::Rock),
        // Cut x = 32 through over z 17..19.
        ((17..19).flat_map(|z| (4..=10).map(move |y| (32, y, z))).collect(), Material::Air),
        // The seam wall: lowered, then a new wall on x = 0 beside it.
        ((8..12).flat_map(|z| (7..=10).map(move |y| (w - 1, y, z))).collect(), Material::Air),
        ((12..16).flat_map(|z| (4..=10).map(move |y| (0, y, z))).collect(), Material::Rock),
    ];
    for (k, (cells, m)) in edits.drain(..).enumerate() {
        for &(x, y, z) in &cells {
            set(&mut world, x, y, z, m);
        }
        let cols: Vec<(u32, u32)> = cells.iter().map(|&(x, _, z)| (x, z)).collect();
        p.patch(&world, &cols, &format!("wall edit {k}"));
    }
    assert!(climbs(&p) > 0, "fixture: climbs remain");
}

/// Faces added and removed in rebuilt chunks ahead of the far ends of the edges clean chunks
/// own into them, on a world three chunks across and two deep: cells hung over the ground
/// (a new face in the column) and pockets dug under it (a new face below), more than the box
/// from the chunk's neighbours, in chunk (1, 1) (owners in chunk (0, 1) step into its first
/// column) and in chunk (0, 1) (owners in chunk (2, 1) step into it across the seam); then
/// removed. Every lineage climbs, and walls stand where clean feet climb into the rebuilt
/// chunk: on x = 32 (feet on 31, `+x`), on x = 31 (feet on 32, `-x`) and on x = 0 (feet on
/// 95, across the seam). Catches a clean
/// owner's step or climb edge into a rebuilt chunk keeping its old local index (the faces
/// after an added one move up one).
#[test]
fn faces_added_ahead_of_clean_edges_are_renumbered() {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].climbs_walls = true;
    }
    let (w, d, h, g) = (96, 64, 20, 3);
    let mut world = flat(w, d, h, g);
    for (x, zs) in [(32, 44..50), (31, 54..60), (0, 44..50)] {
        for z in zs {
            for y in g + 1..=g + 10 {
                set(&mut world, x, y, z, Material::Rock);
            }
        }
    }
    let mut p = Patched::new(&world, lineages(&c, &some_founders()));
    let climbs = p.prev.iter().map(|g| (0..g.faces.len()).map(|i| g.neighbours(i).filter(|&j| g.faces[i].y.abs_diff(g.faces[j].y) > 4).count()).sum::<usize>()).sum::<usize>();
    assert!(climbs > 0, "fixture: climbs onto the walls");
    // (x, y, z): hung cells over the ground at 3, pockets at 1; each batch in one chunk, so
    // the owners stepping into it stay clean.
    for (cells, chunk) in [([(40, 9, 40), (44, 1, 44)], 4usize), ([(8, 9, 40), (12, 1, 36)], 3)] {
        let cols: Vec<(u32, u32)> = cells.iter().map(|&(x, _, z)| (x, z)).collect();
        assert_eq!(spec_dirty(&cols, p.reach(), w, d), BTreeSet::from([chunk]), "fixture: only chunk {chunk} rebuilt");
        for up in [true, false] {
            for &(x, y, z) in &cells {
                let m = match (up, y < g) {
                    (true, true) | (false, false) => Material::Air,
                    (true, false) => Material::Rock,
                    (false, true) => Material::Soil,
                };
                set(&mut world, x, y, z, m);
            }
            p.patch(&world, &cols, &format!("faces {} in chunk {chunk}", if up { "added" } else { "removed" }));
        }
    }
}

/// A change to edges alone: a lineage whose discs sit within one column (radius half a
/// voxel, no wider line disc), on ground at 3 beside a terrace at 5; the column at the
/// terrace's foot is roofed from layer 6 up to the world's top (no new face). Its node keeps
/// its headroom (layer 4), the terrace's node its own column, but the step between them has
/// its midpoint disc on layer 5 under the roof: one edge lost, no node changed. Catches a
/// change test that compares nodes and not edges (the lineage reported unchanged, so a
/// `Fauna` keeps its stale graph).
#[test]
fn an_edge_only_change_is_reported() {
    let tiny = Lineage { gait: Default::default(), r0: V / 2.0, r: V / 2.0, r_line: None, room: 1, step: StepLimits { up: 2, down: 2 }, climb: 2, walls: false, wade: f64::INFINITY, doors: false };
    let (w, d, h, g) = (64, 24, 12, 3);
    let mut world = flat(w, d, h, g);
    for z in 0..d {
        for x in 40..w {
            for y in g + 1..=g + 2 {
                set(&mut world, x, y, z, Material::Soil);
            }
        }
    }
    let mut p = Patched::new(&world, vec![tiny]);
    let (x, z) = (39, 12);
    let had = p.prev[0].face(s(x, g, z)).map(|i| p.prev[0].neighbours(i).map(|j| p.prev[0].faces[j]).collect::<Vec<_>>());
    assert!(had.as_ref().is_some_and(|n| n.contains(&s(40, g + 2, z))), "fixture: the step onto the terrace is an edge ({had:?})");
    let faces_before = p.prev[0].faces.clone();
    for y in g + 3..h {
        set(&mut world, x, y, z, Material::Rock);
    }
    let changed = p.patch(&world, &[(x, z)], "a roof over the terrace's foot");
    assert_eq!(p.prev[0].faces, faces_before, "fixture: no node changed");
    let i = p.prev[0].face(s(x, g, z)).expect("the foot is a node still");
    assert!(!p.prev[0].neighbours(i).any(|j| p.prev[0].faces[j] == s(40, g + 2, z)), "fixture: the step under the roof is no edge");
    assert_eq!(changed, 1, "the lineage whose edge went is reported changed");
}

/// The component id of the ground node on `(x, z)` in `g`, if any.
fn ground_component(g: &RouteGraph, x: u32, z: u32, gy: u32) -> Option<crate::ComponentId> {
    g.component_of(s(x, gy, z))
}

/// Two walls raised across the ring's depth in steps (the second completing the cut splits
/// the ground in two: component ids and sizes change far from the edit), then one breached
/// (merge). Catches components or sizes not recomputed whole after a patch, and the changed
/// mask missing a lineage whose components (not its local edges) moved.
#[test]
fn walls_across_the_depth_split_and_a_breach_merges() {
    let c = FaunaConfig::default();
    let (w, d, h, g) = (64, 40, 16, 3);
    let mut world = flat(w, d, h, g);
    let founders = some_founders();
    let climber: Vec<bool> = founders.iter().map(|&f| c.founder(f).climbs_walls).collect();
    assert!(climber.iter().any(|&k| !k), "fixture: some lineage does not climb");
    let mut p = Patched::new(&world, lineages(&c, &founders));
    let joined = |p: &Patched| -> Vec<bool> {
        p.prev.iter().map(|gr| ground_component(gr, 25, 20, g).is_some() && ground_component(gr, 25, 20, g) == ground_component(gr, 55, 20, g)).collect()
    };
    let before = joined(&p);
    assert!(before.iter().all(|&j| j), "fixture: the flat ground is one component for every lineage");
    for wx in [10u32, 40] {
        for z0 in (0..d).step_by(10) {
            let mut cols = Vec::new();
            for z in z0..(z0 + 10).min(d) {
                for y in g + 1..=g + 8 {
                    set(&mut world, wx, y, z, Material::Rock);
                }
                cols.push((wx, z));
            }
            p.patch(&world, &cols, &format!("wall x {wx} z {z0}.."));
        }
    }
    let split = joined(&p);
    assert!(split.iter().zip(&climber).all(|(&j, &k)| k || !j), "fixture: the two walls split the ground for every lineage that does not climb ({split:?})");
    let mut cols = Vec::new();
    for z in 12..28 {
        for y in g + 1..=g + 8 {
            set(&mut world, 10, y, z, Material::Air);
        }
        cols.push((10, z));
    }
    let changed = p.patch(&world, &cols, "breach");
    assert_eq!(changed.count_ones() as usize, p.lins.len(), "the breach moves every lineage's graph");
    assert!(joined(&p).iter().all(|&j| j), "fixture: the breach joins the ground again");
}

/// One cell dug and filled again before the update, and the same in two places with
/// several more edits that cancel: the patch rebuilds chunks and nothing moves, so the mask
/// is empty and every lineage is unchanged since the last key. Catches a mask set from the
/// flip list (or from chunks rebuilt) rather than the graphs.
#[test]
fn dig_and_refill_in_one_update_changes_no_graph() {
    let c = FaunaConfig::default();
    let (w, d, h) = (64, 40, 20);
    let mut world = varied(9, w, d, h);
    let mut p = Patched::new(&world, lineages(&c, &some_founders()));
    let t = top(&world, 31, 32);
    set(&mut world, 31, t, 32, Material::Air);
    set(&mut world, 31, t, 32, Material::Soil);
    assert_eq!(p.patch(&world, &[(31, 32)], "dig and refill"), 0, "a dig and refill moves no graph");
    // Several edits, all undone, at the seam and in a cave.
    let cells = [(0, top(&world, 0, 5), 5), (w - 1, top(&world, w - 1, 30), 30), (10, top(&world, 10, 30), 30)];
    for &(x, y, z) in &cells {
        set(&mut world, x, y, z, Material::Air);
        set(&mut world, x, y + 1, z, Material::Rock);
    }
    for &(x, y, z) in &cells {
        set(&mut world, x, y + 1, z, Material::Air);
        set(&mut world, x, y, z, Material::Soil);
    }
    let cols: Vec<(u32, u32)> = cells.iter().map(|&(x, _, z)| (x, z)).collect();
    assert_eq!(p.patch(&world, &cols, "edits undone"), 0, "edits undone in one update move no graph");
}

/// The real loftstrider (reach 11, a 28-layer headroom) with two small lineages: a dig on a
/// chunk border, a pillar, a wall that cuts its walk; few edits, each against a fresh build.
#[test]
fn the_loftstrider_patched_matches_a_fresh_build() {
    let c = FaunaConfig::default();
    let (w, d, h, g) = (96, 24, 36, 3);
    let mut world = flat(w, d, h, g);
    let mut p = Patched::new(&world, lineages(&c, &[Founder::Loftstrider, Founder::Blind, Founder::Browser]));
    assert!(p.prev[0].faces.len() > 0, "fixture: the loftstrider stands on the flat ground");
    set(&mut world, 32, g, 12, Material::Air);
    p.patch(&world, &[(32, 12)], "a dig on the border");
    pillar(&mut world, 42, 12, g, h - 2, true);
    let changed = p.patch(&world, &[(42, 12)], "a pillar ten columns from the border");
    assert!(changed & 1 != 0, "fixture: the pillar moves the loftstrider's graph");
    let mut cols = Vec::new();
    for z in 0..d {
        for y in g + 1..=g + 12 {
            set(&mut world, 70, y, z, Material::Rock);
        }
        cols.push((70, z));
    }
    p.patch(&world, &cols, "a wall across the depth");
}

// ---------------------------------------------------------------------------------------
// Fallbacks, lineages added later.

/// §3.5's fallbacks, each taking the whole path and equal to a fresh build: a batch past the
/// limit (`Spread`), the plan's limit on a three-chunk world (zero chunks), an overflowed log
/// (`Overflow`, the net flip one cell among 4,097), another world (`World`, a clone); a patch
/// after each still exact. And `unchanged_since` false across each whole build (the harness).
#[test]
fn fallbacks_take_the_whole_path_and_match_a_fresh_build() {
    let c = FaunaConfig::default();
    let (w, d, h) = (64, 40, 20);
    let mut world = varied(11, w, d, h);
    let lins = lineages(&c, &[Founder::Blind, Founder::Browser, Founder::Chorister]);
    let mut p = Patched::new(&world, lins.clone());
    // A dig on the border at 32 dirties chunks on both sides: past a limit of one.
    let t = top(&world, 32, 10);
    set(&mut world, 32, t, 10, Material::Air);
    assert_eq!(p.update(&world, 1, "spread"), RouteUpdate::Global(Rebuild::Spread));
    let t = top(&world, 16, 10);
    set(&mut world, 16, t + 1, 10, Material::Soil);
    assert!(matches!(p.update(&world, 1, "a patch of one chunk after a spread"), RouteUpdate::Local { chunks: 1, .. }));
    // The plan's limit: a quarter of three chunks rounds to none.
    assert_eq!(p.l0.chunk_count(), 4);
    let mut narrow = varied(11, 96, 24, h);
    let mut q = RouteL0::build(&narrow.view(), &lins, 1);
    let t = top(&narrow, 16, 10);
    set(&mut narrow, 16, t, 10, Material::Air);
    let view = narrow.view();
    assert_eq!(q.update(&view, 1), RouteUpdate::Global(Rebuild::Spread), "the plan's limit on three chunks is none");
    let fresh = graphs_of(&view, &RouteL0::build(&view, &lins, 1));
    for (s, (g, f)) in graphs_of(&view, &q).iter().zip(&fresh).enumerate() {
        same(g, f, &format!("plan limit: slot {s}"));
    }
    // Overflow: one cell flipped 4,097 times (net: flipped), past the log's 4,096.
    let (x, z) = (50, 30);
    let y = top(&world, x, z) + 1;
    for k in 0..=cubarium_voxel::edit_log::SOLID_LOG_CAP {
        set(&mut world, x, y, z, if k % 2 == 0 { Material::Soil } else { Material::Air });
    }
    assert!(solid(&world, x, y, z), "fixture: the net flip leaves the cell solid");
    assert_eq!(p.update(&world, usize::MAX, "overflow"), RouteUpdate::Global(Rebuild::Overflow));
    set(&mut world, x, y, z, Material::Air);
    assert!(matches!(p.update(&world, usize::MAX, "a patch after the overflow"), RouteUpdate::Local { .. }));
    // Another world: a clone, same terrain and log, a fresh identity.
    let mut other = world.clone();
    assert_eq!(p.update(&other, usize::MAX, "a clone"), RouteUpdate::Global(Rebuild::World));
    let t = top(&other, 50, 5);
    set(&mut other, 50, t, 5, Material::Air);
    assert!(matches!(p.update(&other, usize::MAX, "a patch on the clone"), RouteUpdate::Local { .. }));
}

/// Lineages annotated after patches (`annotate_one` onto a patched L0) read off their fresh
/// graphs, then patch with the others: the new slot's change bit and `unchanged_since` work.
/// Catches a late lineage annotated over a stale key order or column table, and its
/// per-slot change version missing (an index past the others').
#[test]
fn a_lineage_added_after_patches_matches_a_fresh_build() {
    let mut c = FaunaConfig::default();
    c.founders[Founder::Browser.index()].climbs_walls = true;
    let (w, d, h) = (64, 40, 20);
    let mut world = varied(13, w, d, h);
    let mut p = Patched::new(&world, lineages(&c, &[Founder::Blind]));
    let mut rng = Rng(77);
    for (round, add) in [None, None, Some(Founder::Browser), None, Some(Founder::Chorister), None, None].into_iter().enumerate() {
        if let Some(f) = add {
            let view = world.view();
            let l = lineages(&c, &[f])[0];
            let slot = p.l0.annotate_one(&view, l, 4);
            assert_eq!(slot, p.lins.len(), "the next slot");
            p.lins.push(l);
            p.prev.push(RouteTerrain::from_l0(&view, &p.l0.l0, slot, f64::INFINITY).whole());
            let fresh = graphs_of(&view, &RouteL0::build(&view, &p.lins, 1));
            same(&p.prev[slot], &fresh[slot], &format!("round {round}: {f:?} annotated after patches"));
            let now = view.solid_cache_key().expect("keyed");
            assert!(p.l0.unchanged_since(slot, now), "round {round}: the late lineage's graph is the current key's");
        }
        let x = rng.pick(&[31u32, 32, 33, 63, 0, 1, 50]);
        let z = rng.pick(&[5u32, 31, 32, 12]);
        let t = top(&world, x, z);
        set(&mut world, x, t, z, Material::Air);
        p.patch(&world, &[(x, z)], &format!("round {round}: a dig at ({x}, {z})"));
    }
}

// ---------------------------------------------------------------------------------------
// Fauna::routes.

/// `Fauna::routes` over patches on a world of four chunks (a quarter is one): ground at 4, a
/// pond in chunk 0 whose water rises, a cave roofed at 10 in chunk 1. Rounds:
/// 1. a pocket dug under the ground at `y = 1` (a new support face below every pond face, so
///    the water read's face numbering shifts; no lineage's graph moves) and water added;
/// 2. a cell hung under the cave roof (moves the graphs of the lineages whose headroom reaches
///    it, keeps the others) with a second pocket in its chunk, and water added;
/// 3. the hung cell removed, with a lineage that skipped round 2 asking;
/// 4. a batch past the limit: rebuilt whole.
///
/// After every ask the live graph is the oracle's with the water (the monolithic terrain
/// graph less the nodes its water test refuses, `RouteTerrain::wadeable`); the stats count
/// one patch per terrain change with the plan's chunks, the kept lineages (those whose oracle
/// terrain graph did not move since they last asked), and the whole builds; a graph that did
/// not change is the same `Arc`. Catches a kept lineage left bound to the old water read (its
/// deep nodes read off shifted faces), one kept whose graph moved, a patch per asking lineage,
/// and kept graphs not counted.
#[test]
fn routes_patch_once_per_change_and_keep_unmoved_lineages_on_new_water() {
    let (w, d, h, g) = (64u32, 64u32, 16u32, 4u32);
    let mut world = empty(w, d, h, 21);
    for z in 0..d {
        for x in 0..w {
            for y in 0..=g {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    // The pond basin, floor 2, in chunk 0.
    for z in 6..18 {
        for x in 6..18 {
            for y in 3..=g {
                set(&mut world, x, y, z, Material::Air);
            }
        }
    }
    // The cave: roof at 10 over x 40..56, z 8..24, corner pillars.
    for z in 8..24 {
        for x in 40..56 {
            set(&mut world, x, 10, z, Material::Rock);
        }
    }
    for (x, z) in [(40, 8), (55, 8), (40, 23), (55, 23)] {
        for y in g + 1..10 {
            set(&mut world, x, y, z, Material::Rock);
        }
    }
    let add_water = |world: &mut World, layer: u32| {
        for z in 6..18 {
            for x in 6..18 {
                world.apply(WorldCommand::AddWater { x: i64::from(x), y: layer, z, volume_m3: V * V * V });
            }
        }
        world.step_with(1);
    };
    add_water(&mut world, 3);
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    // Room of at least two and a disc wider than a column: none stands in a one-cell pocket.
    let asking = [Founder::Capgnawer, Founder::Browser, Founder::Lanternjaw, Founder::Chorister];
    for f in asking {
        let b = c.founder(f).adult_body();
        assert!(b.headroom_voxels(V) >= 2 && b.footprint_radius() > V / 2.0, "fixture: {f:?} cannot stand in a pocket");
    }
    let (clear, line) = (c.route_clearance_m, c.route_line_clearance_m);
    let reach = lineages(&c, &asking).iter().map(spec_reach).max().expect("lineages");
    let mut fauna = Fauna::new(c.clone());
    // Per lineage: the oracle terrain graph and live graph at its last ask, and the Arc.
    let mut last: Vec<Option<(RouteGraph, RouteGraph, Arc<RouteGraph>)>> = (0..Founder::COUNT).map(|_| None).collect();
    // `keeps`: whether the terrain change was patched (a whole build keeps no lineage).
    // Returns the lineages kept, the terrain graphs built, and the nodes the water refused.
    let mut ask = |fauna: &mut Fauna, world: &World, who: &[Founder], keeps: bool, what: &str| -> (u64, u64, usize) {
        fauna.tick += 1;
        let view = world.view();
        let kept0 = fauna.route_stats().terrain_kept;
        let builds0 = fauna.route_stats().terrain_builds;
        let mut want_kept = 0;
        let mut dropped = 0;
        for &f in who {
            let phys = c.founder(f);
            let got = fauna.routes(&view, f);
            let oracle = RouteTerrain::oracle_for_walking(&view, phys, clear, line);
            let mut keep = Vec::new();
            oracle.wadeable(&view, &mut keep);
            let live = oracle.graph(&keep);
            same(&got, &live, &format!("{what}: {f:?}'s live graph against the oracle with water"));
            let terrain = oracle.whole();
            dropped += terrain.node_count() - live.node_count();
            if let Some((t0, l0, arc)) = &last[f.index()] {
                want_kept += u64::from(keeps && t0.differs_from(&terrain).is_none());
                if l0.differs_from(&live).is_none() {
                    assert!(Arc::ptr_eq(arc, &got), "{what}: {f:?}'s graph did not change, so its Arc is the same");
                }
            }
            last[f.index()] = Some((terrain, live, got));
        }
        let kept = fauna.route_stats().terrain_kept - kept0;
        assert_eq!(kept, want_kept, "{what}: lineages kept are those whose terrain graph did not move");
        (kept, fauna.route_stats().terrain_builds - builds0, dropped)
    };
    let stats = |fauna: &Fauna| {
        let s = fauna.route_stats();
        (s.l0_patches, s.l0_patch_chunks, s.l0_builds)
    };
    ask(&mut fauna, &world, &asking, false, "first");
    assert_eq!(stats(&fauna), (0, 0, 1), "the first ask builds the L0 whole once");
    assert_eq!(fauna.route_l0.as_ref().expect("an L0").l0.chunk_count() / GLOBAL_FRACTION_DENOM, 1, "fixture: a quarter of the chunks is one");

    // 1. A pocket under the ground in chunk 3, water up a layer.
    set(&mut world, 48, 1, 48, Material::Air);
    add_water(&mut world, 4);
    let (kept, built, dropped) = ask(&mut fauna, &world, &asking, true, "round 1");
    assert_eq!((kept, built), (asking.len() as u64, 0), "round 1: no lineage's graph moved, all kept");
    assert!(dropped > 0, "fixture: the pond refuses some lineage's nodes");
    let chunks1 = spec_dirty(&[(48, 48)], reach, w, d).len() as u64;
    assert_eq!(stats(&fauna), (1, chunks1, 1), "round 1: one patch of the plan's chunks");

    // 2. A cell hung under the roof (layer 8: the roof's 10, a gap at 9) and a pocket in its
    // chunk; Browser does not ask.
    set(&mut world, 48, 8, 16, Material::Rock);
    set(&mut world, 36, 1, 28, Material::Air);
    add_water(&mut world, 4);
    let round2: Vec<Founder> = asking.iter().copied().filter(|&f| f != Founder::Browser).collect();
    let (kept, built, _) = ask(&mut fauna, &world, &round2, true, "round 2");
    assert!(kept > 0 && built > 0, "fixture: round 2 keeps some lineages and moves others (kept {kept}, built {built})");
    let chunks2 = spec_dirty(&[(48, 16), (36, 28)], reach, w, d).len() as u64;
    assert_eq!(stats(&fauna), (2, chunks1 + chunks2, 1), "round 2: one patch for the change, however many ask");

    // 3. The hung cell removed; Browser asks after two patches.
    set(&mut world, 48, 8, 16, Material::Air);
    ask(&mut fauna, &world, &asking, true, "round 3");
    let chunks3 = spec_dirty(&[(48, 16)], reach, w, d).len() as u64;
    assert_eq!(stats(&fauna), (3, chunks1 + chunks2 + chunks3, 1), "round 3: one more patch");

    // 4. Pockets in two chunks: past the limit, built whole; nothing kept.
    for (x, z) in [(16, 48), (52, 52)] {
        set(&mut world, x, 1, z, Material::Air);
    }
    let (kept, _, _) = ask(&mut fauna, &world, &asking, false, "round 4");
    assert_eq!(kept, 0, "round 4: no lineage keeps its graph across a whole build");
    assert_eq!(stats(&fauna).2, 2, "round 4: a second whole build");
    assert_eq!(stats(&fauna).0, 3, "round 4: no patch");
}
