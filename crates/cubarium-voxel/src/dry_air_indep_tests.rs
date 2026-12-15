//! **TESTS-DRYAIR**: the independent test pass for the dry season's desert air and the Core's
//! draw ([`super::core_draw`], ECO-REBALANCE DRY-AIR, Wrysk 2026-12-11, card 20261211-rv2zb).
//!
//! Every world here is `World::empty` (one bedrock floor row) with all its water founded in the
//! sky, `A` m³ of vapour, and `capacity_share = 1 / m`: so what the air holds at the season's
//! mean temperature is `A / m` exactly (the season's warmth is 0) and the sky starts at moisture
//! `m`. The target is then worked by hand, `RH · A / m` in the dry season's heart, and one water
//! step of `dt` takes `1 − e^(−dt/τ)` of the excess over it. Nothing else moves the sky's water
//! (no evaporation source, no spells, fronts or drift, no stream) unless a test turns it on.
//!
//! What the implementer's own tests (`dry_air_tests.rs`) do not reach and these do: the draw over
//! a coarse water step and with a zero or short time constant; a real day-night swing through
//! the whole step (no ratchet); the cloud stage and the rain in a dry season's heart, against a
//! control with the draw off; the wet season's pump returning the drawn water; and the two older
//! save forms loading at 0 and drawing on.

use super::core_draw;
use crate::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use crate::{Config, Core, DT, TICK_HZ, World};

const RH: f64 = 0.2;
const TAU: f64 = 10.0;
/// A 120-minute world day; the dry season is the first half of every day, from tick 0.
const DAY_MIN: f64 = 120.0;
const MIN: u64 = 60 * TICK_HZ as u64;

fn climate(moisture: f64) -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.spells = false;
    c.wet_trend_sd = 0.0;
    c.rh_max = 1e9;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
    }
    c.capacity_share = 1.0 / moisture;
    c.dry_season = true;
    c.dry_season_every_days = 1.0;
    c.dry_season_len_days = 0.5;
    c.dry_season_phase_days = 0.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.dry_season_warm_c = 0.0;
    c.dry_season_rain = 1.0;
    c.dry_soil_evaporation_m_per_s = 0.0;
    c.dry_season_rh = RH;
    c.dry_air_draw_s = TAU;
    c
}

/// A closed 4 x 4 x 4 world of 0.25 m cells, `a` m³ of vapour at moisture `moisture`, the Core
/// on with the stream fed from the aquifer and a spring cell on the floor; no base flow, so the
/// pump moves nothing and the reservoir shows the draw alone.
fn world(a: f64, moisture: f64) -> World {
    let mut c = Config {
        width: 4,
        depth: 4,
        height: 4,
        voxel_m: 0.25,
        seed: 3,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: true,
        initial_atmosphere_m3: a,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        reentry_from_aquifer: true,
        reentry_floor_head_m: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, length_min: DAY_MIN, ..DayClock::default() },
        climate: climate(moisture),
        ..Config::default()
    };
    c.core = Core { enabled: true, seep_per_pump: 0.0, dry_pump_share: 0.0, ..Core::default() };
    let mut w = World::empty(c);
    w.set_spring_cell(Some((1, 1, 1)));
    assert!((w.atmosphere_m3 - a).abs() <= 1e-15 * a, "fixture: the sky holds the founding water");
    assert!((w.moisture() - moisture).abs() < 1e-12, "fixture: moisture {} not {moisture}", w.moisture());
    assert_eq!(w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick), 1.0, "fixture: the season's heart");
    books_close(&w, "fixture");
    w
}

fn books_close(w: &World, when: &str) {
    let v = w.view();
    let scale = v.total_water_m3().max(1e-9);
    for (name, r) in [
        ("in-world", v.water_residual()),
        ("sky", v.atmosphere_residual()),
        ("cloud", v.cloud_residual()),
        ("reservoir", v.reservoir_residual()),
        ("total", v.total_residual()),
    ] {
        assert!(r.abs() <= 1e-12 * scale, "{when}: the {name} books are off by {r:e}");
    }
    // Non-negative to rounding: a pump that empties the reservoir may leave an ulp under 0.
    let floor = -1e-15 * scale;
    assert!(w.atmosphere_m3 >= floor && w.cloud_m3 >= floor && w.reservoir_m3 >= floor, "{when}: a store went negative");
}

fn rel(a: f64, b: f64) -> f64 {
    (a - b).abs() / b.abs().max(1e-300)
}

