//! **TEST-PASS (independent), CORE-SEASON**: the cloud stage (saturation adjustment, the
//! cloud's own rain-out, events drawing cloud first, the valve on the whole sky, the drawn
//! cover), the season's warmth, and the Core's reservoir and pump. Expectations come from the
//! rules Wrysk set on 2026-10-19 and hand-worked relaxations (`x(t) = x0 · e^(−t/τ)`), never
//! from recorded output. Every test sets the knobs it reads; none reads a preset's tuning.

use super::*;
use crate::{Command, Config, Core, Material, World};

const MIN: u64 = TICKS_PER_MIN;
const E1: f64 = 0.367_879_441_171_442_33; // e^-1

/// No drift, no fronts, no natural hazards, no rain cooling, no season, the valve far away,
/// and the cloud stage on with every cloud process frozen (time constants infinite, a
/// threshold no cloud reaches). Each test thaws the one process it is about.
fn frozen() -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.dry_season = false;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_warm_c = 0.0;
    c.rh_max = 1e9;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
        m.cool_c = 0.0;
    }
    c.cloud_stage = true;
    c.cloud_condense_min = f64::INFINITY;
    c.cloud_evaporate_min = f64::INFINITY;
    c.cloud_rain_min = f64::INFINITY;
    c.cloud_rain_threshold = 1e9;
    // These tests pin the machinery as it ran before WEATHER-TIMING: the once-a-minute draw,
    // no day-scale trend, the dry season on its schedule with a step at each edge.
    // WEATHER-TIMING's own tests cover those knobs.
    c.rain_draw_s = 60.0;
    c.wet_trend_sd = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    // RAIN-SPELLS: the spell machine would rain whatever the hazards say. These tests pin the
    // hazard-driven events it replaced (its own tests cover it), so it is off here.
    c.spells = false;
    c
}

/// A closed 8 x 6 x 4 world on a bedrock floor (footprint 2 m², 2.5 m³ of open cells), every
/// drop aloft, the clock off (no diurnal term), no evaporation. `capacity_share` 1 makes what
/// the air holds at the mean temperature equal to the world's water, 1 m³.
fn sky(c: Climate) -> World {
    World::empty(Config {
        width: 8,
        height: 6,
        depth: 4,
        closed_water_budget: true,
        initial_atmosphere_m3: 1.0,
        rain_m_per_s: 1e-2,
        day: DayClock { mode: DayMode::Off, length_min: 120.0, ..DayClock::default() },
        climate: c,
        ..Config::default()
    })
}

/// Move `m3` of the sky's vapour into its cloud, booked as condensation.
fn seed_cloud(w: &mut World, m3: f64) {
    w.atmosphere_m3 -= m3;
    w.cloud_m3 += m3;
    w.ledger.condensed += m3;
}

fn books_close(w: &World, when: &str) {
    let v = w.view();
    assert!(v.total_residual().abs() < 1e-12, "{when}: total residual {:e}", v.total_residual());
    assert!(v.atmosphere_residual().abs() < 1e-12, "{when}: sky residual {:e}", v.atmosphere_residual());
    assert!(v.cloud_residual().abs() < 1e-12, "{when}: cloud residual {:e}", v.cloud_residual());
    assert!(v.reservoir_residual().abs() < 1e-12, "{when}: reservoir residual {:e}", v.reservoir_residual());
    assert!(w.cloud_m3 >= 0.0 && w.atmosphere_m3 >= 0.0 && w.reservoir_m3 >= 0.0, "{when}: a store went negative");
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-300)
}

// ------------------------------------------------------------------ 1. saturation adjustment

/// **A supersaturated sky condenses toward RH 1 over `cloud_condense_min`**: the excess over
/// what the air holds decays as e^(−t/τ), so after one τ it is e^-1 of where it began, the
/// sky's water is unchanged, and the cloud store and its ledger identity hold every tick.
#[test]
fn a_supersaturated_sky_condenses_its_excess_by_e_per_time_constant() {
    let mut c = frozen();
    c.capacity_share = 1.0 / 1.25; // RH 1.25 with every drop aloft
    c.cloud_condense_min = 1.0;
    let mut w = sky(c);
    let cap = 0.8;
    for t in 0..MIN {
        w.step_with(1);
        books_close(&w, &format!("tick {t}"));
    }
    assert_eq!(w.weather().temperature_c(), c.temperature_c, "fixture: the air sits at the mean");
    let excess = w.atmosphere_m3() - cap;
    assert!(close(excess, 0.2 * E1, 1e-9), "excess after one τ: {excess}, want {}", 0.2 * E1);
    assert!(close(w.cloud_m3(), 0.2 * (1.0 - E1), 1e-9), "cloud {}", w.cloud_m3());
    assert!(close(w.atmosphere_m3() + w.cloud_m3(), 1.0, 1e-12), "the sky keeps its water");
    assert_eq!(w.view().ledger.condensed, w.cloud_m3(), "every drop of cloud was condensed");
    assert!(w.rh() > 1.0, "relaxing, not snapping: vapour RH {}", w.rh());
}

