//! CREEK stills (2026-10-19): one founded world drawn headless (never a window) as founded, with
//! its stream running at base flow, through a downpour and after it, each with a top-down map
//! of its standing water, for main-versus-branch sheets of the generated creek. Built at each
//! arm's commit and run from the same seed at the display's water fidelity (every tick);
//! `art/gen/runs/creek-2026-10-19/compose.py` lays the two arms side by side.
//!
//! `creek_stills OUT CONFIG SEED PX [THREADS] [BASE_MIN] [STORM_MIN]`
//!
//! - `OUT/m{MIN}.png` and `OUT/map-m{MIN}.png` at minute 0 (as founded), `BASE_MIN` (default
//!   20, the stream at base flow), then a downpour forced at `BASE_MIN` — the sky filled to
//!   `rh_max`'s forcing humidity first (booked as user water in the ledger), as the live world
//!   forces one when its air saturates — shot 4 minutes in, at its end (or `STORM_MIN`, default
//!   15, minutes in) and 10 minutes after that.
//! - Map: 2 px a column, z = 0 at the bottom; the lake blue, the creek's course cyan where dry
//!   and white where wet, the overflow's green / pale green, standing water elsewhere yellow
//!   < 0.05 voxel, orange < 0.25, red < 1, magenta >= 1, the ground grey by height.
//! - `OUT/creek.txt`: the courses, and the raster pixel of the creek's ground at a fifth, half
//!   and nine tenths of its length (and of the overflow's head and middle), for the composer's
//!   zooms.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, found as found_habitat, params_of};
use cubarium_voxel::weather::RainMode;
use cubarium_voxel::{Command, Landform, World, hydrate};
use cubarium_voxel_sim::{Sim, SimConfig};

struct Courses {
    creek: HashSet<usize>,
    overflow: HashSet<usize>,
}

