//! Trace the route component of each grown Veilhound and the den it remembers.
//! Options: `seeds=`, `seconds=`, `bodies=`, `fullness=`, `every_s=`, and `moves=1`.

use cubarium_search::es::voxel::live::{ecology::EcologyParams, world};

fn arg<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")))
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    cubarium_voxel::world::set_thread_override(1);
    let f = cubarium_search::es::voxel::parse_founder(arg(&args, "founder").unwrap_or("chorister"))?;
    let seeds: Vec<u64> = arg(&args, "seeds").unwrap_or("9").split(',').filter_map(|s| s.parse().ok()).collect();
    let seconds: u64 = arg(&args, "seconds").and_then(|v| v.parse().ok()).unwrap_or(600);
    let bodies: usize = arg(&args, "bodies").and_then(|v| v.parse().ok()).unwrap_or(8);
    let fullness: Option<f64> = arg(&args, "fullness").and_then(|v| v.parse().ok());
    let every: u64 = arg(&args, "every_s").and_then(|v| v.parse().ok()).unwrap_or(30).max(1);
    let per_s = u64::from(cubarium_voxel_fauna::TICK_HZ);
    for seed in seeds {
        let eco = EcologyParams::defaults();
        let mut sim = match world::try_found_world(&world::training_config(), seed, eco.fauna().founder_counts(), &eco) {
            Ok((sim, _)) => sim,
            Err(why) => {
                eprintln!("# skipped seed {seed}: {why}");
                continue;
            }
        };
        world::top_up(&mut sim, world::TopUp { founder: f, bodies, fullness });
        let moves = arg(&args, "moves").is_some_and(|v| v == "1");
        let mut last = rustc_hash::FxHashMap::default();
        for tick in 1..=seconds * per_s {
            sim.step();
            let sample = tick % (every * per_s) == 0;
            if !moves && !sample {
                continue;
            }
            let fauna = sim.fauna();
            let view = sim.world().view();
            let phys = fauna.config().founder(f);
            let graph = fauna.config().walking_graph(&view, phys);
            let (mut grown, mut on_graph, mut with_den) = (0, 0, 0);
            for a in fauna.animals().iter().filter(|a| a.founder == Some(f) && !cubarium_voxel_fauna::social::dependent(fauna.config(), a)) {
                let reach = (phys.body_at(a.body).footprint_radius() / view.config.voxel_m).ceil() as u32;
                let node = graph.node_near(a.site, (a.pose.x, a.pose.z), reach);
                let here = node.map(|n| graph.components[n]);
                let den = fauna.den_of(a.id);
                let home = den.and_then(|s| graph.component_of(s));
                grown += 1;
                on_graph += usize::from(here.is_some());
                with_den += usize::from(here.is_some() && here == home);
                if moves && let Some(was) = last.insert(a.id, here) && was != here {
                    println!("seed={seed} tick={tick} hound={} component {was:?} -> {here:?}", a.id);
                }
                if sample {
                    println!("seed={seed} tick={tick} hound={} at={:?} component={here:?} den={den:?} den_component={home:?}", a.id, a.site);
                }
            }
            if sample {
                println!("seed={seed} t={}s grown={grown} on_graph={on_graph} with_den={with_den}", tick / per_s);
            }
        }
    }
    Ok(())
}
