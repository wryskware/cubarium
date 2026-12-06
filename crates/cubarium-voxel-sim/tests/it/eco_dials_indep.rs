//! ECO-TESTS (independent), the ecology dials (CLOCK-KNOBS): a world's plant and animal rates
//! follow its six inputs (day length, daylight share, plant night factor, biological year,
//! `world.ecology.k_metab_over_day`, `world.ecology.p_world`) on the tools' route
//! (`Params::resolve_over`); explicit rates win in any order; no change gives the code
//! defaults; a save without `world.ecology` loads with the default dials; off and local day
//! clocks and a zero biological year resolve to finite, non-zero rates.
//!
//! Expectations come from the stated laws, not from current output: every arm sets its own
//! inputs explicitly and only ratios between arms are checked (no shipped rate is pinned).
//! - per-second animal upkeep is (daily need) / (day seconds), the daily need set by the
//!   metabolic ratio and the daylight share alone, so a day twice as long halves it; movement
//!   cost and bite rate are fixed multiples of upkeep; lifespan counts biological years;
//! - a whole world day's spend is upkeep x (daylight share awake + the night asleep at
//!   `sleep_upkeep` x upkeep), and the dials define it as proportional to `k_metab_over_day`;
//! - photosynthetic assimilation is proportional to `p_world`, which no animal reads.
//!
//! Tolerance: a ratio of two `f64` rates built by a handful of products and quotients; 1e-9
//! relative is far above rounding (~1e-15) and far below any real change (factor 2).

use cubarium_voxel::Config;
use cubarium_voxel::weather::{DayClock, DayMode, EcologyScale};
use cubarium_voxel_fauna::{FaunaConfig, Founder};
use cubarium_voxel_flora::{FloraConfig, Species};
use cubarium_voxel_sim::params::{Layers, Params};

const REL: f64 = 1e-9;

fn doc(text: &str) -> toml::Table {
    text.parse().expect("test TOML")
}

fn resolve(file: Option<&str>, sets: &[String]) -> Params {
    Params::resolve(&Layers { file: file.map(doc), sets: sets.to_vec(), ..Layers::default() })
        .unwrap_or_else(|e| panic!("resolves ({file:?}, {sets:?}): {e}"))
}

fn sets(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|s| s.to_string()).collect()
}

/// Every lineage that moves and eats: the sessile tree-guard colony has no body upkeep of its own.
fn animals() -> impl Iterator<Item = Founder> {
    Founder::ALL.into_iter().filter(|f| *f != Founder::Colony)
}

/// Every photosynthetic stand species: glowcap is the saprotroph.
fn green() -> impl Iterator<Item = Species> {
    Species::ALL.into_iter().filter(|s| *s != Species::Glowcap)
}

fn assert_ratio(got: f64, base: f64, want: f64, what: &str) {
    assert!(base.is_finite() && base > 0.0, "{what}: the base arm's rate is {base}");
    let r = got / base;
    assert!((r - want).abs() <= REL * want.abs().max(1.0), "{what}: ratio {r}, want {want} ({got} over {base})");
}

/// **A day twice as long, the biological year in seconds held equal**: every animal's per-second
/// upkeep, movement cost and bite rate halve; its lifespan does not move.
#[test]
fn a_day_twice_as_long_halves_animal_per_second_rates_and_keeps_lifespan() {
    // 12-min day x 40 days and 24-min day x 20 days: both 28,800 s of biological year.
    let short = resolve(None, &sets(&["world.day.length_min=12.0", "world.day.daylight=0.6", "world.climate.bio_year_days=40.0"]));
    let long = resolve(None, &sets(&["world.day.length_min=24.0", "world.day.daylight=0.6", "world.climate.bio_year_days=20.0"]));
    for f in animals() {
        let (a, b) = (short.fauna.founder(f), long.fauna.founder(f));
        assert_ratio(b.core.maintenance_per_s, a.core.maintenance_per_s, 0.5, &format!("{f:?} upkeep"));
        assert_ratio(b.motor_respiration_per_s, a.motor_respiration_per_s, 0.5, &format!("{f:?} movement cost"));
        assert_ratio(b.gut.bite_per_body_s, a.gut.bite_per_body_s, 0.5, &format!("{f:?} bite rate"));
        assert_ratio(b.core.lifespan_median_s, a.core.lifespan_median_s, 1.0, &format!("{f:?} lifespan"));
    }
}

