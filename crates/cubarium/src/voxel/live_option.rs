//! **DEV-ROWS: one presentation option set by its config name** (the app's dev panel, Wrysk
//! 2026-12-05: flip the renderer's hidden options and watch the picture change). A key is the
//! option's dotted path in the presentation config (`render.rock_look`, `light.horizon`,
//! `render.meadow.strength_lively`, `vine_tiles`); only keys the config already has are
//! accepted, and the value is checked as the file's would be (its type, its names, the
//! registry rows of the groups the free camera applies). [`set`] gives the config with the
//! one value changed; [`reach`] says whether the hosted renderer can take it between
//! pictures or only when it starts again. The values set this run are kept process-wide
//! ([`remember`]) and laid over the config file by every renderer started afterwards
//! ([`overlay`]), as if the file said so.

use super::VoxelConfig;
use anyhow::{Context, Result, anyhow, bail};
use std::sync::Mutex;

/// Where a changed option reaches the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Bare rock (`render.rock_look`, `render.rock_strata`, `render.rock.*`): the free
    /// camera's look, from the next picture.
    Rock,
    /// The painted meadow's wind and sheen (`render.meadow.*` but `cover_looks`): the free
    /// camera's look, from the next picture.
    Meadow,
    /// Where a torus's land ends (`light.horizon*`): the free camera's look and the
    /// renderer's numbers, from the next picture.
    Horizon,
    /// The torus distance haze (`light.torus_haze_*`): the render core's haze, from the
    /// next picture.
    Haze,
    /// HDR-OUTPUT (`light.hdr_output`, `light.hdr_paper_white_nits`, `light.hdr_peak_nits`):
    /// the free camera's output format and HDR tone step, from the next picture.
    Hdr,
    /// The drone's sensor view (`sensor.*`): from the next picture.
    Sensor,
    /// Anything else: read when a renderer starts (the next world loaded, or the app
    /// started again).
    Restart,
}

/// Where `key`'s change reaches the picture (the key is not checked here: [`set`] does).
pub fn reach(key: &str) -> Reach {
    let under = |prefix: &str| key == prefix || key.starts_with(&format!("{prefix}."));
    if key == "render.rock_look" || key == "render.rock_strata" || under("render.rock") {
        Reach::Rock
    } else if under("render.meadow") && key != "render.meadow.cover_looks" && key != "render.meadow.cover_drape" {
        Reach::Meadow
    } else if key.starts_with("light.horizon") {
        Reach::Horizon
    } else if key.starts_with("light.torus_haze_") {
        Reach::Haze
    } else if key == "light.hdr_output" || key == "light.hdr_paper_white_nits" || key == "light.hdr_peak_nits" {
        Reach::Hdr
    } else if under("sensor") {
        Reach::Sensor
    } else {
        Reach::Restart
    }
}

/// The presentation half of `cfg` as the file's table (the simulation's keys left out).
fn table_of(cfg: &VoxelConfig) -> Result<toml::Table> {
    struct Picture<'a>(&'a VoxelConfig);
    impl serde::Serialize for Picture<'_> {
        fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
            VoxelConfig::serialize(self.0, s)
        }
    }
    toml::Table::try_from(Picture(cfg)).context("the presentation config as a table")
}

/// The value at dotted `key` in `table`, if the config has it.
fn lookup<'a>(table: &'a toml::Table, key: &str) -> Option<&'a toml::Value> {
    let mut parts = key.split('.');
    let mut at = table.get(parts.next()?)?;
    for part in parts {
        at = at.as_table()?.get(part)?;
    }
    Some(at)
}

/// Option `key`'s value in `cfg` (`None`: the config has no such option).
pub fn get(cfg: &VoxelConfig, key: &str) -> Option<toml::Value> {
    lookup(&table_of(cfg).ok()?, key).filter(|v| !v.is_table()).cloned()
}

