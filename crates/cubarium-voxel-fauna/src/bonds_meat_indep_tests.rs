//! **BONDS-MEAT, independent contracts** (written from the brief's five requirements, not from
//! the package's own test): a give-up elsewhere does not hide a carcass from the meal.
//!
//! A Veilhound that gives something up marks the place fruitless: its patrol after an empty
//! wait, its carrion trail after a scent that led nowhere, its meal step after a walk to a
//! carcass that did not arrive. Only the last says anything about a carcass lying there.
//!
//! 1. A hungry hound with a carcass in its scan, at a place it marked fruitless through a patrol
//!    or a trail give-up before the carcass lay there, goes to it and eats (its stomach rises).
//! 2. A carcass its own meal step gave up stays skipped by that hound.
//! 3. The patrol and the trail honour every mark, the meal's included, while it lasts.
//! 4. A mark's origin survives a save and load.
//! 5. One hound's marks do not hide a carcass from a packmate.
//!
//! Every mark here is made by the rule that makes it in play (the trail's give-up through
//! `carrion_trail`, the patrol's through `hunt::steer` waiting on a patch, the meal's through
//! `hunt::meal_step` walking to a carcass), never written into memory by hand. The meal's
//! give-up is reached by setting `patrol_give_up_s` under one controller period for the one
//! walk sample, then putting it back far above the walk. Whole-tick scenes then watch a hungry
//! hound on its own heuristic, neutral temperament. Every knob a case relies on is set here; no
//! tuned default is asserted; "no bite" is judged against twice the time the same scene without
//! a mark took. A child of `tactics_tests`.

use super::fixture::{EAST, LANE_Z, SURFACE_Y, VOXEL_M, WEST, clock_off, hunter, hunting_config, place};
use crate::perception::Percept;
use crate::{Activity, Fauna, FaunaConfig, Founder, HuntMode, ScentChannel, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site};
use std::sync::Arc;

const VH: Founder = Founder::Chorister;
const LJ: Founder = Founder::Lanternjaw;
/// The carcass scan set for these cases, metres (the walk below is under a third of it).
const SCAN_M: f64 = 6.0;
/// How near a mark a place is held fruitless, metres.
const RADIUS_M: f64 = 1.0;
/// How long a mark lasts, seconds: far past any watch here.
const MEMORY_S: f64 = 600.0;
/// The meal walk's give-up while a scene is watched, seconds: far past the walk.
const GIVE_UP_S: f64 = 30.0;
/// The face a carcass lies on (column 16, row 6: x 4.125 m, z 1.625 m at its centre).
const SPOT: Site = Site { x: 16, y: SURFACE_Y, z: 6 };
/// Where the watched hound starts: 1.9 m east of the spot, facing it (out of its mouth's reach).
const START: (f64, f64) = (6.0, LANE_Z);
/// The den the group is founded on (x 6.125 m).
const DEN: Site = Site { x: 24, y: SURFACE_Y, z: 6 };

fn centre(s: Site) -> (f64, f64) {
    ((f64::from(s.x) + 0.5) * VOXEL_M, (f64::from(s.z) + 0.5) * VOXEL_M)
}

/// Every lineage awake on the fixture's on/off rhythms; the meal rule on, the patrol off (on
/// only while a case makes a patrol give-up), the carrion trail on with a 1 s give-up and a 1 m
/// shun; the scan, the mark radius and memory, and the meal walk's give-up as above.
fn config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    let h = &mut c.hunt;
    h.meal_first = true;
    h.patrol = false;
    h.patrol_explore = 0.0;
    h.success_boost = 0.0;
    h.carcass_scan_m = SCAN_M;
    h.fruitless_radius_m = RADIUS_M;
    h.fruitless_memory_s = MEMORY_S;
    h.patrol_give_up_s = GIVE_UP_S;
    h.patch_wait_s = 1.0;
    h.carrion_scent = true;
    h.carrion_trail_give_up_s = 1.0;
    h.carrion_trail_shun_m = 1.0;
    c
}

