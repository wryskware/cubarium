//! **TEST-PASS (independent), RAIN-SPELLS**: rain in spells sized on the game clock (Wrysk
//! 2026-12-10: "irl you get days where half or the entire day is rain. other days have a storm
//! front come in for an hour and thats it"; and of the dry season: "if you were to generate a
//! graph of like 'accumulated wetness' i dont think youd see that much of a difference").
//! Written apart from the implementer's `rain_spells_tests.rs`. Expectations come from the
//! decisions the change was given (rainy days of 6-24 game hours, storm fronts of 0.5-1.5 game
//! hours of hard rain with an hour either side, a game hour a 24th of the day whatever the
//! weather speed, the dry season eased in and out by its level and clearly drier, the closed
//! cycle conserved, `spells = false` the old hazard events, old saves loading) and from the
//! knobs each test sets; nothing is read from a preset or from recorded output.

use ciborium::Value;

use super::*;
use crate::{Config, World};

const SEED: u64 = 3;

/// Ticks in a game hour on a day of `day_min` minutes (a 24th of the day).
fn hour(day_min: f64) -> u64 {
    (day_min * 60.0 / 24.0 * f64::from(TICK_HZ)).round() as u64
}

/// Only the spell machine rains: no hazard of any mode, no drift, fronts, cloud stage, forced
/// downpour, day-scale trend or dry season. Every spell knob set here, at the brief's numbers.
fn climate() -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.cloud_stage = false;
    c.rh_max = 1e9;
    c.dry_season = false;
    c.wet_trend_sd = 0.0;
    c.capacity_share = 0.03;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
        m.g_aft = 0.0;
        m.g_cool = 0.0;
        m.g_front = 0.0;
    }
    c.downpour.rate_r0 = 2.0;
    c.spells = true;
    c.spell_fair_min_h = 6.0;
    c.spell_fair_max_h = 36.0;
    c.spell_floor_m = 0.5;
    c.spell_rainy_share = 0.5;
    c.spell_rainy_min_h = 6.0;
    c.spell_rainy_max_h = 24.0;
    c.spell_rainy_r0_min = 0.15;
    c.spell_rainy_r0_max = 0.8;
    c.spell_storm_min_h = 0.5;
    c.spell_storm_max_h = 1.5;
    c.spell_storm_edge_h = 1.0;
    c.spell_storm_tail_r0 = 0.4;
    c.spell_overcast = 0.9;
    // A fuller sky's sooner spells (Wrysk 12-10, kqqkt A) off: these skies are kept full so a
    // spell is never held, and the draws' ranges are what is tested. The fullness rule has its
    // own tests in rain_spells_tests.rs.
    c.spell_full_m = c.spell_floor_m;
    c
}

/// `c` with dry seasons of `len` world days every `every`, the first at `phase`; a quarter of
/// the rain at a season's heart; no jitter, lead, lag, warmth or held valve.
fn seasonal(mut c: Climate, phase: f64, every: f64, len: f64) -> Climate {
    c.dry_season = true;
    c.dry_season_phase_days = phase;
    c.dry_season_every_days = every;
    c.dry_season_len_days = len;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.dry_season_rain = 0.25;
    c.dry_season_warm_c = 0.0;
    c.dry_season_hold_valve = false;
    c
}

/// A closed 8 x 4 world (footprint 2 m²) with `aloft` cubic metres in the sky, bare bedrock
/// and no evaporation: the sky only loses water.
fn sky_world(c: Climate, day_min: f64, aloft: f64, r0: f64, seed: u64) -> World {
    World::empty(Config {
        width: 8,
        height: 6,
        depth: 4,
        closed_water_budget: true,
        initial_atmosphere_m3: aloft,
        rain_m_per_s: r0,
        evaporation_m_per_s: 0.0,
        day: DayClock { mode: DayMode::Cycle, length_min: day_min, ..DayClock::default() },
        climate: c,
        seed,
        ..Config::default()
    })
}

