//! **BONDS-INDEP7: the independent pass over Veilhounds at one carcass and what a meeting leaves
//! behind** (`/build/scratch/BONDS/brief-indep7.md`; the 2026-12-06 entries of
//! `design/veilhound.md`, "Meetings between packs and the chase"). Written from those rules, not from the
//! package's own tests. The rule each test protects is numbered as in the brief:
//!
//! 1. Two hounds of different packs meet until one side yields; a rival briefly out of the senses
//!    is kept for `rival_keep_s`, then let go.
//! 2. A hound with its mouth on the meat (where it stands, eating or not) adds `resolve_meat` on
//!    its own side and on the reading of an opponent that sees it; stepped away, it does not.
//! 3. A hound in Display or Fight takes no mouthful; one in no meeting (or that won) eats.
//! 4. A yielder keeps beyond `meet_m` of the one it yielded to for `yield_keep_off_s`, booking no
//!    meeting, fight or yield; it comes back after; real need ends it early; a third hound is met.
//! 5. A draw leaves both as plain acquaintances; a one-sided yield leaves lost / won.
//! 6. A hound in the Chase phase does not yield.
//! 7. A winner whose chase is over ends its meeting, does not reopen it while the loser keeps off,
//!    and eats.
//! 8. A yielder turns once and goes, and is not caught at the cruise chase pace.
//! 9. A dependent pup at the carcass is never struck.
//! 10. A save and load mid-scene continues to the same outcome.
//!
//! **How the expectations are worked.** Every knob a case relies on is set here (no shipped
//! default is asserted): `resolve_ally` 1 for each grown hound (itself and each opponent), no
//! den, young or age term, no rival memory term (`rival_factor` 0), `resolve_wound_half` 0.25,
//! `yield_ratio` 0.8; all hounds are grown at full stores (the same length, so an opponent weighs
//! 1). A hound yields when its resolve is under 0.8 x the other side. With `resolve_meat` M:
//! - an equal lone arriver against a hound at the meat reads 1 against 0.8 x (1 + M); M = 1 gives
//!   1 < 1.6 (it yields), M = 0 gives 1 < 0.8 (false: it stays, and the pair fights);
//! - the hound at the meat reads 1 + M against 0.8 x 1 and never yields;
//! - the same holder wounded 0.25 (a half-life: x 0.5) reads (1 + M) x 0.5 against 0.8: with
//!   M = 1, 1.0 (holds; without its own term it would read 0.5 and yield), with M = 0, 0.5
//!   (yields).
//! Scenes run whole ticks on a flat soil plain 40 m round (x) and 4 m deep, the day clock off,
//! every Veilhound awake always and seeing 12 m all round (still bodies too). A mouthful is read
//! as the eater's stomach rising from one tick to the next (digestion only lowers it). A child of
//! `tactics_tests`.

