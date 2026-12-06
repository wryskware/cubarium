//! **BONDS-GORGE, the second independent pass** (`/build/scratch/BONDS/brief-gorge-tests.md`;
//! Wrysk 2026-12-05: "gorge then rest like wolves do"; earlier the same day "reserves dont
//! generally correspond to how hungry something is"). Written from the brief's eight
//! statements, not from the package's own tests. The stomach says a Veilhound wants food; its
//! reserve, against `pack.tactics.search_reserve` (the line), says whether it is worth getting
//! up to look for it.
//!
//! 1. Empty stomach, reserve over the line: in its hours it keeps within its den radius; out of
//!    its hours it sleeps, and a sleeper whose stomach empties stays asleep.
//! 2. Reserve under the line: in its hours it leaves the den radius; out of its hours it stays
//!    up, or wakes. The line and the reserve are both varied so no fixed threshold passes.
//! 3. In its emergency it goes out whatever the line (here 0: "only its emergency").
//! 4. A full stomach never goes looking, whatever its reserve (short of the emergency).
//! 5. Gorging: empty stomach, full reserve, a carcass 3 m off within its senses: it walks to it
//!    and eats, in its hours and out of them; with no carcass the same hound rests.
//! 6. A well-stocked hungry hound hears its own packmate's regroup howl 6 m off (out of sight,
//!    scent and scan) and goes to it; with the howl silenced it rests.
//! 7. A pup never patrols, under any of the holds above.
//! 8. A hungry carrier at the den is fed by a fatter packmate with both over the line.
//!
//! Whole-tick scenes (1-7) on a flat soil plain 16 m round and 4 m deep (0.25 m voxels), the
//! day clock held at noon (a Diurnal hound's hours) or midnight (outside them); the world is
//! never stepped, so its hour never moves. Every body runs its own heuristic with a neutral
//! temperament. Where a case "holds" a body, its stomach (empty or full of carrion) and its
//! reserve (a share of its cap) are put back after every tick; the rules decide the rest.
//! Every knob a case relies on is set here; no shipped default is asserted. Requirement 8 calls
//! [`crate::pack::provision`] once on a hand-built den, as the carrier pass does. A child of
//! `tactics_tests`.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST};
use crate::bonds::BondKind;
use crate::test_social::{make_dependent, set_den, tie};
use crate::{Activity, Command, Fauna, FaunaConfig, Food, Founder, StartingStores, State};
use cubarium_voxel::weather::DayClock;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const VH: Founder = Founder::Chorister;
/// The lineage of every dead body laid here (not the Veilhound's own, which it leaves).
const PREY: Founder = Founder::Loftstrider;
/// Plain columns and rows: 16 m round the ring, 4 m deep.
const W: u32 = 64;
const D: u32 = 16;
/// The den: column 32, row 8.
const DEN: Site = Site { x: 32, y: SURFACE_Y, z: 8 };
const DEN_R: f64 = 1.0;
/// The patrol's least hop: twice the den radius, so a patrol leaves it.
const HOP_M: f64 = 2.0;
/// Sight, all round, and the carcass scan, metres (cases 1-5, 7).
const SIGHT_M: f64 = 6.0;
/// The emergency latch: on past this hunger, off under [`CLEAR`].
const WAKE_HUNGER: f64 = 0.9;
const CLEAR: f64 = 0.8;
/// The appetite floor `s0`, a share of the stomach.
const S0: f64 = 0.15;
const INDEPENDENCE_S: f64 = 1000.0;
const TRAVEL_FRACTION: f64 = 0.5;
/// How long a case watches, seconds: many 2 m hops at a walk.
const WATCH_S: f64 = 30.0;
/// How long a body outside its hours is given to fall asleep, seconds.
const SETTLE_S: f64 = 10.0;
/// How long an emptied sleeper is watched, and the bound on a wake that should come, seconds.
const WAKE_S: f64 = 10.0;
/// The organic matter a laid dead body holds: far more than one hound eats in a watch.
const CARCASS_ORGANIC: f64 = 3.0;
/// Noon: inside a Diurnal hound's hours. Midnight: outside them.
const NOON: f64 = 12.0;
const MIDNIGHT: f64 = 0.0;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

