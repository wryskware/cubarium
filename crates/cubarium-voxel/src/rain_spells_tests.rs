//! **RAIN-SPELLS**: rain in spells sized on the game clock (Wrysk 2026-12-10, card
//! 20261208-kqqkt: "days where half or the entire day is rain. other days have a storm front
//! come in for an hour and thats it"). The machine draws a fair stretch, then the next spell's
//! kind and length, waits for the sky to hold its rain, and runs it: a rainy day at the rate
//! the sky's water lasts it, a storm front's build-up, hard rain and clearing. Expectations
//! come from those rules and the knobs each test sets, never from recorded output.

use super::*;
use crate::{Config, World};

/// Ticks in a game hour on the 12-minute day: 30 s.
const HOUR: u64 = 30 * TICK_HZ as u64;

/// The shipped preset with everything but the spell machine still: no drift, fronts, cloud
/// stage, valve, season or trend, and no hazard of its own, so only spells rain.
fn spell_climate() -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.cloud_stage = false;
    c.rh_max = 1e9;
    c.dry_season = false;
    c.wet_trend_sd = 0.0;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
    }
    c.spells = true;
    // A fuller sky's sooner spells off (at the floor): these tests' skies are full so a spell is
    // never held; the fullness rule's own tests set it.
    c.spell_full_m = c.spell_floor_m;
    c
}

/// A closed 8 x 4 world on the 12-minute day with `aloft` cubic metres in the sky, nothing on
/// the ground, and R0 = `r0`.
fn spell_world(c: Climate, aloft: f64, r0: f64) -> World {
    World::empty(Config {
        width: 8,
        height: 6,
        depth: 4,
        closed_water_budget: true,
        initial_atmosphere_m3: aloft,
        rain_m_per_s: r0,
        day: DayClock { mode: DayMode::Cycle, length_min: 12.0, ..DayClock::default() },
        climate: c,
        seed: 7,
        ..Config::default()
    })
}

fn footprint(w: &World) -> f64 {
    f64::from(w.config.width) * f64::from(w.config.depth) * w.config.cell_area()
}

/// What the sky holds at the floor, cubic metres (no season: the mean temperature).
fn floor_m3(w: &World) -> f64 {
    let c = &w.config.climate;
    c.spell_floor_m * c.capacity_m3(w.ledger.expected_total(), c.temperature_c)
}

/// **The machine's cycle**: on its first step it draws a fair stretch of 6-36 game hours; no
/// spell before its end; with a sky full enough the spell starts on the tick the stretch ends,
/// runs its drawn length (a rainy day 6-24 hours; a storm an hour of build-up, 0.5-1.5 of hard
/// rain, an hour of clearing), ends on its drawn end, and a new fair stretch begins there.
#[test]
fn fair_stretch_then_a_spell_of_its_drawn_length_then_fair_again() {
    let c = spell_climate();
    // A large sky: every spell's rain is there from the start. R0 small, so it lasts.
    let mut w = spell_world(c, 50.0, 1e-6);
    w.step_with(1);
    let fair = *w.weather().spell();
    assert_eq!((fair.kind, fair.drawn, fair.start_tick), (SpellKind::Fair, 1, 0));
    let len_h = (fair.end_tick - fair.start_tick) as f64 / HOUR as f64;
    assert!((6.0..=36.0).contains(&len_h), "the fair stretch, {len_h} game hours");
    let mut seen = [0; 2];
    for _ in 0..6 {
        let fair = *w.weather().spell();
        assert_eq!(fair.kind, SpellKind::Fair);
        // Nothing falls before the stretch ends, and the spell starts on the tick it does.
        while w.tick < fair.end_tick {
            assert!(w.weather().event().is_none(), "no spell inside the fair stretch (tick {})", w.tick);
            w.step_with(1);
        }
        w.step_with(1);
        let e = *w.weather().event().expect("a spell starts when the stretch ends");
        assert_eq!((e.cause, e.start_tick), (Cause::Spell, fair.end_tick));
        let s = *w.weather().spell();
        assert_eq!(s.drawn, fair.drawn + 1);
        let h = |a: u64, b: u64| (b - a) as f64 / HOUR as f64;
        match s.kind {
            SpellKind::RainyDay => {
                seen[0] += 1;
                assert_eq!(e.mode, RainMode::Shower);
                let len = h(s.start_tick, s.end_tick);
                assert!((6.0 - 1e-3..=24.0 + 1e-3).contains(&len), "a rainy day of {len} game hours");
            }
            SpellKind::StormFront => {
                seen[1] += 1;
                assert_eq!(e.mode, RainMode::Downpour);
                assert!((h(s.start_tick, s.hard_from) - 1.0).abs() < 1e-3, "an hour of build-up");
                let hard = h(s.hard_from, s.hard_to);
                assert!((0.5 - 1e-3..=1.5 + 1e-3).contains(&hard), "{hard} game hours of hard rain");
                assert!((h(s.hard_to, s.end_tick) - 1.0).abs() < 1e-3, "an hour of clearing");
            }
            SpellKind::Fair => panic!("a spell is running"),
        }
        while w.tick < s.end_tick {
            assert_eq!(w.weather().spell_kind(), s.kind);
            w.step_with(1);
        }
        w.step_with(1);
        assert!(w.weather().event().is_none(), "the spell ends on its drawn end");
        let next = *w.weather().spell();
        assert_eq!((next.kind, next.start_tick, next.drawn), (SpellKind::Fair, s.end_tick, s.drawn + 1));
        assert_eq!(w.weather().last_finished().map(|e| (e.cause, e.end_tick)), Some((Cause::Spell, s.end_tick)));
    }
    assert!(w.view().total_residual().abs() < 1e-9, "the closed cycle keeps its water");
    // Seed 7's first six spells are not all of one kind (a fixture check, not a rule).
    assert!(seen[0] > 0 && seen[1] > 0, "rainy days and storm fronts both drawn: {seen:?}");
}

