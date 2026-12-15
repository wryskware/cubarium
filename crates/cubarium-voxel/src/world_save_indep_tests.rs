//! WORLD-SAVE-TESTS: an independent pass over the world's named save (schema 30) and its
//! reader for today's positional saves (schema 29).
//!
//! The requirement is Wrysk's save rule: state is saved by field name, so a field added later
//! with a default does not break old saves; every save that loaded before still loads; a save
//! holds one consistent state. Expectations here come from that rule and from the parent
//! commit's `World` (8f844aa39^, `crates/cubarium-voxel/src/world.rs`), never from what the new
//! writer prints.

use ciborium::Value;

use crate::weather::{Cause, EventRecord, Front, RainMode, Spell, SpellKind, Strike, Sun, Weather, WeatherCounts};
use crate::{Config, Ledger, Material, World};

type Map = Vec<(Value, Value)>;

/// **The world's saved fields, from the parent commit**: every field of the schema-29 `World`
/// without `#[serde(skip)]`, in its declaration order (read from
/// `git show 8f844aa39^:crates/cubarium-voxel/src/world.rs`). Not taken from `State`.
const SAVED: [&str; 17] = [
    "material",
    "free",
    "soil",
    "aquifer_m3",
    "atmosphere_m3",
    "cloud_m3",
    "reservoir_m3",
    "weather",
    "outlet_open",
    "tick",
    "terrain_version",
    "ledger",
    "outlet_cell",
    "spring_cell",
    "lake_drain",
    "lake_datum_y",
    "pipe_flow",
];

/// The saved fields an older save may lack: `lake_drain` and `lake_datum_y` had
/// `#[serde(default)]` in the parent; the two optional cells may default too (an absent
/// `Option` is a plausible older save). Every other field a schema-30 save always holds.
const MAY_DEFAULT: [&str; 4] = ["outlet_cell", "spring_cell", "lake_drain", "lake_datum_y"];

/// Which saved fields of `a` and `b` differ. The destructuring is exhaustive on purpose: a
/// field added to `World` stops this compiling until it is named here, as saved (and then in
/// [`SAVED`] and a case of [`every_saved_field_survives_a_save_alone`]) or as a cache.
fn differing(a: &World, b: &World) -> Vec<&'static str> {
    let World {
        config,
        material,
        free,
        soil,
        aquifer_m3,
        atmosphere_m3,
        cloud_m3,
        reservoir_m3,
        weather,
        outlet_open,
        tick,
        terrain_version,
        ledger,
        outlet_cell,
        spring_cell,
        lake_drain,
        lake_datum_y,
        pipe_flow,
        // Caches and per-tick scratch, `#[serde(skip)]` in the parent.
        spring_tick_m3: _,
        wet: _,
        void_runs: _,
        solid: _,
        water_every: _,
        sky_memo: _,
        water_scratch: _,
        water_sleep: _,
        seep_sites: _,
        raised_seal: _,
        solid_log: _,
        sky_capture: _,
    } = a;
    let mut d = Vec::new();
    let mut check = |same: bool, name: &'static str| {
        if !same {
            d.push(name);
        }
    };
    check(*config == b.config, "config");
    check(**material == *b.material, "material");
    check(free[..] == b.free[..], "free");
    check(*soil == b.soil, "soil");
    check(aquifer_m3.to_bits() == b.aquifer_m3.to_bits(), "aquifer_m3");
    check(atmosphere_m3.to_bits() == b.atmosphere_m3.to_bits(), "atmosphere_m3");
    check(cloud_m3.to_bits() == b.cloud_m3.to_bits(), "cloud_m3");
    check(reservoir_m3.to_bits() == b.reservoir_m3.to_bits(), "reservoir_m3");
    check(*weather == b.weather, "weather");
    check(*outlet_open == b.outlet_open, "outlet_open");
    check(*tick == b.tick, "tick");
    check(*terrain_version == b.terrain_version, "terrain_version");
    check(*ledger == b.ledger, "ledger");
    check(*outlet_cell == b.outlet_cell, "outlet_cell");
    check(*spring_cell == b.spring_cell, "spring_cell");
    check(*lake_drain == b.lake_drain, "lake_drain");
    check(*lake_datum_y == b.lake_datum_y, "lake_datum_y");
    check(*pipe_flow == b.pipe_flow, "pipe_flow");
    d
}

