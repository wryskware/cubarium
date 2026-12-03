//! **ARRIVAL-TESTS-2 (independent pass): search and training worlds are founded at
//! founding, whatever the ecology says; what a search writes out keeps the decoded mode.**
//!
//! The implementer's tests compare configs built from the shipped defaults. Here the ecology
//! is a parameter file that selects arrival **by capacity by name**, so the override is
//! visible whatever the shipped default is:
//!
//! - every config a training or search world is founded from (`fauna`, `layers`,
//!   `world_params`) arrives at founding, and the decoded `params` (what a search writes
//!   beside its genome) keep `by_capacity`; a file written by `save` and read back still
//!   decodes to `by_capacity`;
//! - a real founding of a small staged world from those layers places the asked animals at
//!   once and opens no roster, where the decoded params on the same world place none and
//!   leave them pending (the control that shows the two arms differ).

use cubarium_search::es::voxel::live::ecology::EcologyParams;
use cubarium_voxel::{Landform, Recipe};
use cubarium_voxel_fauna::arrival::ArrivalState;
use cubarium_voxel_fauna::{ArrivalMode, Founder};
use cubarium_voxel_sim::LayerConfig;
use cubarium_voxel_sim::found::{self, Seeds};

// The littershredder alone: this small world has no frondgrazer food, and a refused
// placement would place nothing of either.
const ASKED: [Founder; 1] = [Founder::Blind];

/// A parameter file: arrival by capacity by name, every lineage's founding count 0 but the
/// littershredder's 3.
fn by_capacity_ecology() -> EcologyParams {
    let mut text = String::from("[fauna.founding.arrival]\nmode = \"by_capacity\"\n");
    for f in Founder::ALL {
        let n = if ASKED.contains(&f) { 3 } else { 0 };
        text.push_str(&format!("[fauna.founders.{}]\nfounding_count = {n}\n", f.name()));
    }
    EcologyParams::parse(&text).expect("a parameter file")
}

#[test]
fn every_config_a_training_world_founds_from_arrives_at_founding_and_written_params_keep_by_capacity() {
    let eco = by_capacity_ecology();
    assert_eq!(eco.params().unwrap().fauna.founding.arrival.mode, ArrivalMode::ByCapacity, "the decoded params are as the file says");
    assert_eq!(eco.world_params().unwrap().fauna.founding.arrival.mode, ArrivalMode::AtFounding);
    assert_eq!(eco.fauna().founding.arrival.mode, ArrivalMode::AtFounding);
    assert_eq!(eco.layers(0.125).fauna.founding.arrival.mode, ArrivalMode::AtFounding);
    // Nothing but the mode differs between the decoded and the world's animals.
    let mut world_fauna = eco.fauna();
    world_fauna.founding.arrival.mode = ArrivalMode::ByCapacity;
    assert_eq!(world_fauna, eco.params().unwrap().fauna);
    // The written file reads back by capacity.
    let dir = std::env::temp_dir().join(format!("cubarium-arrival-mode-indep-{}", std::process::id()));
    let path = dir.join("ecology.toml");
    eco.save(&path, "arrival mode indep").expect("written");
    let back = EcologyParams::load(&path);
    let _ = std::fs::remove_dir_all(&dir);
    let back = back.expect("read back");
    assert_eq!(back.params().unwrap().fauna.founding.arrival.mode, ArrivalMode::ByCapacity, "the written params carry the override");
    // The shipped genome as well: its world founds at founding, its params are the shipped ones.
    let shipped = EcologyParams::defaults();
    assert_eq!(shipped.fauna().founding.arrival.mode, ArrivalMode::AtFounding);
    assert_eq!(shipped.params().unwrap().fauna, cubarium_voxel_sim::params::Params::defaults().fauna);
}

fn ring() -> cubarium_voxel::Config {
    let mut recipe = Recipe::DEFAULT;
    recipe.water.min_lake_m2 = 0.0;
    recipe.water.min_tier_pools = 0;
    let mut cfg = cubarium_voxel::Config {
        width: 32,
        height: 24,
        depth: 4,
        voxel_m: 0.25,
        seed: 6,
        landform: Landform::Staged(recipe),
        ..cubarium_voxel::Config::default()
    };
    cfg.climate.opening_min_s = 1.0;
    cfg.founding.water_preroll = cubarium_voxel::WaterPreroll::Direct;
    cfg
}

/// The asked lineages' bodies in a founded world, and their roster states.
fn founded_with(layers: &LayerConfig) -> (usize, [ArrivalState; 1]) {
    let cfg = ring();
    let f = found::found(&cfg, layers, layers.fauna.founder_counts(), Seeds::Asked(6), false);
    let bodies = f.fauna.view().animals.iter().filter(|a| a.founder.is_some_and(|l| ASKED.contains(&l))).count();
    (bodies, ASKED.map(|l| f.fauna.arrivals().of(l).state))
}

#[test]
fn a_search_world_founds_its_animals_at_once_where_the_decoded_params_would_not() {
    let eco = by_capacity_ecology();
    let voxel_m = ring().voxel_m;
    let (bodies, states) = founded_with(&eco.layers(voxel_m));
    assert!(bodies > 0, "a search world placed no littershredder at founding");
    assert!(states.iter().all(|s| *s != ArrivalState::Pending), "a search world left them pending: {states:?}");
    let decoded = eco.params().unwrap();
    let (control, states) = founded_with(&LayerConfig::new(&decoded, voxel_m));
    assert_eq!(control, 0, "control: the decoded by-capacity params place none at founding");
    assert_eq!(states, [ArrivalState::Pending; 1], "control: they are pending");
}
