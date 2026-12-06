//! **BONDS-PUPFLEE** (`/build/scratch/BONDS/brief-pupflee.md`; Wrysk 2026-12-05: "pups run home
//! when strangers show up"). A dependent pup away from its den that senses a grown Veilhound it
//! holds no packmate tie with runs home, hungry or not, and keeps to the den while it senses one
//! and for `pup_flee_hold_s` after; a grown packmate does not send it home.
//!
//! Whole-tick scenes on a flat soil plain 40 m round and 4 m deep (0.25 m voxels), the day clock
//! off, every Veilhound awake, on its own heuristic with a neutral temperament, seeing 12 m all
//! round. Every knob a case relies on is set here: den radius 1 m, `pup_feast_m` 2 m,
//! `pup_kill_m` 8 m, independence 1000 s with travel from half of it, a track lost after
//! [`LOST_S`], the hold [`HOLD_S`], and `meet_m` 1 m so that the pup's mother, feeding at the
//! kill, is not drawn into a meeting with a hound standing metres off (the cases are about the
//! pup). Other hounds are held where a case puts them every tick. A child of `tactics_tests`.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal};
use crate::bonds::BondKind;
use crate::test_social::{make_dependent, tie};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const PREY: Founder = Founder::Loftstrider;
const W: u32 = 160;
const D: u32 = 16;
/// The den: column 32, row 8 (centre x 8.125 m, z 2.125 m).
const DEN: Site = Site { x: 32, y: SURFACE_Y, z: 8 };
const DEN_R: f64 = 1.0;
const INDEPENDENCE_S: f64 = 1000.0;
/// Old enough to travel (travel from half of independence).
const TRAVEL_AGE_S: f64 = 0.6 * INDEPENDENCE_S;
const SIGHT_M: f64 = 12.0;
/// A track not refreshed for this long is no longer sensed, seconds.
const LOST_S: f64 = 1.0;
/// `pup_flee_hold_s` here, seconds.
const HOLD_S: f64 = 4.0;
/// The kill, metres east of the den.
const KILL_AT_M: f64 = 5.0;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

fn den_centre() -> (f64, f64) {
    crate::pack::centre(DEN, VOXEL_M)
}

fn site_east(dx: f64) -> Site {
    Site { x: ((den_centre().0 + dx) / VOXEL_M).floor() as u32, y: SURFACE_Y, z: DEN.z }
}

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 5101,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..i64::from(W) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn config() -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    c.hunt.carcass_scan_m = 6.0;
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Always;
    phys.intent.subject_lost_s = LOST_S;
    let s = &mut phys.senses;
    s.sight_m = SIGHT_M;
    s.sight_night_m = SIGHT_M;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    s.feeding_sight_fraction = 1.0;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.den_radius_m = DEN_R;
    pk.rest_radius_m = 0.5 * DEN_R;
    pk.pup_feast_m = 2.0;
    pk.pup_kill_m = 8.0;
    pk.pup_travel_age_fraction = 0.5;
    pk.independence_age_s = INDEPENDENCE_S;
    pk.pup_flee_hold_s = HOLD_S;
    pk.tactics.meet_m = 1.0;
    pk.tactics.heed_howl = false;
    c
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
}

impl Scene {
    fn new() -> Scene {
        let mut f = Fauna::new(config());
        f.set_births_enabled(false);
        Scene { w: plain(), f, flora: Flora::new(FloraConfig::default()) }
    }

    fn step(&mut self) {
        self.f.step_with(&self.w, &mut self.flora, 1);
    }

    fn from(&self, id: u64, (x, z): (f64, f64)) -> f64 {
        let a = animal(&self.f, id);
        let (dx, dz) = self.w.config().wrap_m().delta((x, z), (a.pose.x, a.pose.z));
        dx.hypot(dz)
    }

    fn from_den(&self, id: u64) -> f64 {
        self.from(id, den_centre())
    }
}

fn own_heuristic(f: &mut Fauna, id: u64) {
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
}

fn place(f: &mut Fauna, id: u64, (x, z): (f64, f64), heading_rad: f64) {
    let mut a = f.body_mut(id);
    a.pose = crate::Pose { x, z, heading_rad, y_m: crate::surface_m(SURFACE_Y, VOXEL_M) };
    a.site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 };
}

fn cap(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    crate::body::effective_config(&f.config, &a).reserve_of(a.body)
}

fn stomach(f: &Fauna, id: u64) -> f64 {
    animal(f, id).stomach.organic()
}

