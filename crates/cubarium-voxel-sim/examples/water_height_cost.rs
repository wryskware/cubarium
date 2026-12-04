//! **WATER-AIR-SKIP's readout**: what a world's water step costs, by phase, so a taller
//! world's cost can be read against a shorter one on the same land. Measurement only.
//!
//! ```text
//! cargo run --release -p cubarium-voxel-sim --features profile --example water_height_cost -- \
//!   [config=FILE.toml] [set=world.height=256 ...] [seed=1] [threads=8] [settle_s=10]
//!   [windows=3] [ticks=50] [world_only=0|1] [label=NAME]
//! ```
//!
//! `world_only=0` (the default) founds the world as a study does (`found`), assembles it as
//! the display runs it (`Sim::ambient`, `threads` workers), steps `settle_s` sim seconds and
//! then times `windows` windows of `ticks` ticks. `world_only=1` skips the plants and
//! animals: `World::new` from the config, `settle_s` seconds of `World::step_with`, then the
//! same windows of world steps (the water alone, faster to found).
//!
//! Prints one `phase` line per profile phase that ran (median over the windows of its mean
//! ms per tick) and one `tick` line (median over the windows of the median tick ms), all
//! prefixed with `label`, so two binaries' output can be joined by phase name.
use cubarium_voxel::profile::{self, Phase};
use cubarium_voxel::{TICK_HZ, World};
use cubarium_voxel_sim::found::{LayerConfig, Seeds, found};
use cubarium_voxel_sim::params::{Layers, Params};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::time::Instant;

enum Runner {
    Sim(Box<Sim>),
    World(Box<World>, usize),
}

impl Runner {
    fn step(&mut self) {
        match self {
            Runner::Sim(s) => s.step(),
            Runner::World(w, threads) => w.step_with(*threads),
        }
    }
    fn world(&self) -> &World {
        match self {
            Runner::Sim(s) => s.world(),
            Runner::World(w, _) => w,
        }
    }
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
}

fn main() -> Result<(), String> {
    // FAUNA-TRIM: this tool reads the fine clocks (spots, rules, act stages), which are opt-in.
    cubarium_voxel::profile::set_fine(true);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: f64| {
        get(key).map_or(Ok(d), |v| v.parse::<f64>().map_err(|e| format!("{key}{e}")))
    };
    let file = get("config=").unwrap_or("config/desktop/terrain-stack-512.toml");
    let doc: toml::Table = std::fs::read_to_string(file)
        .map_err(|e| format!("{file}: {e}"))?
        .parse()
        .map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args
        .iter()
        .filter_map(|a| a.strip_prefix("set="))
        .map(str::to_string)
        .collect();
    let p = Params::resolve(&Layers {
        file: Some(doc),
        sets,
        ..Layers::default()
    })?;
    let seed = num("seed=", 1.0)? as u64;
    let threads = num("threads=", 8.0)? as usize;
    let windows = num("windows=", 3.0)? as usize;
    let ticks = num("ticks=", 50.0)? as usize;
    let label = get("label=").unwrap_or("run").to_string();
    cubarium_voxel::set_thread_override(threads);
    let t0 = Instant::now();
    let mut run = if get("world_only=") == Some("1") {
        let w = World::new(cubarium_voxel::Config {
            seed,
            ..p.world.clone()
        });
        Runner::World(Box::new(w), threads)
    } else {
        let f = found(
            &p.world,
            &LayerConfig::new(&p, p.world.voxel_m),
            p.fauna.founder_counts(),
            Seeds::from(seed),
            false,
        );
        Runner::Sim(Box::new(Sim::ambient(
            f.world,
            f.flora,
            f.fauna,
            SimConfig::with_threads(threads),
        )))
    };
    let found_s = t0.elapsed().as_secs_f64();
    for _ in 0..(num("settle_s=", 10.0)? * f64::from(TICK_HZ)) as u64 {
        run.step();
    }
    let c = run.world().config().clone();
    println!(
        "{label} world {}x{}x{} seed {seed} threads {threads}; founded {found_s:.1} s; wet cells {}",
        c.width,
        c.height,
        c.depth,
        run.world().wet_cells()
    );
    let mut tick_ms: Vec<f64> = Vec::new();
    let mut phase_ms: Vec<Vec<f64>> = vec![Vec::new(); Phase::COUNT];
    for _ in 0..windows {
        profile::reset();
        let mut ms: Vec<f64> = Vec::with_capacity(ticks);
        for _ in 0..ticks {
            let t = Instant::now();
            run.step();
            ms.push(t.elapsed().as_secs_f64() * 1e3);
        }
        tick_ms.push(median(&mut ms));
        for p in Phase::ALL {
            phase_ms[p.index()].push(profile::nanos(p) as f64 / 1e6 / ticks.max(1) as f64);
        }
    }
    println!("{label} tick median_ms {:.3}", median(&mut tick_ms));
    for p in Phase::ALL {
        let v = &mut phase_ms[p.index()];
        if v.iter().all(|&x| x == 0.0) {
            continue;
        }
        println!("{label} phase {:<48} {:.3}", p.name().trim(), median(v));
    }
    Ok(())
}
