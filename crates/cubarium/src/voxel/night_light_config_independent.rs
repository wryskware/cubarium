//! NIGHT-LIGHT-TESTS: `[light] night_direct`, `night_direct_colour` and `night_ambient`
//! through `load_config`, the app's own loader, checked independently: the settings
//! round-trip through a written config, and out-of-range values (a negative share, NaN, a
//! colour channel outside 0-255) are refused when the file is loaded, not taken quietly.
use super::load_config;
use crate::sink::gpu::voxel::night_light;

/// A scratch folder of this test's own on the build drive (never /tmp), removed on drop.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        let dir = crate::manifest_dir()
            .join("../../target/test-scratch")
            .join(format!("night-light-{tag}-{}", std::process::id()));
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

/// Requirement 7: set values load as written, reach the renderer, and the `[light]` table
/// written back out loads to the same settings (the colour's absence too).
#[test]
fn the_night_settings_round_trip_through_a_written_config() {
    let dir = Scratch::new("round-trip");
    let cfg = dir
        .load("[light]\nnight_direct = 0.125\nnight_direct_colour = [10, 200, 30]\nnight_ambient = 0.0625\n")
        .expect("the night keys load");
    assert_eq!(
        (cfg.light.night_direct, cfg.light.night_direct_colour, cfg.light.night_ambient),
        (0.125, Some([10, 200, 30]), 0.0625)
    );
    let n = night_light(&cfg.light);
    assert_eq!((n.direct, n.ambient), (0.125, 0.0625));
    let c = n.colour.expect("the colour reaches the renderer");
    // sRGB 10 < 200 and 30 < 200: linear keeps the order, green the largest, all in 0..1.
    assert!(c[1] > c[2] && c[2] > c[0] && c[0] > 0.0 && c[1] < 1.0, "{c:?}");

    let text = toml::to_string(&cfg.light).expect("[light] writes as TOML");
    let back = dir.load(&format!("[light]\n{text}")).expect("the written [light] loads");
    assert_eq!(back.light, cfg.light);

    let mut none = cfg.light;
    none.night_direct_colour = None;
    let text = toml::to_string(&none).expect("[light] writes as TOML");
    let back = dir.load(&format!("[light]\n{text}")).expect("the written [light] loads");
    assert_eq!(back.light.night_direct_colour, None);
    assert_eq!(back.light, none);
}

/// Requirement 7: out-of-range values are refused at load. Every case is tried and the ones
/// taken are listed together, so one run names them all.
#[test]
fn out_of_range_night_values_are_refused_at_load() {
    let dir = Scratch::new("refused");
    let cases = [
        "night_direct = -0.1",
        "night_ambient = -0.5",
        "night_direct = nan",
        "night_ambient = nan",
        "night_direct_colour = [256, 0, 0]",
        "night_direct_colour = [0, -1, 0]",
        "night_direct_colour = [0.5, 0, 0]",
        "night_direct_colour = [1, 2]",
    ];
    let taken: Vec<String> = cases
        .iter()
        .filter_map(|line| {
            dir.load(&format!("[light]\n{line}\n")).ok().map(|cfg| {
                let n = night_light(&cfg.light);
                format!("`{line}` (drawn as direct {}, ambient {})", n.direct, n.ambient)
            })
        })
        .collect();
    assert!(taken.is_empty(), "out-of-range [light] values were taken at load: {taken:?}");
    // The in-range edges load.
    for line in ["night_direct = 0.0", "night_ambient = 0.0", "night_direct_colour = [0, 255, 0]"] {
        dir.load(&format!("[light]\n{line}\n")).unwrap_or_else(|e| panic!("`{line}` refused: {e:#}"));
    }
}
