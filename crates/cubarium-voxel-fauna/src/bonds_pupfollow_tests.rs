//! **BONDS-PUPFOLLOW** (`/build/scratch/BONDS/brief-pupfollow.md`; Wrysk 2026-12-05: pups follow a
//! carer out to a kill, "i mean i had imagined 2 tbh. but they should probably be able to hear the
//! howl too"). A hungry pup old enough to travel, at its den, that sees a grown packmate walk out
//! from the den hungry trails it at `pup_follow_m`, no farther than `pup_kill_m` from the den, eats
//! where it feeds, turns back if it runs, and trails no stranger; a younger pup stays.
//!
//! Whole-tick scenes on a flat soil plain 40 m round and 4 m deep (0.25 m voxels), the day clock
//! off, every Veilhound awake, on its own heuristic with a neutral temperament, seeing only
//! [`SIGHT_M`] all round: from the den the pup cannot see a kill [`KILL_AT_M`] out. Every knob a
//! case relies on is set here: den radius 1 m, `pup_feast_m` 2 m, `pup_kill_m` [`LEASH_M`],
//! independence 1000 s with travel from half of it, a track lost after [`LOST_S`],
//! `pup_follow_m` [`FOLLOW_M`], `pup_follow_lost_s` 4 s, howls not heeded (but in the howl case).
//! The walking hound is scripted: before every tick it is put on its path, facing along it, its
//! held forward a walk ([`WALK`]) or a run ([`RUN`]), its eating latch on; the pup is founded
//! before it (a lower id) so the pup reads the scripted command (see [`Scene::new`]). A child of
//! `tactics_tests`.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal};
use crate::bonds::BondKind;
use crate::controller::Actions;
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
const TRAVEL_AGE_S: f64 = 0.6 * INDEPENDENCE_S;
const YOUNG_AGE_S: f64 = 0.2 * INDEPENDENCE_S;
const SIGHT_M: f64 = 3.0;
const LOST_S: f64 = 1.0;
/// `pup_kill_m` here, metres.
const LEASH_M: f64 = 8.0;
/// `pup_follow_m` here, metres.
const FOLLOW_M: f64 = 1.5;
/// The kill, metres east of the den: beyond the pup's sight from the den.
const KILL_AT_M: f64 = 6.0;
/// The scripted walk's held forward (a share of cruise) and a run's (above cruise).
const WALK: f64 = 0.5;
const RUN: f64 = 2.5;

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
    pk.pup_kill_m = LEASH_M;
    pk.pup_travel_age_fraction = 0.5;
    pk.independence_age_s = INDEPENDENCE_S;
    pk.pup_flee_hold_s = 4.0;
    pk.pup_follow_m = FOLLOW_M;
    pk.pup_follow_lost_s = 4.0;
    pk.tactics.meet_m = 1.0;
    pk.tactics.heed_howl = false;
    c
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
    mother: u64,
    pup: u64,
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

fn hungry(f: &mut Fauna, id: u64, reserve: f64) {
    let c = cap(f, id);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.eating = true;
    m.reserve = reserve * c;
}

/// Hound `id` held this tick at `at`, facing `heading_rad`, its held forward `forward` (0: it
/// stands), hungry.
fn hold(f: &mut Fauna, id: u64, at: (f64, f64), heading_rad: f64, forward: f64) {
    place(f, id, at, heading_rad);
    hungry(f, id, 1.0);
    f.body_mut(id).founder_state.held = Actions { forward, turn: 0.0, feed: 0.0 };
}