fn hungry(f: &mut Fauna, id: u64, reserve: f64) {
    let c = cap(f, id);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.eating = true;
    m.reserve = reserve * c;
}

fn fed(f: &mut Fauna, id: u64) {
    let c = cap(f, id);
    let mut m = f.body_mut(id);
    m.eating = false;
    m.reserve = c;
}

/// The pup's mother at [`DEN`] feeding at a kill [`KILL_AT_M`] east (held hungry every tick by
/// [`Kill::step`]); her hungry pup, old enough to travel, at `pup_at`.
struct Kill {
    s: Scene,
    mother: u64,
    pup: u64,
    kill: (f64, f64),
}

impl Kill {
    fn new(pup_at: impl FnOnce((f64, f64)) -> (f64, f64)) -> Kill {
        let mut s = Scene::new();
        let mother = s.f.found_group(&s.w, DEN, VH, StartingStores::FULL, EAST, 1)[0];
        own_heuristic(&mut s.f, mother);
        assert!(
            s.f.apply(&s.w, Command::IntroduceFounderOnFace { site: DEN, founder: VH, stores: StartingStores { body: 0.3, reserve: 0.5 }, heading_rad: EAST }),
            "fixture: the pup"
        );
        let pup = s.f.animals().last().expect("just introduced").id;
        make_dependent(&mut s.f, pup, mother);
        own_heuristic(&mut s.f, pup);
        s.f.body_mut(pup).age_ticks = (TRAVEL_AGE_S / DT).round() as u64;
        let site = site_east(KILL_AT_M);
        let kill = crate::pack::centre(site, VOXEL_M);
        place(&mut s.f, mother, (kill.0 - 0.9, kill.1), EAST);
        place(&mut s.f, pup, pup_at(kill), WEST);
        hungry(&mut s.f, mother, 1.0);
        hungry(&mut s.f, pup, 0.5);
        s.f.lay_remains(site, PREY, 3.0, 0.0, VOXEL_M).expect("a dead body is laid");
        let a = animal(&s.f, pup);
        assert!(crate::social::dependent(&s.f.config, &a), "fixture: a dependent pup");
        assert!(crate::pack::tactics::pup_travels(s.f.config.founder(VH).pack.as_ref().unwrap(), &a), "fixture: old enough to travel");
        assert_eq!(s.f.den_of(pup), Some(DEN), "fixture: its den is its mother's");
        Kill { s, mother, pup, kill }
    }

    /// A grown Veilhound founded at its own den 20 m off (out of sight), fed, on its own
    /// heuristic; tied to the pup and its mother as a companion when `packmate`.
    fn grown_other(&mut self, packmate: bool) -> u64 {
        let s = &mut self.s;
        let o = s.f.found_group(&s.w, site_east(20.0), VH, StartingStores::FULL, WEST, 1)[0];
        own_heuristic(&mut s.f, o);
        fed(&mut s.f, o);
        if packmate {
            tie(&mut s.f, o, self.mother, BondKind::Companion);
            tie(&mut s.f, o, self.pup, BondKind::Companion);
        }
        assert_eq!(crate::pack::packmate(&s.f, self.pup, o), packmate, "fixture: the pup's tie to the other");
        assert!(crate::pack::grown_hound(&s.f.config, &animal(&s.f, o)), "fixture: grown");
        o
    }

    /// One tick with `other` held at `at`, the mother held hungry (and the pup too when
    /// `pup_hungry`). Returns whether the pup's stomach rose this tick.
    fn step(&mut self, other: Option<(u64, (f64, f64))>, pup_hungry: bool) -> bool {
        if let Some((o, at)) = other {
            place(&mut self.s.f, o, at, WEST);
        }
        if pup_hungry {
            hungry(&mut self.s.f, self.pup, 0.5);
        }
        let p0 = stomach(&self.s.f, self.pup);
        self.s.step();
        hungry(&mut self.s.f, self.mother, 1.0);
        stomach(&self.s.f, self.pup) > p0
    }

    fn mother_feeds(&self) -> bool {
        animal(&self.s.f, self.mother).founder_state.held.feed > 0.0 && self.s.from(self.mother, self.kill) < 1.5
    }
}

