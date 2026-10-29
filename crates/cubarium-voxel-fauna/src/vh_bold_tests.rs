//! **VH-BOLD**: a starving Veilhound that its heuristic holds in the wait (the lanternjaw's
//! wait beside a crown: still, feed off) goes out on its search's patrol instead of standing
//! beside prey it cannot strike (Wrysk, 2026-10-27: "starving veilhounds should definitely be
//! more bold"). The probe case: run 1028-115028 s2 from m411, hound 187 in its emergency stood
//! 3.8 m from its den beside bellwings feeding in a crown above its reach for the whole window.
//!
//! A fed hound rests as before, and a hungry hound with prey it can strike takes it as before.
//! A child of `step` beside the predation files, sharing their fixture. Every case sets the
//! config it relies on; no default is asserted.

use super::predation_fixture::*;
use crate::controller::{Actions, Controller, Layer, Response};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::World;
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const CH: Founder = Founder::Chorister;
const RING: f64 = 48.0 * VOXEL_M;
/// Starving: the emergency latch's reserve.
const STARVING: StartingStores = StartingStores { body: 1.0, reserve: 0.02 };

/// The heuristic's wait: still, feed off, as the ambush teacher answers beside a crown.
struct Wait;

impl Controller for Wait {
    fn drive(&mut self, _observation: &[f64]) -> Response {
        Response::Bounded(Actions { forward: 0.0, turn: 0.0, feed: 0.0 })
    }
    fn reset(&mut self) {}
    fn layer(&self) -> Layer {
        Layer::Heuristic
    }
}

/// Every lineage awake, the patrol on, a lone Veilhound (no packmates to follow), its own
/// tactic on.
fn config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.hunt.patrol = true;
    let pk = c.founders[CH.index()].pack.as_mut().expect("the Veilhound's pack table");
    pk.pack_size = 1;
    pk.tactics.enabled = true;
    c
}

/// The plain (clock off), a lone hound founded at its den at `x = 2 m` with `stores` and
/// its heuristic in the wait, facing east; its id.
fn scene(stores: StartingStores) -> (World, Fauna, Flora, u64) {
    scene_with(stores, |_| {})
}

/// [`scene`] on [`config`] edited by `edit`.
fn scene_with(stores: StartingStores, edit: impl FnOnce(&mut FaunaConfig)) -> (World, Fauna, Flora, u64) {
    let world = plain_of_height(DayClock { mode: DayMode::Off, ..Default::default() }, 71, 32);
    let mut c = config();
    edit(&mut c);
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let den = Site { x: 8, y: SURFACE_Y, z: 6 };
    assert!(fauna.apply(&world, Command::FoundPack { den, founder: CH, stores, heading_rad: EAST }));
    let id = fauna.animals().iter().find(|a| a.founder == Some(CH) && a.pack.is_some_and(|m| !m.pup)).expect("the adult").id;
    fauna.controllers.set(id, Box::new(Wait));
    place(&mut fauna, id, 2.0, LANE_Z, EAST);
    (world, fauna, Flora::new(FloraConfig::default()), id)
}

/// A bellwing perched `lift` metres over the plain `ahead` metres east of the hound,
/// held there (pinned again after every tick by [`pin`]).
fn perched_bellwing(fauna: &mut Fauna, world: &World, ahead: f64) -> u64 {
    let bw = introduce(fauna, world, Founder::Bellwing, StartingStores::FULL);
    drive(fauna, bw, 0.0, false);
    place(fauna, bw, 2.0 + ahead, LANE_Z, WEST);
    bw
}

/// The Veilhound's strike band over the plain, metres.
fn band(fauna: &Fauna, id: u64) -> f64 {
    let h = fauna.config.founder(CH).hunter.expect("a hunter");
    let g = crate::body_of(&fauna.config, &animal(fauna, id)).expect("a body");
    h.strike_height_m(&g)
}

fn pin(fauna: &mut Fauna, bw: u64, x: f64, y_m: f64) {
    let mut a = animal_mut(fauna, bw);
    a.pose.x = x;
    a.pose.z = LANE_Z;
    a.pose.y_m = y_m;
    a.mobility.mode = crate::MobilityMode::Perched;
}

fn walked(fauna: &Fauna, id: u64, from: (f64, f64)) -> f64 {
    let p = animal(fauna, id).pose;
    let (dx, dz) = crate::pose::wrapped_delta(from.0, from.1, p.x, p.z, RING);
    (dx * dx + dz * dz).sqrt()
}

/// Requirement 1: a starving hound (its emergency latch on) held in the wait beside a
/// bellwing perched a metre above its strike band, with nothing else to follow, walks off
/// within 30 s (the patrol's hop is at least `patch_min_hop_m`, 1.5 m by default; the case
/// asks 1 m) and never strikes the bellwing. Without the change it stood where it was.
#[test]
fn vh_bold_a_starving_hound_in_the_wait_beside_prey_it_cannot_strike_goes_out() {
    let (world, mut fauna, mut flora, id) = scene(STARVING);
    let bw = perched_bellwing(&mut fauna, &world, 1.0);
    let lift = SURFACE_M + band(&fauna, id) + 1.0;
    pin(&mut fauna, bw, 3.0, lift);
    let start = (animal(&fauna, id).pose.x, animal(&fauna, id).pose.z);
    let mut far = 0.0f64;
    for _ in 0..30 * crate::TICK_HZ {
        fauna.step_with(&world, &mut flora, 1);
        pin(&mut fauna, bw, 3.0, lift);
        far = far.max(walked(&fauna, id, start));
    }
    assert!(animal(&fauna, id).emergency, "fixture: its emergency latch is on");
    assert!(far >= 1.0, "the hound went out of the wait (walked at most {far:.2} m in 30 s)");
    assert_eq!(animal(&fauna, bw).wound, 0.0, "the bellwing above its band is never struck");
}

