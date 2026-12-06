//! FELLABLE-FLAG-TESTS (independent of the implementer's checks): the colony side of the fell
//! role.
//! - A tree standing on a face that also holds a ground cover (a tree in turf, either way up:
//!   a crown over the sward, or a young tree still beneath it) is a fell target and the turf is
//!   not; felling it takes the tree, books the tree's wood and leaves the turf standing.
//! - The fell haul's store-room gate reads the named tree's wood, never the turf's.
//! - An open fell order whose stand stops being a target (removed, or its species' `fellable`
//!   switched off) closes, and a colonist on its way to it stops: it never works it and never
//!   asks for a fell op.
//!
//! Tiny flat dry worlds, the day clock off, every number that matters set here. Expectations
//! come from the brief's requirements and the flora's own split rule (`fell_wood_fraction` of
//! the stand's wood), not from today's output.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{jobs, place_store, state, Blocked, Phase, Status};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

const SUPPORT_Y: u32 = 2;
const V: f64 = 0.25;
const TREE: Species = Species::Vaulttree;
const TURF: Species = Species::Springturf;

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

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// A grown tree's crown over the turf: the tree holds the face's top place.
    CrownOverTurf,
    /// A young tree still beneath the sward: the turf holds the top place.
    TreeBeneathTurf,
}

/// A face at `site` holding a vaulttree and a springturf, `way` up: (flora, tree, turf).
fn tree_in_turf(world: &World, cfg: FloraConfig, site: Site, way: Way) -> (Flora, u64, u64) {
    let mut flora = Flora::new(cfg);
    let (first, beneath, wood) = match way {
        Way::CrownOverTurf => (TREE, TURF, flora.config().species(TURF).wood_max),
        Way::TreeBeneathTurf => (TURF, TREE, 1.5 * flora.config().species(TREE).alive_min),
    };
    flora.place_plant(world, first, site, PlantStage::Mature).expect("fixture: the first plant");
    assert!(flora.apply(world, FloraCommand::SeedBeneath { site, species: beneath, wood }), "fixture: {beneath:?} beneath");
    let id = |flora: &Flora, sp| flora.view().stands_on(site).iter().find(|s| s.species == sp).map(|s| s.id).expect("fixture: both stand");
    let (tree, turf) = (id(&flora, TREE), id(&flora, TURF));
    let top = flora.view().stand_at(site).map(|s| s.species);
    let under = flora.view().understorey_at(site).map(|s| s.species);
    let want = if way == Way::CrownOverTurf { (Some(TREE), Some(TURF)) } else { (Some(TURF), Some(TREE)) };
    assert_eq!((top, under), want, "fixture: the face's two places, {way:?}");
    (flora, tree, turf)
}