/// **The relaxation is in simulated time, not in calls**: a coarse water step of four ticks
/// draws exactly what four live steps draw (`e^(−4dt/τ)` of the excess left either way), a time
/// constant of 0 lands on the target in one step, and a step of five time constants leaves
/// `e^(−5)` of the excess, never undershooting the target. Catches a draw on `DT` in place of
/// the water step's time, a linear `dt/τ` share, and a sign or overshoot error.
#[test]
fn a_coarse_water_step_draws_what_its_ticks_would_and_never_past_the_target() {
    let (a, m) = (1.0, 0.8);
    let target = RH * a / m;
    let excess0 = a - target;

    let mut coarse = world(a, m);
    coarse.set_water_every(4);
    core_draw(&mut coarse);
    let mut live = world(a, m);
    for _ in 0..4 {
        core_draw(&mut live);
        live.tick += 1;
    }
    let want = target + excess0 * (-4.0 * DT / TAU).exp();
    assert!(rel(coarse.atmosphere_m3, want) < 1e-12, "the coarse step left {} not {want}", coarse.atmosphere_m3);
    assert!(rel(live.atmosphere_m3, want) < 1e-12, "four live steps left {} not {want}", live.atmosphere_m3);
    assert!(rel(coarse.reservoir_m3, a - want) < 1e-12 && rel(coarse.ledger.core_drawn, a - want) < 1e-12);
    books_close(&coarse, "coarse");

    // Five time constants in one step: e^-5 of the excess is left, above the target.
    let mut long = world(a, m);
    long.set_water_every((5.0 * TAU / DT).round() as u32);
    core_draw(&mut long);
    assert!(long.atmosphere_m3 > target, "a long step undershot the target: {} < {target}", long.atmosphere_m3);
    assert!(rel(long.atmosphere_m3 - target, excess0 * (-5.0f64).exp()) < 1e-9, "left {:e} over the target", long.atmosphere_m3 - target);

    // A time constant of 0: all the excess at once, the target exactly.
    let mut now = world(a, m);
    now.config.climate.dry_air_draw_s = 0.0;
    core_draw(&mut now);
    assert!(rel(now.atmosphere_m3, target) < 1e-12, "tau 0 left {} not {target}", now.atmosphere_m3);
    assert!(rel(now.reservoir_m3, excess0) < 1e-12);
    // And a second step there moves nothing.
    let sky = now.atmosphere_m3;
    core_draw(&mut now);
    assert!((now.atmosphere_m3 - sky).abs() <= 1e-15 * a, "a sky on the target moved");
    books_close(&now, "tau 0");
}

/// **Through the whole step the water clock draws as the live one**: sixteen ticks of
/// `World::step_with` at a water step every four ticks draw what sixteen live ticks draw, so the
/// draw runs once per water step with that step's time (not every tick, nor once a slow period).
#[test]
fn over_sixteen_ticks_the_coarse_water_clock_draws_what_the_live_one_does() {
    let (a, m) = (1.0, 0.9);
    let target = RH * a / m;
    let mut drawn = Vec::new();
    for every in [1, 4] {
        let mut w = world(a, m);
        w.set_water_every(every);
        for _ in 0..16 {
            w.step_with(1);
        }
        books_close(&w, "stepped");
        drawn.push(w.ledger.core_drawn);
    }
    let want = (a - target) * (1.0 - (-16.0 * DT / TAU).exp());
    assert!(rel(drawn[0], want) < 1e-9, "the live clock drew {:e}, want {want:e}", drawn[0]);
    assert!(rel(drawn[1], want) < 1e-9, "a water step every 4 ticks drew {:e}, want {want:e}", drawn[1]);
}

/// **A day-night swing does not ratchet the sky down**: five 1-minute world days with a ±8 °C
/// diurnal swing, through the whole step. A sky on the target loses nothing over them, though
/// every night its hour reads well over the target's RH; a sky over the target settles on it
/// and not below. A draw on the hour's capacity would take vapour every night and give none back.
#[test]
fn a_day_night_swing_does_not_ratchet_the_sky_down() {
    let a = 1.0;
    for start in [RH, 1.5 * RH] {
        let mut w = world(a, start);
        w.config.day = DayClock { mode: DayMode::Cycle, length_min: 1.0, ..DayClock::default() };
        // A dry season of 40 of every 80 one-minute days: the heart throughout.
        w.config.climate.dry_season_every_days = 80.0;
        w.config.climate.dry_season_len_days = 40.0;
        w.config.climate.diurnal_c = 8.0;
        let mean = w.config.climate.temperature_c;
        let target = RH * a / start;
        let (mut cold, mut warm) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut night_rh = 0.0f64;
        for _ in 0..5 * MIN {
            w.step_with(1);
            assert_eq!(w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick), 1.0, "fixture: the heart");
            cold = cold.min(w.weather.temp_c);
            warm = warm.max(w.weather.temp_c);
            night_rh = night_rh.max(w.rh());
        }
        assert!(cold < mean - 5.0 && warm > mean + 2.0, "fixture: the hour swung only {cold}..{warm} about {mean}");
        assert!(night_rh > 1.3 * RH, "fixture: the night's own RH reached only {night_rh}");
        assert_eq!(w.cloud_m3, 0.0, "fixture: no cloud in air this dry");
        books_close(&w, "after five days");
        assert!(w.atmosphere_m3 >= target * (1.0 - 1e-12), "start {start}: ratcheted to {} under the target {target}", w.atmosphere_m3);
        if start == RH {
            assert!(w.ledger.core_drawn <= 1e-12 * a, "a sky on the target lost {:e} to the Core", w.ledger.core_drawn);
        } else {
            assert!(rel(w.atmosphere_m3, target) < 1e-9, "start {start}: settled at {} not {target}", w.atmosphere_m3);
            assert!(rel(w.reservoir_m3, a - target) < 1e-9);
        }
    }
}

