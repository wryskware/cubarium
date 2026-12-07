//! **VH-POINTS-INDEP: the independent pass over three Veilhound meeting rules**
//! (`/build/scratch/VH-POINTS/brief-indep.md`; the parent's rules on Wrysk's standing go,
//! 2026-12-07). Written from the rules, not from the package's own tests. The rule each test
//! protects is numbered as in the brief:
//!
//! 1. A hound that won a meeting (the other yielded to it in this meeting) and chases the loser
//!    does not assess again at a catch: no display, no yield to the hound it ran down; the catch
//!    is a bite by the fight step; the caught hound keeps leaving; the chase ends as before. A
//!    chase whose only yield record is from before the meeting opened still assesses at a catch.
//! 2. A hound keeps off several rivals at once, each by its own `yield_keep_off_s`, up to
//!    `keep_off_max` (the oldest goes when full); real need ends all; an old save's single
//!    `keep_off` reads as one record.
//! 3. A hound that minds borders does not walk to a packmate's howl when the ground it stands on,
//!    or the call's place, is another pack's marked ground (it does what it would without the
//!    call), except a call within `den_radius_m` of its den or one by its own dependent young
//!    sensed there; on its own or unmarked ground it walks as before; the den holder's howl walk
//!    keeps off the same way.
//!
//! **How the expectations are worked.** Every knob a case relies on is set here; no shipped
//! default is asserted. Rules 1 and 2 run whole ticks on a flat soil lane (row 8, 4 m deep), the
//! day clock off, every Veilhound awake, seeing all round (still bodies too), hearing, tremor and
//! smell off; `resolve_ally` 1 for each grown hound and no den, young, meat, age or rival-memory
//! term, so an equal lone hound weighs 1 on either side. A hound yields when its resolve is under
//! `yield_ratio` x the other side:
//! - rule 1: `yield_ratio` 0.8, `resolve_wound_half` 0.02, healing off. A wound of 0.3 reads
//!   1 x 0.5^15 (yields at once); a wound of 0.02 reads 0.5 < 0.8 (yields when it assesses);
//!   unwounded 1 > 0.8 (holds). `wound_slow` 1: the 0.3 loser runs at 0.7 of its speed, the
//!   0.02 winner at 0.98, so the winner's sprint chase (`chase_speed` 1) catches it.
//! - rule 2: `yield_ratio` 1.5: the hound under test (B) reads 1 against 1.5 x 1 and yields at
//!   once to any lone equal hound; its rivals are held standing by a script (no tactic of their
//!   own), each of its own pack, 20 m apart on a 60 m ring with sight 6 m, so B placed 3 m from
//!   one (inside `meet_m` 4) senses that one only, and B parked 10 m off senses none.
//!   "Keeps off r" is read as: placed 3 m from r for 2 s, B opens no meeting with r (the opener
//!   never picks one its records name); each test ends with a placement B must meet (a control
//!   that the placement opens meetings at all).
//! Rule 3 samples the tactic once (`decide_walking`, as `bonds_batch2` does) on the
//! `tactics_tests` arena: 2 m mark cells, den radius 1 m, howls heeded for 60 s and reached
//! within 0.5 m, the border line 0.3, the search line 0.7, the patrol off and cues not heeded
//! (so without a call a hungry hound keeps its held walk east), the follow radius 10 m (no walk
//! to a packmate). "What it would have done without the call" is the decision of the identical
//! scene with no howl remembered. A child of `tactics_tests`.

use super::*;
use crate::pack::tactics::{MeetPhase, Meeting};
use crate::test_social::{make_dependent, set_odour};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::DT;
use std::f64::consts::PI;

const LANE_Z: f64 = 2.125;
const MEET_M: f64 = 4.0;
const TOUCH_M: f64 = 2.5;
/// Real need: the reserve share under which a keep-off ends (`border_cross_reserve`).
const NEED: f64 = 0.3;
/// Pack odours, one key each (no body's own key).
const ODOUR: [u64; 5] = [0x7E57_0000_6A01, 0x7E57_0000_6B02, 0x7E57_0000_6C03, 0x7E57_0000_6D04, 0x7E57_0000_6E05];

fn ticks(s: f64) -> u64 {
    (s / DT).round() as u64
}

fn ang(a: f64, b: f64) -> f64 {
    ((a - b + PI).rem_euclid(2.0 * PI) - PI).abs()
}

