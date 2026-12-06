//! **VH-BOLD, independent contracts** (written from the brief's requirements, not from the
//! package's own tests): a Veilhound whose emergency latch is on and whose heuristic holds it
//! still runs its search's patrol; BONDS-PATROL (Wrysk 2026-12-04): so does a hound only
//! hungry (its eating latch on, no emergency), and a fed one held the same way holds; and a
//! Veilhound's patrol engages only prey its tactic's reach rule accepts.
//!
//! A lone Veilhound of a pack of one, its own tactic on, the patrol on, on the predation
//! plain (clock off), its heuristic replaced by one that holds it still with feed off (the
//! wait beside a crown). Every case sets the config it relies on; no default is asserted.
//! A child of `step` beside the predation files, sharing their fixture.

use super::predation_fixture::*;
use crate::controller::{Actions, Controller, Layer, Response};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, MobilityMode, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WC, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const CH: Founder = Founder::Chorister;
/// Starving: a reserve far under its emergency floor.
const STARVING: StartingStores = StartingStores { body: 1.0, reserve: 0.02 };
/// How long each case watches, seconds: a patrol hop of `HOP_M` at a walk, many times over.
const WATCH_S: f64 = 30.0;
/// The patrol's least hop, set for these cases (metres).
const HOP_M: f64 = 2.0;
/// The patrol's sight, set for these cases (metres).
const SIGHT_M: f64 = 6.0;

/// Holds the body still, feed off.
struct Still;

impl Controller for Still {
    fn drive(&mut self, _observation: &[f64]) -> Response {
        Response::Bounded(Actions { forward: 0.0, turn: 0.0, feed: 0.0 })
    }
    fn reset(&mut self) {}
    fn layer(&self) -> Layer {
        Layer::Heuristic
    }
}

fn config() -> FaunaConfig {
    let mut c = hunting_config();
    for f in Founder::ALL {
        c.founders[f.index()].active = Activity::Always;
    }
    c.hunt.patrol = true;
    c.hunt.patch_min_hop_m = HOP_M;
    c.hunt.patch_wait_s = 2.0;
    c.hunt.sight_m = SIGHT_M;
    let pk = c.founders[CH.index()].pack.as_mut().expect("the Veilhound's pack table");
    pk.pack_size = 1;
    c
}

/// A plain 32 layers high, a lone hound founded with `stores` at its den, held still at
/// x = 2 m facing east; its id.
fn scene(c: FaunaConfig, stores: StartingStores) -> (World, Fauna, Flora, u64) {
    let world = plain_of_height(DayClock { mode: DayMode::Off, ..Default::default() }, 71, 32);
    let mut fauna = Fauna::new(c);
    fauna.set_births_enabled(false);
    let den = Site { x: 8, y: SURFACE_Y, z: 6 };
    assert!(fauna.apply(&world, Command::FoundPack { den, founder: CH, stores, heading_rad: EAST }), "fixture: the pack");
    let id = fauna.animals().iter().find(|a| a.founder == Some(CH) && crate::test_social::founded_hound(a)).expect("the adult").id;
    fauna.controllers.set(id, Box::new(Still));
    place(&mut fauna, id, 2.0, LANE_Z, EAST);
    (world, fauna, Flora::new(FloraConfig::default()), id)
}

/// The patrol's own counts in the ledger: samples waiting at a patch, engaging, and patches
/// given up.
fn patrol_counts(f: &Fauna) -> u64 {
    let l = &f.ledger;
    l.hunt_wait_samples + l.hunt_engaged_samples + l.hunt_fruitless
}

/// Step `s` seconds; the farthest the hound got from where it started, metres.
fn watch(world: &World, fauna: &mut Fauna, flora: &mut Flora, id: u64, s: f64, each: &mut dyn FnMut(&mut Fauna)) -> f64 {
    let ring = world.config().wrap_m();
    let p = animal(fauna, id).pose;
    let mut far = 0.0f64;
    for _ in 0..(s / DT).round() as usize {
        fauna.step_with(world, flora, 1);
        each(fauna);
        let q = animal(fauna, id).pose;
        let (dx, dz) = ring.delta((p.x, p.z), (q.x, q.z));
        far = far.max((dx * dx + dz * dz).sqrt());
    }
    far
}

// ------------------------------------------------------------------ the gate

/// **Requirement 1: a starving hound held still goes out on the patrol.** Its emergency
/// latch on, held still with feed off, nothing in the world to hunt or follow: within
/// `WATCH_S` its patrol runs (its counts rise) and it walks off at least half a hop. Keyed on
/// the hold's feed alone, the patrol never ran and it stood where it was.
#[test]
fn vh_bold_indep_a_starving_hound_held_still_goes_out_on_its_patrol() {
    let (world, mut fauna, mut flora, id) = scene(config(), STARVING);
    let far = watch(&world, &mut fauna, &mut flora, id, WATCH_S, &mut |_| {});
    assert!(animal(&fauna, id).emergency, "fixture: its emergency latch is on");
    assert!(patrol_counts(&fauna) > 0, "its patrol ran");
    assert!(far >= 0.5 * HOP_M, "it went out (at most {far:.2} m from where it was held)");
}

