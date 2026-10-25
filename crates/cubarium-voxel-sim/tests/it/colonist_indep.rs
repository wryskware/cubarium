//! **COLONIST-BODY-TESTS** (the independent pass): the colonist through the sim's dev op.
//! `Sim::spawn_colonist` refuses a face in rock or under deep water and changes nothing; a
//! colonist that dies leaves its whole body as carrion on its face, and the colony layer
//! keeps no record of it, before or after a save and load. Tiny flat worlds, a few ticks.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{ColonyPass, PLACEHOLDER_COLONY, colonist, colonists};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.25;
/// Soil fills `y = 1..=2`: every column's support face is `y = 2`.
const SURFACE_Y: u32 = 2;

/// A soil plain 24 × 8 with room over it for a 1 m body (12 rows), clock off.
fn sim() -> Sim {
    let mut world = World::empty(VoxelConfig {
        width: 24,
        height: 12,
        depth: 8,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..8 {
        for x in 0..24 {
            for y in 1..=SURFACE_Y {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let fauna = Fauna::new(FaunaConfig::placeholder());
    Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

/// **Rock or deep water: refused, nothing changed**; the same column dry: placed, a member of
/// the placeholder colony. Water is poured 5 cells (1.25 m) deep over one column, deeper than a
/// 1 m body; the world is not stepped, so it stays.
#[test]
fn a_colonist_spawn_into_rock_or_deep_water_is_refused_and_changes_nothing() {
    let mut sim = sim();
    for y in SURFACE_Y + 1..=SURFACE_Y + 5 {
        let poured = sim.world_mut().apply(WorldCommand::AddWater { x: 10, y, z: 4, volume_m3: V * V * V });
        assert!(poured > 0.0, "fixture: water poured at y {y}");
    }
    assert!(sim.world().view().water_depth_m(10, SURFACE_Y, 4) > 1.0, "fixture: deeper than the colonist is tall");
    let saved = sim.fauna().save();
    let count = sim.fauna().animals().len();
    for (at, what) in [
        (At::Face { x: 4, y: 1, z: 4 }, "a soil cell under soil (not a support face)"),
        (At::Column { x: 10, z: 4 }, "the column under 1.25 m of water"),
    ] {
        let got = sim.spawn_colonist(at, 0.0);
        assert!(got.is_err(), "{what}: refused, got {got:?}");
        assert_eq!(sim.fauna().animals().len(), count, "{what}: no body");
        assert!(colonists(sim.fauna()).is_empty(), "{what}: no colonist");
        assert_eq!(sim.fauna().save(), saved, "{what}: the animal layer is byte for byte as it was");
    }
    let id = sim.spawn_colonist(At::Column { x: 16, z: 4 }, 0.0).expect("a dry column takes it");
    let body = sim.fauna().animals().iter().find(|a| a.id == id).copied().expect("the body");
    assert_eq!(body.founder, Some(Founder::Colonist));
    assert_eq!(colonist(sim.fauna(), id).map(|c| c.0.colony), Some(PLACEHOLDER_COLONY), "it joined the colony");
}

/// **A dead colonist is carrion and no colonist.** A spawned colonist is given the end of its
/// life (its drawn lifespan reached on the next tick). That tick: its body leaves, the animal
/// layer deposits as carrion what it held (its structure, reserve, fuel, gut and stomach) less
/// at most that tick's own spend, the carrion lies on its face, and the colony lists no
/// colonist. A save of the world after loads with no colonist, saves the same bytes, and its
/// colony pass reads none.
#[test]
fn a_dead_colonist_leaves_its_body_as_carrion_and_no_colony_record_after_load() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Column { x: 8, z: 4 }, 0.0).expect("spawned");
    for _ in 0..5 {
        sim.step();
    }
    let a = *sim.fauna().animals().iter().find(|a| a.id == id).expect("alive after 5 ticks");
    let held = a.organic() + a.gut.organic + a.gut_seeds.total().organic + a.stomach.total().organic;
    let site = a.site;
    {
        let mut b = sim.fauna_mut().body_mut(id);
        b.lifespan_ticks = b.age_ticks + 1;
    }
    let deposited = sim.fauna().view().ledger.deposited_organic_out;
    let deaths = sim.fauna().view().ledger.deaths;
    let carrion_before = sim.flora().view().ground_at(site).map_or(0.0, |g| g.carrion);
    sim.step();
    assert!(sim.fauna().animals().iter().all(|b| b.id != id), "the colonist died");
    assert_eq!(sim.fauna().view().ledger.deaths, deaths + 1, "one death booked");
    // One tick's own spend: its basal upkeep and its full motor respiration over a tick, from
    // the config, doubled for margin. Anything a corpse fails to carry beyond that is lost.
    let phys = sim.fauna().config().founder(Founder::Colonist);
    let spend = 2.0 * (phys.core.maintenance_per_s + phys.motor_respiration_per_s) * a.body * cubarium_voxel::DT;
    let corpse = sim.fauna().view().ledger.deposited_organic_out - deposited;
    assert!(corpse <= held + 1e-12 && corpse >= held - spend, "the corpse carried {corpse} of the {held} it held (spend bound {spend})");
    let carrion = sim.flora().view().ground_at(site).map_or(0.0, |g| g.carrion) - carrion_before;
    assert!(carrion > 0.99 * corpse, "the carrion lies on its face: {carrion} of {corpse}");
    assert!(colonists(sim.fauna()).is_empty() && colonist(sim.fauna(), id).is_none(), "no colony record of the dead");
    sim.step();
    assert_eq!(sim.ecs().resource::<ColonyPass>().colonists, 0, "the colony pass reads no colonist");

    let saved = sim.fauna().save();
    let (world, flora, fauna) = cubarium_voxel_sim::saved::decode(&sim.world().save(), &cubarium_voxel_flora::snapshot::encode(sim.flora()), &saved, &[])
        .expect("the save loads");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    assert!(colonists(loaded.fauna()).is_empty() && colonist(loaded.fauna(), id).is_none(), "no colonist after the load");
    assert_eq!(loaded.fauna().save(), saved, "the loaded layer saves the same bytes");
    loaded.step();
    assert_eq!(loaded.ecs().resource::<ColonyPass>().colonists, 0, "the loaded colony pass reads none");
}