/// A closed 8 x 4 world with a puddle half a cell deep over the whole floor and a little in
/// the sky: rain lands in the puddle and evaporates back, a whole water cycle.
fn cycle_world(c: Climate, day_min: f64, r0: f64, evap: f64, seed: u64) -> World {
    let mut w = World::empty(Config {
        width: 8,
        height: 6,
        depth: 4,
        closed_water_budget: true,
        initial_atmosphere_m3: 0.004,
        rain_m_per_s: r0,
        evaporation_m_per_s: evap,
        day: DayClock { mode: DayMode::Cycle, length_min: day_min, ..DayClock::default() },
        climate: c,
        seed,
        ..Config::default()
    });
    for x in 0..8 {
        for z in 0..4 {
            crate::fixture::pour(&mut w, x, z, 0.5);
        }
    }
    w
}

fn footprint(w: &World) -> f64 {
    f64::from(w.config.width) * f64::from(w.config.depth) * w.config.cell_area()
}

/// The sky's water above the spell floor, cubic metres: what the brief lets a spell rain. The
/// floor is `spell_floor_m` of what the air holds at the mean temperature (no season here).
fn above_floor(w: &World) -> f64 {
    let c = &w.config.climate;
    w.atmosphere_m3 + w.cloud_m3 - c.spell_floor_m * c.capacity_m3(w.ledger.expected_total(), c.temperature_c)
}

/// One spell as seen from outside: its kind, the fair gap before it (from the previous spell's
/// end, or from tick 0), its length, and the ticks it rained as a downpour.
#[derive(Debug, PartialEq)]
struct Seen {
    kind: SpellKind,
    gap: u64,
    len: u64,
    hard: u64,
}

/// The first `n` spells of a world whose sky never runs short, read from its events.
fn first_spells(c: Climate, day_min: f64, n: usize) -> Vec<Seen> {
    let mut w = sky_world(c, day_min, 50.0, 1e-7, SEED);
    // Each spell comes within its fair stretch (36 h at most) and lasts 26 h at most.
    let limit = n as u64 * 62 * hour(day_min);
    let mut out = Vec::new();
    let mut last_end = 0;
    let mut running: Option<(SpellKind, u64, u64)> = None;
    while out.len() < n {
        assert!(w.tick < limit, "{} spells by tick {}: {out:?}", out.len(), w.tick);
        w.step_with(1);
        let spell = w.weather().event().filter(|e| e.cause == Cause::Spell).copied();
        match (spell, running) {
            (Some(e), None) => running = Some((w.weather().spell_kind(), e.start_tick, 0)),
            (None, Some((kind, start, hard))) => {
                let end = w.weather().last_finished().expect("a spell finished").end_tick;
                out.push(Seen { kind, gap: start - last_end, len: end - start, hard });
                last_end = end;
                running = None;
            }
            _ => {}
        }
        if let Some(r) = running.as_mut()
            && w.weather().mode() == RainMode::Downpour
        {
            r.2 += 1;
        }
    }
    out
}

// ------------------------------------------------------------------ the game clock

