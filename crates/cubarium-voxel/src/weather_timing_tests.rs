//! **WEATHER-TIMING**: rain on three time scales (Wrysk 2026-12-07, `design/weather-and-year.md`,
//! "The weather", "The dry season's arrival":
//! "The dry season is not announced; rain thins into it"). The storm draw's cadence, the
//! day-scale wetness trend, the seasonal envelope on the rain hazards and the seeded shift of
//! each dry season's start. Expectations come from the requirements (eased, not a switch;
//! deterministic per seed; one schedule for every reader; storms that fit a day), never from
//! recorded output; every test sets the knobs it reads.

use super::*;
use crate::{Config, World};

/// A dry-season climate on the given knobs, everything else of the trend and jitter off.
fn season(phase: f64, every: f64, len: f64) -> Climate {
    let mut c = Climate::tropical_jungle();
    c.dry_season = true;
    c.dry_season_phase_days = phase;
    c.dry_season_every_days = every;
    c.dry_season_len_days = len;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.wet_trend_sd = 0.0;
    c
}

fn clock() -> DayClock {
    DayClock { length_min: 12.0, ..DayClock::default() }
}

fn tick_at(clock: &DayClock, days: f64) -> u64 {
    (days * clock.day_s() / DT).round() as u64
}

// ------------------------------------------------------------------ the seasonal envelope

/// The hazards' season multiplier is the wet level well before a dry season, eases down over
/// the lead-in without ever rising, holds the dry level inside, eases back up over the lag
/// without ever falling, and is the wet level again after it. No step anywhere along it.
#[test]
fn the_season_multiplier_eases_down_over_the_lead_in_and_back_over_the_lag() {
    let (phase, every, len, lead, lag, dry) = (6.0, 10.0, 2.0, 2.0, 1.0, 0.25);
    let mut c = season(phase, every, len);
    c.dry_season_lead_days = lead;
    c.dry_season_lag_days = lag;
    c.dry_season_rain = dry;
    let k = clock();
    let at = |d: f64| c.season_rain_scale(&k, 7, tick_at(&k, d));

    assert_eq!(at(0.0), 1.0, "founding: the wet season's level");
    assert_eq!(at(phase - lead - 0.1), 1.0, "before the lead-in");
    assert!((at(phase + 0.5 * len) - dry).abs() < 1e-12, "inside: the dry level");
    assert_eq!(at(phase + len + lag + 0.1), 1.0, "after the lag");
    assert!((at(phase + every + 0.1) - dry).abs() < 1e-12, "the next season: dry again");
    // Halfway through the lead-in it is part-way: not the wet level and not the dry one.
    let half = at(phase - 0.5 * lead);
    assert!(half < 1.0 - 0.1 && half > dry + 0.1, "half-way through the lead-in {half}");

    // Monotone, with no jump bigger than a smooth ease allows over one sample.
    let n = 2000;
    let samples: Vec<f64> = (0..=n).map(|i| at(phase - lead - 0.2 + (lead + 0.2) * i as f64 / n as f64)).collect();
    for w in samples.windows(2) {
        assert!(w[1] <= w[0] + 1e-12, "the lead-in never rises: {} then {}", w[0], w[1]);
        assert!(w[0] - w[1] < 0.01, "no step in the lead-in: {} then {}", w[0], w[1]);
    }
    let end = phase + len;
    let samples: Vec<f64> = (0..=n).map(|i| at(end + (lag + 0.2) * i as f64 / n as f64)).collect();
    for w in samples.windows(2) {
        assert!(w[1] >= w[0] - 1e-12, "the lag never falls: {} then {}", w[0], w[1]);
        assert!(w[1] - w[0] < 0.01, "no step in the lag: {} then {}", w[0], w[1]);
    }
}

