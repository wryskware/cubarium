//! The capture and timing harnesses share these exact sun paths.
use anyhow::{Result, bail};
use cubarium_gpu::wgpu_backend::render_core::{CoreLook, SunPath};

pub fn path(name: &str) -> Result<SunPath> {
    if name == "today" {
        return Ok(SunPath::HardwarePlantMarch);
    }
    let (name, small) = name
        .strip_suffix("_1024")
        .map_or((name, false), |n| (n, true));
    let (name, coarse) = name
        .strip_suffix("_coarse")
        .map_or((name, false), |n| (n, true));
    let terrain_ray = match name {
        "map_plants" => true,
        "map_all" => false,
        _ => bail!("unknown sun map variant {name}"),
    };
    Ok(SunPath::Raster {
        terrain_ray,
        coarse,
        small,
    })
}

pub fn edit(name: &str) -> Result<impl FnOnce(&mut CoreLook)> {
    let sun = path(name)?;
    Ok(move |look: &mut CoreLook| look.sun = sun)
}