fn assert_same(back: &World, want: &World, what: &str) {
    let d = differing(back, want);
    assert!(d.is_empty() && back == want, "{what}: these fields came back different: {d:?}");
}

/// A 6 × 4 × 2 closed-budget world with bedrock, a little soil, rock and air, set by hand.
fn base() -> World {
    let c = Config { width: 6, height: 4, depth: 2, closed_water_budget: true, ..Config::default() };
    let mut w = World::empty(c.clone());
    let mat = std::sync::Arc::make_mut(&mut w.material);
    for (x, z) in [(1, 0), (2, 0), (2, 1)] {
        mat[c.index(x, 1, z)] = Material::Soil;
    }
    mat[c.index(3, 1, 0)] = Material::Rock;
    w.soil = crate::soil::Soil::build(&c, &w.material);
    w.rebuild_active_sets();
    w
}

/// Every weather field set away from a fresh world's value, distinct from one another. A
/// struct literal, so a new weather field must be given a value here.
fn busy_weather() -> Weather {
    let event = EventRecord {
        mode: RainMode::Downpour,
        cause: Cause::Forced,
        start_tick: 301,
        end_tick: 302,
        rh: 0.91,
        moisture: 0.37,
        temperature_c: 11.5,
        day_phase: 0.61,
        since_previous_s: Some(42.5),
        volume_m3: 0.0123,
    };
    Weather {
        sun: Sun { phase: 0.3, rise: 0.27, set: 0.74, elevation: 0.2, daylight: 0.8 },
        temp_c: 13.25,
        drift_c: -0.75,
        front: Some(Front { start_tick: 290, depth_c: -3.5 }),
        rain_cool_c: 0.6,
        smooth_c: 12.0,
        cooling_c_per_h: 1.75,
        mode: RainMode::Downpour,
        event: Some(event),
        gap_until: 9_001,
        last_end: Some(250),
        fog: 0.4,
        last_strike: Some(Strike { tick: 299, x: 4, z: 1, seed: 1234 }),
        next_strike: 777,
        last_finished: Some(EventRecord { mode: RainMode::Drizzle, cause: Cause::Natural, since_previous_s: None, ..event }),
        swell: 0.33,
        stream_m3_s: 0.0021,
        season_c: 2.5,
        cloud_mode: RainMode::Shower,
        cloud_rain_m_s: 3e-6,
        counts: WeatherCounts {
            drizzles: 1,
            showers: 2,
            downpours: 3,
            forced: 4,
            gap_blocked: [5, 6, 7],
            strikes: 8,
            rain_by_mode_m3: [0.1, 0.2, 0.3],
            rain_by_quarter_m3: [0.4, 0.5, 0.6, 0.7],
            events_finished: 9,
            max_rh: 0.97,
        },
        // RAIN-SPELLS' spell machine came after schema 29, which never held it: its own case
        // below ("weather (spell)") sets it and goes through the named saves only.
        spell: Spell::default(),
        wall_clock_s: None,
        year_hold: None,
    }
}

/// A spell machine's state away from the default, every field distinct.
fn busy_spell() -> Spell {
    Spell { kind: SpellKind::StormFront, start_tick: 4_000, end_tick: 4_300, hard_from: 4_100, hard_to: 4_200, drawn: 7, rate_r0: 1.25, sky_in_m3: Some(2.5), fair_scale: 0.75 }
}

/// Every ledger term set, distinct. A struct literal: a new term must be given a value.
fn busy_ledger() -> Ledger {
    Ledger {
        rain_in: 1.0,
        user_in: 2.0,
        evaporation_out: 3.0,
        outlet_out: 4.0,
        transpiration_out: 5.0,
        displaced_out: 6.0,
        initial_stored: 7.0,
        atmosphere_in: 8.0,
        atmosphere_out: 9.0,
        user_atmosphere_in: 10.0,
        initial_atmosphere: 11.0,
        rain_events: 12,
        reentry_in: 13.0,
        condensed: 14.0,
        cloud_evaporated: 15.0,
        cloud_rain: 16.0,
        core_seep: 17.0,
        core_pumped: 18.0,
        // DRY-SOIL's term postdates schema 29: its own case sets it (named saves only).
        soil_evaporation_out: 0.0,
        core_drawn: 0.0,
        core_returned: 0.0,
    }
}

