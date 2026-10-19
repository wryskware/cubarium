//! **PATH-S4's check and cost readout** (`design/pathfinding-plan-2026-10-18.md` §3.3, §9
//! "S4"): every lineage's live walking graph kept as a wet mask over its terrain graph
//! ([`RouteGraph::rewet`]) and the water read off the world's wet set
//! ([`RouteWater::read`]), against the derivation before PATH-S4 (a compact graph remapped
//! from the terrain graph, [`RouteTerrain::oracle_graph`]) and the scan of every support face
//! ([`RouteWater::read_scan`]), tick by tick through a water sequence on a generated world.
//!
//! The sequence: a pond poured into the lowest basin (`pour=` ticks), left to settle, a shower
//! over the whole map, its drying, and a drain dug out of the basin. Each tick: the world steps,
//! the water is read both ways, and for each lineage the nodes whose wadeability changed are
//! flipped on its graph.
//!
//! - `mode=cost`: per phase, the µs per tick of each water read (new / before), and per
//!   lineage-tick with flips the µs of the re-wetting against the remapped derivation, with
//!   the flips, the re-wettings repaired locally and the nodes their repairs walked.
//! - `mode=check` (loud: a mismatch exits non-zero): every tick, the two reads list the same
//!   faces, and every lineage's re-wetted graph equals a whole relabelling of its mask
//!   (`RouteGraph::labels_differ`: ids, sizes, extents and the records the repair reads) and
//!   the remapped derivation (`RouteGraph::differs_from`); every `fresh=`th tick each also
//!   equals a fresh build of the world (`FaunaConfig::walking_graph`).
//!
//! `route_wet_cost mode=cost|check [config=FILE.toml[,FILE.toml...]] [set=world.width=512 ...]
//! [seed=1] [settle=20] [threads=8] [pour=60] [still=60] [shower=20] [dry=120] [drain=60]
//! [fresh=10]`
use cubarium_voxel::{Command, Material, World};
use cubarium_voxel_fauna::{Founder, RouteGraph, RouteTerrain, RouteWater};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let list = args.iter().find_map(|a| a.strip_prefix("config=")).unwrap_or("config/desktop/terrarium.toml");
    let mut failed = Vec::new();
    for file in list.split(',') {
        if let Err(e) = run(&args, file) {
            println!("FAILED: {e}");
            failed.push(format!("{file}: {e}"));
        }
    }
    if failed.is_empty() { Ok(()) } else { Err(failed.join("; ")) }
}

/// A lineage's name in this readout (the pack predator by its name, not its code identifier).
fn label(f: Founder) -> &'static str {
    match f {
        Founder::Chorister => "veilhound",
        f => f.name(),
    }
}

/// One phase's tallies.
#[derive(Default, Clone)]
struct Phase {
    ticks: u64,
    read_new_s: f64,
    read_old_s: f64,
    wet_faces: u64,
    /// Lineage-ticks with flips, flips, local ones, nodes walked.
    events: u64,
    flips: u64,
    local: u64,
    visited: u64,
    over: u64,
    new_s: f64,
    old_s: f64,
    new_max_s: f64,
    old_max_s: f64,
}

