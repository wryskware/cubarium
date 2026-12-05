//! HOUND-COST: [`RouteGraph::distances_of`], the route distances of a few listed nodes
//! without the whole field. Its law: for every listed node it answers what
//! [`RouteGraph::distances`] holds for that node at the same bound (`None` where the field
//! holds none), in the list's order, a node listed twice answered twice. Worked by hand on a
//! small graph, then checked against the field on random graphs.

use std::collections::{BTreeMap, BTreeSet};

use super::*;

fn s(x: u32, y: u32, z: u32) -> Site {
    Site { x, y, z }
}

/// A hand graph: `faces` (renumbered into key order) and undirected `edges` between them;
/// the graph and each listed face's node.
fn hand(faces: &[Site], edges: &[(usize, usize)], width: u32, depth: u32) -> (RouteGraph, Vec<usize>) {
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
        climb: 1,
        width,
        depth,
        wrap_z: false,
        voxel_m: 0.25,
    };
    (RouteGraph::from_raw(raw), node)
}

/// Bugs caught: a node past the bound answered; a node of another component answered, or
/// waited for until the search ran dry and then answered wrong; the start not at 0; a
/// duplicate answered once, or its second entry left the count of nodes to find off by one
/// (the search stopping before a later node is found); the answers out of the list's order.
#[test]
fn the_listed_nodes_read_their_route_steps_worked_by_hand() {
    // A detour: x 0 - 1 on z = 0, round by z = 1 and 2 to x 3, back to z = 0 (seven steps
    // from end to end), and a pair on x 8, 9 apart from it. Ring 12 wide.
    let faces = [
        s(0, 1, 0), s(1, 1, 0), s(1, 1, 1), s(1, 1, 2), s(2, 1, 2), s(3, 1, 2), s(3, 1, 1), s(3, 1, 0),
        s(8, 1, 0), s(9, 1, 0),
    ];
    let edges = [(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 7), (8, 9)];
    let (g, n) = hand(&faces, &edges, 12, 3);
    // Steps along the detour from n[0]: n[k] is k steps off.
    let list = [n[7], n[4], n[8], n[0], n[4], n[6]];
    assert_eq!(g.distances_of(n[0], u32::MAX, &list), vec![Some(7), Some(4), None, Some(0), Some(4), Some(6)]);
    assert_eq!(g.distances_of(n[0], 7, &list), vec![Some(7), Some(4), None, Some(0), Some(4), Some(6)]);
    assert_eq!(g.distances_of(n[0], 6, &list), vec![None, Some(4), None, Some(0), Some(4), Some(6)], "seven steps do not fit in six");
    assert_eq!(g.distances_of(n[0], 4, &list), vec![None, Some(4), None, Some(0), Some(4), None]);
    assert_eq!(g.distances_of(n[0], 0, &list), vec![None, None, None, Some(0), None, None]);
    // From the middle, both ways along the row.
    assert_eq!(g.distances_of(n[3], u32::MAX, &[n[0], n[7], n[3]]), vec![Some(3), Some(4), Some(0)]);
    // From the other component: its own pair only.
    assert_eq!(g.distances_of(n[9], u32::MAX, &[n[8], n[0], n[9]]), vec![Some(1), None, Some(0)]);
    // Nothing listed, nothing answered.
    assert_eq!(g.distances_of(n[0], u32::MAX, &[]), Vec::<Option<u32>>::new());
}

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
}

/// A random graph `w × d`: most columns hold one to three faces; each face joins faces in its
/// +x (round the ring) and +z neighbour columns at random, so it falls into several components.
fn random_graph(rng: &mut Rng, w: u32, d: u32) -> RouteGraph {
    let mut faces = Vec::new();
    let mut by_col: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
    for z in 0..d {
        for x in 0..w {
            if rng.below(100) < 15 {
                continue;
            }
            let mut ys: BTreeSet<u32> = BTreeSet::new();
            let n = 1 + rng.below(3) as usize;
            while ys.len() < n {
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
            let Some(js) = by_col.get(&c) else { continue };
            for &k in ks {
                for &j in js {
                    if rng.below(100) < 45 {
                        edges.push((k, j));
                    }
                }
            }
        }
    }
    hand(&faces, &edges, w, d).0
}

/// The law on random graphs: every listed node (any component, duplicates, the start) reads
/// what the whole field at the same bound holds for it. Bugs caught: the early stop cutting
/// the search before a listed node of the start's component is found (a wrong count of nodes
/// left), a distance found by a non-breadth-first order, the scratch of an earlier search
/// read as this one's.
#[test]
fn the_listed_nodes_read_as_the_whole_field_on_random_graphs() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for case in 0..24 {
        let (w, d) = (10 + rng.below(14) as u32, 4 + rng.below(10) as u32);
        let g = random_graph(&mut rng, w, d);
        let n = g.faces.len();
        if n == 0 {
            continue;
        }
        for _ in 0..6 {
            let from = rng.below(n as u64) as usize;
            let list: Vec<usize> = (0..rng.below(9)).map(|_| rng.below(n as u64) as usize).chain([from]).collect();
            for bound in [0, 1, 2, 5, 12, u32::MAX] {
                let whole = g.distances(from, bound);
                let want: Vec<Option<u32>> = list.iter().map(|j| whole.get(j).copied()).collect();
                assert_eq!(g.distances_of(from, bound, &list), want, "case {case}: from {from} within {bound}, listed {list:?}");
            }
        }
    }
}