fn animal(f: &Fauna, id: u64) -> crate::Animal {
    *f.view().animal(id).expect("alive")
}

fn index(f: &Fauna, id: u64) -> usize {
    f.animals().iter().position(|a| a.id == id).expect("a live body")
}

fn period(founder: Founder) -> u64 {
    founder.manifest().cadence_ticks().max(1)
}

fn own_heuristic(f: &mut Fauna, id: u64, founder: Founder) {
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(founder, teachers));
    f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
}

/// Hungry: an empty stomach, a full reserve (no emergency), the eating latch on.
fn hungry(f: &mut Fauna, id: u64) {
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.reserve = cap;
    m.eating = true;
}

/// Whether `id` holds `(x, z)` fruitless now (any mark).
fn marked(f: &Fauna, id: u64, (x, z): (f64, f64), world: &World) -> bool {
    animal(f, id).hunt.is_fruitless(&f.config.hunt, x, z, f.tick, world.config().wrap_m())
}

fn lay_carcass(f: &mut Fauna) -> u64 {
    f.lay_remains(SPOT, Founder::Blind, 0.5, 0.0, VOXEL_M).expect("a body is laid")
}

// ------------------------------------------------------------------ the three give-ups

/// Hound `id`'s senses hold one carrion reading: `level`, its gradient pointing east.
fn smells(f: &mut Fauna, id: u64, level: f64) {
    let mut p = Percept::default();
    p.tick = f.tick;
    p.scent[ScentChannel::Carrion.index()] = crate::scent::ScentReading { level, gx: 1.0, gz: 0.0 };
    f.side_mut(|s| {
        s.percepts.insert(id, p);
    });
}

/// One sample of the trail rule for hound `id`, a controller period after the last.
fn trail_sample(f: &mut Fauna, world: &World, id: u64) -> Option<(f64, f64)> {
    f.tick += period(VH);
    let i = index(f, id);
    let ring = world.config().wrap_m();
    f.lane(|cx| super::super::carrion_trail(cx, i, ring))
}

/// **The trail's give-up** where hound `id` stands: it smells carrion up a gradient each sample
/// until the trail rule gives the trail up.
fn trail_give_up(f: &mut Fauna, world: &World, id: u64) {
    assert!(crate::perception::follows_carrion(&f.config, VH), "fixture: the Veilhound follows carrion");
    let floor = f.config.founder(VH).senses.smell_min;
    let period_s = period(VH) as f64 * cubarium_voxel::DT;
    let bound = (f.config.hunt.carrion_trail_give_up_s / period_s).ceil() as usize + 4;
    let before = f.ledger.carrion_trail_give_ups;
    let mut took = 0;
    for _ in 0..bound {
        smells(f, id, 2.0 * floor.max(1e-9));
        if trail_sample(f, world, id).is_none() {
            break;
        }
        took += 1;
    }
    assert!(took > 0, "fixture: it took the trail");
    assert_eq!(f.ledger.carrion_trail_give_ups, before + 1, "fixture: the trail was given up within {bound} samples");
}

/// **The patrol's give-up** at `p`: hound `id` waiting on the patch `p` (the patrol on for
/// this alone), no prey about, until the wait runs out.
fn patrol_give_up(f: &mut Fauna, world: &World, flora: &Flora, id: u64, p: (f64, f64)) {
    let founder = animal(f, id).founder.expect("a founder");
    let was = f.config.hunt.patrol;
    Arc::make_mut(&mut f.config).hunt.patrol = true;
    {
        let mut m = f.body_mut(id);
        m.hunt.mode = HuntMode::Wait;
        m.hunt.patch = p;
        m.hunt.samples = 0;
    }
    let period_s = period(founder) as f64 * cubarium_voxel::DT;
    let bound = (f.config.hunt.patch_wait_s / period_s).ceil() as usize + 4;
    let mut done = false;
    for _ in 0..bound {
        f.tick += period(founder);
        let i = index(f, id);
        let (view, fv) = (world.view(), flora.view());
        let _ = f.lane(|cx| crate::hunt::steer(cx, i, &view, &fv, None));
        if marked(f, id, p, world) {
            done = true;
            break;
        }
    }
    Arc::make_mut(&mut f.config).hunt.patrol = was;
    assert!(done, "fixture: the patrol's wait on the patch ran out and marked it within {bound} samples");
}

