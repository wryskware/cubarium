//! SAVE-DEFAULTS-INDEP (independent test pass, 2026-11-30). The rule, from the owner's
//! decision ("yes existing saves take new defaults"): **a save whose value for a knob is a
//! default that knob used to have loads with the knob's current default; a value that was
//! never a default is kept; a missing key takes the default.** Every expectation below is
//! read off that sentence and a hand-worked case; the current default is always read from
//! `Config::default()` at run time, never written here.
//!
//! - the world layer through `snapshot::encode`/`decode`: a value one rounding step off the
//!   retired `1e-4` was never a default (kept); a missing key takes the default; a save that
//!   holds no retired value comes back byte for byte, and a load of a load moves nothing;
//! - the load's stderr: one line per knob moved, naming it with old and new, and none when
//!   nothing moved (a child run of this binary, as `agent_guard` in the water crate does);
//! - the generic mechanism (`savedoc::take_new_defaults`) on a toy layer with its own
//!   registry: two retired values, an integer knob, a value between them, and a per-element
//!   row whose elements' defaults differ.

use std::process::Command;

use cubarium_voxel::registry::{Range, Registry, Row};
use cubarium_voxel::savedoc::{self, Moved};
use cubarium_voxel::{Config, Material, World, snapshot};
use serde::{Deserialize, Serialize};

const STILL: &str = "world.water_sleep.still_head_cells";
/// The retired default the package declares (STILL-TOLERANCE moved it off this value).
const RETIRED: f64 = 1e-4;

fn small() -> Config {
    Config { width: 4, height: 4, depth: 1, ..Config::default() }
}

fn world_at(still: f64) -> World {
    let mut config = small();
    config.water_sleep.still_head_cells = still;
    World::from_terrain(config.clone(), vec![Material::Air; config.cells()]).expect("a small world")
}

/// Existing saves predate the writer's explicit-retired marker.
pub(super) fn existing_save(world: &World) -> Vec<u8> {
    snapshot::v29::encode_for_tests(world)
}

fn next_up(x: f64) -> f64 {
    f64::from_bits(x.to_bits() + 1)
}

fn next_down(x: f64) -> f64 {
    f64::from_bits(x.to_bits() - 1)
}

/// Equality with a retired default is exact: a value one float step either side of `1e-4`
/// was never a default and is kept; `1e-4` itself loads at the current default.
#[test]
fn a_value_one_rounding_step_off_a_retired_default_is_kept() {
    let current = Config::default().water_sleep.still_head_cells;
    assert_ne!(current, RETIRED, "this test needs the default to have moved off 1e-4");
    for saved in [next_up(RETIRED), next_down(RETIRED)] {
        let loaded = snapshot::decode(&snapshot::encode(&world_at(saved))).expect("loads");
        assert_eq!(
            loaded.config().water_sleep.still_head_cells.to_bits(),
            saved.to_bits(),
            "saved at {saved:e} (never a default) must be kept"
        );
    }
    let loaded = snapshot::decode(&existing_save(&world_at(RETIRED))).expect("loads");
    assert_eq!(loaded.config().water_sleep.still_head_cells, current, "1e-4 takes today's default");
}

#[test]
fn a_save_at_the_old_timber_defaults_updates_the_planks_and_keeps_their_water() {
    let mut config = small();
    config.voxel_m = 0.25;
    config.initial_aquifer_head_m = 0.5;
    config.materials.timber_wall = cubarium_voxel::MaterialProps {
        pore_capacity: 0.02,
        permeability_per_s: 0.001,
        field_capacity: 0.5,
        wilting_point: 0.2,
    };
    let mut terrain = vec![Material::Air; config.cells()];
    terrain[config.index(0, 1, 0)] = Material::TimberWall;
    let mut world = World::from_terrain(config.clone(), terrain.clone()).unwrap();
    world.charge_and_hydrate().unwrap();
    cubarium_voxel::water::water_table(&mut world, 1);
    let held = 0.02 * config.voxel_volume();
    assert_eq!(world.view().pore_water_m3(0, 1, 0), held, "fixture: a saturated plank");

    let loaded = snapshot::decode(&existing_save(&world)).unwrap();
    let timber = Config::default().materials.timber_wall;
    assert_eq!(loaded.config().materials.timber_wall, timber);
    assert!((loaded.view().pore_water_m3(0, 1, 0) - held).abs() < 1e-15);
    assert!((loaded.view().total_water_m3() - world.view().total_water_m3()).abs() < 1e-15);

    config.materials.timber_wall.wilting_point = 0.3;
    let chosen = World::from_terrain(config, terrain).unwrap();
    let loaded = snapshot::decode(&existing_save(&chosen)).unwrap();
    assert_eq!(loaded.config().materials.timber_wall, cubarium_voxel::MaterialProps {
        field_capacity: 0.5,
        wilting_point: 0.3,
        ..timber
    });
}

