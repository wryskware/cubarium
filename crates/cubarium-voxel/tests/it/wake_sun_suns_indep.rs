//! **WAKE-SUN-TESTS (independent pass): the two suns** (Wrysk 2026-12-07,
//! `design/weather-and-year.md`, "The seasons are real":
//! "Animals wake and sleep by the drawn sun"). `World::drawn_sun` is the sun in the sky the
//! animals keep their hours by; `World::life_daylight` (the world's own sun) is the amount
//! plants and drying live by. The requirement's relations, checked through the public API:
//!
//! - the drawn sun is the **whole season whatever the life effect**, while the life sun takes
//!   the life effect's share of it (0: today's, 1: the season's);
//! - at a life effect of 1 the two are **one sun** on a stepped world, tick by tick (no
//!   double counting of the season, no tick of lag between them);
//! - with a **local** day clock, or the clock **off**, there is no season and both are today's.
//!
//! Hand-worked fixture: a cyclic day lit half its length (today's sun rises at day phase 0.25
//! and sets at 0.75) under a tilt season of ±0.1 of a day, no distance season. At tilt
//! midsummer (year phase 0) the season's day is 0.6 long, so its sun sets at 0.5 + 0.3 = 0.8;
//! at midwinter (year phase 0.5) it is 0.4 long and sets at 0.7. A life effect of 0.5 sees
//! half the swing: a midsummer day 0.55 long, setting at 0.775.

use cubarium_voxel::weather::{DayClock, DayMode, Look, Year};
use cubarium_voxel::year::YearSky;
use cubarium_voxel::{Config as VoxelConfig, World};

/// One day of the fixture's 2-minute cycle, in ticks.
const DAY_TICKS: u64 = 2 * 60 * cubarium_voxel::TICK_HZ as u64;

fn year(life_effect: f64) -> YearSky {
    YearSky {
        tilt_strength: 1.0,
        tilt_daylight_swing: 0.1,
        tilt_noon_swing_deg: 10.0,
        distance_strength: 0.0,
        eccentricity: 0.0,
        precession: 0.0,
        life_effect,
        distance_light_effect: 0.0,
        distance_heat_effect: 0.0,
    }
}

/// An empty small world with clock `day` and the tilt season at `life_effect`, held at year
/// phase `year_phase`.
fn world(day: DayClock, life_effect: f64, year_phase: f64) -> World {
    let mut w = World::empty(VoxelConfig { width: 8, height: 4, depth: 4, voxel_m: 0.25, seed: 9, day, year: year(life_effect), ..VoxelConfig::default() });
    w.hold_year(Some(Year { number: 0, phase: year_phase }));
    w
}

fn cycle() -> DayClock {
    DayClock { mode: DayMode::Cycle, length_min: 2.0, daylight: 0.5, noon_elevation_deg: 60.0, twilight_deg: 6.0, ..DayClock::default() }
}

/// A cyclic world placed at day phase `phase` and stepped `ticks` ticks.
fn stepped(life_effect: f64, year_phase: f64, phase: f64, ticks: u64) -> World {
    let mut w = world(cycle(), life_effect, year_phase);
    w.set_loaded_cycle(120.0, Some(phase)).expect("a cyclic clock");
    for _ in 0..ticks {
        w.step_with(1);
    }
    w
}

/// **The drawn sun is the whole season whatever the life effect; the life sun takes its
/// share.** At midsummer and midwinter, life effects 0, 0.5 and 1: the drawn sunset is the
/// season's (0.8 / 0.7) every time, the life sunset today's, half way, or the season's.
#[test]
fn the_drawn_sun_is_the_whole_season_whatever_the_life_effect() {
    for (year_phase, season_set) in [(0.0, 0.8), (0.5, 0.7)] {
        for (life_effect, life_set) in [(0.0, 0.75), (0.5, 0.5 * (0.75 + season_set)), (1.0, season_set)] {
            let w = stepped(life_effect, year_phase, 0.3, 3);
            let (drawn, life) = (w.drawn_sun(), w.weather().sun());
            let at = format!("year phase {year_phase}, life effect {life_effect}");
            assert!((drawn.set - season_set).abs() < 1e-9, "{at}: the drawn sun sets at {}, not the season's {season_set}", drawn.set);
            assert!((life.set - life_set).abs() < 1e-9, "{at}: the life sun sets at {}, not {life_set}", life.set);
            assert!((drawn.rise - (1.0 - season_set)).abs() < 1e-9, "{at}: the drawn sunrise mirrors its sunset about noon: {}", drawn.rise);
        }
    }
}

