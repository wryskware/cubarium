//! **TEST-PASS (independent), WEATHER-TIMING**: rain on three time scales (Wrysk 2026-12-07,
//! `design/weather-and-year.md`, "The weather", "The dry season's arrival": "The dry season is not
//! announced; rain thins into
//! it, on three time scales"). Written apart from the implementer's `weather_timing_tests.rs`,
//! covering what it leaves open: the shifted schedule read tick by tick over many seeds against
//! a schedule summed here by hand; the Core pump, the weather's warmth and the fauna's view
//! agreeing with the world on the shifted season; the envelope keyed to the shifted start and
//! continuous where a short wet spell runs the lag into the next lead-in; the trend's mean and
//! memory over time for one world; the storm hazard per hour kept when the draw runs every
//! 10 s, and starts off the whole hours; an old save taking the new knobs' defaults.
//! Expectations come from the requirement, the knobs' documented meaning and hand-worked
//! cases; every test sets the knobs it reads.

use super::*;
use crate::{Command, Config, Core, Material, World};

/// A 12-minute world day (the shipped day length; the tests set it, not read it).
fn clock12() -> DayClock {
    DayClock { length_min: 12.0, ..DayClock::default() }
}

fn tick_of(clock: &DayClock, days: f64) -> u64 {
    (days * clock.day_s() / DT).round() as u64
}

fn days_of(clock: &DayClock, tick: u64) -> f64 {
    tick as f64 * DT / clock.day_s()
}

/// A climate with dry seasons on the given schedule, every other WEATHER-TIMING knob off:
/// no jitter, no lead or lag, no trend. Each test turns on what it is about.
fn seasons(phase: f64, every: f64, len: f64, len_step: f64, len_max: f64, wet_step: f64, wet_min: f64) -> Climate {
    let mut c = Climate::tropical_jungle();
    c.dry_season = true;
    c.dry_season_phase_days = phase;
    c.dry_season_every_days = every;
    c.dry_season_len_days = len;
    c.dry_season_len_step_days = len_step;
    c.dry_season_len_max_days = len_max;
    c.dry_season_wet_step_days = wet_step;
    c.dry_season_wet_min_days = wet_min;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.wet_trend_sd = 0.0;
    c
}

/// The dry spells `[start, end)` in world days that `in_dry_season` reports, scanning ticks
/// `step` world days apart from founding to `until`. Each edge is found to the exact tick.
fn dry_runs(c: &Climate, clock: &DayClock, seed: u64, until: f64, step: f64) -> Vec<(f64, f64)> {
    let dry = |t: u64| c.in_dry_season(clock, seed, t);
    // The first tick in (lo, hi] where `dry` differs from `dry(lo)`; `dry(hi)` differs.
    let edge = |mut lo: u64, mut hi: u64| {
        let was = dry(lo);
        while hi - lo > 1 {
            let mid = lo + (hi - lo) / 2;
            if dry(mid) == was { lo = mid } else { hi = mid }
        }
        hi
    };
    let (dt, end) = (tick_of(clock, step).max(1), tick_of(clock, until));
    let mut runs = Vec::new();
    let mut open: Option<u64> = if dry(0) { Some(0) } else { None };
    let mut t = 0;
    while t < end {
        let n = (t + dt).min(end);
        if dry(n) != dry(t) {
            let e = edge(t, n);
            match open.take() {
                None => open = Some(e),
                Some(s) => runs.push((days_of(clock, s), days_of(clock, e))),
            }
        }
        t = n;
    }
    runs
}

/// Pearson correlation of two equal-length series.
fn corr(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let (ma, mb) = (a.iter().sum::<f64>() / n, b.iter().sum::<f64>() / n);
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        sab += (x - ma) * (y - mb);
        saa += (x - ma) * (x - ma);
        sbb += (y - mb) * (y - mb);
    }
    sab / (saa * sbb).sqrt()
}

// ------------------------------------------------------------------ 1. the shifted schedule