/// A lead and lag of zero give back the step (the season's level inside, 1 outside); dry
/// seasons off give 1 everywhere whatever the knobs.
#[test]
fn no_lead_or_lag_is_a_step_and_the_switch_off_is_no_season() {
    let mut c = season(1.0, 4.0, 1.0);
    c.dry_season_rain = 0.37;
    let k = clock();
    assert_eq!(c.season_rain_scale(&k, 0, tick_at(&k, 0.99)), 1.0);
    assert!((c.season_rain_scale(&k, 0, tick_at(&k, 1.01)) - 0.37).abs() < 1e-12);
    assert_eq!(c.season_rain_scale(&k, 0, tick_at(&k, 2.01)), 1.0);
    let mut off = c;
    off.dry_season = false;
    off.dry_season_lead_days = 2.0;
    for d in [0.0, 0.5, 1.5, 3.0] {
        assert_eq!(off.season_rain_scale(&k, 0, tick_at(&k, d)), 1.0);
        assert_eq!(off.dry_season_level(&k, 0, tick_at(&k, d)), 0.0);
    }
}

// ------------------------------------------------------------------ the shifted start

/// The progressive schedule the shipped preset uses, with the jitter at `j`.
fn progressive(j: f64) -> Climate {
    let mut c = season(7.0, 9.5, 2.5);
    c.dry_season_len_step_days = 0.5;
    c.dry_season_len_max_days = 6.0;
    c.dry_season_wet_step_days = 0.5;
    c.dry_season_wet_min_days = 3.0;
    c.dry_season_jitter_days = j;
    c
}

/// Each dry season starts within the jitter of its scheduled day, the same day for the same
/// seed every time it is asked, and not on the same day for every seed.
#[test]
fn the_dry_seasons_start_is_shifted_deterministically_per_seed_and_differs_between_seeds() {
    let c = progressive(1.0);
    let unshifted = progressive(0.0);
    let k = clock();
    let mut firsts = Vec::new();
    for seed in 0..40u64 {
        for cycle in 0..6u64 {
            let s = c.dry_season_start(seed, cycle);
            let scheduled = unshifted.dry_season_start(seed, cycle);
            assert!((s - scheduled).abs() <= 1.0 + 1e-12, "seed {seed} cycle {cycle}: {s} vs {scheduled}");
            assert_eq!(s, c.dry_season_start(seed, cycle), "deterministic");
        }
        let first = c.first_dry_season_day(&k, seed).expect("on");
        assert_eq!(first, c.first_dry_season_day(&k, seed).unwrap());
        firsts.push(first);
    }
    let lo = firsts.iter().cloned().fold(f64::INFINITY, f64::min);
    let hi = firsts.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    assert!(hi - lo > 0.5, "forty seeds start their first dry season between days {lo} and {hi}");
    assert!(lo >= 6.0 - 1e-12 && hi <= 8.0 + 1e-12, "inside the scheduled day 7 +- 1: {lo}..{hi}");
}

/// One schedule for every reader: the cycle, the clock, `in_dry_season` and the envelope's
/// level agree at every sampled tick; the season opens on the shifted start's tick and keeps
/// its scheduled length; the seasons never overlap, even at a jitter asked far past its cap.
#[test]
fn every_reader_sees_one_shifted_schedule_and_the_seasons_never_overlap() {
    let k = clock();
    for j in [1.0, 50.0] {
        let c = progressive(j);
        assert!(c.dry_season_jitter_amplitude() <= 0.45 * 3.0 + 1e-12, "held under 0.45 of the shortest wet spell");
        for seed in [1u64, 2, 99, 12345] {
            for cycle in 0..5u64 {
                let start = c.dry_season_phase_days + c.dry_season_start(seed, cycle);
                let next = c.dry_season_phase_days + c.dry_season_start(seed, cycle + 1);
                let (dry, _) = c.dry_season_cycle_lengths(cycle);
                assert!(start + dry < next, "seed {seed} cycle {cycle}: the season ends before the next starts");
                let open = (start * k.day_s() / DT).ceil() as u64;
                assert!(!c.in_dry_season(&k, seed, open - 1), "seed {seed} cycle {cycle}: the tick before");
                assert!(c.in_dry_season(&k, seed, open), "seed {seed} cycle {cycle}: the first tick");
                let cyc = c.dry_season_cycle(&k, seed, open + 1).expect("in a cycle");
                assert_eq!(cyc.cycle, cycle);
                assert_eq!(cyc.dry_days, dry, "the dry season keeps its length");
                assert!((cyc.dry_days + cyc.wet_days - (next - start)).abs() < 1e-9, "the wet spell runs to the next start");
            }
            for i in 0..3000u64 {
                let t = i * 97 * u64::from(TICK_HZ);
                let cycle = c.dry_season_cycle(&k, seed, t);
                let dry = c.in_dry_season(&k, seed, t);
                assert_eq!(dry, cycle.is_some_and(|x| x.in_dry));
                match c.dry_season_clock(&k, seed, t) {
                    DrySeasonClock::Cycle(x) => assert_eq!(Some(x), cycle),
                    DrySeasonClock::BeforeFirst => assert!(cycle.is_none()),
                    DrySeasonClock::Off => panic!("on"),
                }
                assert_eq!(c.dry_season_level(&k, seed, t) == 1.0, dry, "the envelope is full exactly inside");
            }
        }
    }
}

