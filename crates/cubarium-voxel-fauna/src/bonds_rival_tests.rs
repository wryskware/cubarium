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
//! **BONDS-RIVAL-MEAT** (Wrysk 2026-12-06: "1, mouth on the meat adds resolve";
//! `/build/scratch/BONDS/brief-rival-meat.md`): a hound with its mouth on the meat adds
//! [`crate::pack::tactics::Tactics::resolve_meat`] to its own side, and an opponent that sees it
//! so adds it to the other side, so whoever is back on the carcass first holds it.
//!
//! **BONDS-RIVAL-MEAT3** (the parent's rules on Wrysk's standing go, 2026-12-06;
//! `/build/scratch/BONDS/brief-rival-meat3.md`): a hound that yielded keeps off the one it yielded
//! to for [`crate::pack::tactics::Tactics::yield_keep_off_s`] (not within `meet_m` of it while it
//! senses it; its real need ends it); a draw (both sides of one meeting yield) leaves neither a
//! rival it lost to or beat; a hound standing in the chase does not yield.
//!
//! Every knob a case relies on is set here (the meeting knobs of `bonds_indep5_tests.rs`); no
//! shipped default is asserted. Whole ticks (`Fauna::step_with`), the predation fixture's 12 m
//! plain, the day clock off, every Veilhound awake on its own heuristic with a neutral
//! temperament unless a case drives it.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, clock_off, drive, introduce};
use crate::bonds::BondKind;
use crate::pack::tactics::{MeetPhase, Meeting};
use crate::{Activity, Command, Departure, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel::{DT, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site, Taken};

const VH: Founder = Founder::Chorister;
/// The lineage of the dead body laid (not the Veilhound's own, which it leaves).
const PREY: Founder = Founder::Loftstrider;
/// Far more organic matter than two hounds eat in a watch.
const CARCASS_ORGANIC: f64 = 3.0;
const LANE_Z: f64 = 1.625;
/// The fixture's `meet_m`.
const MEET_M: f64 = 3.0;
/// A keep-off longer than any watch here.
const LONG_KEEP_OFF_S: f64 = 1000.0;
/// The fixture's real-need line (`border_cross_reserve`), and a reserve share under it.
const NEED_LINE: f64 = 0.3;
const NEED_RESERVE: f64 = 0.1;

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

/// The meeting knobs (as `bonds_indep5_tests.rs`): meetings from 3 m, a `display_s` display, a
/// 3 m chase at walking pace, touch within 2.5 m; the den and young off; each grown hound weighs
/// 1, age adds nothing; a hound under 0.3 of the adult length looks young; a wound of 0.5 halves
/// resolve; a rival met before moves it by half; yields under 0.5 × the other side; the rival
/// kept `keep_s`; the mouth on the meat adds `meat`; a yielder keeps off `keep_off_s`, ended by
/// a reserve under 0.3 of its cap.
fn config(keep_s: f64, display_s: f64, meat: f64, keep_off_s: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    c.founders[VH.index()].active = Activity::Always;
    let mut pk = c.founders[VH.index()].pack.expect("the Veilhound has a pack table");
    let mut so = c.founders[VH.index()].social.expect("the Veilhound has a social table");
    {
        let t = &mut pk.tactics;
        t.meet_m = MEET_M;
        t.display_s = display_s;
        t.chase_max_m = 3.0;
        t.chase_speed = 0.0;
        t.yield_ratio = 0.5;
        t.resolve_den = 0.0;
        t.resolve_young = 0.0;
        t.resolve_meat = meat;
        t.resolve_ally = 1.0;
        t.resolve_old = 0.0;
        t.old_age = 2.0;
        t.resolve_wound_half = 0.5;
        t.rival_factor = 0.5;
        t.young_length_fraction = 0.3;
        t.rival_keep_s = keep_s;
        t.yield_keep_off_s = keep_off_s;
        t.border_cross_reserve = NEED_LINE;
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
/// It carries an odour of its own (one key, its own label: BONDS-ODOUR), so any two made here
/// are strangers by odour, never packmates.
fn hound(f: &mut Fauna, w: &World, x: f64, heading: f64) -> u64 {
    let id = introduce(f, w, VH, StartingStores { body: 1.0, reserve: 1.0 });
    crate::test_social::set_odour(f, id, crate::FOUNDING_GROUP_TAG | id);
    let teachers = f.config.teachers;
    f.controllers.set(id, crate::heuristic(VH, teachers));
    f.body_mut(id).temperament = crate::Temperament::NEUTRAL;
    // VH-AGES: arrivals read at age 0 here (its age is its time here).
    f.body_mut(id).arrival_age_ticks = 0;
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

/// Kept hungry without touching what it ate: the latch on and the reserve at `share` of its cap
/// (0.5: hungry, over the real-need line; [`NEED_RESERVE`]: in real need).
fn keep_at(f: &mut Fauna, id: u64, share: f64) {
    let a = animal(f, id);
    let cap = crate::body::effective_config(&f.config, &a).reserve_of(a.body);
    let mut m = f.body_mut(id);
    m.eating = true;
    m.reserve = share * cap;
}

fn carcass_left(f: &Fauna, c: u64) -> f64 {
    f.view().remains.iter().find(|r| r.id == c).map_or(0.0, |r| r.held.organic)
}

fn rival_kind(f: &Fauna, holder: u64, peer: u64) -> Option<BondKind> {
    f.bonds_of(holder).iter().find(|b| b.peer == peer).map(|b| b.kind)
}

fn is_rival(k: Option<BondKind>) -> bool {
    matches!(k, Some(BondKind::Rival { .. }))
}

// ------------------------------------------------------------------ (a) the carcass scene

/// The first death in a scene: when (s), who, why (the [`Departure`] the ledger booked), and the
/// tick before it: each hound's (id, meeting phase, wound, a strike under way), their gap (m),
/// and the Veilhound hits booked since the start.
#[derive(Debug)]
#[allow(dead_code)]
struct Death {
    t_s: f64,
    who: u64,
    cause: Option<Departure>,
    before: [(u64, MeetPhase, f64, bool); 2],
    gap_m: f64,
    hits: u64,
}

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
    /// The loser's stomach rose after its yield (it ate there).
    loser_ate_after: f64,
    loser_alive: bool,
    loser_end_carcass_gap: f64,
    /// What the winner took in from the first yield to the end (the sum of its stomach's rises).
    winner_intake_after: f64,
    carcass_taken_after: f64,
    end_wounds: (f64, f64),
    /// The first death, if any.
    death: Option<Death>,
    /// From the first yield to the end (that yield's own tick excluded): the ledger's meetings,
    /// yields and fights begun.
    meetings_after_yield: u64,
    yields_after_yield: u64,
    fights_after_yield: u64,
    /// The first tick after its yield at which the loser stands in no meeting; from then, while
    /// its keep-off runs, the least gap between the two over the ticks on which neither stands in
    /// a meeting, and how many such ticks there were.
    loser_meet_end_s: Option<f64>,
    keep_gap_min: f64,
    keep_ticks: u64,
    /// The first tick after the first yield at which the loser begins a meeting naming the
    /// winner (it stood in none the tick before).
    loser_meets_again_s: Option<f64>,
    /// With the loser in real need from [`Setup::need_after_s`]: the first tick from then at
    /// which its keep-off record is gone.
    keep_off_cleared_s: Option<f64>,
    /// The holder: the first hound to take a bite after the first yield, and when (s); `tie`
    /// when both took their first such bite in that one tick (the lower id is named).
    holder: Option<(u64, f64)>,
    tie: bool,
    /// From the holder's first bite to the end: the times the holder and the other entered a
    /// yield, the phase the other stood in the tick before each of its yields, the ticks the
    /// other stood at a fight, the ledger's meetings, yields and fights, and what each took in.
    holder_yields_after: u64,
    other_yields_after: u64,
    other_yield_from: Vec<MeetPhase>,
    other_fight_ticks_after: u64,
    meetings_after: u64,
    yields_after: u64,
    fights_after: u64,
    holder_intake_after: f64,
    other_intake_after: f64,
    holder_alive: bool,
    /// The whole watch: the ledger's meetings, yields and draws.
    meetings: u64,
    yields: u64,
    draws: u64,
    /// The hound the first Veilhound hit landed on (its wound rose that tick).
    first_struck: Option<u64>,
    /// The whole watch, per hound (A, B): its entries into a yield, what it took in (the sum of
    /// its stomach's rises), its wound at the end (NaN dead), and whether it is dead at the end.
    yields_by: [u64; 2],
    intake: [f64; 2],
    wounds: [f64; 2],
    dead: [bool; 2],
    /// From the holder's first bite: the meeting phase the holder stood in the tick before
    /// each of its yields.
    holder_yield_from: Vec<MeetPhase>,
    /// BONDS-RIVAL-LAND, after a one-sided yield: the first tick at or after the loser's meeting
    /// ended at which the winner stands in no meeting, and the gap between the loser and the
    /// winner then; from then to the end, the least gap between them on any tick (both alive),
    /// the ticks the winner stands in a meeting naming the loser, and what the winner took in.
    winner_meet_end_s: Option<f64>,
    winner_end_gap: f64,
    gap_after_winner_end_min: f64,
    winner_meets_loser_after_end: u64,
    winner_intake_after_end: f64,
}

fn on_unyielded(m: Meeting) -> bool {
    matches!(m.phase, MeetPhase::Display | MeetPhase::Chase | MeetPhase::Fight)
}

/// A fresh carcass of `CARCASS_ORGANIC` at (6.125, `LANE_Z`): its id and where it lies.
fn lay_carcass(f: &mut Fauna) -> (u64, (f64, f64)) {
    let c = f.lay_remains(Site { x: (6.125 / VOXEL_M) as u32, y: SURFACE_Y, z: (LANE_Z / VOXEL_M) as u32 }, PREY, CARCASS_ORGANIC, 0.0, VOXEL_M).expect("a carcass");
    let r = f.view().remains.iter().find(|r| r.id == c).expect("laid").pose;
    (c, (r.x, r.z))
}

/// What a hound has taken in across a tick: its stomach's rise (0 for a fall or the dead).
fn rise(after: f64, before: f64) -> f64 {
    let r = after - before;
    if r.is_finite() && r > 0.0 { r } else { 0.0 }
}

/// A carcass scene's inputs: the seed, `rival_keep_s`, `resolve_meat`, `old_a` (`Some(r)` makes
/// A old with `resolve_old` r), the watch, `yield_keep_off_s`, how much farther east B starts
/// than the even placing, and `need_after_s`: from this long after the first yield the loser's
/// reserve is held at [`NEED_RESERVE`] of its cap (real need) instead of half.
#[derive(Clone, Copy, Debug)]
struct Setup {
    seed: u64,
    keep_s: f64,
    meat: f64,
    old_a: Option<f64>,
    secs: f64,
    keep_off_s: f64,
    b_back_m: f64,
    need_after_s: Option<f64>,
}

impl Setup {
    fn new(seed: u64, meat: f64, old_a: Option<f64>, secs: f64, keep_off_s: f64) -> Setup {
        Setup { seed, keep_s: 3.0, meat, old_a, secs, keep_off_s, b_back_m: 0.0, need_after_s: None }
    }
}

/// Two full-size hungry hounds of different packs (no ties: strangers), 1.2 m apart facing each
/// other with a fresh carcass halfway between them (B `b_back_m` farther), kept hungry (latch on,
/// half reserve; the loser in real need when [`Setup::need_after_s`] says) every tick. `old_a`:
/// A aged a tick past `old_age` 2 × the 1000 s independence age, B aged 0, neither with a
/// lifespan (no one dies of age); `None` leaves both alike (the even scene).
fn carcass_scene(u: Setup) -> (Scene, u64, u64, f64) {
    let w = clock_off(u.seed);
    let mut c = config(u.keep_s, 2.0, u.meat, u.keep_off_s);
    if let Some(r) = u.old_a {
        c.founders[VH.index()].pack.as_mut().expect("pack").tactics.resolve_old = r;
    }
    let mut f = fauna(c);
    let a = hound(&mut f, &w, 5.525, EAST);
    let b = hound(&mut f, &w, 6.725 + u.b_back_m, WEST);
    if u.old_a.is_some() {
        let old_s = 2.0 * f.config().founders[VH.index()].pack.expect("pack").independence_age_s;
        f.body_mut(a).age_ticks = (old_s / DT).ceil() as u64 + 1;
        f.body_mut(b).age_ticks = 0;
        f.body_mut(a).lifespan_ticks = 0;
        f.body_mut(b).lifespan_ticks = 0;
    }
    let (c, c_at) = lay_carcass(&mut f);
    hungry(&mut f, a);
    hungry(&mut f, b);
    let len = crate::body_of(f.config(), &animal(&f, a)).map_or(f64::NAN, |g| g.length_m);
    let mut flora = Flora::new(FloraConfig::default());
    let mut s = Scene { keep_gap_min: f64::INFINITY, winner_end_gap: f64::NAN, gap_after_winner_end_min: f64::INFINITY, ..Scene::default() };
    let h0 = f.ledger.hits_by_founder[VH.index()];
    let (meet0, yield0, draw0) = (f.ledger.meetings, f.ledger.meeting_yields, f.ledger.meeting_draws);
    let ledger = |f: &Fauna| (f.ledger.meetings, f.ledger.meeting_yields, f.ledger.meeting_fights);
    let mut after0 = (0, 0, 0);
    let mut at_yield_ledger = (0, 0, 0);
    let mut both_named = false;
    let mut at_yield: Option<(f64, f64)> = None; // loser stomach, carcass
    for k in 0..ticks(u.secs) {
        let t0 = k as f64 * DT;
        let needy = match (s.yield_at, u.need_after_s) {
            (Some((l, ys, ..)), Some(n)) if t0 >= ys + n => Some(l),
            _ => None,
        };
        for id in [a, b] {
            if alive(&f, id) {
                keep_at(&mut f, id, if Some(id) == needy { NEED_RESERVE } else { 0.5 });
            }
        }
        let snap = |f: &Fauna, id: u64| (id, meet(f, id).phase, wound(f, id), f.view().animal(id).is_some_and(|x| x.strike.is_some()));
        let pre = [snap(&f, a), snap(&f, b)];
        let pre_alive = [alive(&f, a), alive(&f, b)];
        let pre_gap = if pre_alive == [true, true] { gap(&w, pos(&f, a), pos(&f, b)) } else { f64::NAN };
        let causes0 = f.ledger.deaths_by_cause;
        let before = [(a, meet(&f, a), stomach(&f, a)), (b, meet(&f, b), stomach(&f, b))];
        let wounds0 = [wound(&f, a), wound(&f, b)];
        let hits0 = f.ledger.hits_by_founder[VH.index()];
        f.step_with(&w, &mut flora, 1);
        let t_s = (k + 1) as f64 * DT;
        let (ma, mb) = (meet(&f, a), meet(&f, b));
        if s.first_struck.is_none() && f.ledger.hits_by_founder[VH.index()] > hits0 {
            s.first_struck = [a, b].into_iter().zip(wounds0).find(|&(id, w0)| wound(&f, id) > w0).map(|(id, _)| id);
        }
        for (n, (id, m0, st0)) in before.into_iter().enumerate() {
            s.intake[n] += rise(stomach(&f, id), st0);
            s.yields_by[n] += u64::from(m0.phase != MeetPhase::Yield && meet(&f, id).phase == MeetPhase::Yield);
        }
        if let Some((hd, _)) = s.holder {
            let was = if hd == a { before[0].1 } else { before[1].1 };
            if was.phase != MeetPhase::Yield && meet(&f, hd).phase == MeetPhase::Yield {
                s.holder_yield_from.push(was.phase);
            }
        }
        if s.death.is_none()
            && let Some(who) = [a, b].into_iter().zip(pre_alive).find(|&(id, was)| was && !alive(&f, id)).map(|(id, _)| id)
        {
            let cause = Departure::ALL.into_iter().find(|d| f.ledger.deaths_by_cause[d.index()] > causes0[d.index()]);
            s.death = Some(Death { t_s, who, cause, before: pre, gap_m: pre_gap, hits: f.ledger.hits_by_founder[VH.index()] - h0 });
        }
        for (id, m0, st0) in before {
            let r = stomach(&f, id) - st0;
            if s.fed_in_meeting.is_none() && on_unyielded(m0) && on_unyielded(meet(&f, id)) && r > 1e-12 {
                s.fed_in_meeting = Some((t_s, id, r));
            }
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
                at_yield = Some((stomach(&f, l), carcass_left(&f, c)));
                at_yield_ledger = ledger(&f);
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
        let (Some((l, ys, ..)), Some((l0, c0))) = (s.yield_at, at_yield) else { continue };
        let wn = if l == a { b } else { a };
        let ml0 = if l == a { before[0].1 } else { before[1].1 };
        let (ml, mw) = (meet(&f, l), meet(&f, wn));
        if mw.phase == MeetPhase::Yield && !s.both_yielded {
            s.both_yielded = true;
            s.second_yield_s = Some(t_s);
        }
        if alive(&f, l) {
            s.loser_ate_after = s.loser_ate_after.max(stomach(&f, l) - l0);
        }
        let took = before.map(|(id, _, st0)| (id, rise(stomach(&f, id), st0)));
        s.winner_intake_after += took.iter().filter(|&&(id, _)| id == wn).map(|&(_, r)| r).sum::<f64>();
        s.carcass_taken_after = c0 - carcass_left(&f, c);
        // BONDS-RIVAL-MEAT3: the loser out of its meeting, and the keep-off watch.
        if s.loser_meet_end_s.is_none() && ml.phase == MeetPhase::None {
            s.loser_meet_end_s = Some(t_s);
        }
        if s.loser_meet_end_s.is_some() && t_s < ys + u.keep_off_s && ml.phase == MeetPhase::None && mw.phase == MeetPhase::None && alive(&f, l) && alive(&f, wn) {
            s.keep_gap_min = s.keep_gap_min.min(gap(&w, pos(&f, l), pos(&f, wn)));
            s.keep_ticks += 1;
        }
        // BONDS-RIVAL-LAND: the winner's meeting after the loser's has ended (a one-sided yield).
        if let Some(le) = s.loser_meet_end_s.filter(|_| !s.both_yielded) {
            let both = alive(&f, l) && alive(&f, wn);
            if s.winner_meet_end_s.is_none() && t_s >= le && mw.phase == MeetPhase::None {
                s.winner_meet_end_s = Some(t_s);
                s.winner_end_gap = if both { gap(&w, pos(&f, l), pos(&f, wn)) } else { f64::NAN };
            } else if s.winner_meet_end_s.is_some() {
                if both {
                    s.gap_after_winner_end_min = s.gap_after_winner_end_min.min(gap(&w, pos(&f, l), pos(&f, wn)));
                }
                s.winner_meets_loser_after_end += u64::from(named(mw, l));
                s.winner_intake_after_end += took.iter().filter(|&&(id, _)| id == wn).map(|&(_, r)| r).sum::<f64>();
            }
        }
        if s.loser_meets_again_s.is_none() && t_s > ys && ml0.phase == MeetPhase::None && named(ml, wn) {
            s.loser_meets_again_s = Some(t_s);
        }
        if let Some(n) = u.need_after_s
            && s.keep_off_cleared_s.is_none()
            && t_s >= ys + n
            && ml.keep_off.is_none()
        {
            s.keep_off_cleared_s = Some(t_s);
        }
        // BONDS-RIVAL-MEAT: the first back on the meat (its first bite after the first yield),
        // and from then on what each does.
        if s.holder.is_none() {
            let biters: Vec<u64> = took.iter().filter(|&&(_, r)| r > 1e-12).map(|&(id, _)| id).collect();
            if let Some(&first) = biters.iter().min() {
                s.holder = Some((first, t_s));
                s.tie = biters.len() > 1;
                after0 = ledger(&f);
            }
        }
        if let Some((hd, _)) = s.holder {
            for ((id, m0, _), (_, r)) in before.into_iter().zip(took) {
                let entered = m0.phase != MeetPhase::Yield && meet(&f, id).phase == MeetPhase::Yield;
                if id == hd {
                    s.holder_intake_after += r;
                    s.holder_yields_after += u64::from(entered);
                } else {
                    s.other_intake_after += r;
                    s.other_yields_after += u64::from(entered);
                    if entered {
                        s.other_yield_from.push(m0.phase);
                    }
                    s.other_fight_ticks_after += u64::from(meet(&f, id).phase == MeetPhase::Fight);
                }
            }
        }
    }
    if let Some((l, ..)) = s.yield_at {
        s.loser_alive = alive(&f, l);
        if s.loser_alive {
            s.loser_end_carcass_gap = gap(&w, pos(&f, l), c_at);
        }
        let wn = if l == a { b } else { a };
        s.end_wounds = (wound(&f, l), wound(&f, wn));
        let now = ledger(&f);
        (s.meetings_after_yield, s.yields_after_yield, s.fights_after_yield) = (now.0 - at_yield_ledger.0, now.1 - at_yield_ledger.1, now.2 - at_yield_ledger.2);
    }
    if let Some((hd, _)) = s.holder {
        s.holder_alive = alive(&f, hd);
        let now = ledger(&f);
        (s.meetings_after, s.yields_after, s.fights_after) = (now.0 - after0.0, now.1 - after0.1, now.2 - after0.2);
    }
    s.meetings = f.ledger.meetings - meet0;
    s.yields = f.ledger.meeting_yields - yield0;
    s.draws = f.ledger.meeting_draws - draw0;
    s.wounds = [wound(&f, a), wound(&f, b)];
    s.dead = [!alive(&f, a), !alive(&f, b)];
    eprintln!("BONDS-RIVAL carcass scene ({u:?}; A {a}, B {b}; length {len} m): {s:?}");
    (s, a, b, len)
}

/// A lone hungry hound (A's place in [`carcass_scene`], no rival) at the same fresh carcass
/// for `secs`, kept hungry the same way: what it takes in (the sum of its stomach's rises).
fn lone_intake(seed: u64, secs: f64) -> f64 {
    let w = clock_off(seed);
    let mut f = fauna(config(3.0, 2.0, 0.0, LONG_KEEP_OFF_S));
    let a = hound(&mut f, &w, 5.525, EAST);
    let _ = lay_carcass(&mut f);
    hungry(&mut f, a);
    let mut flora = Flora::new(FloraConfig::default());
    let mut took = 0.0;
    for _ in 0..ticks(secs) {
        keep_at(&mut f, a, 0.5);
        let st0 = stomach(&f, a);
        f.step_with(&w, &mut flora, 1);
        took += rise(stomach(&f, a), st0);
    }
    eprintln!("BONDS-RIVAL-MEAT lone hound at the carcass (seed {seed}, {secs} s): took in {took}");
    took
}

/// The resolve_old of the decisive scene: old A reads 1 + 0.2 = 1.2, and B reads it so.
///
/// BONDS-RIVAL-MEAT2: at 0.75 the scene was not decisive. The first strike of the scene lands
/// on old A (about 0.70 at 2.6 s); A then reads 1.75 × 0.5^(0.70 / 0.5) ≈ 0.66 against the
/// line 0.5 × B's 1 = 0.5 and holds, by the rule; it would yield only past a wound of
/// 0.5 × log2(1.75 / 0.5) ≈ 0.90, and the next strike (another 0.7) kills it. So an old
/// hound's term kept it over the line through one wound. The side is chosen so that the first
/// wound, on either hound, puts it under the line: (1 + r) × 0.5^(0.7 / 0.5) < 0.5 needs
/// r < 0.32 (0.2: A yields past a wound of 0.5 × log2(1.2 / 0.5) ≈ 0.63, B past
/// 0.5 × log2(1 / 0.6) ≈ 0.37), while unhurt neither yields (B 1 ≥ 0.5 × 1.2, A 1.2 ≥ 0.5).
const OLD: f64 = 0.2;

/// The share of a lone hound's intake over the same span that counts as a real share for the
/// one that holds the carcass: it loses the meeting's display, its fight and its chase of the
/// other (a few seconds) and the walk back to the meat, so half is far from both nothing and
/// all.
const REAL_SHARE: f64 = 0.5;

/// **(a) The carcass scene ends with one hound yielded and keeping off and the other eating**
/// (the decision: "the meeting goes on until one side yields, the loser leaves and the winner
/// eats"; BONDS-RIVAL-MEAT3: a hound that yielded keeps off). A old with `resolve_old` [`OLD`],
/// B young; `resolve_meat` 0 (this case is the wound's, not the meat's); the keep-off
/// ([`LONG_KEEP_OFF_S`]) longer than the 90 s watch. Worked by hand on the knobs: resolve ×
/// 0.5^(wound / 0.5); yield under 0.5 × the other side; unhurt neither yields, and one strike's
/// wound (about 0.7 on these bodies) puts either one under its line, so the first wound decides.
/// - no hound dies; until the first yield neither meeting drops and no hound feeds across a
///   tick its meeting is on unyielded; the one that yields is the one the first hit landed on;
///   the other never yields;
/// - the loser's meeting ends, and from then, on every tick neither stands in a meeting, the
///   two stand more than `meet_m` apart (it keeps off; the winner's chase is the winner's);
/// - after the first yield no meeting, yield or fight begins (the ledger), and the loser begins
///   no meeting with the winner;
/// - the loser takes nothing from the carcass after its yield and ends farther than a body
///   length from it; the winner takes in at least [`REAL_SHARE`] of what a lone hound at the
///   same carcass takes in over the same span.
#[test]
fn bonds_rival_at_a_carcass_one_yields_and_leaves_and_the_other_eats() {
    let secs = 90.0;
    let (s, _, _, len) = carcass_scene(Setup::new(5701, 0.0, Some(OLD), secs, LONG_KEEP_OFF_S));
    assert!(s.death.is_none(), "no hound dies in the scene: {:?} ({s:?})", s.death);
    let Some((loser, at, lw, ww)) = s.yield_at else { panic!("one hound yields within 90 s: {s:?}") };
    assert!(s.dropped.is_none(), "the meeting does not drop before a yield: {:?} ({s:?})", s.dropped);
    assert!(s.fed_in_meeting.is_none(), "no hound feeds while its meeting is on unyielded: {:?}", s.fed_in_meeting);
    assert_eq!(Some(loser), s.first_struck, "the first wound decides: the hound it landed on yields (at {at} s wounded {lw}; the other's wound {ww}): {s:?}");
    assert!(!s.both_yielded, "the winner never yields: {s:?}");
    assert!(s.loser_meet_end_s.is_some(), "the loser's meeting ends after its yield: {s:?}");
    assert!(s.keep_ticks > 0, "fixture: the watch saw both out of any meeting after the loser's ended: {s:?}");
    assert!(s.keep_gap_min > MEET_M, "the loser keeps beyond meet_m {MEET_M} m of the winner while its keep-off runs (least {} m): {s:?}", s.keep_gap_min);
    assert_eq!((s.meetings_after_yield, s.yields_after_yield, s.fights_after_yield), (0, 0, 0), "no meeting, yield or fight begins after the yield: {s:?}");
    assert_eq!(s.loser_meets_again_s, None, "the loser begins no meeting with the winner while its keep-off runs: {s:?}");
    assert!(s.loser_ate_after <= 1e-12, "the loser takes nothing from the carcass after its yield (ate {})", s.loser_ate_after);
    assert!(s.loser_end_carcass_gap > len, "the loser ends away from the carcass ({} m, a body length {len} m)", s.loser_end_carcass_gap);
    let span = secs - at;
    let lone = lone_intake(5701, span);
    assert!(s.winner_intake_after >= REAL_SHARE * lone, "the winner eats a real share: {} against a lone hound's {lone} over {span} s", s.winner_intake_after);
}

/// **(a⁗) Once the loser's meeting has ended, the winner's ends too and it eats** (BONDS-RIVAL-LAND,
/// the parent's rule on Wrysk's standing go, 2026-12-06: a hound keeping off that no longer
/// senses the one it yielded to walks on until it is `meet_m` from where it last sensed it, as a
/// hound breaking off inside its meeting does). The decisive scene of case (a), the keep-off
/// longer than the watch:
/// - one-sided (the winner never yields); the loser's meeting ends, and the winner's ends within
///   `meet_m` at the walk (the loser's walk out) + `rival_keep_s` (the winner's hold on a rival
///   out of its senses) + 1 s of it; the loser then stands at least `meet_m` from the winner,
///   and on every tick after to the end;
/// - from its meeting's end to the end of the watch the winner never again stands in a meeting
///   with the loser (no display to the end), and takes in at least [`REAL_SHARE`] of what a lone
///   hound at the same carcass takes in over the same span (it goes back to eating).
#[test]
fn bonds_rival_after_the_loser_leaves_the_winner_stops_displaying_and_eats() {
    let secs = 90.0;
    let u = Setup::new(5701, 0.0, Some(OLD), secs, LONG_KEEP_OFF_S);
    let (s, a, ..) = carcass_scene(u);
    assert!(s.yield_at.is_some() && !s.both_yielded, "fixture: one hound yields and the other does not: {s:?}");
    let loser_end = s.loser_meet_end_s.unwrap_or_else(|| panic!("the loser's meeting ends after its yield: {s:?}"));
    let winner_end = s.winner_meet_end_s.unwrap_or_else(|| panic!("the winner's meeting ends after the loser's: {s:?}"));
    let cruise = FaunaConfig::default().manifest(VH).cruise_m_per_s;
    let few = MEET_M / cruise + u.keep_s + 1.0;
    assert!(winner_end - loser_end <= few, "the winner's meeting ends within {few} s of the loser's ({loser_end} s, the winner's {winner_end} s): {s:?}");
    assert!(s.winner_end_gap >= MEET_M, "the loser stands at least meet_m {MEET_M} m from the winner when the winner's meeting ends ({} m): {s:?}", s.winner_end_gap);
    assert!(s.gap_after_winner_end_min >= MEET_M, "and at least meet_m from it on every tick after (least {} m): {s:?}", s.gap_after_winner_end_min);
    assert_eq!(s.winner_meets_loser_after_end, 0, "the winner does not display at the loser to the end: {s:?}");
    let span = secs - winner_end;
    let lone = lone_intake(5701, span);
    assert!(s.winner_intake_after_end >= REAL_SHARE * lone, "the winner goes back to eating: {} after its meeting ended against a lone hound's {lone} over {span} s (A {a})", s.winner_intake_after_end);
}

/// **(a″) After a short keep-off the loser comes back and a new meeting starts.** The decisive
/// scene with `yield_keep_off_s` 10 s and a 45 s watch: the loser (hungry, a carcass in reach)
/// begins a meeting with the winner again, and not before 10 s after its yield.
#[test]
fn bonds_rival_after_a_short_keep_off_the_loser_comes_back_and_meets_again() {
    let keep = 10.0;
    let (s, ..) = carcass_scene(Setup::new(5701, 0.0, Some(OLD), 45.0, keep));
    let Some((_, at, ..)) = s.yield_at else { panic!("one hound yields: {s:?}") };
    let back = s.loser_meets_again_s.unwrap_or_else(|| panic!("after its keep-off the loser comes back and a new meeting starts: {s:?}"));
    assert!(back >= at + keep, "not before the keep-off has run: it began a meeting {back} s, yielded {at} s, keep-off {keep} s");
}

/// **(a‴) Its real need ends the keep-off.** The decisive scene with the keep-off longer than
/// the watch; from 10 s after the first yield the loser's reserve is held at [`NEED_RESERVE`]
/// (0.1) of its cap, under the real-need line [`NEED_LINE`] (0.3): its keep-off record is gone
/// from then on, and it begins a meeting with the winner again, not before. Against case (a),
/// the same scene without the need, where it begins none.
#[test]
fn bonds_rival_real_need_ends_the_keep_off() {
    let need = 10.0;
    let (s, ..) = carcass_scene(Setup { need_after_s: Some(need), ..Setup::new(5701, 0.0, Some(OLD), 45.0, LONG_KEEP_OFF_S) });
    let Some((_, at, ..)) = s.yield_at else { panic!("one hound yields: {s:?}") };
    let cleared = s.keep_off_cleared_s.unwrap_or_else(|| panic!("in real need its keep-off ends: {s:?}"));
    assert!(cleared >= at + need, "fixture: the need began {need} s after the yield ({at} s); cleared {cleared} s");
    let back = s.loser_meets_again_s.unwrap_or_else(|| panic!("in real need the loser comes back and meets the winner again: {s:?}"));
    assert!(back >= at + need, "not before its need: it began a meeting {back} s, yielded {at} s, need from {} s", at + need);
}

/// The even scene's keep-off: shorter than the watch, so the one that yields comes back and the
/// meeting at the meat is seen again; the other yields at most once per keep-off.
const EVEN_KEEP_OFF_S: f64 = 20.0;

/// **(a′) The even scene at the shipped `resolve_meat`: two alike hounds at the carcass**
/// (BONDS-RIVAL-MEAT, Wrysk 2026-12-06: "1, mouth on the meat adds resolve"; BONDS-RIVAL-MEAT3:
/// a yielder keeps off, a draw leaves no winner or loser, a chaser does not yield). Equal
/// resolve, so the first exchange decides, or wounds both under the line (a draw). By the
/// fixture's arithmetic, wounded 0.7 and neutral: own 0.5^(0.7 / 0.5) ≈ 0.38; back on the meat
/// (1 + 0.5) × 0.38 ≈ 0.57, at or over the line 0.5 × 1 (it holds); the arriver 0.38 under
/// 0.5 × (1 + 0.5) = 0.75 (it yields at its display), then keeps off [`EVEN_KEEP_OFF_S`]. So:
/// - one of them yields; until the first yield neither meeting drops and no hound feeds across a
///   tick its meeting is on unyielded;
/// - after it a hound eats (the holder: the first to bite), and lives to the end; it never
///   yields again; the other never stands to fight, yields only at the display (from no meeting
///   or a display), and at most once per keep-off (one more for the meeting under way);
/// - the holder takes in at least [`REAL_SHARE`] of a lone hound's intake over the same span,
///   and more than the other.
///
/// Two identical hounds may reach the meat in one tick (a tie): then the scene is run again with
/// B starting a metre farther from the carcass (the rule cannot break a mirror tie; the
/// fixture's symmetry is broken, not the assertions), and that scene is asserted.
#[test]
fn bonds_rival_even_scene_at_a_carcass_the_first_back_on_the_meat_holds_it() {
    let secs = 90.0;
    let meat = FaunaConfig::default().founders[VH.index()].pack.expect("pack").tactics.resolve_meat;
    let even = Setup::new(5701, meat, None, secs, EVEN_KEEP_OFF_S);
    let (s0, a0, b0, _) = carcass_scene(even);
    let (s, a, b) = if s0.tie {
        eprintln!("BONDS-RIVAL-MEAT3 even scene: a tie on the meat ({:?}); again with B a metre farther", s0.holder);
        let (s1, a1, b1, _) = carcass_scene(Setup { b_back_m: 1.0, ..even });
        (s1, a1, b1)
    } else {
        (s0, a0, b0)
    };
    assert!(s.yield_at.is_some(), "one hound yields within 90 s: {s:?}");
    assert!(s.dropped.is_none(), "the meeting does not drop before a yield: {:?} ({s:?})", s.dropped);
    assert!(s.fed_in_meeting.is_none(), "no hound feeds while its meeting is on unyielded: {:?}", s.fed_in_meeting);
    let Some((holder, t_hold)) = s.holder else { panic!("a hound eats after the first yield: {s:?}") };
    assert!(holder == a || holder == b, "fixture: the holder is one of the two");
    assert!(!s.tie, "one holder: {s:?}");
    assert!(s.holder_alive, "the holder lives to the end: {s:?}");
    assert_eq!(s.holder_yields_after, 0, "the holder never yields once on the meat: {s:?}");
    assert_eq!(s.other_fight_ticks_after, 0, "the other never stands to fight once the holder is on the meat: {s:?}");
    assert!(s.other_yield_from.iter().all(|p| matches!(p, MeetPhase::None | MeetPhase::Display)), "the other yields at the display: {:?}", s.other_yield_from);
    let span = secs - t_hold;
    let cap = 1 + (span / EVEN_KEEP_OFF_S).floor() as u64;
    assert!(s.other_yields_after <= cap, "the other keeps off: {} yields in the {span} s after the holder's first bite (at most {cap}): {s:?}", s.other_yields_after);
    let lone = lone_intake(5701, span);
    assert!(s.holder_intake_after >= REAL_SHARE * lone, "the holder eats a real share: {} against a lone hound's {lone} over {span} s", s.holder_intake_after);
    assert!(s.other_intake_after < s.holder_intake_after, "the other takes less than the holder ({} against {})", s.other_intake_after, s.holder_intake_after);
    eprintln!(
        "BONDS-RIVAL-MEAT3 even scene (resolve_meat {meat}, keep-off {EVEN_KEEP_OFF_S} s): meetings {} yields {} draws {} (A {}, B {}); holder {:?} (tie {}); intake in {secs} s A {} B {} (lone over the holder's span {lone}); end wounds A {} B {}; dead A {} B {}",
        s.meetings, s.yields, s.draws, s.yields_by[0], s.yields_by[1], s.holder.map(|(h, t)| (if h == a { "A" } else { "B" }, t)), s.tie, s.intake[0], s.intake[1], s.wounds[0], s.wounds[1], s.dead[0], s.dead[1]
    );
}

// ------------------------------------------------------------------ the draw, the chase

/// **A draw leaves neither a rival it lost to or beat** (BONDS-RIVAL-MEAT3). Two hounds 2 m apart
/// facing each other, no carcass, both wounded 0.6: each reads 0.5^(0.6 / 0.5) ≈ 0.44 against
/// 0.5 × 1 and yields at its first meeting step; 10 s. Both yield, one draw is booked, and each
/// holds the other as a neutral acquaintance, a companion (BONDS-RIVAL-MEAT4: the rule leaves
/// each side a neutral tie, never nothing and never a rival's). Against it, the same with only
/// A wounded: A yields, B holds (1 against 0.5 × 1), no draw, A holds B as a rival it lost to
/// and B holds A as one it beat (a one-sided yield writes both).
#[test]
fn bonds_rival_a_draw_leaves_neither_a_rival_it_lost_to_or_beat() {
    let run = |wounded: [bool; 2]| {
        let w = clock_off(5731);
        let mut f = fauna(config(3.0, 2.0, 0.0, LONG_KEEP_OFF_S));
        let a = hound(&mut f, &w, 5.125, EAST);
        let b = hound(&mut f, &w, 7.125, WEST);
        for (id, hurt) in [a, b].into_iter().zip(wounded) {
            if hurt {
                f.body_mut(id).wound = 0.6;
            }
        }
        let draws0 = f.ledger.meeting_draws;
        let mut flora = Flora::new(FloraConfig::default());
        let mut yielded = [false; 2];
        for _ in 0..ticks(10.0) {
            f.step_with(&w, &mut flora, 1);
            for (j, id) in [a, b].into_iter().enumerate() {
                yielded[j] |= meet(&f, id).phase == MeetPhase::Yield;
            }
        }
        let kinds = [rival_kind(&f, a, b), rival_kind(&f, b, a)];
        eprintln!("BONDS-RIVAL-MEAT3 draw case (wounded {wounded:?}): yielded {yielded:?}, draws {}, A holds B as {:?}, B holds A as {:?}", f.ledger.meeting_draws - draws0, kinds[0], kinds[1]);
        (yielded, f.ledger.meeting_draws - draws0, kinds)
    };
    let (yielded, draws, kinds) = run([true, true]);
    assert_eq!(yielded, [true, true], "fixture: both yield");
    assert_eq!(draws, 1, "one draw booked");
    assert!(!is_rival(kinds[0]) && !is_rival(kinds[1]), "after a draw neither holds the other as a rival it lost to or beat: {kinds:?}");
    assert_eq!(kinds, [Some(BondKind::Companion), Some(BondKind::Companion)], "after a draw each holds the other as a neutral acquaintance (A's slot for B, B's for A)");
    let (yielded, draws, kinds) = run([true, false]);
    assert_eq!(yielded, [true, false], "control: only the wounded A yields");
    assert_eq!(draws, 0, "control: no draw");
    assert_eq!(kinds[0], Some(BondKind::Rival { won: false }), "control: A holds B as a rival it lost to");
    assert_eq!(kinds[1], Some(BondKind::Rival { won: true }), "control: B holds A as a rival it beat");
}

/// What hound `id`'s meeting reads this tick against `o` by the fixture's arithmetic (resolve
/// 1 each, `meat` for a mouth on the meat, × 0.5^(wound / 0.5), × (1 ± `rival_factor`) a rival
/// it beat or lost to): its own side and the yield line 0.5 × (1 + `meat` if `o`'s mouth is on
/// the meat).
fn own_and_line(f: &Fauna, w: &World, id: u64, o: u64, meat: f64) -> (f64, f64) {
    let at = |x: u64| f.animals().iter().position(|a| a.id == x).is_some_and(|j| crate::hunt::mouth_at_meat(f, j, &w.view()));
    let k = f.config().founders[VH.index()].pack.expect("pack").tactics.rival_factor;
    let rf = match rival_kind(f, id, o) {
        Some(BondKind::Rival { won: true }) => 1.0 + k,
        Some(BondKind::Rival { won: false }) => (1.0 - k).max(0.0),
        _ => 1.0,
    };
    let on = |b: bool| if b { meat } else { 0.0 };
    ((1.0 + on(at(id))) * 0.5f64.powf(wound(f, id).max(0.0) / 0.5) * rf, 0.5 * (1.0 + on(at(o))))
}

/// **A chaser never yields mid-chase** (BONDS-RIVAL-MEAT3). `resolve_meat` 0.5. B, wounded 0.6,
/// eats alone at the carcass 3 s; then A, wounded 0.6, is set 2.9 m east of the carcass facing
/// it (3.5 m from B, outside `meet_m`). On the meat B reads (1 + 0.5) × 0.44 ≈ 0.66 over 0.5 × 1
/// and holds; A reads 0.44 under 0.5 × (1 + 0.5) and yields; B chases it off the meat, where
/// it reads 0.44 under 0.5. 15 s: B stands in the chase at some tick with its own side under
/// the line (so the case is not empty), and B never goes from the chase to a yield.
/// `rival_factor` is 0 here (BONDS-RIVAL-MEAT4): A's yielded meeting ends one-sided before B's
/// chase, which writes B's win over A, and × 1.5 would lift B off the meat to 0.66, over its
/// line; this case is the chase rule's, not the rival factor's.
#[test]
fn bonds_rival_a_chaser_never_yields_mid_chase() {
    let meat = 0.5;
    let w = clock_off(5741);
    let mut c = config(3.0, 2.0, meat, LONG_KEEP_OFF_S);
    c.founders[VH.index()].pack.as_mut().expect("pack").tactics.rival_factor = 0.0;
    let mut f = fauna(c);
    let b = hound(&mut f, &w, 5.525, EAST);
    let a = hound(&mut f, &w, 11.5, EAST);
    let _ = lay_carcass(&mut f);
    hungry(&mut f, a);
    hungry(&mut f, b);
    drive(&mut f, a, 0.0, false);
    let mut flora = Flora::new(FloraConfig::default());
    for _ in 0..ticks(3.0) {
        keep_at(&mut f, b, 0.5);
        f.step_with(&w, &mut flora, 1);
    }
    let teachers = f.config.teachers;
    f.controllers.set(a, crate::heuristic(VH, teachers));
    put(&mut f, a, (6.125 + 2.9, LANE_Z), WEST);
    for id in [a, b] {
        f.body_mut(id).wound = 0.6;
    }
    let (mut chased_under, mut chase_ticks, mut chase_to_yield) = (0u64, 0u64, Vec::new());
    for k in 0..ticks(15.0) {
        for id in [a, b] {
            keep_at(&mut f, id, 0.5);
        }
        let was = meet(&f, b).phase;
        let (own, line) = own_and_line(&f, &w, b, a, meat);
        f.step_with(&w, &mut flora, 1);
        if was == MeetPhase::Chase {
            chase_ticks += 1;
            chased_under += u64::from(own < line);
            if meet(&f, b).phase == MeetPhase::Yield {
                chase_to_yield.push((k + 1) as f64 * DT);
            }
        }
    }
    eprintln!("BONDS-RIVAL-MEAT3 chaser case: B in the chase {chase_ticks} ticks, under its line in {chased_under} of them; from the chase to a yield at {chase_to_yield:?} s");
    assert!(chased_under > 0, "fixture: B stands in the chase with its own side under the line ({chase_ticks} chase ticks)");
    assert!(chase_to_yield.is_empty(), "B never yields from the chase (at {chase_to_yield:?} s)");
}

// ------------------------------------------------------------------ (b), (c) the hold

/// A at 5.125 m facing east, B 2 m east facing it, both full size and unhurt (1 against 1: neither
/// yields under 0.5 × 1); a 30 s display (A stands facing B throughout the watch); B driven
/// standing (forward 0, feed off: it runs no tactic of its own). Steps until A names B in a
/// meeting.
fn standoff(seed: u64, keep_s: f64) -> (World, Fauna, Flora, u64, u64) {
    let w = clock_off(seed);
    let mut f = fauna(config(keep_s, 30.0, 0.0, LONG_KEEP_OFF_S));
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
