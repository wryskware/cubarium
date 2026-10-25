//! WATER-V2B independent tests (wv2b-tests): `[water]` as the app's config file reads it.
//! Spec (Wrysk 10-25): `look = "weather"` is the free camera's default; "today", "calm",
//! "lake" and "lively" stay selectable; the weather's breakpoints and gains are knobs.
use cubarium_gpu::wgpu_backend::render_core::CoreLook;
use cubarium_gpu::wgpu_backend::render_core::screen_water::ScreenWater;

use super::{VoxelConfig, WaterLook};

fn parse(text: &str) -> anyhow::Result<VoxelConfig> {
    Ok(toml::Value::Table(text.parse::<toml::Table>()?).try_into()?)
}

/// A config that has a `[water]` section but never names a look (only tunes the weather or
/// the anchors) still gets the weather, as does the built-in default config. Catches a
/// default that only holds for an absent section, or a `Default` that disagrees with serde's.
#[test]
fn naming_no_look_still_follows_the_weather() {
    assert_eq!(VoxelConfig::default().water.look, WaterLook::Weather);
    for text in ["[water]\n", "[water.weather]\nwind_ease_s = 3.0\n", "[water.tune]\nclarity = 2.5\n"] {
        let cfg = parse(text).unwrap();
        assert_eq!(cfg.water.look, WaterLook::Weather, "{text:?}");
        let mut look = CoreLook::default();
        cfg.water.apply(&mut look).unwrap();
        assert!(look.water_weather.is_some(), "{text:?}: the free camera would draw today's water");
    }
}

/// Every `[water.weather]` knob reaches the mapping the renderer eases with, under its own
/// name (distinct values, so a swapped or dropped field shows).
#[test]
fn every_weather_knob_reaches_the_mapping() {
    let cfg = parse(
        "[water.weather]\nwind_calm = 0.25\nwind_lake = 0.75\nwind_lively = 1.5\nwind_gain = 1.25\n\
         wind_ease_s = 0.5\nrain_ease_s = 4.5\nrain_roughness = 0.125\nring_gain = 1.75\n",
    )
    .unwrap();
    let mut look = CoreLook::default();
    cfg.water.apply(&mut look).unwrap();
    let k = look.water_weather.unwrap().inputs;
    assert_eq!(
        [k.wind_calm, k.wind_lake, k.wind_lively, k.wind_gain, k.wind_ease_s, k.rain_ease_s, k.rain_roughness, k.ring_gain],
        [0.25, 0.75, 1.5, 1.25, 0.5, 4.5, 0.125, 1.75]
    );
}

/// Picking a fixed preset or today's water turns the weather off, even on a look that had
/// it: the weather mapping takes precedence in the renderer, so a leftover one would hide
/// the pick. Today's water also clears the screen preset.
#[test]
fn a_fixed_or_today_pick_turns_the_weather_off() {
    let mut weather_look = CoreLook::default();
    parse("").unwrap().water.apply(&mut weather_look).unwrap();
    assert!(weather_look.water_weather.is_some());
    for (name, want) in [("today", None), ("calm", Some(ScreenWater::calm())), ("lake", Some(ScreenWater::lake())), ("lively", Some(ScreenWater::lively()))] {
        let mut look = weather_look;
        parse(&format!("[water]\nlook = \"{name}\"\n")).unwrap().water.apply(&mut look).unwrap();
        assert!(look.water_weather.is_none(), "{name}: weather left on");
        assert_eq!(look.water_screen, want, "{name}");
    }
}
