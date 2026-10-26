//! CORE-3070: compile one compute entry point of the render core on a headless device, with
//! no world loaded, so a driver crash in one variant costs seconds and ends only this
//! process. Prints `compiled <entry> in <ms> ms` on success.
//!
//!   cargo run -p cubarium-gpu --example core_compile_probe -- <core|shade|shade1> <entry> <wgsl|inline[:KEEP]> <spec bits> [wrap]
//!   cargo run -p cubarium-gpu --example core_compile_probe -- --list <core|shade|shade1>
//!
//! The device is the app's (`Gpu::open_with_cache_dir(None)`: no app pipeline cache; ray
//! queries allowed when built with `rtx`; `MESA_VK_DEVICE_SELECT` picks the adapter).
#![forbid(unsafe_code)]

use anyhow::{Context, Result};
use cubarium_gpu::wgpu_backend::render_core::core_modules::{CoreModule, probe_compile, probe_entries};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("--list") {
        args.next();
        for entry in probe_entries(&args.next().context("source")?)? {
            println!("{entry}");
        }
        return Ok(());
    }
    let source = args.next().context("source (core, shade, shade1)")?;
    let entry = args.next().context("entry point")?;
    let how = CoreModule::parse(&args.next().context("module setting")?)?;
    let bits = args.next().context("spec bits")?;
    let wrap = args.next().as_deref() == Some("wrap");
    let mut spec = [false; 12];
    for (i, c) in bits.chars().enumerate().take(12) {
        spec[i] = c == '1';
    }
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let gpu = cubarium_gpu::wgpu_backend::Gpu::open_with_cache_dir(None)?;
    println!("device {} (ray queries {}); {source} {entry} {how:?} spec {bits} wrap {wrap}", gpu.name, gpu.ray_queries());
    let ms = probe_compile(&gpu, &source, &entry, &how, spec, wrap)?;
    println!("compiled {entry} in {ms:.0} ms");
    Ok(())
}