/// **The meal's give-up** of the carcass at [`SPOT`]: hound `id`, out of its mouth's reach and
/// standing still, walks to it for one sample under a give-up shorter than a sample, and gives
/// it up. The walk's give-up is put back after.
fn meal_give_up(f: &mut Fauna, world: &World, id: u64) {
    let founder = animal(f, id).founder.expect("a founder");
    let keep = f.config.hunt.patrol_give_up_s;
    Arc::make_mut(&mut f.config).hunt.patrol_give_up_s = 1e-6;
    let (mut walked, mut gave_up) = (false, false);
    for _ in 0..4 {
        f.tick += period(founder);
        let i = index(f, id);
        match f.lane(|cx| crate::hunt::meal_step(cx, i, &world.view())) {
            Some(_) => walked = true,
            None => {
                gave_up = true;
                break;
            }
        }
    }
    Arc::make_mut(&mut f.config).hunt.patrol_give_up_s = keep;
    assert!(walked && gave_up, "fixture: the meal step walked to the carcass (walked {walked}) and gave it up ({gave_up})");
    assert!(marked(f, id, centre(SPOT), world), "fixture: the meal's give-up marked the carcass's place");
}

// ------------------------------------------------------------------ the Veilhound scene

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    None,
    Trail,
    Patrol,
    Meal,
}

struct Scene {
    world: World,
    f: Fauna,
    flora: Flora,
    hounds: Vec<u64>,
}

/// `size` grown Veilhounds founded on [`DEN`], hungry, on their heuristics; the first at
/// [`START`] facing the spot. `mark` is made by the first hound: a trail or patrol give-up
/// standing on the spot before the carcass is laid there, or the meal's give-up of the carcass
/// from [`START`] after.
fn scene(size: usize, mark: Mark) -> Scene {
    let world = clock_off(41);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    f.set_births_enabled(false);
    let hounds = f.found_group(&world, DEN, VH, StartingStores::FULL, WEST, size);
    assert_eq!(hounds.len(), size, "fixture: the group");
    for &id in &hounds {
        own_heuristic(&mut f, id, VH);
        hungry(&mut f, id);
    }
    let a = hounds[0];
    let p = centre(SPOT);
    match mark {
        Mark::Trail => {
            place(&mut f, a, p.0, p.1, WEST);
            trail_give_up(&mut f, &world, a);
        }
        Mark::Patrol => {
            place(&mut f, a, p.0, p.1, WEST);
            patrol_give_up(&mut f, &world, &flora, a, p);
        }
        Mark::None | Mark::Meal => {}
    }
    place(&mut f, a, START.0, START.1, WEST);
    assert!(f.view().remains.is_empty(), "fixture: no carcass before the one laid now");
    lay_carcass(&mut f);
    if mark == Mark::Meal {
        meal_give_up(&mut f, &world, a);
    }
    assert_eq!(marked(&f, a, p, &world), mark != Mark::None, "fixture: the spot is marked exactly when the case marks it");
    hungry(&mut f, a);
    Scene { world, f, flora, hounds }
}

/// Steps at most `max` ticks; the tick `id`'s stomach first holds more than when the watch began.
fn first_bite(s: &mut Scene, id: u64, max: u32) -> Option<u32> {
    let s0 = animal(&s.f, id).stomach.organic();
    for t in 1..=max {
        s.f.step_with(&s.world, &mut s.flora, 1);
        if animal(&s.f, id).stomach.organic() > s0 {
            return Some(t);
        }
    }
    None
}

