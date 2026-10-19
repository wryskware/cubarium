//! **ROUTE-GRAPH's cost probe**: on a generated preset world (no plants or animals), per
//! lineage, how long the walking graph takes to build fresh, its terrain graph to build, the
//! per-tick water check and a re-derivation; then a stretch of ticks with and without a
//! shower, counting the ticks on which some node's wadeability flipped (the re-derivations
//! the kept graph would make) and timing them. Headless; readouts on stdout.
//!
//! `route_graph_cost [config=FILE.toml | preset=wide] [seed=1] [settle=600] [dry=600] [shower=400] [after=600] [threads=8]`
//! (`config=`: a host TOML's `[world]`, resolved as the founding resolves it.)
//! (tick counts; the shower is `RainPulse`s at the world's rain rate over every column.)
use cubarium_voxel::{Command, Preset, World};
use cubarium_voxel_fauna::{FaunaConfig, Founder};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let mut config = if let Some(file) = get("config=") {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
        let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers { file: Some(doc), genome: None, sets: vec![] })?;
        p.world
    } else {
        Preset::find(get("preset=").unwrap_or("wide")).ok_or("no such preset")?.config()
    };
    config.seed = num("seed=", 1)?;
    let threads = num("threads=", 8)? as usize;
    let t0 = std::time::Instant::now();
    let mut world = World::new(config);
    println!("world {}x{}x{} built in {:.1} s", world.config().width, world.config().height, world.config().depth, t0.elapsed().as_secs_f64());
    for _ in 0..num("settle=", 600)? {
        world.step_with(threads);
    }
    let fauna = FaunaConfig::default();
    let view = world.view();
    let mut terrains = Vec::new();
    println!("lineage,wade_m,terrain_nodes,nodes,fresh_ms,terrain_ms,check_ms,derive_ms,same");
    for f in Founder::ALL {
        let phys = fauna.founder(f);
        let a = std::time::Instant::now();
        let fresh = fauna.walking_graph(&view, phys);
        let fresh_ms = a.elapsed().as_secs_f64() * 1e3;
        let b = std::time::Instant::now();
        let terrain = fauna.walking_terrain(&view, phys);
        let terrain_ms = b.elapsed().as_secs_f64() * 1e3;
        let mut keep = Vec::new();
        let c = std::time::Instant::now();
        terrain.wadeable(&view, &mut keep);
        let check_ms = c.elapsed().as_secs_f64() * 1e3;
        let d = std::time::Instant::now();
        let derived = terrain.graph(&keep);
        let derive_ms = d.elapsed().as_secs_f64() * 1e3;
        println!(
            "{},{:.3},{},{},{fresh_ms:.1},{terrain_ms:.1},{check_ms:.3},{derive_ms:.2},{}",
            f.name(),
            phys.wade_depth_m(&phys.adult_body()),
            terrain.len(),
            fresh.faces.len(),
            derived.differs_from(&fresh).map_or("yes".to_string(), |d| format!("NO {d}"))
        );
        terrains.push((f, terrain, keep));
    }
    let cols = f64::from(world.config().width * world.config().depth);
    let pulse = world.config().rain_m_per_s * cols * world.config().voxel_m * world.config().voxel_m * cubarium_voxel::DT;
    for (phase, ticks, rain) in [("dry", num("dry=", 600)?, false), ("shower", num("shower=", 400)?, true), ("after", num("after=", 600)?, false)] {
        let mut flips = vec![(0u64, 0u64, 0.0f64, 0.0f64); terrains.len()];
        let mut distinct: Vec<std::collections::HashSet<usize>> = vec![Default::default(); terrains.len()];
        // Flips back to the state before the last one (a node toggling A, B, A).
        let mut back = vec![0u64; terrains.len()];
        let mut before: Vec<Option<Vec<bool>>> = vec![None; terrains.len()];
        let mut raining = 0;
        for _ in 0..ticks {
            if rain {
                world.apply(Command::RainPulse { volume_m3: pulse });
            }
            world.step_with(threads);
            let view = world.view();
            raining += u64::from(view.is_raining());
            for (k, (_, terrain, keep)) in terrains.iter_mut().enumerate() {
                let mut now = Vec::new();
                let c = std::time::Instant::now();
                terrain.wadeable(&view, &mut now);
                flips[k].2 += c.elapsed().as_secs_f64() * 1e3;
                let n = now.iter().zip(keep.iter()).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| distinct[k].insert(i)).count() as u64;
                if n > 0 {
                    flips[k].0 += 1;
                    flips[k].1 += n;
                    let d = std::time::Instant::now();
                    let _ = terrain.graph(&now);
                    flips[k].3 += d.elapsed().as_secs_f64() * 1e3;
                    if before[k].as_ref() == Some(&now) {
                        back[k] += 1;
                    }
                    before[k] = Some(std::mem::replace(keep, now));
                }
            }
        }
        println!("phase {phase}: {ticks} ticks, weather raining {raining}, pulse {pulse:.5} m3/tick");
        println!("lineage,flip_ticks,nodes_flipped,distinct_nodes,back_to_previous,check_ms_mean,derive_ms_mean");
        for (k, (f, _, _)) in terrains.iter().enumerate() {
            let (t, n, c, d) = flips[k];
            println!("{},{t},{n},{},{},{:.3},{:.2}", f.name(), distinct[k].len(), back[k], c / ticks.max(1) as f64, if t > 0 { d / t as f64 } else { 0.0 });
        }
    }
    Ok(())
}
