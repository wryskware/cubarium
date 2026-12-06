//! **BONDS-INDEP5: one independent pass over five merged Veilhound packages** (STAY, BATCH2,
//! RESOLVE, CHASE, BATCH3; `/build/scratch/BONDS/brief-indep5.md`). Every expectation comes from
//! Wrysk's decisions of 2026-12-05 and 2026-12-06 as `design/direction.md` quotes them, worked by
//! hand on knobs each case sets itself; no shipped default is asserted. The requirement each test
//! protects is numbered as in the brief:
//!
//! 1. HOLD: a hound near term (`hold_term_share` or less of its term left) or with young under the
//!    travel age holds the den: however hungry it does not hunt or patrol, it leaves only in its
//!    emergency and comes home once out of it ("1, she stays and is fed like wolves do"; "1, last
//!    third then while nursing like wolves do").
//! 2. REACH: a holding hound goes to a meal within `pup_feast_m` of the den, eats her fill and comes
//!    home; her young pup comes to her there and keeps inside the ring ("she may go to a meal she
//!    knows of within the 10 m her young pups can reach, and they come with her").
//! 3. FEED ORDER: pups, then a leaner hungry carrier or nursing mother, then the wounded ("1, pups
//!    then the mother then wounded"; "only a carrier leaner than the giver").
//! 4. MEETINGS: old hounds count more on both sides; size counts on both sides; a feeding hound
//!    strikes a rival across a carcass ("1, follow the wolves"; "1, count size on both sides.").
//! 5. CHASE: it starts when the loser breaks off, not after the display; its pace is the knob's;
//!    at walking pace an unhurt yielder gets away ("The knob starts harmless").
//! 6. BORDER: a searching hound on fresh foreign marks gets off them and its patrol keeps off,
//!    unless in real need or its own den's ground is foreign ("1, keep off unless in real need").
//!
//! Requirement 4's display-first, no-stake, pup-never-struck and hunt-in-hand rules, and 5's
//! once-a-meeting and `chase_max_m` limit, are already pinned by `bonds_meet_indep_tests.rs` and
//! `bonds_eat_indep_tests.rs`; they are not repeated here.
//!
//! Scenes run whole ticks. Two plains: the predation fixture's (12 m round, 3 m deep) for the
//! meetings, and a 40 m round, 4 m deep soil plain for dens, chases and borders. The day clock is
//! off and every Veilhound awake always, on its own heuristic with a neutral temperament. Fixture
//! fact (brief): hound rules run in id order, so a pup that reads its mother is founded first.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, clock_off, drive, introduce};
use crate::bonds::BondKind;
use crate::pack::tactics::{MeetPhase, Meeting};
use crate::test_social::{make_dependent, mark, set_den, tie};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const VH: Founder = Founder::Chorister;
/// The lineage of every dead body laid here (not the Veilhound's own, which it leaves).
const PREY: Founder = Founder::Loftstrider;
const FULL: StartingStores = StartingStores::FULL;
/// A body id no body holds: the marker of another pack's marks.
const ABSENT: u64 = 9_999_999;
const DEN_R: f64 = 1.0;
const INDEPENDENCE_S: f64 = 1000.0;
const TRAVEL: f64 = 0.5;
/// A pup well under the travel age, and one past it.
const YOUNG_AGE_S: f64 = 0.2 * INDEPENDENCE_S;
const TRAVEL_AGE_S: f64 = 0.6 * INDEPENDENCE_S;
/// Far more organic matter than anything here eats in a watch.
const CARCASS_ORGANIC: f64 = 3.0;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

// ------------------------------------------------------------------ bodies

fn own_heuristic(f: &mut Fauna, id: u64) {
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
}

fn put(f: &mut Fauna, id: u64, (x, z): (f64, f64), heading_rad: f64) {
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

/// Carrion worth `organic` in `id`'s stomach and nothing else.
fn meal(f: &mut Fauna, id: u64, organic: f64) {
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()] = Taken { organic, mineral: 0.01 * organic, energy: 2.0 * organic };
}

/// Hungry: the stomach holding `stomach_share` of its room, the eating latch on, the reserve at
/// `reserve` of its cap.
fn hungry_at(f: &mut Fauna, id: u64, reserve: f64, stomach_share: f64) {
    let (c, k) = (cap(f, id), stomach_k(f, id));
    meal(f, id, stomach_share * k);
    let mut m = f.body_mut(id);
    m.eating = true;
    m.reserve = reserve * c;
}

/// Sated: a stomach full of carrion, the latch off, a full reserve.
fn sate(f: &mut Fauna, id: u64) {
    let (c, k) = (cap(f, id), stomach_k(f, id));
    meal(f, id, k);
    let mut m = f.body_mut(id);
    m.eating = false;
    m.reserve = c;
}

fn meet(f: &Fauna, id: u64) -> Meeting {
    f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
}

fn wound(f: &Fauna, id: u64) -> f64 {
    f.view().animal(id).map_or(f64::INFINITY, |a| a.wound)
}

fn alive(f: &Fauna, id: u64) -> bool {
    f.view().animal(id).is_some()
}

fn pos(f: &Fauna, id: u64) -> (f64, f64) {
    let a = animal(f, id);
    (a.pose.x, a.pose.z)
}

fn gap(w: &World, p: (f64, f64), q: (f64, f64)) -> f64 {
    let (dx, dz) = w.config().wrap_m().delta(p, q);
    dx.hypot(dz)
}

// ------------------------------------------------------------------ the 40 m plain

const W40: u32 = 160;
const D40: u32 = 16;
/// The den on the 40 m plain: column 32, row 8 (centre x 8.125 m, z 2.125 m).
const DEN: Site = Site { x: 32, y: SURFACE_Y, z: 8 };

fn den_centre() -> (f64, f64) {
    crate::pack::centre(DEN, VOXEL_M)
}

/// The face `dx` metres east of the den centre on the den's row, and its centre.
fn east_of_den(dx: f64) -> (Site, (f64, f64)) {
    let s = Site { x: ((den_centre().0 + dx) / VOXEL_M).floor() as u32, y: SURFACE_Y, z: DEN.z };
    (s, crate::pack::centre(s, VOXEL_M))
}