/// Requirement 1, the patrol it goes out on: a starving hound held in the wait with a
/// bellwing on the ground 1.5 m ahead that its tactic's choice refuses (`reachable`: the
/// chase reach by route cut to nothing) and that its patrol would take (on its list, the
/// attack weight 1) does not stand on it: its patrol never engages it, never strikes it, and
/// goes out. Without the change the patrol stalked it and stood beside it with feed held.
#[test]
fn vh_bold_the_patrol_engages_no_prey_the_choice_cannot_reach() {
    let (world, mut fauna, mut flora, id) = scene_with(STARVING, |c| {
        c.founders[CH.index()].pack.as_mut().expect("pack").route_reach_fraction = 1e-9;
        c.founders[CH.index()].hunter.as_mut().expect("hunter").prey_weight[Founder::Bellwing.index()] = 1.0;
    });
    assert!(fauna.config.founder(CH).hunter.expect("hunter").hunts(Founder::Bellwing), "fixture: the bellwing is on its list");
    let bw = perched_bellwing(&mut fauna, &world, 1.5);
    let ground = |fauna: &mut Fauna| {
        let mut a = animal_mut(fauna, bw);
        a.pose.x = 3.5;
        a.pose.z = LANE_Z;
        a.mobility.mode = crate::MobilityMode::Ground;
    };
    ground(&mut fauna);
    let start = (animal(&fauna, id).pose.x, animal(&fauna, id).pose.z);
    let engaged = fauna.ledger.hunt_engaged_samples;
    let mut far = 0.0f64;
    for _ in 0..30 * crate::TICK_HZ {
        fauna.step_with(&world, &mut flora, 1);
        ground(&mut fauna);
        far = far.max(walked(&fauna, id, start));
    }
    assert!(animal(&fauna, id).emergency, "fixture: starving");
    assert_eq!(fauna.ledger.hunt_engaged_samples, engaged, "the patrol never engages the bellwing its choice refused");
    assert_eq!(animal(&fauna, bw).wound, 0.0, "the bellwing is never struck");
    assert!(far >= 1.0, "the hound went out (walked at most {far:.2} m in 30 s)");
}

/// Requirement 2: a sated hound (stomach full, its eating latch off) in the same wait at its
/// den rests there: it walks no farther than its den radius.
#[test]
fn vh_bold_a_fed_hound_rests_at_its_den() {
    let (world, mut fauna, mut flora, id) = scene(StartingStores::FULL);
    {
        let k = fauna.config.founder(CH).gut.capacity(animal(&fauna, id).body);
        let mut a = animal_mut(&mut fauna, id);
        let old = a.stomach.total();
        let new = cubarium_voxel_flora::Taken { organic: k, mineral: 0.05 * k, energy: 2.0 * k };
        a.stomach = crate::Stomach::default();
        a.stomach.pools[crate::Food::Carrion.index()] = new;
        a.eating = false;
        drop(a);
        let l = fauna.ledger_mut();
        l.introduced_organic_in += new.organic - old.organic;
        l.introduced_mineral_in += new.mineral - old.mineral;
        l.introduced_energy_in += new.energy - old.energy;
    }
    // At its den (site x = 8: 2.125 m).
    place(&mut fauna, id, 2.125, LANE_Z, EAST);
    let den_r = fauna.config.founder(CH).pack.expect("pack").den_radius_m;
    let start = (animal(&fauna, id).pose.x, animal(&fauna, id).pose.z);
    let mut far = 0.0f64;
    for _ in 0..30 * crate::TICK_HZ {
        fauna.step_with(&world, &mut flora, 1);
        far = far.max(walked(&fauna, id, start));
    }
    let a = animal(&fauna, id);
    assert!(!a.eating && !a.emergency, "fixture: sated ({a:?})");
    assert!(far <= den_r, "a fed hound rests at its den (walked {far:.2} m, den radius {den_r} m)");
}

/// Requirement 2: a starving hound in the same wait with a still frondgrazer 1.5 m ahead on
/// the open plain (one it can strike) takes it: the grazer becomes its hunt's target or is
/// struck within 30 s.
#[test]
fn vh_bold_a_starving_hound_takes_prey_it_can_strike() {
    let (world, mut fauna, mut flora, id) = scene(STARVING);
    let prey = introduce(&mut fauna, &world, Founder::Browser, StartingStores::FULL);
    place(&mut fauna, prey, 3.5, LANE_Z, WEST);
    drive(&mut fauna, prey, 0.0, false);
    let took = step_until(&mut fauna, &world, &mut flora, 30 * crate::TICK_HZ, |f| {
        f.packs()[0].target == Some(prey) || f.view().animal(prey).is_none_or(|p| p.wound > 0.0)
    });
    assert!(animal(&fauna, id).emergency, "fixture: starving");
    assert!(took.is_some(), "the starving hound takes the grazer it can strike");
}