/// **Spell lengths are game hours: halving the day halves them, and the weather speed leaves
/// them alone.** Five spells on an 8-minute day (a game hour 400 ticks), the same world on a
/// 4-minute day, and the 8-minute day at weather speed 6. The draws are the world's, so the same
/// spells come in the same order: on the short day every fair gap, spell and hard rain is half
/// as many ticks (to rounding), at speed 6 exactly as many. On the 8-minute day each sits in
/// its range: a fair gap 6-36 h, a rainy day 6-24 h with no downpour, a storm 0.5-1.5 h of
/// downpour inside an hour of build-up and an hour of clearing.
#[test]
fn spell_lengths_follow_the_game_clock_and_ignore_the_weather_speed() {
    let full = first_spells(climate(), 8.0, 5);
    let half = first_spells(climate(), 4.0, 5);
    let mut fast_c = climate();
    fast_c.weather_speed = WeatherSpeed::Fixed(6.0);
    let fast = first_spells(fast_c, 8.0, 5);

    assert!(
        full.iter().any(|s| s.kind == SpellKind::RainyDay) && full.iter().any(|s| s.kind == SpellKind::StormFront),
        "fixture: seed {SEED}'s first spells hold both kinds: {full:?}"
    );
    assert_eq!(fast, full, "the weather speed changed the spells");
    for (i, (f, h)) in full.iter().zip(&half).enumerate() {
        assert_eq!(f.kind, h.kind, "spell {i}: the same draw");
        for (what, a, b) in [("gap", f.gap, h.gap), ("length", f.len, h.len), ("hard rain", f.hard, h.hard)] {
            assert!(a.abs_diff(2 * b) <= 2, "spell {i}'s {what}: {a} ticks on the 8-minute day, {b} on the 4-minute day");
        }
    }

    let h = hour(8.0);
    let within = |x: u64, lo: f64, hi: f64| (lo * h as f64 - 2.0..=hi * h as f64 + 2.0).contains(&(x as f64));
    for (i, s) in full.iter().enumerate() {
        assert!(within(s.gap, 6.0, 36.0), "spell {i}: a fair gap of {} game hours", s.gap as f64 / h as f64);
        match s.kind {
            SpellKind::RainyDay => {
                assert!(within(s.len, 6.0, 24.0), "spell {i}: a rainy day of {} game hours", s.len as f64 / h as f64);
                assert_eq!(s.hard, 0, "spell {i}: a rainy day is no downpour");
            }
            SpellKind::StormFront => {
                assert!(within(s.hard, 0.5, 1.5), "spell {i}: {} game hours of hard rain", s.hard as f64 / h as f64);
                assert!(within(s.len - s.hard, 2.0, 2.0), "spell {i}: {} game hours either side", (s.len - s.hard) as f64 / h as f64);
            }
            SpellKind::Fair => unreachable!(),
        }
    }
}

// ------------------------------------------------------------------ a rainy day

/// **A rainy day stays overcast and keeps raining lightly for its whole length.** Every spell a
/// rainy day of exactly 12 game hours (4-minute day: 2,400 ticks), after a 1-hour fair stretch,
/// with a sky whose water above the floor lasts 12 hours at 0.4 R0 and no evaporation to add
/// to it. The spell runs its 12 hours; every tick of it the cover is at least the overcast and
/// the rain is no downpour; it rains on nearly every tick, each at 0.1-0.8 R0; and halfway
/// through, the sky still holds about half of what it started with above the floor. The old
/// short events would stop within a minute or two; a rate that ignores the sky would leave
/// most of it aloft (0.1 R0) or empty it in half the spell (0.8 R0).
#[test]
fn a_rainy_day_stays_overcast_and_rains_lightly_and_evenly_for_its_whole_length() {
    let mut c = climate();
    c.spell_rainy_share = 1.0;
    c.spell_rainy_min_h = 12.0;
    c.spell_rainy_max_h = 12.0;
    c.spell_fair_min_h = 1.0;
    c.spell_fair_max_h = 1.0;
    c.spell_rainy_r0_min = 0.1;
    c.spell_rainy_r0_max = 0.8;
    let r0 = 1e-5;
    let len = 12 * hour(4.0);
    // Above the floor: (1 - 0.5 * 0.03) of the sky, all the world's water. 0.4 R0 for 120 s
    // over 2 m².
    let surplus = 0.4 * r0 * (len as f64 * DT) * 2.0;
    let mut w = sky_world(c, 4.0, surplus / (1.0 - 0.5 * 0.03), r0, SEED);
    assert!((footprint(&w) - 2.0).abs() < 1e-12, "fixture: a 2 m² footprint");

    while w.weather().event().is_none() {
        assert!(w.tick < 2 * hour(4.0), "no rainy day by tick {}", w.tick);
        w.step_with(1);
    }
    let start = w.weather().event().unwrap().start_tick;
    assert_eq!(w.weather().spell_kind(), SpellKind::RainyDay);
    // The start tick's rain is in already; the surplus as the spell began.
    let at_start = above_floor(&w) + w.ledger.rain_in;
    assert!((at_start - surplus).abs() < 1e-9 * surplus, "fixture: the surplus {at_start} vs {surplus}");
    let (mut ticks, mut raining, mut at_half) = (0u64, 0u64, None);
    loop {
        let rain = w.ledger.rain_in;
        w.step_with(1);
        if w.weather().event().is_none() {
            break;
        }
        ticks += 1;
        assert!(ticks <= len, "the rainy day ran past its 12 hours");
        let cover = f64::from(w.view().weather.cloud_cover);
        assert!(cover >= 0.9 - 1e-6, "tick {ticks} of the rainy day: cover {cover}");
        assert_ne!(w.weather().mode(), RainMode::Downpour, "tick {ticks}: a rainy day is no downpour");
        let r = (w.ledger.rain_in - rain) / (DT * 2.0 * r0);
        if r > 0.0 {
            raining += 1;
            assert!((0.1 - 1e-9..=0.8 + 1e-9).contains(&r), "tick {ticks}: {r} R0");
        }
        if w.tick - start == len / 2 {
            at_half = Some(above_floor(&w));
        }
    }
    let end = w.weather().last_finished().expect("the rainy day finished").end_tick;
    assert_eq!(end - start, len, "the rainy day's length in ticks");
    assert!(raining as f64 >= 0.95 * ticks as f64, "it rained on {raining} of {ticks} ticks");
    let half = at_half.expect("the spell reached its middle") / surplus;
    assert!((0.3..=0.7).contains(&half), "halfway through, {half} of the surplus is still aloft");
}