/// **BONDS-PATROL: a hound only hungry goes out too** (Wrysk 2026-12-04: "reserves dont
/// generally correspond to how hungry something is"). Its eating latch on but no emergency (a
/// reserve well over its emergency floor, an empty stomach), held still with feed off: within
/// `WATCH_S` its patrol runs and it walks off at least half a hop. Gated on the emergency (the
/// reserve), it stood. BONDS-GORGE (Wrysk 2026-12-05, "gorge then rest like wolves do"): only
/// a hound whose reserve is under its search line gets up to look for food, so the line is set
/// at 0.8 and its reserve at 0.6 (it was full, over any line).
#[test]
fn vh_bold_indep_a_hungry_hound_not_starving_held_still_goes_out_on_its_patrol() {
    let mut c = config();
    c.founders[CH.index()].pack.as_mut().expect("the Veilhound's pack table").tactics.search_reserve = 0.8;
    let (world, mut fauna, mut flora, id) = scene(c, StartingStores { body: 1.0, reserve: 0.6 });
    let mut hold = |f: &mut Fauna| {
        f.body_mut(id).eating = true;
    };
    hold(&mut fauna);
    let far = watch(&world, &mut fauna, &mut flora, id, WATCH_S, &mut hold);
    let a = animal(&fauna, id);
    assert!(a.eating && !a.emergency, "fixture: hungry, not starving");
    assert!(patrol_counts(&fauna) > 0, "its patrol ran");
    assert!(far >= 0.5 * HOP_M, "it went out (at most {far:.2} m from where it was held)");
}

/// **BONDS-PATROL, the other side: a fed hound does not patrol.** A full reserve and a full
/// stomach (its eating latch off, held off), held still with feed off: its patrol never runs
/// and it stays where it is held over `WATCH_S`.
#[test]
fn vh_bold_indep_a_fed_hound_held_still_does_not_patrol() {
    let (world, mut fauna, mut flora, id) = scene(config(), StartingStores { body: 1.0, reserve: 1.0 });
    let mut hold = |f: &mut Fauna| {
        let k = f.config().founder(CH).gut.capacity(animal(f, id).body);
        let mut a = f.body_mut(id);
        a.eating = false;
        a.stomach.pools[crate::Food::Carrion.index()].organic = k;
    };
    hold(&mut fauna);
    let far = watch(&world, &mut fauna, &mut flora, id, WATCH_S, &mut hold);
    let a = animal(&fauna, id);
    assert!(!a.eating && !a.emergency, "fixture: fed");
    assert_eq!(patrol_counts(&fauna), 0, "its patrol never ran");
    assert!(far < 0.25, "it stays where it is held (moved {far:.2} m)");
}

// ------------------------------------------------------------------ what it engages

/// A still frondgrazer `ahead` metres east of the hound, standing on the face `y` in its
/// column; its id.
fn grazer(fauna: &mut Fauna, world: &World, ahead: f64, y: u32) -> u64 {
    let id = introduce(fauna, world, Founder::Browser, StartingStores::FULL);
    drive(fauna, id, 0.0, false);
    place(fauna, id, 2.0 + ahead, LANE_Z, WEST);
    let mut a = animal_mut(fauna, id);
    a.site.y = y;
    a.pose.y_m = crate::surface_m(y, VOXEL_M);
    a.mobility.mode = MobilityMode::Ground;
    id
}

/// **Requirement 2: the patrol engages prey its tactic's reach rule accepts, and no other.**
/// A starving hound held still, its tactic never committing on its own (`commit_value` past
/// any value: what moves it to prey is the patrol), and one still frondgrazer 3 m ahead,
/// - on the plain: the patrol engages it within `WATCH_S`;
/// - on a mesa 2 m high (3 x 3 columns of rock: no route up, far over its jaws): the patrol
///   never engages it and it is never struck.
#[test]
fn vh_bold_indep_the_patrol_engages_reachable_prey_and_not_prey_on_a_mesa() {
    let mut c = config();
    c.founders[CH.index()].pack.as_mut().expect("pack").tactics.commit_value = 1e12;
    assert!(c.founder(CH).hunter.expect("a hunter").hunts(Founder::Browser), "fixture: the frondgrazer is its prey");
    let ahead = 3.0;
    let col = ((2.0 + ahead) / VOXEL_M).floor() as i64;
    for mesa in [false, true] {
        let (mut world, mut fauna, mut flora, id) = scene(c.clone(), STARVING);
        let top = if mesa { SURFACE_Y + 8 } else { SURFACE_Y };
        for z in 5..=7 {
            for x in col - 1..=col + 1 {
                for y in SURFACE_Y + 1..=top {
                    world.apply(WC::SetMaterial { x, y, z, material: Material::Rock });
                }
            }
        }
        let prey = grazer(&mut fauna, &world, ahead, top);
        let at = animal(&fauna, prey);
        assert!(crate::is_prey_of(&fauna.config, &animal(&fauna, id), &at), "fixture: the grazer is in its size window");
        assert!(ahead < SIGHT_M, "fixture: in sight");
        let mut pin = |f: &mut Fauna| {
            let mut a = f.body_mut(prey);
            (a.pose, a.site) = (at.pose, at.site);
        };
        watch(&world, &mut fauna, &mut flora, id, WATCH_S, &mut pin);
        assert!(animal(&fauna, id).emergency, "fixture: starving (mesa {mesa})");
        let engaged = fauna.ledger.hunt_engaged_samples;
        if mesa {
            assert_eq!(engaged, 0, "the patrol never engages prey on the mesa");
            assert_eq!(animal(&fauna, prey).wound, 0.0, "prey on the mesa is never struck");
        } else {
            assert!(engaged > 0, "the patrol engages prey on the plain");
        }
    }
}

