//! YEAR-SUN, the independent test pass: the requirements of the year's two sun cycles,
//! checked through `YearSky`, `suns` and real stepped worlds. Every expectation is worked
//! from the requirement or by hand from orbital arithmetic (perihelion `1 - e`, aphelion
//! `1 + e` of the mean distance; size as `1 / r`, light as `1 / r^2`), never from output.
//! Settings are explicit small values; the shipped defaults are not pinned.

use crate::weather::{DayClock, DayMode, Year};
use crate::year::{suns, YearSky};
use crate::{Config, World, DT};

const TAU: f64 = core::f64::consts::TAU;

fn day(daylight: f64, noon_deg: f64) -> DayClock {
    DayClock { daylight, noon_elevation_deg: noon_deg, ..DayClock::default() }
}

#[allow(clippy::too_many_arguments)]
fn sky(tilt: f64, swing: f64, noon_swing: f64, distance: f64, ecc: f64, precession: f64, life: f64) -> YearSky {
    YearSky {
        tilt_strength: tilt,
        tilt_daylight_swing: swing,
        tilt_noon_swing_deg: noon_swing,
        distance_strength: distance,
        eccentricity: ecc,
        precession,
        life_effect: life,
        distance_light_effect: 0.0,
        distance_heat_effect: 0.0,
    }
}

/// The circular distance between two phases in `[0, 1)`.
fn circ(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(1.0);
    d.min(1.0 - d)
}

/// A one-minute day and a one-day year: 1,200 ticks a year at 20 Hz, so a whole great
/// year steps or sweeps in a few thousand ticks.
const TICKS_PER_YEAR: u64 = 1_200;

fn config(year: YearSky) -> Config {
    let mut c = Config { width: 8, height: 8, depth: 8, year, ..Config::default() };
    c.day.length_min = 1.0;
    c.day.daylight = 0.6;
    c.day.noon_elevation_deg = 55.0;
    c.climate.bio_year_days = 1.0;
    assert_eq!((c.climate.bio_year_days * c.day.length_min * 60.0 / DT).round() as u64, TICKS_PER_YEAR);
    c
}

// ----------------------------------------------------------- 1: two independent cycles

/// Requirement 1: a cycle's strength reaches only its own quantities. Turning the distance
/// cycle off must not touch day length or noon height, and turning the tilt cycle off must
/// not touch size or light (a defect: one strength scaling both, or the distance phase
/// feeding the tilt term).
#[test]
fn each_cycles_strength_leaves_the_other_cycles_quantities_untouched() {
    let d = day(0.55, 50.0);
    let both = sky(1.3, 0.1, 15.0, 1.7, 0.2, 0.3, 0.0);
    let tilt_only = YearSky { distance_strength: 0.0, ..both };
    let distance_only = YearSky { tilt_strength: 0.0, ..both };
    let mut tilt_moved = false;
    let mut size_moved = false;
    for i in 0..400 {
        let t = -2.0 + f64::from(i) * 0.0173;
        let (b, ti, di) = (both.season_at(&d, t), tilt_only.season_at(&d, t), distance_only.season_at(&d, t));
        assert_eq!((b.daylight, b.noon_elevation_deg), (ti.daylight, ti.noon_elevation_deg), "tilt quantities at {t}");
        assert_eq!((b.size, b.brightness), (di.size, di.brightness), "distance quantities at {t}");
        assert_eq!((ti.size, ti.brightness), (1.0, 1.0), "distance off at {t}");
        assert_eq!((di.daylight, di.noon_elevation_deg), (d.daylight, d.noon_elevation_deg), "tilt off at {t}");
        tilt_moved |= (b.daylight - d.daylight).abs() > 0.05;
        size_moved |= (b.size - 1.0).abs() > 0.05;
    }
    // Both cycles are really on in `both`, so the equalities above are not vacuous.
    assert!(tilt_moved && size_moved);
}

