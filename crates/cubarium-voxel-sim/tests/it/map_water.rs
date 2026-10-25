//! MAP-WATER's own checks (map editor 2 contract §1, "WATER's own checks"): a drained world
//! is dry terrain W accepts, `Sim::step_water` steps the water and nothing else, and a saved
//! map founds on its `water.bin` when its keys match and rebuilds from intent when they do
//! not. Small staged rings, no pinned numbers.

use std::path::PathBuf;

use cubarium_voxel::map::{self, MapMeta, WaterIntent};
use cubarium_voxel::{Config, Landform, Recipe, WaterPreroll, World};
use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::found::{self, LayerConfig, TerrainFounding, WaterInputs};
use cubarium_voxel_sim::params::Params;

fn ring(seed: u64) -> Config {
    let mut recipe = Recipe::DEFAULT;
    recipe.water.min_lake_m2 = 0.0;
    recipe.water.min_tier_pools = 0;
    let mut cfg = Config {
        width: 32,
        height: 24,
        depth: 4,
        voxel_m: 0.25,
        seed,
        landform: Landform::Staged(recipe),
        ..Config::default()
    };
    cfg.climate.opening_min_s = 1.0;
    cfg.founding.water_preroll = WaterPreroll::Direct;
    cfg
}

fn layers(cfg: &Config) -> LayerConfig {
    LayerConfig::new(&Params::defaults(), cfg.voxel_m)
}

struct Scratch(PathBuf);
impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("map-water-{tag}-{}", std::process::id()));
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

#[test]
fn a_drained_world_is_dry_terrain_that_w_prepares_again() {
    let mut wet = World::dry(ring(6)).unwrap();
    found::prepare_water(&mut wet, &WaterInputs::default(), &()).unwrap();
    for _ in 0..5 {
        wet.step_with(1);
    }
    let mut dry = wet.drained();
    assert_eq!(dry.view().total_water_m3(), 0.0);
    assert_eq!(dry.terrain_hash(), wet.terrain_hash());
    assert_eq!(dry.tick(), 0);
    found::prepare_water(&mut dry, &WaterInputs::default(), &()).expect("W accepts a drained world");
    assert!(dry.view().total_water_m3() > 0.0);
}

#[test]
fn step_water_moves_the_world_clock_and_no_life_clock() {
    let cfg = ring(6);
    let mut world = World::dry(cfg.clone()).unwrap();
    let prepared = found::prepare_water(&mut world, &WaterInputs::default(), &()).unwrap();
    let TerrainFounding::Founded(f) = found::place_life_judged(
        &world,
        &prepared,
        &found::Population::Automatic,
        &layers(&cfg),
        [0; Founder::COUNT],
        2,
        &(),
        |_| true,
    ) else {
        panic!("an accepting verdict founds");
    };
    let mut sim = cubarium_voxel_sim::Sim::new(
        f.world,
        f.flora,
        f.fauna,
        cubarium_voxel_sim::SimConfig { threads: 1, ..Default::default() },
        None,
    );
    let (tick, flora, fauna, bodies) =
        (sim.world().tick(), sim.flora().tick(), sim.fauna().tick(), sim.fauna().animals().len());
    for _ in 0..4 {
        sim.step_water();
    }
    assert_eq!(sim.world().tick(), tick + 4);
    assert_eq!((sim.flora().tick(), sim.fauna().tick(), sim.fauna().animals().len()), (flora, fauna, bodies));
    assert!(sim.world().view().total_residual().abs() < 1e-9);
}

#[test]
fn a_map_founds_on_its_water_bin_and_rebuilds_from_intent_when_it_does_not_match() {
    let cfg = ring(6);
    let dry = World::dry(cfg.clone()).unwrap();
    let mut wet = dry.clone();
    found::prepare_water(&mut wet, &WaterInputs::default(), &()).unwrap();
    for _ in 0..3 {
        wet.step_with(1);
    }
    let mut meta = MapMeta::new("ring", &dry);
    meta.water_intent = Some(WaterIntent { prepared: true, ..WaterIntent::default() });
    let s = Scratch::new("found");
    let dir = s.0.join("ring");
    map::save_map(&dir, &wet, &meta, None, Some(&wet)).unwrap();
    let founded = |tries| {
        match found::found_map(&dir, &layers(&cfg), [0; Founder::COUNT], tries, &()).unwrap().outcome {
            TerrainFounding::Founded(f) => f.world,
            TerrainFounding::Refused(why) => panic!("refused: {why:?}"),
            TerrainFounding::Rejected(why) => panic!("rejected: {why}"),
            TerrainFounding::Cancelled => panic!("nobody cancelled"),
        }
    };
    let on_bin = founded(3);
    assert_eq!(on_bin.view().free, wet.view().free, "founded on the saved water");
    assert_eq!(on_bin.tick(), wet.tick());

    // A water.bin keyed to other inputs is ignored, and W is rebuilt from intent.
    let path = dir.join("map.json");
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    json["water_bin"]["water_digest"] = "0".repeat(64).into();
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    let rebuilt = founded(3);
    let mut fresh = dry.clone();
    found::prepare_water(&mut fresh, &WaterInputs::default(), &()).unwrap();
    assert_eq!(rebuilt.tick(), fresh.tick(), "W, not the saved water");
    let (a, b) = (rebuilt.view().total_water_m3(), fresh.view().total_water_m3());
    assert!((a - b).abs() <= 1e-9 * b.max(1.0), "{a} against {b}");
}