/// **Over many seeds and three schedules, the dry seasons the world reports keep their
/// configured lengths, stay in order with a wet spell between, never start before founding,
/// and each starts within the jitter of its unshifted day; the jitter is held under 0.45 of
/// the shortest wet spell; the starts fall both early and late, and each season draws its own
/// shift.** The unshifted days are summed here from `dry_season_cycle_lengths` (main's, unchanged
/// and covered by `progressive_core_dry_season_escalates_monotonically_and_matches_cycle_sum`);
/// the seasons are read only through `in_dry_season`, tick by tick.
#[test]
fn every_seeds_dry_seasons_keep_their_lengths_order_and_lie_within_the_jitter() {
    let clock = clock12();
    // (name, schedule, asked jitter): the preset's progressive shape; a tight one whose
    // floor wet spell (0.5 d) caps a far larger ask; a fixed period.
    let cases = [
        ("progressive", seasons(7.0, 9.5, 2.5, 0.5, 6.0, 0.5, 3.0), 1.0),
        ("tight", seasons(0.5, 3.0, 1.0, 0.25, 2.0, 0.5, 0.5), 5.0),
        ("fixed", seasons(2.0, 4.0, 1.5, 0.0, 1.5, 0.0, 0.0), 2.0),
    ];
    const CYCLES: usize = 8;
    const SEEDS: u64 = 120;
    for (name, base, ask) in cases {
        let mut c = base;
        c.dry_season_jitter_days = ask;
        // The unshifted schedule, by hand: starts at the phase plus the spans before.
        let lens: Vec<(f64, f64)> = (0..200).map(|k| base.dry_season_cycle_lengths(k)).collect();
        let shortest_wet = lens.iter().map(|l| l.1).fold(f64::INFINITY, f64::min);
        let mut sched = vec![base.dry_season_phase_days];
        for k in 0..CYCLES {
            sched.push(sched[k] + lens[k].0 + lens[k].1);
        }
        // What the requirement allows: the asked jitter, under 0.45 of the shortest wet
        // spell, and never before founding.
        let allowed = ask.min(0.45 * shortest_wet).min(base.dry_season_phase_days);
        let until = sched[CYCLES - 1] + lens[CYCLES - 1].0 + 0.5 * lens[CYCLES - 1].1;
        let res = 1e-9 + DT / clock.day_s(); // one tick, in world days
        let mut shifts = vec![Vec::new(); CYCLES];
        for seed in 0..SEEDS {
            let runs = dry_runs(&c, &clock, seed, until, 0.01);
            assert_eq!(runs.len(), CYCLES, "{name} seed {seed}: {CYCLES} dry seasons by day {until}: {runs:?}");
            assert!(runs[0].0 > 0.0, "{name} seed {seed}: the first dry season starts after founding: {runs:?}");
            for (k, &(s, e)) in runs.iter().enumerate() {
                let shift = s - sched[k];
                assert!(shift.abs() <= allowed + res, "{name} seed {seed} season {k}: starts {shift:+} d from its day {}, allowed {allowed}", sched[k]);
                assert!((e - s - lens[k].0).abs() <= res, "{name} seed {seed} season {k}: lasts {} d, configured {}", e - s, lens[k].0);
                if k + 1 < CYCLES {
                    let gap = runs[k + 1].0 - e;
                    assert!(gap > 0.0, "{name} seed {seed}: seasons {k} and {} touch or overlap: {runs:?}", k + 1);
                }
                shifts[k].push(shift);
            }
        }
        // Somewhat hard to predict: early and late both happen, and knowing one season's
        // shift says little about the next one's.
        if allowed > 0.0 {
            for (k, s) in shifts.iter().enumerate() {
                let lo = s.iter().cloned().fold(f64::INFINITY, f64::min);
                let hi = s.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
                assert!(lo < -0.5 * allowed && hi > 0.5 * allowed, "{name} season {k}: shifts only span {lo}..{hi} of +-{allowed}");
            }
            // 120 independent pairs: the sample correlation's sd is about 0.09.
            let r = corr(&shifts[0], &shifts[1]);
            assert!(r.abs() < 0.35, "{name}: seasons 0 and 1 shift together (r = {r})");
            let same = shifts[0].iter().zip(&shifts[1]).filter(|(a, b)| (*a - *b).abs() < 1e-6).count();
            assert!(same < 5, "{name}: {same} of {SEEDS} seeds shift seasons 0 and 1 alike");
        }
    }
}

// ------------------------------------------------------------------ 2. one schedule, every reader

const BASE: f64 = 1e-4;