/// A world reads the schedule for its own seed: two worlds alike but for the seed open their
/// first dry season on the ticks their seeds say.
#[test]
fn a_world_reads_the_dry_season_for_its_own_seed() {
    let c = progressive(1.0);
    let k = clock();
    let (a, b) = (3u64, 4u64);
    assert_ne!(c.first_dry_season_day(&k, a), c.first_dry_season_day(&k, b), "the fixture's seeds differ");
    for seed in [a, b] {
        let mut w = World::empty(Config { seed, day: k, climate: c, width: 4, height: 4, depth: 4, ..Config::default() });
        let open = (c.first_dry_season_day(&k, seed).unwrap() * k.day_s() / DT).ceil() as u64;
        w.tick = open - 1;
        assert!(!w.in_dry_season());
        w.tick = open;
        assert!(w.in_dry_season());
        assert!(matches!(w.dry_season_clock(), DrySeasonClock::Cycle(x) if x.cycle == 0 && x.in_dry));
    }
}

// ------------------------------------------------------------------ the day-scale trend

/// The trend is 1 when off; deterministic per seed and tick; continuous from tick to tick; at
/// each draw it is `exp(sd z − sd²/2)`; and over many seeds its mean is 1, so it moves rain
/// between days without making the wet season wetter or drier on the whole.
#[test]
fn the_wetness_trend_is_seeded_smooth_and_of_mean_one() {
    let k = clock();
    let mut c = Climate::tropical_jungle();
    c.wet_trend_sd = 0.0;
    assert_eq!(c.wet_trend(&k, 5, 12345), 1.0);
    c.wet_trend_sd = 0.5;
    c.wet_trend_days = 1.5;
    let span = tick_at(&k, 1.5);
    assert_eq!(c.wet_trend(&k, 5, 777), c.wet_trend(&k, 5, 777));
    // Continuous: a smooth ease changes by a tiny amount per tick.
    let mut prev = c.wet_trend(&k, 5, 0);
    for t in 1..3 * span {
        let v = c.wet_trend(&k, 5, t);
        assert!((v / prev).ln().abs() < 1e-3, "tick {t}: {prev} to {v}");
        prev = v;
    }
    // At a draw the trend is the draw's own log-normal value.
    let z = normal_tagged(5, 2, TAG_TREND_A, TAG_TREND_B);
    assert!((c.wet_trend(&k, 5, 2 * span) - (0.5 * z - 0.125).exp()).abs() < 1e-12);
    // Mean one, at a draw and between draws (the variance correction holds both).
    for t in [0, span / 2, span, span + span / 3] {
        let n = 20000;
        let mean = (0..n).map(|s| c.wet_trend(&k, s as u64, t)).sum::<f64>() / n as f64;
        assert!((mean - 1.0).abs() < 0.03, "tick {t}: mean {mean}");
    }
    // It differs between seeds.
    assert_ne!(c.wet_trend(&k, 1, span / 2), c.wet_trend(&k, 2, span / 2));
}

// ------------------------------------------------------------------ storms in a 12-minute day

