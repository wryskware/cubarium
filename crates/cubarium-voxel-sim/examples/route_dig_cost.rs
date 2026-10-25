//! **PATH-EXPORT's readout and check**: what a dig costs the animals' route graphs, every
//! lineage's walking graph brought to the dug terrain as [`Fauna`] keeps them (the shared L0's
//! patch, each changed lineage's graph, the water, the components, the versions), on the local
//! path and on the path before it (`RouteExport::Global`), side by side on one world, and
//! whether the two hand out the same graphs.
//!
//! ```text
//! cargo run --release -p cubarium-voxel-sim --example route_dig_cost -- [config=FILE.toml]
//!   [set=world.width=512 ...] [seed=1] [settle=20] [threads=8] [reps=8] [shape=dig|wall|fill|mix]
//!   [check=1] [fresh=1]
//! ```
//!
//! On a generated world (no founding: the route graphs read the terrain and its water alone)
//! stepped `settle` ticks, two layers read every lineage's graph once, one local and one on
//! the path before; then `reps` times: an order (`dig`: 8×8×2 dug at a random surface column;
//! `wall`: 8 columns raised 2 rock; `fill`: 8×8 raised one rock; `mix`: dig, wall and fill in
//! turn) applied in one batch, the world stepped one tick, and every lineage's graph read again
//! by each layer in one batch as a step's warm reads them, timed, with [`RouteStats`]' split. Loud (a difference exits non-zero): each
//! local graph against the one before's (`RouteGraph::differs_from`: nodes, rows, lines,
//! components, sizes, extents; the same faces and rows in the same numbering; the steps from a
//! few goals). `check=1` runs the local layer as `RouteExport::Check` (every carried graph,
//! its versions and its compare checked against the whole path's in place); `fresh=1` also
//! compares with a fresh layer's graphs each rep.
use cubarium_voxel::{CellEdit, Material, World};
use cubarium_voxel_fauna::{Fauna, Founder, RouteExport, RouteStats};
use std::time::Instant;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: u64| get(key).map_or(Ok(d), |v| v.parse::<u64>().map_err(|e| format!("{key}{e}")));
    let file = get("config=").unwrap_or("config/desktop/terrarium-wide.toml");
    let doc: toml::Table = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = cubarium_voxel_sim::params::Params::resolve(&cubarium_voxel_sim::params::Layers { file: Some(doc), genome: None, sets })?;
    let (mut config, fauna_config) = (p.world, p.fauna);
    config.seed = num("seed=", 1)?;
    let threads = num("threads=", 8)? as usize;
    cubarium_voxel::set_thread_override(threads);
    let reps = num("reps=", 8)?;
    let check = num("check=", 0)? == 1;
    let fresh_too = num("fresh=", 0)? == 1;
    let shape = get("shape=").unwrap_or("dig");
    let t0 = Instant::now();
    let mut world = World::new(config);
    for _ in 0..num("settle=", 20)? {
        world.step_with(threads);
    }
    let c = world.config();
    println!("== {file} seed {}: {}x{}x{} built and settled in {:.1} s", c.seed, c.width, c.height, c.depth, t0.elapsed().as_secs_f64());
    let layer = |mode: RouteExport| {
        let mut f = Fauna::new(fauna_config.clone());
        f.set_route_export(mode);
        f.set_pool_threads(threads);
        f
    };
    let mut local = layer(if check { RouteExport::Check } else { RouteExport::Local });
    let mut global = layer(RouteExport::Global);
    for (name, fauna) in [("local", &mut local), ("before", &mut global)] {
        let t = Instant::now();
        for f in Founder::ALL {
            fauna.probe_routes(&world.view(), f);
        }
        println!("first read of every lineage's graph ({name}): {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    }
    for f in Founder::ALL {
        let g = local.probe_routes(&world.view(), f);
        println!("  {}: {} nodes, {} components, {:.1} MB", label(f), g.faces.len(), g.components.count(), g.bytes() as f64 / 1e6);
    }
    let mut rng = Rng(0x2545_F491_4F6C_DD1D ^ c.seed);
    let (mut t_local, mut t_global) = (Vec::new(), Vec::new());
    let mut bad = 0usize;
    for rep in 0..reps {
        let kind = match shape {
            "mix" => ["dig", "wall", "fill"][(rep % 3) as usize],
            s => s,
        };
        let edits = order(&world, &mut rng, kind);
        world.apply_batch(&edits);
        world.step_with(threads);
        let read = |fauna: &mut Fauna| {
            let before = fauna.route_stats();
            let t = Instant::now();
            fauna.probe_warm_routes(&world.view(), &Founder::ALL);
            let graphs: Vec<_> = Founder::ALL.iter().map(|&f| fauna.probe_routes(&world.view(), f)).collect();
            (t.elapsed().as_secs_f64() * 1e3, graphs, split(&before, &fauna.route_stats()))
        };
        // Alternate which arm goes first, so neither always reads a cold cache.
        let ((ms_l, gl, sl), (ms_g, gg, sg)) = if rep % 2 == 0 {
            let l = read(&mut local);
            (l, read(&mut global))
        } else {
            let g = read(&mut global);
            (read(&mut local), g)
        };
        t_local.push(ms_l);
        t_global.push(ms_g);
        println!("rep {rep} {kind} ({} cells): local {ms_l:.2} ms | {sl}", edits.len());
        println!("{:>w$}  before {ms_g:.2} ms | {sg}", "", w = format!("rep {rep} {kind} ({} cells):", edits.len()).len() - 7);
        let mut fresh = fresh_too.then(|| layer(RouteExport::Global));
        for (k, f) in Founder::ALL.into_iter().enumerate() {
            let mut why = differ(&gl[k], &gg[k], &mut rng);
            if why.is_none()
                && let Some(fr) = fresh.as_mut()
            {
                why = differ(&gl[k], &fr.probe_routes(&world.view(), f), &mut rng).map(|w| format!("against a fresh layer: {w}"));
            }
            if let Some(why) = why {
                bad += 1;
                println!("  MISMATCH {}: {why}", label(f));
            }
        }
    }
    let stat = |v: &mut Vec<f64>| {
        v.sort_by(f64::total_cmp);
        let mean = v.iter().sum::<f64>() / v.len().max(1) as f64;
        format!("mean {mean:.2} ms, median {:.2}, max {:.2}", v.get(v.len() / 2).copied().unwrap_or(0.0), v.last().copied().unwrap_or(0.0))
    };
    println!("route graphs per {shape} over {reps}: local {} | before {}", stat(&mut t_local), stat(&mut t_global));
    println!("check: {bad} differences over {reps} orders x {} lineages (local against before{})", Founder::ALL.len(), if fresh_too { " and fresh" } else { "" });
    if bad > 0 {
        return Err(format!("{bad} differences"));
    }
    Ok(())
}

/// Where graph `a` differs from `b`: the canonical compare, the numbering and rows, and the
/// steps from a few goals; `None` when they are the same graph.
fn differ(a: &cubarium_voxel_fauna::RouteGraph, b: &cubarium_voxel_fauna::RouteGraph, rng: &mut Rng) -> Option<String> {
    if let Some(why) = a.differs_from(b) {
        return Some(why);
    }
    if a.faces != b.faces || !a.same_shape(b) {
        return Some("numbering or rows".into());
    }
    if a.components.count() != b.components.count() {
        return Some("component count".into());
    }
    let n = b.faces.len();
    for k in 0..4 {
        let goal = rng.below(n.max(1) as u64) as usize;
        if n > 0 && b.is_node(goal) && a.distances(goal, 60) != b.distances(goal, 60) {
            return Some(format!("steps from node {goal} (pick {k})"));
        }
    }
    None
}

/// A lineage's name in this readout (the pack predator by its name, not its code identifier).
fn label(f: Founder) -> &'static str {
    match f {
        Founder::Chorister => "veilhound",
        f => f.name(),
    }
}