/// Ticks for a walk of `d_m` at the Veilhound's cruise three times over, plus 3 s to turn and
/// start.
fn walk_bound(f: &Fauna, d_m: f64) -> u32 {
    let cruise = f.config.manifest(VH).cruise_m_per_s;
    (3.0 * d_m / cruise * f64::from(crate::TICK_HZ)).ceil() as u32 + 3 * crate::TICK_HZ
}

fn start_gap() -> f64 {
    let p = centre(SPOT);
    (START.0 - p.0).hypot(START.1 - p.1)
}

/// The scene without a mark: the hound eats, and the tick it first bit (the yardstick for
/// "not in the same time").
fn unmarked_bite() -> u32 {
    let mut s = scene(1, Mark::None);
    let bound = walk_bound(&s.f, start_gap());
    let id = s.hounds[0];
    first_bite(&mut s, id, bound).unwrap_or_else(|| panic!("fixture: unmarked, the hungry hound reaches the carcass and eats within {bound} ticks"))
}

// ------------------------------------------------------------------ 1: other give-ups

/// **Requirement 1, the trail.** The hound gave a carrion trail up standing on the spot, then a
/// carcass came to lie there: hungry, it walks over from [`START`] and its stomach rises.
#[test]
fn a_trail_given_up_where_a_carcass_later_lies_does_not_hide_it() {
    let mut s = scene(1, Mark::Trail);
    let bound = walk_bound(&s.f, start_gap());
    let id = s.hounds[0];
    let eaten0 = s.f.ledger.eaten_carrion_by_founder[VH.index()];
    let bit = first_bite(&mut s, id, bound);
    assert!(bit.is_some(), "the hound eats the carcass lying on its spent trail's place within {bound} ticks");
    assert!(s.f.ledger.eaten_carrion_by_founder[VH.index()] > eaten0, "what it swallowed was carrion");
}

/// **Requirement 1, the patrol.** The hound's patrol waited on the spot and gave it up, then a
/// carcass came to lie there: hungry, it walks over and its stomach rises.
#[test]
fn a_patch_the_patrol_gave_up_where_a_carcass_later_lies_does_not_hide_it() {
    let mut s = scene(1, Mark::Patrol);
    let bound = walk_bound(&s.f, start_gap());
    let id = s.hounds[0];
    let eaten0 = s.f.ledger.eaten_carrion_by_founder[VH.index()];
    let bit = first_bite(&mut s, id, bound);
    assert!(bit.is_some(), "the hound eats the carcass lying on its patrol's empty patch within {bound} ticks");
    assert!(s.f.ledger.eaten_carrion_by_founder[VH.index()] > eaten0, "what it swallowed was carrion");
}

// ------------------------------------------------------------------ 2: the meal's own

/// **Requirement 2.** The hound's meal step walked to the carcass and gave it up: in twice the
/// time the unmarked hound took to reach and eat it, this one has not eaten.
#[test]
fn a_carcass_the_meal_step_gave_up_stays_skipped_by_that_hound() {
    let t0 = unmarked_bite();
    let mut s = scene(1, Mark::Meal);
    let id = s.hounds[0];
    assert_eq!(first_bite(&mut s, id, 2 * t0), None, "the hound that gave the carcass up does not eat it in {} ticks (unmarked: {t0})", 2 * t0);
    assert!(marked(&s.f, id, centre(SPOT), &s.world), "its mark still stands");
}

// ------------------------------------------------------------------ 3: patrol and trail honour every mark

/// A flora litter patch on the 2 × 2 faces around `(x_m, z_m)`.
fn litter_at(flora: &mut Flora, x_m: f64, z_m: f64) {
    let (cx, cz) = ((x_m / VOXEL_M).round() as u32, (z_m / VOXEL_M).round() as u32);
    for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert!(flora.deposit(
            Site { x: cx + dx - 1, y: SURFACE_Y, z: cz + dz - 1 },
            Deposit { kind: DepositKind::Litter, organic: 1.0, mineral: 0.02, energy: 2.0 },
        ));
    }
}

