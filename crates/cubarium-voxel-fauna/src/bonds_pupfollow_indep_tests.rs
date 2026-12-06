//! **BONDS-PUPFOLLOW, the independent pass** (`/build/scratch/BONDS/brief-pupfollow-tests.md`;
//! Wrysk 2026-12-05: pups follow a carer out to a known kill, "but they should probably be able
//! to hear the howl too"). Written from the brief's ten statements, not from the package's own
//! tests. A "carer" is a grown packmate of the pup's; "walking out" is walking away from the
//! pup's den at a walk.
//!
//! 1. A hungry travelling pup at its den follows its mother walking out to a kill it cannot see
//!    from the den (howls silenced), arrives after her and eats there; with following off
//!    (`pup_follow_m` 0) the same pup stays at the den.
//! 2. A pup below the travel age does not follow (two ways: a younger pup, and a higher
//!    `pup_travel_age_fraction`).
//! 3. A pup that is not hungry does not follow.
//! 4. A packmate standing at the den is not followed; nor one walking toward the den.
//! 5. Following a carer who walks on past `pup_kill_m`, the pup never goes beyond `pup_kill_m`
//!    (plus a small tolerance) and comes home; two `pup_kill_m` values.
//! 6. When the carer breaks into a run, the pup stops following and comes home: a scripted
//!    run, and a real chase (she rushes a calf by her own rules).
//! 7. A pup that loses its carer gives up after `pup_follow_lost_s` and comes home; with a longer
//!    hold it stays out toward her last sensed point for longer. Two holds.
//! 8. A grown hound of another pack walking out is not followed; a grown packmate (not the
//!    mother) is.
//! 9. With following off, a pup still goes to its pack's regroup howl from a kill within reach.
//! 10. The pup is never wounded (checked every tick of every scene); a save and load in
//!     mid-follow keeps it following the same carer.
//!
//! Whole-tick scenes on the BONDS-EAT independent plain: flat soil 40 m round and 4 m deep, the
//! day clock off, every Veilhound awake always. Every knob a case relies on is set here (den
//! radius 1 m, `pup_feast_m` 2 m, independence at 1000 s with travel from half of it, cruise 1
//! body length a second, percepts lost after 0.5 s, sight all round, calls silenced unless a
//! case sets them, the howl path off unless a case turns it on, and per case `pup_follow_m`,
//! `pup_follow_lost_s`, `pup_kill_m`); no tuned default is asserted.
//!
//! Fixture fact (brief): the hound rules run in id order and a pup reads its carer's movement
//! COMMAND, so the pup is founded FIRST here and every grown hound after it. A carer "walked by
//! script" runs a fixed controller (no tactic runs over it) that holds one forward command and
//! a fixed heading; where the command itself is the point (case 4, and the run in case 6) she
//! is instead HELD: her pose and held command set before every tick, her own rules running
//! after the pup has read them (a fixed controller's answer is clamped to at most 1, so it
//! cannot run, and its hungry roaming layer may override it). In case 1 the mother walks to the
//! kill by her own rules, and case 6 also has a real chase: she stalks and rushes a calf by her
//! own rules. A child of `tactics_tests`.
//!
//! BONDS-STAY (Wrysk 2026-12-05, "she stays and is fed like wolves do"): the mother of a pup
//! below the travel age holds the den and no longer walks out to a kill, so in case 2 the hound
//! walking out to the kill is a grown packmate tied to the pup and its mother (not its mother),
//! the mother resting at the den ([`kill_watch`]).

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, drive, introduce};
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
/// Another pack's den, 20 m round the ring from [`DEN`] (as far as the ring allows); also the
/// spot "out of every sense" of anything near [`DEN`].
const OTHER_DEN: Site = Site { x: 112, y: SURFACE_Y, z: 8 };
const DEN_R: f64 = 1.0;
const FEAST_M: f64 = 2.0;
const INDEPENDENCE_S: f64 = 1000.0;
const TRAVEL_FRACTION: f64 = 0.5;
/// Old enough to travel (0.6 of independence) and too young (0.4 of it).
const TRAVEL_AGE_S: f64 = 0.6 * INDEPENDENCE_S;
const YOUNG_AGE_S: f64 = 0.4 * INDEPENDENCE_S;
/// A percept stays fresh this long unsensed, seconds (short, so "out of its senses" is crisp).
const LOST_S: f64 = 0.5;
const YOUNG_FRACTION: f64 = 0.8;
/// Sight in the scripted scenes: the carer stays in view while near.
const SIGHT_M: f64 = 12.0;
/// Sight in the kill scenes: from the den the pup cannot see its mother feeding at the kill.
const HIDE_SIGHT_M: f64 = 3.5;
/// The kill in the kill scenes lies this far east of the den centre: beyond the pup's sight
/// from the den (by more than an adult's length), within the adults' carcass scan and within
/// `pup_kill_m`.
const KILL_DX: f64 = 6.5;
const SCAN_M: f64 = 8.0;
const CARCASS_ORGANIC: f64 = 3.0;
/// How far behind its carer a trailing pup keeps, metres.
const FOLLOW_M: f64 = 1.0;
/// "A small tolerance" past `pup_kill_m`, metres: the last step and the turn home.
const TOL_M: f64 = 0.5;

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

fn far_away() -> (f64, f64) {
    face_centre(OTHER_DEN)
}

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 5209,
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

