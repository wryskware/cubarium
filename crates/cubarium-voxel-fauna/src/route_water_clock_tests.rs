//! **FAUNA-MAPS M3: the route water clock.** [`Fauna::routes`] reads the walking graphs'
//! shared water every `route_water_every_s` instead of every tick, and each lineage behind the
//! last read re-resolves its deep nodes on its turn, one lineage a tick. A terrain change
//! still reads and resolves at once; a clock of 0 is every tick, as before.
//!
//! The fixture is a rock floor with a pit, flooded after the graphs were first built: the
//! flood masks nodes for every lineage that wades. Expectations come from the clock's
//! definition (no graph moves before the period; at the period one lineage a tick catches up
//! to the fresh build) and from fresh `walking_graph` builds, never from tuned numbers.

use std::sync::Arc;

use crate::{Activity, Fauna, FaunaConfig, Founder, RouteGraph};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const V: f64 = 0.125;
const W: u32 = 40;
const D: u32 = 24;
const H: u32 = 24;
const GROUND: u32 = 8;

fn set(world: &mut World, x: u32, y: u32, z: u32, m: Material) {
    world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
}

/// Rock ground with its top at `GROUND` and a pit (floor at y = 1) in the middle.
fn pit_world() -> World {
    let mut world = World::empty(VoxelConfig { width: W, height: H, depth: D, voxel_m: V, seed: 7, ..VoxelConfig::default() });
    for z in 0..D {
        for x in 0..W {
            let top = if pit(x, z) { 1 } else { GROUND };
            for y in 0..=top {
                set(&mut world, x, y, z, if y == 0 { Material::Bedrock } else { Material::Rock });
            }
        }
    }
    world
}

fn pit(x: u32, z: u32) -> bool {
    (10..26).contains(&x) && (6..18).contains(&z)
}

/// Fill the pit to just under the rim, and let it settle a few world ticks.
fn flood(world: &mut World) {
    for z in 0..D {
        for x in 0..W {
            if pit(x, z) {
                for y in 2..GROUND {
                    world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: 0.95 * V * V * V });
                }
            }
        }
    }
    for _ in 0..3 {
        world.step_with(1);
    }
}

fn config(every_s: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.teachers.route_water_every_s = every_s;
    c
}

fn fresh(fauna: &Fauna, world: &World, f: Founder) -> RouteGraph {
    fauna.config.walking_graph(&world.view(), fauna.config.founder(f))
}

/// The lineages the flood changes: their fresh graph wet differs from their graph dry.
fn flooded_lineages(fauna: &Fauna, dry: &World, wet: &World) -> Vec<Founder> {
    Founder::ALL.into_iter().filter(|&f| fresh(fauna, dry, f).differs_from(&fresh(fauna, wet, f)).is_some()).collect()
}

/// The layer tick of the first water read: the graphs are built at tick 0 off the live world,
/// and the shared list is first read when they are next asked. TICK-TAILS: a tick on the water
/// clock's phase (`cubarium_voxel::cadence::ROUTE_WATER`), so the clock next turns over a whole
/// period later.
const FIRST_READ: u64 = cubarium_voxel::cadence::ROUTE_WATER;

/// Every lineage's graph, built on the dry world at tick 0 and caught up on the first water
/// read (taken at `FIRST_READ`, one lineage resolving a tick); then the flood. Returns the
/// layer tick reached.
fn setup(every_s: f64) -> (Fauna, World, Vec<Arc<RouteGraph>>, Vec<Founder>, u64) {
    let mut world = pit_world();
    let mut fauna = Fauna::new(config(every_s));
    for f in Founder::ALL {
        fauna.routes(&world.view(), f);
    }
    let caught = FIRST_READ + Founder::COUNT as u64;
    for t in FIRST_READ..=caught {
        fauna.tick = t;
        for f in Founder::ALL {
            fauna.routes(&world.view(), f);
        }
    }
    let dry_graphs: Vec<Arc<RouteGraph>> = Founder::ALL.into_iter().map(|f| fauna.routes(&world.view(), f)).collect();
    let dry = world.clone();
    flood(&mut world);
    let moved = flooded_lineages(&fauna, &dry, &world);
    assert!(moved.len() >= 2, "fixture: the flood changes at least two lineages' graphs ({moved:?})");
    (fauna, world, dry_graphs, moved, caught)
}

