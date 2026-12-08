//! **LJ-GROW, independent pass**: "a lanternjaw's reduced feeding ends when it is shed".
//!
//! The rule under test (the package brief, not the implementer's tests): a young lanternjaw's
//! carcass range (`hatchling_carcass_range_fraction`) and carrion throughput
//! (`hatchling_carrion_throughput_fraction`) rise linearly from their hatch value at `body_min`
//! to 1 at ONE shared end, `hatchling_ramp_end_fraction · body_max` (never past `birth_body`);
//! at and above that end the young feeds exactly as an adult does. A NaN or negative knob means
//! no ramp. A config without the key loads the default. The factor never falls as the body
//! grows. Results do not depend on the thread count. The laying gap and the life are main's.
//!
//! Every expectation here is worked by hand from the rule with explicit knob values set in the
//! case; the twin cases compare a reduced young against the same young with no reduction at
//! all (both hatch fractions 1), so they never read a tuned number.

use super::predation_fixture::*;
use crate::{Fauna, FaunaConfig, Food, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const LJ: Founder = Founder::Lanternjaw;

fn close(got: f64, want: f64, tol: f64, what: &str) {
    assert!(got.is_finite(), "{what}: not finite ({got})");
    assert!((got - want).abs() <= tol, "{what}: got {got:.15}, want {want:.15} (tol {tol:e})");
}

// ---------------------------------------------------------------------------------------------
// The factor itself, on a hand-sized lanternjaw: body_min 0.1, body_max 2.0, birth_body 1.0,
// hatch range 0.2, hatch throughput 0.4. With the knob at 0.25 the ramp ends at 0.5.
// ---------------------------------------------------------------------------------------------

fn sized(end_fraction: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.hatchling_carcass_range_fraction = 0.2;
    c.hatchling_carrion_throughput_fraction = 0.4;
    c.hatchling_ramp_end_fraction = end_fraction;
    let core = &mut c.founders[LJ.index()].core;
    core.body_min = 0.1;
    core.body_max = 2.0;
    core.birth_body = 1.0;
    c
}

fn range(c: &FaunaConfig, body: f64) -> f64 {
    c.lanternjaw_juvenile_factor(LJ, body, c.hatchling_carcass_range_fraction)
}

fn throughput(c: &FaunaConfig, body: f64) -> f64 {
    c.digestion_food_factor(LJ, body, Food::Carrion)
}

/// Hatch, midway, just below, exactly at and just above the ramp end, and breeding size. The
/// old rule (ramp to breeding size) gives 0.2 + 0.8 · 0.4/0.9 = 0.556 of the range at 0.5,
/// so the exact 1 there rejects it.
#[test]
fn the_reduced_feeding_rises_from_hatch_to_the_ramp_end_and_is_the_adults_from_there() {
    let c = sized(0.25);
    // At hatch: the hatch fractions.
    close(range(&c, 0.1), 0.2, 1e-12, "range at body_min");
    close(throughput(&c, 0.1), 0.4, 1e-12, "throughput at body_min");
    // Midway (0.3 = halfway from 0.1 to 0.5): 0.2 + 0.5 · 0.8, 0.4 + 0.5 · 0.6.
    close(range(&c, 0.3), 0.6, 1e-12, "range midway");
    close(throughput(&c, 0.3), 0.7, 1e-12, "throughput midway");
    // A millionth below the end: 1 − 0.8 · 1e-6/0.4 and 1 − 0.6 · 1e-6/0.4, still reduced.
    let below = 0.5 - 1e-6;
    close(range(&c, below), 1.0 - 2e-6, 1e-12, "range just below the end");
    close(throughput(&c, below), 1.0 - 1.5e-6, 1e-12, "throughput just below the end");
    assert!(range(&c, below) < 1.0 && throughput(&c, below) < 1.0);
    // At the end, just above it and at breeding size: exactly the adult's.
    for body in [0.5, 0.5 + 1e-9, 0.75, 1.0, 1.5] {
        assert_eq!(range(&c, body), 1.0, "range at body {body}");
        assert_eq!(throughput(&c, body), 1.0, "throughput at body {body}");
    }
    // Only the lanternjaw and only carrion are reduced.
    assert_eq!(c.digestion_food_factor(Founder::Browser, 0.1, Food::Carrion), 1.0, "another lineage");
    assert_eq!(c.lanternjaw_juvenile_factor(Founder::Browser, 0.1, 0.2), 1.0, "another lineage's range");
    for food in Food::ALL.into_iter().filter(|&f| f != Food::Carrion) {
        assert_eq!(c.digestion_food_factor(LJ, 0.1, food), 1.0, "{food:?} is not slowed");
    }
}

/// One end serves both: for several ends and very different hatch fractions, the two factors'
/// progress `(f − at_hatch)/(1 − at_hatch)` is the same at every body, and both reach 1 at the
/// same body. A second, separate end (say the throughput still running to breeding size) fails.
#[test]
fn one_ramp_end_serves_range_and_throughput() {
    for end in [0.1, 0.25, 0.4, 1.0] {
        let mut c = sized(end);
        c.hatchling_carcass_range_fraction = 0.05;
        c.hatchling_carrion_throughput_fraction = 0.7;
        let end_body = (end * 2.0f64).min(1.0);
        for k in 0..=120 {
            let body = 0.1 + f64::from(k) * 0.01;
            let r = (range(&c, body) - 0.05) / 0.95;
            let t = (throughput(&c, body) - 0.7) / 0.3;
            close(r, t, 1e-12, &format!("progress at body {body}, end {end}"));
            let want = if body >= end_body { 1.0 } else { (body - 0.1) / (end_body - 0.1) };
            close(r, want, 1e-12, &format!("linear progress at body {body}, end {end}"));
        }
    }
}

/// Knob bounds: 0, exactly `body_min/body_max`, 1, above 1 (and infinite), negative and NaN.
/// No panic and no NaN out; the readings the rule gives:
/// - 0, negative, NaN, and an end at `body_min`: no ramp, adult feeding from hatching;
/// - 1: the ramp runs to breeding size (the old shape); above 1 is clamped to breeding size.
#[test]
fn the_knob_bounds_give_no_ramp_or_the_ramp_to_breeding_size() {
    let at_min = 0.1 / 2.0; // body_min / body_max
    for end in [0.0, at_min, -0.5, -f64::INFINITY, f64::NAN] {
        let c = sized(end);
        for body in [0.1, 0.2, 0.5, 1.0] {
            assert_eq!(range(&c, body), 1.0, "knob {end}: range at body {body} is the adult's");
            assert_eq!(throughput(&c, body), 1.0, "knob {end}: throughput at body {body} is the adult's");
        }
    }
    // 1 and beyond: the end is breeding size (1.0); midway is 0.55.
    for end in [1.0, 1.5, f64::INFINITY] {
        let c = sized(end);
        close(range(&c, 0.1), 0.2, 1e-12, &format!("knob {end}: range at hatch"));
        close(range(&c, 0.55), 0.6, 1e-12, &format!("knob {end}: range midway to breeding size"));
        close(throughput(&c, 0.55), 0.7, 1e-12, &format!("knob {end}: throughput midway"));
        assert!(range(&c, 0.99) < 1.0, "knob {end}: still reduced just under breeding size");
        assert_eq!(range(&c, 1.0), 1.0, "knob {end}: adult at breeding size");
        assert_eq!(throughput(&c, 1.0), 1.0, "knob {end}: adult at breeding size");
    }
}

/// The law over a bounded grid: finite, between the hatch fraction and 1, and never falling as
/// the body grows, for every knob (including the bad ones) and hatch fraction in [0, 1].
#[test]
fn the_factor_never_falls_as_the_body_grows() {
    for end in [f64::NAN, -1.0, 0.0, 0.05, 0.1, 0.25, 0.5, 1.0, 3.0] {
        for at_hatch in [0.0, 0.15, 0.6, 1.0] {
            let c = sized(end);
            let mut last = f64::NEG_INFINITY;
            for k in 0..=240 {
                let body = f64::from(k) * 0.005; // 0 .. 1.2, below body_min to past breeding size
                let f = c.lanternjaw_juvenile_factor(LJ, body, at_hatch);
                assert!(f.is_finite(), "end {end}, hatch {at_hatch}, body {body}: {f}");
                assert!(f >= at_hatch - 1e-15 && f <= 1.0 + 1e-15, "end {end}, hatch {at_hatch}, body {body}: {f} out of [hatch, 1]");
                assert!(f >= last, "end {end}, hatch {at_hatch}: fell from {last} to {f} at body {body}");
                last = f;
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The public step. A lanternjaw of body_min 0.125, body_max 2.0, birth_body 1.0, not growing;
// hunt scan 4 m; both hatch fractions 0.25; the ramp and the shedding size both at 0.25 of
// body_max = 0.5. A body of 0.5 is just shed: scan 4 m, full throughput. A hostless body of
// 0.4 (between hatch size and the shedding size): progress (0.4 − 0.125)/(0.5 − 0.125) = 11/15,
// factor 0.25 + 0.75 · 11/15 = 0.8, scan 3.2 m.
// ---------------------------------------------------------------------------------------------

/// The young's start: the centre of voxel (16, 6).
const AT: (f64, f64) = (16.5 * VOXEL_M, 6.5 * VOXEL_M);
/// A carcass 3.5 m east (voxel 30): inside the adult's 4 m, outside 3.2 m.
const FAR_VOXEL: u32 = 30;
/// A control carcass 2 m west (voxel 8): inside both scans, away from the far one.
const NEAR_VOXEL: u32 = 8;

fn scene_config(hatch_fraction: f64) -> FaunaConfig {
    let mut c = hunting_config();
    c.hunt.carcass_scan_m = 4.0;
    c.hatchling_carcass_range_fraction = hatch_fraction;
    c.hatchling_carrion_throughput_fraction = hatch_fraction;
    c.hatchling_ramp_end_fraction = 0.25;
    c.parasite_detach_body_fraction = 0.25;
    let p = &mut c.founders[LJ.index()];
    p.core.body_max = 2.0;
    p.core.body_min = 0.125;
    p.core.birth_body = 1.0;
    p.core.birth_cost = 0.3;
    p.core.reproduction.egg_organic = 0.15;
    p.core.growth_max_per_s = 0.0;
    c
}

fn carcass(fauna: &mut Fauna, voxel_x: u32) -> u64 {
    let site = Site { x: voxel_x, y: SURFACE_Y, z: 6 };
    fauna.lay_remains(site, Founder::Blind, 1.0, 0.0, VOXEL_M).expect("a body is laid")
}

/// One hungry, free lanternjaw of `body` at [`AT`] with a little carrion in its stomach.
fn young_in(fauna: &mut Fauna, world: &World, body: f64, at: (f64, f64)) -> u64 {
    let id = introduce(fauna, world, LJ, StartingStores::FULL);
    let teachers = fauna.config().teachers;
    assert!(fauna.set_controller(id, crate::controller::heuristic(LJ, teachers)));
    place(fauna, id, at.0, at.1, EAST);
    let mut a = fauna.body_mut(id);
    a.body = body;
    a.reserve = 0.05 * body;
    a.eating = true;
    a.attached = None;
    a.stomach.pools[Food::Carrion.index()] = Taken { organic: 0.01, mineral: 0.001, energy: 0.02 };
    drop(a);
    id
}

struct Seen {
    near: bool,
    far: bool,
    /// Carrion the stomach lost over the first tick.
    digested: f64,
}

fn scene(body: f64, hatch_fraction: f64) -> Seen {
    let world = clock_off(4417);
    let mut flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(scene_config(hatch_fraction));
    let far = carcass(&mut fauna, FAR_VOXEL);
    let near = carcass(&mut fauna, NEAR_VOXEL);
    let id = young_in(&mut fauna, &world, body, AT);
    let pool0 = fauna.view().animal(id).unwrap().stomach.pools[Food::Carrion.index()].organic;
    fauna.step_with(&world, &mut flora, 1);
    let pool1 = fauna.view().animal(id).expect("alive after one tick").stomach.pools[Food::Carrion.index()].organic;
    // Its first look: the first tick its record holds the control carcass (it is walked
    // toward, west, so the far one only gets farther after).
    let mut first: Option<Vec<u64>> = None;
    for _ in 0..200 {
        let ids: Vec<u64> = fauna.percept(id).map(|p| p.carcass_ids().collect()).unwrap_or_default();
        if ids.contains(&near) {
            first = Some(ids);
            break;
        }
        fauna.step_with(&world, &mut flora, 1);
        assert!(fauna.view().animal(id).is_some(), "fixture: the young died before it looked");
    }
    let ids = first.expect("fixture: the young never scanned for carrion within 200 ticks");
    Seen { near: ids.contains(&near), far: ids.contains(&far), digested: pool0 - pool1 }
}

/// Through `step_with`: the just-shed young (body at the ramp end) finds the carcass 3.5 m
/// away, inside the adult's 4 m; the hostless 0.4 young (scan 3.2 m) does not, though it
/// finds the 2 m one. Over the first tick the shed young digests exactly what the same young
/// with no reduction at all digests; the 0.4 young digests 0.8 of its unreduced twin's.
#[test]
fn a_just_shed_young_finds_and_digests_as_an_adult_and_a_smaller_one_does_not() {
    let shed = scene(0.5, 0.25);
    let shed_adult = scene(0.5, 1.0);
    assert!(shed.near && shed.far, "the shed young sees both carcasses (scan 4 m)");
    assert!(shed_adult.near && shed_adult.far, "fixture: the unreduced twin sees both");
    assert!(shed_adult.digested > 0.0, "fixture: the stomach digests in the first tick");
    close(shed.digested, shed_adult.digested, 1e-12 * shed_adult.digested, "shed young digests as an adult");

    let small = scene(0.4, 0.25);
    let small_adult = scene(0.4, 1.0);
    assert!(small.near, "the hostless 0.4 young sees the carcass 2 m away");
    assert!(!small.far, "the hostless 0.4 young (scan 3.2 m) must not see the carcass 3.5 m away");
    assert!(small_adult.far, "fixture: its unreduced twin (scan 4 m) sees it");
    close(small.digested / small_adult.digested, 0.8, 1e-9, "hostless 0.4 young digests at 0.8 of the adult rate");
}

/// The same scene with both young at once (0.4 on one row, 0.5 on another) gives the same
/// bodies at 1 and at 4 threads.
#[test]
fn the_scene_is_the_same_at_one_and_four_threads() {
    let run = |threads: usize| {
        let world = clock_off(4418);
        let mut flora = Flora::new(FloraConfig::default());
        let mut fauna = Fauna::new(scene_config(0.25));
        carcass(&mut fauna, FAR_VOXEL);
        carcass(&mut fauna, NEAR_VOXEL);
        young_in(&mut fauna, &world, 0.4, AT);
        young_in(&mut fauna, &world, 0.5, (AT.0, 2.5 * VOXEL_M));
        young_in(&mut fauna, &world, 0.2, (AT.0, 10.5 * VOXEL_M));
        for _ in 0..80 {
            fauna.step_with(&world, &mut flora, threads);
        }
        (fauna.animals().to_vec(), fauna.ledger.eaten_carrion_by_founder[LJ.index()], fauna.ledger.digested.organic)
    };
    let one = run(1);
    let four = run(4);
    assert!(!one.0.is_empty(), "fixture: bodies left to compare");
    assert!(one.2 > 0.0, "fixture: something was digested");
    assert_eq!(one.0, four.0, "bodies at 1 and 4 threads");
    assert_eq!(one.1, four.1, "carrion eaten at 1 and 4 threads");
    assert_eq!(one.2, four.2, "digested at 1 and 4 threads");
}

/// A rider inside the ramp takes from its host exactly what the same rider takes with no
/// reduction at all: the host meal does not go through the slowed carrion digestion or the
/// carcass scan. Default lanternjaw and browser; the rider is sized halfway up the ramp.
#[test]
fn a_rider_on_a_host_takes_the_same_whatever_the_hatch_fractions() {
    let run = |hatch_fraction: f64| {
        let world = clock_off(4419);
        let mut flora = Flora::new(FloraConfig::default());
        let mut c = hunting_config();
        c.hatchling_carcass_range_fraction = hatch_fraction;
        c.hatchling_carrion_throughput_fraction = hatch_fraction;
        c.hatchling_ramp_end_fraction = 0.09;
        c.parasite_detach_body_fraction = 0.09;
        c.founders[LJ.index()].core.growth_max_per_s = 0.0;
        let core = c.founders[LJ.index()].core;
        let mut fauna = Fauna::new(c);
        let host = introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
        let rider = introduce(&mut fauna, &world, LJ, StartingStores::FULL);
        let body = core.body_min + 0.5 * (0.09 * core.body_max - core.body_min);
        assert!(body > core.body_min && body < 0.09 * core.body_max, "fixture: the rider is inside the ramp");
        {
            let mut r = fauna.body_mut(rider);
            r.body = body;
            r.reserve = 0.05 * body;
            r.attached = Some(crate::Attachment { host });
            // Its income is its host's tissue only: an introduced body's stomach starts with
            // food that a slowed young digests slower, which is the ramp, not the take.
            for p in r.stomach.pools.iter_mut() {
                *p = Taken { organic: 0.0, mineral: 0.0, energy: 0.0 };
            }
        }
        let r0 = *fauna.view().animal(rider).unwrap();
        for _ in 0..20 {
            fauna.step_with(&world, &mut flora, 1);
        }
        let r1 = *fauna.view().animal(rider).expect("the rider lives");
        let h1 = *fauna.view().animal(host).expect("the host lives");
        assert!(r1.attached.is_some(), "fixture: the rider still rides");
        assert_eq!(r1.stomach.pools[Food::Carrion.index()].organic, 0.0, "fixture: a rider takes no ground carrion");
        assert!(fauna.ledger.parasite_taken_organic > 0.0, "fixture: the rider took from its host");
        assert!(r1.reserve + r1.body != r0.reserve + r0.body, "fixture: the rider's stocks moved");
        (r1.reserve, r1.body, r1.mineral, r1.energy, h1.reserve, h1.body, fauna.ledger.parasite_taken_organic)
    };
    assert_eq!(run(0.25), run(1.0), "a rider's take and its host's loss do not depend on the hatch fractions");
}

// ---------------------------------------------------------------------------------------------
// Config and defaults.
// ---------------------------------------------------------------------------------------------

/// A config without the key loads the default ramp end and nothing else moves; a config with
/// it keeps its value. The default end is the shedding size (the rule's meaning of 0.09).
#[test]
fn a_config_without_the_key_loads_the_default_and_nothing_else_changes() {
    let default = FaunaConfig::default();
    assert_eq!(default.hatchling_ramp_end_fraction, default.parasite_detach_body_fraction, "the ramp ends where riders are shed");

    let toml_doc = "hatchling_carcass_range_fraction = 0.3\n";
    let from_toml: FaunaConfig = toml::from_str(toml_doc).expect("a TOML config without the key loads");
    let mut want = default.clone();
    want.hatchling_carcass_range_fraction = 0.3;
    assert_eq!(from_toml, want, "TOML: default end, the one authored knob, nothing else changed");

    let from_json: FaunaConfig = serde_json::from_str(r#"{"hatchling_carcass_range_fraction": 0.3}"#).expect("JSON without the key loads");
    assert_eq!(from_json, want, "JSON: default end, nothing else changed");

    let with_key: FaunaConfig = toml::from_str("hatchling_ramp_end_fraction = 0.5\n").expect("a TOML config with the key loads");
    let mut want = default;
    want.hatchling_ramp_end_fraction = 0.5;
    assert_eq!(with_key, want, "an authored ramp end is kept");
}

/// The laying gap and the life are main's derivation: 0.35 and 2.0 biological years of the
/// default clocks (14 and 80 world days at the 720 s day and 40-day year). The change does not
/// touch them.
#[test]
fn the_lanternjaw_laying_gap_and_life_are_mains() {
    let clocks = cubarium_voxel::weather::EcologyClocks::DEFAULT;
    let core = FaunaConfig::default().founder(LJ).core;
    let tol = 1e-12 * clocks.bio_year_s;
    close(core.reproduction.birth_interval_s, 0.35 * clocks.bio_year_s, tol, "laying gap, 0.35 bio years");
    close(core.lifespan_median_s, 2.0 * clocks.bio_year_s, tol, "median life, 2 bio years");
}
