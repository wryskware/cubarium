//! The weather model's function tests (WX1, `design/handoffs/voxel-weather-2026-09-24.md`
//! "Tests first"). Tiny worlds, a few hundred ticks at most.

use super::*;
use crate::{Command, Config, World};

const MIN: u64 = TICKS_PER_MIN;

#[test]
fn a_loaded_cycle_keeps_the_saved_sun_and_advances_at_the_new_rate() {
    let mut world = World::empty(Config {
        width: 8, height: 8, depth: 8,
        day: DayClock { mode: DayMode::Cycle, length_min: 4.0, start_hour: 6.0, ..DayClock::default() },
        ..Config::default()
    });
    world.tick = 180;
    world.set_wall_clock(None);
    let mut loaded = World::load(&world.save()).unwrap();
    let saved_sun = loaded.weather.sun;
    loaded.set_loaded_cycle(8.0, None).unwrap();
    assert_eq!(loaded.tick(), 180);
    assert_eq!(loaded.config().day.day_s(), 8.0);
    assert_eq!(loaded.weather.sun, saved_sun);
    let next = loaded.config().day.sun(181, None);
    assert!((next.phase - saved_sun.phase - DT / 8.0).abs() < 1e-12);

    loaded.set_loaded_cycle(8.0, Some(1.0 / 3.0)).unwrap();
    assert_eq!(loaded.day_phase(), 1.0 / 3.0);
    assert!((loaded.config().day.cycle_phase(180) - 1.0 / 3.0).abs() < 1e-12);
    assert!(loaded.set_loaded_cycle(f64::NAN, None).is_err());
    assert_eq!(loaded.config().day.day_s(), 8.0);
    crate::water::rain(&mut loaded);
    assert!((loaded.view().weather.day_phase - 1.0_f32 / 3.0).abs() < 1e-6);
    loaded.advance_tick();
    crate::water::rain(&mut loaded);
    assert!((f64::from(loaded.view().weather.day_phase) - (1.0 / 3.0 + DT / 8.0)).abs() < 1e-6);
}

/// A calm climate: no drift, no fronts, no rain unless a test asks for one. Hazards are
/// zero, so nothing starts on its own.
fn calm() -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    // These tests pin the event machinery as it runs without the cloud stage (CORE-SEASON
    // keeps it reachable with `cloud_stage = false`; the stage has its own tests).
    c.cloud_stage = false;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
    }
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

/// A closed 8 x 4 world on a bedrock floor with `aloft` cubic metres in the sky and
/// nothing on the ground, the clock off (full day, no diurnal term). With every drop
/// aloft, RH is `1 / capacity_share` until rain moves some of it down.
fn sky_world(climate: Climate, aloft: f64) -> World {
    World::empty(Config {
        width: 8,
        height: 6,
        depth: 4,
        closed_water_budget: true,
        initial_atmosphere_m3: aloft,
        rain_m_per_s: 1e-2,
        day: DayClock {
            mode: DayMode::Off,
            ..DayClock::default()
        },
        climate,
        ..Config::default()
    })
}

fn residual(w: &World) -> f64 {
    w.view().total_residual().abs()
}

#[test]
fn capacity_halves_with_ten_degrees_of_cooling() {
    let c = Climate::tropical_jungle();
    let warm = c.capacity_m3(100.0, c.temperature_c);
    let cold = c.capacity_m3(100.0, c.temperature_c - 10.0);
    assert!(
        (warm - 0.03 * 100.0).abs() < 1e-12,
        "3 % of the world at the mean"
    );
    let ratio = cold / warm;
    assert!(
        (0.45..0.55).contains(&ratio),
        "10 °C of cooling halves it: {ratio}"
    );
}

#[test]
fn rh_at_the_hard_limit_forces_a_downpour_inside_the_dry_gap() {
    let mut c = calm();
    c.capacity_share = 1.0 / 1.6;
    let mut w = sky_world(c, 1.0);
    w.weather.gap_until = 100 * MIN;
    assert!(w.rh() >= Climate::default().rh_max, "{}", w.rh());
    w.step();
    assert_eq!(w.weather().mode(), RainMode::Downpour);
    assert_eq!(w.weather().counts.forced, 1);
    assert_eq!(w.weather().counts.downpours, 1);
    assert!(w.view().is_raining());
}

#[test]
fn a_certain_hazard_starts_at_the_next_minute_and_the_gap_blocks_it() {
    let mut c = calm();
    c.capacity_share = 1.0 / 1.2;
    c.shower.lambda_max_per_h = f64::INFINITY;
    c.dry_gap_min_s = 300.0;
    c.dry_gap_max_s = 900.0;
    let mut w = sky_world(c, 1.0);
    // Tick 0 is a minute boundary and nothing has rained yet: no gap.
    w.step();
    assert_eq!(w.weather().mode(), RainMode::Shower, "starts at the minute");
    assert_eq!(w.weather().counts.showers, 1);

    // Inside a gap the minute's draw still happens, counts, and starts nothing.
    let mut w = sky_world(w.config().climate.clone(), 1.0);
    w.weather.gap_until = 10 * MIN;
    w.step();
    assert_eq!(w.weather().mode(), RainMode::Clear);
    assert_eq!(w.weather().counts.gap_blocked, [0, 1, 0]);
    // Not again until the next minute.
    for _ in 1..MIN {
        w.step();
    }
    assert_eq!(w.weather().counts.gap_blocked, [0, 1, 0]);
    w.step();
    assert_eq!(w.weather().counts.gap_blocked, [0, 2, 0]);
    assert_eq!(w.weather().counts.showers, 0);
}

