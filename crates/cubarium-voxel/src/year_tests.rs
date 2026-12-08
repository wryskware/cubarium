//! YEAR-SUN's mechanism tests: the two cycles, their strengths, the precession, and the
//! split between the drawn sun and the sun life sees. Expectations are hand-worked from the
//! model in `year.rs`'s header, with explicit settings (never the tuned defaults).

use super::*;
use crate::weather::{DayClock, Year};
use crate::{Config, DT, World};

fn day() -> DayClock {
    DayClock { daylight: 0.6, noon_elevation_deg: 60.0, ..DayClock::default() }
}

fn sky(tilt: f64, distance: f64, precession: f64) -> YearSky {
    YearSky {
        tilt_strength: tilt,
        tilt_daylight_swing: 0.1,
        tilt_noon_swing_deg: 15.0,
        distance_strength: distance,
        eccentricity: 0.2,
        precession,
        life_effect: 0.0,
        distance_light_effect: 0.0,
        distance_heat_effect: 0.0,
    }
}

/// Moments spread over several years, before year 0 too.
fn moments() -> impl Iterator<Item = f64> {
    (0..300).map(|i| -1.3 + f64::from(i) * 0.0311)
}

#[test]
fn with_both_strengths_zero_every_moment_is_todays_day() {
    let d = day();
    let y = sky(0.0, 0.0, 0.2);
    for t in moments() {
        let s = y.season_at(&d, t);
        assert_eq!((s.daylight, s.noon_elevation_deg, s.size, s.brightness), (d.daylight, d.noon_elevation_deg, 1.0, 1.0), "at {t}");
        for tick in [0, 1_000, 77_777, 140_000] {
            assert_eq!(s.sun(&d, tick), d.sun(tick, None), "at {t}, tick {tick}");
        }
    }
}

#[test]
fn tilt_alone_moves_day_length_and_noon_height_and_not_size_or_brightness() {
    let d = day();
    let y = sky(1.0, 0.0, 0.0);
    // Tilt midsummer at the year's start, midwinter half a year on (no precession).
    let summer = y.season_at(&d, 0.0);
    let winter = y.season_at(&d, 0.5);
    assert!((summer.daylight - 0.7).abs() < 1e-12 && (winter.daylight - 0.5).abs() < 1e-12);
    assert!((summer.noon_elevation_deg - 75.0).abs() < 1e-9 && (winter.noon_elevation_deg - 45.0).abs() < 1e-9);
    for t in moments() {
        let s = y.season_at(&d, t);
        assert_eq!((s.size, s.brightness), (1.0, 1.0), "at {t}");
    }
    // Half the strength, half the swing.
    let half = YearSky { tilt_strength: 0.5, ..y }.season_at(&d, 0.0);
    assert!((half.daylight - 0.65).abs() < 1e-12);
}

#[test]
fn distance_alone_moves_size_and_brightness_and_not_day_length_or_noon_height() {
    let d = day();
    let y = sky(0.0, 1.0, 0.0);
    let near = y.season_at(&d, 0.0);
    let far = y.season_at(&d, 0.5);
    // r = 0.8 and 1.2: the size goes as 1/r and the light as 1/r², whatever the scale.
    assert!((near.size / far.size - 1.5).abs() < 1e-12);
    assert!((near.brightness / far.brightness - 2.25).abs() < 1e-12);
    assert!(near.size > 1.0 && far.size < 1.0 && near.brightness > 1.0 && far.brightness < 1.0);
    for t in moments() {
        let s = y.season_at(&d, t);
        assert_eq!((s.daylight, s.noon_elevation_deg), (d.daylight, d.noon_elevation_deg), "at {t}");
    }
}

/// The mean of `f` over `[a, a + span]`, midpoints.
fn mean(a: f64, span: f64, f: impl Fn(f64) -> f64) -> f64 {
    let n = 20_000;
    (0..n).map(|i| f(a + span * (f64::from(i) + 0.5) / f64::from(n))).sum::<f64>() / f64::from(n)
}