/// **Every saved field is carried, alone.** For each field of the schema-29 state (the
/// parent's list, [`SAVED`]; the nested structs by exhaustive literals), a world that differs
/// from [`base`] only there saves and loads with the difference intact — through the named
/// save and through the schema-29 converter. A field the writer drops or defaults, or the
/// converter maps to the wrong place, fails here by name.
#[test]
fn every_saved_field_survives_a_save_alone() {
    type Edit = fn(&mut World);
    let cases: Vec<(&str, Edit)> = vec![
        ("material", |w| {
            let i = w.config.index(4, 2, 1);
            std::sync::Arc::make_mut(&mut w.material)[i] = Material::TimberWall;
            w.soil = crate::soil::Soil::build(&w.config, &w.material);
        }),
        ("free", |w| {
            let i = w.config.index(0, 2, 0);
            w.free.set(i, 0.375);
            w.rebuild_active_sets();
        }),
        ("soil (pore water)", |w| {
            let i = w.config.index(2, 1, 1);
            assert!(w.add_pore_at(i, 2e-5) > 0.0, "the soil cell takes water");
        }),
        ("soil (saturated rows)", |w| w.soil.sat_rows = 1),
        ("soil (layering)", |w| {
            w.config.soil_layer_max = 2;
            w.config.soil_layer_first_rows = 3;
            w.soil = crate::soil::Soil::build(&w.config, &w.material);
        }),
        ("aquifer_m3", |w| w.aquifer_m3 = 0.625),
        ("atmosphere_m3", |w| w.atmosphere_m3 = 0.5),
        ("cloud_m3", |w| w.cloud_m3 = 0.25),
        ("reservoir_m3", |w| w.reservoir_m3 = 0.125),
        ("weather", |w| w.weather = busy_weather()),
        ("weather (spell)", |w| w.weather.spell = busy_spell()),
        ("outlet_open", |w| w.outlet_open = !w.outlet_open),
        ("tick", |w| w.tick = 4_242),
        ("terrain_version", |w| w.terrain_version = 17),
        ("ledger", |w| w.ledger = busy_ledger()),
        ("ledger (soil evaporation)", |w| w.ledger.soil_evaporation_out = 19.0),
        ("ledger (the Core's draw)", |w| w.ledger.core_drawn = 20.0),
        ("ledger (the Core's return)", |w| w.ledger.core_returned = 21.0),
        ("outlet_cell", |w| w.outlet_cell = Some((1, 2, 0))),
        ("spring_cell", |w| w.spring_cell = Some((5, 3, 1))),
        ("lake_drain", |w| w.lake_drain = vec![(0, 2, 1), (4, 3, 0)]),
        ("lake_datum_y", |w| w.lake_datum_y = Some(3)),
        ("pipe_flow (x)", |w| {
            let plane = (w.config.width * w.config.depth) as usize;
            w.pipe_flow.x = (0..plane).map(|i| 0.25 - i as f64 / 16.0).collect();
            w.pipe_flow.z = vec![0.0; plane];
        }),
        ("pipe_flow (z)", |w| {
            let plane = (w.config.width * w.config.depth) as usize;
            w.pipe_flow.x = vec![0.0; plane];
            w.pipe_flow.z = (0..plane).map(|i| i as f64 / 9.0).collect();
        }),
        ("pipe_flow (speed)", |w| w.pipe_flow.speed = 1.5),
    ];
    // Every field of the parent's list has a case of its own.
    for field in SAVED {
        assert!(cases.iter().any(|(n, _)| n.split(' ').next() == Some(field)), "no case for `{field}`");
    }
    let base = base();
    for (name, edit) in cases {
        let mut w = base.clone();
        edit(&mut w);
        assert!(!differing(&w, &base).is_empty(), "{name}: the edit changed nothing");
        // Schema 29 predates the spell machine and DRY-SOIL's ledger term: a converted save
        // takes them at their defaults.
        let schema29 = !name.starts_with("weather (spell)") && !name.starts_with("ledger (soil evaporation)")
            && !name.starts_with("ledger (the Core's draw)") && !name.starts_with("ledger (the Core's return)");
        for (form, bytes) in [
            ("the named save", Some(w.save())),
            ("a schema-29 save", schema29.then(|| super::v29::encode_for_tests(&w))),
            ("a compressed named save", Some(crate::savefile::compress(&w.save()))),
        ] {
            let Some(bytes) = bytes else { continue };
            let back = World::load(&bytes).unwrap_or_else(|e| panic!("{name} through {form}: {e:#}"));
            assert_same(&back, &w, &format!("{name} through {form}"));
        }
    }
}