#[test]
fn an_event_stops_at_its_stop_rh() {
    let mut c = calm();
    c.capacity_share = 1.0 / 0.75;
    c.shower.lambda_max_per_h = f64::INFINITY;
    c.shower.stop_rh = 0.7;
    c.shower.longest_min = 60.0;
    let mut w = sky_world(c, 1.0);
    w.step();
    assert_eq!(w.weather().mode(), RainMode::Shower);
    let mut ticks = 1;
    while w.weather().mode() != RainMode::Clear && ticks < 400 {
        w.step();
        ticks += 1;
    }
    assert_eq!(
        w.weather().mode(),
        RainMode::Clear,
        "stopped within {ticks} ticks"
    );
    let rh = w.rh();
    assert!(
        rh <= 0.7 && rh > 0.6,
        "stopped at the stop RH, not past it: {rh}"
    );
    let last = w.weather().last_finished().expect("an event finished");
    assert_eq!(last.mode, RainMode::Shower);
    assert!(last.volume_m3 > 0.0);
}

#[test]
fn an_event_stops_at_its_longest_duration() {
    let mut c = calm();
    c.capacity_share = 1.0 / 1.2;
    c.drizzle.lambda_max_per_h = f64::INFINITY;
    c.drizzle.stop_rh = 0.0;
    c.drizzle.rate_r0 = 1e-4;
    c.drizzle.longest_min = 3.0 / 60.0; // three seconds: 60 ticks
    let mut w = sky_world(c, 1.0);
    for _ in 0..60 {
        w.step();
        assert_eq!(w.weather().mode(), RainMode::Drizzle);
    }
    w.step();
    assert_eq!(w.weather().mode(), RainMode::Clear);
    let last = w.weather().last_finished().expect("an event finished");
    assert_eq!(last.end_tick - last.start_tick, 60);
}

#[test]
fn lightning_strikes_only_in_a_downpour_and_the_last_strike_persists() {
    // A shower: no strikes however long it runs.
    let mut c = calm();
    c.capacity_share = 1.0 / 1.2;
    c.shower.lambda_max_per_h = f64::INFINITY;
    c.shower.stop_rh = 0.0;
    c.strike_min_s = 0.05;
    c.strike_max_s = 0.05;
    let mut w = sky_world(c.clone(), 1.0);
    for _ in 0..40 {
        w.step();
    }
    assert_eq!(w.weather().mode(), RainMode::Shower);
    assert_eq!(w.weather().counts.strikes, 0);
    assert!(w.view().weather.last_strike.is_none());

    // A forced downpour: strikes, and the view keeps the last one after it ends.
    c.capacity_share = 1.0 / 1.6;
    c.downpour.longest_min = 1.0;
    let mut w = sky_world(c, 1.0);
    for _ in 0..40 {
        w.step();
    }
    assert_eq!(w.weather().mode(), RainMode::Downpour);
    assert!(w.weather().counts.strikes > 0);
    while w.weather().mode() == RainMode::Downpour {
        w.step();
    }
    let strikes = w.weather().counts.strikes;
    let strike = w.view().weather.last_strike.expect("a strike");
    assert!(strike.x < 8 && strike.z < 4);
    for _ in 0..40 {
        w.step();
    }
    assert_eq!(
        w.weather().counts.strikes,
        strikes,
        "none outside the downpour"
    );
    assert_eq!(
        w.view().weather.last_strike,
        Some(strike),
        "the last one persists"
    );
}

#[test]
fn a_front_raises_rh_at_a_fixed_store() {
    let mut c = calm();
    c.capacity_share = 1.0 / 0.6;
    c.front_onset_min = 0.05;
    let mut w = sky_world(c, 1.0);
    w.step();
    let (store, rh0, t0) = (w.atmosphere_m3(), w.rh(), w.weather().temperature_c());
    w.weather.front = Some(Front {
        start_tick: w.tick(),
        depth_c: 3.0,
    });
    for _ in 0..100 {
        w.step();
    }
    assert_eq!(w.atmosphere_m3(), store, "nothing rained or evaporated");
    assert!(
        w.weather().temperature_c() < t0 - 2.5,
        "{}",
        w.weather().temperature_c()
    );
    assert!(w.rh() > rh0 * 1.15, "{} against {rh0}", w.rh());
}

#[test]
fn evaporation_is_zero_at_saturation() {
    // A pond under a sky at `rh`, capacity share 0.5: RH = aloft / (0.5 * total).
    let pond = |rh: f64| {
        let mut c = calm();
        c.capacity_share = 0.5;
        let mut w = World::empty(Config {
            width: 8,
            height: 6,
            depth: 4,
            closed_water_budget: true,
            evaporation_m_per_s: 1e-4,
            day: DayClock {
                mode: DayMode::Off,
                ..DayClock::default()
            },
            climate: c,
            ..Config::default()
        });
        for x in 0..8 {
            for z in 0..4 {
                w.apply(Command::AddWater {
                    x,
                    y: 1,
                    z,
                    volume_m3: 0.01,
                });
            }
        }
        // aloft / (ground + aloft) = rh / 2.
        let ground = w.view().stored_m3();
        let aloft = ground * (rh / 2.0) / (1.0 - rh / 2.0);
        w.apply(Command::AddAtmosphere { volume_m3: aloft });
        assert!((w.rh() - rh).abs() < 1e-9, "{}", w.rh());
        w.step();
        w.view().ledger.evaporation_out
    };
    assert!(pond(0.5) > 0.0, "an unsaturated sky lifts water");
    assert!(pond(0.9) < pond(0.5), "less as it fills");
    assert!(pond(1.0) < pond(0.5) * 1e-9, "none at saturation");
    assert_eq!(pond(1.2), 0.0, "none past it");
    assert_eq!(
        evaporation_scale(&Climate::tropical_jungle(), 1.0, 26.0),
        0.0
    );
    assert_eq!(
        evaporation_scale(&Climate::tropical_jungle(), 1.3, 26.0),
        0.0
    );
    assert!((evaporation_scale(&Climate::tropical_jungle(), 0.6, 26.0) - 1.0).abs() < 1e-12);
}

