//! **WRAP-FAUNA (route half): the route graph on a torus** (`design/wrap-both-ways-plan-2026-10-23.md`
//! §2.5, §5.1), on WRAP-CORE's fixture worlds (`cubarium_voxel::fixture`).
//!
//! Expectations come from the topology, not the code: on a torus the last row's `+z` neighbour
//! is the first row (and the last column's `+x` the first), so the graph's edges, a field's
//! steps, the chunks a search reads and the chunks an edit dirties all cross the `z` seam as
//! they cross the `x` seam; a ring keeps its walls. A patched L0 and a carried (spliced) graph
//! after an edit on the seam's chunks equal a whole build of the edited world. Each case has its
//! ring twin where the twin says something. Run in a debug build (§1.3: a missed wrap aliases
//! into the next row in release).
//!
//! The graph cases are ignored until the join with WRAP-FAUNA-PORT: `encounter.rs`'s row-order
//! check, labelling and A* bound must read the topology (`route_l0::row_key`,
//! `route_wet::label_on`, `Wrap::dz`); run them with `--run-ignored all` after it.

use std::collections::BTreeSet;

use super::*;
use crate::{Activity, Fauna, FaunaConfig, Founder, RouteExport, RouteGraph, RouteTerrain};
use cubarium_voxel::{Command as WorldCommand, Material, Topology, World, fixture};

/// The ground's top row on the flat fixtures.
const G: u32 = 3;

fn world_of(w: u32, d: u32, h: u32, topology: Topology, ground: impl Fn(u32, u32) -> u32) -> World {
    let mut world = fixture::terrain(fixture::config(w, h, d, topology), ground);
    world.step_with(1);
    world
}

fn lineages(c: &FaunaConfig, v: f64, which: &[Founder]) -> Vec<Lineage> {
    which.iter().map(|&f| Lineage::of(c.founder(f), v, c.route_clearance_m, c.route_line_clearance_m, f64::INFINITY)).collect()
}

/// Small walkers (the smallest disc with a wider line disc, a mid body) and the Veilhound's
/// lineage (the code's `Chorister`), the tallest small one.
fn walkers() -> [Founder; 3] {
    [Founder::Blind, Founder::Browser, Founder::Chorister]
}

/// Each slot's terrain graph (every node, no water) read off `l0`.
fn graphs_of(view: &cubarium_voxel::VoxelView<'_>, l0: &RouteL0) -> Vec<RouteGraph> {
    (0..l0.l0.lineages.len()).map(|s| RouteTerrain::from_l0(view, &l0.l0, s, f64::INFINITY).whole()).collect()
}

fn node(g: &RouteGraph, x: u32, y: u32, z: u32) -> usize {
    g.face(Site { x, y, z }).unwrap_or_else(|| panic!("fixture: a node on ({x}, {y}, {z})"))
}

fn has_edge(g: &RouteGraph, a: usize, b: usize) -> bool {
    g.neighbours(a).any(|j| j == b)
}

/// On a flat torus every node of the last row is joined to the node of the first row beside it,
/// and the last column's to the first column's; a field from row 1 reaches row `d - 2` in three
/// steps through the seam. On the ring twin no edge joins the first and last rows, and the same
/// field is `d - 3` steps (the long way, the only way).
#[test]
#[ignore = "needs the seam lines in encounter.rs (WRAP-FAUNA-PORT join: row_key, label_on, the A* bound)"]
fn the_terrain_graph_on_a_flat_torus_crosses_both_seams() {
    let (w, d, h) = (40u32, 36u32, 8u32);
    let c = FaunaConfig::default();
    for topology in [Topology::Torus, Topology::Ring] {
        let world = world_of(w, d, h, topology, |_, _| G);
        let view = world.view();
        let l0 = RouteL0::build(&view, &lineages(&c, view.config.voxel_m, &walkers()), 1);
        for (s, g) in graphs_of(&view, &l0).iter().enumerate() {
            let x = w / 2;
            if topology == Topology::Torus {
                for x in 0..w {
                    assert!(has_edge(g, node(g, x, G, d - 1), node(g, x, G, 0)), "slot {s}: the z seam's edge at x {x}");
                }
                for z in 0..d {
                    assert!(has_edge(g, node(g, w - 1, G, z), node(g, 0, G, z)), "slot {s}: the x seam's edge at z {z}");
                }
                let far = g.distances(node(g, x, G, 1), 3);
                assert_eq!(far.get(&node(g, x, G, d - 2)), Some(&3), "slot {s}: row d - 2 is three steps from row 1 through the seam");
            } else {
                // The rows a ring's depth edges leave its disc: the first and the last of them.
                let rows: Vec<u32> = (0..d).filter(|&z| g.face(Site { x, y: G, z }).is_some()).collect();
                let (z0, z1) = (rows[0], *rows.last().expect("fixture: nodes"));
                assert!(z1 > z0 + 1, "fixture: rows between");
                assert!(!has_edge(g, node(g, x, G, z1), node(g, x, G, z0)), "slot {s}: no edge joins a ring's first and last rows");
                let field = g.distances(node(g, x, G, z0), d);
                assert_eq!(field.get(&node(g, x, G, z1)), Some(&(z1 - z0)), "slot {s}: the ring's far row is the long way");
            }
        }
    }
}