/// A named save's `world` map (and the envelope's top map), as generic values.
fn envelope(bytes: &[u8]) -> Map {
    match rmp_serde::from_slice::<Value>(bytes).expect("a named save reads as MessagePack") {
        Value::Map(m) => m,
        other => panic!("the envelope is not a map: {other:?}"),
    }
}

fn entry<'a>(m: &'a mut Map, key: &str) -> &'a mut Value {
    &mut m.iter_mut().find(|(k, _)| k.as_text() == Some(key)).unwrap_or_else(|| panic!("no `{key}`")).1
}

fn map<'a>(v: &'a mut Value, what: &str) -> &'a mut Map {
    match v {
        Value::Map(m) => m,
        other => panic!("{what} is not a map by name: {other:?}"),
    }
}

fn keys(m: &Map) -> std::collections::BTreeSet<String> {
    m.iter().map(|(k, _)| k.as_text().expect("keys are names").to_string()).collect()
}

/// The field names a type's own serde derive writes, read through a self-describing format
/// (`serde_json`): an independent list for the named writer's hand-written mirrors.
fn derive_keys<T: serde::Serialize>(v: &T) -> std::collections::BTreeSet<String> {
    match serde_json::to_value(v).unwrap() {
        serde_json::Value::Object(o) => o.keys().cloned().collect(),
        other => panic!("not a struct: {other}"),
    }
}

fn reencode(env: Map) -> Vec<u8> {
    crate::statecodec::encode(&Value::Map(env))
}

/// **The save is written by field name at every level.** The state's keys are exactly the
/// parent's saved fields; the soil's and the pipes' (whose named forms are written by hand)
/// are exactly what their own derives hold, read through JSON; the weather and the ledger are
/// maps by name too. The per-cell arrays are one binary entry each, one byte or one `f64` per
/// cell, not a value per cell.
#[test]
fn the_named_save_holds_every_state_field_by_name() {
    let w = rich();
    let mut env = envelope(&w.save());
    let state = map(entry(&mut env, "world"), "the state");
    let want: std::collections::BTreeSet<String> = SAVED.iter().copied()
        .chain(["sleep", "wall_clock_s", "terrain_log"]).map(str::to_owned).collect();
    assert_eq!(keys(state), want, "the named world state");
    assert_eq!(keys(map(entry(state, "soil"), "soil")), derive_keys(&w.soil), "the soil's fields");
    assert_eq!(keys(map(entry(state, "pipe_flow"), "pipe_flow")), derive_keys(&w.pipe_flow), "the pipes' fields");
    assert_eq!(keys(map(entry(state, "weather"), "weather")), derive_keys(&w.weather), "the weather's fields");
    assert_eq!(keys(map(entry(state, "ledger"), "ledger")), derive_keys(&w.ledger), "the ledger's fields");
    let cells = w.config.cells();
    match entry(state, "material") {
        Value::Bytes(b) => assert_eq!(b.len(), cells, "one byte per cell"),
        other => panic!("material is not one binary entry: {other:?}"),
    }
    match entry(state, "free") {
        Value::Bytes(b) => assert_eq!(b.len(), 8 * cells, "one f64 per cell"),
        other => panic!("free is not one binary entry: {other:?}"),
    }
}

/// [`base`] with something in every saved field.
fn rich() -> World {
    let mut w = base();
    let c = w.config.clone();
    w.free.set(c.index(0, 2, 0), 0.375);
    w.free.set(c.index(4, 3, 1), 1.0);
    assert!(w.add_pore_at(c.index(2, 1, 1), 2e-5) > 0.0);
    w.aquifer_m3 = 0.625;
    w.atmosphere_m3 = 0.5;
    w.cloud_m3 = 0.25;
    w.reservoir_m3 = 0.125;
    w.weather = busy_weather();
    w.outlet_open = true;
    w.tick = 4_242;
    w.terrain_version = 17;
    w.ledger = busy_ledger();
    w.outlet_cell = Some((1, 2, 0));
    w.spring_cell = Some((5, 3, 1));
    w.lake_drain = vec![(0, 2, 1), (4, 3, 0)];
    w.lake_datum_y = Some(3);
    let plane = (c.width * c.depth) as usize;
    w.pipe_flow.x = (0..plane).map(|i| 0.25 - i as f64 / 16.0).collect();
    w.pipe_flow.z = (0..plane).map(|i| i as f64 / 9.0).collect();
    w.pipe_flow.speed = 1.5;
    w.rebuild_active_sets();
    w
}