// ------------------------------------------------------------------ the floor

/// **A sky at its floor rains nothing, and the sky never goes negative.** A storm front (every
/// spell one, an hour of hard rain at 2 R0, R0 = 1 mm/s so one tick's downpour is 2e-4 m³)
/// starts on a full sky over a puddled floor; as its hard rain begins the sky is cut to 0.3 of
/// one tick's downpour above its floor (the books moved with it). From then to the storm's end at most one tick
/// rains, no more than one tick's downpour falls, and the sky ends no lower than one tick
/// under its floor. With the floor at nothing, exactly what was aloft falls and the sky ends
/// at zero, never below.
#[test]
fn a_sky_at_its_floor_rains_nothing_and_never_goes_negative() {
    for floor_m in [0.5, 0.0] {
        let mut c = climate();
        c.spell_rainy_share = 0.0;
        c.spell_fair_min_h = 1.0;
        c.spell_fair_max_h = 1.0;
        c.spell_storm_min_h = 1.0;
        c.spell_storm_max_h = 1.0;
        c.spell_floor_m = floor_m;
        let r0 = 1e-3;
        let mut w = sky_world(c, 4.0, 1.0, r0, SEED);
        // Half a cell of water on the floor (0.25 m³): with it the floor stays where the
        // world's water puts it (0.015 of the total, 3.8e-3 m³ at 0.5) when the sky is cut.
        for x in 0..8 {
            for z in 0..4 {
                crate::fixture::pour(&mut w, x, z, 0.5);
            }
        }
        let tick_m3 = 2.0 * r0 * DT * footprint(&w);
        while w.weather().event().is_none() {
            assert!(w.tick < 2 * hour(4.0), "floor {floor_m}: no storm by tick {}", w.tick);
            w.step_with(1);
        }
        let s = *w.weather().spell();
        assert_eq!(s.kind, SpellKind::StormFront, "fixture");
        while w.tick < s.hard_from {
            w.step_with(1);
        }
        // Set the sky to `floor + 0.3 tick` with the floor read on the new total, and found the
        // books on it.
        let k = floor_m * c.capacity_share;
        let rest = w.ledger.expected_total() - w.atmosphere_m3 - w.cloud_m3;
        let aloft = (k * rest + 0.3 * tick_m3) / (1.0 - k);
        w.ledger.initial_atmosphere += aloft - w.atmosphere_m3;
        w.atmosphere_m3 = aloft;
        let floor = aloft - above_floor(&w);
        assert!((above_floor(&w) - 0.3 * tick_m3).abs() < 1e-12, "fixture: the cut sky");
        assert!(floor_m == 0.0 || floor > 10.0 * tick_m3, "fixture: a floor of {floor} m³ well above one tick's rain");

        let rain0 = w.ledger.rain_in;
        let mut raining = 0;
        while w.tick <= s.end_tick {
            let rain = w.ledger.rain_in;
            w.step_with(1);
            // A tick's rain above f64 residue (1e-12 of a tick's downpour) counts as rain.
            if w.ledger.rain_in - rain > 1e-12 * tick_m3 {
                raining += 1;
            }
            assert!(w.atmosphere_m3 >= 0.0 && w.cloud_m3 >= 0.0, "floor {floor_m}: a negative sky at tick {}", w.tick);
        }
        let fell = w.ledger.rain_in - rain0;
        assert!(raining <= 1, "floor {floor_m}: it rained on {raining} ticks past the floor");
        assert!(fell <= tick_m3 * (1.0 + 1e-9), "floor {floor_m}: {fell} m³ fell past the floor");
        assert!(w.atmosphere_m3 >= floor - tick_m3 * (1.0 + 1e-9), "floor {floor_m}: the sky ended at {}", w.atmosphere_m3);
        if floor_m == 0.0 {
            assert!((fell - aloft).abs() < 1e-12 && w.atmosphere_m3.abs() < 1e-15, "with no floor the sky rains out: {fell} of {aloft}");
        }
        assert!(w.view().total_residual().abs() < 1e-12, "floor {floor_m}: residual {}", w.view().total_residual());
    }
}

