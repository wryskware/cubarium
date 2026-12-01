//! FLOOD-TICK-TESTS (independent pass): the wading escape search ([`RouteGraph::wade_way`])
//! after the flood-tick package (an early stop once no landing is in reach, skipped water and
//! clearance reads) against main's search, copied below verbatim as the slow reference
//! (f4795018f, unchanged on main 9733dfabc), over main's motor walk
//! ([`crate::body::flood_tick_old::old_motor_walk`]). The law: the same way (faces, deepest
//! water as bits, faces under) and the same `accept` offers in the same order, always.
#![forbid(unsafe_code)]

use super::*;
use crate::StepLimits;
use crate::body::flood_tick_old::old_motor_walk;
use crate::body::flood_tick_old::sweep::{Mix, rough_world};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};

type Way = Option<(Vec<Site>, f64, u32)>;

/// Main's `RouteGraph::wade_way`, verbatim but for `self` (`g`), the old motor walk, and the
/// count of faces it discovered, returned beside its answer (instrumentation only).
#[allow(clippy::too_many_arguments)]
fn old_wade_way(
    g: &RouteGraph,
    view: &VoxelView<'_>,
    site: Site,
    r: f64,
    headroom: u32,
    step: crate::StepLimits,
    (wade_m, under_m, max_under): (f64, f64, u32),
    own_cols: u32,
    open_min: usize,
    max_cols: u32,
    accept: &mut dyn FnMut(Site) -> bool,
) -> (Way, usize) {
    if max_cols == 0 {
        return (None, 0);
    }
    let v = g.voxel_m;
    let centre = |f: Site| ((f64::from(f.x) + 0.5) * v, (f64::from(f.z) + 0.5) * v);
    let open = |f: Site| g.node_near(f, centre(f), own_cols).is_some_and(|n| g.component_len(n) >= open_min);
    let clear = |x: f64, z: f64, y: u32| crate::body::pose_clear(view, x, z, y, r, headroom, step);
    let water = |f: Site| view.water_depth_m(i64::from(f.x), f.y, f.z);
    let w = i64::from(g.width);
    let span = |a: i64, b: i64| {
        let d = (a - b).rem_euclid(w);
        d.min(w - d)
    };
    let side = 2 * u64::from(max_cols) + 1;
    let heavy = side * side;
    let mut best: FxHashMap<Site, (u64, u32, Site)> = FxHashMap::default();
    let mut heap = std::collections::BinaryHeap::new();
    best.insert(site, (0, 0, site));
    heap.push(std::cmp::Reverse((0u64, site.x, site.y, site.z)));
    while let Some(std::cmp::Reverse((cost, x, y, z))) = heap.pop() {
        let f = Site { x, y, z };
        let (c, under, _) = best[&f];
        if cost > c {
            continue;
        }
        if f != site && water(f) <= wade_m && open(f) && accept(f) {
            let mut faces = vec![f];
            let mut at = f;
            while at != site {
                at = best[&at].2;
                faces.push(at);
            }
            faces.reverse();
            let deepest = faces.iter().map(|&f| water(f)).fold(0.0, f64::max);
            return (Some((faces, deepest, under)), best.len());
        }
        let (fx, fz) = centre(f);
        for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
            let nz = i64::from(f.z) + dz;
            let Some(nz) = g.route_wrap().z(nz) else { continue; };
            let nx = (i64::from(f.x) + dx).rem_euclid(w);
            if span(nx, i64::from(site.x)) > i64::from(max_cols) || g.route_wrap().dz(i64::from(site.z), i64::from(nz)).abs() > i64::from(max_cols) {
                continue;
            }
            let Some(ny) = view.nearest_support(nx, nz as u32, f.y, step.down, step.up) else {
                continue;
            };
            let n = Site { x: nx as u32, y: ny, z: nz as u32 };
            let is_under = water(n) > under_m;
            let n_under = under + u32::from(is_under);
            if n_under > max_under {
                continue;
            }
            let n_cost = cost + 1 + if is_under { heavy } else { 0 };
            if best.get(&n).is_some_and(|&(c, _, _)| c <= n_cost) {
                continue;
            }
            let (cx, cz) = centre(n);
            let (mx, mz) = (fx + 0.5 * dx as f64 * v, fz + 0.5 * dz as f64 * v);
            if !(clear(cx, cz, ny) && clear(mx, mz, f.y) && clear(mx, mz, ny)) {
                continue;
            }
            if old_motor_walk(view, (fx, fz), (fx + dx as f64 * v, fz + dz as f64 * v), f.y, r, f64::INFINITY, headroom, step) != Some(ny) {
                continue;
            }
            best.insert(n, (n_cost, n_under, f));
            heap.push(std::cmp::Reverse((n_cost, n.x, n.y, n.z)));
        }
    }
    (None, best.len())
}