/// Requirements 1 and 2 at the day clock's range edges (`day.daylight` 0.05..=0.95,
/// `day.noon_elevation_deg` in (0, 90]): with both strengths 0 the season is the clock's own
/// day, so the drawn day is today's even for a clock at the edge of its range.
#[test]
fn with_both_strengths_zero_a_day_clock_at_its_range_edges_stays_todays() {
    let y = sky(0.0, 0.45, 60.0, 0.0, 0.45, 0.5, 0.0);
    for (daylight, noon) in [(0.05, 0.5), (0.95, 0.5), (0.05, 90.0), (0.95, 90.0), (0.6, 0.2)] {
        let d = day(daylight, noon);
        for i in 0..50 {
            let t = f64::from(i) * 0.071;
            let s = y.season_at(&d, t);
            assert_eq!(
                (s.daylight, s.noon_elevation_deg, s.size, s.brightness),
                (daylight, noon, 1.0, 1.0),
                "clock daylight {daylight}, noon {noon}, at {t}"
            );
            for phase in [0.1, 0.3, 0.5, 0.8] {
                let today = crate::weather::Sun::at(&d, phase, 0.5 - daylight / 2.0, 0.5 + daylight / 2.0);
                assert_eq!(s.sun_at_phase(&d, phase), today, "clock daylight {daylight}, noon {noon}, phase {phase}");
            }
        }
    }
}

// ------------------------------------------------------------- 3: the distance cycle

/// Requirement 3, for eccentricities across the range (the top one is distance strength 2
/// times eccentricity 0.45 = 0.9): light is size squared up to one constant over the whole
/// orbit; the sun is largest at the orbit's start and smallest half an orbit on, shrinking
/// monotonically between; and nearest over farthest is the orbit's `(1 + e) / (1 - e)`
/// for size and its square for light (hand values: e 0.9 gives 19 and 361). SEASONS-YEAR:
/// the orbit takes `1 / (1 - precession)` years, so the sweep runs over the orbit's years.
#[test]
fn light_goes_as_size_squared_and_the_near_and_far_points_are_half_a_year_apart() {
    let d = day(0.6, 55.0);
    for (strength, ecc) in [(0.25, 0.2), (1.0, 0.2), (1.0, 0.45), (2.0, 0.45)] {
        let e = strength * ecc;
        let y = sky(1.0, 0.1, 10.0, strength, ecc, 0.3, 0.0);
        let n = 2_000;
        let orbit = 1.0 / (1.0 - 0.3);
        let at = |i: i32| y.season_at(&d, orbit * (3.0 + f64::from(i) / f64::from(n)));
        let k = at(0).brightness / (at(0).size * at(0).size);
        for i in 0..n {
            let s = at(i);
            assert!(s.size.is_finite() && s.brightness.is_finite() && s.size > 0.0);
            let ratio = s.brightness / (s.size * s.size);
            assert!((ratio / k - 1.0).abs() < 1e-9, "e {e}: light/size^2 {ratio} against {k} at step {i}");
            let next = at(i + 1).size;
            if i < n / 2 {
                assert!(next < s.size, "e {e}: the sun must shrink from nearest to farthest (step {i})");
            } else {
                assert!(next > s.size, "e {e}: the sun must swell from farthest back to nearest (step {i})");
            }
        }
        let (near, far) = (at(0), at(n / 2));
        let want = (1.0 + e) / (1.0 - e);
        assert!((near.size / far.size / want - 1.0).abs() < 1e-9, "e {e}: size ratio {}", near.size / far.size);
        assert!((near.brightness / far.brightness / (want * want) - 1.0).abs() < 1e-9, "e {e}");
    }
    // The hand value at the range's top.
    let top = sky(0.0, 0.0, 0.0, 2.0, 0.45, 0.0, 0.0);
    let (near, far) = (top.season_at(&d, 0.0), top.season_at(&d, 0.5));
    assert!((near.size / far.size - 19.0).abs() < 1e-9 && (near.brightness / far.brightness - 361.0).abs() < 1e-6);
}

// ---------------------------------------------------------------- 4: the precession

