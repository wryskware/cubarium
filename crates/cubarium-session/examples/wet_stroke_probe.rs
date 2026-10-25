//! **WET-STROKE's probe**: the CPU side of one wet stroke on a 512² editor world, split by
//! stage, with no renderer (so `perf` sees only the stroke). Builds T and W as the editor
//! does (`map_water_cost`'s setup), steps a few editor ticks with the feed, then raises a
//! radius-8 disc of soil under the deepest water (`map_water_cost`'s stroke), digging it back
//! out on every other stroke, `strokes` times,
//! and times `apply_batch`, the feed's `update`, `update_surfaces` and `take_dirty` apart.
//! Headless, stdout only; a timing, never a check.
//!
//! ```text
//! cargo run --release -p cubarium-session --example wet_stroke_probe -- \
//!     [config=config/desktop/terrarium-512.toml] [seed=1] [threads=16] [strokes=5] [warm=5] [hose=0]
//! ```

use std::path::PathBuf;
use std::time::Instant;

use cubarium_session::feed::{FeedConfig, Tracker};
use cubarium_session::{WorldSpec, create};
use cubarium_voxel::{CellEdit, Material, World};
use cubarium_voxel_sim::found::{self, LayerConfig, WaterInputs};

fn arg(args: &[String], key: &str) -> Option<String> {
    args.iter().find_map(|a| a.strip_prefix(&format!("{key}=")).map(str::to_string))
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

/// The column holding the deepest free water: (x, z, top row).
fn lake(world: &World) -> Option<(u32, u32, u32)> {
    let c = world.config();
    let v = world.view();
    let mut best = None::<(u32, u32, u32, u32)>;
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
            if best.is_none_or(|b| top - bottom + 1 > b.0) {
                best = Some((top - bottom + 1, x, z, top));
            }
        }
    }
    best.map(|(_, x, z, t)| (x, z, t))
}

fn main() -> anyhow::Result<()> {
    let start = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = PathBuf::from(arg(&args, "config").unwrap_or("config/desktop/terrarium-512.toml".into()));
    let seed: u64 = arg(&args, "seed").map_or(1, |s| s.parse().unwrap());
    let strokes: usize = arg(&args, "strokes").map_or(5, |s| s.parse().unwrap());
    let warm: usize = arg(&args, "warm").map_or(5, |s| s.parse().unwrap());
    let root = std::env::current_dir()?;
    let spec = WorldSpec { config: Some(root.join(&config)), seed: Some(seed), ..Default::default() };
    let mut exec = spec.sim_params()?;
    if let Some(n) = arg(&args, "threads") {
        exec.threads = n.parse()?;
    }
    let params = exec.resolve_sets(&[])?;
    let t = Instant::now();
    let mut world = found::draw_dry_terrain(&params.world, seed, &|| true)
        .map_err(|e| anyhow::anyhow!("dry terrain: {e:?}"))?;
    found::prepare_water(&mut world, &WaterInputs::default(), &()).map_err(|e| anyhow::anyhow!("W: {e}"))?;
    let c = world.config().clone();
    println!("T + W {}x{}x{} in {:.0} ms", c.width, c.height, c.depth, ms(t));
    let (flora, fauna) = LayerConfig::new(&params, c.voxel_m).layers();
    let mut sim = create::ready_sim(world, flora, fauna, exec.sim_config_with_reserve(0));
    create::set_water_every(&mut sim, exec.water_every);
    let mut tracker = Tracker::new(sim.world(), FeedConfig::default());
    let _ = tracker.take_dirty();
    let feed = |sim: &mut cubarium_voxel_sim::Sim, tracker: &mut Tracker| {
        let (world, flora, _) = sim.layers();
        let t = Instant::now();
        tracker.update(world);
        let u = ms(t);
        let t = Instant::now();
        tracker.update_surfaces(world, flora);
        let s = ms(t);
        let t = Instant::now();
        let n = tracker.take_dirty().len();
        (u, s, ms(t), n)
    };
    for k in 0..warm {
        let t = Instant::now();
        sim.step_water();
        let step = ms(t);
        let (u, s, d, n) = feed(&mut sim, &mut tracker);
        println!("quiet {k}: step {step:.2} update {u:.2} surfaces {s:.2} take {d:.2} ({n} chunks)");
    }
    let (lx, lz, top) = lake(sim.world()).ok_or_else(|| anyhow::anyhow!("no standing water"))?;
    // `map_water_cost`'s hose phase: a hose's pour on the lake's top each tick.
    let hose_ticks: usize = arg(&args, "hose").map_or(0, |s| s.parse().unwrap());
    let hose = c.map_editor.hose_m3_s;
    for _ in 0..hose_ticks {
        let mut left = hose * cubarium_voxel::DT;
        let mut y = top;
        while left > 0.0 && y < c.height {
            left -= sim.world_mut().apply(cubarium_voxel::Command::AddWater { x: i64::from(lx), y, z: lz, volume_m3: left });
            y += 1;
        }
        sim.step_water();
        let _ = feed(&mut sim, &mut tracker);
    }
    println!("strokes begin at {:.0} ms", ms(start));
    let mut raised: Vec<CellEdit> = Vec::new();
    for k in 0..strokes {
        // Even strokes raise the disc's floor a row; odd ones dig the same cells back out.
        let mut edits = Vec::new();
        if k % 2 == 1 {
            edits.extend(raised.iter().map(|e| CellEdit { material: Material::Air, ..*e }));
        } else {
            let v = sim.world().view();
            for dz in -8i64..=8 {
                for dx in -8i64..=8 {
                    if dx * dx + dz * dz > 64 {
                        continue;
                    }
                    let Some(z) = c.wrap().z(i64::from(lz) + dz) else { continue };
                    let x = i64::from(lx) + dx;
                    let mut y = top.min(c.height - 1);
                    while y > 0 && !v.material[c.index(x, y - 1, z)].is_solid() {
                        y -= 1;
                    }
                    if y < c.height && !v.material[c.index(x, y, z)].is_solid() {
                        edits.push(CellEdit { x, y, z, material: Material::Soil });
                    }
                }
            }
            raised = edits.clone();
        }
        let before = sim.world().books();
        let t = Instant::now();
        sim.world_mut().apply_batch(&edits);
        let batch = ms(t);
        let (u, s, d, n) = feed(&mut sim, &mut tracker);
        let after = sim.world().books();
        println!(
            "stroke {k} ({} cells): apply_batch {batch:.2} update {u:.2} surfaces {s:.2} take {d:.2} ({n} chunks) \
             displaced_out {:.3e} m3",
            edits.len(),
            after.displaced_out_m3 - before.displaced_out_m3,
        );
        sim.step_water();
        let _ = feed(&mut sim, &mut tracker);
    }
    Ok(())
}
