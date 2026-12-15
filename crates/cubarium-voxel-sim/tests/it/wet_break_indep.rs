//! **TESTS-WETBREAK**: the independent test pass for the wet season's break
//! (`cubarium_voxel::water::core_return`, ECO-REBALANCE WET-BREAK, Wrysk 2026-12-14, card
//! 20261214-s5d48): when a dry season ends, the Core breathes back into the sky the vapour it
//! drew out of the dry season's air.
//!
//! Every world here is a closed empty 4 x 4 x 4 world whose only water is `A` m³ of vapour at
//! moisture `M` (capacity share `1 / M`, no season warmth), the Core on with a spring and no
//! base flow (so the pump, the seep and the drawdown move nothing and the reservoir shows the
//! draw and the return alone), no rain, spells, fronts, drift or evaporation source. So by hand:
//! - the dry season draws the sky down towards `RH · A / M`, into the reservoir;
//! - in the wet season (dry-season level exactly 0) the sky is the only place the reservoir's
//!   water can go, so what the Core owes after `n` water steps of `dt` is
//!   `owed₀ · e^(−n·dt/τ)` with `τ = wet_break_s`, and once it is paid the sky holds `A` again.
//!
//! What the implementer's tests (`cubarium-voxel/src/wet_break_tests.rs`, which call
//! `core_return` by hand on a hand-booked draw) do not reach and these do: the real draw then
//! the real return through the whole water step, tick by tick across two seasons with a lead
//! and a lag; the rate through the water step (a second call in `slow_phases` would square the
//! decay); the live `Sim` schedules, chained and overlapped, at a water step every tick and
//! every four ticks; and the knob read from a world table.

use cubarium_voxel::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use cubarium_voxel::{Config, Core, DT, TICK_HZ, WaterBackend, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig};

const A: f64 = 1.0;
const M: f64 = 0.8;
const RH: f64 = 0.2;
/// The draw's time constant: the dry season's sky is at its target within seconds.
const DRAW_S: f64 = 1.0;
/// The return's time constant under test: 20 ticks.
const TAU: f64 = 1.0;

/// The world's climate: a dry season every world day of `day_min` minutes, the first half of
/// it, from tick 0, with `lead`/`lag` days of easing round it.
fn world(day_min: f64, lead: f64, lag: f64) -> World {
    let mut cl = Climate::tropical_jungle();
    cl.weather_speed = WeatherSpeed::Fixed(1.0);
    cl.drift_sd_c = 0.0;
    cl.fronts_per_day = 0.0;
    cl.spells = false;
    cl.wet_trend_sd = 0.0;
    cl.rh_max = 1e9;
    for m in [&mut cl.drizzle, &mut cl.shower, &mut cl.downpour] {
        m.lambda_max_per_h = 0.0;
    }
    cl.capacity_share = 1.0 / M;
    cl.dry_season = true;
    cl.dry_season_every_days = 1.0;
    cl.dry_season_len_days = 0.5;
    cl.dry_season_phase_days = 0.0;
    cl.dry_season_len_step_days = 0.0;
    cl.dry_season_wet_step_days = 0.0;
    cl.dry_season_jitter_days = 0.0;
    cl.dry_season_lead_days = lead;
    cl.dry_season_lag_days = lag;
    cl.dry_season_warm_c = 0.0;
    cl.dry_season_rain = 1.0;
    cl.dry_soil_evaporation_m_per_s = 0.0;
    cl.dry_season_rh = RH;
    cl.dry_air_draw_s = DRAW_S;
    cl.wet_break_s = TAU;
    let mut c = Config {
        width: 4,
        depth: 4,
        height: 4,
        voxel_m: 0.25,
        seed: 3,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: true,
        initial_atmosphere_m3: A,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        reentry_from_aquifer: true,
        reentry_floor_head_m: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, length_min: day_min, ..DayClock::default() },
        climate: cl,
        ..Config::default()
    };
    c.core = Core { enabled: true, seep_per_pump: 0.0, dry_pump_share: 0.0, ..Core::default() };
    let mut w = World::empty(c);
    w.set_spring_cell(Some((1, 1, 1)));
    w.set_water_backend(WaterBackend::Cpu);
    assert!((w.moisture() - M).abs() < 1e-12, "fixture: moisture {}", w.moisture());
    w
}

