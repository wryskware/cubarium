//! **WAKE-SUN-TESTS (independent pass): dusk and the drying clock follow the right sun**
//! (Wrysk 2026-12-07, `design/direction.md` "Animals wake and sleep by the drawn sun"). With
//! the year's life effect at 0 the sky is drawn in the season while the amounts keep today's
//! sun; the timing of behaviour follows the drawn sunrise and sunset. Two of the requirement's
//! cases, through the tick's real start (`Fauna::begin_tick` on a world):
//!
//! - **the egg bank's dusk** fires once a day, on the first tick after the **drawn** sunset,
//!   at midsummer (after today's sunset) and at midwinter (before it);
//! - **an amphibian between the two sunsets**: how fast it dries is an amount (the life sun),
//!   when it turns back to the water is behaviour (the drawn sun).
//!
//! Hand-worked fixture (as `wake_sun_tests`, but derived here): a cyclic 2-minute day lit
//! half its length, so today's sun rises at day phase 0.25 and sets at 0.75; a tilt season of
//! ±0.1 of a day, no distance season. At tilt midsummer (year phase 0) the drawn day is 0.6
//! long and its sun sets at 0.8; at midwinter (year phase 0.5) 0.4 long, setting at 0.7. Every
//! case sets the day line to 0.5: the smoothstep daylight is exactly 1/2 at elevation 0, so
//! "daylight under the day line" is "the sun below the horizon" and the hand-worked sunsets are
//! the crossings. A child of `step`, sharing the predation fixture.

use super::predation_fixture::*;
use crate::{Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode, Year};
use cubarium_voxel::year::YearSky;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig};

const SNAIL: Founder = Founder::RippleSnail;
/// Ticks in one day of the 2-minute cycle.
const DAY_TICKS: u64 = 2 * 60 * cubarium_voxel::TICK_HZ as u64;
const SUMMER: f64 = 0.0;
const WINTER: f64 = 0.5;
/// Today's sunset, and the drawn sunsets at midsummer and midwinter (module note).
const TODAY_SET: f64 = 0.75;
const SUMMER_SET: f64 = 0.8;
const WINTER_SET: f64 = 0.7;
const DAY_LINE: f64 = 0.5;

