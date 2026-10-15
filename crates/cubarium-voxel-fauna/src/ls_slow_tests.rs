//! **LS-SLOW: the island reading, cheap and the same.** An adult loftstrider stranded on a
//! high mesa (wide world, seed 1) had its way back on searched over the whole mesa, and every
//! face of that search walked the mesa's component again for every candidate node
//! ([`RouteGraph::island`]): 3.5 s a search. The reading now comes from each component's
//! extent, measured when the graph is built.
//!
//! The laws: the reading is the walk's ([`RouteGraph::island_walk`]) for every node and every
//! square, a component across the ring's seam included; a body on a mesa that is an island is
//! off its graph with no walking way back on, and its jump down lands where the graph is
//! reached; a rim round the mesa leaves it no jump, and a gap in the rim gives it the jump
//! through the gap only — never a way through the wall.
//!
//! The scene is built from the lineage's own geometry (its disc, its step, its island square)
//! at 0.25 m; the jump's reach is set by the case. No default, ratio or verdict is asserted.

use crate::{FaunaConfig, Founder, RouteGraph};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::Site;

const V: f64 = 0.25;
const LS: Founder = Founder::Loftstrider;
/// The support face of a plain column: rock at `y = 1..=2`.
const FLOOR: u32 = 2;

/// The adult loftstrider's geometry at `V`: radius, headroom, step, wade, its own columns,
/// its island square.
struct Geo {
    r: f64,
    headroom: u32,
    step: crate::StepLimits,
    wade: f64,
    own: u32,
    side: u32,
}

fn geo(c: &FaunaConfig) -> Geo {
    let p = c.founder(LS);
    let b = p.adult_body();
    let r = b.footprint_radius();
    let own = (r / V).ceil() as u32;
    Geo { r, headroom: b.headroom_voxels(V), step: p.step_limits(V), wade: p.wade_depth_m(&b), own, side: RouteGraph::island_side(own) }
}

/// A mesa's height over the floor: past the step down, within the case's jump.
fn mesa_rise(g: &Geo) -> u32 {
    g.step.down + 2
}

fn rock(w: &mut World, xs: std::ops::RangeInclusive<i64>, zs: std::ops::RangeInclusive<u32>, ys: std::ops::RangeInclusive<u32>) {
    let width = i64::from(w.config().width);
    for z in zs {
        for x in xs.clone() {
            for y in ys.clone() {
                w.apply(WorldCommand::SetMaterial { x: x.rem_euclid(width), y, z, material: Material::Rock });
            }
        }
    }
}