/// **A rainy day rains what the sky lasts it**: the sky's water above the floor spread over
/// the rest of the spell, per square metre of the footprint, in R0; held to its range; nothing
/// once the sky is at the floor, while the spell keeps its overcast and runs on.
#[test]
fn a_rainy_day_rains_what_the_sky_lasts_it_within_its_range() {
    let c = spell_climate();
    let r0 = 1e-5;
    let plan = SpellPlan { kind: SpellKind::RainyDay, mode: RainMode::Shower, build_h: 0.0, rain_h: 12.0, clear_h: 0.0 };
    let rate_now = |aloft: f64| {
        let mut w = spell_world(c, aloft, r0);
        w.step_with(1);
        start_spell(&mut w, &c, plan);
        let left_s = (w.weather().spell().end_tick - w.tick) as f64 * DT;
        let above = w.atmosphere_m3 - floor_m3(&w);
        let lasts = above / left_s / footprint(&w) / r0;
        w.step_with(1);
        (lasts, w.weather().spell().rate_r0, w)
    };
    // In the range: the rate the water lasts.
    let mid = |aloft: f64| rate_now(aloft).0;
    let mut lo_a = 0.0;
    let mut hi_a = 50.0;
    for _ in 0..60 {
        let a = 0.5 * (lo_a + hi_a);
        if mid(a) < 0.4 { lo_a = a } else { hi_a = a }
    }
    let (lasts, rate, w) = rate_now(lo_a);
    assert!((lasts - 0.4).abs() < 1e-3);
    assert!((rate - lasts).abs() < 2e-3, "rains {rate} R0, the sky lasts {lasts}");
    assert_eq!(w.weather().mode(), RainMode::Shower);
    let v = w.view().weather;
    assert!((f64::from(v.rain_m_per_s) - rate * r0).abs() < 1e-9 * r0.max(1.0), "the drawn rate is the spell's");
    // What comes into the sky falls on top: the store's share plus the inflow. (The ledger's
    // inflow term is bumped by hand: the rate reads it, nothing else of the water here does.)
    let mut w = w;
    let inflow_m3_s = 0.1 * r0 * footprint(&w);
    w.step_with(1);
    let left_s = (w.weather().spell().end_tick - w.tick) as f64 * DT;
    let share = (w.atmosphere_m3 - floor_m3(&w)) / left_s / footprint(&w) / r0;
    w.ledger.atmosphere_in += inflow_m3_s * DT;
    w.step_with(1);
    let rate = w.weather().spell().rate_r0;
    assert!((rate - (share + 0.1)).abs() < 2e-3, "rains {rate} R0: the store's {share} and the inflow's 0.1");
    // A full sky: held to the most.
    let (lasts, rate, _) = rate_now(50.0);
    assert!(lasts > c.spell_rainy_r0_max && (rate - c.spell_rainy_r0_max).abs() < 1e-12, "{rate} R0");
    // A sky a little over the floor: held to the least while one tick of it is there.
    let mut w = spell_world(c, 1.0, r0);
    w.step_with(1);
    let tick_at_least = c.spell_rainy_r0_min * r0 * footprint(&w) * DT;
    w.atmosphere_m3 = floor_m3(&w) + 3.0 * tick_at_least;
    start_spell(&mut w, &c, plan);
    w.step_with(1);
    assert!((w.weather().spell().rate_r0 - c.spell_rainy_r0_min).abs() < 1e-12);
    // A sky just over the floor: no more than it holds above the floor, so the rain never takes
    // it under the floor (and then stops on alternate ticks).
    let mut w = spell_world(c, 1.0, r0);
    w.step_with(1);
    let surplus = 0.25 * tick_at_least;
    w.atmosphere_m3 = floor_m3(&w) + surplus;
    start_spell(&mut w, &c, plan);
    w.step_with(1);
    let expect = surplus / DT / footprint(&w) / r0;
    assert!((w.weather().spell().rate_r0 - expect).abs() < 1e-9 * expect, "rains {} R0, the surplus allows {expect}", w.weather().spell().rate_r0);
    assert!(w.atmosphere_m3 >= floor_m3(&w) - 1e-12, "not under the floor");
    // At the floor: nothing falls, the spell runs on under its overcast.
    let mut w = spell_world(c, 1.0, r0);
    w.step_with(1);
    w.atmosphere_m3 = 0.9 * floor_m3(&w);
    start_spell(&mut w, &c, plan);
    let before = w.ledger.rain_in;
    for _ in 0..HOUR {
        w.step_with(1);
    }
    assert_eq!(w.ledger.rain_in, before, "no rain under the floor");
    assert_eq!(w.weather().spell_kind(), SpellKind::RainyDay);
    assert_eq!(w.weather().mode(), RainMode::Clear);
    assert!(f64::from(w.view().weather.cloud_cover) >= c.spell_overcast - 1e-6, "a rainy day stays overcast");
}

