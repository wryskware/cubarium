//! **ROUTE-GRAPH: the live walking graph is the fresh one, at every read.**
//!
//! [`Fauna::routes`] keeps each lineage's walking graph current instead of rebuilding it
//! every `route_refresh_s`: a terrain graph rebuilt only when the terrain changes, and the
//! nodes' wadeability re-read once a tick ([`crate::RouteTerrain`]). These tests drive seeded
//! worlds through water rising and falling (a pond filled, a shower, a drain dug) and terrain
//! edits, and at every check point compare the kept graph with a fresh
//! [`crate::FaunaConfig::walking_graph`] build — nodes, index, edges, line edges, components,
//! sizes and extents ([`RouteGraph::differs_from`]) — for every lineage. Nothing tuned is
//! asserted: the fixtures are random terrain, and the checks are equalities and counts of
//! what changed.

use std::sync::Arc;

use crate::{Activity, Fauna, FaunaConfig, Founder, RouteGraph};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const V: f64 = 0.125;
const W: u32 = 56;
const D: u32 = 30;
const H: u32 = 40;

/// A small deterministic generator (xorshift), so each seed is one world.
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

fn set(world: &mut World, x: u32, y: u32, z: u32, material: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material });
}

/// Rolling ground with a pond dug into it, a wall across part of the strip, a ledge over
/// the floor (two support faces in one column) and a raised shelf: shapes that give every
/// lineage nodes, steps, tight edges, a climber's walls and water to wade or not.
fn world(seed: u64) -> (World, Pond) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66);
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, seed, ..VoxelConfig::default() });
    let mut top = vec![3u32; (W * D) as usize];
    for z in 0..D {
        for x in 0..W {
            top[(z * W + x) as usize] = 3 + u32::from(rng.below(5) == 0);
        }
    }
    // A raised shelf, one or two voxels up.
    let (sx, sz, rise) = (rng.below(u64::from(W)) as u32, rng.below(u64::from(D / 2)) as u32, 1 + rng.below(2) as u32);
    for z in sz..(sz + 8).min(D) {
        for x in sx..sx + 14 {
            top[(z * W + x % W) as usize] += rise;
        }
    }
    // The pond: a basin two to four voxels deep.
    let pond = Pond {
        x0: (sx + 20 + rng.below(10) as u32) % W,
        z0: 4 + rng.below(u64::from(D - 16)) as u32,
        w: 8 + rng.below(6) as u32,
        d: 6 + rng.below(4) as u32,
        floor: 0,
    };
    let floor = 1 + rng.below(2) as u32;
    for z in pond.z0..pond.z0 + pond.d {
        for x in pond.x0..pond.x0 + pond.w {
            top[(z * W + x % W) as usize] = floor;
        }
    }
    for z in 0..D {
        for x in 0..W {
            for y in 0..=top[(z * W + x) as usize] {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Soil });
            }
        }
    }
    // A wall across part of the strip.
    let wx = (pond.x0 + pond.w + 4 + rng.below(6) as u32) % W;
    for z in 0..D / 2 + rng.below(u64::from(D / 3)) as u32 {
        for y in 1..10 {
            set(&mut world, wx, y, z, Material::Rock);
        }
    }
    // A ledge over the floor.
    let (lx, lz) = ((wx + 6) % W, rng.below(u64::from(D - 6)) as u32);
    for z in lz..lz + 5 {
        for x in lx..lx + 6 {
            set(&mut world, x % W, 9, z, Material::Rock);
        }
    }
    (world, Pond { floor, ..pond })
}

#[derive(Clone, Copy, Debug)]
struct Pond {
    x0: u32,
    z0: u32,
    w: u32,
    d: u32,
    floor: u32,
}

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

/// What the check points saw: graphs compared, graphs that changed between two check points
/// of a lineage, and the kept graph's `Arc`s.
#[derive(Default)]
struct Tally {
    checks: usize,
    changed: usize,
    nodes_changed_by_water: usize,
}