/// **Cloud burns off into an unsaturated sky over `cloud_evaporate_min`**: the deficit decays
/// as e^(−t/τ) (a cloud exactly the deficit's size with it); a cloud smaller than the deficit
/// goes entirely and never below zero.
#[test]
fn cloud_evaporates_into_a_subsaturated_sky_and_never_below_zero() {
    let mut c = frozen();
    c.capacity_share = 1.0; // holds 1 m3
    c.cloud_evaporate_min = 2.0;
    // Cloud 0.3 under vapour 0.7: the deficit equals the cloud, both decay as e^(-t/τ).
    let mut w = sky(c);
    seed_cloud(&mut w, 0.3);
    for t in 0..2 * MIN {
        w.step_with(1);
        books_close(&w, &format!("tick {t}"));
    }
    assert!(close(w.cloud_m3(), 0.3 * E1, 1e-9), "cloud after one τ: {}, want {}", w.cloud_m3(), 0.3 * E1);
    assert!(close(w.view().ledger.cloud_evaporated, 0.3 * (1.0 - E1), 1e-9));
    // Cloud 0.1 in a sky that holds 2 m3 against 0.9 of vapour: a deficit of 1.1 takes it all.
    let mut c2 = c;
    c2.capacity_share = 2.0;
    let mut w = sky(c2);
    seed_cloud(&mut w, 0.1);
    for t in 0..20 * MIN {
        w.step_with(1);
        books_close(&w, &format!("small cloud, tick {t}"));
    }
    assert_eq!(w.cloud_m3(), 0.0, "the whole cloud burned off");
    assert!(close(w.atmosphere_m3(), 1.0, 1e-12));
}

/// **The season's warmth alone burns a cloud off a saturated sky with no source**
/// (CLOUD-CLEAR): vapour at exactly what the air holds at the mean, a cloud beside it, no
/// condensation, no rain. The +4 °C raises what the air holds past the whole sky's water
/// (`0.9 · e^(4·cc)` > 1), so every drop of the cloud comes back as vapour, booked as
/// `cloud_evaporated` and nothing else; with no season the cloud stays.
#[test]
fn a_warming_season_returns_a_sourceless_cloud_to_vapour() {
    let mut c = frozen();
    c.capacity_share = 0.9; // holds 0.9 m3 at the mean
    c.cloud_evaporate_min = 0.5;
    c.dry_season = true;
    c.dry_season_every_days = 1.0;
    c.dry_season_len_days = 0.5;
    c.dry_season_phase_days = 0.0;
    c.dry_season_warm_c = 4.0;
    c.dry_season_warm_min = 2.0;
    assert!(0.9 * (4.0 * c.cc_per_c).exp() > 1.0, "fixture: the warm air holds the whole sky");
    let mut cold = c;
    cold.dry_season_warm_c = 0.0;
    for (climate, warm) in [(c, true), (cold, false)] {
        let mut w = sky(climate);
        seed_cloud(&mut w, 0.1); // vapour 0.9 = what the air holds: saturated, not super
        for t in 0..30 * MIN {
            w.step_with(1);
            books_close(&w, &format!("warm {warm}, tick {t}"));
        }
        let l = w.view().ledger;
        assert_eq!(l.cloud_rain, 0.0, "no rain-out in the fixture");
        assert!(close(l.condensed, 0.1, 1e-12), "nothing condensed past the seed: {}", l.condensed);
        if warm {
            assert_eq!(w.cloud_m3(), 0.0, "the warm sky took the whole cloud");
            assert!(close(l.cloud_evaporated, 0.1, 1e-12), "evaporated {}", l.cloud_evaporated);
            assert!(close(w.atmosphere_m3(), 1.0, 1e-12), "the cloud came back as vapour");
        } else {
            assert!(close(w.cloud_m3(), 0.1, 1e-9), "a saturated sky with no warmth keeps its cloud: {}", w.cloud_m3());
            assert!(l.cloud_evaporated < 1e-10, "evaporated {}", l.cloud_evaporated);
        }
    }
}

// ------------------------------------------------------------------ 2. autoconversion

/// The share of the way a relaxation over `min` minutes goes in one tick: the spec's
/// "rains out over `cloud_rain_min`" as a first-order rate.
fn share(min: f64) -> f64 {
    1.0 - (-DT / (min * 60.0)).exp()
}

/// **Cloud under the threshold never rains; over it, the excess rains out as e^(−t/τ)**: the
/// threshold is `cloud_rain_threshold · C(mean)`, and what falls is exactly what left the
/// cloud store, every drop of it booked as cloud rain.
#[test]
fn cloud_rains_only_over_its_threshold_and_the_excess_decays_by_e_per_time_constant() {
    let mut c = frozen();
    c.capacity_share = 1.0;
    c.cloud_rain_threshold = 0.1; // 0.1 m3
    c.cloud_rain_min = 1.0;
    c.cloud_drizzle_r0 = 1e-9;
    c.cloud_shower_r0 = 1e9;
    c.cloud_downpour_r0 = 1e9;

    let mut under = sky(c);
    seed_cloud(&mut under, 0.099);
    for _ in 0..2 * MIN {
        under.step_with(1);
    }
    assert_eq!(under.cloud_m3(), 0.099, "under the threshold nothing rains");
    assert_eq!(under.view().ledger.cloud_rain, 0.0);
    assert_eq!(under.weather().cloud_mode(), RainMode::Clear);
    assert!(!under.view().is_raining());

    let mut over = sky(c);
    seed_cloud(&mut over, 0.3);
    over.step_with(1);
    assert_eq!(over.weather().cloud_mode(), RainMode::Drizzle);
    assert!(over.weather().event().is_none(), "the cloud's rain is no event");
    for t in 1..MIN {
        over.step_with(1);
        books_close(&over, &format!("tick {t}"));
    }
    let excess = over.cloud_m3() - 0.1;
    assert!(close(excess, 0.2 * E1, 1e-9), "excess after one τ: {excess}, want {}", 0.2 * E1);
    let l = &over.view().ledger;
    assert!(close(l.cloud_rain, 0.3 - over.cloud_m3(), 1e-12), "booked as cloud rain");
    assert!(close(l.rain_in, l.cloud_rain, 1e-12), "and all of it reached the ground");
}

