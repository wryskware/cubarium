//! **RAIN-CLOCK, independent tests.** The weather's rain rate is per sim second; every flyer
//! rule that compares it with a real-world rate reads it per *game* second, the sim rate
//! times `day_s / 86,400`. These sit beside `roost_rain_tests.rs` at its gaps: day lengths
//! other than 720 s and 86,400 s (so a fixed factor of 120, or its inverse, is caught), rain
//! that stops, and the two other readers of the rain (the shower's flight cost and the
//! flyer's `Air.rain` observation), which that file does not check.
//!
//! Every rate here is an explicit test setting, not a default: the thresholds are set on the
//! config, and each sim rain is derived from them and the world's day length. Margins of
//! 1e-3 keep every case off the f32 sample boundary. A bellwing hovers on a dry plain at
//! 0.25 m voxels; the world is never stepped (its rain and clock stay put), and a rain
//! changes by stepping the fauna against a twin world. No run is longer than 12 ticks.

use std::sync::{Arc, Mutex};

use cubarium_voxel::weather::{DayClock, DayMode, NATURE_DAY_S};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig};

use crate::controller::{Actions, Controller, Response};
use crate::{Command, Fauna, FaunaConfig, Founder, MobilityMode, Pose, Scripted, StartingStores};

const V: f64 = 0.25;
const BW: Founder = Founder::Bellwing;
const SURFACE: f64 = 0.75;
/// Margin off every cutoff, relative.
const EPS: f64 = 1e-3;

/// Test thresholds, metres of rain per game second (not the shipped defaults).
const GROUND: f64 = 6.0e-6;
const HYSTERESIS: f64 = 2.0e-6;
const SHOWER_R0: f64 = 3.0e-6;

/// The bellwing with explicit rain settings. `ground` = `None` switches grounding off (a
/// rate no rain reaches), for the cost and observation checks.
fn config(ground: Option<f64>) -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    let f = c.founders[BW.index()].flight.as_mut().expect("the bellwing flies");
    f.rain_ground_m_per_s = ground.unwrap_or(1.0);
    f.rain_ground_hysteresis_m_per_s = HYSTERESIS;
    f.shower_rain_reference_m_per_s = SHOWER_R0;
    c
}

/// The sim-second rain that is `game` metres per game second on a day of `day_s` seconds.
fn sim_rain(game: f64, day_s: f64) -> f64 {
    game * NATURE_DAY_S / day_s
}

/// A soil plain in steady daylight with a `day_s`-second day, raining at `rain` m per sim s.
fn plain(day_s: f64, rain: f64) -> World {
    let day = DayClock { mode: DayMode::Off, length_min: day_s / 60.0, ..DayClock::default() };
    let mut w = World::empty(VoxelConfig {
        width: 16,
        height: 24,
        depth: 8,
        voxel_m: V,
        seed: 11,
        day,
        rain_m_per_s: rain,
        ..VoxelConfig::default()
    });
    for z in 0..8 {
        for x in 0..16 {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    assert_eq!(w.config().day.day_s(), day_s, "fixture: the day length");
    assert_eq!(w.view().weather.rain_m_per_s, rain as f32, "fixture: the rain the weather reports");
    assert_ne!(w.view().weather.mode, cubarium_voxel::weather::RainMode::Downpour, "fixture: no downpour");
    w
}

/// A bellwing hovering 1.5 m over the plain, driven by `controller`.
fn hoverer(fauna: &mut Fauna, world: &World, controller: Box<dyn Controller>) -> u64 {
    let pose = Pose { x: 8.5 * V, z: 4.5 * V, heading_rad: 0.0, y_m: SURFACE + 1.5 };
    assert!(fauna.apply(world, Command::IntroduceAloft { pose, founder: BW, stores: StartingStores::FULL }));
    let id = fauna.view().ledger.births - 1;
    assert!(fauna.set_controller(id, controller));
    id
}

fn still() -> Box<dyn Controller> {
    Box::new(Scripted::new(vec![Actions { forward: 0.0, turn: 0.0, feed: 0.0 }]))
}

fn grounded(fauna: &Fauna, id: u64) -> bool {
    fauna.view().animal(id).expect("alive").mobility.rain_grounded
}

/// Steps a fresh hovering bellwing once in `rain` (per sim second) on a `day_s` day and
/// returns whether its rain latch is on.
fn latch_after_one_step(day_s: f64, rain: f64) -> bool {
    let world = plain(day_s, rain);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config(Some(GROUND)));
    let id = hoverer(&mut fauna, &world, still());
    fauna.step(&world, &mut flora);
    grounded(&fauna, id)
}

/// **Requirement 2: the same sim-time rain grounds on a short day and not on a long one, in
/// proportion to the day.** A sim rain just over the cutoff on a 1,440 s day is half the
/// cutoff per game second on a 720 s day (no grounding) and twice it on a 2,880 s day
/// (grounding); just under the 1,440 s cutoff it does not ground there, and still grounds at
/// 2,880 s. A fixed factor of 120, the inverse factor, or the raw sim rate each fails a row.
#[test]
fn one_sim_rain_grounds_in_proportion_to_the_day_length() {
    let over = sim_rain(GROUND * (1.0 + EPS), 1440.0);
    let under = sim_rain(GROUND * (1.0 - EPS), 1440.0);
    for (rain, day_s, expect, what) in [
        (over, 720.0, false, "just over the 1,440 s cutoff, on a 720 s day: half the cutoff"),
        (over, 1440.0, true, "just over the cutoff on its own day"),
        (over, 2880.0, true, "just over the 1,440 s cutoff, on a 2,880 s day: twice it"),
        (under, 1440.0, false, "just under the cutoff on its own day"),
        (under, 2880.0, true, "just under the 1,440 s cutoff, on a 2,880 s day: nearly twice it"),
    ] {
        assert_eq!(latch_after_one_step(day_s, rain), expect, "{what} (sim rain {rain:e} m/s)");
    }
}

/// **Requirement 1 on a day that is neither 720 s nor nature's: hysteresis on the way off, in
/// game seconds, and rain that stops releases.** On a 1,440 s day: over the cutoff it
/// latches; in the band (cutoff less half the hysteresis) a latched bird stays latched while
/// a fresh one is not latched (the hysteresis belongs to the release, not the grounding);
/// under the release it lets go; latched again, rain that stops lets it go.
#[test]
fn the_latch_releases_under_the_band_in_game_seconds_and_when_the_rain_stops() {
    let day_s = 1440.0;
    let at = |game: f64| plain(day_s, sim_rain(game, day_s));
    let (over, band, under) =
        (at(GROUND * (1.0 + EPS)), at(GROUND - 0.5 * HYSTERESIS), at((GROUND - HYSTERESIS) * (1.0 - EPS)));
    let dry = plain(day_s, 0.0);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config(Some(GROUND)));
    let id = hoverer(&mut fauna, &dry, still());
    fauna.step(&dry, &mut flora);
    assert!(!grounded(&fauna, id), "dry: no latch");
    fauna.step(&over, &mut flora);
    assert!(grounded(&fauna, id), "over the cutoff it latches");
    fauna.step(&band, &mut flora);
    assert!(grounded(&fauna, id), "in the band a latched bird stays latched");
    fauna.step(&under, &mut flora);
    assert!(!grounded(&fauna, id), "under the release it lets go");
    fauna.step(&over, &mut flora);
    assert!(grounded(&fauna, id), "latched again");
    fauna.step(&dry, &mut flora);
    assert!(!grounded(&fauna, id), "rain that stops releases it");
    // A bird that was never latched is not grounded by rain inside the band.
    assert!(!latch_after_one_step(day_s, sim_rain(GROUND - 0.5 * HYSTERESIS, day_s)), "in the band, unlatched: flies");
}

