//! WATER-V2: `[water]`, read through the whole config file as the app reads it.
use cubarium_gpu::wgpu_backend::render_core::screen_water::ScreenWater;

use super::{VoxelConfig, WaterLook};

fn parse(text: &str) -> anyhow::Result<VoxelConfig> {
    Ok(toml::Value::Table(text.parse::<toml::Table>()?).try_into()?)
}

#[test]
fn weather_by_default_with_traced_and_fixed_looks_selectable() {
    let cfg = parse("").unwrap();
    assert_eq!(cfg.water.look, WaterLook::Weather);
    let mut look = cubarium_gpu::wgpu_backend::render_core::CoreLook::default();
    cfg.water.apply(&mut look).unwrap();
    assert!(look.water_weather.is_some());
    assert_eq!(parse("[water]\nlook = \"today\"\n").unwrap().water.screen().unwrap(), None);
    for (name, want) in [("calm", ScreenWater::calm()), ("lake", ScreenWater::lake()), ("lively", ScreenWater::lively())] {
        let cfg = parse(&format!("[water]\nlook = \"{name}\"\n")).unwrap();
        assert_ne!(cfg.water.look, WaterLook::Today);
        assert_eq!(cfg.water.screen().unwrap(), Some(want), "{name}");
    }
}

#[test]
fn tune_overrides_only_what_it_names() {
    let cfg = parse("[water]\nlook = \"lake\"\n[water.tune]\nclarity = 3.5\nripple_tilt = [0.5, 0.25, 0.125]\nmarch_steps = 7\n").unwrap();
    let got = cfg.water.screen().unwrap().unwrap();
    let want = ScreenWater { clarity: 3.5, ripple_tilt: [0.5, 0.25, 0.125], march_steps: 7, ..ScreenWater::lake() };
    assert_eq!(got, want);
}

#[test]
fn a_misspelt_knob_or_look_is_an_error() {
    let cfg = parse("[water]\nlook = \"calm\"\n[water.tune]\nclartiy = 2.0\n").unwrap();
    assert!(cfg.water.screen().is_err());
    let cfg = parse("[water]\nlook = \"calm\"\n[water.tune]\nclarity = \"clear\"\n").unwrap();
    assert!(cfg.water.screen().is_err());
    assert!(parse("[water]\nlook = \"glassy\"\n").is_err());
    assert!(parse("[water]\nloook = \"calm\"\n").is_err());
}

#[test]
fn weather_knobs_validate_and_tune_all_anchors() {
    let cfg = parse("[water]\nlook = \"weather\"\n[water.tune]\nclarity = 3.5\n[water.weather]\nwind_lake = 2.0\nwind_lively = 4.0\nwind_ease_s = 0.7\n").unwrap();
    let mut look = cubarium_gpu::wgpu_backend::render_core::CoreLook::default();
    cfg.water.apply(&mut look).unwrap();
    let rows = cubarium_voxel::registry::water_weather().dump(&std::collections::BTreeMap::from([("weather", cfg.water.weather)])).unwrap();
    assert_eq!(rows.len(), toml::Value::try_from(cfg.water.weather).unwrap().as_table().unwrap().len());
    let w = look.water_weather.unwrap();
    assert_eq!(w.inputs.wind_lake, 2.0);
    assert!(w.presets.iter().all(|p| p.clarity == 3.5));
    for text in ["wind_lake = 4.0\nwind_lively = 2.0", "wind_ease_s = 0.0", "rain_roughness = -1.0"] {
        let cfg = parse(&format!("[water.weather]\n{text}\n")).unwrap();
        assert!(cfg.water.apply(&mut look).is_err(), "{text}");
    }
}

/// The branch's mm-to-cell test, on the CPU-only config path shared by both cameras.
#[test]
fn the_water_film_millimetres_reach_both_cameras_in_the_worlds_cells() {
    let cfg = parse("[water]\nwater_film_wet_from_mm = 0.5\nwater_film_wet_full_mm = 1.5\n\
        water_film_skin_from_mm = 5.0\nwater_film_full_mm = 40.0\nwater_film_darken = 0.35\n").unwrap();
    for voxel_m in [0.05, 0.2, 0.5] {
        let f = cfg.water.depth_film(voxel_m);
        let cells = |mm: f32| (f64::from(mm) / 1000.0 / voxel_m) as f32;
        assert_eq!(f.wet_from, cells(0.5));
        assert_eq!(f.wet_full, cells(1.5));
        assert_eq!(f.skin_from, cells(5.0));
        assert_eq!(f.full, cells(40.0));
        assert_eq!(f.darken, 0.35);
        assert_eq!(f.surface(cells(1.0)), 0.0);
        assert_eq!(f.surface(cells(45.0)), 1.0);
        assert!((f.surface(cells(22.5)) - 0.5).abs() < 1e-6);
        assert!((f.wet_factor(cells(1.0)) - 0.825).abs() < 1e-6);
    }
    let table = cubarium_voxel::registry::water_film();
    let rows = table.dump(&cfg.water.film).unwrap();
    assert_eq!(rows.len(), toml::Value::try_from(cfg.water.film).unwrap().as_table().unwrap().len());
    table.check(&cfg.water.film).unwrap();
    for look in [WaterLook::Weather, WaterLook::Today, WaterLook::Calm, WaterLook::Lively] {
        let water = super::WaterConfig { look, ..cfg.water.clone() };
        assert_eq!(water.depth_film(0.2), cfg.water.depth_film(0.2));
    }
    let mut invalid = cfg.water;
    invalid.film.water_film_darken = 1.5;
    assert!(invalid.apply(&mut Default::default()).is_err());
}
