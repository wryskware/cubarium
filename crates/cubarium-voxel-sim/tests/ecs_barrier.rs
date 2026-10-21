//! ECS-A-TESTS: the animals' ECS home inside a `Sim` (ECS-S1b, `design/fauna-ecs-plan-2026-10-19.md`
//! §1, §5): the Sim's world is the animal layer's, the barrier (`TickPhase::Settle`) leaves the
//! roster and the body components equal on every schedule, host edits between ticks get their
//! entities, the thread count changes no byte of the static arena's animals, and a clone of
//! the layer or a `with_layers_mut` call leaves the Sim's own layers where they are.
//!
//! Oracles are the plan's rules (see `cubarium-voxel-fauna/tests/ecs_home.rs`); tiny flat worlds.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::ecs::{AnimalId, Body, IdIndex, RosterSync, bodies_of};
use cubarium_voxel_fauna::{Animal, Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{FloraLayer, Sim, SimConfig, VoxelWorld};

fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 6,
        depth: d,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn introduce(fauna: &mut Fauna, world: &World, x: i64, z: u32, founder: Founder) -> u64 {
    assert!(
        fauna.apply(world, FaunaCommand::IntroduceFounder { x, z, founder, stores: StartingStores::FULL, heading_rad: 0.0 }),
        "introduction at ({x}, {z}) refused"
    );
    fauna.view().animals.iter().map(|a| a.id).max().unwrap()
}

/// A body's wound written the way a component-mode stage writes it, gathered by the barrier.
fn wound_body(fauna: &mut Fauna, id: u64, wound: f64) {
    fauna.settle();
    let world = fauna.ecs_mut();
    let e = world.resource::<IdIndex>().get(id).expect("the body has an entity");
    world.get_mut::<Body>(e).unwrap().0.wound = wound;
    *world.resource_mut::<RosterSync>() = RosterSync::ComponentsAhead;
    fauna.settle();
    assert_eq!(fauna.view().animal(id).unwrap().wound, wound);
}

/// The end-of-tick invariant (as in the fauna crate's `ecs_home.rs`).
fn assert_agree(fauna: &mut Fauna, when: &str) {
    let rows: Vec<Animal> = fauna.view().animals.to_vec();
    let ids: Vec<u64> = rows.iter().map(|a| a.id).collect();
    assert_eq!(*fauna.ecs().resource::<RosterSync>(), RosterSync::Fresh, "{when}: barrier leaves Fresh");
    let index: Vec<u64> = fauna.ecs().resource::<IdIndex>().entries().iter().map(|e| e.0).collect();
    assert!(index.windows(2).all(|w| w[0] < w[1]), "{when}: IdIndex not strictly sorted: {index:?}");
    assert_eq!(index, ids, "{when}: IdIndex is the roster's ids");
    let world = fauna.ecs_mut();
    assert_eq!(world.query::<&AnimalId>().iter(world).count(), ids.len(), "{when}: an entity outside the roster");
    let bodies = bodies_of(world);
    assert_eq!(bodies.len(), rows.len(), "{when}: body count");
    for ((id, b, listed), a) in bodies.iter().zip(&rows) {
        assert!(*listed, "{when}: body {id} unlisted after the barrier");
        assert_eq!((*id, b.id), (a.id, a.id), "{when}: entity order / body identity");
        assert_eq!(format!("{b:?}"), format!("{a:?}"), "{when}: body {id} differs from its roster row");
    }
}

fn wounded_fauna(world: &World, n: u32) -> Fauna {
    let mut config = FaunaConfig::placeholder();
    config.predation.wound_heal_per_s = 0.02;
    config.predation.heal_cost = 0.5;
    let mut fauna = Fauna::new(config);
    let w = world.config().width;
    let d = world.config().depth;
    for k in 0..n {
        let founder = if k % 2 == 0 { Founder::Blind } else { Founder::Browser };
        let id = introduce(&mut fauna, world, i64::from((1 + 3 * k) % (w - 1)), (1 + 5 * k) % (d - 1), founder);
        wound_body(&mut fauna, id, 0.8 - 0.07 * f64::from(k));
    }
    fauna
}

fn config(threads: usize, overlap: bool) -> SimConfig {
    SimConfig { threads, overlap, water_every: 1 }
}

/// The static arena's schedule at one thread and at four: the animal layer saves to the same
/// bytes after every tick, with wounded bodies so the component-mode heal runs on the compute
/// pool, and the barrier leaves roster and components equal each tick.
#[test]
fn static_sim_one_thread_equals_four() {
    let world = flat_world(14, 10);
    let mut one = Sim::new_static(world.clone(), Flora::new(FloraConfig::default()), wounded_fauna(&world, 8), config(1, false));
    let mut four = Sim::new_static(world.clone(), Flora::new(FloraConfig::default()), wounded_fauna(&world, 8), config(4, false));
    let healed0: f64 = one.fauna().view().ledger.healed_by_founder.iter().sum();
    for t in 0..150 {
        one.step();
        four.step();
        assert_agree(one.fauna_mut(), &format!("1 thread, tick {t}"));
        assert_agree(four.fauna_mut(), &format!("4 threads, tick {t}"));
        assert!(one.fauna().save() == four.fauna().save(), "tick {t}: one thread and four differ");
    }
    let healed: f64 = one.fauna().view().ledger.healed_by_founder.iter().sum();
    assert!(healed > healed0, "heal ran");
}

/// On the live chained tick and the overlapped tick, a host's edits between ticks — an
/// introduction and a removal through `with_layers_mut`, a column dug out under a body through
/// `world_mut` (the terrain removes it inside the next tick) — leave the barrier's invariant
/// standing after every tick, and `with_layers_mut` hands the voxel and plant layers back.
#[test]
fn live_ticks_keep_the_barrier_invariant_across_host_edits() {
    for overlap in [false, true] {
        let world = flat_world(12, 8);
        let fauna = wounded_fauna(&world, 4);
        let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, config(2, overlap), None);
        let mut added = None;
        for t in 0..30 {
            match t {
                4 => added = Some(sim.with_layers_mut(|w, _, fa| introduce(fa, w, 10, 6, Founder::Browser))),
                8 => {
                    let a = sim.fauna().view().animals[0];
                    let removed = sim.with_layers_mut(|w, _, fa| fa.apply(w, FaunaCommand::Remove { x: i64::from(a.site.x), z: a.site.z }));
                    assert!(removed, "host removal");
                }
                12 => {
                    let a = sim.fauna().view().animals[1];
                    // Its face covered (J-DIG-BUILD: dug out, a body falls to the floor below).
                    sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(a.site.x), y: a.site.y + 1, z: a.site.z, material: Material::Soil });
                }
                _ => {}
            }
            let n_before = sim.fauna().view().animals.len();
            assert!(sim.ecs().contains_resource::<VoxelWorld>() && sim.ecs().contains_resource::<FloraLayer>(), "overlap {overlap}, tick {t}: the layers are in the Sim's world");
            sim.step();
            assert_agree(sim.fauna_mut(), &format!("overlap {overlap}, tick {t}"));
            if t == 12 {
                assert_eq!(sim.fauna().view().animals.len(), n_before - 1, "overlap {overlap}: the dug-out body left");
            }
        }
        let added = added.unwrap();
        assert!(sim.fauna().view().animal(added).is_some(), "overlap {overlap}: the introduced body lives");
        assert!(sim.fauna().ecs().resource::<IdIndex>().get(added).is_some());
    }
}