fn map(sim: &Sim, courses: &Courses, path: &Path) -> Result<(f64, usize)> {
    let w = sim.world();
    let c = w.config();
    let v = w.view();
    let lake = hydrate::lake(w);
    let lake_cells: HashSet<usize> = lake.cells.iter().copied().collect();
    let (wd, dd) = (c.width as i64, c.depth);
    let plane = (wd * dd as i64) as usize;
    let mut depth = vec![0.0f64; plane];
    let mut in_lake = vec![false; plane];
    for (i, &f) in v.free.iter().enumerate() {
        if f > 0.0 {
            if lake_cells.contains(&i) {
                in_lake[i % plane] = true;
            } else {
                depth[i % plane] += f;
            }
        }
    }
    let (iw, ih) = (wd as u32 * 2, dd * 2);
    let mut rgba = vec![0u8; (iw * ih * 4) as usize];
    let (mut sheet_m3, mut sheet_cols) = (0.0, 0usize);
    for z in 0..dd {
        for x in 0..wd {
            let i = (i64::from(z) * wd + x) as usize;
            let t = v.surface_y(x, z).unwrap_or(0);
            let g = (30 + t * 2).min(210) as u8;
            let dep = depth[i];
            let off_course = !courses.creek.contains(&i) && !courses.overflow.contains(&i);
            if off_course && !in_lake[i] && dep > 1e-4 {
                sheet_m3 += dep * c.voxel_volume();
                sheet_cols += 1;
            }
            let px = if in_lake[i] {
                [20, 60, 200]
            } else if courses.creek.contains(&i) {
                if dep > 1e-3 { [255, 255, 255] } else { [0, 200, 200] }
            } else if courses.overflow.contains(&i) {
                if dep > 1e-3 { [180, 255, 180] } else { [0, 140, 0] }
            } else if dep > 1e-4 {
                match dep {
                    d if d < 0.05 => [255, 255, 0],
                    d if d < 0.25 => [255, 160, 0],
                    d if d < 1.0 => [255, 40, 0],
                    _ => [255, 0, 255],
                }
            } else {
                [g, g, g]
            };
            for dy in 0..2u32 {
                for dx in 0..2u32 {
                    let xx = x as u32 * 2 + dx;
                    let yy = (dd - 1 - z) * 2 + dy;
                    let o = ((yy * iw + xx) * 4) as usize;
                    rgba[o..o + 4].copy_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
        }
    }
    cubarium_gpu::target::write_png(path, iw, ih, &rgba)?;
    Ok((sheet_m3, sheet_cols))
}

fn shoot(sink: &mut VoxelGpuSink, sim: &Sim, courses: &Courses, out: &Path, minute: u64) -> Result<()> {
    loop {
        if !sink.stage_world(sim.world(), sim.flora(), sim.fauna()) {
            bail!("the renderer refused a pack");
        }
        if !sink.light_pending() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    sink.set_clock(sim.world().tick(), 0.0);
    sink.render()?;
    let p = sink.params();
    let rgba = sink.read_raster()?;
    let path = out.join(format!("m{minute:03}.png"));
    cubarium_gpu::target::write_png(&path, p.raster_w, p.raster_h, &rgba)?;
    let (sheet_m3, sheet_cols) = map(sim, courses, &out.join(format!("map-m{minute:03}.png")))?;
    let w = sim.world();
    eprintln!(
        "m{minute}: tick {} weather {:?} rh {:.3}; standing water off the courses and the lake {sheet_m3:.3} m3 over {sheet_cols} columns; lake {:.2} m3 -> {}",
        w.tick(),
        w.weather().mode(),
        w.rh(),
        hydrate::lake(w).volume_m3,
        path.display()
    );
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        bail!("creek_stills OUT CONFIG SEED PX [THREADS] [BASE_MIN] [STORM_MIN]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let seed: u64 = a[2].parse()?;
    let threads: usize = a.get(4).map(|s| s.parse()).transpose()?.unwrap_or(4);
    let base_min: u64 = a.get(5).map(|s| s.parse()).transpose()?.unwrap_or(20);
    let storm_min: u64 = a.get(6).map(|s| s.parse()).transpose()?.unwrap_or(15);
    let text = std::fs::read_to_string(&config).with_context(|| format!("{}", config.display()))?;
    let table: toml::Table = text.parse()?;
    let mut cfg: VoxelConfig = toml::Value::Table(table).try_into()?;
    cfg.px_per_voxel = a[3].parse()?;
    std::fs::create_dir_all(&out)?;
    let t0 = Instant::now();
    let params = params_of(&cfg, &[])?;
    let founded = found_habitat(
        &cfg.sim.world,
        &LayerConfig::new(&params, cfg.sim.world.voxel_m),
        cubarium_voxel_fauna::FaunaConfig::default().founder_counts(),
        Seeds::from(seed),
        false,
    );
    eprintln!("founded in {:.1} s", t0.elapsed().as_secs_f64());
    // The same terrain built again for its report: where the creek and the overflow run.
    let terrain_seed = founded.world.config().seed;
    let report = match &cfg.sim.world.landform {
        Landform::Terrarium(t) => {
            let mut probe = World::empty(cubarium_voxel::Config { seed: terrain_seed, ..cfg.sim.world.clone() });
            Some(cubarium_voxel::terrarium::build(&mut probe, t))
        }
        _ => None,
    };
    let (wd, dd) = (cfg.sim.world.width as i64, cfg.sim.world.depth as i64);
    let col = |x: u32, z: u32| (i64::from(z) * wd + i64::from(x)) as usize;
    let courses = Courses {
        creek: report.iter().flat_map(|r| r.river.iter().map(|&(x, z)| col(x, z))).collect(),
        overflow: report.iter().flat_map(|r| r.overflow.iter().map(|&(x, z)| col(x, z))).collect(),
    };
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
    {
        let v = founded.world.view();
        let mut s = format!("terrain seed {terrain_seed}\n");
        if let Some(r) = &report {
            for f in [0.2, 0.5, 0.9] {
                let k = ((r.river.len() as f64 * f) as usize).min(r.river.len().saturating_sub(1));
                if let Some(&(x, z)) = r.river.get(k) {
                    let y = v.surface_y(i64::from(x), z).unwrap_or(0);
                    let (px, py, _, _) = proj.top_rect(i64::from(x), y, z);
                    s.push_str(&format!("zoom {f} k {k} x {x} z {z} px {px} py {py}\n"));
                }
            }
            // The overflow's head (where both streams leave the inlet) and its middle.
            for f in [0.0, 0.5] {
                let k = ((r.overflow.len() as f64 * f) as usize).min(r.overflow.len().saturating_sub(1));
                if let Some(&(x, z)) = r.overflow.get(k) {
                    let y = v.surface_y(i64::from(x), z).unwrap_or(0);
                    let (px, py, _, _) = proj.top_rect(i64::from(x), y, z);
                    s.push_str(&format!("ozoom {f} k {k} x {x} z {z} px {px} py {py}\n"));
                }
            }
            if let Some(why) = r.overflow_fallback {
                s.push_str(&format!("overflow fell back beside the creek: {why}\n"));
            }
            s.push_str(&format!("creek {:?}\noverflow {:?}\n", r.river, r.overflow));
        }
        std::fs::write(out.join("creek.txt"), s)?;
    }
    let _ = dd;
    let sim_cfg = SimConfig { threads, ..SimConfig::default() };
    let mut sim = Sim::new(founded.world, founded.flora, founded.fauna, sim_cfg, None);
    let mut sink = VoxelGpuSink::new(
        &cfg,
        proj,
        VoxelGpuSinkOptions {
            target: GpuTargetKind::Headless,
            models: cubarium::voxel::load_models(&cfg),
            ..VoxelGpuSinkOptions::default()
        },
    )?;
    let ticks_per_min = 60 * u64::from(cubarium_voxel_fauna::TICK_HZ);
    let mut minute = 0u64;
    let run_to = |sim: &mut Sim, minute: &mut u64, to: u64| {
        while *minute < to {
            for _ in 0..ticks_per_min {
                sim.step();
            }
            *minute += 1;
        }
    };
    shoot(&mut sink, &sim, &courses, &out, 0)?;
    run_to(&mut sim, &mut minute, base_min);
    shoot(&mut sink, &sim, &courses, &out, minute)?;
    // The downpour: the sky filled to the humidity that forces one, then forced now.
    {
        let w = sim.world_mut();
        let rh = w.rh();
        let target = w.config().climate.rh_max.min(1.05);
        if rh > 0.0 && rh < target {
            let add = w.atmosphere_m3() / rh * (target - rh);
            w.apply(Command::AddAtmosphere { volume_m3: add });
        }
        let forced = w.force_rain(RainMode::Downpour);
        eprintln!("downpour forced at m{minute}: {forced} (rh {rh:.3} -> {:.3})", w.rh());
    }
    let start = minute;
    run_to(&mut sim, &mut minute, start + 4);
    shoot(&mut sink, &sim, &courses, &out, minute)?;
    while minute < start + storm_min && sim.world().weather().mode() != RainMode::Clear {
        let to = minute + 1;
        run_to(&mut sim, &mut minute, to);
    }
    eprintln!("downpour over by m{minute}: {:?}", sim.world().weather().mode());
    shoot(&mut sink, &sim, &courses, &out, minute)?;
    let end = minute + 10;
    run_to(&mut sim, &mut minute, end);
    shoot(&mut sink, &sim, &courses, &out, minute)?;
    eprintln!("done in {:.1} s", t0.elapsed().as_secs_f64());
    std::fs::write(out.join("DONE"), "stills written\n")?;
    Ok(())
}