fn plain(g: &Geo, width: u32, depth: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: FLOOR + mesa_rise(g) + g.headroom + 4,
        depth,
        voxel_m: V,
        seed: 11,
        day: DayClock { start_hour: 12.0, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    rock(&mut w, 0..=i64::from(width) - 1, 0..=depth - 1, 1..=FLOOR);
    w
}

/// A mesa `n` columns square with its near corner at `(x0, z0)` (x wraps), `mesa_rise` over
/// the floor.
fn mesa(w: &mut World, g: &Geo, x0: i64, z0: u32, nx: u32, nz: u32) {
    rock(w, x0..=x0 + i64::from(nx) - 1, z0..=z0 + nz - 1, FLOOR + 1..=FLOOR + mesa_rise(g));
}

/// The mesa's width: inside the island square, with room for the disc and a rim.
fn mesa_cols(g: &Geo) -> u32 {
    g.side - 4
}

/// The reading is the walk's: for every node of a world holding open floor, a mesa inside the
/// island square, a mesa inside it across the ring's seam, and a platform wider than it across
/// the seam, at squares round the lineage's own (and squares of half the ring and more, which
/// take the walk itself).
#[test]
fn island_reads_every_component_as_its_walk_does() {
    let c = FaunaConfig::default();
    let g = geo(&c);
    let n = mesa_cols(&g);
    assert!(n > 2 * g.own + 1, "fixture: the disc stands on the mesa");
    let width = 4 * g.side;
    let row = n + 2 * g.own + 2;
    let mut w = plain(&g, width, 3 * row + g.own + 2);
    let z = |k: u32| g.own + 2 + k * row;
    mesa(&mut w, &g, i64::from(width / 2), z(0), n, n);
    mesa(&mut w, &g, -i64::from(n / 2), z(1), n, n);
    mesa(&mut w, &g, -i64::from(g.side / 2) - 3, z(2), g.side + 6, n);
    let view = w.view();
    let graph = c.walking_graph(&view, c.founder(LS));
    let sides = [1, 3, g.own, g.side - 1, g.side, g.side + 1, 2 * g.side, width / 2, width / 2 + 1, width];
    let (mut islands, mut open) = (0usize, 0usize);
    for i in 0..graph.faces.len() {
        for &s in &sides {
            let walk = graph.island_walk(i, s);
            assert_eq!(graph.island(i, s), walk, "node {i} {:?}, square {s}", graph.faces[i]);
            if s == g.side {
                if walk { islands += 1 } else { open += 1 }
            }
        }
    }
    // Each scene part is there, read at the lineage's own square.
    let top = FLOOR + mesa_rise(&g);
    let on = |x: i64, zz: u32| {
        let s = Site { x: x.rem_euclid(i64::from(width)) as u32, y: top, z: zz + n / 2 };
        graph.face(s).unwrap_or_else(|| panic!("fixture: a node on {s:?}"))
    };
    assert!(graph.island(on(i64::from(width / 2 + n / 2), z(0)), g.side), "fixture: the mesa is an island");
    assert!(graph.island(on(0, z(1)), g.side), "fixture: the mesa across the seam is an island");
    assert!(!graph.island(on(0, z(2)), g.side), "fixture: the platform across the seam is wider than the square");
    assert!(islands > 0 && open > 0, "fixture: both readings");
}

/// The mesa scene: one mesa in open floor, the body at its centre; `rim` raises a wall a column
/// thick round the mesa's edge, `gap` leaves a gap in the rim's `+x` side, its columns along z.
fn mesa_scene(g: &Geo, rim: bool, gap: Option<std::ops::RangeInclusive<u32>>) -> (World, Site, (f64, f64), u32) {
    let n = mesa_cols(g);
    let width = 3 * g.side + n;
    let depth = n + 2 * (g.side + 2);
    let (x0, z0) = (g.side + 2, g.side + 2);
    let mut w = plain(g, width, depth);
    mesa(&mut w, g, i64::from(x0), z0, n, n);
    let top = FLOOR + mesa_rise(g);
    if rim {
        let wall = top + 1..=top + g.headroom + 1;
        let (x1, z1) = (x0 + n - 1, z0 + n - 1);
        rock(&mut w, i64::from(x0)..=i64::from(x1), z0..=z0, wall.clone());
        rock(&mut w, i64::from(x0)..=i64::from(x1), z1..=z1, wall.clone());
        rock(&mut w, i64::from(x0)..=i64::from(x0), z0..=z1, wall.clone());
        for z in z0..=z1 {
            if !gap.as_ref().is_some_and(|gp| gp.contains(&z)) {
                rock(&mut w, i64::from(x1)..=i64::from(x1), z..=z, wall.clone());
            }
        }
    }
    let (cx, cz) = (x0 + n / 2, z0 + n / 2);
    let site = Site { x: cx, y: top, z: cz };
    (w, site, ((f64::from(cx) + 0.5) * V, (f64::from(cz) + 0.5) * V), x0 + n - 1)
}

/// The case's jump: the mesa's rise and a little more, in layers.
fn reach(g: &Geo) -> u32 {
    mesa_rise(g) + 2
}

/// **A body on a mesa that is an island is off its graph**: no node it is on, no walking way
/// back on (the mesa's edges drop past its step), and its jump down lands on the floor, where
/// the graph is reached and not on an island.
#[test]
fn a_body_on_an_island_mesa_is_off_its_graph_and_jumps_down_to_it() {
    let c = FaunaConfig::default();
    let g = geo(&c);
    let (w, site, xz, _) = mesa_scene(&g, false, None);
    let view = w.view();
    let graph = c.walking_graph(&view, c.founder(LS));
    let me = graph.face(site).expect("fixture: a node at the mesa's centre");
    assert!(graph.island(me, g.side), "fixture: the mesa is an island");
    assert_eq!(graph.node_under(&view, site, xz, g.r, g.headroom, g.step, g.wade, g.own), None, "off its graph");
    assert_eq!(graph.way_on(&view, site, xz, g.r, g.headroom, g.step, g.wade, g.own, 2 * g.side), None, "no walking way back on");
    let d = graph
        .drop_way(&view, site, xz, g.r, g.headroom, g.step, reach(&g), g.wade, g.own, 2 * g.side)
        .expect("a jump down off the mesa");
    assert_eq!(d.land.y, FLOOR, "it lands on the floor");
    let land = graph.node_under(&view, d.land, d.landing(V, w.config().width), g.r, g.headroom, g.step, g.wade, g.own);
    assert!(land.is_some_and(|j| !graph.island(j, g.side)), "the graph is reached where it lands: {d:?}");
}

/// **No way through a wall**: a rim round the mesa, over the body's headroom, leaves it no
/// walking way and no jump; a gap in the rim gives it the jump, out over a column of the gap.
#[test]
fn a_rim_round_the_mesa_leaves_no_jump_and_a_gap_the_jump_through_it() {
    let c = FaunaConfig::default();
    let g = geo(&c);
    let cols = 2 * g.side;
    let (w, site, xz, _) = mesa_scene(&g, true, None);
    let view = w.view();
    let graph = c.walking_graph(&view, c.founder(LS));
    assert!(graph.face(site).is_some_and(|i| graph.island(i, g.side)), "fixture: the rimmed mesa is an island");
    assert_eq!(graph.node_under(&view, site, xz, g.r, g.headroom, g.step, g.wade, g.own), None, "off its graph");
    assert_eq!(graph.way_on(&view, site, xz, g.r, g.headroom, g.step, g.wade, g.own, cols), None, "no way through the rim");
    assert_eq!(graph.drop_way(&view, site, xz, g.r, g.headroom, g.step, reach(&g), g.wade, g.own, cols), None, "no jump over the rim");

    let mid = site.z;
    let gap = mid - g.own - 1..=mid + g.own + 1;
    let (w, site, xz, rim_x) = mesa_scene(&g, true, Some(gap.clone()));
    let view = w.view();
    let graph = c.walking_graph(&view, c.founder(LS));
    assert_eq!(graph.way_on(&view, site, xz, g.r, g.headroom, g.step, g.wade, g.own, cols), None, "still no walking way");
    let d = graph
        .drop_way(&view, site, xz, g.r, g.headroom, g.step, reach(&g), g.wade, g.own, cols)
        .expect("a jump through the gap");
    assert!(gap.contains(&d.edge.z) && d.edge.x > rim_x, "out over the gap: {d:?}");
    assert!(d.land.x > rim_x && d.land.y == FLOOR, "onto the floor past the gap: {d:?}");
}