/// **A storm front**: clouds roll in over its build-up (nothing falls, the cover rises from
/// none to the overcast), its hard rain is a downpour at the downpour's rate with lightning,
/// its clearing a shower at the tail rate under a thinning cover, and then it is fair.
#[test]
fn a_storm_front_builds_rains_hard_and_clears() {
    let c = spell_climate();
    let r0 = 1e-6;
    let mut w = spell_world(c, 50.0, r0);
    w.step_with(1);
    let plan = SpellPlan { kind: SpellKind::StormFront, mode: RainMode::Downpour, build_h: 1.0, rain_h: 1.0, clear_h: 1.0 };
    start_spell(&mut w, &c, plan);
    let s = *w.weather().spell();
    assert_eq!((s.hard_from - s.start_tick, s.hard_to - s.hard_from, s.end_tick - s.hard_to), (HOUR, HOUR, HOUR));
    let cover = |w: &World| f64::from(w.view().weather.cloud_cover);
    let rain0 = w.ledger.rain_in;
    let mut last_cover = -1.0;
    while w.tick < s.hard_from {
        w.step_with(1);
        if w.tick < s.hard_from {
            assert_eq!(w.weather().mode(), RainMode::Clear, "no rain while the clouds roll in");
            let cc = cover(&w);
            assert!(cc >= last_cover - 1e-9, "the cover rises over the build-up");
            last_cover = cc;
        }
    }
    assert_eq!(w.ledger.rain_in, rain0);
    let strikes = w.weather().counts.strikes;
    while w.tick < s.hard_to {
        w.step_with(1);
        if w.tick <= s.hard_to {
            assert_eq!(w.weather().mode(), RainMode::Downpour);
            assert!((w.weather().spell().rate_r0 - c.downpour.rate_r0).abs() < 1e-12);
            assert!(cover(&w) >= c.spell_overcast - 1e-6);
        }
    }
    // 30 s of downpour against strikes 10-60 s apart: at least one.
    assert!(w.weather().counts.strikes > strikes, "lightning in the hard rain");
    let mut last_cover = 2.0;
    while w.tick < s.end_tick {
        w.step_with(1);
        if w.tick <= s.end_tick {
            assert_eq!(w.weather().mode(), RainMode::Shower);
            assert!((w.weather().spell().rate_r0 - c.spell_storm_tail_r0).abs() < 1e-12);
            let cc = cover(&w);
            assert!(cc <= last_cover + 1e-9, "the cover thins as it clears");
            last_cover = cc;
        }
    }
    w.step_with(1);
    assert!(w.weather().event().is_none());
    assert_eq!(w.weather().spell_kind(), SpellKind::Fair);
    assert!(w.view().total_residual().abs() < 1e-9);
}

