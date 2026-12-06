//! **BONDS-PUPFLEE, the independent pass** (`/build/scratch/BONDS/brief-pupflee-tests.md`;
//! Wrysk 2026-12-05: "pups run home when strangers show up"). Written from the brief's nine
//! statements, not from the package's own tests. A "stranger" is a grown Veilhound the pup
//! senses that is not its packmate.
//!
//! 1. A travelling pup eating at a kill outside its den radius, a grown stranger coming into its
//!    senses: it leaves the kill, hungry or not, and is home within a bound, faster than the same
//!    pup walks home sated.
//! 2. A grown packmate arriving instead: it keeps eating.
//! 3. Another pack's pup arriving instead: it keeps eating.
//! 4. A stranger in its senses, a pup at the den sets out for no kill and no howl (control: it
//!    goes without the stranger).
//! 5. After the stranger is gone it stays in for the hold `H`, then goes out; two `H` values.
//! 6. With a stranger in sight a pup at the den still eats food at the den (a carcass in the den
//!    radius; a fed packmate feeding it).
//! 7. A grown packmate at the same kill is not sent home by this rule.
//! 8. The pup is never wounded (checked every tick of every scene).
//! 9. A save and load in the middle of a hold keeps the pup in for the rest of it.
//!
//! Whole-tick scenes on the BONDS-EAT independent plain: flat soil 40 m round and 4 m deep, the
//! day clock off, every Veilhound awake always, on its own heuristic with a neutral temperament
//! unless held still. Every knob a case relies on is set here (den radius 1 m, `pup_feast_m`
//! 2 m, `pup_kill_m` 8 m, independence at 1000 s with travel from half of it, sight 12 m all
//! round, a percept lost after 1 s, meetings within 3 m, the young-looking cut at 0.8 of the
//! adult length, the hold per case); no tuned default is asserted. A newcomer "held still" runs
//! a fixed do-nothing controller, so only its presence acts. A child of `tactics_tests`.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, drive};
use crate::bonds::BondKind;
use crate::test_social::{make_dependent, tie};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
/// The lineage of every dead body laid here.
const PREY: Founder = Founder::Loftstrider;
const W: u32 = 160;
const D: u32 = 16;
/// The pup's den: column 32, row 8 (centre x 8.125 m, z 2.125 m).
const DEN: Site = Site { x: 32, y: SURFACE_Y, z: 8 };
/// The other pack's den, 20 m round the ring from [`DEN`] (as far as the ring allows).
const OTHER_DEN: Site = Site { x: 112, y: SURFACE_Y, z: 8 };
const DEN_R: f64 = 1.0;
const FEAST_M: f64 = 2.0;
const KILL_M: f64 = 8.0;
const INDEPENDENCE_S: f64 = 1000.0;
const TRAVEL_FRACTION: f64 = 0.5;
const TRAVEL_AGE_S: f64 = 0.6 * INDEPENDENCE_S;
const SIGHT_M: f64 = 12.0;
/// How long a percept stays fresh unsensed, seconds (explicit and short, so "gone" is crisp).
const LOST_S: f64 = 1.0;
const YOUNG_FRACTION: f64 = 0.8;
/// The hold in cases that do not vary it, seconds: longer than any watch here.
const LONG_HOLD_S: f64 = 300.0;
const CARCASS_ORGANIC: f64 = 3.0;
/// The kill lies this far east of the den centre: beyond the den radius and `pup_feast_m`,
/// within `pup_kill_m`.
const KILL_DX: f64 = 5.0;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

fn den_centre() -> (f64, f64) {
    crate::pack::centre(DEN, VOXEL_M)
}

fn site_east(dx: f64) -> Site {
    Site { x: ((den_centre().0 + dx) / VOXEL_M).floor() as u32, y: SURFACE_Y, z: DEN.z }
}

fn face_centre(s: Site) -> (f64, f64) {
    crate::pack::centre(s, VOXEL_M)
}

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 5207,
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

