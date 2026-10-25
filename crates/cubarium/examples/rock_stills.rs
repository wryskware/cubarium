//! ROCK-FOUNDING stills (2026-10-19): one founded world drawn headless (never a window) at
//! chosen sim minutes, for main-versus-branch sheets of cliffs and their vines. Built at each
//! arm's commit and run from the same seed; `art/gen/runs/rock-founding-2026-10-19/compose.py`
//! lays the two arms side by side.
//!
//! `rock_stills OUT CONFIG SEED PX MINUTES [THREADS]`
//!
//! MINUTES is a comma list of sim minutes (0 = as founded): `OUT/m{MIN}.png` each, at the
//! experiment's water fidelity (as the census runs). stderr carries per still the vine faces,
//! the covered faces on wet and dry walls, and the pore and aquifer stores.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, found as found_habitat, params_of};
use cubarium_voxel_sim::{Sim, SimConfig};

fn shoot(sink: &mut VoxelGpuSink, sim: &Sim, out: &Path, minute: u64) -> Result<()> {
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
    let path = out.join(format!("m{minute}.png"));
    cubarium_gpu::target::write_png(&path, p.raster_w, p.raster_h, &rgba)?;
    let v = sim.world().view();
    let f = sim.flora().view();
    let vc = &f.config.latticevine;
    let (mut wet, mut dry, mut n) = (0usize, 0usize, 0usize);
    for cf in f.cover.iter() {
        let w = cubarium_voxel_flora::Cover::wall_water(&v, cf.face);
        wet += usize::from(w >= vc.wet_water);
        dry += usize::from(w < vc.dry_water);
        n += 1;
    }
    eprintln!(
        "m{minute}: tick {} vine faces {n} on wet walls {wet} on dry walls {dry} pore {:.3} m3 aquifer {:.3} m3 -> {}",
        v.tick,
        sim.world().pore_m3(),
        v.aquifer_m3,
        path.display()
    );
    Ok(())
}

fn main() -> Result<()> {
    let _gpu_shutdown = cubarium::sink::gpu::GpuShutdownGuard;
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 5 {
        bail!("rock_stills OUT CONFIG SEED PX MINUTES [THREADS]");
    }
    let out = PathBuf::from(&a[0]);
    let config = PathBuf::from(&a[1]);
    let seed: u64 = a[2].parse()?;
    let mut minutes: Vec<u64> = a[4].split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>()?;
    minutes.sort_unstable();
    let threads: usize = a.get(5).map(|s| s.parse()).transpose()?.unwrap_or(4);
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
    let sim_cfg = SimConfig {
        threads,
        ..SimConfig::experiment()
    };
    let mut sim = Sim::new(founded.world, founded.flora, founded.fauna, sim_cfg, None);
    let proj = Projection::new(cfg.tilt_degrees, cfg.px_per_voxel, cfg.raster_height, &cfg.sim.world)?;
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
    for m in minutes {
        while minute < m {
            for _ in 0..ticks_per_min {
                sim.step();
            }
            minute += 1;
        }
        shoot(&mut sink, &sim, &out, m)?;
    }
    eprintln!("done in {:.1} s", t0.elapsed().as_secs_f64());
    std::fs::write(out.join("DONE"), "stills written\n")?;
    Ok(())
}
