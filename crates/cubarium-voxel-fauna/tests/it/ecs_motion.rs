//! ECS-B-TESTS-2: the act (ECS-S4) and maintenance (ECS-S2) slices through the owner's public
//! drivers (`Fauna::step_with`, `save`, `bodies_agree`). The crate-internal half (riders,
//! nursing, the face sky, the voids' placement, the flush's frozen read, the own-body rules
//! and the circadian bail lane) is `src/ecs_stage_order_tests.rs`.
//!
//! The oracle is the plan's determinism rule (`design/fauna-ecs-plan-2026-10-19.md` §1): the
//! act's motion pass runs on the compute pool, its claims and tails apply in id order, so
//! one thread and four give the same animal layer, byte for byte; and the roster equals the
//! components after every barrier. Small world, explicit seed, a few hundred ticks.

use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{heuristic, Command, Fauna, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species};

const V: f64 = 0.25;

/// A 12 m × 3 m plain at 0.25 m, soil at `y = 1..=2`, the clock off, with a one-voxel step
/// (x 18..=21, a jump down from it) and a 1 m rock wall (x 30..=33, to climb or back off).
fn arena() -> World {
    let (width, depth) = (48u32, 12u32);
    let mut w = World::empty(VoxelConfig {
        width,
        height: 24,
        depth,
        voxel_m: V,
        seed: 107,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
            let top = match x {
                18..=21 => 3,
                30..=33 => 6,
                _ => 2,
            };
            for y in 3..=top {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
    w
}

/// Turf to graze along the plain and two flowering crowns to sip at.
fn plants(world: &World) -> Flora {
    let mut flora = Flora::new(FloraConfig::default());
    for (x, z, species) in [
        (4, 2, Species::Springturf),
        (5, 3, Species::Springturf),
        (8, 6, Species::Springturf),
        (12, 9, Species::Springturf),
        (25, 4, Species::Springturf),
        (40, 7, Species::Springturf),
        (10, 4, Species::Bloomcrown),
        (38, 8, Species::Bloomcrown),
    ] {
        let wood = flora.config().species(species).wood_max;
        assert!(flora.apply(world, FloraCommand::Seed { x, z, species, wood }), "seed {species:?} at ({x}, {z})");
    }
    flora
}

/// Walkers (browsers, lanternjaws, shredders, capgnawers), a Veilhound pack, flyers
/// (bellwings aloft near the hunters, so flushes happen) and seedporters by the step and the
/// wall, every body under its own heuristic.
fn mixed(world: &World) -> Fauna {
    let mut fauna = Fauna::new(FaunaConfig::default());
    fauna.set_births_enabled(false);
    let hungry = StartingStores { body: 1.0, reserve: 0.3 };
    for (k, (founder, x, z)) in [
        (Founder::Browser, 4, 3),
        (Founder::Browser, 6, 4),
        (Founder::Browser, 24, 5),
        (Founder::Browser, 26, 6),
        (Founder::Lanternjaw, 9, 4),
        (Founder::Lanternjaw, 12, 7),
        (Founder::Lanternjaw, 37, 8),
        (Founder::Blind, 14, 2),
        (Founder::Blind, 15, 9),
        (Founder::Capgnawer, 28, 3),
        (Founder::Seedporter, 17, 5),
        (Founder::Seedporter, 20, 6),
        (Founder::Seedporter, 29, 4),
        (Founder::Seedporter, 34, 7),
    ]
    .into_iter()
    .enumerate()
    {
        let heading_rad = 0.7 * k as f64;
        assert!(
            fauna.apply(world, Command::IntroduceFounder { x, z, founder, stores: hungry, heading_rad }),
            "introduce a {} at ({x}, {z})",
            founder.name()
        );
    }
    assert!(fauna.apply(
        world,
        Command::FoundPack { den: Site { x: 42, y: 2, z: 5 }, founder: Founder::Chorister, stores: hungry, heading_rad: 3.0 }
    ));
    for (x, z) in [(2.6, 1.2), (3.2, 1.9), (9.5, 1.4), (10.4, 2.1)] {
        let pose = Pose { x, z, heading_rad: 1.3, y_m: 1.5 };
        assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: Founder::Bellwing, stores: hungry }), "a bellwing at ({x}, {z})");
    }
    let teachers = fauna.config().teachers;
    let bodies: Vec<(u64, Founder)> = fauna.view().animals.iter().map(|a| (a.id, a.founder.expect("a founder"))).collect();
    for (id, founder) in bodies {
        assert!(fauna.set_controller(id, heuristic(founder, teachers)));
    }
    fauna
}

/// **The act (and the whole tick around it) gives the same animal layer at one thread and at
/// four** (ECS-S4 tie rules; §1 determinism). Walkers grazing and striking, a pack, flyers
/// flushing, sipping and landing, climbers at the wall and jumpers at the step, 300 ticks:
/// the saves are equal every 25 ticks and at the end, the roster equals the components after
/// every barrier, and the run is not idle (bodies moved, flyers flew and flushed, hunters
/// struck and sprinted).
#[test]
fn the_act_gives_the_same_layer_at_one_thread_and_at_four() {
    let world = arena();
    let (mut one, mut four) = (mixed(&world), mixed(&world));
    let (mut flora_one, mut flora_four) = (plants(&world), plants(&world));
    assert!(one.save() == four.save(), "fixture: the two layers start equal");
    let start: Vec<(u64, f64, f64)> = one.view().animals.iter().map(|a| (a.id, a.pose.x, a.pose.z)).collect();
    for t in 1..=300 {
        one.step_with(&world, &mut flora_one, 1);
        four.step_with(&world, &mut flora_four, 4);
        assert!(one.bodies_agree(), "tick {t}: one thread's roster equals its components after the barrier");
        assert!(four.bodies_agree(), "tick {t}: four threads' roster equals their components after the barrier");
        if t % 25 == 0 {
            let (a, b) = (one.save(), four.save());
            assert!(a == b, "tick {t}: the saves at one thread and at four differ ({} and {} bytes)", a.len(), b.len());
        }
    }
    let v = one.view();
    let moved = start
        .iter()
        .filter(|&&(id, x, z)| v.animal(id).is_some_and(|a| (a.pose.x - x).abs() + (a.pose.z - z).abs() > 0.5))
        .count();
    assert!(moved >= 6, "fixture: bodies moved ({moved} of {})", start.len());
    let l = v.ledger;
    let bw = Founder::Bellwing.index();
    assert!(l.motor_by_founder[bw] > 0.0, "fixture: the flyers flew");
    assert!(l.strikes_by_founder.iter().sum::<u64>() > 0, "fixture: hunters struck");
    assert!(l.flushes_by_founder[bw] > 0, "fixture: a bellwing flushed");
    assert!(l.sprint_ticks_by_founder.iter().sum::<u64>() > 0, "fixture: a body sprinted (the gate's claims)");
}