/// **In the dry season's heart the held sky neither rains nor makes cloud**: a supersaturated
/// sky (moisture 1.3) with the cloud stage thawed. With the draw off the same sky condenses and
/// its cloud rains through minutes 3-6 of the season (the control); with it on, after three
/// minutes to settle, nothing condenses and nothing rains for the next three, and the whole sky
/// (vapour and cloud) stands at the target from above. Then showers are made near certain
/// wherever the air allows one, and still none falls in two more minutes.
#[test]
fn in_the_dry_seasons_heart_the_held_sky_neither_rains_nor_makes_cloud() {
    let a = 1.0;
    let run = |draw: bool| {
        let mut w = world(a, 1.3);
        let c = &mut w.config.climate;
        c.cloud_stage = true;
        c.cloud_condense_min = 0.5;
        c.cloud_evaporate_min = 0.5;
        c.cloud_rain_min = 5.0;
        c.cloud_rain_threshold = 0.02;
        if !draw {
            c.dry_season_rh = 1.0;
        }
        w.config.rain_m_per_s = 1e-2;
        for _ in 0..3 * MIN {
            w.step_with(1);
        }
        let settled = w.ledger.clone();
        for _ in 0..3 * MIN {
            w.step_with(1);
            assert_eq!(w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick), 1.0, "fixture: the heart");
        }
        books_close(&w, if draw { "draw on" } else { "draw off" });
        (w, settled)
    };

    let (off, off_settled) = run(false);
    let l = &off.ledger;
    assert!(l.condensed > 0.0, "control: the humid sky never condensed");
    assert!(l.rain_in > off_settled.rain_in, "control: no rain in minutes 3-6 with the draw off");
    assert_eq!(l.core_drawn, 0.0, "control: drew with the draw off");

    let (on, settled) = run(true);
    let l = &on.ledger;
    assert!(l.core_drawn > 0.0, "the Core never drew");
    assert_eq!(l.condensed, settled.condensed, "cloud condensed in the season's heart");
    assert_eq!(l.rain_in, settled.rain_in, "rain fell in the season's heart");
    assert_eq!(l.cloud_rain, settled.cloud_rain, "the cloud rained in the season's heart");
    let target = RH * a / 1.3;
    let sky = on.atmosphere_m3 + on.cloud_m3;
    assert!(sky >= target * (1.0 - 1e-12), "the sky went under the target: {sky} < {target}");
    assert!(on.moisture() < RH + 0.01, "the held sky reads moisture {}", on.moisture());

    let mut on = on;
    on.config.climate.shower.lambda_max_per_h = 1e6;
    on.config.climate.downpour.lambda_max_per_h = 1e6;
    let (rain, events) = (on.ledger.rain_in, on.ledger.rain_events);
    for _ in 0..2 * MIN {
        on.step_with(1);
    }
    assert_eq!((on.ledger.rain_in, on.ledger.rain_events), (rain, events), "a shower fell from the held sky");
    books_close(&on, "after the shower minutes");
}

