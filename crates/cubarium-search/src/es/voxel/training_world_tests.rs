//! The audit round's step 5 (`design/handoffs/voxel-audit-round-2026-09-28.md` §5): the
//! frozen trainer's arenas and landscapes are the live world — graze refuge, defence, a
//! night, and the ecology vector. No ticks.

use cubarium_voxel_fauna::Founder;
use cubarium_voxel_sim::params::Params;
use cubarium_voxel_sim::{ArenaGrid, LayerConfig, arena_start_hour};

use super::live::ecology::EcologyParams;
use super::task::{PreparedArena, Stage};
use super::training_world::{landscape_config, layers_for};

fn heavy() -> EcologyParams {
    let mut e = EcologyParams::legacy();
    e.set("founder.mass_scale@frondgrazer", 100.0)
        .expect("in range");
    e.set("flora.foliage_rate", 2.0).expect("in range");
    e
}

/// The default vector's layers are the live ones; another vector's are its own configs.
#[test]
fn the_training_layers_are_the_ecology_vectors() {
    for grid in [ArenaGrid::Standard, ArenaGrid::Fine] {
        // The live layers, the animals founded at once as every training world founds them
        // (ARRIVAL-2, [`EcologyParams::world_params`]).
        let mut live = LayerConfig::new(&Params::defaults(), grid.voxel_m());
        live.fauna.founding.arrival.mode = cubarium_voxel_fauna::ArrivalMode::AtFounding;
        assert_eq!(layers_for(&EcologyParams::defaults(), grid.voxel_m()), live);
        let e = heavy();
        let layers = layers_for(&e, grid.voxel_m());
        assert_eq!(layers.fauna, e.fauna());
        assert_eq!(
            layers.flora,
            e.flora(grid.voxel_m())
        );
        // Against the live animals as a training world founds them, so the mode alone does
        // not make them differ.
        assert_ne!(layers.fauna, live.fauna);
    }
    let layers = layers_for(&heavy(), 0.125);
    assert_eq!(layers.fauna, heavy().fauna());
    assert_eq!(
        layers.flora,
        heavy().flora(0.125)
    );
}

/// A prepared arena is built on the layers it is handed, and rebuilds on them too.
#[test]
fn a_prepared_arena_is_built_on_its_layers() {
    let grid = ArenaGrid::Standard;
    let layers = layers_for(&heavy(), grid.voxel_m());
    let prepared = PreparedArena::build_stage_with(
        Founder::Browser,
        1,
        Stage::A,
        super::task::Band::Landed,
        grid,
        layers.clone(),
    );
    let arena = prepared.episode_arena();
    assert_eq!(arena.fauna.config(), &layers.fauna);
    assert_eq!(arena.flora.config(), &layers.flora);
    assert_eq!(prepared.rebuilt().fauna.config(), &layers.fauna);
}

/// A landscape's world starts its day at an hour drawn from its seed base, the arenas'
/// draw, so about a third of the landscapes are founded into a night.
#[test]
fn a_landscape_starts_its_day_at_a_drawn_hour() {
    let c = landscape_config("small", 101).expect("a preset");
    assert_eq!(c.day.start_hour, arena_start_hour(101));
    assert_ne!(c.day.mode, cubarium_voxel::weather::DayMode::Off);
    assert!(landscape_config("no-such-preset", 1).is_err());
}