/// **`p_world` doubled** (in the preset file): every photosynthetic plant's assimilation doubles,
/// the latticevine's too, and the animal layer is exactly the same.
#[test]
fn p_world_doubled_doubles_every_green_plant_and_changes_no_animal() {
    let low = resolve(Some("[world.ecology]\np_world = 4.0\n"), &[]);
    let high = resolve(Some("[world.ecology]\np_world = 8.0\n"), &[]);
    assert_eq!((low.world.ecology.p_world, high.world.ecology.p_world), (4.0, 8.0), "the file's dial is kept");
    for s in green() {
        assert_ratio(high.flora.species(s).assimilation, low.flora.species(s).assimilation, 2.0, &format!("{s:?} assimilation"));
    }
    assert_ratio(high.flora.latticevine.assimilation, low.flora.latticevine.assimilation, 2.0, "latticevine assimilation");
    assert!(high.fauna == low.fauna, "p_world reached the animal layer");
}

/// **`k_metab_over_day` halved**: what an animal spends over one whole world day, awake by
/// daylight at its upkeep and asleep by night at `sleep_upkeep` x its upkeep, halves; its
/// lifespan does not move.
#[test]
fn k_metab_halved_halves_a_whole_days_spend_and_keeps_lifespan() {
    let daylight = 0.6;
    let base = ["world.day.length_min=12.0", "world.day.daylight=0.6", "world.climate.bio_year_days=40.0"];
    let full = resolve(None, &sets(&[&base[..], &["world.ecology.k_metab_over_day=1.2"]].concat()));
    let half = resolve(None, &sets(&[&base[..], &["world.ecology.k_metab_over_day=0.6"]].concat()));
    let day_s = 12.0 * 60.0;
    let spend = |p: &Params, f: Founder| {
        let ph = p.fauna.founder(f);
        let upkeep = ph.core.maintenance_per_s;
        upkeep * day_s * daylight + ph.sleep_upkeep * upkeep * day_s * (1.0 - daylight)
    };
    for f in animals() {
        assert_ratio(spend(&half, f), spend(&full, f), 0.5, &format!("{f:?} whole-day spend"));
        assert_ratio(
            half.fauna.founder(f).core.lifespan_median_s,
            full.fauna.founder(f).core.lifespan_median_s,
            1.0,
            &format!("{f:?} lifespan"),
        );
    }
}

/// **An explicit rate wins over the inputs, whatever the order of the `set=` lines**: a `[fauna]`
/// and `[flora]` value in the file and a `fauna.*` set= line keep their values while
/// `world.*` lines that change their inputs come before or after them; a rate nobody set
/// follows the inputs (so the world lines did apply).
#[test]
fn explicit_rates_survive_input_changes_in_either_order() {
    let file = "[fauna.founders.frondgrazer.core]\nmaintenance_per_s = 0.0011\n\
                [flora.bloomcrown]\nassimilation = 0.0077\n";
    let world = ["world.day.length_min=24.0", "world.ecology.p_world=12.0"];
    let set = "fauna.founders.loftstrider.core.maintenance_per_s=0.0022";
    let before = resolve(Some(file), &sets(&[set, world[0], world[1]]));
    let after = resolve(Some(file), &sets(&[world[0], world[1], set]));
    let reference = resolve(Some(file), &sets(&["world.day.length_min=12.0"]));
    for (order, p) in [("explicit first", &before), ("explicit last", &after)] {
        assert_eq!(p.fauna.founder(Founder::Browser).core.maintenance_per_s, 0.0011, "{order}: the file's [fauna] rate");
        assert_eq!(p.flora.bloomcrown.assimilation, 0.0077, "{order}: the file's [flora] rate");
        assert_eq!(p.fauna.founder(Founder::Loftstrider).core.maintenance_per_s, 0.0022, "{order}: the set= rate");
        // The day lines did apply: an unset animal rate halves against a 12-min day.
        assert_ratio(
            p.fauna.founder(Founder::Seedporter).core.maintenance_per_s,
            reference.fauna.founder(Founder::Seedporter).core.maintenance_per_s,
            0.5,
            &format!("{order}: an unset animal rate"),
        );
    }
    assert!(before == after, "the order of set= lines changed the result");
}