/// A save that holds no retired value is unchanged by a load: the save written after the load
/// is the same bytes. And a world that moved on its first load moves nothing on the second:
/// its own save then reads back to the same bytes, and the mechanism finds nothing to move.
#[test]
fn a_save_without_a_retired_value_round_trips_byte_for_byte_and_a_second_load_moves_nothing() {
    // Several knobs off their defaults, none at a retired value.
    let mut config = small();
    config.water_sleep.still_head_cells = 3e-4;
    config.water_sleep.still_speed_m_per_s = 7e-4;
    config.rain_m_per_s = 2.5e-7;
    config.seed = 99;
    let world = World::from_terrain(config.clone(), vec![Material::Air; config.cells()]).unwrap();
    let saved = snapshot::encode(&world);
    let loaded = snapshot::decode(&saved).expect("loads");
    assert_eq!(loaded.config(), &config, "no knob moved");
    assert_eq!(snapshot::encode(&loaded), saved, "the save written after the load is the save loaded");

    let first = snapshot::decode(&existing_save(&world_at(RETIRED))).expect("loads");
    let resaved = snapshot::encode(&first);
    let second = snapshot::decode(&resaved).expect("loads again");
    assert_eq!(second.config(), first.config());
    assert_eq!(snapshot::encode(&second), resaved, "a load of a load is the same save");
    let (_, moved) =
        savedoc::take_new_defaults(first.config().clone(), &Config::default(), cubarium_voxel::registry::world()).unwrap();
    assert!(moved.is_empty(), "nothing left to move after one load: {moved:?}");
}

/// A save document without the key reads at the current default, and the mechanism leaves it
/// there: the composition every layer's decode uses (`from_doc` over the defaults, then
/// `take_new_defaults`), on the real world config and registry.
#[test]
fn a_save_missing_the_key_takes_the_current_default() {
    let mut config = small();
    config.water_sleep.still_head_cells = 3e-4;
    let mut doc: ciborium::Value = ciborium::from_reader(savedoc::to_doc(&config).as_slice()).unwrap();
    let ciborium::Value::Map(top) = &mut doc else { panic!("a config is a map") };
    let (_, sleep) = top.iter_mut().find(|(k, _)| k.as_text() == Some("water_sleep")).expect("water_sleep saved");
    let ciborium::Value::Map(sleep) = sleep else { panic!("water_sleep is a map") };
    let before = sleep.len();
    sleep.retain(|(k, _)| k.as_text() != Some("still_head_cells"));
    assert_eq!(sleep.len(), before - 1, "the key was there to remove");
    let mut bytes = Vec::new();
    ciborium::into_writer(&doc, &mut bytes).unwrap();
    let base = Config::default();
    let (read, _) = savedoc::from_doc(&bytes, &base).expect("reads");
    let (read, moved) = savedoc::take_new_defaults(read, &base, cubarium_voxel::registry::world()).unwrap();
    assert_eq!(read.water_sleep.still_head_cells, base.water_sleep.still_head_cells);
    assert!(moved.is_empty(), "a missing key is not a move: {moved:?}");
    assert_eq!(read.width, config.width, "the rest of the save is read as saved");
}

// ---- the load's log line, read from a child run of this binary ----

const CHILD: &str = "CUBARIUM_SAVE_DEFAULTS_INDEP_CHILD";

/// The child: load one world saved at the retired value and one saved at another value, with
/// a marker printed on stderr between and after them.
#[test]
fn log_child() {
    if std::env::var(CHILD).ok().as_deref() != Some("1") {
        return;
    }
    eprintln!("MARK-RETIRED");
    snapshot::decode(&existing_save(&world_at(RETIRED))).expect("loads");
    eprintln!("MARK-SET");
    snapshot::decode(&snapshot::encode(&world_at(3e-4))).expect("loads");
    eprintln!("MARK-END");
}

