//! The world's parameter registry (package R1): coverage, get/set round trip, ranges, and
//! the refusals the hand-written `Config` / `DayClock` / `Climate` validators made, now
//! driven by the table and the cross-field rules.

#[path = "../support/registry_spec.rs"]
mod spec;

use cubarium_voxel::registry;
use cubarium_voxel::{Config, Landform, Material, Recipe, Terrarium, World, snapshot};
use cubarium_voxel::weather::{DayClock, WeatherSpeed};

fn populated() -> Config {
    // The optional rows: a local clock's place, a fixed weather speed.
    let mut c = Config::default();
    c.day.latitude = Some(47.6);
    c.day.longitude = Some(-122.3);
    c.climate.weather_speed = WeatherSpeed::Fixed(5.0);
    c
}

/// The terrain generators' variants: each holds numbers the default `ridge` has none of.
fn staged() -> Config {
    Config { landform: Landform::Staged(Recipe::SMALL), ..Config::default() }
}

fn planned() -> Config {
    let mut p = cubarium_voxel::terrain_plan::Settings::default();
    p.massif = Some(Default::default());
    p.ridge = Some(Default::default());
    p.crater = Some(Default::default());
    p.scarp = Some(cubarium_voxel::terrain_plan::scarp::ScarpRecipe::default());
    p.stack = Some(cubarium_voxel::terrain_stack::StackRecipe::default());
    p.plan.curves.push(cubarium_voxel::terrain_plan::Curve { points_m: vec![[1.0, 1.0], [2.0, 2.0]], winding: [0, 0], width_m: 1.0, relief_m: 0.0 });
    Config { landform: Landform::Planned(p), ..Config::default() }
}

fn terrarium() -> Config {
    Config { landform: Landform::Terrarium(Terrarium::DESK), ..Config::default() }
}

#[test]
fn every_world_number_has_a_row_and_every_row_a_number() {
    spec::coverage(
        registry::world(),
        &[&Config::default(), &populated(), &staged(), &terrarium(), &planned()],
    );
}

/// The landform rows are all optional (the default landform has none of their fields), so
/// the generic coverage cannot tell a stale one: every row under `world.landform` must
/// match a leaf of the staged recipe or the terrarium.
#[test]
fn every_landform_row_matches_a_field_of_a_variant() {
    let reg = registry::world();
    let mut leaves = Vec::new();
    for cfg in [staged(), terrarium(), planned()] {
        let tree = registry::to_value(&cfg).expect("toml");
        leaves.extend(reg.numeric_leaves(&tree).into_iter().map(|(p, _)| p));
    }
    let stale: Vec<&str> = reg
        .rows()
        .iter()
        .filter(|r| r.path.starts_with("world.landform."))
        .filter(|r| !leaves.iter().any(|p| r.matches(p)))
        .map(|r| r.path.as_str())
        .collect();
    assert!(stale.is_empty(), "landform rows that match no field: {stale:?}");
}

#[test]
fn get_and_set_round_trip_on_every_world_row() {
    for cfg in [Config::default(), populated(), staged(), terrarium()] {
        spec::round_trip(registry::world(), &cfg);
    }
}

#[test]
fn a_world_value_outside_its_range_is_refused_naming_path_and_range() {
    for cfg in [Config::default(), populated(), staged(), terrarium()] {
        spec::range_refusals(registry::world(), &cfg);
    }
}

/// A TOML `[world.landform]` table replaces the variant whole, and the numbers it carries
/// are range-checked against the rows; a `--set` of one number needs its variant in force.
#[test]
fn a_landform_table_replaces_the_variant_and_a_number_sets_inside_it() {
    let reg = registry::world();
    let mut c = Config::default();
    let table: toml::Table = toml::from_str("[landform.terrarium]\nsoil_m = 0.5\n")
        .map(|t: toml::Table| match t.get("landform") {
            Some(toml::Value::Table(l)) => l.clone(),
            _ => panic!("no landform"),
        })
        .map(|l| {
            let mut w = toml::Table::new();
            w.insert("landform".into(), toml::Value::Table(l));
            w
        })
        .expect("toml");
    reg.apply_table(&mut c, &table).expect("a whole landform table");
    assert!(matches!(&c.landform, Landform::Terrarium(t) if t.soil_m == 0.5));

    reg.set(&mut c, "world.landform.terrarium.grove_soil_m", toml::Value::Float(1.0))
        .expect("a number inside the variant in force");
    assert!(matches!(&c.landform, Landform::Terrarium(t) if t.grove_soil_m == 1.0));
    let e = reg
        .set(&mut c, "world.landform.terrarium.soil_m", toml::Value::Float(-1.0))
        .expect_err("a negative soil depth");
    assert!(e.contains("soil_m") && e.contains("[0, inf)"), "{e}");
    let e = reg
        .set(&mut Config::default(), "world.landform.terrarium.soil_m", toml::Value::Float(0.5))
        .expect_err("the ridge has no terrarium numbers");
    assert!(e.contains("unknown parameter"), "{e}");
}