/// A graph on `world`'s grid whose nodes are `comps`' faces, each list one component (a
/// chain, in list order).
fn graph_of(world: &World, comps: &[Vec<Site>]) -> RouteGraph {
    let c = world.config();
    let faces: Vec<Site> = comps.iter().flatten().copied().collect();
    let mut adj = vec![Vec::new(); faces.len()];
    let mut first = 0;
    for comp in comps {
        for k in 1..comp.len() {
            adj[first + k - 1].push(first + k);
            adj[first + k].push(first + k - 1);
        }
        first += comp.len();
    }
    RouteGraph::from_raw(RawGraph {
        index: NodeIndex::of_faces(c.width, c.depth, &faces), faces,
        adj: Csr::from_lists(adj), lines: None,
        climb: 1, width: c.width, depth: c.depth, wrap_z: c.topology.wraps_z(), voxel_m: c.voxel_m,
    })
}

/// One wading question: the body and its limits.
#[derive(Clone, Copy, Debug)]
struct Ask {
    site: Site,
    r: f64,
    headroom: u32,
    step: StepLimits,
    depths: (f64, f64, u32),
    own: u32,
    open_min: usize,
    max_cols: u32,
}

impl Ask {
    /// A thin dry walker: radius 0.1 voxel-metres, one row of headroom, a step of one.
    fn flat(site: Site, own: u32, open_min: usize, max_cols: u32) -> Ask {
        Ask { site, r: 0.1, headroom: 1, step: StepLimits { up: 1, down: 1 }, depths: (0.0, 0.0, 0), own, open_min, max_cols }
    }
}

fn bits(way: &Way) -> Option<(Vec<Site>, u64, u32)> {
    way.as_ref().map(|(f, d, u)| (f.clone(), d.to_bits(), *u))
}

/// The package's search and main's on one question, `accept` answering by `take` and logging
/// every offer: both answers and offer logs must agree. Main's answer, its offers and the
/// faces it discovered.
fn both(g: &RouteGraph, world: &World, a: Ask, take: &dyn Fn(Site) -> bool, what: &str) -> (Way, Vec<Site>, usize) {
    let view = world.view();
    let mut new_log = Vec::new();
    let new = g.wade_way(&view, a.site, a.r, a.headroom, a.step, a.depths, a.own, a.open_min, a.max_cols,
        &mut |f| { new_log.push(f); take(f) });
    let mut old_log = Vec::new();
    let (old, found) = old_wade_way(g, &view, a.site, a.r, a.headroom, a.step, a.depths, a.own, a.open_min, a.max_cols,
        &mut |f| { old_log.push(f); take(f) });
    assert_eq!(bits(&new), bits(&old), "{what}: the way ({a:?})");
    assert_eq!(new_log, old_log, "{what}: the offers to accept, in order ({a:?})");
    (old, old_log, found)
}

fn flat(width: u32, depth: u32, topology: Topology) -> World {
    World::empty(VoxelConfig { width, depth, height: 5, voxel_m: 1.0, topology, ..VoxelConfig::default() })
}

fn wall(world: &mut World, x: i64, z: u32, material: Material) {
    let h = world.config().height;
    for y in 1..h {
        world.apply(WorldCommand::SetMaterial { x, y, z, material });
    }
}

fn water(world: &mut World, x: i64, z: u32, floor: u32, cells: f64) {
    let cell = world.config().voxel_volume();
    let mut left = cells;
    let mut y = floor + 1;
    while left > 0.0 {
        let fill = left.min(1.0);
        world.apply(WorldCommand::AddWater { x, y, z, volume_m3: fill * cell });
        left -= fill;
        y += 1;
    }
}