/// **R₀ = 0 is a world that does not rain**, whatever its cloud.
#[test]
fn a_world_with_no_rain_unit_never_rains_its_cloud() {
    let mut c = frozen();
    c.capacity_share = 1.0;
    c.cloud_rain_threshold = 0.0;
    c.cloud_rain_min = 0.1;
    c.cloud_drizzle_r0 = 0.0;
    let mut w = World::empty(Config { rain_m_per_s: 0.0, ..sky(c).config().clone() });
    seed_cloud(&mut w, 0.5);
    for _ in 0..MIN {
        w.step_with(1);
    }
    assert_eq!(w.cloud_m3(), 0.5);
    assert_eq!(w.view().ledger.rain_in, 0.0);
}

/// **The drizzle hysteresis**: the cloud's rain starts at `cloud_drizzle_r0` and stops only
/// under half of it. A cloud whose excess starts at 1.5× the drizzle line rains down to half
/// the line and stops there; one that starts at 0.8× never starts, though it is over half.
/// The rate is the excess's rain-out over the world's footprint in R₀ (spec), so the excess
/// that rains at exactly the line is `E_d = r0_line · DT · footprint · R₀ / share`.
#[test]
fn cloud_rain_starts_at_the_drizzle_line_and_stops_only_under_half_of_it() {
    let mut c = frozen();
    c.capacity_share = 1.0;
    c.cloud_rain_threshold = 0.1;
    c.cloud_rain_min = 1.0;
    c.cloud_shower_r0 = 1e9;
    c.cloud_downpour_r0 = 1e9;
    let footprint = 8.0 * 4.0 * 0.25 * 0.25;
    let e_d = 0.01;
    c.cloud_drizzle_r0 = e_d * share(1.0) / (DT * footprint * 1e-2);

    let mut a = sky(c);
    seed_cloud(&mut a, 0.1 + 1.5 * e_d);
    let mut stopped_at = None;
    for t in 0..4 * MIN {
        a.step_with(1);
        if a.weather().cloud_mode() == RainMode::Clear && stopped_at.is_none() {
            stopped_at = Some((t, a.cloud_m3() - 0.1));
        }
        if stopped_at.is_some() {
            assert_eq!(a.weather().cloud_mode(), RainMode::Clear, "tick {t}: it stays stopped");
        }
    }
    let (t, excess) = stopped_at.expect("the rain stopped");
    assert!(t > MIN, "it rained on past the start line (stopped at tick {t})");
    let step = 0.5 * e_d * share(1.0) * 1.01;
    assert!(
        excess <= 0.5 * e_d && excess >= 0.5 * e_d - step,
        "stopped at excess {excess}, want just under {}",
        0.5 * e_d
    );

    let mut b = sky(c);
    seed_cloud(&mut b, 0.1 + 0.8 * e_d);
    for _ in 0..2 * MIN {
        b.step_with(1);
        assert_eq!(b.weather().cloud_mode(), RainMode::Clear, "under the start line it never starts");
    }
    assert_eq!(b.cloud_m3(), 0.1 + 0.8 * e_d);
}

/// **The cloud's rain holds no event slot**: while it drizzles, a certain shower still starts
/// at the next minute, no dry gap was drawn for the drizzle, and both fall together.
#[test]
fn cloud_rain_does_not_hold_the_event_slot_or_draw_a_dry_gap() {
    let mut c = frozen();
    c.capacity_share = 1.0;
    c.cloud_rain_threshold = 0.1;
    c.cloud_rain_min = 10.0;
    c.cloud_drizzle_r0 = 1e-9;
    c.cloud_shower_r0 = 1e9;
    c.cloud_downpour_r0 = 1e9;
    c.shower.lambda_max_per_h = f64::INFINITY;
    c.shower.stop_rh = 0.0;
    c.shower.longest_min = 60.0;
    c.dry_gap_min_s = 600.0;
    c.dry_gap_max_s = 600.0;
    let mut w = sky(c);
    seed_cloud(&mut w, 0.5);
    w.tick = 1; // the next minute boundary is a minute away
    for _ in 1..MIN {
        w.step_with(1);
        assert_eq!(w.weather().cloud_mode(), RainMode::Drizzle);
        assert!(w.weather().event().is_none());
    }
    assert_eq!(w.tick() % MIN, 0);
    assert_eq!(w.weather().gap_until(), 0, "the drizzle drew no dry gap");
    w.step_with(1);
    let e = w.weather().event().expect("the shower started under the drizzle");
    assert_eq!(e.mode, RainMode::Shower);
    assert_eq!(w.weather().cloud_mode(), RainMode::Drizzle, "and the drizzle falls on");
    assert_eq!(w.weather().counts.gap_blocked, [0, 0, 0]);
}

// ------------------------------------------------------------------ 3. events draw cloud first