#[test]
fn the_diurnal_low_is_at_sunrise() {
    let (rise, set) = (0.165, 0.835);
    let mut low = (f64::INFINITY, 0.0);
    let mut high = (f64::NEG_INFINITY, 0.0);
    for i in 0..10_000 {
        let p = i as f64 / 10_000.0;
        let d = diurnal_shape(p, rise, set, DayClock::default().temperature_peak_fraction);
        if d < low.0 {
            low = (d, p);
        }
        if d > high.0 {
            high = (d, p);
        }
    }
    assert!(
        (low.1 - rise).abs() < 1e-3,
        "coolest at sunrise, not {}",
        low.1
    );
    let peak = rise + (set - rise) * 2.0 / 3.0;
    assert!(
        (high.1 - peak).abs() < 1e-3,
        "warmest two thirds into the day, not {}",
        high.1
    );
    assert!((low.0 + 1.0).abs() < 1e-6 && (high.0 - 1.0).abs() < 1e-6);
}

#[test]
fn a_cycle_clock_has_its_sunrise_noon_and_midnight() {
    let clock = DayClock {
        mode: DayMode::Cycle,
        length_min: 120.0,
        daylight: 0.67,
        start_hour: 8.0,
        ..DayClock::default()
    };
    assert!(
        (clock.cycle_phase(0) - 8.0 / 24.0).abs() < 1e-12,
        "starts at 08:00"
    );
    // Half a cycle later is 20:00.
    assert!((clock.cycle_phase(60 * MIN) - 20.0 / 24.0).abs() < 1e-9);
    let (rise, set) = clock.cycle_rise_set();
    assert!((rise - 0.165).abs() < 1e-12 && (set - 0.835).abs() < 1e-12);
    let noon = Sun::at(&DayClock::default(), 0.5, rise, set);
    assert!((noon.elevation - 70f64.to_radians()).abs() < 1e-9);
    assert!((noon.daylight - 1.0).abs() < 1e-12);
    let dawn = Sun::at(&DayClock::default(), rise, rise, set);
    assert!(dawn.elevation.abs() < 1e-9);
    assert!((dawn.daylight - 0.5).abs() < 1e-9, "twilight is half light");
    let midnight = Sun::at(&DayClock::default(), 0.0, rise, set);
    assert!(midnight.elevation < 0.0);
    assert_eq!(midnight.daylight, 0.0);
}

#[test]
fn an_off_clock_lights_the_simulation_and_shows_the_look() {
    let mut w = World::empty(Config {
        width: 4,
        height: 4,
        depth: 2,
        day: DayClock {
            mode: DayMode::Off,
            look: Look::Night,
            ..DayClock::default()
        },
        ..Config::default()
    });
    w.step();
    assert_eq!(w.life_daylight(), 1.0, "the simulation is always lit");
    assert_eq!(w.day_phase(), 0.5);
    let v = w.view().weather;
    assert_eq!(v.daylight, 0.0, "the picture is the night look");
    assert_eq!(v.day_phase, 0.0);
    assert!(v.sun_elevation < 0.0);
}

#[test]
fn a_local_clock_reads_the_injected_wall_time() {
    // 2026-03-20 12:00 UTC, the March equinox: on the prime meridian solar noon is within
    // the equation of time (~7.5 min) of 12:00, and at 90° W it is six hours later.
    let t = 1_774_008_000.0; // 2026-03-20T12:00:00Z
    let clock = |lon: f64| DayClock {
        mode: DayMode::Local,
        latitude: Some(0.0),
        longitude: Some(lon),
        ..DayClock::default()
    };
    let (phase, rise, set) = clock(0.0).local_phase(t);
    assert!((phase - 0.5).abs() < 0.01, "{phase}");
    assert!(
        ((set - rise) - 0.5).abs() < 0.02,
        "an equinox day is half the day: {rise}..{set}"
    );
    let (phase, ..) = clock(-90.0).local_phase(t);
    assert!((phase - 0.25).abs() < 0.01, "{phase}");

    // Without a place, 06:00 and 18:00 on the local wall clock.
    let (phase, rise, set) = DayClock::default().civil_phase(t, 3600.0);
    assert!((phase - 13.0 / 24.0).abs() < 1e-9);
    assert_eq!((rise, set), (0.25, 0.75));

    // A world in local mode takes its phase from the injected clock.
    let mut w = World::empty(Config {
        width: 4,
        height: 4,
        depth: 2,
        day: clock(-90.0),
        ..Config::default()
    });
    w.set_wall_clock(Some(t));
    w.step();
    assert!((w.day_phase() - 0.25).abs() < 0.01, "{}", w.day_phase());
}

#[test]
fn the_ledger_holds_through_a_forced_storm() {
    let mut c = calm();
    c.capacity_share = 0.05;
    let mut w = World::empty(Config {
        width: 8,
        height: 6,
        depth: 4,
        closed_water_budget: true,
        evaporation_m_per_s: 1e-4,
        rain_m_per_s: 1e-2,
        day: DayClock {
            mode: DayMode::Off,
            ..DayClock::default()
        },
        climate: c,
        ..Config::default()
    });
    w.apply(Command::AddWater {
        x: 2,
        y: 1,
        z: 1,
        volume_m3: 0.01,
    });
    w.apply(Command::AddAtmosphere { volume_m3: 0.05 });
    assert!(w.rh() >= Climate::default().rh_max);
    for _ in 0..200 {
        w.step();
        assert!(residual(&w) < 1e-12, "{}", residual(&w));
    }
    assert!(w.weather().counts.forced >= 1);
    assert!(w.view().ledger.rain_in > 0.0);
}

