//! PLANT-SPREAD's one-off identity check: load a checkpoint, step it, and print a hash of
//! the plant layer's state bytes (not its config) every `every` ticks. Run on two builds
//! with the same arguments; equal lines mean the same plant state.
//!
//! cargo run --release -p cubarium-voxel-sim --example plant_spread_hash --
//!   <ckpt dir> [ticks] [threads] [every] [slices=N]
use cubarium_voxel_sim::{Sim, SimConfig};

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::Path::new(&args[1]);
    let ticks: u64 = args.get(2).map_or(120, |a| a.parse().expect("ticks"));
    let threads: usize = args.get(3).map_or(8, |a| a.parse().expect("threads"));
    let every: u64 = args.get(4).map_or(40, |a| a.parse().expect("every"));
    cubarium_voxel::set_thread_override(threads);
    #[allow(unused_mut)]
    let mut saved = cubarium_voxel_sim::saved::load(dir, &[]).expect("load");
    // SLICES-ARG
    if let Some(n) = args.iter().find_map(|a| a.strip_prefix("slices=")) {
        let mut config = saved.flora.config().clone();
        config.plant_slices = n.parse().expect("slices");
        saved.flora.replace_config(config).expect("config");
    }
    // SLICES-ARG-END
    let mut sim = Sim::ambient(saved.world, saved.flora, saved.fauna, SimConfig::with_threads(threads));
    for k in 1..=ticks {
        sim.step();
        if k % every == 0 {
            let bytes = cubarium_voxel::statecodec::encode(sim.flora());
            println!("tick {} stands {} flora {:016x}", sim.world().tick(), sim.flora().view().stands.len(), fnv(&bytes));
        }
    }
}
