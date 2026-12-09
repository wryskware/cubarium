//! ECO-TESTS (independent), **Veilhound breeding follows the dry season** (design/veilhound.md,
//! "Breeding and the dry season";
//! "Veilhound breeding follows the dry season": a pack conceives after a dry season ends, at
//! most one litter a pack a year). A child of `step`, sharing the predation fixture.
//!
//! The clock inputs are explicit and hand-worked (no shipped schedule is read): a one-minute
//! world day (1,200 ticks at 20 Hz), the first dry season at day 5, every 10 days, 2 days long,
//! no ramp; so dry seasons run [5, 7), [15, 17), [25, 27), ... and end at day 7, 17, 27, ...
//! Wherever the rule under test should be the only thing closing the season, the calendar
//! window is the **whole year**, so a gate that fell back to it would show as open.

use super::predation_fixture::*;
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, Reproduction, Season, StartingStores};
use cubarium_voxel::weather::{Climate, DayClock, DayMode, DrySeasonClock};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

/// The pack lineage (its code identifier).
const PACK: Founder = Founder::Chorister;

fn day() -> DayClock {
    DayClock { mode: DayMode::Off, length_min: 1.0, ..DayClock::default() }
}

/// Dry seasons [5, 7), [15, 17), ... on a `bio_year_days` year.
fn climate(bio_year_days: f64) -> Climate {
    let mut c = Climate::default();
    c.bio_year_days = bio_year_days;
    c.dry_season = true;
    c.dry_season_phase_days = 5.0;
    c.dry_season_every_days = 10.0;
    c.dry_season_len_days = 2.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    // The hand-worked days above: no seeded shift of the starts (WEATHER-TIMING).
    c.dry_season_jitter_days = 0.0;
    c
}

fn tick_at(day_n: f64) -> u64 {
    (day_n * day().day_s() / cubarium_voxel::DT).round() as u64
}

/// The gate at world day `d` with `season` counted, the clock read from `climate` as the world does.
fn allows(r: &Reproduction, climate: &Climate, d: f64, season: Season) -> bool {
    let t = tick_at(d);
    r.season_allows_in(climate.year(&day(), t), climate.dry_season_clock(&day(), 0, t), season)
}

fn post_dry(litters: u32, after_dry_days: f64) -> Reproduction {
    Reproduction {
        litters_per_year: litters,
        breeding_after_dry_days: after_dry_days,
        breeding_phase: 0.0,
        breeding_window: 1.0,
        ..Reproduction::LIVE_BIRTH_PLACEHOLDER
    }
}

/// **Closed before the first dry season and during each; open from each dry season's end for
/// `breeding_after_dry_days` days; closed after that until the next one ends** (1.5 days here).
#[test]
fn the_gate_opens_only_for_the_set_days_after_each_dry_season_ends() {
    let r = post_dry(1, 1.5);
    let c = climate(100.0);
    let none = Season::default();
    assert_eq!(c.dry_season_clock(&day(), 0, tick_at(2.0)), DrySeasonClock::BeforeFirst, "fixture: before the first");
    for (d, open, why) in [
        (0.05, false, "at founding, before the first dry season"),
        (4.95, false, "just before the first dry season"),
        (5.05, false, "inside the first dry season"),
        (6.95, false, "at the first dry season's last moment"),
        (7.05, true, "just after the first dry season ends"),
        (8.45, true, "near the end of the 1.5-day window"),
        (8.55, false, "just past the 1.5-day window"),
        (12.0, false, "mid wet spell"),
        (14.95, false, "just before the second dry season"),
        (16.0, false, "inside the second dry season"),
        (17.05, true, "just after the second dry season ends"),
        (18.55, false, "past the second window"),
    ] {
        assert_eq!(allows(&r, &c, d, none), open, "day {d}: {why}");
    }
}

/// **At most `litters_per_year` a year, with three dry seasons ending in each year**: an eager
/// breeder sampled every 0.1 day over three 30-day years conceives whenever the gate allows and
/// it is ready; after a conception it is ready again only once the gate has closed (one
/// conception a window, as a gestation would keep it). It conceives exactly at the first sample
/// after each of the first `litters` dry-season ends of a year and never again in that year
/// (worked by hand: ends at 7, 17, 27 | 37, 47, 57 | 67, 77, 87).
#[test]
fn an_eager_breeder_conceives_at_most_litters_per_year_after_dry_season_ends() {
    let c = climate(30.0);
    for (litters, want) in [
        (1u32, vec![7.05, 37.05, 67.05]),
        (2, vec![7.05, 17.05, 37.05, 47.05, 67.05, 77.05]),
    ] {
        let r = post_dry(litters, 1.5);
        let mut season = Season::default();
        let mut got = Vec::new();
        let mut ready = true;
        for k in 0..900 {
            let d = 0.05 + 0.1 * f64::from(k);
            let open = allows(&r, &c, d, season);
            if open && ready {
                let year = c.year(&day(), tick_at(d)).expect("a year clock").number;
                season.count(year);
                got.push((d * 100.0).round() / 100.0);
                ready = false;
            } else if !open {
                ready = true;
            }
        }
        assert_eq!(got, want, "conception days with {litters} a year");
    }
}

