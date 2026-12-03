//! J-WOOD-MEAT implementer's smoke (the independent test pass follows): a fell designation's
//! stand becomes loose wood at the stump that reaches a store; a hunt designation's grazer is
//! struck down through the animal layer's strike machine (its death `killed_by_colonist`), its
//! carcass handed on to a butcher designation, and the meat cut off the pool reaches a store; a
//! caged grazer behind rock is never struck. The ledgers (`staged::Residuals`, the colony's
//! books and the cross-layer equalities) close every tick. Tiny flat dry worlds, day clock off,
//! the work times and the strike made short or strong by the knobs so each fits a few hundred
//! ticks.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{jobs, place_store, state, BioFood, DesignationKind, LotKey, Status};
use cubarium_voxel_fauna::{BodySpec, Departure, Fauna, FaunaConfig, Founder, Placed};
use cubarium_voxel_flora::{Flora, FloraConfig, PlantPlaced, PlantStage, Site, Species};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;
const V: f64 = 0.25;

fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 12,
        depth: d,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=SUPPORT_Y {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn sim_of(world: World, config: FaunaConfig) -> Sim {
    Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn closes(sim: &Sim, t: u64) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert!(r.out_of(1e-9).is_none(), "tick {t}: {:?}", r.out_of(1e-9));
}

fn stored(sim: &Sim, store: u64, food: BioFood) -> f64 {
    state(sim.fauna()).stores.get(store).and_then(|s| s.lot(LotKey::Bio(food))).map_or(0.0, |h| h.stock.qty())
}

#[test]
fn a_felled_stand_is_wood_at_the_stump_and_reaches_the_store() {
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.fell_s = 0.2;
    let mut sim = sim_of(flat_world(32, 12), config);
    let site = Site { x: 10, y: SUPPORT_Y, z: 6 };
    let stand = match sim.edit(|e| e.place_plant(Species::Bloomcrown, At::Face { x: site.x, y: site.y, z: site.z }, PlantStage::Mature)) {
        Ok(PlantPlaced::Stand { id }) => id,
        other => panic!("a stand: {other:?}"),
    };
    let wood_before = sim.flora().view().stand_at(site).expect("standing").wood;
    assert!(wood_before > 0.0, "a stand with wood");
    sim.spawn_colonist(At::Face { x: 6, y: SUPPORT_Y, z: 6 }, 0.0).expect("a colonist");
    let store = place_store(sim.fauna_mut(), [14.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
    let d = jobs::fell::designate(sim.fauna_mut(), stand, site).expect("a fell designation");
    let mut felled_at = None;
    for t in 0..800 {
        sim.step();
        closes(&sim, t);
        if felled_at.is_none() && sim.flora().view().stand_at(site).is_none() {
            felled_at = Some(t);
        }
        if felled_at.is_some() && state(sim.fauna()).items.0.is_empty() && stored(&sim, store, BioFood::Wood) > 0.0 {
            break;
        }
    }
    eprintln!("smoke: felled at tick {felled_at:?}; stored wood {}", stored(&sim, store, BioFood::Wood));
    assert!(felled_at.is_some(), "the stand was felled");
    let s = state(sim.fauna());
    assert_eq!(s.designations.get(d).map(|d| d.status), Some(Status::Done), "its designation is done");
    let from = cubarium_voxel_colony::ledger(sim.fauna()).from_flora.organic;
    assert!(from > 0.0 && from < wood_before + 1e-9, "the wood that left the plants ({from}) is part of the stand's ({wood_before})");
    let held: f64 = stored(&sim, store, BioFood::Wood) + s.items.0.iter().map(|i| i.stock.stock.qty()).sum::<f64>();
    assert!((held - from).abs() < 1e-9, "every unit of it is the colony's: held {held}, taken {from}");
    assert!(s.items.0.is_empty(), "the loads were hauled off the stump");
}

#[test]
fn a_hunted_grazer_is_struck_down_butchered_and_stored() {
    let mut config = FaunaConfig::default();
    let wm = &mut config.settlement.wood_meat;
    // One landed hit kills; a short machine; one cut takes a grazer's carrion.
    wm.strike.power = 1e3;
    wm.strike.windup_s = 0.1;
    wm.strike.recovery_s = 0.2;
    // A load of a thousand bodies: more than a carcass, less than the store (the hunt gate).
    config.settlement.gather.carry_body_fraction = 1e3;
    let mut sim = sim_of(flat_world(32, 12), config);
    let colonist = sim.spawn_colonist(At::Face { x: 8, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    let grazer = match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x: 13, y: SUPPORT_Y, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("a grazer: {other:?}"),
    };
    // FOOD-STAPLE-3: work is paced per unit of the cut; at most 0.2 s for a cut of the grazer's
    // whole body (its carrion is no more than that).
    let grazer_body = sim.fauna().view().animal(grazer).expect("the grazer").body;
    sim.fauna_mut().config_mut().settlement.wood_meat.meat_s_per_org = 0.2 / grazer_body;
    let store = place_store(sim.fauna_mut(), [4.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
    let hunt = jobs::hunt::designate(sim.fauna_mut(), grazer).expect("a hunt designation");
    let killed = Departure::Killed { by: Founder::Colonist }.index();
    let mut dead_at = None;
    for t in 0..900 {
        sim.step();
        closes(&sim, t);
        if dead_at.is_none() && sim.fauna().view().animals.binary_search_by_key(&grazer, |a| a.id).is_err() {
            dead_at = Some(t);
        }
        if stored(&sim, store, BioFood::Meat) > 0.0 {
            break;
        }
    }
    let ledger = sim.fauna().view().ledger;
    eprintln!(
        "smoke: grazer dead at {dead_at:?}; colonist strikes {} hits {} dodges {}; stored meat {}",
        ledger.strikes_by_founder[Founder::Colonist.index()],
        ledger.hits_by_founder[Founder::Colonist.index()],
        ledger.dodges_by_founder[Founder::Colonist.index()],
        stored(&sim, store, BioFood::Meat)
    );
    assert!(sim.fauna().view().animals.binary_search_by_key(&colonist, |a| a.id).is_ok(), "the hunter stands");
    assert!(dead_at.is_some(), "the grazer died");
    assert_eq!(ledger.deaths_by_cause[killed], 1, "killed by the colonist");
    assert!(ledger.hits_by_founder[Founder::Colonist.index()] >= 1, "by a landed hit");
    let s = state(sim.fauna());
    assert_eq!(s.designations.get(hunt).map(|d| d.status), Some(Status::Done), "the hunt is done at the kill");
    assert!(s.designations.list.iter().any(|d| matches!(d.kind, DesignationKind::Butcher { .. })), "the carcass was handed on to a butcher designation");
    let meat = stored(&sim, store, BioFood::Meat);
    assert!(meat > 0.0, "meat reached the store");
    // REMAINS: the meat comes off the dead body's record, out of the animal layer.
    let from = cubarium_voxel_colony::ledger(sim.fauna()).from_fauna.organic;
    assert!((meat - from).abs() < 1e-9, "all the meat came off the dead body: stored {meat}, taken {from}");
}

#[test]
fn a_caged_grazer_behind_rock_is_never_struck() {
    let mut world = flat_world(32, 12);
    // A rock cage round the grazer's 3 x 3 cells, three cells high (above the colonist's step).
    let (gx, gz) = (13i64, 6u32);
    for z in gz - 2..=gz + 2 {
        for x in gx - 2..=gx + 2 {
            let edge = z == gz - 2 || z == gz + 2 || x == gx - 2 || x == gx + 2;
            if edge {
                for y in SUPPORT_Y + 1..=SUPPORT_Y + 3 {
                    world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
    }
    let mut sim = sim_of(world, FaunaConfig::default());
    sim.spawn_colonist(At::Face { x: 9, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
    let grazer = match sim.edit(|e| e.place_animal(Founder::Browser, At::Face { x: 13, y: SUPPORT_Y, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("a grazer: {other:?}"),
    };
    // REACH-GATES-2: a store on the hunter's ground, so the hunt is taken and the cage is what stops it.
    place_store(sim.fauna_mut(), [4.5 * V, f64::from(SUPPORT_Y + 1) * V, 6.5 * V], V, 1e6).expect("a store");
    jobs::hunt::designate(sim.fauna_mut(), grazer).expect("a hunt designation");
    for t in 0..300 {
        sim.step();
        closes(&sim, t);
    }
    let ledger = sim.fauna().view().ledger;
    assert_eq!(ledger.strikes_by_founder[Founder::Colonist.index()], 0, "no strike through the rock");
    let g = sim.fauna().view().animals.iter().find(|a| a.id == grazer).copied().expect("the grazer lives");
    assert_eq!(g.wound, 0.0, "unhurt");
}