fn plain(hour: f64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 6203,
        day: DayClock { start_hour: hour, ..DayClock::default() },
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

/// The on/off rhythms; the Veilhound Diurnal with no night window and no lure; its emergency
/// latch and appetite floor above; seeing [`SIGHT_M`] all round, still bodies and head down
/// alike; the patrol on with a 2 m least hop; den radius 1 m; den howls off (no case wants a
/// hound's own call); howls heeded, kept 60 s, reached within 0.5 m; the pup ages; the search
/// line `line`.
fn config(line: f64) -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    c.hunt.patrol = true;
    c.hunt.patch_min_hop_m = HOP_M;
    c.hunt.patch_wait_s = 2.0;
    c.hunt.sight_m = SIGHT_M;
    c.hunt.carcass_scan_m = SIGHT_M;
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Diurnal;
    phys.active_window = crate::ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
    phys.lure_daylight = false;
    phys.wake_hunger = WAKE_HUNGER;
    phys.emergency_clear_hunger = CLEAR;
    phys.gut.s0 = S0;
    let s = &mut phys.senses;
    s.sight_m = SIGHT_M;
    s.sight_night_m = SIGHT_M;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    s.feeding_sight_fraction = 1.0;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.den_radius_m = DEN_R;
    pk.rest_radius_m = 0.5 * DEN_R;
    pk.independence_age_s = INDEPENDENCE_S;
    pk.pup_travel_age_fraction = TRAVEL_FRACTION;
    pk.pup_feast_m = 2.0;
    pk.pup_kill_m = 8.0;
    pk.tactics.search_reserve = line;
    pk.tactics.den_howl_s = 0.0;
    pk.tactics.heed_howl = true;
    pk.tactics.howl_keep_s = 60.0;
    pk.tactics.follow_m = 0.5;
    c
}

// ------------------------------------------------------------------ fixture

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
}