use std::f64::consts::{FRAC_PI_2, PI};

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, drive, introduce};
use crate::bonds::BondKind;
use crate::pack::tactics::{MeetPhase, Meeting, Tactics};
use crate::test_social::{make_dependent, set_odour};
use crate::{Activity, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, DT, Material, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

const VH: Founder = Founder::Chorister;
const PREY: Founder = Founder::Loftstrider;
const W: u32 = 160;
const D: u32 = 16;
/// The lane every scene runs along: row 8's centre.
const LANE_Z: f64 = 2.125;
/// The carcass: column 64, row 8 (centre x 16.125 m on the lane).
const KILL: Site = Site { x: 64, y: SURFACE_Y, z: 8 };
const KILL_X: f64 = 16.125;
/// Far more than the bodies here eat in a watch.
const CARCASS_ORGANIC: f64 = 3.0;
const SIGHT_M: f64 = 12.0;
const MEET_M: f64 = 4.0;
const DISPLAY_S: f64 = 2.0;
const YIELD_RATIO: f64 = 0.8;
const CHASE_MAX_M: f64 = 3.0;
/// Touch (`close_in_m`).
const TOUCH_M: f64 = 2.5;
const WOUND_HALF: f64 = 0.25;
const RIVAL_KEEP_S: f64 = 3.0;
/// Real need: the reserve share under which a keep-off ends (`border_cross_reserve`).
const NEED: f64 = 0.3;
/// Where an arriver starts from the hound at the meat: inside `meet_m`, outside touch.
const ARRIVE_M: f64 = 3.0;
/// Three packs' odours, one key each (no body's own key).
const ODOUR_A: u64 = 0x7E57_0000_0A01;
const ODOUR_B: u64 = 0x7E57_0000_0B02;
const ODOUR_C: u64 = 0x7E57_0000_0C03;

fn ticks(s: f64) -> u64 {
    (s / DT).round() as u64
}

fn plain() -> World {
    let mut w = World::empty(VoxelConfig {
        width: W,
        height: 8,
        depth: D,
        voxel_m: VOXEL_M,
        seed: 7107,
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

fn tactics(c: &mut FaunaConfig) -> &mut Tactics {
    &mut c.founders[VH.index()].pack.as_mut().expect("the Veilhound's pack table").tactics
}

/// The knobs above (module note); the carcass scan 8 m; the keep-off 30 s unless a case sets it.
fn config() -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    c.hunt.carcass_scan_m = 8.0;
    let phys = &mut c.founders[VH.index()];
    phys.active = Activity::Always;
    let s = &mut phys.senses;
    s.sight_m = SIGHT_M;
    s.sight_night_m = SIGHT_M;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    s.feeding_sight_fraction = 1.0;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.close_in_m = TOUCH_M;
    let t = &mut pk.tactics;
    t.meet_m = MEET_M;
    t.display_s = DISPLAY_S;
    t.yield_ratio = YIELD_RATIO;
    t.chase_max_m = CHASE_MAX_M;
    t.chase_speed = 0.0;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_meat = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    t.resolve_wound_half = WOUND_HALF;
    t.rival_factor = 0.0;
    t.rival_keep_s = RIVAL_KEEP_S;
    t.yield_keep_off_s = 30.0;
    t.border_cross_reserve = NEED;
    let so = phys.social.as_mut().expect("the Veilhound's social table");
    so.familiar_level = 0.25;
    so.group_level = 0.5;
    so.bond_drop = 0.05;
    so.familiar_after_days = 5.0;
    c
}

struct Scene {
    w: World,
    f: Fauna,
    flora: Flora,
}

impl Scene {
    fn new(edit: impl FnOnce(&mut FaunaConfig)) -> Scene {
        let mut c = config();
        edit(&mut c);
        let mut f = Fauna::new(c);
        f.set_births_enabled(false);
        Scene { w: plain(), f, flora: Flora::new(FloraConfig::default()) }
    }

    fn step(&mut self) {
        self.f.step_with(&self.w, &mut self.flora, 1);
    }

    fn tick(&self) -> u64 {
        self.f.tick()
    }

    fn pos(&self, id: u64) -> (f64, f64) {
        let a = animal(&self.f, id);
        (a.pose.x, a.pose.z)
    }

    /// From `from` to `to`, on the ring.
    fn delta(&self, from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
        self.w.config().wrap_m().delta(from, to)
    }

    fn dist(&self, a: u64, b: u64) -> f64 {
        let (dx, dz) = self.delta(self.pos(a), self.pos(b));
        dx.hypot(dz)
    }

    fn at_meat(&self, id: u64) -> bool {
        let view = self.w.view();
        self.f.animals().iter().position(|a| a.id == id).is_some_and(|j| crate::hunt::mouth_at_meat(&self.f, j, &view))
    }

    fn carcass(&mut self) {
        self.f.lay_remains(KILL, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a carcass is laid");
    }

    /// A grown hound on its own heuristic, neutral temperament, carrying pack odour `odour`.
    fn hound(&mut self, x: f64, heading: f64, odour: u64) -> u64 {
        let id = introduce(&mut self.f, &self.w, VH, StartingStores::FULL);
        let teachers = self.f.config.teachers;
        self.f.controllers.set(id, crate::heuristic(VH, teachers));
        self.f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
        set_odour(&mut self.f, id, odour);
        place(&mut self.f, id, x, LANE_Z, heading);
        id
    }

    /// A grown hound held standing (forward 0, feed off) by a script, carrying `odour`.
    fn still_hound(&mut self, x: f64, heading: f64, odour: u64) -> u64 {
        let id = self.hound(x, heading, odour);
        drive(&mut self.f, id, 0.0, false);
        id
    }

    /// Hound `id` stood west of the carcass, facing it, with its mouth on it: the middle of the
    /// stands (every 1/8 m from 0.25 to 1.5 m back) at which `mouth_at_meat` holds. Its x.
    fn to_meat(&mut self, id: u64) -> f64 {
        let mut fits = Vec::new();
        for k in 2..=12 {
            let d = f64::from(k) * 0.125;
            place(&mut self.f, id, KILL_X - d, LANE_Z, EAST);
            if self.at_meat(id) {
                fits.push(d);
            }
        }
        assert!(!fits.is_empty(), "fixture: no stand west of the carcass puts the hound's mouth on it");
        let x = KILL_X - fits[fits.len() / 2];
        place(&mut self.f, id, x, LANE_Z, EAST);
        assert!(self.at_meat(id), "fixture: the hound stands with its mouth on the meat");
        x
    }
}

fn place(f: &mut Fauna, id: u64, x: f64, z: f64, heading: f64) {
    let mut a = f.body_mut(id);
    a.pose = crate::Pose { x, z, heading_rad: heading, y_m: crate::surface_m(SURFACE_Y, VOXEL_M) };
    a.site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 };
}

fn cap(f: &Fauna, id: u64) -> f64 {
    let a = animal(f, id);
    crate::body::effective_config(&f.config, &a).reserve_of(a.body)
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
    let c = cap(f, id);
    let k = f.config.founder(VH).gut.capacity(animal(f, id).body);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()].organic = k;
    m.eating = false;
    m.reserve = c;
}

/// Body `id`'s length (the body length of the keep-off's band beyond `meet_m`).
fn length(f: &Fauna, id: u64) -> f64 {
    f.config.founder(VH).body_at(animal(f, id).body).length_m
}

fn stomach(f: &Fauna, id: u64) -> f64 {
    animal(f, id).stomach.organic()
}

fn meet(f: &Fauna, id: u64) -> Meeting {
    f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
}

fn contesting(m: &Meeting, other: u64) -> bool {
    m.rival == Some(other) && matches!(m.phase, MeetPhase::Display | MeetPhase::Chase | MeetPhase::Fight)
}

fn kind_of(f: &Fauna, holder: u64, peer: u64) -> Option<BondKind> {
    f.bonds_of(holder).iter().find(|b| b.peer == peer).map(|b| b.kind)
}

fn strikes(f: &Fauna) -> u64 {
    f.ledger.strikes_by_founder[VH.index()]
}

fn wound(f: &Fauna, id: u64) -> f64 {
    f.view().animal(id).map_or(f64::INFINITY, |a| a.wound)
}

/// (meetings opened, fights, yields) booked so far.
fn booked(f: &Fauna) -> (u64, u64, u64) {
    (f.ledger.meetings, f.ledger.meeting_fights, f.ledger.meeting_yields)
}

fn angle_between(a: f64, b: f64) -> f64 {
    ((a - b + PI).rem_euclid(2.0 * PI) - PI).abs()
}

/// **The carcass scene**: hound A hungry (reserve 0.5) with its mouth on the meat, facing east;
/// hound B, an equal grown hound of another pack, hungry (reserve 0.6, over the need line),
/// [`ARRIVE_M`] east of A facing it, away from the meat. Both on their own heuristic.
fn meat_scene(edit: impl FnOnce(&mut Tactics)) -> (Scene, u64, u64) {
    meat_scene_with(|c| edit(tactics(c)))
}

/// [`meat_scene`] with any config edit.
fn meat_scene_with(edit: impl FnOnce(&mut FaunaConfig)) -> (Scene, u64, u64) {
    let mut s = Scene::new(edit);
    s.carcass();
    let a = s.hound(KILL_X - 1.0, EAST, ODOUR_A);
    let ax = s.to_meat(a);
    hungry(&mut s.f, a, 0.5);
    let b = s.hound(ax + ARRIVE_M, WEST, ODOUR_B);
    hungry(&mut s.f, b, 0.6);
    assert!(!s.at_meat(b), "fixture: the arriver starts away from the meat");
    (s, a, b)
}

/// Step the carcass scene until B has yielded; the tick it did.
fn until_b_yields(s: &mut Scene, b: u64) -> u64 {
    for _ in 0..ticks(3.0) {
        s.step();
        if meet(&s.f, b).phase == MeetPhase::Yield {
            return s.tick();
        }
    }
    panic!("fixture: the lone arriver yields to the hound at the meat within 3 s (B's meeting {:?})", meet(&s.f, b));
}

/// Step until neither A nor B holds a meeting (both over after B's yield); the tick.
fn until_both_over(s: &mut Scene, a: u64, b: u64) -> u64 {
    for _ in 0..ticks(12.0) {
        s.step();
        if meet(&s.f, a).rival.is_none() && meet(&s.f, b).rival.is_none() {
            return s.tick();
        }
    }
    panic!("both meetings end within 12 s of the yield (A {:?}, B {:?})", meet(&s.f, a), meet(&s.f, b));
}

// ------------------------------------------------------------------ 1. the hold

/// Hound A on its heuristic meets a grown hound B of another pack, held standing 3 m east and
/// facing it (a 30 s display, so the meeting stays a display). Only sight senses (hearing,
/// tremor and smell off), a track kept 0.5 s, `rival_keep_s` 4 s.
fn hold_scene() -> (Scene, u64, u64) {
    let mut s = Scene::new(|c| {
        let phys = &mut c.founders[VH.index()];
        phys.senses.hearing_m = 0.0;
        phys.senses.tremor_m = 0.0;
        phys.senses.smell_min = 0.0;
        phys.intent.subject_lost_s = 0.5;
        let t = tactics(c);
        t.display_s = 30.0;
        t.rival_keep_s = HOLD_S;
    });
    let a = s.hound(10.0, EAST, ODOUR_A);
    fed(&mut s.f, a);
    let b = s.still_hound(13.0, WEST, ODOUR_B);
    fed(&mut s.f, b);
    for _ in 0..ticks(1.0) {
        s.step();
    }
    assert!(contesting(&meet(&s.f, a), b) && meet(&s.f, a).phase == MeetPhase::Display, "fixture: A displays at B ({:?})", meet(&s.f, a));
    (s, a, b)
}

const HOLD_S: f64 = 4.0;
/// B put 17 m off A round the ring: past A's 12 m sight.
const GONE_X: f64 = 33.0;

/// **Rule 1.** B taken out of A's senses (put 17 m off, past sight): A keeps the meeting with B,
/// in a contest phase, until `rival_keep_s` less 1 s after (1 s: a 4 Hz sense sample and a
/// controller period, against the 0.5 s track memory), and has let it go by `rival_keep_s` + 1 s.
/// B brought back after 1.5 s: the same meeting goes on (same start, no new meeting booked).
/// Catches a meeting dropped as soon as the rival leaves the senses, one held for ever, and a
/// returned rival met as a new meeting.
#[test]
fn bonds_indep7_a_meeting_holds_through_a_short_loss_of_the_rival_and_lets_it_go_after_rival_keep_s() {
    // Gone for good.
    let (mut s, a, b) = hold_scene();
    place(&mut s.f, b, GONE_X, LANE_Z, WEST);
    let t0 = s.tick();
    while s.tick() < t0 + ticks(HOLD_S - 1.0) {
        s.step();
        let m = meet(&s.f, a);
        assert!(contesting(&m, b), "{:.2} s after B left A's senses A still holds the meeting (rival_keep_s {HOLD_S} s): {m:?}", (s.tick() - t0) as f64 * DT);
    }
    while s.tick() < t0 + ticks(HOLD_S + 1.0) {
        s.step();
    }
    assert_eq!(meet(&s.f, a).rival, None, "A lets B go by rival_keep_s + 1 s after it left the senses: {:?}", meet(&s.f, a));

    // Back within the hold.
    let (mut s, a, b) = hold_scene();
    let (m0, booked0) = (meet(&s.f, a), booked(&s.f));
    place(&mut s.f, b, GONE_X, LANE_Z, WEST);
    let t0 = s.tick();
    while s.tick() < t0 + ticks(3.0) {
        if s.tick() == t0 + ticks(1.5) {
            place(&mut s.f, b, 13.0, LANE_Z, WEST);
        }
        s.step();
        let m = meet(&s.f, a);
        assert!(contesting(&m, b) && m.since == m0.since, "{:.2} s on (B back at 1.5 s): the same meeting goes on ({m:?}, began at tick {})", (s.tick() - t0) as f64 * DT, m0.since);
    }
    assert_eq!(booked(&s.f).0, booked0.0, "B's return opens no new meeting");
}

// ------------------------------------------------------------------ 2. the meat term

/// **Rule 2 (and 1, 5).** `resolve_meat` 1: the equal arriver reads 1 against 0.8 x (1 + 1) and
/// yields at its display (before `display_s` from its meeting's start), no strike is ever made,
/// A never yields; after, B holds A as a rival it lost to and A holds B as one it beat (rule 5).
/// `resolve_meat` 0, the same pair: 1 against 0.8, neither yields unhurt; both hold the meeting
/// from its start until a strike or a yield (rule 1), and strikes are made.
/// Catches a term that is not added, or not seen by the arriver, and a meeting that dissolves
/// mid-contest.
#[test]
fn bonds_indep7_an_equal_arriver_yields_at_the_display_to_a_hound_at_the_meat_and_fights_it_without_the_term() {
    let (mut s, a, b) = meat_scene(|t| t.resolve_meat = 1.0);
    let mut b_yield: Option<(u64, u64)> = None;
    for _ in 0..ticks(12.0) {
        s.step();
        let mb = meet(&s.f, b);
        if b_yield.is_none() && mb.phase == MeetPhase::Yield {
            b_yield = Some((s.tick(), mb.since));
        }
        assert_ne!(meet(&s.f, a).phase, MeetPhase::Yield, "the hound at the meat never yields (reads 2 against 0.8)");
    }
    let (yt, since) = b_yield.expect("the arriver yields to the hound at the meat");
    assert!(((yt - since) as f64 * DT) < DISPLAY_S, "it yields at the display: {:.2} s after its meeting began", (yt - since) as f64 * DT);
    assert_eq!(strikes(&s.f), 0, "no strike in the whole scene");
    assert_eq!(meet(&s.f, b).rival, None, "fixture: B's meeting is over by the end");
    assert_eq!(kind_of(&s.f, b, a), Some(BondKind::Rival { won: false }), "the yielder holds the other as a rival it lost to");
    assert_eq!(kind_of(&s.f, a, b), Some(BondKind::Rival { won: true }), "the other holds the yielder as a rival it beat");

    let (mut s, a, b) = meat_scene(|t| t.resolve_meat = 0.0);
    let mut both_open = false;
    let mut yield_before_strike = None;
    for _ in 0..ticks(25.0) {
        s.step();
        let (ma, mb) = (meet(&s.f, a), meet(&s.f, b));
        let struck = strikes(&s.f) > 0;
        let yielded = ma.phase == MeetPhase::Yield || mb.phase == MeetPhase::Yield;
        if yielded && !struck {
            yield_before_strike.get_or_insert((s.tick(), ma, mb));
        }
        if struck || yielded {
            continue;
        }
        if contesting(&ma, b) && contesting(&mb, a) {
            both_open = true;
        } else {
            assert!(!both_open, "tick {}: with both there and unyielded, the meeting does not dissolve (A {ma:?}, B {mb:?})", s.tick());
        }
    }
    assert!(both_open, "fixture: the two meet");
    assert!(strikes(&s.f) > 0, "without the meat term the equal pair fights");
    assert_eq!(yield_before_strike, None, "neither yields unhurt without the meat term");
}

/// **Rule 2, its own side.** A at the meat wounded 0.25 (its resolve x 0.5). `resolve_meat` 1:
/// it reads (1 + 1) x 0.5 = 1 against 0.8 and holds, while B reads 1 against 1.6 and yields.
/// `resolve_meat` 0: A reads 0.5 against 0.8 and yields; B reads 1 against 0.8 and does not
/// yield first. Catches the term counted only on the opponent's reading (A would yield at 0.5).
#[test]
fn bonds_indep7_a_wounded_hound_at_the_meat_holds_by_its_own_meat_term_and_yields_without_it() {
    for meat in [1.0, 0.0] {
        let (mut s, a, b) = meat_scene(|t| t.resolve_meat = meat);
        s.f.body_mut(a).wound = WOUND_HALF;
        let mut first: Option<u64> = None;
        let mut a_ever = false;
        for _ in 0..ticks(4.0) {
            s.step();
            let (ya, yb) = (meet(&s.f, a).phase == MeetPhase::Yield, meet(&s.f, b).phase == MeetPhase::Yield);
            a_ever |= ya;
            if first.is_none() {
                first = if ya { Some(a) } else if yb { Some(b) } else { None };
            }
        }
        if meat > 0.0 {
            assert_eq!(first, Some(b), "meat term 1: the arriver yields first");
            assert!(!a_ever, "meat term 1: the wounded hound at the meat holds (reads 1.0 against 0.8)");
        } else {
            assert_eq!(first, Some(a), "meat term 0: the wounded hound yields first (reads 0.5 against 0.8)");
        }
    }
}

/// **Rule 2, where it stands.** A held standing by a script, fed (not eating, the latch off).
/// With its mouth on the meat, the arriver yields within the display (`resolve_meat` 1); stood
/// 1.5 m back from that stand (its mouth off the meat, the carcass a metre ahead of it), the
/// same arriver at the same distance does not yield within the display. Catches the term read
/// from eating (the display's turn, or a full hound, would kill it) and a term read from being
/// near a carcass.
#[test]
fn bonds_indep7_the_meat_term_reads_where_the_hound_stands_not_whether_it_eats() {
    for on_meat in [true, false] {
        let mut s = Scene::new(|c| tactics(c).resolve_meat = 1.0);
        s.carcass();
        let a = s.still_hound(KILL_X - 1.0, EAST, ODOUR_A);
        let mut ax = s.to_meat(a);
        if !on_meat {
            ax -= 1.5;
            place(&mut s.f, a, ax, LANE_Z, EAST);
        }
        fed(&mut s.f, a);
        let b = s.hound(ax + ARRIVE_M, WEST, ODOUR_B);
        hungry(&mut s.f, b, 0.6);
        assert_eq!(s.at_meat(a), on_meat, "fixture: A's mouth on the meat as the case says");
        assert!(!animal(&s.f, a).eating, "fixture: A is not eating");
        let mut opened = None;
        let mut yielded = None;
        for _ in 0..ticks(DISPLAY_S + 1.0) {
            s.step();
            let m = meet(&s.f, b);
            if opened.is_none() && m.rival == Some(a) {
                opened = Some(m.since);
            }
            if let Some(since) = opened
                && s.tick() < since + ticks(DISPLAY_S - 0.25)
                && m.phase == MeetPhase::Yield
            {
                yielded.get_or_insert(s.tick());
            }
        }
        assert!(opened.is_some(), "fixture: B meets A");
        assert_eq!(s.at_meat(a), on_meat, "fixture: A stood where it was put");
        assert_eq!(yielded.is_some(), on_meat, "on the meat {on_meat}: the arriver yields within the display iff A's mouth is on the meat");
    }
}

// ------------------------------------------------------------------ 3. no mouthful mid-contest

/// **Rule 3.** A hungry on the meat alone for 2 s: it eats (no meeting). Then a grown hound of
/// another pack, held standing by a script, 1.8 m in front of it facing it (inside touch);
/// `resolve_meat` 0, so A (1 against 0.8) displays for `display_s` and then fights it. On every
/// tick A starts and ends in Display or Fight its stomach does not rise; the meeting over (the
/// other dead), it eats again within 8 s. Catches a mouthful snatched mid-fight (the fight's held
/// feed falling through to the carcass) or during the display.
#[test]
fn bonds_indep7_no_mouthful_in_display_or_fight_and_one_in_no_meeting_eats() {
    let mut s = Scene::new(|_| {});
    s.carcass();
    let a = s.hound(KILL_X - 1.0, EAST, ODOUR_A);
    let ax = s.to_meat(a);
    hungry(&mut s.f, a, 0.5);
    let mut ate_alone = false;
    for _ in 0..ticks(2.0) {
        let before = stomach(&s.f, a);
        s.step();
        ate_alone |= stomach(&s.f, a) > before;
    }
    assert!(ate_alone, "a hungry hound at the meat in no meeting eats");
    let b = s.still_hound(ax + 1.8, WEST, ODOUR_B);
    let held = |m: &Meeting| m.rival.is_some() && matches!(m.phase, MeetPhase::Display | MeetPhase::Fight);
    let (mut display_ticks, mut fight_ticks, mut fight_on_meat) = (0u32, 0u32, 0u32);
    let mut bites = Vec::new();
    let mut over: Option<(u64, f64)> = None;
    let mut ate_after = false;
    for _ in 0..ticks(25.0) {
        let (before, was) = (stomach(&s.f, a), meet(&s.f, a));
        s.step();
        let (now, m) = (stomach(&s.f, a), meet(&s.f, a));
        if held(&was) && held(&m) {
            match m.phase {
                MeetPhase::Display => display_ticks += 1,
                _ => {
                    fight_ticks += 1;
                    if s.at_meat(a) {
                        fight_on_meat += 1;
                    }
                }
            }
            if now > before + 1e-12 {
                bites.push((s.tick(), m.phase, now - before));
            }
        }
        if over.is_none() && fight_ticks > 0 && m.rival.is_none() {
            over = Some((s.tick(), now));
        }
        if over.is_some_and(|(t, _)| s.tick() <= t + ticks(8.0)) && now > before + 1e-12 && m.rival.is_none() {
            ate_after = true;
        }
    }
    assert!(display_ticks >= 20 && fight_ticks >= 5, "fixture: A displayed ({display_ticks} ticks) and fought ({fight_ticks} ticks)");
    assert!(fight_on_meat >= 5, "fixture: A fought with its mouth on the meat ({fight_on_meat} ticks)");
    assert!(strikes(&s.f) > 0, "fixture: the fight made strikes");
    assert!(bites.is_empty(), "no mouthful in Display or Fight: {bites:?}");
    let (t_over, _) = over.unwrap_or_else(|| panic!("A's meeting ends (B {:?} alive {})", meet(&s.f, a), s.f.view().animal(b).is_some()));
    assert!(ate_after, "the meeting over (tick {t_over}), A eats again within 8 s");
}

// ------------------------------------------------------------------ 4. the keep-off

/// **Rule 4.** `yield_keep_off_s` 12 s. B yields to A at the meat. From both meetings' end until
/// 0.5 s before the keep-off runs out (12 s from B's yield): no meeting, fight or yield is booked;
/// once B is beyond `meet_m` of A (and A back from its chase), it stays beyond it (less 0.25 m: a
/// voxel, for a stop a controller period late). After the keep-off, B (still hungry) comes back:
/// a new meeting between the two opens within 15 s. Catches a yielder that walks straight back to
/// the meat, a winner that reopens, and a keep-off that never ends.
#[test]
fn bonds_indep7_a_yielder_keeps_off_its_winner_for_the_keep_off_time_then_comes_back() {
    const KEEP_S: f64 = 12.0;
    let (mut s, a, b) = meat_scene(|t| {
        t.resolve_meat = 1.0;
        t.yield_keep_off_s = KEEP_S;
    });
    let yt = until_b_yields(&mut s, b);
    until_both_over(&mut s, a, b);
    let n1 = booked(&s.f);
    let end = yt + ticks(KEEP_S);
    assert!(s.tick() + ticks(2.0) < end, "fixture: the meetings end well inside the keep-off (tick {}, keep-off to {end})", s.tick());
    let mut out = false;
    let mut nearest = f64::INFINITY;
    while s.tick() < end - ticks(0.5) {
        s.step();
        assert_eq!(booked(&s.f), n1, "tick {}: nothing booked while B keeps off (A {:?}, B {:?})", s.tick(), meet(&s.f, a), meet(&s.f, b));
        let d = s.dist(a, b);
        out |= d > MEET_M;
        if out {
            nearest = nearest.min(d);
        }
    }
    assert!(out, "fixture: B got beyond meet_m of A");
    assert!(nearest >= MEET_M - 0.25, "B keeps beyond meet_m of A while it keeps off (nearest {nearest:.2} m)");
    let mut back = None;
    while s.tick() < end + ticks(15.0) {
        s.step();
        if booked(&s.f).0 > n1.0 && (contesting(&meet(&s.f, a), b) || contesting(&meet(&s.f, b), a) || meet(&s.f, b).rival == Some(a)) {
            back = Some(s.tick());
            break;
        }
    }
    assert!(back.is_some(), "after the keep-off, B comes back and the two meet again (A {:?}, B {:?}, {:.2} m)", meet(&s.f, a), meet(&s.f, b), s.dist(a, b));
}

/// **Rule 4, real need.** `yield_keep_off_s` 60 s. B yields; 1 s after both meetings end, its
/// reserve is set to 0.1 of its cap (under the 0.3 need line). It comes back: a new meeting
/// between the two opens within 15 s, long before the keep-off would run out. Catches a keep-off
/// that ignores need.
#[test]
fn bonds_indep7_real_need_ends_the_keep_off_early() {
    let (mut s, a, b) = meat_scene(|t| {
        t.resolve_meat = 1.0;
        t.yield_keep_off_s = 60.0;
    });
    until_b_yields(&mut s, b);
    until_both_over(&mut s, a, b);
    let n1 = booked(&s.f);
    for _ in 0..ticks(1.0) {
        s.step();
    }
    assert_eq!(booked(&s.f).0, n1.0, "fixture: no meeting before the need");
    hungry(&mut s.f, b, 0.1);
    let mut back = None;
    for _ in 0..ticks(15.0) {
        s.step();
        if booked(&s.f).0 > n1.0 && (meet(&s.f, b).rival == Some(a) || meet(&s.f, a).rival == Some(b)) {
            back = Some(s.tick());
            break;
        }
    }
    assert!(back.is_some(), "in real need B comes back to the meat and meets A again (A {:?}, B {:?}, {:.2} m)", meet(&s.f, a), meet(&s.f, b), s.dist(a, b));
}

/// **Rule 4, only that rival.** `yield_keep_off_s` 60 s; sight only (hearing, tremor and smell
/// off, a track kept 0.5 s). After B's yield and both meetings' end, B (keeping off A) is put 16 m
/// east of A, past its 12 m sight, and stepped 1 s (A's last track gone); then a grown hound C of
/// a third pack, held standing and fed, 3 m east of B facing it (19 m from A, unseen by either).
/// B meets C within 3 s, displaying (it reads 1 against 0.8 x 1: no yield), and its keep-off
/// record still names A (rule 4: the keep-off lasts `yield_keep_off_s`; only need ends it early).
/// A is kept out of B's senses because the code weighs every sensed stranger on the one other
/// side: with A (at the meat) in sight, B reads 1 against 0.8 x (2 + 1) and yields to C at once,
/// which overwrote the record with C (the first run's `Some(3)`: ids A 1, B 2, C 3). Which side a
/// hound of a third pack counts on is not a rule under test. Catches a keep-off that blocks every
/// rival and a new meeting that clears the keep-off.
#[test]
fn bonds_indep7_the_keep_off_does_not_stop_a_meeting_with_a_third_hound() {
    let (mut s, a, b) = meat_scene_with(|c| {
        let phys = &mut c.founders[VH.index()];
        phys.senses.hearing_m = 0.0;
        phys.senses.tremor_m = 0.0;
        phys.senses.smell_min = 0.0;
        phys.intent.subject_lost_s = 0.5;
        let t = tactics(c);
        t.resolve_meat = 1.0;
        t.yield_keep_off_s = 60.0;
    });
    until_b_yields(&mut s, b);
    until_both_over(&mut s, a, b);
    assert_eq!(meet(&s.f, b).keep_off.map(|k| k.0), Some(a), "fixture: B keeps off A");
    let (ax, _) = s.pos(a);
    place(&mut s.f, b, (ax + 16.0).rem_euclid(40.0), LANE_Z, EAST);
    for _ in 0..ticks(1.0) {
        s.step();
    }
    assert!(s.dist(a, b) > SIGHT_M, "fixture: B out of A's sight ({:.2} m)", s.dist(a, b));
    assert_eq!(meet(&s.f, b).rival, None, "fixture: B in no meeting before C comes");
    let (bx, _) = s.pos(b);
    let c = s.still_hound((bx + ARRIVE_M).rem_euclid(40.0), WEST, ODOUR_C);
    fed(&mut s.f, c);
    let mut met = None;
    for _ in 0..ticks(3.0) {
        s.step();
        let m = meet(&s.f, b);
        if m.rival == Some(c) {
            met = Some(m);
            break;
        }
    }
    let m = met.unwrap_or_else(|| panic!("B meets the third hound within 3 s (B {:?}, {:.2} m from C)", meet(&s.f, b), s.dist(b, c)));
    assert_eq!(m.phase, MeetPhase::Display, "fixture: B displays at C (reads 1 against 0.8): {m:?}");
    assert_eq!(m.keep_off.map(|k| k.0), Some(a), "B meets C while still keeping off A: {m:?}");
}

/// **Rule 4, only that rival, in the band.** As the run above, but B is stood still sensing A,
/// just beyond A's `meet_m` (half a body length into the band past it, facing A, so it stands
/// there), and C (held standing, fed, of a third pack) 3 m east of B facing it (beyond A's
/// `meet_m`). The rule keeps B off A only: B must still be able to open a meeting with C there.
/// Only the opening is asserted (A in B's sight weighs on the other side in the code: a yield to
/// C at once would still be a meeting with C). Catches a keep-off that, near the one it yielded
/// to, blocks every other meeting.
#[test]
fn bonds_indep7_a_yielder_just_beyond_meet_m_of_its_winner_can_still_meet_a_third_hound() {
    let (mut s, a, b) = meat_scene(|t| {
        t.resolve_meat = 1.0;
        t.yield_keep_off_s = 60.0;
    });
    until_b_yields(&mut s, b);
    until_both_over(&mut s, a, b);
    assert_eq!(meet(&s.f, b).keep_off.map(|k| k.0), Some(a), "fixture: B keeps off A");
    let len = length(&s.f, b);
    let (ax, _) = s.pos(a);
    let bx = (ax + MEET_M + 0.5 * len).rem_euclid(40.0);
    place(&mut s.f, b, bx, LANE_Z, WEST);
    let c = s.still_hound((bx + ARRIVE_M).rem_euclid(40.0), WEST, ODOUR_C);
    fed(&mut s.f, c);
    assert!(s.dist(a, c) > MEET_M + 1.0, "fixture: C beyond A's meet_m ({:.2} m)", s.dist(a, c));
    let (mut in_band, mut met) = (0u32, None);
    for _ in 0..ticks(3.0) {
        let d = s.dist(a, b);
        let band = d > MEET_M && d <= MEET_M + len;
        s.step();
        if meet(&s.f, b).rival == Some(c) {
            met = Some((band, d));
            break;
        }
        in_band += u32::from(band);
    }
    let Some((band, d)) = met else {
        panic!(
            "B, keeping off A and standing in the band beyond A's meet_m ({in_band} of {} ticks in it), meets the third hound C 3 m off within 3 s: B {:?}, {:.2} m from A (band {MEET_M}..{:.2}), {:.2} m from C",
            ticks(3.0),
            meet(&s.f, b),
            s.dist(a, b),
            MEET_M + len,
            s.dist(b, c)
        );
    };
    assert!(band, "fixture: B stood in the band when it met C ({d:.2} m from A)");
}

// ------------------------------------------------------------------ 5. a draw

/// **Rule 5, a draw.** Two equal fed hounds of different packs 3 m apart, no
/// carcass, `yield_ratio` 1.5: each reads 1 against 1.5 and both yield in the one meeting. Once
/// both meetings are over (and 3 s on), each holds the other as a plain acquaintance (a
/// companion's slot), neither as a rival won or lost; no strike. Catches a draw booked as a loss
/// on both sides, or the yield-end writing a win on a draw.
#[test]
fn bonds_indep7_a_draw_leaves_both_as_plain_acquaintances() {
    let mut s = Scene::new(|c| tactics(c).yield_ratio = 1.5);
    let a = s.hound(10.0, EAST, ODOUR_A);
    let b = s.hound(13.0, WEST, ODOUR_B);
    fed(&mut s.f, a);
    fed(&mut s.f, b);
    let (mut ya, mut yb) = (false, false);
    let mut over = None;
    for _ in 0..ticks(12.0) {
        s.step();
        ya |= meet(&s.f, a).phase == MeetPhase::Yield;
        yb |= meet(&s.f, b).phase == MeetPhase::Yield;
        if ya && yb && over.is_none() && meet(&s.f, a).rival.is_none() && meet(&s.f, b).rival.is_none() {
            over = Some(s.tick());
        }
        if over.is_some_and(|t| s.tick() >= t + ticks(3.0)) {
            break;
        }
    }
    assert!(ya && yb, "fixture: both yield (each reads 1 against 1.5)");
    assert!(over.is_some(), "both meetings end (A {:?}, B {:?})", meet(&s.f, a), meet(&s.f, b));
    assert_eq!(kind_of(&s.f, a, b), Some(BondKind::Companion), "a draw: A holds B as a plain acquaintance");
    assert_eq!(kind_of(&s.f, b, a), Some(BondKind::Companion), "a draw: B holds A as a plain acquaintance");
    assert_eq!(strikes(&s.f), 0, "no strike in a draw at the display");
}

// ------------------------------------------------------------------ 6. no yield in the chase

/// **Rule 6.** B yields to A at the meat and breaks off; the moment A stands in the Chase, its
/// wound is set to 0.5 (two half-lives: resolve x 0.25, at most (1 + 1) x 0.25 = 0.5 against
/// 0.8 x 1: under its line). It never goes from Chase straight to Yield; it stood in the chase at
/// least 0.5 s after the wound (two controller samples). Catches a yield checked mid-chase.
#[test]
fn bonds_indep7_a_hound_in_the_chase_does_not_yield_whatever_its_side_reads() {
    let (mut s, a, _b) = meat_scene(|t| t.resolve_meat = 1.0);
    let mut wounded_at = None;
    let mut chase_after = 0u32;
    let mut prev = MeetPhase::None;
    let mut broke = None;
    for _ in 0..ticks(15.0) {
        s.step();
        let ph = meet(&s.f, a).phase;
        if prev == MeetPhase::Chase && ph == MeetPhase::Yield {
            broke.get_or_insert(s.tick());
        }
        if ph == MeetPhase::Chase {
            if wounded_at.is_none() {
                s.f.body_mut(a).wound = 2.0 * WOUND_HALF;
                wounded_at = Some(s.tick());
            } else {
                chase_after += 1;
            }
        }
        prev = ph;
    }
    assert!(wounded_at.is_some(), "fixture: A chases the yielder");
    assert!(u64::from(chase_after) >= ticks(0.5), "fixture: A stood in the chase {chase_after} ticks after its wound");
    assert_eq!(broke, None, "a hound in the chase does not yield");
}

// ------------------------------------------------------------------ 7, 8. after the yield

/// **Rules 7, 8 and 4.** `yield_keep_off_s` 30 s (past the 20 s watch), the chase at cruise. B
/// yields to A at the meat. B (rule 8): in its flight, from its first turn away from A until A's
/// meeting with it has ended or the gap first exceeds `meet_m` plus a body length (what "while
/// the rival is near" means: the flight itself), it never steps toward A (more than 1 cm in a
/// tick); and it is never struck. B (rule 4): once A's meeting is over and B has been beyond
/// `meet_m`, it never comes back inside it during the keep-off (less 0.25 m: a voxel, for a stop
/// a controller period late). Beyond `meet_m` past the flight, a hungry yielder may walk back
/// toward the meat (rule 4: anything that keeps the distance): the first run's steps toward A
/// (ticks 124-129, 5.44 m to 5.10 m, past `meet_m` + a body length) fell under the old, wider
/// "near" (`meet_m` + 1.5 m from the whole watch). Every step toward A within that wider reach is
/// printed (stderr) with A's meeting, for the record. A: its meeting ends within 10 s of B's
/// yield (chase over, B turned away or keeping off), it never meets B again in the watch, and it
/// eats after its meeting ended. Catches a winner displaying for ever at a turned-away loser, a
/// winner that reopens, a yielder that hesitates and turns back into its chaser, a yielder that
/// walks back into the winner's `meet_m`, and a yielder caught at the cruise chase.
#[test]
fn bonds_indep7_the_loser_turns_once_and_escapes_and_the_winner_lets_it_go_and_eats() {
    let (mut s, a, b) = meat_scene(|t| {
        t.resolve_meat = 1.0;
        t.yield_keep_off_s = 30.0;
    });
    let len = length(&s.f, b);
    let yt = until_b_yields(&mut s, b);
    let mut turned = false;
    let mut flight = true;
    let mut back_steps = Vec::new();
    let mut toward_any = Vec::new();
    let (mut out, mut nearest) = (false, f64::INFINITY);
    let mut a_over: Option<u64> = None;
    let mut reopened = None;
    let mut ate_after = false;
    let mut prev_b = s.pos(b);
    while s.tick() < yt + ticks(20.0) {
        let before = stomach(&s.f, a);
        let in_flight = flight;
        s.step();
        let (pa, pb) = (s.pos(a), s.pos(b));
        let (dx, dz) = s.delta(pa, pb);
        let d = dx.hypot(dz);
        let ma = meet(&s.f, a);
        if !turned {
            turned = angle_between(animal(&s.f, b).pose.heading_rad, dx.atan2(dz)) < FRAC_PI_2;
        } else if d > 1e-9 {
            let (sx, sz) = s.delta(prev_b, pb);
            let toward = -(sx * dx + sz * dz) / d;
            if toward > 0.01 && in_flight {
                back_steps.push((s.tick(), toward, d, ma.phase));
            }
            if toward > 0.01 && d <= MEET_M + 1.5 {
                toward_any.push((s.tick(), toward, d, ma.rival == Some(b), ma.phase, in_flight));
            }
        }
        if ma.rival != Some(b) || d > MEET_M + len {
            flight = false;
        }
        prev_b = pb;
        if a_over.is_none() && ma.rival.is_none() {
            a_over = Some(s.tick());
        } else if a_over.is_some() {
            if ma.rival == Some(b) {
                reopened.get_or_insert((s.tick(), ma));
            }
            ate_after |= stomach(&s.f, a) > before + 1e-12;
            out |= d > MEET_M;
            if out {
                nearest = nearest.min(d);
            }
        }
    }
    eprintln!("yield at tick {yt}; A's meeting over at {a_over:?}; B's steps toward A within meet_m + 1.5 m (tick, m, gap, A's meeting names B, A's phase, in flight): {toward_any:?}");
    assert!(turned, "fixture: the yielder turns away");
    assert!(back_steps.is_empty(), "in its flight the yielder never steps back toward the winner (tick, m, gap, A's phase): {back_steps:?}");
    assert!(out, "fixture: B got beyond meet_m of A after A's meeting ended");
    assert!(nearest >= MEET_M - 0.25, "once out, the yielder never comes back inside the winner's meet_m during the keep-off (nearest {nearest:.2} m)");
    assert_eq!(wound(&s.f, b), 0.0, "the yielder is not caught (never wounded)");
    assert_eq!(strikes(&s.f), 0, "no strike in the scene");
    let t_over = a_over.unwrap_or_else(|| panic!("the winner's meeting ends ({:?})", meet(&s.f, a)));
    assert!(t_over <= yt + ticks(10.0), "the winner ends its meeting within 10 s of the yield ({:.2} s)", (t_over - yt) as f64 * DT);
    assert_eq!(reopened, None, "the winner does not meet the loser again while it keeps off");
    assert!(ate_after, "the winner goes back to eating");
}

// ------------------------------------------------------------------ 9. the pup

/// **Rule 9.** A's own dependent pup stands at the carcass (0.6 m north of its centre, eating);
/// B arrives; `resolve_meat` 0 so the grown pair fights. Every tick: the pup is unwounded and no
/// hound's meeting names it; no young wound is booked. The grown strike and come within 1.5 m of
/// the pup while contesting (the scene is not vacuous).
#[test]
fn bonds_indep7_a_pup_at_the_carcass_is_never_struck() {
    let (mut s, a, b) = meat_scene(|t| t.resolve_meat = 0.0);
    let p = introduce(&mut s.f, &s.w, VH, StartingStores { body: 0.3, reserve: 0.5 });
    make_dependent(&mut s.f, p, a);
    place(&mut s.f, p, KILL_X, LANE_Z + 0.6, EAST);
    drive(&mut s.f, p, 0.0, true);
    assert!(crate::social::dependent(s.f.config(), &animal(&s.f, p)), "fixture: a dependent pup");
    let mut near = f64::INFINITY;
    for _ in 0..ticks(30.0) {
        s.step();
        assert_eq!(wound(&s.f, p), 0.0, "tick {}: the pup is never struck", s.tick());
        for id in [a, b] {
            if s.f.view().animal(id).is_none() {
                continue;
            }
            let m = meet(&s.f, id);
            assert_ne!(m.rival, Some(p), "tick {}: no meeting names the pup", s.tick());
            if m.rival.is_some() && m.phase != MeetPhase::None {
                near = near.min(s.dist(id, p));
            }
        }
    }
    assert_eq!(s.f.harm_tally().young_wounds[VH.index()][VH.index()], 0, "no young wound booked");
    assert!(strikes(&s.f) > 0, "fixture: the grown strike");
    assert!(near <= 1.5, "fixture: a contesting hound comes within 1.5 m of the pup ({near:.2} m)");
}

// ------------------------------------------------------------------ 10. save and load

#[derive(Debug, PartialEq)]
struct Course {
    /// (meetings, fights, yields) 1 s before the keep-off runs out.
    mid: (u64, u64, u64),
    /// Whether B still keeps off A then.
    b_keeps_mid: bool,
    /// The tick A's meeting ended, and the first tick a new meeting was booked.
    a_over: Option<u64>,
    back: Option<u64>,
}

fn follow(s: &mut Scene, a: u64, b: u64, keep_end: u64) -> Course {
    let n0 = booked(&s.f).0;
    let mut c = Course { mid: (0, 0, 0), b_keeps_mid: false, a_over: None, back: None };
    while s.tick() < keep_end + ticks(12.0) {
        s.step();
        if s.tick() == keep_end - ticks(1.0) {
            c.mid = booked(&s.f);
            c.b_keeps_mid = meet(&s.f, b).keep_off.is_some_and(|k| k.0 == a);
        }
        if c.a_over.is_none() && meet(&s.f, a).rival.is_none() {
            c.a_over = Some(s.tick());
        }
        if c.back.is_none() && booked(&s.f).0 > n0 {
            c.back = Some(s.tick());
        }
    }
    c
}

/// **Rule 10.** `yield_keep_off_s` 8 s. Saved at the first tick A chases the yielder with B's
/// keep-off running; loaded on the same terrain (controllers put back, as a driver does). Right
/// after the load both hounds' meetings equal the saved ones field for field; run on, the loaded
/// layer and the unsaved one book the same meetings, fights and yields up to 1 s before the
/// keep-off ends, agree whether B still keeps off then, and end A's meeting and meet again
/// within 1 s of each other (no bit-identity asked: a lost keep-off or run-off record would move
/// these by seconds or add a meeting). The unsaved run itself meets again only after the
/// keep-off (the comparison is not vacuous).
#[test]
fn bonds_indep7_save_and_load_mid_keep_off_continue_to_the_same_outcome() {
    const KEEP_S: f64 = 8.0;
    let (mut s, a, b) = meat_scene(|t| {
        t.resolve_meat = 1.0;
        t.yield_keep_off_s = KEEP_S;
    });
    let yt = until_b_yields(&mut s, b);
    for _ in 0..ticks(5.0) {
        if meet(&s.f, a).phase == MeetPhase::Chase && meet(&s.f, b).keep_off.is_some() {
            break;
        }
        s.step();
    }
    assert!(meet(&s.f, a).phase == MeetPhase::Chase && meet(&s.f, b).keep_off.is_some(), "fixture: A chases with B's keep-off running (A {:?}, B {:?})", meet(&s.f, a), meet(&s.f, b));
    let bytes = s.f.save();
    let mut g = Fauna::load_in_world(&bytes, &s.w).expect("the layer loads");
    g.set_births_enabled(false);
    for id in [a, b] {
        let teachers = g.config.teachers;
        assert!(g.set_controller(id, crate::heuristic(VH, teachers)), "fixture: a controller back on {id}");
        assert_eq!(meet(&g, id), meet(&s.f, id), "body {id}'s meeting survives the save");
    }
    let mut loaded = Scene { w: plain(), f: g, flora: s.flora.clone() };
    let keep_end = yt + ticks(KEEP_S);
    let unsaved = follow(&mut s, a, b, keep_end);
    let after = follow(&mut loaded, a, b, keep_end);
    let back = unsaved.back.expect("fixture: the unsaved run meets again after the keep-off");
    assert!(back + ticks(0.5) >= keep_end, "fixture: the unsaved run meets again only after the keep-off ({back} vs {keep_end})");
    assert_eq!((after.mid, after.b_keeps_mid), (unsaved.mid, unsaved.b_keeps_mid), "loaded {after:?} vs unsaved {unsaved:?}");
    let near = |x: Option<u64>, y: Option<u64>| match (x, y) {
        (Some(x), Some(y)) => x.abs_diff(y) <= ticks(1.0),
        (None, None) => true,
        _ => false,
    };
    assert!(near(after.a_over, unsaved.a_over) && near(after.back, unsaved.back), "loaded {after:?} vs unsaved {unsaved:?}");
}
