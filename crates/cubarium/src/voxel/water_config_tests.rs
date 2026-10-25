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