/// A natural start is drawn every `rain_draw_s`, not once a minute: a certain hazard blocked
/// by a dry gap counts a blocked draw at each draw tick and none between.
#[test]
fn a_natural_start_is_drawn_every_rain_draw_s() {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.cloud_stage = false;
    c.wet_trend_sd = 0.0;
    c.capacity_share = 1.0 / 1.2;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
    }
    c.shower.lambda_max_per_h = f64::INFINITY;
    c.rain_draw_s = 10.0;
    let every = 10 * u64::from(TICK_HZ);
    let mut w = World::empty(Config {
        width: 8,
        height: 6,
        depth: 4,
        closed_water_budget: true,
        initial_atmosphere_m3: 1.0,
        rain_m_per_s: 1e-2,
        day: DayClock { mode: DayMode::Off, length_min: 12.0, ..DayClock::default() },
        climate: c,
        ..Config::default()
    });
    w.weather.gap_until = 100 * every;
    w.step();
    assert_eq!(w.weather().counts.gap_blocked, [0, 1, 0], "tick 0 draws");
    for _ in 1..every {
        w.step();
    }
    assert_eq!(w.weather().counts.gap_blocked, [0, 1, 0], "none between draws");
    w.step();
    assert_eq!(w.weather().counts.gap_blocked, [0, 2, 0], "the next draw, {every} ticks on");
    // With the gap gone the next draw starts the shower.
    w.weather.gap_until = 0;
    for _ in 0..every {
        w.step();
    }
    assert_eq!(w.weather().counts.showers, 1);
}

/// At the shipped defaults on the 12-minute day, every storm mode's longest run is well inside
/// a day and a storm can start at any hour (more than one draw per world hour).
#[test]
fn storms_fit_a_twelve_minute_day_at_the_defaults() {
    let k = clock();
    let c = Climate::tropical_jungle().at_speed(&k);
    for m in [c.drizzle, c.shower, c.downpour] {
        assert!(m.longest_min * 60.0 < 0.5 * k.day_s(), "a storm's longest run {} min against a {} s day", m.longest_min, k.day_s());
    }
    assert!(c.rain_draw_s <= k.day_s() / 24.0, "a draw every {} s is coarser than a world hour", c.rain_draw_s);
}

// ------------------------------------------------------------------ the season's warmth

/// **The season's warmth eases in and out with the rain** (cubarium-8f: "nothing in the world
/// should switch at once"). With the relaxation off (`dry_season_warm_min = 0`, so the warmth
/// is its target each tick), a dry season over days [2, 3) with a 1-day lead and lag: no
/// warmth a day and a half out, part of it and rising through the lead-in (half at its middle,
/// the smoothstep's midpoint), all of it inside the season, part of it and falling through the
/// lag, none after.
#[test]
fn the_seasons_warmth_follows_the_dry_season_level_through_the_lead_and_lag() {
    let mut c = season(2.0, 6.0, 1.0);
    c.dry_season_lead_days = 1.0;
    c.dry_season_lag_days = 1.0;
    c.dry_season_warm_c = 4.0;
    c.dry_season_warm_min = 0.0;
    let k = clock();
    let mut w = World::empty(Config {
        width: 8,
        height: 6,
        depth: 4,
        closed_water_budget: true,
        initial_atmosphere_m3: 0.5,
        day: k,
        climate: c,
        ..Config::default()
    });
    let mut warmth_at = |days: f64| {
        w.tick = tick_at(&k, days);
        w.step_with(1);
        w.weather().season_c()
    };
    assert_eq!(warmth_at(0.5), 0.0, "before the lead-in");
    let lead: Vec<f64> = [1.1, 1.3, 1.5, 1.7, 1.9].iter().map(|&d| warmth_at(d)).collect();
    assert!(lead.iter().all(|&x| x > 0.0 && x < 4.0), "part-warm through the lead-in: {lead:?}");
    assert!(lead.windows(2).all(|p| p[1] > p[0]), "rising through the lead-in: {lead:?}");
    assert!((lead[2] - 2.0).abs() < 0.05, "half at the lead-in's middle: {}", lead[2]);
    for d in [2.05, 2.5, 2.95] {
        assert!((warmth_at(d) - 4.0).abs() < 1e-9, "the full warmth inside the season at day {d}");
    }
    let lag: Vec<f64> = [3.1, 3.5, 3.9].iter().map(|&d| warmth_at(d)).collect();
    assert!(lag.iter().all(|&x| x > 0.0 && x < 4.0), "part-warm through the lag: {lag:?}");
    assert!(lag.windows(2).all(|p| p[1] < p[0]), "falling through the lag: {lag:?}");
    assert_eq!(warmth_at(4.5), 0.0, "after the lag");
}
