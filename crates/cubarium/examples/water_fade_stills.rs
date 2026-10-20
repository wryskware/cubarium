//! WATER-FADE stills (2026-10-19): one founded world drawn headless (never a window) at chosen
//! sim minutes by two renderers over the same sim state: `before/` with the thin-water knobs
//! off (`water_film_darken = 0`, `water_film_skin_from_mm = 0`, `water_film_full_mm = 0`: every
//! water cell its full surface, as on main) and `after/` with the config's own. One run, so
//! both pictures show exactly the same water. `art/gen/runs/water-fade-2026-10-19/compose.py`
//! lays them out.
//!
//! `water_fade_stills OUT CONFIG SEED PX MINUTES [THREADS]`
//!
//! MINUTES is a comma list of sim minutes (0 = as founded), at the experiment's water fidelity
//! (as the census runs). Per minute: `OUT/before/m{MIN}.png`, `OUT/after/m{MIN}.png`, and
//! `OUT/hints-m{MIN}.json`, the raster pixels of the valley floor's densest film patch and of a
//! lake shore where thin water meets the lake (for the compose's 4x zooms). stderr carries the
//! film census: cells of free water on solid ground by depth.

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, bail};
use cubarium::sink::GpuTargetKind;
use cubarium::sink::gpu::voxel::{VoxelGpuSink, VoxelGpuSinkOptions};
use cubarium::voxel::project::Projection;
use cubarium::voxel::{LayerConfig, Seeds, VoxelConfig, found as found_habitat, params_of};
use cubarium_voxel::VoxelView;
use cubarium_voxel_sim::{Sim, SimConfig};

const EPS: f64 = 1e-4;
/// A film: free water under this fraction of a cell, on solid ground.
const FILM: f64 = 0.25;

fn render(sink: &mut VoxelGpuSink, sim: &Sim, path: &Path) -> Result<()> {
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
    cubarium_gpu::target::write_png(path, p.raster_w, p.raster_h, &rgba)
}

fn solid(v: &VoxelView<'_>, x: i64, y: i64, z: i64) -> bool {
    y >= 0 && (y as u32) < v.config.height && z >= 0 && (z as u32) < v.config.depth
        && v.material_at(x, y as u32, z as u32).is_solid()
}

fn free(v: &VoxelView<'_>, x: i64, y: i64, z: i64) -> f64 {
    if y < 0 || y as u32 >= v.config.height || z < 0 || z as u32 >= v.config.depth {
        return 0.0;
    }
    v.free_at(x, y as u32, z as u32)
}

/// A film cell: wet, thin, on solid ground, open above.
fn film(v: &VoxelView<'_>, x: i64, y: i64, z: i64) -> bool {
    let f = free(v, x, y, z);
    f > EPS && f < FILM && !solid(v, x, y, z) && solid(v, x, y - 1, z) && free(v, x, y + 1, z) <= EPS
}

/// The top wet cell of column (x, z) and its column's water depth in cells, if wet.
fn surface(v: &VoxelView<'_>, x: i64, z: i64) -> Option<(i64, f64)> {
    let h = v.config.height as i64;
    for y in (0..h).rev() {
        if solid(v, x, y, z) {
            return None;
        }
        let f = free(v, x, y, z);
        if f > EPS {
            let mut d = f;
            let mut yy = y - 1;
            while yy >= 0 && !solid(v, x, yy, z) {
                d += free(v, x, yy, z);
                yy -= 1;
            }
            return Some((y, d));
        }
    }
    None
}