#[test]
fn the_tropical_jungle_parses_from_a_toml_with_one_override() {
    let c: Config = toml::from_str(
        "[climate]\npreset = \"tropical_jungle\"\ntemperature_c = 27.0\n\n[climate.downpour]\nrate_r0 = 1.2\n",
    )
    .expect("a climate table");
    let preset = Climate::tropical_jungle();
    assert_eq!(c.climate.temperature_c, 27.0);
    assert_eq!(c.climate.downpour.rate_r0, 1.2);
    assert_eq!(
        c.climate.downpour.rh50, preset.downpour.rh50,
        "the rest is the preset"
    );
    assert_eq!(c.climate.diurnal_c, preset.diurnal_c);
    assert_eq!(c.climate.dry_gap_max_s, preset.dry_gap_max_s);

    let err = toml::from_str::<Config>("[climate]\npreset = \"tundra\"\n").unwrap_err();
    assert!(format!("{err}").contains("tropical_jungle"), "{err}");

    // A snapshot carries the climate whole.
    let back = through_a_save(&c);
    assert_eq!(back.climate, c.climate);
}

/// A config as a save carries it and reads it back: the named-field document beside the
/// state ([`crate::savedoc`]). (Before SAVE-EXTENSIBLE these went through postcard; the
/// config has not been positional in a save since, and WRAP-CORE's skipped `topology` reads
/// back only from a self-describing document.)
fn through_a_save(c: &crate::Config) -> crate::Config {
    let doc = crate::savedoc::to_doc(c);
    let (back, ignored) =
        crate::savedoc::from_doc_skipping(&doc, &crate::Config::default(), crate::config::SKIPPED_FIELDS).expect("round trips");
    assert!(ignored.is_empty(), "{ignored:?}");
    back
}

#[test]
fn auto_speed_is_nature_on_a_24_hour_day_and_five_on_a_2_hour_one() {
    let clock = |mode, length_min| DayClock {
        mode,
        length_min,
        ..DayClock::default()
    };
    let auto = WeatherSpeed::Auto;
    // The test's own exponent: the one that makes a 2-hour day five times nature's pace.
    let e = 5f64.ln() / 12f64.ln();
    assert!((auto.factor(&clock(DayMode::Cycle, 1440.0), e) - 1.0).abs() < 1e-12);
    let two_hours = auto.factor(&clock(DayMode::Cycle, 120.0), e);
    assert!((two_hours - 5.0).abs() < 1e-9, "{two_hours}");
    assert_eq!(auto.factor(&clock(DayMode::Local, 120.0), e), 1.0, "local is nature");
    assert_eq!(
        auto.factor(&clock(DayMode::Off, 120.0), e),
        two_hours,
        "off counts length_min"
    );
    assert_eq!(WeatherSpeed::Fixed(2.0).factor(&clock(DayMode::Local, 120.0), e), 2.0);

    // The longest durations shrink by it, the hazards grow by it, the gap does not move.
    let nature = Climate {
        weather_speed: WeatherSpeed::Auto,
        auto_speed_exponent: e,
        ..Climate::tropical_jungle()
    };
    let fast = nature.at_speed(&clock(DayMode::Cycle, 120.0));
    for (n, f) in [
        (&nature.drizzle, &fast.drizzle),
        (&nature.shower, &fast.shower),
        (&nature.downpour, &fast.downpour),
    ] {
        assert!((f.longest_min * two_hours - n.longest_min).abs() < 1e-9);
        assert!((f.lambda_max_per_h - n.lambda_max_per_h * two_hours).abs() < 1e-9);
        assert_eq!(f.rate_r0, n.rate_r0);
    }
    assert_eq!(fast.dry_gap_max_s, nature.dry_gap_max_s);
    assert_eq!(fast.strike_mean_s, nature.strike_mean_s);

    // A snapshot keeps `auto` as auto, and a TOML may say either.
    let c: crate::Config = toml::from_str("[climate]\nweather_speed = \"auto\"\n").unwrap();
    assert_eq!(c.climate.weather_speed, WeatherSpeed::Auto);
    let c: crate::Config = toml::from_str("[climate]\nweather_speed = 3\n").unwrap();
    assert_eq!(c.climate.weather_speed, WeatherSpeed::Fixed(3.0));
    let back = through_a_save(&c);
    assert_eq!(back.climate.weather_speed, WeatherSpeed::Fixed(3.0));
    let auto_cfg = crate::Config::default();
    let back = through_a_save(&auto_cfg);
    assert_eq!(back.climate.weather_speed, WeatherSpeed::Auto);
}

#[test]
fn the_stream_swells_in_a_downpour_and_is_gone_two_and_a_half_minutes_after() {
    let mut c = calm();
    c.capacity_share = 1.0;
    c.storm_stream_gain = 2.0;
    // The downpour stops with the sky well above the stream's floor (RH 0.5), so the
    // stream can still pay for the swell after it.
    c.downpour.stop_rh = 0.8;
    let mut w = World::empty(Config {
        width: 8,
        height: 8,
        depth: 2,
        closed_water_budget: true,
        initial_atmosphere_m3: 0.5,
        rain_m_per_s: 1e-2,
        reentry_m3_per_s: 0.002,
        day: DayClock {
            mode: DayMode::Off,
            ..DayClock::default()
        },
        climate: c,
        ..Config::default()
    });
    for x in 0..8 {
        for z in 0..2 {
            w.apply(Command::SetMaterial {
                x,
                y: 1,
                z,
                material: crate::Material::Soil,
            });
        }
    }
    w.set_spring_cell(Some((3, 2, 0)));
    w.step();
    let calm_flow = w.weather().stream_m3_s();
    assert!((calm_flow - 0.002).abs() < 1e-12, "{calm_flow}");

    assert!(w.force_rain(RainMode::Downpour));
    let mut peak = 0.0f64;
    while w.weather().mode() == RainMode::Downpour {
        w.step();
        peak = peak.max(w.weather().swell());
        assert!(w.view().total_residual().abs() < 1e-12);
    }
    assert!(peak > 0.1, "the swell rose: {peak}");
    assert!(
        w.weather().stream_m3_s() > calm_flow * 1.1,
        "and the stream with it"
    );
    for _ in 0..150 * crate::TICK_HZ {
        w.step();
    }
    assert!(
        w.weather().swell() <= 0.05 * peak,
        "{} of {peak}",
        w.weather().swell()
    );
    assert!(w.view().total_residual().abs() < 1e-12);
}