/// **At a life effect of 1 the two suns are one, tick by tick, on a stepped world.** Over one
/// whole day from just before noon, at midsummer and midwinter: the drawn sun's phase,
/// sunset and daylight are the life sun's every tick (the season is not applied twice, and the
/// drawn sun is not a tick ahead of or behind the sun the tick set), and `drawn_daylight`
/// equals `life_daylight`. Not vacuous: the day crosses both twilights, where a tick's lag
/// moves the daylight by far more than the tolerance, and the common sunset is the season's.
#[test]
fn at_life_effect_one_the_drawn_and_life_suns_agree_every_tick() {
    for (year_phase, season_set) in [(0.0, 0.8), (0.5, 0.7)] {
        let mut w = stepped(1.0, year_phase, 0.45, 1);
        let mut twilight_ticks = 0;
        for t in 0..DAY_TICKS {
            w.step_with(1);
            let (drawn, life) = (w.drawn_sun(), w.weather().sun());
            let at = format!("year phase {year_phase}, tick {t}");
            assert!((drawn.phase - life.phase).abs() < 1e-12, "{at}: phases {} vs {}", drawn.phase, life.phase);
            assert!((drawn.set - season_set).abs() < 1e-9 && (life.set - season_set).abs() < 1e-9, "{at}: sunsets {} vs {}", drawn.set, life.set);
            assert!((drawn.daylight - life.daylight).abs() < 1e-9, "{at}: daylight {} vs {}", drawn.daylight, life.daylight);
            assert!((w.drawn_daylight() - w.life_daylight()).abs() < 1e-9, "{at}: drawn_daylight vs life_daylight");
            if drawn.daylight > 0.01 && drawn.daylight < 0.99 {
                twilight_ticks += 1;
            }
        }
        // A day crosses dawn and dusk: each twilight spans tens of ticks on this clock.
        assert!(twilight_ticks >= 20, "year phase {year_phase}: only {twilight_ticks} twilight ticks");
    }
}

/// **A local clock and a clock that is off have no season: both suns are today's.** A local
/// clock (fixed wall clock and place) under the tilt season held at midsummer, life effect 0:
/// the drawn sun is the world's own sun, field for field, while the same settings on a cyclic
/// clock draw a different sunset (so the season was there to wrongly apply). With the clock
/// off, even drawn as night, both daylights are 1 (the readers take noon).
#[test]
fn with_a_local_or_off_clock_both_suns_are_todays() {
    let local = DayClock { mode: DayMode::Local, latitude: Some(45.0), longitude: Some(0.0), ..cycle() };
    let mut w = world(local, 0.0, 0.0);
    w.set_wall_clock(Some(1_750_000_000.0));
    for _ in 0..3 {
        w.step_with(1);
    }
    assert_eq!(w.drawn_sun(), w.weather().sun(), "local clock: the drawn sun is today's");
    assert_eq!(w.drawn_daylight(), w.life_daylight(), "local clock: one daylight");
    let cyclic = stepped(0.0, 0.0, 0.3, 3);
    assert!((cyclic.drawn_sun().set - cyclic.weather().sun().set).abs() > 0.01, "fixture: on a cyclic clock the season moves the drawn sunset");

    for look in [Look::Day, Look::Night] {
        let mut off = world(DayClock { mode: DayMode::Off, look, ..cycle() }, 0.0, 0.0);
        for _ in 0..3 {
            off.step_with(1);
        }
        assert_eq!(off.drawn_daylight(), 1.0, "clock off, look {look:?}: drawn daylight");
        assert_eq!(off.life_daylight(), 1.0, "clock off, look {look:?}: life daylight");
    }
}
