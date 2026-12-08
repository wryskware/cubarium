//! **WAKE-SUN-TESTS (independent pass): a colony keeps its hours by the drawn sun** (Wrysk
//! 2026-12-07, `design/direction.md` "Animals wake and sleep by the drawn sun": colony sleep
//! follows the drawn sunrise and sunset). The colony's sleep preference (colony P1 §2.5.4: its
//! lineage's waking chance at the hour below `sleep.go_below` sends an idle colonist with a
//! reachable complete shelter there) reads the hour of the sun in the sky.
//!
//! Hand-worked fixture: a cyclic day lit half its length (today's sun sets at day phase 0.75)
//! under a tilt season of ±0.1 of a day, life effect 0, held at tilt midsummer (the drawn sun
//! sets at 0.8) or midwinter (0.7). The browser lineage's waking chance is 0.9 with the sun up
//! and 0.1 with it down, no twilight ease and no rests of its own, and `go_below` is 0.5: so the
//! colony's sleep hour is exactly "the sun is down". On the static schedule the world's clock
//! holds still (fauna and advance only), so each case sits at one day phase.

use cubarium_voxel::weather::{DayClock, DayMode, Year};
use cubarium_voxel::year::YearSky;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{BuildingKind, Dest, JobKind};
use cubarium_voxel_fauna::{Activity, BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig, Spot};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const DEPTH: u32 = 12;
const TOP: u32 = 2;

/// A flat dry 32-column soil plain under the tilt season held at `year_phase`, its day placed
/// at `phase`.
fn seasonal(year_phase: f64, phase: f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: 32,
        height: 8,
        depth: DEPTH,
        voxel_m: V,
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
    for z in 0..DEPTH {
        for x in 0..32i64 {
            for y in 1..=TOP {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w.set_loaded_cycle(120.0, Some(phase)).expect("a cyclic clock");
    w.hold_year(Some(Year { number: 0, phase: year_phase }));
    w
}

fn config() -> FaunaConfig {
    let mut k = SettlementConfig::default();
    k.sleep.go_below = 0.5;
    let mut c = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    let p = &mut c.founders[Founder::Browser.index()];
    p.active = Activity::Leaning;
    p.rhythm.day = 0.9;
    p.rhythm.night = 0.1;
    p.rhythm.twilight = 0.5;
    p.rhythm.twilight_h = 0.0;
    p.rhythm.rest_mean_h = 0.0;
    p.rhythm.rest_min_h = 0.0;
    c
}

/// A sated, controller-less browser colonist at column (6, 6) and a complete shelter at
/// (20, 6) on the plain at `year_phase`, `phase`, stepped `ticks` static ticks: its job kind
/// after each tick, and the shelter's id.
fn jobs_at(year_phase: f64, phase: f64, ticks: usize) -> (Vec<(JobKind, Option<Dest>)>, u64) {
    let world = seasonal(year_phase, phase);
    let flora = Flora::new(FloraConfig::default());
    let c = config();
    let mut fauna = Fauna::new(c.clone());
    let spec = BodySpec { fullness: Some(1.0), ..BodySpec::default() };
    let id = match fauna.place_body(&world, &flora, Founder::Browser, Spot::Face(Site { x: 6, y: TOP, z: 6 }), spec) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: a sated body: {other:?}"),
    };
    // Through the layer's document, so the body comes back without a controller (stands still).
    let doc = serde_json::to_value(&fauna).expect("the layer as a document");
    let mut fauna: Fauna = serde_json::from_value(doc).expect("the document reads");
    *fauna.config_mut() = c;
    let mut sim = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim.make_colonist(id).unwrap();
    let shelter = colony::place_building(sim.fauna_mut(), BuildingKind::Shelter, [20, TOP, 6], Vec::new(), 0.0).unwrap();
    let mut out = Vec::new();
    for _ in 0..ticks {
        sim.step();
        let j = colony::colonist(sim.fauna(), id).expect("a colonist").1;
        out.push((j.kind, j.dest));
    }
    (out, shelter)
}

/// Across dusk at `year_phase`, with today's sunset at 0.75 and the drawn one at `drawn_set`:
/// at every phase before the drawn sunset the colonist stays idle; at every phase after it, a
/// sleep job to the shelter. Phases sit off the sunsets by at least 0.0025 of a day.
fn sleeps_from_the_drawn_sunset(year_phase: f64, drawn_set: f64, phases: &[f64]) {
    let mut between = 0;
    for &phase in phases {
        let w = seasonal(year_phase, phase);
        assert!((w.drawn_sun().set - drawn_set).abs() < 1e-9, "fixture: the drawn sun sets at {}", w.drawn_sun().set);
        assert!((w.weather().sun().set - 0.75).abs() < 1e-9, "fixture: the life sun is today's");
        let (jobs, shelter) = jobs_at(year_phase, phase, 6);
        let last = *jobs.last().unwrap();
        if phase > drawn_set {
            assert_eq!(last, (JobKind::Sleep, Some(Dest::Shelter(shelter))), "year phase {year_phase}, day phase {phase}: after the drawn sunset, to the shelter ({jobs:?})");
        } else {
            assert!(jobs.iter().all(|j| j.0 == JobKind::Idle), "year phase {year_phase}, day phase {phase}: before the drawn sunset, no sleep ({jobs:?})");
        }
        if (phase > drawn_set) != (phase > 0.75) {
            between += 1;
        }
    }
    assert!(between >= 2, "fixture: {between} phases between the two sunsets");
}

/// Midsummer: the drawn sun sets at 0.8, after today's: between 0.75 and 0.8 the colony is
/// still up.
#[test]
fn at_midsummer_the_colony_goes_to_its_shelter_from_the_later_drawn_sunset() {
    sleeps_from_the_drawn_sunset(0.0, 0.8, &[0.7425, 0.7575, 0.7725, 0.7875, 0.7975, 0.8025, 0.8125]);
}

/// Midwinter: the drawn sun sets at 0.7, before today's: between 0.7 and 0.75 the colony
/// already goes to its shelter.
#[test]
fn at_midwinter_the_colony_goes_to_its_shelter_from_the_earlier_drawn_sunset() {
    sleeps_from_the_drawn_sunset(0.5, 0.7, &[0.6875, 0.6975, 0.7025, 0.7125, 0.7275, 0.7475, 0.7575]);
}