/// **An event draws on the cloud first, then the vapour; the cloud's own rain comes out of
/// the cloud; whatever the ground refuses goes back, and every book closes.**
#[test]
fn an_event_draws_cloud_before_vapour_and_refunds_close_the_books() {
    let mut c = frozen();
    c.capacity_share = 1.0;
    let area = 8.0 * 4.0 * 0.0625; // 32 sky cells
    let rate_for = |m3: f64| m3 / (DT * area);

    // The event's 0.003 m3 against 0.002 of cloud: the cloud empties, the vapour pays 0.001.
    let mut w = sky(c);
    seed_cloud(&mut w, 0.002);
    let vapour = w.atmosphere_m3;
    let fell = crate::water::deliver_sky(&mut w, rate_for(0.003), 0.0);
    assert!(close(fell.event_m3, 0.003, 1e-12));
    assert_eq!(w.cloud_m3, 0.0);
    assert!(close(vapour - w.atmosphere_m3, 0.001, 1e-9));
    books_close(&w, "event past the cloud");

    // An event smaller than the cloud leaves the vapour untouched.
    let mut w = sky(c);
    seed_cloud(&mut w, 0.01);
    let vapour = w.atmosphere_m3;
    crate::water::deliver_sky(&mut w, rate_for(0.004), 0.0);
    assert_eq!(w.atmosphere_m3, vapour, "the vapour is not touched while cloud remains");
    assert!(close(w.cloud_m3, 0.006, 1e-9));
    books_close(&w, "event inside the cloud");

    // The cloud's own 0.004 comes first, then the event's 0.004 takes the cloud's last 0.002
    // and 0.002 of vapour.
    let mut w = sky(c);
    seed_cloud(&mut w, 0.006);
    let vapour = w.atmosphere_m3;
    let fell = crate::water::deliver_sky(&mut w, rate_for(0.004), 0.004);
    assert_eq!(w.cloud_m3, 0.0);
    assert!(close(vapour - w.atmosphere_m3, 0.002, 1e-9));
    assert!(close(fell.cloud_m3, 0.004, 1e-12) && close(fell.event_m3, 0.004, 1e-12), "{fell:?}");
    books_close(&w, "own rain then event");

    // A nearly brim-full world takes only 0.001 of 0.008 asked: the rest goes back to the sky,
    // no store is overdrawn, and what fell is what the ground got.
    let mut w = sky(c);
    seed_cloud(&mut w, 0.006);
    // Every open cell brim full but the top row, which keeps 0.001 m3 of room between its
    // 32 cells: the top row is the sky row.
    let cell_v = w.config.voxel_volume();
    for x in 0..8i64 {
        for z in 0..4u32 {
            for y in 1..6u32 {
                let v = if y == 5 { cell_v - 0.001 / 32.0 } else { cell_v };
                w.apply(Command::AddWater { x, y, z, volume_m3: v });
            }
        }
    }
    books_close(&w, "fixture");
    let before = (w.atmosphere_m3, w.cloud_m3, w.view().ledger.rain_in);
    let fell = crate::water::deliver_sky(&mut w, rate_for(0.004), 0.004);
    let got = w.view().ledger.rain_in - before.2;
    assert!(got < 0.008 * 0.5, "fixture: the ground refused most of it (took {got})");
    assert!(close(fell.event_m3 + fell.cloud_m3, got, 1e-9), "{fell:?} against {got}");
    let paid = (before.0 - w.atmosphere_m3) + (before.1 - w.cloud_m3);
    assert!(close(paid, got, 1e-9), "the sky paid exactly what fell: {paid} against {got}");
    assert!(w.cloud_m3 <= before.1 && w.atmosphere_m3 <= before.0);
    books_close(&w, "refund");
}

// ------------------------------------------------------------------ 4. the valve

/// **The forced downpour's valve reads vapour and cloud together**: a sky whose vapour is
/// only saturated but whose cloud lifts the whole sky past `rh_max` forces a downpour; one
/// just under it does not; `dry_season_hold_valve` holds it inside a season and only there.
#[test]
fn the_valve_reads_the_whole_sky_and_the_hold_lever_holds_it_in_a_season() {
    let forced_after_one_tick = |share: f64, season: bool, hold: bool| {
        let mut c = frozen();
        c.rh_max = 1.5;
        c.capacity_share = share;
        c.dry_season = season;
        c.dry_season_every_days = 1.0;
        c.dry_season_len_days = 0.5;
        c.dry_season_phase_days = 0.0;
        c.dry_season_hold_valve = hold;
        let mut w = sky(c);
        // Vapour at RH 1 exactly, the rest cloud.
        let cap = share;
        seed_cloud(&mut w, 1.0 - cap);
        w.step_with(1);
        assert_eq!(w.in_dry_season(), season, "fixture");
        w.weather().counts.forced
    };
    // 0.6: vapour RH 1, sky 1/0.6 = 1.67.
    assert_eq!(forced_after_one_tick(0.6, false, false), 1, "the cloud lifts the sky past the valve");
    // 0.7: sky 1.43.
    assert_eq!(forced_after_one_tick(0.7, false, false), 0, "under the valve nothing is forced");
    assert_eq!(forced_after_one_tick(0.6, true, true), 0, "held inside a season");
    assert_eq!(forced_after_one_tick(0.6, true, false), 1, "the lever off: the season does not hold it");
}

// ------------------------------------------------------------------ 5. the drawn cover

