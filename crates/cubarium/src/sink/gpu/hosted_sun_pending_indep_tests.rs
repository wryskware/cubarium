//! PIC-TESTS (independent pass): `Hosted::hardware_sun_pending` builds with and without the
//! `rtx` feature, and a renderer that has drawn nothing with a hardware sun owes none: without
//! the feature nothing is ever pending; with it, a renderer with no world has no frame to owe.
//! No GPU (no world is loaded).
use super::hosted_frame_tests::TestHost;
use super::*;

#[test]
fn a_renderer_with_no_hardware_sun_drawn_owes_none() {
    let root = crate::manifest_dir().join("../..");
    let host: TestHost = Hosted::new(HostedOptions {
        config: root.join("config/desktop/terrarium.toml"), root, screen: (64, 64), fps: 60.0, highlight_mix: 0.0,
    })
    .expect("a hosted renderer on the app's config")
    .into();
    assert!(!host.hardware_sun_pending(), "rtx {}: a sun pending with no world", cfg!(feature = "rtx"));
}