/// Every lineage's kept graph against a fresh build of the world as it stands, and its `Arc`
/// against the last one handed out: new exactly when the graph changed.
fn check(fauna: &mut Fauna, world: &World, last: &mut [Option<(Arc<RouteGraph>, RouteGraph)>], tally: &mut Tally, at: &str) {
    let view = world.view();
    for f in Founder::ALL {
        let kept = fauna.routes(&view, f);
        let fresh = fauna.config.walking_graph(&view, fauna.config.founder(f));
        if let Some(d) = kept.differs_from(&fresh) {
            panic!("{at}: {f:?}'s kept graph is not the fresh one: {d}");
        }
        // Read again in the same tick: the same graph, nothing re-derived.
        assert!(Arc::ptr_eq(&kept, &fauna.routes(&view, f)), "{at}: {f:?} read twice in a tick");
        if let Some((arc, graph)) = &last[f.index()] {
            let same = graph.differs_from(&fresh).is_none();
            assert_eq!(Arc::ptr_eq(arc, &kept), same, "{at}: {f:?}'s graph Arc is new exactly when the graph changed (same = {same})");
            if !same {
                tally.changed += 1;
                if graph.faces.len() != fresh.faces.len() {
                    tally.nodes_changed_by_water += 1;
                }
            }
        }
        tally.checks += 1;
        last[f.index()] = Some((kept, fresh));
    }
    fauna.tick += 1;
}

fn steps(world: &mut World, n: usize) {
    for _ in 0..n {
        world.step_with(1);
    }
}

/// Across seeds: a pond filled in pours (each a step past the last), the water settling,
/// a shower and its drying, the pond drained through a cut and the cut filled, and a
/// ledge removed. At every check point every lineage's kept graph is the fresh build, and its
/// `Arc` is replaced exactly when the graph changed. The terrain graph is rebuilt only on the
/// terrain edits. The kept graphs read the water through the shared read
/// (`encounter::RouteWater`) and bring back the graph before a change when the water does.
#[test]
fn the_kept_walking_graph_is_the_fresh_one_through_water_and_terrain_changes() {
    let mut total = Tally::default();
    let mut reuses = 0;
    for seed in [1u64, 2, 3] {
        let (mut world, pond) = world(seed);
        let mut fauna = Fauna::new(config());
        let mut last: Vec<Option<(Arc<RouteGraph>, RouteGraph)>> = (0..Founder::COUNT).map(|_| None).collect();
        let mut tally = Tally::default();
        check(&mut fauna, &world, &mut last, &mut tally, &format!("s{seed} start"));
        let builds = fauna.route_stats().terrain_builds;
        assert_eq!(builds, Founder::COUNT as u64, "s{seed}: one terrain graph per lineage");
        // Fill the pond in pours: its depth passes every lineage's wade depth on the way up.
        let cell = V * V * V;
        for pour in 0..8 {
            for z in pond.z0..pond.z0 + pond.d {
                for x in pond.x0..pond.x0 + pond.w {
                    world.apply(WorldCommand::AddWater { x: i64::from(x), y: pond.floor + 1, z, volume_m3: 0.6 * cell });
                }
            }
            steps(&mut world, 3);
            check(&mut fauna, &world, &mut last, &mut tally, &format!("s{seed} pour {pour}"));
        }
        for k in 0..6 {
            steps(&mut world, 10);
            check(&mut fauna, &world, &mut last, &mut tally, &format!("s{seed} settle {k}"));
        }
        // A shower over the whole strip, then its drying.
        for k in 0..6 {
            world.apply(WorldCommand::RainPulse { volume_m3: 0.004 * f64::from(W * D) * V * V });
            steps(&mut world, 1);
            check(&mut fauna, &world, &mut last, &mut tally, &format!("s{seed} shower {k}"));
        }
        for k in 0..6 {
            steps(&mut world, 8);
            check(&mut fauna, &world, &mut last, &mut tally, &format!("s{seed} after shower {k}"));
        }
        assert_eq!(fauna.route_stats().terrain_builds, builds, "s{seed}: water alone rebuilds no terrain graph");
        // Drain the pond: a cut from its east side, down below its floor.
        let cz = pond.z0 + pond.d / 2;
        for x in pond.x0 + pond.w..pond.x0 + pond.w + 6 {
            for y in pond.floor + 1..H - 1 {
                set(&mut world, x % W, y, cz, Material::Air);
            }
            set(&mut world, x % W, pond.floor, cz, Material::Air);
        }
        check(&mut fauna, &world, &mut last, &mut tally, &format!("s{seed} cut"));
        assert_eq!(fauna.route_stats().terrain_builds, builds + Founder::COUNT as u64, "s{seed}: a terrain edit rebuilds each terrain graph once");
        for k in 0..6 {
            steps(&mut world, 10);
            check(&mut fauna, &world, &mut last, &mut tally, &format!("s{seed} drain {k}"));
        }
        // Fill the cut again and take the ledge away.
        for x in pond.x0 + pond.w..pond.x0 + pond.w + 6 {
            set(&mut world, x % W, pond.floor, cz, Material::Soil);
        }
        for y in 0..H - 1 {
            for z in 0..D {
                for x in 0..W {
                    if y == 9 && world.view().material_at(i64::from(x), y, z) == Material::Rock && !world.view().is_solid(i64::from(x), 8, z) {
                        set(&mut world, x, y, z, Material::Air);
                    }
                }
            }
        }
        check(&mut fauna, &world, &mut last, &mut tally, &format!("s{seed} refill"));
        for k in 0..4 {
            steps(&mut world, 10);
            check(&mut fauna, &world, &mut last, &mut tally, &format!("s{seed} end {k}"));
        }
        reuses += fauna.route_stats().reuses;
        total.checks += tally.checks;
        total.changed += tally.changed;
        total.nodes_changed_by_water += tally.nodes_changed_by_water;
    }
    // The fixture moved the graphs: water changed some lineage's nodes, so the equality above
    // was tested on graphs that changed, not only on still ones.
    assert!(total.nodes_changed_by_water > 0, "fixture: water changed some graph's nodes ({} checks)", total.checks);
    // And some change brought back the graph before it (a node toggling about its wade
    // depth), so that path was checked against the fresh build too.
    assert!(reuses > 0, "fixture: some change brought back the graph before it");
}