/// The dry season's level the water step at the world's current tick sees.
fn level(w: &World) -> f64 {
    let c = w.config();
    c.climate.dry_season_level(&c.day, c.seed, w.tick())
}

fn owed(w: &World) -> f64 {
    let l = w.view().ledger;
    l.core_drawn - l.core_returned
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
        assert!(r.abs() <= 1e-12, "{when}: the {name} books are off by {r:e}");
    }
}

/// **Two dry seasons, each drawn and given back, and nothing given back while a season lasts**:
/// through the whole water step (`World::step_with`), across two world days with a lead and a
/// lag round each dry season.
/// - At every tick whose dry-season level is over 0 (heart, lag, lead) the return stays put:
///   catches a return gated on `level < 1` or on the heart alone.
/// - At every tick it never returns more than was drawn, the reservoir never goes negative and
///   every book closes.
/// - From the first tick of level 0, one time constant of water steps leaves `e^(−1)` of what
///   was owed: catches a return the water step skips, runs twice (`e^(−2)`), or takes on `DT`'s
///   linear share.
/// - By the end of each wet stretch the debt is paid, the reservoir empty and the sky holds all
///   `A` again: catches a return that never finishes or stops short.
/// - The second season draws a full season's worth again and gives it back again.
#[test]
fn each_dry_seasons_draw_returns_to_the_sky_in_the_wet_season_and_never_during_one() {
    // A 2-minute day: heart [0, 60) s, lag to 72 s, wet (level 0) to 108 s, lead to 120 s.
    let (lead, lag) = (0.1, 0.1);
    let mut w = world(2.0, lead, lag);
    let ticks_per_day = (120.0 * f64::from(TICK_HZ)).round() as u64;
    let tau_ticks = (TAU / DT).round() as u64;
    assert_eq!(level(&w), 1.0, "fixture: the season's heart at tick 0");

    let mut wet_start: Option<(u64, f64)> = None;
    let mut wets: Vec<(u64, u64)> = Vec::new(); // (first, last) level-0 tick of each wet stretch
    let mut drawn_at_wet = Vec::new();
    let mut rate_checked = 0;
    for _ in 0..2 * ticks_per_day {
        let t = w.tick();
        let lvl = level(&w);
        let before = w.view().ledger.core_returned;
        if lvl == 0.0 && wet_start.is_none() {
            let o = owed(&w);
            wet_start = Some((t, o));
            drawn_at_wet.push(w.view().ledger.core_drawn);
            assert!(o > 0.5 * A, "tick {t}: the wet season opens owing only {o:e}");
        }
        w.step_with(1);
        let l = w.view().ledger.clone();
        if lvl > 0.0 {
            assert_eq!(l.core_returned, before, "tick {t}: the Core returned vapour at dry-season level {lvl}");
            if let Some((first, _)) = wet_start.take() {
                wets.push((first, t - 1));
            }
        }
        if let Some((first, o0)) = wet_start
            && t + 1 == first + tau_ticks
        {
            let left = owed(&w);
            let want = o0 * (-1.0f64).exp();
            assert!((left - want).abs() <= 1e-9 * o0, "one time constant into the wet season {left:e} is owed, want {want:e}");
            rate_checked += 1;
        }
        assert!(l.core_returned <= l.core_drawn * (1.0 + 1e-12), "tick {t}: returned {:e} of {:e} drawn", l.core_returned, l.core_drawn);
        assert!(w.reservoir_m3() >= -1e-15, "tick {t}: the reservoir went to {:e}", w.reservoir_m3());
        books_close(&w, &format!("tick {t}"));

        // The wet stretch's last tick: paid, the reservoir empty, the sky whole.
        if lvl == 0.0 && level(&w) > 0.0 {
            let v = w.view();
            assert!(owed(&w) <= 1e-9 * v.ledger.core_drawn, "tick {t}: the wet season ended still owing {:e}", owed(&w));
            assert!(v.reservoir_m3 <= 1e-9, "tick {t}: the reservoir still holds {:e}", v.reservoir_m3);
            let sky = v.atmosphere_m3 + v.cloud_m3;
            assert!((sky - A).abs() <= 1e-9, "tick {t}: the sky holds {sky} of the {A} it was founded with");
        }
    }
    assert_eq!(wets.len(), 2, "fixture: two wet stretches ended, saw {wets:?}");
    assert_eq!(rate_checked, 2, "fixture: the rate was checked in both wet seasons");
    // The wet stretch is where the configuration puts it: [72, 108) s of each day.
    for (k, &(first, last)) in wets.iter().enumerate() {
        let (d0, d1) = (first as f64 * DT - 120.0 * k as f64, (last + 1) as f64 * DT - 120.0 * k as f64);
        assert!((d0 - 72.0).abs() <= 2.0 * DT && (d1 - 108.0).abs() <= 2.0 * DT, "fixture: wet stretch {k} ran {d0} s to {d1} s");
    }
    let l = w.view().ledger.clone();
    assert!(w.view().ledger.rain_in == 0.0, "fixture: nothing rained");
    assert!(drawn_at_wet[1] - drawn_at_wet[0] > 0.5 * A, "the second dry season drew only {:e}", drawn_at_wet[1] - drawn_at_wet[0]);
    assert!(l.core_returned >= drawn_at_wet[1] * (1.0 - 1e-9), "both seasons' draws came back: {:e} of {:e}", l.core_returned, drawn_at_wet[1]);
}

