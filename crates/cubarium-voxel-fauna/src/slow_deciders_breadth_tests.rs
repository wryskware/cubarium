//! **SLOW-DECIDERS: the grown route field stops once its pick is settled** (mounted in `hunt`,
//! beside [`Breadth`]). The pick is the least by `(d, route distance, key)` among the listed
//! nodes the whole field out to `max_steps` holds; the whole field here is
//! [`RouteGraph::distances_oracle`], the plain search kept from before PATH-S7, not the code
//! under test. Fixture: `tick_tail_2_breadth_indep_tests::world` (two components split by rock
//! walls at x 10 and x 30, a rock post at x 20, z 6..9).

use super::tick_tail_2_breadth_indep_tests::world;
use super::*;
use crate::{FaunaConfig, Founder};

const SURFACE_Y: u32 = 2;

fn graph() -> (RouteGraph, usize) {
    let world = world();
    let view = world.view();
    let g = RouteGraph::for_founder(&view, FaunaConfig::default().founder(Founder::Seedporter), 0.0);
    let from = g.face(Site { x: 14, y: SURFACE_Y, z: 7 }).expect("fixture: a node at (14, 7)");
    (g, from)
}

/// The whole field's pick over `cands`.
fn pick(g: &RouteGraph, whole: &rustc_hash::FxHashMap<usize, u32>, cands: &[(f64, usize)]) -> Option<usize> {
    cands
        .iter()
        .filter_map(|&(d, j)| whole.get(&j).map(|&fd| (d, fd, g.node_key(j), j)))
        .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)))
        .map(|c| c.3)
}

fn found(b: &Breadth, g: &RouteGraph) -> usize {
    (0..g.faces.len()).filter(|&j| b.get(j).is_some()).count()
}

/// A node the walk reaches, nearer by `d` than one past its steps, is the pick, and the search
/// stops short of the whole field (before, it waited for the far node until the field ran dry).
#[test]
fn a_reachable_node_nearer_by_d_settles_without_the_unreachable_one() {
    let (g, from) = graph();
    let steps = 4;
    let whole = g.distances_oracle(from, steps);
    let everything = g.distances_oracle(from, u32::MAX);
    let near = *everything.iter().find(|&(_, &d)| d == 1).expect("a neighbour").0;
    let past = *everything.iter().find(|&(_, &d)| d == 9).expect("fixture: a node 9 steps off").0;
    let cands = [(0.1, near), (0.5, past)];
    let mut b = Breadth::new(&g, from, steps);
    assert_eq!(b.nearest(&g, &cands), Some(near));
    assert_eq!(pick(&g, &whole, &cands), Some(near), "fixture: the whole field's pick");
    assert!(found(&b, &g) < whole.len(), "found {} of the whole field's {}", found(&b, &g), whole.len());
}

/// An unreachable node nearer by `d` does not win: the search must rule it out, and the pick is
/// the reachable one farther by `d`.
#[test]
fn an_unreachable_node_nearer_by_d_gives_way_to_a_reachable_one() {
    let (g, from) = graph();
    let steps = 4;
    let whole = g.distances_oracle(from, steps);
    let everything = g.distances_oracle(from, u32::MAX);
    let edge = *everything.iter().find(|&(_, &d)| d == steps).expect("a node at max_steps").0;
    let past = *everything.iter().find(|&(_, &d)| d == steps + 1).expect("a node past max_steps").0;
    let other = (0..g.faces.len()).find(|&j| g.is_node(j) && !everything.contains_key(&j)).expect("fixture: another component");
    for cands in [[(0.1, past), (0.9, edge)], [(0.1, other), (0.9, edge)]] {
        let mut b = Breadth::new(&g, from, steps);
        assert_eq!(b.nearest(&g, &cands), Some(edge), "{cands:?}");
        assert_eq!(pick(&g, &whole, &cands), Some(edge), "fixture: the whole field's pick");
    }
    // Nothing reachable: none, the search ending.
    let mut b = Breadth::new(&g, from, steps);
    assert_eq!(b.nearest(&g, &[(0.0, past), (0.0, other)]), None);
}

/// On equal `d` the nearer by route wins, then the lower key: the whole level a tie may sit on
/// is searched before the pick is taken.
#[test]
fn ties_on_d_go_by_route_then_key() {
    let (g, from) = graph();
    let everything = g.distances_oracle(from, u32::MAX);
    let mut at2: Vec<usize> = everything.iter().filter(|&(_, &d)| d == 2).map(|(&j, _)| j).collect();
    at2.sort_by_key(|&j| std::cmp::Reverse(g.node_key(j)));
    assert!(at2.len() >= 3, "fixture: several nodes 2 steps off");
    let at3 = *everything.iter().find(|&(_, &d)| d == 3).expect("a node 3 steps off").0;
    let lowest = *at2.iter().min_by_key(|&&j| g.node_key(j)).expect("nodes");
    let cands: Vec<(f64, usize)> = std::iter::once((1.0, at3)).chain(at2.iter().map(|&j| (1.0, j))).collect();
    let mut b = Breadth::new(&g, from, 30);
    assert_eq!(b.nearest(&g, &cands), Some(lowest));
}

/// The law on many candidate sets (a fixed-seed generator: nodes of both components, repeats,
/// `d` from a few values so ties occur), each asked on a fresh field and in turn on one shared
/// field, at several `max_steps`: the pick is the whole field's, and every distance the grown
/// field holds is the whole field's.
#[test]
fn the_pick_is_the_whole_fields_on_random_sets() {
    let (g, from) = graph();
    let n = g.faces.len();
    let nodes: Vec<usize> = (0..n).filter(|&j| g.is_node(j)).collect();
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for steps in [0_u32, 2, 7, 15, 40] {
        let whole = g.distances_oracle(from, steps);
        let mut shared = Breadth::new(&g, from, steps);
        for case in 0..60 {
            let len = (next() % 12) as usize;
            let cands: Vec<(f64, usize)> = (0..len).map(|_| ((next() % 4) as f64 * 0.25, nodes[(next() % nodes.len() as u64) as usize])).collect();
            let want = pick(&g, &whole, &cands);
            let mut fresh = Breadth::new(&g, from, steps);
            assert_eq!(fresh.nearest(&g, &cands), want, "steps {steps} case {case} fresh: {cands:?}");
            assert_eq!(shared.nearest(&g, &cands), want, "steps {steps} case {case} shared: {cands:?}");
            for b in [&fresh, &shared] {
                for j in 0..n {
                    if let Some(d) = b.get(j) {
                        assert_eq!(Some(&d), whole.get(&j), "steps {steps} case {case}: node {j}");
                    }
                }
            }
        }
    }
}
