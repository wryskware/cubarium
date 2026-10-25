//! ECS-C-TESTS-4: ECS-S8b ROSTER-RO + CORE-SPLIT (d81abcbc) changed no tick stage's order, so a
//! small world with births, a death, a Veilhound hunt and a colonist steps the same at one
//! thread and four, chained and overlapped (the fauna crate's `roster_s8b_tests` hold the
//! save → load → step case and the per-mechanism ones). Oracle: the determinism rule (thread
//! count changes no number), never a recorded state. A tiny flat world, explicit seed.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::colonist;
use cubarium_voxel_fauna::{Activity, Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use cubarium_voxel_sim::{Sim, SimConfig};

/// `organic` of wood, nothing else (a test's stock; the old probe's kilograms).
fn wood(organic: f64) -> cubarium_voxel_colony::Stock {
    cubarium_voxel_colony::Stock::bio(cubarium_voxel_colony::BioFood::Wood, cubarium_voxel_flora::Taken { organic, mineral: 0.0, energy: 0.0 })
}

const VH: Founder = Founder::Chorister;

fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 6,
        depth: d,
        voxel_m: 0.25,
        seed: 17,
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

/// A Veilhound pair at its den, three browsers just east (every browser conceiving at once and
/// carrying four ticks), the last browser at the end of its life, the first a colonist holding
/// a stone; everyone on its heuristic.
fn busy(threads: usize, overlap: bool) -> (Sim, u64) {
    let world = flat_world(48, 12);
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    let r = &mut c.founders[Founder::Browser.index()].core;
    r.reserve_cap = 10.0;
    r.reproduction.surplus_hold_s = cubarium_voxel_fauna::DT;
    r.reproduction.surplus_share = 1.0;
    r.reproduction.gestation_s = 4.0 * cubarium_voxel_fauna::DT;
    let mut fauna = Fauna::new(c);
    let hunter = StartingStores { body: 1.0, reserve: 0.6 };
    assert!(fauna.apply(&world, FaunaCommand::FoundPack { den: Site { x: 4, y: 2, z: 6 }, founder: VH, stores: hunter, heading_rad: 0.0 }));
    let mut browsers = Vec::new();
    for x in [14, 18, 22] {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z: 6, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }));
        browsers.push(fauna.animals().last().unwrap().id);
    }
    {
        let mut old = fauna.body_mut(browsers[2]);
        old.lifespan_ticks = old.age_ticks + 6;
    }
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads, overlap, water_every: 1 }, None);
    sim.make_colonist(browsers[0]).expect("a colonist");
    cubarium_voxel_colony::give_carry(sim.fauna_mut(), browsers[0], wood(2.0)).unwrap();
    (sim, browsers[0])
}

/// What the hunt left in the books (any hound sample or strike): evidence a hunt ran.
fn hunt_marks(f: &Fauna) -> u64 {
    let l = &f.view().ledger;
    l.hunt_wait_samples + l.hunt_travel_samples + l.hunt_engaged_samples + l.strikes_by_founder[VH.index()]
}

/// **One thread and four step the same world with births, a death, a hunt and a colonist**,
/// chained and overlapped: the whole animal layer's save (the colony trailer included) every
/// 10 ticks and the colonist's components at the end. Non-vacuous: a birth, a death and hunt
/// samples fall in the window, and the colonist is still there.
#[test]
fn a_busy_world_with_a_colonist_is_the_same_at_one_thread_and_four() {
    for overlap in [false, true] {
        let (mut one, c) = busy(1, overlap);
        let (mut four, _) = busy(4, overlap);
        let (born, died) = (one.fauna().born_by_founder()[Founder::Browser.index()], one.fauna().view().ledger.deaths);
        for tick in 0..30 {
            one.step();
            four.step();
            if tick % 10 == 9 {
                assert!(one.fauna().save() == four.fauna().save(), "overlap {overlap} tick {tick}: the layers differ at 1 and 4 threads");
            }
        }
        let f = one.fauna();
        assert!(f.born_by_founder()[Founder::Browser.index()] > born, "fixture: a birth (overlap {overlap})");
        assert!(f.view().ledger.deaths > died, "fixture: a death (overlap {overlap})");
        assert!(hunt_marks(f) > 0, "fixture: a hunt ran (overlap {overlap})");
        assert!(f.save() != f.save_core_only(), "fixture: the colony state is in the save");
        assert!(colonist(f, c).is_some(), "fixture: the colonist lives");
        assert_eq!(colonist(one.fauna(), c), colonist(four.fauna(), c), "overlap {overlap}: the colonist differs");
    }
}
