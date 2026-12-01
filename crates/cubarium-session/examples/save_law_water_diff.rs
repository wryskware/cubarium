//! How two saves' water differs (SAVE-LAW-2's measurement of a change to never-saved runs).
//! Arguments: two save directories, each holding one `world-N.voxel`. Prints one line: the
//! tick, how many cells' free water differs, the largest difference (cells of water), the
//! summed difference (m³), and each world's total water and conservation residual (m³).
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use cubarium_voxel::World;

fn world(dir: &Path) -> Result<World> {
    let file: PathBuf = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("world-") && n.ends_with(".voxel")))
        .with_context(|| format!("no world-N.voxel in {}", dir.display()))?;
    let raw = std::fs::read(&file)?;
    let bytes = cubarium_voxel::savefile::decompress(&raw)?;
    World::load(&bytes).with_context(|| file.display().to_string())
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let a = world(Path::new(&args.next().context("first save")?))?;
    let b = world(Path::new(&args.next().context("second save")?))?;
    ensure!(a.tick() == b.tick(), "ticks differ: {} and {}", a.tick(), b.tick());
    let (va, vb) = (a.view(), b.view());
    ensure!(va.free.len() == vb.free.len(), "the worlds differ in size");
    let (mut cells, mut most, mut sum) = (0u64, 0.0f64, 0.0f64);
    for (x, y) in va.free.iter().zip(vb.free.iter()) {
        if x.to_bits() != y.to_bits() {
            cells += 1;
            most = most.max((x - y).abs());
            sum += (x - y).abs();
        }
    }
    let material_cells = va.material.iter().zip(vb.material.iter()).filter(|(x, y)| x != y).count();
    println!(
        "WATER tick {} free_cells_differ {cells} of {} max_cell {most:.6e} sum_m3 {:.6e} material_cells_differ {material_cells} total_m3 {:.12e} {:.12e} residual_m3 {:.3e} {:.3e}",
        a.tick(),
        va.free.len(),
        sum * a.config().voxel_volume(),
        va.total_water_m3(),
        vb.total_water_m3(),
        va.water_residual(),
        vb.water_residual(),
    );
    Ok(())
}
