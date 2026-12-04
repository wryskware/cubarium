//! Column-index timing probe: the per-tick plant and animal cost on a grown save.
//! The optional final argument overrides `flora.column_index` with off, index, or
//! settle; otherwise the saved config applies. Prints layout facts, per-tick phase
//! timings, an order-free end digest, and phase means for plant and other ticks.
//!
//! cargo run --release -p cubarium-voxel-sim --features profile --example column_probe --
//!   <save dir> [ticks] [threads] [warm] [off|index|settle]
use std::time::Instant;

use cubarium_voxel::profile::{self, Phase};
use cubarium_voxel_sim::{Sim, SimConfig};

const PRINT: [Phase; 15] = [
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
    Phase::Settle,
    Phase::FaunaStep,
];

fn main() {
    // FAUNA-TRIM: this tool reads the fine clocks (spots, rules, act stages), which are opt-in.
    cubarium_voxel::profile::set_fine(true);
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::Path::new(&args[1]);
    let ticks: u64 = args.get(2).map_or(200, |a| a.parse().expect("ticks"));
    let threads: usize = args.get(3).map_or(8, |a| a.parse().expect("threads"));
    let warm: u64 = args.get(4).map_or(2, |a| a.parse().expect("warm"));
    cubarium_voxel::set_thread_override(threads);
    let load = Instant::now();
    let mut saved = cubarium_voxel_sim::saved::load(dir, &[]).expect("load");
    if let Some(mode) = args.get(5) {
        use cubarium_voxel_flora::ColumnIndex;
        let mut config = saved.flora.config().clone();
        config.column_index = match mode.as_str() {
            "off" => ColumnIndex::Off,
            "index" => ColumnIndex::Index,
            "settle" => ColumnIndex::Settle,
            _ => panic!("column_index: expected off, index, or settle"),
        };
        saved.flora.replace_config(config).expect("column_index override");
    }
    let mode = match saved.flora.config().column_index {
        cubarium_voxel_flora::ColumnIndex::Off => "off",
        cubarium_voxel_flora::ColumnIndex::Index => "index",
        cubarium_voxel_flora::ColumnIndex::Settle => "settle",
    };
    let load_s = load.elapsed().as_secs_f64();
    let mut sim = Sim::ambient(saved.world, saved.flora, saved.fauna, SimConfig::with_threads(threads));
    let (stands, ground) = (sim.flora().view().stands.len(), sim.flora().view().ground.len());
    let cols = |sites: &mut dyn Iterator<Item = (u32, u32)>| {
        let mut v: Vec<(u32, u32)> = sites.collect();
        v.sort_unstable();
        v.dedup();
        v.len()
    };
    let stand_cols = cols(&mut sim.flora().view().stands.iter().map(|s| (s.site.x, s.site.z)));
    let ground_cols = cols(&mut sim.flora().view().ground.iter().map(|g| (g.site.x, g.site.z)));
    let seed_bytes: usize = sim.flora().view().ground.iter().map(|g| g.seeds.capacity() * std::mem::size_of::<cubarium_voxel_flora::SeedCohort>()).sum();
    let c = sim.world().config().clone();
    println!(
        "{{\"kind\":\"start\",\"dir\":{:?},\"mode\":{mode:?},\"minute\":{},\"tick\":{},\"threads\":{threads},\"dims\":[{},{},{}],\"stands\":{stands},\"ground\":{ground},\"animals\":{},\"stand_bytes\":{},\"ground_bytes\":{},\"ground_seed_heap_bytes\":{seed_bytes},\"stand_columns\":{stand_cols},\"ground_columns\":{ground_cols},\"step_every\":{},\"load_s\":{load_s:.3}}}",
        dir.display().to_string(),
        saved.minute,
        sim.world().tick(),
        c.width,
        c.height,
        c.depth,
        sim.fauna().animals().len(),
        std::mem::size_of::<cubarium_voxel_flora::Stand>(),
        std::mem::size_of::<cubarium_voxel_flora::Ground>(),
        sim.flora().config().step_every,
    );
    for _ in 0..warm {
        sim.step();
    }
    let n = Phase::ALL.len();
    let (mut plant_sum, mut other_sum) = (vec![0f64; n], vec![0f64; n]);
    let (mut plant_n, mut other_n, mut plant_wall, mut other_wall) = (0u64, 0u64, 0f64, 0f64);
    for _ in 0..ticks {
        profile::reset();
        let t = Instant::now();
        let tick = sim.world().tick();
        sim.step();
        let wall = t.elapsed().as_secs_f64() * 1e3;
        let flora = profile::nanos(Phase::FloraStep) as f64 / 1e6;
        // The plant clock's tick is the one whose FloraStep did the step's work.
        let plant = flora > 1.0;
        let (sum, k, w) = if plant { (&mut plant_sum, &mut plant_n, &mut plant_wall) } else { (&mut other_sum, &mut other_n, &mut other_wall) };
        for (i, p) in Phase::ALL.iter().enumerate() {
            sum[i] += profile::nanos(*p) as f64 / 1e6;
        }
        *k += 1;
        *w += wall;
        let parts: Vec<String> = PRINT.iter().map(|&p| format!("\"{p:?}\":{:.3}", profile::nanos(p) as f64 / 1e6)).collect();
        println!("{{\"kind\":\"tick\",\"tick\":{tick},\"plant\":{plant},\"wall_ms\":{wall:.3},{}}}", parts.join(","));
    }
    let means = |sum: &[f64], k: u64| -> String {
        Phase::ALL
            .iter()
            .enumerate()
            .filter(|&(i, _)| sum[i] > 0.0)
            .map(|(i, p)| format!("\"{p:?}\":{:.4}", sum[i] / k.max(1) as f64))
            .collect::<Vec<_>>()
            .join(",")
    };
    // The end state, independent of storage order: stands and animals by id.
    let digest = {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        let mut st: Vec<_> = sim.flora().view().stands.iter().map(|s| (s.id, s.site.x, s.site.y, s.site.z, s.wood.to_bits(), s.foliage.to_bits(), s.reserve.to_bits())).collect();
        st.sort_unstable();
        st.hash(&mut h);
        let plants = h.finish();
        let mut h = std::hash::DefaultHasher::new();
        let mut an: Vec<_> = sim.fauna().animals().iter().map(|a| (a.id, a.pose.x.to_bits(), a.pose.z.to_bits())).collect();
        an.sort_unstable();
        an.hash(&mut h);
        (plants, h.finish())
    };
    println!(
        "{{\"kind\":\"digest\",\"plants\":\"{:016x}\",\"animals\":\"{:016x}\"}}",
        digest.0, digest.1
    );
    println!(
        "{{\"kind\":\"summary\",\"mode\":{mode:?},\"ticks\":{ticks},\"plant_ticks\":{plant_n},\"other_ticks\":{other_n},\"plant_wall_ms\":{:.3},\"other_wall_ms\":{:.3},\"plant\":{{{}}},\"other\":{{{}}},\"stands_end\":{},\"animals_end\":{}}}",
        plant_wall / plant_n.max(1) as f64,
        other_wall / other_n.max(1) as f64,
        means(&plant_sum, plant_n),
        means(&other_sum, other_n),
        sim.flora().view().stands.len(),
        sim.fauna().animals().len(),
    );
}