impl Scene {
    /// The mother founded at [`DEN`] on her own heuristic, and her hungry pup `age_s` old at the
    /// den centre; `edit` changes the config first.
    ///
    /// The pup is founded FIRST, so its id is below the mother's: the hound tactic runs in id
    /// order on the live lane, and a lower-id mother's own tactic would overwrite the scripted
    /// held command ([`hold`]) before the pup reads it, so the pup would never see the scripted
    /// walk or run.
    fn new(age_s: f64, edit: impl FnOnce(&mut FaunaConfig)) -> Scene {
        let mut c = config();
        edit(&mut c);
        let mut f = Fauna::new(c);
        f.set_births_enabled(false);
        let w = plain();
        assert!(
            f.apply(&w, Command::IntroduceFounderOnFace { site: DEN, founder: VH, stores: StartingStores { body: 0.3, reserve: 0.5 }, heading_rad: EAST }),
            "fixture: the pup"
        );
        let pup = f.animals().last().expect("just introduced").id;
        let mother = f.found_group(&w, DEN, VH, StartingStores::FULL, EAST, 1)[0];
        assert!(pup < mother, "fixture: the pup decides before its mother");
        own_heuristic(&mut f, mother);
        make_dependent(&mut f, pup, mother);
        own_heuristic(&mut f, pup);
        f.body_mut(pup).age_ticks = (age_s / DT).round() as u64;
        place(&mut f, pup, den_centre(), EAST);
        hungry(&mut f, pup, 0.5);
        let a = animal(&f, pup);
        assert!(crate::social::dependent(&f.config, &a), "fixture: a dependent pup");
        assert_eq!(f.den_of(pup), Some(DEN), "fixture: its den is its mother's");
        let travels = crate::pack::tactics::pup_travels(f.config.founder(VH).pack.as_ref().unwrap(), &a);
        assert_eq!(travels, age_s >= 0.5 * INDEPENDENCE_S, "fixture: the pup's age is on the intended side of the travel age");
        Scene { w, f, flora: Flora::new(FloraConfig::default()), mother, pup }
    }