#[test]
fn the_years_mean_day_length_size_and_light_stay_todays() {
    let d = day();
    for start in [-0.7, 0.0, 2.35] {
        // In step: over any year.
        let y = sky(1.0, 1.0, 0.0);
        assert!((mean(start, 1.0, |t| y.season_at(&d, t).daylight) - d.daylight).abs() < 1e-9);
        assert!((mean(start, 1.0, |t| y.season_at(&d, t).noon_elevation_deg) - d.noon_elevation_deg).abs() < 1e-7);
        assert!((mean(start, 1.0, |t| y.season_at(&d, t).size) - 1.0).abs() < 1e-6);
        assert!((mean(start, 1.0, |t| y.season_at(&d, t).brightness) - 1.0).abs() < 1e-6);
        // SEASONS-YEAR: with precession the day length's cycle is still the counted year, and
        // the size's and light's is the orbit's, 1 / (1 - p) years.
        let p = sky(1.0, 1.0, 0.2);
        assert!((mean(start, 1.0, |t| p.season_at(&d, t).daylight) - d.daylight).abs() < 1e-9);
        assert!((mean(start, 1.0, |t| p.season_at(&d, t).noon_elevation_deg) - d.noon_elevation_deg).abs() < 1e-7);
        assert!((mean(start, 1.0 / 0.8, |t| p.season_at(&d, t).size) - 1.0).abs() < 1e-6);
        assert!((mean(start, 1.0 / 0.8, |t| p.season_at(&d, t).brightness) - 1.0).abs() < 1e-6);
    }
}

#[test]
fn the_precession_slips_the_tilt_season_by_its_setting_each_year_and_returns_after_the_great_year() {
    let d = day();
    let y = sky(1.0, 1.0, 0.25);
    let lag = |t: f64| {
        let s = y.season_at(&d, t);
        (s.tilt_phase - s.distance_phase).rem_euclid(1.0)
    };
    for t in [0.0, 0.3, 1.7] {
        for n in 0..8 {
            let step = (lag(t + f64::from(n) + 1.0) - lag(t + f64::from(n))).rem_euclid(1.0);
            assert!((step - 0.25).abs() < 1e-9, "year {n} from {t}: {step}");
        }
        let back = (lag(t + 4.0) - lag(t)).rem_euclid(1.0);
        assert!(back.min(1.0 - back) < 1e-9, "after the great year from {t}: {back}");
    }
    // In step, every year alike.
    let still = sky(1.0, 1.0, 0.0);
    for n in 0..5 {
        assert!((still.season_at(&d, 0.4 + f64::from(n)).daylight - still.season_at(&d, 0.4).daylight).abs() < 1e-12);
    }
}

fn world(year: YearSky) -> World {
    let mut c = Config { width: 8, height: 8, depth: 8, year, ..Config::default() };
    c.day.length_min = 20.0;
    // A 3-day year (the year is `bio_year_days` world days from tick 0, apart from the dry season).
    c.climate.bio_year_days = 3.0;
    World::empty(c)
}

/// What every simulation reader of the sun reads.
#[allow(clippy::type_complexity)]
fn readers(w: &World) -> (crate::weather::Sun, f64, f64, Option<f64>, f64, f64, f64, bool, f64, f64, f32) {
    (w.weather().sun(), w.life_daylight(), w.plant_night_scale(), w.life_to_dawn_s(), w.life_temperature_c(),
        w.day_phase(), w.weather().temperature_c(), w.in_dry_season(), w.life_light(), w.life_heat(),
        w.view().weather.life_heat)
}