/// **The radii, by hand, on open dry ground on both topologies and across both seams**: a
/// two-node component (the near node `d` columns from the body along x, z or the diagonal, its
/// partner one further) is reached exactly when the nearer node lies within the walk radius plus
/// the body's own lookup radius (Chebyshev, wrapped where the world wraps) and the component
/// is at least `open_min` nodes. Swept: d up to two past that sum, lookup radii 0 to 2,
/// `open_min` 1 to 3, walk radii 3 and 5, from a body one column off the corner so negative
/// offsets cross the seams. Each answer and offer log must also be main's.
#[test]
fn landings_at_and_past_both_radii_match_by_hand_and_mains_search() {
    let (mut reached, mut none) = (0, 0);
    for topology in [Topology::Ring, Topology::Torus] {
        let world = flat(16, 16, topology);
        let c = world.config().clone();
        let start = Site { x: 1, y: 0, z: 1 };
        for (ux, uz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (-1, 1)] {
            for max_cols in [3u32, 5] {
                for own in 0..=2u32 {
                    for d in 1..=i64::from(max_cols + own) + 2 {
                        let at = |k: i64| -> Option<Site> {
                            let z = c.wrap().z(i64::from(start.z) + uz * k)?;
                            Some(Site { x: (i64::from(start.x) + ux * k).rem_euclid(16) as u32, y: 0, z })
                        };
                        let (Some(near), Some(far)) = (at(d), at(d + 1)) else { continue };
                        if near == start || far == start {
                            continue;
                        }
                        let g = graph_of(&world, &[vec![near, far]]);
                        // The nearer node's Chebyshev distance, wrapped where the world wraps
                        // (past half the ring the partner can be the nearer one).
                        let cheb = |n: Site| {
                            let dx = (i64::from(n.x) - 1).rem_euclid(16).min((1 - i64::from(n.x)).rem_euclid(16));
                            let dz = if topology.wraps_z() {
                                (i64::from(n.z) - 1).rem_euclid(16).min((1 - i64::from(n.z)).rem_euclid(16))
                            } else {
                                (i64::from(n.z) - 1).abs()
                            };
                            dx.max(dz)
                        };
                        let nearest = cheb(near).min(cheb(far));
                        for open_min in 1..=3usize {
                            let a = Ask::flat(start, own, open_min, max_cols);
                            let what = format!("{topology:?} heading ({ux}, {uz}) d {d}");
                            let (way, _, _) = both(&g, &world, a, &|_| true, &what);
                            let want = nearest <= i64::from(max_cols + own) && open_min <= 2;
                            assert_eq!(way.is_some(), want, "{what}: by hand ({a:?}, near {near:?})");
                            if want { reached += 1 } else { none += 1 }
                        }
                    }
                }
            }
        }
    }
    assert!(reached > 50 && none > 50, "both outcomes swept: {reached} reached, {none} none");
}

/// **The check arming at the 64th face, in a corridor**: a one-row ring 300 wide, walled at
/// x = 299, so the walk from x = 0 discovers exactly one face a pop. A lone landing node at
/// 62 is popped before the search has discovered 64 faces, at 63 it is the 64th face (the pop
/// that arms the check), at 64 and 65 after it; past the walk and lookup radii (x = 150) the
/// armed check must give up as main's full search does, with the same (no) offers.
#[test]
fn a_landing_found_before_at_and_after_the_64th_face_and_none_past_reach() {
    let mut world = World::empty(VoxelConfig { width: 300, depth: 1, height: 4, voxel_m: 1.0, ..VoxelConfig::default() });
    wall(&mut world, 299, 0, Material::Rock);
    let start = Site { x: 0, y: 0, z: 0 };
    for land in [62u32, 63, 64, 65] {
        let g = graph_of(&world, &[vec![Site { x: land, y: 0, z: 0 }]]);
        let (way, offers, found) = both(&g, &world, Ask::flat(start, 0, 1, 70), &|_| true, &format!("landing at {land}"));
        let (faces, ..) = way.expect("the landing is in reach");
        assert_eq!(faces.len() as u32, land + 1, "the corridor's every face, start to landing");
        assert_eq!((offers.len(), found), (1, land as usize + 1), "one offer; the faces discovered by the landing's pop");
    }
    let g = graph_of(&world, &[vec![Site { x: 150, y: 0, z: 0 }]]);
    let (way, offers, found) = both(&g, &world, Ask::flat(start, 2, 1, 70), &|_| true, "no landing in reach");
    assert!(way.is_none() && offers.is_empty() && found == 71, "main walks the whole corridor: {found} faces");
}