/// Dry seasons on a 120-minute day with the clock off: the first on day 1, one day long,
/// every two days, shifted up to 0.4 d (inside 0.45 of the one-day wet spell and the phase).
/// Every other weather process still: no hazards, no drift or fronts, the valve far off.
fn still_seasons() -> Climate {
    let mut c = seasons(1.0, 2.0, 1.0, 0.0, 1.0, 0.0, 0.0);
    c.dry_season_jitter_days = 0.4;
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.rh_max = 1e9;
    c.cloud_stage = false;
    c.dry_season_warm_c = 0.0;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
        m.cool_c = 0.0;
    }
    c
}

fn day120() -> DayClock {
    DayClock { mode: DayMode::Off, length_min: 120.0, ..DayClock::default() }
}

/// A seed whose first dry season starts more than 0.15 d late (`late`) or early (`!late`).
/// Fixture selection only; the tests check the reports against each other.
fn seed_shifted(c: &Climate, late: bool) -> u64 {
    let clock = day120();
    (0..10_000u64)
        .find(|&s| {
            let d = c.first_dry_season_day(&clock, s).unwrap() - c.dry_season_phase_days;
            if late { d > 0.15 } else { d < -0.15 }
        })
        .expect("a seed shifted that far")
}

/// The first tick the climate calls dry for `seed`, found by scanning the first three days.
fn first_dry_tick(c: &Climate, seed: u64) -> u64 {
    let clock = day120();
    (0..tick_of(&clock, 3.0)).find(|&t| c.in_dry_season(&clock, seed, t)).expect("a dry season by day 3")
}

/// The Core's 8 x 8 x 2 slab (the CORE-SEASON test pass's): bedrock, a soil row, the spring
/// on it, 0.5 m of aquifer head, the stream fed through the Core; the pump off inside a season.
fn core_world(seed: u64) -> World {
    let config = Config {
        width: 8,
        height: 8,
        depth: 2,
        voxel_m: 0.25,
        seed,
        closed_water_budget: true,
        initial_atmosphere_m3: 0.0,
        initial_aquifer_head_m: 0.5,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: BASE,
        reentry_from_aquifer: true,
        reentry_floor_head_m: 0.0,
        core: Core {
            enabled: true,
            seep_per_pump: 2.0,
            reservoir_set_s: 10.0,
            reservoir_cap_s: 40.0,
            surge_per_pump: 0.0,
            surge_band_s: 3.0,
            dry_pump_share: 0.0,
            ..Core::default()
        },
        day: day120(),
        climate: still_seasons(),
        ..Config::default()
    };
    let mut w = World::empty(config);
    for x in 0..8 {
        for z in 0..2 {
            w.apply(Command::SetMaterial { x, y: 1, z, material: Material::Soil });
        }
    }
    w.set_spring_cell(Some((3, 2, 0)));
    w.aquifer_m3 -= 10.0 * BASE;
    w.reservoir_m3 += 10.0 * BASE;
    w.ledger.core_seep += 10.0 * BASE;
    w
}

/// **The Core pump and the fauna's view read the season the world reports, on the world's own
/// shifted schedule.** For a late-shifted and an early-shifted seed, at the ticks around the
/// unshifted day, around the world's own shifted start, around seed 0's start, and across
/// three days: the pump stops (share 0) exactly when the world says dry, and the view the
/// fauna's breeding reads (`VoxelView::dry_season_clock`) says the same. The late seed's pump
/// still runs at the unshifted day; the early seed's has stopped before it.
#[test]
fn the_core_pump_and_the_fauna_view_follow_the_worlds_shifted_season() {
    let c = still_seasons();
    let clock = day120();
    let scheduled = tick_of(&clock, c.dry_season_phase_days);
    let zero_open = first_dry_tick(&c, 0);
    for late in [true, false] {
        let seed = seed_shifted(&c, late);
        let open = first_dry_tick(&c, seed);
        assert!(open.abs_diff(scheduled) > tick_of(&clock, 0.15), "fixture: seed {seed} opens on tick {open}, scheduled {scheduled}");
        let mut w = core_world(seed);
        let mut ticks: Vec<u64> = (0..300).map(|i| i * tick_of(&clock, 3.0) / 300).collect();
        for centre in [scheduled, open, zero_open, open + tick_of(&clock, 1.0)] {
            ticks.extend(centre.saturating_sub(3)..centre + 3);
        }
        for t in ticks {
            w.tick = t;
            let dry = w.in_dry_season();
            crate::water::reentry(&mut w);
            let pumping = w.weather().stream_m3_s > 0.0;
            assert_eq!(pumping, !dry, "seed {seed} tick {t}: the pump runs {pumping}, the world says dry {dry}");
            let view = match w.view().dry_season_clock() {
                DrySeasonClock::Cycle(x) => x.in_dry,
                _ => false,
            };
            assert_eq!(view, dry, "seed {seed} tick {t}: the fauna's view says dry {view}, the world {dry}");
        }
        w.tick = scheduled;
        assert_eq!(w.in_dry_season(), !late, "seed {seed}: on the unshifted day the season has {} begun", if late { "not" } else { "already" });
    }
}

