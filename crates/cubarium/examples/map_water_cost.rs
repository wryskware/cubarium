//! `map_water_cost`: what live water costs the map editor at 512² (map editor 2 contract §1,
//! plan §3's measurement), headless, on the editor's own pieces: the session's editor step
//! (`Sim::step_water`), its feed (`Tracker`), the hosted renderer the Godot app draws with
//! (hooked in as the loop hooks it), the hose's pour and books, a radius-8 `apply_batch` raise
//! under a lake, and one `EditorSnapshot` clone. A timing, not a check: it never fails on a
//! wall clock (the GPU is shared), and every wait is bounded at 600 s and recorded if it runs
//! out. No window is ever opened.
//!
//! ```text
//! cargo run --release -p cubarium --example map_water_cost -- --out DIR \
//!     [--config config/desktop/terrarium-512.toml] [--present config/desktop/terrarium.toml] \
//!     [--seed 1] [--ticks 60] [--threads N]
//! ```
//!
//! Writes `DIR/cost.json` (every sample), `DIR/summary.txt` and `DIR/DONE`.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::json;

use cubarium::sink::gpu::voxel::hosted::{Hosted, HostedOptions};
use cubarium_session::feed::{FeedConfig, Tracker};
use cubarium_session::{HookClock, WorldSpec, create};
use cubarium_voxel::{CellEdit, Command, Material, World};
use cubarium_voxel_sim::found::{self, LayerConfig, WaterInputs};

const WAIT: Duration = Duration::from_secs(600);

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// Median, p95 and max of a sample.
fn stats(v: &[f64]) -> serde_json::Value {
    if v.is_empty() {
        return json!(null);
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let at = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize];
    json!({"n": s.len(), "median": at(0.5), "p95": at(0.95), "max": s[s.len() - 1],
        "mean": s.iter().sum::<f64>() / s.len() as f64})
}

/// The column holding the most free water near its top, and that run's (bottom, top) rows.
fn lake(world: &World) -> Option<(u32, u32, u32, u32)> {
    let c = world.config();
    let v = world.view();
    let mut best = None::<(usize, u32, u32, u32, u32)>;
    for z in 0..c.depth {
        for x in 0..c.width {
            let mut top = None;
            for y in (0..c.height).rev() {
                let i = c.index(i64::from(x), y, z);
                if v.material[i].is_solid() {
                    break;
                }
                if v.free[i] > 0.5 {
                    top = Some(y);
                    break;
                }
            }
            let Some(top) = top else { continue };
            let mut bottom = top;
            while bottom > 0 && {
                let i = c.index(i64::from(x), bottom - 1, z);
                !v.material[i].is_solid() && v.free[i] > 0.5
            } {
                bottom -= 1;
            }
            let depth = (top - bottom + 1) as usize;
            if best.is_none_or(|b| depth > b.0) {
                best = Some((depth, x, z, bottom, top));
            }
        }
    }
    best.map(|(_, x, z, b, t)| (x, z, b, t))
}

struct Run {
    sim: cubarium_voxel_sim::Sim,
    tracker: Tracker,
    hook: Box<dyn cubarium_session::LoopHook>,
    hosted: Hosted,
    frames: u64,
    last_frame: Option<(Instant, u64)>,
}

impl Run {
    fn clock(&self, stepped: u64) -> HookClock {
        HookClock { tick: self.sim.world().tick(), stepped, speed: 1.0, paused: false }
    }

    /// The loop's period after `stepped` ticks: the feed, then the hook. Their ms.
    fn period(&mut self, stepped: u64, moved: bool) -> (f64, f64) {
        let t = Instant::now();
        if moved {
            let (world, flora, _) = self.sim.layers();
            self.tracker.update(world);
            self.tracker.update_surfaces(world, flora);
            let _ = self.tracker.take_dirty();
        }
        let feed = ms(t);
        let clock = self.clock(stepped);
        let t = Instant::now();
        let (world, flora, fauna) = self.sim.layers();
        self.hook.period(world, flora, fauna, moved, clock);
        (feed, ms(t))
    }

