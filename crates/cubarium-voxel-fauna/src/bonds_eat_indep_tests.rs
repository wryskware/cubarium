//! **BONDS-EAT, the independent pass** (`/build/scratch/BONDS/brief-eat-tests.md`; Wrysk
//! 2026-12-05: "eat at the kill like wolves do", "pups can come out of the den to eat at the
//! kill"). Written from the brief's seven statements, not from the package's own tests.
//!
//! 1. No rule moves a dead body: a kill far from the den stays where it died while the pack eats.
//! 2. A fed grown hound goes home and feeds a hungry dependent pup at the den.
//! 3. A hungry pup old enough to travel goes to a kill a packmate it sees feeds at within
//!    `pup_kill_m` of the den, and eats there; beyond `pup_kill_m` it does not go.
//! 4. A younger pup does not go beyond `pup_feast_m`; it stays at the den and is fed there.
//! 5. A travelling pup no longer hungry, away from the den, walks home.
//! 6. A pup at a kill is never struck by a stranger meeting its carer there.
//! 7. A hungry travelling pup walks toward its pack's regroup howl from within reach; a young
//!    pup does not, nor one whose howl came from beyond reach.
//!
//! Whole-tick scenes on a flat soil plain 40 m round and 4 m deep (0.25 m voxels), the day clock
//! off, every Veilhound awake always, on its own heuristic with a neutral temperament. Every knob
//! a case relies on is set here (den radius 1 m, `pup_feast_m` 2 m, `pup_kill_m` 8 m unless a
//! case moves it, independence at 1000 s with travel from half of it, sight 12 m all round);
//! no tuned default is asserted. The meeting case (6) reuses the predation fixture's 12 m plain
//! and the meeting tests' staging. The howl (7) is really heard: the pup's mother howls as she
//! feeds at a kill out of the pup's sight. A child of `tactics_tests`.
//!
//! BONDS-STAY (Wrysk 2026-12-05, "she stays and is fed like wolves do"): the mother of a pup
//! below the travel age holds the den and no longer walks out to a kill beyond it, so in the
//! young-pup cases (4, 7) the adult feeding and howling at the kill is a grown packmate tied to
//! the pup and its mother ([`family`]), the mother resting at the den with an empty stomach.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, drive};
use crate::bonds::BondKind;
use crate::test_social::{make_dependent, tie};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
/// The lineage of every dead body laid here (not the Veilhound's own, which it leaves).
const PREY: Founder = Founder::Loftstrider;
/// Plain columns and rows: 40 m round the ring, 4 m deep.
const W: u32 = 160;
const D: u32 = 16;
/// The den: column 32, row 8 (centre x 8.125 m, z 2.125 m).
const DEN: Site = Site { x: 32, y: SURFACE_Y, z: 8 };
const DEN_R: f64 = 1.0;
const FEAST_M: f64 = 2.0;
const KILL_M: f64 = 8.0;
const INDEPENDENCE_S: f64 = 1000.0;
const TRAVEL_FRACTION: f64 = 0.5;
/// A pup old enough to travel (0.6 of independence) and one too young (0.2 of it).
const TRAVEL_AGE_S: f64 = 0.6 * INDEPENDENCE_S;
const YOUNG_AGE_S: f64 = 0.2 * INDEPENDENCE_S;
const SIGHT_M: f64 = 12.0;
/// How long a case watches, seconds.
const WATCH_S: f64 = 30.0;
/// The organic matter a laid dead body holds: far more than the bodies here eat in a watch.
const CARCASS_ORGANIC: f64 = 3.0;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

fn den_centre() -> (f64, f64) {
    crate::pack::centre(DEN, VOXEL_M)
}

/// The face `dx` metres east of the den centre on the den's row.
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

/// The on/off rhythms; the Veilhound always awake, seeing 12 m all round (still bodies and with
/// its head down alike); the carcass scan 6 m; the den and pup knobs above; heeding howls, a
/// heard howl kept 60 s and reached within 0.5 m.
fn config() -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    c.hunt.carcass_scan_m = 6.0;
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Always;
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
    pk.tactics.heed_howl = true;
    pk.tactics.howl_keep_s = 60.0;
    pk.tactics.follow_m = 0.5;
    c
}