/// **The weather's own in-season test (the season's warmth) turns on at the world's shifted
/// start, not the unshifted day.** A late seed steps through its unshifted day with no warmth
/// at all, then warms from the first tick the world calls dry; an early seed warms before the
/// unshifted day.
#[test]
fn the_seasons_warmth_starts_on_the_worlds_shifted_start() {
    let mut c = still_seasons();
    c.dry_season_warm_c = 4.0;
    c.dry_season_warm_min = 2.0;
    let clock = day120();
    let scheduled = tick_of(&clock, c.dry_season_phase_days);
    for late in [true, false] {
        let seed = seed_shifted(&c, late);
        let open = first_dry_tick(&c, seed);
        let mut w = World::empty(Config {
            width: 8,
            height: 6,
            depth: 4,
            seed,
            closed_water_budget: true,
            initial_atmosphere_m3: 0.5,
            rain_m_per_s: 1e-2,
            day: clock,
            climate: c,
            ..Config::default()
        });
        // Through the unshifted day: warm only once the world has said dry.
        w.tick = scheduled - 5;
        let mut seen_dry = false;
        for _ in 0..10 {
            seen_dry |= w.in_dry_season();
            w.step_with(1);
            assert_eq!(w.weather().season_c() > 0.0, seen_dry, "seed {seed} tick {}: warmth {} with dry seen {seen_dry}", w.tick, w.weather().season_c());
        }
        assert_eq!(seen_dry, !late, "seed {seed}: dry at the unshifted day");
        // Across the shifted start, from a still sky.
        w.weather.season_c = 0.0;
        w.tick = open - 5;
        let mut seen_dry = false;
        for _ in 0..10 {
            seen_dry |= w.in_dry_season();
            w.step_with(1);
            assert_eq!(w.weather().season_c() > 0.0, seen_dry, "seed {seed} tick {}: warmth {} with dry seen {seen_dry}", w.tick, w.weather().season_c());
        }
        assert!(seen_dry && w.weather().season_c() > 0.0, "seed {seed}: warm after the shifted start");
    }
}

// ------------------------------------------------------------------ 3. the envelope

