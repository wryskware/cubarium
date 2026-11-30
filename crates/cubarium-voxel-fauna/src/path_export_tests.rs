//! **PATH-EXPORT: a lineage's route graph carried across a terrain edit**, tested through
//! `Fauna::routes` and the step's batched warm (`Fauna::warm_routes`).
//!
//! The oracle is independent of the L0 and of the splice: after every edit, each lineage's
//! live graph is built from the world by the monolithic build
//! ([`RouteTerrain::oracle_for_walking`]), its water applied by `wadeable` and labelled whole
//! ([`RouteTerrain::graph`]); the graph a layer hands out must be the same graph
//! (`RouteGraph::differs_from`: nodes, index, rows and line rows in order, components, sizes,
//! canonical extents) and its own labels a fresh labelling's (`labels_differ`). Two layers
//! follow every edit: one asking lineage by lineage, one in the step's batch on the pool. Each
//! test also checks the splice ran (the stats count carried graphs), so a fallback to the
//! whole path cannot pass for it. The component expectations come from the geometry (a
//! trench deeper than any step cuts the ground for a walker that does not climb). Nothing
//! tuned is pinned; randomness is seeded.

use std::sync::Arc;

use crate::{Activity, Fauna, FaunaConfig, Founder, RouteExport, RouteGraph, RouteTerrain};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::Site;

const V: f64 = 0.125;

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x % n.max(1)
    }
}

fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
}

