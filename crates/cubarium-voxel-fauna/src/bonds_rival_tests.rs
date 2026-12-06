//! **BONDS-RIVAL: a meeting goes on until one side yields, also at a carcass** (Wrysk 2026-12-06,
//! offered "the meeting goes on until one side yields, the loser leaves and the winner eats; a
//! hound keeps track of a rival it has just fought even when it cannot see it for a moment",
//! answered "1"; `/build/scratch/BONDS/brief-rival.md`).
//!
//! The rule under test ([`crate::pack::tactics::Tactics::rival_keep_s`]): a hound in a meeting it
//! has not yielded that no longer senses its rival keeps the meeting for `rival_keep_s` from the
//! tick it last sensed it, turning to face where it last sensed it; past that, with the rival
//! truly gone, the meeting ends as before. The meeting comes before eating.
//!
//! Every knob a case relies on is set here (the meeting knobs of `bonds_indep5_tests.rs`); no
//! shipped default is asserted. Whole ticks (`Fauna::step_with`), the predation fixture's 12 m
//! plain, the day clock off, every Veilhound awake on its own heuristic with a neutral
//! temperament unless a case drives it.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, clock_off, drive, introduce};
use crate::pack::tactics::{MeetPhase, Meeting};
use crate::{Activity, Command, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{DT, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const VH: Founder = Founder::Chorister;
/// The lineage of the dead body laid (not the Veilhound's own, which it leaves).
const PREY: Founder = Founder::Loftstrider;
/// Far more organic matter than two hounds eat in a watch.
const CARCASS_ORGANIC: f64 = 3.0;
const LANE_Z: f64 = 1.625;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

/// The meeting knobs (as `bonds_indep5_tests.rs`): meetings from 3 m, a `display_s` display, a
/// 3 m chase at walking pace, touch within 2.5 m; the den and young off; each grown hound weighs
/// 1, age adds nothing; a hound under 0.3 of the adult length looks young; a wound of 0.5 halves
/// resolve; a rival met before moves it by half; yields under 0.5 × the other side; the rival
/// kept `keep_s`.
fn config(keep_s: f64, display_s: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = Activity::Always;
    let mut pk = c.founders[VH.index()].pack.expect("the Veilhound has a pack table");
    let mut so = c.founders[VH.index()].social.expect("the Veilhound has a social table");
    {
        let t = &mut pk.tactics;
        t.meet_m = 3.0;
        t.display_s = display_s;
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
        t.rival_keep_s = keep_s;
    }
    pk.den_radius_m = 1.0;
    pk.close_in_m = 2.5;
    pk.independence_age_s = 1000.0;
    pk.founder_age_min = 0.0;
    so.familiar_level = 0.25;
    so.group_level = 0.5;
    so.bond_drop = 0.05;
    so.familiar_after_days = 5.0;
    so.bond_near_m = 4.0;
    c.founders[VH.index()].pack = Some(pk);
    c.founders[VH.index()].social = Some(so);
    c
}

fn fauna(c: FaunaConfig) -> Fauna {
    let mut f = Fauna::new(c);
    f.set_births_enabled(false);
    f
}

fn put(f: &mut Fauna, id: u64, (x, z): (f64, f64), heading_rad: f64) {
    let mut a = f.body_mut(id);
    a.pose = crate::Pose { x, z, heading_rad, y_m: crate::surface_m(SURFACE_Y, VOXEL_M) };
    a.site = Site { x: (x / VOXEL_M).floor() as u32, y: SURFACE_Y, z: (z / VOXEL_M).floor() as u32 };
}

/// A full-size grown hound, no den, no bonds, on its own rules, at `(x, LANE_Z)` facing `heading`.
fn hound(f: &mut Fauna, w: &World, x: f64, heading: f64) -> u64 {
    let id = introduce(f, w, VH, StartingStores { body: 1.0, reserve: 1.0 });
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
    put(f, id, (x, LANE_Z), heading);
    id
}

fn meet(f: &Fauna, id: u64) -> Meeting {
    f.side().hounds.get(&id).map(|h| h.meet).unwrap_or_default()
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

fn wound(f: &Fauna, id: u64) -> f64 {
    f.view().animal(id).map_or(f64::NAN, |a| a.wound)
}

fn stomach(f: &Fauna, id: u64) -> f64 {
    f.view().animal(id).map_or(f64::NAN, |a| a.stomach.organic())
}

/// Empty stomach, eating latch on, reserve at half its cap.
fn hungry(f: &mut Fauna, id: u64) {
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let mut m = f.body_mut(id);
    m.stomach = crate::Stomach::default();
    m.stomach.pools[crate::Food::Carrion.index()] = Taken::default();
    m.eating = true;
    m.reserve = 0.5 * cap;
}

/// Kept hungry without touching what it ate: the latch on and the reserve at half its cap.
fn keep_hungry(f: &mut Fauna, id: u64) {
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let mut m = f.body_mut(id);
    m.eating = true;
    m.reserve = 0.5 * cap;
}

fn carcass_left(f: &Fauna, c: u64) -> f64 {
    f.view().remains.iter().find(|r| r.id == c).map_or(0.0, |r| r.held.organic)
}

// ------------------------------------------------------------------ (a) the carcass scene

#[derive(Debug, Default)]
struct Scene {
    first_meeting_s: Option<f64>,
    first_fight_s: Option<f64>,
    first_hit_s: Option<f64>,
    /// The first to yield, when (s), and both wounds then (loser, winner).
    yield_at: Option<(u64, f64, f64, f64)>,
    /// A tick, before the first yield and after both named the other, at which either hound's
    /// meeting no longer named the other (the meeting dropped).
    dropped: Option<(f64, u64, Meeting)>,
    /// The first tick (s, who, how much) a hound's stomach rose across a tick at both ends of
    /// which its own meeting was on and not yielded (display, chase or fight).
    fed_in_meeting: Option<(f64, u64, f64)>,
    /// The other one yielded too (at any time), and when it first did.
    both_yielded: bool,
    second_yield_s: Option<f64>,
    /// After a double yield: the gap between the two then, and the most within 10 s of it.
    draw_gap_at: f64,
    draw_max_gap: f64,
    /// The loser's stomach rose after its yield (it ate there).
    loser_ate_after: f64,
    loser_alive: bool,
    loser_least_carcass_gap_after: f64,
    loser_end_carcass_gap: f64,
    winner_ate_after: f64,
    carcass_taken_after: f64,
    winner_first_bite_after_s: Option<f64>,
    end_wounds: (f64, f64),
}

fn on_unyielded(m: Meeting) -> bool {
    matches!(m.phase, MeetPhase::Display | MeetPhase::Chase | MeetPhase::Fight)
}

/// Two full-size hungry hounds of different packs (no ties: strangers), 1.2 m apart facing each
/// other with a fresh carcass halfway between them (the scene of the probe that found the
/// back-to-back eating), kept hungry (latch on, half reserve) every tick; `secs` of whole ticks.
/// `old_a`: `Some(r)` makes A old (aged a tick past `old_age` 2 × the 1000 s independence age,
/// B aged 0) with `resolve_old` r; `None` leaves both alike (the even scene). With `probe`, a
/// line per phase change and per 0.5 s after the first yield (a temporary probe).
fn carcass_scene(seed: u64, keep_s: f64, old_a: Option<f64>, secs: f64, probe: bool) -> (Scene, u64, u64, f64) {
    let w = clock_off(seed);
    let mut c = config(keep_s, 2.0);
    if let Some(r) = old_a {
        c.founders[VH.index()].pack.as_mut().expect("pack").tactics.resolve_old = r;
    }
    let mut f = fauna(c);
    let a = hound(&mut f, &w, 5.525, EAST);
    let b = hound(&mut f, &w, 6.725, WEST);
    if old_a.is_some() {
        let old_s = 2.0 * f.config().founders[VH.index()].pack.expect("pack").independence_age_s;
        f.body_mut(a).age_ticks = (old_s / DT).ceil() as u64 + 1;
        f.body_mut(b).age_ticks = 0;
    }
    let c = f.lay_remains(Site { x: (6.125 / VOXEL_M) as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M) as u32 }, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a carcass");
    let c_at = {
        let r = f.view().remains.iter().find(|r| r.id == c).expect("laid").pose;
        (r.x, r.z)
    };
    hungry(&mut f, a);
    hungry(&mut f, b);
    let mut flora = Flora::new(FloraConfig::default());
    let mut s = Scene { loser_least_carcass_gap_after: f64::INFINITY, ..Scene::default() };
    let h0 = f.ledger.hits_by_founder[VH.index()];
    let mut both_named = false;
    let mut at_yield: Option<(f64, f64, f64)> = None; // loser stomach, winner stomach, carcass
    let mut last = (meet(&f, a), meet(&f, b));
    for k in 0..ticks(secs) {
        for id in [a, b] {
            if alive(&f, id) {
                keep_hungry(&mut f, id);
            }
        }
        let before = [(a, meet(&f, a), stomach(&f, a)), (b, meet(&f, b), stomach(&f, b))];
        f.step_with(&w, &mut flora, 1);
        let t_s = (k + 1) as f64 * DT;
        let (ma, mb) = (meet(&f, a), meet(&f, b));
        for (id, m0, st0) in before {
            let rise = stomach(&f, id) - st0;
            if s.fed_in_meeting.is_none() && on_unyielded(m0) && on_unyielded(meet(&f, id)) && rise > 1e-12 {
                s.fed_in_meeting = Some((t_s, id, rise));
            }
        }
        if probe {
            let changed = (ma.phase, ma.rival, mb.phase, mb.rival) != (last.0.phase, last.0.rival, last.1.phase, last.1.rival);
            let tick_line = s.yield_at.is_some() && (k + 1) % ticks(0.5) == 0;
            if changed || tick_line {
                let (pa, pb) = (pos(&f, a), pos(&f, b));
                eprintln!(
                    "PROBE t {t_s:.2}{} A ({:.2},{:.2}) {:?}/{:?} st {:.4} w {:.3} cg {:.2} | B ({:.2},{:.2}) {:?}/{:?} st {:.4} w {:.3} cg {:.2} | ab {:.2} carcass {:.4} meetings {} yields {}",
                    if changed { " *" } else { "" },
                    pa.0, pa.1, ma.phase, ma.rival, stomach(&f, a), wound(&f, a), gap(&w, pa, c_at),
                    pb.0, pb.1, mb.phase, mb.rival, stomach(&f, b), wound(&f, b), gap(&w, pb, c_at),
                    gap(&w, pa, pb), carcass_left(&f, c), f.ledger.meetings, f.ledger.meeting_yields,
                );
            }
            last = (ma, mb);
        }
        if s.first_meeting_s.is_none() && (ma.rival == Some(b) || mb.rival == Some(a)) {
            s.first_meeting_s = Some(t_s);
        }
        if s.first_fight_s.is_none() && (ma.phase == MeetPhase::Fight || mb.phase == MeetPhase::Fight) {
            s.first_fight_s = Some(t_s);
        }
        if s.first_hit_s.is_none() && f.ledger.hits_by_founder[VH.index()] > h0 {
            s.first_hit_s = Some(t_s);
        }
        let named = |m: Meeting, o: u64| m.rival == Some(o) && m.phase != MeetPhase::None;
        let yielded = [(a, ma), (b, mb)].into_iter().find(|(_, m)| m.phase == MeetPhase::Yield).map(|(id, _)| id);
        if s.yield_at.is_none() {
            if let Some(l) = yielded {
                let wn = if l == a { b } else { a };
                s.yield_at = Some((l, t_s, wound(&f, l), wound(&f, wn)));
                at_yield = Some((stomach(&f, l), stomach(&f, wn), carcass_left(&f, c)));
            } else if both_named && s.dropped.is_none() {
                for (id, m, o) in [(a, ma, b), (b, mb, a)] {
                    if !named(m, o) {
                        s.dropped = Some((t_s, id, m));
                    }
                }
            } else if alive(&f, a) && alive(&f, b) && named(ma, b) && named(mb, a) {
                both_named = true;
            }
        }
        if let (Some((l, ..)), Some((l0, w0, c0))) = (s.yield_at, at_yield) {
            let wn = if l == a { b } else { a };
            if meet(&f, wn).phase == MeetPhase::Yield && !s.both_yielded {
                s.both_yielded = true;
                s.second_yield_s = Some(t_s);
                if alive(&f, a) && alive(&f, b) {
                    s.draw_gap_at = gap(&w, pos(&f, a), pos(&f, b));
                }
            }
            if let Some(t2) = s.second_yield_s
                && t_s <= t2 + 10.0
                && alive(&f, a)
                && alive(&f, b)
            {
                s.draw_max_gap = s.draw_max_gap.max(gap(&w, pos(&f, a), pos(&f, b)));
            }
            if alive(&f, l) {
                s.loser_ate_after = s.loser_ate_after.max(stomach(&f, l) - l0);
                s.loser_least_carcass_gap_after = s.loser_least_carcass_gap_after.min(gap(&w, pos(&f, l), c_at));
            }
            if alive(&f, wn) {
                let ate = stomach(&f, wn) - w0;
                if ate > 1e-12 && s.winner_first_bite_after_s.is_none() {
                    s.winner_first_bite_after_s = Some(t_s);
                }
                s.winner_ate_after = s.winner_ate_after.max(ate);
            }
            s.carcass_taken_after = c0 - carcass_left(&f, c);
        }
    }
    if let Some((l, ..)) = s.yield_at {
        s.loser_alive = alive(&f, l);
        if s.loser_alive {
            s.loser_end_carcass_gap = gap(&w, pos(&f, l), c_at);
        }
        let wn = if l == a { b } else { a };
        s.end_wounds = (wound(&f, l), wound(&f, wn));
    }
    let len = crate::body_of(f.config(), &animal(&f, a)).map_or(f64::NAN, |g| g.length_m);
    eprintln!("BONDS-RIVAL carcass scene (seed {seed}, rival_keep_s {keep_s}, old A {old_a:?}, {secs} s; A {a}, B {b}; length {len} m): {s:?}");
    (s, a, b, len)
}

/// The resolve_old of the decisive scene: old A reads 1 + 0.75 = 1.75, and B reads it so.
const OLD: f64 = 0.75;

/// **(a) The carcass scene ends with one hound yielded and gone from the carcass and the other
/// eating** (the decision: "the meeting goes on until one side yields, the loser leaves and the
/// winner eats"). Made decisive by age (the rules count an old hound more on both sides): A old
/// with `resolve_old` 0.75, B young. Worked by hand on the knobs: A reads 1.75 against B's 1, B
/// reads 1 against A's 1.75; resolve × 0.5^(wound / 0.5); yield under 0.5 × the other side. So
/// unhurt neither yields (1 ≥ 0.875, 1.75 ≥ 0.5); B yields once its wound passes
/// 0.5 × log2(1 / 0.875) ≈ 0.096 (one bite), A only past 0.5 × log2(1.75 / 0.5) ≈ 0.904. With
/// the rival kept 3 s through a loss of the senses:
/// - from the moment both name the other until the first yield, neither meeting drops, and no
///   hound feeds across a tick its meeting is on unyielded (the meeting outranks eating);
/// - B is the one that yields; A never yields;
/// - after the yield B, if alive, takes nothing more from the carcass and ends farther than a
///   body length from it; A eats from it (its stomach rises and the carcass loses matter).
#[test]
fn bonds_rival_at_a_carcass_one_yields_and_leaves_and_the_other_eats() {
    let (s, a, b, len) = carcass_scene(5701, 3.0, Some(OLD), 90.0, false);
    let Some((loser, at, lw, ww)) = s.yield_at else { panic!("one hound yields within 90 s: {s:?}") };
    assert!(s.dropped.is_none(), "the meeting does not drop before a yield: {:?} ({s:?})", s.dropped);
    assert!(s.fed_in_meeting.is_none(), "no hound feeds while its meeting is on unyielded: {:?}", s.fed_in_meeting);
    assert_eq!(loser, b, "the young B yields (at {at} s wounded {lw}; old A's wound {ww}); A is {a}: {s:?}");
    assert!(!s.both_yielded, "old A never yields: {s:?}");
    if s.loser_alive {
        assert!(s.loser_ate_after <= 1e-12, "the loser takes nothing from the carcass after its yield (ate {})", s.loser_ate_after);
        assert!(s.loser_end_carcass_gap > len, "the loser ends away from the carcass ({} m, a body length {len} m)", s.loser_end_carcass_gap);
    }
    assert!(s.winner_ate_after > 0.0 && s.carcass_taken_after > 0.0, "the winner eats after the yield (stomach +{}, carcass -{})", s.winner_ate_after, s.carcass_taken_after);
}

/// **(a′) The even scene: two alike hounds at the carcass.** Equal resolve, so the first
/// exchange decides, and a mutual bite can wound both past the yield line at once: a draw. What
/// the decision and the rules imply whatever the outcome:
/// - one of them yields within 90 s (a wound over 0.5 makes either yield; the meeting does not
///   end unyielded while both are there);
/// - from the moment both name the other until the first yield, neither meeting drops, and no
///   hound feeds across a tick its meeting is on unyielded;
/// - after a double yield both break off: a yielder goes on until it is `meet_m` (3 m) from
///   where it last sensed the other, the other going its own way, so within 10 s the two stand
///   at least 0.9 × 3 m apart (0.3 m for a controller period's movement unsensed).
///
/// The rest (who eats after, where each ends) is printed, not asserted; the same scene with the
/// rival not kept (the behaviour the decision overruled) is printed for the record only.
#[test]
fn bonds_rival_even_scene_at_a_carcass() {
    let (s, ..) = carcass_scene(5701, 3.0, None, 90.0, false);
    assert!(s.yield_at.is_some(), "one hound yields within 90 s: {s:?}");
    assert!(s.dropped.is_none(), "the meeting does not drop before a yield: {:?} ({s:?})", s.dropped);
    assert!(s.fed_in_meeting.is_none(), "no hound feeds while its meeting is on unyielded: {:?}", s.fed_in_meeting);
    if s.both_yielded {
        assert!(s.draw_max_gap >= 0.9 * 3.0, "after a double yield both break off ({} m apart then, at most {} m within 10 s)", s.draw_gap_at, s.draw_max_gap);
    }
    let _ = carcass_scene(5701, 0.0, None, 90.0, false);
}

/// TEMPORARY PROBE (BONDS-RIVAL-FIX; remove once read): the even scene's timeline after the
/// first yield, every 0.5 s and at each phase change. Asserts nothing.
#[test]
fn bonds_rival_probe_even_scene_timeline() {
    let _ = carcass_scene(5701, 3.0, None, 90.0, true);
}

// ------------------------------------------------------------------ (b), (c) the hold

/// A at 5.125 m facing east, B 2 m east facing it, both full size and unhurt (1 against 1: neither
/// yields under 0.5 × 1); a 30 s display (A stands facing B throughout the watch); B driven
/// standing (forward 0, feed off: it runs no tactic of its own). Steps until A names B in a
/// meeting.
fn standoff(seed: u64, keep_s: f64) -> (World, Fauna, Flora, u64, u64) {
    let w = clock_off(seed);
    let mut f = fauna(config(keep_s, 30.0));
    let a = hound(&mut f, &w, 5.125, EAST);
    let b = hound(&mut f, &w, 7.125, WEST);
    drive(&mut f, b, 0.0, false);
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..ticks(1.0) {
        f.step_with(&w, &mut flora, 1);
        if meet(&f, a).rival == Some(b) {
            break;
        }
    }
    assert_eq!(meet(&f, a).rival, Some(b), "fixture: A meets B");
    assert_eq!(meet(&f, a).phase, MeetPhase::Display, "fixture: A displays");
    (w, f, flora, a, b)
}

/// B stepped 2 m behind A (out of its sight, standing silent) for `behind_s`, then put back in
/// front; 1 s more. Returns, per tick from the step behind, whether A's meeting named B, and the
/// count of meetings begun over the whole watch and A's meeting at the end.
fn behind_case(seed: u64, keep_s: f64, behind_s: f64) -> (Vec<bool>, u64, Meeting, Meeting) {
    let (w, mut f, mut flora, a, b) = standoff(seed, keep_s);
    let m0 = meet(&f, a);
    let meetings0 = f.ledger.meetings;
    put(&mut f, b, (3.125, LANE_Z), EAST);
    let mut named = Vec::new();
    for k in 0..ticks(behind_s + 1.0) {
        if k == ticks(behind_s) {
            put(&mut f, b, (7.125, LANE_Z), WEST);
        }
        f.step_with(&w, &mut flora, 1);
        let m = meet(&f, a);
        named.push(m.rival == Some(b) && m.phase != MeetPhase::None);
    }
    (named, f.ledger.meetings - meetings0, m0, meet(&f, a))
}

/// **(b) A rival that steps behind the hound for less than the hold is still its rival.** B
/// stands 2 m behind A for 1 s, under the 3 s hold, then back in front: A names B in its meeting
/// at every tick, and it is the same meeting (begun at the same tick; no meeting begun). Against
/// the fixture: with the rival not kept (`rival_keep_s` 0) A's meeting drops while B stands
/// behind — B there is truly out of A's senses.
#[test]
fn bonds_rival_a_rival_behind_for_less_than_the_hold_is_still_its_rival() {
    let (named, begun, m0, m1) = behind_case(5711, 3.0, 1.0);
    assert!(named.iter().all(|&n| n), "A names B at every tick (first lapse at tick {:?} of the watch)", named.iter().position(|&n| !n));
    assert_eq!(begun, 0, "no meeting begun: the same one goes on");
    assert_eq!(m1.since, m0.since, "the same meeting (begun at tick {}, now {:?})", m0.since, m1);
    let (named0, _, _, _) = behind_case(5711, 0.0, 1.0);
    assert!(named0[..ticks(1.0)].iter().any(|&n| !n), "fixture: with no hold, B behind A is out of its senses and the meeting drops");
}

/// **(c) With the rival removed from the world, the meeting ends after the hold.** In the
/// [`standoff`] with the rival kept 2 s, B is taken off the world (a frontend's undo: no body, no
/// corpse). A senses B at most once per controller period, so its last sensing of B is at most
/// one period before the removal: A's meeting still names B at every tick until 2 s less two
/// periods after the removal, and has ended (no meeting) by 2 s plus two periods.
#[test]
fn bonds_rival_with_the_rival_gone_the_meeting_ends_after_the_hold() {
    let keep = 2.0;
    let (w, mut f, mut flora, a, b) = standoff(5721, keep);
    let period = f.config().manifest(VH).controller_period_s;
    let site = animal(&f, b).site;
    assert!(f.apply(&w, Command::Remove { x: i64::from(site.x), z: site.z }), "fixture: B removed");
    assert!(!alive(&f, b) && alive(&f, a), "fixture: B gone, A here");
    let mut ended_at = None;
    for k in 0..ticks(keep + 1.0) {
        f.step_with(&w, &mut flora, 1);
        let t_s = (k + 1) as f64 * DT;
        let m = meet(&f, a);
        let on = m.rival == Some(b) && m.phase != MeetPhase::None;
        if t_s <= keep - 2.0 * period {
            assert!(on, "{t_s} s after B left: A's meeting still names B ({m:?})");
        }
        if !on && ended_at.is_none() {
            ended_at = Some(t_s);
        }
    }
    let end = ended_at.expect("the meeting ends");
    assert!(end <= keep + 2.0 * period, "ended {end} s after B left (the hold {keep} s, period {period} s)");
    assert_eq!(meet(&f, a).phase, MeetPhase::None, "no meeting at the end");
}
