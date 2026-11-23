//! **PATH-S6 / PATH-S7 on the route graph** (design/pathfinding-plan-2026-10-18.md §8.1,
//! §9 S6, S7), tested apart from the implementation.
//!
//! - `nodes_around` holds every node whose centre lies within the radius of the point (x round
//!   the ring), and only nodes on the graph: filtered by the exact distance it equals a scan
//!   of every node, at the seam and the depth edges, on widths that are not a multiple of 32;
//!   radius 0, NaN and negative, and one past the map; and it reads near the point only
//!   (no node far outside the disc's square when the disc is small against the map).
//! - `nodes_in_square` is the square's columns, each once, the whole ring when it spans it.
//! - `distances`, `path` and `reaches` answer as the searches before PATH-S7
//!   (`distances_oracle`, `path_oracle`) and as a breadth-first search written here over the
//!   hand-built edges, compared explicitly (not through the debug builds' asserts), on
//!   graphs re-wetted and rebuilt, interleaved on one thread across graphs of other sizes.
//! - `path` breaks ties as before: hand-worked two-route fixtures.
//! - `reaches(from, goal, k)` is "goal at most k steps away": yes at the distance, no one
//!   short, no across components.
//!
//! Graphs are hand-built or seeded random; every expectation is a scan, a search written
//! here, or worked by hand. No tuned number is pinned.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::*;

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
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn s(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

/// A hand graph: `faces` (any order; renumbered into key order) and `edges` between them
/// (pushed into both ends' rows in the order given). Returns the graph and each listed
/// face's node.
fn hand(faces: &[Site], edges: &[(usize, usize)], width: u32, depth: u32, voxel_m: f64) -> (RouteGraph, Vec<usize>) {
    let mut order: Vec<usize> = (0..faces.len()).collect();
    order.sort_by_key(|&k| site_key(faces[k]));
    let mut node = vec![0; faces.len()];
    for (i, &k) in order.iter().enumerate() {
        node[k] = i;
    }
    let sorted: Vec<Site> = order.iter().map(|&k| faces[k]).collect();
    let mut rows = vec![Vec::new(); faces.len()];
    for &(a, b) in edges {
        rows[node[a]].push(node[b]);
        rows[node[b]].push(node[a]);
    }
    let raw = RawGraph {
        index: NodeIndex::of_faces(width, depth, &sorted),
        faces: sorted,
        adj: Csr::from_lists(rows),
        lines: None,
        gait: Default::default(),
        climb: 1,
        width,
        depth,
        wrap_z: false,
        voxel_m,
    };
    (RouteGraph::from_raw(raw), node)
}

/// A random graph `w × d`: most columns hold one to three faces on distinct layers; each
/// face joins faces in its +x (round the ring) and +z neighbour columns at random.
fn random_graph(rng: &mut Rng, w: u32, d: u32, voxel_m: f64, empty: u64, link: u64) -> RouteGraph {
    let mut faces = Vec::new();
    let mut by_col: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for z in 0..d {
        for x in 0..w {
            if rng.below(100) < empty {
                continue;
            }
            let n = 1 + rng.below(3) as u32;
            let mut ys: BTreeSet<u32> = BTreeSet::new();
            while ys.len() < n as usize {
                ys.insert(1 + rng.below(9) as u32);
            }
            for y in ys {
                by_col.entry((x, z)).or_default().push(faces.len());
                faces.push(s(x, y, z));
            }
        }
    }
    let mut edges = Vec::new();
    for (&(x, z), ks) in &by_col {
        let mut next = vec![((x + 1) % w, z)];
        if z + 1 < d {
            next.push((x, z + 1));
        }
        for c in next {
            if c == (x, z) {
                continue;
            }
            let Some(js) = by_col.get(&c) else { continue };
            for &k in ks {
                for &j in js {
                    if rng.below(100) < link {
                        edges.push((k, j));
                    }
                }
            }
        }
    }
    hand(&faces, &edges, w, d, voxel_m).0
}

/// `g` with about `share`% of its nodes masked (a re-wetting).
fn wetted(rng: &mut Rng, g: &RouteGraph, share: u64) -> RouteGraph {
    let flips: Vec<(u32, bool)> = (0..g.faces.len()).filter(|_| rng.below(100) < share).map(|k| (k as u32, true)).collect();
    g.rewet(&flips).0
}

/// The exact distance in metres from `(x, z)` to node `i`'s centre, x round the ring, as the
/// callers measure it.
fn dist_to(g: &RouteGraph, (x, z): (f64, f64), i: usize) -> f64 {
    let ring = f64::from(g.width()) * g.voxel_m();
    let (cx, cz) = g.centre(i);
    let (dx, dz) = crate::pose::wrapped_delta(x, z, cx, cz, cubarium_voxel::WrapM::ring(ring, f64::INFINITY));
    dx.hypot(dz)
}

/// The nodes within `r` of `p` by a scan of every node.
fn scan(g: &RouteGraph, p: (f64, f64), r: f64) -> BTreeSet<usize> {
    g.nodes().filter(|&i| dist_to(g, p, i) <= r).collect()
}

/// `nodes_around` checked against the scan: no duplicate, no masked node, and within `r` the
/// same nodes. Returns how many it listed.
fn check_around(g: &RouteGraph, p: (f64, f64), r: f64, what: &str) -> usize {
    let got: Vec<usize> = g.nodes_around(p, r).collect();
    let set: BTreeSet<usize> = got.iter().copied().collect();
    assert_eq!(set.len(), got.len(), "{what}: a node listed twice (p {p:?}, r {r})");
    for &i in &got {
        assert!(g.is_node(i), "{what}: masked node {i} listed (p {p:?}, r {r})");
    }
    let within: BTreeSet<usize> = set.iter().copied().filter(|&i| dist_to(g, p, i) <= r).collect();
    let want = scan(g, p, r);
    if within != want {
        let missing: Vec<Site> = want.difference(&within).map(|&i| g.faces[i]).collect();
        panic!("{what}: nodes within {r} m of {p:?} missing from nodes_around: {missing:?} (w {}, d {}, v {})", g.width(), g.depth(), g.voxel_m());
    }
    got.len()
}

/// The ring distance in columns from column `a` to `b` on a ring `w` wide.
fn ring_cols(a: i64, b: i64, w: i64) -> i64 {
    let d = (a - b).rem_euclid(w);
    d.min(w - d)
}

/// Bugs caught: a row span or a row count without the half column spare (boundary nodes
/// dropped), the seam clamped instead of wrapped, the depth edges clipped one short, a wide
/// row read past the ring twice, masked nodes listed, and (the locality check) the column
/// read never used (every node scanned when the disc is small).
#[test]
fn nodes_around_within_the_radius_are_the_scan_of_every_node() {
    let mut rng = Rng(0x5667_0001);
    let mut probes = 0;
    for &(w, d, v) in &[(70u32, 40u32, 0.125), (45, 33, 0.25), (97, 20, 0.5), (33, 9, 0.125), (6, 50, 0.25)] {
        for wet in [0u64, 15] {
            let base = random_graph(&mut rng, w, d, v, 12, 70);
            let g = if wet > 0 { wetted(&mut rng, &base, wet) } else { base };
            let (ring, deep) = (f64::from(w) * v, f64::from(d) * v);
            let nodes: Vec<usize> = g.nodes().collect();
            for k in 0..160 {
                // Points: anywhere, on the seam (both sides and exactly on it), on the
                // depth edges, on a column's corner.
                let x = match k % 5 {
                    0 => 0.0,
                    1 => ring - 1e-9 * v,
                    2 => rng.unit() * 2.0 * v,
                    3 => (rng.below(u64::from(w)) as f64) * v,
                    _ => rng.unit() * ring,
                };
                let z = match k % 4 {
                    0 => 0.0,
                    1 => deep - 1e-9 * v,
                    2 => (rng.below(u64::from(d)) as f64) * v,
                    _ => rng.unit() * deep,
                };
                // Radii: random, and exactly some node's distance (a node on the boundary).
                let r = if k % 2 == 0 {
                    rng.unit() * 2.5 * v * 8.0
                } else {
                    dist_to(&g, (x, z), nodes[rng.below(nodes.len() as u64) as usize])
                };
                let listed = check_around(&g, (x, z), r, &format!("w {w} d {d} v {v} wet {wet} probe {k}"));
                probes += 1;
                // Locality: with the disc's bounding square well under half the faces, it
                // reads only columns about the point.
                let rc = r / v;
                let square = (2.0 * rc + 3.0).powi(2);
                if 2.0 * square < g.faces.len() as f64 {
                    let (px, pz) = ((x / v).floor() as i64, (z / v).floor() as i64);
                    for i in g.nodes_around((x, z), r) {
                        let f = g.faces[i];
                        let (ox, oz) = (ring_cols(i64::from(f.x), px, i64::from(w)), (i64::from(f.z) - pz).abs());
                        assert!(
                            (ox as f64) <= rc + 2.0 && (oz as f64) <= rc + 2.0,
                            "w {w} d {d}: node at column ({}, {}) listed for a {rc:.2}-column disc about column ({px}, {pz}) ({listed} listed of {})",
                            f.x, f.z, g.node_count()
                        );
                    }
                }
            }
        }
    }
    assert!(probes > 1000);
}

/// Bugs caught: radius 0 dropping the node under the point; NaN or negative listing nodes;
/// a radius past the map not listing every node; a point exactly on a centre at the seam.
#[test]
fn nodes_around_at_radius_zero_nan_negative_and_past_the_map() {
    let mut rng = Rng(0x5667_0002);
    let base = random_graph(&mut rng, 45, 21, 0.25, 10, 70);
    let g = wetted(&mut rng, &base, 10);
    let all: BTreeSet<usize> = g.nodes().collect();
    let v = g.voxel_m();
    // Radius 0 at a node's centre: exactly that column's nodes (every one at distance 0).
    for i in [*all.iter().next().unwrap(), *all.iter().last().unwrap()] {
        let c = g.centre(i);
        let got: BTreeSet<usize> = g.nodes_around(c, 0.0).filter(|&j| dist_to(&g, c, j) <= 0.0).collect();
        let f = g.faces[i];
        let want: BTreeSet<usize> = all.iter().copied().filter(|&j| g.faces[j].x == f.x && g.faces[j].z == f.z).collect();
        assert!(want.contains(&i));
        assert_eq!(got, want, "radius 0 at node {i}'s centre {c:?}");
    }
    // A seam column's centre, radius 0 and radius one column: the neighbour across the seam.
    let seam: Vec<usize> = all.iter().copied().filter(|&j| g.faces[j].x == 0).collect();
    for &i in seam.iter().take(4) {
        check_around(&g, g.centre(i), 0.0, "seam, radius 0");
        check_around(&g, g.centre(i), v, "seam, one column");
    }
    let p = (rng.unit() * 45.0 * v, rng.unit() * 21.0 * v);
    for r in [f64::NAN, -0.01, -1e-300, f64::NEG_INFINITY] {
        assert_eq!(g.nodes_around(p, r).count(), 0, "radius {r}: no node passes it");
    }
    for r in [(45.0 + 21.0) * v, 1e6, f64::INFINITY] {
        let got: Vec<usize> = g.nodes_around(p, r).collect();
        let set: BTreeSet<usize> = got.iter().copied().collect();
        assert_eq!(set.len(), got.len(), "radius {r}: each node once");
        assert_eq!(set, all, "radius {r} past the map: every node");
    }
}

/// Bug caught: a square spanning the ring listing a column twice (or skipping one); a square
/// that does not span it reading columns past its side; x past the ring not wrapped.
#[test]
fn nodes_in_square_is_its_columns_each_once() {
    let mut rng = Rng(0x5667_0003);
    for &(w, d) in &[(7u32, 9u32), (33, 6), (70, 12)] {
        let base = random_graph(&mut rng, w, d, 0.25, 15, 50);
        let g = wetted(&mut rng, &base, 10);
        for _ in 0..80 {
            let x = rng.below(u64::from(3 * w)) as i64 - i64::from(w);
            let z = rng.below(u64::from(d + 4)) as i64 - 2;
            let r = match rng.below(4) {
                0 => w / 2,
                1 => w,
                2 => 0,
                _ => rng.below(u64::from(w)) as u32,
            };
            let got: Vec<usize> = g.nodes_in_square(x, z, r).collect();
            let set: BTreeSet<usize> = got.iter().copied().collect();
            assert_eq!(set.len(), got.len(), "w {w}: square ({x}, {z}) r {r} lists a node twice");
            let want: BTreeSet<usize> = g
                .nodes()
                .filter(|&i| {
                    let f = g.faces[i];
                    ring_cols(i64::from(f.x), x, i64::from(w)) <= i64::from(r) && (i64::from(f.z) - z).abs() <= i64::from(r)
                })
                .collect();
            assert_eq!(set, want, "w {w} d {d}: square about ({x}, {z}) of side {r}");
        }
    }
}

// ---------------------------------------------------------------------------------------
// Bounded searches.

/// Breadth-first distances over `g`'s rows as the hand edges built them, skipping masked
/// nodes, out to `max` (written here, not the graph's search).
fn bfs(g: &RouteGraph, from: usize, max: u32) -> BTreeMap<usize, u32> {
    let mut out = BTreeMap::new();
    out.insert(from, 0u32);
    let mut q = VecDeque::from([from]);
    while let Some(i) = q.pop_front() {
        let d = out[&i];
        if d == max {
            continue;
        }
        for &j in &g.adj[i] {
            if g.is_node(j) && !out.contains_key(&j) {
                out.insert(j, d + 1);
                q.push_back(j);
            }
        }
    }
    out
}

fn sorted(m: &FxHashMap<usize, u32>) -> BTreeMap<usize, u32> {
    m.iter().map(|(&k, &v)| (k, v)).collect()
}

/// Checks every bounded query from `from` on `g`: `distances` for each bound against the
/// oracle and the search here; `reaches` and `path` for `goals` against the field.
fn check_queries(g: &RouteGraph, from: usize, goals: &[usize], what: &str) {
    let whole = bfs(g, from, u32::MAX);
    let far = whole.values().copied().max().unwrap_or(0);
    let mut bounds = vec![0, 1, 2, far / 2, far.saturating_sub(1), far, far + 1, u32::MAX];
    bounds.dedup();
    for &k in &bounds {
        let got = sorted(&g.distances(from, k));
        assert_eq!(got, sorted(&g.distances_oracle(from, k)), "{what}: distances from {from} out to {k} vs the oracle");
        assert_eq!(got, bfs(g, from, k), "{what}: distances from {from} out to {k} vs a plain BFS");
    }
    for &goal in goals {
        let d = whole.get(&goal).copied();
        for &k in &bounds {
            let want = d.is_some_and(|d| d <= k);
            assert_eq!(g.reaches(from, goal, k), want, "{what}: reaches {from} -> {goal} within {k} (distance {d:?})");
            let p = g.path(from, goal, k);
            assert_eq!(p, g.path_oracle(from, goal, k), "{what}: path {from} -> {goal} within {k} vs the oracle");
            assert_eq!(p.is_some(), want, "{what}: path {from} -> {goal} within {k} (distance {d:?})");
            if let Some(p) = p {
                assert_eq!((p[0], *p.last().unwrap()), (from, goal));
                assert_eq!(p.len() as u32 - 1, d.unwrap(), "{what}: the route is a shortest one");
                for w in p.windows(2) {
                    assert!(g.adj[w[0]].contains(&w[1]) && g.is_node(w[1]), "{what}: route step {} -> {} is no edge", w[0], w[1]);
                }
            }
        }
        if let Some(d) = d {
            assert!(g.reaches(from, goal, d), "{what}: the goal exactly at the bound ({d}) is reached");
            if d > 0 {
                assert!(!g.reaches(from, goal, d - 1), "{what}: the goal one step past the bound ({d} - 1) is not");
                assert!(g.path(from, goal, d - 1).is_none());
            }
        }
    }
}

/// Bugs caught: the dense search clearing nothing between searches (a node seen by the last
/// search counted as seen), the scratch sized by the first graph (a bigger graph after a
/// smaller one), a bound off by one, masked nodes walked, `reaches` pruning a node on a
/// route within the bound or answering yes across components, `path` returning another
/// route than before. Graphs of three sizes interleaved on one thread, plain, re-wetted
/// twice (flood, then more floods and some dried again) and rebuilt with faces removed.
#[test]
fn bounded_searches_answer_as_the_old_searches_across_graphs_on_one_thread() {
    let mut rng = Rng(0x5667_0004);
    let big = random_graph(&mut rng, 70, 24, 0.125, 8, 85);
    let small = random_graph(&mut rng, 9, 5, 0.25, 0, 90);
    let mid = random_graph(&mut rng, 37, 13, 0.125, 20, 75);
    let wet1 = wetted(&mut rng, &big, 12);
    let mut flips: Vec<(u32, bool)> = Vec::new();
    for k in 0..wet1.faces.len() {
        if rng.below(100) < 10 {
            flips.push((k as u32, rng.below(2) == 0));
        }
    }
    let wet2 = wet1.rewet(&flips).0;
    // A rebuild: the big graph's faces with every fifth removed, edges kept where both ends
    // are (an edit).
    let keep: Vec<bool> = (0..big.faces.len()).map(|k| k % 5 != 3).collect();
    let mut faces = Vec::new();
    let mut at = vec![usize::MAX; big.faces.len()];
    for k in 0..big.faces.len() {
        if keep[k] {
            at[k] = faces.len();
            faces.push(big.faces[k]);
        }
    }
    let mut edges = Vec::new();
    for k in 0..big.faces.len() {
        for &j in &big.adj[k] {
            if k < j && keep[k] && keep[j] {
                edges.push((at[k], at[j]));
            }
        }
    }
    let edited = hand(&faces, &edges, 70, 24, 0.125).0;
    let graphs = [("big", &big), ("small", &small), ("wet1", &wet1), ("mid", &mid), ("wet2", &wet2), ("small", &small), ("edited", &edited), ("big", &big)];
    for round in 0..3 {
        for (name, g) in graphs {
            let nodes: Vec<usize> = g.nodes().collect();
            for _ in 0..4 {
                let from = nodes[rng.below(nodes.len() as u64) as usize];
                let goals: Vec<usize> = (0..6).map(|_| nodes[rng.below(nodes.len() as u64) as usize]).chain([from]).collect();
                check_queries(g, from, &goals, &format!("round {round} graph {name}"));
            }
        }
    }
}

/// Bugs caught: a stale entry from a search over a larger graph (or from the last search on
/// the same graph) making `distances` on a tiny graph list a node twice reached, or skip a
/// neighbour; the first search on a thread with empty scratch.
#[test]
fn a_fresh_thread_and_alternating_sizes_keep_the_scratch_exact() {
    let handle = std::thread::spawn(|| {
        let mut rng = Rng(0x5667_0005);
        let big = random_graph(&mut rng, 40, 30, 0.125, 5, 90);
        // A path of three nodes: 0 - 1 - 2, on columns 0..3 of a 5-wide ring.
        let (line, n) = hand(&[s(0, 1, 0), s(1, 1, 0), s(2, 1, 0)], &[(0, 1), (1, 2)], 5, 1, 0.25);
        let first = line.distances(n[0], u32::MAX);
        assert_eq!(sorted(&first), BTreeMap::from([(n[0], 0), (n[1], 1), (n[2], 2)]), "the first search on a fresh thread");
        for k in 0..20 {
            let from = big.nodes().nth(rng.below(big.node_count() as u64) as usize).unwrap();
            assert_eq!(sorted(&big.distances(from, 1 + k)), bfs(&big, from, 1 + k));
            assert_eq!(sorted(&line.distances(n[2], u32::MAX)), BTreeMap::from([(n[2], 0), (n[1], 1), (n[0], 2)]));
            assert_eq!(sorted(&line.distances(n[1], 0)), BTreeMap::from([(n[1], 0)]));
            assert!(line.reaches(n[0], n[2], 2) && !line.reaches(n[0], n[2], 1));
            assert_eq!(line.path(n[2], n[0], 5), Some(vec![n[2], n[1], n[0]]));
        }
    });
    handle.join().expect("the searches on a fresh thread");
}

/// Two routes of three steps from A to G round a gap (no edge B1 - C2), every node on both
/// with the same A* bound: G is first reached from whichever of B2, C2 pops first — the
/// lower key (worked by hand from the open list's order (bound, steps, key)) — and kept.
/// Bugs caught: a tie broken by index or by the later relaxation (`<` for `<=`), parents
/// overwritten by an equal route, a route that is not the old one.
#[test]
fn path_on_two_equal_routes_goes_by_the_lower_key_as_before() {
    // Columns: A (0,0), B1 (1,0), B2 (2,0), C1 (0,1), C2 (1,1), G (2,1).
    for (c2_layer, via_c) in [(1u32, true), (2, false)] {
        // Keys (y, x, z): with every face on layer 1, C2 (1,1,1) < B2 (1,2,0): via C.
        // C2 on layer 2 is above every layer-1 face: B2 first, via B.
        let faces = [s(0, 1, 0), s(1, 1, 0), s(2, 1, 0), s(0, 1, 1), s(1, c2_layer, 1), s(2, 1, 1)];
        let (a, b1, b2, c1, c2, gl) = (0, 1, 2, 3, 4, 5);
        let edges = [(a, b1), (b1, b2), (b2, gl), (a, c1), (c1, c2), (c2, gl)];
        let (g, n) = hand(&faces, &edges, 12, 4, 0.125);
        let want = if via_c { vec![n[a], n[c1], n[c2], n[gl]] } else { vec![n[a], n[b1], n[b2], n[gl]] };
        assert_eq!(g.path(n[a], n[gl], 3), Some(want.clone()), "C2 on layer {c2_layer}");
        assert_eq!(g.path(n[a], n[gl], u32::MAX), Some(want.clone()));
        assert_eq!(g.path(n[a], n[gl], 3), g.path_oracle(n[a], n[gl], 3));
        assert_eq!(g.path(n[a], n[gl], 2), None, "three steps do not fit in two");
        // From == goal: the start alone, at any bound.
        assert_eq!(g.path(n[c1], n[c1], 0), Some(vec![n[c1]]));
        assert!(g.reaches(n[c1], n[c1], 0));
    }
}

/// Bugs caught: a start whose column span to the goal already passes the bound searched
/// anyway (or answered yes); another component searched or answered yes at any bound; a
/// route longer than its column span cut at the span.
#[test]
fn path_and_reaches_refuse_other_components_and_starts_past_the_bound() {
    // A row of six on z = 0 (x 0..6), a detour: x 0 - 1 on z = 0, round by z = 1 and 2 to
    // x 3, and a separate pair on x 8, 9 (another component). Ring 12 wide.
    let faces = [
        s(0, 1, 0), s(1, 1, 0), s(1, 1, 1), s(1, 1, 2), s(2, 1, 2), s(3, 1, 2), s(3, 1, 1), s(3, 1, 0),
        s(8, 1, 0), s(9, 1, 0),
    ];
    let edges = [(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 7), (8, 9)];
    let (g, n) = hand(&faces, &edges, 12, 3, 0.25);
    let (start, end) = (n[0], n[7]);
    // Column span 3, route 7.
    assert!(g.reaches(start, end, 7) && !g.reaches(start, end, 6) && !g.reaches(start, end, 3) && !g.reaches(start, end, 2));
    assert_eq!(g.path(start, end, 7).map(|p| p.len()), Some(8));
    assert_eq!(g.path(start, end, 6), None);
    assert_eq!(g.path(start, end, 2), None, "the span alone passes the bound");
    for k in [0, 1, 7, 100, u32::MAX] {
        assert!(!g.reaches(start, n[8], k), "another component within {k}");
        assert!(!g.reaches(n[9], end, k));
        assert_eq!(g.path(start, n[9], k), None);
        assert_eq!(g.path(start, n[9], k), g.path_oracle(start, n[9], k));
        assert!(!g.distances(start, k).contains_key(&n[8]));
    }
    // Across the seam: x 11 and x 0 are neighbours (one step) on a ring of 12.
    let (r, m) = hand(&[s(11, 1, 0), s(0, 1, 0), s(1, 1, 0)], &[(0, 1), (1, 2)], 12, 1, 0.25);
    assert!(r.reaches(m[0], m[2], 2) && !r.reaches(m[0], m[2], 1));
    assert_eq!(r.path(m[0], m[2], 2), Some(vec![m[0], m[1], m[2]]));
}