/// The knobs a case varies.
#[derive(Clone, Copy, Debug)]
struct Knobs {
    sight_m: f64,
    follow_m: f64,
    follow_lost_s: f64,
    kill_m: f64,
    travel_fraction: f64,
}

const BASE: Knobs = Knobs { sight_m: SIGHT_M, follow_m: FOLLOW_M, follow_lost_s: 10.0, kill_m: 8.0, travel_fraction: TRAVEL_FRACTION };

fn config(k: Knobs) -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    c.hunt.carcass_scan_m = SCAN_M;
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Always;
    phys.cruise_body_lengths_per_s = 1.0;
    phys.intent.subject_lost_s = LOST_S;
    let s = &mut phys.senses;
    s.sight_m = k.sight_m;
    s.sight_night_m = k.sight_m;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    s.feeding_sight_fraction = 1.0;
    // Howls silenced: nothing calls, and the howl path is off (case 9 turns both back on).
    phys.calls.range_m = 0.0;
    phys.calls.loudness = [0.0; crate::calls::MAX_CALL_KINDS];
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.den_radius_m = DEN_R;
    pk.rest_radius_m = 0.5 * DEN_R;
    pk.pup_feast_m = FEAST_M;
    pk.pup_kill_m = k.kill_m;
    pk.pup_travel_age_fraction = k.travel_fraction;
    pk.independence_age_s = INDEPENDENCE_S;
    pk.pup_follow_m = k.follow_m;
    pk.pup_follow_lost_s = k.follow_lost_s;
    pk.pup_flee_hold_s = 60.0;
    let t = &mut pk.tactics;
    t.heed_howl = false;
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
    /// Pups whose wound is checked after every step (requirement 10).
    pups: Vec<u64>,
}

fn scene(k: Knobs, edit: impl FnOnce(&mut FaunaConfig)) -> Scene {
    let mut c = config(k);
    edit(&mut c);
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    Scene { w: plain(), f, flora: Flora::new(FloraConfig::default()), pups: Vec::new() }
}

impl Scene {
    /// One tick; then **requirement 10**: no watched pup is wounded.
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

    fn at(&self, id: u64) -> (f64, f64) {
        let a = animal(&self.f, id);
        (a.pose.x, a.pose.z)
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
    let k = f.config.founder(VH).gut.capacity(animal(f, id).body);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()].organic = k;
    m.eating = false;
    m.reserve = c;
}

fn length_m(f: &Fauna, id: u64) -> f64 {
    f.config.founder(VH).body_at(animal(f, id).body).length_m
}

fn held_forward(f: &Fauna, id: u64) -> f64 {
    animal(f, id).founder_state.held.forward
}

/// Where the pup starts: within the den radius, half a metre off the centre toward the north.
fn pup_spot() -> (f64, f64) {
    let (cx, cz) = den_centre();
    (cx - 0.25, cz + 0.35)
}

/// Where a carer starts at the den: just east and south of the centre, clear of the pup.
fn carer_spot() -> (f64, f64) {
    let (cx, cz) = den_centre();
    (cx + 0.2, cz - 0.3)
}

/// `n` grown hounds founded at `den` (one group, packmates), each on its own heuristic.
fn grown_at(s: &mut Scene, den: Site, n: usize) -> Vec<u64> {
    let ids = s.f.found_group(&s.w, den, VH, StartingStores::FULL, EAST, n);
    assert_eq!(ids.len(), n, "fixture: the group");
    for &id in &ids {
        own_heuristic(&mut s.f, id);
        assert!(crate::pack::grown_hound(&s.f.config, &animal(&s.f, id)), "fixture: grown");
    }
    ids
}

/// The family: the pup introduced FIRST at [`DEN`], then its mother founded there (higher id);
/// the pup made her dependent, `age_s` old, hungry, on its own heuristic at [`pup_spot`]; the
/// mother hungry on her own heuristic at [`carer_spot`] facing east. Returns (mother, pup).
fn family(s: &mut Scene, age_s: f64) -> (u64, u64) {
    assert!(
        s.f.apply(&s.w, Command::IntroduceFounderOnFace { site: DEN, founder: VH, stores: StartingStores { body: 0.3, reserve: 0.5 }, heading_rad: EAST }),
        "fixture: the pup"
    );
    let p = s.f.animals().last().expect("just introduced").id;
    let b = grown_at(s, DEN, 1)[0];
    assert!(b > p, "fixture: the pup is founded before its mother (its id is lower)");
    make_dependent(&mut s.f, p, b);
    own_heuristic(&mut s.f, p);
    s.f.body_mut(p).age_ticks = (age_s / DT).round() as u64;
    place(&mut s.f, p, pup_spot(), EAST);
    hungry(&mut s.f, p, 0.5);
    place(&mut s.f, b, carer_spot(), EAST);
    hungry(&mut s.f, b, 1.0);
    let a = animal(&s.f, p);
    assert!(crate::social::dependent(&s.f.config, &a), "fixture: a dependent pup");
    assert_eq!(s.f.den_of(p), Some(DEN), "fixture: its den is its mother's");
    assert!(crate::pack::packmate(&s.f, p, b), "fixture: the mother is the pup's packmate");
    let phys = s.f.config.founder(VH);
    assert!(length_m(&s.f, p) / phys.adult_length_m < YOUNG_FRACTION, "fixture: the pup looks young");
    s.pups.push(p);
    (b, p)
}