    /// One tick, the pup held hungry.
    fn step(&mut self) {
        hungry(&mut self.f, self.pup, 0.5);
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

    /// A grown Veilhound of its own den 20 m off; tied to the pup and its mother when `packmate`.
    fn grown_other(&mut self, packmate: bool) -> u64 {
        let o = self.f.found_group(&self.w, site_east(20.0), VH, StartingStores::FULL, WEST, 1)[0];
        own_heuristic(&mut self.f, o);
        if packmate {
            tie(&mut self.f, o, self.mother, BondKind::Companion);
            tie(&mut self.f, o, self.pup, BondKind::Companion);
        }
        assert_eq!(crate::pack::packmate(&self.f, self.pup, o), packmate, "fixture: the pup's tie to the other");
        o
    }
}

/// The adult's walking speed at [`WALK`], metres a second.
fn walk_m_per_s(f: &Fauna) -> f64 {
    WALK * f.config.manifest(VH).cruise_m_per_s
}

/// Hound `id` walked (scripted) east along the den's row from the den centre to `to_m` east, at
/// [`WALK`], one tick: `t` ticks after setting out. Returns whether it has arrived (then it
/// stands there).
fn walk_out(f: &mut Fauna, id: u64, t: usize, to_m: f64) -> bool {
    let (dx, dz) = den_centre();
    let d = (walk_m_per_s(f) * t as f64 * DT).min(to_m);
    let arrived = d >= to_m;
    hold(f, id, (dx + d, dz), EAST, if arrived { 0.0 } else { WALK });
    arrived
}

/// What a watch saw of the pup.
#[derive(Debug, Default)]
struct Seen {
    /// Its farthest from the den, metres.
    far_m: f64,
    /// Ticks its stomach rose while within 1.5 m of the kill.
    ate_at_kill: usize,
    /// The tick it first came within 1.5 m of the kill, and the tick the mother did.
    pup_at_kill: Option<usize>,
    mother_at_kill: Option<usize>,
    /// Within the den radius at the end.
    home_at_end: bool,
}

/// The mother walks from the den to stand 0.9 m short of a kill [`KILL_AT_M`] east (scripted),
/// then is left to her own heuristic there, held hungry; the pup is watched `secs`.
fn follow_to_kill(age_s: f64, secs: f64) -> Seen {
    let mut s = Scene::new(age_s, |_| {});
    let site = site_east(KILL_AT_M);
    let kill = crate::pack::centre(site, VOXEL_M);
    s.f.lay_remains(site, PREY, 3.0, 0.0, VOXEL_M).expect("a dead body is laid");
    let stand_m = kill.0 - 0.9 - den_centre().0;
    let mut seen = Seen::default();
    let mut walking = true;
    for t in 0..ticks(secs) {
        if walking {
            walking = !walk_out(&mut s.f, s.mother, t, stand_m);
        } else {
            hungry(&mut s.f, s.mother, 1.0);
        }
        let p0 = animal(&s.f, s.pup).stomach.organic();
        s.step();
        let near = s.from(s.pup, kill) < 1.5;
        if near && animal(&s.f, s.pup).stomach.organic() > p0 {
            seen.ate_at_kill += 1;
        }
        if near {
            seen.pup_at_kill.get_or_insert(t);
        }
        if s.from(s.mother, kill) < 1.5 {
            seen.mother_at_kill.get_or_insert(t);
        }
        seen.far_m = seen.far_m.max(s.from_den(s.pup));
    }
    seen.home_at_end = s.from_den(s.pup) <= DEN_R;
    seen
}

/// **A travelling pup follows its mother out to a kill and eats there.** A hungry pup old enough
/// to travel, at the den; its mother walks from the den to a kill 6 m east (beyond the pup's 3 m
/// sight from the den, howls not heeded). Within 40 s the pup comes to the kill after her and its
/// stomach rises there.
#[test]
fn bonds_pupfollow_a_travelling_pup_follows_its_mother_out_and_eats_at_the_kill() {
    assert!(KILL_AT_M > SIGHT_M + DEN_R, "fixture: the kill is out of the pup's sight at the den");
    let seen = follow_to_kill(TRAVEL_AGE_S, 40.0);
    let (Some(m), Some(p)) = (seen.mother_at_kill, seen.pup_at_kill) else { panic!("the pup reaches the kill ({seen:?})") };
    assert!(p > m, "the pup arrives behind its mother ({seen:?})");
    assert!(seen.ate_at_kill > 0, "the pup eats at the kill ({seen:?})");
}

/// **A young pup stays.** The same walk with a pup below the travel age: it stays within the
/// den radius throughout.
#[test]
fn bonds_pupfollow_a_young_pup_does_not_follow() {
    let seen = follow_to_kill(YOUNG_AGE_S, 30.0);
    assert!(seen.far_m <= DEN_R, "the young pup keeps to the den ({seen:?})");
}

/// **With the mother staying at the den it stays.** The kill 6 m east, the mother standing in the
/// den (held hungry, still): through 30 s the travelling pup stays within the den radius.
#[test]
fn bonds_pupfollow_with_its_mother_staying_the_pup_stays() {
    let mut s = Scene::new(TRAVEL_AGE_S, |_| {});
    s.f.lay_remains(site_east(KILL_AT_M), PREY, 3.0, 0.0, VOXEL_M).expect("a dead body is laid");
    let at = (den_centre().0 - 0.6, den_centre().1);
    let mut far = 0.0f64;
    for _ in 0..ticks(30.0) {
        hold(&mut s.f, s.mother, at, WEST, 0.0);
        s.step();
        far = far.max(s.from_den(s.pup));
    }
    assert!(far <= DEN_R, "the pup stays at the den ({far:.2} m out)");
}

/// **The leash.** The mother walks on east to 12 m (beyond `pup_kill_m` 8 m) and stands there,
/// no kill out. The pup follows, gets farther than 6 m from the den but never more than half a
/// metre past the leash, and is back within the den radius by 50 s.
#[test]
fn bonds_pupfollow_the_pup_stops_at_the_leash_and_goes_home() {
    let mut s = Scene::new(TRAVEL_AGE_S, |_| {});
    let mut far = 0.0f64;
    for t in 0..ticks(50.0) {
        walk_out(&mut s.f, s.mother, t, 12.0);
        s.step();
        far = far.max(s.from_den(s.pup));
    }
    assert!(far > 6.0, "the pup follows its mother out ({far:.2} m)");
    assert!(far <= LEASH_M + 0.5, "no farther than the leash ({far:.2} m, leash {LEASH_M} m)");
    assert!(s.from_den(s.pup) <= DEN_R, "it walks home ({:.2} m out at the end)", s.from_den(s.pup));
}

/// **A run turns it back.** The mother walks 3 m out, then runs on east (held forward [`RUN`],
/// above cruise) to 14 m. Once she runs the pup goes no farther than 4 m from the den and is
/// back within the den radius 20 s later.
#[test]
fn bonds_pupfollow_the_pup_turns_back_when_its_carer_runs() {
    let mut s = Scene::new(TRAVEL_AGE_S, |_| {});
    let run_m_per_s = RUN * s.f.config.manifest(VH).cruise_m_per_s;
    let mut t = 0;
    while !walk_out(&mut s.f, s.mother, t, 3.0) {
        s.step();
        t += 1;
        assert!(t < ticks(20.0), "fixture: the walk ends");
    }
    s.step();
    let out = s.from_den(s.pup);
    assert!(out > DEN_R, "fixture: the pup has followed out ({out:.2} m)");
    let mut far = 0.0f64;
    let x0 = den_centre().0 + 3.0;
    for k in 0..ticks(20.0) {
        let d = (run_m_per_s * k as f64 * DT).min(11.0);
        hold(&mut s.f, s.mother, (x0 + d, den_centre().1), EAST, if d < 11.0 { RUN } else { 0.0 });
        s.step();
        far = far.max(s.from_den(s.pup));
    }
    assert!(far <= 4.0, "it does not follow the run ({far:.2} m)");
    assert!(s.from_den(s.pup) <= DEN_R, "it walks home ({:.2} m out)", s.from_den(s.pup));
}

/// **No stranger is followed.** The mother standing in the den; a grown Veilhound of another
/// pack (no tie to the pup) walks from the den centre out to 6 m east, hungry, at a walk: the pup
/// stays within the den radius throughout 30 s. A packmate walking the same way is followed
/// (farther than 3 m out), the contrast that shows the walk is one the pup would follow.
#[test]
fn bonds_pupfollow_the_pup_does_not_follow_a_stranger() {
    for packmate in [false, true] {
        let mut s = Scene::new(TRAVEL_AGE_S, |_| {});
        let o = s.grown_other(packmate);
        let at = (den_centre().0 - 0.6, den_centre().1);
        let mut far = 0.0f64;
        for t in 0..ticks(30.0) {
            hold(&mut s.f, s.mother, at, WEST, 0.0);
            walk_out(&mut s.f, o, t, 6.0);
            s.step();
            far = far.max(s.from_den(s.pup));
        }
        if packmate {
            assert!(far > 3.0, "a packmate walking out is followed ({far:.2} m)");
        } else {
            assert!(far <= DEN_R, "a stranger is not followed ({far:.2} m)");
        }
    }
}

/// The regroup howl's kind.
const REGROUP: usize = super::super::REGROUP_HOWL;

/// **The howl path without following.** `pup_follow_m` 0, howls heeded: the mother feeds at a
/// kill 6 m east (placed there, out of the pup's sight) and howls (heard 20 m off, at most once a
/// second). The hungry travelling pup comes within 1.5 m of where the howl came from within 30 s.
#[test]
fn bonds_pupfollow_the_howl_still_brings_a_pup_with_following_off() {
    let mut s = Scene::new(TRAVEL_AGE_S, |c| {
        let phys = &mut c.founders[VH.index()];
        let pk = phys.pack.as_mut().unwrap();
        pk.pup_follow_m = 0.0;
        pk.tactics.heed_howl = true;
        pk.tactics.howl_keep_s = 60.0;
        pk.tactics.follow_m = 0.5;
        let t = &mut phys.calls;
        t.range_m = 20.0;
        t.loudness[REGROUP] = 1.0;
        t.cooldown_s[REGROUP] = 1.0;
        t.sensed[REGROUP] = false;
        t.records = 4;
        t.keep_s = 60.0;
        t.refractory_s = 0.5;
        t.dedup_m = 2.0;
        t.recognise_voice = true;
    });
    let site = site_east(KILL_AT_M);
    let kill = crate::pack::centre(site, VOXEL_M);
    place(&mut s.f, s.mother, (kill.0 - 0.9, kill.1), EAST);
    hungry(&mut s.f, s.mother, 1.0);
    s.f.lay_remains(site, PREY, 3.0, 0.0, VOXEL_M).expect("a dead body is laid");
    let (mut howl, mut near) = (None, f64::INFINITY);
    for _ in 0..ticks(30.0) {
        s.step();
        hungry(&mut s.f, s.mother, 1.0);
        if howl.is_none() {
            howl = crate::calls::heard(&s.f, s.pup).iter().find(|r| usize::from(r.kind) == REGROUP && crate::calls::from_own(r)).map(|r| (r.x, r.z));
        }
        if let Some(h) = howl {
            near = near.min(s.from(s.pup, h));
        }
    }
    assert!(howl.is_some(), "fixture: the pup hears its mother's regroup howl");
    assert!(near <= 1.5, "the pup walks to the howl ({near:.2} m at nearest)");
}
