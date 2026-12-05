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
fn negative_strengths_mean_none() {
    let cfg = parse("[light]\nnight_direct = -1.0\nnight_ambient = -0.5\n").unwrap();
    let n = night_light(&cfg.light);
    assert_eq!((n.direct, n.ambient), (0.0, 0.0));
}