/// **Two (and four) landings at equal cost: the same one, and on refusal the same offers in
/// the same order**: lone nodes three columns from the body each way on a 21 × 21 ring. Main
/// pops equal costs in (x, y, z) order, so the west node (smallest x) is the way; refusing
/// each in turn walks the same order through the rest, then nothing.
#[test]
fn equal_cost_landings_choose_and_offer_as_main_does() {
    let world = flat(21, 21, Topology::Ring);
    let start = Site { x: 10, y: 0, z: 10 };
    let nodes = [(7u32, 10u32), (10, 7), (10, 13), (13, 10)].map(|(x, z)| Site { x, y: 0, z });
    let g = graph_of(&world, &nodes.iter().map(|&n| vec![n]).collect::<Vec<_>>());
    let (way, offers, _) = both(&g, &world, Ask::flat(start, 0, 1, 6), &|_| true, "all taken");
    assert_eq!(way.map(|w| *w.0.last().unwrap()), Some(nodes[0]));
    assert_eq!(offers, [nodes[0]]);
    let (way, offers, _) = both(&g, &world, Ask::flat(start, 0, 1, 6), &|f| f == nodes[3], "only the east one taken");
    assert_eq!(way.map(|w| *w.0.last().unwrap()), Some(nodes[3]));
    assert_eq!(offers, nodes);
    let (way, offers, found) = both(&g, &world, Ask::flat(start, 0, 1, 6), &|_| false, "none taken");
    assert!(way.is_none() && offers == nodes && found == 13 * 13, "refused everywhere: the whole square searched ({found})");
    // With a lookup radius of one, every face beside a node is offered too, in pop order.
    let (_, offers, _) = both(&g, &world, Ask::flat(start, 1, 1, 6), &|_| false, "none taken, own 1");
    assert_eq!(offers.len(), 4 * 9, "each node's 3 × 3 neighbourhood, none overlapping");
}

/// **Walls, a closed door and masked nodes between the body and the only landing**: a rock
/// wall across a 20 × 12 ring at x = 9, its one opening a door (a wall to every walker but the
/// colonists); the landing component past it. Main walks its whole side and finds nothing.
/// Opened (air), the way goes through the opening. With the landing's nodes masked by water
/// (`rewet`) nothing is open in reach, whatever the walls; a component cut by a mask is open
/// only to an `open_min` its remaining nodes meet.
#[test]
fn walls_doors_and_masks_between_the_body_and_the_landing() {
    let comp = vec![Site { x: 12, y: 0, z: 5 }, Site { x: 13, y: 0, z: 5 }, Site { x: 14, y: 0, z: 5 }];
    let start = Site { x: 5, y: 0, z: 5 };
    for opening in [Material::Door, Material::Air] {
        let mut world = flat(20, 12, Topology::Ring);
        for z in 0..12 {
            wall(&mut world, 9, z, if z == 2 { opening } else { Material::Rock });
        }
        let g = graph_of(&world, std::slice::from_ref(&comp));
        let (way, _, found) = both(&g, &world, Ask::flat(start, 0, 3, 8), &|_| true, &format!("opening {opening:?}"));
        if opening == Material::Door {
            assert!(way.is_none() && found > 64, "behind a closed door: none, after {found} faces");
        } else {
            let faces = way.expect("through the opening").0;
            assert!(faces.contains(&Site { x: 9, y: 0, z: 2 }), "the way passes the opening: {faces:?}");
        }
        // The whole component masked: no open node anywhere.
        let (masked, _) = g.rewet(&[(0, true), (1, true), (2, true)]);
        let (way, offers, _) = both(&masked, &world, Ask::flat(start, 1, 1, 8), &|_| true, &format!("all masked, {opening:?}"));
        assert!(way.is_none() && offers.is_empty());
        // The middle node masked: two pieces of one node each.
        let (cut, _) = g.rewet(&[(1, true)]);
        for open_min in [1, 2] {
            let (way, ..) = both(&cut, &world, Ask::flat(start, 0, open_min, 8), &|_| true, &format!("cut, open_min {open_min}, {opening:?}"));
            assert_eq!(way.is_some(), open_min == 1 && opening == Material::Air);
        }
    }
}

