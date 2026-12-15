//! **WET-BREAK** (ECO-REBALANCE, Wrysk 2026-12-14, card 20261214-s5d48): when the dry season
//! ends, the Core breathes the vapour it drew back into the sky ([`super::core_return`]).
//!
//! The world of `dry_air_tests`: a hand-built 4 x 4 world of 0.125 m cells, empty but for its
//! sky; closed budget, the Core on, the stream fed from the aquifer, a spring cell, no stream
//! flow asked (so the pump moves nothing and the reservoir shows the return alone). Dry for two
//! world days from tick 0 at full level (no lead, lag or jitter), then two wet. The Core's draw
//! is booked by hand, so what it owes is an explicit input. Every expectation is the knob's
//! arithmetic: `1 − e^(−dt / wet_break_s)` of what is owed a water step, capped by the reservoir.

use super::core_return;
use crate::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use crate::{Config, DT, TICK_HZ, World};

const N: u32 = 4;
const H: u32 = 6;
const DAY_S: f64 = 720.0;
const TAU: f64 = 60.0;
const SEASON_C: f64 = 3.0;

fn config() -> Config {
    let mut cl = Climate::tropical_jungle();
    cl.weather_speed = WeatherSpeed::Fixed(1.0);
    cl.drift_sd_c = 0.0;
    cl.fronts_per_day = 0.0;
    cl.dry_season = true;
    cl.dry_season_every_days = 4.0;
    cl.dry_season_len_days = 2.0;
    cl.dry_season_phase_days = 0.0;
    cl.dry_season_len_step_days = 0.0;
    cl.dry_season_wet_step_days = 0.0;
    cl.dry_season_jitter_days = 0.0;
    cl.dry_season_lead_days = 0.0;
    cl.dry_season_lag_days = 0.0;
    cl.dry_season_rh = 0.2;
    cl.wet_break_s = TAU;
    let mut c = Config {
        width: N,
        depth: N,
        height: H,
        voxel_m: 0.125,
        seed: 7,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: true,
        initial_atmosphere_m3: 0.0,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        reentry_from_aquifer: true,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, length_min: DAY_S / 60.0, ..DayClock::default() },
        climate: cl,
        ..Config::default()
    };
    c.core.enabled = true;
    c
}

/// The tick `days` world days in.
fn at_day(days: f64) -> u64 {
    (days * DAY_S * f64::from(TICK_HZ)) as u64
}

/// A world with `sky` m³ of vapour (booked as founding), whose Core then drew `drawn` of it
/// into the reservoir (booked as [`super::core_draw`] books it), at `tick`.
fn world_owing(config: Config, sky: f64, drawn: f64, tick: u64) -> World {
    let mut w = World::empty(config);
    w.spring_cell = Some((0, H - 1, 0));
    w.weather.season_c = SEASON_C;
    w.aquifer_m3 = 50.0;
    w.ledger.initial_stored = w.view().stored_m3();
    w.atmosphere_m3 = sky;
    w.ledger.initial_atmosphere = sky;
    w.atmosphere_m3 -= drawn;
    w.reservoir_m3 += drawn;
    w.ledger.atmosphere_out += drawn;
    w.ledger.core_drawn += drawn;
    w.tick = tick;
    books_close(&w, "fixture");
    w
}

fn level(w: &World) -> f64 {
    w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick)
}

fn books_close(w: &World, when: &str) {
    let v = w.view();
    for (name, r) in [
        ("in-world", v.water_residual()),
        ("sky", v.atmosphere_residual()),
        ("cloud", v.cloud_residual()),
        ("reservoir", v.reservoir_residual()),
        ("total", v.total_residual()),
    ] {
        assert!(r.abs() < 1e-9, "{when}: the {name} books are off by {r:e}");
    }
}

fn share() -> f64 {
    1.0 - (-DT / TAU).exp()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * b.abs().max(1e-9)
}

/// **Nothing returns while the dry season's level is over 0**: in its heart and part-way
/// through its lag.
#[test]
fn nothing_returns_while_the_season_lasts() {
    let mut w = world_owing(config(), 4.0, 3.0, at_day(1.0));
    assert_eq!(level(&w), 1.0, "fixture: the season's heart");
    let before = (w.atmosphere_m3, w.reservoir_m3, w.ledger.clone());
    for _ in 0..100 {
        core_return(&mut w);
        w.tick += 1;
    }
    assert_eq!((w.atmosphere_m3, w.reservoir_m3, &w.ledger), (before.0, before.1, &before.2));

    let mut c = config();
    c.climate.dry_season_lag_days = 1.0;
    let mut w = world_owing(c, 4.0, 3.0, at_day(2.5));
    let l = level(&w);
    assert!(l > 0.0 && l < 1.0, "fixture: part-way through the lag, level {l}");
    core_return(&mut w);
    assert_eq!(w.ledger.core_returned, 0.0, "the lag returned");
    assert_eq!(w.reservoir_m3, 3.0);
}