/// A bounded field from a node of row 0 reads the chunk of row `d - 1` across the seam (its
/// node's `-z` neighbour), as one from column 0 reads the chunk of column `w - 1`; a ring's
/// field from row 0 reads no chunk of the last row.
#[test]
#[ignore = "needs the seam lines in encounter.rs (WRAP-FAUNA-PORT join: row_key, label_on, the A* bound)"]
fn a_field_from_the_first_row_reads_the_chunks_across_the_seam() {
    let (w, d, h) = (70u32, 70u32, 8u32);
    let c = FaunaConfig::default();
    for topology in [Topology::Torus, Topology::Ring] {
        let world = world_of(w, d, h, topology, |_, _| G);
        let view = world.view();
        let l0 = RouteL0::build(&view, &lineages(&c, view.config.voxel_m, &[Founder::Blind]), 1);
        let g = &graphs_of(&view, &l0)[0];
        let mut versions = crate::encounter::route_ver::Versions::default();
        let stamp = crate::encounter::route_ver::Stamp::fresh(&mut versions, w, d);
        let (x, z) = (40, 0);
        let field = g.distances(node(g, x, G, z), 2);
        let touched: BTreeSet<u32> = crate::encounter::route_ver::touched(g, &stamp, &field, 2).iter().map(|&(k, _)| k).collect();
        let across = crate::encounter::route_ver::chunks_across(w);
        let last_row = crate::encounter::route_ver::chunk_at(across, x, d - 1) as u32;
        assert_eq!(touched.contains(&last_row), topology == Topology::Torus, "{topology:?}: the chunk of row d - 1 read from row 0");
        let field = g.distances(node(g, 0, G, 40), 2);
        let touched: BTreeSet<u32> = crate::encounter::route_ver::touched(g, &stamp, &field, 2).iter().map(|&(k, _)| k).collect();
        assert!(touched.contains(&(crate::encounter::route_ver::chunk_at(across, w - 1, 40) as u32)), "{topology:?}: the chunk of column w - 1 read from column 0");
    }
}

/// The chunks within `r` (Chebyshev, both seams wrapped: a torus) of a column in `cols`.
fn torus_dirty(cols: &[(u32, u32)], r: u32, w: u32, d: u32) -> BTreeSet<usize> {
    let nx = w.div_ceil(CHUNK) as i64;
    let r = i64::from(r);
    let mut out = BTreeSet::new();
    for &(x, z) in cols {
        for dz in -r..=r {
            let zz = (i64::from(z) + dz).rem_euclid(i64::from(d));
            for dx in -r..=r {
                let xx = (i64::from(x) + dx).rem_euclid(i64::from(w));
                out.insert(((zz / i64::from(CHUNK)) * nx + xx / i64::from(CHUNK)) as usize);
            }
        }
    }
    out
}

