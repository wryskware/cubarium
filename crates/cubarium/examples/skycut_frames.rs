//! SKYCUT-FIX (2026-10-21): how many frames the slicer's sky-cut rebuild takes on a founded
//! world, from the cost bound alone (CPU only, no GPU): the air bound (`cell_costs`, what
//! SKYCUT-BOUND planned by) beside the bound that knows the terrain (`skycut::Stats`: cheap
//! cells and the brick rows that hold terrain, as `skyCutCount` counts them).
//!
//! `skycut_frames CONFIG [seed=1] [steps=1073741824] [tops=16,32,48,64,96]`
//!
//! Solidity is the world's own (`is_solid`), the bricks built from it as the core builds them.

use anyhow::Result;
use cubarium::voxel::{LayerConfig, Seeds};
use cubarium_gpu::wgpu_backend::render_core::skycut::{RowBound, Stats, cell_costs, plan_frames};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = args.first().ok_or_else(|| anyhow::anyhow!("skycut_frames CONFIG [seed=1] [steps=N] [tops=a,b]"))?;
    let arg = |k: &str| args.iter().find_map(|a| a.strip_prefix(&format!("{k}=")).map(str::to_owned));
    let seed: u64 = arg("seed").map_or(Ok(1), |s| s.parse())?;
    let steps: u64 = arg("steps").map_or(Ok(1 << 30), |s| s.parse())?;
    let cfg = cubarium::voxel::load_config(std::path::Path::new(config))?;
    let params = cubarium::voxel::params_of(&cfg, &[])?;
    let founded = cubarium::voxel::found(&cfg.sim.world, &LayerConfig::new(&params, cfg.sim.world.voxel_m), params.fauna.founder_counts(), Seeds::Asked(seed), false);
    let world = founded.world;
    let (w, h, d) = (cfg.sim.world.width, cfg.sim.world.height, cfg.sim.world.depth);
    let dims = (w, h, d);
    let tops: Vec<u32> = arg("tops").map_or_else(|| vec![16, 32, 48, 64, 96], |s| s.split(',').filter_map(|t| t.parse().ok()).collect());

    // The bricks as `rcore_bricks.wgsl` builds them, and the counts as `skyCutCount` writes them.
    let (w4, h4, d4) = (w.div_ceil(4), h.div_ceil(4), d.div_ceil(4));
    let (w16, h16) = (w4.div_ceil(4), h4.div_ceil(4));
    let view = world.view();
    let solid = |x: u32, y: u32, z: u32| view.is_solid(i64::from(x), y, z);
    let mut lit1 = vec![false; (w4 * h4 * d4) as usize];
    let mut lit2 = vec![false; (w16 * h16 * d4.div_ceil(4)) as usize];
    let mut solids = 0u64;
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                if solid(x, y, z) {
                    solids += 1;
                    lit1[(((z / 4) * h4 + y / 4) * w4 + x / 4) as usize] = true;
                    lit2[(((z / 16) * h16 + y / 16) * w16 + x / 16) as usize] = true;
                }
            }
        }
    }
    let mut words = Vec::with_capacity(Stats::words(dims));
    for z in 0..d {
        for y in 0..h {
            let cheap = (0..w).filter(|&x| solid(x, y, z) && lit1[(((z / 4) * h4 + y / 4) * w4 + x / 4) as usize] && lit2[(((z / 16) * h16 + y / 16) * w16 + x / 16) as usize]).count();
            words.push(cheap as u32);
        }
    }
    for zb in 0..d4 {
        for yb in 0..h4 {
            words.push(u32::from((0..w4).any(|xb| lit1[((zb * h4 + yb) * w4 + xb) as usize])));
        }
    }
    let t0 = std::time::Instant::now();
    let mut stats = Stats::from_words(dims, &words);
    let open = stats.open(dims).to_vec();
    let costed_ms = t0.elapsed().as_secs_f64() * 1e3;
    let air = cell_costs(dims);
    println!("world {w}x{h}x{d} seed {seed}: {:.1}% solid; budget {steps} steps a frame; open costs in {costed_ms:.0} ms", 100.0 * solids as f64 / f64::from(w * h * d));
    println!("top\tair steps\tair frames\tcounted steps\tcounted frames");
    for top in tops.into_iter().filter(|&t| t < h) {
        let whole = [([0, 0, 0], [w, top, d])];
        let row = |b: &RowBound| -> u64 { (0..d).flat_map(|z| (0..top).map(move |y| (y, z))).map(|(y, z)| b.of(y, z, w)).sum() };
        let loose = RowBound { world: dims, open: &air, cheap: None };
        let tight = RowBound { world: dims, open: &open, cheap: Some(&stats.cheap) };
        let (a, c) = (row(&loose), row(&tight));
        let fa = plan_frames(&whole, |y, z, n| loose.of(y, z, n), steps).len();
        let fc = plan_frames(&whole, |y, z, n| tight.of(y, z, n), steps).len();
        println!("{top}\t{a:.3e}\t{fa}\t{c:.3e}\t{fc}", a = a as f64, c = c as f64);
    }
    Ok(())
}