#[test]
fn an_unknown_world_path_is_refused() {
    spec::unknown_paths_refused(registry::world(), &Config::default());
}

#[test]
fn loaded_world_knobs_set_and_report_only_valid_live_values() {
    let config = Config {
        width: 8,
        height: 4,
        depth: 2,
        seed: u64::MAX,
        ..Config::default()
    };
    let world = World::from_terrain(config.clone(), vec![Material::Air; config.cells()]).unwrap();
    let mut loaded = snapshot::decode(&snapshot::encode(&world)).unwrap();
    let knob = "world.water_sleep.still_head_cells";
    let saved = config.water_sleep.still_head_cells;
    let (_, value) = registry::parse_set(&format!("{knob}=4e-4")).unwrap();
    let (old, new) = loaded.set_loaded_knob(knob, value).unwrap();
    assert_eq!((old.as_float(), new.as_float()), (Some(saved), Some(4e-4)));
    let mut expected = config;
    expected.water_sleep.still_head_cells = 4e-4;
    assert_eq!(loaded.config(), &expected);

    for (name, raw, reason) in [
        ("world.water_sleep.missing", "1", "unknown parameter"),
        (knob, "a typo", "invalid type"),
        ("world.width", "9", "cannot be changed on a loaded world"),
        ("world.topology", "torus", "cannot be changed on a loaded world"),
    ] {
        let (_, value) = registry::parse_set(&format!("{name}={raw}")).unwrap();
        let error = loaded.set_loaded_knob(name, value).unwrap_err();
        assert!(error.contains(name) && error.contains(reason), "{error}");
        assert_eq!(loaded.config(), &expected);
    }
}

#[test]
fn the_defaults_validate() {
    Config::default().validate().expect("the default world");
    populated().validate().expect("a populated world");
}

