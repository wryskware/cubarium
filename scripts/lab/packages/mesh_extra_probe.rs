//! Shared capture diagnostics, installed only in the job's snapshot trees.
use anyhow::Result;
use cubarium_gpu::wgpu_backend::{
    Gpu,
    render_core::{CoreTimes, RenderCore},
};

pub fn record(
    core: &RenderCore,
    gpu: &Gpu,
    panel: &str,
    size: (u32, u32),
    t: &CoreTimes,
) -> Result<()> {
    let heads = core
        .meshes()
        .expect("capture uses mesh primary")
        .list_dispatches(gpu)?;
    let [p, j] = heads;
    eprintln!(
        "MESH_LIST\t{panel}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{:.6}\t{:.6}\t{:.6}\t{:.6}\t{:.6}\t{:.6}",
        size.0,
        size.1,
        p[3],
        p[0],
        p[1],
        p[2],
        j[3],
        j[0],
        j[1],
        j[2],
        gpu.device.limits().max_compute_workgroups_per_dimension,
        t.extra,
        t.extra_plan,
        t.extra_jobs,
        t.water - t.water_raster - t.water_extra,
        t.water_extra,
        t.frame()
    );
    Ok(())
}