/// **A spell waits for the sky to hold its rain**: past its fair stretch, with less above the
/// floor than the spell's rain at its least rate, nothing starts; with that much, it starts.
#[test]
fn a_spell_waits_until_the_sky_holds_its_rain() {
    let c = spell_climate();
    let r0 = 1e-5;
    let mut w = spell_world(c, 1.0, r0);
    w.step_with(1);
    // The fair stretch is over now.
    w.weather.spell.end_tick = w.tick;
    let plan = plan_spell(&w, &c);
    let need = spell_need_m3(&w, &c, &plan);
    let expect = match plan.kind {
        SpellKind::RainyDay => c.spell_rainy_r0_min * plan.rain_h,
        _ => c.downpour.rate_r0 * plan.rain_h + c.spell_storm_tail_r0 * plan.clear_h,
    } * 30.0
        * r0
        * footprint(&w);
    assert!((need - expect).abs() <= 1e-12 * expect.max(1.0), "need {need}, expected {expect}");
    w.atmosphere_m3 = floor_m3(&w) + 0.5 * need;
    for _ in 0..3 * HOUR {
        w.step_with(1);
        assert!(w.weather().event().is_none(), "the sky holds half the spell's rain");
    }
    // The same spell is still the one waiting.
    assert_eq!(plan_spell(&w, &c), plan);
    w.atmosphere_m3 = floor_m3(&w) + 1.01 * need;
    w.step_with(1);
    let e = w.weather().event().expect("the sky holds its rain: it starts");
    assert_eq!((e.cause, w.weather().spell().kind), (Cause::Spell, plan.kind));
}

/// **The dry season draws long fair stretches and few rainy days**: in a dry season's heart a
/// fair stretch is the wet season's divided by `dry_season_rain`, and a spell is a rainy day
/// with `spell_rainy_share` times it. Checked on the same draws (the same count), so exactly.
#[test]
fn a_dry_season_lengthens_the_fair_stretch_and_thins_the_rainy_days() {
    let mut c = spell_climate();
    c.dry_season = true;
    c.dry_season_phase_days = 1.0;
    c.dry_season_every_days = 4.0;
    c.dry_season_len_days = 2.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.dry_season_rain = 0.25;
    let mut w = spell_world(c, 1.0, 1e-5);
    let day = 24 * HOUR;
    let (wet_tick, dry_tick) = (day / 2, 2 * day);
    assert!(!w.config.climate.in_dry_season(&w.config.day, w.config.seed, wet_tick));
    assert!(w.config.climate.in_dry_season(&w.config.day, w.config.seed, dry_tick));
    let mut rainy = [0u32; 2];
    const N: u64 = 4000;
    for n in 0..N {
        let mut len = [0u64; 2];
        for (i, at) in [wet_tick, dry_tick].into_iter().enumerate() {
            w.weather.spell = Spell { drawn: n, ..Spell::default() };
            fair_from(&mut w, &c, at);
            len[i] = w.weather.spell.end_tick - at;
            // The spell after a stretch that ends here (its kind reads the season there).
            w.weather.spell.drawn = n;
            w.weather.spell.end_tick = at;
            if plan_spell(&w, &c).kind == SpellKind::RainyDay {
                rainy[i] += 1;
            }
        }
        let ratio = len[1] as f64 / len[0] as f64;
        assert!((ratio - 4.0).abs() < 1e-3 * 4.0 + 2.0 / len[0] as f64, "draw {n}: dry {} wet {} ticks", len[1], len[0]);
    }
    let share = |k: u32| f64::from(k) / N as f64;
    let sd = |p: f64| (p * (1.0 - p) / N as f64).sqrt();
    let (wet_p, dry_p) = (c.spell_rainy_share, c.spell_rainy_share * c.dry_season_rain);
    assert!((share(rainy[0]) - wet_p).abs() < 4.0 * sd(wet_p), "wet season: {} rainy", share(rainy[0]));
    assert!((share(rainy[1]) - dry_p).abs() < 4.0 * sd(dry_p), "dry season: {} rainy", share(rainy[1]));
}