/// Requirement 4 through the real clock (ticks to the year to the season): the same
/// calendar moment in successive years has the same tilt season and a different orbit point,
/// and the pattern comes back after the great year (1 / precession years) and not before.
/// With precession 0 the same moment keeps its orbit point even a thousand years on.
/// SEASONS-YEAR (Wrysk 2026-12-07, "we can do seasons year"): the counted year is the tilt
/// season's, the orbit drifts through it (it was the other way round).
#[test]
fn the_same_calendar_moment_changes_tilt_season_each_year_until_the_great_year() {
    for (p, great) in [(0.25, 4u64), (0.2, 5), (0.5, 2)] {
        let c = config(sky(1.0, 0.1, 15.0, 1.0, 0.2, p, 0.0));
        let season = |year: u64, at: u64| suns(&c, year * TICKS_PER_YEAR + at, None, None).season.unwrap();
        for at in [0, 300, 911] {
            let first = season(0, at);
            for n in 1..great {
                let s = season(n, at);
                assert!(circ(s.tilt_phase, first.tilt_phase) < 1e-9, "p {p}: the tilt season is the calendar");
                assert!((s.daylight - first.daylight).abs() < 1e-9, "p {p}: the same day of the year has the same day length");
                // Hand value: each year slips the orbit by p, so n years by n p.
                let slip = circ(s.distance_phase, first.distance_phase);
                assert!((slip - circ(n as f64 * p, 0.0)).abs() < 1e-9, "p {p}, year {n}: slip {slip}");
                assert!(slip > 0.1, "p {p}: year {n} repeats year 0's orbit point before the great year");
            }
            for n in [great, 2 * great, 7 * great] {
                let s = season(n, at);
                assert!(circ(s.distance_phase, first.distance_phase) < 1e-9, "p {p}: year {n} is not year 0 again");
                assert!((s.daylight - first.daylight).abs() < 1e-9 && (s.size - first.size).abs() < 1e-9);
            }
        }
    }
    let c = config(sky(1.0, 0.1, 15.0, 1.0, 0.2, 0.0, 0.0));
    for at in [0, 450, 1_100] {
        let first = suns(&c, at, None, None).season.unwrap();
        for n in [1u64, 2, 3, 37, 1_000] {
            let s = suns(&c, n * TICKS_PER_YEAR + at, None, None).season.unwrap();
            assert!(circ(s.tilt_phase, first.tilt_phase) < 1e-9, "no precession, year {n}");
            assert!(circ(s.distance_phase, first.distance_phase) < 1e-9, "no precession, year {n}");
            assert!((s.daylight - first.daylight).abs() < 1e-9 && (s.noon_elevation_deg - first.noon_elevation_deg).abs() < 1e-9);
        }
    }
}

// --------------------------------------------------------------- 7: continuity, bounds

/// Requirement 7, continuity: sweeping every tick through more than a great year (so
/// across five year wraps and the great year's wrap), no quantity changes by more than its
/// cycle's steepest slope allows over one tick. The slopes, by hand: a tilt term
/// `A cos(2 pi tau)` with `tau` running `c` cycles a year moves at most `2 pi A c` a year
/// (clamping only slows it); with `r = 1 - e cos(2 pi d)` and `d` running `c'` cycles a
/// year, `ln r` moves at most `2 pi e c' / (1 - e)` a year, so `ln size` (size ~ 1/r) does
/// too and `ln light` twice that.
/// A wrap that restarts a phase jumps by a sizeable share of the swing, hundreds of times
/// these per-tick bounds. SEASONS-YEAR: the tilt now runs one cycle a year and the orbit
/// `1 - p`, so the bounds are `2 pi A` and `2 pi e (1 - p) / (1 - e)` a year.
#[test]
fn day_length_noon_size_and_light_have_no_jump_through_a_great_year() {
    for p in [0.2, 0.3] {
        let y = sky(1.5, 0.2, 25.0, 1.5, 0.3, p, 0.0);
        let c = config(y);
        let dt_years = 1.0 / TICKS_PER_YEAR as f64;
        let e = 0.45;
        let slack = 1.0 + 1e-6;
        let max_daylight = TAU * 1.5 * 0.2 * dt_years * slack + 1e-12;
        let max_noon = TAU * 1.5 * 25.0 * dt_years * slack + 1e-9;
        let max_ln_size = TAU * e * (1.0 - p) / (1.0 - e) * dt_years * slack + 1e-12;
        let great = (1.0 / p).ceil() as u64 + 1;
        let mut last = suns(&c, 0, None, None).season.unwrap();
        for tick in 1..=great * TICKS_PER_YEAR {
            let s = suns(&c, tick, None, None).season.unwrap();
            assert!((s.daylight - last.daylight).abs() <= max_daylight, "p {p}: day length jumps at tick {tick}");
            assert!((s.noon_elevation_deg - last.noon_elevation_deg).abs() <= max_noon, "p {p}: noon jumps at tick {tick}");
            assert!((s.size / last.size).ln().abs() <= max_ln_size, "p {p}: size jumps at tick {tick}");
            assert!((s.brightness / last.brightness).ln().abs() <= 2.0 * max_ln_size, "p {p}: light jumps at tick {tick}");
            last = s;
        }
    }
}