/// **A real world survives the format.** A generated closed-budget world opened with a shower
/// and stepped until it has standing and flowing water, wet soil and weather under way: saved
/// (named, and as the schema-29 writer wrote it), loaded, and stepped on equals the original
/// stepped on, field by field (cells, stores, ledger, weather, pipes). And the named encode
/// of it is the same bytes twice, and again after a load (saves are compared and hashed).
#[test]
fn a_stepped_world_loads_and_steps_on_as_the_original_through_both_formats() {
    // The shipped default preset on the session tests' tiny strip (32 × 24 × 4 at 0.25 m), its
    // lake gate open, a closed budget with a sky to rain from, and a shower that rains.
    let mut c = crate::recipe::Preset::find("default").expect("the default preset").config();
    c.width = 32;
    c.height = 24;
    c.depth = 4;
    if let crate::recipe::Landform::Staged(r) = &mut c.landform {
        r.water.min_lake_m2 = 0.0;
        r.water.min_tier_pools = 0;
    }
    c.closed_water_budget = true;
    c.initial_atmosphere_m3 = 2.0;
    c.rain_m_per_s = 1e-4;
    c.climate.opening_min_s = 5.0;
    c.climate.shower.rate_r0 = 1.0;
    c.seed = 11;
    let mut w = World::new(c);
    assert!(w.open_with_rain(), "the closed world opens with a shower");
    // And a pond poured on the ground (a player's water, booked as such), to stand and spread.
    for x in 0..32 {
        for z in 0..4 {
            crate::fixture::pour(&mut w, x, z, 1.5);
        }
    }
    // Standing: a cell a tenth full or more (a pool, not a film on the ground).
    let standing = |w: &World| w.free.iter().filter(|&&f| f >= 0.1).count();
    const TICKS: usize = 300;
    for _ in 0..TICKS {
        w.step_with(1);
    }
    let flowing = w.pipe_flow.speed > 0.0 && w.pipe_flow.x.iter().chain(&w.pipe_flow.z).any(|q| q.abs() > 1e-9);
    let wx = &w.weather.counts;
    let weather = wx.drizzles + wx.showers + wx.downpours > 0 && w.ledger.rain_in > 0.0;
    assert!(
        standing(&w) > 0 && flowing && w.pore_m3() > 0.0 && weather,
        "the fixture lives after {TICKS} ticks: standing cells {}, wettest cell {}, pipes speed {}, pore {} m³, rain {} m³",
        standing(&w),
        w.free.iter().copied().fold(0.0, f64::max),
        w.pipe_flow.speed,
        w.pore_m3(),
        w.ledger.rain_in
    );

    let named = w.save();
    assert_eq!(named, w.save(), "the named encode of one world is the same bytes twice");
    let schema29 = super::v29::encode_for_tests(&w);
    const ON: usize = 200;
    let mut original = w.clone();
    for _ in 0..ON {
        original.step_with(1);
    }
    for (form, bytes) in [("the named save", &named), ("a schema-29 save", &schema29)] {
        let mut back = World::load(bytes).unwrap_or_else(|e| panic!("{form}: {e:#}"));
        let expected;
        if bytes == &schema29 {
            // The positional writer predates RAIN-SPELLS' spell machine: it loads at its
            // default, and the machine draws a fair stretch from the tick it next steps.
            let mut as_saved = w.clone();
            as_saved.weather.spell = Default::default();
            assert_same(&back, &as_saved, &format!("{form}, as loaded"));
            // The positional writer predates water sleep history.
            let mut old = as_saved;
            old.water_sleep = Default::default();
            old.solid_log = Default::default();
            assert!(back.save() == old.save(), "{form}: the old default");
            for _ in 0..ON { old.step_with(1); }
            expected = old;
        } else {
            assert_same(&back, &w, &format!("{form}, as loaded"));
            assert!(back.save() == named, "{form}: a loaded world saves to the same bytes");
            expected = original.clone();
        }
        for _ in 0..ON {
            back.step_with(1);
        }
        assert_same(&back, &expected, &format!("{form}, {ON} ticks on"));
        assert_eq!(
            back.view().total_water_m3().to_bits(),
            expected.view().total_water_m3().to_bits(),
            "{form}: the water total {ON} ticks on"
        );
    }
}

