//! SKY-PLANES probe (2026-10-20): the lit tier's sky plane of a saved world baked on the GPU
//! and on the CPU (the oracle), headless: each bake's ms, and how far apart the planes are
//! (largest byte difference, bytes off).
//!
//! `sky_bake_capture SAVE [THREADS]` (THREADS for the CPU bake, default all cores but one; 0 bakes on
//! the GPU alone).

use std::path::Path;

use anyhow::{Result, bail};

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let Some(save) = a.first() else { bail!("sky_bake_capture SAVE [THREADS]") };
    let threads = match a.get(1) {
        Some(t) => t.parse()?,
        None => std::thread::available_parallelism().map_or(1, |n| n.get()).saturating_sub(1).max(1),
    };
    let s = cubarium_voxel_sim::saved::load(Path::new(save), &[]).map_err(anyhow::Error::msg)?;
    let view = s.world.view();
    let c = view.config;
    let r = cubarium::sink::gpu::compare_sky_bakes(c, view.material, threads)?;
    println!(
        "world {}x{}x{}: GPU bake {:.0} ms, CPU bake {:.0} ms on {threads} threads; max |gpu - cpu| {} ; bytes off {} of {}",
        c.width, c.height, c.depth, r.gpu_ms, r.cpu_ms, r.max_diff, r.off, r.cells
    );
    Ok(())
}