// ------------------------------------------------------------------ the closed cycle

/// **The closed cycle keeps its water through days of spells.** Eight game days on the
/// 4-minute day of a whole cycle (rain into a puddle, the puddle evaporating back): every tick
/// the sky and the cloud are finite and not negative; at the end the world holds what it
/// started with, and the ledger closes, to 1e-9 of the total (2.5e-10 m³: f64 sums over 38k
/// ticks err far below that, and one tick's rain at the least spell rate, 1.5e-7 m³, is far
/// above it). The run is not idle: both kinds of spell fell, more than a sky's worth of rain
/// fell, and evaporation returned most of it.
#[test]
fn the_closed_cycle_keeps_its_water_through_days_of_spells() {
    let mut w = cycle_world(climate(), 4.0, 1e-5, 2e-6, SEED);
    let total0 = w.view().total_water_m3();
    let day = 24 * hour(4.0);
    let mut kinds = [0u32; 2];
    for _ in 0..8 * day {
        let was = w.weather().event().is_some_and(|e| e.cause == Cause::Spell);
        w.step_with(1);
        assert!(w.atmosphere_m3.is_finite() && w.atmosphere_m3 >= 0.0, "sky {} at tick {}", w.atmosphere_m3, w.tick);
        assert!(w.cloud_m3.is_finite() && w.cloud_m3 >= 0.0, "cloud {} at tick {}", w.cloud_m3, w.tick);
        if !was && w.weather().event().is_some_and(|e| e.cause == Cause::Spell) {
            match w.weather().spell_kind() {
                SpellKind::RainyDay => kinds[0] += 1,
                SpellKind::StormFront => kinds[1] += 1,
                SpellKind::Fair => panic!("a running spell reads as fair"),
            }
        }
    }
    let total = w.view().total_water_m3();
    assert!((total - total0).abs() <= 1e-9 * total0, "the world held {total0} m³ and holds {total} m³");
    assert!(w.view().total_residual().abs() <= 1e-9 * total0, "residual {}", w.view().total_residual());
    assert!(kinds[0] > 0 && kinds[1] > 0, "fixture: both kinds fell: {kinds:?}");
    let l = &w.ledger;
    assert!(l.rain_in > 0.004, "only {} m³ fell", l.rain_in);
    assert!(l.atmosphere_in > 0.5 * l.rain_in, "evaporation returned {} m³ of {} m³ rained", l.atmosphere_in, l.rain_in);
}

// ------------------------------------------------------------------ the dry season

