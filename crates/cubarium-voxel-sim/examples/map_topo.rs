//! `map_topo INPUT OUT.png [--scale N]`, or `map_topo --config FILE --seed N OUT.png`.
//! CPU only. Presets use planned basin levels, or fresh world hydration for legacy
//! generators. No flora/fauna founding, simulation ticks, window or GPU is needed.
use anyhow::{Context, Result, bail, ensure};
use cubarium_voxel::{
    Landform, World, map,
    topo::{Options, Topo},
};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

const HELP: &str = "map_topo INPUT OUT.png [--scale N]\nmap_topo --config FILE --seed N OUT.png [--scale N]\n\nINPUT: map directory, saved world/checkpoint directory, or .voxel world file.\nOptions: --flat-window-m M (1), --flat-range-voxels V (1), --slope-baseline-m M (1),\n         --steep-degrees D (30), --cliff-degrees D (60), --label TEXT,\n         --planned-water (presets: planned basin levels only, skips hydration).\nScale defaults to 2 pixels per column (1..16).\nFlat means a dry footprint with ground range <= threshold; gentle is below\nthe steep angle; steep is below the cliff angle. x wraps, z wraps on a torus.\nMap water: verified saved water.bin; absent water is explicitly shown as dry.\nCheckpoint water: serialized World; preset water: the founding hydration\n(World::dry + charge_and_hydrate, raised lakes included). No ecology or ticks.";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut positional = Vec::new();
    let (mut config, mut seed, mut label) = (None, None, None);
    let mut planned_water = false;
    let mut scale = 2u32;
    let mut options = Options::default();
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "-h" {
            println!("{HELP}");
            return Ok(());
        }
        if arg == "--planned-water" {
            planned_water = true;
            continue;
        }
        if arg.starts_with('-') {
            let value = args
                .next()
                .with_context(|| format!("{arg} needs a value"))?;
            match arg.as_str() {
                "--config" => config = Some(PathBuf::from(value)),
                "--seed" => seed = Some(value.parse::<u64>()?),
                "--scale" => scale = value.parse()?,
                "--flat-window-m" => options.flat_window_m = value.parse()?,
                "--flat-range-voxels" => options.flat_range_voxels = value.parse()?,
                "--slope-baseline-m" => options.slope_baseline_m = value.parse()?,
                "--steep-degrees" => options.steep_degrees = value.parse()?,
                "--cliff-degrees" => options.cliff_degrees = value.parse()?,
                "--label" => label = Some(value),
                _ => bail!("unknown option {arg}\n{HELP}"),
            }
        } else {
            positional.push(PathBuf::from(arg));
        }
    }
    ensure!((1..=16).contains(&scale), "scale must be 1..16");
    let clock = Instant::now();
    let (topo, name, source, out) = if let Some(path) = config {
        ensure!(positional.len() == 1, "config mode needs OUT.png\n{HELP}");
        let mut c = cubarium_voxel::world_config_from_file(&path).map_err(anyhow::Error::msg)?;
        if let Some(seed) = seed {
            c.seed = seed;
        }
        c.validate()?;
        let name = format!(
            "{} / SEED {}",
            path.file_stem().unwrap_or_default().to_string_lossy(),
            c.seed
        );
        let planned = match &c.landform {
            Landform::Planned(settings) if planned_water => Some(settings),
            _ => None,
        };
        let (topo, source) = if let Some(settings) = planned {
            let made = cubarium_voxel::terrain_plan::prepare(&c, settings, &settings.layout(&c))?;
            let heights: Vec<_> = made
                .volume
                .surface
                .iter()
                .map(|&y| Some((y + 1) as f64 * c.voxel_m))
                .collect();
            let mut water = vec![0.0f64; heights.len()];
            for site in &made.sites {
                for (i, &wet) in site.columns.iter().enumerate() {
                    if wet {
                        water[i] = water[i]
                            .max((site.level_y as f64 * c.voxel_m - heights[i].unwrap()).max(0.0));
                    }
                }
            }
            (
                Topo::from_arrays(&c, &heights, &water, options)?,
                "WATER: PLANNED BASIN LEVELS / NO FLOW OR ECOLOGY".to_string(),
            )
        } else {
            let mut world = World::dry(c)?;
            world.charge_and_hydrate()?;
            (
                Topo::from_world(&world, options)?,
                "WATER: FRESH HYDRATION / NO SIMULATION OR ECOLOGY".to_string(),
            )
        };
        (topo, name, source, positional.remove(0))
    } else {
        ensure!(seed.is_none(), "--seed requires --config");
        ensure!(positional.len() == 2, "need INPUT OUT.png\n{HELP}");
        let input = positional.remove(0);
        let (world, name, source) = read_input(&input)?;
        (
            Topo::from_world(&world, options)?,
            name,
            source,
            positional.remove(0),
        )
    };
    let input_s = clock.elapsed().as_secs_f64();
    let label = label.unwrap_or(name);
    topo.render(&label, &source, scale)?.save_png(&out)?;
    println!(
        "{} | {} | input_analysis_s={input_s:.3} total_s={:.3} | {}",
        label,
        source,
        clock.elapsed().as_secs_f64(),
        out.display()
    );
    for a in topo.areas() {
        println!("{} {:.3} m2 {:.3}%", a.class.name(), a.m2, a.percent);
    }
    Ok(())
}

fn read_input(path: &Path) -> Result<(World, String, String)> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    if path.join("map.json").is_file() {
        let (meta, terrain) = map::load_map(path)?;
        let live = map::load_water_why(path, &meta, &terrain).map_err(anyhow::Error::msg)?;
        let (world, source) = match live {
            Some(w) => (w, "WATER: VERIFIED LIVE MAP WATER.BIN"),
            None => (terrain, "WATER: NO SAVED LIVE WATER / DRY GEOMETRY ONLY"),
        };
        return Ok((world, meta.name, source.into()));
    }
    if path.is_dir() && path.join("flora.bin").is_file() && path.join("fauna.bin").is_file() {
        let saved = cubarium_voxel_sim::saved::load(path, &[]).map_err(anyhow::Error::msg)?;
        return Ok((
            saved.world,
            format!("{name} / MINUTE {}", saved.minute),
            "WATER: SAVED CHECKPOINT WORLD".into(),
        ));
    }
    let world_file = if path.is_dir() {
        ["world.bin", "world.voxel"]
            .into_iter()
            .map(|n| path.join(n))
            .find(|p| p.is_file())
            .context("directory has no map.json or saved world.bin/world.voxel")?
    } else {
        path.to_path_buf()
    };
    let world = World::load(
        &std::fs::read(&world_file).with_context(|| world_file.display().to_string())?,
    )?;
    Ok((world, name, "WATER: SERIALIZED WORLD".into()))
}
