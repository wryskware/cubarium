//! **PATH-S2's check and cost readout**: on a generated world (no plants or animals), every
//! lineage's walking graphs read off the shared, chunked L0 against the monolithic build
//! (the oracle), and what each costs.
//!
//! - **Equality** (loud: a mismatch exits non-zero): per lineage, the terrain graph from the
//!   all-lineage L0 (serial and threaded), the single-lineage L0 build, the live walking graph
//!   derived from the terrain graph, and the founding graph, each against the oracle's
//!   (`RouteGraph::differs_from`: nodes, index, rows in order, lines, components, sizes,
//!   canonical extents).
//! - **Time**: the summed per-lineage oracle builds (the plan's 1.77 s baseline on wide),
//!   the summed single-lineage L0 builds, and one all-lineage L0 build, serial and on
//!   `threads`.
//! - **Memory**: per lineage the terrain graph with the old hash index (est.: hashbrown
//!   buckets of `(Site, usize)`) against the L0's (its per-face remap), and the shared L0's own
//!   bytes once.
//!
//! `route_l0_cost [config=FILE.toml[,FILE.toml...] | preset=wide] [seed=1] [settle=200] [threads=8] [reps=1]`
//! (several configs: each in turn; the exit status is non-zero if any graph differs.)
use cubarium_voxel::{Preset, World};
use cubarium_voxel_fauna::{FaunaConfig, Founder, RouteGraph, RouteTerrain};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let files: Vec<Option<String>> = match args.iter().find_map(|a| a.strip_prefix("config=")) {
        Some(list) => list.split(',').map(|f| Some(f.to_string())).collect(),
        None => vec![None],
    };
    let mut failed = Vec::new();
    for file in &files {
        println!("== {}", file.as_deref().unwrap_or("preset"));
        if let Err(e) = run(&args, file.as_deref()) {
            println!("FAILED: {e}");
            failed.push(format!("{}: {e}", file.as_deref().unwrap_or("preset")));
        }
    }
    if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
}

