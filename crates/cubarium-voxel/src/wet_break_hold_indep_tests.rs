//! **WET-BREAK hold** (independent tests): the wet season's return ([`super::core_return`])
//! gives back only what the Core's reservoir holds over the pump's set point,
//! `core.reservoir_set_s * reentry_m3_per_s`, so the spring's working store stays; what it
//! cannot give stays owed.
//!
//! The world is a hand-built 4 x 4 world of 0.125 m cells, empty but for its sky: closed budget,
//! the Core on, the stream fed from the aquifer, a spring cell. Dry for two world days from tick
//! 0 at full level (no lead, lag or jitter), then two wet. `core_return` is called directly with
//! the clock held in the wet season, so the pump moves nothing and the reservoir shows the return
//! alone. The Core's draw and any seep are booked by hand, so the debt, the reservoir and the set
//! point are explicit inputs. Set point here: `BASE * SET_S` = 0.01 m³/s x 200 s = 2 m³.
//!
//! Every expectation is hand arithmetic on those inputs: one step returns
//! `owed * (1 − e^(−dt/τ))`, never more than `reservoir − set`, never less than 0.

use super::core_return;
use crate::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use crate::{Config, DT, TICK_HZ, World};

const N: u32 = 4;
const H: u32 = 6;
const DAY_S: f64 = 720.0;
const TAU: f64 = 60.0;
/// The spring's base rate, m³/s.
const BASE: f64 = 0.01;
/// The pump's set point, in seconds of base flow.
const SET_S: f64 = 200.0;
/// The set point the two above make, m³.
const SET: f64 = 2.0;

fn config(reentry_m3_per_s: f64, reservoir_set_s: f64) -> Config {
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
        reentry_m3_per_s,
        reentry_from_aquifer: true,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, length_min: DAY_S / 60.0, ..DayClock::default() },
        climate: cl,
        ..Config::default()
    };
    c.core.enabled = true;
    c.core.reservoir_set_s = reservoir_set_s;
    c
}

/// The world's config with the set point at `SET`.
fn held() -> Config {
    let c = config(BASE, SET_S);
    assert_eq!(c.core.reservoir_set_s * c.reentry_m3_per_s, SET, "fixture: the set point");
    c
}

/// The wet season's heart: two and a half world days in.
fn wet_tick() -> u64 {
    (2.5 * DAY_S * f64::from(TICK_HZ)) as u64
}

/// A world in the wet season with `sky` m³ of founding vapour, of which the Core drew `drawn`
/// into its reservoir, and then `seep` m³ moved from the aquifer into the reservoir (negative:
/// out of it), each booked as the sim books it. The reservoir holds `drawn + seep`.
fn world(config: Config, sky: f64, drawn: f64, seep: f64) -> World {
    let mut w = World::empty(config);
    w.spring_cell = Some((0, H - 1, 0));
    w.aquifer_m3 = 50.0;
    w.ledger.initial_stored = w.view().stored_m3();
    w.atmosphere_m3 = sky;
    w.ledger.initial_atmosphere = sky;
    w.atmosphere_m3 -= drawn;
    w.reservoir_m3 += drawn;
    w.ledger.atmosphere_out += drawn;
    w.ledger.core_drawn += drawn;
    w.aquifer_m3 -= seep;
    w.reservoir_m3 += seep;
    w.ledger.core_seep += seep;
    w.tick = wet_tick();
    assert_eq!(
        w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick),
        0.0,
        "fixture: the wet season"
    );
    books_close(&w, "fixture");
    w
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

/// One water step's share of the debt.
fn share() -> f64 {
    1.0 - (-DT / TAU).exp()
}