/// **No input changed gives exactly the code defaults**: nothing at all, and each of the six
/// inputs set to the value the default world already has.
#[test]
fn unchanged_inputs_resolve_to_exactly_the_code_defaults() {
    let defaults = Params::defaults();
    assert_eq!(defaults.flora, FloraConfig::default());
    assert_eq!(defaults.fauna, FaunaConfig::default());
    assert!(resolve(None, &[]) == defaults, "an empty resolution moved a rate");
    let w = Config::default();
    let same = vec![
        format!("world.day.length_min={:?}", w.day.length_min),
        format!("world.day.daylight={:?}", w.day.daylight),
        format!("world.day.plant_night_factor={:?}", w.day.plant_night_factor),
        format!("world.climate.bio_year_days={:?}", w.climate.bio_year_days),
        format!("world.ecology.k_metab_over_day={:?}", w.ecology.k_metab_over_day),
        format!("world.ecology.p_world={:?}", w.ecology.p_world),
    ];
    let p = resolve(None, &same);
    assert!(p.flora == defaults.flora, "the six inputs at their own values moved a plant rate");
    assert!(p.fauna == defaults.fauna, "the six inputs at their own values moved an animal rate");
}

/// **A save written without `world.ecology` loads with the default dials**, everything else as
/// saved (the saved world had other dials and a 24-min day before the key was taken out).
#[test]
fn a_save_without_world_ecology_loads_with_the_default_dials() {
    use ciborium::Value;
    use cubarium_voxel::statecodec::{decode_prefix, encode};
    let cfg = Config {
        width: 4,
        height: 4,
        depth: 4,
        voxel_m: 0.25,
        day: DayClock { length_min: 24.0, ..DayClock::default() },
        ecology: EcologyScale { k_metab_over_day: 0.75, p_world: 12.0 },
        ..Config::default()
    };
    let saved = cubarium_voxel::World::empty(cfg.clone()).save();
    let (mut env, rest): (Value, &[u8]) = decode_prefix(&saved).expect("a world save is a named envelope");
    assert!(rest.is_empty());
    let Value::Map(top) = &mut env else { panic!("the envelope is a map") };
    let (_, Value::Bytes(bytes)) = top.iter_mut().find(|(k, _)| k.as_text() == Some("config")).expect("a config entry") else {
        panic!("the config is a binary entry")
    };
    let mut config: Value = ciborium::from_reader(&bytes[..]).expect("the config is CBOR");
    let Value::Map(fields) = &mut config else { panic!("a config document is a map") };
    let n = fields.len();
    fields.retain(|(k, _)| k.as_text() != Some("ecology"));
    assert_eq!(fields.len() + 1, n, "this build's save names `ecology` once at the top level");
    bytes.clear();
    ciborium::into_writer(&config, &mut *bytes).unwrap();
    let old = encode(&env);

    let loaded = cubarium_voxel::World::load(&old).expect("a save without world.ecology loads");
    assert_eq!(loaded.config().ecology, EcologyScale::default(), "the default dials");
    assert_eq!(*loaded.config(), Config { ecology: EcologyScale::default(), ..cfg }, "everything else as saved");
}