/// A scripted walk's forward command: 0.6 of the pup's own length over the carer's, so the
/// carer walks slower than the pup can (its full forward is never slower than this pace by
/// either reading of speed), and within a walk (above 0, at most 1).
fn pace(s: &Scene, carer: u64, p: u64) -> f64 {
    let fwd = 0.6 * length_m(&s.f, p) / length_m(&s.f, carer);
    assert!(fwd > 0.1 && fwd <= 0.6, "fixture: a walking pace ({fwd})");
    fwd
}

/// `id` walked by script: a fixed controller holding `forward` and its heading, never feeding.
fn script(s: &mut Scene, id: u64, forward: f64) {
    drive(&mut s.f, id, forward, false);
}

fn lay(s: &mut Scene, site: Site) -> u64 {
    s.f.lay_remains(site, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a dead body is laid")
}

// ------------------------------------------------------------------ 1-3. the kill out of sight

/// What a kill watch saw.
#[derive(Debug, Default)]
struct KillSeen {
    /// The farthest the pup got from the den.
    far_m: f64,
    /// First ticks: the carer within 1.5 m of the kill; the carer feeding there; the pup
    /// within 1.5 m of the kill; the pup's stomach rising beyond the den radius.
    carer_at: Option<usize>,
    carer_fed: Option<usize>,
    pup_at: Option<usize>,
    pup_ate_away: Option<usize>,
    /// The nearest the pup, within the den radius, was to its carer while she fed at the kill.
    near_feeding_carer_from_den_m: f64,
    hungry_at_end: bool,
}

/// The kill scene (sight [`HIDE_SIGHT_M`]): the family at the den, both hungry; a kill
/// [`KILL_DX`] east of the den, out of the pup's sight from the den; the carer walks to it by her
/// own rules and is held hungry every tick so she keeps feeding there (and never brings food
/// home). The carer is the mother when the pup is old enough to travel; for a pup below the
/// travel age, whose mother holds the den (BONDS-STAY), a second grown hound founded at the den
/// after the mother, tied to the pup and its mother, starting where the mother would, while the
/// mother rests at the den (hungry, her stomach empty, her reserve full). `sated`: the pup is
/// fed full before every tick. Watched `secs`.
fn kill_watch(k: Knobs, age_s: f64, sated: bool, secs: f64) -> KillSeen {
    let mut s = scene(Knobs { sight_m: HIDE_SIGHT_M, ..k }, |_| {});
    let (m, p) = family(&mut s, age_s);
    let b = if age_s >= k.travel_fraction * INDEPENDENCE_S {
        m
    } else {
        let w = grown_at(&mut s, DEN, 1)[0];
        tie(&mut s.f, w, m, BondKind::Companion);
        tie(&mut s.f, w, p, BondKind::Companion);
        let (cx, cz) = den_centre();
        place(&mut s.f, m, (cx - 0.3, cz - 0.3), EAST);
        place(&mut s.f, w, carer_spot(), EAST);
        hungry(&mut s.f, w, 1.0);
        assert!(w > p, "fixture: the carer's id is above the pup's");
        assert!(crate::pack::holds_den(&s.f, &animal(&s.f, m)), "fixture: the young pup's mother holds the den");
        assert!(crate::pack::packmate(&s.f, p, w), "fixture: the carer is the pup's packmate");
        assert_ne!(animal(&s.f, p).mother, Some(w), "fixture: the carer is not the pup's mother");
        assert!(!crate::pack::holds_den(&s.f, &animal(&s.f, w)), "fixture: the carer does not hold the den");
        w
    };
    let site = site_east(KILL_DX);
    let kp = face_centre(site);
    lay(&mut s, site);
    let mut seen = KillSeen { near_feeding_carer_from_den_m: f64::INFINITY, ..KillSeen::default() };
    for t in 0..ticks(secs) {
        if sated {
            fed(&mut s.f, p);
        }
        let p0 = stomach(&s.f, p);
        s.step();
        hungry(&mut s.f, b, 1.0);
        let d = s.from_den(p);
        seen.far_m = seen.far_m.max(d);
        let carer_near = s.from(b, kp) < 1.5;
        if carer_near {
            seen.carer_at.get_or_insert(t);
        }
        let feeding = carer_near && animal(&s.f, b).founder_state.held.feed > 0.0;
        if feeding {
            seen.carer_fed.get_or_insert(t);
            if d <= DEN_R {
                seen.near_feeding_carer_from_den_m = seen.near_feeding_carer_from_den_m.min(s.from(p, s.at(b)));
            }
        }
        if s.from(p, kp) < 1.5 {
            seen.pup_at.get_or_insert(t);
        }
        if d > DEN_R && stomach(&s.f, p) > p0 {
            seen.pup_ate_away.get_or_insert(t);
        }
    }
    seen.hungry_at_end = animal(&s.f, p).eating;
    seen
}

/// **Requirement 1.** The hungry travelling pup follows its mother out to the kill it cannot see
/// from the den: it gets there after she does and its stomach rises there (the kill is the only
/// food). Control, following off and nothing else changed: the mother still walks to the kill
/// and feeds (out of the pup's sight from the den), and the pup, hungry to the end, never leaves
/// the den radius.
#[test]
fn bonds_pupfollow_indep_a_hungry_pup_follows_its_mother_out_to_a_kill_it_cannot_see_and_eats() {
    let seen = kill_watch(BASE, TRAVEL_AGE_S, false, 45.0);
    let mother_at = seen.carer_at.unwrap_or_else(|| panic!("fixture: the mother walks to the kill by her own rules ({seen:?})"));
    assert!(seen.carer_fed.is_some(), "fixture: the mother feeds at the kill ({seen:?})");
    let pup_at = seen.pup_at.unwrap_or_else(|| panic!("the pup follows its mother out to the kill ({seen:?})"));
    assert!(pup_at > mother_at, "the pup arrives at the kill after its mother ({seen:?})");
    assert!(seen.pup_ate_away.is_some(), "the pup eats at the kill ({seen:?})");

    let off = kill_watch(Knobs { follow_m: 0.0, ..BASE }, TRAVEL_AGE_S, false, 45.0);
    assert!(off.carer_fed.is_some(), "fixture: control: the mother feeds at the kill ({off:?})");
    assert!(off.near_feeding_carer_from_den_m > HIDE_SIGHT_M, "fixture: from the den the pup cannot see its mother feed ({off:?})");
    assert!(off.hungry_at_end, "fixture: control: the pup stays hungry ({off:?})");
    assert!(off.far_m <= DEN_R, "with following off the pup stays at the den ({off:?})");
}

/// **Requirement 2.** The same scene with a pup below the travel age: a younger pup (0.4 of
/// independence, travel from 0.5), and the travelling-aged pup (0.6) with the travel age raised
/// to 0.7 of independence. Each, hungry to the end, never leaves the den radius while a grown
/// packmate walks out to the kill and feeds (its mother holds the den: [`kill_watch`]).
#[test]
fn bonds_pupfollow_indep_a_pup_below_the_travel_age_does_not_follow() {
    for (age_s, fraction) in [(YOUNG_AGE_S, TRAVEL_FRACTION), (TRAVEL_AGE_S, 0.7)] {
        assert!(age_s < fraction * INDEPENDENCE_S, "fixture: below the travel age");
        let seen = kill_watch(Knobs { travel_fraction: fraction, ..BASE }, age_s, false, 30.0);
        assert!(seen.carer_fed.is_some() && seen.hungry_at_end, "fixture: age {age_s} s, travel at {fraction}: the packmate fed at the kill and the pup stayed hungry ({seen:?})");
        assert!(seen.far_m <= DEN_R, "age {age_s} s, travel at {fraction}: a pup below the travel age does not follow ({seen:?})");
    }
}

/// **Requirement 3.** The same scene with the travelling pup kept fed full: it never leaves the
/// den radius while its mother walks out to the kill and feeds.
#[test]
fn bonds_pupfollow_indep_a_pup_that_is_not_hungry_does_not_follow() {
    let seen = kill_watch(BASE, TRAVEL_AGE_S, true, 30.0);
    assert!(seen.carer_fed.is_some(), "fixture: the mother fed at the kill ({seen:?})");
    assert!(seen.far_m <= DEN_R, "a sated pup does not follow ({seen:?})");
}

// ------------------------------------------------------------------ 4. who is not followed

/// Hound `id` HELD this tick, before the step: at `at`, facing `heading_rad`, its held
/// movement command `forward` (0: it stands), hungry. Its own heuristic and rules stay on and
/// run after the pup (a higher id), so they overwrite this only once the pup has read it; the
/// next hold puts it back. (A fixed controller is not enough: its Brain-layer answer is
/// clamped to at most 1 and its hungry roaming layer may override it.)
fn hold(f: &mut Fauna, id: u64, at: (f64, f64), heading_rad: f64, forward: f64) {
    place(f, id, at, heading_rad);
    hungry(f, id, 1.0);
    f.body_mut(id).founder_state.held = crate::controller::Actions { forward, turn: 0.0, feed: 0.0 };
}

/// The point `d` metres from `from` along `heading_rad` (x by its sine, z by its cosine).
fn along((x, z): (f64, f64), heading_rad: f64, d: f64) -> (f64, f64) {
    (x + d * heading_rad.sin(), z + d * heading_rad.cos())
}

/// The family in the scripted scene (sight [`SIGHT_M`]), the mother held ([`hold`]) on a
/// straight walk from `start` facing `heading`: `walk_m` metres at [`pace`] (the matching
/// speed, `pace` of the lineage's cruise), then standing there; `walk_m` 0: she stands at
/// `start` the whole time. Watched `secs`; returns the farthest the pup got from the den.
fn scripted_far(start: (f64, f64), heading: f64, walk_m: f64, secs: f64) -> f64 {
    let mut s = scene(BASE, |_| {});
    let (b, p) = family(&mut s, TRAVEL_AGE_S);
    let fwd = pace(&s, b, p);
    let speed = fwd * s.f.config.manifest(VH).cruise_m_per_s;
    assert!(speed > 0.0, "fixture: a walking speed");
    let mut far = 0.0f64;
    for t in 0..ticks(secs) {
        let d = (speed * t as f64 * DT).min(walk_m);
        hold(&mut s.f, b, along(start, heading, d), heading, if d < walk_m { fwd } else { 0.0 });
        s.step();
        far = far.max(s.from_den(p));
    }
    far
}

/// **Requirement 4.** Control: the mother walking out east from the den (6 m) is followed (the
/// pup goes beyond the den radius by half a metre within 15 s). The mother standing at the den
/// (hungry, forward 0) for 15 s: the pup never leaves the den radius. The mother walking toward
/// the den from 3 m east of it, stopped 0.6 m short of its centre: the pup never leaves the den
/// radius. All three by the same hold, so the control shows the pup reads it.
#[test]
fn bonds_pupfollow_indep_a_packmate_standing_at_the_den_or_walking_toward_it_is_not_followed() {
    let (cx, cz) = den_centre();
    let far = scripted_far(carer_spot(), EAST, 6.0, 15.0);
    assert!(far > DEN_R + 0.5, "control: a mother walking out from the den is followed ({far:.2} m)");

    let far = scripted_far(carer_spot(), EAST, 0.0, 15.0);
    assert!(far <= DEN_R, "a mother standing at the den is not followed ({far:.2} m)");

    let far = scripted_far((cx + 3.0, cz - 0.3), WEST, 2.4, 15.0);
    assert!(far <= DEN_R, "a mother walking toward the den is not followed ({far:.2} m)");
}

// ------------------------------------------------------------------ 5, 6, 10. the trail's limits

/// What a scripted trail saw of the pup.
#[derive(Debug, Default)]
struct TrailSeen {
    /// The farthest from the den over the whole watch, and after the event (the run, the load).
    far_m: f64,
    far_after_m: f64,
    /// Its distance from the den when the event came.
    at_event_m: f64,
    event: bool,
    /// Within the den radius at the end.
    home_at_end: bool,
    /// The carer's highest held forward, as the pup reads it, on the ticks after the event.
    carer_fwd_after: f64,
    /// The farthest the pup got west of the den centre (toward the decoy), over the watch.
    west_m: f64,
}

#[derive(Clone, Copy, PartialEq)]
enum Event {
    None,
    /// The carer breaks into a run: from then on held ([`hold`]) at her sprint forward, moving
    /// east at its speed (by script).
    Run,
    /// The layer is saved and loaded (controllers reinstalled, as a driver does); a grown
    /// packmate stands still 2.5 m west of the den as a decoy.
    SaveLoad,
}

/// The mother walked out east by script at [`pace`], stopped `stop_m` from the den; the
/// `event` comes once the pup is 2 m from the den. Watched `secs`.
fn trail(k: Knobs, stop_m: f64, event: Event, secs: f64) -> TrailSeen {
    let mut s = scene(k, |_| {});
    let (b, p) = family(&mut s, TRAVEL_AGE_S);
    let decoy = (event == Event::SaveLoad).then(|| {
        let d = grown_at(&mut s, DEN, 1)[0];
        tie(&mut s.f, d, b, BondKind::Companion);
        tie(&mut s.f, d, p, BondKind::Companion);
        assert!(crate::pack::packmate(&s.f, p, d), "fixture: the decoy is the pup's packmate");
        let (cx, cz) = den_centre();
        script(&mut s, d, 0.0);
        place(&mut s.f, d, (cx - 2.5, cz), WEST);
        fed(&mut s.f, d);
        d
    });
    let fwd = pace(&s, b, p);
    script(&mut s, b, fwd);
    let mut seen = TrailSeen::default();
    let mut stopped = false;
    // The run, once begun: where she broke into it, her sprint forward, its speed, ticks run.
    let mut run: Option<((f64, f64), f64, f64, usize)> = None;
    for _ in 0..ticks(secs) {
        if let Some((from, top, speed, k)) = run.as_mut() {
            // Run on east to 15 m from the den, then stand.
            let left = (15.0 - (from.0 - den_centre().0)).max(0.0);
            let d = (*speed * *k as f64 * DT).min(left);
            hold(&mut s.f, b, along(*from, EAST, d), EAST, if d < left { *top } else { 0.0 });
            *k += 1;
            seen.carer_fwd_after = seen.carer_fwd_after.max(held_forward(&s.f, b));
        }
        s.step();
        hungry(&mut s.f, b, 1.0);
        if run.is_none() && !stopped && s.from_den(b) >= stop_m {
            script(&mut s, b, 0.0);
            stopped = true;
        }
        let d = s.from_den(p);
        seen.far_m = seen.far_m.max(d);
        let (dx, _) = s.w.config().wrap_m().delta(den_centre(), s.at(p));
        seen.west_m = seen.west_m.max(-dx);
        if seen.event {
            seen.far_after_m = seen.far_after_m.max(d);
        } else if event != Event::None && d >= 2.0 {
            seen.event = true;
            seen.at_event_m = d;
            match event {
                Event::Run => {
                    // Her own heuristic back on (no fixed controller to clamp the command);
                    // from the next tick she is held at her sprint, the pup reading it first.
                    own_heuristic(&mut s.f, b);
                    let top = crate::gait::sprint_forward(&s.f.config, VH);
                    let speed = top * s.f.config.manifest(VH).cruise_m_per_s;
                    run = Some((s.at(b), top, speed, 1));
                }
                Event::SaveLoad => {
                    let bytes = crate::snapshot::encode(&s.f);
                    s.f = crate::snapshot::decode(&bytes).expect("the layer loads");
                    s.f.set_births_enabled(false);
                    let pk = s.f.config().founder(VH).pack.unwrap();
                    assert_eq!((pk.pup_follow_m, pk.pup_kill_m), (k.follow_m, k.kill_m), "fixture: the knobs load");
                    assert_eq!(s.f.den_of(p), Some(DEN), "fixture: the pup's den loads");
                    own_heuristic(&mut s.f, p);
                    script(&mut s, b, if stopped { 0.0 } else { fwd });
                    if let Some(d) = decoy {
                        script(&mut s, d, 0.0);
                    }
                }
                Event::None => unreachable!(),
            }
        }
    }
    seen.home_at_end = s.from_den(p) <= DEN_R;
    assert!(event == Event::None || seen.event, "fixture: the pup got 2 m out for the event ({seen:?})");
    seen
}

/// **Requirement 5.** The mother walks on east to `pup_kill_m` + 2 m. With `pup_kill_m` 3 m and
/// with 6 m the pup goes out to the limit (within [`TOL_M`] short of it: it did follow), never
/// past it by more than [`TOL_M`], and is back within the den radius at the end. The two bands
/// do not overlap, so a fixed limit fails one of them.
#[test]
fn bonds_pupfollow_indep_a_trailing_pup_keeps_within_pup_kill_m_of_its_den_and_comes_home() {
    for kill_m in [3.0, 6.0] {
        let seen = trail(Knobs { kill_m, ..BASE }, kill_m + 2.0, Event::None, 40.0);
        assert!(seen.far_m >= kill_m - TOL_M, "pup_kill_m {kill_m}: the pup follows its mother out to the limit ({seen:?})");
        assert!(seen.far_m <= kill_m + TOL_M, "pup_kill_m {kill_m}: the pup goes no farther from the den than pup_kill_m ({seen:?})");
        assert!(seen.home_at_end, "pup_kill_m {kill_m}: the pup comes home ({seen:?})");
    }
}

/// **Requirement 6, scripted.** `pup_kill_m` 8 m, the hold 10 s. Control: with no run the pup
/// follows its walking mother past 3.5 m. With the mother breaking into a run once the pup is 2 m
/// out (held at her sprint forward and moving at its speed, stopping 15 m out so she does not
/// run round the ring), the pup gets no more than [`TOL_M`] farther from the den than it was
/// then, and is home at the end.
#[test]
fn bonds_pupfollow_indep_a_pup_stops_following_when_its_carer_breaks_into_a_run() {
    let k = Knobs { kill_m: 8.0, follow_lost_s: 10.0, ..BASE };
    let walk = trail(k, 7.0, Event::None, 30.0);
    assert!(walk.far_m > 3.5, "control: the pup follows its walking mother on ({walk:?})");
    let run = trail(k, 15.0, Event::Run, 30.0);
    assert!(run.carer_fwd_after > 1.0, "fixture: the mother runs ({run:?})");
    assert!(run.far_after_m <= run.at_event_m + TOL_M, "the pup stops following when its mother runs ({run:?})");
    assert!(run.home_at_end, "the pup comes home ({run:?})");
}

/// The calf in the real chase lies this far east of the den centre: beyond the chase's
/// `pup_kill_m` ([`CHASE_KILL_M`]), so a kill made there is not one the pup may walk out to, and
/// the rush ([`COMMIT_M`] short of it) comes inside the leash.
const CALF_DX: f64 = 8.5;
const CHASE_KILL_M: f64 = 7.0;
const COMMIT_M: f64 = 3.0;

/// What the real chase saw.
#[derive(Debug, Default)]
struct ChaseSeen {
    /// The tick the mother's own rules first held a forward above 1 (the rush), and the pup's
    /// and her distances from the den then.
    rush_at: Option<usize>,
    pup_at_rush_m: f64,
    mother_at_rush_m: f64,
    /// The pup's farthest from the den after the rush.
    far_after_m: f64,
    /// Seconds after the rush at which the pup was first back within the den radius.
    home_s: Option<f64>,
    /// The calf wounded (struck) at some point.
    calf_struck: bool,
}

/// **Requirement 6, a real chase.** The family at the den (sight [`SIGHT_M`], `pup_kill_m`
/// [`CHASE_KILL_M`]), the mother hungry on her own heuristic and rules, nothing scripted for her;
/// a standing loftstrider calf (a fifth of the grown body, no vigilance, no controller of its
/// own) [`CALF_DX`] east of the den. The hunt knobs are set so she takes it: no value floor, the
/// stalk on (`stalk_margin` > 0) but never slower than her asked walk, no freeze, the rush at
/// [`COMMIT_M`] and the close-in inside that (1 m). She walks out to it (her own walk, which the
/// pup follows) and breaks into a run at the rush. From the rush on the pup gets no more than
/// [`TOL_M`] farther from the den than it was then, and it is back within the den radius within
/// 20 s of the rush.
#[test]
fn bonds_pupfollow_indep_a_pup_turns_home_when_its_carer_breaks_into_a_real_chase() {
    let k = Knobs { kill_m: CHASE_KILL_M, follow_lost_s: 10.0, ..BASE };
    let mut s = scene(k, |c| {
        let ls = &mut c.founders[PREY.index()];
        ls.active = Activity::Always;
        ls.agility = 0.0;
        ls.vigilance.mode = crate::VigilMode::None;
        let pk = c.founders[VH.index()].pack.as_mut().expect("the Veilhound's pack table");
        pk.stalk_margin = 1e6;
        pk.commit_m = COMMIT_M;
        pk.close_in_m = 1.0;
        pk.stalk_freeze = false;
        pk.tactics.commit_value = f64::MIN;
        pk.tactics.test_floor = f64::MIN;
        pk.tactics.give_up_value = f64::MIN;
    });
    let (b, p) = family(&mut s, TRAVEL_AGE_S);
    hungry(&mut s.f, b, 0.6);
    let calf = introduce(&mut s.f, &s.w, PREY, StartingStores::FULL);
    let max = s.f.config.founder(PREY).core.body_max;
    s.f.body_mut(calf).body = 0.2 * max;
    let (cx, cz) = den_centre();
    let calf_at = (cx + CALF_DX, cz);
    place(&mut s.f, calf, calf_at, EAST);
    drive(&mut s.f, calf, 0.0, false);
    assert!(CALF_DX > CHASE_KILL_M + 1.0, "fixture: a kill at the calf is beyond the pup's reach");
    assert!(CALF_DX - COMMIT_M < CHASE_KILL_M - FOLLOW_M, "fixture: the rush comes inside the leash");

    let mut seen = ChaseSeen::default();
    for t in 0..ticks(45.0) {
        s.step();
        hungry(&mut s.f, b, 0.6);
        let d = s.from_den(p);
        seen.calf_struck |= s.f.view().animal(calf).is_none_or(|a| a.wound > 0.0);
        match seen.rush_at {
            None => {
                if held_forward(&s.f, b) > 1.0 {
                    seen.rush_at = Some(t);
                    seen.pup_at_rush_m = d;
                    seen.mother_at_rush_m = s.from_den(b);
                }
            }
            Some(t0) => {
                seen.far_after_m = seen.far_after_m.max(d);
                if seen.home_s.is_none() && d <= DEN_R {
                    seen.home_s = Some((t - t0) as f64 * DT);
                }
            }
        }
    }
    let rush = seen.rush_at.unwrap_or_else(|| panic!("fixture: the mother breaks into a run on the calf by her own rules ({seen:?})"));
    assert!(rush <= ticks(25.0), "fixture: the rush comes early enough to watch 20 s after it ({seen:?})");
    assert!(
        seen.pup_at_rush_m > DEN_R + 0.5,
        "fixture (and requirement 1): the pup follows its mother's walk out to the calf before the rush ({seen:?})"
    );
    assert!(seen.far_after_m <= seen.pup_at_rush_m + TOL_M, "the pup stops following when its mother breaks into the chase ({seen:?})");
    let home = seen.home_s.unwrap_or_else(|| panic!("the pup comes home after the chase starts ({seen:?})"));
    assert!(home <= 20.0, "the pup comes home soon after the chase starts ({seen:?})");
}

/// **Requirement 10, the save.** `pup_kill_m` 6 m. Once the pup is 2 m out following its mother,
/// the layer is saved and loaded. After the load the pup still follows her out to the limit
/// (within [`TOL_M`] of 6 m; a pup that had forgotten her turns home at 2 m), it never heads for
/// the decoy (a standing packmate west of the den: it never goes west of the den centre by more
/// than the den radius), and it comes home.
#[test]
fn bonds_pupfollow_indep_a_save_and_load_mid_follow_keeps_the_pup_following_the_same_carer() {
    let k = Knobs { kill_m: 6.0, ..BASE };
    let seen = trail(k, 8.0, Event::SaveLoad, 40.0);
    assert!(seen.far_after_m >= 6.0 - TOL_M, "after the load the pup keeps following its mother out ({seen:?})");
    assert!(seen.far_after_m <= 6.0 + TOL_M, "and keeps within pup_kill_m ({seen:?})");
    assert!(seen.west_m <= DEN_R, "the pup never makes for the standing decoy west of the den ({seen:?})");
    assert!(seen.home_at_end, "and comes home ({seen:?})");
}

// ------------------------------------------------------------------ 7. lost

#[derive(Debug, Default)]
struct LostSeen {
    /// Seconds after the mother vanished at which the pup was first within the den radius.
    home_s: Option<f64>,
    /// The nearest the pup came to where it last sensed her.
    near_last_m: f64,
    /// Its distance from the den when she vanished.
    out_m: f64,
}

/// The mother walked out by script; once the pup is 2 m out she is moved out of every sense
/// ([`far_away`], 20 m round the ring, standing). `pup_follow_lost_s` `hold_s`. Watched `secs`
/// after.
fn lost(hold_s: f64, secs: f64) -> LostSeen {
    let mut s = scene(Knobs { follow_lost_s: hold_s, kill_m: 8.0, ..BASE }, |_| {});
    let (b, p) = family(&mut s, TRAVEL_AGE_S);
    let fwd = pace(&s, b, p);
    script(&mut s, b, fwd);
    let mut seen = LostSeen { near_last_m: f64::INFINITY, ..LostSeen::default() };
    let mut last = None;
    for _ in 0..ticks(20.0) {
        s.step();
        hungry(&mut s.f, b, 1.0);
        if s.from_den(p) >= 2.0 {
            last = Some(s.at(b));
            break;
        }
    }
    let last = last.unwrap_or_else(|| panic!("fixture: the pup follows its mother 2 m out ({:.2} m)", s.from_den(p)));
    seen.out_m = s.from_den(p);
    script(&mut s, b, 0.0);
    place(&mut s.f, b, far_away(), WEST);
    for t in 0..ticks(secs) {
        s.step();
        hungry(&mut s.f, b, 1.0);
        seen.near_last_m = seen.near_last_m.min(s.from(p, last));
        if seen.home_s.is_none() && s.from_den(p) <= DEN_R {
            seen.home_s = Some((t + 1) as f64 * DT);
        }
    }
    seen
}

/// **Requirement 7.** Hold 0.5 s: the pup is home within 12 s of losing its mother (the hold,
/// the percept's 0.5 s and ample time to walk a few metres). Hold 20 s: it is not home before
/// 20 s, it comes to within `pup_follow_m` + 0.5 m of where it last sensed her meanwhile, and it
/// is home by 32 s. A fixed hold of any one length fails one of the two.
#[test]
fn bonds_pupfollow_indep_a_pup_that_loses_its_carer_gives_up_after_the_hold_and_comes_home() {
    let short = lost(0.5, 15.0);
    let home = short.home_s.unwrap_or_else(|| panic!("hold 0.5 s: the pup comes home ({short:?})"));
    assert!(home <= 12.0, "hold 0.5 s: the pup gives up and comes home soon ({short:?})");

    let long = lost(20.0, 35.0);
    let home = long.home_s.unwrap_or_else(|| panic!("hold 20 s: the pup comes home after the hold ({long:?})"));
    assert!(home >= 20.0, "hold 20 s: the pup does not give up before the hold has passed ({long:?})");
    assert!(home <= 32.0, "hold 20 s: the pup comes home after the hold ({long:?})");
    assert!(long.near_last_m <= FOLLOW_M + 0.5, "hold 20 s: the pup keeps on to where it last sensed its mother ({long:?})");
}

// ------------------------------------------------------------------ 8. a stranger walking out

/// The pup's mother standing far out of its senses; a grown hound — of another pack (`stranger`)
/// or of the pup's own (tied to the pup and its mother) — walked out east from the den by script
/// at [`pace`], stopped 6 m out. Watched 15 s: the farthest the pup got from the den.
fn walker_far(stranger: bool) -> f64 {
    let mut s = scene(BASE, |_| {});
    let (b, p) = family(&mut s, TRAVEL_AGE_S);
    script(&mut s, b, 0.0);
    place(&mut s.f, b, far_away(), WEST);
    let w = if stranger {
        let w = grown_at(&mut s, OTHER_DEN, 1)[0];
        assert!(!crate::pack::packmate(&s.f, p, w), "fixture: the stranger is not the pup's packmate");
        w
    } else {
        let w = grown_at(&mut s, DEN, 1)[0];
        tie(&mut s.f, w, b, BondKind::Companion);
        tie(&mut s.f, w, p, BondKind::Companion);
        assert!(crate::pack::packmate(&s.f, p, w), "fixture: the walker is the pup's packmate");
        assert!(animal(&s.f, p).mother != Some(w), "fixture: the walker is not the pup's mother");
        w
    };
    assert!(w > p, "fixture: the walker's id is above the pup's");
    let fwd = pace(&s, w, p);
    script(&mut s, w, fwd);
    place(&mut s.f, w, carer_spot(), EAST);
    hungry(&mut s.f, w, 1.0);
    let mut far = 0.0f64;
    let mut stopped = false;
    for _ in 0..ticks(15.0) {
        s.step();
        hungry(&mut s.f, w, 1.0);
        if !stopped && s.from_den(w) >= 6.0 {
            script(&mut s, w, 0.0);
            stopped = true;
        }
        far = far.max(s.from_den(p));
    }
    far
}

/// **Requirement 8.** A grown packmate (not the mother) walking out is followed (the pup beyond
/// the den radius by half a metre); a grown hound of another pack walking out the same way is
/// not (the pup never leaves the den radius).
#[test]
fn bonds_pupfollow_indep_a_stranger_walking_out_is_not_followed_a_packmate_is() {
    let far = walker_far(false);
    assert!(far > DEN_R + 0.5, "a grown packmate walking out is followed ({far:.2} m)");
    let far = walker_far(true);
    assert!(far <= DEN_R, "a grown hound of another pack walking out is not followed ({far:.2} m)");
}

// ------------------------------------------------------------------ 9. the howl

/// The regroup howl's kind (the Veilhound's second call).
const REGROUP: usize = super::super::REGROUP_HOWL;

/// **Requirement 9.** Following off (`pup_follow_m` 0), the howl path on. The BONDS-EAT howl
/// scene: sight 3 m, the mother feeding (by her own rules, held hungry) at a kill 6 m east of
/// the den and howling there (regroup, heard 20 m, at most once a second, records kept 60 s,
/// voices known); `pup_kill_m` 8 m. The hungry travelling pup hears her, sets out before it can
/// see her, and comes within 1.5 m of the kill.
#[test]
fn bonds_pupfollow_indep_with_following_off_a_pup_still_goes_to_its_packs_howl() {
    let mut s = scene(Knobs { sight_m: 3.0, follow_m: 0.0, kill_m: 8.0, ..BASE }, |c| {
        let phys = &mut c.founders[VH.index()];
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
        phys.pack.as_mut().unwrap().tactics.heed_howl = true;
    });
    let (b, p) = family(&mut s, TRAVEL_AGE_S);
    assert_eq!(s.f.config().founder(VH).pack.unwrap().pup_follow_m, 0.0, "fixture: following off");
    let site = site_east(6.0);
    let kp = face_centre(site);
    place(&mut s.f, b, (kp.0 - 0.9, kp.1), EAST);
    lay(&mut s, site);
    let (mut heard, mut near, mut left_unseen) = (false, f64::INFINITY, false);
    for _ in 0..ticks(30.0) {
        s.step();
        hungry(&mut s.f, b, 1.0);
        heard |= crate::calls::heard(&s.f, p).iter().any(|r| usize::from(r.kind) == REGROUP && crate::calls::from_own(r));
        near = near.min(s.from(p, kp));
        left_unseen |= s.from_den(p) > DEN_R && s.from(p, s.at(b)) > 3.0;
    }
    assert!(heard, "fixture: the pup hears its mother's regroup howl");
    assert!(left_unseen, "the pup sets out toward the howl before it can see its mother (nearest the kill {near:.2} m)");
    assert!(near <= 1.5, "the pup goes to its pack's howl at the kill (nearest {near:.2} m)");
}