fn set_kill_m(f: &mut Fauna, m: f64) {
    f.config_mut().founders[VH.index()].pack.as_mut().unwrap().pup_kill_m = m;
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
}

fn scene() -> Scene {
    scene_with(|_| {})
}

fn scene_with(edit: impl FnOnce(&mut FaunaConfig)) -> Scene {
    let mut c = config();
    edit(&mut c);
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    Scene { w: plain(), f, flora: Flora::new(FloraConfig::default()) }
}

impl Scene {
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

fn stomach_k(f: &Fauna, id: u64) -> f64 {
    f.config.founder(VH).gut.capacity(animal(f, id).body)
}

fn stomach(f: &Fauna, id: u64) -> f64 {
    animal(f, id).stomach.organic()
}

/// Hungry: an empty stomach, the eating latch on, the reserve at `reserve` of its cap.
fn hungry(f: &mut Fauna, id: u64, reserve: f64) {
    let c = cap(f, id);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.eating = true;
    m.reserve = reserve * c;
}

/// Fed: a stomach full of carrion, the eating latch off, a full reserve.
fn fed(f: &mut Fauna, id: u64) {
    let (c, k) = (cap(f, id), stomach_k(f, id));
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()].organic = k;
    m.eating = false;
    m.reserve = c;
}

/// `n` grown hounds founded at [`DEN`] (one group), each on its own heuristic.
fn grown(s: &mut Scene, n: usize) -> Vec<u64> {
    let ids = s.f.found_group(&s.w, DEN, VH, StartingStores::FULL, EAST, n);
    assert_eq!(ids.len(), n, "fixture: the group");
    for &id in &ids {
        own_heuristic(&mut s.f, id);
        assert!(crate::pack::grown_hound(&s.f.config, &animal(&s.f, id)), "fixture: grown");
    }
    ids
}

/// A hungry dependent pup of `mother`'s (its den hers), `age_s` old, on its own heuristic, at
/// the den centre facing east.
fn pup(s: &mut Scene, mother: u64, age_s: f64) -> u64 {
    assert!(
        s.f.apply(&s.w, Command::IntroduceFounderOnFace { site: DEN, founder: VH, stores: StartingStores { body: 0.3, reserve: 0.5 }, heading_rad: EAST }),
        "fixture: the pup"
    );
    let id = s.f.animals().last().expect("just introduced").id;
    make_dependent(&mut s.f, id, mother);
    own_heuristic(&mut s.f, id);
    s.f.body_mut(id).age_ticks = (age_s / DT).round() as u64;
    place(&mut s.f, id, den_centre(), EAST);
    hungry(&mut s.f, id, 0.5);
    let a = animal(&s.f, id);
    assert!(crate::social::dependent(&s.f.config, &a), "fixture: a dependent pup");
    assert_eq!(s.f.den_of(id), Some(DEN), "fixture: its den is its mother's");
    let travels = a.age_ticks as f64 * DT >= TRAVEL_FRACTION * INDEPENDENCE_S;
    assert_eq!(travels, age_s == TRAVEL_AGE_S, "fixture: the age is on the intended side of the travel age");
    id
}

/// The pup `age_s` old and the grown hound that feeds at its kill: its mother when the pup is
/// old enough to travel; for a younger pup, whose mother holds the den (BONDS-STAY), a second
/// grown hound of the group, tied to the pup and its mother and not its mother, while the
/// mother rests at the den hungry with an empty stomach (nothing to regurgitate; her reserve
/// full, far from her emergency). Returns (the feeder, the pup).
fn family(s: &mut Scene, age_s: f64) -> (u64, u64) {
    if age_s >= TRAVEL_FRACTION * INDEPENDENCE_S {
        let b = grown(s, 1)[0];
        let p = pup(s, b, age_s);
        return (b, p);
    }
    let ids = grown(s, 2);
    let (m, b) = (ids[0], ids[1]);
    let p = pup(s, m, age_s);
    tie(&mut s.f, b, m, BondKind::Companion);
    tie(&mut s.f, b, p, BondKind::Companion);
    let (cx, cz) = den_centre();
    place(&mut s.f, m, (cx - 0.3, cz), EAST);
    hungry(&mut s.f, m, 1.0);
    assert!(crate::pack::holds_den(&s.f, &animal(&s.f, m)), "fixture: the young pup's mother holds the den");
    assert!(crate::pack::packmate(&s.f, p, b), "fixture: the feeder is the pup's packmate");
    assert_ne!(animal(&s.f, p).mother, Some(b), "fixture: the feeder is not the pup's mother");
    assert!(!crate::pack::holds_den(&s.f, &animal(&s.f, b)), "fixture: the feeder does not hold the den");
    (b, p)
}