/// **Accumulated rain per day is clearly lower in a dry season than in a wet one.** Twenty
/// world days on the 4-minute day of a whole water cycle whose evaporation refills the sky
/// within a fair stretch (so the wet season is not starved of water): dry seasons of 5 days
/// every 10, from day 2, at a quarter of the rain. Over three seeds, the rain per dry-season
/// day is under 0.6 of the rain per wet-season day. A machine that ignored the season would
/// rain about alike in both; the season's quarter on both the fair stretches and the rainy
/// share puts it far below 0.6.
#[test]
fn a_dry_season_rains_clearly_less_per_day_than_a_wet_season() {
    let c = seasonal(climate(), 2.0, 10.0, 5.0);
    let quarter = 6 * hour(4.0);
    let (mut dry, mut wet) = ((0.0, 0u64), (0.0, 0u64));
    for seed in 1..=3 {
        let mut w = cycle_world(c, 4.0, 1e-5, 2e-6, seed);
        for _ in 0..20 * 4 {
            let rain = w.ledger.rain_in;
            let in_dry = w.in_dry_season();
            for _ in 0..quarter {
                w.step_with(1);
            }
            let acc = if in_dry { &mut dry } else { &mut wet };
            acc.0 += w.ledger.rain_in - rain;
            acc.1 += 1;
        }
    }
    assert_eq!((dry.1, wet.1), (3 * 40, 3 * 40), "fixture: half the quarter-days dry");
    let (dry_day, wet_day) = (4.0 * dry.0 / dry.1 as f64, 4.0 * wet.0 / wet.1 as f64);
    assert!(wet_day > 1e-4, "fixture: the wet season rains ({wet_day} m³ a day)");
    assert!(dry_day < 0.6 * wet_day, "a dry-season day rains {dry_day} m³, a wet-season day {wet_day} m³");
}

/// **When the dry season ends the wet season's spells come back within a wet fair stretch.**
/// The brief: the dry season's fewer spells are "eased in and out by the existing dry-season
/// level". A dry season from day 1 to day 2 with no lag, so the level is nothing from day 2;
/// the machine runs its first draw on the season's last tick (as when a spell ends there, or a
/// save is loaded there), on a sky that never runs short. For four seeds the first spell starts
/// within the wet season's longest fair stretch (36 game hours) of the season's end. A stretch
/// sized by the dry season's level and kept whole would run up to 144 hours, five game days
/// into the wet season.
#[test]
fn the_wet_seasons_spells_return_within_a_wet_fair_stretch_of_the_dry_seasons_end() {
    let c = seasonal(climate(), 1.0, 1000.0, 1.0);
    let h = hour(4.0);
    let season_end = 2 * 24 * h;
    let mut late = Vec::new();
    for seed in 1..=4 {
        let mut w = sky_world(c, 4.0, 50.0, 1e-7, seed);
        let day = w.config.day;
        assert!(
            c.in_dry_season(&day, seed, season_end - 1) && !c.in_dry_season(&day, seed, season_end),
            "fixture: the season ends at tick {season_end}"
        );
        assert_eq!(c.dry_season_level(&day, seed, season_end), 0.0, "fixture: no lag");
        w.tick = season_end - 1;
        while w.weather().event().is_none() && w.tick < season_end + 150 * h {
            w.step_with(1);
        }
        let start = w.weather().event().map_or(w.tick, |e| e.start_tick);
        if start > season_end + 36 * h + 1 {
            late.push((seed, (start - season_end) as f64 / h as f64));
        }
    }
    assert!(late.is_empty(), "(seed, game hours after the dry season's end) of first spells later than 36 h: {late:?}");
}

// ------------------------------------------------------------------ compatibility

/// The map under `key` in a save's generic map.
fn map_at<'a>(m: &'a mut Vec<(Value, Value)>, key: &str) -> &'a mut Vec<(Value, Value)> {
    match &mut m.iter_mut().find(|(k, _)| k.as_text() == Some(key)).unwrap_or_else(|| panic!("no `{key}`")).1 {
        Value::Map(m) => m,
        other => panic!("`{key}` is not a map: {other:?}"),
    }
}

/// A named save of `w` with its weather's `spell` entry taken out: a save from before the
/// spell machine, by field name.
fn named_without_spell(w: &World) -> Vec<u8> {
    let mut env = match rmp_serde::from_slice::<Value>(&w.save()).expect("a named save reads as MessagePack") {
        Value::Map(m) => m,
        other => panic!("the envelope is not a map: {other:?}"),
    };
    let weather = map_at(map_at(&mut env, "world"), "weather");
    let before = weather.len();
    weather.retain(|(k, _)| k.as_text() != Some("spell"));
    assert_eq!(weather.len() + 1, before, "fixture: the weather had one `spell` entry");
    crate::statecodec::encode(&Value::Map(env))
}

