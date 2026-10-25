//! Optional exactness probe shared by the free-water and wrap captures.
use anyhow::{Context, Result, ensure};
use cubarium_gpu::wgpu_backend::render_core::TileBox;
use cubarium_voxel::{CellEdit, Material};
use cubarium_voxel_sim::Sim;

pub fn dig(sim: &mut Sim) -> Result<TileBox> {
    let cfg = sim.world().config();
    let (x, z, h) = (cfg.width / 2 + 3, cfg.depth / 2 + 3, cfg.height);
    let y = (1..h).rev().find(|&y| sim.world().view().material_at(i64::from(x), y, z).is_solid()).context("no terrain for the partial-update probe")?;
    sim.world_mut().apply_batch(&[CellEdit { x: i64::from(x), y, z, material: Material::Air }]);
    eprintln!("partial terrain edit: removed ({x}, {y}, {z}); no simulation ticks");
    Ok(TileBox { x: x.saturating_sub(1)..x + 2, z: z.saturating_sub(1)..z + 2 })
}

pub fn report(core: &cubarium_gpu::wgpu_backend::render_core::RenderCore, partial: bool) -> Result<String> {
    ensure!(core.hardware_sun_drawn(), "the TLAS probe requires hardware sun");
    let b = core.hardware_sun_build().context("no hardware build stats")?;
    if partial {
        ensure!(b.built && b.blas > 0, "the terrain edit must build terrain BLASes: {b:?}");
        if std::env::var_os("TLAS_REQUIRE_PARTIAL").is_some() {
            ensure!(b.slots_written > 0 && b.slots_written < b.slots_total, "expected a partial TLAS rewrite: {b:?}");
        }
    }
    Ok(format!("RtxBuild partial={partial}: wall_ms={:.6} gpu_ms={:.6} instances={} slots_written={} slots_total={} terrain_blas={} stop_blas={}", b.wall_ms, b.gpu_ms, b.instances, b.slots_written, b.slots_total, b.blas, b.stop_blas))
}