/// A flat soil lane `width` columns round (0.25 m) and 16 rows deep, the day clock off.
fn lane_world(width: u32) -> World {
    let mut w = World::empty(VoxelConfig {
        width,
        height: 8,
        depth: 16,
        voxel_m: VOXEL_M,
        seed: 7311,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..16 {
        for x in 0..i64::from(width) {
            for y in 1..=SURFACE_Y {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

fn tactics_of(c: &mut FaunaConfig) -> &mut Tactics {
    &mut c.founders[CH.index()].pack.as_mut().expect("the Veilhound's pack table").tactics
}

/// The meeting knobs of the module note, sight `sight_m` all round, sight only.
fn meet_config(sight_m: f64) -> FaunaConfig {
    let mut c = crate::rhythm::fixed_config();
    let phys = &mut c.founders[CH.index()];
    phys.active = Activity::Always;
    let s = &mut phys.senses;
    s.sight_m = sight_m;
    s.sight_night_m = sight_m;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    s.feeding_sight_fraction = 1.0;
    s.hearing_m = 0.0;
    s.tremor_m = 0.0;
    s.smell_min = 0.0;
    phys.intent.subject_lost_s = 0.5;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.close_in_m = TOUCH_M;
    let t = &mut pk.tactics;
    t.meet_m = MEET_M;
    t.display_s = 2.0;
    t.yield_ratio = 0.8;
    t.chase_max_m = 3.0;
    t.chase_speed = 0.0;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_meat = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    // The wound term off by a valid value (the knob's range is (0, inf)): 0.5^(wound / 1e9)
    // reads 1 for any wound these scenes give. Rule 1's scene sets its own half.
    t.resolve_wound_half = 1e9;
    t.rival_factor = 0.0;
    t.rival_keep_s = 1.0;
    t.yield_keep_off_s = 60.0;
    t.border_cross_reserve = NEED;
    t.keep_off_max = 4;
    c
}

struct Lane {
    w: World,
    f: Fauna,
    flora: Flora,
    ring_m: f64,
}

impl Lane {
    fn new(width: u32, c: FaunaConfig) -> Lane {
        let mut f = Fauna::new(c);
        f.set_births_enabled(false);
        Lane { w: lane_world(width), f, flora: Flora::new(FloraConfig::default()), ring_m: f64::from(width) * VOXEL_M }
    }

    fn step(&mut self) {
        self.f.step_with(&self.w, &mut self.flora, 1);
    }

    fn tick(&self) -> u64 {
        self.f.tick()
    }

    fn put(&mut self, id: u64, x: f64, heading: f64) {
        let x = x.rem_euclid(self.ring_m);
        let mut a = self.f.body_mut(id);
        a.pose = crate::Pose { x, z: LANE_Z, heading_rad: heading, y_m: crate::surface_m(SURFACE_Y, VOXEL_M) };
        a.site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M).floor() as u32 };
    }

    /// A grown hound on its own heuristic, neutral temperament, of pack `odour`, fed: a
    /// stomach full of carrion, the eating latch off, a full reserve.
    fn hound(&mut self, x: f64, heading: f64, odour: u64) -> u64 {
        let id = introduce(&mut self.f, &self.w, CH, StartingStores::FULL);
        let teachers = self.f.config.teachers;
        self.f.controllers.set(id, crate::heuristic(CH, teachers));
        self.f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
        set_odour(&mut self.f, id, odour);
        self.put(id, x, heading);
        let a = animal(&self.f, id);
        let cap = crate::body::effective_config(&self.f.config, &a).reserve_of(a.body);
        let k = self.f.config.founder(CH).gut.capacity(a.body);
        let mut m = self.f.body_mut(id);
        m.stomach = crate::Stomach::default();
        m.stomach.pools[crate::Food::Carrion.index()].organic = k;
        m.eating = false;
        m.reserve = cap;
        drop(m);
        id
    }

    /// [`Lane::hound`] held standing by a script (forward 0, feed off): no tactic of its own.
    fn held(&mut self, x: f64, heading: f64, odour: u64) -> u64 {
        let id = self.hound(x, heading, odour);
        drive(&mut self.f, id, 0.0, false);
        id
    }

    fn meet(&self, id: u64) -> Meeting {
        self.f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
    }

    fn x(&self, id: u64) -> f64 {
        animal(&self.f, id).pose.x
    }

    /// Whether body `id` (alive) has a strike under way.
    fn striking(&self, id: u64) -> bool {
        self.f.view().animal(id).is_some_and(|a| a.strike.is_some())
    }
}

// ------------------------------------------------------------------ 1. a catch in a won chase

/// The chase scene's knobs (module note, rule 1).
fn chase_config() -> FaunaConfig {
    let mut c = meet_config(12.0);
    c.predation.wound_slow = 1.0;
    c.predation.wound_heal_per_s = 0.0;
    let t = tactics_of(&mut c);
    t.resolve_wound_half = 0.02;
    t.chase_max_m = 10.0;
    t.chase_speed = 1.0;
    t.rival_keep_s = 3.0;
    c
}

/// **Rule 1.** A (unwounded, on its heuristic) at x 10 m facing east, B (wound 0.3, of another
/// pack) 3 m east facing it: B yields at once (resolve ~0 against 0.8) and leaves; A holds
/// (1 against 0.8) and chases at its sprint; the moment A first stands in the Chase its wound is
/// set to 0.02, so any assessment it makes after that reads 0.5 against 0.8 and yields. Watched
/// until 1 s after A's meeting with B ends (at most 20 s). A catches B (A's phase goes Fight after
/// its Chase). After the catch, in that meeting: A never yields to B and never displays at it;
/// A has a strike under way at least once (the catch is a bite). From B's yield on, while B's
/// meeting names A it stays yielded (it keeps leaving) and B never strikes. A's meeting ends
/// (the chase ends) within 12 s of the catch. Catches a chaser that re-assesses at the catch
/// (it yields to the hound it ran down: the behaviour before the rule), a catch that re-opens the
/// display, a catch without a bite, and a chase that never ends.
#[test]
fn vh_points_indep_a_won_chase_ends_in_a_bite_never_a_new_assessment() {
    let mut s = Lane::new(160, chase_config());
    let a = s.hound(10.0, EAST, ODOUR[0]);
    let b = s.hound(13.0, WEST, ODOUR[1]);
    s.f.body_mut(b).wound = 0.3;
    let (mut b_yield, mut chase, mut catch, mut a_over) = (None, None, None, None);
    let (mut a_yield, mut display_after, mut bite_after) = (None, None, false);
    let (mut b_back, mut b_struck) = (None, None);
    for _ in 0..ticks(20.0) {
        s.step();
        let now = s.tick();
        let (ma, mb) = (s.meet(a), s.meet(b));
        if b_yield.is_none() && mb.rival == Some(a) && mb.phase == MeetPhase::Yield {
            b_yield = Some(now);
        }
        if ma.rival == Some(b) {
            match ma.phase {
                MeetPhase::Chase if chase.is_none() => {
                    chase = Some(now);
                    s.f.body_mut(a).wound = 0.02;
                }
                MeetPhase::Fight if chase.is_some() && catch.is_none() => catch = Some(now),
                MeetPhase::Yield => {
                    a_yield.get_or_insert((now, ma));
                }
                MeetPhase::Display if catch.is_some() => {
                    display_after.get_or_insert((now, ma));
                }
                _ => {}
            }
            bite_after |= catch.is_some() && s.striking(a);
        } else if catch.is_some() && a_over.is_none() {
            a_over = Some(now);
        }
        if b_yield.is_some() && mb.rival == Some(a) && mb.phase != MeetPhase::Yield {
            b_back.get_or_insert((now, mb));
        }
        if s.striking(b) {
            b_struck.get_or_insert(now);
        }
        if a_over.is_some_and(|t| now >= t + ticks(1.0)) {
            break;
        }
    }
    let yt = b_yield.unwrap_or_else(|| panic!("fixture: the wounded B yields to A (B {:?}, A {:?})", s.meet(b), s.meet(a)));
    let ct = catch.unwrap_or_else(|| panic!("fixture: A chases (from tick {chase:?}) and catches B (A {:?}, B yielded at {yt})", s.meet(a)));
    assert_eq!(a_yield, None, "the winner never yields to the hound it ran down (catch at tick {ct})");
    assert_eq!(display_after, None, "no display after the catch (catch at tick {ct})");
    assert!(bite_after, "the catch is a bite: A strikes after the catch (catch at tick {ct}, A {:?})", s.meet(a));
    assert_eq!(b_back, None, "the caught hound keeps leaving: its meeting with A stays yielded");
    assert_eq!(b_struck, None, "the yielder does not strike back");
    let over = a_over.unwrap_or_else(|| panic!("the chase ends: A's meeting with B ends (A {:?})", s.meet(a)));
    assert!(over <= ct + ticks(12.0), "A's meeting ends within 12 s of the catch ({:.2} s)", (over - ct) as f64 * DT);
}

/// **Rule 1, the exception as stated.** B, held standing by a script 3 m east of A and facing
/// it, holds a yield record naming A made before A's meeting opened (A out of its sight then);
/// B never yields in this meeting (no tactic runs for it). A displays 2 s, chases (B out of
/// touch), and at its first Chase step its wound goes to 0.02 (it reads 0.5 against 0.8 when it
/// assesses). A catches B (Fight after Chase) and, the chase not won in this meeting, assesses at
/// the catch: it yields to B within 3 s of the catch. Catches a rule keyed on any chase, or on a
/// yield record of any age, instead of a yield in this meeting.
#[test]
fn vh_points_indep_a_chase_without_a_yield_in_this_meeting_still_assesses_at_the_catch() {
    let mut s = Lane::new(160, chase_config());
    let b = s.held(13.0, WEST, ODOUR[1]);
    let a = s.hound(33.0, EAST, ODOUR[0]);
    let t0 = s.tick();
    s.f.side_mut(|side| {
        let m = &mut side.hounds.entry(b).or_default().meet;
        m.keep_off = Some((a, t0));
        m.keep_off_seen = [33.0, LANE_Z];
    });
    for _ in 0..4 {
        s.step();
    }
    assert_eq!(s.meet(a).rival, None, "fixture: A (20 m off, past its 12 m sight) meets no one before it is placed");
    s.put(a, 10.0, EAST);
    let (mut chase, mut catch, mut a_yield) = (None, None, None);
    for _ in 0..ticks(10.0) {
        s.step();
        let now = s.tick();
        let ma = s.meet(a);
        if ma.rival != Some(b) {
            continue;
        }
        assert!(ma.since > t0, "fixture: B's record (tick {t0}) is from before A's meeting opened (tick {})", ma.since);
        match ma.phase {
            MeetPhase::Chase if chase.is_none() => {
                chase = Some(now);
                s.f.body_mut(a).wound = 0.02;
            }
            MeetPhase::Fight if chase.is_some() && catch.is_none() => catch = Some(now),
            MeetPhase::Yield if catch.is_some() => {
                a_yield = Some(now);
                break;
            }
            _ => {}
        }
        if catch.is_some_and(|c| now > c + ticks(3.0)) {
            break;
        }
    }
    let ct = catch.unwrap_or_else(|| panic!("fixture: A chases (tick {chase:?}) and catches the standing B (A {:?})", s.meet(a)));
    assert!(a_yield.is_some(), "a chase not won in this meeting assesses at the catch: A yields within 3 s (catch at {ct}, A {:?})", s.meet(a));
}

// ------------------------------------------------------------------ 2. several rivals kept off

/// Rival `k`'s place on the 60 m lane.
fn rival_x(k: usize) -> f64 {
    5.0 + 20.0 * k as f64
}

/// B (on its heuristic, pack 0) parked between rivals, and `n` rivals held standing (packs 1..),
/// `yield_ratio` 1.5, the rest as `edit` sets.
fn rivals_scene(n: usize, edit: impl FnOnce(&mut Tactics)) -> (Lane, u64, Vec<u64>) {
    let mut c = meet_config(6.0);
    let t = tactics_of(&mut c);
    t.yield_ratio = 1.5;
    edit(t);
    let mut s = Lane::new(240, c);
    let rs: Vec<u64> = (0..n).map(|k| s.held(rival_x(k), WEST, ODOUR[k + 1])).collect();
    let b = s.hound(rival_x(0) + 10.0, EAST, ODOUR[0]);
    (s, b, rs)
}

/// B put 10 m east of `rx` (out of every rival's sight) and stepped until it holds no meeting.
fn park(s: &mut Lane, b: u64, rx: f64) {
    s.put(b, rx + 10.0, EAST);
    for _ in 0..ticks(3.0) {
        s.step();
        if s.meet(b).rival.is_none() {
            return;
        }
    }
    panic!("fixture: parked out of sight, B's meeting ends within 3 s ({:?})", s.meet(b));
}

/// B put 3 m east of rival `r` facing it; stepped until it yields to it (3 s at most); parked.
/// The tick it yielded.
fn yield_to(s: &mut Lane, b: u64, r: u64) -> u64 {
    let rx = s.x(r);
    s.put(b, rx + 3.0, WEST);
    for _ in 0..ticks(3.0) {
        s.step();
        let m = s.meet(b);
        if m.rival == Some(r) && m.phase == MeetPhase::Yield {
            let t = s.tick();
            park(s, b, rx);
            return t;
        }
    }
    panic!("fixture: B yields to rival {r} within 3 s (1 against 1.5): {:?}", s.meet(b));
}

/// B put 3 m east of rival `r` facing it for 2 s: whether it opened a meeting with it. Parked
/// after.
fn opens_with(s: &mut Lane, b: u64, r: u64) -> bool {
    let rx = s.x(r);
    s.put(b, rx + 3.0, WEST);
    let mut met = false;
    for _ in 0..ticks(2.0) {
        s.step();
        if s.meet(b).rival == Some(r) {
            met = true;
            break;
        }
    }
    park(s, b, rx);
    met
}

/// **Rule 2, two rivals.** `keep_off_max` 4, `yield_keep_off_s` 60 s. B yields to A, then to C.
/// Placed 3 m from A it opens no meeting with A, nor with C placed 3 m from C; placed 3 m from E
/// (a third rival it never yielded to) it meets E. Catches the single record (the second loss
/// forgets the first: B meets A again) and a keep-off that blocks every hound.
#[test]
fn vh_points_indep_a_hound_keeps_off_both_rivals_it_lost_to() {
    let (mut s, b, rs) = rivals_scene(3, |t| t.keep_off_max = 4);
    let (ra, rc, re) = (rs[0], rs[1], rs[2]);
    yield_to(&mut s, b, ra);
    yield_to(&mut s, b, rc);
    assert!(!opens_with(&mut s, b, ra), "B keeps off A, its first loss, after losing to C: {:?}", s.meet(b));
    assert!(!opens_with(&mut s, b, rc), "B keeps off C, its latest loss: {:?}", s.meet(b));
    assert!(opens_with(&mut s, b, re), "control: B meets E, a rival it never yielded to: {:?}", s.meet(b));
}

/// **Rule 2, each by its own clock.** `yield_keep_off_s` 10 s. B yields to A at t1 and, 5 s
/// later, to C at t2. From t1 + 10.5 s (A's record run out, C's with about 4.5 s to go): placed
/// 3 m from C for 2 s it opens no meeting; then placed 3 m from A it meets it. Catches records
/// that all end with the first (B meets C) and a new yield that restarts every clock (B still
/// keeps off A).
#[test]
fn vh_points_indep_each_keep_off_ends_by_its_own_clock() {
    const KEEP_S: f64 = 10.0;
    let (mut s, b, rs) = rivals_scene(2, |t| {
        t.keep_off_max = 4;
        t.yield_keep_off_s = KEEP_S;
    });
    let (ra, rc) = (rs[0], rs[1]);
    let t1 = yield_to(&mut s, b, ra);
    while s.tick() < t1 + ticks(5.0) {
        s.step();
    }
    let t2 = yield_to(&mut s, b, rc);
    while s.tick() < t1 + ticks(KEEP_S + 0.5) {
        s.step();
    }
    assert!(s.tick() + ticks(2.5) < t2 + ticks(KEEP_S), "fixture: C's record runs past the check of C (tick {}, C's ends {})", s.tick() + ticks(2.5), t2 + ticks(KEEP_S));
    assert!(!opens_with(&mut s, b, rc), "C's record still runs when A's has ended: B keeps off C ({:?})", s.meet(b));
    assert!(s.tick() >= t1 + ticks(KEEP_S), "fixture: A's record has run out");
    assert!(opens_with(&mut s, b, ra), "A's record ended by its own clock: B meets A again ({:?})", s.meet(b));
}

/// **Rule 2, real need ends all.** `yield_keep_off_s` 60 s. B yields to A, then to C; its reserve
/// is then set to 0.1 of its cap (under the 0.3 need line; stomach empty, eating latch on).
/// Placed 3 m from A (its earlier record) it meets it. Catches need that ends only the latest
/// record.
#[test]
fn vh_points_indep_real_need_ends_every_keep_off() {
    let (mut s, b, rs) = rivals_scene(2, |t| t.keep_off_max = 4);
    let (ra, rc) = (rs[0], rs[1]);
    yield_to(&mut s, b, ra);
    yield_to(&mut s, b, rc);
    let a = animal(&s.f, b);
    let cap = crate::body::effective_config(&s.f.config, &a).reserve_of(a.body);
    {
        let mut m = s.f.body_mut(b);
        m.stomach = crate::Stomach::default();
        m.eating = true;
        m.reserve = 0.1 * cap;
    }
    assert!(opens_with(&mut s, b, ra), "in real need B no longer keeps off A, its earlier loss: {:?}", s.meet(b));
}

/// **Rule 2, a cap of 1 is the old single record.** `keep_off_max` 1. B yields to A, then to C:
/// it keeps off C (placed 3 m off, no meeting) and meets A. Catches a cap that is not read (two
/// records held).
#[test]
fn vh_points_indep_a_cap_of_one_keeps_only_the_latest_rival_off() {
    let (mut s, b, rs) = rivals_scene(2, |t| t.keep_off_max = 1);
    let (ra, rc) = (rs[0], rs[1]);
    yield_to(&mut s, b, ra);
    yield_to(&mut s, b, rc);
    assert!(!opens_with(&mut s, b, rc), "B keeps off C, its latest loss: {:?}", s.meet(b));
    assert!(opens_with(&mut s, b, ra), "with room for one record, B meets A, its earlier loss: {:?}", s.meet(b));
}

/// **Rule 2, full: the oldest goes.** `keep_off_max` 2. B yields to A, C and E in that order: it
/// keeps off C and E (no meeting placed 3 m from either) and meets A. Catches a full set that
/// drops the newest (B meets E) and a cap that is not read (B keeps off A).
#[test]
fn vh_points_indep_a_full_set_drops_the_oldest_record() {
    let (mut s, b, rs) = rivals_scene(3, |t| t.keep_off_max = 2);
    let (ra, rc, re) = (rs[0], rs[1], rs[2]);
    yield_to(&mut s, b, ra);
    yield_to(&mut s, b, rc);
    yield_to(&mut s, b, re);
    assert!(!opens_with(&mut s, b, rc), "B keeps off C, its second loss: {:?}", s.meet(b));
    assert!(!opens_with(&mut s, b, re), "B keeps off E, its newest loss: {:?}", s.meet(b));
    assert!(opens_with(&mut s, b, ra), "the oldest record (A) went when the third came: B meets A: {:?}", s.meet(b));
}

/// A meeting as a save from before VH-POINTS wrote it: the fields `Meeting` had then, by name.
#[derive(serde::Serialize)]
struct OldMeeting {
    rival: Option<u64>,
    phase: MeetPhase,
    since: u64,
    chased: bool,
    chase_from: [f64; 2],
    fought: bool,
    seen: [f64; 2],
    seen_tick: u64,
    away: bool,
    keep_off: Option<(u64, u64)>,
    keep_off_seen: [f64; 2],
    ran_off: Option<u64>,
}

/// **Rule 2, an old save.** A meeting written with only the old fields (`keep_off` naming A,
/// yielded now; no meeting held) through the state codec ([`cubarium_voxel::statecodec`], by
/// field name) reads back with that record, and, as B's memory, behaves as one record: placed
/// 3 m from A, B opens no meeting; placed 3 m from C, it meets C. Catches a load that drops the
/// old record or refuses the save, and a record read from the old field that does not bind.
#[test]
fn vh_points_indep_an_old_saves_single_record_loads_and_keeps_its_rival_off() {
    let (mut s, b, rs) = rivals_scene(2, |t| t.keep_off_max = 4);
    let (ra, rc) = (rs[0], rs[1]);
    let now = s.tick();
    let old = OldMeeting {
        rival: None,
        phase: MeetPhase::None,
        since: 0,
        chased: false,
        chase_from: [0.0; 2],
        fought: false,
        seen: [0.0; 2],
        seen_tick: 0,
        away: false,
        keep_off: Some((ra, now)),
        keep_off_seen: [rival_x(0), LANE_Z],
        ran_off: None,
    };
    let bytes = cubarium_voxel::statecodec::encode(&old);
    let m: Meeting = cubarium_voxel::statecodec::decode(&bytes).expect("an old meeting loads");
    assert_eq!((m.keep_off, m.keep_off_seen, m.rival), (old.keep_off, old.keep_off_seen, None), "the old record reads back");
    s.f.side_mut(|side| side.hounds.entry(b).or_default().meet = m);
    assert!(!opens_with(&mut s, b, ra), "the old save's record keeps B off A: {:?}", s.meet(b));
    assert!(opens_with(&mut s, b, rc), "control: B meets C, which no record names: {:?}", s.meet(b));
}

// ------------------------------------------------------------------ 3. calls and foreign ground

/// A marker id no body holds a slot for: a stranger's pack.
const STRANGER: u64 = 999_999;

fn call_knobs(f: &mut Fauna) {
    let c = f.config_mut();
    c.hunt.patrol = false;
    let phys = &mut c.founders[CH.index()];
    let s = &mut phys.senses;
    s.sight_m = 12.0;
    s.sight_night_m = 12.0;
    s.sight_still_fraction = 1.0;
    s.sight_half_angle_deg = 180.0;
    phys.social.as_mut().expect("the Veilhound's social table").mark_cell_m = 2.0;
    let pk = phys.pack.as_mut().expect("the Veilhound's pack table");
    pk.den_radius_m = 1.0;
    pk.rest_radius_m = 0.5;
    pk.pup_feast_m = 3.0;
    pk.follow_radius_m = 10.0;
    let t = &mut pk.tactics;
    t.heed_howl = true;
    t.heed_cue = false;
    t.howl_keep_s = 60.0;
    t.follow_m = 0.5;
    t.search_reserve = 0.7;
    t.border_cross_reserve = NEED;
}

fn site_at((x, z): (f64, f64)) -> Site {
    Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 }
}

fn mark_at(f: &mut Fauna, w: &World, pt: (f64, f64), marker: u64) {
    crate::test_social::mark(f, &w.view(), site_at(pt), marker);
}

/// Hound `h` remembers its pack's regroup howl from `at`, heard now.
fn hear_howl(f: &mut Fauna, h: u64, at: (f64, f64)) {
    let now = f.tick.max(1);
    f.side_mut(|s| {
        let m = s.hounds.entry(h).or_default();
        m.howl = [at.0, at.1];
        m.howl_tick = now;
    });
}

/// Whether `act` turns `id` strictly toward `pt` (from where it stands).
fn turns_to(f: &Fauna, id: u64, act: Actions, pt: (f64, f64)) -> bool {
    let a = animal(f, id);
    let (dx, dz) = cubarium_voxel::WrapM::ring(RING, f64::INFINITY).delta((a.pose.x, a.pose.z), pt);
    let want = dx.atan2(dz);
    ang(a.pose.heading_rad + act.turn, want) < ang(a.pose.heading_rad, want) - 1e-6
}

/// Whether `act` turns `id` toward `pt` or keeps it on that bearing.
fn keeps_bearing(f: &Fauna, id: u64, act: Actions, pt: (f64, f64)) -> bool {
    let a = animal(f, id);
    let (dx, dz) = cubarium_voxel::WrapM::ring(RING, f64::INFINITY).delta((a.pose.x, a.pose.z), pt);
    let want = dx.atan2(dz);
    ang(a.pose.heading_rad + act.turn, want) <= ang(a.pose.heading_rad, want) + 1e-9
}

/// One case of the call scene.
#[derive(Clone, Copy, Default)]
struct Call {
    /// Its reserve share (stomach empty, eating latch on: it searches under 0.7).
    share: f64,
    /// The call's place, from the den centre.
    at: (f64, f64),
    /// A stranger's fresh mark on the call's cell; its own fresh mark there too.
    stranger_there: bool,
    own_there: bool,
    /// A stranger's fresh mark on the cell it stands on.
    stranger_here: bool,
    /// Its own dependent pup stands at the call's place, in its senses. The pup is old enough
    /// to travel (`pup_travel_age_fraction` of `independence_age_s`, still dependent): a mother
    /// of a pup under the travel age is nursing and holds the den (BONDS-STAY,
    /// `crate::pack::holds_den`), a rule that keeps it off the search walk whatever the call.
    pup_there: bool,
}

/// The hound 5 m east of its den facing east (a one-hound pack on the `tactics_tests` arena),
/// the knobs of [`call_knobs`], the case's marks and pup, and the howl from the case's place
/// when `howl`. One decision sample over a held walk east. Returns the decision, its label, the
/// call's place, and the scene (to read the fixture off).
fn call_sample(case: Call, howl: bool) -> ((Actions, &'static str), (f64, f64), Fauna, World, u64) {
    let w = arena(23);
    let flora = Flora::new(FloraConfig::default());
    let mut f = Fauna::new(config());
    call_knobs(&mut f);
    let h = pack(&mut f, &w, 1)[0];
    let den = crate::pack::centre(f.den_of(h).expect("a den"), VOXEL_M);
    place(&mut f, h, den.0 + 5.0, den.1, EAST);
    let cap = crate::body::effective_config(&f.config, &animal(&f, h)).reserve_of(animal(&f, h).body);
    {
        let mut a = animal_mut(&mut f, h);
        a.reserve = case.share * cap;
        a.eating = true;
        a.emergency = false;
        a.stomach = crate::Stomach::default();
    }
    let to = (den.0 + case.at.0, den.1 + case.at.1);
    if case.stranger_there {
        mark_at(&mut f, &w, to, STRANGER);
    }
    if case.own_there {
        mark_at(&mut f, &w, to, h);
    }
    if case.stranger_here {
        let here = (animal(&f, h).pose.x, animal(&f, h).pose.z);
        mark_at(&mut f, &w, here, STRANGER);
    }
    let mut tracks = Vec::new();
    if case.pup_there {
        let p = introduce(&mut f, &w, CH, StartingStores { body: 0.3, reserve: 0.5 });
        let pk = f.config.founder(CH).pack.expect("the Veilhound's pack table");
        // Past the travel age by a second, under independence (the default fraction is 0.5).
        let travel_s = pk.pup_travel_age_fraction * pk.independence_age_s + 1.0;
        assert!(travel_s < pk.independence_age_s, "fixture: a travelling pup is still dependent");
        animal_mut(&mut f, p).age_ticks = ticks(travel_s);
        make_dependent(&mut f, p, h);
        assert!(crate::pack::tactics::pup_travels(&pk, &animal(&f, p)), "fixture: the pup travels");
        assert!(!crate::pack::holds_den(&f, &animal(&f, h)), "fixture: its mother does not hold the den");
        place(&mut f, p, to.0, to.1, WEST);
        drive(&mut f, p, 0.0, false);
        assert!(crate::social::dependent(f.config(), &animal(&f, p)), "fixture: a dependent pup");
        tracks.push(seen(&f, h, p, class::KIN));
    }
    set_percept(&mut f, h, &tracks);
    if howl {
        hear_howl(&mut f, h, to);
    }
    let d = decide_walking(&mut f, &w, &flora, h);
    (d, to, f, w, h)
}

/// The howl's place in the plain cases: 5 m from the hound, 37 degrees left of its heading
/// (inside the steer's walking cone, so a walk toward it both turns and steps).
const CALL_AT: (f64, f64) = (9.0, 3.0);

/// **Rule 3, own or unmarked ground: the walk as before.** A hungry hound (reserve 0.6, minding
/// borders) on unmarked ground, the howl from 5 m off on (a) unmarked ground, (b) a cell a
/// stranger and the hound itself both marked now (its own ground by the existing test): each
/// time it walks to the howl (labelled `search`, a step forward, turning toward it), unlike its
/// decision without the howl. Catches over-blocking (any mark, or any call, stops the walk).
#[test]
fn vh_points_indep_on_own_or_unmarked_ground_the_howl_walk_goes_ahead() {
    for (name, case) in [
        ("unmarked", Call { share: 0.6, at: CALL_AT, ..Call::default() }),
        ("own marks over a stranger's", Call { share: 0.6, at: CALL_AT, stranger_there: true, own_there: true, ..Call::default() }),
    ] {
        let ((act, label), to, f, w, h) = call_sample(case, true);
        let a = animal(&f, h);
        assert!(!crate::pack::foreign_at(&f, &a, to, &w.view()) && !crate::pack::foreign_to(&f, &a, a.site, &w.view()), "fixture ({name}): neither place reads foreign");
        let (none, ..) = call_sample(case, false);
        assert_eq!(label, "search", "{name}: it walks to the howl ({act:?})");
        assert!(act.forward > 0.0 && turns_to(&f, h, act, to), "{name}: it steps and turns toward the howl ({act:?})");
        assert_ne!((act, label), none, "{name}: the howl changes what it does");
    }
}

/// **Rule 3, a foreign call place.** The same hound, the howl's cell marked now by a stranger
/// only: well stocked (0.6, at or over the 0.3 line) it does exactly what it does without the
/// howl. In real need (0.2, under the line) it walks to it (turns toward it, unlike without the
/// howl). Catches a check of the ground it stands on only (the destination ignored) and a block
/// that ignores real need.
#[test]
fn vh_points_indep_a_howl_from_foreign_ground_is_not_walked_to_unless_in_real_need() {
    let case = Call { share: 0.6, at: CALL_AT, stranger_there: true, ..Call::default() };
    let (with, to, f, w, h) = call_sample(case, true);
    let a = animal(&f, h);
    assert!(crate::pack::foreign_at(&f, &a, to, &w.view()) && !crate::pack::foreign_to(&f, &a, a.site, &w.view()), "fixture: the howl's place reads foreign, its own does not");
    let (without, ..) = call_sample(case, false);
    assert_eq!(with, without, "minding borders, it does what it would without the howl");
    assert!(!turns_to(&f, h, with.0, to), "fixture: without the howl it does not turn toward it ({with:?})");

    let need = Call { share: 0.2, ..case };
    let ((act, label), to, f, _, h) = call_sample(need, true);
    let (without, ..) = call_sample(need, false);
    assert!(turns_to(&f, h, act, to) && label == "search", "in real need it walks to the howl across ({act:?}, {label})");
    assert_ne!((act, label), without, "in real need the howl changes what it does");
}

/// **Rule 3, standing on foreign ground.** The hound's own cell marked now by a stranger, the
/// howl's place unmarked: it does exactly what it does without the howl (the patrol's
/// keep-off). Catches a check of the call's place only.
#[test]
fn vh_points_indep_a_hound_on_foreign_ground_does_not_walk_to_a_howl() {
    let case = Call { share: 0.6, at: CALL_AT, stranger_here: true, ..Call::default() };
    let (with, to, f, w, h) = call_sample(case, true);
    let a = animal(&f, h);
    assert!(crate::pack::foreign_to(&f, &a, a.site, &w.view()) && !crate::pack::foreign_at(&f, &a, to, &w.view()), "fixture: it stands on foreign ground, the howl's place is not");
    let (without, ..) = call_sample(case, false);
    assert_eq!(with, without, "on foreign ground it does what it would without the howl");
}

/// **Rule 3, the den exception.** The howl from 0.9 m off the den centre (inside the 1 m den
/// radius) in a cell next to the den's that a stranger marked now (the den's own cell unmarked):
/// the hound, on unmarked ground 5 m east, walks to it (labelled `search`, turning toward it),
/// unlike its decision without the howl. Catches a missing den exception.
#[test]
fn vh_points_indep_a_howl_at_its_own_den_is_walked_to_on_marked_ground() {
    let mut chosen = None;
    for off in [(0.9, 0.0), (-0.9, 0.0), (0.0, 0.9), (0.0, -0.9)] {
        let case = Call { share: 0.6, at: off, stranger_there: true, ..Call::default() };
        let (_, to, f, w, h) = call_sample(case, false);
        let a = animal(&f, h);
        let den = f.den_of(h).expect("a den");
        if crate::pack::foreign_at(&f, &a, to, &w.view()) && !crate::pack::foreign_to(&f, &a, den, &w.view()) {
            chosen = Some(case);
            break;
        }
    }
    let case = chosen.expect("fixture: a point within 0.9 m of the den centre lies in a cell other than the den's");
    let ((act, label), to, f, _, h) = call_sample(case, true);
    let (without, ..) = call_sample(case, false);
    assert!(label == "search" && turns_to(&f, h, act, to), "a howl at its den is walked to on marked ground ({act:?}, {label})");
    assert_ne!((act, label), without, "the howl at its den changes what it does");
}

/// **Rule 3, the young exception.** The howl's cell marked now by a stranger, the hound's own
/// dependent pup standing at the howl's place and in its senses: it walks to the howl (labelled
/// `search`, turning toward it), unlike its decision in the same scene without the howl.
/// Catches a missing young exception.
#[test]
fn vh_points_indep_a_howl_by_its_own_dependent_young_is_walked_to_on_marked_ground() {
    let case = Call { share: 0.6, at: CALL_AT, stranger_there: true, pup_there: true, ..Call::default() };
    let ((act, label), to, f, w, h) = call_sample(case, true);
    let a = animal(&f, h);
    assert!(crate::pack::foreign_at(&f, &a, to, &w.view()), "fixture: the howl's place reads foreign");
    let (without, ..) = call_sample(case, false);
    assert_ne!((act, label), without, "with its dependent young there, the howl changes what it does ({act:?}, {label})");
    assert!(label == "search" && turns_to(&f, h, act, to), "it walks to its young's howl ({act:?}, {label})");
}

/// **Rule 3, the den holder's howl walk.** A carrier near term holding the den (at its centre,
/// hungry at half its reserve), the howl from 2 m east (beyond the 1 m den radius, inside the
/// 3 m `pup_feast_m` ring): unmarked, it walks to it (labelled `feed`, turning toward it); with
/// the howl's cell marked now by a stranger, it does exactly what it does without the howl.
/// Catches the den holder's walk left out of the rule.
#[test]
fn vh_points_indep_the_den_holder_does_not_walk_to_a_howl_on_foreign_ground() {
    let holder = |stranger: bool, howl: bool| {
        let (w, flora, mut f, hs, den) = whelping(1, 0.5);
        call_knobs(&mut f);
        let b = hs[0];
        assert!(crate::pack::holds_den(&f, &animal(&f, b)), "fixture: it holds the den");
        let to = (den.0 + 2.0, den.1);
        if stranger {
            mark_at(&mut f, &w, to, STRANGER);
            let a = animal(&f, b);
            assert!(crate::pack::foreign_at(&f, &a, to, &w.view()) && !crate::pack::foreign_to(&f, &a, a.site, &w.view()), "fixture: the howl's place reads foreign, the den does not");
        }
        set_percept(&mut f, b, &[]);
        if howl {
            hear_howl(&mut f, b, to);
        }
        let d = decide_walking(&mut f, &w, &flora, b);
        (d, f, b, to)
    };
    let ((act, label), f, b, to) = holder(false, true);
    assert!(label == "feed" && act.forward > 0.0 && keeps_bearing(&f, b, act, to), "control: unmarked, the den holder walks to the howl ({act:?}, {label})");
    let (with, ..) = holder(true, true);
    let (without, ..) = holder(true, false);
    assert_eq!(with, without, "on foreign ground the den holder does what it would without the howl");
}
