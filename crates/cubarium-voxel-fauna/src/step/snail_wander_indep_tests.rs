//! SNAIL-WANDER independent tests. Wrysk, 2026-11-02, on a thirsty ripple-snail with no
//! standing water in its search range: "yeah sure have it wander". The contract read here:
//! thirsty, ashore, on the ground and free with no water in reach, it walks a held leg of
//! `water_wander_leg_m` on a bearing drawn from the sim's seeded randomness, re-picked when
//! the leg ends; water in reach is the ordinary water walk, untouched by the knob; anything
//! that is not such a body (in the water, off the ground, not amphibious) never wanders; a
//! save from before `Mobility::water_wander_goal` loads with no leg.
//!
//! Every knob a case reads is set here on a 25 × 25 flat torus (faces at y = 2, 0.25 m
//! voxels). The implementer's own cases (`water_fields_indep_tests::water_wander_*`) cover
//! sustained travel, knob 0 standing still, a flooded pond taking over, shun/arrival repicks
//! and a whole-layer save round trip; these do not repeat them.
use super::*;
use crate::reflex_test_support::plants;
use crate::{Command, Fauna, FaunaConfig, StartingStores};
use cubarium_voxel::{Command as Edit, Config, Material, Topology, World};
use cubarium_voxel_flora::{Flora, Site};

const V: f64 = 0.25;
const SNAIL: Founder = Founder::RippleSnail;
/// The water reflex's own reach; kept apart from every leg length so a leg drawn at the
/// search radius instead of the knob shows.
const SEARCH_M: f64 = 1.0;
const LEG: f64 = 1.5;
/// A face's centre is within half a voxel diagonal of any point in its column.
const HALF_DIAG: f64 = V * std::f64::consts::FRAC_1_SQRT_2;