/// A clone of a Sim's animal layer is the animal layer alone: a new world with the core and
/// one entity per body, none of the Sim's resources. The Sim keeps its layers and steps on, and
/// the clone steps on its own against copies of the layers.
#[test]
fn a_clone_of_the_sims_fauna_leaves_the_sims_layers() {
    let world = flat_world(12, 8);
    let fauna = wounded_fauna(&world, 4);
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, config(1, false), None);
    for _ in 0..3 {
        sim.step();
    }
    let mut copy = sim.fauna().clone();
    assert!(!copy.ecs().contains_resource::<VoxelWorld>() && !copy.ecs().contains_resource::<FloraLayer>() && !copy.ecs().contains_resource::<SimConfig>(), "the clone holds none of the Sim's resources");
    assert!(sim.ecs().contains_resource::<VoxelWorld>() && sim.ecs().contains_resource::<FloraLayer>() && sim.ecs().contains_resource::<SimConfig>(), "the Sim keeps them");
    let state = |f: &Fauna| serde_json::to_value(f).expect("serializes");
    assert!(state(&copy) == state(sim.fauna()), "the clone is the same layer");
    assert_agree(&mut copy, "clone");

    let (w, mut fl) = (sim.world().clone(), sim.flora().clone());
    copy.step(&w, &mut fl);
    assert_agree(&mut copy, "clone stepped");
    sim.step();
    assert_agree(sim.fauna_mut(), "sim stepped after the clone");
    assert_eq!(copy.view().tick, sim.fauna().view().tick, "both advanced one tick");
}
