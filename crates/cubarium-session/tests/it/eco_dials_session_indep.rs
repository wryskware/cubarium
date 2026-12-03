//! ECO-TESTS (independent), the ecology dials on the app's route (`SimParams`, CLOCK-KNOBS): the
//! same laws as the tools' route (`cubarium-voxel-sim/tests/it/eco_dials_indep.rs`), through the
//! world a config file's `[world]` builds, its `[flora]` / `[fauna]` tables and `set=` lines.
//!
//! Each arm sets its inputs explicitly and only ratios are checked: per-second animal upkeep
//! is a daily need over the day's seconds, so a day twice as long halves it; assimilation is
//! proportional to `p_world`. 1e-9 relative is far above rounding and far below a factor 2.

use cubarium_session::SimParams;
use cubarium_voxel::Config;
use cubarium_voxel_fauna::{FaunaConfig, Founder};
use cubarium_voxel_flora::FloraConfig;
use cubarium_voxel_sim::params::Params;

fn sim(world: Config, file: &str) -> SimParams {
    let t: toml::Table = file.parse().expect("test TOML");
    let table = |k: &str| t.get(k).and_then(|v| v.as_table()).cloned().unwrap_or_default();
    SimParams { world, flora: table("flora"), fauna: table("fauna"), ..SimParams::default() }
}

fn resolve(s: &SimParams, sets: &[&str]) -> Params {
    let sets: Vec<String> = sets.iter().map(|x| x.to_string()).collect();
    s.resolve_sets(&sets).unwrap_or_else(|e| panic!("resolves with {sets:?}: {e:#}"))
}

fn world(length_min: f64, bio_year_days: f64) -> Config {
    let mut w = Config::default();
    w.day.length_min = length_min;
    w.day.daylight = 0.6;
    w.climate.bio_year_days = bio_year_days;
    w
}

fn ratio(got: f64, base: f64, want: f64, what: &str) {
    assert!(base.is_finite() && base > 0.0, "{what}: base {base}");
    let r = got / base;
    assert!((r - want).abs() <= 1e-9 * want, "{what}: ratio {r}, want {want}");
}

/// **The app's world sets the clocks**: a `[world]` with a day twice as long (the biological year
/// in seconds held equal) halves an animal's upkeep, movement cost and bite rate and keeps its
/// lifespan; the file's explicit `[fauna]` rate is kept.
#[test]
fn the_app_route_derives_from_its_world_and_keeps_explicit_tables() {
    let file = "[fauna.founders.frondgrazer.core]\nmaintenance_per_s = 0.0011\n";
    let short = resolve(&sim(world(12.0, 40.0), file), &[]);
    let long = resolve(&sim(world(24.0, 20.0), file), &[]);
    for f in [Founder::Seedporter, Founder::Lanternjaw, Founder::Bellwing] {
        let (a, b) = (short.fauna.founder(f), long.fauna.founder(f));
        ratio(b.core.maintenance_per_s, a.core.maintenance_per_s, 0.5, &format!("{f:?} upkeep"));
        ratio(b.motor_respiration_per_s, a.motor_respiration_per_s, 0.5, &format!("{f:?} movement cost"));
        ratio(b.gut.bite_per_body_s, a.gut.bite_per_body_s, 0.5, &format!("{f:?} bite rate"));
        ratio(b.core.lifespan_median_s, a.core.lifespan_median_s, 1.0, &format!("{f:?} lifespan"));
    }
    for p in [&short, &long] {
        assert_eq!(p.fauna.founder(Founder::Browser).core.maintenance_per_s, 0.0011, "the [fauna] table's rate");
    }
}

/// **`set=` on the app's route**: `world.*` lines change the derived rates (a 24-min day halves
/// upkeep, `p_world` doubled doubles assimilation) and an explicit `fauna.*` / `[flora]` rate keeps
/// its value whichever side of them it comes; the two orders give the same parameter set.
#[test]
fn app_route_set_lines_derive_and_explicit_rates_win_in_either_order() {
    let file = "[flora.springturf]\nassimilation = 0.0066\n";
    let mut w = world(12.0, 40.0);
    w.ecology.p_world = 4.0;
    let s = sim(w, file);
    let base = resolve(&s, &[]);
    let set = "fauna.founders.loftstrider.core.maintenance_per_s=0.0022";
    let first = resolve(&s, &[set, "world.day.length_min=24.0", "world.climate.bio_year_days=20.0", "world.ecology.p_world=8.0"]);
    let last = resolve(&s, &["world.day.length_min=24.0", "world.climate.bio_year_days=20.0", "world.ecology.p_world=8.0", set]);
    for (order, p) in [("explicit first", &first), ("explicit last", &last)] {
        assert_eq!(p.fauna.founder(Founder::Loftstrider).core.maintenance_per_s, 0.0022, "{order}: the set= rate");
        assert_eq!(p.flora.springturf.assimilation, 0.0066, "{order}: the [flora] rate");
        assert_eq!((p.world.day.length_min, p.world.ecology.p_world), (24.0, 8.0), "{order}: the world lines applied");
        ratio(
            p.fauna.founder(Founder::Seedporter).core.maintenance_per_s,
            base.fauna.founder(Founder::Seedporter).core.maintenance_per_s,
            0.5,
            &format!("{order}: an unset animal's upkeep"),
        );
        // Bio year held at 28,800 s and the daylight share equal, so sunlit seconds are equal:
        // the plant ratio is p_world's alone.
        ratio(p.flora.bloomcrown.assimilation, base.flora.bloomcrown.assimilation, 2.0, &format!("{order}: an unset plant's assimilation"));
    }
    assert!(first == last, "the order of set= lines changed the result");
}

/// **No input changed on the app's route gives exactly the code defaults**: the default world
/// with no tables and no lines.
#[test]
fn the_app_route_with_nothing_changed_gives_the_code_defaults() {
    let p = resolve(&sim(Config::default(), ""), &[]);
    assert!(p.flora == FloraConfig::default(), "a plant rate moved");
    assert!(p.fauna == FaunaConfig::default(), "an animal rate moved");
}
