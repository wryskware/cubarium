//! FSR-ON-TESTS (2026-12-13): `[light] fsr_reactive` as a config file states it. The
//! requirement: a fraction, 0..=1; a value outside it, or one that is not a number, is refused
//! when the config loads, with a message naming the key; a value inside it (the ends included)
//! reaches FSR's settings unchanged. No GPU.

use cubarium::voxel::{VoxelConfig, load_config};
use cubarium_gpu::wgpu_backend::render_core::CoreLook;
use cubarium_voxel::registry::SmoothResolve;

fn write(name: &str, text: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("fsr_on_indep");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

/// The reactive value FSR's settings carry for this config with FSR asked for.
fn reactive(cfg: &VoxelConfig) -> Option<f32> {
    let mut look = CoreLook::default();
    cfg.light.apply_smooth_resolve(&mut look, SmoothResolve::Fsr, cfg.light.fsr_motion, 0.125);
    look.fsr.map(|f| f.reactive)
}

#[test]
fn fsr_reactive_outside_0_to_1_or_not_a_number_is_refused_naming_the_key() {
    // Just past each end (both representable apart from the ends in f32), the infinities, NaN,
    // and values of other types.
    for (name, value) in [
        ("over", "1.01"), ("under", "-0.01"), ("inf", "inf"), ("minus-inf", "-inf"), ("nan", "nan"),
        ("text", "\"half\""), ("bool", "true"), ("list", "[0.5]"),
    ] {
        let file = format!("reactive-{name}.toml");
        let text = format!("[light]\nsmooth_resolve = \"fsr\"\nfsr_reactive = {value}\n");
        let err = match load_config(&write(&file, &text)) {
            Ok(cfg) => panic!("fsr_reactive = {value} loaded, reaching FSR as {:?}", reactive(&cfg)),
            Err(e) => format!("{e:#}"),
        };
        assert!(err.contains("fsr_reactive"), "fsr_reactive = {value}: refused without naming the key: {err}");
    }
}

#[test]
fn fsr_reactive_inside_0_to_1_reaches_fsr_unchanged() {
    // The ends, a value with no short binary form, and one near each end.
    for value in [0.0f32, 1.0, 0.37, 0.001, 0.999] {
        let file = format!("reactive-{value}.toml");
        let cfg = load_config(&write(&file, &format!("[light]\nfsr_reactive = {value:?}\n")))
            .unwrap_or_else(|e| panic!("fsr_reactive = {value:?}: {e:#}"));
        assert_eq!(cfg.light.fsr_reactive, value, "the config holds what it was given");
        assert_eq!(reactive(&cfg), Some(value), "fsr_reactive = {value:?} reaches FSR unchanged");
    }
    // Unset, the value is the one the change names (0.5), and the own resolve carries none.
    let cfg = load_config(&write("reactive-unset.toml", "[light]\n")).unwrap();
    assert_eq!(reactive(&cfg), Some(0.5));
    let mut look = CoreLook::default();
    cfg.light.apply_smooth_resolve(&mut look, SmoothResolve::Own, cfg.light.fsr_motion, 0.125);
    assert_eq!(look.fsr, None, "the own resolve carries no FSR settings");
}