/// **The rain multiplier eases between the wet level and the dry level on the shifted
/// schedule, with no step anywhere, even where the wet spell is shorter than the lead and lag
/// together.** Over twenty seeds, scanned every 0.001 d: it stays within `[dry level, 1]`, and
/// no two neighbouring samples differ by more than the steepest smoothstep allows (slope 1.5
/// over the shorter of lead and lag, times the drop). With room between the seasons it is
/// exactly the wet level until `lead` days before each season the world reports, part-way at
/// half the lead, and the wet level again from `lag` days after it.
#[test]
fn the_envelope_is_bounded_continuous_and_keyed_to_the_shifted_seasons() {
    let clock = clock12();
    let (lead, lag, dry): (f64, f64, f64) = (2.0, 1.0, 0.3);
    let step = 0.001;
    let tick_days = DT / clock.day_s();
    let max_jump = (1.0 - dry) * 1.5 / lead.min(lag) * (step + 2.0 * tick_days) + 1e-12;
    // A wet spell of 2 d (1 to 3 d once shifted) under lead + lag = 3 d: the lag runs into
    // the next lead-in; and one of 10 d, with room.
    let short = seasons(4.0, 3.5, 1.5, 0.0, 1.5, 0.0, 0.0);
    let roomy = seasons(6.0, 12.0, 2.0, 0.0, 2.0, 0.0, 0.0);
    for (name, base, jitter, until) in [("short wet", short, 0.5, 25.0), ("roomy", roomy, 1.0, 45.0)] {
        let mut c = base;
        c.dry_season_jitter_days = jitter;
        c.dry_season_lead_days = lead;
        c.dry_season_lag_days = lag;
        c.dry_season_rain = dry;
        for seed in 0..20u64 {
            let at = |d: f64| c.season_rain_scale(&clock, seed, tick_of(&clock, d));
            let n = (until / step) as usize;
            let mut prev = at(0.0);
            for i in 1..=n {
                let v = at(i as f64 * step);
                assert!(v >= dry - 1e-12 && v <= 1.0 + 1e-12, "{name} seed {seed} day {}: {v} outside [{dry}, 1]", i as f64 * step);
                assert!((v - prev).abs() <= max_jump, "{name} seed {seed} day {}: a step {prev} -> {v}", i as f64 * step);
                prev = v;
            }
            if name == "roomy" {
                for (s, e) in dry_runs(&c, &clock, seed, until, 0.01) {
                    let eps = 0.01;
                    assert_eq!(at(s - lead - eps), 1.0, "{name} seed {seed}: wet level before the lead-in of the season at day {s}");
                    let half = at(s - 0.5 * lead);
                    assert!(half > dry + 0.1 && half < 1.0 - 0.1, "{name} seed {seed}: half-way into the lead-in of day {s}: {half}");
                    assert!((at(s + eps) - dry).abs() < 1e-12, "{name} seed {seed}: the dry level inside");
                    assert!(at(e + 0.5 * lag) < 1.0 - 0.1, "{name} seed {seed}: still easing back half-way through the lag after day {e}");
                    assert_eq!(at(e + lag + eps), 1.0, "{name} seed {seed}: wet level after the lag of the season ending day {e}");
                }
            }
        }
    }
}

// ------------------------------------------------------------------ 4. the trend over time

/// **One world's wetness trend averages 1 over a long run, swings by about its sd from day to
/// day, and holds for about a day: strongly correlated half a day apart, unrelated three days
/// apart.** sd 0.5, a new draw every 1.5 d: the log trend at any moment is normal with sd
/// 0.5·sqrt((1−s)² + s²), between 0.35 and 0.5; three days is two draws on, so the values
/// share no draw. Over 3000 days (2000 draws, the mean's sd about 0.012) the mean is 1 within
/// 0.05; a trend without the variance correction would average about 1.08.
#[test]
fn one_worlds_trend_averages_one_and_holds_for_about_a_day() {
    let clock = clock12();
    let mut c = Climate::tropical_jungle();
    c.dry_season = false;
    c.wet_trend_sd = 0.5;
    c.wet_trend_days = 1.5;
    let step = 0.05; // world days between samples
    let n = (3000.0 / step) as usize;
    for seed in [1u64, 2, 3] {
        let v: Vec<f64> = (0..n).map(|i| c.wet_trend(&clock, seed, tick_of(&clock, i as f64 * step))).collect();
        assert!(v.iter().all(|x| x.is_finite() && *x > 0.0), "seed {seed}: a non-positive or non-finite trend");
        let mean = v.iter().sum::<f64>() / n as f64;
        assert!((mean - 1.0).abs() < 0.05, "seed {seed}: mean over 3000 days {mean}");
        let ln: Vec<f64> = v.iter().map(|x| x.ln()).collect();
        let m = ln.iter().sum::<f64>() / n as f64;
        let sd = (ln.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / n as f64).sqrt();
        assert!(sd > 0.33 && sd < 0.52, "seed {seed}: the log trend's sd over time {sd}");
        let lagged = |days: f64| {
            let l = (days / step).round() as usize;
            corr(&ln[..n - l], &ln[l..])
        };
        let half = lagged(0.5);
        assert!(half > 0.5, "seed {seed}: half a day apart the trend correlates only {half}");
        let three = lagged(3.0);
        assert!(three.abs() < 0.1, "seed {seed}: three days apart the trend still correlates {three}");
        // With the seasons off the rain multiplier is the trend itself.
        for i in [0usize, 777, 12345] {
            let t = tick_of(&clock, i as f64 * step);
            assert_eq!(c.rain_scale(&clock, seed, t), c.wet_trend(&clock, seed, t));
        }
    }
}