/// **Requirement 3, the patrol.** A hungry lanternjaw patroller (the patrol's patch choice is
/// the one rule every patroller uses) at x 4 m between two equal litter patches: P 2 m west
/// (on [`SPOT`]), Q 3 m east. Unmarked it picks P, the nearer. With P marked by its patrol's
/// empty wait, or by its meal step giving up a carcass lying on P, it picks Q; once the mark
/// has lapsed it picks P again.
#[test]
fn the_patrol_avoids_a_patch_marked_by_any_give_up_while_the_mark_lasts() {
    let p = (2.0, LANE_Z);
    let q = (7.0, LANE_Z);
    let near = |(x, z): (f64, f64), (tx, tz): (f64, f64)| {
        let (dx, dz) = crate::pose::wrapped_delta(x, z, tx, tz, cubarium_voxel::WrapM::ring(48.0 * VOXEL_M, f64::INFINITY));
        dx.hypot(dz) <= 1.0
    };
    for mark in [Mark::None, Mark::Patrol, Mark::Meal] {
        let world = clock_off(43);
        let mut flora = Flora::new(FloraConfig::default());
        let mut c = config();
        c.hunt.patrol = true;
        c.hunt.cue_scan_m = 8.0;
        c.hunt.patch_m = 1.0;
        c.hunt.patch_min_hop_m = 0.5;
        c.hunt.patch_scent_weight = 0.0;
        let mut f = Fauna::new(c);
        f.set_births_enabled(false);
        litter_at(&mut flora, p.0, p.1);
        litter_at(&mut flora, q.0, q.1);
        let lj = super::fixture::introduce(&mut f, &world, LJ, super::fixture::HUNTING);
        own_heuristic(&mut f, lj, LJ);
        hungry(&mut f, lj);
        place(&mut f, lj, 4.0, LANE_Z, WEST);
        let carcass = Site { x: (p.0 / VOXEL_M) as u32, y: SURFACE_Y, z: (p.1 / VOXEL_M) as u32 };
        match mark {
            Mark::Patrol => patrol_give_up(&mut f, &world, &flora, lj, p),
            Mark::Meal => {
                f.lay_remains(carcass, Founder::Blind, 0.5, 0.0, VOXEL_M).expect("a body is laid");
                let keep = f.config.hunt.patrol_give_up_s;
                Arc::make_mut(&mut f.config).hunt.patrol_give_up_s = 1e-6;
                let (mut walked, mut gave_up) = (false, false);
                for _ in 0..4 {
                    f.tick += period(LJ);
                    let i = index(&f, lj);
                    match f.lane(|cx| crate::hunt::meal_step(cx, i, &world.view())) {
                        Some(_) => walked = true,
                        None => {
                            gave_up = true;
                            break;
                        }
                    }
                }
                Arc::make_mut(&mut f.config).hunt.patrol_give_up_s = keep;
                assert!(walked && gave_up, "fixture: the lanternjaw's meal step walked to the carcass on P and gave it up");
            }
            Mark::None | Mark::Trail => {}
        }
        assert_eq!(marked(&f, lj, p, &world), mark != Mark::None, "fixture: P marked exactly when the case marks it ({mark:?})");
        place(&mut f, lj, 4.0, LANE_Z, WEST);
        let i = index(&f, lj);
        let h = hunter(&f);
        let pick = f.lane(|cx| crate::hunt::choose_patch(cx, i, &world.view(), &flora.view(), &h));
        if mark == Mark::None {
            assert!(near(pick, p), "fixture: unmarked, the patrol takes the nearer patch P: {pick:?}");
            continue;
        }
        assert!(near(pick, q), "with P marked by the {mark:?} give-up, the patrol takes Q: {pick:?}");
        f.tick += cubarium_voxel::ticks_at_least_one(MEMORY_S) + 1;
        assert!(!marked(&f, lj, p, &world), "fixture: the mark has lapsed");
        let i = index(&f, lj);
        let again = f.lane(|cx| crate::hunt::choose_patch(cx, i, &world.view(), &flora.view(), &h));
        assert!(near(again, p), "once the {mark:?} mark lapses the patrol takes P again: {again:?}");
    }
}

