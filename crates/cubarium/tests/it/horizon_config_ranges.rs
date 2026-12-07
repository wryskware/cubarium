//! HORIZON: a config whose fade is wider than its draw distance fails to load, naming both
//! keys and their values; the defaults and a fade inside the distance load. A fade wider
//! than the distance would start behind the eye, so the land would fade from the eye outward.

use cubarium::voxel::{VoxelConfig, load_config};

fn write(name: &str, text: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("horizon_config_ranges");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn a_fade_wider_than_the_draw_distance_fails_to_load() {
    for (name, end, key, value) in [
        ("haze.toml", "haze", "horizon_band_m", "2"),
        ("limb.toml", "curve-haze", "horizon_limb_m", "1.5"),
    ] {
        let path = write(name, &format!("[light]\nhorizon = \"{end}\"\nhorizon_distance_m = 1.0\n{key} = {value}\n"));
        let err = format!("{:#}", load_config(&path).expect_err(name));
        for want in [format!("light.{key}` = {value}"), "light.horizon_distance_m` = 1".to_string()] {
            assert!(err.contains(&want), "{name}: the message misses {want:?}: {err}");
        }
    }
}

#[test]
fn defaults_and_fades_inside_the_distance_load() {
    VoxelConfig::default().light.horizon_config().check().expect("the defaults");
    for (name, text) in [
        ("empty.toml", "".to_string()),
        ("haze-ok.toml", "[light]\nhorizon = \"haze\"\nhorizon_distance_m = 1.0\nhorizon_band_m = 1.0\n".to_string()),
        // `curve` has no fade: a wide band it does not use is no error.
        ("curve-ok.toml", "[light]\nhorizon = \"curve\"\nhorizon_distance_m = 0.5\nhorizon_band_m = 2.0\n".to_string()),
    ] {
        load_config(&write(name, &text)).unwrap_or_else(|e| panic!("{name}: {e:#}"));
    }
}

/// VIEW-DISTANCE: the view is set in metres; a config naming one of the old map-width keys is
/// refused, the message naming the key (no legacy reading of them).
#[test]
fn the_old_map_width_keys_are_refused_by_name() {
    for key in ["horizon_worlds", "horizon_band_worlds", "horizon_limb_worlds", "horizon_curve_worlds",
        "horizon_deep_curve_worlds", "horizon_flat_worlds"] {
        let path = write(&format!("old-{key}.toml"), &format!("[light]\n{key} = 1.5\n"));
        let err = format!("{:#}", load_config(&path).expect_err(key));
        assert!(err.contains(key), "{key}: the message does not name it: {err}");
    }
}
