//! WATER-COPY-TESTS, through the Sim: with more than one thread the overlapped tick lends
//! the water's read copy every tick and restores it by wet column; with one thread no lend
//! runs. So one thread is the reference, and 2 and 8 threads must hold the same world after
//! every tick: through water falling across a mask word and drying, host pours and terrain
//! edits between ticks, and the host swapping in another world (same shape, the next tick)
//! while the sim keeps its read copy and lend.

use cubarium_voxel::{CellEdit, Command, Config, Material, WaterBackend, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig};

/// An 8 × 4 world 140 rows tall (two mask words a column) on the CPU water, slowly
/// evaporating so cells dry, with water poured at `pours`.
fn world(pours: &[(u32, u32, u32, f64)]) -> World {
    let mut w = World::empty(Config {
        width: 8,
        depth: 4,
        height: 140,
        voxel_m: 1.0,
        seed: 7,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.002,
        initial_aquifer_head_m: 0.0,
        water_backend: WaterBackend::Cpu,
        ..Config::default()
    });
    for &(x, y, z, volume_m3) in pours {
        w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3 });
    }
    w
}

fn edit(x: u32, y: u32, z: u32, material: Material) -> CellEdit {
    CellEdit { x: i64::from(x), y, z, material }
}

#[test]
fn one_two_and_eight_threads_hold_the_same_world_through_edits_and_a_swapped_world() {
    let start = world(&[(1, 135, 1, 0.8), (6, 2, 2, 0.5), (3, 129, 3, 0.4)]);
    // Water where the first world has none, above and below the word boundary.
    let other = world(&[(7, 133, 0, 0.9), (0, 1, 3, 0.6), (4, 127, 2, 0.3)]);
    let threads = [1usize, 2, 8];
    let mut sims: Vec<Sim> = threads
        .iter()
        .map(|&threads| {
            Sim::ambient(
                start.clone(),
                Flora::new(FloraConfig::default()),
                Fauna::new(FaunaConfig::default()),
                SimConfig { threads, overlap: true, water_every: 1 },
            )
        })
        .collect();
    let mut wet_seen = 0usize;
    for tick in 0..24u32 {
        for sim in &mut sims {
            let w = sim.world_mut();
            if tick % 4 == 1 {
                w.apply(Command::AddWater { x: i64::from(tick % 8), y: 131, z: tick % 4, volume_m3: 0.3 });
            }
            if tick == 5 {
                // The host swaps in another world of this shape and terrain version at the
                // tick the next lend expects; the sim keeps its read copy and lend.
                let mut swapped = other.clone();
                while swapped.tick() < w.tick() {
                    swapped.advance_tick();
                }
                assert_eq!(swapped.view().terrain_version, w.view().terrain_version);
                *w = swapped;
            }
            if tick == 9 || tick == 13 {
                // A dig under water and a fill of a wet cell, listed by the edit record.
                let fill = if tick == 9 { Material::Rock } else { Material::Air };
                w.apply_batch(&[edit(1, 1, 1, Material::Soil), edit(7, 1, 0, fill), edit(4, 0, 2, Material::Air)]);
            }
            sim.step();
        }
        let (reference, rest) = sims.split_first().expect("three sims");
        wet_seen += reference.world().wet_cells();
        for (sim, threads) in rest.iter().zip(&threads[1..]) {
            let differ = sim
                .world()
                .view()
                .free
                .iter()
                .zip(reference.world().view().free)
                .filter(|(a, b)| a.to_bits() != b.to_bits())
                .count();
            assert_eq!(differ, 0, "tick {tick}: free-water cells that differ at {threads} threads");
            assert!(sim.world() == reference.world(), "tick {tick}: the world at {threads} threads");
        }
    }
    assert!(wet_seen > 0, "the fixture holds water");
}
