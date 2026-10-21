//! ECS-S9 COLONY-SLOT (implementer's checks; `design/fauna-ecs-plan-2026-10-19.md` §5 Phase C):
//! a placeholder colonist is an existing founder body plus colony components; the colony pass
//! (`TickPhase::Colony`) reads it on every schedule; its components save and load with the
//! body, ride `Fauna`'s `Clone`, and go with the body when it leaves; a world without colony
//! state saves exactly the bytes it did before the slot existed. Tiny flat worlds.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{Carry, ColonyPass, Job, Needs, PLACEHOLDER_COLONY, colonist, colonists};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

/// `organic` of wood, nothing else (a test's stock; the old probe's kilograms).
fn wood(organic: f64) -> cubarium_voxel_colony::Stock {
    cubarium_voxel_colony::Stock::bio(cubarium_voxel_colony::BioFood::Wood, cubarium_voxel_flora::Taken { organic, mineral: 0.0, energy: 0.0 })
}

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

/// Four founder bodies on a flat plain, every one driven by its heuristic.
fn sim(threads: usize, overlap: bool) -> (Sim, Vec<u64>) {
    let world = flat_world(24, 8);
    let mut fauna = Fauna::new(FaunaConfig::placeholder());
    let mut ids = Vec::new();
    for (k, founder) in [Founder::Blind, Founder::Browser, Founder::Blind, Founder::Browser].into_iter().enumerate() {
        let x = 3 + 5 * k as i64;
        assert!(fauna.apply(
            &world,
            FaunaCommand::IntroduceFounder { x, z: 4, founder, stores: StartingStores::FULL, heading_rad: 0.0 }
        ));
        ids.push(fauna.view().animals.iter().map(|a| a.id).max().unwrap());
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    let sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads, overlap, water_every: 1 }, None);
    (sim, ids)
}

fn pass(sim: &mut Sim) -> ColonyPass {
    *sim.ecs().resource::<ColonyPass>()
}

#[test]
fn make_colonist_takes_a_standing_founder_body_once() {
    let (mut sim, ids) = sim(1, false);
    assert!(sim.make_colonist(9_999_999).is_err(), "no such body");
    sim.make_colonist(ids[1]).expect("a founder body becomes a colonist");
    assert!(sim.make_colonist(ids[1]).is_err(), "a colonist already");
    let (c, job, carry, needs) = colonist(sim.fauna(), ids[1]).expect("its components");
    assert_eq!(c.colony, PLACEHOLDER_COLONY);
    assert_eq!((job, carry, needs), (Job::idle(), Carry::default(), Needs::default()));
    assert_eq!(colonists(sim.fauna()).iter().map(|c| c.0).collect::<Vec<_>>(), vec![ids[1]]);
    assert!(colonist(sim.fauna(), ids[0]).is_none());
}

/// The colony pass runs once a tick and sees the colonist, on the chained tick, the overlapped
/// tick at one thread (inline) and at two (its own system), and the static schedule.
#[test]
fn the_colony_pass_reads_the_colonist_on_every_schedule() {
    for (threads, overlap, mode) in
        [(1, false, ScheduleMode::Live), (1, true, ScheduleMode::Live), (2, true, ScheduleMode::Live), (1, false, ScheduleMode::Static), (1, false, ScheduleMode::FrozenWater)]
    {
        let (mut sim, ids) = sim(threads, overlap);
        sim.set_mode(mode);
        sim.make_colonist(ids[0]).unwrap();
        sim.make_colonist(ids[2]).unwrap();
        let before = pass(&mut sim).runs;
        for _ in 0..5 {
            sim.step();
        }
        let after = pass(&mut sim);
        assert_eq!(after.runs - before, 5, "threads {threads} overlap {overlap} {mode:?}: one pass a tick");
        assert_eq!(after.colonists, 2, "threads {threads} overlap {overlap} {mode:?}: both colonists read");
    }
}

#[test]
fn a_world_without_colony_state_saves_the_core_bytes() {
    let (mut sim, _) = sim(1, false);
    sim.step();
    assert_eq!(sim.fauna().save(), sim.fauna().save_core_only());
}