/// **A save from before the spell machine loads and steps into spells.** A world at tick
/// 50,000 with a commanded shower falling (a minute long at most, no stop humidity), saved in
/// the schema-29 form and in the named form with no `spell` entry. Each loads with the machine
/// at its start, steps without a panic, lets the shower run out within its minute, and starts
/// its first spell after a fair stretch drawn from the load: 6-36 game hours on (8-minute day),
/// not at once and not as if the stretch began at tick 0. The books close throughout.
#[test]
fn a_save_from_before_spells_loads_and_steps_into_spells() {
    let mut c = climate();
    c.shower.longest_min = 1.0;
    c.shower.stop_rh = 0.0;
    let mut w = sky_world(c, 8.0, 50.0, 1e-7, SEED);
    w.tick = 50_000;
    assert!(w.force_rain(RainMode::Shower), "fixture: the shower starts");
    let h = hour(8.0);
    for (form, bytes) in [
        ("a schema-29 save", crate::snapshot::v29::encode_for_tests(&w)),
        ("a named save without `spell`", named_without_spell(&w)),
    ] {
        let mut back = World::load(&bytes).unwrap_or_else(|e| panic!("{form}: {e:#}"));
        assert_eq!(*back.weather().spell(), Spell::default(), "{form}: the machine starts afresh");
        assert_eq!(back.weather().event().map(|e| e.cause), Some(Cause::Commanded), "{form}: the shower falls on");
        let loaded = back.tick;
        let mut spell_start = None;
        while spell_start.is_none() && back.tick < loaded + 40 * h {
            back.step_with(1);
            match back.weather().event() {
                Some(e) if e.cause == Cause::Spell => spell_start = Some(e.start_tick),
                Some(e) => assert!(back.tick - e.start_tick <= 1200 + 1, "{form}: the shower outlived its minute"),
                None => {}
            }
        }
        let start = spell_start.unwrap_or_else(|| panic!("{form}: no spell within 40 game hours of the load"));
        let after = (start - loaded) as f64 / h as f64;
        assert!((6.0 - 1e-3..=36.0 + 1e-3).contains(&after), "{form}: the first spell {after} game hours after the load");
        assert!(back.view().total_residual().abs() < 1e-9, "{form}: residual {}", back.view().total_residual());
    }
}

/// **`spells = false` brings back the hazard-driven events.** The spell machine off and only
/// the downpour's hazard on (360 an hour at any moisture, drawn every 10 s, no dry gap, half a
/// minute long at most): within 3,000 ticks several natural downpours start, each ends within
/// its half minute, no spell ever runs, and the machine never draws.
#[test]
fn with_spells_off_the_hazards_start_natural_rain_again() {
    let mut c = climate();
    c.spells = false;
    c.rain_draw_s = 10.0;
    c.dry_gap_min_s = 0.0;
    c.dry_gap_max_s = 0.0;
    c.downpour.lambda_max_per_h = 360.0;
    c.downpour.rh50 = 0.0;
    c.downpour.width = 0.01;
    c.downpour.stop_rh = 0.0;
    c.downpour.longest_min = 0.5;
    let mut w = sky_world(c, 8.0, 50.0, 1e-7, SEED);
    let mut natural = 0;
    for _ in 0..3000 {
        let was = w.weather().event().copied();
        w.step_with(1);
        let now = w.weather().event().copied();
        assert!(now.is_none_or(|e| e.cause != Cause::Spell), "a spell ran with spells off");
        if let Some(e) = now {
            if was.is_none_or(|p| p.start_tick != e.start_tick) {
                assert_eq!((e.cause, e.mode), (Cause::Natural, RainMode::Downpour));
                natural += 1;
            }
            assert!(w.tick - e.start_tick <= 600 + 1, "a downpour outlived its half minute");
        }
    }
    assert!(natural >= 3, "{natural} natural downpours in 3,000 ticks");
    assert_eq!(w.weather().spell().drawn, 0, "the machine drew with spells off");
    assert!(w.ledger.rain_in > 0.0);
}