/// WX1b: showers and downpours start and stop on the moisture `M` (the store against the
/// capacity at the **mean** temperature); drizzle keeps RH. At the afternoon peak of a
/// ±5 °C day the same store reads M 1.0 and RH 0.70.
#[test]
fn convective_rain_reads_moisture_and_drizzle_reads_rh() {
    let at_peak = |mut climate: Climate| {
        climate.diurnal_c = 5.0;
        climate.capacity_share = 1.0; // every drop aloft: M = 1
        let day = DayClock::default();
        let (rise, set) = day.cycle_rise_set();
        World::empty(Config {
            width: 8,
            height: 6,
            depth: 4,
            closed_water_budget: true,
            initial_atmosphere_m3: 1.0,
            rain_m_per_s: 1e-2,
            day: DayClock {
                length_min: 120.0,
                start_hour: 24.0 * (rise + (set - rise) * 2.0 / 3.0),
                ..day
            },
            climate,
            ..Config::default()
        })
    };
    let mut c = calm();
    c.shower.lambda_max_per_h = f64::INFINITY;
    c.shower.rh50 = 0.9;
    c.shower.width = 0.01;
    c.shower.stop_rh = 0.8;
    c.shower.longest_min = 60.0;
    let mut w = at_peak(c);
    assert!((w.moisture() - 1.0).abs() < 1e-9, "M {}", w.moisture());
    assert!(w.rh() < 0.72, "the warm afternoon reads RH {}", w.rh());
    w.step();
    assert_eq!(w.weather().mode(), RainMode::Shower, "M over rh50 starts it");
    let start = w.weather().event().copied().expect("a shower");
    assert!((start.moisture - 1.0).abs() < 1e-6 && start.rh < 0.72);
    let mut ticks = 1;
    while w.weather().mode() != RainMode::Clear && ticks < 2000 {
        w.step();
        ticks += 1;
    }
    let m = w.moisture();
    assert!(ticks > 1, "RH under the stop value does not end it");
    assert!(m <= 0.8 && m > 0.7, "it stopped at M 0.8: M {m}, RH {}", w.rh());
    assert!(residual(&w) < 1e-12);

    // Drizzle at the same store and the same gate stays dry: RH is 0.70.
    let mut c = calm();
    c.drizzle.lambda_max_per_h = f64::INFINITY;
    c.drizzle.rh50 = 0.9;
    c.drizzle.width = 0.01;
    c.drizzle.stop_rh = 0.8;
    let mut w = at_peak(c);
    for _ in 0..2 * MIN + 1 {
        w.step();
    }
    assert_eq!(w.weather().counts.drizzles, 0, "RH 0.70 is under the stop value");
    // With the clock off RH is M, 1.0, and the same drizzle starts at once.
    let mut w = sky_world(c, 1.0);
    w.config.climate.capacity_share = 1.0;
    w.step();
    assert_eq!(w.weather().mode(), RainMode::Drizzle);
}

/// WX1b: the atmosphere-fed stream draws only while the sky stands above RH 0.5, and
/// never takes it below.
#[test]
fn the_atmosphere_fed_stream_stops_at_rh_one_half() {
    let mut c = calm();
    c.capacity_share = 1.0 / 0.6; // every drop aloft: RH 0.6
    let mut w = World::empty(Config {
        width: 8,
        height: 8,
        depth: 2,
        closed_water_budget: true,
        initial_atmosphere_m3: 1.0,
        rain_m_per_s: 1e-2,
        reentry_m3_per_s: 0.01,
        day: DayClock {
            mode: DayMode::Off,
            ..DayClock::default()
        },
        climate: c,
        ..Config::default()
    });
    for x in 0..8 {
        for z in 0..2 {
            w.apply(Command::SetMaterial {
                x,
                y: 1,
                z,
                material: crate::Material::Soil,
            });
        }
    }
    w.set_spring_cell(Some((3, 2, 0)));
    assert!((w.rh() - 0.6).abs() < 1e-9, "{}", w.rh());
    assert!((w.stream_floor_m3() - 0.5 / 0.6).abs() < 1e-9);
    w.step();
    assert!(w.weather().stream_m3_s() > 0.0, "above the floor it runs");
    // 0.1 of the capacity above the floor at 0.01 m³/s: gone in well under a minute.
    for _ in 0..60 * crate::TICK_HZ {
        w.step();
        assert!(w.rh() >= 0.5 - 1e-9, "never below the floor: {}", w.rh());
    }
    assert!(w.rh() < 0.5 + 1e-6, "it drew down to it: {}", w.rh());
    assert_eq!(w.weather().stream_m3_s(), 0.0, "and stopped");
    assert!(residual(&w) < 1e-12);
}

/// Rain falls from cloud: a shower on a dry afternoon sky (RH ~0.3, which alone reads
/// clear) still shows at least 0.75 cover; drizzle 0.6, a downpour 0.9, clear sky none.
#[test]
fn rain_falls_from_at_least_its_modes_cloud() {
    let mut c = calm();
    c.capacity_share = 1.0 / 0.3; // every drop aloft: RH 0.3, cover 0 by the RH rule
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.stop_rh = 0.0; // falls on however dry the sky
    }
    for (mode, floor) in [
        (RainMode::Drizzle, 0.6),
        (RainMode::Shower, 0.75),
        (RainMode::Downpour, 0.9),
    ] {
        let mut w = sky_world(c, 1.0);
        assert_eq!(w.view().weather.cloud_cover, 0.0, "a dry sky is clear");
        assert!(w.force_rain(mode));
        w.step();
        assert_eq!(w.weather().mode(), mode);
        let cover = w.view().weather.cloud_cover;
        assert!((cover - floor).abs() < 1e-6, "{mode:?}: {cover}");
    }
}

// ------------------------------------------------------------------ the dry season
// Package DRY-SEASON (2026-10-06, design/webmodel/meadow.md §11.5-11.6). Every test reads
// the knobs it sets; none reads a preset's values.

