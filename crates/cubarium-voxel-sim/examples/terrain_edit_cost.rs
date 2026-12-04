//! **TERRAIN-EDITS' edit and speed readout** (colony roadmap P0 "edit and speed readout", scale
//! lane SC1 "dig cost flat in map area"): what a dig or build order costs a founded, running
//! world, by reader. Measurement only.
//!
//! ```text
//! cargo run --release -p cubarium-voxel-sim --features profile --example terrain_edit_cost -- \
//!   mode=cost|tps [config=FILE.toml] [set=world.width=512 ...] [seed=1] [threads=12] [reps=6]
//!   [settle_s=20] [minutes=2] [every_s=3] [apply=batch|cells] [before=1] [routes=both|check|global]
//! ```
//!
//! PATH-EXPORT: `routes=both` (with `mode=cost`) measures the after arm and then the arm with
//! the route graphs brought to an edit as before PATH-EXPORT (`RouteExport::Global`: whole
//! chunks retested, each changed lineage's graph exported and labelled whole) on the same
//! founded world. `routes=check` with `mode=check` compares the local route graphs, carried
//! across each edit and checked in place against the whole path (`RouteExport::Check`, which
//! panics on a difference), with a twin on the whole path, both with the change record on:
//! the animals must stay identical every tick. `routes=global` runs the before arm alone.
//!
//! `before=1` is the arm before TERRAIN-EDITS: the change record answers no reader of material
//! diffs (`profile::set_record_off`), so every reader made local rebuilds globally as it did.
//! `before=both` (with `mode=cost`) measures the after arm and then the before arm on the same
//! founded world, one founding for both.
//!
//! The world is founded as a study founds it (`found`), assembled as the display runs it
//! (`Sim::ambient`, live water, overlap on, `threads` workers) and stepped `settle_s` seconds.
//!
//! - `mode=cost`: the four edit shapes at the world's cell size — one voxel dug, a 1×1×3 stair
//!   cut (three cells down one column), an 8×8×2 dig order and a 16-cell wall (8 columns
//!   along x, 2 high, rock on the surface) — each `reps` times at random surface columns. Per
//!   rep a **control window** and an **edit window** of one plant step each (`step_every`
//!   ticks, both starting on a plant step's tick so they line up), the order applied between
//!   them (`apply=batch`: one `World::apply_batch`; `apply=cells`: one `SetMaterial` each). Per
//!   shape: the order's own apply time; the **hitch** (the apply plus the largest per-tick
//!   excess of the edit window over the control window at the same offset); the window's total
//!   excess; and the excess per profile phase — the readers sit in these phases (`VoidRuns`
//!   the void runs, `ReadCopy` the lend, `SkyCache`/`Light`/`Cover` the plants' sky reads,
//!   `FaunaTerrain` the route graph and the animals' terrain caches, `FaunaWindowRead` the live
//!   occupancy grid). Noise: a phase's excess is a difference of two windows, so only the
//!   larger ones mean anything at `reps` this small.
//! - `mode=check` (loud: a difference exits non-zero): two copies of the founded world
//!   stepped side by side, one with the change record (every reader local) and one with it
//!   off (every reader global, `before=1`'s arm), the same random orders of every shape
//!   applied to both every `every_s` sim seconds for `minutes`; after every tick the world's
//!   saved bytes, the stands, the ground and the animals must be identical — every local
//!   reader gave what its global rebuild gives, wherever it reaches the simulation.
//! - `mode=tps`: `minutes` of sim time stepped as fast as it goes, an 8×8×2 dig order every
//!   `every_s` sim seconds, then the same span without digs: ticks per second of each against
//!   60 (3× real time at 20 ticks/s).
use cubarium_voxel::profile::{self, Phase, Reader};
use cubarium_voxel::{CellEdit, Command, Material, TICK_HZ, World};
use cubarium_voxel_sim::found::{LayerConfig, Seeds, found};
use cubarium_voxel_sim::params::{Layers, Params};
use cubarium_voxel_fauna::RouteExport;
use cubarium_voxel_sim::{Sim, SimConfig};
use std::time::Instant;