/// Every refusal the deleted hand validators made, each with the word its message must
/// carry.
#[test]
fn the_old_world_validator_refusals_still_refuse() {
    let refuse = |what: &str, edit: &dyn Fn(&mut Config)| {
        let mut c = Config::default();
        edit(&mut c);
        let e = format!("{:#}", c.validate().expect_err(what));
        assert!(e.contains(what), "{what}: {e}");
    };
    // Config::validate.
    refuse("width", &|c| c.width = 0);
    refuse("height", &|c| c.height = 0);
    refuse("depth", &|c| c.depth = 0);
    refuse("overflows", &|c| {
        c.width = u32::MAX;
        c.height = u32::MAX;
        c.depth = u32::MAX;
    });
    refuse("voxel_m", &|c| c.voxel_m = 0.0);
    refuse("voxel_m", &|c| c.voxel_m = f64::NAN);
    refuse("aquifer_porosity", &|c| c.aquifer_porosity = 0.0);
    for (name, edit) in [
        ("rain_m_per_s", (|c: &mut Config| c.rain_m_per_s = -1.0) as fn(&mut Config)),
        ("evaporation_m_per_s", |c| c.evaporation_m_per_s = f64::INFINITY),
        ("spring_k_m2_per_s", |c| c.spring_k_m2_per_s = -1.0),
        ("outlet_m3_per_s", |c| c.outlet_m3_per_s = -1.0),
        ("free_transfer_cap", |c| c.free_transfer_cap = f64::NAN),
        ("reentry_floor_head_m", |c| c.reentry_floor_head_m = -1.0),
        ("lake_drain_m2_per_s", |c| c.lake_drain_m2_per_s = -1.0),
        ("initial_aquifer_head_m", |c| c.initial_aquifer_head_m = -1.0),
        ("initial_atmosphere_m3", |c| c.initial_atmosphere_m3 = -1.0),
        ("water_substeps", |c| c.water_substeps = 0),
    ] {
        refuse(name, &edit);
    }
    // DayClock::validate.
    refuse("length_min", &|c| c.day.length_min = 0.0);
    refuse("daylight", &|c| c.day.daylight = 0.01);
    refuse("daylight", &|c| c.day.daylight = 0.99);
    refuse("start_hour", &|c| c.day.start_hour = 24.0);
    refuse("start_hour", &|c| c.day.start_hour = -1.0);
    refuse("plant_night_factor", &|c| c.day.plant_night_factor = 1.5);
    refuse("plant_night_factor", &|c| c.day.plant_night_factor = -0.1);
    refuse("plant_night_factor", &|c| c.day.plant_night_factor = f64::NAN);
    refuse("latitude", &|c| c.day.latitude = Some(91.0));
    refuse("longitude", &|c| c.day.longitude = Some(-181.0));
    // Climate::validate.
    refuse("weather_speed", &|c| c.climate.weather_speed = WeatherSpeed::Fixed(0.0));
    refuse("temperature_c", &|c| c.climate.temperature_c = -1.0);
    refuse("strike_mean_s", &|c| c.climate.strike_mean_s = f64::NAN);
    refuse("capacity_share", &|c| c.climate.capacity_share = 0.0);
    refuse("cannot be longer", &|c| {
        c.climate.dry_gap_min_s = 900.0;
        c.climate.dry_gap_max_s = 300.0;
    });
    refuse("dry_gap_min_s", &|c| c.climate.dry_gap_min_s = -1.0);
    refuse("front_min_c", &|c| {
        c.climate.front_min_c = 5.0;
        c.climate.front_max_c = 4.0;
    });
    refuse("strike_min_s", &|c| {
        c.climate.strike_min_s = 70.0;
        c.climate.strike_max_s = 60.0;
    });
    refuse("lambda_max_per_h", &|c| c.climate.shower.lambda_max_per_h = -1.0);
    refuse("rate_r0", &|c| c.climate.downpour.rate_r0 = -1.0);
    refuse("stop_rh", &|c| c.climate.drizzle.stop_rh = -1.0);
    refuse("width", &|c| c.climate.shower.width = 0.0);
    refuse("longest_min", &|c| c.climate.downpour.longest_min = 0.0);
    refuse("g_aft", &|c| c.climate.drizzle.g_aft = f64::NAN);

    // What the old validators allowed still passes: a negative afternoon gain (the
    // drizzle's own), a gap of zero to zero, a fixed gap.
    let ok = |edit: &dyn Fn(&mut Config)| {
        let mut c = Config::default();
        edit(&mut c);
        c.validate().expect("allowed before");
    };
    ok(&|c| c.climate.drizzle.g_aft = -0.8);
    ok(&|c| {
        c.climate.dry_gap_min_s = 0.0;
        c.climate.dry_gap_max_s = 0.0;
    });
    ok(&|c| {
        c.climate.dry_gap_min_s = 600.0;
        c.climate.dry_gap_max_s = 600.0;
    });
    ok(&|c| c.day = DayClock { plant_night_factor: 1.0, ..DayClock::default() });
}

// ------------------------------------------------------------------ the spec's own checks