/// **A world saved before the spell machine** (its state at the default) does not burst into
/// rain on loading: on its first step the machine draws a fair stretch from that tick.
#[test]
fn a_world_without_spell_state_starts_with_a_fair_stretch() {
    let c = spell_climate();
    let mut w = spell_world(c, 50.0, 1e-6);
    w.tick = 123_456;
    w.weather.spell = Spell::default();
    w.step_with(1);
    let s = *w.weather().spell();
    assert_eq!((s.kind, s.start_tick, s.drawn), (SpellKind::Fair, 123_456, 1));
    assert!(s.end_tick >= 123_456 + 6 * HOUR);
    assert!(w.weather().event().is_none());
}

/// **The draws are the world's**: one seed's spells are the same every run, and another seed's
/// differ.
#[test]
fn spells_are_deterministic_per_seed() {
    let spells = |seed: u64| {
        let mut w = spell_world(spell_climate(), 50.0, 1e-6);
        w.config.seed = seed;
        let mut out = Vec::new();
        while out.len() < 4 && w.tick < 40 * 24 * HOUR {
            w.step_with(1);
            if let Some(e) = w.weather().event()
                && e.start_tick + 1 == w.tick
            {
                let s = w.weather().spell();
                out.push((s.kind, s.start_tick, s.end_tick));
            }
        }
        out
    };
    assert_eq!(spells(7), spells(7));
    assert_ne!(spells(7), spells(8));
}

/// **The switch**: with `spells = false` the machine never runs (WEATHER-TIMING's hazard
/// draws, all zero here, start nothing), so the sky keeps its water.
#[test]
fn with_spells_off_no_spell_runs() {
    let mut c = spell_climate();
    c.spells = false;
    let mut w = spell_world(c, 50.0, 1e-6);
    for _ in 0..3 * 24 * HOUR {
        w.step_with(1);
        assert!(w.weather().event().is_none());
    }
    assert_eq!(w.weather().spell().drawn, 0);
    assert_eq!(w.ledger.rain_in, 0.0);
}

/// **A fuller sky brings the next spell sooner** (Wrysk 2026-12-10, card 20261208-kqqkt, A): in
/// the wet season a fair stretch is divided by the sky's water above the floor over
/// `spell_full_m`'s, when that is over 1; a sky under `spell_full_m` keeps the stretch as drawn;
/// the dry season's heart takes none of it; `spell_full_m` at the floor turns it off.
#[test]
fn a_fuller_sky_brings_the_next_spell_sooner_in_the_wet_season_only() {
    let mut c = spell_climate();
    c.spell_floor_m = 0.5;
    c.spell_full_m = 0.7;
    c.dry_season = true;
    c.dry_season_phase_days = 1.0;
    c.dry_season_every_days = 4.0;
    c.dry_season_len_days = 2.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.dry_season_rain = 0.25;
    c.dry_season_warm_c = 0.0;
    let day = 24 * HOUR;
    let (wet_tick, dry_tick) = (day / 2, 2 * day);
    // The fair stretch drawn at `at` with the sky at moisture `m`, ticks (draw number 3).
    let stretch = |c: Climate, at: u64, m: f64| {
        let mut w = spell_world(c, 1.0, 1e-5);
        let cap = c.capacity_m3(w.ledger.expected_total(), c.temperature_c + w.weather.season_c);
        w.atmosphere_m3 = m * cap;
        w.cloud_m3 = 0.0;
        assert!((w.moisture() - m).abs() < 1e-12);
        w.weather.spell = Spell { drawn: 3, ..Spell::default() };
        fair_from(&mut w, &c, at);
        (w.weather.spell.end_tick - at) as f64
    };
    let close = |a: f64, b: f64| (a - b).abs() <= 1.0 + 1e-9 * b;
    let wet = stretch(c, wet_tick, 0.6);
    assert!(wet > 0.0);
    // Under spell_full_m: as drawn, the same as at spell_full_m itself.
    assert!(close(stretch(c, wet_tick, 0.7), wet));
    // M 0.9: twice the water above the floor of M 0.7, so half as long; M 1.1, a third.
    assert!(close(stretch(c, wet_tick, 0.9), wet / 2.0), "{} vs {}", stretch(c, wet_tick, 0.9), wet / 2.0);
    assert!(close(stretch(c, wet_tick, 1.1), wet / 3.0));
    // The dry season's heart: the season's divisor alone, however full the sky.
    let dry = stretch(c, dry_tick, 0.6);
    assert!(close(dry, wet / 0.25));
    assert!(close(stretch(c, dry_tick, 1.1), dry));
    // Off at the floor.
    let mut off = c;
    off.spell_full_m = off.spell_floor_m;
    assert!(close(stretch(off, wet_tick, 1.1), wet));
}