/// Ground of soil on bedrock, `g(x, z)` high.
fn ground(w: u32, d: u32, h: u32, seed: u64, g: impl Fn(u32, u32) -> u32) -> World {
    let mut world = World::empty(VoxelConfig { width: w, height: h, depth: d, voxel_m: V, seed, ..VoxelConfig::default() });
    for z in 0..d {
        for x in 0..w {
            for y in 0..=g(x, z) {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    world.step_with(1);
    world
}

/// Every founder active, so every lineage walks.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    // Every tick, as before FAUNA-MAPS M3: these checks hold the kept graph to a fresh build at
    // every read; the clock's staleness has its own tests (`route_water_clock_tests`).
    c.teachers.route_water_every_s = 0.0;
    c
}

/// Lineages covering the small shapes (the smallest disc with a wider line disc, no step at
/// all, a mid body, the tallest small one with the largest step) and a climber; the
/// loftstrider's tall body makes the monolithic oracle too slow for a unit test.
fn founders(c: &FaunaConfig) -> Vec<Founder> {
    let mut f = vec![Founder::Blind, Founder::Bellwing, Founder::Browser, Founder::Chorister];
    if let Some(climber) = Founder::ALL.into_iter().find(|&k| k != Founder::Loftstrider && c.founder(k).climbs_walls && c.founder(k).flight.is_none()) {
        if !f.contains(&climber) {
            f.push(climber);
        }
    }
    f
}

/// The two layers following the edits, and what they handed out last.
struct Layers {
    c: FaunaConfig,
    who: Vec<Founder>,
    /// Lineage by lineage, and in one batch on the pool.
    one: Fauna,
    batch: Fauna,
    /// Per lineage, the oracle live graph at the last ask and the Arcs each layer handed out.
    last: Vec<Option<(RouteGraph, Arc<RouteGraph>, Arc<RouteGraph>)>>,
}

impl Layers {
    fn new(world: &World) -> Layers {
        let c = config();
        let who = founders(&c);
        let mut one = Fauna::new(c.clone());
        let mut batch = Fauna::new(c.clone());
        one.set_route_export(RouteExport::Local);
        batch.set_route_export(RouteExport::Local);
        batch.pool_threads = 4;
        let mut l = Layers { c, who, one, batch, last: (0..Founder::COUNT).map(|_| None).collect() };
        l.ask(world, "first");
        l
    }

    /// Carried graphs so far, by each layer.
    fn carried(&self) -> (u64, u64) {
        (self.one.route_stats().terrain_spliced, self.batch.route_stats().terrain_spliced)
    }

    /// Both layers asked for every lineage's graph on `world` as it is now, each checked
    /// against the oracle; the oracle graphs, by lineage.
    fn ask(&mut self, world: &World, what: &str) -> Vec<RouteGraph> {
        let view = world.view();
        self.one.tick += 1;
        self.batch.tick += 1;
        self.batch.warm_routes(&view, &self.who);
        let (clear, line) = (self.c.route_clearance_m, self.c.route_line_clearance_m);
        let mut out = Vec::new();
        for &f in &self.who.clone() {
            let a = self.one.routes(&view, f);
            let b = self.batch.routes(&view, f);
            let oracle = RouteTerrain::oracle_for_walking(&view, self.c.founder(f), clear, line);
            let mut keep = Vec::new();
            oracle.wadeable(&view, &mut keep);
            let live = oracle.graph(&keep);
            for (name, got) in [("one by one", &a), ("batched", &b)] {
                if let Some(why) = got.differs_from(&live) {
                    panic!("{what}: {f:?}'s graph ({name}) differs from the oracle's: {why}");
                }
                if let Some(why) = got.labels_differ() {
                    panic!("{what}: {f:?}'s graph ({name}) carries labels a fresh labelling does not: {why}");
                }
            }
            if let Some((was, a0, b0)) = &self.last[f.index()]
                && was.differs_from(&live).is_none()
            {
                assert!(Arc::ptr_eq(a0, &a) && Arc::ptr_eq(b0, &b), "{what}: {f:?}'s graph did not change, so its Arc is the one before");
            }
            self.last[f.index()] = Some((live.clone(), a, b));
            out.push(live);
        }
        out
    }
}

/// The component of the ground face on column `(x, z)` at layer `y`, if it is a node.
fn comp(g: &RouteGraph, x: u32, y: u32, z: u32) -> Option<crate::ComponentId> {
    g.component_of(Site { x, y, z })
}

#[test]
fn prepared_routes_match_cold_queries_after_water_and_terrain_changes() {
    let mut world = ground(12, 5, 131, 3, |_, _| 2);
    let c = config();
    let who = [Founder::Blind, Founder::Browser];
    let mut cold = Fauna::new(c.clone());
    let mut ready = Fauna::new(c.clone());
    for fauna in [&mut cold, &mut ready] {
        for (i, &founder) in who.iter().enumerate() {
            assert!(fauna.apply(&world, crate::Command::IntroduceFounder {
                x: 3 + i as i64 * 4, z: 2, founder,
                stores: crate::StartingStores::FULL, heading_rad: 0.0,
            }));
        }
    }
    let before = ready.save();
    ready.prepare_routes(&world.view(), 1);
    assert_eq!(ready.save(), before, "startup only builds unsaved session caches");
    let builds = ready.route_stats().terrain_builds;
    ready.prepare_routes(&world.view(), 1);
    assert_eq!(ready.route_stats().terrain_builds, builds, "an existing graph is reused");
    for stage in 0..3 {
        match stage {
            1 => { world.apply(WorldCommand::AddWater { x: 5, y: 3, z: 2, volume_m3: V.powi(3) }); }
            2 => set(&mut world, 6, 3, 2, Material::Rock),
            _ => (),
        }
        world.step_with(1);
        cold.tick += 1;
        ready.tick += 1;
        for f in who {
            let view = world.view();
            let a = cold.routes(&view, f);
            let b = ready.routes(&view, f);
            assert_eq!(a.differs_from(&b), None, "stage {stage}: cold versus startup cache");
            let oracle = RouteTerrain::oracle_for_walking(&view, c.founder(f), c.route_clearance_m, c.route_line_clearance_m);
            let mut keep = Vec::new();
            oracle.wadeable(&view, &mut keep);
            assert_eq!(b.differs_from(&oracle.graph(&keep)), None, "stage {stage}: monolithic oracle");
        }
    }
}

/// A trench dug across the ring's depth in steps at two places: after the second is through,
/// the ground between them is cut off from the rest for every lineage that does not climb
/// (no step spans it), a split far larger than the dig's neighbourhood. Then one trench is
/// bridged by filling it again over part of its length, and the two parts join. Catches a
/// split the local repair misses (a component kept whole across a cut), a merge left as two
/// components, ids or sizes or extents not moved with them, and a fallback to the whole path
/// passing for the splice.
#[test]
fn trenches_split_the_ground_and_a_fill_joins_it() {
    let (w, d, h, g) = (64u32, 40u32, 24u32, 12u32);
    let mut world = ground(w, d, h, 3, |_, _| g);
    let mut l = Layers::new(&world);
    let walkers: Vec<usize> = (0..l.who.len()).filter(|&k| !l.c.founder(l.who[k]).climbs_walls).collect();
    let deepest = walkers.iter().map(|&k| l.c.founder(l.who[k]).step_limits(V).mutual()).max().expect("fixture: a walker");
    assert!(deepest + 2 < g - 1, "fixture: the trench is deeper than any walker's step");
    let joined = |gs: &[RouteGraph], k: usize| comp(&gs[k], 30, g, 20).is_some() && comp(&gs[k], 30, g, 20) == comp(&gs[k], 60, g, 20);
    let first = l.ask(&world, "before");
    assert!(walkers.iter().all(|&k| joined(&first, k)), "fixture: the ground is one component for every walker");
    let mut last = Vec::new();
    for tx in [14u32, 44] {
        for z0 in (0..d).step_by(8) {
            for z in z0..(z0 + 8).min(d) {
                for x in tx..tx + 4 {
                    for y in 2..=g {
                        set(&mut world, x, y, z, Material::Air);
                    }
                }
            }
            world.step_with(1);
            last = l.ask(&world, &format!("trench x {tx} z {z0}.."));
        }
    }
    assert!(walkers.iter().all(|&k| !joined(&last, k)), "the two trenches cut the ground for every walker");
    for z in 12..28 {
        for x in 14..18 {
            for y in 2..=g {
                set(&mut world, x, y, z, Material::Soil);
            }
        }
    }
    world.step_with(1);
    let bridged = l.ask(&world, "bridge");
    assert!(walkers.iter().all(|&k| joined(&bridged, k)), "the bridge joins the ground again");
    let (a, b) = l.carried();
    assert!(a > 0 && b > 0, "the graphs were carried across the edits (carried {a}, {b})");
}

/// Digs and builds on the chunk borders (x 31 | 32, z 31 | 32, their corner) and across the
/// ring's seam (x 63 | 0), beside walls a climber scales on both: the dirty columns of one
/// edit lie in up to four chunks and wrap the ring, and the rows read off the L0 there take
/// edges owned across the border and the seam (steps from the -x and -z columns, climbs onto
/// a top from a foot next door). Catches a row missing an edge owned in another chunk or
/// across the seam, an index entry not renumbered in a chunk the edit did not rebuild, and
/// the numbering shifted wrongly past a border.
#[test]
fn edits_on_chunk_borders_and_the_seam_match_the_oracle() {
    let (w, d, h) = (64u32, 64u32, 20u32);
    let mut world = ground(w, d, h, 7, |x, z| 3 + u32::from((x * 7 + z * 3) % 5 == 0));
    // Walls ten high on both sides of the x border and of the seam.
    for x in [31u32, 32, w - 1, 0] {
        for z in 4..20 {
            for y in 1..=10 {
                set(&mut world, x, y, z, Material::Rock);
            }
        }
    }
    world.step_with(1);
    let mut l = Layers::new(&world);
    let edits: [(&str, Vec<(u32, u32)>, bool); 6] = [
        ("dig at the chunk corner", vec![(31, 31), (32, 31), (31, 32), (32, 32)], true),
        ("build at the chunk corner", vec![(31, 31), (32, 32)], false),
        ("dig across the seam", vec![(w - 1, 40), (0, 40), (w - 1, 41), (0, 41)], true),
        ("dig the walls' feet by the x border", vec![(30, 10), (33, 10), (30, 11), (33, 11)], true),
        ("build against the seam's walls", vec![(1, 12), (w - 2, 12)], false),
        ("dig along the z border", (20..28).flat_map(|x| [(x, 31), (x, 32)]).collect(), true),
    ];
    for (what, cols, dig) in edits {
        for (x, z) in cols {
            let top = (0..h).rev().find(|&y| world.view().is_solid(i64::from(x), y, z)).expect("bedrock");
            if dig && top > 1 {
                set(&mut world, x, top, z, Material::Air);
                set(&mut world, x, top - 1, z, Material::Air);
            } else if !dig && top + 3 < h {
                set(&mut world, x, top + 1, z, Material::Rock);
                set(&mut world, x, top + 2, z, Material::Rock);
            }
        }
        world.step_with(1);
        l.ask(&world, what);
    }
    let (a, b) = l.carried();
    assert!(a > 0 && b > 0, "the graphs were carried across the edits (carried {a}, {b})");
}

/// A pond's water raised past some lineages' wade depth and let down again between digs on
/// its shore and under it: a dig's dirty nodes are under water (masked), clean nodes flip
/// their mask at the same change, and the carried graph's mask is the water's as it stands
/// now (read this tick, as the next check would read it). Catches a carried mask taken from
/// the last check instead of the water now, a clean node's flip left out when the terrain
/// changed under it at the same tick, and a dirty node under water joined to a component.
#[test]
fn digs_by_a_pond_whose_water_rises_and_falls_match_the_oracle() {
    let (w, d, h, g) = (64u32, 40u32, 20u32, 5u32);
    let mut world = ground(w, d, h, 11, |x, z| if (8..24).contains(&x) && (8..24).contains(&z) { 2 } else { g });
    let mut l = Layers::new(&world);
    let water = |world: &mut World, layers: std::ops::RangeInclusive<u32>| {
        for y in layers {
            for z in 8..24 {
                for x in 8..24 {
                    world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: V * V * V });
                }
            }
        }
    };
    let mut masked = 0usize;
    let mut rounds: Vec<(&str, Box<dyn Fn(&mut World)>)> = Vec::new();
    rounds.push(("fill the pond and dig its shore", Box::new(move |wd: &mut World| {
        water(wd, 3..=6);
        for z in 10..14 {
            set(wd, 24, g, z, Material::Air);
            set(wd, 25, g, z, Material::Air);
        }
    })));
    rounds.push(("dig its floor under the water", Box::new(|wd: &mut World| {
        for z in 14..18 {
            for x in 14..18 {
                set(wd, x, 2, z, Material::Air);
            }
        }
    })));
    rounds.push(("raise a step in the water and add more", Box::new(move |wd: &mut World| {
        for z in 18..22 {
            set(wd, 10, 3, z, Material::Rock);
        }
        water(wd, 6..=7);
    })));
    for (what, edit) in &rounds {
        edit(&mut world);
        world.step_with(1);
        let gs = l.ask(&world, what);
        masked = masked.max(gs.iter().map(|gr| gr.faces.len() - gr.node_count()).max().unwrap_or(0));
    }
    assert!(masked > 0, "fixture: the pond masks some lineage's nodes");
    // The water let down by evaporation and flow while the shore is dug again.
    for k in 0..6 {
        for _ in 0..40 {
            world.step_with(1);
        }
        set(&mut world, 30 + k, g, 30, Material::Air);
        world.step_with(1);
        l.ask(&world, &format!("dig {k} as the water moves"));
    }
    let (a, b) = l.carried();
    assert!(a > 0 && b > 0, "the graphs were carried across the edits (carried {a}, {b})");
}

