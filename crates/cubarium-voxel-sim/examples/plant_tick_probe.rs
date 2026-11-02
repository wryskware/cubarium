//! PLANT-SPREAD probe: per-tick cost of the plant layer on a grown save. Loads a staged
//! checkpoint (`world.bin`/`flora.bin`/`fauna.bin`), steps `ticks` world ticks one at a
//! time, and prints one JSON line per tick with its wall time and the plant phases' times
//! (FloraStep and its parts). The plant clock's outlier tick shows as the max; the summary
//! line gives the mean and max of FloraStep and the whole tick.
//!
//! `step_every=N` replaces the plant clock (crowns kept); `churn` refreshes the crowns whole
//! before every tick, to price what a crown refresh costs the animals' derived caches.
//! `PROBE_ALL=1` prints every phase over 0.1 ms instead of the plant phases.
//!
//! cargo run --release -p cubarium-voxel-sim --features profile --example plant_tick_probe --
//!   <ckpt dir> [ticks] [threads] [step_every=N] [churn]
use std::time::Instant;

use cubarium_voxel::profile::{self, Phase};
use cubarium_voxel_sim::{Sim, SimConfig};

const PLANT: [Phase; 13] = [
    Phase::FloraStep,
    Phase::Prune,
    Phase::SkyCache,
    Phase::Drown,
    Phase::Light,
    Phase::Drink,
    Phase::Feed,
    Phase::Grow,
    Phase::Cover,
    Phase::Decompose,
    Phase::SeedBank,
    Phase::Propagate,
    Phase::Crowns,
];

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::Path::new(&args[1]);
    let ticks: u64 = args.get(2).map_or(80, |a| a.parse().expect("ticks"));
    let threads: usize = args.get(3).map_or(8, |a| a.parse().expect("threads"));
    cubarium_voxel::set_thread_override(threads);
    let load = Instant::now();
    let mut saved = cubarium_voxel_sim::saved::load(dir, &[]).expect("load");
    if let Some(every) = args.iter().find_map(|a| a.strip_prefix("step_every=")) {
        let mut config = saved.flora.config().clone();
        config.step_every = every.parse().expect("step_every");
        saved.flora.replace_config(config).expect("config");
    }
    let load_s = load.elapsed().as_secs_f64();
    let mut sim = Sim::ambient(saved.world, saved.flora, saved.fauna, SimConfig::with_threads(threads));
    let stands = sim.flora().view().stands.len();
    println!(
        "{{\"kind\":\"start\",\"dir\":{:?},\"minute\":{},\"tick\":{},\"threads\":{threads},\"stands\":{stands},\"step_every\":{},\"load_s\":{load_s:.3}}}",
        dir.display().to_string(),
        saved.minute,
        sim.world().tick(),
        sim.flora().config().step_every,
    );
    let (mut flora_sum, mut flora_max, mut wall_sum, mut wall_max) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    // `churn`: before every tick, refresh the crowns whole (a same-config replacement), so
    // the consumers' generation-keyed caches and the change list begin afresh each tick:
    // the fixed cost a plant step pays outside its own work.
    let churn = args.iter().any(|a| a == "churn");
    for _ in 0..ticks {
        profile::reset();
        let t = Instant::now();
        let tick = sim.world().tick();
        let mut churn_ms = 0.0;
        if churn {
            let c = Instant::now();
            let config = sim.flora().config().clone();
            sim.flora_mut().replace_config(config).expect("config");
            churn_ms = c.elapsed().as_secs_f64() * 1e3;
        }
        sim.step();
        let wall = t.elapsed().as_secs_f64() * 1e3;
        let all = std::env::var_os("PROBE_ALL").is_some();
        let parts: Vec<String> = if all { Phase::ALL.to_vec() } else { PLANT.to_vec() }
            .iter()
            .filter(|&&p| !all || profile::nanos(p) > 100_000)
            .map(|&p| format!("\"{p:?}\":{:.3}", profile::nanos(p) as f64 / 1e6))
            .collect();
        let flora = profile::nanos(Phase::FloraStep) as f64 / 1e6;
        flora_sum += flora;
        flora_max = flora_max.max(flora);
        wall_sum += wall;
        wall_max = wall_max.max(wall);
        println!("{{\"kind\":\"tick\",\"tick\":{tick},\"wall_ms\":{wall:.3},\"churn_ms\":{churn_ms:.3},{}}}", parts.join(","));
    }
    let n = ticks.max(1) as f64;
    println!(
        "{{\"kind\":\"summary\",\"ticks\":{ticks},\"flora_mean_ms\":{:.3},\"flora_max_ms\":{flora_max:.3},\"wall_mean_ms\":{:.3},\"wall_max_ms\":{wall_max:.3},\"stands_end\":{}}}",
        flora_sum / n,
        wall_sum / n,
        sim.flora().view().stands.len(),
    );
}