/// A hunter's route field is kept while its graph is unchanged and recomputed when the
/// graph changes (`Fauna::hunt_path`, keyed on the graph's `Arc`): water rising over part of
/// the graph replaces the graph, and with it the field.
#[test]
fn a_route_field_lasts_until_its_graph_changes() {
    let (mut world, pond) = world(4);
    let mut fauna = Fauna::new(config());
    let f = Founder::Chorister;
    let g0 = fauna.routes(&world.view(), f);
    let goal = (0..g0.faces.len()).max_by_key(|&i| g0.component_len(i)).expect("fixture: the graph has nodes");
    let field0 = fauna.hunt_path(&g0, 1, goal, 40);
    // Ticks pass with nothing changed: the same graph, the same field.
    for _ in 0..5 {
        steps(&mut world, 1);
        fauna.tick += 1;
        let g = fauna.routes(&world.view(), f);
        assert!(Arc::ptr_eq(&g, &g0), "an unchanged world keeps its graph");
        assert!(Arc::ptr_eq(&fauna.hunt_path(&g, 1, goal, 40), &field0), "an unchanged graph keeps its field");
    }
    // Flood the pond past the hound's wade depth.
    let wade = fauna.config.founder(f).wade_depth_m(&fauna.config.founder(f).adult_body());
    let layers = (wade / V).ceil() as u32 + 2;
    for y in pond.floor + 1..=pond.floor + layers {
        for z in pond.z0..pond.z0 + pond.d {
            for x in pond.x0..pond.x0 + pond.w {
                world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: V * V * V });
            }
        }
    }
    steps(&mut world, 1);
    fauna.tick += 1;
    let g1 = fauna.routes(&world.view(), f);
    assert!(g1.differs_from(&g0).is_some(), "fixture: the flood changes the hound's graph");
    assert!(!Arc::ptr_eq(&g1, &g0), "a changed graph is a new Arc");
    let goal1 = g1.face(g0.faces[goal]).unwrap_or(0);
    let field1 = fauna.hunt_path(&g1, 1, goal1, 40);
    assert!(!Arc::ptr_eq(&field1, &field0), "a changed graph recomputes the field");
    assert_eq!(*field1, g1.distances(goal1, 40), "the field is the new graph's");
}

