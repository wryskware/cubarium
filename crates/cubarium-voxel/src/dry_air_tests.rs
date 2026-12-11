//! **DRY-AIR** (ECO-REBALANCE, Wrysk 2026-12-11, card 20261211-rv2zb): the dry season's air is
//! desert-dry and the Core takes the excess into its reservoir ([`super::core_draw`]).
//!
//! A hand-built 4 x 4 world of 0.125 m cells, empty but for its sky: closed budget, the Core on,
//! the stream fed from the aquifer, a spring cell, no stream flow asked (so the pump moves
//! nothing back and the reservoir shows the draw alone). The dry season is on from tick 0 at full
//! level (no lead, lag or jitter), two world days dry and two wet. The sky's vapour is set by
//! hand and booked as the founding atmosphere, so the books start closed. Every expectation is
//! the knobs' arithmetic: the target `(1 − level · (1 − dry_season_rh)) · C(mean + season)`, and
//! `1 − e^(−dt / dry_air_draw_s)` of the excess a water step.

use super::core_draw;
use crate::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use crate::{Config, DT, TICK_HZ, World};

const N: u32 = 4;
const H: u32 = 6;
const DAY_S: f64 = 720.0;
const RH: f64 = 0.2;
const TAU: f64 = 10.0;
const SEASON_C: f64 = 3.0;

fn climate() -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.dry_season = true;
    c.dry_season_every_days = 4.0;
    c.dry_season_len_days = 2.0;
    c.dry_season_phase_days = 0.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.dry_season_rh = RH;
    c.dry_air_draw_s = TAU;
    c
}

fn config() -> Config {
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
        climate: climate(),
        ..Config::default()
    };
    c.core.enabled = true;
    c
}

/// The world with `vapour_share` of what the sky holds at the season's mean temperature in its
/// atmosphere store, booked as founding, and the hour's temperature set off the mean (so a draw
/// that read the hour's capacity would show).
fn world(config: Config, vapour_share: f64) -> World {
    let mut w = World::empty(config);
    w.spring_cell = Some((0, H - 1, 0));
    w.weather.season_c = SEASON_C;
    w.weather.temp_c = w.config.climate.temperature_c + SEASON_C - 2.5;
    // Some in-world water so the sky's capacity (a share of the world's water) is not zero.
    w.aquifer_m3 = 50.0;
    w.ledger.initial_stored = w.view().stored_m3();
    let cap = mean_cap(&w);
    // The capacity is a share of every store's water, the sky's own included: solve for it.
    let share = w.config.climate.capacity_share * (w.config.climate.cc_per_c * SEASON_C).exp();
    let vapour = vapour_share * share * w.ledger.initial_stored / (1.0 - vapour_share * share);
    assert!(cap > 0.0);
    w.atmosphere_m3 = vapour;
    w.ledger.initial_atmosphere = vapour;
    assert!((w.atmosphere_m3 / mean_cap(&w) - vapour_share).abs() < 1e-12, "fixture: the sky holds its share");
    books_close(&w, "fixture");
    w
}

/// What the air holds at the season's mean temperature: the draw's basis.
fn mean_cap(w: &World) -> f64 {
    let c = &w.config.climate;
    c.capacity_m3(w.ledger.expected_total(), c.temperature_c + w.weather.season_c)
}