// ------------------------------------------------------------------ 5. storms in a 12-minute day

/// A closed sky world on the 12-minute day whose only natural hazard is the shower at
/// `per_h` an hour whatever the air (its curve saturated far below any humidity), every draw
/// held by a dry gap that never ends: each draw that picks the shower is counted, and nothing
/// else changes the weather.
fn counting_world(per_h: f64, draw_s: f64) -> World {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.cloud_stage = false;
    c.dry_season = false;
    c.wet_trend_sd = 0.0;
    c.rh_max = 1e9;
    c.rain_draw_s = draw_s;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
    }
    c.shower.lambda_max_per_h = per_h;
    c.shower.rh50 = -10.0;
    c.shower.width = 0.1;
    c.shower.stop_rh = 0.0; // any air with vapour in it is over it
    let mut w = World::empty(Config {
        width: 8,
        height: 6,
        depth: 4,
        closed_water_budget: true,
        initial_atmosphere_m3: 0.5,
        rain_m_per_s: 1e-2,
        day: clock12(),
        climate: c,
        ..Config::default()
    });
    w.weather.gap_until = u64::MAX;
    w
}

/// **The storm hazard is a rate per hour whatever the draw's cadence, and storms can start
/// off the whole world hours.** At 30 an hour over one simulated hour, a draw every 10 s picks
/// the shower with probability `1 − e^(−30·10/3600)` = 0.080 (360 draws: 28.8 expected, sd
/// 5.2), and every 60 s with `1 − e^(−0.5)` = 0.39 (60 draws: 23.6, sd 3.8); both within four
/// sd. Keeping the old per-minute chance on a 10 s draw would give about 140. On the 12-minute
/// day a world hour is 30 s, so at a 10 s draw two picks in three fall between the hours.
#[test]
fn the_hazard_is_per_hour_at_any_draw_cadence_and_starts_fall_between_the_hours() {
    let per_h = 30.0;
    let hour_ticks = 3600 * u64::from(TICK_HZ);
    let world_hour = tick_of(&clock12(), 1.0 / 24.0);
    for draw_s in [10.0, 60.0] {
        let mut w = counting_world(per_h, draw_s);
        let p = 1.0 - (-per_h * draw_s / 3600.0).exp();
        let draws = 3600.0 / draw_s;
        let (mean, sd) = (draws * p, (draws * p * (1.0 - p)).sqrt());
        let mut picks = Vec::new();
        for _ in 0..hour_ticks {
            let (t, before) = (w.tick, w.weather().counts.gap_blocked[1]);
            w.step_with(1);
            if w.weather().counts.gap_blocked[1] > before {
                picks.push(t);
            }
        }
        let c = w.weather().counts;
        assert_eq!((c.gap_blocked[0], c.gap_blocked[2]), (0, 0), "draw {draw_s} s: only the shower has a hazard");
        assert_eq!((c.drizzles, c.showers, c.downpours), (0, 0, 0), "draw {draw_s} s: the gap held every start");
        let got = picks.len() as f64;
        assert!((got - mean).abs() <= 4.0 * sd, "draw {draw_s} s: {got} picks in an hour, expected {mean:.1} +- {sd:.1}");
        if draw_s == 10.0 {
            let between = picks.iter().filter(|&&t| t % world_hour != 0).count();
            assert!(between > picks.len() / 3, "{between} of {} picks between the world hours", picks.len());
        }
    }
}

// ------------------------------------------------------------------ 6. old saves

/// The keys WEATHER-TIMING added to `[world.climate]`.
const NEW_KEYS: [&str; 6] =
    ["rain_draw_s", "wet_trend_sd", "wet_trend_days", "dry_season_jitter_days", "dry_season_lead_days", "dry_season_lag_days"];