/// PATH-S1: the terrain graph keys on solidity (`VoxelView::solid_cache_key`), not on every
/// material change. Soil turned to rock (and back), and same-material writes, move the
/// terrain version and rebuild no terrain graph — and the kept graph is still the fresh build,
/// so solidity really is all the graph reads. One cell dug out rebuilds each lineage's
/// terrain graph exactly once. A cloned world and a decoded world read under keys of their
/// own: each rebuilds every lineage, and its graph is its own fresh build. Catches the route
/// cache still keyed on `terrain_version` (rebuilding on soil ↔ rock), a solid key that misses
/// a flip (a stale graph after the dig), and a key shared across worlds.
#[test]
fn the_terrain_graph_is_rebuilt_exactly_when_solidity_moves() {
    let (mut world, pond) = world(5);
    let mut fauna = Fauna::new(config());
    let mut last: Vec<Option<(Arc<RouteGraph>, RouteGraph)>> = (0..Founder::COUNT).map(|_| None).collect();
    let mut tally = Tally::default();
    let lineages = Founder::COUNT as u64;
    check(&mut fauna, &world, &mut last, &mut tally, "start");
    let builds = fauna.route_stats().terrain_builds;
    assert_eq!(builds, lineages, "one terrain graph per lineage");
    // Non-flips: every top soil cell of a band across the strip to rock, then half of them
    // back to soil, written twice, and one back to rock.
    let (solid0, terrain0) = (world.solid_version(), world.terrain_version());
    let top = |world: &World, x: u32, z: u32| (1..H).rev().find(|&y| world.view().is_solid(i64::from(x), y, z));
    let band: Vec<(u32, u32, u32)> = (0..W)
        .flat_map(|x| (0..D).step_by(3).map(move |z| (x, z)))
        .filter_map(|(x, z)| top(&world, x, z).map(|y| (x, y, z)))
        .filter(|&(x, y, z)| world.view().material_at(i64::from(x), y, z) == Material::Soil)
        .collect();
    assert!(band.len() > W as usize, "fixture: a band of top soil ({} cells)", band.len());
    for &(x, y, z) in &band {
        set(&mut world, x, y, z, Material::Rock);
    }
    for &(x, y, z) in band.iter().step_by(2) {
        set(&mut world, x, y, z, Material::Soil);
        set(&mut world, x, y, z, Material::Soil);
    }
    let (x0, y0, z0) = band[1];
    set(&mut world, x0, y0, z0, Material::Rock);
    check(&mut fauna, &world, &mut last, &mut tally, "rock back to soil, and repeats");
    assert!(world.terrain_version() > terrain0, "fixture: the terrain version moved");
    assert_eq!(world.solid_version(), solid0, "no write flipped solidity");
    assert_eq!(fauna.route_stats().terrain_builds, builds, "soil ↔ rock rebuilds no terrain graph");
    // One flip: a cell dug out of the ground beside the pond.
    let (dx, dz) = ((pond.x0 + pond.w / 2) % W, pond.z0 + pond.d + 1);
    let dy = top(&world, dx, dz).expect("fixture: ground beside the pond");
    set(&mut world, dx, dy, dz, Material::Air);
    assert_eq!(world.solid_version(), solid0 + 1, "fixture: one flip");
    check(&mut fauna, &world, &mut last, &mut tally, "dig");
    assert_eq!(fauna.route_stats().terrain_builds, builds + lineages, "one flip rebuilds each lineage once");
    // A clone and a decoded copy: same terrain, their own keys.
    for (name, other) in [("clone", world.clone()), ("decoded", World::load(&world.save()).expect("round trip"))] {
        let before = fauna.route_stats().terrain_builds;
        fauna.tick += 1;
        let view = other.view();
        for f in Founder::ALL {
            let graph = fauna.routes(&view, f);
            // The same terrain and water as `world`, whose kept graph was checked fresh above.
            let (_, fresh) = last[f.index()].as_ref().expect("checked");
            if let Some(d) = graph.differs_from(fresh) {
                panic!("{name}: {f:?}'s graph is not the original world's: {d}");
            }
        }
        assert_eq!(fauna.route_stats().terrain_builds, before + lineages, "a {name} world rebuilds every lineage");
    }
}
