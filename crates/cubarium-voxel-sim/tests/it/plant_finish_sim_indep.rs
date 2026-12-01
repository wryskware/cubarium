//! PLANT-FINISH-TESTS, the whole tick: the Sim's overlapped schedule (`BioStage`: the
//! plants' reads beside the animals' sense stage, the drink's book, the colony boundary,
//! the finish, the animals' act) on a small world of turf, glowcaps over litter,
//! browsers and one colonist, at 1, 2 and 8 threads, with ticks that fall back to the chained schedule and a
//! save and load mid-run.
//!
//! The oracle is main's own code: one ignored test writes a hash a tick of the three
//! layers' saves (`CUBARIUM_PF_DUMP=<file>`, built with main's plant layer, 16378c68d) and
//! compares with them (`CUBARIUM_PF_CHECK=<file>`, built on PLANT-FINISH). No number here is
//! pinned in the source.

use std::hash::{Hash, Hasher};

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, Deposit, DepositKind, Flora, FloraConfig, Site, Species};
use cubarium_voxel_sim::{Sim, SimConfig};

const W: u32 = 16;
const D: u32 = 8;

fn start() -> (World, Flora, Fauna, u64) {
    let config = VoxelConfig { width: W, height: 8, depth: D, voxel_m: 1.0, seed: 7, rain_m_per_s: 0.0002, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    let cap = cubarium_voxel::Materials::DEFAULT.pore_capacity(Material::Soil) * world.config().voxel_volume();
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=2u32 {
                world.apply(WorldCommand::AddWater { x, y, z, volume_m3: 0.6 * cap });
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut c = FloraConfig { step_every: 8, plant_slices: 4, plant_slice_tile: 0, ..FloraConfig::default() };
    c.species_mut(Species::Glowcap).propagule_rate = 3.0;
    let mut flora = Flora::new(c);
    for z in 0..D {
        for x in 0..W {
            let organic = 1.0 + f64::from((x * 5 + z * 3) % 7);
            flora.deposit(Site { x, y: 2, z }, Deposit { kind: DepositKind::Litter, organic, mineral: 0.01 * organic, energy: 4.0 * organic });
        }
    }
    let turf = 0.5 * flora.config().species(Species::Springturf).wood_max;
    let cap_wood = flora.config().species(Species::Glowcap).wood_max;
    for z in 0..D {
        for x in 0..i64::from(W) {
            let species = if (x + i64::from(z)) % 3 == 0 { Species::Glowcap } else { Species::Springturf };
            let wood = if species == Species::Glowcap { cap_wood } else { turf };
            flora.apply(&world, FloraCommand::Seed { x, z, species, wood });
        }
    }
    let mut fc = FaunaConfig::default();
    fc.life.gut_void_s = 10.0 * cubarium_voxel::DT;
    let mut fauna = Fauna::new(fc);
    cubarium_voxel_sim::habitat::install_heuristics(&mut fauna);
    let teachers = fauna.config().teachers;
    let first = fauna.view().ledger.births;
    for (x, z) in [(3, 2), (8, 5), (12, 1), (13, 6)] {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z, founder: Founder::Browser, stores: StartingStores::HUNGRY, heading_rad: 0.0 }));
        let id = fauna.view().ledger.births - 1;
        assert!(fauna.set_controller(id, cubarium_voxel_fauna::heuristic(Founder::Browser, teachers)));
    }
    (world, flora, fauna, first)
}

fn hash_of(sim: &Sim) -> u64 {
    let (w, fl, fa) = sim.layers();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cubarium_voxel::snapshot::encode(w).hash(&mut h);
    cubarium_voxel_flora::snapshot::encode(fl).hash(&mut h);
    fa.save().hash(&mut h);
    h.finish()
}

/// 120 ticks (fifteen plant clocks, every slice stepped many times): overlapped, with every
/// ninth tick chained, and the layers saved and loaded into a new Sim after tick 61.
fn lines(threads: usize) -> Vec<String> {
    let (world, flora, fauna, colonist) = start();
    let config = SimConfig { threads, overlap: true, water_every: 1 };
    let mut sim = Sim::ambient(world, flora, fauna, config);
    // One browser a colonist: the colony's pass and boundary run every tick.
    sim.make_colonist(colonist).expect("fixture: a founder's body becomes a colonist");
    let mut out = Vec::new();
    for t in 0..120u32 {
        sim.set_overlap(t % 9 != 8);
        sim.step();
        out.push(format!("{threads} {t} {:016x}", hash_of(&sim)));
        if t == 61 {
            let (w, fl, fa) = sim.layers();
            let w = cubarium_voxel::snapshot::decode(&cubarium_voxel::snapshot::encode(w)).expect("the world loads");
            let fl = cubarium_voxel_flora::snapshot::decode(&cubarium_voxel_flora::snapshot::encode(fl)).expect("the plants load");
            let mut fa = Fauna::load(&fa.save()).expect("the animals load");
            cubarium_voxel_sim::habitat::install_heuristics(&mut fa);
            sim = Sim::ambient(w, fl, fa, config);
        }
    }
    let (_, fl, fa) = sim.layers();
    assert!(fl.view().ledger.transpired_m3 > 0.0, "fixture: nothing drank");
    assert!(fl.view().ledger.substrate_uptake[Species::Glowcap.index()] > 0.0, "fixture: no fungus fed");
    assert!(fa.view().ledger.eaten_organic_in > 0.0, "fixture: nothing was browsed");
    out
}

#[test]
#[ignore = "old/new check: run by name with CUBARIUM_PF_DUMP or CUBARIUM_PF_CHECK"]
fn old_new_check_of_the_whole_overlapped_tick() {
    let mut all = Vec::new();
    for threads in [1, 2, 8] {
        all.extend(lines(threads));
    }
    if let Ok(path) = std::env::var("CUBARIUM_PF_DUMP") {
        std::fs::write(&path, all.join("\n") + "\n").expect("the dump is written");
    } else if let Ok(path) = std::env::var("CUBARIUM_PF_CHECK") {
        let old = std::fs::read_to_string(&path).expect("the old dump reads");
        let old: Vec<&str> = old.lines().collect();
        assert_eq!(old.len(), all.len(), "line count");
        for (a, b) in old.iter().zip(&all) {
            assert_eq!(a, b, "main's plant layer and PLANT-FINISH's part");
        }
    } else {
        panic!("set CUBARIUM_PF_DUMP or CUBARIUM_PF_CHECK");
    }
}