/// **Water**: a 24-column ring flooded three cells deep everywhere but a dry bank (x 10..=12),
/// row z = 7 shallower (1.0 to 2.5 cells, varying along it), a submerged shelf one row up
/// (x 5..=6, z 4..=9). The body wades 0.5 and starts at x = 3 in 1.75 cells of water. Deep
/// water everywhere in reach (the bank's nearest node 7 columns off, the walk 5 and the lookup
/// 1): no way and no offer. The bank in reach: a way when the faces under are allowed (under
/// past 2 cells, and row 7 is never deeper there; or under past 0.9 with 30 faces under
/// allowed), none when every water face is under and none may be. From the shelf, the way steps
/// down off it. Each as main's.
#[test]
fn flooded_floors_varying_depths_and_submerged_steps() {
    let bank = 10..=12u32;
    let mut world = flat(24, 15, Topology::Ring);
    for z in 0..15 {
        for x in 0..24u32 {
            if bank.contains(&x) {
                continue;
            }
            let shelf = (5..=6).contains(&x) && (4..=9).contains(&z);
            if shelf {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y: 1, z, material: Material::Rock });
            }
            let depth = if shelf { 2.0 } else if z == 7 { 1.0 + 0.25 * f64::from(x % 7) } else { 3.0 };
            water(&mut world, i64::from(x), z, u32::from(shelf), depth);
        }
    }
    let g = graph_of(&world, &[bank.clone().map(|x| Site { x, y: 0, z: 7 }).collect()]);
    let start = Site { x: 3, y: 0, z: 7 };
    let body = |max_cols, under: (f64, u32)| Ask {
        site: start, r: 0.3, headroom: 4, step: StepLimits { up: 1, down: 1 },
        depths: (0.5, under.0, under.1), own: 1, open_min: 2, max_cols,
    };
    let (way, offers, found) = both(&g, &world, body(5, (10.0, 0)), &|_| true, "deep water, the bank past reach");
    assert!(way.is_none() && offers.is_empty() && found > 64, "no way and no offer ({found} faces discovered by main)");
    for (under, want) in [((10.0, 0), true), ((2.0, 0), true), ((0.9, 0), false), ((0.9, 30), true)] {
        let (way, ..) = both(&g, &world, body(8, under), &|_| true, &format!("the bank in reach, under {under:?}"));
        assert_eq!(way.is_some(), want, "under {under:?}");
    }
    let shelf_start = Ask { site: Site { x: 5, y: 1, z: 5 }, ..body(9, (10.0, 0)) };
    let (way, ..) = both(&g, &world, shelf_start, &|_| true, "from the shelf");
    assert!(way.is_some_and(|w| w.0.iter().any(|f| f.y == 0)), "the way steps down off the shelf");
}

/// **A ceiling that lowers mid-route**: on a 30 × 9 ring (the way round the seam out of reach) a slab over row 4 (three rows of
/// clearance) over x = 4..=16, lowered to row 3 (two rows) over x = 7..=8 on every row but
/// z = 1. The landing lies under the high slab past the low one. Two rows of headroom pass
/// straight; three must take the gap row; four pass nowhere (the landing is under the slab).
/// Thin (0.1) and wide (0.45) discs.
#[test]
fn a_ceiling_that_lowers_mid_route() {
    let mut world = flat(30, 9, Topology::Ring);
    for z in 0..9 {
        for x in 4..=16i64 {
            let low = (7..=8).contains(&x) && z != 1;
            world.apply(WorldCommand::SetMaterial { x, y: if low { 3 } else { 4 }, z, material: Material::Rock });
        }
    }
    let g = graph_of(&world, &[vec![Site { x: 11, y: 0, z: 4 }, Site { x: 12, y: 0, z: 4 }]]);
    for r in [0.1, 0.45] {
        for (headroom, want, via_gap) in [(2, true, false), (3, true, true), (4, false, false)] {
            let a = Ask { r, headroom, ..Ask::flat(Site { x: 2, y: 0, z: 4 }, 0, 2, 9) };
            let (way, ..) = both(&g, &world, a, &|_| true, &format!("r {r} headroom {headroom}"));
            assert_eq!(way.is_some(), want, "r {r} headroom {headroom}");
            if let Some((faces, ..)) = way {
                let gap = faces.iter().any(|f| f.z == 1 && (7..=8).contains(&f.x));
                assert_eq!(gap, via_gap, "r {r} headroom {headroom}: {faces:?}");
            }
        }
    }
}