/// **The wet season gives back what the draw took**: a dry season's draw fills the reservoir; in
/// the wet season's heart the sky is not drawn, and the reservoir comes down to its set point and
/// under, through the spring (the pump) and, since WET-BREAK (Wrysk 2026-12-14, card
/// 20261214-s5d48), back into the sky ([`super::core_return`]); every book closed.
#[test]
fn the_wet_seasons_pump_returns_what_the_draw_took() {
    const BASE: f64 = 1e-4;
    let a = 0.01;
    let mut w = world(a, 0.9);
    w.config.reentry_m3_per_s = BASE;
    w.config.core.reservoir_set_s = 10.0;
    w.config.core.reservoir_cap_s = 1e6;
    w.config.core.surge_per_pump = 1.5;
    w.config.core.surge_band_s = 3.0;
    let stored0 = w.view().stored_m3();
    for _ in 0..MIN / 2 {
        w.step_with(1);
    }
    let drawn = w.ledger.core_drawn;
    let set = 10.0 * BASE;
    assert!(drawn > 3.0 * set, "fixture: the dry season drew {drawn:e}, not well over the set point {set:e}");
    assert!(rel(w.reservoir_m3, drawn) < 1e-12, "the dry season pumped: the reservoir holds {} of {drawn}", w.reservoir_m3);
    assert_eq!(w.ledger.core_pumped, 0.0, "fixture: no pump in the dry season");

    // The wet season's heart: three quarters through the day.
    w.tick = (0.75 * DAY_MIN * 60.0 * f64::from(TICK_HZ)) as u64;
    assert_eq!(w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick), 0.0, "fixture: the wet season");
    let sky = w.atmosphere_m3;
    for _ in 0..2 * MIN {
        w.step_with(1);
    }
    assert_eq!(w.ledger.core_drawn, drawn, "the wet season drew on the sky");
    let back = w.ledger.core_returned;
    assert!(back > 0.0, "the wet season gave the sky nothing back");
    assert!(w.atmosphere_m3 + w.cloud_m3 > sky, "the wet season's sky did not fill");
    assert!(w.reservoir_m3 <= set, "the reservoir still holds {:e}, over its set point {set:e}", w.reservoir_m3);
    let out = w.ledger.core_pumped + back;
    assert!(out >= drawn - set, "pumped {:e} and returned {back:e} of {drawn:e}", w.ledger.core_pumped);
    // The reservoir is an in-world store: what the pump lifted out of it is in the world's free
    // and pore water, with whatever rained and less whatever evaporated.
    let l = &w.ledger;
    let into_world = w.view().stored_m3() - w.reservoir_m3 - stored0;
    let want = l.core_pumped + l.rain_in - l.evaporation_out - l.transpiration_out;
    assert!((into_world - want).abs() < 1e-9 * want.abs().max(1e-12), "the world's water gained {into_world:e}, not {want:e}");
    books_close(&w, "after the wet season");
}

/// A named save of `w` with the ledger's `core_drawn` entry taken out: a save from before the
/// draw, by field name.
fn named_without_core_drawn(w: &World) -> Vec<u8> {
    use ciborium::Value;
    fn map_at<'a>(m: &'a mut Vec<(Value, Value)>, key: &str) -> &'a mut Vec<(Value, Value)> {
        match &mut m.iter_mut().find(|(k, _)| k.as_text() == Some(key)).unwrap_or_else(|| panic!("no `{key}`")).1 {
            Value::Map(m) => m,
            other => panic!("`{key}` is not a map: {other:?}"),
        }
    }
    let mut env = match rmp_serde::from_slice::<Value>(&w.save()).expect("a named save reads as MessagePack") {
        Value::Map(m) => m,
        other => panic!("the envelope is not a map: {other:?}"),
    };
    let ledger = map_at(map_at(&mut env, "world"), "ledger");
    let before = ledger.len();
    ledger.retain(|(k, _)| k.as_text() != Some("core_drawn"));
    assert_eq!(ledger.len() + 1, before, "fixture: the ledger had one `core_drawn` entry");
    crate::statecodec::encode(&Value::Map(env))
}

/// **Older saves load with the draw at 0 and draw on**: a humid dry-season world that has not
/// drawn yet, saved at schema 29 and as a named save without the `core_drawn` entry, loads with
/// the term at 0, its ledger otherwise as saved and its books closed, and then draws exactly as
/// the world it was saved from, through the whole step.
#[test]
fn a_schema_29_save_and_a_named_save_without_the_term_load_and_draw_on() {
    let w0 = world(1.0, 0.7);
    for (form, bytes) in [
        ("a schema-29 save", crate::snapshot::v29::encode_for_tests(&w0)),
        ("a named save without `core_drawn`", named_without_core_drawn(&w0)),
    ] {
        let mut back = World::load(&bytes).unwrap_or_else(|e| panic!("{form}: {e:#}"));
        assert_eq!(back.ledger.core_drawn, 0.0, "{form}");
        assert_eq!(back.ledger, w0.ledger, "{form}: the ledger reads as saved");
        assert_eq!(back.atmosphere_m3, w0.atmosphere_m3, "{form}");
        books_close(&back, form);
        let mut w = w0.clone();
        for _ in 0..40 {
            w.step_with(1);
            back.step_with(1);
        }
        assert!(w.ledger.core_drawn > 0.0, "fixture: the saved world draws");
        assert!(rel(back.ledger.core_drawn, w.ledger.core_drawn) < 1e-12, "{form}: drew {:e}, the saved world {:e}", back.ledger.core_drawn, w.ledger.core_drawn);
        assert!(rel(back.reservoir_m3, w.reservoir_m3) < 1e-12, "{form}");
        books_close(&back, form);
    }
}
