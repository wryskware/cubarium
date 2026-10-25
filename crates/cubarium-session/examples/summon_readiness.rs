//! **SUMMON-READY readings**: the readiness report (`Sim::readiness`, the landing party knob)
//! on a just-founded world and on a grown checkpoint, so Wrysk can see where "ready" falls.
//!
//! ```text
//! cargo run -p cubarium-session --example summon_readiness -- found CONFIG SEED
//! cargo run -p cubarium-session --example summon_readiness -- grown DIR   # a saved world dir (world.bin, flora.bin, fauna.bin, minute)
//! ```
//! Prints one JSON line: the report, its `why`, and the world it read.

use std::path::PathBuf;

use cubarium_session::{WorldSpec, create, prepare_new};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (label, sim, minute) = match args.first().map(String::as_str) {
        Some("found") if args.len() >= 3 => {
            let spec = WorldSpec { config: Some(PathBuf::from(&args[1])), seed: Some(args[2].parse().expect("a seed")), ..WorldSpec::default() };
            let exec = spec.sim_params().expect("the spec");
            let p = prepare_new(&exec, &spec).expect("founded");
            (format!("found {} seed {}", args[1], args[2]), create::ready_sim(p.world, p.flora, p.fauna, exec.sim_config()), 0)
        }
        Some("grown") if args.len() >= 2 => {
            let s = cubarium_voxel_sim::saved::load(std::path::Path::new(&args[1]), &[]).expect("the saved world");
            let exec = cubarium_session::SimParams::default();
            (format!("grown {}", args[1]), create::ready_sim(s.world, s.flora, s.fauna, exec.sim_config()), s.minute)
        }
        _ => {
            eprintln!("usage: summon_readiness found CONFIG SEED | grown DIR");
            std::process::exit(2);
        }
    };
    let at = std::time::Instant::now();
    let r = sim.readiness();
    let ms = at.elapsed().as_secs_f64() * 1e3;
    let c = sim.world().config();
    let animals = sim.fauna().view().animals.len();
    let stands = sim.flora().view().stands.len();
    let mut v = serde_json::to_value(&r).expect("the report");
    v["why"] = serde_json::json!(r.why());
    let out = serde_json::json!({
        "world": label, "minute": minute, "size": [c.width, c.height, c.depth], "voxel_m": c.voxel_m,
        "animals": animals, "stands": stands, "check_ms": ms, "readiness": v,
    });
    println!("{out}");
}