/// Requirement 7, bounds: at the extremes of every `[world.year]` range and of the day
/// clock's own, at moments through a great year, the day length stays inside the clamps
/// (0.05..=0.95 of a day), the noon height in (0, 90] degrees, the sun is above the horizon
/// at noon, and size and light are finite and positive.
#[test]
fn at_every_range_extreme_the_noon_sun_is_up_and_the_day_length_inside_the_clamps() {
    let mut combos = 0;
    for daylight in [0.05, 0.95] {
        for noon in [0.01, 90.0] {
            let d = day(daylight, noon);
            for tilt in [0.0, 2.0] {
                for swing in [0.0, 0.45] {
                    for noon_swing in [0.0, 60.0] {
                        for (distance, ecc) in [(0.0, 0.45), (2.0, 0.0), (2.0, 0.45)] {
                            for p in [0.0, 0.5] {
                                let y = sky(tilt, swing, noon_swing, distance, ecc, p, 1.0);
                                combos += 1;
                                for i in 0..120 {
                                    let t = f64::from(i) * 0.0217;
                                    let s = y.season_at(&d, t);
                                    let at = format!("{y:?} on {daylight}/{noon} at {t}");
                                    assert!((0.05..=0.95).contains(&s.daylight), "day length {} at {at}", s.daylight);
                                    assert!(s.noon_elevation_deg > 0.0 && s.noon_elevation_deg <= 90.0, "noon {} at {at}", s.noon_elevation_deg);
                                    let noon_sun = s.sun_at_phase(&d, 0.5);
                                    assert!(noon_sun.elevation > 0.0, "the noon sun is below the horizon at {at}");
                                    assert!(s.size.is_finite() && s.size > 0.0 && s.brightness.is_finite() && s.brightness > 0.0, "{at}");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(combos, 2 * 2 * 2 * 2 * 2 * 3 * 2);
}

// ------------------------------------------------- 2, 5: what life reads, stepped worlds

/// What every simulation reader of the sun reads.
fn readers(w: &World) -> (crate::weather::Sun, f64, f64, Option<f64>, f64, f64, f64) {
    (w.weather().sun(), w.life_daylight(), w.plant_night_scale(), w.life_to_dawn_s(), w.life_temperature_c(),
        w.day_phase(), w.weather().temperature_c())
}

/// Requirements 2 and 5 on REAL stepped worlds through more than a whole year (1,300 ticks
/// of a 1,200-tick year, across its wrap): at life effect 0 a world with both cycles strong
/// reads exactly what a world with both strengths 0 reads at every tick, its sun is the day
/// clock's own, and once the settings are made equal the two whole saved worlds are the same
/// bytes (no reader the tuple misses diverged). Meanwhile the drawn sun does differ, and the
/// strengths-0 world draws today's sun (requirement 2, drawn).
#[test]
fn at_life_effect_zero_a_stepped_world_lives_exactly_todays_day_while_the_drawn_sun_moves() {
    let mut seasonal = World::empty(config(sky(1.5, 0.2, 25.0, 1.5, 0.3, 0.2, 0.0)));
    let mut flat = World::empty(config(sky(0.0, 0.2, 25.0, 0.0, 0.3, 0.2, 0.0)));
    let day = seasonal.config().day;
    let mut drawn_differs = 0;
    for _ in 0..1_300 {
        let before = seasonal.tick();
        seasonal.step_with(1);
        flat.step_with(1);
        assert_eq!(readers(&seasonal), readers(&flat), "after tick {before}");
        assert_eq!(seasonal.weather().sun(), day.sun(before, None), "the life sun at tick {before} is not the clock's");
        let (a, b) = (seasonal.view().weather, flat.view().weather);
        // The strengths-0 world draws today's sun.
        let today = day.sun(flat.tick(), None);
        assert_eq!((b.sun_elevation, b.daylight), (today.elevation as f32, today.daylight as f32), "tick {}", flat.tick());
        assert_eq!((b.sun_size, b.sun_brightness, b.noon_elevation), (1.0, 1.0, day.noon_elevation_deg.to_radians() as f32));
        if a.sun_size != b.sun_size && a.noon_elevation != b.noon_elevation && a.sun_elevation != b.sun_elevation {
            drawn_differs += 1;
        }
    }
    assert!(seasonal.year().unwrap().number >= 1, "the stretch crossed the year's wrap");
    assert!(drawn_differs > 1_000, "the drawn sun differed on only {drawn_differs} of 1,300 ticks");
    seasonal.config.year = flat.config.year;
    assert!(seasonal.save() == flat.save(), "the whole stepped worlds diverged at life effect 0");
}

/// Requirement 5, the other end: at life effect 1 the sun life reads on a stepped world is
/// the drawn season's sun, which here differs from today's.
#[test]
fn at_life_effect_one_a_stepped_world_lives_by_the_drawn_season() {
    let mut w = World::empty(config(sky(1.5, 0.2, 25.0, 1.5, 0.3, 0.2, 1.0)));
    let mut differs_from_today = 0;
    for _ in 0..700 {
        let before = w.tick();
        w.step_with(1);
        let drawn = suns(w.config(), before, None, None).drawn;
        let life = w.weather().sun();
        assert!((life.elevation - drawn.elevation).abs() < 1e-9 && (life.daylight - drawn.daylight).abs() < 1e-9, "tick {before}");
        assert!((life.rise - drawn.rise).abs() < 1e-9 && (life.set - drawn.set).abs() < 1e-9, "tick {before}");
        let today = w.config().day.sun(before, None);
        if (life.set - life.rise - (today.set - today.rise)).abs() > 0.01 {
            differs_from_today += 1;
        }
    }
    assert!(differs_from_today > 300, "life's day length differed from today's on only {differs_from_today} ticks");
}

// ---------------------------------------------------------------- 6: other clocks

/// Requirement 6: only the `cycle` clock has seasons. A `local` clock (fixed wall time) and
/// an `off` clock with both cycles at full strength and life effect 1 keep today's sun,
/// drawn and lived, with today's size, light and noon height in the view.
#[test]
fn the_local_and_off_clocks_have_no_season() {
    let strong = sky(2.0, 0.3, 40.0, 2.0, 0.4, 0.3, 1.0);
    let wall = 1_780_000_000.0; // a fixed date (mid-2026), so the local sun is reproducible
    for mode in [DayMode::Local, DayMode::Off] {
        let mut c = config(strong);
        c.day.mode = mode;
        c.day.latitude = Some(48.0);
        c.day.longitude = Some(11.0);
        let mut w = World::empty(c.clone());
        w.set_wall_clock(Some(wall));
        for tick in [0, 333, 600, 1_250, 4_321] {
            let s = suns(&c, tick, Some(wall), None);
            let today = c.day.sun(tick, Some(wall));
            assert_eq!((s.life, s.drawn), (today, today), "{mode:?} at {tick}");
            assert!(s.season.is_none() && s.life_season.is_none(), "{mode:?} at {tick}");
        }
        for _ in 0..30 {
            w.step_with(1);
        }
        assert_eq!(w.weather().sun(), c.day.sun(w.tick() - 1, Some(wall)), "{mode:?}");
        assert!(w.season().is_none(), "{mode:?}");
        let v = w.view().weather;
        assert_eq!((v.sun_size, v.sun_brightness, v.noon_elevation), (1.0, 1.0, c.day.noon_elevation_deg.to_radians() as f32), "{mode:?}");
    }
}

// --------------------------------------------------------------------- 8: the save

/// Requirement 8: a world saved mid-year and loaded continues the clock's season (the
/// capture's hold is dropped), its bytes are the same as an identical world that was never
/// held, and stepping on, the loaded world's season and life follow the never-held twin's.
#[test]
fn a_world_saved_mid_year_continues_its_season_and_the_hold_is_not_saved() {
    let c = config(sky(1.5, 0.2, 25.0, 1.5, 0.3, 0.2, 0.0));
    let mut held = World::empty(c.clone());
    let mut twin = World::empty(c);
    for _ in 0..1_500 {
        held.step_with(1);
        twin.step_with(1);
    }
    // 1,500 ticks: year 1, a quarter through.
    assert_eq!(twin.year().unwrap().number, 1);
    let clock_season = twin.season().unwrap();
    // Year 3.4 puts the orbit at 0.72 of its round (t (1 - precession)) against the clock's
    // 0.0 (nearest), so the hold's sun is visibly smaller.
    held.hold_year(Some(Year { number: 3, phase: 0.4 }));
    let held_season = held.season().unwrap();
    assert!((held_season.size - clock_season.size).abs() > 0.05, "the hold must move the season for this test to mean anything");
    let bytes = held.save();
    // `hold_year` re-reads the sun at the current tick; the twin does the same with no hold,
    // so the only difference left between them would be the hold itself.
    twin.hold_year(None);
    assert!(bytes == twin.save(), "the hold reached the save");
    let mut loaded = World::load(&bytes).unwrap();
    assert_eq!(loaded.season(), Some(clock_season), "the loaded world is not in the clock's season");
    for _ in 0..200 {
        loaded.step_with(1);
        twin.step_with(1);
        assert_eq!(loaded.season(), twin.season());
        assert_eq!(readers(&loaded), readers(&twin));
    }
}

// ------------------------------------------------------------------ 10: the settings

fn world_table(year: &str) -> toml::Table {
    format!("width = 8\nheight = 8\ndepth = 8\n[year]\n{year}\n").parse().unwrap()
}

/// Requirement 10: `[world.year]` read from TOML lands in the config and survives a save;
/// each key out of its range is refused naming that key; an unknown key is refused naming it.
#[test]
fn year_settings_load_from_toml_and_out_of_range_keys_are_refused_by_name() {
    let c = crate::world_config_from_table(world_table(
        "tilt_strength = 0.4\ntilt_daylight_swing = 0.07\ntilt_noon_swing_deg = 9.0\ndistance_strength = 0.6\n\
         eccentricity = 0.15\nprecession = 0.1\nlife_effect = 0.3\ndistance_light_effect = 0.4\ndistance_heat_effect = 0.2",
    ))
    .unwrap();
    assert_eq!(c.year, YearSky { distance_light_effect: 0.4, distance_heat_effect: 0.2, ..sky(0.4, 0.07, 9.0, 0.6, 0.15, 0.1, 0.3) });
    c.validate().unwrap();
    assert_eq!(World::load(&World::empty(c.clone()).save()).unwrap().config().year, c.year);

    for (key, bad) in [
        ("tilt_strength", "2.5"),
        ("tilt_daylight_swing", "0.5"),
        ("tilt_noon_swing_deg", "61.0"),
        ("distance_strength", "-0.1"),
        ("eccentricity", "0.46"),
        ("precession", "0.51"),
        ("life_effect", "1.01"),
        ("distance_light_effect", "1.01"),
        ("distance_heat_effect", "-0.01"),
    ] {
        let c = crate::world_config_from_table(world_table(&format!("{key} = {bad}"))).unwrap();
        let err = c.validate().expect_err(key).to_string();
        assert!(err.contains(&format!("year.{key}")), "{key} = {bad} refused without naming it: {err}");
    }
    let err = crate::world_config_from_table(world_table("orbit_speed = 1.0")).unwrap_err();
    assert!(err.contains("orbit_speed"), "an unknown key refused without naming it: {err}");
}