fn main() -> Result<(), String> {
    // FAUNA-TRIM: this tool reads the fine clocks (spots, rules, act stages), which are opt-in.
    cubarium_voxel::profile::set_fine(true);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |key: &str| args.iter().find_map(|a| a.strip_prefix(key));
    let num = |key: &str, d: f64| get(key).map_or(Ok(d), |v| v.parse::<f64>().map_err(|e| format!("{key}{e}")));
    let file = get("config=").unwrap_or("config/desktop/terrarium.toml");
    let doc: toml::Table = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?.parse().map_err(|e| format!("{file}: {e}"))?;
    let sets: Vec<String> = args.iter().filter_map(|a| a.strip_prefix("set=")).map(str::to_string).collect();
    let p = Params::resolve(&Layers { file: Some(doc), sets, ..Layers::default() })?;
    let seed = num("seed=", 1.0)? as u64;
    let threads = num("threads=", 12.0)? as usize;
    cubarium_voxel::set_thread_override(threads);
    let before = get("before=") == Some("1");
    profile::set_record_off(before);
    let t0 = Instant::now();
    let f = found(&p.world, &LayerConfig::new(&p, p.world.voxel_m), p.fauna.founder_counts(), Seeds::from(seed), false);
    // The check's two arms are both clones of the founded layers, so they start alike (a
    // clone leaves session state such as the controllers behind).
    let twin = (get("mode=") == Some("check")).then(|| Sim::ambient(f.world.clone(), f.flora.clone(), f.fauna.clone(), SimConfig::with_threads(threads)));
    let mut sim = if twin.is_some() {
        Sim::ambient(f.world.clone(), f.flora.clone(), f.fauna.clone(), SimConfig::with_threads(threads))
    } else {
        Sim::ambient(f.world, f.flora, f.fauna, SimConfig::with_threads(threads))
    };
    let routes = get("routes=");
    match routes {
        Some("global") => sim.fauna_mut().set_route_export(RouteExport::Global),
        Some("check") => sim.fauna_mut().set_route_export(RouteExport::Check),
        _ => {}
    }
    let mut twin = twin;
    if routes == Some("check")
        && let Some(t) = twin.as_mut()
    {
        t.fauna_mut().set_route_export(RouteExport::Global);
    }
    let found_s = t0.elapsed().as_secs_f64();
    let hz = f64::from(TICK_HZ);
    let settle = (num("settle_s=", 20.0)? * hz) as u64;
    for _ in 0..if twin.is_some() { 0 } else { settle } {
        sim.step();
    }
    let c = sim.world().config().clone();
    println!(
        "== {file} seed {seed}{}: {}x{}x{} (W x H x D) at {} m, {} cells; founded in {found_s:.1} s, settled {} ticks in {:.1} s; {threads} threads; {} plants, {} animals",
        if before { " BEFORE (record off)" } else { "" },
        c.width,
        c.height,
        c.depth,
        c.voxel_m,
        c.cells(),
        settle,
        t0.elapsed().as_secs_f64() - found_s,
        sim.flora().view().stands.len(),
        sim.fauna().view().animals.len(),
    );
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let cells = get("apply=") == Some("cells");
    match get("mode=").unwrap_or("cost") {
        "cost" if routes == Some("both") => {
            println!("## AFTER (routes local)");
            sim.fauna_mut().set_route_export(RouteExport::Local);
            cost(&mut sim, &mut rng, num("reps=", 6.0)? as usize, cells)?;
            println!("## BEFORE (routes global)");
            sim.fauna_mut().set_route_export(RouteExport::Global);
            cost(&mut sim, &mut rng, num("reps=", 6.0)? as usize, cells)
        }
        "cost" if get("before=") == Some("both") => {
            println!("## AFTER (record on)");
            profile::set_record_off(false);
            cost(&mut sim, &mut rng, num("reps=", 6.0)? as usize, cells)?;
            println!("## BEFORE (record off)");
            profile::set_record_off(true);
            cost(&mut sim, &mut rng, num("reps=", 6.0)? as usize, cells)
        }
        "cost" => cost(&mut sim, &mut rng, num("reps=", 6.0)? as usize, cells),
        "tps" => tps(&mut sim, &mut rng, num("minutes=", 2.0)?, num("every_s=", 3.0)?, cells),
        "check" => check(&mut sim, &mut twin.expect("made above"), &mut rng, num("minutes=", 2.0)?, num("every_s=", 3.0)?, settle, routes == Some("check")),
        m => Err(format!("no mode {m}")),
    }
}

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x % n.max(1)
    }
}