/// `calm()` with a dry season of the given knobs, on.
fn seasonal(every: f64, len: f64, phase: f64, rain: f64) -> Climate {
    let mut c = calm();
    c.dry_season = true;
    c.dry_season_every_days = every;
    c.dry_season_len_days = len;
    c.dry_season_phase_days = phase;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_rain = rain;
    // DRY-SEASON's season, kept as levers by CORE-SEASON: the valve held, no warmth, no cloud
    // stage. These tests pin those levers; CORE-SEASON's season has its own.
    c.dry_season_hold_valve = true;
    c.dry_season_warm_c = 0.0;
    c.cloud_stage = false;
    c
}

/// The tick `days` world days in, on `clock`.
fn tick_at(clock: &DayClock, days: f64) -> u64 {
    (days * clock.day_s() / crate::DT).round() as u64
}

#[test]
fn the_season_clock_opens_and_closes_on_its_knobs_phase_included() {
    let (every, len, phase) = (3.0, 0.5, 2.0);
    let c = seasonal(every, len, phase, 0.0);
    for clock in [
        DayClock::default(),
        DayClock { length_min: 45.0, ..DayClock::default() },
        DayClock { mode: DayMode::Off, length_min: 300.0, ..DayClock::default() },
    ] {
        let at = |d: f64| c.in_dry_season(&clock, 0, tick_at(&clock, d));
        // Nothing before the phase, though `phase mod every` would fall in a season.
        assert!(!at(0.0) && !at(0.25) && !at(phase - 0.01), "{clock:?}: no season before the phase");
        assert!(!at(phase - every + 0.1), "{clock:?}");
        // Open at the phase for `len`, then shut until the next period.
        assert!(at(phase) && at(phase + len * 0.5) && at(phase + len - 0.01), "{clock:?}: open");
        assert!(!at(phase + len + 0.01) && !at(phase + every - 0.01), "{clock:?}: shut");
        assert!(at(phase + every) && at(phase + 4.0 * every + len * 0.9), "{clock:?}: every period");
        assert!(!at(phase + 4.0 * every + len + 0.01), "{clock:?}");
    }
    // The switch off: never in season, whatever the other knobs say.
    let mut off = c;
    off.dry_season = false;
    let clock = DayClock::default();
    assert!((0..200).all(|k| !off.in_dry_season(&clock, 0, tick_at(&clock, k as f64 * 0.1))));
    // A season of no length or no period is no season.
    for (e, l) in [(every, 0.0), (0.0, len)] {
        let mut z = c;
        z.dry_season_every_days = e;
        z.dry_season_len_days = l;
        assert!(!z.in_dry_season(&clock, 0, tick_at(&clock, phase + 0.1 * len)));
    }
}

#[test]
fn the_seasons_rain_scale_is_its_knob_inside_and_one_outside() {
    let c = seasonal(4.0, 1.0, 1.0, 0.37);
    let clock = DayClock::default();
    assert_eq!(c.rain_scale(&clock, 0, tick_at(&clock, 1.5)), 0.37);
    assert_eq!(c.rain_scale(&clock, 0, tick_at(&clock, 2.5)), 1.0);
    assert_eq!(c.rain_scale(&clock, 0, tick_at(&clock, 0.5)), 1.0);
    let mut off = c;
    off.dry_season = false;
    assert_eq!(off.rain_scale(&clock, 0, tick_at(&clock, 1.5)), 1.0);
}

/// A sky world whose shower hazard is all but certain each minute, with the clock off at
/// a 120-minute day: the season the test asks for.
fn showery_world(c: Climate) -> World {
    let mut c = c;
    c.capacity_share = 1.0 / 1.2;
    c.shower.lambda_max_per_h = 1e9;
    c.dry_gap_min_s = 0.0;
    c.dry_gap_max_s = 0.0;
    let mut w = sky_world(c, 1.0);
    w.config.day.length_min = 120.0;
    w
}

#[test]
fn natural_starts_are_suppressed_inside_the_season_and_not_outside() {
    // Season over the first half of each day from day 0.
    let c = seasonal(1.0, 0.5, 0.0, 0.0);
    let mut w = showery_world(c);
    for _ in 0..3 * MIN {
        w.step();
    }
    assert!(w.in_dry_season(), "the test sits inside the season");
    assert_eq!(w.weather().counts.showers, 0, "no natural start in the season");

    // The same sky outside the season: it starts at the next minute.
    let mut w = showery_world(c);
    w.tick = tick_at(&w.config.day, 0.75);
    w.step();
    assert!(!w.in_dry_season());
    assert_eq!(w.weather().counts.showers, 1, "a natural start outside the season");

    // A season whose rain multiplier is one leaves the hazards alone.
    let mut w = showery_world(seasonal(1.0, 0.5, 0.0, 1.0));
    w.step();
    assert_eq!(w.weather().counts.showers, 1);
}

#[test]
fn the_forced_downpour_is_held_off_inside_the_season_and_fires_once_it_ends() {
    // Measured on dry-hills (DRY-SEASON fixture): with the release valve kept, the closed
    // cycle refills to rh_max about 45 min after each downpour and forces another, so a
    // 2-hour season never dries the ground. Inside a season the valve waits.
    let mut c = seasonal(1.0, 0.5, 0.0, 0.0);
    c.capacity_share = 1.0 / (c.rh_max + 0.1);
    let mut w = sky_world(c, 1.0);
    w.config.day.length_min = 120.0;
    assert!(c.in_dry_season(&w.config.day, w.config.seed, w.tick));
    assert!(w.rh() >= c.rh_max);
    for _ in 0..3 * MIN {
        w.step();
    }
    assert_eq!(w.weather().mode(), RainMode::Clear, "no forced downpour inside the season");
    assert_eq!(w.weather().counts.forced, 0);
    // The first tick past the season's end: the stored water falls.
    w.tick = tick_at(&w.config.day, 0.5);
    assert!(!w.in_dry_season());
    w.step();
    assert_eq!(w.weather().mode(), RainMode::Downpour);
    assert_eq!(w.weather().counts.forced, 1);
}

