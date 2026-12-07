//! CLOUD-VOXELS: the cloud cells' settings through the config: they reach the renderer, round
//! trip, and a value out of range is refused with its key named.

#[test]
fn cloud_cell_settings_reach_the_renderer_and_bad_ones_are_refused_by_name() {
    let dir = std::env::temp_dir().join(format!("cloud-voxels-config-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("clouds.toml");
    let load = |text: &str| {
        std::fs::write(&file, text).unwrap();
        crate::voxel::load_config(&file)
    };
    let cfg = load("[render]\nclouds = \"blocky\"\nclouds_cell = 4.0\nclouds_opacity = 0.2\nclouds_glow = 0.5\nclouds_glow_reach = 12.0\n").expect("the settings load");
    let drawn = crate::sink::gpu::voxel::clouds_of(&cfg.render);
    assert_eq!((drawn.cell, drawn.opacity, drawn.glow, drawn.glow_reach), (4.0, 0.2, 0.5, 12.0));
    let written = toml::to_string(&cfg).expect("the config writes as TOML");
    assert_eq!(load(&written).expect("the written config loads").render, cfg.render);
    for (bad, key) in [("clouds_opacity = 1.5", "clouds_opacity"), ("clouds_glow = -0.5", "clouds_glow"), ("clouds_glow_reach = -1.0", "clouds_glow_reach"), ("clouds_cell = 0.0", "clouds_cell"), ("clouds = \"soft\"", "clouds")] {
        let err = format!("{:#}", load(&format!("[render]\n{bad}\n")).expect_err(bad));
        assert!(err.contains(key), "{bad}: the error does not name {key}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// CLOUD-VOXELS-TESTS (independent pass), requirement 9: the slab's thickness reaches the
/// renderer and round-trips; a thickness of zero, below zero or not a number is refused naming
/// its key, and so are the other cloud cell settings out of range on the side the first test
/// does not try (opacity below 0, glow above 1, a cell below 0, a reach that is not a number).
#[test]
fn cloud_thickness_round_trips_and_every_out_of_range_cell_setting_is_refused_by_name() {
    // Scratch beside the build, not in /tmp.
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/test-scratch")
        .join(format!("cloud-voxels-indep-config-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("clouds.toml");
    let load = |text: &str| {
        std::fs::write(&file, text).unwrap();
        crate::voxel::load_config(&file)
    };
    let cfg = load("[render]\nclouds = \"blocky\"\nclouds_thickness = 16.0\nclouds_cell = 4.0\n").expect("the settings load");
    let drawn = crate::sink::gpu::voxel::clouds_of(&cfg.render);
    assert_eq!((drawn.thickness, drawn.cell), (16.0, 4.0));
    let written = toml::to_string(&cfg).expect("the config writes as TOML");
    let again = load(&written).expect("the written config loads");
    assert_eq!(crate::sink::gpu::voxel::clouds_of(&again.render), drawn, "the written config draws the same clouds");
    for (bad, key) in [
        ("clouds_thickness = 0.0", "clouds_thickness"),
        ("clouds_thickness = -8.0", "clouds_thickness"),
        ("clouds_thickness = nan", "clouds_thickness"),
        ("clouds_opacity = -0.1", "clouds_opacity"),
        ("clouds_glow = 1.5", "clouds_glow"),
        ("clouds_cell = -4.0", "clouds_cell"),
        ("clouds_glow_reach = nan", "clouds_glow_reach"),
    ] {
        let err = format!("{:#}", load(&format!("[render]\n{bad}\n")).expect_err(bad));
        assert!(err.contains(key), "{bad}: the error does not name {key}: {err}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// VIEW-DISTANCE (Wrysk, 2026-12-07: you see a fixed distance before the haze is full, the
/// clouds included): the clouds keep no reach of their own. A config still naming the old
/// `clouds_reach` (map widths) is refused, and the error names it; nothing reads it as
/// something else.
#[test]
fn the_old_clouds_reach_setting_is_refused_by_name() {
    let dir = std::env::temp_dir().join(format!("cloud-reach-gone-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("clouds.toml");
    for value in ["1.5", "0.0", "2.5"] {
        std::fs::write(&file, format!("[render]\nclouds = \"blocky\"\nclouds_reach = {value}\n")).unwrap();
        let err = format!("{:#}", crate::voxel::load_config(&file).expect_err("clouds_reach is no setting"));
        assert!(err.contains("clouds_reach"), "the error does not name clouds_reach: {err}");
    }
    std::fs::write(&file, "[render]\nclouds = \"blocky\"\n").unwrap();
    crate::voxel::load_config(&file).expect("the same config without it loads");
    let _ = std::fs::remove_dir_all(&dir);
}
