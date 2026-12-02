//! The capture and timing harnesses share these exact sun paths.
use anyhow::{Result, bail};
use cubarium_gpu::wgpu_backend::render_core::{CoreLook, SunPath};

pub fn path(name: &str) -> Result<SunPath> {
    if matches!(name, "traced" | "today") {
        return Ok(SunPath::HardwarePlantMarch);
    }
    if let Some(option) = name.strip_prefix("map_all_cached") {
        anyhow::ensure!(matches!(option, "" | "_ground" | "_filtered"), "unknown cached map option {option}");
        return Ok(SunPath::Cached { include_ground: option == "_ground", filtered: option == "_filtered" });
    }
    let (name, draw_only) = name
        .strip_suffix("_draw_only")
        .map_or((name, false), |n| (n, true));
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
    anyhow::ensure!(
        !terrain_ray || !draw_only,
        "draw-only control takes map_all"
    );
    Ok(SunPath::Raster {
        terrain_ray,
        draw_only,
        coarse,
        small,
    })
}

pub fn edit(name: &str) -> Result<impl FnOnce(&mut CoreLook)> {
    let sun = path(name)?;
    Ok(move |look: &mut CoreLook| look.sun = sun)
}
