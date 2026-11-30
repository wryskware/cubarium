//! SAVE-DEFAULTS for the plant layer (Wrysk, 2026-11-30: "yes existing saves take new
//! defaults"): `flora.plant_slices` lists 20 as a retired default (PLANT-EVERY-TICK moves it to
//! 40 on the `schedule` branch). These tests load under defaults where it is already 40
//! ([`crate::snapshot::decode_over`]), with the real registry.
//!
//! The clock census reads each stand's steps off a clock that adds the step's `dt` and nothing
//! else: a dry bloomcrown's curing clock `dry_s`, which never cures inside a test.

use std::collections::BTreeMap;

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};

use crate::snapshot::{decode_over, encode};
use crate::{Command, Flora, FloraConfig, Species};

const EVERY: u64 = 40;

/// The code defaults as they stand once the slices' default is 40.
fn defaults_at_40() -> FloraConfig {
    FloraConfig { plant_slices: 40, ..FloraConfig::default() }
}

fn load(flora: &Flora, world: Option<&World>) -> Flora {
    decode_over(&encode(flora), world, &defaults_at_40(), crate::registry::registry()).expect("the layer loads")
}

#[test]
fn a_save_at_the_retired_slice_count_loads_at_the_new_one_and_another_count_is_kept() {
    for (saved, want) in [(20, 40), (10, 10), (40, 40)] {
        let config = FloraConfig { plant_slices: saved, ..FloraConfig::default() };
        let back = load(&Flora::new(config.clone()), None);
        let expected = FloraConfig { plant_slices: want, ..config };
        assert_eq!(back.config(), &expected, "saved at {saved}");
        // A save the new code writes reads back unchanged.
        assert_eq!(load(&back, None).config(), &expected, "round trip of {saved}");
    }
}

/// Under today's defaults (20 on main) the retired 20 equals the default: a save at 20 loads
/// at 20, and so does every other knob.
#[test]
fn a_retired_value_equal_to_the_current_default_changes_nothing() {
    let config = FloraConfig::default();
    let back = crate::snapshot::decode(&encode(&Flora::new(config.clone()))).expect("loads");
    assert_eq!(back.config(), &config);
}

/// A dry soil strip, two voxels deep, no rain.
fn plot(width: u32, depth: u32) -> World {
    let config = VoxelConfig { width, height: 8, depth, voxel_m: 1.0, seed: 11, rain_m_per_s: 0.0, ..VoxelConfig::default() };
    let mut world = World::empty(config);
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// The old schedule (20 slices on a 40-tick clock) in tiles of two columns (`tile`) or bands
/// (`0`); a dry bloomcrown on one column of every 2 x 2 tile of a 40 x 8 plot.
fn planted(tile: u32) -> (Flora, World) {
    let mut c = FloraConfig { plant_slices: 20, plant_slice_tile: tile, ..FloraConfig::default() };
    assert_eq!(u64::from(c.step_every), EVERY);
    let b = c.species_mut(Species::Bloomcrown);
    b.cure_after_s = 1e9;
    b.cure_water = 0.5;
    b.cure_resume_water = 0.9;
    b.cure_max_s = 0.0;
    let world = plot(40, 8);
    let mut flora = Flora::new(c);
    for x in (0..40).step_by(2) {
        for z in (0..8).step_by(2) {
            assert!(flora.apply(&world, Command::Seed { x, z, species: Species::Bloomcrown, wood: 0.4 }));
        }
    }
    (flora, world)
}

/// **A 20-slice world loading at 40 skips no stand's time and steps none twice.** Run 20
/// slices for two clocks and 17 ticks, save, load at the new default, run three clocks more.
/// From the second clock on, every step a stand takes covers exactly the ticks since its own
/// last step (a skipped stand would cover too few, a twice-stepped one too many, its first
/// step at 40 included), and after the first clock at 40 its steps are one clock apart.
#[test]
fn a_twenty_slice_world_loading_at_forty_steps_every_stand_once_for_its_own_time() {
    for tile in [2, 0] {
        let (mut flora, mut world) = planted(tile);
        let mut dry: BTreeMap<u64, f64> = flora.view().stands.iter().map(|s| (s.id, s.dry_s)).collect();
        let mut last: BTreeMap<u64, u64> = BTreeMap::new();
        let mut steps: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        let save_at = 2 * EVERY + 17;
        for t in 1..=save_at + 3 * EVERY {
            world.step();
            flora.step_clocked(&mut world, 1);
            for s in flora.view().stands.iter() {
                let was = dry.insert(s.id, s.dry_s).expect("no stand is born on a dry plot");
                if s.dry_s == was {
                    continue;
                }
                if let Some(&prev) = last.get(&s.id) {
                    let (got, want) = (s.dry_s - was, (t - prev) as f64 * DT);
                    assert!(
                        (got - want).abs() <= 1e-9 * want,
                        "tile {tile}: stand {} stepped at tick {t} for {got} s, but its last step was at {prev} ({want} s)",
                        s.id
                    );
                }
                last.insert(s.id, t);
                steps.entry(s.id).or_default().push(t);
            }
            if t == save_at {
                flora = load(&flora, Some(&world));
                assert_eq!(flora.config().plant_slices, 40, "the retired 20 loads at 40");
            }
        }
        assert_eq!(steps.len(), 80, "tile {tile}: every stand stepped");
        for (id, ticks) in &steps {
            let after: Vec<u64> = ticks.iter().copied().filter(|&t| t > save_at).collect();
            assert!(after.len() >= 2, "tile {tile}: stand {id} stepped on {ticks:?}");
            assert!(after[0] - save_at <= EVERY, "tile {tile}: stand {id} waited from {save_at} to {}", after[0]);
            assert!(after.windows(2).all(|w| w[1] - w[0] == EVERY), "tile {tile}: stand {id} stepped on {after:?}");
        }
    }
}

/// The guard on a default changing: the plant layer's code defaults are the values
/// `design/parameters.md` shows (`Registry::defaults_moved_since`).
#[test]
fn the_plant_defaults_are_the_ones_the_parameter_dump_shows() {
    let md = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../design/parameters.md")).unwrap();
    let moved = crate::registry::registry().defaults_moved_since(&FloraConfig::default(), &md).unwrap();
    assert!(moved.is_empty(), "{}", moved.join("\n"));
}

/// A knob with retired defaults is not rescaled with the voxel: a rescaled saved value would
/// never equal the retired one.
#[test]
fn no_plant_knob_with_retired_defaults_is_rescaled() {
    for row in crate::registry::registry().rows().iter().filter(|r| !r.retired.is_empty()) {
        assert_eq!(row.scale, cubarium_voxel::registry::Scale::None, "`{}`", row.path);
    }
}