#[test]
fn the_switch_off_reproduces_the_weather_without_a_season() {
    // Main's weather: the climate with no season knobs touched.
    let mut plain = calm();
    plain.shower.lambda_max_per_h = 30.0;
    plain.drizzle.lambda_max_per_h = 30.0;
    plain.drift_sd_c = 1.0;
    plain.fronts_per_day = 5.0;
    let run = |c: Climate| {
        let mut w = sky_world(c, 1.0);
        w.config.climate.capacity_share = 1.0 / 1.1;
        w.config.day = DayClock { length_min: 20.0, ..DayClock::default() };
        for _ in 0..400 {
            w.step();
        }
        for _ in 0..8 {
            for _ in 0..MIN {
                w.step();
            }
        }
        (w.weather().clone(), w.atmosphere_m3, w.view().stored_m3())
    };
    let base = run(plain);
    // Every season knob at its most drastic, the switch off.
    let mut off = plain;
    off.dry_season = false;
    off.dry_season_every_days = 0.01;
    off.dry_season_len_days = 0.01;
    off.dry_season_phase_days = 0.0;
    off.dry_season_rain = 0.0;
    assert_eq!(run(off), base, "the switch off is main's weather, exactly");
    // The same knobs on change it: the test can tell.
    let mut on = off;
    on.dry_season = true;
    assert_ne!(run(on).0.counts, base.0.counts, "the season on suppresses rain");
}

#[test]
fn the_season_knobs_flow_from_toml_and_through_a_snapshot() {
    let c: Config = toml::from_str(
        "[climate]\npreset = \"tropical_jungle\"\ndry_season = true\ndry_season_every_days = 7.0\n\
         dry_season_len_days = 0.75\ndry_season_phase_days = 3.5\ndry_season_rain = 0.25\n",
    )
    .expect("a climate table");
    assert!(c.climate.dry_season);
    assert_eq!(c.climate.dry_season_every_days, 7.0);
    assert_eq!(c.climate.dry_season_len_days, 0.75);
    assert_eq!(c.climate.dry_season_phase_days, 3.5);
    assert_eq!(c.climate.dry_season_rain, 0.25);
    let off: Config = toml::from_str("[climate]\ndry_season = false\n").expect("one line");
    assert!(!off.climate.dry_season);
    let back = through_a_save(&c);
    assert_eq!(back.climate, c.climate);
}

/// ECO-C2: the biological year (`bio_year_days`) is cleanly decoupled from the Core's
/// dry-season schedule — changing `dry_season_*` knobs or toggling `dry_season` never alters
/// `Climate::year` or `Climate::year_s`.
#[test]
fn the_biological_year_follows_bio_year_days_independently_of_dry_season() {
    for bio_days in [40.0, 12.0, 3.0] {
        for (dry_on, phase, every, len, lstep, wstep) in [
            (true, 7.0, 9.5, 2.5, 0.5, 0.5),
            (false, 5.0, 5.0, 1.0, 0.0, 0.0),
            (true, 0.0, 2.0, 1.0, 0.25, 0.25),
        ] {
            let mut c = calm();
            c.bio_year_days = bio_days;
            c.dry_season = dry_on;
            c.dry_season_phase_days = phase;
            c.dry_season_every_days = every;
            c.dry_season_len_days = len;
            c.dry_season_len_step_days = lstep;
            c.dry_season_wet_step_days = wstep;
            for clock in [DayClock::default(), DayClock { length_min: 45.0, ..DayClock::default() }] {
                let at = |d: f64| c.year(&clock, tick_at(&clock, d)).expect("a biological year");
                assert_eq!(at(0.0).number, 0);
                assert!(at(0.0).phase < 1e-9);
                for d in [0.0, 0.3, bio_days * 0.5, bio_days, bio_days * 2.75] {
                    let y = at(d);
                    let want = d / bio_days;
                    assert_eq!(y.number, want.floor() as i64, "bio {bio_days} day {d}");
                    assert!((y.phase - (want - want.floor())).abs() < 1e-6, "{y:?} at day {d}");
                    assert!((0.0..1.0).contains(&y.phase));
                }
                assert!((c.year_s(&clock) - bio_days * clock.day_s()).abs() < 1e-9);
            }
        }
    }
    // Zero bio_year_days disables the biological year even while dry seasons remain active.
    let mut c = seasonal(4.0, 1.0, 2.0, 0.0);
    c.bio_year_days = 0.0;
    let clock = DayClock::default();
    assert!(c.year(&clock, tick_at(&clock, 2.5)).is_none());
    assert_eq!(c.year_s(&clock), 0.0);
    assert!(c.in_dry_season(&clock, 0, tick_at(&clock, 2.5)));
}

