//! **FLOOD-TICK-TESTS (independent pass), the whole sim through a flood.** A small ring with
//! a pool basin, a bank of grazers, shredders, seed-carriers and a Veilhound pack, a dry
//! island and plants: the bank is flooded twice (the second time over the animals' wade
//! depth), and the water drains into the basin while the animals wade out. The three layers'
//! bytes after the run must be equal at 1, 2 and 8 threads.
//!
//! Main's code on the same world: with `CUBARIUM_FLOOD_TICK_SAVE_DIR` set, the run writes its
//! three layers' bytes there (`{layer}-{threads}.bin`, at ticks 200 and 400), so the same file
//! built on main's tree writes main's; `cmp` decides.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Command as FloraCommand, Flora, FloraConfig, Site, Species};
use cubarium_voxel_sim::{Sim, SimConfig};

const W: u32 = 40;
const D: u32 = 16;
const TOP: u32 = 3;
const BASIN: std::ops::RangeInclusive<u32> = 0..=11;
const BANK: std::ops::RangeInclusive<u32> = 12..=29;
const ISLAND: std::ops::RangeInclusive<u32> = 30..=33;

type Bytes = (Vec<u8>, Vec<u8>, Vec<u8>);

fn bytes(sim: &Sim) -> Bytes {
    (sim.world().save(), cubarium_voxel_flora::snapshot::encode(sim.flora()), sim.fauna().save())
}

/// The ring: soil to row 3, a basin floored at row 1 (x 0..=11) half full, an island to row 6
/// (x 30..=33, z 4..=11).
fn world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 12,
        depth: D,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    let cell = world.config().voxel_volume();
    for z in 0..D {
        for x in 0..W {
            let top = if BASIN.contains(&x) { 1 } else if ISLAND.contains(&x) && (4..=11).contains(&z) { 6 } else { TOP };
            for y in 1..=top {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
            if BASIN.contains(&x) {
                for y in 2..=3 {
                    world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: cell });
                }
            }
        }
    }
    world
}

/// The bank flooded `cells` deep on every column (the bench's flood is a pour over the map).
fn flood(sim: &mut Sim, cells: f64) {
    let cell = sim.world().config().voxel_volume();
    for z in 0..D {
        for x in BANK {
            let mut left = cells;
            let mut y = TOP + 1;
            while left > 0.0 {
                let fill = left.min(1.0);
                sim.world_mut().apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: fill * cell });
                left -= fill;
                y += 1;
            }
        }
    }
}

fn sim(threads: usize) -> Sim {
    let world = world();
    let mut flora = Flora::new(FloraConfig::default());
    let mut seeded = 0;
    for (k, (x, z)) in [(14u32, 2u32), (17, 9), (20, 5), (24, 12), (27, 3), (31, 6), (32, 9), (36, 8), (38, 1)].into_iter().enumerate() {
        let species = if k % 3 == 2 { Species::Bloomcrown } else { Species::Springturf };
        let wood = 0.5 * flora.config().species(species).wood_max;
        seeded += usize::from(flora.apply(&world, FloraCommand::Seed { x: i64::from(x), z, species, wood }));
    }
    assert!(seeded >= 5, "fixture: plants stand ({seeded})");
    let mut fauna = Fauna::new(FaunaConfig::default());
    for (k, founder) in [Founder::Browser, Founder::Browser, Founder::Blind, Founder::Seedporter, Founder::Browser, Founder::Blind, Founder::Seedporter]
        .into_iter()
        .enumerate()
    {
        let x = i64::from(*BANK.start()) + 2 + 2 * k as i64;
        fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z: (3 + 2 * k as u32) % D, founder, stores: StartingStores::FULL, heading_rad: 0.7 * k as f64 });
    }
    fauna.apply(&world, FaunaCommand::FoundPack { den: Site { x: 31, y: 6, z: 7 }, founder: Founder::Chorister, stores: StartingStores::FULL, heading_rad: 0.0 });
    assert!(fauna.view().animals.len() >= 8, "fixture: the bodies stand ({})", fauna.view().animals.len());
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    Sim::ambient(world, flora, fauna, SimConfig { threads, overlap: true, water_every: 1 })
}

/// The run: a shallow flood at tick 10, a deep one at tick 120; the bytes at 200 and 400.
fn run(threads: usize) -> [Bytes; 2] {
    let mut s = sim(threads);
    let first = bytes(&s);
    let mut at200 = None;
    for t in 1..=400u32 {
        match t {
            10 => flood(&mut s, 0.6),
            120 => flood(&mut s, 2.5),
            _ => {}
        }
        s.step();
        if t == 200 {
            at200 = Some(bytes(&s));
        }
    }
    let end = bytes(&s);
    assert_ne!(first.2, end.2, "fixture: the animals moved ({threads} threads)");
    if let Some(dir) = std::env::var_os("CUBARIUM_FLOOD_TICK_SAVE_DIR") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (tick, b) in [(200, at200.as_ref().unwrap()), (400, &end)] {
            for (layer, data) in [("world", &b.0), ("plants", &b.1), ("animals", &b.2)] {
                std::fs::write(dir.join(format!("{layer}-{tick}-{threads}.bin")), data).unwrap();
            }
        }
    }
    [at200.unwrap(), end]
}

#[test]
fn a_flooded_bank_steps_the_same_at_one_two_and_eight_threads() {
    let one = run(1);
    for threads in [2, 8] {
        let other = run(threads);
        for (k, tick) in [200, 400].into_iter().enumerate() {
            for (layer, a, b) in [("world", &one[k].0, &other[k].0), ("plants", &one[k].1, &other[k].1), ("animals", &one[k].2, &other[k].2)] {
                assert!(a == b, "{layer} at tick {tick}: {threads} threads differ from 1");
            }
        }
    }
}