/// The split between two readouts, milliseconds.
fn split(a: &RouteStats, b: &RouteStats) -> String {
    let d = |x: f64, y: f64| (y - x) * 1e3;
    format!(
        "patch {:.2} (x{}) build {:.2} (x{}) water list {:.2} export {:.2} water {:.2} (read {:.2}) label {:.2} stamp {:.2} compare {:.2} | rebuilt {} (spliced {}) kept {}",
        d(a.l0_patch_s, b.l0_patch_s),
        b.l0_patches - a.l0_patches,
        d(a.l0_build_s, b.l0_build_s),
        b.l0_builds - a.l0_builds,
        d(a.water_new_s, b.water_new_s),
        d(a.export_s, b.export_s),
        d(a.bind_s, b.bind_s),
        d(a.water_read_s, b.water_read_s),
        d(a.label_s, b.label_s),
        d(a.stamp_s, b.stamp_s),
        d(a.compare_s, b.compare_s),
        b.terrain_builds - a.terrain_builds,
        b.terrain_spliced - a.terrain_spliced,
        b.terrain_kept - a.terrain_kept,
    )
}

fn surface(w: &World, x: i64, z: u32) -> Option<u32> {
    let v = w.view();
    let h = w.config().height;
    (1..h - 3).rev().find(|&y| v.material_at(x, y, z).is_solid() && !v.material_at(x, y + 1, z).is_solid())
}

/// One order at a random surface column (bedrock never dug): `dig` 8×8×2 dug, `wall` 8
/// columns along x raised 2 rock, `fill` 8×8 raised 1 rock.
fn order(w: &World, rng: &mut Rng, kind: &str) -> Vec<CellEdit> {
    let c = w.config();
    let v = w.view();
    let mut out = Vec::new();
    for _ in 0..64 {
        let x = rng.below(u64::from(c.width)) as i64;
        let z = 8 + rng.below(u64::from(c.depth.saturating_sub(24).max(1))) as u32;
        if surface(w, x, z).is_none() {
            continue;
        }
        out.clear();
        for dz in 0..8 {
            for dx in 0..8 {
                let (x, z) = (x + dx, z + dz);
                let Some(top) = surface(w, x, z) else { continue };
                match kind {
                    "dig" => {
                        for y in top.saturating_sub(1)..=top {
                            if v.material_at(x, y, z) != Material::Bedrock {
                                out.push(CellEdit { x, y, z, material: Material::Air });
                            }
                        }
                    }
                    "wall" if dz == 0 => {
                        out.extend((top + 1..=top + 2).map(|y| CellEdit { x, y, z, material: Material::Rock }));
                    }
                    "fill" => out.push(CellEdit { x, y: top + 1, z, material: Material::Rock }),
                    _ => {}
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    out
}

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x % n.max(1)
    }
}
