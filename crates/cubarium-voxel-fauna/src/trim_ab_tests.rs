//! **FAUNA-TRIM: the animal step's trims change no animal.** Each trim keeps a switch back to
//! the old path; a small mixed world — grazers, lanternjaws, seedporters, a capgnawer, a
//! shredder and bellwings on a watered plain beside fruiting lanternberries, every body on
//! its lineage's heuristic and awake — is stepped with the plants on both arms, at one and at
//! several threads, and the saved layers must be the same bytes. Saved bytes are compared
//! between the two arms of one run, never against a pinned hash.
//!
//! Mounted in `step` so that the predation fixture is in reach.

#[path = "predation_fixture.rs"]
#[allow(dead_code)]
mod fixture;

use fixture::*;
use crate::{Command, Fauna, Founder, Pose, StartingStores, State};
use cubarium_voxel::{Command as WorldCommand, Material, World};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Species as Plant};

const RING_M: f64 = 48.0 * VOXEL_M;
/// Hungry enough to forage rather than lie down sated (a fixture value).
const HUNGRY: StartingStores = StartingStores { body: 1.0, reserve: 0.4 };
const TICKS: usize = 160;

/// A soil plain at noon, its soil watered to field capacity, with a shallow pond dug at one
/// end so that the water map has water to measure from.
fn world() -> World {
    let mut w = at_hour(12.0, 606);
    let c = w.config().clone();
    let m = cubarium_voxel::Materials::DEFAULT;
    let cap = m.pore_capacity(Material::Soil) * c.voxel_volume();
    let fc = m.field_capacity(Material::Soil);
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::AddWater { x, y, z, volume_m3: fc * cap });
            }
        }
    }
    for x in 20..23 {
        for z in 9..11 {
            w.apply(WorldCommand::SetMaterial { x, y: SURFACE_Y, z, material: Material::Air });
            w.apply(WorldCommand::AddWater { x, y: SURFACE_Y, z, volume_m3: 0.8 * c.voxel_volume() });
        }
    }
    w
}

fn flora_config() -> FloraConfig {
    let mut c = FloraConfig::default();
    c.lanternberry.fruit_per_s = 1e-3;
    c.lanternberry.fruit_cap = 2e-3;
    c.lanternberry.fruit_drop_s = 1e9;
    c.lanternberry.flower_s = 0.0;
    c.lanternberry.fruit_rest_s = 0.0;
    c
}

/// The mixed world stepped `TICKS` ticks at `threads`, `arm` called before each tick (it sets
/// the switch under test); the saved fauna and flora bytes and the world's tick.
pub(super) fn run(threads: usize, arm: &dyn Fn(&mut Fauna)) -> (Vec<u8>, Vec<u8>, u64) {
    let (fauna, flora, tick, _) = run_for(threads, TICKS, arm);
    (fauna, flora, tick)
}

/// What the run exercised: the water map held, and the forage index's plant builds and
/// patches.
struct Exercised {
    water_map: bool,
    forage_builds: u64,
}

