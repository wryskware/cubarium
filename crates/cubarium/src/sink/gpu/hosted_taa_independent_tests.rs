//! TAA-TESTS (2026-12-01): the image filter's switch reaches the hosted free camera from the
//! presentation config (IMAGE-AA: `light.image_aa`, 0 off, 1 FXAA, 2 SMAA luma edges, 3 SMAA
//! surface edges, any other value off; the registry row). A child of `hosted_frame_tests`
//! (its `TestHost`); no world is needed, only the free camera's look as the host builds it
//! from the config file it was given.
#![forbid(unsafe_code)]

use super::*;
use cubarium_gpu::wgpu_backend::render_core::image_aa::ImageAa;

/// A hosted renderer on the small lit config of `host`, with `light` lines appended.
fn host_with_light(name: &str, light: &str) -> TestHost {
    let dir = std::env::temp_dir().join(format!("cubarium-taa-tests-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("still.toml");
    std::fs::write(
        &config,
        format!("tilt_degrees = 30.0\npx_per_voxel = 4\nlighting = \"lit\"\ntextures = false\nvine_tiles = false\n\n[light]\nsky_fade_s = 0.0\nvolumetric = false\nantialiasing = 'four_samples'\n{light}\n"),
    )
    .unwrap();
    let root = crate::manifest_dir().join("../..");
    let host = Hosted::new(HostedOptions { config, root, screen: (96, 64), fps: 120.0, highlight_mix: 0.4 });
    let _ = std::fs::remove_dir_all(&dir);
    TestHost::from(host.expect("a hosted renderer"))
}

/// **`light.image_aa` in the config is the free camera's filter; unset it is off**, and the
/// development resolve switched on keeps it (both switches are independent).
#[test]
fn light_image_aa_in_the_config_reaches_the_free_cameras_look() {
    let _queues = preview_queues();
    if crate::sink::gpu::open_device().is_err() {
        eprintln!("skipped: no GPU device");
        return;
    }
    for (line, want) in [
        ("", ImageAa::Off),
        ("image_aa = 0", ImageAa::Off),
        ("image_aa = 1", ImageAa::Fxaa),
        ("image_aa = 2", ImageAa::Smaa),
        ("image_aa = 3", ImageAa::SmaaSurface),
    ] {
        let host = host_with_light("image-aa", line);
        host.set_free(true);
        let look = host.free_look().expect("the free camera on");
        assert!(look.temporal.is_none());
        assert_eq!(look.image_aa, want, "config `{line}`");
        host.free_enable_temporal();
        let look = host.free_look().expect("the free camera on");
        assert!(look.temporal.is_some(), "the development resolve switched on");
        assert_eq!(look.image_aa, want, "config `{line}` with the resolve on");
    }
}