/// **A fair stretch follows the sky as it fills**: one drawn under a sky at `spell_full_m` is
/// re-timed when the sky fills, its rest run out at the fuller sky's rate.
#[test]
fn a_fair_stretch_runs_out_sooner_as_the_sky_fills() {
    let mut c = spell_climate();
    c.spell_floor_m = 0.5;
    c.spell_full_m = 0.7;
    let mut w = spell_world(c, 1.0, 1e-5);
    let cap = c.capacity_m3(w.ledger.expected_total(), c.temperature_c);
    w.atmosphere_m3 = 0.6 * cap;
    w.tick = 1_000 * TICK_HZ as u64;
    w.weather.spell = Spell { drawn: 5, ..Spell::default() };
    let at = w.tick;
    fair_from(&mut w, &c, at);
    let left = w.weather.spell.end_tick - w.tick;
    // The sky fills to M 0.9 (twice the water above the floor of M 0.7): the rest halves.
    w.atmosphere_m3 = 0.9 * cap;
    fair_follow(&mut w, &c);
    let now = w.weather.spell.end_tick - w.tick;
    assert!((now as f64 - left as f64 / 2.0).abs() <= 1.0, "{now} ticks left of {left}");
}

/// **A dry season that has taken the sky ends the running spell** (DRY-AIR: the Core's draw
/// holds a dry season's air under the floor): a rainy day or a storm front with nothing left to
/// rain ends on that step, and a fair stretch begins there, rather than hold its overcast over
/// dry ground to its drawn end. The same sky in the wet season keeps the spell (it rains what
/// evaporation brings it, under its overcast).
#[test]
fn a_dry_season_that_has_taken_the_sky_ends_the_running_spell() {
    let mut c = spell_climate();
    c.dry_season = true;
    c.dry_season_phase_days = 1.0;
    c.dry_season_every_days = 4.0;
    c.dry_season_len_days = 2.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    let day = 24 * HOUR;
    let (wet_tick, dry_tick) = (day / 2, 2 * day);
    let rainy = SpellPlan { kind: SpellKind::RainyDay, mode: RainMode::Shower, build_h: 0.0, rain_h: 12.0, clear_h: 0.0 };
    let storm = SpellPlan { kind: SpellKind::StormFront, mode: RainMode::Downpour, build_h: 1.0, rain_h: 1.0, clear_h: 1.0 };
    for plan in [rainy, storm] {
        for (at, dry) in [(wet_tick, false), (dry_tick, true)] {
            let mut w = spell_world(c, 1.0, 1e-5);
            w.tick = at;
            w.step_with(1);
            assert_eq!(c.dry_season_level(&w.config.day, w.config.seed, w.tick) > 0.0, dry);
            // Under the floor at the season's warmth, as the draw leaves it.
            let cl = &w.config.climate;
            let cap = cl.capacity_m3(w.ledger.expected_total(), cl.temperature_c + w.weather.season_c);
            w.atmosphere_m3 = 0.9 * c.spell_floor_m * cap;
            start_spell(&mut w, &c, plan);
            let started = w.tick;
            w.step_with(1);
            let s = w.weather().spell();
            if dry {
                assert_eq!(s.kind, SpellKind::Fair, "{:?} in the dry season ends", plan.kind);
                assert!(s.start_tick >= started && s.start_tick <= w.tick, "a fair stretch begins where it ended");
                assert!(w.weather.event.is_none());
                assert_eq!(w.weather().mode(), RainMode::Clear);
                let cover = f64::from(w.view().weather.cloud_cover);
                assert!(cover < c.spell_overcast - 0.1, "the overcast goes with it: cover {cover}");
            } else {
                assert_eq!(s.kind, plan.kind, "{:?} in the wet season runs on", plan.kind);
                assert!(w.weather.event.is_some_and(|e| e.cause == Cause::Spell));
            }
        }
    }
}
