//! REAL-LIGHT: `[light] model` and the real light's knobs, read through the whole config file
//! as the app reads it, reach the renderer; out-of-range numbers are refused naming the key.
use cubarium_gpu::weather::{LightModel, RealLight};

use super::VoxelConfig;
use crate::sink::gpu::voxel::real_light;

fn parse(text: &str) -> anyhow::Result<VoxelConfig> {
    Ok(toml::Value::Table(text.parse::<toml::Table>()?).try_into()?)
}

#[test]
fn absent_the_light_is_todays_and_the_config_agrees_with_the_renderers_defaults() {
    let got = real_light(&parse("").unwrap().light);
    assert_eq!(got.model, LightModel::Lean);
    assert_eq!(got, RealLight::default(), "the config's defaults and the renderer's differ");
}

#[test]
fn set_they_reach_the_renderer_with_the_colour_in_linear_light() {
    let cfg = parse(
        "[light]\nmodel = \"real\"\nreal_sun_colour = [255, 0, 128]\nreal_sun = 2.0\nreal_sky = 0.25\n\
         real_air = [0.1, 0.2, 0.3]\nexposure_key = 0.9\nexposure_adapt = 0.5\nexposure_min = 0.5\n\
         exposure_max = 2.0\nexposure_adapt_s = 0.0\ntone_start = 0.6\ntone_desaturate = 0.0\n",
    )
    .unwrap();
    cfg.light.check().expect("in range");
    let r = real_light(&cfg.light);
    assert_eq!(r.model, LightModel::Real);
    // sRGB 255 is linear 1, 0 is 0, and 128 is about 0.216.
    assert_eq!((r.sun_colour[0], r.sun_colour[1]), (1.0, 0.0));
    assert!((r.sun_colour[2] - 0.2158).abs() < 1e-3, "{:?}", r.sun_colour);
    assert_eq!((r.sun, r.sky, r.air), (2.0, 0.25, [0.1, 0.2, 0.3]));
    assert_eq!((r.key, r.adapt, r.exposure_min, r.exposure_max, r.adapt_s), (0.9, 0.5, 0.5, 2.0, 0.0));
    assert_eq!((r.tone_start, r.tone_desaturate), (0.6, 0.0));
}

#[test]
fn out_of_range_numbers_are_refused_naming_the_key() {
    for (key, value) in [
        ("real_sun", "-1.0"), ("real_sky", "nan"), ("exposure_key", "0.0"), ("exposure_adapt", "1.5"),
        ("exposure_min", "0.0"), ("exposure_adapt_s", "-1.0"), ("tone_start", "1.0"), ("tone_desaturate", "-0.1"),
    ] {
        let cfg = parse(&format!("[light]\n{key} = {value}\n")).unwrap();
        let err = cfg.light.check().expect_err(&format!("{key} = {value} taken"));
        assert!(err.contains(&format!("light.{key}")), "{key} = {value}: {err}");
    }
    let cfg = parse("[light]\nreal_air = [0.1, -0.2, 0.3]\n").unwrap();
    let err = cfg.light.check().expect_err("a negative air taken");
    assert!(err.contains("light.real_air"), "{err}");
    let cfg = parse("[light]\nexposure_min = 2.0\nexposure_max = 1.0\n").unwrap();
    let err = cfg.light.check().expect_err("a range upside down taken");
    assert!(err.contains("light.exposure_max"), "{err}");
}

#[test]
fn an_unknown_model_is_refused() {
    assert!(parse("[light]\nmodel = \"bright\"\n").is_err());
}

#[test]
fn the_balance_the_sky_scatter_and_the_winter_lever_reach_the_renderer() {
    let cfg = parse(
        "[light]\nreal_balance = 0.5\nreal_sky_scatter = 0.2\nwinter_tint = 0.7\nwinter_span_deg = 15.0\n\
         winter_sun_colour = [255, 0, 0]\nwinter_sky_colour = [0, 0, 255]\nwinter_sky_gain = 2.0\n",
    )
    .unwrap();
    cfg.light.check().expect("in range");
    let r = real_light(&cfg.light);
    assert_eq!((r.balance, r.sky_scatter, r.winter, r.winter_span_deg, r.winter_sky_gain), (0.5, 0.2, 0.7, 15.0, 2.0));
    assert_eq!((r.winter_sun, r.winter_sky), ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]));
    for (key, value) in [("real_balance", "-0.1"), ("real_sky_scatter", "-1.0"), ("winter_tint", "1.5"),
        ("winter_span_deg", "0.0"), ("winter_sky_gain", "-0.5")] {
        let cfg = parse(&format!("[light]\n{key} = {value}\n")).unwrap();
        let err = cfg.light.check().expect_err(&format!("{key} = {value} taken"));
        assert!(err.contains(&format!("light.{key}")), "{key} = {value}: {err}");
    }
}