/// Why `e` does not say damage, if it does not: a [`super::SchemaMismatch`], words that claim
/// another version, or words that name no damage.
fn not_damage(e: &anyhow::Error) -> Option<String> {
    let m = format!("{e:#}");
    if e.downcast_ref::<super::SchemaMismatch>().is_some() {
        return Some(format!("refused as another version: {m}"));
    }
    if m.contains("another version") {
        return Some(format!("the words claim another version: {m}"));
    }
    if !(m.contains("damage") || m.contains("invalid") || m.contains("not a voxel world")) {
        return Some(format!("the words do not say damage: {m}"));
    }
    None
}

fn says_damage(e: &anyhow::Error, what: &str) {
    if let Some(why) = not_damage(e) {
        panic!("{what}: {why}");
    }
}

/// Why `bytes` is not refused as damage, if it is not: it must give an error (never a world,
/// never a panic) that says damage and never another version.
fn damage_refusal(bytes: &[u8]) -> Option<String> {
    match std::panic::catch_unwind(|| World::load(bytes)) {
        Err(_) => Some("the load panicked".into()),
        Ok(Ok(_)) => Some("loaded as a world".into()),
        Ok(Err(e)) => not_damage(&e),
    }
}

/// A named save of `w` with its state edited by `f`.
fn edited(w: &World, f: impl FnOnce(&mut Map)) -> Vec<u8> {
    let mut env = envelope(&w.save());
    f(map(entry(&mut env, "world"), "the state"));
    reencode(env)
}

fn bytes_of<'a>(m: &'a mut Map, key: &str) -> &'a mut Vec<u8> {
    match entry(m, key) {
        Value::Bytes(b) => b,
        other => panic!("`{key}` is not binary: {other:?}"),
    }
}

/// **Damage is told apart from version.** A bad material code, a blob of the wrong length
/// (ragged `f64`s, a short array, a short soil array), a truncated file (raw, compressed and
/// positional), a MessagePack document that is not a world, and an empty file: each is
/// refused, says damage, never another version, never panics and never loads.
#[test]
fn damage_is_refused_as_damage_never_as_another_version() {
    let w = rich();
    let cells = w.config.cells();
    let mut wrong = Vec::new();
    let mut refused_as_damage = |bytes: &[u8], what: &str| {
        if let Some(why) = damage_refusal(bytes) {
            wrong.push(format!("{what}: {why}"));
        }
    };
    refused_as_damage(&edited(&w, |s| bytes_of(s, "material")[3] = 200), "a material byte no material has");
    refused_as_damage(&edited(&w, |s| bytes_of(s, "free").truncate(8 * cells - 5)), "ragged free water");
    refused_as_damage(&edited(&w, |s| bytes_of(s, "free").truncate(8 * (cells - 1))), "one cell short of free water");
    refused_as_damage(&edited(&w, |s| bytes_of(s, "material").truncate(cells - 1)), "one cell short of material");
    refused_as_damage(
        &edited(&w, |s| {
            let pipes = map(entry(s, "pipe_flow"), "pipe_flow");
            bytes_of(pipes, "x").truncate(8 * 3 + 2);
        }),
        "ragged pipe discharges",
    );
    refused_as_damage(
        &edited(&w, |s| {
            let pipes = map(entry(s, "pipe_flow"), "pipe_flow");
            let x = bytes_of(pipes, "x");
            x.truncate(x.len() - 8);
        }),
        "one column short of pipe discharges",
    );
    refused_as_damage(
        &edited(&w, |s| {
            let soil = map(entry(s, "soil"), "soil");
            let b = bytes_of(soil, "slots");
            b.truncate(b.len() - 3);
        }),
        "a short soil slot array",
    );

    let raw = w.save();
    let packed = crate::savefile::compress(&raw);
    let old = super::v29::encode_for_tests(&w);
    let mut cuts: Vec<usize> = (1..=12).collect();
    cuts.extend([raw.len() / 3, raw.len() / 2, raw.len() - 1]);
    for cut in cuts {
        refused_as_damage(&raw[..cut], &format!("the named save cut at byte {cut} of {}", raw.len()));
    }
    for cut in [packed.len() / 2, packed.len() - 1] {
        refused_as_damage(&packed[..cut], &format!("the compressed save cut at byte {cut}"));
    }
    for cut in [old.len() / 2, old.len() - 1] {
        refused_as_damage(&old[..cut], &format!("a schema-29 save cut at byte {cut}"));
    }

    let doc = |v: Value| crate::statecodec::encode(&v);
    let t = |s: &str| Value::Text(s.into());
    refused_as_damage(&doc(Value::Map(vec![(t("kind"), t("flora")), (t("stands"), Value::Integer(3.into()))])), "a MessagePack map that is not a world");
    refused_as_damage(&doc(Value::Array(vec![Value::Integer(1.into()), Value::Integer(2.into())])), "a MessagePack array");
    refused_as_damage(&doc(Value::Map(vec![(t("schema"), Value::Integer(30.into()))])), "a schema-30 envelope with nothing in it");
    refused_as_damage(&[], "an empty file");
    assert!(wrong.is_empty(), "{} damaged saves were not refused as damage:\n{}", wrong.len(), wrong.join("\n"));
}

