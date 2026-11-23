//! **PATH-S0: the route graph's canonical form** (design/pathfinding-plan-2026-10-18.md §7,
//! §8.1-8.2, §9 S0), tested apart from the implementation.
//!
//! - A component's id is the key of its lowest `(y, x, z)` face, ordered as `(y, x, z)`.
//! - Its x extent is the minimal arc of the ring covering its columns, `EXTENT_WIDE` from half
//!   the ring on; `island` answers as before on every component.
//! - Every pick among equal candidates goes to the lower face key, so a graph numbered another
//!   way (a chunked build) gives the same answers, face for face.
//! - Each row's entries come in the order §8.2 defines from Sites alone.
//! - `differs_from` sees a changed id, a changed extent and a reordered row.
//!
//! Expected values are hand-computed or invariants (renumbered builds against the build, the
//! pre-S0 rules against the canonical ones); nothing tuned is pinned. Randomness is seeded.

use rustc_hash::FxHashMap;

use super::*;
use crate::{Activity, FaunaConfig, Founder};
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
    /// A random permutation of `0..n`.
    fn perm(&mut self, n: usize) -> Vec<usize> {
        let mut p: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            p.swap(i, self.below(i as u64 + 1) as usize);
        }
        p
    }
}

fn s(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

// ---------------------------------------------------------------------------------------
// Hand-built graphs.

/// A graph on `faces` with `edges` (pushed into both ends' rows in the order given).
fn hand(faces: &[Site], edges: &[(usize, usize)], width: u32, depth: u32, climb: u32) -> RawGraph {
    let mut rows = vec![Vec::new(); faces.len()];
    for &(a, b) in edges {
        rows[a].push(b);
        rows[b].push(a);
    }
    RawGraph {
        faces: faces.to_vec(),
        index: NodeIndex::of_faces(width, depth, faces),
        adj: Csr::from_lists(rows),
        lines: None,
        gait: Default::default(),
        climb,
        width,
        depth,
        wrap_z: false,
        voxel_m: V,
    }
}

fn rows_of(csr: &Csr, n: usize) -> Vec<Vec<usize>> {
    (0..n).map(|i| csr[i].to_vec()).collect()
}

/// `raw` with old node `i` numbered `perm[i]`, each row's entries renumbered and, when
/// `scramble` is given, shuffled.
fn renumbered(raw: &RawGraph, perm: &[usize], mut scramble: Option<&mut Rng>) -> RawGraph {
    let n = raw.faces.len();
    let mut faces = vec![s(0, 0, 0); n];
    for i in 0..n {
        faces[perm[i]] = raw.faces[i];
    }
    let mut move_rows = |csr: &Csr| {
        let mut rows = vec![Vec::new(); n];
        for i in 0..n {
            let mut row: Vec<usize> = csr[i].iter().map(|&j| perm[j]).collect();
            if let Some(rng) = scramble.as_deref_mut() {
                for k in (1..row.len()).rev() {
                    row.swap(k, rng.below(k as u64 + 1) as usize);
                }
            }
            rows[perm[i]] = row;
        }
        Csr::from_lists(rows)
    };
    let adj = move_rows(&raw.adj);
    let lines = raw.lines.as_ref().map(&mut move_rows);
    RawGraph {
        index: NodeIndex::of_faces(raw.width, raw.depth, &faces),
        faces,
        adj,
        lines,
        gait: raw.gait,
        climb: raw.climb,
        width: raw.width,
        depth: raw.depth,
        wrap_z: raw.wrap_z,
        voxel_m: raw.voxel_m,
    }
}

/// Numberings to try on a hand graph of `n` nodes: as given, reversed, rotated, and random.
fn numberings(n: usize, rng: &mut Rng) -> Vec<Vec<usize>> {
    let mut out = vec![(0..n).collect::<Vec<_>>(), (0..n).rev().collect(), (0..n).map(|i| (i + n / 2 + 1) % n).collect()];
    for _ in 0..4 {
        out.push(rng.perm(n));
    }
    out
}

// ---------------------------------------------------------------------------------------
// ComponentId and site_key.

/// Bug caught: a packing that overlaps fields or orders them other than `(y, x, z)` (e.g.
/// `x` major, or `z` spilling into `x`), which would reorder habitat's maps keyed by id.
#[test]
fn component_id_orders_as_y_x_z() {
    let top = (1u32 << 21) - 1;
    let edge = [0, 1, 2, 1 << 20, top - 1, top];
    let mut rng = Rng(0x5100_0001);
    let pick = |rng: &mut Rng| if rng.below(2) == 0 { edge[rng.below(edge.len() as u64) as usize] } else { rng.below(u64::from(top) + 1) as u32 };
    let mut sites: Vec<Site> = Vec::new();
    for _ in 0..400 {
        sites.push(s(pick(&mut rng), pick(&mut rng), pick(&mut rng)));
    }
    // Hand pairs that a wrong field order or overlap gets wrong.
    sites.extend([s(top, 0, top), s(0, 1, 0), s(1, 0, 0), s(0, 0, top), s(0, 0, 1), s(top, top, top), s(0, 0, 0)]);
    for a in &sites {
        for b in sites.iter().step_by(7) {
            let want = (a.y, a.x, a.z).cmp(&(b.y, b.x, b.z));
            assert_eq!(ComponentId::of_lowest(*a).cmp(&ComponentId::of_lowest(*b)), want, "{a:?} vs {b:?}");
            assert_eq!(site_key(*a).cmp(&site_key(*b)), want, "key {a:?} vs {b:?}");
        }
    }
    // The y-major cases by hand.
    assert!(ComponentId::of_lowest(s(top, 0, top)) < ComponentId::of_lowest(s(0, 1, 0)));
    assert!(ComponentId::of_lowest(s(0, 0, top)) < ComponentId::of_lowest(s(1, 0, 0)));
    assert_ne!(ComponentId::of_lowest(s(top, top, top)).label(), usize::MAX, "a label is never the maps' sentinel");
}

// ---------------------------------------------------------------------------------------
// Extents and island.

/// Bug caught: an arc measured as `max - min` of the raw columns (wrong across the seam), or
/// off by one at a single column or the whole ring.
#[test]
fn covering_arc_by_hand() {
    assert_eq!(covering_arc(&mut [], 20), 0);
    assert_eq!(covering_arc(&mut [7], 20), 0);
    assert_eq!(covering_arc(&mut [7, 7, 7], 20), 0);
    assert_eq!(covering_arc(&mut [3, 4, 5], 20), 2);
    assert_eq!(covering_arc(&mut [19, 0, 1], 20), 2, "across the seam");
    assert_eq!(covering_arc(&mut [1, 17, 18, 0, 19, 2], 20), 5, "across the seam, unsorted");
    assert_eq!(covering_arc(&mut [0, 10], 20), 10);
    assert_eq!(covering_arc(&mut [0, 5, 10, 15], 20), 15);
    assert_eq!(covering_arc(&mut (0..20).collect::<Vec<_>>(), 20), 19, "the whole ring");
    assert_eq!(covering_arc(&mut (0..20).rev().chain(0..20).collect::<Vec<_>>(), 20), 19);
    assert_eq!(covering_arc(&mut [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 21), 10);
}

/// The pre-S0 `island` on a component of unwrapped x span `old_x` (its walk's `max - min`)
/// and z span `ez`, for `side` up to half the ring: `old_x < side && ez < side`.
fn old_island_narrow(old_x: u32, ez: u32, side: u32) -> bool {
    old_x < side && ez < side
}

/// Bug caught: a component exactly half the ring, just under it, across the seam, or round
/// the whole ring measured or stored wrong, `island` answering otherwise than before on it,
/// or either depending on which node the components' walk starts from.
#[test]
fn extents_and_island_on_hand_components() {
    const W: u32 = 20;
    let mut faces: Vec<Site> = Vec::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    // Push a chain of faces at layer 1 along `cols` on row `z`, joined in order; returns their nodes.
    let chain = |faces: &mut Vec<Site>, edges: &mut Vec<(usize, usize)>, z: u32, cols: &[u32]| -> Vec<usize> {
        let first = faces.len();
        for (k, &x) in cols.iter().enumerate() {
            faces.push(s(x, 1, z));
            if k > 0 {
                edges.push((first + k - 1, first + k));
            }
        }
        (first..faces.len()).collect()
    };
    // K1: columns 3..=13 (eleven columns, arc 10 = W/2): wide.
    let k1 = chain(&mut faces, &mut edges, 0, &(3..=13).collect::<Vec<_>>());
    // K2: columns 3..=12 (arc 9, just under half).
    let k2 = chain(&mut faces, &mut edges, 1, &(3..=12).collect::<Vec<_>>());
    // K3: across the seam, 17..=19, 0..=2 on row 2 (arc 5), and (0, 3) over (0, 2): z span 1.
    let k3 = chain(&mut faces, &mut edges, 2, &[17, 18, 19, 0, 1, 2]);
    faces.push(s(0, 1, 3));
    edges.push((k3[3], faces.len() - 1));
    // K4: the whole ring on row 4, a cycle (19 joined to 0).
    let k4 = chain(&mut faces, &mut edges, 4, &(0..W).collect::<Vec<_>>());
    edges.push((k4[0], k4[W as usize - 1]));
    // K5: every column on row 5, an open chain (no seam edge).
    let k5 = chain(&mut faces, &mut edges, 5, &(0..W).collect::<Vec<_>>());
    // K6: one face.
    let k6 = chain(&mut faces, &mut edges, 6, &[9]);
    // The faces in key order, as a build numbers them.
    let mut sorted = faces.clone();
    sorted.sort_unstable_by_key(|f| site_key(*f));
    let order: Vec<usize> = faces.iter().map(|f| sorted.binary_search_by_key(&site_key(*f), |g| site_key(*g)).unwrap()).collect();
    let base = renumbered(&hand(&faces, &edges, W, 8, 1), &order, None);

    // (members, lowest face, size, stored extent, pre-S0 unwrapped x span, z span) by hand.
    let wide = EXTENT_WIDE;
    let cases: [(&str, &[usize], Site, usize, (u32, u32), u32); 6] = [
        ("half the ring", &k1, s(3, 1, 0), 11, (wide, 0), 10),
        ("just under half", &k2, s(3, 1, 1), 10, (9, 0), 9),
        ("across the seam", &k3, s(0, 1, 2), 7, (5, 1), 5),
        ("whole ring, cycle", &k4, s(0, 1, 4), 20, (wide, 0), 19),
        ("whole ring, chain", &k5, s(0, 1, 5), 20, (wide, 0), 19),
        ("one face", &k6, s(9, 1, 6), 1, (0, 0), 0),
    ];
    let mut rng = Rng(0x5100_0002);
    for perm in numberings(faces.len(), &mut rng) {
        let g = RouteGraph::from_raw(renumbered(&base, &perm, Some(&mut rng)));
        assert_eq!(g.sizes().len(), cases.len());
        for &(name, members, lowest, size, extent, old_x) in &cases {
            let id = ComponentId::of_lowest(lowest);
            for &m in members {
                assert_eq!(g.component_of(faces[m]), Some(id), "{name}: id");
            }
            assert_eq!(g.sizes()[&id], size, "{name}: size");
            assert_eq!(g.extents()[&id], extent, "{name}: extent");
            // `island` against the pre-S0 rule up to half the ring; past it both take the
            // walk, whose answer is: the wrapped x span about the start node (at most the
            // span covering arc, the whole ring reading W - 1) and the z span under `side`.
            let i = g.face(faces[members[0]]).unwrap();
            for side in 1..=W {
                let want = if side * 2 <= W {
                    old_island_narrow(old_x, extent.1, side)
                } else {
                    old_x.min(W - 1) < side && extent.1 < side
                };
                assert_eq!(g.island(i, side), want, "{name}: island side {side}");
            }
        }
    }

    // An odd ring: arc 10 of 21 is under half (stored), arc 11 is not (wide).
    let mut faces: Vec<Site> = Vec::new();
    let mut edges = Vec::new();
    chain(&mut faces, &mut edges, 0, &(0..=10).collect::<Vec<_>>());
    chain(&mut faces, &mut edges, 1, &(0..=11).collect::<Vec<_>>());
    let g = RouteGraph::from_raw(hand(&faces, &edges, 21, 2, 1));
    assert_eq!(g.extents()[&ComponentId::of_lowest(s(0, 1, 0))], (10, 0));
    assert_eq!(g.extents()[&ComponentId::of_lowest(s(0, 1, 1))], (EXTENT_WIDE, 0));
    let i = g.face(s(0, 1, 0)).unwrap();
    assert!(!g.island(i, 10), "arc 10 does not fit in 10");
    assert!(g.island(i, 11), "arc 10 fits in 11 (the walk, past half of 21)");
}

// ---------------------------------------------------------------------------------------
// Tie-breaks on hand-built equal-cost ties.

/// Bug caught: `next_toward` or `path` breaking a tie by node index (or by a key ordered
/// other than `(y, x, z)`), so a graph numbered another way routes differently.
#[test]
fn route_ties_go_to_the_lower_key_under_any_numbering() {
    // Diamonds A - {B, C} - G, both ways two steps long.
    // 1: B and C on one layer; C at x 0 is lower than B at x 1 although its z is higher.
    // 2: B on layer 1 is lower than C on layer 2 although its x is higher.
    let diamonds = [
        ([s(0, 1, 0), s(1, 1, 0), s(0, 1, 1), s(1, 1, 1)], 2usize),
        ([s(0, 1, 0), s(1, 1, 0), s(0, 2, 1), s(1, 1, 1)], 1usize),
    ];
    let mut rng = Rng(0x5100_0003);
    for (faces, winner) in diamonds {
        let (a, g_) = (faces[0], faces[3]);
        let raw = hand(&faces, &[(0, 1), (0, 2), (1, 3), (2, 3)], 12, 6, 1);
        for perm in numberings(4, &mut rng) {
            let g = RouteGraph::from_raw(renumbered(&raw, &perm, Some(&mut rng)));
            let (ia, ig) = (g.face(a).unwrap(), g.face(g_).unwrap());
            let field = g.distances(ig, u32::MAX);
            assert_eq!(g.next_toward(&field, ia).map(|j| g.faces[j]), Some(faces[winner]), "next_toward, numbering {perm:?}");
            let path: Vec<Site> = g.path(ia, ig, 10).expect("a route").iter().map(|&j| g.faces[j]).collect();
            assert_eq!(path, vec![a, faces[winner], g_], "path, numbering {perm:?}");
        }
    }
}

/// Bug caught: `node_near` / `node_near_where` breaking an equal-distance tie by node index
/// (or by a key ordered other than `(y, x, z)`).
#[test]
fn nearest_node_ties_go_to_the_lower_key_under_any_numbering() {
    let mut rng = Rng(0x5100_0004);
    // 1: off-node site (1, 1, 0), probed at its column's centre: (0, 2, 0) and (2, 1, 0) are
    //    one voxel away each; (2, 1, 0) is lower (layer 1).
    // 2: off-node site (0, 1, 0), probed at the corner (1, 1) voxels: (0, 1, 1) and (1, 1, 0)
    //    are equally far; (0, 1, 1) is lower (x 0).
    let cases = [
        (vec![s(0, 2, 0), s(2, 1, 0), s(5, 1, 3)], s(1, 1, 0), (1.5 * V, 0.5 * V), s(2, 1, 0)),
        (vec![s(1, 1, 0), s(0, 1, 1), s(5, 1, 3)], s(0, 1, 0), (V, V), s(0, 1, 1)),
    ];
    for (faces, site, xz, want) in cases {
        let raw = hand(&faces, &[], 12, 6, 1);
        for perm in numberings(faces.len(), &mut rng) {
            let g = RouteGraph::from_raw(renumbered(&raw, &perm, None));
            assert_eq!(g.node_near(site, xz, 2).map(|j| g.faces[j]), Some(want), "node_near, numbering {perm:?}");
            assert_eq!(
                g.node_near_where(site, xz, 2, |f| f.z == 0 || f == want).map(|j| g.faces[j]),
                Some(want),
                "node_near_where, numbering {perm:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------
// Row order (§8.2).

/// Bug caught: a row key that names the wrong pushing end, the wrong direction across the
/// seam, or the wrong climb direction.
#[test]
fn row_entry_key_by_hand() {
    let w = 10;
    let k = site_key;
    // Step band: p is the end with the other as its +x (dir 0) or +z (dir 1) neighbour.
    assert_eq!(row_entry_key(s(5, 3, 2), s(6, 4, 2), w, false), (k(s(5, 3, 2)), 0, 4));
    assert_eq!(row_entry_key(s(6, 4, 2), s(5, 3, 2), w, false), (k(s(5, 3, 2)), 0, 4));
    assert_eq!(row_entry_key(s(5, 3, 2), s(5, 2, 3), w, false), (k(s(5, 3, 2)), 1, 2));
    assert_eq!(row_entry_key(s(5, 3, 2), s(5, 3, 1), w, false), (k(s(5, 3, 1)), 1, 3));
    // Across the seam column 9's +x neighbour is column 0.
    assert_eq!(row_entry_key(s(0, 3, 2), s(9, 3, 2), w, false), (k(s(9, 3, 2)), 0, 3));
    assert_eq!(row_entry_key(s(9, 3, 2), s(0, 5, 2), w, false), (k(s(9, 3, 2)), 0, 5));
    // Climb band: p is the foot; dir indexes +x, -x, +z, -z toward the top.
    assert_eq!(row_entry_key(s(5, 3, 2), s(6, 9, 2), w, true), (k(s(5, 3, 2)), 0, 0));
    assert_eq!(row_entry_key(s(4, 9, 2), s(5, 3, 2), w, true), (k(s(5, 3, 2)), 1, 0));
    assert_eq!(row_entry_key(s(5, 3, 2), s(5, 9, 3), w, true), (k(s(5, 3, 2)), 2, 0));
    assert_eq!(row_entry_key(s(5, 9, 1), s(5, 3, 2), w, true), (k(s(5, 3, 2)), 3, 0));
    assert_eq!(row_entry_key(s(9, 3, 2), s(0, 9, 2), w, true), (k(s(9, 3, 2)), 0, 0), "a climb across the seam is +x");
    assert_eq!(row_entry_key(s(0, 3, 2), s(9, 9, 2), w, true), (k(s(0, 3, 2)), 1, 0), "and back is -x");
}

/// Node `i`'s row re-derived from Sites alone: step entries (a neighbouring column within
/// the step) by [`row_entry_key`], then climb entries by theirs.
fn canonical_row(g_faces: &[Site], me: Site, row: &[usize], width: u32, climb: u32) -> Vec<usize> {
    let is_step = |n: Site| n.y.abs_diff(me.y) <= climb;
    let mut row = row.to_vec();
    row.sort_by_key(|&j| {
        let step = is_step(g_faces[j]);
        (!step, row_entry_key(me, g_faces[j], width, !step))
    });
    row
}

/// `raw` renumbered in key order with every row (and line row) re-derived from Sites
/// ([`canonical_row`]): what a build numbering its nodes any way reproduces of today's.
fn canonicalised(raw: &RawGraph) -> RawGraph {
    let n = raw.faces.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_unstable_by_key(|&i| site_key(raw.faces[i]));
    let mut to = vec![0usize; n];
    for (new, &old) in order.iter().enumerate() {
        to[old] = new;
    }
    let tidy = renumbered(raw, &to, None);
    let resort = |csr: &Csr| {
        Csr::from_lists((0..n).map(|i| canonical_row(&tidy.faces, tidy.faces[i], &csr[i], raw.width, raw.climb)).collect())
    };
    let adj = resort(&tidy.adj);
    let lines = tidy.lines.as_ref().map(resort);
    RawGraph { adj, lines, ..tidy }
}

// ---------------------------------------------------------------------------------------
// Fixture worlds.

fn set(world: &mut World, x: u32, y: u32, z: u32, material: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material });
}

/// Rolling ground with a tall mesa across the ring's seam (a climber's walls, a component
/// across the seam), shelves, a wall, a roofed ledge over the floor (a cave) and a pond with
/// water in it.
fn world(seed: u64, w: u32, d: u32) -> World {
    let h = 40;
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66);
    let mut world = World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: V, seed, ..VoxelConfig::default() });
    let mut top: Vec<u32> = (0..w * d).map(|_| 3 + u32::from(rng.below(4) == 0)).collect();
    let raise = |top: &mut Vec<u32>, x0: u32, z0: u32, sw: u32, sd: u32, rise: u32| {
        for z in z0..(z0 + sd).min(d) {
            for x in x0..x0 + sw {
                top[(z * w + x % w) as usize] += rise;
            }
        }
    };
    // The mesa: 8 to 11 voxels up, straddling the seam.
    let (mw, md) = (8 + rng.below(4) as u32, 6 + rng.below(4) as u32);
    raise(&mut top, w - mw / 2, 2 + rng.below(u64::from(d / 3)) as u32, mw, md, 8 + rng.below(4) as u32);
    for _ in 0..3 {
        let (sx, sz) = (rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32);
        raise(&mut top, sx, sz, 3 + rng.below(12) as u32, 3 + rng.below(8) as u32, 1 + rng.below(6) as u32);
    }
    let (px, pz) = (w / 3 + rng.below(u64::from(w / 4)) as u32, 2 + rng.below(u64::from(d - 12)) as u32);
    for z in pz..pz + 8 {
        for x in px..px + 10 {
            top[(z * w + x % w) as usize] = 1;
        }
    }
    for z in 0..d {
        for x in 0..w {
            for y in 0..=top[(z * w + x) as usize] {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    let wx = (px + 12 + rng.below(6) as u32) % w;
    for z in 0..d / 2 + rng.below(u64::from(d / 3)) as u32 {
        for y in 1..12 {
            set(&mut world, wx, y, z, Material::Rock);
        }
    }
    let (lx, lz) = ((wx + 4) % w, rng.below(u64::from(d - 6)) as u32);
    for z in lz..lz + 5 {
        for x in lx..lx + 6 {
            set(&mut world, x % w, 10, z, Material::Rock);
        }
    }
    let cell = V.powi(3);
    for z in pz + 1..pz + 7 {
        for x in px + 1..px + 9 {
            world.apply(WorldCommand::AddWater { x: i64::from(x % w), y: 2, z, volume_m3: cell });
            if x < px + 5 {
                world.apply(WorldCommand::AddWater { x: i64::from(x % w), y: 3, z, volume_m3: 0.5 * cell });
            }
        }
    }
    world
}

/// A raised block with a square pit in it: the pit's floor faces meet walls on two sides at
/// its corners, so a climber's foot there pushes two climb entries into its own row, whose
/// order only the climb band's direction decides.
fn pit_world() -> World {
    let (w, d, h) = (40, 24, 40);
    let mut world = World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: V, seed: 7, ..VoxelConfig::default() });
    for z in 0..d {
        for x in 0..w {
            let block = (6..22).contains(&x) && (4..20).contains(&z);
            let pit = (10..18).contains(&x) && (8..16).contains(&z);
            let top = if block && !pit { 11 } else { 3 };
            for y in 0..=top {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    world
}

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c
}

/// The fixture worlds: odd and even rings, neither a multiple of 32.
const FIXTURES: [(u64, u32, u32); 4] = [(1, 56, 30), (2, 37, 24), (3, 56, 30), (4, 45, 26)];

fn walking_raw(cfg: &FaunaConfig, view: &VoxelView<'_>, f: Founder) -> RawGraph {
    let phys = cfg.founder(f);
    RouteGraph::raw(view, phys, cfg.route_clearance_m, cfg.route_line_clearance_m, phys.wade_depth_m(&phys.adult_body()), cfg.life.wall_friction)
}

/// Node `j` of `b` on node `i`'s face of `a`.
fn same_face(a: &RouteGraph, b: &RouteGraph, i: Option<usize>) -> Option<Site> {
    let f = i.map(|i| a.faces[i]);
    assert!(f.is_none_or(|f| b.face(f).is_some()));
    f
}

/// Bug caught: any id, size, extent or consumer answer that depends on node numbering or row
/// order — what a chunked build would change — and rows not in the order §8.2 derives from
/// Sites (both bands, line rows too).
#[test]
fn renumbered_builds_answer_face_for_face() {
    let cfg = config();
    let mut rng = Rng(0x5100_0005);
    let (mut climb_entries, mut double_feet, mut line_rows, mut graphs) = (0usize, 0usize, 0usize, 0usize);
    let mut worlds: Vec<(String, World)> = FIXTURES.iter().map(|&(seed, w, d)| (format!("seed {seed} {w}x{d}"), world(seed, w, d))).collect();
    worlds.push(("pit".into(), pit_world()));
    for (name, world) in &worlds {
        let view = world.view();
        let (w, d) = (view.config.width, view.config.depth);
        for f in Founder::ALL {
            let label = format!("{name} {f:?}");
            let raw = walking_raw(&cfg, &view, f);
            let base = RouteGraph::from_raw(raw.clone());
            if let Some(why) = base.differs_from(&cfg.walking_graph(&view, cfg.founder(f))) {
                panic!("{label}: the fixture's raw graph is not the walking graph: {why}");
            }
            let n = raw.faces.len();
            if n < 2 {
                continue;
            }
            graphs += 1;
            // Feet with two climbs or more: rows whose climb band holds entries of one `p`.
            double_feet += (0..n).filter(|&i| raw.adj[i].iter().filter(|&&j| raw.faces[j].y > raw.faces[i].y + raw.climb).count() >= 2).count();
            climb_entries += (0..n).map(|i| raw.adj[i].iter().filter(|&&j| raw.faces[j].y.abs_diff(raw.faces[i].y) > raw.climb).count()).sum::<usize>();
            line_rows += usize::from(raw.lines.is_some());

            // Rows re-derived from Sites are the built rows; the graph so rebuilt is the same.
            let canon = canonicalised(&raw);
            assert_eq!(rows_of(&canon.adj, n), rows_of(&raw.adj, n), "{label}: rows by row_entry_key");
            assert_eq!(canon.lines.as_ref().map(|l| rows_of(l, n)), raw.lines.as_ref().map(|l| rows_of(l, n)), "{label}: line rows");

            // A build numbering the nodes at random, rows shuffled.
            let perm = rng.perm(n);
            let shuffled = renumbered(&raw, &perm, Some(&mut rng));
            let p = RouteGraph::from_raw(shuffled.clone());
            assert!(p.differs_from(&base).is_some(), "{label}: differs_from sees the numbering");
            let canon = canonicalised(&shuffled);
            assert_eq!(rows_of(&canon.adj, n), rows_of(&raw.adj, n), "{label}: shuffled rows re-sorted");
            assert_eq!(canon.lines.as_ref().map(|l| rows_of(l, n)), raw.lines.as_ref().map(|l| rows_of(l, n)), "{label}: shuffled line rows re-sorted");
            if let Some(why) = RouteGraph::from_raw(canon).differs_from(&base) {
                panic!("{label}: the shuffled build, re-sorted, is not the build: {why}");
            }

            // Ids, sizes and extents.
            assert_eq!(p.sizes(), base.sizes(), "{label}: sizes");
            assert_eq!(p.extents(), base.extents(), "{label}: extents");
            for (i, face) in base.faces.iter().enumerate() {
                assert_eq!(p.component_of(*face), Some(base.components[i]), "{label}: id at {face:?}");
            }

            // Consumer answers, face for face, over random probes.
            let at = |g: &RouteGraph, f: Site| g.face(f).unwrap();
            for _ in 0..40 {
                let i = rng.below(n as u64) as usize;
                let side = 1 + rng.below(u64::from(w)) as u32;
                assert_eq!(p.island(at(&p, base.faces[i]), side), base.island(i, side), "{label}: island");
            }
            for _ in 0..12 {
                let goal = base.faces[rng.below(n as u64) as usize];
                let bound = if rng.below(3) == 0 { u32::MAX } else { 1 + rng.below(40) as u32 };
                let fb = base.distances(at(&base, goal), bound);
                let fp = p.distances(at(&p, goal), bound);
                let by_face = |g: &RouteGraph, m: &FxHashMap<usize, u32>| m.iter().map(|(&j, &d)| (g.faces[j], d)).collect::<FxHashMap<Site, u32>>();
                assert_eq!(by_face(&base, &fb), by_face(&p, &fp), "{label}: distances");
                for &i in fb.keys() {
                    assert_eq!(
                        same_face(&base, &p, base.next_toward(&fb, i)),
                        same_face(&p, &base, p.next_toward(&fp, at(&p, base.faces[i]))),
                        "{label}: next_toward from {:?}",
                        base.faces[i]
                    );
                }
            }
            for _ in 0..20 {
                let (a, b) = (base.faces[rng.below(n as u64) as usize], base.faces[rng.below(n as u64) as usize]);
                let bound = if rng.below(4) == 0 { u32::MAX } else { 5 + rng.below(60) as u32 };
                let pb = base.path(at(&base, a), at(&base, b), bound).map(|v| v.iter().map(|&j| base.faces[j]).collect::<Vec<_>>());
                let pp = p.path(at(&p, a), at(&p, b), bound).map(|v| v.iter().map(|&j| p.faces[j]).collect::<Vec<_>>());
                assert_eq!(pb, pp, "{label}: path {a:?} to {b:?}");
            }
            for _ in 0..80 {
                let near = base.faces[rng.below(n as u64) as usize];
                let site = s((near.x + rng.below(7) as u32 + w - 3) % w, (near.y + rng.below(5) as u32).saturating_sub(2), (near.z + rng.below(7) as u32).saturating_sub(3).min(d - 1));
                let centre = ((f64::from(site.x) + 0.5) * V, (f64::from(site.z) + 0.5) * V);
                let xz = if rng.below(2) == 0 { centre } else { (centre.0 + (rng.below(9) as f64 - 4.0) * V / 4.0, centre.1 + (rng.below(9) as f64 - 4.0) * V / 4.0) };
                let radius = rng.below(5) as u32;
                let parity = rng.below(2) as u32;
                assert_eq!(same_face(&base, &p, base.node_near(site, xz, radius)), same_face(&p, &base, p.node_near(site, xz, radius)), "{label}: node_near {site:?}");
                let keep = |f: Site| f.y % 2 == parity;
                assert_eq!(
                    same_face(&base, &p, base.node_near_where(site, xz, radius, keep)),
                    same_face(&p, &base, p.node_near_where(site, xz, radius, keep)),
                    "{label}: node_near_where {site:?}"
                );
            }
        }
    }
    assert!(graphs > 0 && climb_entries > 0, "the fixtures exercise the climb band ({climb_entries} climb entries)");
    assert!(double_feet > 0, "the fixtures order two climbs from one foot");
    assert!(line_rows > 0, "the fixtures exercise line rows");
}

// ---------------------------------------------------------------------------------------
// Before and after: the pre-S0 rules (main before PATH-S0) as the oracle.

/// The pre-S0 components: ids are the walk's first node's index, x unwrapped along the walk.
fn old_components(g: &RouteGraph) -> (Vec<usize>, FxHashMap<usize, (u32, u32)>, FxHashMap<usize, usize>) {
    let w = i64::from(g.width);
    let n = g.faces.len();
    let mut comp = vec![usize::MAX; n];
    let mut ux = vec![0i64; n];
    let (mut ext, mut sizes) = (FxHashMap::default(), FxHashMap::default());
    let mut stack = Vec::new();
    for s0 in 0..n {
        if comp[s0] != usize::MAX {
            continue;
        }
        comp[s0] = s0;
        ux[s0] = i64::from(g.faces[s0].x);
        let (mut x0, mut x1, mut z0, mut z1) = (ux[s0], ux[s0], g.faces[s0].z, g.faces[s0].z);
        let mut size = 1;
        stack.push(s0);
        while let Some(i) = stack.pop() {
            for &j in &g.adj[i] {
                if comp[j] == usize::MAX {
                    comp[j] = s0;
                    let dd = (i64::from(g.faces[j].x) - i64::from(g.faces[i].x)).rem_euclid(w);
                    ux[j] = ux[i] + if dd > w / 2 { dd - w } else { dd };
                    (x0, x1) = (x0.min(ux[j]), x1.max(ux[j]));
                    (z0, z1) = (z0.min(g.faces[j].z), z1.max(g.faces[j].z));
                    size += 1;
                    stack.push(j);
                }
            }
        }
        ext.insert(s0, (u32::try_from(x1 - x0).unwrap_or(u32::MAX), z1 - z0));
        sizes.insert(s0, size);
    }
    (comp, ext, sizes)
}

fn old_next_toward(g: &RouteGraph, field: &FxHashMap<usize, u32>, i: usize) -> Option<usize> {
    let d = *field.get(&i)?;
    g.adj[i].iter().filter_map(|&j| field.get(&j).map(|&dj| (dj, j))).filter(|&(dj, _)| dj < d).min().map(|(_, j)| j)
}

fn old_node_near_where(g: &RouteGraph, site: Site, (x, z): (f64, f64), radius: u32, keep: impl Fn(Site) -> bool) -> Option<usize> {
    if let Some(i) = g.face(site).filter(|&i| keep(g.faces[i])) {
        return Some(i);
    }
    let ring = f64::from(g.width) * g.voxel_m;
    let (r, climb) = (i64::from(radius), i64::from(g.climb));
    let mut best: Option<(f64, usize)> = None;
    for dz in -r..=r {
        let nz = i64::from(site.z) + dz;
        if nz < 0 || nz >= i64::from(g.depth) {
            continue;
        }
        for dx in -r..=r {
            let nx = (i64::from(site.x) + dx).rem_euclid(i64::from(g.width)) as u32;
            for dy in -climb..=climb {
                let ny = i64::from(site.y) + dy;
                if ny < 0 {
                    continue;
                }
                let Some(j) = g.face(Site { x: nx, y: ny as u32, z: nz as u32 }).filter(|&j| keep(g.faces[j])) else { continue };
                let (cx, cz) = g.centre(j);
                let (ddx, ddz) = crate::pose::wrapped_delta(x, z, cx, cz, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
                let dd = ddx * ddx + ddz * ddz;
                if best.is_none_or(|(b, bj)| dd < b || (dd == b && j < bj)) {
                    best = Some((dd, j));
                }
            }
        }
    }
    best.map(|(_, j)| j)
}

fn old_path(g: &RouteGraph, from: usize, goal: usize, max_steps: u32, comp: &[usize]) -> Option<Vec<usize>> {
    if comp[from] != comp[goal] {
        return None;
    }
    let w = i64::from(g.width);
    let gg = g.faces[goal];
    let h = |i: usize| -> u32 {
        let f = g.faces[i];
        let dx = (i64::from(f.x) - i64::from(gg.x)).rem_euclid(w);
        (dx.min(w - dx) + (i64::from(f.z) - i64::from(gg.z)).abs()) as u32
    };
    if h(from) > max_steps {
        return None;
    }
    let mut best: FxHashMap<usize, (u32, usize)> = FxHashMap::default();
    let mut open = std::collections::BinaryHeap::new();
    best.insert(from, (0, from));
    open.push(std::cmp::Reverse((h(from), 0u32, from)));
    while let Some(std::cmp::Reverse((_, d, i))) = open.pop() {
        if best.get(&i).is_some_and(|&(b, _)| b < d) {
            continue;
        }
        if i == goal {
            let mut out = vec![goal];
            let mut k = goal;
            while k != from {
                k = best[&k].1;
                out.push(k);
            }
            out.reverse();
            return Some(out);
        }
        for &j in &g.adj[i] {
            let dj = d + 1;
            if dj + h(j) > max_steps || best.get(&j).is_some_and(|&(b, _)| b <= dj) {
                continue;
            }
            best.insert(j, (dj, i));
            open.push(std::cmp::Reverse((dj + h(j), dj, j)));
        }
    }
    None
}

/// The canonical graph `g` against the pre-S0 rules on it: ids, sizes, extents, island and
/// the tie-broken reads, over random probes.
fn against_pre_s0(g: &RouteGraph, rng: &mut Rng, label: &str) {
    let n = g.faces.len();
    if n == 0 {
        return;
    }
    // A build numbers its nodes in key order, so a pick by key is the pick by index.
    assert!(g.faces.windows(2).all(|p| site_key(p[0]) < site_key(p[1])), "{label}: nodes in key order");
    let (oc, oe, os) = old_components(g);
    for i in 0..n {
        let id = ComponentId::of_lowest(g.faces[oc[i]]);
        assert_eq!(g.components[i], id, "{label}: id of {:?}", g.faces[i]);
        assert_eq!(g.component_len(i), os[&oc[i]], "{label}: size");
    }
    assert_eq!(g.sizes().len(), oe.len(), "{label}: component count");
    for (&k, &(ox, oz)) in &oe {
        let (x, z) = g.extents()[&ComponentId::of_lowest(g.faces[k])];
        assert_eq!(z, oz, "{label}: z extent");
        if u64::from(ox) * 2 >= u64::from(g.width) {
            assert_eq!(x, EXTENT_WIDE, "{label}: a component {ox} wide on {} is wide", g.width);
        } else {
            assert_eq!(x, ox, "{label}: x extent under half the ring");
        }
    }
    // Ids iterate in the order the old ids did (habitat's maps keyed by id).
    let mut olds: Vec<usize> = oe.keys().copied().collect();
    olds.sort_unstable();
    assert!(olds.windows(2).all(|p| ComponentId::of_lowest(g.faces[p[0]]) < ComponentId::of_lowest(g.faces[p[1]])), "{label}: id order");
    for _ in 0..100 {
        let i = rng.below(n as u64) as usize;
        let side = 1 + rng.below(u64::from(g.width / 2)) as u32;
        let (ox, oz) = oe[&oc[i]];
        assert_eq!(g.island(i, side), old_island_narrow(ox, oz, side), "{label}: island side {side}");
    }
    for _ in 0..8 {
        let goal = rng.below(n as u64) as usize;
        let bound = if rng.below(3) == 0 { u32::MAX } else { 1 + rng.below(40) as u32 };
        let field = g.distances(goal, bound);
        for &i in field.keys() {
            assert_eq!(g.next_toward(&field, i), old_next_toward(g, &field, i), "{label}: next_toward");
        }
    }
    for _ in 0..80 {
        let base = g.faces[rng.below(n as u64) as usize];
        let site = s((base.x + rng.below(7) as u32 + g.width - 3) % g.width, (base.y + rng.below(5) as u32).saturating_sub(2), (base.z + rng.below(7) as u32).saturating_sub(3).min(g.depth - 1));
        let centre = ((f64::from(site.x) + 0.5) * g.voxel_m, (f64::from(site.z) + 0.5) * g.voxel_m);
        let radius = rng.below(5) as u32;
        let parity = rng.below(2) as u32;
        assert_eq!(g.node_near(site, centre, radius), old_node_near_where(g, site, centre, radius, |_| true), "{label}: node_near");
        let keep = |f: Site| f.y % 2 == parity;
        assert_eq!(g.node_near_where(site, centre, radius, keep), old_node_near_where(g, site, centre, radius, keep), "{label}: node_near_where");
    }
    for _ in 0..20 {
        let (a, b) = (rng.below(n as u64) as usize, rng.below(n as u64) as usize);
        let bound = if rng.below(4) == 0 { u32::MAX } else { 5 + rng.below(60) as u32 };
        assert_eq!(g.path(a, b, bound), old_path(g, a, b, bound, &oc), "{label}: path");
    }
}

/// Bug caught: any S0 change to what a graph answers on today's numbering (zero behaviour
/// change): walking, founding and water-derived graphs of every lineage on the fixtures.
/// Derived graphs' rows also keep §8.2's order less the dropped nodes.
#[test]
fn canonical_rules_answer_as_the_pre_s0_rules() {
    let cfg = config();
    let mut rng = Rng(0x5100_0006);
    let mut wide = 0usize;
    for (seed, w, d) in FIXTURES {
        let world = world(seed, w, d);
        let view = world.view();
        for f in Founder::ALL {
            let phys = cfg.founder(f);
            let label = format!("seed {seed} {w}x{d} {f:?}");
            let walk = cfg.walking_graph(&view, phys);
            wide += walk.extents().values().filter(|e| e.0 == EXTENT_WIDE).count();
            against_pre_s0(&walk, &mut rng, &format!("{label} walking"));
            against_pre_s0(&RouteGraph::for_founder(&view, phys, cfg.founding.clearance_margin_m), &mut rng, &format!("{label} founding"));
            let terrain = cfg.walking_terrain(&view, phys);
            let keep: Vec<bool> = (0..terrain.len()).map(|_| rng.below(8) != 0).collect();
            // PATH-S4: the live derivation masks the terrain graph's nodes; the pre-S0 rules
            // here walk a compact graph, so they read the compact derivation, which the
            // masked one must equal.
            let derived = terrain.oracle_graph(&keep);
            if let Some(why) = terrain.graph(&keep).differs_from(&derived) {
                panic!("{label}: the masked derivation is not the compact one: {why}");
            }
            against_pre_s0(&derived, &mut rng, &format!("{label} derived"));
            let n = derived.faces.len();
            for i in 0..n {
                let row = &derived.adj[i];
                assert_eq!(canonical_row(&derived.faces, derived.faces[i], row, derived.width, derived.climb), row.to_vec(), "{label}: derived row {i}");
            }
        }
    }
    assert!(wide > 0, "the fixtures hold components half the ring wide or more");
}

// ---------------------------------------------------------------------------------------
// differs_from.

/// Bug caught: `differs_from` passing a graph whose component id, extent or row order
/// changed (the S2/S3 equality checks would then pass a broken chunked build).
#[test]
fn differs_from_sees_ids_extents_and_row_order() {
    let cfg = config();
    let world = world(1, 56, 30);
    let view = world.view();
    let mut checked = 0;
    for f in Founder::ALL {
        let raw = walking_raw(&cfg, &view, f);
        let base = RouteGraph::from_raw(raw.clone());
        let n = raw.faces.len();
        // A component of two nodes or more.
        let Some(i) = (0..n).find(|&i| base.component_len(i) >= 2 && base.components[i] != ComponentId::of_lowest(base.faces[i])) else {
            continue;
        };
        assert!(RouteGraph::from_raw(raw.clone()).differs_from(&base).is_none(), "{f:?}: a build is itself");

        // A changed id: the component relabelled by a face of its own that is not its lowest.
        let mut g = RouteGraph::from_raw(raw.clone());
        let (old, new) = (g.components[i], ComponentId::of_lowest(g.faces[i]));
        // PATH-S4: a component's id is held once, by its slot; relabelling the slot moves
        // every node's id, size and extent with it.
        g.components.relabel_for_test(old, new);
        assert!(g.differs_from(&base).is_some(), "{f:?}: a changed id");
        assert!(base.differs_from(&g).is_some(), "{f:?}: a changed id, the other way");

        // A changed extent.
        let mut g = RouteGraph::from_raw(raw.clone());
        let e = g.extents()[&old];
        let width = g.width;
        g.components.set_extent_for_test(old, if e.0 == EXTENT_WIDE { (0, e.1) } else { (EXTENT_WIDE, e.1) }, width);
        assert!(g.differs_from(&base).is_some(), "{f:?}: a changed extent");
        let mut g = RouteGraph::from_raw(raw.clone());
        g.components.set_extent_for_test(old, (e.0, e.1 + 1), width);
        assert!(g.differs_from(&base).is_some(), "{f:?}: a changed z extent");

        // A reordered row, and a reordered line row.
        let swap_in = |csr: &Csr| -> Option<Csr> {
            let r = (0..n).find(|&r| csr[r].len() >= 2)?;
            let mut rows = rows_of(csr, n);
            rows[r].swap(0, 1);
            Some(Csr::from_lists(rows))
        };
        let adj = swap_in(&raw.adj).expect("a row of two entries");
        let g = RouteGraph::from_raw(RawGraph { adj, ..raw.clone() });
        assert!(g.differs_from(&base).is_some(), "{f:?}: a reordered row");
        if let Some(lines) = raw.lines.as_ref().and_then(swap_in) {
            let g = RouteGraph::from_raw(RawGraph { lines: Some(lines), ..raw.clone() });
            assert!(g.differs_from(&base).is_some(), "{f:?}: a reordered line row");
        }
        checked += 1;
    }
    assert!(checked > 0, "a lineage with a component of two nodes or more");
}