fn hints(sim: &Sim, p: &cubarium_gpu::voxel::VoxelParams, out: &Path, minute: u64) -> Result<()> {
    let v = sim.world().view();
    let (w, d) = (v.config.width as i64, v.config.depth as i64);
    let mut films = vec![None; (w * d) as usize];
    let mut hist = [0usize; 5];
    let mm = v.config.voxel_m * 1000.0;
    for z in 0..d {
        for x in 0..w {
            if let Some((y, depth)) = surface(&v, x, z) {
                if film(&v, x, y, z) {
                    films[(z * w + x) as usize] = Some(y);
                    let dmm = depth * mm;
                    hist[if dmm < 0.5 { 0 } else if dmm < 2.0 { 1 } else if dmm < 10.0 { 2 } else if dmm < 30.0 { 3 } else { 4 }] += 1;
                }
            }
        }
    }
    eprintln!(
        "m{minute}: film columns by depth: <0.5 mm {} | 0.5-2 mm {} | 2-10 mm {} | 10-30 mm {} | 30 mm+ {}",
        hist[0], hist[1], hist[2], hist[3], hist[4]
    );
    let pix = |x: i64, y: i64, z: i64| {
        let (s, rise) = (p.s as i64, p.rise as i64);
        (x * s + s / 2, p.base as i64 - (y + 1) * s - z * rise + s - rise / 2)
    };
    let count = |cx: i64, cz: i64, rx: i64, rz: i64| {
        let mut n = 0;
        for z in (cz - rz).max(0)..(cz + rz).min(d) {
            for x in cx - rx..cx + rx {
                n += usize::from(films[(z * w + x.rem_euclid(w)) as usize].is_some());
            }
        }
        n
    };
    // The valley floor (x 192-416): the densest 80 x 24 voxel patch of films.
    let mut valley = None;
    let mut best = 0;
    for z in (0..d).step_by(4) {
        for x in (192..=416).step_by(8) {
            let n = count(x, z, 40, 12);
            if n > best {
                if let Some(y) = (0..12).find_map(|r| films[(((z + r).min(d - 1)) * w + x) as usize]) {
                    best = n;
                    valley = Some(pix(x, y, z));
                }
            }
        }
    }
    // A lake shore: a surface cell over at least a cell of water beside a film, the one with
    // the most films around it.
    let mut shore = None;
    let mut best = 0;
    for z in 1..d - 1 {
        for x in 0..w {
            let Some((y, depth)) = surface(&v, x, z) else { continue };
            if depth < 1.0 {
                continue;
            }
            let beside = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|&(dx, dz)| films[((z + dz) * w + (x + dx).rem_euclid(w)) as usize].is_some());
            if !beside {
                continue;
            }
            let n = count(x, z, 20, 8);
            if n > best {
                best = n;
                shore = Some(pix(x, y, z));
            }
        }
    }
    let j = |o: Option<(i64, i64)>| o.map_or("null".to_string(), |(a, b)| format!("[{a}, {b}]"));
    std::fs::write(
        out.join(format!("hints-m{minute}.json")),
        format!("{{\"valley\": {}, \"shore\": {}}}\n", j(valley), j(shore)),
    )?;
    Ok(())
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 5 {
        bail!("water_fade_stills OUT CONFIG SEED PX MINUTES [THREADS]");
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
    let mut before = cfg.clone();
    before.light.water_film_darken = 0.0;
    before.light.water_film_skin_from_mm = 0.0;
    before.light.water_film_full_mm = 0.0;
    std::fs::create_dir_all(out.join("before"))?;
    std::fs::create_dir_all(out.join("after"))?;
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
    let sink = |c: &VoxelConfig| {
        VoxelGpuSink::new(
            c,
            proj,
            VoxelGpuSinkOptions {
                target: GpuTargetKind::Headless,
                models: cubarium::voxel::load_models(c),
                ..VoxelGpuSinkOptions::default()
            },
        )
    };
    let mut sink_before = sink(&before)?;
    let mut sink_after = sink(&cfg)?;
    let ticks_per_min = 60 * u64::from(cubarium_voxel_fauna::TICK_HZ);
    let mut minute = 0u64;
    for m in minutes {
        while minute < m {
            for _ in 0..ticks_per_min {
                sim.step();
            }
            minute += 1;
        }
        render(&mut sink_before, &sim, &out.join(format!("before/m{m}.png")))?;
        render(&mut sink_after, &sim, &out.join(format!("after/m{m}.png")))?;
        let p = sink_after.params();
        hints(&sim, &p, &out, m)?;
        eprintln!("m{m}: tick {} ({:.0} s)", sim.world().tick(), t0.elapsed().as_secs_f64());
    }
    eprintln!("done in {:.1} s", t0.elapsed().as_secs_f64());
    std::fs::write(out.join("DONE"), "stills written\n")?;
    Ok(())
}