/// **A saved world comes back with the rates it was saved with and its two dials**, through a
/// real save directory (`saved::save` / `saved::load`): derived rates from non-default dials and
/// a 24-min day, and one explicit rate, none re-derived or reset on load.
#[test]
fn a_save_directory_brings_back_its_rates_and_dials() {
    let p = resolve(
        Some("[world]\nwidth = 4\nheight = 4\ndepth = 4\nvoxel_m = 0.25\n[world.day]\nlength_min = 24.0\n\
              [world.ecology]\nk_metab_over_day = 0.9\np_world = 9.0\n"),
        &sets(&["fauna.founders.seedporter.core.maintenance_per_s=0.0033"]),
    );
    assert!(p.fauna != FaunaConfig::default() && p.flora != FloraConfig::default(), "fixture: rates off the defaults");
    let world = cubarium_voxel::World::empty(p.world.clone());
    let flora = cubarium_voxel_flora::Flora::new(p.flora_for_world());
    let fauna = cubarium_voxel_fauna::Fauna::new(p.fauna.clone());
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("eco_dials_indep_save");
    let _ = std::fs::remove_dir_all(&dir);
    cubarium_voxel_sim::saved::save(&dir, &world, &flora, &fauna, 0).expect("saves");
    let back = cubarium_voxel_sim::saved::load(&dir, &[]);
    let _ = std::fs::remove_dir_all(&dir);
    let back = back.expect("loads");
    assert_eq!(back.world.config().ecology, EcologyScale { k_metab_over_day: 0.9, p_world: 9.0 }, "the dials");
    assert_eq!(back.world.config().day.length_min, 24.0);
    assert!(back.flora.config() == flora.config(), "the plant rates as saved");
    assert!(back.fauna.config() == fauna.config(), "the animal rates as saved");
    assert_eq!(back.fauna.config().founder(Founder::Seedporter).core.maintenance_per_s, 0.0033, "the explicit rate");
}

/// Every derived rate the edges could zero or blow up: finite and above zero.
fn rates_are_finite_and_positive(p: &Params, what: &str) {
    let ok = |v: f64, name: &str| assert!(v.is_finite() && v > 0.0, "{what}: {name} = {v}");
    for f in animals() {
        let ph = p.fauna.founder(f);
        ok(ph.core.maintenance_per_s, &format!("{f:?} upkeep"));
        ok(ph.motor_respiration_per_s, &format!("{f:?} movement cost"));
        ok(ph.gut.bite_per_body_s, &format!("{f:?} bite rate"));
        ok(ph.core.lifespan_median_s, &format!("{f:?} lifespan"));
        ok(ph.core.growth_max_per_s, &format!("{f:?} growth"));
        ok(ph.sleep_upkeep, &format!("{f:?} sleep upkeep"));
    }
    for s in green() {
        let sc = p.flora.species(s);
        ok(sc.assimilation, &format!("{s:?} assimilation"));
        ok(sc.maintenance, &format!("{s:?} upkeep"));
        ok(sc.senescence, &format!("{s:?} senescence"));
        ok(sc.foliage_rate, &format!("{s:?} foliage rate"));
    }
    ok(p.flora.latticevine.assimilation, "latticevine assimilation");
    ok(p.flora.film_growth_per_s, "glassfilm growth");
    ok(p.flora.decomposition, "litter decomposition");
    ok(p.flora.wood_decomposition, "wood decomposition");
}

/// **Edges**: a day clock that is off, one that is local, and a zero biological year resolve
/// (no panic, no error) to rates that are all finite and above zero.
#[test]
fn off_and_local_clocks_and_a_zero_year_resolve_to_finite_nonzero_rates() {
    rates_are_finite_and_positive(&Params::defaults(), "fixture: the defaults");
    let with = |f: &dyn Fn(&mut Config)| {
        let mut world = Config::default();
        f(&mut world);
        Params::resolve_over(Params { world, ..Params::defaults() }, &Layers::default())
    };
    let cases: [(&str, Box<dyn Fn(&mut Config)>); 3] = [
        ("an off clock", Box::new(|w| w.day.mode = DayMode::Off)),
        ("a local clock", Box::new(|w| w.day.mode = DayMode::Local)),
        ("a zero biological year", Box::new(|w| w.climate.bio_year_days = 0.0)),
    ];
    for (what, f) in &cases {
        let p = with(f.as_ref()).unwrap_or_else(|e| panic!("{what}: resolution refused: {e}"));
        rates_are_finite_and_positive(&p, what);
    }
    // The same zero year as a set= line.
    rates_are_finite_and_positive(&resolve(None, &sets(&["world.climate.bio_year_days=0.0"])), "set= bio_year_days=0");
}