#[test]
fn at_a_life_effect_of_zero_every_reader_sees_todays_sun_in_every_season() {
    let mut seasonal = world(sky(1.0, 1.0, 0.2));
    let mut flat = world(sky(0.0, 0.0, 0.2));
    let day_ticks = (20.0 * 60.0 / DT) as u64;
    let mut drawn_differs = false;
    for (k, phase) in [0.0, 0.13, 0.25, 0.5, 0.71, 0.9].into_iter().enumerate() {
        for w in [&mut seasonal, &mut flat] {
            w.hold_year(Some(Year { number: k as i64, phase }));
        }
        for i in 0..40u64 {
            let tick = i * day_ticks / 40 + k as u64;
            for w in [&mut seasonal, &mut flat] {
                w.tick = tick;
                crate::water::rain(w);
            }
            assert_eq!(readers(&seasonal), readers(&flat), "year {k} phase {phase} tick {tick}");
            let (a, b) = (seasonal.view().weather, flat.view().weather);
            drawn_differs |= a.daylight != b.daylight || a.sun_size != b.sun_size;
        }
    }
    // The two arms differ where they should: in the drawn sun.
    assert!(drawn_differs);
}

#[test]
fn at_a_life_effect_and_a_light_effect_of_one_life_sees_the_drawn_sun() {
    // SEASONS-YEAR: the life effect is the tilt season's share; the distance season's size
    // and light reach the life season through the light effect.
    let mut w = world(YearSky { life_effect: 1.0, distance_light_effect: 1.0, ..sky(1.0, 1.0, 0.2) });
    w.hold_year(Some(Year { number: 2, phase: 0.6 }));
    for tick in [100, 9_000, 20_000] {
        w.tick = tick;
        crate::water::rain(&mut w);
        let drawn = crate::year::suns(w.config(), tick, None, Some(Year { number: 2, phase: 0.6 })).drawn;
        assert_eq!(w.weather().sun(), drawn);
        assert_eq!(w.life_season(), w.season());
    }
}

#[test]
fn the_drawn_sun_is_continuous_across_the_years_wrap() {
    let mut w = world(sky(1.0, 1.0, 0.2));
    // Year 1 begins at day 3: three 20-minute days.
    let wrap = (3.0 * 20.0 * 60.0 / DT).ceil() as u64;
    let at = |w: &mut World, tick: u64| {
        w.tick = tick;
        let v = w.view().weather;
        (w.year().unwrap().number, [v.sun_size, v.sun_brightness, v.noon_elevation, v.sun_elevation, v.daylight])
    };
    let (y0, a) = at(&mut w, wrap - 2);
    let (_, b) = at(&mut w, wrap - 1);
    let (y1, c) = at(&mut w, wrap);
    assert_eq!((y0, y1), (0, 1));
    // The step over the wrap is one tick's step like the one before it, not a jump.
    for i in 0..5 {
        let (before, over) = ((b[i] - a[i]).abs(), (c[i] - b[i]).abs());
        assert!(over <= 2.0 * before + 1e-6, "quantity {i}: {before} then {over} over the wrap");
    }
}

#[test]
fn the_settings_survive_a_save_and_out_of_range_values_are_refused() {
    let year = YearSky { tilt_strength: 0.7, tilt_daylight_swing: 0.05, tilt_noon_swing_deg: 12.0, distance_strength: 1.5,
        eccentricity: 0.1, precession: 0.125, life_effect: 0.25, distance_light_effect: 0.5, distance_heat_effect: 0.75 };
    let w = world(year);
    let loaded = World::load(&w.save()).unwrap();
    assert_eq!(loaded.config().year, year);
    assert!(w.config().validate().is_ok());
    let bad = [
        YearSky { tilt_strength: -0.1, ..year },
        YearSky { tilt_daylight_swing: 0.5, ..year },
        YearSky { eccentricity: 0.6, ..year },
        YearSky { precession: 0.75, ..year },
        YearSky { life_effect: 1.5, ..year },
        YearSky { distance_light_effect: 1.2, ..year },
        YearSky { distance_heat_effect: -0.1, ..year },
        YearSky { distance_strength: f64::NAN, ..year },
    ];
    for b in bad {
        let c = Config { year: b, ..w.config().clone() };
        assert!(c.validate().is_err(), "{b:?} was taken");
    }
}

// ---------------------------------------------- SEASONS-YEAR: the counted year, the near sun

