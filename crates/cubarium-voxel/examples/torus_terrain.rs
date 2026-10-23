//! WRAP-TERRAIN's checks on a generated world, per seed: `cargo run --release -p cubarium-voxel
//! --example torus_terrain -- <config.toml> <seed>...` (seeds 1-8 by default; the config's
//! `[world]` table, topology included). One line per seed:
//!
//! - the 99th percentile of the column-top step across each seam and inside it, voxels, and
//!   the share of inside lines at least as rough as the seam ([`terrarium::seam_steps`]);
//!   `x_ok`/`z_ok` are the plan's check (seam p99 no larger than the inside's);
//! - the walk gate ([`walk::around_the_ring`], which on a torus is [`walk::around_the_torus`])
//!   at the founding's 0.5 m step, and the largest component's routes ([`walk::torus_routes`]);
//! - whether the spring's water reaches the lake ([`terrarium::spring_reaches_lake`]);
//! - the build's own report: spires, halls, arches, groves, the creek's length and fall.
//!
//! Development diagnostics only.

use cubarium_voxel::{World, terrarium, walk};

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("a config.toml");
    let base = cubarium_voxel::world_config_from_file(std::path::Path::new(&path)).expect("a config file's [world]");
    let seeds: Vec<u64> = args.map(|s| s.parse().expect("a seed")).collect();
    let seeds = if seeds.is_empty() { (1..=8).collect() } else { seeds };
    println!(
        "seed,topology,seam_x_p99,inside_x_p99,rank_x,seam_z_p99,inside_z_p99,rank_z,x_ok,z_ok,walk_gate,round_x,round_z,seam_x_step,seam_z_step,\
         spring_reaches_lake,spires,halls,arches,groves,river_m,river_drop_m,build_s"
    );
    let mut all = true;
    for seed in seeds {
        let config = cubarium_voxel::Config { seed, ..base.clone() };
        let t0 = std::time::Instant::now();
        let (world, report) = World::new_reporting(config.clone());
        let build_s = t0.elapsed().as_secs_f64();
        let steps = terrarium::seam_steps(&world);
        let torus = config.topology.wraps_z();
        let x_ok = steps.seam_x <= steps.inside_x;
        let z_ok = !torus || steps.seam_z <= steps.inside_z;
        let gate = walk::around_the_ring(&world, 0.5);
        let routes = if torus { walk::torus_routes(&world, 0.5).first().copied().unwrap_or_default() } else { Default::default() };
        let rise = terrarium::spring_rise_to_lake(&world);
        let spring = terrarium::spring_reaches_lake(&world);
        let r = report.unwrap_or_default();
        all &= x_ok && z_ok && gate && spring;
        println!(
            "{seed},{:?},{},{},{:.3},{},{},{:.3},{x_ok},{z_ok},{gate},{},{},{},{},{spring}:{rise:?},{},{},{},{},{:.2},{:.2},{build_s:.1}",
            config.topology,
            steps.seam_x,
            steps.inside_x,
            steps.rank_x,
            steps.seam_z,
            steps.inside_z,
            steps.rank_z,
            routes.round_x,
            routes.round_z,
            routes.seam_x,
            routes.seam_z,
            r.spires,
            r.halls,
            r.arches,
            r.groves,
            r.river_m,
            r.river_drop_m,
        );
    }
    println!("ALL {}", if all { "PASS" } else { "FAIL" });
}