fn target(w: &World) -> f64 {
    let c = &w.config.climate;
    let level = c.dry_season_level(&w.config.day, w.config.seed, w.tick);
    (1.0 - level * (1.0 - RH)) * mean_cap(w)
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

/// **One water step in the dry season's heart**: the excess over 0.2 of the mean-temperature
/// capacity moves `1 − e^(−dt/τ)` of the way into the reservoir, booked as the draw and as
/// out of the sky; every book closes.
#[test]
fn a_humid_dry_season_sky_gives_its_excess_to_the_reservoir_at_the_configured_rate() {
    let mut w = world(config(), 0.7);
    let (sky0, res0) = (w.atmosphere_m3, w.reservoir_m3);
    let want = (sky0 - target(&w)) * share();
    assert!(want > 0.0);
    core_draw(&mut w);
    let drawn = sky0 - w.atmosphere_m3;
    assert!(near(drawn, want), "drew {drawn:e}, want {want:e}");
    assert!(near(w.reservoir_m3 - res0, drawn), "the reservoir gained {:e} of {drawn:e}", w.reservoir_m3 - res0);
    assert!(near(w.ledger.core_drawn, drawn));
    assert!(near(w.ledger.atmosphere_out, drawn));
    assert_eq!(w.ledger.atmosphere_in, 0.0, "the draw is not netted out of the sky's inflow");
    books_close(&w, "after one step");
}

/// **The time constant**: over `τ` of water steps the excess falls to `1/e` of itself, and
/// over many it settles on the target; the reservoir holds exactly what the sky lost.
#[test]
fn the_sky_relaxes_to_the_target_over_the_time_constant() {
    let mut w = world(config(), 0.9);
    let total0 = w.view().total_water_m3();
    let res0 = w.reservoir_m3;
    let sky0 = w.atmosphere_m3;
    let excess0 = sky0 - target(&w);
    let steps = (TAU * f64::from(TICK_HZ)).round() as u64;
    for _ in 0..steps {
        core_draw(&mut w);
        w.tick += 1;
    }
    let excess = w.atmosphere_m3 - target(&w);
    let want = excess0 * (-(steps as f64) * DT / TAU).exp();
    assert!((excess - want).abs() <= 1e-9 * excess0, "after tau: excess {excess:e}, want {want:e}");
    assert!((excess / excess0 - (-1.0f64).exp()).abs() < 1e-9);
    for _ in 0..steps * 20 {
        core_draw(&mut w);
        w.tick += 1;
    }
    assert!(w.config.climate.in_dry_season(&w.config.day, w.config.seed, w.tick), "fixture: still the dry season");
    let rh = w.atmosphere_m3 / mean_cap(&w);
    assert!((rh - RH).abs() < 1e-6, "the sky settles at {rh}, not {RH}");
    assert!((w.reservoir_m3 - res0 - (sky0 - w.atmosphere_m3)).abs() < 1e-9, "the reservoir holds what the sky lost");
    assert!((w.view().total_water_m3() - total0).abs() < 1e-9, "the world's water is unchanged");
    books_close(&w, "after settling");
}

/// **At or under the target nothing moves**, whatever the hour's temperature reads.
#[test]
fn a_sky_at_or_under_the_target_keeps_its_vapour() {
    for share in [0.0, 0.1, RH] {
        let mut w = world(config(), share);
        // The hour is colder than the mean: its own RH reads well over 0.2.
        assert!(share == 0.0 || w.rh() > share);
        let before = (w.atmosphere_m3, w.reservoir_m3, w.ledger.clone());
        for _ in 0..50 {
            core_draw(&mut w);
            w.tick += 1;
        }
        // At exactly the target the excess is rounding: allow none of note.
        assert!((w.atmosphere_m3 - before.0).abs() <= 1e-12 * before.0.max(1e-12), "share {share}: the sky moved");
        assert!((w.reservoir_m3 - before.1).abs() <= 1e-12 * before.0.max(1e-12), "share {share}: the reservoir moved");
        assert!(w.ledger.core_drawn <= 1e-12 * before.0.max(1e-12));
    }
}

/// **The wet season draws nothing**, even from a saturated sky.
#[test]
fn the_wet_season_draws_nothing() {
    let mut w = world(config(), 1.2);
    // Day 3 of a 2-dry, 2-wet cycle: the wet season's heart, level 0.
    w.tick = (3.0 * DAY_S * f64::from(TICK_HZ)) as u64;
    assert_eq!(w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick), 0.0);
    let sky = w.atmosphere_m3;
    for _ in 0..50 {
        core_draw(&mut w);
        w.tick += 1;
    }
    assert_eq!(w.atmosphere_m3, sky);
    assert_eq!(w.reservoir_m3, 0.0);
    assert_eq!(w.ledger.core_drawn, 0.0);
}

/// **The eased level eases the target**: part-way into the lead the target is
/// `1 − level · 0.8` of the capacity, and one step draws that excess's share.
#[test]
fn the_lead_eases_the_target_by_the_season_level() {
    let mut c = config();
    c.climate.dry_season_phase_days = 2.0;
    c.climate.dry_season_lead_days = 1.0;
    let mut w = world(c, 0.9);
    // Halfway through the lead (day 1.5 of 2): level smoothstep(0.5) = 0.5.
    w.tick = (1.5 * DAY_S * f64::from(TICK_HZ)) as u64;
    let level = w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick);
    assert!((level - 0.5).abs() < 1e-9, "fixture: level {level}");
    let t = (1.0 - level * (1.0 - RH)) * mean_cap(&w);
    assert!((t / mean_cap(&w) - 0.6).abs() < 1e-9);
    let sky = w.atmosphere_m3;
    core_draw(&mut w);
    assert!(near(sky - w.atmosphere_m3, (sky - t) * share()));
    books_close(&w, "in the lead");
    // A sky between the eased target and the full one keeps its vapour there.
    let mut w = world(w.config.clone(), 0.5);
    w.tick = (1.5 * DAY_S * f64::from(TICK_HZ)) as u64;
    let sky = w.atmosphere_m3;
    core_draw(&mut w);
    assert_eq!(w.atmosphere_m3, sky, "0.5 is under the lead's 0.6");
}

/// **Only a Core that can pump the water back draws**: not under the open budget, not with the
/// Core off, not with a stream that does not come from the reservoir, not with no spring.
#[test]
fn no_draw_without_a_core_that_pumps_it_back() {
    let edits: [(&str, fn(&mut World)); 4] = [
        ("the open budget", |w| w.config.closed_water_budget = false),
        ("the Core off", |w| w.config.core.enabled = false),
        ("the stream not from the aquifer", |w| w.config.reentry_from_aquifer = false),
        ("no spring", |w| w.spring_cell = None),
    ];
    for (name, edit) in edits {
        let mut w = world(config(), 0.8);
        edit(&mut w);
        let sky = w.atmosphere_m3;
        core_draw(&mut w);
        assert_eq!(w.atmosphere_m3, sky, "{name}: the sky moved");
        assert_eq!(w.ledger.core_drawn, 0.0, "{name}");
    }
}

/// **In the tick**: a water step ([`super::step`]) runs the draw (the phase order's
/// `slow_phases`), and the books close after it.
#[test]
fn the_water_step_runs_the_draw() {
    let mut w = world(config(), 0.8);
    for _ in 0..5 {
        super::step(&mut w, 1);
        w.advance_tick();
    }
    assert!(w.ledger.core_drawn > 0.0, "the step never drew");
    assert!(w.reservoir_m3 > 0.0);
    books_close(&w, "after stepping");
}
