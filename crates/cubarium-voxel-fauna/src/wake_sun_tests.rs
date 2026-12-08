//! **WAKE-SUN: animals wake, sleep and hunt by the drawn sun** (Wrysk 2026-12-07,
//! `design/direction.md` "Animals wake and sleep by the drawn sun"). With the year's life
//! effect at 0 the sky is drawn in the season while the amounts (plant light, drying) keep
//! today's sun; an animal's active window opens at the sunset the player sees. A child of
//! `step`, sharing the predation fixture.
//!
//! Hand-worked fixture: a cyclic day with half its length lit (today's sun rises at phase
//! 0.25 and sets at 0.75), a tilt season of ±0.1 of a day and no distance season, so the
//! drawn sun sets at 0.8 at tilt midsummer (year phase 0) and at 0.7 at midwinter (year
//! phase 0.5). The dark-active test lineage has no daylight mimic, a 2-hour window after
//! sunset and a day line of 0.05 (test values), so its window, not the twilight, decides
//! when it wakes at dusk: exactly at the sunset its night clock reads.

use super::predation_fixture::*;
use crate::{ActiveWindow, Activity, Fauna, FaunaConfig, Founder, NightClock};
use cubarium_voxel::weather::{DayClock, DayMode, Year};
use cubarium_voxel::year::YearSky;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig};

const LJ: Founder = Founder::Lanternjaw;
/// Today's sunset, and the drawn sunsets at midsummer and midwinter (module note).
const TODAY_SET: f64 = 0.75;
const SUMMER_SET: f64 = 0.8;
const WINTER_SET: f64 = 0.7;
const SUMMER: f64 = 0.0;
const WINTER: f64 = 0.5;

/// The plain under a tilt season, the life effect at 0, held at year phase `year_phase`
/// and placed at day phase `phase`.
fn seasonal(year_phase: f64, phase: f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 16,
        height: 8,
        depth: 12,
        voxel_m: VOXEL_M,
        seed: 3,
        day: DayClock { mode: DayMode::Cycle, length_min: 20.0, daylight: 0.5, noon_elevation_deg: 60.0, twilight_deg: 6.0, ..DayClock::default() },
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
    w.set_loaded_cycle(20.0 * 60.0, Some(phase)).expect("a cyclic clock");
    w.hold_year(Some(Year { number: 0, phase: year_phase }));
    w
}

fn config() -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    let p = &mut c.founders[LJ.index()];
    assert_eq!(p.active, Activity::DarkActive, "fixture: the lanternjaw is dark-active");
    p.lure_daylight = false;
    p.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 2.0 };
    c.life.day_line = 0.05;
    c
}

/// One fauna tick's start on `world` with a lanternjaw: whether its rhythm has it awake, and
/// the tick's sky.
fn awake_at(world: &World) -> (bool, Fauna, super::Sky) {
    let mut fauna = Fauna::new(config());
    let id = introduce(&mut fauna, world, LJ, HUNTING);
    let mut flora = Flora::new(FloraConfig::default());
    let tick = fauna.begin_tick(world, &mut flora);
    let sky = tick.0.sky;
    let i = fauna.animals().iter().position(|a| a.id == id).expect("alive");
    let awake = !crate::step::off_phase(&fauna, i, sky.clock_on, sky.daylight);
    (awake, fauna, sky)
}

/// Day phases from 0.6 to 0.9, each 0.0025 off a multiple of 0.005 so none sits on a sunset.
fn dusk_phases() -> impl Iterator<Item = f64> {
    (0..60).map(|k| 0.6025 + 0.005 * f64::from(k))
}

/// The dark-active lineage wakes at the drawn sunset `drawn_set`: asleep at every phase
/// before it and awake at every phase after it (inside its window and past it), whatever
/// today's sunset says.
fn wakes_at_the_drawn_set(year_phase: f64, drawn_set: f64) {
    let mut differs = 0;
    for phase in dusk_phases() {
        let world = seasonal(year_phase, phase);
        let drawn = world.drawn_sun();
        assert!((drawn.set - drawn_set).abs() < 1e-9, "fixture: the drawn sun sets at {drawn_set}, not {}", drawn.set);
        assert!((world.weather().sun().set - TODAY_SET).abs() < 1e-9, "fixture: the life sun is today's");
        let (awake, fauna, sky) = awake_at(&world);
        assert_eq!(awake, phase > drawn_set, "year phase {year_phase}, day phase {phase}");
        // The clocks the rhythms read are the drawn sun's; the drying's light is the life sun's.
        assert_eq!(fauna.night, NightClock::of(&drawn), "day phase {phase}");
        assert_eq!(sky.daylight, drawn.daylight, "day phase {phase}");
        assert_eq!(sky.life_daylight, world.life_daylight(), "day phase {phase}");
        if (phase > drawn_set) != (phase > TODAY_SET) {
            differs += 1;
        }
    }
    // The sweep crosses the gap between the two sunsets: the arms differ there.
    assert!(differs >= 8, "only {differs} phases lay between today's sunset and the drawn one");
}

#[test]
fn at_midsummer_a_dark_active_body_wakes_at_the_later_drawn_sunset() {
    wakes_at_the_drawn_set(SUMMER, SUMMER_SET);
}

#[test]
fn at_midwinter_a_dark_active_body_wakes_at_the_earlier_drawn_sunset() {
    wakes_at_the_drawn_set(WINTER, WINTER_SET);
}

/// Between today's sunset and the drawn one at midsummer the picture's sun is still up: the
/// body is asleep and its night clock reads day, while the life sun has set (the amounts'
/// night) and the drying reads it.
#[test]
fn at_midsummer_after_todays_sunset_the_drawn_day_holds_for_behaviour_and_the_life_night_for_amounts() {
    let world = seasonal(SUMMER, 0.7775);
    assert!(NightClock::of(&world.weather().sun()).since_set_h.is_finite(), "fixture: the life sun has set");
    let (awake, fauna, sky) = awake_at(&world);
    assert!(!awake);
    assert_eq!(fauna.night, NightClock::DAY);
    assert!(sky.daylight > 0.5, "the drawn sun is up: {}", sky.daylight);
    assert!(sky.life_daylight < sky.daylight, "the life sun is lower: {} vs {}", sky.life_daylight, sky.daylight);
}