/// Today's flat floor (`reflex_test_support::flat`) under an explicit world seed.
fn floor(seed: u64) -> World {
    let mut w = World::empty(Config {
        width: 25,
        height: 12,
        depth: 25,
        voxel_m: V,
        topology: Topology::Torus,
        seed,
        ..Config::default()
    });
    for x in 0..25 {
        for z in 0..25 {
            for y in 1..=2 {
                w.apply(Edit::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn centre(s: Site) -> (f64, f64) {
    ((f64::from(s.x) + 0.5) * V, (f64::from(s.z) + 0.5) * V)
}

fn face(x: u32, z: u32) -> Site {
    Site { x, y: 2, z }
}

/// A walking snail lineage that only the water rule moves: no roam, no graze walks, no
/// drowning of its clock, one-voxel steps, always awake.
fn config(leg: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.maps.water_fields = true;
    c.teachers.route_detour = 3.0;
    let p = &mut c.founders[SNAIL.index()];
    p.water_margin_m = 0.0;
    p.step_up_m = V;
    p.step_down_m = V;
    p.climbs_walls = false;
    p.active = crate::Activity::Always;
    p.cruise_body_lengths_per_s = 4.0;
    let am = p.amphibious.as_mut().expect("the ripple-snail is amphibious");
    am.on_land = true;
    am.water_search_m = SEARCH_M;
    am.water_wander_leg_m = leg;
    am.roam_search_m = 0.0;
    am.step_moisture_min = 0.0;
    am.graze_give_up = 0.0;
    am.return_fraction = 0.1;
    am.day_return_fraction = 0.1;
    am.lethal_fraction = 2.0;
    am.dry_ground_s = 1000.0;
    c
}

/// A reflex-only teacher: any movement is a reflex's.
struct Idle;

impl crate::Controller for Idle {
    fn drive(&mut self, _: &[f64]) -> crate::Response {
        crate::Response::Bounded(Actions::default())
    }
    fn reset(&mut self) {}
    fn layer(&self) -> crate::Layer { crate::Layer::Heuristic }
}

/// A thirsty body of `founder` ashore at column `at`; returns its id.
fn add(f: &mut Fauna, w: &World, at: (u32, u32), founder: Founder) -> u64 {
    let before = f.animals().len();
    assert!(f.apply(w, Command::IntroduceFounder {
        x: i64::from(at.0), z: at.1, founder, stores: StartingStores::FULL, heading_rad: 0.0,
    }));
    let id = f.animals()[before].id;
    assert!(f.set_controller(id, Box::new(Idle)));
    let mut a = f.body_mut(id);
    a.mobility.ashore = true;
    a.mobility.thirsty = true;
    a.mobility.dryness = 0.5;
    a.mobility.retract_ticks = 0;
    a.mobility.mode = crate::MobilityMode::Ground;
    a.state = State::Resting;
    a.eating = false;
    drop(a);
    id
}

fn layer(c: FaunaConfig) -> Fauna {
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    f
}

fn warm(f: &mut Fauna, w: &World, flora: &Flora) {
    crate::maps::warm(f.core_mut(), &w.view(), &flora.view(), &[true; Founder::COUNT]);
}

/// One water-reflex sample of body `i` at the frozen point.
fn sample(f: &mut Fauna, w: &World, flora: &Flora, i: usize) -> Option<(Actions, Option<u64>)> {
    warm(f, w, flora);
    f.lane(|f| water_reflex(f, i, &w.view(), &flora.view()))
}

/// The held leg's offset from the body's pose, metres (wrapped).
fn leg_offset(f: &Fauna, w: &World, i: usize) -> (f64, f64) {
    let a = &f.animals()[i];
    let goal = a.mobility.water_wander_goal.expect("a held leg");
    let (gx, gz) = centre(goal);
    w.config().wrap_m().delta((a.pose.x, a.pose.z), (gx, gz))
}

/// The leg is `water_wander_leg_m` long, not the search radius or a voxel count: each drawn
/// goal's centre lies one leg from the body, within the half-diagonal of its column, on the
/// floor it stands on. Two leg lengths, neither the search radius.
#[test]
fn snail_wander_indep_leg_goal_lies_one_knob_length_away() {
    for leg in [0.75, LEG] {
        let w = floor(7);
        let flora = plants();
        let mut f = layer(config(leg));
        // One by the x and z seams of the torus: the leg is measured around it.
        for at in [(12, 12), (1, 23)] {
            add(&mut f, &w, at, SNAIL);
        }
        for i in 0..2 {
            assert!(sample(&mut f, &w, &flora, i).is_some(), "leg {leg}, body {i}: it walks");
            let a = f.animals()[i];
            let goal = a.mobility.water_wander_goal.expect("a held leg");
            assert_eq!(goal.y, a.site.y, "the goal is on its own floor");
            let (dx, dz) = leg_offset(&f, &w, i);
            let d = dx.hypot(dz);
            assert!((d - leg).abs() <= HALF_DIAG + 1e-9,
                "leg {leg}, body {i}: goal {goal:?} is {d} m off, want {leg} ± {HALF_DIAG}");
        }
    }
}

/// The bearing is the sim's seeded randomness, keyed per animal: in one world the snails
/// draw different bearings, another world seed draws another set, and across them the
/// bearings are spread (a fixed heading, or one shared by every body, fails).
#[test]
fn snail_wander_indep_bearing_varies_by_animal_and_by_seed() {
    let spots = [(3, 3), (3, 15), (15, 3), (15, 15)];
    let draw = |seed: u64| -> Vec<(f64, f64)> {
        let w = floor(seed);
        let flora = plants();
        let mut f = layer(config(LEG));
        for &at in &spots {
            add(&mut f, &w, at, SNAIL);
        }
        (0..spots.len()).map(|i| {
            assert!(sample(&mut f, &w, &flora, i).is_some(), "seed {seed}, body {i}: it walks");
            leg_offset(&f, &w, i)
        }).collect()
    };
    let a = draw(11);
    let b = draw(12);
    let same = |p: (f64, f64), q: (f64, f64)| (p.0 - q.0).abs() < 1e-9 && (p.1 - q.1).abs() < 1e-9;
    assert!(a.iter().skip(1).any(|&o| !same(o, a[0])), "animals share one bearing: {a:?}");
    assert!(a.iter().zip(&b).any(|(&p, &q)| !same(p, q)), "the world seed does not enter: {a:?} vs {b:?}");
    let mut octants: Vec<i64> = a.iter().chain(&b)
        .map(|&(dx, dz)| (dx.atan2(dz).rem_euclid(std::f64::consts::TAU) / (std::f64::consts::TAU / 8.0)).floor() as i64)
        .collect();
    octants.sort_unstable();
    octants.dedup();
    assert!(octants.len() >= 3, "8 draws fall in {} octants: {a:?} {b:?}", octants.len());
}

/// Same world, same seed, same layer: the same walk, tick by tick (no unseeded randomness).
#[test]
fn snail_wander_indep_same_seed_walks_the_same_path() {
    let run = || {
        let w = floor(5);
        let mut flora = plants();
        let mut f = layer(config(LEG));
        let id = add(&mut f, &w, (12, 12), SNAIL);
        (0..60).map(|_| {
            f.step(&w, &mut flora);
            let a = f.view().animal(id).copied().expect("alive");
            (a.pose.x, a.pose.z, a.mobility.water_wander_goal)
        }).collect::<Vec<_>>()
    };
    let (p, q) = (run(), run());
    assert!(p.iter().any(|t| t.2.is_some()), "fixture: it wandered");
    assert_eq!(p, q);
}

/// On an open floor nothing blocks a leg, so it is held until the body stands on its goal
/// face and only then re-picked: never redrawn mid-leg, and more than one leg is walked.
#[test]
fn snail_wander_indep_leg_is_held_until_its_face_is_reached() {
    let w = floor(3);
    let mut flora = plants();
    let mut f = layer(config(LEG));
    let id = add(&mut f, &w, (12, 12), SNAIL);
    let mut prev: Option<(Site, Option<Site>)> = None;
    let (mut ends, mut ticks_held) = (0, 0);
    for t in 0..400 {
        f.step(&w, &mut flora);
        let a = f.view().animal(id).copied().expect("alive");
        let goal = a.mobility.water_wander_goal;
        // Its first controller sample draws a leg; from then on, still thirsty with no water
        // in reach, it always holds one.
        if prev.is_none() && goal.is_none() {
            assert!(t < 20, "no leg drawn in {t} ticks");
            continue;
        }
        assert!(goal.is_some(), "tick {t}: thirsty with no water in reach, it holds a leg");
        if let Some((site, Some(old))) = prev {
            if goal == Some(old) {
                ticks_held += 1;
            } else {
                // Re-picked: the body this sample read stood on the old goal.
                assert_eq!(site, old, "tick {t}: leg {old:?} dropped from {site:?} before arrival");
                ends += 1;
            }
        }
        prev = Some((a.site, goal));
    }
    assert!(ends >= 2, "legs end and new ones start: {ends} ends over 400 ticks");
    assert!(ticks_held > 10 * ends, "held across ticks: {ticks_held} held ticks, {ends} ends");
}

/// With water in reach the knob changes nothing: the thirsty walk to the pond is the same
/// tick by tick at leg 0 (the old behaviour) and leg 1.5, and no leg is ever held.
#[test]
fn snail_wander_indep_water_in_reach_is_the_same_walk_at_any_leg() {
    let run = |leg: f64| {
        let mut w = floor(9);
        let pond = face(12, 15);
        let cell = w.config().voxel_volume();
        w.apply(Edit::AddWater { x: 12, y: 3, z: 15, volume_m3: cell });
        assert!(w.view().standing_depth_m(i64::from(pond.x), pond.y, pond.z) > 0.0, "fixture: pond");
        let mut flora = plants();
        let mut f = layer(config(leg));
        let id = add(&mut f, &w, (12, 12), SNAIL);
        (0..40).map(|t| {
            f.step(&w, &mut flora);
            let a = f.view().animal(id).copied().expect("alive");
            assert!(a.mobility.water_wander_goal.is_none(), "leg {leg}, tick {t}: water in reach, no wander");
            (a.pose.x, a.pose.z)
        }).collect::<Vec<_>>()
    };
    let (old, new) = (run(0.0), run(LEG));
    let first = old.first().copied().expect("ticks");
    let last = old.last().copied().expect("ticks");
    assert!(last.1 - first.1 > V, "fixture: it walks toward the pond: {first:?} -> {last:?}");
    assert_eq!(old, new);
}

/// Only a thirsty snail ashore on the ground wanders: in the water or on a wall it walks no
/// leg, and one back in the water (it found water) drops the leg it held.
#[test]
fn snail_wander_indep_no_leg_in_the_water_or_off_the_ground() {
    let w = floor(4);
    let flora = plants();
    let cases: [(&str, fn(&mut crate::Animal), bool); 2] = [
        ("in the water", |a| a.mobility.ashore = false, true),
        ("on a wall", |a| a.mobility.mode = crate::MobilityMode::Wall, false),
    ];
    for (name, change, drops) in cases {
        let mut f = layer(config(LEG));
        let id = add(&mut f, &w, (12, 12), SNAIL);
        assert!(sample(&mut f, &w, &flora, 0).is_some(), "fixture: ashore it wanders");
        assert!(f.animals()[0].mobility.water_wander_goal.is_some());
        let mut b = f.body_mut(id);
        change(&mut b);
        drop(b);
        assert!(sample(&mut f, &w, &flora, 0).is_none(), "{name}: no wander walk");
        if drops {
            assert!(f.animals()[0].mobility.water_wander_goal.is_none(), "{name}: the held leg is dropped");
        }
    }
}

/// The wander is the land snail's: a thirsty non-amphibious walker, and an amphibious
/// lineage not allowed on land, draw no leg.
#[test]
fn snail_wander_indep_other_bodies_never_wander() {
    let w = floor(4);
    let flora = plants();
    let c = config(LEG);
    assert!(c.founder(Founder::Browser).amphibious.is_none(), "fixture: the browser is not amphibious");
    let mut f = layer(c);
    add(&mut f, &w, (12, 12), Founder::Browser);
    assert!(sample(&mut f, &w, &flora, 0).is_none(), "a thirsty browser does not wander");
    assert!(f.animals()[0].mobility.water_wander_goal.is_none());

    let mut c = config(LEG);
    c.founders[SNAIL.index()].amphibious.as_mut().expect("amphibious").on_land = false;
    let mut f = layer(c);
    add(&mut f, &w, (12, 12), SNAIL);
    assert!(sample(&mut f, &w, &flora, 0).is_none(), "a water-only lineage does not wander");
    assert!(f.animals()[0].mobility.water_wander_goal.is_none());
}

/// A body saved before the field existed (its named state without `water_wander_goal`)
/// loads through the state codec with no leg and every other field as saved.
#[test]
fn snail_wander_indep_state_saved_without_the_field_loads_with_no_leg() {
    let w = floor(4);
    let flora = plants();
    let mut f = layer(config(LEG));
    add(&mut f, &w, (12, 12), SNAIL);
    assert!(sample(&mut f, &w, &flora, 0).is_some());
    let held = f.animals()[0].mobility;
    assert!(held.water_wander_goal.is_some(), "fixture: a leg is held");
    let doc: ciborium::Value = cubarium_voxel::statecodec::decode(&cubarium_voxel::statecodec::encode(&held))
        .expect("named state reads as a value");
    let ciborium::Value::Map(mut fields) = doc else { panic!("Mobility saves as a map: {doc:?}") };
    let n = fields.len();
    fields.retain(|(k, _)| k.as_text() != Some("water_wander_goal"));
    assert_eq!(fields.len(), n - 1, "fixture: the field is saved by name");
    let old = cubarium_voxel::statecodec::encode(&ciborium::Value::Map(fields));
    let loaded: crate::Mobility = cubarium_voxel::statecodec::decode(&old).expect("an older save loads");
    assert_eq!(loaded, crate::Mobility { water_wander_goal: None, ..held });
}