fn lay(s: &mut Scene, site: Site) -> u64 {
    s.f.lay_remains(site, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a dead body is laid")
}

fn remains(f: &Fauna, id: u64) -> Option<crate::Remains> {
    f.view().remains.iter().find(|r| r.id == id).cloned()
}

// ------------------------------------------------------------------ 1. no rule moves a dead body

/// **Requirement 1.** A kill (a Veilhound's, by its record) 12 m from the den, beyond the old
/// 10 m drag distance; three hungry packmates beside it. Over the watch the hounds eat from it
/// (their stomachs fill, its matter falls), and every tick it lies where it died: the same
/// face, the same x and z. A drag home, or any move toward the den, fails a tick.
#[test]
fn bonds_eat_indep_a_kill_far_from_the_den_stays_where_it_died_while_the_pack_eats() {
    let mut s = scene();
    let hounds = grown(&mut s, 3);
    let site = site_east(12.0);
    let (kx, kz) = face_centre(site);
    for (k, &id) in hounds.iter().enumerate() {
        place(&mut s.f, id, (kx - 1.0, kz + 0.4 * (k as f64 - 1.0)), EAST);
        hungry(&mut s.f, id, 1.0);
    }
    let c = lay(&mut s, site);
    let r0 = remains(&s.f, c).expect("laid");
    let (dx, dz) = s.w.config().wrap_m().delta(den_centre(), (r0.pose.x, r0.pose.z));
    assert!(dx.hypot(dz) > 10.0, "fixture: the kill lies beyond 10 m of the den ({} m)", dx.hypot(dz));
    let mut ate = vec![0.0f64; hounds.len()];
    for t in 0..ticks(WATCH_S) {
        s.step();
        let r = remains(&s.f, c).unwrap_or_else(|| panic!("tick {t}: fixture: the carcass is not eaten up"));
        assert_eq!((r.site.x, r.site.z), (r0.site.x, r0.site.z), "tick {t}: the dead body stays on the face it died on");
        assert_eq!((r.pose.x, r.pose.z), (r0.pose.x, r0.pose.z), "tick {t}: the dead body is not moved");
        for (k, &id) in hounds.iter().enumerate() {
            ate[k] = ate[k].max(stomach(&s.f, id));
        }
    }
    let r = remains(&s.f, c).expect("still there");
    assert!(r.held.organic < r0.held.organic, "the pack ate from it ({} of {})", r.held.organic, r0.held.organic);
    assert!(ate.iter().all(|&x| x > 0.0), "every hound ate at the kill: stomach peaks {ate:?}");
}

// ------------------------------------------------------------------ 2. fed, home, feeds the pup

/// **Requirement 2.** A fed grown hound 4 m from its den (stomach full, latch off, reserve
/// full); its hungry young pup at the den. Within the watch the hound comes within the den
/// radius, and there the pup's stomach rises while the giver's falls by at least as much (the
/// only food in the world is in the giver: nothing is laid). Before the giver is home the
/// pup's stomach never rises (no feeding from afar).
#[test]
fn bonds_eat_indep_a_fed_hound_goes_home_and_feeds_its_hungry_pup_at_the_den() {
    let mut s = scene();
    let g = grown(&mut s, 1)[0];
    let p = pup(&mut s, g, YOUNG_AGE_S);
    let (cx, cz) = den_centre();
    place(&mut s.f, g, (cx + 4.0, cz), WEST);
    fed(&mut s.f, g);
    assert!(s.f.view().remains.is_empty(), "fixture: no dead body anywhere");
    let mut home_at = None;
    let mut fed_at = None;
    for t in 0..ticks(WATCH_S) {
        let (g0, p0) = (stomach(&s.f, g), stomach(&s.f, p));
        s.step();
        let (g1, p1) = (stomach(&s.f, g), stomach(&s.f, p));
        let home = s.from_den(g) <= DEN_R;
        if home && home_at.is_none() {
            home_at = Some(t);
        }
        if p1 > p0 {
            assert!(home_at.is_some(), "tick {t}: the pup is fed before the giver is home ({:.2} m out)", s.from_den(g));
            assert!(g0 - g1 >= (p1 - p0) * (1.0 - 1e-9), "tick {t}: the pup's gain {} comes out of the giver's stomach (it lost {})", p1 - p0, g0 - g1);
            fed_at.get_or_insert(t);
        }
    }
    assert!(home_at.is_some(), "the fed hound walks home within {WATCH_S} s (ends {:.2} m out)", s.from_den(g));
    assert!(fed_at.is_some(), "the pup is fed at the den (home at tick {home_at:?}, pup stomach {})", stomach(&s.f, p));
}

// ------------------------------------------------------------------ 3, 4. pups and the kill

/// What a kill watch saw of the pup: the farthest it got from the den, its nearest approach to
/// the kill, whether its stomach rose while it was beyond the den radius (the kill the only
/// food there), whether it was still hungry at the end, and whether the adult was seen feeding.
#[derive(Debug, Default)]
struct KillSeen {
    far_m: f64,
    near_kill_m: f64,
    ate_away: bool,
    hungry_at_end: bool,
    adult_fed: bool,
}

/// A grown hound (the pup's mother, or for a young pup a packmate: [`family`]) hungry beside a
/// kill 5 m east of the den (beyond `pup_feast_m`), held hungry every tick so it keeps feeding
/// there; its hungry pup `age_s` old at the den; `pup_kill_m` as given. Returns the scene, the
/// feeding adult, the pup and the kill's centre.
fn kill_scene(age_s: f64, kill_m: f64) -> (Scene, u64, u64, (f64, f64)) {
    let mut s = scene();
    set_kill_m(&mut s.f, kill_m);
    let (b, p) = family(&mut s, age_s);
    let site = site_east(5.0);
    let k = face_centre(site);
    place(&mut s.f, b, (k.0 - 0.9, k.1), EAST);
    hungry(&mut s.f, b, 1.0);
    lay(&mut s, site);
    let (dx, _) = s.w.config().wrap_m().delta(den_centre(), k);
    assert!(dx > FEAST_M && dx > DEN_R, "fixture: the kill lies beyond pup_feast_m ({dx} m)");
    (s, b, p, k)
}

fn watch_kill(s: &mut Scene, b: u64, p: u64, k: (f64, f64), secs: f64) -> KillSeen {
    let mut seen = KillSeen { near_kill_m: f64::INFINITY, ..KillSeen::default() };
    for _ in 0..ticks(secs) {
        let p0 = stomach(&s.f, p);
        s.step();
        hungry(&mut s.f, b, 1.0);
        let d = s.from_den(p);
        seen.far_m = seen.far_m.max(d);
        seen.near_kill_m = seen.near_kill_m.min(s.from(p, k));
        seen.ate_away |= d > DEN_R && stomach(&s.f, p) > p0;
        seen.adult_fed |= animal(&s.f, b).founder_state.held.feed > 0.0 && s.from(b, k) < 1.5;
    }
    seen.hungry_at_end = animal(&s.f, p).eating;
    seen
}

/// **Requirement 3, within reach.** A hungry pup old enough to travel, its mother feeding at a
/// kill 5 m from the den (`pup_kill_m` 8 m): it walks to the kill and eats from it there.
#[test]
fn bonds_eat_indep_a_travelling_pup_walks_to_a_packmates_kill_within_reach_and_eats_there() {
    let (mut s, b, p, k) = kill_scene(TRAVEL_AGE_S, KILL_M);
    let seen = watch_kill(&mut s, b, p, k, WATCH_S);
    assert!(seen.adult_fed, "fixture: the adult fed at the kill ({seen:?})");
    assert!(seen.near_kill_m < 1.5, "the pup reaches the kill ({seen:?})");
    assert!(seen.ate_away, "the pup eats from the kill, away from the den ({seen:?})");
}

/// **Requirement 3, beyond reach.** The same scene with `pup_kill_m` 4 m (the kill at 5 m): the
/// pup, hungry throughout and seeing its mother feed, stays within the den radius and eats
/// nothing away from the den.
#[test]
fn bonds_eat_indep_a_travelling_pup_does_not_go_to_a_kill_beyond_pup_kill_m() {
    let (mut s, b, p, k) = kill_scene(TRAVEL_AGE_S, 4.0);
    let seen = watch_kill(&mut s, b, p, k, WATCH_S);
    assert!(seen.adult_fed, "fixture: the adult fed at the kill ({seen:?})");
    assert!(seen.hungry_at_end, "fixture: the pup stayed hungry ({seen:?})");
    assert!(seen.far_m <= DEN_R && !seen.ate_away, "the pup stays at the den ({seen:?})");
}

/// **Requirement 4.** A pup too young to travel, the kill within `pup_kill_m` but beyond
/// `pup_feast_m`, a packmate feeding there (its mother holds the den: [`family`]): hungry
/// throughout the watch, it stays within the
/// den radius. Then a fed packmate comes to the den: the pup is fed there (its stomach rises)
/// and still stays within the den radius.
#[test]
fn bonds_eat_indep_a_young_pup_keeps_to_the_den_and_is_fed_there() {
    let (mut s, b, p, k) = kill_scene(YOUNG_AGE_S, KILL_M);
    let seen = watch_kill(&mut s, b, p, k, WATCH_S);
    assert!(seen.adult_fed, "fixture: the adult fed at the kill ({seen:?})");
    assert!(seen.hungry_at_end, "fixture: the pup stayed hungry ({seen:?})");
    assert!(seen.far_m <= DEN_R && !seen.ate_away, "the young pup keeps to the den ({seen:?})");

    let a = s.f.found_group(&s.w, DEN, VH, StartingStores::FULL, EAST, 1)[0];
    own_heuristic(&mut s.f, a);
    tie(&mut s.f, a, b, BondKind::Companion);
    tie(&mut s.f, a, p, BondKind::Companion);
    place(&mut s.f, a, den_centre(), EAST);
    fed(&mut s.f, a);
    let p0 = stomach(&s.f, p);
    let mut far = 0.0f64;
    let mut peak = p0;
    for _ in 0..ticks(10.0) {
        s.step();
        hungry(&mut s.f, b, 1.0);
        far = far.max(s.from_den(p));
        peak = peak.max(stomach(&s.f, p));
    }
    assert!(peak > p0, "the young pup is fed at the den ({p0} -> peak {peak})");
    assert!(far <= DEN_R, "and stays within the den radius ({far:.2} m out)");
}

// ------------------------------------------------------------------ 5. sated, home

/// **Requirement 5.** A travelling pup at the kill, 5 m out, no longer hungry (held with a full
/// stomach and its latch off), its mother feeding beside it: it walks home, within the den
/// radius before the watch ends.
#[test]
fn bonds_eat_indep_a_travelling_pup_no_longer_hungry_walks_home_from_the_kill() {
    let (mut s, b, p, k) = kill_scene(TRAVEL_AGE_S, KILL_M);
    place(&mut s.f, p, (k.0 - 0.6, k.1 + 0.5), WEST);
    let mut home = None;
    for t in 0..ticks(WATCH_S) {
        fed(&mut s.f, p);
        s.step();
        hungry(&mut s.f, b, 1.0);
        if s.from_den(p) <= DEN_R {
            home = Some(t);
            break;
        }
    }
    assert!(home.is_some(), "the sated pup is home within {WATCH_S} s (ends {:.2} m out)", s.from_den(p));
}

// ------------------------------------------------------------------ 7. the howl

/// The regroup howl's kind (the Veilhound's second call).
const REGROUP: usize = super::super::REGROUP_HOWL;
/// Sight in the howl cases, metres: from the den the pup cannot see its mother feeding 5 m
/// out, so only her howl can tell it of the kill.
const HOWL_SIGHT_M: f64 = 3.0;

/// What a howl watch saw of the pup: where the first regroup howl of its own it heard came
/// from (and how far that is from the den), its nearest approach to that point, its farthest
/// from the den, whether it was beyond the den radius while still farther than its sight from
/// its mother, and whether it was hungry every tick.
#[derive(Debug)]
struct HowlSeen {
    howl: Option<(f64, f64)>,
    howl_from_den_m: f64,
    near_m: f64,
    far_m: f64,
    left_unseen: bool,
    hungry_throughout: bool,
}

/// The pup really hears its mother (for a young pup a packmate, its mother holding the den:
/// [`family`]): she feeds (held hungry every tick) at a kill 6 m east of the den and howls
/// there as she feeds. Her calls are explicit here: heard 20 m off, a
/// regroup howl at most once a second, records kept 60 s, voices known. The pup, `age_s` old
/// and hungry at the den, sees [`HOWL_SIGHT_M`], so it cannot see her feed from the den;
/// `pup_kill_m` as given.
fn howl_case(age_s: f64, kill_m: f64) -> HowlSeen {
    let mut s = scene_with(|c| {
        let phys = &mut c.founders[VH.index()];
        phys.senses.sight_m = HOWL_SIGHT_M;
        phys.senses.sight_night_m = HOWL_SIGHT_M;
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
    set_kill_m(&mut s.f, kill_m);
    let (b, p) = family(&mut s, age_s);
    let site = site_east(6.0);
    let k = face_centre(site);
    place(&mut s.f, b, (k.0 - 0.9, k.1), EAST);
    hungry(&mut s.f, b, 1.0);
    lay(&mut s, site);
    let mut seen = HowlSeen { howl: None, howl_from_den_m: f64::NAN, near_m: f64::INFINITY, far_m: 0.0, left_unseen: false, hungry_throughout: true };
    for _ in 0..ticks(WATCH_S) {
        s.step();
        hungry(&mut s.f, b, 1.0);
        if seen.howl.is_none() {
            seen.howl = crate::calls::heard(&s.f, p).iter().find(|r| usize::from(r.kind) == REGROUP && crate::calls::from_own(r)).map(|r| (r.x, r.z));
            if let Some(h) = seen.howl {
                let (dx, dz) = s.w.config().wrap_m().delta(den_centre(), h);
                seen.howl_from_den_m = dx.hypot(dz);
            }
        }
        if let Some(h) = seen.howl {
            seen.near_m = seen.near_m.min(s.from(p, h));
        }
        let d = s.from_den(p);
        seen.far_m = seen.far_m.max(d);
        let howler = {
            let a = animal(&s.f, b);
            (a.pose.x, a.pose.z)
        };
        seen.left_unseen |= d > DEN_R && s.from(p, howler) > HOWL_SIGHT_M;
        seen.hungry_throughout &= animal(&s.f, p).eating;
    }
    seen
}

/// **Requirement 7.** A hungry travelling pup that hears its mother's regroup howl from about
/// 5 m (within `pup_kill_m` 8 m, beyond the den radius and beyond its sight) sets out toward it
/// while it still cannot see her, and comes to where it came from (within 1.5 m: the point is
/// her body, feeding). A young pup hearing the same howl (from a packmate: its mother holds the
/// den), and a travelling pup whose howl came
/// from beyond its reach (`pup_kill_m` 4 m), hungry throughout, stay within the den radius.
#[test]
fn bonds_eat_indep_a_travelling_pup_walks_toward_its_packs_howl_and_a_young_one_does_not() {
    let seen = howl_case(TRAVEL_AGE_S, KILL_M);
    assert!(seen.howl.is_some(), "fixture: the pup hears its mother's regroup howl ({seen:?})");
    assert!(seen.howl_from_den_m > HOWL_SIGHT_M + DEN_R && seen.howl_from_den_m <= KILL_M, "fixture: the howl comes from within reach, out of sight of the den ({seen:?})");
    assert!(seen.left_unseen, "the travelling pup sets out toward the howl before it can see its mother ({seen:?})");
    assert!(seen.near_m <= 1.5, "the travelling pup walks to the howl ({seen:?})");

    let seen = howl_case(YOUNG_AGE_S, KILL_M);
    assert!(seen.howl.is_some() && seen.hungry_throughout, "fixture: the young pup hears the howl, hungry throughout ({seen:?})");
    assert!(seen.far_m <= DEN_R, "the young pup stays at the den ({seen:?})");

    let seen = howl_case(TRAVEL_AGE_S, 4.0);
    assert!(seen.howl.is_some() && seen.hungry_throughout, "fixture: the pup hears the howl, hungry throughout ({seen:?})");
    assert!(seen.howl_from_den_m > 4.0, "fixture: the howl comes from beyond a 4 m reach ({seen:?})");
    assert!(seen.far_m <= DEN_R, "a howl beyond reach is not followed ({seen:?})");
}

// ------------------------------------------------------------------ 6. a pup at a kill, a meeting

#[derive(Debug, Default)]
struct MeetSeen {
    strikes: u64,
    pup_wounded_at: Option<u64>,
    pup_rival_at: Option<u64>,
    young_wounds: u64,
    /// Ticks some grown hound held each phase with the other as its rival: display, chase,
    /// fight.
    displayed: u32,
    chased: u32,
    fought: u32,
    /// The nearest either grown hound came to the pup while it held a meeting.
    near_pup_m: f64,
}

/// The meeting tests' standoff: two sated grown hounds of different packs 2 m apart on the
/// predation fixture's 12 m plain, each on ground of its own marks (BONDS-RESOLVE: the ground
/// counts for nothing; each weighs itself 1 against the other's 1 × 0.5: both hold, and in
/// touch after the display they fight). Hound A's own
/// travelling-aged dependent pup stands still on a fresh kill at the lane's midpoint, `pup_dz`
/// metres off the line between them. Watched a minute.
fn meeting_at_kill(pup_dz: f64) -> MeetSeen {
    use super::fixture::{clock_off, introduce};
    const LANE_Z: f64 = 1.625;
    const RING_M: f64 = 12.0;
    let w = clock_off(4471);
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = Activity::Always;
    {
        let pk = c.founders[VH.index()].pack.as_mut().expect("pack");
        let t = &mut pk.tactics;
        t.meet_m = 3.0;
        t.display_s = 2.0;
        t.chase_max_m = 3.0;
        t.yield_ratio = 0.5;
        t.resolve_den = 0.0;
        t.resolve_young = 0.0;
        t.resolve_ally = 1.0;
        t.resolve_old = 0.0;
        t.resolve_wound_half = 0.5;
        t.rival_factor = 0.5;
        pk.den_radius_m = 1.0;
        pk.close_in_m = 2.5;
        let so = c.founders[VH.index()].social.as_mut().expect("social");
        so.familiar_level = 0.25;
        so.group_level = 0.5;
        so.bond_drop = 0.05;
        so.familiar_after_days = 5.0;
        so.bond_near_m = 4.0;
    }
    let independence = c.founders[VH.index()].pack.unwrap().independence_age_s;
    let travel = c.founders[VH.index()].pack.unwrap().pup_travel_age_fraction;
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    let hound = |f: &mut Fauna, x: f64, heading: f64| {
        let id = introduce(f, &w, VH, StartingStores::FULL);
        own_heuristic(f, id);
        place(f, id, (x, LANE_Z), heading);
        fed(f, id);
        id
    };
    let a = hound(&mut f, 5.125, EAST);
    let b = hound(&mut f, 7.125, WEST);
    let cell = f.config().founder(VH).social.expect("social").mark_cell_m;
    for (marker, x0, x1) in [(a, 0.0, 6.0), (b, 6.0, RING_M)] {
        let mut x = x0 + 0.5 * cell;
        while x < x1 {
            let mut z = 0.5 * cell;
            while z < 3.0 {
                let s = Site { x: (x / VOXEL_M) as u32, y: SURFACE_Y, z: (z / VOXEL_M) as u32 };
                crate::test_social::mark(&mut f, &w.view(), s, marker);
                z += cell;
            }
            x += cell;
        }
    }
    let p = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.5 });
    make_dependent(&mut f, p, a);
    f.body_mut(p).age_ticks = ((travel + 0.1).min(0.95) * independence / DT).round() as u64;
    place(&mut f, p, (6.125, LANE_Z + pup_dz), EAST);
    drive(&mut f, p, 0.0, false);
    assert!(crate::social::dependent(f.config(), &animal(&f, p)), "fixture: a dependent pup");
    let kill = Site { x: (6.125 / VOXEL_M) as u32, y: SURFACE_Y, z: ((LANE_Z + pup_dz) / VOXEL_M) as u32 };
    f.lay_remains(kill, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a kill");
    let mut flora = Flora::new(FloraConfig::default());
    let mut seen = MeetSeen { near_pup_m: f64::INFINITY, ..MeetSeen::default() };
    for _ in 0..ticks(60.0) {
        f.step_with(&w, &mut flora, 1);
        let hurt = !f.view().animal(p).is_some_and(|x| x.wound == 0.0);
        if hurt && seen.pup_wounded_at.is_none() {
            seen.pup_wounded_at = Some(f.tick);
        }
        for id in [a, b] {
            let m = f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default();
            if m.rival == Some(p) && seen.pup_rival_at.is_none() {
                seen.pup_rival_at = Some(f.tick);
            }
            if m.rival.is_some_and(|r| r == a || r == b) {
                match m.phase {
                    crate::pack::tactics::MeetPhase::Display => seen.displayed += 1,
                    crate::pack::tactics::MeetPhase::Chase => seen.chased += 1,
                    crate::pack::tactics::MeetPhase::Fight => seen.fought += 1,
                    _ => {}
                }
                let (x, y) = (animal(&f, id), animal(&f, p));
                let (dx, dz) = crate::pose::wrapped_delta(x.pose.x, x.pose.z, y.pose.x, y.pose.z, cubarium_voxel::WrapM::ring(RING_M, f64::INFINITY));
                seen.near_pup_m = seen.near_pup_m.min(dx.hypot(dz));
            }
        }
    }
    seen.strikes = f.ledger.strikes_by_founder[VH.index()];
    seen.young_wounds = f.harm_tally().young_wounds[VH.index()][VH.index()];
    seen
}

/// **Requirement 6.** Hound A's own pup at a kill while a hound of another pack meets A there.
///
/// On the line between them, the two display and come to the fight phase over the pup and its
/// kill, passing within half a metre of it; a metre off the line, they land strikes on each
/// other. In both the pup is never wounded, never anyone's rival, and no young wound is booked.
/// (Strikes cannot be staged with the kill on the line: the hounds reach the fight phase there
/// but land none, the kill within 0.75 m of the line or under them; reported, not asserted.)
#[test]
fn bonds_eat_indep_a_pup_at_a_kill_is_never_struck_by_a_stranger_meeting_its_carer() {
    for (dz, case) in [(0.0, "on the line"), (1.0, "a metre off the line")] {
        let seen = meeting_at_kill(dz);
        assert_eq!(seen.pup_wounded_at, None, "{case}: the pup at the kill is never struck ({seen:?})");
        assert_eq!(seen.pup_rival_at, None, "{case}: no hound meets the pup ({seen:?})");
        assert_eq!(seen.young_wounds, 0, "{case}: no young wound booked ({seen:?})");
        assert!(seen.displayed > 0 && seen.fought > 0, "{case}: the grown displayed and came to a fight (not a vacuous case) ({seen:?})");
        assert!(seen.near_pup_m <= dz + 0.5, "{case}: the meeting came close to the pup ({seen:?})");
        if dz > 0.0 {
            assert!(seen.strikes > 0, "{case}: the grown land strikes (not a vacuous case) ({seen:?})");
        }
    }
}