/// **The rule itself, at every level.** A save lacking a field it may lack loads with only
/// that field at its default; a save lacking any other saved field is refused as damage, never
/// loaded with a zero (and never as another version). An unknown field is ignored beside the
/// envelope's own entries, in the soil, the ledger, the pipes, and inside a nested weather
/// entry (its counts, its front, its sun).
#[test]
fn a_missing_field_defaults_only_where_allowed_and_unknown_fields_are_ignored_at_every_level() {
    let w = rich();
    for field in SAVED {
        let bytes = edited(&w, |s| s.retain(|(k, _)| k.as_text() != Some(field)));
        match World::load(&bytes) {
            Ok(back) if MAY_DEFAULT.contains(&field) => {
                let d = differing(&back, &w);
                assert_eq!(d, vec![field], "without `{field}`, only it differs");
                let at_default = match field {
                    "outlet_cell" => back.outlet_cell.is_none(),
                    "spring_cell" => back.spring_cell.is_none(),
                    "lake_drain" => back.lake_drain.is_empty(),
                    _ => back.lake_datum_y.is_none(),
                };
                assert!(at_default, "without `{field}`, it loads at its default");
            }
            Ok(_) => panic!("a save without `{field}` loaded: a required field was invented"),
            Err(e) => says_damage(&e, &format!("a save without `{field}`")),
        }
    }

    let extra = |m: &mut Map| m.push((Value::Text("from_a_later_build".into()), Value::Bytes(vec![9, 9])));
    let mut env = envelope(&w.save());
    extra(&mut env);
    {
        let s = map(entry(&mut env, "world"), "the state");
        extra(map(entry(s, "soil"), "soil"));
        extra(map(entry(s, "ledger"), "ledger"));
        extra(map(entry(s, "pipe_flow"), "pipe_flow"));
        let wx = map(entry(s, "weather"), "weather");
        extra(map(entry(wx, "counts"), "the weather's counts"));
        extra(map(entry(wx, "front"), "the weather's front"));
        extra(map(entry(wx, "sun"), "the weather's sun"));
    }
    let back = World::load(&reencode(env)).unwrap_or_else(|e| panic!("unknown fields are ignored: {e:#}"));
    assert_same(&back, &w, "a save with unknown fields at every level");
}

#[test]
fn a_local_day_with_an_injected_clock_replays_after_load() {
    let mut config = Config { width: 4, height: 6, depth: 2, ..Config::default() };
    config.day.mode = crate::weather::DayMode::Local;
    let mut straight = World::empty(config);
    straight.set_wall_clock(Some(1_730_097_123.5));
    straight.step_with(1);
    let mut resumed = World::load(&straight.save()).unwrap();
    assert_eq!(resumed.weather.wall_clock_s, straight.weather.wall_clock_s);
    for _ in 0..3 {
        straight.step_with(1);
        resumed.step_with(1);
        assert_eq!(resumed.save(), straight.save());
    }
}