/// Water steps in `n` time constants.
fn taus(n: f64) -> u64 {
    (n * TAU * f64::from(TICK_HZ)).round() as u64
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

/// **A debt over the excess is paid down to the set point and no further**: 3 m³ owed, 3 m³
/// held, set point 2 m³. The return runs at its usual rate while it has room, then gives the
/// last 1 m³ over the set point and stops: the reservoir rests at 2 m³ (never under it on any
/// step), the sky has gained exactly 1 m³, and 2 m³ stay owed. The books close on every step.
#[test]
fn a_debt_over_the_excess_stops_at_the_set_point_and_stays_owed() {
    let mut w = world(held(), 4.0, 3.0, 0.0);
    let sky0 = w.atmosphere_m3;
    assert!(near(sky0, 1.0, 1e-15) && w.reservoir_m3 == 3.0, "fixture: 1 m³ in the sky, 3 held");

    // The first step has room (1 m³ over the set point against a 3 * share step): it runs at
    // the usual rate.
    core_return(&mut w);
    let first = w.atmosphere_m3 - sky0;
    assert!(near(first, 3.0 * share(), 1e-15), "the first step returned {first:e}, want {:e}", 3.0 * share());

    // Unheld it would return 3 * (1 - e^-t/τ): 1 m³ by t = τ ln 1.5 (about 0.41 τ). Three time
    // constants is far past that.
    for step in 1..taus(3.0) {
        core_return(&mut w);
        assert!(w.reservoir_m3 >= SET - 1e-12, "step {step}: the reservoir fell to {} under the set point {SET}", w.reservoir_m3);
        if step % 600 == 0 {
            books_close(&w, &format!("step {step}"));
        }
    }
    assert!(near(w.reservoir_m3, SET, 1e-12), "the reservoir rests at {}, not the set point {SET}", w.reservoir_m3);
    assert!(near(w.ledger.core_returned, 1.0, 1e-12), "returned {}, want the 1 m³ over the set point", w.ledger.core_returned);
    assert!(near(w.ledger.core_owed(), 2.0, 1e-12), "owed {}, want the 2 m³ it could not give", w.ledger.core_owed());
    assert!(near(w.atmosphere_m3, 2.0, 1e-12), "the sky holds {}, want 1 + 1", w.atmosphere_m3);
    assert!(near(w.ledger.atmosphere_in, 1.0, 1e-12), "the return is booked into the sky");
    books_close(&w, "held at the set point");

    // Held, it stays held: nothing moves on later steps, the debt included.
    let after = (w.atmosphere_m3, w.reservoir_m3, w.ledger.clone());
    for _ in 0..taus(1.0) {
        core_return(&mut w);
    }
    assert_eq!((w.atmosphere_m3, w.reservoir_m3, &w.ledger), (after.0, after.1, &after.2), "a held reservoir moved");
}

/// **At or under the set point nothing returns**, however much is owed: the reservoir, the sky
/// and every book stay as they were. Just over it, the step gives exactly the sliver over the
/// set point (less than its usual share) and no more.
#[test]
fn at_or_under_the_set_point_nothing_returns() {
    // At the set point: 3 drawn, 1 lifted back to the aquifer, 2 held.
    // Under it: 3 drawn, 1.5 lifted, 1.5 held.
    for (name, lifted) in [("at the set point", 1.0), ("under the set point", 1.5)] {
        let mut w = world(held(), 4.0, 3.0, -lifted);
        assert!(w.reservoir_m3 <= SET && w.ledger.core_owed() == 3.0, "fixture: {name}");
        let before = (w.atmosphere_m3, w.reservoir_m3, w.aquifer_m3, w.ledger.clone());
        for _ in 0..taus(1.0) {
            core_return(&mut w);
        }
        assert_eq!(
            (w.atmosphere_m3, w.reservoir_m3, w.aquifer_m3, &w.ledger),
            (before.0, before.1, before.2, &before.3),
            "{name}: something moved"
        );
    }

    // Just over: 1e-4 m³ over the set point, against a step's share of 3 * share (about 2.5e-3).
    let sliver = 1e-4;
    assert!(3.0 * share() > 10.0 * sliver, "fixture: the step's share is well over the sliver");
    let mut w = world(held(), 4.0, 3.0, -(1.0 - sliver));
    let sky0 = w.atmosphere_m3;
    core_return(&mut w);
    assert!(near(w.atmosphere_m3 - sky0, sliver, 1e-12), "returned {:e}, want the sliver {sliver:e}", w.atmosphere_m3 - sky0);
    assert!(near(w.reservoir_m3, SET, 1e-12), "the reservoir ends at {}, not the set point", w.reservoir_m3);
    assert!(w.reservoir_m3 >= SET - 1e-12, "it went under the set point: {}", w.reservoir_m3);
    books_close(&w, "just over");
}

/// **A debt under the excess is paid in full, as before the hold**: 1 m³ owed, 5 m³ held (1
/// drawn, 4 seeped), set point 2 m³. The relaxation runs to nothing owed; the reservoir ends at
/// 4 m³, still over the set point; the sky gets the whole 1 m³ back.
#[test]
fn a_debt_under_the_excess_is_paid_in_full() {
    let mut w = world(held(), 4.0, 1.0, 4.0);
    assert!(w.reservoir_m3 == 5.0, "fixture: 5 held");
    let sky0 = w.atmosphere_m3;
    core_return(&mut w);
    assert!(near(w.atmosphere_m3 - sky0, share(), 1e-15), "the first step returned {:e}, want {:e}", w.atmosphere_m3 - sky0, share());
    for _ in 1..taus(40.0) {
        core_return(&mut w);
    }
    assert!(w.ledger.core_owed() <= 1e-12, "{} still owed", w.ledger.core_owed());
    assert!(near(w.ledger.core_returned, 1.0, 1e-12), "returned {}", w.ledger.core_returned);
    assert!(near(w.reservoir_m3, 4.0, 1e-12), "the reservoir holds {}, want 5 - 1", w.reservoir_m3);
    assert!(near(w.atmosphere_m3, 4.0, 1e-12), "the sky holds {}, want all 4 back", w.atmosphere_m3);
    books_close(&w, "paid in full");
}

/// **A set point of 0 holds nothing back**: with either factor of it 0 (no base rate, or no
/// seconds of it), a 3 m³ debt on a 3 m³ reservoir is paid in full and the reservoir runs dry.
#[test]
fn a_set_point_of_zero_lets_the_reservoir_run_dry() {
    for (name, c) in [("no base rate", config(0.0, SET_S)), ("no set seconds", config(BASE, 0.0))] {
        let mut w = world(c, 4.0, 3.0, 0.0);
        for _ in 0..taus(40.0) {
            core_return(&mut w);
            assert!(w.reservoir_m3 >= -1e-12, "{name}: the reservoir went negative: {}", w.reservoir_m3);
        }
        assert!(w.ledger.core_owed() <= 1e-12 * 3.0, "{name}: {} still owed", w.ledger.core_owed());
        assert!(w.reservoir_m3.abs() <= 1e-12, "{name}: the reservoir kept {}", w.reservoir_m3);
        assert!(near(w.atmosphere_m3, 4.0, 1e-12), "{name}: the sky holds {}", w.atmosphere_m3);
        books_close(&w, name);
    }
}