    fn drain_frames(&mut self) {
        while let Some(f) = self.hosted.take_frame() {
            self.frames += 1;
            self.last_frame = Some((Instant::now(), f.tick));
            self.hosted.recycle(f);
        }
    }

    /// Wait (bounded) for `n` free frames from now, calling the hook each period as the loop
    /// does; the ms to each, `None` past the bound.
    fn frames_after(&mut self, n: usize) -> Vec<Option<f64>> {
        let t0 = Instant::now();
        let mut out = Vec::new();
        let mut next_period = Instant::now();
        while out.len() < n {
            if t0.elapsed() > WAIT {
                out.resize(n, None);
                break;
            }
            if let Some(f) = self.hosted.take_frame() {
                self.frames += 1;
                if f.free {
                    out.push(Some(ms(t0)));
                }
                self.hosted.recycle(f);
            }
            if Instant::now() >= next_period {
                self.period(0, false);
                next_period += Duration::from_millis(50);
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        out
    }

    /// One editor tick (`step_water`) and its period; (step, feed, hook) ms.
    fn tick(&mut self) -> (f64, f64, f64) {
        let t = Instant::now();
        self.sim.step_water();
        let step = ms(t);
        let (feed, hook) = self.period(1, true);
        self.drain_frames();
        (step, feed, hook)
    }
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let (mut config, mut present, mut seed, mut ticks, mut threads, mut out) = (
        PathBuf::from("config/desktop/terrarium-512.toml"),
        PathBuf::from("config/desktop/terrarium.toml"),
        1u64,
        60usize,
        None::<usize>,
        None::<PathBuf>,
    );
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().with_context(|| format!("{k} needs a value"));
        match k.as_str() {
            "--config" => config = PathBuf::from(v()?),
            "--present" => present = PathBuf::from(v()?),
            "--seed" => seed = v()?.parse()?,
            "--ticks" => ticks = v()?.parse()?,
            "--threads" => threads = Some(v()?.parse()?),
            "--out" => out = Some(PathBuf::from(v()?)),
            _ => bail!("unexpected argument {k}"),
        }
    }
    let out = out.context("--out DIR")?;
    std::fs::create_dir_all(&out)?;
    let root = std::env::current_dir()?;
    let say = |s: &str| eprintln!("map_water_cost: {s}");

    // T and W as the editor makes them: dry terrain, then the water prepared once.
    let spec = WorldSpec { config: Some(root.join(&config)), seed: Some(seed), ..Default::default() };
    let mut exec = spec.sim_params()?;
    if let Some(n) = threads {
        exec.threads = n;
    }
    let params = exec.resolve_sets(&[])?;
    let t = Instant::now();
    let mut world = found::draw_dry_terrain(&params.world, seed, &|| true)
        .map_err(|e| anyhow::anyhow!("dry terrain: {e:?}"))?;
    let terrain_ms = ms(t);
    let c = world.config().clone();
    say(&format!("dry terrain {}x{}x{} in {terrain_ms:.0} ms", c.width, c.height, c.depth));
    let t = Instant::now();
    found::prepare_water(&mut world, &WaterInputs::default(), &()).map_err(|e| anyhow::anyhow!("W: {e}"))?;
    let w_ms = ms(t);
    say(&format!("W in {w_ms:.0} ms"));
    let (flora, fauna) = LayerConfig::new(&params, c.voxel_m).layers();
    let mut sim = create::ready_sim(world, flora, fauna, exec.sim_config_with_reserve(0));
    create::set_water_every(&mut sim, exec.water_every);
    let tracker = Tracker::new(sim.world(), FeedConfig::default());

    // The renderer the app draws with, hooked in as the session hooks it; the free camera on.
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let hosted = Hosted::new(HostedOptions {
        config: root.join(&present),
        root: root.clone(),
        screen: (1920, 1080),
        fps: 60.0,
        highlight_mix: 0.4,
    })?;
    hosted.warm_pipelines();
    let mut hook = hosted.hook();
    {
        let (w, f, a) = sim.layers();
        hook.installed(w, f, a, HookClock { tick: w.tick(), stepped: 0, speed: 1.0, paused: false });
    }
    hosted.set_free(true);
    let mut run = Run { sim, tracker, hook, hosted, frames: 0, last_frame: None };
    let first = run.frames_after(1);
    say(&format!("first free frame: {first:?} ms"));
    if let Some(e) = run.hosted.error() {
        bail!("the renderer failed: {e}");
    }

    let mut phases = serde_json::Map::new();
    let mut record = |name: &str, rows: &[(f64, f64, f64)], extra: serde_json::Value| {
        let col = |k: usize| rows.iter().map(|r| [r.0, r.1, r.2][k]).collect::<Vec<_>>();
        phases.insert(
            name.into(),
            json!({"step_water_ms": stats(&col(0)), "feed_ms": stats(&col(1)), "hook_ms": stats(&col(2)),
                "samples": rows.iter().map(|r| [r.0, r.1, r.2]).collect::<Vec<_>>(), "extra": extra}),
        );
    };

    // 1. Quiet.
    let rows: Vec<_> = (0..ticks).map(|_| run.tick()).collect();
    record("quiet", &rows, json!({}));
    say("quiet done");

    // 2. A hose stroke on the deepest water: the session's pour and its two book reads a send.
    let (lx, lz, bottom, top) = lake(run.sim.world()).context("no standing water to measure on")?;
    let hose = run.sim.world().config().map_editor.hose_m3_s;
    let (mut pour, mut books) = (Vec::new(), Vec::new());
    let mut rows = Vec::new();
    for _ in 0..ticks {
        let t = Instant::now();
        let _ = run.sim.world().books();
        let mut left = hose * cubarium_voxel::DT;
        let mut y = top;
        while left > 0.0 && y < c.height {
            left -= run.sim.world_mut().apply(Command::AddWater { x: i64::from(lx), y, z: lz, volume_m3: left });
            y += 1;
        }
        pour.push(ms(t));
        let t = Instant::now();
        let _ = run.sim.world().books();
        books.push(ms(t));
        rows.push(run.tick());
    }
    record("hose", &rows, json!({"at": [lx, top, lz], "hose_m3_s": hose,
        "pour_and_books_ms": stats(&pour), "books_ms": stats(&books)}));
    say("hose done");

    // 3. A radius-8 raise under the lake: every column within 8 of its centre gets one row
    //    of soil on its floor (the water there is displaced), end to end to the picture.
    let mut edits = Vec::new();
    {
        let w = run.sim.world();
        let v = w.view();
        for dz in -8i64..=8 {
            for dx in -8i64..=8 {
                if dx * dx + dz * dz > 64 {
                    continue;
                }
                let Some(z) = c.wrap().z(i64::from(lz) + dz) else { continue };
                let x = i64::from(lx) + dx;
                // The first void cell over the column's ground under the water's top.
                let mut y = top.min(c.height - 1);
                while y > 0 && !v.material[c.index(x, y - 1, z)].is_solid() {
                    y -= 1;
                }
                if y < c.height && !v.material[c.index(x, y, z)].is_solid() {
                    edits.push(CellEdit { x, y, z, material: Material::Soil });
                }
            }
        }
    }
    run.drain_frames();
    let before_frames = run.frames;
    let t_all = Instant::now();
    let t = Instant::now();
    run.sim.world_mut().apply_batch(&edits);
    let batch_ms = ms(t);
    let (feed_ms, hook_ms) = run.period(0, true);
    let picture = run.frames_after(2);
    let edit = json!({"cells": edits.len(), "apply_batch_ms": batch_ms, "feed_ms": feed_ms,
        "hook_ms": hook_ms, "free_frames_after_ms": picture,
        "to_first_frame_ms": picture[0].map(|p| p + batch_ms + feed_ms + hook_ms),
        "frames_between": run.frames - before_frames, "wall_ms": ms(t_all),
        "displaced_out_m3": run.sim.world().books().displaced_out_m3});
    say(&format!("stroke: {edit}"));
    let rows: Vec<_> = (0..ticks).map(|_| run.tick()).collect();
    record("after_push", &rows, json!({"lake_rows": [bottom, top]}));
    say("after push done");

    // 4. One EditorSnapshot's clone: the world and both layers.
    let mut clones = Vec::new();
    for _ in 0..3 {
        let t = Instant::now();
        let (w, f, a) = run.sim.layers();
        let copy = (w.clone(), f.clone(), a.clone());
        clones.push(ms(t));
        drop(copy);
    }

    let hosted_stats = format!("{:?}", run.hosted.stats());
    let report = json!({
        "config": config, "present": present, "seed": seed, "ticks": ticks,
        "dims": [c.width, c.height, c.depth], "threads": exec.threads,
        "dry_terrain_ms": terrain_ms, "prepare_water_ms": w_ms, "first_free_frame_ms": first[0],
        "phases": phases, "wet_stroke": edit, "snapshot_clone_ms": stats(&clones),
        "frames": run.frames, "hosted_stats": hosted_stats,
        "bar": {"quiet_tick_ms": 20.0, "wet_stroke_ms": 50.0},
    });
    std::fs::write(out.join("cost.json"), serde_json::to_vec_pretty(&report)?)?;
    let p = |k: &str, f: &str| report["phases"][k][f]["median"].as_f64().unwrap_or(f64::NAN);
    let summary = format!(
        "map_water_cost at {}x{}x{} ({} threads), {ticks} ticks a phase; medians, ms\n\
         step_water: quiet {:.2}, hose {:.2}, after push {:.2} (p95 quiet {:.2})\n\
         feed: quiet {:.2}; hook (renderer's CPU side): quiet {:.2}, hose {:.2}\n\
         hose send (pour + two book reads): {:.2}; books alone {:.2}\n\
         wet stroke ({} cells): apply_batch {:.2}, feed {:.2}, hook {:.2}, to first free frame {}\n\
         EditorSnapshot clone: {:.1}; W at this size: {:.0}; first free frame {}\n\
         bar (parent checks): quiet tick <= 20 ms, wet stroke <= 50 ms end to end\n",
        c.width, c.height, c.depth, exec.threads,
        p("quiet", "step_water_ms"), p("hose", "step_water_ms"), p("after_push", "step_water_ms"),
        report["phases"]["quiet"]["step_water_ms"]["p95"].as_f64().unwrap_or(f64::NAN),
        p("quiet", "feed_ms"), p("quiet", "hook_ms"), p("hose", "hook_ms"),
        report["phases"]["hose"]["extra"]["pour_and_books_ms"]["median"].as_f64().unwrap_or(f64::NAN),
        report["phases"]["hose"]["extra"]["books_ms"]["median"].as_f64().unwrap_or(f64::NAN),
        edits.len(), batch_ms, feed_ms, hook_ms,
        report["wet_stroke"]["to_first_frame_ms"].as_f64().map_or("none in 600 s".into(), |v| format!("{v:.1} ms")),
        report["snapshot_clone_ms"]["median"].as_f64().unwrap_or(f64::NAN), w_ms,
        first[0].map_or("none in 600 s".into(), |v| format!("{v:.0} ms")),
    );
    std::fs::write(out.join("summary.txt"), &summary)?;
    print!("{summary}");
    run.hosted.set_free(false);
    run.hook.closed();
    drop(run);
    std::fs::write(out.join("DONE"), "")?;
    Ok(())
}