/// `cfg` with option `key` set to `value`, checked as the file's would be. Refused: a key
/// the config does not have (or a whole table), a value of the wrong type or an unknown
/// name, and numbers outside the registry rows of the groups the free camera applies.
pub fn set(cfg: &VoxelConfig, key: &str, value: toml::Value) -> Result<VoxelConfig> {
    let mut table = table_of(cfg)?;
    let old = lookup(&table, key).ok_or_else(|| anyhow!("the presentation config has no option {key:?}"))?;
    if old.is_table() {
        bail!("{key:?} is a table, not one option");
    }
    // A whole number where the file holds a decimal one (a slider's 1 for 1.0).
    let value = match (old, value) {
        (toml::Value::Float(_), toml::Value::Integer(i)) => toml::Value::Float(i as f64),
        (_, v) => v,
    };
    let (path, last) = match key.rsplit_once('.') {
        Some((path, last)) => (Some(path), last),
        None => (None, key),
    };
    let mut at = &mut table;
    for part in path.into_iter().flat_map(|p| p.split('.')) {
        at = at.get_mut(part).and_then(toml::Value::as_table_mut).ok_or_else(|| anyhow!("no table {part:?} in {key:?}"))?;
    }
    at.insert(last.to_string(), value);
    let mut out = VoxelConfig::deserialize(toml::Value::Table(table)).map_err(|e| anyhow!("{key}: {e}"))?;
    out.plan.validate().map_err(anyhow::Error::msg)?;
    out.light.horizon_config().check().map_err(anyhow::Error::msg).context("[light]'s horizon")?;
    match reach(key) {
        Reach::Rock => { out.render.rock_draw()?; }
        Reach::Meadow => out.render.apply_meadow(&mut Default::default())?,
        Reach::Sensor => out.sensor.validate()?,
        _ => {}
    }
    out.sim = cfg.sim.clone();
    Ok(out)
}

/// The options set this run, in order, each key once (its latest value).
static SET: Mutex<Vec<(String, toml::Value)>> = Mutex::new(Vec::new());

/// Keep `key = value` for every renderer started from now on ([`overlay`]).
pub fn remember(key: &str, value: toml::Value) {
    if let Ok(mut set) = SET.lock() {
        set.retain(|(k, _)| k != key);
        set.push((key.to_string(), value));
    }
}