/// ECO-C2: the O(1) progressive Core dry-season schedule matches brute-force cycle summation
/// across varied step/cap/floor configurations, lengthens dry spells and shortens wet spells
/// monotonically up to their bounds, and disables cleanly when `dry_season_len_days == 0`.
#[test]
fn progressive_core_dry_season_escalates_monotonically_and_matches_cycle_sum() {
    let cases = [
        // (phase, every, len, len_step, len_max, wet_step, wet_min)
        (7.0, 9.5, 2.5, 0.5, 6.0, 0.5, 3.0),
        (5.0, 8.0, 1.5, 0.75, 4.0, 1.25, 2.0),
        (2.0, 6.0, 1.0, 0.0, 6.0, 0.5, 1.5),
        (3.0, 5.0, 1.0, 0.4, 2.5, 0.0, 1.0),
        (0.0, 4.0, 1.0, 2.0, 2.0, 5.0, 0.5),
    ];
    let clock = DayClock { length_min: 12.0, ..DayClock::default() };
    for (phase, every, len, lstep, lmax, wstep, wmin) in cases {
        let mut c = calm();
        c.dry_season = true;
        c.dry_season_phase_days = phase;
        c.dry_season_every_days = every;
        c.dry_season_len_days = len;
        c.dry_season_len_step_days = lstep;
        c.dry_season_len_max_days = lmax;
        c.dry_season_wet_step_days = wstep;
        c.dry_season_wet_min_days = wmin;

        // Nothing before the first dry season.
        if phase > 0.0 {
            assert!(!c.in_dry_season(&clock, 0, tick_at(&clock, 0.0)));
            assert!(!c.in_dry_season(&clock, 0, tick_at(&clock, phase - 0.05)));
            assert!(c.dry_season_cycle(&clock, 0, tick_at(&clock, phase - 0.05)).is_none());
        }

        // Walk cycles 0..14 explicitly and check exact boundaries and monotonicity.
        let mut cursor = phase;
        let mut prev_dry = 0.0_f64;
        let mut prev_wet = f64::INFINITY;
        for k in 0..15u64 {
            let (d_len, w_len) = c.dry_season_cycle_lengths(k);
            assert!(d_len >= prev_dry - 1e-12, "dry non-decreasing at cycle {k}");
            assert!(w_len <= prev_wet + 1e-12, "wet non-increasing at cycle {k}");
            assert!(d_len <= lmax.max(len) + 1e-12);
            let w0 = (every - len).max(0.0);
            assert!(w_len >= wmin.min(w0) - 1e-12);
            prev_dry = d_len;
            prev_wet = w_len;

            let mid_dry = cursor + 0.5 * d_len;
            let cyc_dry = c.dry_season_cycle(&clock, 0, tick_at(&clock, mid_dry)).expect("in cycle");
            assert_eq!(cyc_dry.cycle, k, "case ({phase},{every},{len},{lstep},{lmax},{wstep},{wmin}) cycle {k} dry");
            assert!(cyc_dry.in_dry);
            assert!(c.in_dry_season(&clock, 0, tick_at(&clock, mid_dry)));

            if w_len > 0.1 {
                let mid_wet = cursor + d_len + 0.5 * w_len;
                let cyc_wet = c.dry_season_cycle(&clock, 0, tick_at(&clock, mid_wet)).expect("in cycle");
                assert_eq!(cyc_wet.cycle, k, "case ({phase},{every},{len},{lstep},{lmax},{wstep},{wmin}) cycle {k} wet");
                assert!(!cyc_wet.in_dry);
                assert!(!c.in_dry_season(&clock, 0, tick_at(&clock, mid_wet)));
            }
            cursor += d_len + w_len;
        }

        // Disabling via dry_season_len_days = 0 suppresses all seasons even with positive steps.
        let mut disabled = c;
        disabled.dry_season_len_days = 0.0;
        assert!(!disabled.in_dry_season(&clock, 0, tick_at(&clock, phase + 0.5)));
    }
}

/// ECO-C2: progressive dry-season knobs and `bio_year_days` round-trip through TOML and a
/// world snapshot, and save/load across a progressive dry-season boundary on a 12-min day
/// reproduces the unsplit run byte-for-byte with closed water conservation.
#[test]
fn progressive_schedule_and_bio_year_roundtrip_and_preserve_load_equal() {
    let cfg: Config = toml::from_str(
        "[day]\nlength_min = 12.0\n\
         [climate]\npreset = \"tropical_jungle\"\nbio_year_days = 36.0\n\
         dry_season = true\ndry_season_phase_days = 1.0\ndry_season_every_days = 3.0\n\
         dry_season_len_days = 0.5\ndry_season_len_step_days = 0.25\ndry_season_len_max_days = 2.0\n\
         dry_season_wet_step_days = 0.25\ndry_season_wet_min_days = 1.0\n",
    )
    .expect("valid climate table");
    assert_eq!(cfg.day.length_min, 12.0);
    assert_eq!(cfg.climate.bio_year_days, 36.0);
    assert_eq!(cfg.climate.dry_season_len_step_days, 0.25);
    assert_eq!(cfg.climate.dry_season_len_max_days, 2.0);
    assert_eq!(cfg.climate.dry_season_wet_step_days, 0.25);
    assert_eq!(cfg.climate.dry_season_wet_min_days, 1.0);
    let back = through_a_save(&cfg);
    assert_eq!(back.climate, cfg.climate);
    assert_eq!(back.day, cfg.day);

    // Save/load across the cycle-0 onset boundary (day 1.0 on a 12-min day).
    let mut w_full = sky_world(cfg.climate, 1.0);
    w_full.config.day = cfg.day;
    let boundary = tick_at(&cfg.day, 1.0);
    w_full.tick = boundary - 10;
    let mut w_split = World::load(&w_full.save()).expect("load");
    for _ in 0..25 {
        w_full.step();
    }
    for _ in 0..10 {
        w_split.step();
    }
    assert!(!w_split.in_dry_season() || w_split.tick == boundary);
    let mut w_resumed = World::load(&w_split.save()).expect("mid load");
    for _ in 0..15 {
        w_resumed.step();
    }
    assert!(w_resumed.in_dry_season());
    assert_eq!(w_resumed.weather(), w_full.weather());
    assert!((w_resumed.atmosphere_m3 - w_full.atmosphere_m3).abs() < 1e-12);
    assert!(w_resumed.view().total_residual().abs() < 1e-12);
}

/// The window test wraps the year's end, and a width of 0 is no window.
#[test]
fn a_year_window_wraps_and_a_zero_width_is_none() {
    let y = |phase| crate::weather::Year { number: 0, phase };
    assert!(y(0.25).in_window(0.2, 0.1) && !y(0.31).in_window(0.2, 0.1) && !y(0.19).in_window(0.2, 0.1));
    assert!(y(0.95).in_window(0.9, 0.2) && y(0.05).in_window(0.9, 0.2) && !y(0.11).in_window(0.9, 0.2));
    assert!(!y(0.2).in_window(0.2, 0.0));
    assert!(y(0.7).in_window(0.2, 1.0));
}