/// `bytes` (a saved world) with its config document edited by `f` on the climate table.
fn edited_climate(bytes: &[u8], f: impl FnOnce(&mut Vec<(ciborium::Value, ciborium::Value)>)) -> Vec<u8> {
    use ciborium::Value;
    let mut env: Value = rmp_serde::from_slice(bytes).expect("a named save");
    let Value::Map(top) = &mut env else { panic!("the envelope is a map") };
    let (_, Value::Bytes(doc)) = top.iter_mut().find(|(k, _)| k.as_text() == Some("config")).expect("a config entry") else {
        panic!("the config is a byte document")
    };
    let mut cfg: Value = ciborium::from_reader(doc.as_slice()).expect("a CBOR config");
    let Value::Map(fields) = &mut cfg else { panic!("the config is a map") };
    let (_, Value::Map(climate)) = fields.iter_mut().find(|(k, _)| k.as_text() == Some("climate")).expect("a climate table") else {
        panic!("the climate is a map")
    };
    f(climate);
    let mut out = Vec::new();
    ciborium::into_writer(&cfg, &mut out).unwrap();
    *doc = out;
    crate::statecodec::encode(&env)
}

/// **A world saved before WEATHER-TIMING (no such keys) loads with this build's defaults for
/// them, and every climate knob it did save as it saved it.**
#[test]
fn a_save_without_the_new_climate_keys_loads_them_at_their_defaults() {
    let mut c = Climate::tropical_jungle();
    c.dry_season_phase_days = 3.25;
    c.dry_season_rain = 0.6;
    for (i, k) in NEW_KEYS.iter().enumerate() {
        // Off the defaults, so a load that kept a stray value would show.
        let v = 0.123 + i as f64;
        let mut spec = ClimateSpec::from(c);
        match *k {
            "rain_draw_s" => spec.rain_draw_s = Some(v),
            "wet_trend_sd" => spec.wet_trend_sd = Some(v),
            "wet_trend_days" => spec.wet_trend_days = Some(v),
            "dry_season_jitter_days" => spec.dry_season_jitter_days = Some(v),
            "dry_season_lead_days" => spec.dry_season_lead_days = Some(v),
            _ => spec.dry_season_lag_days = Some(v),
        }
        c = Climate::try_from(spec).unwrap();
    }
    let w = World::empty(Config { width: 4, height: 4, depth: 1, climate: c, ..Config::default() });
    let older = edited_climate(&w.save(), |m| {
        for k in NEW_KEYS {
            let before = m.len();
            m.retain(|(key, _)| key.as_text() != Some(k));
            assert_eq!(m.len() + 1, before, "the save had `{k}`");
        }
    });
    let back = World::load(&older).expect("an older save loads");
    let (got, want) = (back.config().climate, Config::default().climate);
    assert_eq!(
        [got.rain_draw_s, got.wet_trend_sd, got.wet_trend_days, got.dry_season_jitter_days, got.dry_season_lead_days, got.dry_season_lag_days],
        [want.rain_draw_s, want.wet_trend_sd, want.wet_trend_days, want.dry_season_jitter_days, want.dry_season_lead_days, want.dry_season_lag_days],
        "the new keys at this build's defaults"
    );
    assert_eq!((got.dry_season_phase_days, got.dry_season_rain), (3.25, 0.6), "the saved knobs as saved");
}

/// **An existing save follows the new dry-season rain default** (WORKING_POLICY.md "Changing
/// a default: saves follow", Wrysk 2026-11-30: "yes existing saves take new defaults"). A save
/// written before WEATHER-TIMING holds `dry_season_rain = 1`, the default then, as an untouched
/// knob; it should load at today's default, so rain thins into the dry season in a world
/// already being played.
#[test]
fn a_save_holding_the_old_dry_season_rain_default_loads_at_the_new_one() {
    let mut c = Climate::tropical_jungle();
    c.dry_season_rain = 1.0; // main's default before this branch
    let w = World::empty(Config { width: 4, height: 4, depth: 1, climate: c, ..Config::default() });
    // As main wrote it: 1 was its default, so it is not listed as set on purpose.
    let mut env: ciborium::Value = rmp_serde::from_slice(&w.save()).expect("a named save");
    let ciborium::Value::Map(top) = &mut env else { panic!("the envelope is a map") };
    top.retain(|(k, _)| k.as_text() != Some("explicit_retired"));
    let back = World::load(&crate::statecodec::encode(&env)).expect("loads");
    let now = Config::default().climate.dry_season_rain;
    assert_ne!(now, 1.0, "fixture: the default moved");
    assert_eq!(back.config().climate.dry_season_rain, now, "an untouched old default follows the new one");
}
