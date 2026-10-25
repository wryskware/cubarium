//! WATER-V2: `[water]`, read through the whole config file as the app reads it.
use cubarium_gpu::wgpu_backend::render_core::screen_water::ScreenWater;

use super::{VoxelConfig, WaterLook};

fn parse(text: &str) -> anyhow::Result<VoxelConfig> {
    Ok(toml::Value::Table(text.parse::<toml::Table>()?).try_into()?)
}

#[test]
fn todays_water_unless_a_preset_is_named() {
    assert_eq!(parse("").unwrap().water.screen().unwrap(), None);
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