/// A soil plain under the tilt season (life effect 0) held at `year_phase`, its 2-minute day
/// placed at day phase `phase`.
fn seasonal(year_phase: f64, phase: f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 16,
        height: 8,
        depth: 12,
        voxel_m: VOXEL_M,
        seed: 17,
        day: DayClock { mode: DayMode::Cycle, length_min: 2.0, daylight: 0.5, noon_elevation_deg: 60.0, twilight_deg: 6.0, ..DayClock::default() },
        year: YearSky {
            tilt_strength: 1.0,
            tilt_daylight_swing: 0.1,
            tilt_noon_swing_deg: 10.0,
            distance_strength: 0.0,
            eccentricity: 0.0,
            precession: 0.0,
            life_effect: 0.0,
            distance_light_effect: 0.0,
            distance_heat_effect: 0.0,
        },
        ..VoxelConfig::default()
    });
    for z in 0..12 {
        for x in 0..16i64 {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w.set_loaded_cycle(120.0, Some(phase)).expect("a cyclic clock");
    w.hold_year(Some(Year { number: 0, phase: year_phase }));
    w
}

/// Two whole days from a quarter tick past noon, a world tick then the animal tick's start
/// each tick: the drawn day phase of every tick the start called dusk.
fn dusks_over_two_days(year_phase: f64) -> Vec<f64> {
    let mut world = seasonal(year_phase, 0.5 + 0.25 / DAY_TICKS as f64);
    let mut c = FaunaConfig::default();
    c.life.day_line = DAY_LINE;
    let mut fauna = Fauna::new(c);
    let mut flora = Flora::new(FloraConfig::default());
    let mut dusks = Vec::new();
    for _ in 0..2 * DAY_TICKS {
        world.step_with(1);
        let start = fauna.begin_tick(&world, &mut flora);
        if start.0.dusk {
            dusks.push(world.drawn_sun().phase);
        }
    }
    dusks
}

/// The egg bank's dusk at `year_phase` is the first tick after the drawn sunset `drawn_set`,
/// once a day: exactly two over two days, each within one tick's phase after `drawn_set`.
fn dusk_at_the_drawn_sunset(year_phase: f64, drawn_set: f64) {
    let w = seasonal(year_phase, 0.3);
    assert!((w.drawn_sun().set - drawn_set).abs() < 1e-9, "fixture: the drawn sun sets at {}", w.drawn_sun().set);
    assert!((w.weather().sun().set - TODAY_SET).abs() < 1e-9, "fixture: the life sun is today's");
    let dusks = dusks_over_two_days(year_phase);
    assert_eq!(dusks.len(), 2, "year phase {year_phase}: one dusk a day, got the phases {dusks:?}");
    let tick = 1.0 / DAY_TICKS as f64;
    for p in dusks {
        assert!(p > drawn_set && p <= drawn_set + tick + 1e-9, "year phase {year_phase}: dusk at day phase {p}, not on the first tick after the drawn sunset {drawn_set} (today's sets at {TODAY_SET})");
    }
}

#[test]
fn at_midsummer_the_egg_banks_dusk_is_the_later_drawn_sunset_once_a_day() {
    dusk_at_the_drawn_sunset(SUMMER, SUMMER_SET);
}

#[test]
fn at_midwinter_the_egg_banks_dusk_is_the_earlier_drawn_sunset_once_a_day() {
    dusk_at_the_drawn_sunset(WINTER, WINTER_SET);
}

/// What one drying tick does to a snail ashore on the dry plain at `year_phase`, `phase`,
/// its clock starting at `start` between the day and night thirst lines: how far its clock
/// moved, the one-tick night step on its ground (`DT / T(m)`), and whether it turned thirsty.
fn dry_one_tick(c: FaunaConfig, year_phase: f64, phase: f64, start: f64) -> (f64, f64, bool) {
    let world = seasonal(year_phase, phase);
    assert!(!world.view().is_raining(), "fixture: no rain");
    let mut fauna = Fauna::new(c.clone());
    fauna.set_births_enabled(false);
    let id = introduce(&mut fauna, &world, SNAIL, StartingStores::FULL);
    place(&mut fauna, id, 3.0, LANE_Z, EAST);
    drive(&mut fauna, id, 0.0, false);
    let mut flora = Flora::new(FloraConfig::default());
    let sky = fauna.begin_tick(&world, &mut flora).0.sky;
    animal_mut(&mut fauna, id).mobility.dryness = start;
    super::desiccation(&mut fauna, &world.view(), &sky);
    let a = animal(&fauna, id);
    assert!(a.mobility.ashore, "fixture: on the dry plain it is ashore");
    let s = a.site;
    let m = crate::body::ground_moisture(&world.view(), i64::from(s.x), s.y, s.z);
    let night_step = DT * c.founder(SNAIL).amphibious.expect("amphibious").drying_per_s(m);
    (a.mobility.dryness - start, night_step, a.mobility.thirsty)
}

/// **Between the two sunsets the drying rate follows the life sun and the turn-back the drawn
/// one.** Day factor 3, thirst lines 0.1 by day and 0.5 by night, the clock at 0.3:
/// - midsummer, day phase 0.7775 (today's sun set at 0.75, the drawn one up until 0.8): the
///   night rate (×1) and the day line, so it turns back (0.3 > 0.1);
/// - midwinter, day phase 0.7225 (the drawn sun set at 0.7, today's up until 0.75): the day
///   rate (×3) and the night line, so it does not (0.3 < 0.5).
#[test]
fn between_the_two_sunsets_a_snail_dries_by_the_life_sun_and_turns_back_by_the_drawn_one() {
    let mut c = FaunaConfig::default();
    c.life.day_line = DAY_LINE;
    {
        let a = c.founders[SNAIL.index()].amphibious.as_mut().expect("the ripple-snail is amphibious");
        a.day_drying_factor = 3.0;
        a.day_return_fraction = 0.1;
        a.return_fraction = 0.5;
        a.lethal_fraction = 0.9;
    }
    for (year_phase, phase, life_day, drawn_day) in [(SUMMER, 0.7775, false, true), (WINTER, 0.7225, true, false)] {
        let w = seasonal(year_phase, phase);
        assert_eq!(w.life_daylight() >= DAY_LINE, life_day, "fixture: the life sun at {phase}: {}", w.life_daylight());
        assert_eq!(w.drawn_daylight() >= DAY_LINE, drawn_day, "fixture: the drawn sun at {phase}: {}", w.drawn_daylight());
        let (moved, night_step, thirsty) = dry_one_tick(c.clone(), year_phase, phase, 0.3);
        let want = if life_day { 3.0 * night_step } else { night_step };
        assert!(night_step > 0.0, "fixture: the ground dries a body");
        assert!((moved - want).abs() < 1e-12 * want.max(1e-12) + 1e-15, "year phase {year_phase}, day phase {phase}: the clock moved {moved}, want {want} (the life sun's rate)");
        assert_eq!(thirsty, drawn_day, "year phase {year_phase}, day phase {phase}: the turn-back line is the drawn sun's");
    }
}