/// **After the season, what is owed returns at the e-folding rate**: one step moves
/// `1 − e^(−dt/τ)` of it out of the reservoir into the sky, booked as the return and as into
/// the sky; over `τ` of steps the balance falls to `1/e` of itself; every book closes.
#[test]
fn after_the_season_the_owed_vapour_returns_over_the_time_constant() {
    let mut w = world_owing(config(), 4.0, 3.0, at_day(2.5));
    assert_eq!(level(&w), 0.0, "fixture: the wet season");
    let (sky0, res0, out0) = (w.atmosphere_m3, w.reservoir_m3, w.ledger.atmosphere_out);
    core_return(&mut w);
    let back = w.atmosphere_m3 - sky0;
    assert!(near(back, 3.0 * share()), "returned {back:e}, want {:e}", 3.0 * share());
    assert!(near(res0 - w.reservoir_m3, back));
    assert!(near(w.ledger.core_returned, back));
    assert!(near(w.ledger.atmosphere_in, back), "the return is booked into the sky");
    assert_eq!(w.ledger.atmosphere_out, out0, "nor netted out of what left it");
    books_close(&w, "after one step");

    let steps = (TAU * f64::from(TICK_HZ)).round() as u64;
    for _ in 1..steps {
        w.tick += 1;
        core_return(&mut w);
    }
    let owed = w.ledger.core_owed();
    assert!((owed / 3.0 - (-1.0f64).exp()).abs() < 1e-9, "after tau {owed} of 3 is owed");
    assert!((w.reservoir_m3 - owed).abs() < 1e-12, "the reservoir held only the draw");
    books_close(&w, "after tau");
}

/// **Never more than the reservoir holds**: a reservoir the pump has run down to less than the
/// step's share gives all it has and no more; the rest stays owed.
#[test]
fn the_return_never_takes_more_than_the_reservoir_holds() {
    let mut w = world_owing(config(), 4.0, 3.0, at_day(2.5));
    // The drawdown's return put most of the reservoir back into the aquifer (booked as it books
    // it, as negative seep).
    let lifted = 3.0 - 0.25 * 3.0 * share();
    w.reservoir_m3 -= lifted;
    w.aquifer_m3 += lifted;
    w.ledger.core_seep -= lifted;
    books_close(&w, "fixture");
    let (sky0, res0) = (w.atmosphere_m3, w.reservoir_m3);
    core_return(&mut w);
    assert_eq!(w.reservoir_m3, 0.0, "it gave all it held");
    assert!(near(w.atmosphere_m3 - sky0, res0));
    assert!(near(w.ledger.core_owed(), 3.0 - res0), "the rest is still owed");
    books_close(&w, "after an empty reservoir");
    // An empty reservoir gives nothing, and the balance waits for it.
    let led = w.ledger.clone();
    core_return(&mut w);
    assert_eq!(w.ledger, led);
    w.reservoir_m3 += 1.0;
    w.aquifer_m3 -= 1.0;
    w.ledger.core_seep += 1.0;
    core_return(&mut w);
    assert!(w.ledger.core_returned > led.core_returned, "a refilled reservoir pays on");
    books_close(&w, "after the refill");
}

/// What is owed, as a share of all that was drawn: rounding once it is paid.
fn owed_share(w: &World) -> f64 {
    w.ledger.core_owed() / w.ledger.core_drawn
}

/// **It stops at 0**: with `wet_break_s` 0 all of it returns in one step, and nothing moves
/// after; the e-folding tail is paid off too, not left trickling.
#[test]
fn the_return_stops_when_nothing_is_owed() {
    let mut c = config();
    c.climate.wet_break_s = 0.0;
    let mut w = world_owing(c, 4.0, 3.0, at_day(2.5));
    core_return(&mut w);
    assert!(owed_share(&w) <= 1e-15, "{} still owed", w.ledger.core_owed());
    assert!(w.reservoir_m3.abs() <= 1e-15);
    assert!(near(w.atmosphere_m3, 4.0));
    let after = (w.atmosphere_m3, w.reservoir_m3, w.ledger.clone());
    for _ in 0..10 {
        w.tick += 1;
        core_return(&mut w);
    }
    assert_eq!((w.atmosphere_m3, w.reservoir_m3, &w.ledger), (after.0, after.1, &after.2));
    books_close(&w, "all at once");

    // The clock held in the wet season: forty time constants would run into the next dry one.
    let mut w = world_owing(config(), 4.0, 3.0, at_day(2.5));
    let steps = (40.0 * TAU * f64::from(TICK_HZ)) as u64;
    for _ in 0..steps {
        core_return(&mut w);
    }
    assert!(owed_share(&w) <= 1e-12, "the tail settles: {} still owed", w.ledger.core_owed());
    let after = (w.atmosphere_m3, w.reservoir_m3, w.ledger.clone());
    core_return(&mut w);
    assert_eq!((w.atmosphere_m3, w.reservoir_m3, &w.ledger), (after.0, after.1, &after.2), "it stopped");
    books_close(&w, "after the tail");
}

