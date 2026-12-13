//! FAR-TESTS: `[render.meadow] cover_far_px` and `[light] fine_sun` through `load_config`, the
//! app's own loader, and `RenderConfig::apply_meadow`, the step that hands the meadow keys to
//! the free camera's look. Requirements: both switches are off by default (0 and `march`); a
//! set value reaches the look; a bad value (negative, NaN, infinite, an unknown sun mode) is
//! refused and never reaches the look.
use super::load_config;
use cubarium_gpu::wgpu_backend::render_core::CoreLook;
use cubarium_voxel::registry::FineSun;

/// A scratch folder of this test's own on the build drive (never /tmp), removed on drop.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = crate::manifest_dir()
            .join("../../target/test-scratch")
            .join(format!("far-looks-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn load(&self, text: &str) -> anyhow::Result<super::VoxelConfig> {
        let file = self.0.join("far.toml");
        std::fs::write(&file, text).unwrap();
        load_config(&file)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The look a loaded config hands the free camera, starting from the core's default look.
fn meadow_look(cfg: &super::VoxelConfig) -> anyhow::Result<CoreLook> {
    let mut look = CoreLook::default();
    cfg.render.apply_meadow(&mut look)?;
    Ok(look)
}

/// **The far cover's default reaches the look, the fine sun defaults to the hardware ray, and
/// a set value reaches the look.** An empty config and one with other meadow and light keys
/// load with the registry's default `cover_far_px` (on since 2026-12-13, Wrysk's pick; the
/// number is a tuned look and not pinned here) and `fine_sun` hardware (made the default after
/// FAR-LOOKS' pictures showed it draws the march's picture); the core's own default look keeps
/// the far cover off and the march. `cover_far_px = 4.5` and `fine_sun = "march"` (now the
/// non-default value) load as written and 4.5 reaches the look's meadow, and `cover_far_px = 0`
/// still turns the far cover off. Rejects a default that stops at the config, a key read under
/// another table, a value dropped between the config and the look, and an off that cannot be
/// asked for.
#[test]
fn the_switches_defaults_and_set_values_reach_the_look() {
    let dir = Scratch::new("defaults");
    assert_eq!(CoreLook::default().meadow.cover_far_px, 0.0, "the core's default look is off");
    assert_eq!(CoreLook::default().fine_sun, cubarium_gpu::wgpu_backend::render_core::FineSun::March);
    for text in ["", "[render.meadow]\nsheen = 0.5\n[light]\nsky_fade_s = 0.2\n"] {
        let cfg = dir.load(text).unwrap_or_else(|e| panic!("{text:?} loads: {e:#}"));
        let default_px = cubarium_voxel::registry::MeadowWindConfig::default().cover_far_px;
        assert!(default_px > 0.0, "the far cover is on by default");
        assert_eq!(cfg.render.meadow.cover_far_px, default_px, "{text:?}: cover_far_px takes the registry's default");
        assert_eq!(cfg.light.fine_sun, FineSun::Hardware, "{text:?}: fine_sun defaults to hardware");
        assert_eq!(meadow_look(&cfg).expect("the default meadow applies").meadow.cover_far_px, default_px,
            "the default reaches the look");
    }
    let off = dir.load("[render.meadow]\ncover_far_px = 0.0\n").expect("off loads");
    assert_eq!(meadow_look(&off).expect("off applies").meadow.cover_far_px, 0.0, "0 still turns the far cover off");
    let cfg = dir
        .load("[render.meadow]\ncover_far_px = 4.5\n[light]\nfine_sun = \"march\"\n")
        .expect("the set switches load");
    assert_eq!(cfg.render.meadow.cover_far_px, 4.5);
    assert_eq!(cfg.light.fine_sun, FineSun::March);
    assert_eq!(meadow_look(&cfg).expect("4.5 applies").meadow.cover_far_px, 4.5, "the value reaches the look");
}

/// **A bad value is refused and never reaches the look.** `cover_far_px` negative, NaN or
/// infinite: either the load or the meadow's apply fails, and the look the app keeps on that
/// failure (the default) is off. An unknown `fine_sun` mode, or one of another case, fails
/// the load. Rejects a negative or non-finite threshold passed to the shader (where an
/// infinite one makes the blend's edges equal: undefined weights) and a mode that falls back
/// silently.
#[test]
fn bad_switch_values_are_refused_before_the_look() {
    let dir = Scratch::new("bad");
    for bad in ["-1.0", "nan", "inf", "-inf"] {
        let text = format!("[render.meadow]\ncover_far_px = {bad}\n");
        let applied = dir.load(&text).and_then(|cfg| meadow_look(&cfg));
        assert!(applied.is_err(), "cover_far_px = {bad} was taken: {:?}", applied.map(|l| l.meadow.cover_far_px));
    }
    for bad in ["\"raster\"", "\"Hardware\"", "\"\"", "1"] {
        let text = format!("[light]\nfine_sun = {bad}\n");
        assert!(dir.load(&text).is_err(), "fine_sun = {bad} loaded");
    }
}