fn plain40(seed: u64) -> World {
    let mut w = World::empty(VoxelConfig {
        width: W40,
        height: 8,
        depth: D40,
        voxel_m: VOXEL_M,
        seed,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D40 {
        for x in 0..i64::from(W40) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// The den knobs: sight 12 m all round; carcasses scanned 8 m; the patrol on; the emergency on at
/// a tenth of the reserve and off above four tenths (`wake_hunger` 0.9, `emergency_clear_hunger`
/// 0.6); a hungry hound searches under 0.6 of its reserve and crosses foreign ground under 0.3;
/// den radius 1 m; `pup_feast_m` as given; independence at 1000 s, travel from half of it;
/// litters at the den; the hold from a third of the term left; howls not heeded; no den feeding
/// (`provision_rate_per_s` 0: the feeding order is case 3's, not these scenes').
fn den_config(feast_m: f64) -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    c.hunt.carcass_scan_m = 8.0;
    c.hunt.patrol = true;
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Always;
    phys.wake_hunger = 0.9;
    phys.emergency_clear_hunger = 0.6;
    let s = &mut phys.senses;
    s.sight_m = 12.0;
    s.sight_night_m = 12.0;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    s.feeding_sight_fraction = 1.0;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.den_radius_m = DEN_R;
    pk.rest_radius_m = 0.5 * DEN_R;
    pk.pup_feast_m = feast_m;
    pk.pup_kill_m = 8.0;
    pk.pup_travel_age_fraction = TRAVEL;
    pk.independence_age_s = INDEPENDENCE_S;
    pk.whelp_at_den = true;
    pk.provision_rate_per_s = 0.0;
    let t = &mut pk.tactics;
    t.hold_term_share = 1.0 / 3.0;
    t.search_reserve = 0.6;
    t.border_cross_reserve = 0.3;
    t.heed_howl = false;
    c
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
}

impl Scene {
    fn new(c: FaunaConfig, seed: u64) -> Scene {
        let mut f = Fauna::new(c);
        f.set_births_enabled(false);
        Scene { w: plain40(seed), f, flora: Flora::new(FloraConfig::default()) }
    }

    fn step(&mut self) {
        self.f.step_with(&self.w, &mut self.flora, 1);
    }

    fn from(&self, id: u64, p: (f64, f64)) -> f64 {
        gap(&self.w, p, pos(&self.f, id))
    }

    fn from_den(&self, id: u64) -> f64 {
        self.from(id, den_centre())
    }
}

/// A dependent pup `age_s` old introduced at the den FIRST (the lower id), then its mother founded
/// at the den. The pup runs its own rules (`own_rules`) or stands still, sated. Returns
/// (mother, pup).
fn mother_and_pup(s: &mut Scene, age_s: f64, own_rules: bool) -> (u64, u64) {
    assert!(
        s.f.apply(&s.w, Command::IntroduceFounderOnFace { site: DEN, founder: VH, stores: StartingStores { body: 0.3, reserve: 0.5 }, heading_rad: EAST }),
        "fixture: the pup"
    );
    let p = s.f.animals().last().expect("just introduced").id;
    let m = s.f.found_group(&s.w, DEN, VH, FULL, EAST, 1)[0];
    assert!(p < m, "fixture: the pup is founded before its mother");
    own_heuristic(&mut s.f, m);
    make_dependent(&mut s.f, p, m);
    s.f.body_mut(p).age_ticks = (age_s / DT).round() as u64;
    let (cx, cz) = den_centre();
    put(&mut s.f, p, (cx - 0.4, cz), EAST);
    put(&mut s.f, m, (cx + 0.2, cz), EAST);
    if own_rules {
        own_heuristic(&mut s.f, p);
        hungry_at(&mut s.f, p, 0.5, 0.0);
    } else {
        drive(&mut s.f, p, 0.0, false);
        sate(&mut s.f, p);
    }
    assert!(crate::social::dependent(&s.f.config, &animal(&s.f, p)), "fixture: a dependent pup");
    assert_eq!(s.f.den_of(p), Some(DEN), "fixture: the pup's den is its mother's");
    (m, p)
}

fn lay(s: &mut Scene, site: Site) -> u64 {
    s.f.lay_remains(site, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a dead body is laid")
}

// ------------------------------------------------------------------ 1. HOLD

/// **Requirement 1, when the hold applies** (`holds_den`, the rule's own reading of state). With
/// `hold_term_share` 0.25 and a gestation of `n` ticks, a carrier holds from `0.75 n` ticks paid
/// (a quarter of the term left) and not one tick before; share 0 holds no carrier (even a tick
/// from birth), share 1 holds it from conception. A mother holds while her dependent young is
/// under the travel age (half of 1000 s): at 499 s she holds, at 501 s she does not. A grown hound
/// with neither holds nothing.
#[test]
fn bonds_indep5_hold_starts_with_the_term_share_and_ends_at_the_travel_age() {
    let mut s = Scene::new(den_config(3.0), 5501);
    let set_share = |s: &mut Scene, share: f64| s.f.config_mut().founders[VH.index()].pack.as_mut().unwrap().tactics.hold_term_share = share;
    let c = s.f.found_group(&s.w, DEN, VH, FULL, EAST, 1)[0];
    let n = {
        let a = animal(&s.f, c);
        crate::body::effective_config(&s.f.config, &a).reproduction.gestation_ticks()
    };
    assert!(n >= 8, "fixture: a gestation of several ticks ({n})");
    let holds_at = |s: &mut Scene, paid: Option<u64>| {
        s.f.body_mut(c).reproduction.escrow = paid.map(|ticks| crate::Escrow { young: 2, ticks, ..Default::default() });
        crate::pack::holds_den(&s.f, &animal(&s.f, c))
    };
    set_share(&mut s, 0.25);
    let from = (0.75 * n as f64).ceil() as u64;
    assert!(!holds_at(&mut s, None), "a grown hound neither carrying nor nursing does not hold");
    assert!(!holds_at(&mut s, Some(0)), "early in term (share 0.25) she does not hold");
    assert!(!holds_at(&mut s, Some(from - 1)), "a tick before a quarter of the term is left she does not hold ({} of {n})", from - 1);
    assert!(holds_at(&mut s, Some(from)), "with a quarter of the term left she holds ({from} of {n})");
    assert!(holds_at(&mut s, Some(n - 1)), "a tick from birth she holds");
    set_share(&mut s, 0.0);
    assert!(!holds_at(&mut s, Some(n - 1)), "share 0: no carrier holds");
    set_share(&mut s, 1.0);
    assert!(holds_at(&mut s, Some(0)), "share 1: she holds the whole term");

    for (age_s, held) in [(TRAVEL * INDEPENDENCE_S - 1.0, true), (TRAVEL * INDEPENDENCE_S + 1.0, false)] {
        let mut s = Scene::new(den_config(3.0), 5502);
        let (m, _) = mother_and_pup(&mut s, age_s, false);
        assert_eq!(crate::pack::holds_den(&s.f, &animal(&s.f, m)), held, "a mother whose young is {age_s} s old (travel age {} s)", TRAVEL * INDEPENDENCE_S);
    }
}

/// What a watch of a hungry mother saw: her farthest from the den and her nearest to `k`.
#[derive(Debug)]
struct MotherSeen {
    far_m: f64,
    near_k_m: f64,
    emergency: bool,
}

/// Steps `secs`, before each tick holding mother `m` hungry (empty stomach, latch on) at `reserve`
/// of her cap.
fn watch_hungry(s: &mut Scene, m: u64, reserve: f64, secs: f64, k: (f64, f64)) -> MotherSeen {
    let mut seen = MotherSeen { far_m: 0.0, near_k_m: f64::INFINITY, emergency: false };
    for _ in 0..ticks(secs) {
        hungry_at(&mut s.f, m, reserve, 0.0);
        s.step();
        seen.far_m = seen.far_m.max(s.from_den(m));
        seen.near_k_m = seen.near_k_m.min(s.from(m, k));
        seen.emergency |= animal(&s.f, m).emergency;
    }
    seen
}

/// **Requirement 1, however hungry she does not go out.** A mother at her den, hungry (empty
/// stomach, latch on) at 0.15 of her reserve (under the 0.6 search line, above the 0.1 emergency
/// line), held so for 30 s, her pup at the den sated. Two temptations: a carcass 5.5 m out (beyond
/// the 3 m ring, within her 8 m scan), and nothing at all (the patrol). With her pup under the
/// travel age she holds and stays within the den radius in both. The control, the same mother
/// with her pup past the travel age (not held): she walks to the carcass (within 1.5 m of it), and
/// with nothing there she patrols off (beyond 2 m of the den).
#[test]
fn bonds_indep5_a_holding_mother_goes_neither_to_a_meal_beyond_the_ring_nor_on_patrol() {
    for carcass in [true, false] {
        for (age_s, held) in [(YOUNG_AGE_S, true), (TRAVEL_AGE_S, false)] {
            let mut s = Scene::new(den_config(3.0), 5510 + u64::from(carcass));
            let (m, _) = mother_and_pup(&mut s, age_s, false);
            let (site, k) = east_of_den(5.5);
            if carcass {
                lay(&mut s, site);
            }
            assert_eq!(crate::pack::holds_den(&s.f, &animal(&s.f, m)), held, "fixture: held {held}");
            let seen = watch_hungry(&mut s, m, 0.15, 30.0, k);
            assert!(!seen.emergency, "fixture: never in her emergency ({seen:?})");
            let case = format!("carcass {carcass}, pup {age_s} s old");
            if held {
                assert!(seen.far_m <= DEN_R, "{case}: the holding mother stays at the den ({seen:?})");
            } else if carcass {
                assert!(seen.near_k_m <= 1.5, "{case}: control: not held, she goes to the meal ({seen:?})");
            } else {
                assert!(seen.far_m > 2.0, "{case}: control: not held, she patrols off ({seen:?})");
            }
        }
    }
}

/// **Requirement 1, her emergency takes her out and she comes home once out of it.** The holding
/// mother (young pup) and the carcass 5.5 m out: 5 s at 0.15 of her reserve she stays; then held
/// at 0.05 (hunger 0.95, over `wake_hunger` 0.9) her emergency comes on and she goes out to the
/// carcass (within 1.5 m of it) within 30 s; then held hungry at 0.5 (hunger 0.5, under the 0.6
/// clear line) her emergency clears, and with her stomach still empty she is back within the den
/// radius within 20 s and stays there to the end of the 30 s.
#[test]
fn bonds_indep5_a_holding_mother_leaves_only_in_her_emergency_and_comes_home_after_it() {
    let mut s = Scene::new(den_config(3.0), 5520);
    let (m, _) = mother_and_pup(&mut s, YOUNG_AGE_S, false);
    let (site, k) = east_of_den(5.5);
    lay(&mut s, site);
    let seen = watch_hungry(&mut s, m, 0.15, 5.0, k);
    assert!(seen.far_m <= DEN_R, "before her emergency she stays ({seen:?})");

    let mut out_at = None;
    let mut emergency = false;
    for t in 0..ticks(30.0) {
        hungry_at(&mut s.f, m, 0.05, 0.0);
        s.step();
        emergency |= animal(&s.f, m).emergency;
        if s.from(m, k) <= 1.5 {
            out_at = Some(t);
            break;
        }
    }
    assert!(emergency, "fixture: her emergency latch came on");
    assert!(out_at.is_some(), "in her emergency she goes out to the meal (ends {:.2} m from it, {:.2} m from the den)", s.from(m, k), s.from_den(m));

    let mut home_at = None;
    let mut strayed = 0.0f64;
    for t in 0..ticks(30.0) {
        hungry_at(&mut s.f, m, 0.5, 0.0);
        s.step();
        let d = s.from_den(m);
        if home_at.is_none() && d <= DEN_R {
            home_at = Some(t);
        }
        if home_at.is_some() {
            strayed = strayed.max(d);
        }
    }
    assert!(!animal(&s.f, m).emergency, "fixture: her emergency cleared");
    let home_at = home_at.unwrap_or_else(|| panic!("out of her emergency, still hungry, she comes home (ends {:.2} m out)", s.from_den(m)));
    assert!(home_at as f64 * DT <= 20.0, "she is home within 20 s ({} s)", home_at as f64 * DT);
    assert!(strayed <= DEN_R, "home again, she stays ({strayed:.2} m)");
}

// ------------------------------------------------------------------ 2. REACH

/// **Requirement 2.** `pup_feast_m` 4 m; a carcass 3 m east of the den (beyond the 1 m den radius,
/// inside the ring). The mother holds the den for her hungry pup well under the travel age (the
/// pup founded first, on its own rules); she is hungry at 0.4 of her reserve. For the first 15 s
/// her stomach is held a tenth of its room under the full line (`full_tolerance`), latch on (so
/// she keeps feeding while her pup comes), then she is left to eat her fill. She goes to the carcass and eats there; once full (latch
/// off) she is within the den radius within 15 s, never farther from the den than when she
/// filled (+0.5 m: straight home). The pup comes to the carcass (within 1.5 m) while she feeds
/// there, and in the whole 105 s never goes farther from the den than the 4 m ring (+0.3 m).
#[test]
fn bonds_indep5_a_holding_mother_eats_at_a_meal_in_her_pups_ring_and_the_pup_comes_with_her() {
    const FEAST_M: f64 = 4.0;
    let mut s = Scene::new(den_config(FEAST_M), 5530);
    let (m, p) = mother_and_pup(&mut s, YOUNG_AGE_S, true);
    let (site, k) = east_of_den(3.0);
    lay(&mut s, site);
    assert!(gap(&s.w, den_centre(), k) > DEN_R + 1.0 && gap(&s.w, den_centre(), k) < FEAST_M, "fixture: the meal is in the ring, beyond the den");
    hungry_at(&mut s.f, m, 0.4, 0.0);
    assert!(crate::pack::holds_den(&s.f, &animal(&s.f, m)), "fixture: she holds the den");
    let full_line = s.f.config.founder(VH).gut.full_tolerance;
    let held_at = (full_line - 0.1).max(0.3) * stomach_k(&s.f, m);
    let (mut m_near, mut p_near, mut p_far) = (f64::INFINITY, f64::INFINITY, 0.0f64);
    let mut ate_there = false;
    for _ in 0..ticks(15.0) {
        meal(&mut s.f, m, held_at);
        s.f.body_mut(m).eating = true;
        s.step();
        ate_there |= s.from_den(m) > DEN_R && stomach(&s.f, m) > held_at;
        m_near = m_near.min(s.from(m, k));
        p_near = p_near.min(s.from(p, k));
        p_far = p_far.max(s.from_den(p));
    }
    let mut filled: Option<(usize, f64)> = None;
    let mut home_at = None;
    let mut after = 0.0f64;
    for t in 0..ticks(90.0) {
        s.step();
        m_near = m_near.min(s.from(m, k));
        p_near = p_near.min(s.from(p, k));
        p_far = p_far.max(s.from_den(p));
        let d = s.from_den(m);
        if filled.is_none() && !animal(&s.f, m).eating {
            filled = Some((t, d));
        }
        if filled.is_some() {
            after = after.max(d);
            if home_at.is_none() && d <= DEN_R {
                home_at = Some(t);
            }
        }
    }
    assert!(m_near <= 1.5 && ate_there, "she goes to the meal in the ring and eats there (nearest {m_near:.2} m, ate {ate_there})");
    assert!(p_near <= 1.5, "her young pup comes to her at the carcass (nearest {p_near:.2} m)");
    assert!(p_far <= FEAST_M + 0.3, "the pup never goes beyond the ring ({p_far:.2} m from the den)");
    let (t_full, d_full) = filled.unwrap_or_else(|| panic!("she eats her fill (latch still on; stomach {} of {})", stomach(&s.f, m), stomach_k(&s.f, m)));
    let home_at = home_at.unwrap_or_else(|| panic!("fed, she comes home (ends {:.2} m out)", s.from_den(m)));
    assert!((home_at - t_full) as f64 * DT <= 15.0, "home within 15 s of filling ({} s)", (home_at - t_full) as f64 * DT);
    assert!(after <= d_full + 0.5, "straight home: never farther than when she filled ({after:.2} vs {d_full:.2} m)");
}

// ------------------------------------------------------------------ 3. FEED ORDER

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mother {
    /// A mother of the dependent pup under the travel age.
    Nursing,
    /// A carrier (an open gestation), the pup another's.
    Carrier,
}

#[derive(Clone, Copy, Debug)]
struct OrderCase {
    kind: Mother,
    pup_begs: bool,
    /// The mother's reserve as a fraction of her cap (the giver is at 0.6).
    mother_reserve: f64,
    mother_sated: bool,
}

/// One provisioning pass at a den on the 12 m plain, every body standing still within 0.3 m of
/// the den centre (den radius 1 m): giver G (reserve 0.6, half a stomach of carrion, latch off);
/// mother M (`case`: nursing pup P, or carrying with P another's); P (body 0.3, under the travel
/// age; begging: stomach empty, latch on; else half full, latch off); W, wounded and lying up,
/// hungry, reserve 0.05 (the leanest of all). G holds M and W as packmates. The reserve fallback
/// is barred for everyone (its floor 0.99) and the regurgitation floor is 0.2, so only G's meal
/// moves and every stomach gain is G's gift; G's ration is a tenth of the smallest stomach room,
/// so the first in the order takes all of it. Returns the stomach gains of (P, M, W) and G's loss.
fn order_case(case: OrderCase) -> ([f64; 3], f64) {
    let w = clock_off(9101);
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = Activity::Always;
    {
        let pk = c.founders[VH.index()].pack.as_mut().expect("pack");
        pk.den_radius_m = DEN_R;
        pk.provision_reserve_fraction = 0.99;
        pk.regurgitate_reserve_fraction = 0.2;
        pk.provision_efficiency = 0.6;
        pk.provision_scramble = false;
        pk.provision_rate_per_s = 1.0;
        pk.independence_age_s = INDEPENDENCE_S;
        pk.pup_travel_age_fraction = TRAVEL;
        pk.whelp_at_den = true;
        pk.tactics.feed_carrier = true;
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
    let grown = |f: &mut Fauna, at: (f64, f64)| {
        let id = introduce(f, &w, VH, FULL);
        put(f, id, at, EAST);
        drive(f, id, 0.0, false);
        set_den(f, id, Some(den));
        id
    };
    let g = grown(&mut f, (cx, cz));
    let m = grown(&mut f, (cx + 0.3, cz));
    let wd = grown(&mut f, (cx, cz + 0.3));
    let p = introduce(&mut f, &w, VH, StartingStores { body: 0.3, reserve: 0.5 });
    put(&mut f, p, (cx - 0.3, cz), EAST);
    drive(&mut f, p, 0.0, false);
    match case.kind {
        Mother::Nursing => make_dependent(&mut f, p, m),
        Mother::Carrier => {
            f.lane(|lx| {
                let i = lx.animals.binary_search_by_key(&p, |a| a.id).expect("a body");
                lx.animals[i].mother = Some(ABSENT);
            });
            set_den(&mut f, p, Some(den));
            f.body_mut(m).reproduction.escrow = Some(crate::Escrow { young: 2, ..Default::default() });
        }
    }
    tie(&mut f, g, m, BondKind::Companion);
    tie(&mut f, g, wd, BondKind::Companion);
    // The giver: fed, its reserve over the regurgitation floor.
    let (kg, cg) = (stomach_k(&f, g), cap(&f, g));
    meal(&mut f, g, 0.5 * kg);
    f.body_mut(g).eating = false;
    f.body_mut(g).reserve = 0.6 * cg;
    // The mother.
    let cm = cap(&f, m);
    if case.mother_sated {
        let km = stomach_k(&f, m);
        meal(&mut f, m, km);
        f.body_mut(m).eating = false;
    } else {
        meal(&mut f, m, 0.0);
        f.body_mut(m).eating = true;
    }
    f.body_mut(m).reserve = case.mother_reserve * cm;
    // The wounded, lying up.
    let cw = cap(&f, wd);
    meal(&mut f, wd, 0.0);
    {
        let mut b = f.body_mut(wd);
        b.eating = true;
        b.reserve = 0.05 * cw;
        b.wound = 0.5;
    }
    f.side_mut(|s| {
        s.lying_up.insert(wd, crate::side::On);
    });
    // The pup.
    let kp = stomach_k(&f, p);
    meal(&mut f, p, if case.pup_begs { 0.0 } else { 0.5 * kp });
    f.body_mut(p).eating = case.pup_begs;
    // Fixture checks.
    assert!(crate::social::dependent(&f.config, &animal(&f, p)), "fixture: a dependent pup");
    assert_eq!(crate::pack::nursing(&f, &animal(&f, m)), case.kind == Mother::Nursing, "fixture: nursing as the case says");
    assert!(crate::pack::packmate(&f, g, m) && crate::pack::packmate(&f, g, wd), "fixture: G holds M and W as packmates");
    assert!(!crate::pack::hungry(&f.config, &animal(&f, g)), "fixture: the giver is fed");
    assert_eq!(crate::pack::hungry(&f.config, &animal(&f, m)), !case.mother_sated, "fixture: the mother's hunger");
    // The ration: a tenth of the smallest room among those that may take.
    let room = |f: &Fauna, id: u64| stomach_k(f, id) - stomach(f, id);
    let amount = 0.1 * [room(&f, p), room(&f, wd), if case.mother_sated { f64::INFINITY } else { room(&f, m) }].into_iter().fold(f64::INFINITY, f64::min);
    let gb = animal(&f, g).body;
    f.config_mut().founders[VH.index()].pack.as_mut().unwrap().provision_rate_per_s = amount / (gb * DT);
    let before = [stomach(&f, p), stomach(&f, m), stomach(&f, wd)];
    let g0 = stomach(&f, g);
    f.lane(|lx| crate::pack::provision(lx, &w.view()));
    let after = [stomach(&f, p), stomach(&f, m), stomach(&f, wd)];
    let gains = [after[0] - before[0], after[1] - before[1], after[2] - before[2]];
    let lost = g0 - stomach(&f, g);
    assert!((lost - amount).abs() <= 1e-9 * amount.max(1e-12), "fixture: the giver gives exactly its ration ({lost} of {amount}; {case:?})");
    (gains, lost)
}

/// **Requirement 3.** One pass, the ration fitting the first in the order; who gains:
/// - the pup begging, beside a leaner hungry nursing mother and a still leaner wounded: the pup;
/// - the pup sated: the nursing mother (0.2), though the wounded is leaner (0.05) — rank before
///   leanness; and likewise a carrier in her place;
/// - the mother not leaner than the giver (0.6 = 0.6): the wounded;
/// - the mother sated (a full stomach, latch off; reserve 0.1, under the giver's): the wounded.
///
/// Each time the one fed takes the whole ration and the others nothing.
#[test]
fn bonds_indep5_a_fed_giver_feeds_pups_then_a_leaner_mother_then_the_wounded() {
    let cases = [
        (OrderCase { kind: Mother::Nursing, pup_begs: true, mother_reserve: 0.2, mother_sated: false }, 0, "the begging pup"),
        (OrderCase { kind: Mother::Nursing, pup_begs: false, mother_reserve: 0.2, mother_sated: false }, 1, "the leaner nursing mother"),
        (OrderCase { kind: Mother::Carrier, pup_begs: false, mother_reserve: 0.2, mother_sated: false }, 1, "the leaner carrier"),
        (OrderCase { kind: Mother::Nursing, pup_begs: false, mother_reserve: 0.6, mother_sated: false }, 2, "the wounded (the mother not leaner)"),
        (OrderCase { kind: Mother::Nursing, pup_begs: false, mother_reserve: 0.1, mother_sated: true }, 2, "the wounded (the mother sated)"),
    ];
    let names = ["pup", "mother", "wounded"];
    for (case, fed, what) in cases {
        let (gains, lost) = order_case(case);
        for (j, &g) in gains.iter().enumerate() {
            if j == fed {
                assert!((g - lost).abs() <= 1e-9 * lost, "{what}: the {} takes the whole ration ({g} of {lost}; {case:?})", names[j]);
            } else {
                assert_eq!(g, 0.0, "{what}: the {} gets nothing ({case:?}; gains {gains:?})", names[j]);
            }
        }
    }
}

// ------------------------------------------------------------------ 4. MEETINGS (12 m plain)

const LANE_Z: f64 = 1.625;

/// The meeting knobs: meetings from 3 m, a 2 s display, a 3 m chase at walking pace, touch within
/// 2.5 m, den radius 1 m; the den and young off; each grown hound weighs 1 (`resolve_ally`), an old
/// one nothing more unless a case says (`resolve_old` 0), old from 2 × the 1000 s independence age
/// with arrivals read at age 0 (`founder_age_min` 0); a hound under 0.3 of the adult length looks
/// young; a wound of 0.5 halves resolve; ties as the meeting tests set them.
fn meet_config(edit: impl FnOnce(&mut crate::Pack)) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = Activity::Always;
    let mut pk = c.founders[VH.index()].pack.expect("the Veilhound has a pack table");
    let mut so = c.founders[VH.index()].social.expect("the Veilhound has a social table");
    {
        let t = &mut pk.tactics;
        t.meet_m = 3.0;
        t.display_s = 2.0;
        t.chase_max_m = 3.0;
        t.chase_speed = 0.0;
        t.yield_ratio = 0.5;
        t.resolve_den = 0.0;
        t.resolve_young = 0.0;
        t.resolve_ally = 1.0;
        t.resolve_old = 0.0;
        t.old_age = 2.0;
        t.resolve_wound_half = 0.5;
        t.rival_factor = 0.5;
        t.young_length_fraction = 0.3;
    }
    pk.den_radius_m = DEN_R;
    pk.close_in_m = 2.5;
    pk.independence_age_s = INDEPENDENCE_S;
    pk.founder_age_min = 0.0;
    so.familiar_level = 0.25;
    so.group_level = 0.5;
    so.bond_drop = 0.05;
    so.familiar_after_days = 5.0;
    so.bond_near_m = 4.0;
    edit(&mut pk);
    c.founders[VH.index()].pack = Some(pk);
    c.founders[VH.index()].social = Some(so);
    c
}

fn fauna(c: FaunaConfig) -> Fauna {
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    f
}

/// A grown hound of structure `body` (fraction of the adult's), no den, no bonds, on its own rules,
/// at `(x, LANE_Z)` facing `heading`.
fn hound(f: &mut Fauna, w: &World, body: f64, x: f64, heading: f64) -> u64 {
    let id = introduce(f, w, VH, StartingStores { body, reserve: 1.0 });
    own_heuristic(f, id);
    put(f, id, (x, LANE_Z), heading);
    id
}

fn length(f: &Fauna, id: u64) -> f64 {
    crate::body_of(f.config(), &animal(f, id)).expect("a body").length_m
}

/// Steps 1.5 s (under the 2 s display: nothing but displays and yields decide it); whether A and B
/// yielded.
fn yields(f: &mut Fauna, w: &World, a: u64, b: u64) -> (bool, bool) {
    let mut flora = Flora::new(FloraConfig::default());
    let (mut ya, mut yb) = (false, false);
    let mut met = false;
    for _ in 0..30 {
        f.step_with(w, &mut flora, 1);
        ya |= meet(f, a).phase == MeetPhase::Yield;
        yb |= meet(f, b).phase == MeetPhase::Yield;
        met |= meet(f, a).rival == Some(b) || meet(f, b).rival == Some(a);
    }
    assert!(met, "fixture: A and B met");
    (ya, yb)
}

/// A at 5.125 m facing east, B 2 m east facing it, equal in size, B a young adult (age 0), A `old`
/// (aged a tick past 2 × 1000 s) or 10 s short of it; `resolve_old` 1; yields under `ratio` × the
/// other side.
fn old_case(seed: u64, ratio: f64, a_old: bool) -> (bool, bool) {
    let w = clock_off(seed);
    let mut f = fauna(meet_config(|p| {
        p.tactics.yield_ratio = ratio;
        p.tactics.resolve_old = 1.0;
    }));
    let a = hound(&mut f, &w, 1.0, 5.125, EAST);
    let b = hound(&mut f, &w, 1.0, 7.125, WEST);
    let old_s = 2.0 * INDEPENDENCE_S;
    f.body_mut(a).age_ticks = if a_old { (old_s / DT).ceil() as u64 + 1 } else { ((old_s - 10.0) / DT) as u64 };
    f.body_mut(b).age_ticks = 0;
    yields(&mut f, &w, a, b)
}

/// **Requirement 4, an old hound counts more on both sides** (`resolve_old` 1 over `resolve_ally`
/// 1). Yielding under 1.5 × the other side: old A reads 2 against B's 1.5 and holds; not yet old,
/// it reads 1 < 1.5 and yields — its own age is its resolve. Yielding under 0.75: B, young,
/// reads 1 against old A's 0.75 × 2 = 1.5 and yields; against A 10 s short of old (0.75 × 1) it
/// holds, and so does A — an old opponent weighs more.
#[test]
fn bonds_indep5_an_old_hound_counts_more_on_its_own_side_and_the_others() {
    assert_eq!(old_case(5601, 1.5, true), (false, true), "ratio 1.5: old A holds, B yields");
    assert!(old_case(5602, 1.5, false).0, "ratio 1.5: A not yet old yields");
    assert!(old_case(5603, 0.75, true).1, "ratio 0.75: B yields to old A");
    assert_eq!(old_case(5604, 0.75, false), (false, false), "ratio 0.75: A not yet old, both hold");
}

/// A at 5.125 m facing east (structure `a_body`), B 2 m east facing it (full size); with `mate`,
/// a full-size packmate of A's standing ahead of it and to its side (in its sight). Yields under
/// `ratio(r)`, `r` = B's length over A's. Returns (A yielded, B yielded, r).
fn size_case(seed: u64, a_body: f64, mate: bool, ratio: impl Fn(f64) -> f64) -> (bool, bool, f64) {
    let w = clock_off(seed);
    let mut f = fauna(meet_config(|_| {}));
    let a = hound(&mut f, &w, a_body, 5.125, EAST);
    let b = hound(&mut f, &w, 1.0, 7.125, WEST);
    if mate {
        let c = hound(&mut f, &w, 1.0, 5.625, WEST);
        put(&mut f, c, (5.625, 2.5), WEST);
        drive(&mut f, c, 0.0, false);
        tie(&mut f, a, c, BondKind::Companion);
        assert!(crate::pack::packmate(&f, a, c), "fixture: a packmate");
    }
    let r = length(&f, b) / length(&f, a);
    let y = ratio(r);
    f.config_mut().founders[VH.index()].pack.as_mut().unwrap().tactics.yield_ratio = y;
    let (ya, yb) = yields(&mut f, &w, a, b);
    (ya, yb, r)
}

/// **Requirement 4, size counts on both sides** (each grown hound `resolve_ally` 1 × its length
/// over the hound's own; the hound itself 1). A at 0.4 of the adult's structure is `r` ≈ 1.36
/// times shorter than B. With the yield ratio halfway between 1/r and 1: A reads 1 against B's r
/// and yields, B reads 1 against A's 1/r and holds; two full-size hounds both hold (1 against 1).
/// With a full-size packmate beside small A and the ratio halfway between 2/r and (1 + r)/r: A
/// reads 1 + r against B's r and holds (counting the packmate as 1 it would read 2 and yield).
#[test]
fn bonds_indep5_size_counts_for_the_opponent_and_for_a_packmate() {
    let between_opp = |r: f64| 0.5 * (1.0 / r + 1.0);
    let (ya, yb, r) = size_case(5611, 0.4, false, between_opp);
    assert!(r >= 1.2, "fixture: B is clearly longer than A (r {r})");
    assert!(ya && !yb, "small A yields to big B, B holds (r {r}: A {ya}, B {yb})");
    let (ya, yb, r1) = size_case(5612, 1.0, false, |_| between_opp(r));
    assert!((r1 - 1.0).abs() < 1e-9, "fixture: equal sizes");
    assert!(!ya && !yb, "equal sizes at the same ratio: both hold (A {ya}, B {yb})");
    let between_mate = |r: f64| 0.5 * (2.0 / r + (1.0 + r) / r);
    let (ya, _, r) = size_case(5613, 0.4, true, between_mate);
    assert!(!ya, "a big packmate counts by its length: small A holds (r {r}, ratio {})", between_mate(r));
}

/// **Requirement 4, a feeding hound strikes a rival across a carcass.** Two grown hounds of
/// different packs, held hungry (empty stomach, latch on, half reserve) every tick, 1.2 m apart
/// facing each other with a fresh carcass on the ground halfway between them; each reads itself 1
/// against the other's 1 × 0.5, so neither yields and, in touch (2.5 m), they come to a fight after
/// the 2 s display. Within 20 s a strike lands (a hit booked, a hound wounded) while the carcass
/// still lies there.
#[test]
fn bonds_indep5_hounds_at_a_carcass_strike_each_other_across_it() {
    let w = clock_off(5621);
    let mut f = fauna(meet_config(|_| {}));
    let a = hound(&mut f, &w, 1.0, 5.525, EAST);
    let b = hound(&mut f, &w, 1.0, 6.725, WEST);
    let c = f.lay_remains(Site { x: (6.125 / VOXEL_M) as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M) as u32 }, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a carcass");
    let mut flora = Flora::new(FloraConfig::default());
    let mut fought = false;
    let mut hit_with_carcass = false;
    let h0 = f.ledger.hits_by_founder[VH.index()];
    for _ in 0..ticks(20.0) {
        hungry_at(&mut f, a, 0.5, 0.0);
        hungry_at(&mut f, b, 0.5, 0.0);
        f.step_with(&w, &mut flora, 1);
        fought |= [a, b].into_iter().any(|id| meet(&f, id).phase == MeetPhase::Fight);
        let lies = f.view().remains.iter().any(|r| r.id == c);
        if lies && f.ledger.hits_by_founder[VH.index()] > h0 && (wound(&f, a) > 0.0 || wound(&f, b) > 0.0) {
            hit_with_carcass = true;
            break;
        }
    }
    assert!(fought, "fixture: the two came to a fight");
    assert!(
        hit_with_carcass,
        "a strike lands across the carcass (hits {}, wounds {} and {}; strikes begun {}, withheld over a carcass {}, fights {})",
        f.ledger.hits_by_founder[VH.index()] - h0,
        wound(&f, a),
        wound(&f, b),
        f.ledger.strikes_by_founder[VH.index()],
        f.ledger.hunt_strikes_withheld,
        f.ledger.meeting_fights
    );
}

/// TEMPORARY PROBE (BONDS-INDEP5-FIX; remove once read): the carcass scene above traced, against
/// the same scene with no carcass and with the hounds sated. Prints, on every change and every
/// second: each hound's meeting phase, rival, the gap, strike phase, held actions, state,
/// hunt commitment, and the ledger's fights, strikes begun, strikes withheld over a carcass and
/// hits. Asserts nothing.
#[test]
fn bonds_indep5_probe_carcass_scene() {
    for (name, carcass, hungry) in [("carcass hungry", true, true), ("no carcass hungry", false, true), ("carcass sated", true, false)] {
        let w = clock_off(5621);
        let mut f = fauna(meet_config(|_| {}));
        let a = hound(&mut f, &w, 1.0, 5.525, EAST);
        let b = hound(&mut f, &w, 1.0, 6.725, WEST);
        let c = carcass.then(|| f.lay_remains(Site { x: (6.125 / VOXEL_M) as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M) as u32 }, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a carcass"));
        let mut flora = Flora::new(FloraConfig::default());
        let mut last = String::new();
        eprintln!("PROBE {name}: a {a} b {b} carcass {c:?}");
        for k in 0..ticks(20.0) {
            if hungry {
                hungry_at(&mut f, a, 0.5, 0.0);
                hungry_at(&mut f, b, 0.5, 0.0);
            } else {
                sate(&mut f, a);
                sate(&mut f, b);
            }
            f.step_with(&w, &mut flora, 1);
            let one = |id: u64| {
                let Some(x) = f.view().animal(id).copied() else { return format!("{id} gone") };
                let m = meet(&f, id);
                let h = f.side().hounds.get(&id).map(|h| (h.committed, h.target));
                let held = x.founder_state.held;
                format!(
                    "{id}: {:?} rival {:?} fought {} chased {} away {} | strike {:?} held f{:.2} t{:.2} e{:.1} {:?} eat {} hunt {:?} wound {:.3} head {:.2}",
                    m.phase,
                    m.rival,
                    m.fought,
                    m.chased,
                    m.away,
                    x.strike.map(|s| (s.phase, s.prey)),
                    held.forward,
                    held.turn,
                    held.feed,
                    x.state,
                    x.eating,
                    h,
                    x.wound,
                    x.pose.heading_rad
                )
            };
            let lies = c.is_some_and(|c| f.view().remains.iter().any(|r| r.id == c));
            let l = &f.ledger;
            let now = format!(
                "gap {:.2} lies {lies} | {} | {} | fights {} strikes {} withheld {} hits {}",
                if alive(&f, a) && alive(&f, b) { gap(&w, pos(&f, a), pos(&f, b)) } else { f64::NAN },
                one(a),
                one(b),
                l.meeting_fights,
                l.strikes_by_founder[VH.index()],
                l.hunt_strikes_withheld,
                l.hits_by_founder[VH.index()]
            );
            let key = {
                let part = |id: u64| f.view().animal(id).copied().map(|x| (meet(&f, id).phase, x.strike.map(|s| s.phase), x.state, x.eating, x.founder_state.held.feed > 0.0));
                format!("{lies} {:?} {:?} {} {} {} {}", part(a), part(b), l.meeting_fights, l.strikes_by_founder[VH.index()], l.hunt_strikes_withheld, l.hits_by_founder[VH.index()])
            };
            if key != last || k % 20 == 0 {
                eprintln!("PROBE {name} t{k}: {now}");
                last = key;
            }
        }
    }
}

// ------------------------------------------------------------------ 5. CHASE (40 m plain)

#[derive(Debug, Default)]
struct ChaseSeen {
    meet_since: Option<u64>,
    yield_at: Option<u64>,
    chase_at: Option<u64>,
    resident_yielded: bool,
    peak_m_per_s: f64,
    chase_ticks: u32,
    /// A wound the stranger took while the resident's meeting stood at the chase or at a fight
    /// reached through the chase.
    caught: Option<(u64, MeetPhase, f64)>,
    stranger_wound: f64,
    stranger_alive: bool,
    /// The nearest the resident came to the stranger after the stranger yielded, and the gap
    /// between them at the end of the watch (m).
    least_gap_after_yield: f64,
    end_gap: f64,
}

/// An OLD resident (aged a tick past `old_age` 2 × the 1000 s independence age, `resolve_old`
/// 1; its den where it stands) and a young lone stranger (age 0, no den) 4.5 m east facing it,
/// both full size and sated, on the 40 m plain; meetings from 5 m, a 10 s display, the chase up
/// to 8 m at `speed`, touch 2.5 m; yields under 0.8 × the other side. By requirement 4 the den
/// counts on its own side's resolve only, never in the other's reading of it; age counts on
/// both. So the stranger reads itself 1 against the old resident's 1 + 1 = 2 and yields at once
/// (1 < 0.8 × 2 = 1.6); the resident reads den 1 + itself 2 = 3 at its den, 2 chasing away from
/// it, against the stranger's 1, and holds (≥ 0.8). Senses all round to 12 m when `all_round`,
/// else the Veilhound's own. Watched `secs`.
fn chase_watch(seed: u64, speed: f64, all_round: bool, secs: f64) -> (ChaseSeen, f64, f64) {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = Activity::Always;
    if all_round {
        let s = &mut c.founders[VH.index()].senses;
        s.sight_m = 12.0;
        s.sight_night_m = 12.0;
        s.sight_still_fraction = 1.0;
        s.sight_half_angle_deg = 180.0;
    }
    {
        let pk = c.founders[VH.index()].pack.as_mut().expect("pack");
        let t = &mut pk.tactics;
        t.meet_m = 5.0;
        t.display_s = 10.0;
        t.chase_max_m = 8.0;
        t.chase_speed = speed;
        t.yield_ratio = 0.8;
        t.resolve_den = 1.0;
        t.resolve_young = 0.0;
        t.resolve_ally = 1.0;
        t.resolve_old = 1.0;
        t.old_age = 2.0;
        t.resolve_wound_half = 0.5;
        t.rival_factor = 0.5;
        t.young_length_fraction = 0.3;
        pk.den_radius_m = DEN_R;
        pk.close_in_m = 2.5;
        pk.independence_age_s = INDEPENDENCE_S;
        pk.founder_age_min = 0.0;
    }
    let mut s = Scene::new(c, seed);
    let res = s.f.found_group(&s.w, DEN, VH, FULL, EAST, 1)[0];
    own_heuristic(&mut s.f, res);
    let (cx, cz) = den_centre();
    put(&mut s.f, res, (cx, cz), EAST);
    sate(&mut s.f, res);
    {
        let mut r = s.f.body_mut(res);
        r.age_ticks = (2.0 * INDEPENDENCE_S / DT).ceil() as u64 + 1;
        // No old-age departure inside the watch: the age is set only for its resolve.
        r.lifespan_ticks = 0;
    }
    let st = introduce(&mut s.f, &s.w, VH, FULL);
    own_heuristic(&mut s.f, st);
    put(&mut s.f, st, (cx + 4.5, cz), WEST);
    sate(&mut s.f, st);
    s.f.body_mut(st).age_ticks = 0;
    assert_eq!(s.f.den_of(st), None, "fixture: the stranger has no den");
    let mut seen = ChaseSeen { least_gap_after_yield: f64::INFINITY, ..ChaseSeen::default() };
    let cruise = s.f.config().manifest(VH).cruise_m_per_s;
    let sprint = crate::gait::sprint_forward(s.f.config(), VH);
    let mut prev: Option<(MeetPhase, (f64, f64))> = None;
    let mut w_prev = 0.0;
    for _ in 0..ticks(secs) {
        s.step();
        let (mr, ms) = (meet(&s.f, res), meet(&s.f, st));
        if seen.meet_since.is_none() && mr.rival == Some(st) && mr.phase != MeetPhase::None {
            seen.meet_since = Some(mr.since);
        }
        if seen.yield_at.is_none() && ms.phase == MeetPhase::Yield {
            seen.yield_at = Some(s.f.tick);
        }
        seen.resident_yielded |= mr.phase == MeetPhase::Yield;
        if mr.phase == MeetPhase::Chase {
            seen.chase_ticks += 1;
            seen.chase_at.get_or_insert(s.f.tick);
        }
        let here = pos(&s.f, res);
        if let Some((MeetPhase::Chase, there)) = prev {
            if mr.phase == MeetPhase::Chase {
                seen.peak_m_per_s = seen.peak_m_per_s.max(gap(&s.w, there, here) / DT);
            }
        }
        prev = Some((mr.phase, here));
        let wn = wound(&s.f, st);
        if wn.is_finite() && wn > w_prev && seen.caught.is_none() && mr.chased && matches!(mr.phase, MeetPhase::Chase | MeetPhase::Fight) {
            seen.caught = Some((s.f.tick, mr.phase, gap(&s.w, pos(&s.f, res), pos(&s.f, st))));
        }
        if wn.is_finite() {
            w_prev = wn;
        }
        if seen.yield_at.is_some() && alive(&s.f, st) {
            seen.least_gap_after_yield = seen.least_gap_after_yield.min(gap(&s.w, pos(&s.f, res), pos(&s.f, st)));
        }
    }
    seen.stranger_alive = alive(&s.f, st);
    seen.stranger_wound = wound(&s.f, st);
    if seen.stranger_alive {
        seen.end_gap = gap(&s.w, pos(&s.f, res), pos(&s.f, st));
    }
    eprintln!("chase_watch seed {seed} speed {speed} all_round {all_round} {secs} s: {seen:?}");
    (seen, cruise, sprint)
}

/// **Requirement 5, the chase starts at the break-off and runs at the knob's pace.** At
/// `chase_speed` 0 and 1, all-round senses: the stranger yields and the resident never does; the
/// resident's chase begins within 5 s of its meeting (half the 10 s display: it begins when it sees
/// the stranger turn away, not when the display has run). At 0 it chases at its walk: no tick of
/// the chase faster than its cruise (+15 %). At 1 its fastest chase tick is faster than the
/// walk-paced chase's by at least 40 % of the gap from cruise to sprint.
#[test]
fn bonds_indep5_the_chase_starts_at_the_break_off_at_the_knobs_pace() {
    let mut peaks = [0.0; 2];
    let mut rates = [0.0; 2];
    for (k, speed) in [0.0, 1.0].into_iter().enumerate() {
        let (seen, c, sp) = chase_watch(5701, speed, true, 20.0);
        rates = [c, sp];
        assert!(seen.yield_at.is_some() && !seen.resident_yielded, "speed {speed}: fixture: the stranger yields, the resident holds ({seen:?})");
        let (since, at) = (seen.meet_since.expect("a meeting"), seen.chase_at.unwrap_or_else(|| panic!("speed {speed}: the resident chases ({seen:?})")));
        let into_s = at.saturating_sub(since) as f64 * DT;
        assert!(into_s < 5.0, "speed {speed}: the chase begins {into_s} s into the meeting, before half the 10 s display ({seen:?})");
        assert!(seen.chase_ticks >= 4, "speed {speed}: fixture: a chase of several ticks ({seen:?})");
        peaks[k] = seen.peak_m_per_s;
    }
    let [cruise, sprint] = rates;
    assert!(sprint >= 1.5, "fixture: the sprint is well above the walk ({sprint} x cruise)");
    assert!(peaks[0] <= 1.15 * cruise, "speed 0: the chase runs at the walk ({} m/s, cruise {cruise} m/s)", peaks[0]);
    assert!(peaks[1] >= peaks[0] + 0.4 * (sprint - 1.0) * cruise, "speed 1: the chase runs toward the sprint ({} vs {} m/s; cruise {cruise}, sprint x{sprint})", peaks[1], peaks[0]);
}

/// **Requirement 5, at walking pace an unhurt yielder gets away** ("The knob starts harmless";
/// "a hound breaking off is struck only when caught"; the fight does not run to a death). The
/// same scene at `chase_speed` 0, watched 40 s: the stranger is never wounded while the resident's
/// meeting stands at the chase or a fight reached through it, and is alive at the end. Two
/// sensings: all round (the yielder always sees its chaser and keeps its sprint), and the
/// Veilhound's own (turned away, it may lose sight of the chaser).
#[test]
fn bonds_indep5_at_walking_pace_an_unhurt_yielder_gets_away() {
    for (seed, all_round) in [(5711, true), (5712, false)] {
        let (seen, _, _) = chase_watch(seed, 0.0, all_round, 40.0);
        assert!(seen.yield_at.is_some() && seen.chase_at.is_some(), "all round {all_round}: fixture: a yield and a chase ({seen:?})");
        assert_eq!(seen.caught, None, "all round {all_round}: the walking chase never catches the unhurt yielder ({seen:?})");
        assert!(seen.stranger_alive, "all round {all_round}: the yielder lives ({seen:?})");
    }
}

// ------------------------------------------------------------------ 6. BORDER (40 m plain)

/// The border den: column 16, row 8 (centre x 4.125 m).
const BDEN: Site = Site { x: 16, y: SURFACE_Y, z: 8 };

/// Another pack's fresh marks (an absent marker's) over `[x0, x1)` of the plain, every row; mark
/// cells 1 m.
fn foreign_span(s: &mut Scene, x0: f64, x1: f64) {
    let mut x = x0 + 0.5;
    while x < x1 {
        let mut z = 0.5;
        while z < f64::from(D40) * VOXEL_M {
            let site = Site { x: (x / VOXEL_M) as u32, y: SURFACE_Y, z: (z / VOXEL_M) as u32 };
            mark(&mut s.f, &s.w.view(), site, ABSENT);
            z += 1.0;
        }
        x += 1.0;
    }
}

/// A hungry grown hound with its den at [`BDEN`], standing at x 16.125 m facing east (away from its
/// den), on the den knobs with 1 m mark cells; `foreign` lays another pack's fresh marks over that
/// span. Watched `secs`, held hungry (empty stomach, latch on) at `reserve` every tick. Its x on
/// every tick.
fn border_watch(reserve: f64, foreign: Option<(f64, f64)>, secs: f64) -> Vec<(f64, f64)> {
    let mut c = den_config(3.0);
    c.founders[VH.index()].social.as_mut().expect("social").mark_cell_m = 1.0;
    let mut s = Scene::new(c, 5801);
    let h = s.f.found_group(&s.w, BDEN, VH, FULL, EAST, 1)[0];
    own_heuristic(&mut s.f, h);
    put(&mut s.f, h, (16.125, 2.125), EAST);
    if let Some((x0, x1)) = foreign {
        foreign_span(&mut s, x0, x1);
    }
    let mut out = Vec::new();
    for _ in 0..ticks(secs) {
        hungry_at(&mut s.f, h, reserve, 0.0);
        s.step();
        assert!(!animal(&s.f, h).emergency, "fixture: never in its emergency");
        out.push(pos(&s.f, h));
    }
    out
}

fn in_span(x: f64, x0: f64, x1: f64) -> bool {
    let x = x.rem_euclid(f64::from(W40) * VOXEL_M);
    x >= x0 && x < x1
}

/// **Requirement 6, it gets off foreign ground and its patrol keeps off.** Another pack's fresh
/// marks over x 10-34 m; the hound at 16 m (6 m in), its den at 4 m on unmarked ground, hungry at
/// 0.5 of its reserve (it searches: under 0.6; minds borders: at or above 0.3). It is off the marks
/// within 1.5 × (6 m / its cruise) + 2 s, and for the rest of a 60 s patrol never more than 1 m
/// into them.
#[test]
fn bonds_indep5_a_searching_hound_gets_off_foreign_ground_and_patrols_off_it() {
    let (x0, x1) = (10.0, 34.0);
    let cruise = den_config(3.0).manifest(VH).cruise_m_per_s;
    let path = border_watch(0.5, Some((x0, x1)), 60.0);
    let off = path.iter().position(|p| !in_span(p.0, x0, x1)).unwrap_or_else(|| panic!("it gets off the foreign marks (ends at x {:.2})", path.last().unwrap().0));
    let limit = 1.5 * 6.0 / cruise + 2.0;
    assert!(off as f64 * DT <= limit, "off within {limit:.1} s ({} s)", off as f64 * DT);
    if let Some((k, p)) = path.iter().enumerate().skip(off).find(|(_, p)| in_span(p.0, x0 + 1.0, x1 - 1.0)) {
        panic!("its patrol went back onto the foreign marks: x {:.2} at {} s", p.0, k as f64 * DT);
    }
}

/// The largest gap between two paths, tick by tick, and how far the first strayed from its start.
fn paths_apart(p: &[(f64, f64)], q: &[(f64, f64)]) -> (f64, f64) {
    let apart = p.iter().zip(q).map(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1)).fold(0.0, f64::max);
    let moved = p.iter().map(|a| (a.0 - p[0].0).hypot(a.1 - p[0].1)).fold(0.0, f64::max);
    (apart, moved)
}

/// **Requirement 6, not turned back in real need, nor when its own den's ground is foreign.** The
/// same hound at 0.2 of its reserve (under the 0.3 crossing line) on the same foreign marks walks
/// tick for tick as its twin on unmarked ground (20 s; it does move); so does the hound at 0.5
/// whose den too lies under another pack's marks (the whole ring marked).
#[test]
fn bonds_indep5_in_real_need_or_with_a_foreign_den_the_marks_do_not_turn_it() {
    for (reserve, span, case) in [(0.2, (10.0, 34.0), "in real need"), (0.5, (0.0, 40.0), "its den on foreign ground")] {
        let marked = border_watch(reserve, Some(span), 20.0);
        let clean = border_watch(reserve, None, 20.0);
        let (apart, moved) = paths_apart(&marked, &clean);
        assert!(moved > 1.0, "{case}: fixture: the hound moves ({moved:.2} m)");
        assert!(apart <= 1e-9, "{case}: the marks change nothing about where it goes (paths {apart:.3} m apart)");
    }
}
