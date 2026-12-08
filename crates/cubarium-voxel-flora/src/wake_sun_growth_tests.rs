//! **WAKE-SUN: plant growth keeps the life sun** (Wrysk 2026-12-07, `design/direction.md`
//! "Animals wake and sleep by the drawn sun"): the animals' waking moved to the drawn sun,
//! while the amounts of light (photosynthesis, nectar and fruit making, the plant night rule)
//! keep today's sun until the year's life effect is raised. Same inputs, same growth: a
//! stand grown for one whole day under a drawn season (life effect 0) ends exactly as one
//! grown with no season at all, at midsummer and at midwinter, while the drawn sun of the
//! first world differs from today's on many of those ticks.

use crate::{Command, Flora, FloraConfig, Species};
use cubarium_voxel::weather::{DayClock, DayMode, Year};
use cubarium_voxel::year::YearSky;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const BC: Species = Species::Bloomcrown;
/// One day of the fixture's 2-minute cycle, in ticks.
const DAY_TICKS: u64 = (2.0 * 60.0 * cubarium_voxel::TICK_HZ as f64) as u64;

/// A watered soil slab under open sky, a cyclic 2-minute day lit half its length, under a
/// tilt season of strength `tilt` (life effect 0) held at year phase `year_phase`.
fn slab(tilt: f64, year_phase: f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 4,
        height: 8,
        depth: 1,
        voxel_m: 1.0,
        seed: 5,
        day: DayClock { mode: DayMode::Cycle, length_min: 2.0, daylight: 0.5, start_hour: 0.0, ..DayClock::default() },
        year: YearSky {
            tilt_strength: tilt,
            tilt_daylight_swing: 0.1,
            tilt_noon_swing_deg: 10.0,
            distance_strength: 0.0,
            eccentricity: 0.0,
            precession: 0.0,
            life_effect: 0.0,
        },
        ..VoxelConfig::default()
    });
    for x in 0..4i64 {
        for y in 1..=2u32 {
            let want = 0.6 * w.config().materials.pore_capacity(Material::Soil) * w.config().voxel_volume();
            w.apply(WorldCommand::AddWater { x, y, z: 0, volume_m3: want });
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material: Material::Soil });
        }
    }
    w.hold_year(Some(Year { number: 0, phase: year_phase }));
    w
}

/// A bloomcrown seeded young on `world`, grown one whole day on the plant clock: the stand
/// at the end, and on how many ticks the drawn daylight differed from the life daylight.
fn grow_a_day(world: &mut World) -> (crate::Stand, crate::Stand, u64) {
    let config = FloraConfig::default();
    let mut flora = Flora::new(config.clone());
    let wood = 0.3 * config.species(BC).wood_max;
    assert!(flora.apply(world, Command::Seed { x: 1, z: 0, species: BC, wood }), "fixture: the stand takes");
    let start = flora.stands[0];
    let mut differs = 0;
    for _ in 0..DAY_TICKS {
        world.step_with(1);
        flora.step_clocked(world, 1);
        if (world.drawn_daylight() - world.life_daylight()).abs() > 1e-6 {
            differs += 1;
        }
    }
    assert_eq!(flora.stands.len(), 1, "fixture: the stand lives the day");
    (start, flora.stands[0], differs)
}

fn same_growth_as_no_season(year_phase: f64) {
    let (start, seasonal, differs) = grow_a_day(&mut slab(1.0, year_phase));
    let (_, flat, none) = grow_a_day(&mut slab(0.0, year_phase));
    assert_eq!(none, 0, "fixture: with no season the two suns are one");
    assert!(differs > DAY_TICKS / 20, "the drawn sun differed from the life sun on only {differs} ticks");
    assert_ne!(seasonal, start, "fixture: the stand changed over the day");
    assert_eq!(seasonal, flat, "year phase {year_phase}: the stand grew by the drawn season");
}

#[test]
fn at_midsummer_with_life_effect_zero_a_day_of_growth_is_todays() {
    same_growth_as_no_season(0.0);
}

#[test]
fn at_midwinter_with_life_effect_zero_a_day_of_growth_is_todays() {
    same_growth_as_no_season(0.5);
}
