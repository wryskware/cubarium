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
