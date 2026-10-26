//! Opt-in settled allocation evidence, shared verbatim by both comparison builds.
use std::path::Path;

use anyhow::{Context, Result};
use cubarium_gpu::Gpu;

pub fn frames(default: u32) -> u32 {
    if std::env::var_os("LAYER_A_SETTLE").is_some() { 481 } else { default }
}

pub fn report(gpu: &Gpu, out: &Path, label: &str) -> Result<()> {
    if std::env::var_os("LAYER_A_SETTLE").is_none() {
        return Ok(());
    }
    gpu.wait_off_frame(None, std::time::Duration::from_secs(30))?;
    let r = gpu.device.generate_allocator_report().context("no allocator report")?;
    let allocations: Vec<_> = r.allocations.iter().map(|a| {
        serde_json::json!({"label": a.name, "bytes": a.size})
    }).collect();
    let dir = out.join("allocations");
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(format!("{label}.json")), serde_json::to_vec_pretty(&serde_json::json!({
        "allocated_bytes": r.total_allocated_bytes,
        "reserved_bytes": r.total_reserved_bytes,
        "allocations": allocations,
    }))?)?;
    Ok(())
}