fn scene(hour: f64, line: f64, edit: impl FnOnce(&mut FaunaConfig)) -> Scene {
    let w = plain(hour);
    let mut c = config(line);
    edit(&mut c);
    let awake_now = Activity::Diurnal.awake(true, w.life_daylight(), &c.life);
    assert_eq!(awake_now, hour == NOON, "fixture: noon is in its hours, midnight not (daylight {})", w.life_daylight());
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    Scene { w, f, flora: Flora::new(FloraConfig::default()) }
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

fn den_centre() -> (f64, f64) {
    crate::pack::centre(DEN, VOXEL_M)
}

fn site_east(dx: f64) -> Site {
    Site { x: ((den_centre().0 + dx) / VOXEL_M).floor() as u32, y: SURFACE_Y, z: DEN.z }
}

fn animal(f: &Fauna, id: u64) -> crate::Animal {
    *f.view().animal(id).expect("alive")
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

/// What a case holds a body at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Hold {
    /// Stomach full (its capacity, of carrion; latch off) or empty (latch left to the rules).
    full: bool,
    /// Reserve, a share of its cap.
    reserve: f64,
}

const fn empty(reserve: f64) -> Hold {
    Hold { full: false, reserve }
}

const fn full(reserve: f64) -> Hold {
    Hold { full: true, reserve }
}

fn hold(f: &mut Fauna, id: u64, h: Hold) {
    let (c, k) = (cap(f, id), stomach_k(f, id));
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    if h.full {
        m.stomach.pools[Food::Carrion.index()].organic = k;
        m.eating = false;
    }
    m.reserve = h.reserve * c;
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

/// What a watch saw of one body.
#[derive(Clone, Copy, Debug, Default)]
struct Seen {
    /// The farthest it got from the den centre, metres.
    far_m: f64,
    ever_asleep: bool,
    ever_awake: bool,
    /// The first tick it was awake, if ever.
    woke_at: Option<usize>,
    ever_emergency: bool,
    always_emergency: bool,
}

/// Steps `secs`, `holds` put back before the first tick and after every tick.
fn watch(s: &mut Scene, secs: f64, holds: &[(u64, Hold)]) -> Vec<Seen> {
    for &(id, h) in holds {
        hold(&mut s.f, id, h);
    }
    let mut seen = vec![Seen { always_emergency: true, ..Seen::default() }; holds.len()];
    for t in 0..ticks(secs) {
        s.step();
        for (k, &(id, h)) in holds.iter().enumerate() {
            hold(&mut s.f, id, h);
            let a = animal(&s.f, id);
            let d = s.from_den(id);
            let v = &mut seen[k];
            v.far_m = v.far_m.max(d);
            v.ever_asleep |= a.state == State::Asleep;
            if a.state != State::Asleep {
                v.ever_awake = true;
                v.woke_at.get_or_insert(t);
            }
            v.ever_emergency |= a.emergency;
            v.always_emergency &= a.emergency;
        }
    }
    seen
}

/// One grown hound at the den under `h` at `hour` with the line `line`, watched `secs`.
fn lone(hour: f64, line: f64, h: Hold, secs: f64) -> Seen {
    let mut s = scene(hour, line, |_| {});
    let id = grown(&mut s, 1)[0];
    watch(&mut s, secs, &[(id, h)])[0]
}

/// One grown hound at midnight held fed (full stomach, `reserve`) until asleep, then held at
/// `then` and watched [`WAKE_S`]: what that second watch saw.
fn emptied_sleeper(line: f64, reserve: f64, then: Hold) -> Seen {
    let mut s = scene(MIDNIGHT, line, |_| {});
    let id = grown(&mut s, 1)[0];
    let settle = watch(&mut s, SETTLE_S, &[(id, full(reserve))])[0];
    assert!(settle.ever_asleep && animal(&s.f, id).state == State::Asleep, "fixture: the fed hound is asleep before its stomach is emptied ({settle:?})");
    watch(&mut s, WAKE_S, &[(id, then)])[0]
}

// ------------------------------------------------------------------ 1, 2. the line, in its hours

/// **Requirements 1 and 2, in its hours.** One grown hound at its den, its stomach held empty,
/// at noon. Over 30 s it leaves the 1 m den radius exactly when its reserve is under the line:
/// line 0.4 / reserve 0.5 rests and line 0.8 / reserve 0.5 goes (same reserve, the line
/// decides); line 0.6 / reserve 0.9 rests and line 0.6 / reserve 0.3 goes (same line, the
/// reserve decides). A rule on a fixed reserve threshold, or on the stomach alone, fails a row.
#[test]
fn bonds_gorge_indep2_in_its_hours_a_hungry_hound_patrols_only_with_its_reserve_under_the_line() {
    for (line, reserve, goes) in [(0.4, 0.5, false), (0.8, 0.5, true), (0.6, 0.9, false), (0.6, 0.3, true)] {
        let seen = lone(NOON, line, empty(reserve), WATCH_S);
        assert!(!seen.ever_emergency, "fixture: line {line}, reserve {reserve}: no emergency ({seen:?})");
        if goes {
            assert!(seen.far_m > DEN_R, "line {line}, reserve {reserve} (under the line): the hungry hound leaves its den radius ({seen:?})");
        } else {
            assert!(seen.far_m <= DEN_R, "line {line}, reserve {reserve} (over the line): the hungry hound keeps within its den radius ({seen:?})");
        }
    }
}

// ------------------------------------------------------------------ 1, 2. the line, out of its hours

/// **Requirements 1 and 2, out of its hours, awake.** The same hound at midnight, starting
/// awake, stomach held empty, reserve 0.5: with the line at 0.4 it falls asleep within 10 s;
/// with the line at 0.8 it is never asleep in that time.
#[test]
fn bonds_gorge_indep2_out_of_its_hours_a_hungry_hound_sleeps_over_the_line_and_stays_up_under_it() {
    let rests = lone(MIDNIGHT, 0.4, empty(0.5), SETTLE_S);
    assert!(!rests.ever_emergency, "fixture: no emergency ({rests:?})");
    assert!(rests.ever_asleep, "line 0.4, reserve 0.5: the hungry hound sleeps out of its hours ({rests:?})");
    let up = lone(MIDNIGHT, 0.8, empty(0.5), SETTLE_S);
    assert!(!up.ever_emergency, "fixture: no emergency ({up:?})");
    assert!(!up.ever_asleep, "line 0.8, reserve 0.5: the hungry hound stays up out of its hours ({up:?})");
}

/// **Requirements 1 and 2, a sleeper.** A hound asleep at midnight (fed, reserve 0.5) has its
/// stomach emptied and held empty, its reserve kept at 0.5. With the line at 0.4 it stays
/// asleep through 10 s; with the line at 0.8 it wakes within them.
#[test]
fn bonds_gorge_indep2_a_sleeper_whose_stomach_empties_wakes_only_under_the_line() {
    let stays = emptied_sleeper(0.4, 0.5, empty(0.5));
    assert!(!stays.ever_emergency, "fixture: no emergency ({stays:?})");
    assert!(!stays.ever_awake, "line 0.4, reserve 0.5: the emptied sleeper stays asleep ({stays:?})");
    let wakes = emptied_sleeper(0.8, 0.5, empty(0.5));
    assert!(!wakes.ever_emergency, "fixture: no emergency ({wakes:?})");
    assert!(wakes.ever_awake, "line 0.8, reserve 0.5: the emptied sleeper wakes within {WAKE_S} s ({wakes:?})");
}

// ------------------------------------------------------------------ 3. the emergency

/// **Requirement 3.** The line at 0 ("only its emergency"), stomach held empty. Reserve 0.05
/// (hunger 0.95, past the 0.9 latch): in its emergency, it leaves its den radius at noon and is
/// never asleep at midnight. Reserve 0.5 under the same line (no emergency) is the control: it
/// keeps to its den at noon.
#[test]
fn bonds_gorge_indep2_a_hound_in_its_emergency_goes_out_whatever_the_line() {
    let noon = lone(NOON, 0.0, empty(0.05), WATCH_S);
    assert!(noon.ever_emergency, "fixture: reserve 0.05 latches its emergency ({noon:?})");
    assert!(noon.far_m > DEN_R, "in its emergency it leaves its den radius in its hours ({noon:?})");
    let night = lone(MIDNIGHT, 0.0, empty(0.05), SETTLE_S);
    assert!(night.always_emergency, "fixture: its emergency holds through the watch ({night:?})");
    assert!(!night.ever_asleep, "in its emergency it stays up out of its hours ({night:?})");
    let control = lone(NOON, 0.0, empty(0.5), WATCH_S);
    assert!(!control.ever_emergency, "fixture: no emergency at 0.5 ({control:?})");
    assert!(control.far_m <= DEN_R, "control: with the line at 0 and no emergency it keeps to its den ({control:?})");
}

// ------------------------------------------------------------------ 4. a full stomach

/// **Requirement 4.** The line at 1 (any reserve short of full gets a hungry hound up), the
/// stomach held full: with reserve 0.5 or 0.15 (hunger 0.85, under the emergency latch) it
/// keeps within its den radius at noon and sleeps at midnight.
#[test]
fn bonds_gorge_indep2_a_hound_with_a_full_stomach_never_goes_looking_whatever_its_reserve() {
    for reserve in [0.5, 0.15] {
        let noon = lone(NOON, 1.0, full(reserve), WATCH_S);
        assert!(!noon.ever_emergency, "fixture: reserve {reserve}: no emergency ({noon:?})");
        assert!(noon.far_m <= DEN_R, "reserve {reserve}, full stomach: it keeps within its den radius ({noon:?})");
        let night = lone(MIDNIGHT, 1.0, full(reserve), SETTLE_S);
        assert!(!night.ever_emergency, "fixture: reserve {reserve}: no emergency ({night:?})");
        assert!(night.ever_asleep, "reserve {reserve}, full stomach: it sleeps out of its hours ({night:?})");
    }
}

// ------------------------------------------------------------------ 5. gorging

/// What a gorge watch saw.
#[derive(Debug)]
struct Gorge {
    /// Its nearest approach to the carcass, metres.
    near_m: f64,
    /// Its stomach at the start and its peak.
    stomach0: f64,
    peak: f64,
    /// The appetite floor, `s0 · K`.
    floor: f64,
    /// The carcass's organic matter at the start and the end.
    carcass0: f64,
    carcass1: f64,
    /// The first tick it was asleep, and the first its stomach passed the floor.
    asleep_at: Option<usize>,
    past_floor_at: Option<usize>,
    far_m: f64,
}

/// A grown hound at its den with an empty stomach (latch off) and a full reserve, the line at
/// 0.6; with `carcass`, a dead body laid 3 m east (within its sight and scan). Not held: it is
/// watched 30 s at `hour`.
fn gorge(hour: f64, carcass: bool) -> Gorge {
    let mut s = scene(hour, 0.6, |_| {});
    let id = grown(&mut s, 1)[0];
    place(&mut s.f, id, den_centre(), EAST);
    {
        let c = cap(&s.f, id);
        let mut m = s.f.body_mut(id);
        m.stomach = crate::Stomach::default();
        m.eating = false;
        m.reserve = c;
    }
    let site = site_east(3.0);
    let k = crate::pack::centre(site, VOXEL_M);
    let rid = carcass.then(|| s.f.lay_remains(site, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a dead body is laid"));
    let organic = |f: &Fauna| rid.and_then(|r| f.view().remains.iter().find(|x| x.id == r).map(|x| x.held.organic)).unwrap_or(0.0);
    let floor = S0 * stomach_k(&s.f, id);
    let mut g = Gorge {
        near_m: s.from(id, k),
        stomach0: stomach(&s.f, id),
        peak: stomach(&s.f, id),
        floor,
        carcass0: organic(&s.f),
        carcass1: f64::NAN,
        asleep_at: None,
        past_floor_at: None,
        far_m: 0.0,
    };
    for t in 0..ticks(WATCH_S) {
        s.step();
        let a = animal(&s.f, id);
        g.near_m = g.near_m.min(s.from(id, k));
        g.far_m = g.far_m.max(s.from_den(id));
        g.peak = g.peak.max(a.stomach.organic());
        if a.state == State::Asleep {
            g.asleep_at.get_or_insert(t);
        }
        if a.stomach.organic() > floor {
            g.past_floor_at.get_or_insert(t);
        }
    }
    g.carcass1 = organic(&s.f);
    g
}

/// **Requirement 5.** A well-stocked hound with an empty stomach and a carcass 3 m off within
/// its senses walks to it (within 1.5 m), eats (its stomach rises past its appetite floor, the
/// carcass loses matter) and is not put to sleep before it has eaten past that floor, at noon
/// and at midnight. With no carcass the same hound keeps to its den at noon and sleeps at
/// midnight (requirement 1 on the same fixture).
#[test]
fn bonds_gorge_indep2_a_well_stocked_hungry_hound_walks_to_a_carcass_it_senses_and_gorges() {
    for (hour, when) in [(NOON, "in its hours"), (MIDNIGHT, "out of its hours")] {
        let g = gorge(hour, true);
        assert_eq!(g.stomach0, 0.0, "fixture: {when}: the stomach starts empty ({g:?})");
        assert!(g.carcass0 > 0.0, "fixture: {when}: the carcass is laid ({g:?})");
        assert!(g.near_m < 1.5, "{when}: it walks to the carcass ({g:?})");
        assert!(g.peak > g.floor, "{when}: it eats past its appetite floor ({g:?})");
        assert!(g.carcass1 < g.carcass0, "{when}: the carcass loses matter ({g:?})");
        let ate = g.past_floor_at.expect("ate past the floor");
        assert!(g.asleep_at.is_none_or(|z| z > ate), "{when}: it is not put to sleep before it has eaten ({g:?})");
    }
    let rest = gorge(NOON, false);
    assert!(rest.far_m <= DEN_R && rest.peak == 0.0, "control, in its hours: with no carcass it keeps to its den ({rest:?})");
    let sleep = gorge(MIDNIGHT, false);
    assert!(sleep.asleep_at.is_some(), "control, out of its hours: with no carcass it sleeps ({sleep:?})");
}

// ------------------------------------------------------------------ 6. the howl

/// The regroup howl's kind (the Veilhound's second call).
const REGROUP: usize = super::super::REGROUP_HOWL;
/// Sight and scan in the howl case: the listener at the den cannot see or scan the kill 6 m out.
const HOWL_SIGHT_M: f64 = 3.0;

#[derive(Debug)]
struct HowlSeen {
    /// Where the listener first heard its own pack's regroup howl from.
    howl: Option<(f64, f64)>,
    /// Its nearest approach to its packmate, its farthest from the den.
    near_mate_m: f64,
    far_m: f64,
    feeder_ate: bool,
    ever_asleep: bool,
}

/// Two packmates founded at the den, line 0.6. The feeder is held hungry (empty stomach, latch
/// on, full reserve) beside a dead body 6 m east and howls as it feeds (regroup loudness
/// `loud`, heard 20 m off, at most once a second). The listener stands at the den with an
/// empty stomach and a full reserve (over the line), not held, sight and carcass scan 3 m and
/// no carrion scent (`smell_min` out of reach): only the howl can tell it of the meal.
fn howl_case(hour: f64, loud: f64) -> HowlSeen {
    let mut s = scene(hour, 0.6, |c| {
        c.hunt.carcass_scan_m = HOWL_SIGHT_M;
        let phys = &mut c.founders[VH.index()];
        phys.senses.sight_m = HOWL_SIGHT_M;
        phys.senses.sight_night_m = HOWL_SIGHT_M;
        phys.senses.smell_min = f64::MAX;
        let t = &mut phys.calls;
        t.range_m = 20.0;
        t.loudness[REGROUP] = loud;
        t.cooldown_s[REGROUP] = 1.0;
        t.sensed[REGROUP] = false;
        t.records = 4;
        t.keep_s = 60.0;
        t.refractory_s = 0.5;
        t.dedup_m = 2.0;
        t.recognise_voice = true;
    });
    let ids = grown(&mut s, 2);
    let (feeder, listener) = (ids[0], ids[1]);
    let site = site_east(6.0);
    let k = crate::pack::centre(site, VOXEL_M);
    place(&mut s.f, feeder, (k.0 - 0.9, k.1), EAST);
    place(&mut s.f, listener, den_centre(), WEST);
    let feed_hold = |f: &mut Fauna| {
        let c = cap(f, feeder);
        let mut m = f.body_mut(feeder);
        m.stomach = crate::Stomach::default();
        m.eating = true;
        m.reserve = c;
    };
    feed_hold(&mut s.f);
    {
        let c = cap(&s.f, listener);
        let mut m = s.f.body_mut(listener);
        m.stomach = crate::Stomach::default();
        m.eating = false;
        m.reserve = c;
    }
    s.f.lay_remains(site, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a dead body is laid");
    let mut seen = HowlSeen { howl: None, near_mate_m: f64::INFINITY, far_m: 0.0, feeder_ate: false, ever_asleep: false };
    for _ in 0..ticks(WATCH_S) {
        s.step();
        seen.feeder_ate |= stomach(&s.f, feeder) > 0.0;
        feed_hold(&mut s.f);
        if seen.howl.is_none() {
            seen.howl = crate::calls::heard(&s.f, listener).iter().find(|r| usize::from(r.kind) == REGROUP && crate::calls::from_own(r)).map(|r| (r.x, r.z));
        }
        let m = animal(&s.f, feeder);
        seen.near_mate_m = seen.near_mate_m.min(s.from(listener, (m.pose.x, m.pose.z)));
        seen.far_m = seen.far_m.max(s.from_den(listener));
        seen.ever_asleep |= animal(&s.f, listener).state == State::Asleep;
    }
    seen
}

/// **Requirement 6.** At noon, the listener (well stocked, hungry) hears its packmate's regroup
/// howl from about 5 m and goes to it (within 1.5 m of the feeder); with the regroup howl
/// silenced (loudness 0) it hears none and keeps within its den radius.
#[test]
fn bonds_gorge_indep2_a_well_stocked_hungry_hound_goes_to_its_packs_howl_and_rests_without_it() {
    let heard = howl_case(NOON, 1.0);
    assert!(heard.feeder_ate, "fixture: the feeder eats at the kill ({heard:?})");
    let h = heard.howl.unwrap_or_else(|| panic!("fixture: the listener hears its packmate's regroup howl ({heard:?})"));
    let (dx, dz) = plain(NOON).config().wrap_m().delta(den_centre(), h);
    assert!(dx.hypot(dz) > HOWL_SIGHT_M + DEN_R, "fixture: the howl comes from beyond its sight ({heard:?})");
    assert!(heard.near_mate_m < 1.5, "it goes to the howl ({heard:?})");
    let silent = howl_case(NOON, 0.0);
    assert!(silent.feeder_ate, "fixture: the feeder eats at the kill ({silent:?})");
    assert!(silent.howl.is_none(), "fixture: no regroup howl is heard ({silent:?})");
    assert!(silent.far_m <= DEN_R, "with no howl it keeps to its den ({silent:?})");
}

/// **Requirement 6, out of its hours.** The same scene at midnight: hearing the howl the
/// listener stays up and goes to it; with the howl silenced it sleeps.
#[test]
fn bonds_gorge_indep2_out_of_its_hours_a_pack_howl_gets_a_well_stocked_hound_up() {
    let heard = howl_case(MIDNIGHT, 1.0);
    assert!(heard.feeder_ate, "fixture: the feeder eats at the kill ({heard:?})");
    assert!(heard.howl.is_some(), "fixture: the listener hears the howl ({heard:?})");
    assert!(heard.near_mate_m < 1.5, "it gets up and goes to the howl ({heard:?})");
    let silent = howl_case(MIDNIGHT, 0.0);
    assert!(silent.howl.is_none(), "fixture: no regroup howl is heard ({silent:?})");
    assert!(silent.ever_asleep && silent.far_m <= DEN_R, "with no howl it sleeps at its den ({silent:?})");
}

// ------------------------------------------------------------------ 7. a pup

/// **Requirement 7.** A dependent pup at the den (`age` of independence: one too young to
/// travel, one old enough), its mother beside it held fed and full. The pup is held with an
/// empty stomach at reserve 0.5 under a 0.8 line (a grown hound would patrol), and at 0.05 (a
/// grown hound's emergency) under a 0 line. At noon over 30 s it never leaves the den radius.
#[test]
fn bonds_gorge_indep2_a_pup_never_patrols() {
    for age in [0.2, 0.6] {
        for (line, reserve) in [(0.8, 0.5), (0.0, 0.05)] {
            let mut s = scene(NOON, line, |_| {});
            let mother = grown(&mut s, 1)[0];
            assert!(
                s.f.apply(&s.w, Command::IntroduceFounderOnFace { site: DEN, founder: VH, stores: StartingStores { body: 0.3, reserve: 0.5 }, heading_rad: EAST }),
                "fixture: the pup"
            );
            let p = s.f.animals().last().expect("just introduced").id;
            make_dependent(&mut s.f, p, mother);
            own_heuristic(&mut s.f, p);
            s.f.body_mut(p).age_ticks = (age * INDEPENDENCE_S / DT).round() as u64;
            place(&mut s.f, p, den_centre(), EAST);
            assert!(crate::social::dependent(&s.f.config, &animal(&s.f, p)), "fixture: a dependent pup");
            let seen = watch(&mut s, WATCH_S, &[(p, empty(reserve)), (mother, full(1.0))]);
            assert!(seen[1].far_m <= DEN_R, "fixture: the mother rests at the den ({seen:?})");
            assert!(seen[0].far_m <= DEN_R, "pup at {age} of independence, line {line}, reserve {reserve}: it keeps to its den ({seen:?})");
        }
    }
}

// ------------------------------------------------------------------ 8. the carrier

/// **Requirement 8.** The carrier pass's den (predation fixture plain, the clock off, both
/// standing still): a giver at the den centre, its reserve 0.9 of its cap, with a meal of 0.2
/// of its stomach (regurgitation) or none (the reserve fallback, giver floor 0.3); a packmate
/// carrying a litter beside it, stomach empty and latch off, reserve 0.6 (leaner). The line is
/// 0.2: both are over it, so neither would get up to look for food. One provisioning pass
/// feeds the carrier: its stomach (regurgitation) or reserve (fallback) rises.
#[test]
fn bonds_gorge_indep2_a_hungry_carrier_over_the_line_is_still_fed_by_a_fatter_packmate() {
    use super::fixture::{animal_mut, clock_off, drive, introduce};
    for regurgitate in [true, false] {
        let w = clock_off(71);
        let mut c = FaunaConfig::default();
        c.founders[VH.index()].active = Activity::Always;
        {
            let pk = c.founders[VH.index()].pack.as_mut().expect("pack");
            pk.den_radius_m = DEN_R;
            pk.provision_reserve_fraction = 0.3;
            pk.regurgitate_reserve_fraction = 0.2;
            pk.provision_efficiency = 0.6;
            pk.provision_scramble = false;
            pk.provision_rate_per_s = 1.0;
            pk.tactics.feed_carrier = true;
            pk.tactics.search_reserve = 0.2;
            let so = c.founders[VH.index()].social.as_mut().expect("social");
            so.familiar_level = 0.25;
            so.group_level = 0.5;
            so.bond_drop = 0.05;
            so.familiar_after_days = 5.0;
        }
        let mut f = Fauna::new(c);
        f.set_births_enabled(false);
        f.tick = 100;
        let den = Site { x: 24, y: SURFACE_Y, z: 6 };
        let (cx, cz) = crate::pack::centre(den, VOXEL_M);
        let at = |f: &mut Fauna, x: f64| {
            let id = introduce(f, &w, VH, StartingStores::FULL);
            super::fixture::place(f, id, x, cz, EAST);
            drive(f, id, 0.0, false);
            let mut a = animal_mut(f, id);
            a.pose.y_m = crate::surface_m(SURFACE_Y, VOXEL_M);
            a.stomach = crate::Stomach::default();
            a.eating = false;
            a.emergency = false;
            id
        };
        let g = at(&mut f, cx);
        let k = at(&mut f, cx + 0.25);
        set_den(&mut f, g, Some(den));
        set_den(&mut f, k, Some(den));
        tie(&mut f, g, k, BondKind::Companion);
        animal_mut(&mut f, k).reproduction.escrow = Some(crate::Escrow { young: 2, ..Default::default() });
        let (cg, ck) = (cap(&f, g), cap(&f, k));
        animal_mut(&mut f, g).reserve = 0.9 * cg;
        animal_mut(&mut f, k).reserve = 0.6 * ck;
        if regurgitate {
            let meal = 0.2 * stomach_k(&f, g);
            animal_mut(&mut f, g).stomach.pools[Food::Carrion.index()] = Taken { organic: meal, mineral: 0.01 * meal, energy: 2.0 * meal };
        }
        // A ration of 0.05 of the giver's cap per tick: under its meal and over-floor reserve.
        let rate = 0.05 * cg / (animal(&f, g).body * DT);
        f.config_mut().founders[VH.index()].pack.as_mut().unwrap().provision_rate_per_s = rate;
        let (ga, ka) = (animal(&f, g), animal(&f, k));
        assert!(crate::pack::packmate(&f, g, k), "fixture: packmates");
        assert!(crate::pack::hungry(&f.config, &ka), "fixture: the carrier's empty stomach is hungry");
        assert!(!crate::pack::searches(&f.config, &ka) && !crate::pack::searches(&f.config, &ga), "fixture: both are over the line");
        let (s0, r0) = (ka.stomach.organic(), ka.reserve);
        f.lane(|cx| crate::pack::provision(cx, &w.view()));
        let ka = animal(&f, k);
        let path = if regurgitate { "regurgitation" } else { "the reserve fallback" };
        assert!(ka.stomach.organic() > s0 || ka.reserve > r0, "{path}: the carrier over the line is fed (stomach {s0} -> {}, reserve {r0} -> {})", ka.stomach.organic(), ka.reserve);
    }
}