/// The circular distance between two phases.
fn circ(a: f64, b: f64) -> f64 {
    let d = (a - b).rem_euclid(1.0);
    d.min(1.0 - d)
}

/// Wrysk 2026-12-07, "we can do seasons year": the counted year runs tilt midsummer to
/// midsummer whatever the precession. Through the real clock, at every tick of three years
/// the season's tilt phase is the calendar's phase, so each year starts on its longest day
/// and is at its shortest half a year in.
#[test]
fn the_counted_year_is_the_tilt_seasons_year_at_any_precession() {
    for p in [0.0, 0.2, 0.5] {
        let w = world(sky(1.0, 1.0, p));
        let (c, day) = (w.config(), w.config().day);
        let year_ticks = (3.0 * 20.0 * 60.0 / DT).ceil() as u64;
        for tick in (0..3 * year_ticks).step_by(97) {
            let at = c.climate.year(&day, tick).unwrap();
            let s = suns(c, tick, None, None).season.unwrap();
            assert!(circ(s.tilt_phase, at.phase) < 1e-9, "p {p}, tick {tick}: tilt {} against the calendar's {}", s.tilt_phase, at.phase);
        }
        let y = c.year;
        for n in [-1.0, 0.0, 1.0, 4.0] {
            let (summer, winter) = (y.season_at(&day, n), y.season_at(&day, n + 0.5));
            for i in 1..200 {
                let s = y.season_at(&day, n + f64::from(i) / 200.0);
                assert!(s.daylight <= summer.daylight + 1e-12 && s.daylight >= winter.daylight - 1e-12, "p {p}, year {n}, step {i}");
            }
        }
    }
}

/// The orbit is the slower cycle drifting through the year: the nearest sun comes round every
/// `1 / (1 - p)` years, so at the same calendar moment it stands `p` of an orbit further back
/// each year, and `when_tilt` / `when_distance` find the asked phase within one cycle.
#[test]
fn the_orbit_drifts_back_through_the_year_by_the_precession() {
    let d = day();
    for p in [0.1, 0.25, 0.5] {
        let y = sky(1.0, 1.0, p);
        for at in [0.0, 0.3, 0.8] {
            for n in 0..6 {
                let (a, b) = (y.season_at(&d, at + f64::from(n)), y.season_at(&d, at + f64::from(n) + 1.0));
                assert!(circ(b.tilt_phase, a.tilt_phase) < 1e-9, "p {p}: the tilt season is the calendar");
                assert!(circ(b.distance_phase, (a.distance_phase - p).rem_euclid(1.0)) < 1e-9, "p {p}: the orbit fell back by {}",
                    (a.distance_phase - b.distance_phase).rem_euclid(1.0));
            }
        }
        for from in [-0.4, 0.0, 1.3, 2.99] {
            for phase in [0.0, 0.25, 0.5, 0.75] {
                let t = y.when_tilt(from, phase);
                assert!(t >= from - 1e-12 && t < from + 1.0, "p {p}: when_tilt({from}, {phase}) = {t}");
                assert!(circ(y.season_at(&d, t).tilt_phase, phase) < 1e-9);
                let o = y.when_distance(from, phase);
                assert!(o >= from - 1e-9 && o < from + 1.0 / (1.0 - p) + 1e-9, "p {p}: when_distance({from}, {phase}) = {o}");
                assert!(circ(y.season_at(&d, o).distance_phase, phase) < 1e-9);
            }
        }
        // Nearest is the largest sun of its orbit.
        let near = y.season_at(&d, y.when_distance(0.0, 0.0));
        for i in 0..100 {
            assert!(y.season_at(&d, f64::from(i) * 0.0213).size <= near.size + 1e-12);
        }
    }
}

/// Hand values for `e = 0.2`: nearest light `(1 - e^2)^{3/2} / (1 - e)^2 = 0.96^1.5 / 0.64`,
/// farthest `0.96^1.5 / 1.44`.
fn near_far_light() -> (f64, f64) {
    let k = 0.96f64.powf(1.5);
    (k / 0.64, k / 1.44)
}

