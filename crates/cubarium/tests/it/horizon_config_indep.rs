//! HORIZON-TESTS (independent pass, 2026-12-06): the horizon's settings through the game's
//! config, `[light] horizon`, `horizon_worlds`, `horizon_band_worlds`, `horizon_limb_worlds`,
//! `horizon_curve_worlds`, `horizon_deep_curve_worlds`, `horizon_flat_worlds` and
//! `camera_pitch_min_deg`. Requirement: the settings round-trip through the config and unknown
//! values are refused. Explicit values only; no default is pinned. (The renderer's refusal of
//! nonsense ranges is checked in cubarium-gpu's `core_tests::horizon_indep`.)

use cubarium::sink::gpu::voxel::horizon_of;
use cubarium::voxel::{LightConfig, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::horizon::{Horizon, LandEnd};

fn light(name: &str) -> String {
    format!(
        "[light]\nhorizon = \"{name}\"\nhorizon_worlds = 2.5\nhorizon_band_worlds = 0.75\nhorizon_limb_worlds = 0.2\n\
         horizon_curve_worlds = 3.0\nhorizon_deep_curve_worlds = 1.25\nhorizon_flat_worlds = 0.4\ncamera_pitch_min_deg = -7.5\n"
    )
}

/// Every land's end by its name, with explicit numbers, reads back as exactly that horizon for
/// the render core (each number on its own knob) and that lowest tilt; the `[light]` table
/// written out and read again is the same table.
///
/// Catches: a name the config spells differently from the option list or mapped to another
/// option; two knobs swapped on their way to the core (the radii, the band and the limb); a
/// field not written back.
#[test]
fn horizon_settings_round_trip_through_the_config() {
    for (name, end) in [
        ("today", LandEnd::Today),
        ("haze", LandEnd::Haze),
        ("curve", LandEnd::Curve),
        ("curve-deep", LandEnd::CurveDeep),
        ("curve-haze", LandEnd::CurveHaze),
    ] {
        let cfg: VoxelConfig = toml::from_str(&light(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let want = Horizon {
            end,
            distance_worlds: 2.5,
            band_worlds: 0.75,
            limb_worlds: 0.2,
            curve_worlds: 3.0,
            deep_curve_worlds: 1.25,
            flat_worlds: 0.4,
        };
        assert_eq!(horizon_of(&cfg.light), want, "{name}");
        assert_eq!(cfg.light.camera_pitch_min_deg, -7.5, "{name}");
        let written = toml::to_string(&cfg.light).expect("the light table writes");
        let back: LightConfig = toml::from_str(&written).unwrap_or_else(|e| panic!("{name}: {e}\n{written}"));
        assert_eq!(back, cfg.light, "{name}: written as\n{written}");
    }
}

/// An unknown land's end and an unknown horizon key are refused when the config is read.
///
/// Catches: an unknown name falling back to a default silently; a misspelt knob ignored.
#[test]
fn unknown_horizon_settings_are_refused() {
    for (what, file) in [
        ("an unknown land's end", light("curved")),
        ("a land's end in another case", light("Curve-Haze")),
        ("an unknown horizon key", "[light]\nhorizon_distance_worlds = 2.0\n".to_string()),
    ] {
        assert!(toml::from_str::<VoxelConfig>(&file).is_err(), "{what} was accepted:\n{file}");
    }
}