/// Many random digs and builds in a row on rolling ground with a cave and a ridge: after each,
/// both layers hand out the oracle's graphs, and the carried graphs are carried from carried
/// graphs (errors would accumulate). A few rounds ask only some lineages, so a lineage is
/// carried across several edits at once. Catches anything a single edit hides: an index or a
/// numbering that drifts, components repaired on a graph repaired before, versions of an
/// older graph.
#[test]
fn many_digs_in_a_row_match_the_oracle() {
    let (w, d, h) = (64u32, 64u32, 20u32);
    let mut world = ground(w, d, h, 19, |x, z| 3 + u32::from((x * 13 + z * 7) % 6 == 0) + u32::from((40..52).contains(&x) && (20..44).contains(&z)) * 6);
    for z in 26..38 {
        for x in 4..18 {
            set(&mut world, x, 9, z, Material::Rock);
        }
    }
    for (x, z) in [(4, 26), (17, 26), (4, 37), (17, 37)] {
        for y in 1..9 {
            set(&mut world, x, y, z, Material::Rock);
        }
    }
    world.step_with(1);
    let mut l = Layers::new(&world);
    let all = l.who.clone();
    let mut rng = Rng(0x5DEE_CE66_D1CE_4E5B);
    for round in 0..14 {
        let n = 1 + rng.below(3) as u32;
        for _ in 0..n {
            let (x, z) = (rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32);
            let top = (0..h).rev().find(|&y| world.view().is_solid(i64::from(x), y, z)).expect("bedrock");
            let size = 1 + rng.below(3) as u32;
            for dz in 0..size {
                for dx in 0..size {
                    let (xx, zz) = ((x + dx) % w, (z + dz).min(d - 1));
                    if rng.below(3) == 0 {
                        if top + 2 < h {
                            set(&mut world, xx, top + 1, zz, Material::Rock);
                        }
                    } else if top > 1 {
                        set(&mut world, xx, top, zz, Material::Air);
                    }
                }
            }
        }
        world.step_with(1);
        // Every third round only half the lineages ask.
        l.who = if round % 3 == 2 { all.iter().copied().step_by(2).collect() } else { all.clone() };
        l.ask(&world, &format!("round {round}"));
    }
    l.who = all;
    l.ask(&world, "all at the end");
    let (a, b) = l.carried();
    assert!(a > 0 && b > 0, "the graphs were carried across the edits (carried {a}, {b})");
}