/// Seeded bumpy ground (3 or 4 high) on a torus three chunks across and two and a bit down
/// (the last chunk row partial, `d % CHUNK != 0`), with rock walls ten high astride the z seam
/// (rows `d - 1` and 0) and astride the corner, which a climber scales from either side.
fn seam_world(w: u32, d: u32, h: u32) -> World {
    let bump = |x: u32, z: u32| G + u32::from((x.wrapping_mul(7) ^ z.wrapping_mul(13)) % 5 == 0);
    let mut world = fixture::terrain(fixture::torus(w, h, d), bump);
    for (x0, x1, zs) in [(20u32, 28u32, [d - 1, 0]), (w - 2, w, [d - 1, 0]), (0, 2, [d - 1, 0])] {
        for x in x0..x1 {
            for z in zs {
                for y in 1..=10 {
                    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
                }
            }
        }
    }
    world.step_with(1);
    world
}

fn top(world: &World, x: u32, z: u32) -> u32 {
    (0..world.view().config.height).rev().find(|&y| world.view().is_solid(i64::from(x), y, z)).expect("bedrock")
}

/// Digs and builds on the z seam's chunks (rows `d - 1` and 0, a partial chunk row against a
/// whole one), at the corner (all four corner chunks), and astride the seam's walls: after each,
/// the patched L0 dirtied exactly the chunks within its reach of the edit across both seams,
/// and every lineage's graph read off it equals a whole build of the edited world.
#[test]
#[ignore = "needs the seam lines in encounter.rs (WRAP-FAUNA-PORT join: row_key, label_on, the A* bound)"]
fn patches_on_the_seam_chunks_match_a_whole_build() {
    let (w, d, h) = (96u32, 70u32, 16u32);
    let c = FaunaConfig::default();
    let mut world = seam_world(w, d, h);
    let v = world.config().voxel_m;
    let lins = lineages(&c, v, &walkers());
    let mut l0 = RouteL0::build(&world.view(), &lins, 1);
    let reach = l0.l0.lineages.iter().map(|l| l.reach(v)).max().expect("a lineage");
    let edits: [(&str, Vec<(u32, u32)>, bool); 5] = [
        ("dig on the last row", vec![(50, d - 1), (51, d - 1)], true),
        ("dig on the first row", vec![(60, 0), (61, 0)], true),
        ("dig at the corner", vec![(w - 1, d - 1), (0, 0), (w - 1, 0), (0, d - 1)], true),
        ("build astride the seam", vec![(10, d - 1), (10, 0)], false),
        ("dig the seam wall's foot", vec![(19, d - 1), (28, 0)], true),
    ];
    for (what, cols, dig) in edits {
        let before = world.view().solid_cache_key();
        for &(x, z) in &cols {
            let t = top(&world, x, z);
            let cells: Vec<u32> = if dig { vec![t, t - 1] } else { vec![t + 1, t + 2] };
            for y in cells {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: if dig { Material::Air } else { Material::Rock } });
            }
        }
        world.step_with(1);
        let view = world.view();
        assert_ne!(view.solid_cache_key(), before, "{what}: fixture: the terrain moved");
        let cells: Vec<usize> = view.solid_changes_since(before.expect("a keyed world").1).expect("the log reaches back").collect();
        let dirty: BTreeSet<usize> = l0.l0.dirty_chunks(view.config, cells.iter().copied(), usize::MAX).expect("no limit").into_iter().collect();
        assert_eq!(dirty, torus_dirty(&cols, reach, w, d), "{what}: the chunks within the reach of the edit, across both seams");
        let u = l0.update_with_limit(&view, 1, usize::MAX);
        assert!(matches!(u, RouteUpdate::Local { .. }), "{what}: patched, not rebuilt whole ({u:?})");
        let want = graphs_of(&view, &RouteL0::build(&view, &lins, 1));
        for (s, (g, f)) in graphs_of(&view, &l0).iter().zip(&want).enumerate() {
            if let Some(why) = g.differs_from(f) {
                panic!("{what}: slot {s} patched differs from a whole build: {why}");
            }
        }
    }
}

