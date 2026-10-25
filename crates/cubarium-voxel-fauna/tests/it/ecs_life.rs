//! ECS-B-TESTS-1: independent tests for ECS Phase B's life (S5) and senses (S6) slices
//! (`design/fauna-ecs-plan-2026-10-19.md` §1, §5), through the owner's public drivers, the
//! public `ecs` items and the snapshot. The crate-internal half (`to_frozen`, the first
//! sampling's reset, the parents' fused pass) is `src/ecs_life_tests.rs`.
//!
//! The oracles are the slices' rules, not today's output:
//! - a newborn is a pending spawn until the barrier: no entity, a roster row past
//!   `IdIndex`'s last id, passed by its birth tick's death check, checked from the next tick
//!   (in deep water it drowns one tick after it is born, not on its birth tick);
//! - a body that dies keeps its entity, out of the roster, until the barrier despawns it;
//!   after the barrier `IdIndex` is the roster's ids, sorted;
//! - the death cause on a body meeting several at once is the first of
//!   Starved > Drowned > Desiccation > Aged > Fell;
//! - births and deaths at one thread and at four give the same bytes;
//! - the first controller sampling reads zero feedback whatever the body accumulated; a
//!   later sampling reads what it accumulated.
//!
//! Small worlds, explicit knobs, a few hundred ticks at most.

use std::sync::{Arc, Mutex};

use bevy_ecs::system::SystemState;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::ecs::{AnimalId, Body, FaunaParam, IdIndex, RosterSync};
use cubarium_voxel_fauna::{
    Actions, Animal, BirthMode, Command, Controller, Departure, Fauna, FaunaConfig, Founder, Response, StartingStores,
};
use cubarium_voxel_flora::{Flora, FloraConfig};

// ------------------------------------------------------------------- fixtures