/// An edit that changes only line edges: on rugged ground (steep enough that many faces are
/// no node), the seeded edits are replayed until one leaves some lineage's nodes and edges as
/// they were but moves its line edges (a whole build before and after says so), and the
/// layers carry the graphs across that edit. The live graph is then another graph whose
/// nodes and rows match the one before: catches a compare with the graph before that looks
/// at the rows and not the line rows (the old graph's `Arc` handed out again, its straight
/// lines stale).
#[test]
fn an_edit_that_moves_only_line_edges_is_carried() {
    let (w, d, h) = (48u32, 32u32, 24u32);
    let mut heights = Rng(77);
    let tops: Vec<u32> = (0..w * d).map(|_| 3 + heights.below(8) as u32).collect();
    let mut world = ground(w, d, h, 5, |x, z| tops[(z * w + x) as usize]);
    let c = config();
    let who = founders(&c);
    let (clear, line) = (c.route_clearance_m, c.route_line_clearance_m);
    let phys: Vec<&crate::FounderPhysiology> = who.iter().map(|&f| c.founder(f)).collect();
    // The terrain graphs after each edit, off an L0 patched along (PATH-S3's, equal to a
    // whole build after every update by its own tests).
    let mut l0 = crate::route_l0::RouteL0::for_walking(&world.view(), &phys, clear, line, 1);
    let mut whole = |world: &World| {
        let view = world.view();
        l0.update_with_limit(&view, 1, usize::MAX);
        (0..who.len()).map(|k| l0.terrain(&view, k, phys[k]).whole()).collect::<Vec<_>>()
    };
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let edit = |world: &mut World, rng: &mut Rng| {
        let (x, z) = (rng.below(u64::from(w)) as u32, rng.below(u64::from(d)) as u32);
        let top = (0..h).rev().find(|&y| world.view().is_solid(i64::from(x), y, z)).expect("bedrock");
        if rng.below(2) == 0 && top + 3 < h {
            set(world, x, top + 1, z, Material::Rock);
        } else if top > 1 {
            set(world, x, top, z, Material::Air);
        }
    };
    // Find the edit: replay on a copy, the graphs before and after each.
    let mut probe = world.clone();
    let mut before = whole(&probe);
    let mut found = None;
    for k in 0..400 {
        let mark = Rng(rng.0);
        edit(&mut probe, &mut rng);
        let after = whole(&probe);
        if let Some(f) = (0..who.len()).find(|&i| after[i].differs_from(&before[i]).is_some_and(|why| why.starts_with("line"))) {
            found = Some((k, mark, who[f]));
            break;
        }
        before = after;
    }
    let (k, mark, lineage) = found.expect("fixture: some seeded edit moves only a lineage's line edges");
    // Replay up to it on the world, then the layers across it.
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    for _ in 0..k {
        edit(&mut world, &mut rng);
    }
    world.step_with(1);
    let mut l = Layers::new(&world);
    let carried = l.carried();
    let mut rng = mark;
    edit(&mut world, &mut rng);
    world.step_with(1);
    l.ask(&world, &format!("edit {k}, line edges only for {lineage:?}"));
    assert!(l.carried().0 > carried.0 && l.carried().1 > carried.1, "the graphs were carried across the edit");
}
