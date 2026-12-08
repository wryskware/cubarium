//! REAL-LIGHT-TESTS: `[light] model` and the real light's knobs through `load_config`, the
//! app's own loader, to what the renderer takes (`real_light`), checked independently:
//! - no `model` key means the real light (Wrysk, 2026-12-08: real is the default);
//!   `"lean"` still selects the old light; anything else is refused;
//! - the winter lever and the exposure's share reach the renderer as they behave
//!   (lever 0: physics alone; `exposure_adapt = 0`: a fixed exposure);
//! - a lever outside 0..1 and an exposure range upside down are refused at load.
use super::{load_config, LightModelConfig};
use crate::sink::gpu::voxel::real_light;
use cubarium_gpu::weather::real_light::{exposure_target, winter_amount};
use cubarium_gpu::weather::LightModel;

/// A scratch folder of this test's own on the build drive (never /tmp), removed on drop.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = crate::manifest_dir()
            .join("../../target/test-scratch")
            .join(format!("real-light-indep-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
    fn load(&self, text: &str) -> anyhow::Result<super::VoxelConfig> {
        let file = self.0.join("light.toml");
        std::fs::write(&file, text).unwrap();
        load_config(&file)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn no_model_key_is_the_real_light_and_lean_still_selects_the_old_one() {
    let dir = Scratch::new("model");
    for text in ["", "[light]\n", "[light]\nnight_ambient = 0.5\n"] {
        let cfg = dir.load(text).expect("a config without a model loads");
        assert_eq!(cfg.light.model, LightModelConfig::Real, "{text:?}");
        assert_eq!(real_light(&cfg.light).model, LightModel::Real, "{text:?}");
    }
    let lean = dir.load("[light]\nmodel = \"lean\"\n").expect("lean loads");
    assert_eq!(real_light(&lean.light).model, LightModel::Lean);
    let real = dir.load("[light]\nmodel = \"real\"\n").expect("real loads");
    assert_eq!(real_light(&real.light).model, LightModel::Real);
    assert!(dir.load("[light]\nmodel = \"bright\"\n").is_err(), "an unknown model is refused");
}

#[test]
fn the_winter_lever_and_the_exposure_share_reach_the_renderer_as_they_behave() {
    let dir = Scratch::new("knobs");
    let cfg = dir
        .load(
            "[light]\nwinter_tint = 0.5\nwinter_span_deg = 10.0\nexposure_adapt = 0.0\n\
             exposure_min = 0.5\nexposure_max = 2.0\n",
        )
        .expect("the knobs load");
    let r = real_light(&cfg.light);
    // Half the lever at full midwinter (noon 10 deg under the mean 70), half that at 65.
    assert!((winter_amount(&r, 60f32.to_radians()) - 0.5).abs() < 1e-5);
    assert!((winter_amount(&r, 65f32.to_radians()) - 0.25).abs() < 1e-5);
    assert_eq!(winter_amount(&r, 75f32.to_radians()), 0.0, "summer");
    // A fixed exposure: the same whatever the light on open ground, inside the range.
    let e = exposure_target(&r, 1.0);
    assert!((0.5..=2.0).contains(&e), "{e}");
    for open in [1e-3, 0.05, 0.3, 3.0, 40.0] {
        assert_eq!(exposure_target(&r, open), e, "open {open}");
    }

    let off = dir.load("[light]\nwinter_tint = 0.0\n").expect("lever 0 loads");
    let r = real_light(&off.light);
    for noon in [70.0f32, 55.0, 40.0, 10.0] {
        assert_eq!(winter_amount(&r, noon.to_radians()), 0.0, "lever 0 at noon {noon}");
    }
}

#[test]
fn a_lever_outside_zero_to_one_and_an_upside_down_exposure_range_are_refused() {
    let dir = Scratch::new("refuse");
    assert!(dir.load("[light]\nwinter_tint = 1.5\n").is_err(), "lever 1.5 loaded");
    assert!(dir.load("[light]\nwinter_tint = -0.1\n").is_err(), "lever -0.1 loaded");
    assert!(
        dir.load("[light]\nexposure_min = 2.0\nexposure_max = 1.0\n").is_err(),
        "an exposure range upside down loaded"
    );
}
