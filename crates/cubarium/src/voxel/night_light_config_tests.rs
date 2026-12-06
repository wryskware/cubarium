//! NIGHT-LIGHT: `[light] night_direct`, `night_direct_colour` and `night_ambient`, read
//! through the whole config file as the app reads it, reach the renderer.
use cubarium_gpu::weather::{MOON, NIGHT_AMBIENT, NightLight};

use super::VoxelConfig;
use crate::sink::gpu::voxel::night_light;

fn parse(text: &str) -> anyhow::Result<VoxelConfig> {
    Ok(toml::Value::Table(text.parse::<toml::Table>()?).try_into()?)
}

#[test]
fn absent_they_are_todays_night() {
    assert_eq!(night_light(&parse("").unwrap().light), NightLight::default());
    assert_eq!(NightLight::default(), NightLight { direct: MOON, colour: None, ambient: NIGHT_AMBIENT });
}

#[test]
fn set_they_reach_the_renderer_with_the_colour_in_linear_light() {
    let cfg = parse("[light]\nnight_direct = 0.1\nnight_direct_colour = [255, 0, 128]\nnight_ambient = 0.0\n").unwrap();
    let n = night_light(&cfg.light);
    assert_eq!((n.direct, n.ambient), (0.1, 0.0));
    let c = n.colour.unwrap();
    // sRGB 255 is linear 1, 0 is 0, and 128 is about 0.216.
    assert_eq!((c[0], c[1]), (1.0, 0.0));
    assert!((c[2] - 0.2158).abs() < 1e-3, "{c:?}");
}

#[test]
fn negative_or_nan_strengths_are_refused_naming_the_key() {
    for (key, value) in [("night_direct", "-1.0"), ("night_ambient", "-0.5"), ("night_direct", "nan"), ("night_ambient", "nan")] {
        let cfg = parse(&format!("[light]\n{key} = {value}\n")).unwrap();
        let err = cfg.light.check().expect_err(&format!("{key} = {value} taken"));
        assert!(err.contains(&format!("light.{key}")), "{key} = {value}: {err}");
    }
    let edge = parse("[light]\nnight_direct = 0.0\nnight_ambient = 0.0\n").unwrap();
    edge.light.check().expect("none is in range");
}

#[test]
fn the_registry_defaults_are_todays_night() {
    let reg = cubarium_voxel::registry::NightLightConfig::default();
    assert_eq!((reg.night_direct, reg.night_ambient), (MOON, NIGHT_AMBIENT));
    let light = parse("").unwrap().light;
    assert_eq!((light.night_direct, light.night_ambient), (MOON, NIGHT_AMBIENT));
}