/// **Dry seasons switched off: the calendar window rules** (phase 0.5, a fifth of a 10-day year).
#[test]
fn with_dry_seasons_off_the_calendar_window_rules() {
    let r = Reproduction { breeding_phase: 0.5, breeding_window: 0.2, ..post_dry(1, 1.5) };
    let mut c = climate(10.0);
    c.dry_season = false;
    assert_eq!(c.dry_season_clock(&day(), 0, tick_at(3.0)), DrySeasonClock::Off, "fixture: off");
    let none = Season::default();
    assert!(!allows(&r, &c, 3.0, none), "phase 0.3, before the window (would be BeforeFirst with seasons on)");
    assert!(allows(&r, &c, 5.5, none), "phase 0.55, inside the window");
    assert!(allows(&r, &c, 6.0, none), "phase 0.6 (would be inside a dry season with seasons on)");
    assert!(!allows(&r, &c, 7.5, none), "phase 0.75, past the window (would be just after a dry end)");
    assert!(!allows(&r, &c, 5.5, Season { year: 0, litters: 1 }), "the year's litter used");
}

/// **A lineage with no `breeding_after_dry_days` ignores dry seasons**: its calendar window
/// (the first half of a 30-day year) is open before the first dry season and inside one, and
/// closed just after a dry season ends outside it.
#[test]
fn a_lineage_without_the_rule_is_not_affected_by_dry_seasons() {
    let r = Reproduction { breeding_phase: 0.0, breeding_window: 0.5, ..post_dry(1, 0.0) };
    let c = climate(30.0);
    let none = Season::default();
    assert!(allows(&r, &c, 3.0, none), "before the first dry season, inside its window");
    assert!(allows(&r, &c, 6.0, none), "inside a dry season, inside its window");
    assert!(!allows(&r, &c, 17.5, none), "just after a dry season ends, outside its window");
}

/// A flat soil plain with the test clock and the given climate.
fn dry_world(climate: Climate, seed: u64) -> World {
    let (width, depth) = (48u32, 12u32);
    let mut w = World::empty(VoxelConfig {
        width,
        height: 8,
        depth,
        voxel_m: VOXEL_M,
        seed,
        day: day(),
        climate,
        ..VoxelConfig::default()
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// A pack ready to conceive at once (a large reserve cap, a short hold, every body awake, no
/// litter interval), under the post-dry rule with a whole-year calendar window.
fn ready_pack_config(after_dry_days: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    let mut p = c.founders[PACK.index()].pack.expect("a pack lineage");
    p.pack_size = 4;
    p.litter_interval_s = 0.0;
    p.breed_reserve_fraction = 0.0;
    c.founders[PACK.index()].pack = Some(p);
    let core = &mut c.founders[PACK.index()].core;
    core.reserve_cap = 10.0;
    core.reproduction = Reproduction {
        surplus_floor: 0.0,
        surplus_hold_s: 1.5,
        gestation_s: 1.0,
        birth_interval_s: 0.05,
        ..post_dry(1, after_dry_days)
    };
    c
}

/// Step the fauna with the world's clock in step until the world reaches `until`; the world ticks
/// at which a gestation was opened.
fn run_to(fauna: &mut Fauna, world: &mut World, flora: &mut Flora, until: u64) -> Vec<u64> {
    let mut opened = Vec::new();
    while world.tick() < until {
        let before = fauna.ledger.gestations_opened;
        fauna.step_with(world, flora, 1);
        if fauna.ledger.gestations_opened > before {
            opened.push(world.tick());
        }
        world.advance_tick();
    }
    opened
}

/// **A stepped world**: a pack able to breed waits (its season refuses it) before the first dry
/// season and inside it, and conceives once in the days after it ends.
#[test]
fn a_ready_pack_waits_for_the_first_dry_season_to_end_then_conceives() {
    let mut world = dry_world(climate(100.0), 41);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(ready_pack_config(0.5));
    assert!(fauna.apply(&world, Command::FoundPack { den: Site { x: 8, y: SURFACE_Y, z: 6 }, founder: PACK, stores: StartingStores::FULL, heading_rad: EAST }));

    let early = run_to(&mut fauna, &mut world, &mut flora, 400);
    assert!(early.is_empty(), "conceived before the first dry season: {early:?}");
    assert!(fauna.ledger.season_waits > 0, "fixture: the pack was ready and the season refused it");

    let dry_end = tick_at(7.0);
    while world.tick() < dry_end - 100 {
        world.advance_tick();
    }
    let in_dry = run_to(&mut fauna, &mut world, &mut flora, dry_end - 1);
    assert!(in_dry.is_empty(), "conceived inside the dry season: {in_dry:?}");

    let after = run_to(&mut fauna, &mut world, &mut flora, tick_at(7.5));
    assert_eq!(after.len(), 1, "one conception in the half day after the dry season ends: {after:?}");
    assert!(after[0] >= dry_end, "conceived at tick {} before the dry season ended at {dry_end}", after[0]);
}