/// **The live schedules return it once per water step, with that step's time**: a `Sim` run
/// through a dry season into the wet season, chained at a water step every tick and every four
/// ticks, and overlapped (one thread, so in place). Forty ticks into the wet season what is owed
/// is `owed₀ · e^(−40·dt/τ)` either way. Catches a schedule that never calls the return
/// (nothing back), calls it twice per water step (`e^(−4)`), or on every tick of a coarse step.
#[test]
fn the_live_schedules_return_the_draw_once_per_water_step() {
    const AFTER: u64 = 40;
    let want_share = (-(AFTER as f64) * DT / TAU).exp();
    for (overlap, every) in [(false, 1u32), (false, 4), (true, 1)] {
        let what = format!("overlap {overlap}, water every {every}");
        // A 1-minute day, no lead or lag: dry [0, 30) s, wet from 30 s.
        let mut sim = Sim::new(
            world(1.0, 0.0, 0.0),
            Flora::new(FloraConfig::default()),
            Fauna::new(FaunaConfig::default()),
            SimConfig { threads: 1, overlap, water_every: every },
            None,
        );
        let mut guard = 0;
        while level(sim.world()) > 0.0 {
            sim.step();
            guard += 1;
            assert!(guard < 2000, "{what}: the dry season never ended");
        }
        let o0 = owed(sim.world());
        assert!(o0 > 0.5 * A, "{what}: fixture: the season drew only {o0:e}");
        assert_eq!(sim.world().view().ledger.core_returned, 0.0, "{what}: returned before the wet season");
        for _ in 0..AFTER {
            sim.step();
        }
        let w = sim.world();
        assert!(level(w) == 0.0, "fixture: still the wet season");
        let left = owed(w);
        let want = o0 * want_share;
        assert!((left - want).abs() <= 1e-9 * o0, "{what}: {left:e} is owed after {AFTER} wet ticks, want {want:e}");
        assert!((w.reservoir_m3() - left).abs() <= 1e-12, "{what}: the reservoir holds {:e}, owed {left:e}", w.reservoir_m3());
        books_close(w, &what);
    }
}

/// **The knob is a world setting**: `[climate] wet_break_s` in a world table lands in the
/// config, and a world saved with it loads with it.
#[test]
fn wet_break_s_is_read_from_the_world_table_and_saved() {
    let table: toml::Table = "width = 8\nheight = 8\ndepth = 8\n[climate]\nwet_break_s = 7.25\n".parse().unwrap();
    let c = cubarium_voxel::world_config_from_table(table).expect("the table reads");
    assert_eq!(c.climate.wet_break_s, 7.25);
    c.validate().expect("7.25 s is a valid break");
    let back = World::load(&World::empty(c).save()).expect("the save loads");
    assert_eq!(back.config().climate.wet_break_s, 7.25);
}