/// **Requirement 3, the trail.** A hound standing where its meal step gave a carcass up,
/// smelling carrion up a gradient, takes no trail from there; the same hound in the same place
/// with no give-up behind it does.
#[test]
fn the_trail_shuns_the_place_of_a_meal_give_up() {
    for mark in [Mark::None, Mark::Meal] {
        let mut s = scene(1, mark);
        let id = s.hounds[0];
        let p = centre(SPOT);
        place(&mut s.f, id, p.0, p.1, EAST);
        let floor = s.f.config.founder(VH).senses.smell_min;
        let samples = s.f.ledger.carrion_trail_samples;
        smells(&mut s.f, id, 2.0 * floor.max(1e-9));
        let to = trail_sample(&mut s.f, &s.world, id);
        match mark {
            Mark::None => assert!(to.is_some(), "fixture: unmarked, it takes the trail from there"),
            _ => {
                assert_eq!(to, None, "on the place its meal gave up, it takes no trail");
                assert_eq!(s.f.ledger.carrion_trail_samples, samples, "no trail sample booked");
            }
        }
    }
}

// ------------------------------------------------------------------ 4: save and load

/// **Requirement 4.** The meal-mark scene and the trail-mark scene, each saved and loaded
/// before the watch (heuristics and the hunger put back; the config read back with the knobs
/// set here): the meal's mark still hides the carcass (no bite in twice the unmarked time); the
/// trail's still does not (it eats).
#[test]
fn a_marks_origin_survives_a_save_and_load() {
    let t0 = unmarked_bite();
    for mark in [Mark::Meal, Mark::Trail] {
        let s = scene(1, mark);
        let id = s.hounds[0];
        let bytes = s.f.save();
        let mut f = Fauna::load_in_world(&bytes, &s.world).expect("the layer loads");
        assert_eq!(
            (f.config.hunt.fruitless_radius_m, f.config.hunt.carcass_scan_m, f.config.hunt.patrol_give_up_s, f.config.hunt.meal_first),
            (RADIUS_M, SCAN_M, GIVE_UP_S, true),
            "fixture: the knobs come back with the layer"
        );
        f.set_births_enabled(false);
        own_heuristic(&mut f, id, VH);
        hungry(&mut f, id);
        assert!(marked(&f, id, centre(SPOT), &s.world), "the {mark:?} mark came back");
        let mut s = Scene { world: s.world, f, flora: s.flora, hounds: s.hounds };
        let bound = (2 * t0).max(walk_bound(&s.f, start_gap()));
        let bit = first_bite(&mut s, id, bound);
        match mark {
            Mark::Meal => assert_eq!(bit, None, "after the load the meal's mark still hides the carcass from that hound"),
            _ => assert!(bit.is_some(), "after the load the {mark:?} mark still does not hide the carcass"),
        }
    }
}

// ------------------------------------------------------------------ 5: a packmate

/// **Requirement 5.** A pair: A at [`START`] gives the carcass up through its meal step; B,
/// 1.9 m west of it facing it, has no mark there. Hungry, B walks over and its stomach rises.
#[test]
fn a_hounds_meal_give_up_does_not_hide_the_carcass_from_a_packmate() {
    let mut s = scene(2, Mark::Meal);
    let (a, b) = (s.hounds[0], s.hounds[1]);
    let p = centre(SPOT);
    let bx = 2.0 * p.0 - START.0;
    place(&mut s.f, b, bx, START.1, EAST);
    hungry(&mut s.f, b);
    assert!(marked(&s.f, a, p, &s.world), "fixture: A holds the carcass's place given up");
    assert!(!marked(&s.f, b, p, &s.world), "fixture: B has no mark there");
    let bound = walk_bound(&s.f, start_gap());
    assert!(first_bite(&mut s, b, bound).is_some(), "B eats the carcass A gave up, within {bound} ticks");
}