fn run(args: &[String], file: &str) -> Result<(), String> {
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let doc: toml::Table = text.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers { file: Some(doc), genome: None, sets })?;
    let (mut config, fauna) = (p.world, p.fauna);
    config.seed = num("seed=", 1)?;
    let threads = num("threads=", 8)? as usize;
    let check = match get("mode=").unwrap_or("cost") {
        "cost" => false,
        "check" => true,
        m => return Err(format!("no mode {m}")),
    };
    let fresh_every = num("fresh=", 10)?.max(1);
    let t0 = std::time::Instant::now();
    let mut world = World::new(config);
    for _ in 0..num("settle=", 20)? {
        world.step_with(threads);
    }
    let c = world.config().clone();
    println!("== {file} seed {}: world {}x{}x{} (W x H x D), built and settled in {:.1} s", c.seed, c.width, c.height, c.depth, t0.elapsed().as_secs_f64());

    let phys: Vec<_> = Founder::ALL.iter().map(|&f| *fauna.founder(f)).collect();
    let refs: Vec<_> = phys.iter().collect();
    let t1 = std::time::Instant::now();
    let (mut terrains, _) = RouteTerrain::for_walking_all(&world.view(), &refs, fauna.route_clearance_m, fauna.route_line_clearance_m, threads);
    let (mut new_w, mut old_w) = (RouteWater::new(&world.view()), RouteWater::new(&world.view()));
    for t in &mut terrains {
        t.bind(&new_w);
    }
    let wades: Vec<f64> = Founder::ALL.iter().map(|&f| fauna.founder(f).wade_depth_m(&fauna.founder(f).adult_body())).filter(|d| *d >= 0.0).collect();
    let over = wades.iter().copied().fold(f64::INFINITY, f64::min);
    let cap = wades.iter().copied().filter(|d| d.is_finite()).fold(0.0, f64::max);
    let mut keep: Vec<Vec<bool>> = Vec::new();
    let mut deep: Vec<Vec<u32>> = Vec::new();
    let mut graphs: Vec<RouteGraph> = Vec::new();
    for t in &terrains {
        let mut k = Vec::new();
        t.wadeable(&world.view(), &mut k);
        deep.push((0..k.len() as u32).filter(|&i| !k[i as usize]).collect());
        graphs.push(t.graph(&k));
        keep.push(k);
    }
    let nodes: usize = terrains.iter().map(RouteTerrain::len).sum();
    println!("terrain graphs: {nodes} nodes over {} lineages, built in {:.2} s", Founder::COUNT, t1.elapsed().as_secs_f64());

    // The lowest column in the middle half of the map: the pond goes there.
    let (w, d) = (c.width, c.depth);
    let mut low = (u32::MAX, 0u32, 0u32);
    for z in d / 4..(3 * d / 4).max(d / 4 + 1) {
        for x in 0..w {
            if let Some(s) = cubarium_voxel_flora::highest_support(&world.view(), i64::from(x), z)
                && s.y < low.0
            {
                low = (s.y, x, z);
            }
        }
    }
    let (_, px, pz) = low;
    println!("pond at ({px}, {pz}), floor layer {}", low.0);
    let cell = c.voxel_m.powi(3);
    let phases = [("pour", num("pour=", 60)?), ("still", num("still=", 60)?), ("shower", num("shower=", 20)?), ("dry", num("dry=", 120)?), ("drain", num("drain=", 60)?)];
    let mut bad = 0usize;
    let mut fresh_checks = 0u64;
    for (name, ticks) in phases {
        let mut ph = Phase::default();
        if name == "drain" {
            // A trench out of the basin, down to its floor, 24 columns east.
            for dx in 0..24u32 {
                let x = (px + dx) % w;
                let top = cubarium_voxel_flora::highest_support(&world.view(), i64::from(x), pz).map_or(0, |s| s.y);
                for y in low.0.max(1)..=top {
                    world.apply(Command::SetMaterial { x: i64::from(x), y, z: pz, material: Material::Air });
                }
            }
            // The terrain moved: the terrain graphs and their water faces are rebuilt (S3's
            // business, outside this readout), the masks re-read.
            let (ts, _) = RouteTerrain::for_walking_all(&world.view(), &refs, fauna.route_clearance_m, fauna.route_line_clearance_m, threads);
            terrains = ts;
            new_w = RouteWater::new(&world.view());
            old_w = RouteWater::new(&world.view());
            for (k, t) in terrains.iter_mut().enumerate() {
                t.bind(&new_w);
                let mut kk = Vec::new();
                t.wadeable(&world.view(), &mut kk);
                deep[k] = (0..kk.len() as u32).filter(|&i| !kk[i as usize]).collect();
                graphs[k] = t.graph(&kk);
                keep[k] = kk;
            }
        }
        for tick in 0..ticks {
            match name {
                "pour" => {
                    for dz in 0..8u32 {
                        for dx in 0..8u32 {
                            let (x, z) = ((px + dx + w - 4) % w, (pz + dz).saturating_sub(4).min(d - 1));
                            world.apply(Command::AddWater { x: i64::from(x), y: low.0 + 2, z, volume_m3: 0.5 * cell });
                        }
                    }
                }
                "shower" => {
                    world.apply(Command::RainPulse { volume_m3: 0.002 * f64::from(w * d) * c.voxel_m * c.voxel_m });
                }
                _ => {}
            }
            world.step_with(threads);
            let view = world.view();
            // Each read first on alternate ticks, so neither always finds the other's cache.
            for k in 0..2 {
                if (tick + k) % 2 == 0 {
                    let t = std::time::Instant::now();
                    new_w.read(&view, over, cap);
                    ph.read_new_s += t.elapsed().as_secs_f64();
                } else {
                    let t = std::time::Instant::now();
                    old_w.read_scan(&view, over);
                    ph.read_old_s += t.elapsed().as_secs_f64();
                }
            }
            ph.wet_faces += new_w.wet_len() as u64;
            ph.ticks += 1;
            // The same faces; each depth the same, or both past the cap.
            let same = |a: &[(cubarium_voxel_flora::Site, f64)], b: &[(cubarium_voxel_flora::Site, f64)]| {
                a.len() == b.len() && a.iter().zip(b).all(|(p, q)| p.0 == q.0 && (p.1 == q.1 || (p.1 > cap && q.1 > cap)))
            };
            if check && !same(&new_w.wet_faces(), &old_w.wet_faces()) {
                println!("MISMATCH {name} tick {tick}: the wet-set read lists {} faces, the scan {}", new_w.wet_len(), old_w.wet_len());
                bad += 1;
            }
            for (k, &f) in Founder::ALL.iter().enumerate() {
                let tr = &terrains[k];
                let mut now = Vec::new();
                if tr.wade_m() >= 0.0 {
                    tr.deep_nodes(&new_w, &mut now);
                } else {
                    let mut kk = Vec::new();
                    tr.wadeable(&view, &mut kk);
                    now = (0..kk.len() as u32).filter(|&i| !kk[i as usize]).collect();
                }
                if now != deep[k] {
                    let flips = flips_between(&deep[k], &now);
                    for &(i, dp) in &flips {
                        keep[k][i as usize] = !dp;
                    }
                    let t = std::time::Instant::now();
                    let (g, how) = graphs[k].rewet(&flips);
                    let dt_new = t.elapsed().as_secs_f64();
                    let t = std::time::Instant::now();
                    let old = tr.oracle_graph(&keep[k]);
                    let dt_old = t.elapsed().as_secs_f64();
                    ph.events += 1;
                    ph.flips += how.flips as u64;
                    ph.local += u64::from(how.local);
                    ph.visited += how.visited as u64;
                    ph.over += how.over_budget as u64;
                    ph.new_s += dt_new;
                    ph.old_s += dt_old;
                    ph.new_max_s = ph.new_max_s.max(dt_new);
                    ph.old_max_s = ph.old_max_s.max(dt_old);
                    if check {
                        if let Some(why) = g.labels_differ() {
                            println!("MISMATCH {name} tick {tick} {}: the repaired components: {why}", label(f));
                            bad += 1;
                        }
                        if let Some(why) = g.differs_from(&old) {
                            println!("MISMATCH {name} tick {tick} {}: against the remapped derivation: {why}", label(f));
                            bad += 1;
                        }
                    }
                    graphs[k] = g;
                    deep[k] = now;
                }
                if check && (tick % fresh_every == 0 || tick + 1 == ticks) {
                    let fresh = fauna.walking_graph(&view, fauna.founder(f));
                    fresh_checks += 1;
                    if let Some(why) = graphs[k].differs_from(&fresh) {
                        println!("MISMATCH {name} tick {tick} {}: against a fresh build: {why}", label(f));
                        bad += 1;
                    }
                }
            }
        }
        let per = |s: f64, n: u64| if n == 0 { 0.0 } else { s * 1e6 / n as f64 };
        println!(
            "{name:>6}: {} ticks, wet faces/tick {:.0}; read us/tick new {:.1} before {:.1} | flip events {} (local {}, over budget {}), flips {}, walked {} | us/event new {:.1} (max {:.0}) before {:.1} (max {:.0}) | us/flip new {:.2}",
            ph.ticks,
            ph.wet_faces as f64 / ph.ticks.max(1) as f64,
            per(ph.read_new_s, ph.ticks),
            per(ph.read_old_s, ph.ticks),
            ph.events,
            ph.local,
            ph.over,
            ph.flips,
            ph.visited,
            per(ph.new_s, ph.events),
            ph.new_max_s * 1e6,
            per(ph.old_s, ph.events),
            ph.old_max_s * 1e6,
            per(ph.new_s, ph.flips),
        );
    }
    let own: usize = graphs.iter().map(RouteGraph::own_bytes).sum();
    let shared: usize = terrains.iter().map(RouteTerrain::bytes).sum();
    println!("memory: live graphs' own (mask + components) {:.1} MB over terrain graphs {:.1} MB", own as f64 / 1e6, shared as f64 / 1e6);
    if check {
        println!("check: {} mismatches, {fresh_checks} fresh-build comparisons", bad);
        if bad > 0 {
            return Err(format!("{bad} mismatches"));
        }
    }
    Ok(())
}

/// The nodes that changed between two sorted deep lists, each with whether it is deep now.
fn flips_between(was: &[u32], now: &[u32]) -> Vec<(u32, bool)> {
    let (mut a, mut b) = (0, 0);
    let mut out = Vec::new();
    while a < was.len() || b < now.len() {
        match (was.get(a), now.get(b)) {
            (Some(&x), Some(&y)) if x == y => (a, b) = (a + 1, b + 1),
            (Some(&x), Some(&y)) if x < y => {
                out.push((x, false));
                a += 1;
            }
            (Some(&x), None) => {
                out.push((x, false));
                a += 1;
            }
            (_, Some(&y)) => {
                out.push((y, true));
                b += 1;
            }
            (None, None) => unreachable!(),
        }
    }
    out
}
