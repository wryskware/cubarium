//! MAP-DEFAULTS-INDEP: New World from a map takes the map's new defaults (the owner,
//! 2026-11-30: "yes editor maps take new defaults too") and founds on the map's own
//! `water.bin` water, not a rebuild; founding writes nothing into the map.
//!
//! The retired value `1e-4` of `world.water_sleep.still_head_cells` comes from the brief; the
//! test checks it is still retired before relying on it.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use cubarium_voxel::map::{self, MapMeta, WaterIntent};
use cubarium_voxel::{Config, Landform, Recipe, WaterPreroll, World, registry};
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::found::{self, LayerConfig, TerrainFounding, WaterInputs};
use cubarium_voxel_sim::params::Params;

const RETIRED: f64 = 1e-4;

fn ring(still: f64) -> Config {
    let mut recipe = Recipe::DEFAULT;
    recipe.water.min_lake_m2 = 0.0;
    recipe.water.min_tier_pools = 0;
    let mut cfg = Config {
        width: 32,
        height: 24,
        depth: 4,
        voxel_m: 0.25,
        seed: 6,
        landform: Landform::Staged(recipe),
        ..Config::default()
    };
    cfg.climate.opening_min_s = 1.0;
    cfg.founding.water_preroll = WaterPreroll::Direct;
    cfg.water_sleep.still_head_cells = still;
    cfg
}

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("map-defaults-found-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn on_disk(dir: &Path) -> Vec<(String, Vec<u8>, SystemTime)> {
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            let m = std::fs::metadata(&p).unwrap().modified().unwrap();
            (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap(), m)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn map_defaults_new_world_from_a_map_at_a_retired_value_takes_the_current_one_on_the_maps_own_water() {
    let current = Config::default().water_sleep.still_head_cells;
    assert!(registry::world().was_default("world.water_sleep.still_head_cells", registry::KnobNumber::Float(RETIRED)));
    assert_ne!(RETIRED, current);

    // A map written with the retired value, its water prepared and stepped past W's own clock.
    let cfg = ring(RETIRED);
    let dry = World::dry(cfg.clone()).unwrap();
    let mut wet = dry.clone();
    found::prepare_water(&mut wet, &WaterInputs::default(), &()).unwrap();
    let w_tick = wet.tick();
    for _ in 0..3 {
        wet.step_with(1);
    }
    let mut meta = MapMeta::new("ring", &dry);
    meta.water_intent = Some(WaterIntent { prepared: true, ..WaterIntent::default() });
    let s = Scratch::new();
    let dir = s.0.join("ring");
    map::save_map(&dir, &wet, &meta, None, Some(&wet)).unwrap();
    let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    for e in std::fs::read_dir(&dir).unwrap() {
        std::fs::OpenOptions::new().write(true).open(e.unwrap().path()).unwrap().set_modified(old).unwrap();
    }
    let before = on_disk(&dir);

    let layers = LayerConfig::new(&Params::defaults(), cfg.voxel_m);
    let founded = match found::found_map(&dir, &layers, [0; Founder::COUNT], 3, &()).expect("the map founds").outcome {
        TerrainFounding::Founded(f) => f.world,
        TerrainFounding::Refused(why) => panic!("refused: {why:?}"),
        TerrainFounding::Rejected(why) => panic!("rejected: {why}"),
        TerrainFounding::Cancelled => panic!("nobody cancelled"),
    };
    assert_eq!(founded.config().water_sleep.still_head_cells, current, "the founded world takes the current default");
    let mut rest = founded.config().clone();
    rest.water_sleep.still_head_cells = RETIRED;
    assert_eq!(rest, meta.resolved_config, "no other setting moved from what the map names");
    // The map's own water, not W run again: W alone ends at `w_tick`, three ticks short.
    assert!(wet.tick() > w_tick);
    assert_eq!(founded.tick(), wet.tick(), "founded on water.bin's tick, not a rebuild");
    assert!(founded.view().free == wet.view().free, "founded on the saved water, cell for cell");
    assert_eq!(founded.books().total_m3, wet.books().total_m3);
    assert!(on_disk(&dir) == before, "founding wrote into the map");
}
