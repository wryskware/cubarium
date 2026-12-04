//! **FAUNA-TRIM 2, independent pass: the water map's distances updated in its nodes are a
//! whole search.** The law (MAPS-SPREAD's, kept by the trim): after the faces whose water or
//! wet-bank fact flipped are updated in place ([`redistance_in`] over [`InNodes`]), each
//! kind's distance in every node equals [`RouteGraph::distances_multi`] of the facts the nodes
//! hold now (an independent reference: the whole search), and an update of one kind leaves the
//! other kind's distances as they were. Both kinds live in the same nodes, so a write to the
//! wrong field, or a source read from the wrong bit, shows here.
//!
//! The changes are the adversarial ones: a large region drained at once (most distances
//! rise), a water body cut in two (the middle drained: distances rise between the halves), a
//! body refilled, the last source gone (every distance unreachable), additions and removals
//! together, flips on masked faces (not nodes), at bounds 0, 2 and unbounded.

use super::*;
use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};

/// A small deterministic stream (test inputs, not ecology).
fn next(s: &mut u64) -> u64 {
    *s = s.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
    *s >> 33
}

/// A 12 x 8 soil floor at 0.25 m with a rock wall at x = 6 with a door at z = 3.
fn floor() -> World {
    let mut w = World::empty(Config { width: 12, depth: 8, height: 10, voxel_m: 0.25, topology: Topology::Torus, ..Config::default() });
    for x in 0..12 {
        for z in 0..8 {
            w.apply(Edit::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    for z in 0..8 {
        if z != 3 {
            for y in 2..8 {
                w.apply(Edit::SetMaterial { x: 6, y, z, material: Material::Rock });
            }
        }
    }
    w
}

fn graph(w: &World) -> RouteGraph {
    let mut c = crate::FaunaConfig::default();
    let p = &mut c.founders[Founder::RippleSnail.index()];
    p.adult_length_m = 0.1;
    p.adult_width_m = 0.1;
    p.adult_height_m = 0.1;
    p.climbs_walls = false;
    c.walking_graph(&w.view(), c.founder(Founder::RippleSnail))
}

fn whole(g: &RouteGraph, nodes: &[Node], bit: u32, bound: u32) -> Vec<u16> {
    g.distances_multi(nodes.iter().enumerate().filter_map(|(i, n)| (n.facts & bit != 0).then_some(i)), bound)
}

fn field(nodes: &[Node], bit: u32) -> Vec<u16> {
    nodes.iter().map(|n| if bit == WET_LAND { n.land } else { n.water }).collect()
}

/// **Both kinds' distances, updated in the nodes, are a whole search's after every change;
/// a kind not updated keeps its distances.**
#[test]
fn distances_updated_in_the_nodes_equal_a_whole_search_for_both_kinds() {
    let plain = graph(&floor());
    // Faces of a 3 x 2 patch masked (no longer nodes): flips there are passed and skipped.
    let at = |g: &RouteGraph, x: u32, z: u32| g.faces.iter().position(|s| s.x == x && s.z == z).expect("a face");
    let masked: Vec<(u32, bool)> = [(1u32, 5u32), (2, 5), (3, 5), (1, 6), (2, 6), (3, 6)].iter().map(|&(x, z)| (at(&plain, x, z) as u32, true)).collect();
    let (wet, _) = plain.rewet(&masked);
    let mut rng = 0x5eed_u64;
    let (mut checked, mut rose) = (0, 0);
    for (name, g) in [("plain", &plain), ("masked", &wet)] {
        let n = g.faces.len();
        let col = |i: usize| (g.faces[i].x, g.faces[i].z);
        for (water_bound, land_bound) in [(u32::MAX, 2), (0, u32::MAX), (2, 0), (u32::MAX, u32::MAX)] {
            // A pond: columns x 1..=4 (west of the wall) are water; the bank around it wet land.
            let mut nodes: Vec<Node> = (0..n)
                .map(|i| {
                    let (x, z) = col(i);
                    let water = (1..=4).contains(&x) && (1..=6).contains(&z);
                    let land = !water && (0..=5).contains(&x);
                    Node { water: 0, land: 0, facts: u32::from(water) * WATER | u32::from(land) * WET_LAND }
                })
                .collect();
            let (w0, l0) = (whole(g, &nodes, WATER, water_bound), whole(g, &nodes, WET_LAND, land_bound));
            for (node, (w, l)) in nodes.iter_mut().zip(w0.into_iter().zip(l0)) {
                node.water = w;
                node.land = l;
            }
            // Each change: the faces whose bit `bit` it sets on or off.
            type Change<'a> = (&'static str, u32, Box<dyn Fn(usize, bool, &mut u64) -> bool + 'a>);
            let changes: Vec<Change<'_>> = vec![
                ("the pond cut in two (z 3..=4 drained)", WATER, Box::new(move |i, on, _| if (3..=4).contains(&col(i).1) { false } else { on })),
                ("most of the pond drained at once", WATER, Box::new(move |i, on, _| if col(i).0 >= 2 { false } else { on })),
                ("the last water gone", WATER, Box::new(|_, _, _| false)),
                ("a pond east of the wall", WATER, Box::new(move |i, _, _| (8..=10).contains(&col(i).0) && col(i).1 >= 5)),
                ("the bank dried west, wetted east", WET_LAND, Box::new(move |i, on, _| if col(i).0 <= 2 { false } else if col(i).0 >= 9 { true } else { on })),
                ("the west pond back, the east one shrunk", WATER, Box::new(move |i, on, _| if (1..=4).contains(&col(i).0) && (1..=6).contains(&col(i).1) { true } else if col(i).1 == 7 { false } else { on })),
                ("random flips", WATER, Box::new(|_, on, r| if next(r) % 6 == 0 { !on } else { on })),
                ("random flips", WET_LAND, Box::new(|_, on, r| if next(r) % 6 == 0 { !on } else { on })),
            ];
            for round in 0..3 {
                for (what, bit, change) in &changes {
                    let (bit, bound) = (*bit, if *bit == WATER { water_bound } else { land_bound });
                    let other = if bit == WATER { WET_LAND } else { WATER };
                    let mut flipped = Vec::new();
                    for i in 0..n {
                        let on = nodes[i].facts & bit != 0;
                        if change(i, on, &mut rng) != on {
                            nodes[i].facts ^= bit;
                            flipped.push(i);
                        }
                    }
                    // Masked faces flip too (they are passed, never nodes).
                    let extra: Vec<usize> = masked.iter().map(|m| m.0 as usize).filter(|&i| !g.is_node(i) && !flipped.contains(&i)).collect();
                    flipped.extend(extra);
                    // Any order: reversed on odd rounds.
                    if round % 2 == 1 {
                        flipped.reverse();
                    }
                    let (before, kept) = (field(&nodes, bit), field(&nodes, other));
                    redistance_in(g, &mut InNodes { nodes: &mut nodes, bit }, &flipped, bound);
                    let what = format!("{name}, bounds ({water_bound}, {land_bound}), round {round}: {what}");
                    assert_eq!(field(&nodes, bit), whole(g, &nodes, bit, bound), "{what}: the updated kind is a whole search's");
                    assert_eq!(field(&nodes, other), kept, "{what}: the other kind untouched");
                    rose += usize::from(field(&nodes, bit).iter().zip(&before).any(|(a, b)| a > b));
                    checked += 1;
                }
            }
        }
    }
    eprintln!("water trim: {checked} updates, {rose} with a distance risen");
    assert!(rose >= 8, "fixture: removals that raise distances ran ({rose})");
}
