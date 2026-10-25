//! CPU-only constant-list evidence for every ring specialization, base/tip/base.
//! Also validates every composed source used by the free-camera passes.
use anyhow::Result;
#[cfg(feature = "rtx")]
use cubarium_gpu::wgpu_backend::mesh_core;
use cubarium_gpu::wgpu_backend::{render_core, shader};
use std::io::Write;

fn main() -> Result<()> {
    let path = std::env::args().nth(1).expect("haze_constants OUTPUT");
    let mut out = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut sources = Vec::new();
    for s in shader::ALL {
        sources.push((s.name().to_string(), s.runtime_source().to_string()));
    }
    sources.extend([
        ("core".into(), render_core::source()?),
        ("plants".into(), render_core::life::plant_source()?),
        ("figures".into(), render_core::life::figure_source()?),
        ("particles".into(), render_core::particles::source()?),
    ]);
    #[cfg(feature = "rtx")]
    sources.extend([
        ("hardware-sun".into(), mesh_core::rtx::source(false)?),
        ("hardware-sun-ms".into(), mesh_core::rtx::source(true)?),
        (
            "plants-hardware-sun".into(),
            render_core::life::plant_hw_source()?,
        ),
    ]);
    for (name, source) in sources {
        let module = naga::front::wgsl::parse_str(&source)
            .map_err(|e| anyhow::anyhow!("{name}: {}", e.emit_to_string(&source)))?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
        for mask in 0u32..4096 {
            let spec = shader::Specialization(std::array::from_fn(|i| mask & (1 << i) != 0));
            writeln!(
                out,
                "{name} {mask:03x} {:?}",
                shader::constants_for(&module, spec, false)
            )?;
        }
        eprintln!("validated {name}; 4096 ring constant lists");
    }
    out.flush()?;
    Ok(())
}
