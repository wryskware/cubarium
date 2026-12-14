//! FSR-PORT-TESTS (2026-12-13): `[light] smooth_resolve` and `[light] fsr_sharpness` as a
//! config states them. The requirement: `smooth_resolve` is "own" or "fsr", "own" unless set,
//! and anything else is refused with a message; `fsr_sharpness` is a fraction (0..=1), and a
//! value outside it is refused when the config loads or clamped before it reaches FSR. With
//! the switch at "own" nothing of FSR's reaches the look, whatever the sharpness says.

use cubarium::voxel::{VoxelConfig, load_config};
use cubarium_gpu::wgpu_backend::render_core::CoreLook;
use cubarium_voxel::registry::SmoothResolve;

fn write(name: &str, text: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("fsr_config_indep");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn smooth_resolve_is_fsr_unless_set_and_refuses_anything_but_own_or_fsr() {
    // The default is FSR since the owner's pick of 2026-12-13 (it was the own resolve during the trial).
    assert_eq!(VoxelConfig::default().light.smooth_resolve, SmoothResolve::Fsr);
    for (name, text, want) in [
        ("unset.toml", "[light]\n", SmoothResolve::Fsr),
        ("own.toml", "[light]\nsmooth_resolve = \"own\"\n", SmoothResolve::Own),
        ("fsr.toml", "[light]\nsmooth_resolve = \"fsr\"\n", SmoothResolve::Fsr),
    ] {
        let cfg = load_config(&write(name, text)).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        assert_eq!(cfg.light.smooth_resolve, want, "{name}");
    }
    for (name, value, named) in [("fast.toml", "\"fast\"", "fast"), ("number.toml", "1", "1")] {
        let err = format!("{:#}", load_config(&write(name, &format!("[light]\nsmooth_resolve = {value}\n"))).expect_err(name));
        assert!(err.contains("smooth_resolve") || err.contains(named),
            "{name}: the message names neither the key nor the value given: {err}");
        if named == "fast" {
            assert!(err.contains("own") && err.contains("fsr"), "{name}: the message does not name the choices: {err}");
        }
    }
}

#[test]
fn fsr_sharpness_outside_0_to_1_is_refused_or_reaches_fsr_inside_it() {
    let fsr = |cfg: &VoxelConfig, resolve| {
        let mut look = CoreLook::default();
        // PLANT-MV: the config's own motion mode; these tests read the resolve and the sharpness only.
        cfg.light.apply_smooth_resolve(&mut look, resolve, cfg.light.fsr_motion, 0.125);
        look.fsr
    };
    // Inside the range it reaches FSR as written; at "own" nothing of FSR's reaches the look.
    let cfg = load_config(&write("inside.toml", "[light]\nsmooth_resolve = \"fsr\"\nfsr_sharpness = 0.4\n")).unwrap();
    assert_eq!(fsr(&cfg, SmoothResolve::Fsr).map(|f| (f.sharpness, f.meters_per_voxel)), Some((0.4, 0.125)));
    assert_eq!(fsr(&cfg, SmoothResolve::Own), None);
    for value in ["1.5", "-0.25", "inf", "nan"] {
        let name = format!("sharpness-{}.toml", value.trim_start_matches('-'));
        match load_config(&write(&name, &format!("[light]\nsmooth_resolve = \"fsr\"\nfsr_sharpness = {value}\n"))) {
            Err(e) => {
                let err = format!("{e:#}");
                assert!(err.contains("fsr_sharpness"), "{value}: refused without naming the key: {err}");
            }
            Ok(cfg) => {
                let s = fsr(&cfg, SmoothResolve::Fsr).expect("the switch is on").sharpness;
                assert!((0.0..=1.0).contains(&s), "fsr_sharpness = {value} loads and reaches FSR as {s}");
                assert_eq!(fsr(&cfg, SmoothResolve::Own), None, "{value}");
            }
        }
    }
}