/// **The drawn cover follows the cloud store, not the humidity**: a saturated sky with no
/// cloud draws clear, and the cover is `cloud / (cloud_full_share · C(mean))`, clamped.
#[test]
fn the_drawn_cover_is_the_cloud_store_over_its_full_share() {
    let mut c = frozen();
    c.capacity_share = 1.0; // C(mean) = 1 m3
    c.cloud_full_share = 0.2;
    let cover = |cloud: f64| {
        let mut w = sky(c);
        seed_cloud(&mut w, cloud);
        w.step_with(1);
        assert_eq!(w.weather().mode(), RainMode::Clear, "fixture: nothing falls");
        f64::from(w.view().weather.cloud_cover)
    };
    assert_eq!(cover(0.0), 0.0, "a saturated sky with no cloud draws clear");
    assert!((cover(0.05) - 0.25).abs() < 1e-6);
    assert!((cover(0.1) - 0.5).abs() < 1e-6);
    assert_eq!(cover(0.5), 1.0, "clamped at full");
}

// ------------------------------------------------------------------ 6. the season's warmth

/// **The season's warmth ramps in and out over `dry_season_warm_min`** (e^-1 of the way left
/// after one constant, either way), is not scaled by the weather speed, lands in the air
/// temperature, and the convective moisture reads against the warmer air.
#[test]
fn the_seasons_warmth_ramps_in_and_out_over_its_constant_at_any_weather_speed() {
    for speed in [1.0, 5.0] {
        let mut c = frozen();
        c.capacity_share = 1.0;
        c.weather_speed = WeatherSpeed::Fixed(speed);
        c.dry_season = true;
        c.dry_season_every_days = 1.0;
        c.dry_season_len_days = 0.5;
        c.dry_season_phase_days = 0.0;
        c.dry_season_warm_c = 4.0;
        c.dry_season_warm_min = 2.0;
        let mut w = sky(c); // a 120 min day: the season holds for the first hour
        for _ in 0..2 * MIN {
            w.step_with(1);
        }
        assert!(w.in_dry_season());
        let s = w.weather().season_c();
        assert!(close(s, 4.0 * (1.0 - E1), 1e-9), "speed {speed}: warmth after one constant {s}");
        assert!(close(w.weather().temperature_c(), c.temperature_c + s, 1e-12));
        let m = w.moisture();
        let want = 1.0 / (c.cc_per_c * s).exp();
        assert!(close(m, want, 1e-9), "speed {speed}: moisture {m} against the warmer air's {want}");

        // Out: from the season's end, full warmth relaxes to e^-1 of it in one constant.
        let shut = (60 * 60 * TICK_HZ) as u64;
        w.tick = shut;
        w.weather.season_c = 4.0;
        for _ in 0..2 * MIN {
            w.step_with(1);
        }
        assert!(!w.in_dry_season());
        assert!(close(w.weather().season_c(), 4.0 * E1, 1e-9), "speed {speed}: out {}", w.weather().season_c());
    }
}

// ------------------------------------------------------------------ 7. the Core

const BASE: f64 = 1e-4;