fn run_for(threads: usize, ticks: usize, arm: &dyn Fn(&mut Fauna)) -> (Vec<u8>, Vec<u8>, u64, Exercised) {
    let mut world = world();
    let mut flora = Flora::new(flora_config());
    for x in [0i64, 12, 30, 47] {
        let wood = flora.config().species(Plant::Lanternberry).wood_max;
        assert!(flora.apply(&world, FloraCommand::Seed { x, z: 6, species: Plant::Lanternberry, wood }));
    }
    let mut config = crate::rhythm::fixed_config();
    for f in Founder::ALL {
        config.founders[f.index()].active = crate::Activity::Always;
    }
    config.perception.remote_hz = f64::from(crate::TICK_HZ);
    let mut fauna = Fauna::new(config);
    let ground = [
        (Founder::Browser, 1, 2),
        (Founder::Browser, 46, 3),
        (Founder::Browser, 24, 9),
        (Founder::Lanternjaw, 4, 5),
        (Founder::Lanternjaw, 40, 8),
        (Founder::Seedporter, 2, 6),
        (Founder::Seedporter, 33, 4),
        (Founder::Capgnawer, 12, 2),
        (Founder::Blind, 47, 10),
        (Founder::Blind, 26, 7),
        (Founder::RippleSnail, 19, 9),
        (Founder::RippleSnail, 23, 11),
    ];
    for (founder, x, z) in ground {
        assert!(fauna.apply(&world, Command::IntroduceFounder { x, z, founder, stores: HUNGRY, heading_rad: 0.0 }), "{founder:?}");
    }
    for (x, z) in [(0.3, LANE_Z), (5.0, LANE_Z), (RING_M - 0.4, LANE_Z), (1.2, 1.0), (10.0, 2.0)] {
        assert!(fauna.apply(
            &world,
            Command::IntroduceAloft { pose: Pose { x, z, heading_rad: 0.0, y_m: SURFACE_M + 0.3 }, founder: Founder::Bellwing, stores: HUNGRY },
        ));
    }
    let ids: Vec<(u64, Founder)> = fauna.animals().iter().map(|a| (a.id, a.founder.expect("a founder"))).collect();
    let teachers = fauna.config().teachers;
    for (id, founder) in ids {
        assert!(fauna.set_controller(id, crate::controller::heuristic(founder, teachers)));
        let mut a = animal_mut(&mut fauna, id);
        a.state = State::Walking;
        a.rest = None;
        a.eating = true;
        a.still_ticks = 0;
    }
    // The first grazer taken off before the run: its entity's removal moves the last entity
    // into its place in the component table, so the table's order is no longer id order and
    // a lane's bodies need putting in id order (FAUNA-TRIM 3's case).
    assert!(fauna.apply(&world, Command::Remove { x: 1, z: 2 }), "fixture: the first grazer taken off");
    for _ in 0..ticks {
        arm(&mut fauna);
        flora.step(&mut world);
        fauna.step_with(&world, &mut flora, threads);
    }
    let core = fauna.core();
    let exercised = Exercised {
        water_map: core.maps.water.0.is_some(),
        forage_builds: core.maps.forage.plant_builds + core.maps.forage.plant_patches,
    };
    (fauna.save(), cubarium_voxel_flora::snapshot::encode(&flora), world.tick(), exercised)
}

/// Both arms at `threads`: equal saved bytes, and the fixture did something (the animals
/// moved and some ate), so equality is not two idle worlds agreeing.
pub(super) fn assert_same(threads: usize, old: &dyn Fn(&mut Fauna), new: &dyn Fn(&mut Fauna), what: &str) {
    let a = run(threads, old);
    let b = run(threads, new);
    assert_eq!(a.2, b.2, "{what}: the same number of ticks");
    assert!(a.0 == b.0, "{what}: the saved animals differ at {threads} thread(s)");
    assert!(a.1 == b.1, "{what}: the saved plants differ at {threads} thread(s)");
}

/// The fixture is not idle: the stepped animals and plants save differently from the
/// unstepped ones.
#[test]
fn the_fixture_is_not_idle() {
    let start = run_for(1, 0, &|_| {});
    let end = run_for(1, TICKS, &|_| {});
    assert!(start.0 != end.0, "fixture: the animals changed");
    assert!(start.1 != end.1, "fixture: the plants changed");
    assert!(end.3.water_map, "fixture: the ripple-snails' water map was built");
    assert!(end.3.forage_builds > 0, "fixture: the seedporters' forage index was built");
}

/// FAUNA-TRIM 1: the fine clocks on or off change nothing an animal or a plant does.
#[cfg(feature = "profile")]
#[test]
fn fine_clocks_on_or_off_step_the_same_world() {
    for threads in [1, 4] {
        assert_same(
            threads,
            &|_| cubarium_voxel::profile::set_fine(true),
            &|_| cubarium_voxel::profile::set_fine(false),
            "fine clocks",
        );
    }
    cubarium_voxel::profile::set_fine(false);
}

fn old(trim: crate::Trim, on: bool) {
    crate::OLD_PATHS[trim as usize].store(on, std::sync::atomic::Ordering::Relaxed);
}

/// FAUNA-TRIM 2: the water map's distances updated in its nodes, the forage index's face
/// kinds patched by dirty block and its stand kinds by a mask, and the roost ledges warmed
/// without a copy, against the paths they replaced.
#[test]
fn map_refresh_trims_step_the_same_world() {
    for threads in [1, 4] {
        assert_same(threads, &|_| old(crate::Trim::Maps, true), &|_| old(crate::Trim::Maps, false), "map refresh");
    }
    old(crate::Trim::Maps, false);
}

/// FAUNA-TRIM 3: the serial lanes' bodies walked in the id index's order, against collected in
/// table order and sorted by id.
#[test]
fn lanes_in_index_order_step_the_same_world() {
    for threads in [1, 4] {
        assert_same(threads, &|_| old(crate::Trim::Order, true), &|_| old(crate::Trim::Order, false), "lane order");
    }
    old(crate::Trim::Order, false);
}