/// A one-row plain `width × 10 × 1` at 1 m a voxel, soil in `1..=2`, dry, no day clock.
fn plain(width: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 10,
        depth: 1,
        voxel_m: 1.0,
        seed: 5,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for x in 0..i64::from(width) {
        for y in 1..=2 {
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    w
}

/// `world` with one whole voxel of standing water on every column's face: 1 m deep, past
/// every drown depth.
fn flooded(world: &World) -> World {
    let mut w = world.clone();
    let volume = w.config().voxel_volume();
    for x in 0..i64::from(w.config().width) {
        assert!(w.apply(WorldCommand::AddWater { x, y: 3, z: 0, volume_m3: volume }) > 0.0, "flood column {x}");
    }
    w
}

/// A flat `w × 6 × d` world at 0.25 m, soil at y 1..=2, no day clock.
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

fn introduce(fauna: &mut Fauna, world: &World, x: i64, z: u32, founder: Founder, stores: StartingStores) -> u64 {
    assert!(
        fauna.apply(world, Command::IntroduceFounder { x, z, founder, stores, heading_rad: 0.0 }),
        "introduction of a {} at ({x}, {z}) refused",
        founder.name()
    );
    fauna.view().animals.iter().map(|a| a.id).max().unwrap()
}

/// Write a body the way a component-mode stage does (its `Body`, components ahead), and let
/// the barrier gather it.
fn edit_body(fauna: &mut Fauna, id: u64, edit: impl FnOnce(&mut Animal)) {
    fauna.settle();
    let world = fauna.ecs_mut();
    let e = world.resource::<IdIndex>().get(id).expect("the body has an entity");
    edit(&mut world.get_mut::<Body>(e).unwrap().0);
    *world.resource_mut::<RosterSync>() = RosterSync::ComponentsAhead;
    fauna.settle();
}

fn roster_ids(fauna: &Fauna) -> Vec<u64> {
    fauna.view().animals.iter().map(|a| a.id).collect()
}

fn index_ids(fauna: &Fauna) -> Vec<u64> {
    fauna.ecs().resource::<IdIndex>().entries().iter().map(|e| e.0).collect()
}

fn entity_ids(fauna: &mut Fauna) -> Vec<u64> {
    let world = fauna.ecs_mut();
    let mut ids: Vec<u64> = world.query::<&AnimalId>().iter(world).map(|a| a.0).collect();
    ids.sort_unstable();
    ids
}

/// Short reproduction clocks for every lineage (seconds of hold and gestation, not hours).
fn quick_births(c: &mut FaunaConfig) {
    for p in &mut c.founders {
        let r = &mut p.core.reproduction;
        r.surplus_hold_s = r.surplus_hold_s.min(1.0);
        r.gestation_s = r.gestation_s.min(2.0);
        r.incubation_s = r.incubation_s.min(2.0);
        r.birth_interval_s = r.birth_interval_s.min(5.0);
    }
}

// ------------------------------------------------------- newborns and the barrier

/// A mother browser that drowns at its first tick in deep water (`drown_after_s` 0), stepped
/// on the dry plain up to the tick it gives birth; that tick's writes (`finish`) then run on
/// the flooded plain, **without** the barrier. Returns the layer mid-barrier, the plant
/// layer, the flooded world, the mother's id, the births booked this tick and the ids of
/// the newborns in the roster.
fn birth_tick_in_water() -> (Fauna, Flora, World, u64, u64, Vec<u64>) {
    let dry = plain(6);
    let wet = flooded(&dry);
    let mut config = FaunaConfig::placeholder();
    quick_births(&mut config);
    config.founders[Founder::Browser.index()].drown_after_s = 0.0;
    assert_eq!(config.founders[Founder::Browser.index()].core.reproduction.mode, BirthMode::Gestation, "setup: browsers bear live young");
    let mut fauna = Fauna::new(config);
    let mut flora = Flora::new(FloraConfig::default());
    let mother = introduce(&mut fauna, &dry, 2, 0, Founder::Browser, StartingStores::FULL);
    for _ in 0..2000 {
        // Find the birth tick on a copy: step it dry and see whether a birth happened.
        let (mut f, mut fl) = (fauna.clone(), flora.clone());
        f.step(&dry, &mut fl);
        if f.view().ledger.births == fauna.view().ledger.births {
            (fauna, flora) = (f, fl);
            continue;
        }
        let births0 = fauna.view().ledger.births;
        let drowned0 = fauna.view().ledger.departed(Departure::Drowned);
        let before = roster_ids(&fauna);
        let tick = fauna.begin_tick(&dry, &mut flora);
        fauna.read_tick(&tick, &dry, &flora, None, 1);
        let mut st: SystemState<FaunaParam> = SystemState::new(fauna.ecs_mut());
        {
            let mut p = st.get_mut(fauna.ecs_mut()).expect("the layer's resources");
            p.finish_tick(tick, &wet, &mut flora);
        }
        let born = fauna.view().ledger.births - births0;
        assert!(born > 0, "setup: the birth also happens with the writes on the flooded plain");
        assert!(!roster_ids(&fauna).contains(&mother), "setup: the mother (an entity) drowned on the birth tick");
        assert!(fauna.view().ledger.departed(Departure::Drowned) > drowned0, "setup: booked as drowned");
        let newborns: Vec<u64> = roster_ids(&fauna).into_iter().filter(|id| !before.contains(id)).collect();
        return (fauna, flora, wet, mother, born, newborns);
    }
    panic!("setup: no birth within 2000 ticks");
}

/// Mid-barrier, the tick's dead mother is out of the roster but keeps her entity and her
/// `IdIndex` entry; the newborns are roster rows with no entity, every one past the index's
/// last id and at the roster's tail. The barrier then despawns her, spawns them, and leaves
/// `IdIndex` equal to the roster's ids, sorted.
#[test]
fn a_dead_body_keeps_its_entity_and_a_newborn_waits_at_the_tail_until_the_barrier() {
    let (mut fauna, _flora, _wet, mother, born, newborns) = birth_tick_in_water();
    assert_eq!(newborns.len() as u64, born, "every newborn is a roster row before the barrier");

    let rows = roster_ids(&fauna);
    let index = index_ids(&fauna);
    assert!(!rows.contains(&mother), "the dead mother left the roster");
    assert!(index.contains(&mother), "but keeps her IdIndex entry until the barrier");
    assert!(entity_ids(&mut fauna).contains(&mother), "and her entity");
    let last = *index.last().unwrap();
    for id in &newborns {
        assert!(!index.contains(id), "newborn {id} has no IdIndex entry before the barrier");
        assert!(!entity_ids(&mut fauna).contains(id), "newborn {id} has no entity before the barrier");
        assert!(*id > last, "newborn {id} is past the index's last id {last}");
    }
    let tail = &rows[rows.len() - newborns.len()..];
    assert_eq!(tail, &newborns[..], "the pending spawns are the roster's tail");

    fauna.settle();
    let rows = roster_ids(&fauna);
    let index = index_ids(&fauna);
    assert!(index.windows(2).all(|w| w[0] < w[1]), "IdIndex sorted after the barrier: {index:?}");
    assert_eq!(index, rows, "IdIndex is the roster's ids after the barrier");
    assert_eq!(entity_ids(&mut fauna), rows, "one entity per roster row: the mother despawned, the newborns spawned");
    assert!(fauna.bodies_agree(), "roster == components after the barrier");
}

/// The newborns lie in water as deep as the one their mother drowned in on the same tick,
/// with the same one-tick drowning rule, yet they come through their birth tick (its death
/// check passes them by) and drown at the next tick's check.
#[test]
fn a_newborn_in_deep_water_drowns_on_the_tick_after_its_birth() {
    let (mut fauna, mut flora, wet, _mother, born, newborns) = birth_tick_in_water();
    fauna.settle();
    assert_eq!(newborns.len() as u64, born, "every newborn came through its birth tick in the water");
    for id in &newborns {
        let a = fauna.view().animal(*id).copied().unwrap_or_else(|| panic!("newborn {id} survives its birth tick"));
        assert_eq!(a.mobility.submerged_ticks, 0, "newborn {id}: no drown count on its birth tick");
        assert!(a.attached.is_none(), "setup: newborn {id} is not a rider (riders never drown)");
    }
    let drowned = fauna.view().ledger.departed(Departure::Drowned);

    fauna.step(&wet, &mut flora);

    for id in &newborns {
        assert!(fauna.view().animal(*id).is_none(), "newborn {id} died on its first full tick");
    }
    assert_eq!(fauna.view().ledger.departed(Departure::Drowned), drowned + newborns.len() as u64, "every newborn drowned");
}

// ------------------------------------------------------- the death cause's order

/// One body per case on the plain, meeting every cause listed at once, stepped one tick: it
/// dies once, of the first cause in Starved > Drowned > Desiccation > Aged > Fell.
#[test]
fn a_body_meeting_several_causes_dies_of_the_first_in_order() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum C {
        Starve,
        Drown,
        Dry,
        Age,
        Fall,
    }
    let run = |founder: Founder, causes: &[C]| -> Vec<(Departure, u64)> {
        let dry = plain(5);
        let world = if causes.contains(&C::Drown) { flooded(&dry) } else { dry.clone() };
        let mut config = FaunaConfig::placeholder();
        config.predation.wound_heal_per_s = 0.0;
        config.founders[founder.index()].drown_after_s = 0.0;
        let mut fauna = Fauna::new(config);
        let mut flora = Flora::new(FloraConfig::default());
        let id = introduce(&mut fauna, &dry, 2, 0, founder, StartingStores::FULL);
        let body_min = fauna.config().founder(founder).core.body_min;
        edit_body(&mut fauna, id, |a| {
            for c in causes {
                match c {
                    C::Starve => a.body = 0.5 * body_min,
                    C::Drown => {}
                    C::Dry => a.mobility.dryness = 100.0,
                    C::Age => {
                        a.lifespan_ticks = 1;
                        a.age_ticks = 10;
                    }
                    C::Fall => a.wound = 1.0,
                }
            }
        });
        fauna.step(&world, &mut flora);
        assert!(fauna.view().animal(id).is_none(), "{founder:?} {causes:?}: it died this tick");
        let l = fauna.view().ledger;
        assert_eq!(l.deaths, 1, "{founder:?} {causes:?}: one death");
        [Departure::Starved, Departure::Drowned, Departure::Desiccation, Departure::Aged, Departure::Fell]
            .into_iter()
            .map(|d| (d, l.departed(d)))
            .filter(|&(_, n)| n > 0)
            .collect()
    };
    use C::*;
    let b = Founder::Browser;
    let s = Founder::RippleSnail;
    assert_eq!(run(b, &[Starve, Drown, Age, Fall]), vec![(Departure::Starved, 1)]);
    assert_eq!(run(b, &[Drown, Age, Fall]), vec![(Departure::Drowned, 1)]);
    assert_eq!(run(s, &[Dry, Age, Fall]), vec![(Departure::Desiccation, 1)]);
    assert_eq!(run(b, &[Age, Fall]), vec![(Departure::Aged, 1)]);
    assert_eq!(run(b, &[Fall]), vec![(Departure::Fell, 1)]);
}

// ------------------------------------------------------- one thread against four

/// A crowd that breeds and dies inside the run: quick reproduction clocks for everyone, a
/// raised upkeep, every fourth body's reserve emptied and every third body's lifespan cut.
fn churning_crowd(world: &World) -> Fauna {
    let mut config = FaunaConfig::placeholder();
    quick_births(&mut config);
    for p in &mut config.founders {
        p.core.maintenance_per_s *= 100.0;
    }
    let mut fauna = Fauna::new(config);
    let (w, d) = (world.config().width, world.config().depth);
    for k in 0..24u32 {
        let founder = [Founder::Browser, Founder::Blind, Founder::RippleSnail][(k % 3) as usize];
        let id = introduce(&mut fauna, world, i64::from((1 + 5 * k) % (w - 1)), (1 + 3 * k) % (d - 1), founder, StartingStores::FULL);
        if k % 4 == 0 {
            assert!(fauna.set_reserve_fraction(id, 0.0));
        }
        // Deaths through the run, beside the births: every third body ages out at its own tick.
        if k % 3 == 0 {
            edit_body(&mut fauna, id, |a| a.lifespan_ticks = u64::from(30 + 25 * k));
        }
    }
    fauna
}

/// Births and deaths both happen in the run, and one thread and four save the same bytes
/// after every tick, with roster and components equal at each barrier.
#[test]
fn births_and_deaths_at_one_thread_equal_four() {
    let world = flat_world(24, 16);
    let (mut one, mut four) = (churning_crowd(&world), churning_crowd(&world));
    let (mut fl1, mut fl4) = (Flora::new(FloraConfig::default()), Flora::new(FloraConfig::default()));
    let life = |f: &Fauna| (f.view().ledger.births, f.view().ledger.deaths);
    let life0 = life(&one);
    for t in 0..300 {
        one.step_with(&world, &mut fl1, 1);
        four.step_with(&world, &mut fl4, 4);
        assert!(one.bodies_agree() && four.bodies_agree(), "tick {t}: roster == components");
        assert!(one.save() == four.save(), "tick {t}: one thread and four differ");
    }
    let (births, deaths) = life(&one);
    assert!(births > life0.0, "non-vacuous: births happened ({life0:?} -> {births})");
    assert!(deaths > life0.1, "non-vacuous: deaths happened ({life0:?} -> {deaths})");
}

// ------------------------------------------------------- the first sampling's feedback

/// A controller that records every observation it is handed and stands still.
struct Recorder(Arc<Mutex<Vec<Vec<f64>>>>);

impl Controller for Recorder {
    fn drive(&mut self, observation: &[f64]) -> Response {
        self.0.lock().unwrap().push(observation.to_vec());
        Response::Bounded(Actions { forward: 0.0, turn: 0.0, feed: 0.0 })
    }
    fn reset(&mut self) {}
}

/// Twin founders, one whose feedback is set to a large value just before its first sampling:
/// the two observations at that sampling are equal (it read zero feedback). Before the
/// second sampling the same edit reaches the observation, so the first equality is the reset
/// and not an observation blind to feedback.
#[test]
fn the_first_sampling_reads_zero_feedback_and_a_later_one_reads_it() {
    let world = plain(6);
    let f = Founder::Browser;
    let cadence = f.manifest().cadence_ticks();
    let make = || {
        let mut fauna = Fauna::new(FaunaConfig::placeholder());
        let id = introduce(&mut fauna, &world, 2, 0, f, StartingStores::FULL);
        let seen = Arc::new(Mutex::new(Vec::new()));
        assert!(fauna.set_controller(id, Box::new(Recorder(seen.clone()))));
        (fauna, Flora::new(FloraConfig::default()), id, seen)
    };
    let (mut a, mut fa, ia, seen_a) = make();
    let (mut b, mut fb, ib, seen_b) = make();
    let poke = |fauna: &mut Fauna, id: u64| {
        edit_body(fauna, id, |x| {
            x.founder_state.feedback.intake += 0.5;
            x.founder_state.feedback.structural_loss += 0.25;
            x.founder_state.feedback.motor_respiration += 0.125;
        })
    };
    let step_to = |fauna: &mut Fauna, flora: &mut Flora, id: u64, age: u64| {
        while fauna.view().animal(id).unwrap().age_ticks < age {
            fauna.step(&world, flora);
        }
    };
    // Up to the tick of the first sampling (age == cadence).
    step_to(&mut a, &mut fa, ia, cadence - 1);
    step_to(&mut b, &mut fb, ib, cadence - 1);
    assert!(seen_a.lock().unwrap().is_empty(), "setup: not sampled before age == cadence");
    poke(&mut b, ib);
    a.step(&world, &mut fa);
    b.step(&world, &mut fb);
    assert_eq!(a.view().animal(ia).unwrap().age_ticks, cadence);
    assert_eq!(seen_a.lock().unwrap().len(), 1, "setup: the first sampling happened");
    assert_eq!(seen_a.lock().unwrap()[0], seen_b.lock().unwrap()[0], "the first sampling reads zero feedback, whatever had accumulated");

    // Up to the second sampling, with the same edit just before it.
    step_to(&mut a, &mut fa, ia, 2 * cadence - 1);
    step_to(&mut b, &mut fb, ib, 2 * cadence - 1);
    poke(&mut b, ib);
    a.step(&world, &mut fa);
    b.step(&world, &mut fb);
    assert_eq!(seen_a.lock().unwrap().len(), 2, "setup: the second sampling happened");
    assert_ne!(seen_a.lock().unwrap()[1], seen_b.lock().unwrap()[1], "a later sampling reads the accumulated feedback");
}