/// The same edits through `Fauna::routes`, which carries each lineage's live graph across them
/// (PATH-EXPORT's splice: the dirty columns re-read, the rest renumbered): each carried graph
/// equals the graph a fresh `Fauna` builds whole on the edited world, and the splice ran.
#[test]
#[ignore = "needs the seam lines in encounter.rs (WRAP-FAUNA-PORT join: row_key, label_on, the A* bound)"]
fn the_splice_after_seam_chunk_edits_matches_a_whole_build() {
    let (w, d, h) = (96u32, 70u32, 16u32);
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    let mut world = seam_world(w, d, h);
    let mut fauna = Fauna::new(c.clone());
    fauna.set_route_export(RouteExport::Local);
    let who = walkers();
    for &f in &who {
        let _ = fauna.routes(&world.view(), f);
    }
    for (what, cols) in [
        ("dig on the last row", vec![(50u32, d - 1), (51, d - 1)]),
        ("dig on the first row", vec![(60, 0), (61, 0)]),
        ("dig at the corner", vec![(w - 1, d - 1), (0, 0)]),
    ] {
        for &(x, z) in &cols {
            let t = top(&world, x, z);
            for y in [t, t - 1] {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
            }
        }
        world.step_with(1);
        fauna.tick += 1;
        let view = world.view();
        let mut fresh = Fauna::new(c.clone());
        fresh.set_route_export(RouteExport::Local);
        for &f in &who {
            let got = fauna.routes(&view, f);
            let want = fresh.routes(&view, f);
            if let Some(why) = got.differs_from(&want) {
                panic!("{what}: {f:?}'s carried graph differs from a whole build: {why}");
            }
        }
    }
    assert!(fauna.route_stats().terrain_spliced > 0, "the graphs were carried across the edits");
}

/// A plateau whose rows straddle the z seam (`d - 3 ..= 2`), its cliff higher than any step, is
/// its own component with a z extent of 5 rows (the arc across the seam, not the 0..d - 1 a
/// ring's min and max would read); flooding its seam row, then its row 2, and drying them again
/// keep the labels a fresh labelling's, with the extent shrinking and growing as an arc.
#[test]
#[ignore = "needs the seam lines in encounter.rs (WRAP-FAUNA-PORT join: row_key, label_on, the A* bound)"]
fn a_component_across_the_z_seam_has_an_arc_extent_and_repairs_as_a_fresh_labelling() {
    let (w, d, h) = (40u32, 40u32, 16u32);
    let c = FaunaConfig::default();
    let rows = |z: u32| z >= d - 3 || z <= 2;
    let high = G + 8;
    let world = world_of(w, d, h, Topology::Torus, |x, z| if (10..20).contains(&x) && rows(z) { high } else { G });
    let view = world.view();
    // A walker that does not climb, whose step the cliff is past.
    let v = view.config.voxel_m;
    let walker = walkers().into_iter().find(|&f| !c.founder(f).climbs_walls && c.founder(f).step_limits(v).mutual() < high - G).expect("fixture: a walker the cliff stops");
    let l0 = RouteL0::build(&view, &lineages(&c, v, &[walker]), 1);
    let g0 = graphs_of(&view, &l0).remove(0);
    let on_top: Vec<usize> = (0..g0.faces.len()).filter(|&i| g0.faces[i].y == high).collect();
    assert!(!on_top.is_empty(), "fixture: nodes on the plateau");
    // Many no-op flips (each node as it is) take the whole relabelling, so the labels are the
    // torus's own from here, whatever the graph was built with.
    let noop: Vec<(u32, bool)> = (0..g0.faces.len() as u32).map(|i| (i, false)).collect();
    let (g, _) = g0.rewet(&noop);
    assert_eq!(g.labels_differ(), None, "relabelled whole");
    let id = g.components[on_top[0]];
    assert!(on_top.iter().all(|&i| g.components[i] == id), "fixture: the plateau is one component");
    let ext = |g: &RouteGraph| g.extents()[&g.components[on_top.iter().copied().find(|&i| g.is_node(i)).expect("a node left")]];
    assert_eq!(ext(&g).1, 5, "the plateau's rows d - 3 ..= 2 are an arc of 5 across the seam");
    let row = |g: &RouteGraph, z: u32| -> Vec<(u32, bool)> { on_top.iter().filter(|&&i| g.faces[i].z == z).map(|&i| (i as u32, true)).collect() };
    let (g1, r1) = g.rewet(&row(&g, 2));
    assert!(r1.local, "a row's flips are repaired locally");
    assert_eq!(g1.labels_differ(), None, "row 2 flooded: the labels a fresh labelling's");
    assert_eq!(ext(&g1).1, 4, "row 2 flooded: rows d - 3 ..= 1");
    let (g2, _) = g1.rewet(&row(&g1, 0));
    assert_eq!(g2.labels_differ(), None, "row 0 flooded too: the labels a fresh labelling's");
    let dry = |flips: Vec<(u32, bool)>| flips.into_iter().map(|(i, _)| (i, false)).collect::<Vec<_>>();
    let (g3, _) = g2.rewet(&dry(row(&g2, 0)));
    assert_eq!(g3.labels_differ(), None, "row 0 dried: the labels a fresh labelling's");
    let (g4, _) = g3.rewet(&dry(row(&g3, 2)));
    assert_eq!(g4.labels_differ(), None, "row 2 dried: the labels a fresh labelling's");
    assert_eq!(ext(&g4).1, 5, "dried again: the arc of 5");
}