/// An 8 x 8 x 2 slab: bedrock, a soil row, the spring on it at (3, 2, 0), an aquifer at
/// 0.5 m of head (0.175 m3), the stream aquifer-fed through the Core. The head-driven seep is
/// off so only the Core moves groundwater. Season: the first half of each 120 min day.
fn core_world(core: Core) -> World {
    let c = Config {
        width: 8,
        height: 8,
        depth: 2,
        voxel_m: 0.25,
        closed_water_budget: true,
        initial_atmosphere_m3: 0.0,
        initial_aquifer_head_m: 0.5,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: BASE,
        reentry_from_aquifer: true,
        reentry_floor_head_m: 0.0,
        core,
        day: DayClock { mode: DayMode::Off, length_min: 120.0, ..DayClock::default() },
        climate: {
            let mut c = frozen();
            c.dry_season = true;
            c.dry_season_every_days = 1.0;
            c.dry_season_len_days = 0.5;
            c.dry_season_phase_days = 0.0;
            c
        },
        ..Config::default()
    };
    let mut w = World::empty(c.clone());
    for x in 0..8 {
        for z in 0..2 {
            w.apply(Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    w.set_spring_cell(Some((3, 2, 0)));
    w
}

fn core(seep: f64, set_s: f64, cap_s: f64, surge: f64, band_s: f64, dry: f64) -> Core {
    Core {
        enabled: true,
        seep_per_pump: seep,
        reservoir_set_s: set_s,
        reservoir_cap_s: cap_s,
        surge_per_pump: surge,
        surge_band_s: band_s,
        dry_pump_share: dry,
        ..Core::default()
    }
}

const WET_TICK: u64 = 90 * 60 * TICK_HZ as u64; // 90 min into a 120 min day: outside the season
const DRY_TICK: u64 = 10 * 60 * TICK_HZ as u64; // inside it

/// Put `m3` of the aquifer into the reservoir, booked as seep.
fn charge(w: &mut World, m3: f64) {
    w.aquifer_m3 -= m3;
    w.reservoir_m3 += m3;
    w.ledger.core_seep += m3;
}

/// **The wet season's stream is the base flow swollen by the storm**, the reservoir paying
/// for it, and the books close.
#[test]
fn the_wet_season_stream_is_the_base_flow_times_one_plus_the_swell() {
    for swell in [0.0, 1.5] {
        let mut w = core_world(core(2.0, 10.0, 40.0, 1.5, 3.0, 0.0));
        w.tick = WET_TICK;
        charge(&mut w, 10.0 * BASE); // at the set point: no seep room, no surge
        w.weather.swell = swell;
        crate::water::reentry(&mut w);
        let want = BASE * (1.0 + swell);
        assert!(close(w.weather().stream_m3_s, want, 1e-12), "swell {swell}: stream {}", w.weather().stream_m3_s);
        assert!(close(w.reservoir_m3(), 10.0 * BASE - want * DT, 1e-12));
        books_close(&w, "wet stream");
    }
}

/// **The seep tops the reservoir up to its set point outside a season and to its capacity
/// inside one, and never past either; the pump is off in the season** (`dry_pump_share` 0).
#[test]
fn the_seep_stops_at_the_set_point_in_the_wet_and_at_the_cap_in_the_season() {
    let (set, cap) = (10.0 * BASE, 40.0 * BASE);
    let mut w = core_world(core(2.0, 10.0, 40.0, 1.5, 3.0, 0.0));
    w.tick = WET_TICK;
    for i in 0..2000 {
        crate::water::reentry(&mut w);
        assert!(w.reservoir_m3() <= set * (1.0 + 1e-12), "call {i}: reservoir {} over the set point", w.reservoir_m3());
    }
    assert!(w.reservoir_m3() >= set - BASE * DT * (1.0 + 1e-9), "it filled to the set point: {}", w.reservoir_m3());
    assert!(close(w.weather().stream_m3_s, BASE, 1e-12), "and the stream ran at base");
    books_close(&w, "wet");

    w.tick = DRY_TICK;
    let pumped = w.view().ledger.core_pumped;
    for i in 0..2000 {
        crate::water::reentry(&mut w);
        assert!(w.reservoir_m3() <= cap * (1.0 + 1e-12), "call {i}: reservoir {} over the cap", w.reservoir_m3());
        assert_eq!(w.weather().stream_m3_s, 0.0, "call {i}: the pump is off in the season");
    }
    assert!(close(w.reservoir_m3(), cap, 1e-9), "it filled to the cap: {}", w.reservoir_m3());
    assert_eq!(w.view().ledger.core_pumped, pumped, "nothing pumped in the season");
    books_close(&w, "dry");

    // A trickle share runs the pump at that share of the swollen flow.
    let mut t = core_world(core(2.0, 10.0, 40.0, 1.5, 3.0, 0.25));
    t.tick = DRY_TICK;
    charge(&mut t, 20.0 * BASE);
    t.weather.swell = 1.0;
    crate::water::reentry(&mut t);
    assert!(close(t.weather().stream_m3_s, 0.25 * 2.0 * BASE, 1e-12), "trickle {}", t.weather().stream_m3_s);
}

/// **The seep never takes the water table below the stream's floor**.
#[test]
fn the_seep_respects_the_aquifer_floor() {
    let mut w = core_world(core(2.0, 10.0, 40.0, 1.5, 3.0, 0.0));
    let floor_head = 0.5 - 0.0001; // 0.5 m of head, floor just under it
    w.config.reentry_floor_head_m = floor_head;
    let floor = w.config.aquifer_volume_for_head(floor_head);
    let spare = w.aquifer_m3 - floor;
    assert!(spare > 0.0 && spare < 10.0 * BASE, "fixture: less spare than the set point ({spare})");
    w.tick = DRY_TICK;
    for _ in 0..4000 {
        crate::water::reentry(&mut w);
        assert!(w.aquifer_m3 >= floor - 1e-15, "aquifer {} under its floor {floor}", w.aquifer_m3);
    }
    assert!(close(w.reservoir_m3(), spare, 1e-9), "it took the spare and no more");
}

/// **The return surge**: outside a season, a reservoir over its set point adds
/// `surge_per_pump` base flows in proportion to how far over it stands, full from one band up.
#[test]
fn the_surge_is_proportional_inside_its_band_and_full_beyond() {
    let (set_s, band_s) = (10.0, 4.0);
    for (over_s, share) in [(1.0, 0.25), (2.0, 0.5), (8.0, 1.0)] {
        let mut w = core_world(core(2.0, set_s, 40.0, 1.5, band_s, 0.0));
        w.tick = WET_TICK;
        charge(&mut w, (set_s + over_s) * BASE);
        crate::water::reentry(&mut w);
        let want = BASE * (1.0 + 1.5 * share);
        assert!(close(w.weather().stream_m3_s, want, 1e-9), "over {over_s} s: stream {} want {want}", w.weather().stream_m3_s);
        books_close(&w, "surge");
    }
}

/// **A blocked spring keeps its water in the reservoir**: nothing is pumped or invented.
#[test]
fn a_roofed_spring_keeps_the_reservoir() {
    let mut w = core_world(core(2.0, 10.0, 40.0, 1.5, 3.0, 0.0));
    w.apply(Command::SetMaterial { x: 3, y: 2, z: 0, material: Material::Rock });
    w.tick = WET_TICK;
    charge(&mut w, 10.0 * BASE);
    crate::water::reentry(&mut w);
    assert_eq!(w.reservoir_m3(), 10.0 * BASE);
    assert_eq!(w.view().ledger.core_pumped, 0.0);
    assert_eq!(w.weather().stream_m3_s, 0.0);
    books_close(&w, "roofed");
}

/// **The Core off is the old aquifer-fed stream exactly**: it draws `base · (1 + swell) · dt`
/// straight from the aquifer, inside the season as outside, books no Core terms and keeps no
/// reservoir; and a whole run is independent of every Core knob.
#[test]
fn the_core_off_is_the_old_aquifer_fed_stream_and_ignores_its_knobs() {
    let mut off = core(2.0, 10.0, 40.0, 1.5, 3.0, 0.0);
    off.enabled = false;
    for tick in [WET_TICK, DRY_TICK] {
        let mut w = core_world(off);
        w.tick = tick;
        w.weather.swell = 0.5;
        let before = w.aquifer_m3;
        crate::water::reentry(&mut w);
        let want = BASE * (1.0 + 0.5) * DT;
        assert_eq!(w.aquifer_m3, before - want, "tick {tick}: the old draw, bit for bit");
        assert_eq!(w.weather().stream_m3_s, want / DT);
        assert_eq!(w.reservoir_m3(), 0.0);
        assert_eq!((w.view().ledger.core_seep, w.view().ledger.core_pumped), (0.0, 0.0));
    }
    let mut other = core(0.3, 900.0, 1000.0, 9.0, 1.0, 0.7);
    other.enabled = false;
    let (mut a, mut b) = (core_world(off), core_world(other));
    for w in [&mut a, &mut b] {
        w.tick = 60 * 60 * TICK_HZ as u64 - 200; // across the season's end
    }
    for _ in 0..400 {
        a.step_with(1);
        b.step_with(1);
    }
    assert_eq!(a.view().ledger, b.view().ledger, "the run does not read the Core's knobs while it is off");
    assert_eq!(a.aquifer_m3, b.aquifer_m3);
    assert_eq!(a.free, b.free);
}

// ------------------------------------------------------------------ 8. the stage off

/// **The cloud stage off is the old weather**: a supersaturated sky stays vapour (no cloud is
/// made, no cloud term booked), the cover is the humidity ramp, the drizzle mode keeps its own
/// hazard, and a stormy run is independent of every cloud knob.
#[test]
fn the_stage_off_makes_no_cloud_and_ignores_every_cloud_knob() {
    let stormy = |cloud_knob: f64| {
        let mut c = frozen();
        c.cloud_stage = false;
        c.rh_max = 1.5;
        c.capacity_share = 1.0 / 1.3;
        c.drizzle.lambda_max_per_h = 20.0;
        c.shower.lambda_max_per_h = 10.0;
        c.cloud_condense_min = cloud_knob;
        c.cloud_evaporate_min = cloud_knob;
        c.cloud_rain_min = cloud_knob;
        c.cloud_rain_threshold = cloud_knob * 1e-3;
        c.cloud_full_share = cloud_knob;
        c.cloud_drizzle_r0 = cloud_knob * 1e-3;
        sky(c)
    };
    let (mut a, mut b) = (stormy(1.0), stormy(0.05));
    for _ in 0..10 * MIN {
        a.step_with(1);
        b.step_with(1);
        assert_eq!(a.cloud_m3(), 0.0);
    }
    assert_eq!(a.view().ledger, b.view().ledger);
    assert_eq!(a.atmosphere_m3(), b.atmosphere_m3());
    assert_eq!(a.weather().counts, b.weather().counts);
    let l = a.view().ledger.clone();
    assert_eq!((l.condensed, l.cloud_evaporated, l.cloud_rain), (0.0, 0.0, 0.0));
    assert!(l.rain_in > 0.0, "fixture: it rained");

    // The drizzle mode keeps its own hazard: a certain one starts at the first minute.
    let mut c = frozen();
    c.cloud_stage = false;
    c.capacity_share = 1.0 / 1.3;
    c.drizzle.lambda_max_per_h = f64::INFINITY;
    let mut w = sky(c);
    w.step_with(1);
    assert_eq!(w.weather().event().map(|e| e.mode), Some(RainMode::Drizzle), "the drizzle hazard runs with the stage off");

    // The cover is the humidity ramp: a frozen, unraining sky at RH 1.3.
    let mut c = frozen();
    c.cloud_stage = false;
    c.capacity_share = 1.0 / 1.3;
    let mut w = sky(c);
    w.step_with(1);
    assert_eq!(w.cloud_m3(), 0.0, "no cloud without the stage");
    let ramp = ((w.rh() - c.cloud_start_rh) / c.cloud_span_rh).clamp(0.0, 1.0);
    assert!((f64::from(w.view().weather.cloud_cover) - ramp).abs() < 1e-6);
}

// ------------------------------------------------------------------ 9-11. whole runs

/// A whole running world: a soil slab with the Core, a supersaturated sky that condenses and
/// rains out, natural showers, and the season ending part way (warm air burning cloud off,
/// then cooling).
fn living(threads_seed: u64) -> World {
    let mut w = core_world(core(2.0, 10.0, 40.0, 1.5, 3.0, 0.0));
    w.config.seed = threads_seed;
    let c = &mut w.config.climate;
    c.capacity_share = 0.3;
    c.cloud_condense_min = 0.5;
    c.cloud_evaporate_min = 0.5;
    c.cloud_rain_min = 0.5;
    c.cloud_rain_threshold = 0.02;
    c.cloud_drizzle_r0 = 0.001;
    c.dry_season_warm_c = 6.0;
    c.dry_season_warm_min = 0.2;
    c.shower.lambda_max_per_h = 30.0;
    c.rh_max = 3.0;
    w.config.rain_m_per_s = 2e-3;
    w.atmosphere_m3 = 0.0;
    // Lift some groundwater into the sky so there is weather to have; book it as such. The
    // world holds 0.175 m3, the air 0.0525 at the mean and 0.080 at the season's 6 degC: the
    // sky reads 1.24 cool (it condenses) and 0.81 warm (its cloud burns off).
    let lift = 0.065;
    w.aquifer_m3 -= lift;
    w.atmosphere_m3 += lift;
    w.ledger.evaporation_out += lift;
    w.ledger.atmosphere_in += lift;
    charge(&mut w, 30.0 * BASE);
    w.tick = 60 * 60 * TICK_HZ as u64 - 2 * MIN; // two minutes before the season ends
    w
}

/// **Total water, cloud and reservoir included, is constant to rounding over many ticks, and
/// every new flux actually ran** (a stage that did nothing would conserve too).
#[test]
fn the_books_close_over_a_season_end_with_every_new_flux_running() {
    // DRY-AIR's draw on and off: on, it holds the season's sky dry, so its cloud never rains;
    // off, the cloud stage runs its whole course.
    for draw in [true, false] {
        let mut w = living(1);
        if !draw {
            w.config.climate.dry_season_rh = 1.0;
        }
        let total = w.view().total_water_m3();
        for t in 0..8 * MIN {
            w.step_with(1);
            let v = w.view();
            assert!(v.total_residual().abs() < 1e-10, "draw {draw}, tick {t}: total residual {:e}", v.total_residual());
            assert!(v.atmosphere_residual().abs() < 1e-10, "draw {draw}, tick {t}: sky residual {:e}", v.atmosphere_residual());
            assert!(v.water_residual().abs() < 1e-10, "draw {draw}, tick {t}: in-world residual {:e}", v.water_residual());
            assert!(v.cloud_residual().abs() < 1e-10, "draw {draw}, tick {t}: cloud residual {:e}", v.cloud_residual());
            assert!(v.reservoir_residual().abs() < 1e-10, "draw {draw}, tick {t}: reservoir residual {:e}", v.reservoir_residual());
            assert!((v.total_water_m3() - total).abs() < 1e-10, "draw {draw}, tick {t}: water {} against {total}", v.total_water_m3());
        }
        let l = w.view().ledger.clone();
        assert!(l.condensed > 0.0, "draw {draw}: condensed");
        assert!(l.cloud_evaporated > 0.0, "draw {draw}: burned off in the warm season");
        if draw {
            assert!(l.core_drawn > 0.0, "the Core drew on the season's sky");
        } else {
            assert!(l.cloud_rain > 0.0, "rained out");
            assert_eq!(l.core_drawn, 0.0, "no draw with the target at 1");
        }
        assert!(l.core_seep > 30.0 * BASE, "draw {draw}: seeped");
        assert!(l.core_pumped > 0.0, "draw {draw}: pumped after the season");
    }
}

/// **Serial = parallel across a season boundary**: one thread and four hold the same water in
/// every store (free, pore, aquifer, reservoir, vapour, cloud) to summation-order rounding.
#[test]
fn one_thread_and_four_agree_across_the_season_end() {
    let mut one = living(3);
    let mut four = one.clone();
    for t in 0..6 * MIN {
        one.step_with(1);
        four.step_with(4);
        let (a, b) = (one.view(), four.view());
        let pairs = [
            ("stored", a.stored_m3(), b.stored_m3()),
            ("aquifer", a.aquifer_m3, b.aquifer_m3),
            ("reservoir", a.reservoir_m3, b.reservoir_m3),
            ("vapour", a.atmosphere_m3, b.atmosphere_m3),
            ("cloud", a.cloud_m3, b.cloud_m3),
        ];
        for (name, x, y) in pairs {
            assert!((x - y).abs() <= 1e-9 * x.abs().max(1e-6), "tick {t}: {name} {x} against {y}");
        }
        assert_eq!(one.in_dry_season(), four.in_dry_season());
        assert_eq!(one.weather().cloud_mode(), four.weather().cloud_mode(), "tick {t}");
    }
    assert!(!one.in_dry_season(), "fixture: the run crossed the season's end");
}

/// **A snapshot carries the new state**: cloud, reservoir, the season's warmth, the cloud's
/// rain mode and rate, and their ledger terms come back, and the restored world steps on
/// exactly as the original.
#[test]
fn a_snapshot_round_trips_the_cloud_reservoir_and_season_state() {
    let mut w = living(5);
    // DRY-AIR's draw clears a dry season's sky (its vapour to 0.2, so the cloud burns off and
    // the Core takes it): off here, so there is cloud to carry.
    w.config.climate.dry_season_rh = 1.0;
    for _ in 0..3 * MIN {
        w.step_with(1);
    }
    assert!(
        w.cloud_m3() > 0.0 && w.reservoir_m3() > 0.0 && w.weather().season_c() > 0.0,
        "fixture: state to carry: cloud {} reservoir {} warmth {} vapour {} rh {} sky {} mode {:?} {:?}",
        w.cloud_m3(), w.reservoir_m3(), w.weather().season_c(), w.atmosphere_m3(), w.rh(), w.sky_rh(), w.weather().cloud_mode(), w.view().ledger
    );
    let mut back = crate::snapshot::decode(&crate::snapshot::encode(&w)).expect("decodes");
    assert_eq!(back.cloud_m3(), w.cloud_m3());
    assert_eq!(back.reservoir_m3(), w.reservoir_m3());
    assert_eq!(back.weather().season_c(), w.weather().season_c());
    assert_eq!(back.weather().cloud_mode(), w.weather().cloud_mode());
    assert_eq!(back.weather().cloud_rain_m_s(), w.weather().cloud_rain_m_s());
    assert_eq!(back.view().ledger, w.view().ledger);
    for _ in 0..MIN {
        w.step_with(1);
        back.step_with(1);
    }
    assert_eq!(back.cloud_m3(), w.cloud_m3());
    assert_eq!(back.reservoir_m3(), w.reservoir_m3());
    assert_eq!(back.atmosphere_m3(), w.atmosphere_m3());
    assert_eq!(back.weather().season_c(), w.weather().season_c());
}
