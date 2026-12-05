//! **TICK-TAIL-2, independent pass: the grown route field reads as the whole field** (mounted
//! in `hunt`, beside [`Breadth`]).
//!
//! The law (the package brief): after `reach_all(nodes)` (SLOW-DECIDERS: `nearest`, whose
//! answer is the pick the whole field gives), every node of `nodes` holds the
//! distance the whole field out to `max_steps` gives it, or none when the whole field does not
//! hold it; and whatever else the grown field holds is the whole field's too. The whole field
//! is [`RouteGraph::distances_oracle`], the plain breadth-first search kept from before PATH-S7
//! (a `VecDeque` and a hash map), not the code under test. Cases: no targets, the start node,
//! a target listed twice, a target at exactly `max_steps`, one just past it, one in another
//! component (the search must end), several at one distance (the ties a pick breaks by key),
//! and one grown field asked twice, the second time for nodes its first stop left unfound.

use super::*;
use crate::{FaunaConfig, Founder};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const W: u32 = 48;
const D: u32 = 16;
const H: u32 = 10;
const SURFACE_Y: u32 = 2;

/// fixture: a soil plain with two rock walls to the ceiling across every row, at x 10 and
/// x 30, so the ring splits in two components (x 11..30 and the rest round the seam), and a
/// rock post at (20, 8) in the first to bend some routes.
pub(super) fn world() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: H,
        depth: D,
        voxel_m: 0.25,
        seed: 3,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            let wall = x == 10 || x == 30 || (x == 20 && (6..=9).contains(&z));
            let top = if wall { H - 1 } else { SURFACE_Y };
            for y in 1..=top {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: if y > SURFACE_Y { Material::Rock } else { Material::Soil } });
            }
        }
    }
    w
}

/// The grown field's distance of every node it holds is the whole field's.
fn holds_only_whole(b: &Breadth, whole: &rustc_hash::FxHashMap<usize, u32>, n: usize, what: &str) {
    for j in 0..n {
        if let Some(d) = b.get(j) {
            assert_eq!(Some(&d), whole.get(&j), "{what}: node {j} found at {d}, the whole field says {:?}", whole.get(&j));
        }
    }
}

#[test]
fn the_grown_field_reads_as_the_whole_field_for_every_node_asked() {
    let world = world();
    let view = world.view();
    let config = FaunaConfig::default();
    let g = RouteGraph::for_founder(&view, config.founder(Founder::Seedporter), 0.0);
    let n = g.faces.len();
    let from = g.face(Site { x: 14, y: SURFACE_Y, z: 7 }).expect("fixture: a node at (14, 7)");
    let everything = g.distances_oracle(from, u32::MAX);
    let other = (0..n).find(|&j| g.is_node(j) && !everything.contains_key(&j)).expect("fixture: a node in another component");
    assert!(g.faces[other].x < 10 || g.faces[other].x > 30, "fixture: the other component is beyond the walls");

    for steps in [0_u32, 1, 4, 9, 30] {
        let whole = g.distances_oracle(from, steps);
        let at = |d: u32| -> Vec<usize> {
            let mut v: Vec<usize> = everything.iter().filter(|&(_, &e)| e == d).map(|(&j, _)| j).collect();
            v.sort_unstable();
            v
        };
        let edge = at(steps);
        let past = at(steps + 1);
        let mid = at(steps / 2);
        let what = |s: &str| format!("max_steps {steps}: {s}");
        // The sets the pick may ask, alone on a fresh field and in turn on one shared field.
        let mut sets: Vec<(String, Vec<usize>)> = vec![
            (what("no targets"), vec![]),
            (what("the start node"), vec![from]),
            (what("a target listed twice"), edge.first().map(|&j| vec![j, j]).unwrap_or_default()),
            (what("a target past max_steps"), past.first().map(|&j| vec![j]).unwrap_or_default()),
            (what("another component"), vec![other]),
            (what("ties at one distance"), mid.iter().copied().take(6).collect()),
            (what("near and far, the far one last"), mid.iter().take(1).chain(edge.iter().rev().take(1)).copied().collect()),
            (what("every edge node, then one past and the other component"), edge.iter().copied().chain(past.iter().take(2).copied()).chain([other]).collect()),
        ];
        sets.push((what("all three kinds twice over"), sets.iter().flat_map(|(_, s)| s.clone()).collect()));
        // SLOW-DECIDERS: `reach_all` became `nearest`, which answers the pick itself (the least
        // by `(d, distance, key)` the whole field holds) and finds no more than settles it; the
        // law is now the pick's, asked by route alone (every `d` 0, the catch) and with each
        // node's `d` the reverse of its order (the flower ambush's nearest to the flower).
        let pick = |cands: &[(f64, usize)]| {
            cands.iter().filter_map(|&(d, j)| whole.get(&j).map(|&fd| (d, fd, g.node_key(j), j))).min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2))).map(|c| c.3)
        };
        let mut shared = Breadth::new(&g, from, steps);
        for (name, set) in &sets {
            let by_route: Vec<(f64, usize)> = set.iter().map(|&j| (0.0, j)).collect();
            let by_d: Vec<(f64, usize)> = set.iter().enumerate().map(|(k, &j)| ((set.len() - k) as f64 * 0.5, j)).collect();
            for (how, cands) in [("by route", &by_route), ("by d", &by_d)] {
                let mut fresh = Breadth::new(&g, from, steps);
                assert_eq!(fresh.nearest(&g, cands), pick(cands), "{name} {how}: the pick on a fresh field");
                assert_eq!(shared.nearest(&g, cands), pick(cands), "{name} {how}: the pick on the shared field");
                holds_only_whole(&fresh, &whole, n, name);
                holds_only_whole(&shared, &whole, n, name);
            }
        }
        // The fixture held each kind of case at the middle fields (at 30 the field runs dry first).
        if steps == 4 || steps == 9 {
            assert!(!edge.is_empty() && !past.is_empty() && mid.len() >= 2, "fixture: nodes at, past and halfway to max_steps {steps}");
        }
    }
}

/// The stop is early when it can be: asked for one near node, the grown field has not found
/// every node of the whole field (a regression to the whole field is a speed loss, not a wrong
/// answer, so this is the only count asserted).
#[test]
fn asked_for_a_near_node_the_field_stops_short_of_the_whole() {
    let world = world();
    let view = world.view();
    let config = FaunaConfig::default();
    let g = RouteGraph::for_founder(&view, config.founder(Founder::Seedporter), 0.0);
    let from = g.face(Site { x: 14, y: SURFACE_Y, z: 7 }).expect("fixture: a node at (14, 7)");
    let whole = g.distances_oracle(from, 30);
    let near = *whole.iter().find(|&(_, &d)| d == 1).expect("a neighbour").0;
    let mut b = Breadth::new(&g, from, 30);
    assert_eq!(b.nearest(&g, &[(0.0, near)]), Some(near));
    let found = (0..g.faces.len()).filter(|&j| b.get(j).is_some()).count();
    assert_eq!(b.get(near), Some(1));
    assert!(found < whole.len(), "found {found} of the whole field's {}", whole.len());
}