/// Before the period no graph moves; at the period the first lineage asked catches up to the
/// fresh build, and the rest follow one a tick, in the order they ask.
#[test]
fn the_flood_reaches_the_graphs_on_the_clock_one_lineage_a_tick() {
    let (mut fauna, world, dry, moved, caught) = setup(1.0);
    let every = cubarium_voxel::ticks_at_least_one(1.0);
    let next = FIRST_READ + every;
    assert!(next > caught + 1, "the clock spans the catch-up and more");
    for t in caught + 1..next {
        fauna.tick = t;
        for f in Founder::ALL {
            let g = fauna.routes(&world.view(), f);
            assert!(Arc::ptr_eq(&g, &dry[f.index()]), "tick {t}: {f:?}'s graph moved before the water clock came round");
        }
    }
    // The period: one behind lineage resolves a tick, so after `moved.len()` ticks every
    // flooded lineage holds the fresh graph, and each tick exactly one more of them does.
    let mut caught_up = 0;
    for k in 0..moved.len() as u64 {
        fauna.tick = next + k;
        let now: usize = moved
            .iter()
            .map(|&f| {
                let g = fauna.routes(&world.view(), f);
                usize::from(g.differs_from(&fresh(&fauna, &world, f)).is_none())
            })
            .sum();
        assert_eq!(now, caught_up + 1, "tick {}: one more flooded lineage resolves each tick", next + k);
        caught_up = now;
    }
    // Every lineage now holds the fresh graph.
    fauna.tick += 1;
    for f in Founder::ALL {
        let g = fauna.routes(&world.view(), f);
        assert!(g.differs_from(&fresh(&fauna, &world, f)).is_none(), "{f:?} holds the fresh graph once caught up");
    }
}

/// Read twice in one tick, a lineage gets the same graph (`routes_current` agrees): the
/// stagger decides once a tick per lineage.
#[test]
fn a_lineage_waiting_its_turn_reads_one_graph_all_tick() {
    let (mut fauna, world, _dry, moved, _) = setup(1.0);
    fauna.tick = FIRST_READ + cubarium_voxel::ticks_at_least_one(1.0);
    let first = fauna.routes(&world.view(), moved[0]);
    let second = fauna.routes(&world.view(), moved[1]);
    assert!(second.differs_from(&fresh(&fauna, &world, moved[1])).is_some(), "the second lineage waits its turn");
    assert!(Arc::ptr_eq(&second, &fauna.routes(&world.view(), moved[1])), "the same graph again this tick");
    assert!(Arc::ptr_eq(&first, &fauna.routes(&world.view(), moved[0])), "the same graph again this tick");
    let cur = fauna.routes_current(&world.view(), moved[1]).expect("checked this tick: no work");
    assert!(Arc::ptr_eq(&cur, &second));
}

/// A clock of 0 is every tick, every lineage: the next tick's graphs are the fresh ones.
#[test]
fn a_clock_of_zero_reads_every_tick() {
    let (mut fauna, world, _dry, _moved, caught) = setup(0.0);
    fauna.tick = caught + 1;
    for f in Founder::ALL {
        let g = fauna.routes(&world.view(), f);
        assert!(g.differs_from(&fresh(&fauna, &world, f)).is_none(), "{f:?}: the next tick's graph is the fresh one");
    }
}

/// A terrain change inside the period reads and resolves at once: every lineage's graph is
/// the fresh build the same tick, flood included.
#[test]
fn a_terrain_change_reads_the_water_at_once() {
    let (mut fauna, mut world, _dry, _moved, caught) = setup(1.0);
    fauna.tick = caught + 1;
    // A rock block set on the ground far from the pit.
    set(&mut world, 34, GROUND + 1, 3, Material::Rock);
    for f in Founder::ALL {
        let g = fauna.routes(&world.view(), f);
        assert!(g.differs_from(&fresh(&fauna, &world, f)).is_none(), "{f:?}: a terrain change brings in the flood at once");
    }
}