/// A graph over `world`'s support faces in the rectangle `x0..x0 + nx` × `z0..z0 + nz`
/// (wrapped), each face a node, linked to the faces of the four neighbouring columns within one
/// row; the rest of the map holds no node.
fn graph_over(world: &World, (x0, z0, nx, nz): (u32, u32, u32, u32)) -> RouteGraph {
    let view = world.view();
    let c = view.config;
    let mut faces = Vec::new();
    for dz in 0..nz {
        let Some(z) = c.wrap().z(i64::from(z0 + dz)) else { continue };
        for dx in 0..nx {
            let x = (x0 + dx) % c.width;
            for y in view.supports_in_column(i64::from(x), z) {
                faces.push(Site { x, y, z });
            }
        }
    }
    faces.sort_unstable_by_key(|f| (f.z, f.x, f.y));
    faces.dedup();
    let at: FxHashMap<Site, usize> = faces.iter().enumerate().map(|(i, &f)| (f, i)).collect();
    let adj = faces.iter().map(|f| {
        let mut row = Vec::new();
        for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
            let Some((x, z)) = c.wrap().step(f.x, f.z, dx, dz) else { continue };
            for y in f.y.saturating_sub(1)..=f.y + 1 {
                if let Some(&j) = at.get(&Site { x, y, z }) {
                    row.push(j);
                }
            }
        }
        row
    }).collect();
    RouteGraph::from_raw(RawGraph {
        index: NodeIndex::of_faces(c.width, c.depth, &faces), faces,
        adj: Csr::from_lists(adj), lines: None,
        climb: 1, width: c.width, depth: c.depth, wrap_z: c.topology.wraps_z(), voxel_m: c.voxel_m,
    })
}

/// **A bounded sweep: the package's search is main's on rough flooded worlds** (random floors,
/// overhangs, pools one to three cells deep; ring and torus), graphs over random rectangles of
/// the map (so many bodies have no node in reach) with random water masks, random bodies
/// (radius, headroom, step limits, wade and under depths, faces under allowed, lookup radius,
/// `open_min`, walk radius 1 to 9, which spans the 10-column ring) and an `accept` that refuses
/// about a third of its offers. The sweep must reach the case the early stop exists for (main
/// discovered 64 faces or more and found nothing) and ways found after 64 faces.
#[test]
fn the_search_is_mains_on_rough_flooded_worlds() {
    let (mut stopped, mut late_ways, mut ways) = (0, 0, 0);
    for (seed, topology) in [(31u64, Topology::Ring), (32, Topology::Torus), (33, Topology::Torus), (34, Topology::Ring)] {
        let world = rough_world(seed, topology, 0.5);
        let view = world.view();
        let c = view.config.clone();
        let mut r = Mix(seed ^ 0x3ADE);
        let sites: Vec<Site> = (0..c.depth).flat_map(|z| (0..c.width).map(move |x| (x, z)))
            .flat_map(|(x, z)| view.supports_in_column(i64::from(x), z).into_iter().map(move |y| Site { x, y, z }))
            .collect();
        for k in 0..80 {
            let rect = (r.below(10) as u32, r.below(9) as u32, 1 + r.below(5) as u32, 1 + r.below(5) as u32);
            let mut g = graph_over(&world, rect);
            if g.node_count() > 2 && r.below(2) == 0 {
                let flips: Vec<(u32, bool)> = (0..g.node_count() as u32).filter(|_| r.below(4) == 0).map(|i| (i, true)).collect();
                g = g.rewet(&flips).0;
            }
            for q in 0..12 {
                let site = r.pick(&sites);
                let a = Ask {
                    site,
                    r: r.pick(&[0.05, 0.15, 0.22]),
                    headroom: 1 + r.below(2) as u32,
                    step: r.pick(&[StepLimits { up: 1, down: 1 }, StepLimits { up: 2, down: 1 }, StepLimits { up: 1, down: 2 }]),
                    depths: (r.pick(&[0.0, 0.2, 0.6]), r.pick(&[0.3, 0.9, 5.0]), r.below(4) as u32),
                    own: r.below(3) as u32,
                    open_min: r.pick(&[1, 2, 4, 9]),
                    max_cols: 1 + r.below(9) as u32,
                };
                let salt = r.next();
                let take = move |f: Site| (u64::from(f.x) * 31 + u64::from(f.y) * 7 + u64::from(f.z) * 131 + salt) % 3 != 0;
                let (way, _, found) = both(&g, &world, a, &take, &format!("seed {seed} graph {k} query {q} rect {rect:?}"));
                match (&way, found >= 64) {
                    (None, true) => stopped += 1,
                    (Some(_), true) => late_ways += 1,
                    _ => {}
                }
                ways += usize::from(way.is_some());
            }
        }
    }
    assert!(stopped > 40 && late_ways > 10 && ways > 100,
        "the sweep reached the early stop's case ({stopped}), ways after 64 faces ({late_ways}), ways ({ways})");
}