/// One stderr line per knob moved, once per load, naming it with the saved value and the
/// default it loads with; a load that moves nothing prints no such line.
#[test]
fn a_load_logs_each_knob_it_moved_once_with_old_and_new() {
    let exe = std::env::current_exe().expect("this test binary");
    let out = Command::new(exe)
        .args(["save_defaults_indep::log_child", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .output()
        .expect("run the child");
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "the child failed:\n{stderr}");
    let part = |from: &str, to: &str| -> Vec<String> {
        let a = stderr.find(from).unwrap_or_else(|| panic!("no {from} in the child's stderr:\n{stderr}"));
        let b = stderr.find(to).unwrap_or_else(|| panic!("no {to} in the child's stderr:\n{stderr}"));
        stderr[a + from.len()..b].lines().filter(|l| l.contains("->")).map(str::to_owned).collect()
    };
    let current = Config::default().water_sleep.still_head_cells;
    let retired_load = part("MARK-RETIRED", "MARK-SET");
    assert_eq!(retired_load.len(), 1, "one line for the one knob moved: {retired_load:?}");
    let line = &retired_load[0];
    let (old, new) = line.split_once("->").unwrap();
    assert!(old.contains(STILL), "the line names the knob: {line}");
    assert!(old.trim_end().ends_with(&format!("{RETIRED}")), "the saved value before the arrow: {line}");
    assert!(new.trim_start().starts_with(&format!("{current}")), "today's default after it: {line}");
    let set_load = part("MARK-SET", "MARK-END");
    assert!(set_load.is_empty(), "a load that moves nothing logs no move: {set_load:?}");
}

// ---- the generic mechanism, on a toy layer with its own registry ----

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Lineage {
    a: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Toy {
    rate: f64,
    count: u32,
    big: u64,
    lineages: Vec<Lineage>,
}

/// Today's defaults: `rate` 0.5 (once 0.1, then 0.25), `count` 40 (once 20), `big` 2^53 + 2
/// (once 2^53), lineage 0's `a` 10 (once 11), lineage 1's `a` 30 (never anything else).
fn toy_default() -> Toy {
    Toy { rate: 0.5, count: 40, big: (1 << 53) + 2, lineages: vec![Lineage { a: 10.0 }, Lineage { a: 30.0 }] }
}

fn toy_registry() -> Registry {
    let row = |p: &str| Row::new(p.to_string(), "-", Range::any(), "a toy knob");
    Registry::new(
        "toy",
        vec![
            row("toy.rate").retired(&[0.1, 0.25]),
            row("toy.count").retired(&[20.0]),
            row("toy.big").retired(&[9_007_199_254_740_992.0]),
            row("toy.lineages.*.a").retired_at(&["0"], &[11.0]),
        ],
        Vec::new(),
        Vec::new(),
    )
}

fn toy_load(saved: &Toy) -> (Toy, Vec<Moved>) {
    let base = toy_default();
    let (cfg, _) = savedoc::from_doc::<Toy>(&savedoc::to_doc(saved), &base).expect("reads");
    savedoc::take_new_defaults(cfg, &base, &toy_registry()).expect("takes new defaults")
}

/// Both of a knob's retired values move, a value between them stays; an integer knob moves
/// from its retired value and keeps its neighbour.
#[test]
fn every_retired_value_moves_and_values_between_them_stay() {
    for (rate, want) in [(0.1, 0.5), (0.25, 0.5), (0.2, 0.2), (0.5, 0.5)] {
        let (cfg, _) = toy_load(&Toy { rate, ..toy_default() });
        assert_eq!(cfg.rate, want, "rate saved at {rate}");
    }
    for (count, want) in [(20, 40), (21, 21), (19, 19)] {
        let (cfg, _) = toy_load(&Toy { count, ..toy_default() });
        assert_eq!(cfg.count, want, "count saved at {count}");
    }
    let (cfg, moved) = toy_load(&Toy { rate: 0.1, count: 20, ..toy_default() });
    assert_eq!((cfg.rate, cfg.count), (0.5, 40));
    let paths: Vec<&str> = moved.iter().map(|m| m.path.as_str()).collect();
    assert_eq!(paths, ["toy.rate", "toy.count"], "each knob moved is reported once");
}

/// An integer knob is compared by its value, not by the nearest float: 2^53 + 1 was never a
/// default of `big` (only 2^53 was), so it is kept.
#[test]
fn an_integer_is_compared_exactly_not_through_a_float() {
    let saved = (1u64 << 53) + 1;
    let (cfg, moved) = toy_load(&Toy { big: saved, ..toy_default() });
    assert_eq!(cfg.big, saved, "2^53 + 1 was never a default: kept (moved: {moved:?})");
    let (cfg, _) = toy_load(&Toy { big: 1 << 53, ..toy_default() });
    assert_eq!(cfg.big, toy_default().big, "2^53 was: it takes today's default");
}

/// One row covers both lineages, whose defaults differ. 11 was lineage 0's default and moves
/// to its 10; lineage 1's default was only ever 30, so a lineage 1 saved at 11 was set by
/// someone and is kept.
#[test]
fn a_retired_value_of_a_per_element_row_moves_only_the_element_it_was_a_default_of() {
    let mut saved = toy_default();
    saved.lineages[0].a = 11.0;
    let (cfg, _) = toy_load(&saved);
    assert_eq!(cfg.lineages[0].a, 10.0, "lineage 0's old default takes its current one");

    let mut saved = toy_default();
    saved.lineages[1].a = 11.0;
    let (cfg, moved) = toy_load(&saved);
    assert_eq!(cfg.lineages[1].a, 11.0, "11 was never lineage 1's default: kept (moved: {moved:?})");
}