fn sim_of(world: World, flora: Flora, config: FaunaConfig) -> Sim {
    Sim::new(world, flora, Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn fauna_config(fell_s: f64) -> FaunaConfig {
    let mut config = FaunaConfig::default();
    config.settlement.wood_meat.fell_s = fell_s;
    config
}

fn store_at(sim: &mut Sim, x: u32, z: u32, capacity: f64) {
    place_store(sim.fauna_mut(), [(f64::from(x) + 0.5) * V, f64::from(SUPPORT_Y + 1) * V, (f64::from(z) + 0.5) * V], V, capacity).expect("a store");
}

fn wood_of(sim: &Sim, id: u64) -> Option<f64> {
    sim.flora().view().stands.iter().find(|s| s.id == id).map(|s| s.wood)
}

/// **A tree in turf is the target, the turf is not; felling takes the tree.** For both ways up:
/// the role check names the tree and refuses the turf, the fell-available read (assignment's
/// gate) offers the tree only, and the order run to the end removes the tree, books its wood
/// (`fell_wood_fraction` of the tree's, not of the turf's) and leaves the turf standing.
/// Rejects: matching the face's top stand (`stand_at`) instead of the named stand (the young
/// tree is never found); accepting the turf because a fellable tree shares its face; felling
/// or booking the turf.
#[test]
fn a_tree_in_turf_is_the_target_and_felling_it_leaves_the_turf() {
    for way in [Way::CrownOverTurf, Way::TreeBeneathTurf] {
        let world = flat_world(32, 12);
        let site = Site { x: 12, y: SUPPORT_Y, z: 6 };
        let mut fc = FloraConfig::default();
        // Hand fixture: make the young tree smaller than the turf on TreeBeneathTurf so the
        // store's room lies cleanly between the two stands in either arrangement.
        if way == Way::TreeBeneathTurf {
            fc.springturf.wood_max = 4.0 * fc.vaulttree.alive_min;
        }
        let (flora, tree, turf) = tree_in_turf(&world, fc, site, way);
        assert!(jobs::fell::target(&flora, tree, site), "{way:?}: the tree is a fell target");
        assert!(!jobs::fell::target(&flora, turf, site), "{way:?}: the turf is not");
        let fraction = flora.config().fell_wood_fraction;
        let mut sim = sim_of(world, flora, fauna_config(0.2));
        sim.spawn_colonist(At::Face { x: 8, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
        store_at(&mut sim, 2, 6, 1e6);
        for _ in 0..3 {
            sim.step();
        }
        let (w, f) = (sim.world().clone(), sim.flora().clone());
        assert_eq!(jobs::fell::available(&w, &f, sim.fauna_mut(), &[(tree, site), (turf, site)]), vec![tree], "{way:?}: only the tree is offered");

        let turf_wood = wood_of(&sim, turf).unwrap();
        let d = jobs::fell::designate(sim.fauna_mut(), tree, site).expect("a fell order");
        let mut last_tree_wood = None;
        for _ in 0..600 {
            match wood_of(&sim, tree) {
                Some(w) => last_tree_wood = Some(w),
                None => break,
            }
            sim.step();
        }
        let tree_wood = last_tree_wood.expect("the tree stood");
        assert!(wood_of(&sim, tree).is_none(), "{way:?}: the tree was felled");
        assert!(sim.flora().view().stands_on(site).iter().any(|s| s.id == turf && s.species == TURF), "{way:?}: the turf still stands on its face");
        assert_eq!(state(sim.fauna()).designations.get(d).map(|d| d.status), Some(Status::Done), "{way:?}: the order is done");
        let booked = cubarium_voxel_colony::ledger(sim.fauna()).from_flora.organic;
        // The stand is split the tick after it was last seen: one tick's growth at most apart.
        let want = fraction * tree_wood;
        assert!((booked - want).abs() <= 1e-3 * want, "{way:?}: booked {booked}, the tree's share {want} (turf's would be {})", fraction * turf_wood);
        assert!((fraction * turf_wood - want).abs() > 1e-2 * want, "fixture: the tree's and the turf's wood tell apart");
    }
}

/// **The haul's room is the tree's wood, not the turf's.** A fell is taken only with a store
/// holding room for one haul from the stump: lots up to a body share (here `wood_load` is set
/// far above both stands' wood, so the share is never the cap) and never more than the named
/// stand's wood. The only store's room lies between the tree's wood and the turf's: with the
/// young tree smaller than its turf the order is taken; with the crown larger than its turf it
/// waits on `NoStoreRoom`.
/// Rejects the cap read off the face's other stand (the turf) in either arrangement.
#[test]
fn the_fell_store_gate_reads_the_named_trees_wood() {
    for way in [Way::TreeBeneathTurf, Way::CrownOverTurf] {
        let world = flat_world(32, 12);
        let site = Site { x: 12, y: SUPPORT_Y, z: 6 };
        let mut fc = FloraConfig::default();
        // Hand fixture: make the young tree smaller than the turf on TreeBeneathTurf so the
        // store's room lies cleanly between the two stands in either arrangement.
        if way == Way::TreeBeneathTurf {
            fc.springturf.wood_max = 4.0 * fc.vaulttree.alive_min;
        }
        let (flora, tree, turf) = tree_in_turf(&world, fc, site, way);
        let wood = |id| flora.view().stands.iter().find(|s| s.id == id).unwrap().wood;
        let (tw, gw) = (wood(tree), wood(turf));
        let room = (tw * gw).sqrt();
        let between = if way == Way::TreeBeneathTurf { tw < room && room < gw } else { gw < room && room < tw };
        assert!(between && tw.max(gw) < 1e3 && (tw / gw).ln().abs() > 0.1, "fixture: the store's room {room} between the tree's {tw} and the turf's {gw}");
        let mut config = fauna_config(0.2);
        config.settlement.wood_meat.wood_load = 1e6;
        let mut sim = sim_of(world, flora, config);
        let c = sim.spawn_colonist(At::Face { x: 8, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
        store_at(&mut sim, 2, 6, room);
        let d = jobs::fell::designate(sim.fauna_mut(), tree, site).expect("a fell order");
        let mut seen = Vec::new();
        for _ in 0..40 {
            sim.step();
            let o = state(sim.fauna()).designations.get(d).cloned().expect("the order");
            seen.push((o.status, o.blocked));
        }
        if way == Way::TreeBeneathTurf {
            assert!(seen.contains(&(Status::Claimed(c), None)), "{way:?}: room for the young tree's wood ({tw}): taken; seen {seen:?}");
        } else {
            assert!(seen.iter().all(|s| !matches!(s.0, Status::Claimed(_))), "{way:?}: no room for the crown's wood ({tw}): never taken; seen {seen:?}");
            assert_eq!(seen.last(), Some(&(Status::Open, Some(Blocked::NoStoreRoom))), "{way:?}: waits on store room");
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Cause {
    /// Something else took the stand (felled, eaten, died).
    Removed,
    /// The species' `fellable` role switched off by a config change.
    RoleOff,
}

fn role_off(sim: &mut Sim) {
    let mut cfg = sim.flora().config().clone();
    cfg.vaulttree.fellable = false;
    sim.flora_mut().replace_config(cfg).expect("the config change");
}

/// **A colonist on its way stops.** A colonist takes a fell order of a vaulttree 4 m off and
/// sets out; the stand then stops being a target. From then on the colonist never works the
/// order and never asks for its fell op (its job never reaches `Work` or `Await` on it), the
/// order closes and is not taken again, and no wood is booked or laid.
/// Rejects: the old "walk on and let the op's refusal close it" path; a plan that checks only
/// that the stand stands (the role switched off is ignored).
#[test]
fn a_colonist_on_its_way_to_a_fell_that_stops_being_a_target_stops() {
    for cause in [Cause::Removed, Cause::RoleOff] {
        let world = flat_world(48, 12);
        let site = Site { x: 26, y: SUPPORT_Y, z: 6 };
        let mut flora = Flora::new(FloraConfig::default());
        let tree = match flora.place_plant(&world, TREE, site, PlantStage::Mature) {
            Ok(cubarium_voxel_flora::PlantPlaced::Stand { id }) => id,
            other => panic!("fixture: a tree: {other:?}"),
        };
        let mut sim = sim_of(world, flora, fauna_config(0.5));
        let c = sim.spawn_colonist(At::Face { x: 10, y: SUPPORT_Y, z: 6 }, std::f64::consts::FRAC_PI_2).expect("a colonist");
        store_at(&mut sim, 4, 6, 1e6);
        let d = jobs::fell::designate(sim.fauna_mut(), tree, site).expect("a fell order");
        let job = |sim: &Sim| cubarium_voxel_colony::colonist(sim.fauna(), c).map(|c| c.1).expect("the colonist");
        let mut on_way = false;
        for _ in 0..100 {
            sim.step();
            let j = job(&sim);
            if j.designation == Some(d) && j.phase == Phase::Travel {
                on_way = true;
                break;
            }
        }
        assert!(on_way, "{cause:?}: fixture: the colonist set out for the tree");
        match cause {
            Cause::Removed => sim.edit(|e| e.remove_plant(tree)).expect("the tree removed"),
            Cause::RoleOff => role_off(&mut sim),
        }
        for t in 0..200 {
            sim.step();
            let j = job(&sim);
            assert!(
                !(j.designation == Some(d) && matches!(j.phase, Phase::Work | Phase::Await)),
                "{cause:?} tick {t}: the colonist works or asks for the fell of a non-target: {j:?}"
            );
            assert!(!(j.designation == Some(d) && j.op.is_some()), "{cause:?} tick {t}: a fell op for a non-target: {j:?}");
        }
        let s = state(sim.fauna());
        assert_eq!(s.designations.get(d).map(|d| d.status), Some(Status::Done), "{cause:?}: the order closed");
        assert_eq!(cubarium_voxel_colony::ledger(sim.fauna()).from_flora.organic, 0.0, "{cause:?}: no wood booked");
        assert!(s.items.0.is_empty(), "{cause:?}: no wood laid");
        if let Cause::RoleOff = cause {
            assert!(wood_of(&sim, tree).is_some(), "the tree without the role still stands");
        }
    }
}

/// **An open order nobody took closes when the role goes.** No colonist at all: a fell order of
/// a vaulttree waits; the species' `fellable` is switched off; within a few passes the order is
/// closed as target gone, not kept open on a stand that can no longer be felled.
#[test]
fn an_open_fell_order_closes_when_its_species_loses_the_role() {
    let world = flat_world(32, 12);
    let site = Site { x: 12, y: SUPPORT_Y, z: 6 };
    let mut flora = Flora::new(FloraConfig::default());
    let tree = match flora.place_plant(&world, TREE, site, PlantStage::Mature) {
        Ok(cubarium_voxel_flora::PlantPlaced::Stand { id }) => id,
        other => panic!("fixture: a tree: {other:?}"),
    };
    let mut sim = sim_of(world, flora, fauna_config(0.5));
    cubarium_voxel_colony::install(sim.fauna_mut()).expect("the colony installs");
    let d = jobs::fell::designate(sim.fauna_mut(), tree, site).expect("a fell order");
    for _ in 0..5 {
        sim.step();
    }
    let o = state(sim.fauna()).designations.get(d).cloned().unwrap();
    assert_eq!(o.status, Status::Open, "fixture: open with the role on: {o:?}");
    role_off(&mut sim);
    for _ in 0..5 {
        sim.step();
    }
    let o = state(sim.fauna()).designations.get(d).cloned().unwrap();
    assert_eq!((o.status, o.blocked), (Status::Done, Some(Blocked::TargetGone)), "closed once the role is off: {o:?}");
}