/// `cfg` with every option [`remember`]ed this run laid over it (one that no longer fits is
/// said and left out).
pub fn overlay(cfg: VoxelConfig) -> VoxelConfig {
    let set = SET.lock().map(|s| s.clone()).unwrap_or_default();
    set.into_iter().fold(cfg, |cfg, (key, value)| match self::set(&cfg, &key, value) {
        Ok(next) => next,
        Err(e) => {
            eprintln!("cubarium: the dev panel's {key}: {e:#}; the config file's value kept");
            cfg
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_gpu::wgpu_backend::render_core::rock_look::{RockLook, RockStrata};
    use toml::Value;

    #[test]
    fn setting_an_option_to_its_own_value_changes_nothing() {
        // The defaults, and the app's own config file (every table it fills).
        let app = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/desktop/terrarium.toml");
        for cfg in [VoxelConfig::default(), crate::voxel::load_config(&app).unwrap()] {
            for key in ["render.rock_look", "render.rock_strata", "render.rock.cap", "render.meadow.sheen",
                "light.horizon", "light.torus_haze_enabled", "light.torus_haze_start_worlds", "drape.cords",
                "render.meadow.cover_looks"] {
                let v = get(&cfg, key).unwrap_or_else(|| panic!("{key} is an option"));
                assert_eq!(set(&cfg, key, v).unwrap(), cfg, "{key}");
            }
        }
    }

    #[test]
    fn a_set_option_reads_back_and_nothing_else_changes() {
        let cfg = VoxelConfig::default();
        let out = set(&cfg, "render.rock_look", Value::String("slate".into())).unwrap();
        assert_eq!(out.render.rock_look, RockLook::Slate);
        assert_eq!(get(&out, "render.rock_look"), Some(Value::String("slate".into())));
        let mut back = out.clone();
        back.render.rock_look = cfg.render.rock_look;
        assert_eq!(back, cfg);
        let out = set(&cfg, "render.rock_strata", Value::String("veins".into())).unwrap();
        assert_eq!(out.render.rock_strata, RockStrata::Veins);
        let out = set(&cfg, "vine_tiles", Value::Boolean(!cfg.vine_tiles)).unwrap();
        assert_eq!(out.vine_tiles, !cfg.vine_tiles);
    }

    #[test]
    fn a_whole_number_sets_a_decimal_option() {
        let out = set(&VoxelConfig::default(), "render.meadow.strength_lively", Value::Integer(3)).unwrap();
        assert_eq!(out.render.meadow.strength_lively, 3.0);
    }

    #[test]
    fn unknown_keys_wrong_types_unknown_names_and_out_of_range_numbers_are_refused() {
        let cfg = VoxelConfig::default();
        assert!(set(&cfg, "render.no_such_option", Value::Boolean(true)).is_err());
        assert!(set(&cfg, "render", Value::Boolean(true)).is_err(), "a whole table");
        assert!(set(&cfg, "render.rock", Value::Float(0.5)).is_err(), "a whole table");
        assert!(set(&cfg, "vine_tiles", Value::String("yes".into())).is_err());
        assert!(set(&cfg, "render.rock_look", Value::String("marble".into())).is_err());
        assert!(set(&cfg, "render.rock.cap", Value::Float(1.5)).is_err(), "a fraction over 1");
        assert!(set(&cfg, "render.meadow.sheen", Value::Float(-1.0)).is_err(), "a negative strength");
        assert!(get(&cfg, "render.no_such_option").is_none());
        assert!(get(&cfg, "render").is_none(), "a table is no option");
    }

    #[test]
    fn the_simulation_half_is_kept() {
        let mut cfg = VoxelConfig::default();
        cfg.sim.world.width = 77;
        let out = set(&cfg, "light.horizon", Value::String("curve".into())).unwrap();
        assert_eq!(out.sim, cfg.sim);
    }

    #[test]
    fn remembered_options_lie_over_a_later_config_and_a_misfit_is_left_out() {
        remember("render.rock_look", Value::String("rose".into()));
        remember("render.rock_look", Value::String("strata".into()));
        remember("render.meadow.sheen", Value::Float(1.5));
        remember("render.gone_option", Value::Boolean(true));
        let out = overlay(VoxelConfig::default());
        assert_eq!(out.render.rock_look, RockLook::Strata, "the latest value of a key");
        assert_eq!(out.render.meadow.sheen, 1.5);
        let mut rest = out.clone();
        rest.render.rock_look = VoxelConfig::default().render.rock_look;
        rest.render.meadow.sheen = VoxelConfig::default().render.meadow.sheen;
        assert_eq!(rest, VoxelConfig::default(), "nothing else moved");
    }

    /// SENSOR: the dev panel's switch for the drone sensor's nearby animals is a live option,
    /// and `[sensor]`'s own checks hold for a value set this way.
    #[test]
    fn the_sensor_switch_is_a_live_option() {
        let cfg = VoxelConfig::default();
        assert!(!cfg.sensor.nearby, "off by default: only the picked animal");
        let on = set(&cfg, "sensor.nearby", toml::Value::Boolean(true)).unwrap();
        assert!(on.sensor.nearby);
        assert_eq!(get(&on, "sensor.nearby"), Some(toml::Value::Boolean(true)));
        assert!(set(&cfg, "sensor.most", toml::Value::Integer(0)).is_err(), "[sensor] most is 1 to 16");
        // SENSOR-LOOKS: the two looks to choose are live options too.
        let player = set(&cfg, "sensor.palette", toml::Value::String("player".into())).unwrap();
        assert_eq!(player.sensor.palette, crate::voxel::sensor_view::Palette::Player);
        let ground = set(&cfg, "sensor.through_ground", toml::Value::Boolean(true)).unwrap();
        assert!(ground.sensor.through_ground);
        assert!(set(&cfg, "sensor.player_colour", toml::Value::String("blue".into())).is_err());
    }

    #[test]
    fn reach_by_key() {
        assert_eq!(reach("render.rock_look"), Reach::Rock);
        assert_eq!(reach("render.rock_strata"), Reach::Rock);
        assert_eq!(reach("render.rock.grain"), Reach::Rock);
        assert_eq!(reach("render.meadow.sheen"), Reach::Meadow);
        assert_eq!(reach("render.meadow.cover_looks"), Reach::Restart);
        assert_eq!(reach("light.horizon"), Reach::Horizon);
        assert_eq!(reach("light.horizon_distance_m"), Reach::Horizon);
        assert_eq!(reach("light.torus_haze_enabled"), Reach::Haze);
        assert_eq!(reach("light.hdr_output"), Reach::Hdr);
        assert_eq!(reach("light.hdr_paper_white_nits"), Reach::Hdr);
        assert_eq!(reach("light.hdr_peak_nits"), Reach::Hdr);
        assert_eq!(reach("sensor.nearby"), Reach::Sensor);
        assert_eq!(reach("sensorium"), Reach::Restart);
        assert_eq!(reach("vine_tiles"), Reach::Restart);
        assert_eq!(reach("render.rockery"), Reach::Restart);
    }

    #[test]
    fn hdr_output_defaults_off_and_updates_via_live_option() {
        let cfg = VoxelConfig::default();
        assert!(!cfg.light.hdr_output);
        let hdr = cfg.light.hdr_output_config();
        assert!(!hdr.enabled);
        assert_eq!(hdr.target_format(), wgpu::TextureFormat::Rgba8UnormSrgb);
        let cfg = set(&cfg, "light.hdr_output", Value::Boolean(true)).unwrap();
        let cfg = set(&cfg, "light.hdr_paper_white_nits", Value::Integer(250)).unwrap();
        let cfg = set(&cfg, "light.hdr_peak_nits", Value::Float(1000.0)).unwrap();
        let hdr = cfg.light.hdr_output_config();
        assert!(hdr.enabled);
        assert_eq!(hdr.target_format(), wgpu::TextureFormat::Rgba16Float);
        assert!((hdr.peak_linear() - 4.0).abs() < 1e-6);
    }
}
