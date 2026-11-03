//! CORE-3070: compile one compute entry point of the render core on a headless device, with
//! no world loaded, so a driver crash in one variant costs seconds and ends only this
//! process. Prints `compiled <entry> in <ms> ms` on success.
//!
//!   cargo run -p cubarium-gpu --example core_compile_probe -- <core|shade|shade1> <entry> <wgsl|inline[:KEEP]> <spec bits> [wrap]
//!   cargo run -p cubarium-gpu --example core_compile_probe -- --list <core|shade|shade1>
//!   cargo run -p cubarium-gpu --example core_compile_probe -- --dump DIR
//!   cargo run -p cubarium-gpu --example core_compile_probe -- --check <source>
//!
//! `--dump` writes every built-in probe source to `DIR/<name>.wgsl`; `--check` parses and
//! validates a source (after `CUBARIUM_PROBE_SOURCES`, see `probe_source`) with naga and lists
//! its compute entries. Neither opens a device.
//!
//! The device is the app's (`Gpu::open_with_cache_dir(None)`: no app pipeline cache; ray
//! queries allowed when built with `rtx`; `MESA_VK_DEVICE_SELECT` picks the adapter).
#![forbid(unsafe_code)]

use anyhow::{Context, Result};
use cubarium_gpu::wgpu_backend::render_core::core_modules::{
    CoreModule, PROBE_SOURCES, builtin_probe_source, probe_compile, probe_entries, probe_source,
};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("--list") {
        args.next();
        for entry in probe_entries(&args.next().context("source")?)? {
            println!("{entry}");
        }
        return Ok(());
    }
    if args.peek().map(String::as_str) == Some("--dump") {
        args.next();
        let dir = std::path::PathBuf::from(args.next().context("directory")?);
        std::fs::create_dir_all(&dir)?;
        for name in PROBE_SOURCES {
            std::fs::write(dir.join(format!("{name}.wgsl")), builtin_probe_source(name)?)?;
        }
        // The ray-query modules, in an rtx build.
        #[cfg(feature = "rtx")]
        for name in ["water-rtx", "mesh-rtx"] {
            std::fs::write(dir.join(format!("{name}.wgsl")), builtin_probe_source(name)?)?;
        }
        return Ok(());
    }
    if args.peek().map(String::as_str) == Some("--check") {
        args.next();
        let name = args.next().context("source")?;
        let source = probe_source(&name)?;
        let module = naga::front::wgsl::parse_str(&source).map_err(|e| anyhow::anyhow!("{name}: {}", e.emit_to_string(&source)))?;
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .map_err(|e| anyhow::anyhow!("{name}: {}", e.emit_to_string(&source)))?;
        println!("{name}: valid; compute entries {:?}", probe_entries(&name)?);
        return Ok(());
    }
    let source = args.next().context("source (core, shade, shade1)")?;
    let entry = args.next().context("entry point")?;
    let how = CoreModule::parse(&args.next().context("module setting")?)?;
    let bits = args.next().context("spec bits")?;
    let wrap = args.next().as_deref() == Some("wrap");
    let mut spec = [false; 13];
    for (i, c) in bits.chars().enumerate().take(13) {
        spec[i] = c == '1';
    }
    cubarium_gpu::wgpu_backend::allow_ray_queries(true);
    let gpu = cubarium_gpu::wgpu_backend::Gpu::open_with_cache_dir(None)?;
    println!("device {} (ray queries {}); {source} {entry} {how:?} spec {bits} wrap {wrap}", gpu.name, gpu.ray_queries());
    let ms = probe_compile(&gpu, &source, &entry, &how, spec, wrap)?;
    println!("compiled {entry} in {ms:.0} ms");
    Ok(())
}