/// Per-tick flight respiration of a still hoverer, after `settle` ticks, over `n` ticks.
fn flight_paid_per_tick(day_s: f64, rain: f64) -> f64 {
    let world = plain(day_s, rain);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(config(None));
    let id = hoverer(&mut fauna, &world, still());
    for _ in 0..3 {
        fauna.step(&world, &mut flora);
    }
    let before = fauna.view().ledger.respired_flight_out;
    let n = 5;
    for _ in 0..n {
        fauna.step(&world, &mut flora);
    }
    let a = *fauna.view().animal(id).expect("alive");
    assert_eq!(a.mobility.mode, MobilityMode::Fly, "fixture: it is still aloft");
    assert!(!a.mobility.rain_grounded, "fixture: grounding is off");
    (fauna.view().ledger.respired_flight_out - before) / n as f64
}

/// **Requirement 3a: the shower's flight cost reads the game-second rate.** A hover costs
/// `× (1 + rain / R₀)` with the rain per game second. One sim rain of R₀ per game second on
/// a 720 s day costs twice the dry hover there, and on a 1,440 s day (twice the game rate)
/// three times. The raw sim rate would give 121× and 61×; the inverse factor far more.
#[test]
fn the_shower_cost_counts_the_rain_per_game_second() {
    let rain = sim_rain(SHOWER_R0, 720.0);
    for (day_s, factor) in [(720.0, 2.0), (1440.0, 3.0)] {
        let dry = flight_paid_per_tick(day_s, 0.0);
        let wet = flight_paid_per_tick(day_s, rain);
        assert!(dry > 0.0, "fixture: a dry hover costs ({dry})");
        // The rain is an f32 sample (relative error ~6e-8); 1e-5 is far inside the gaps.
        assert!((wet / dry - factor).abs() < 1e-5, "day {day_s} s: wet/dry {} for {factor}", wet / dry);
    }
}

/// A hovering mind that records the `Air.rain` channel of every observation.
struct RainReader {
    slot: usize,
    seen: Arc<Mutex<Vec<f64>>>,
}

impl Controller for RainReader {
    fn drive(&mut self, o: &[f64]) -> Response {
        self.seen.lock().unwrap().push(o[self.slot]);
        Response::Bounded(Actions { forward: 0.0, turn: 0.0, feed: 0.0 })
    }
    fn reset(&mut self) {}
}

fn air_rain_slot() -> usize {
    let m = BW.manifest();
    let air = m.modules.iter().find(|x| x.name == "Air").expect("an Air module");
    air.offset + air.channels.iter().position(|c| *c == "rain").expect("an Air.rain channel")
}

/// **Requirement 3b: the flyer's observed rain is the game-second rate over R₀.** One sim
/// rain of a quarter R₀ per game second on a 720 s day reads 0.25 there, and 0.5 on a
/// 1,440 s day. The raw sim rate would read 1 (clamped) on both.
#[test]
fn the_observed_rain_counts_game_seconds() {
    let rain = sim_rain(0.25 * SHOWER_R0, 720.0);
    let slot = air_rain_slot();
    for (day_s, expect) in [(720.0, 0.25), (1440.0, 0.5)] {
        let world = plain(day_s, rain);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(config(None));
        let seen = Arc::new(Mutex::new(Vec::new()));
        hoverer(&mut fauna, &world, Box::new(RainReader { slot, seen: seen.clone() }));
        for _ in 0..12 {
            fauna.step(&world, &mut flora);
        }
        let seen = seen.lock().unwrap();
        assert!(!seen.is_empty(), "fixture: the mind was driven");
        for &r in seen.iter() {
            assert!((r - expect).abs() < 1e-5, "day {day_s} s: Air.rain {r} for {expect}");
        }
    }
}