fn run(args: &[String], file: Option<&str>) -> Result<(), String> {
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let (mut config, fauna) = if let Some(file) = file {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
        let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers { file: Some(doc), genome: None, sets: vec![] })?;
        (p.world, p.fauna)
    } else {
        (Preset::find(get("preset=").unwrap_or("wide")).ok_or("no such preset")?.config(), FaunaConfig::default())
    };
    config.seed = num("seed=", 1)?;
    let threads = num("threads=", 8)? as usize;
    let reps = num("reps=", 1)?.max(1);
    let t0 = std::time::Instant::now();
    let mut world = World::new(config);
    for _ in 0..num("settle=", 200)? {
        world.step_with(threads);
    }
    let c = world.config();
    println!("world {}x{}x{} (W x H x D), built and settled in {:.1} s", c.width, c.height, c.depth, t0.elapsed().as_secs_f64());
    let view = world.view();
    let (clear, line, margin) = (fauna.route_clearance_m, fauna.route_line_clearance_m, fauna.founding.clearance_margin_m);
    let all: Vec<_> = Founder::ALL.iter().map(|&f| fauna.founder(f)).collect();
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1e3;

    // Time: the oracle and the single-lineage L0, per lineage.
    let mut oracle = Vec::new();
    let mut single = Vec::new();
    let (mut oracle_ms, mut single_ms) = (vec![0.0; all.len()], vec![0.0; all.len()]);
    for _ in 0..reps {
        oracle.clear();
        single.clear();
        for (k, phys) in all.iter().enumerate() {
            let a = std::time::Instant::now();
            oracle.push(RouteTerrain::oracle_for_walking(&view, phys, clear, line));
            oracle_ms[k] += ms(a);
            let b = std::time::Instant::now();
            single.push(RouteTerrain::for_walking(&view, phys, clear, line));
            single_ms[k] += ms(b);
        }
    }
    // Time: one all-lineage L0, serial and threaded.
    let (mut shared_ms, mut shared_par_ms) = (0.0, 0.0);
    let (mut shared, mut l0_bytes) = (Vec::new(), 0);
    let mut shared_par = Vec::new();
    for _ in 0..reps {
        let a = std::time::Instant::now();
        (shared, l0_bytes) = RouteTerrain::for_walking_all(&view, &all, clear, line, 1);
        shared_ms += ms(a);
        let b = std::time::Instant::now();
        shared_par = RouteTerrain::for_walking_all(&view, &all, clear, line, threads).0;
        shared_par_ms += ms(b);
    }
    let r = reps as f64;

    // Equality and memory.
    let mut bad = 0;
    let hash_est = |n: usize| {
        // hashbrown: buckets a power of two holding n at 7/8 load, one control byte each.
        let buckets = if n < 8 { 8 } else { (n * 8 / 7).next_power_of_two() };
        buckets * (std::mem::size_of::<(cubarium_voxel_flora::Site, usize)>() + 1)
    };
    let (mut old_bytes, mut new_bytes) = (0usize, 0usize);
    println!("lineage,terrain_nodes,live_nodes,oracle_ms,single_l0_ms,old_terrain_kb_est,new_terrain_kb,shared,shared_par,single,live,founding");
    for (k, (&f, phys)) in Founder::ALL.iter().zip(&all).enumerate() {
        let truth = oracle[k].whole();
        let verdict = |g: &RouteGraph, o: &RouteGraph| match g.differs_from(o) {
            None => "same".to_string(),
            Some(d) => format!("DIFFERS({d})"),
        };
        let v_shared = verdict(&shared[k].whole(), &truth);
        let v_par = verdict(&shared_par[k].whole(), &truth);
        let v_single = verdict(&single[k].whole(), &truth);
        let mut keep = Vec::new();
        shared[k].wadeable(&view, &mut keep);
        let live = shared[k].graph(&keep);
        let v_live = verdict(&live, &RouteGraph::oracle_for_walking(&view, phys, clear, line));
        let v_found = verdict(&RouteGraph::for_founder(&view, phys, margin), &RouteGraph::oracle_for_founder(&view, phys, margin));
        bad += [&v_shared, &v_par, &v_single, &v_live, &v_found].iter().filter(|v| v.as_str() != "same").count();
        let n = oracle[k].len();
        // The oracle's index is a remap over its own nodes (4 B each); the old one was a hash map.
        let old = oracle[k].bytes() - 4 * n + hash_est(n);
        let new = shared[k].bytes();
        old_bytes += old;
        new_bytes += new;
        println!(
            "{},{n},{},{:.1},{:.1},{:.0},{:.0},{v_shared},{v_par},{v_single},{v_live},{v_found}",
            f.name(),
            live.faces.len(),
            oracle_ms[k] / r,
            single_ms[k] / r,
            old as f64 / 1024.0,
            new as f64 / 1024.0
        );
    }
    let sum = |v: &[f64]| v.iter().sum::<f64>() / r;
    println!("time_ms: oracle_sum {:.1}, single_l0_sum {:.1}, shared_all_serial {:.1}, shared_all_threads{threads} {:.1}", sum(&oracle_ms), sum(&single_ms), shared_ms / r, shared_par_ms / r);
    println!(
        "memory_kb: terrain graphs old (hash index, est.) {:.0}, new (remap) {:.0}, shared L0 once (columns + masks + edges + order) {:.0}, new total {:.0}",
        old_bytes as f64 / 1024.0,
        new_bytes as f64 / 1024.0,
        l0_bytes as f64 / 1024.0,
        (new_bytes + l0_bytes) as f64 / 1024.0
    );
    if bad > 0 {
        return Err(format!("{bad} graphs differ from the oracle"));
    }
    println!("equality: every lineage's graphs equal the oracle's");
    Ok(())
}