#[test]
fn at_light_and_heat_effects_of_zero_the_near_sun_changes_no_amount() {
    let d = day();
    let y = YearSky { life_effect: 0.7, ..sky(1.0, 1.0, 0.2) };
    for t in moments() {
        let s = y.season_at(&d, t);
        assert_eq!((y.light(&s), y.heat(&s)), (1.0, 1.0), "at {t}");
        let life = y.for_life(&d, &s);
        assert_eq!((life.size, life.brightness), (1.0, 1.0), "at {t}");
    }
}

#[test]
fn at_effect_one_the_near_sun_gives_its_brightness_in_plant_light_and_half_at_one_half() {
    let (near, far) = near_far_light();
    for (phase, want) in [(0.0, near), (0.5, far)] {
        for (effect, share) in [(1.0, want), (0.5, 1.0 + 0.5 * (want - 1.0))] {
            let mut w = world(YearSky { distance_light_effect: effect, ..sky(0.0, 1.0, 0.0) });
            w.hold_year(Some(Year { number: 1, phase }));
            let day_ticks = (20.0 * 60.0 / DT) as u64;
            let mut lit = 0;
            for i in 0..40u64 {
                w.tick = i * day_ticks / 40;
                crate::water::rain(&mut w);
                let daylight = w.life_daylight();
                assert!((w.life_light() - daylight * share).abs() < 1e-9, "phase {phase}, effect {effect}, tick {}", w.tick);
                assert_eq!(w.life_heat(), 1.0, "the light effect alone moved the heat");
                lit += usize::from(daylight > 0.5);
            }
            assert!(lit > 5, "fixture: the day was lit on only {lit} of 40 moments");
        }
    }
}

/// An open lake: a soil floor with water on it under open sky, open budget (no air), so
/// evaporation is its configured rate times the near sun's heat alone.
fn lake(year: YearSky) -> World {
    let mut c = Config { width: 4, height: 4, depth: 4, voxel_m: 1.0, year, closed_water_budget: false,
        evaporation_m_per_s: 1e-4, initial_aquifer_head_m: 0.0, ..Config::default() };
    c.day.length_min = 20.0;
    c.climate.bio_year_days = 3.0;
    let mut w = World::empty(c);
    for z in 0..4 {
        for x in 0..4 {
            w.apply(crate::Command::SetMaterial { x, y: 1, z, material: crate::Material::Soil });
            w.apply(crate::Command::AddWater { x, y: 2, z, volume_m3: 0.5 });
        }
    }
    w
}

fn evaporated(year: YearSky, phase: f64) -> f64 {
    let mut w = lake(year);
    w.hold_year(Some(Year { number: 0, phase }));
    crate::water::evaporate(&mut w);
    w.ledger.evaporation_out
}

#[test]
fn at_heat_effect_zero_evaporation_is_todays_and_at_one_it_follows_the_near_suns_light() {
    let (near, far) = near_far_light();
    let flat = sky(0.0, 0.0, 0.0);
    let today = evaporated(flat, 0.0);
    assert!(today > 0.0, "fixture: the lake evaporates");
    for (phase, want) in [(0.0, near), (0.5, far)] {
        assert_eq!(evaporated(sky(0.0, 1.0, 0.0), phase), today, "heat effect 0 at phase {phase}");
        let hot = evaporated(YearSky { distance_heat_effect: 1.0, ..sky(0.0, 1.0, 0.0) }, phase);
        assert!((hot / today - want).abs() < 1e-9, "phase {phase}: {} of today's, not {want}", hot / today);
        // The heat alone: the plant light stays today's.
        let mut w = lake(YearSky { distance_heat_effect: 1.0, ..sky(0.0, 1.0, 0.0) });
        w.hold_year(Some(Year { number: 0, phase }));
        assert_eq!(w.life_light(), w.life_daylight());
        assert!((f64::from(w.view().weather.life_heat) - want).abs() < 1e-6);
    }
}

/// The independent test pass (YEAR-SUN-TESTS).
#[path = "year_indep_tests.rs"]
mod indep;