#[derive(Clone, Copy, Debug)]
enum Shape {
    Voxel,
    Stair,
    Dig,
    Wall,
}

impl Shape {
    const ALL: [Shape; 4] = [Shape::Voxel, Shape::Stair, Shape::Dig, Shape::Wall];

    fn name(self) -> &'static str {
        match self {
            Shape::Voxel => "1 voxel",
            Shape::Stair => "1x1x3 stair",
            Shape::Dig => "8x8x2 dig",
            Shape::Wall => "16-cell wall",
        }
    }
}

/// The highest solid cell of column `(x, z)` with open air over it, if any below the top row.
fn surface(w: &World, x: i64, z: u32) -> Option<u32> {
    let v = w.view();
    let h = w.config().height;
    (1..h - 3).rev().find(|&y| v.material_at(x, y, z).is_solid() && !v.material_at(x, y + 1, z).is_solid())
}

/// One order of `shape` at a random surface column (bedrock never dug).
fn order(w: &World, rng: &mut Rng, shape: Shape) -> Vec<CellEdit> {
    let c = w.config();
    let v = w.view();
    let mut out = Vec::new();
    for _ in 0..64 {
        let x = rng.below(u64::from(c.width)) as i64;
        let z = 8 + rng.below(u64::from(c.depth.saturating_sub(24).max(1))) as u32;
        let Some(top) = surface(w, x, z) else { continue };
        out.clear();
        let dig = |out: &mut Vec<CellEdit>, x: i64, z: u32, n: u32| {
            if let Some(top) = surface(w, x, z) {
                for y in (top + 1).saturating_sub(n)..=top {
                    if v.material_at(x, y, z) != Material::Bedrock {
                        out.push(CellEdit { x, y, z, material: Material::Air });
                    }
                }
            }
        };
        match shape {
            Shape::Voxel => dig(&mut out, x, z, 1),
            Shape::Stair => dig(&mut out, x, z, 3),
            Shape::Dig => {
                for dz in 0..8 {
                    for dx in 0..8 {
                        dig(&mut out, x + dx, z + dz, 2);
                    }
                }
            }
            Shape::Wall => {
                for dx in 0..8 {
                    let t = surface(w, x + dx, z).unwrap_or(top);
                    for y in t + 1..=t + 2 {
                        out.push(CellEdit { x: x + dx, y, z, material: Material::Rock });
                    }
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    out
}

fn apply(sim: &mut Sim, edits: &[CellEdit], cells: bool) -> f64 {
    let t = Instant::now();
    let w = sim.world_mut();
    if cells {
        for e in edits {
            w.apply(Command::SetMaterial { x: e.x, y: e.y, z: e.z, material: e.material });
        }
    } else {
        w.apply_batch(edits);
    }
    t.elapsed().as_secs_f64() * 1e3
}

/// Step one tick: its wall milliseconds, every phase's nanoseconds, and every reader's
/// terrain-refresh nanoseconds and whole rebuilds.
fn tick(sim: &mut Sim) -> (f64, Vec<u64>, Vec<(u64, u64)>) {
    profile::reset();
    let t = Instant::now();
    sim.step();
    let ms = t.elapsed().as_secs_f64() * 1e3;
    (ms, Phase::ALL.iter().map(|&p| profile::nanos(p)).collect(), Reader::ALL.iter().map(|&r| profile::reader_ns(r)).collect())
}

/// One window of `n` ticks: per-tick wall ms, the summed phase ns and reader (ns, whole).
struct Window {
    ms: Vec<f64>,
    ns: Vec<u64>,
    readers: Vec<(u64, u64)>,
}

fn window(sim: &mut Sim, n: u64) -> Window {
    let mut w = Window { ms: Vec::new(), ns: vec![0u64; Phase::ALL.len()], readers: vec![(0, 0); Reader::ALL.len()] };
    for _ in 0..n {
        let (t, p, r) = tick(sim);
        w.ms.push(t);
        for (a, b) in w.ns.iter_mut().zip(p) {
            *a += b;
        }
        for (a, b) in w.readers.iter_mut().zip(r) {
            a.0 += b.0;
            a.1 += b.1;
        }
    }
    w
}

/// Step to the tick after the next plant step.
fn align(sim: &mut Sim, every: u64) {
    while !sim.world().tick().is_multiple_of(every) {
        sim.step();
    }
}

fn cost(sim: &mut Sim, rng: &mut Rng, reps: usize, cells: bool) -> Result<(), String> {
    let every = u64::from(sim.flora().config().step_every.max(1));
    println!("# window = one plant step = {every} ticks; reps {reps}; apply {}", if cells { "cells (SetMaterial each)" } else { "batch" });
    println!("shape | cells | apply ms | hitch ms (max) | window excess ms | tick ms (control mean) | readers (edit - control ms, whole rebuilds/rep) | top phases (excess ms)");
    for shape in Shape::ALL {
        let (mut n_cells, mut apply_ms, mut hitch, mut hitch_max, mut excess, mut base) = (0usize, 0.0, 0.0, 0.0f64, 0.0, 0.0);
        let mut phase = vec![0i128; Phase::ALL.len()];
        let mut readers = vec![(0i128, 0u64); Reader::ALL.len()];
        for _ in 0..reps {
            align(sim, every);
            let control = window(sim, every);
            align(sim, every);
            let edits = order(sim.world(), rng, shape);
            n_cells += edits.len();
            let a = apply(sim, &edits, cells);
            let edit = window(sim, every);
            for (k, (e, c)) in edit.readers.iter().zip(&control.readers).enumerate() {
                readers[k].0 += i128::from(e.0) - i128::from(c.0);
                readers[k].1 += e.1;
            }
            readers[Reader::Apply as usize].0 += (a * 1e6) as i128;
            let (cm, cn, em, en) = (control.ms, control.ns, edit.ms, edit.ns);
            let worst = em.iter().zip(&cm).map(|(e, c)| e - c).fold(0.0f64, f64::max);
            apply_ms += a;
            hitch += a + worst;
            hitch_max = hitch_max.max(a + worst);
            excess += a + em.iter().sum::<f64>() - cm.iter().sum::<f64>();
            base += cm.iter().sum::<f64>() / cm.len() as f64;
            for (k, (e, c)) in en.iter().zip(&cn).enumerate() {
                phase[k] += i128::from(*e) - i128::from(*c);
            }
        }
        let r = reps as f64;
        let mut top: Vec<(Phase, f64)> = Phase::ALL
            .iter()
            .map(|&p| (p, phase[p.index()] as f64 / r / 1e6))
            .filter(|(p, _)| !p.is_total())
            .collect();
        top.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
        let top: Vec<String> = top.iter().take(6).map(|(p, ms)| format!("{} {ms:+.2}", p.name().trim())).collect();
        let rd: Vec<String> = Reader::ALL
            .iter()
            .filter(|&&k| readers[k as usize].0 != 0 || readers[k as usize].1 != 0)
            .map(|&k| format!("{} {:+.3}{}", k.name(), readers[k as usize].0 as f64 / r / 1e6, if readers[k as usize].1 > 0 { format!(" ({:.1}w)", readers[k as usize].1 as f64 / r) } else { String::new() }))
            .collect();
        println!(
            "{} | {:.0} | {:.3} | {:.2} ({:.2}) | {:.2} | {:.2} | {} | {}",
            shape.name(),
            n_cells as f64 / r,
            apply_ms / r,
            hitch / r,
            hitch_max,
            excess / r,
            base / r,
            rd.join(", "),
            top.join(", ")
        );
    }
    Ok(())
}

/// What the two arms must agree on.
fn state(sim: &Sim) -> (Vec<u8>, String, String, String) {
    let (w, f, a) = sim.layers();
    (w.save(), format!("{:?}", f.view().stands), format!("{:?}", f.view().ground), format!("{:?}", a.view().animals))
}

fn check(sim: &mut Sim, twin: &mut Sim, rng: &mut Rng, minutes: f64, every_s: f64, settle: u64, routes: bool) -> Result<(), String> {
    let hz = f64::from(TICK_HZ);
    // PATH-EXPORT's route check: the arms differ only in how the route graphs follow an edit.
    let twin_off = std::env::var("TWIN_SAME").is_err() && !routes;
    // Settled side by side, in lock step.
    for _ in 0..settle {
        profile::set_record_off(false);
        sim.step();
        profile::set_record_off(twin_off);
        twin.step();
    }
    if state(sim) != state(twin) {
        return Err("the arms differ after the settle, before any edit: the run is not reproducible side by side".into());
    }
    let n = (minutes * 60.0 * hz) as u64;
    let gap = ((every_s * hz) as u64).max(1);
    let (mut orders, mut cells) = (0usize, 0usize);
    for k in 0..n {
        if k % gap == gap - 1 {
            let shape = Shape::ALL[orders % Shape::ALL.len()];
            let edits = order(sim.world(), rng, shape);
            cells += edits.len();
            sim.world_mut().apply_batch(&edits);
            twin.world_mut().apply_batch(&edits);
            orders += 1;
        }
        profile::set_record_off(false);
        sim.step();
        profile::set_record_off(twin_off);
        twin.step();
        if state(sim) != state(twin) {
            let (a, b) = (state(sim), state(twin));
            return Err(format!(
                "tick {k} after {orders} orders: the arms differ (world {}, stands {}, ground {}, animals {})",
                a.0 != b.0,
                a.1 != b.1,
                a.2 != b.2,
                a.3 != b.3
            ));
        }
    }
    println!("check: {n} ticks, {orders} orders ({cells} cells): local and global arms identical every tick");
    let (a, b) = (sim.fauna().route_stats(), twin.fauna().route_stats());
    println!(
        "route graphs: terrain graphs built {} (carried {}), kept {}, L0 patches {} / whole {}; twin built {} (carried {}), kept {}",
        a.terrain_builds, a.terrain_spliced, a.terrain_kept, a.l0_patches, a.l0_builds, b.terrain_builds, b.terrain_spliced, b.terrain_kept
    );
    Ok(())
}

fn tps(sim: &mut Sim, rng: &mut Rng, minutes: f64, every_s: f64, cells: bool) -> Result<(), String> {
    let hz = f64::from(TICK_HZ);
    let n = (minutes * 60.0 * hz) as u64;
    let gap = ((every_s * hz) as u64).max(1);
    for digs in [true, false] {
        let (mut orders, mut worst) = (0usize, 0.0f64);
        let t = Instant::now();
        for k in 0..n {
            if digs && k % gap == gap - 1 {
                let edits = order(sim.world(), rng, Shape::Dig);
                apply(sim, &edits, cells);
                orders += 1;
            }
            let s = Instant::now();
            sim.step();
            worst = worst.max(s.elapsed().as_secs_f64() * 1e3);
        }
        let secs = t.elapsed().as_secs_f64();
        println!(
            "tps {}: {n} ticks in {secs:.1} s = {:.1} ticks/s ({:.2}x real time; 3x = 60), {orders} dig orders, worst tick {worst:.1} ms",
            if digs { format!("8x8x2 dig every {every_s} s") } else { "no digs".to_string() },
            n as f64 / secs,
            n as f64 / secs / hz,
        );
    }
    Ok(())
}