/// [`row_key`] is [`crate::encounter::row_entry_key`] on a ring, for every step and climb
/// between neighbouring columns; on a torus it keys a seam edge by its owner in the last row.
#[test]
fn the_row_key_is_the_rings_on_a_ring_and_owns_the_seam_from_the_last_row() {
    let (w, d) = (6u32, 5u32);
    let ring = cubarium_voxel::Wrap::ring(w, d);
    let s = |x, y, z| Site { x, y, z };
    for z in 0..d {
        for x in 0..w {
            let i = s(x, 2, z);
            for (dx, dz) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let Some((nx, nz)) = ring.step(x, z, dx, dz) else { continue };
                for ny in [1, 2, 3] {
                    let n = s(nx, ny, nz);
                    for climb in [false, true] {
                        if climb && ny == 2 {
                            continue;
                        }
                        assert_eq!(row_key(i, n, ring, climb), crate::encounter::row_entry_key(i, n, w, climb), "{i:?} -> {n:?}, climb {climb}");
                    }
                }
            }
        }
    }
    let torus = cubarium_voxel::Wrap::torus(w, d);
    let (last, first) = (s(3, 2, d - 1), s(3, 2, 0));
    let key = crate::encounter::site_key;
    assert_eq!(row_key(last, first, torus, false), (key(last), 1, 2), "the last row owns its +z step");
    assert_eq!(row_key(first, last, torus, false), (key(last), 1, 2), "read from the first row too");
    let (foot, top) = (s(3, 1, d - 1), s(3, 4, 0));
    assert_eq!(row_key(foot, top, torus, true), (key(foot), 2, 0), "a climb from the last row to the first is +z");
    assert_eq!(row_key(top, foot, torus, true), (key(foot), 2, 0));
    let (foot, top) = (s(3, 1, 0), s(3, 4, d - 1));
    assert_eq!(row_key(foot, top, torus, true), (key(foot), 3, 0), "a climb from the first row to the last is -z");
}

/// The columns near a flipped cell in row 0 include rows `d - r ..` across the seam on a torus,
/// none of them on a ring; the list holds exactly the map's columns, by row then column.
#[test]
fn near_columns_of_a_seam_flip_wrap_on_a_torus() {
    let (w, d, h, r) = (12u32, 10u32, 6u32, 2u32);
    for topology in [Topology::Torus, Topology::Ring] {
        let c = fixture::config(w, h, d, topology);
        let cell = c.index(5, 2, 0);
        let (near, list) = near_list(&c, &[cell], r);
        let rows: BTreeSet<u32> = list.iter().map(|&(_, z)| z).collect();
        let want: BTreeSet<u32> = if topology == Topology::Torus { [d - 2, d - 1, 0, 1, 2].into() } else { [0, 1, 2].into() };
        assert_eq!(rows, want, "{topology:?}: the rows within {r} of row 0");
        assert_eq!(list.len(), near.iter().filter(|&&b| b).count(), "{topology:?}: the list is the map's columns");
        assert!(list.iter().all(|&(x, _)| (3..=7).contains(&x)), "{topology:?}: columns 3 ..= 7");
        assert!(list.windows(2).all(|p| (p[0].1, p[0].0) < (p[1].1, p[1].0)), "{topology:?}: by row then column");
    }
}