/// **Only where the Core draws**: the conditions of [`super::core_draw`]; a world whose Core
/// cannot draw owes nothing it can return.
#[test]
fn no_return_without_a_core_that_draws() {
    let edits: [(&str, fn(&mut World)); 5] = [
        ("the open budget", |w| w.config.closed_water_budget = false),
        ("the Core off", |w| w.config.core.enabled = false),
        ("the stream not from the aquifer", |w| w.config.reentry_from_aquifer = false),
        ("no spring", |w| w.spring_cell = None),
        ("dry air off", |w| w.config.climate.dry_season_rh = 1.0),
    ];
    for (name, edit) in edits {
        let mut w = world_owing(config(), 4.0, 3.0, at_day(2.5));
        edit(&mut w);
        core_return(&mut w);
        assert_eq!(w.ledger.core_returned, 0.0, "{name}");
    }
}

/// **A save in mid-return reloads and carries on** exactly as the world it was saved from, and
/// a named save without the `core_returned` entry (made before the return) loads it as 0 and
/// returns all it owes.
#[test]
fn a_save_in_mid_return_carries_on_and_an_older_save_owes_it_all() {
    let mut w = world_owing(config(), 4.0, 3.0, at_day(2.5));
    for _ in 0..200 {
        core_return(&mut w);
        w.tick += 1;
    }
    assert!(w.ledger.core_returned > 0.0 && w.ledger.core_owed() > 0.0, "fixture: mid-return");
    let mut back = World::load(&w.save()).expect("the save loads");
    assert_eq!(back.ledger, w.ledger);
    assert_eq!(back.reservoir_m3, w.reservoir_m3);
    for _ in 0..200 {
        core_return(&mut w);
        w.tick += 1;
        core_return(&mut back);
        back.tick += 1;
    }
    assert_eq!(back.ledger, w.ledger, "the loaded world returns as the saved one");
    assert_eq!(back.atmosphere_m3, w.atmosphere_m3);
    books_close(&back, "the loaded world");

    let old = World::load(&named_without(&w, "core_returned")).expect("the older save loads");
    assert_eq!(old.ledger.core_returned, 0.0);
    assert_eq!(old.ledger.core_owed(), old.ledger.core_drawn, "an older save owes all it drew");
    let mut want = w.ledger.clone();
    want.core_returned = 0.0;
    assert_eq!(old.ledger, want, "the ledger otherwise as saved");
}

/// A named save of `w` with the ledger's `key` entry taken out.
fn named_without(w: &World, key: &str) -> Vec<u8> {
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
    ledger.retain(|(k, _)| k.as_text() != Some(key));
    assert_eq!(ledger.len() + 1, before, "fixture: the ledger had one `{key}` entry");
    crate::statecodec::encode(&Value::Map(env))
}

/// **A full return rains**: through the whole tick, a wet season that opens owing more than the
/// air holds takes the vapour back (the water step's `slow_phases`), the cloud stage condenses
/// what the air cannot hold, and it rains out; every book closes.
#[test]
fn a_full_return_becomes_cloud_and_rain() {
    let mut c = config();
    c.rain_m_per_s = 1e-5;
    c.climate.wet_break_s = 5.0;
    let mut w = world_owing(c, 0.0, 0.0, at_day(2.5));
    let cap = w.config.climate.capacity_m3(w.ledger.expected_total(), w.config.climate.temperature_c + SEASON_C);
    assert!(cap > 0.0);
    // Owe twice what the sky holds: drawn by hand out of a founding sky that held it.
    let owed = 2.0 * cap;
    w.ledger.initial_atmosphere = owed;
    w.ledger.atmosphere_out += owed;
    w.ledger.core_drawn += owed;
    w.reservoir_m3 += owed;
    books_close(&w, "fixture");
    for _ in 0..(120 * TICK_HZ) {
        w.step_with(1);
    }
    let l = &w.ledger;
    assert!(l.core_returned > 0.99 * owed, "returned {} of {owed}", l.core_returned);
    assert!(l.condensed > 0.0, "the over-full sky never condensed");
    assert!(l.rain_in > 0.0, "nothing rained");
    books_close(&w, "after the break");
}
