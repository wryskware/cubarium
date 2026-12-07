//! HORIZON-TESTS (independent pass, 2026-12-06): the horizon's settings through the game's
//! config, `[light] horizon`, `horizon_distance_m`, `horizon_band_m`, `horizon_limb_m`,
//! `horizon_curve_m`, `horizon_deep_curve_m`, `horizon_flat_m` and
//! `camera_pitch_min_deg`. Requirement: the settings round-trip through the config and unknown
//! values are refused. Explicit values only; no default is pinned. (The renderer's refusal of
//! nonsense ranges is checked in cubarium-gpu's `core_tests::horizon_indep`.)

use cubarium::sink::gpu::voxel::horizon_of;
use cubarium::voxel::{LightConfig, VoxelConfig};
use cubarium_gpu::wgpu_backend::render_core::horizon::{Horizon, LandEnd};

fn light(name: &str) -> String {
    format!(
        "[light]\nhorizon = \"{name}\"\nhorizon_distance_m = 2.5\nhorizon_band_m = 0.75\nhorizon_limb_m = 0.2\n\
         horizon_curve_m = 3.0\nhorizon_deep_curve_m = 1.25\nhorizon_flat_m = 0.4\ncamera_pitch_min_deg = -7.5\n"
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
        // VIEW-DISTANCE: the knobs are metres; on 0.5 m voxels each is twice its value in voxels.
        let want = Horizon {
            end,
            distance_vox: 5.0,
            band_vox: 1.5,
            limb_vox: 0.4,
            curve_vox: 6.0,
            deep_curve_vox: 2.5,
            flat_vox: 0.8,
        };
        assert_eq!(horizon_of(&cfg.light, 0.5), want, "{name}");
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