/// Save → load → step: the colonist's components come back on its body, the loaded layer saves
/// the same bytes, and the loaded world steps with the colonist read each tick.
#[test]
fn save_load_step_round_trip_keeps_the_colonist() {
    let (mut sim, ids) = sim(1, false);
    sim.make_colonist(ids[3]).unwrap();
    // Give it state that differs from the defaults, so the round trip is not of zeros.
    {
        let fauna = sim.fauna_mut();
        let e = fauna.ecs().resource::<cubarium_voxel_fauna::ecs::IdIndex>().get(ids[3]).unwrap();
        fauna.ecs_mut().get_mut::<Needs>(e).unwrap().hunger = 0.25;
        cubarium_voxel_colony::give_carry(fauna, ids[3], wood(1.5)).unwrap();
        // Keep this lifecycle/save fixture in a body-driven phase: an idle carrier now
        // starts a delivery (or sets its load down), which is tested in colony_gather.
        use cubarium_voxel_colony::{Job, JobKind, Phase};
        cubarium_voxel_colony::set_job(fauna, ids[3], Job { kind: JobKind::Haul, phase: Phase::Drinking, ..Job::default() }).unwrap();
    }
    for _ in 0..10 {
        sim.step();
    }
    let saved = sim.fauna().save();
    assert_ne!(saved, sim.fauna().save_core_only(), "the colony state is in the save");
    let (world, flora, fauna) = cubarium_voxel_sim::saved::decode(
        &sim.world().save(),
        &cubarium_voxel_flora::snapshot::encode(sim.flora()),
        &saved,
        &[],
    )
    .expect("the save loads");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    assert_eq!(colonist(loaded.fauna(), ids[3]), colonist(sim.fauna(), ids[3]));
    assert_eq!(colonist(loaded.fauna(), ids[3]).unwrap().2.load.map(|h| h.stock), Some(wood(1.5)));
    assert_eq!(loaded.fauna().save(), saved, "the loaded layer saves the same bytes");
    // (A loaded world does not step on byte-equal to the unsaved one even without colonists:
    // controller session state is not saved. So the step checks the colonist, not the bytes.)
    let kept = colonist(loaded.fauna(), ids[3]);
    for _ in 0..10 {
        loaded.step();
    }
    assert_eq!(pass(&mut loaded).colonists, 1, "the loaded world's pass reads it");
    // Colony P1 (§2.5): the needs follow the body each boundary; the rest is the pass's to keep.
    let head = |c: Option<(cubarium_voxel_colony::Colonist, Job, Carry, Needs)>| c.map(|c| (c.0, c.1, c.2));
    assert_eq!(head(colonist(loaded.fauna(), ids[3])), head(kept.clone()), "the idle pass leaves its components");
    let stepped = colonist(loaded.fauna(), ids[3]);
    let again = Fauna::load(&loaded.fauna().save()).unwrap();
    let mut again = again;
    cubarium_voxel_colony::install(&mut again).unwrap();
    assert_eq!(colonist(&again, ids[3]), stepped, "and it saves and loads again after stepping");
}

#[test]
fn clone_carries_the_colonist_and_a_bare_load_keeps_its_bytes() {
    let (mut sim, ids) = sim(1, false);
    sim.make_colonist(ids[0]).unwrap();
    sim.step();
    let copy = sim.fauna().clone();
    assert_eq!(colonist(&copy, ids[0]), colonist(sim.fauna(), ids[0]));
    assert_eq!(copy.save(), sim.fauna().save());
    // A tool that loads without the colony crate's codec saves the colony bytes back unchanged.
    let bare = Fauna::load(&sim.fauna().save()).unwrap();
    assert_eq!(bare.save(), sim.fauna().save());
}

#[test]
fn a_removed_colonist_takes_its_components_with_it() {
    let (mut sim, ids) = sim(1, false);
    sim.make_colonist(ids[2]).unwrap();
    sim.step();
    sim.with_layers_mut(|w, fl, fa| cubarium_voxel_sim::edit::Edit::new(w, fl, fa).remove_animal(ids[2])).unwrap();
    // Between the removal and the barrier the save already leaves it out.
    assert!(colonists(sim.fauna()).is_empty());
    sim.step();
    assert_eq!(pass(&mut sim).colonists, 0);
    assert_eq!(sim.fauna().save(), sim.fauna().save_core_only(), "nothing left to save");
}