/// A three-number table for checking the spec itself.
fn abc() -> registry::Registry {
    let row = |p: &str| registry::Row::new(p, "", registry::Range::nonneg(), "a test number");
    registry::Registry::new("t", vec![row("t.a"), row("t.b"), row("t.c")], vec![], vec![])
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct Plain {
    a: f64,
    b: f64,
    c: f64,
}

/// [`Plain`], but read back with `b` raised by `a` once `a` is off its default: a set of
/// `a` moves `b`, which the round trip must catch.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(from = "Plain")]
struct Linked {
    a: f64,
    b: f64,
    c: f64,
}
impl From<Plain> for Linked {
    fn from(p: Plain) -> Linked {
        Linked { a: p.a, b: if p.a == 1.0 { p.b } else { p.b + p.a }, c: p.c }
    }
}

#[test]
fn the_spec_passes_a_table_whose_sets_are_independent() {
    let cfg = Plain { a: 1.0, b: 2.0, c: 3.0 };
    spec::coverage(&abc(), &[&cfg]);
    spec::round_trip(&abc(), &cfg);
    spec::range_refusals(&abc(), &cfg);
}

#[test]
#[should_panic(expected = "set `t.a` = 2 changed [\"t.a\", \"t.b\"]")]
fn the_round_trip_names_a_set_that_moves_another_number() {
    spec::round_trip(&abc(), &Linked { a: 1.0, b: 2.0, c: 3.0 });
}

#[test]
#[should_panic(expected = "row `t.c` matches no field")]
fn the_coverage_names_a_row_with_no_number() {
    #[derive(serde::Serialize)]
    struct Two {
        a: f64,
        b: f64,
    }
    spec::coverage(&abc(), &[&Two { a: 1.0, b: 2.0 }]);
}

/// SAVE-DEFAULTS (Wrysk, 2026-11-30: "yes existing saves take new defaults"): a world saved
/// at a retired default of the still-water tolerance (`1e-4`, before STILL-TOLERANCE) loads
/// at today's default; a world saved at any other value, today's default included, keeps it;
/// nothing else in the config moves.
#[test]
fn a_world_saved_at_a_retired_default_loads_at_the_current_one() {
    let base = Config { width: 4, height: 4, depth: 1, ..Config::default() };
    let current = base.water_sleep.still_head_cells;
    let row = registry::world().row_for("world.water_sleep.still_head_cells").unwrap();
    assert!(registry::world().was_default(&row.path, registry::KnobNumber::Float(1e-4)) && current != 1e-4, "the tolerance's default moved off 1e-4");
    let set = 2.5e-4;
    assert!(!registry::world().was_default(&row.path, registry::KnobNumber::Float(set)) && set != current);
    for (saved, want) in [(1e-4, current), (set, set), (current, current)] {
        let mut config = base.clone();
        config.water_sleep.still_head_cells = saved;
        let world = World::from_terrain(config.clone(), vec![Material::Air; config.cells()]).unwrap();
        let exact = snapshot::decode(&snapshot::encode(&world)).unwrap();
        assert_eq!(exact.config(), &config, "explicit value in a new save");
        let loaded = snapshot::decode(&super::save_defaults_indep::existing_save(&world)).unwrap();
        let mut expected = config;
        expected.water_sleep.still_head_cells = want;
        assert_eq!(loaded.config(), &expected, "saved at {saved}");
        // And a save the new code writes reads back as it was written.
        let again = snapshot::decode(&snapshot::encode(&loaded)).unwrap();
        assert_eq!(again.config(), &expected, "the round trip of a world saved at {saved}");
    }
}

/// A world knob with retired defaults is one a loaded world can take changed, and is not
/// rescaled with the voxel (a rescaled saved value would never equal the retired one).
#[test]
fn every_world_knob_with_retired_defaults_is_one_a_loaded_world_takes() {
    let rows: Vec<_> = registry::world().rows().iter().filter(|r| r.has_retired_defaults()).collect();
    assert!(!rows.is_empty());
    for row in rows {
        assert!(World::loaded_knob_admitted(&row.path), "`{}` has retired defaults but a loaded world refuses it", row.path);
        assert_eq!(row.scale, registry::Scale::None, "`{}`", row.path);
    }
}

const DEFAULTS_RECORD: &str = include_str!("../../../cubarium-voxel-sim/params/defaults.txt");

/// The guard on a default changing (SAVE-DEFAULTS): the world's code defaults match the
/// generated defaults record. A failure names the knob, says whether saves holding the old
/// value follow (`Row::retired`), and how to regenerate the dump.
#[test]
fn the_world_defaults_are_the_ones_the_parameter_dump_shows() {
    let moved = registry::world().defaults_moved_since(&Config::default(), DEFAULTS_RECORD).unwrap();
    assert!(moved.is_empty(), "{}", moved.join("\n"));
}

#[test]
fn the_defaults_record_agrees_with_the_parameter_markdown_when_shipped() {
    let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR")
        .unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let design = std::path::PathBuf::from(manifest_dir).join("../../design");
    if !design.try_exists().unwrap() {
        eprintln!("skipped defaults record / Markdown comparison: design/ is absent");
        return;
    }
    let markdown = std::fs::read_to_string(design.join("parameters.md")).unwrap();
    let projected = registry::defaults_record_from_markdown(&markdown).unwrap();
    assert_eq!(projected.lines().count(), DEFAULTS_RECORD.lines().count(), "default row counts differ");
    for (markdown, recorded) in projected.lines().zip(DEFAULTS_RECORD.lines()) {
        assert_eq!(markdown, recorded, "Markdown and defaults record disagree");
    }
}