/// The pup eating at the kill, then a hound standing 2.5 m beyond the kill (in its sight, 7.5 m
/// from the den). Returns the tick (after the arrival) the pup was first within the den
/// radius, its peak commanded forward on the way, and whether it ate at the kill afterwards.
fn arrival(packmate: bool, watch_s: f64) -> (Option<usize>, f64, usize) {
    let mut k = Kill::new(|kill| (kill.0 - 0.6, kill.1 + 0.4));
    // Before: the pup eats at the kill.
    let mut ate = 0;
    for _ in 0..ticks(5.0) {
        ate += usize::from(k.step(None, false) && k.s.from_den(k.pup) > DEN_R);
    }
    assert!(ate > 0, "fixture: the pup eats at the kill before anyone arrives");
    assert!(k.mother_feeds(), "fixture: its mother feeds there");
    let o = k.grown_other(packmate);
    let at = (k.kill.0 + 2.5, k.kill.1);
    let (mut home, mut peak, mut ate_after) = (None, 0.0f64, 0);
    for t in 0..ticks(watch_s) {
        let ate = k.step(Some((o, at)), true);
        assert!(animal(&k.s.f, k.pup).eating, "fixture: the pup is hungry throughout");
        peak = peak.max(animal(&k.s.f, k.pup).founder_state.held.forward);
        if k.s.from_den(k.pup) <= DEN_R {
            home.get_or_insert(t);
        } else if ate {
            ate_after += 1;
        }
    }
    (home, peak, ate_after)
}

/// **A stranger at the kill.** A hungry pup old enough to travel eats at its mother's kill 5 m
/// out; a grown Veilhound of another pack (no tie to the pup) comes to stand 2.5 m beyond the
/// kill. Held hungry every tick, the pup leaves the kill and is within the den radius within
/// 10 s, faster than a walk on the way (its commanded forward above 1, the sprint).
#[test]
fn bonds_pupflee_a_pup_at_the_kill_runs_home_when_a_stranger_shows_up() {
    let top = crate::gait::sprint_forward(&config(), VH);
    assert!(top > 1.0, "fixture: the Veilhound has a sprint ({top})");
    let (home, peak, _) = arrival(false, 10.0);
    assert!(home.is_some(), "the pup is home within 10 s of the stranger's arrival");
    assert!(peak > 1.0, "it runs, not walks (peak forward {peak})");
}

/// **A packmate at the kill.** The same, the newcomer a grown packmate of the pup's: the pup
/// stays out at the kill and keeps eating there through 10 s.
#[test]
fn bonds_pupflee_a_pup_at_the_kill_keeps_eating_when_a_packmate_arrives() {
    let (home, _, ate_after) = arrival(true, 10.0);
    assert_eq!(home, None, "the pup does not go home for a packmate");
    assert!(ate_after > ticks(1.0), "it keeps eating at the kill ({ate_after} ticks of intake)");
}

/// **A stranger in sight of the den.** The pup hungry at the den, its mother feeding at the kill
/// 5 m east (the scene in which it otherwise walks out), a stranger standing 3 m west of the den
/// in its sight: through 12 s it stays within the den radius. Then the stranger stands 20 m
/// off (out of sight): the pup stays in at least [`HOLD_S`] more, and has reached the kill
/// within `LOST_S + HOLD_S` plus 12 s.
#[test]
fn bonds_pupflee_a_pup_stays_in_while_a_stranger_is_near_and_sets_out_after_the_hold() {
    let mut k = Kill::new(|_| den_centre());
    let o = k.grown_other(false);
    let near = (den_centre().0 - 3.0, den_centre().1);
    let mut far = 0.0f64;
    let mut fed_seen = false;
    for _ in 0..ticks(12.0) {
        k.step(Some((o, near)), true);
        far = far.max(k.s.from_den(k.pup));
        fed_seen |= k.mother_feeds();
    }
    assert!(fed_seen, "fixture: the mother feeds at the kill");
    assert!(far <= DEN_R, "the pup keeps to the den while the stranger stands in sight ({far:.2} m out)");

    let gone = crate::pack::centre(site_east(20.0), VOXEL_M);
    let (mut out_at, mut reached) = (None, false);
    for t in 0..ticks(LOST_S + HOLD_S + 12.0) {
        k.step(Some((o, gone)), true);
        if k.s.from_den(k.pup) > DEN_R {
            out_at.get_or_insert(t);
        }
        if k.s.from(k.pup, k.kill) < 1.5 {
            reached = true;
            break;
        }
    }
    let out_at = out_at.expect("the pup sets out once the stranger is gone and the hold is over");
    assert!(out_at as f64 * DT >= HOLD_S, "not before the hold is over (out after {:.2} s)", out_at as f64 * DT);
    assert!(reached, "it reaches the kill");
}