fn config(hold_s: f64) -> FaunaConfig {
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
    pk.pup_feast_m = FEAST_M;
    pk.pup_kill_m = KILL_M;
    pk.pup_travel_age_fraction = TRAVEL_FRACTION;
    pk.independence_age_s = INDEPENDENCE_S;
    pk.pup_flee_hold_s = hold_s;
    pk.close_in_m = 2.5;
    let t = &mut pk.tactics;
    t.heed_howl = true;
    t.howl_keep_s = 60.0;
    t.follow_m = 0.5;
    t.meet_m = 3.0;
    t.young_length_fraction = YOUNG_FRACTION;
    c
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
    /// Pups whose wound is checked after every step (requirement 8).
    pups: Vec<u64>,
}

fn scene(hold_s: f64) -> Scene {
    scene_with(hold_s, |_| {})
}

fn scene_with(hold_s: f64, edit: impl FnOnce(&mut FaunaConfig)) -> Scene {
    let mut c = config(hold_s);
    edit(&mut c);
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    Scene { w: plain(), f, flora: Flora::new(FloraConfig::default()), pups: Vec::new() }
}

impl Scene {
    /// One tick; then **requirement 8**: no watched pup is wounded.
    fn step(&mut self) {
        self.f.step_with(&self.w, &mut self.flora, 1);
        for &p in &self.pups {
            let wound = animal(&self.f, p).wound;
            assert!(wound == 0.0, "tick {}: pup {p} is wounded ({wound})", self.f.tick());
        }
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

/// Held still: a fixed controller that neither moves nor feeds, so the body acts by presence only.
fn still(f: &mut Fauna, id: u64) {
    drive(f, id, 0.0, false);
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
    let k = f.config.founder(VH).gut.capacity(animal(f, id).body);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()].organic = k;
    m.eating = false;
    m.reserve = c;
}

/// Body length over its lineage's adult length (the young-looking test reads this).
fn length_fraction(f: &Fauna, id: u64) -> f64 {
    let phys = f.config.founder(VH);
    phys.body_at(animal(f, id).body).length_m / phys.adult_length_m
}

/// `n` grown hounds founded at `den` (one group, packmates), each on its own heuristic.
fn grown_at(s: &mut Scene, den: Site, n: usize) -> Vec<u64> {
    let ids = s.f.found_group(&s.w, den, VH, StartingStores::FULL, EAST, n);
    assert_eq!(ids.len(), n, "fixture: the group");
    for &id in &ids {
        own_heuristic(&mut s.f, id);
        assert!(crate::pack::grown_hound(&s.f.config, &animal(&s.f, id)), "fixture: grown");
        assert!(length_fraction(&s.f, id) >= YOUNG_FRACTION, "fixture: a grown hound does not look young");
    }
    ids
}

/// A dependent pup of `mother`'s at `site` (its den hers), `age_s` old, hungry, on its heuristic.
fn pup_at(s: &mut Scene, site: Site, mother: u64, age_s: f64) -> u64 {
    assert!(
        s.f.apply(&s.w, Command::IntroduceFounderOnFace { site, founder: VH, stores: StartingStores { body: 0.3, reserve: 0.5 }, heading_rad: EAST }),
        "fixture: the pup"
    );
    let id = s.f.animals().last().expect("just introduced").id;
    make_dependent(&mut s.f, id, mother);
    own_heuristic(&mut s.f, id);
    s.f.body_mut(id).age_ticks = (age_s / DT).round() as u64;
    place(&mut s.f, id, face_centre(site), EAST);
    hungry(&mut s.f, id, 0.5);
    let a = animal(&s.f, id);
    assert!(crate::social::dependent(&s.f.config, &a), "fixture: a dependent pup");
    assert_eq!(s.f.den_of(id), Some(site), "fixture: its den is its mother's");
    assert!(length_fraction(&s.f, id) < YOUNG_FRACTION, "fixture: the pup looks young");
    id
}

fn lay(s: &mut Scene, site: Site) -> u64 {
    s.f.lay_remains(site, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a dead body is laid")
}

/// A grown hound of another pack (its own group at [`OTHER_DEN`]), held still, with no tie to
/// pup `p`.
fn stranger(s: &mut Scene, p: u64) -> u64 {
    let id = grown_at(s, OTHER_DEN, 1)[0];
    still(&mut s.f, id);
    fed(&mut s.f, id);
    assert!(!crate::pack::packmate(&s.f, p, id), "fixture: the stranger is not the pup's packmate");
    id
}

/// Out of every sense of everything near the den: 20 m round the ring from the den, 15 m from
/// the kill.
fn far_away() -> (f64, f64) {
    face_centre(OTHER_DEN)
}

/// The kill scene: the pup's mother hungry beside a kill [`KILL_DX`] east of the den, held
/// hungry every tick by the watches so she keeps feeding there; her travelling pup hungry at the
/// den. Returns the scene, the mother, the pup and the kill's centre.
fn kill_scene(hold_s: f64) -> (Scene, u64, u64, (f64, f64)) {
    let mut s = scene(hold_s);
    let b = grown_at(&mut s, DEN, 1)[0];
    let p = pup_at(&mut s, DEN, b, TRAVEL_AGE_S);
    s.pups.push(p);
    let site = site_east(KILL_DX);
    let k = face_centre(site);
    place(&mut s.f, b, (k.0 - 0.9, k.1), EAST);
    hungry(&mut s.f, b, 1.0);
    lay(&mut s, site);
    (s, b, p, k)
}

// ------------------------------------------------------------------ 1. it runs home from the kill

/// The pup put at the kill (0.6 m short of its centre), eating or sated; optionally a held-still
/// newcomer `who` set 5 m east of the kill at `arrive_s`. Watches until the pup is within the den
/// radius or `secs` pass. Returns the seconds from arrival to home (`None`: not home), and
/// whether the pup's stomach rose at the kill before the arrival.
fn flee_run(sated: bool, arrive_s: f64, secs: f64, with_stranger: bool) -> (Option<f64>, bool) {
    let (mut s, b, p, k) = kill_scene(LONG_HOLD_S);
    place(&mut s.f, p, (k.0 - 0.6, k.1 + 0.4), EAST);
    let st = with_stranger.then(|| {
        let st = stranger(&mut s, p);
        place(&mut s.f, st, far_away(), WEST);
        st
    });
    let mut ate_before = false;
    for t in 0..ticks(secs) {
        if t == ticks(arrive_s) {
            if let Some(st) = st {
                place(&mut s.f, st, (k.0 + 5.0, k.1), WEST);
            }
        }
        if sated {
            fed(&mut s.f, p);
        }
        let p0 = stomach(&s.f, p);
        s.step();
        hungry(&mut s.f, b, 1.0);
        if t < ticks(arrive_s) {
            ate_before |= stomach(&s.f, p) > p0;
            assert!(s.from(p, k) < 1.5, "tick {t}: fixture: the pup is at the kill before the arrival");
        } else if s.from_den(p) <= DEN_R {
            return (Some((t + 1 - ticks(arrive_s)) as f64 * DT), ate_before);
        }
    }
    (None, ate_before)
}

/// **Requirement 1.** The sated pup with no stranger walks home (BONDS-EAT): `walk` seconds. The
/// same sated pup with a stranger appearing 5 m beyond the kill is home in at most 0.9 of that
/// (the 10 % covers the shared turn-and-start; a flight at walking pace takes the same time).
/// The hungry pup, having eaten at the kill for 2 s, leaves when the stranger appears and is home
/// within the same bound, though hungry.
#[test]
fn bonds_pupflee_indep_a_pup_at_a_kill_runs_home_when_a_stranger_shows_up_hungry_or_not() {
    let (walk, _) = flee_run(true, 0.0, 40.0, false);
    let walk = walk.expect("fixture: the sated pup walks home from the kill within 40 s");
    let (flee_sated, _) = flee_run(true, 0.0, 40.0, true);
    let flee_sated = flee_sated.expect("the sated pup with a stranger in sight gets home");
    assert!(flee_sated <= 0.9 * walk, "the sated pup runs home faster than it walks: {flee_sated:.2} s against {walk:.2} s walking");

    let (flee_hungry, ate) = flee_run(false, 2.0, 40.0, true);
    assert!(ate, "fixture: the hungry pup ate at the kill before the stranger came");
    let flee_hungry = flee_hungry.expect("the hungry pup leaves the kill and gets home when a stranger shows up");
    assert!(flee_hungry <= 0.9 * walk, "the hungry pup runs home faster than the sated one walks: {flee_hungry:.2} s against {walk:.2} s");
}

// ------------------------------------------------------------------ 2, 3. newcomers that are not strangers

#[derive(Debug, Default)]
struct StaySeen {
    far_from_kill_m: f64,
    ate_ticks: usize,
    ate_in_last_s: bool,
}

/// The hungry pup at the kill, held hungry (its stomach emptied before every tick, so it can
/// never be sated), `newcomer` placed held still 3 m east of the kill. Watched 15 s.
fn stays_with(s: &mut Scene, b: u64, p: u64, k: (f64, f64), newcomer: u64) -> StaySeen {
    place(&mut s.f, p, (k.0 - 0.6, k.1 + 0.4), EAST);
    still(&mut s.f, newcomer);
    place(&mut s.f, newcomer, (k.0 + 3.0, k.1), WEST);
    let mut seen = StaySeen::default();
    let n = ticks(15.0);
    for t in 0..n {
        hungry(&mut s.f, p, 0.5);
        s.step();
        hungry(&mut s.f, b, 1.0);
        seen.far_from_kill_m = seen.far_from_kill_m.max(s.from(p, k));
        if stomach(&s.f, p) > 0.0 {
            seen.ate_ticks += 1;
            seen.ate_in_last_s |= t >= n - ticks(1.0);
        }
    }
    seen
}

/// **Requirement 2.** A grown packmate (of the pup's group, tied to it) arrives 3 m from the
/// kill: the pup stays at the kill and is still eating in the last second.
#[test]
fn bonds_pupflee_indep_a_grown_packmate_arriving_does_not_send_the_pup_home() {
    let (mut s, b, p, k) = kill_scene(LONG_HOLD_S);
    let mate = s.f.found_group(&s.w, DEN, VH, StartingStores::FULL, WEST, 1)[0];
    tie(&mut s.f, mate, b, BondKind::Companion);
    tie(&mut s.f, mate, p, BondKind::Companion);
    fed(&mut s.f, mate);
    assert!(crate::pack::grown_hound(&s.f.config, &animal(&s.f, mate)), "fixture: grown");
    assert!(crate::pack::packmate(&s.f, p, mate), "fixture: the newcomer is the pup's packmate");
    let seen = stays_with(&mut s, b, p, k, mate);
    assert!(seen.far_from_kill_m < 1.5, "the pup stays at the kill ({seen:?})");
    assert!(seen.ate_in_last_s, "the pup keeps eating ({seen:?})");
}

/// **Requirement 3.** Another pack's pup (young-looking, dependent on a grown hound of another
/// pack who stays 15 m off, out of sight) arrives 3 m from the kill: the pup stays and eats.
#[test]
fn bonds_pupflee_indep_another_packs_pup_arriving_does_not_send_the_pup_home() {
    let (mut s, b, p, k) = kill_scene(LONG_HOLD_S);
    let other = stranger(&mut s, p);
    place(&mut s.f, other, far_away(), WEST);
    let other_pup = pup_at(&mut s, OTHER_DEN, other, TRAVEL_AGE_S);
    assert!(!crate::pack::packmate(&s.f, p, other_pup), "fixture: the other pup is not a packmate");
    let seen = stays_with(&mut s, b, p, k, other_pup);
    assert!(seen.far_from_kill_m < 1.5, "the pup stays at the kill ({seen:?})");
    assert!(seen.ate_in_last_s, "the pup keeps eating ({seen:?})");
}

// ------------------------------------------------------------------ 4. it does not set out

/// The pup at the den, its mother feeding at the kill; a stranger held still 5 m west of the den
/// (in the pup's sight, 11 m from the mother) when `with_stranger`. Watched 20 s: the farthest
/// the pup got from the den, whether it was hungry at the end, and whether the mother fed.
fn den_watch(with_stranger: bool) -> (f64, bool, bool) {
    let (mut s, b, p, k) = kill_scene(LONG_HOLD_S);
    if with_stranger {
        let st = stranger(&mut s, p);
        let (cx, cz) = den_centre();
        place(&mut s.f, st, (cx - 5.0, cz), EAST);
    }
    let mut far = 0.0f64;
    let mut mother_fed = false;
    for _ in 0..ticks(20.0) {
        s.step();
        hungry(&mut s.f, b, 1.0);
        far = far.max(s.from_den(p));
        mother_fed |= animal(&s.f, b).founder_state.held.feed > 0.0 && s.from(b, k) < 1.5;
    }
    (far, animal(&s.f, p).eating, mother_fed)
}

/// The howl scene of the BONDS-EAT independent pass: sight 3 m, the mother feeding 6 m out and
/// howling (regroup, heard 20 m, once a second); optionally a stranger held still 2.5 m west of
/// the den (within the pup's 3 m sight, 8.5 m from the mother). Returns whether the pup heard her
/// howl, the farthest it got from the den, and whether it was hungry throughout.
fn howl_watch(with_stranger: bool) -> (bool, f64, bool) {
    const REGROUP: usize = super::super::REGROUP_HOWL;
    let mut s = scene_with(LONG_HOLD_S, |c| {
        let phys = &mut c.founders[VH.index()];
        phys.senses.sight_m = 3.0;
        phys.senses.sight_night_m = 3.0;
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
    let b = grown_at(&mut s, DEN, 1)[0];
    let p = pup_at(&mut s, DEN, b, TRAVEL_AGE_S);
    s.pups.push(p);
    let site = site_east(6.0);
    let k = face_centre(site);
    place(&mut s.f, b, (k.0 - 0.9, k.1), EAST);
    hungry(&mut s.f, b, 1.0);
    lay(&mut s, site);
    if with_stranger {
        let st = stranger(&mut s, p);
        let (cx, cz) = den_centre();
        place(&mut s.f, st, (cx - 2.5, cz), EAST);
    }
    let (mut heard, mut far, mut hungry_throughout) = (false, 0.0f64, true);
    for _ in 0..ticks(30.0) {
        s.step();
        hungry(&mut s.f, b, 1.0);
        heard |= crate::calls::heard(&s.f, p).iter().any(|r| usize::from(r.kind) == REGROUP && crate::calls::from_own(r));
        far = far.max(s.from_den(p));
        hungry_throughout &= animal(&s.f, p).eating;
    }
    (heard, far, hungry_throughout)
}

/// **Requirement 4, the kill and the howl.** Control: without a stranger the hungry pup leaves
/// the den radius for its mother's kill, and (in the howl scene) for her howl. With a stranger
/// held in its senses, hungry throughout, it stays within the den radius in both.
#[test]
fn bonds_pupflee_indep_a_pup_at_the_den_with_a_stranger_in_sight_sets_out_for_no_kill_and_no_howl() {
    let (far, _, mother_fed) = den_watch(false);
    assert!(mother_fed && far > DEN_R, "control: without a stranger the pup goes to the kill (far {far:.2} m, mother fed {mother_fed})");
    let (far, hungry_end, mother_fed) = den_watch(true);
    assert!(mother_fed && hungry_end, "fixture: the mother fed at the kill and the pup stayed hungry (fed {mother_fed}, hungry {hungry_end})");
    assert!(far <= DEN_R, "with a stranger in sight the pup does not set out for the kill ({far:.2} m out)");

    let (heard, far, _) = howl_watch(false);
    assert!(heard && far > DEN_R, "control: without a stranger the pup follows its mother's howl (heard {heard}, far {far:.2} m)");
    let (heard, far, hungry_throughout) = howl_watch(true);
    assert!(heard && hungry_throughout, "fixture: the pup heard the howl, hungry throughout (heard {heard}, hungry {hungry_throughout})");
    assert!(far <= DEN_R, "with a stranger in sight the pup does not set out for the howl ({far:.2} m out)");
}

// ------------------------------------------------------------------ 5, 9. the hold

/// Seconds the hungry pup takes to leave the den radius for the kill with no stranger at all.
fn time_to_leave() -> f64 {
    let (mut s, b, p, _) = kill_scene(LONG_HOLD_S);
    for t in 0..ticks(30.0) {
        s.step();
        hungry(&mut s.f, b, 1.0);
        if s.from_den(p) > DEN_R {
            return (t + 1) as f64 * DT;
        }
    }
    panic!("fixture: without a stranger the pup leaves the den for the kill within 30 s");
}

/// Slack for the step from "alarm over" to "beyond the den radius", seconds, past the control's
/// own leaving time: one percept loss plus 2 s for the pup's first steps and turn.
fn slack(leave_s: f64) -> f64 {
    LOST_S + leave_s + 2.0
}

/// The kill scene with hold `hold_s`; a stranger held still 5 m west of the den in the pup's
/// sight for the first 3 s, then put [`far_away`]. If `save_after_s` is given, the whole layer is
/// saved and loaded that long after the stranger left (controllers reinstalled, as a driver
/// does). Returns the seconds after the stranger left at which the pup first was beyond the den
/// radius (`None` within `watch_s`).
fn hold_run(hold_s: f64, save_after_s: Option<f64>, watch_s: f64) -> Option<f64> {
    let (mut s, b, p, _) = kill_scene(hold_s);
    let st = stranger(&mut s, p);
    let (cx, cz) = den_centre();
    place(&mut s.f, st, (cx - 5.0, cz), EAST);
    let present = ticks(3.0);
    for t in 0..present {
        s.step();
        hungry(&mut s.f, b, 1.0);
        assert!(s.from_den(p) <= DEN_R, "tick {t}: the pup stays in while the stranger is in sight");
    }
    place(&mut s.f, st, far_away(), EAST);
    for t in 0..ticks(watch_s) {
        if save_after_s.is_some_and(|x| t == ticks(x)) {
            let bytes = crate::snapshot::encode(&s.f);
            s.f = crate::snapshot::decode(&bytes).expect("the layer loads");
            s.f.set_births_enabled(false);
            assert_eq!(s.f.config().founder(VH).pack.unwrap().pup_flee_hold_s, hold_s, "fixture: the hold knob loads");
            for id in [b, p] {
                own_heuristic(&mut s.f, id);
            }
            still(&mut s.f, st);
            assert_eq!(s.f.den_of(p), Some(DEN), "fixture: the pup's den loads");
        }
        s.step();
        hungry(&mut s.f, b, 1.0);
        if s.from_den(p) > DEN_R {
            return Some((t + 1) as f64 * DT);
        }
    }
    None
}

/// **Requirement 5.** With hold 4 s and with hold 16 s, the hungry pup does not leave the den
/// radius before the hold has passed since the stranger left its senses, and does leave within
/// the hold plus [`slack`]. The slack is short enough that the 4 s case must be out before the
/// 16 s case may be: a fixed hold of either length fails one of them.
#[test]
fn bonds_pupflee_indep_after_the_stranger_goes_the_pup_stays_in_for_the_hold_then_goes_out() {
    let leave = time_to_leave();
    let (short, long) = (4.0, 16.0);
    assert!(short + slack(leave) < long, "fixture: the two holds are told apart (leave {leave:.2} s, slack {:.2} s)", slack(leave));
    for hold in [short, long] {
        let out = hold_run(hold, None, hold + slack(leave) + 5.0);
        let out = out.unwrap_or_else(|| panic!("hold {hold} s: the pup goes out again after the hold"));
        assert!(out >= hold, "hold {hold} s: the pup left the den {out:.2} s after the stranger left, before the hold passed");
        assert!(out <= hold + slack(leave), "hold {hold} s: the pup left only {out:.2} s after the stranger left (bound {:.2} s)", hold + slack(leave));
    }
}

/// **Requirement 9.** Hold 16 s; the layer saved and loaded 6 s after the stranger left: the pup
/// still does not leave the den radius before the 16 s have passed, and does go out within the
/// slack after (so the loaded scene is live, not frozen).
#[test]
fn bonds_pupflee_indep_a_save_and_load_mid_hold_keeps_the_pup_in_for_the_rest_of_it() {
    let leave = time_to_leave();
    let hold = 16.0;
    let out = hold_run(hold, Some(6.0), hold + slack(leave) + 5.0);
    let out = out.expect("after the load the pup goes out again once the hold has passed");
    assert!(out >= hold, "the loaded pup left the den {out:.2} s after the stranger left, before the 16 s hold passed");
    assert!(out <= hold + slack(leave), "the loaded pup left only {out:.2} s after the stranger left (bound {:.2} s)", hold + slack(leave));
}

// ------------------------------------------------------------------ 6. it still eats at the den

/// **Requirement 6, a carcass at the den.** A stranger held still 5 m west of the den; a dead
/// body on the den's own face; the pup hungry 0.6 m from it, its mother held still 5 m east (no
/// other food in the world): the pup eats (its stomach rises, the body's matter falls) and stays
/// within the den radius.
#[test]
fn bonds_pupflee_indep_a_pup_with_a_stranger_in_sight_still_eats_a_carcass_at_the_den() {
    let mut s = scene(LONG_HOLD_S);
    let b = grown_at(&mut s, DEN, 1)[0];
    let p = pup_at(&mut s, DEN, b, TRAVEL_AGE_S);
    s.pups.push(p);
    still(&mut s.f, b);
    let (cx, cz) = den_centre();
    place(&mut s.f, b, (cx + 5.0, cz), WEST);
    let st = stranger(&mut s, p);
    place(&mut s.f, st, (cx - 5.0, cz), EAST);
    place(&mut s.f, p, (cx - 0.6, cz), EAST);
    let c = lay(&mut s, DEN);
    let held0 = s.f.view().remains.iter().find(|r| r.id == c).expect("laid").held.organic;
    let (mut peak, mut far) = (0.0f64, 0.0f64);
    for _ in 0..ticks(15.0) {
        s.step();
        peak = peak.max(stomach(&s.f, p));
        far = far.max(s.from_den(p));
    }
    let held1 = s.f.view().remains.iter().find(|r| r.id == c).map_or(0.0, |r| r.held.organic);
    assert!(peak > 0.0 && held1 < held0, "the pup eats the carcass at the den (stomach peak {peak}, carcass {held0} -> {held1})");
    assert!(far <= DEN_R, "and stays within the den radius ({far:.2} m out)");
}

/// **Requirement 6, fed by a packmate.** A stranger held still 5 m west of the den; no dead body
/// anywhere; a fed grown packmate (tied to the pup) at the den: the pup's stomach rises and it
/// stays within the den radius.
#[test]
fn bonds_pupflee_indep_a_pup_with_a_stranger_in_sight_is_still_fed_by_a_packmate_at_the_den() {
    let mut s = scene(LONG_HOLD_S);
    let ids = grown_at(&mut s, DEN, 2);
    let (b, giver) = (ids[0], ids[1]);
    let p = pup_at(&mut s, DEN, b, TRAVEL_AGE_S);
    s.pups.push(p);
    tie(&mut s.f, giver, p, BondKind::Companion);
    let (cx, cz) = den_centre();
    still(&mut s.f, b);
    place(&mut s.f, b, (cx + 5.0, cz), WEST);
    place(&mut s.f, giver, (cx + 0.4, cz), WEST);
    fed(&mut s.f, giver);
    let st = stranger(&mut s, p);
    place(&mut s.f, st, (cx - 5.0, cz), EAST);
    assert!(s.f.view().remains.is_empty(), "fixture: no dead body anywhere");
    let (mut peak, mut far) = (0.0f64, 0.0f64);
    for _ in 0..ticks(15.0) {
        s.step();
        peak = peak.max(stomach(&s.f, p));
        far = far.max(s.from_den(p));
    }
    assert!(peak > 0.0, "the pup is fed at the den by its packmate though a stranger is in sight (peak {peak})");
    assert!(far <= DEN_R, "and stays within the den radius ({far:.2} m out)");
}

// ------------------------------------------------------------------ 7, 8. a live stranger at the kill

/// **Requirements 7 and 8.** A hungry stranger on its own heuristic set 5 m east of the kill
/// (within its carcass scan) comes for the kill where the pup and its mother eat. The pup runs
/// home (within the den radius inside 20 s) and is never wounded (every tick). The mother is not
/// sent home by the pup's rule: she never comes within the den radius except by having broken
/// off (the meeting's yield step) first.
///
/// BONDS-RIVAL-MEAT3: the stranger is a grown hound in a meeting with the mother, and the
/// meeting's rules (not this case) decide whether it lives: since BONDS-RIVAL-MEAT2 it reads the
/// mother at the meat by where she stands and yields at its first step, and the mother's chase
/// may strike it in touch (`close_in_m` 2.5 m, the meeting from 3 m) until it dies. Its distance
/// is read while it lives; its yield and any death are printed.
#[test]
fn bonds_pupflee_indep_a_live_stranger_at_the_kill_sends_the_pup_home_unhurt_not_its_mother() {
    let (mut s, b, p, k) = kill_scene(LONG_HOLD_S);
    place(&mut s.f, p, (k.0 - 0.6, k.1 + 0.4), EAST);
    let st = stranger(&mut s, p);
    own_heuristic(&mut s.f, st);
    hungry(&mut s.f, st, 0.6);
    place(&mut s.f, st, (k.0 + 5.0, k.1), WEST);
    let mut pup_home = None;
    let mut yielded = false;
    let mut mother_home_without_yield = None;
    let mut stranger_near_m = f64::INFINITY;
    let mut stranger_yield: Option<(f64, bool, bool)> = None;
    let mut stranger_death: Option<(f64, Vec<crate::Departure>, crate::pack::tactics::MeetPhase)> = None;
    for t in 0..ticks(20.0) {
        // What the stranger's tactic reads of the mother this tick (the meat term's two readings).
        let mother_meat = s.f.animals().iter().position(|a| a.id == b).map(|j| {
            let view = s.w.view();
            (crate::hunt::mouth_at_meat(&s.f, j, &view), crate::hunt::eating_carrion_here(&s.f, j, &view))
        });
        let st_was = s.f.side().hounds.get(&st).map(|h| h.meet.phase).unwrap_or_default();
        let causes0 = s.f.ledger.deaths_by_cause;
        let st_alive = s.f.view().animal(st).is_some();
        s.step();
        let st_now = s.f.side().hounds.get(&st).map(|h| h.meet.phase).unwrap_or_default();
        if stranger_yield.is_none() && st_was != crate::pack::tactics::MeetPhase::Yield && st_now == crate::pack::tactics::MeetPhase::Yield {
            let (m, e) = mother_meat.unwrap_or((false, false));
            stranger_yield = Some(((t + 1) as f64 * DT, m, e));
        }
        if st_alive && s.f.view().animal(st).is_none() && stranger_death.is_none() {
            let causes = crate::Departure::ALL.into_iter().filter(|d| s.f.ledger.deaths_by_cause[d.index()] > causes0[d.index()]).collect();
            let mother_phase = s.f.side().hounds.get(&b).map(|h| h.meet.phase).unwrap_or_default();
            stranger_death = Some(((t + 1) as f64 * DT, causes, mother_phase));
        }
        if s.f.view().animal(st).is_some() {
            stranger_near_m = stranger_near_m.min(s.from(st, k));
        }
        if s.from_den(p) <= DEN_R {
            pup_home.get_or_insert(t);
        }
        let m = s.f.side().hounds.get(&b).map(|h| h.meet).unwrap_or_default();
        yielded |= m.phase == crate::pack::tactics::MeetPhase::Yield;
        if s.from_den(b) <= DEN_R && !yielded {
            mother_home_without_yield.get_or_insert(t);
        }
    }
    eprintln!(
        "BONDS-RIVAL-MEAT3 pupflee live stranger: the stranger yielded at {:?} (s, the mother at the meat by where she stands, by the eating reading); died at {:?} (s, causes, the mother's meeting phase then); came within {stranger_near_m:.2} m of the kill",
        stranger_yield, stranger_death
    );
    assert!(pup_home.is_some(), "the pup runs home from the kill when the stranger comes ({:.2} m out at the end)", s.from_den(p));
    assert_eq!(mother_home_without_yield, None, "the grown mother is not sent home as a pup is (stranger came within {stranger_near_m:.2} m of the kill)");
}
