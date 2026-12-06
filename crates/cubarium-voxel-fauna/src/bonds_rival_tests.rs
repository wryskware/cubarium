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
//! Every knob a case relies on is set here (the meeting knobs of `bonds_indep5_tests.rs`); no
//! shipped default is asserted. Whole ticks (`Fauna::step_with`), the predation fixture's 12 m
//! plain, the day clock off, every Veilhound awake on its own heuristic with a neutral
//! temperament unless a case drives it.

use super::fixture::{EAST, SURFACE_Y, VOXEL_M, WEST, animal, clock_off, drive, introduce};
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

fn ticks(s: f64) -> usize {
    (s / DT).round() as usize
}

/// The meeting knobs (as `bonds_indep5_tests.rs`): meetings from 3 m, a `display_s` display, a
/// 3 m chase at walking pace, touch within 2.5 m; the den and young off; each grown hound weighs
/// 1, age adds nothing; a hound under 0.3 of the adult length looks young; a wound of 0.5 halves
/// resolve; a rival met before moves it by half; yields under 0.5 × the other side; the rival
/// kept `keep_s`; the mouth on the meat adds `meat`.
fn config(keep_s: f64, display_s: f64, meat: f64) -> FaunaConfig {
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
        t.resolve_meat = meat;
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
    /// The first death, if any.
    death: Option<Death>,
    /// The holder: the first hound to take a bite after the first yield, and when (s); `tie`
    /// when both took their first such bite in that one tick (the lower id is named).
    holder: Option<(u64, f64)>,
    tie: bool,
    /// From the holder's first bite to the end: the times the holder and the other entered a
    /// yield, the ticks the other stood at a fight, the ledger's meetings, yields and fights
    /// (per hound), and what each took in (the sum of its stomach's rises).
    holder_yields_after: u64,
    other_yields_after: u64,
    other_fight_ticks_after: u64,
    meetings_after: u64,
    yields_after: u64,
    fights_after: u64,
    holder_intake_after: f64,
    other_intake_after: f64,
    holder_alive: bool,
    /// The whole watch: the ledger's meetings and yields (per hound).
    meetings: u64,
    yields: u64,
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
    /// BONDS-RIVAL-MEAT2's diagnosis: the holder's first meeting after its first bite, tick by
    /// tick ([`Tick`]).
    trace: Vec<Tick>,
}

/// One tick of the holder's meeting: the state its tactic reads this tick (before the step)
/// and the phase it stands in after it. `at_meal`: the old reading of the meat term
/// ([`crate::hunt::eating_carrion_here`]: the eating latch, no strike under way, its mouth on
/// the carcass as it faces now: `eating`, `striking`, `mouth_on`); `at_meat`: the reading now
/// built ([`crate::hunt::mouth_at_meat`]); `other_at_meat`: the other's. The own-side sums by
/// the fixture's arithmetic (1 + meat if on) × 0.5^(wound / 0.5) × the rival factor (× 1.5 a
/// rival it beat, × 0.5 one it lost to), by each reading, and the yield line 0.5 × (1 + meat
/// if the other is on).
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
struct Tick {
    t_s: f64,
    phase: MeetPhase,
    wound: f64,
    eating: bool,
    striking: bool,
    mouth_on: bool,
    at_meal: bool,
    at_meat: bool,
    other_at_meat: bool,
    rival_factor: f64,
    own_by_meal: f64,
    own_by_meat: f64,
    line: f64,
    gap_m: f64,
}

fn index(f: &Fauna, id: u64) -> Option<usize> {
    f.animals().iter().position(|a| a.id == id)
}

/// The rival factor hound `id` applies to `o` (fixture `rival_factor` 0.5).
fn rival_factor(f: &Fauna, id: u64, o: u64) -> f64 {
    let a = animal(f, id);
    let Some(r) = crate::bonds::Rules::of_body(f.config(), &a) else { return 1.0 };
    match f.side().bonds.get(&id).and_then(|b| b.get(o, f.tick, &r)).map(|b| b.kind) {
        Some(crate::bonds::BondKind::Rival { won: true }) => 1.5,
        Some(crate::bonds::BondKind::Rival { won: false }) => 0.5,
        _ => 1.0,
    }
}

/// What hound `id`'s tactic reads this tick about the meat, against `o` (see [`Tick`]).
fn reading(f: &Fauna, w: &World, id: u64, o: u64, meat: f64) -> Option<Tick> {
    let (i, j) = (index(f, id)?, index(f, o)?);
    let view = w.view();
    let a = f.animals()[i];
    let phys = f.config().founder(VH);
    let g = phys.body_at(a.body);
    let mouth_on = crate::hunt::mouth_on_carcass(&f.view().remains, &view, &a, &g, phys.dead_left(VH));
    let at_meal = crate::hunt::eating_carrion_here(f, i, &view);
    let at_meat = crate::hunt::mouth_at_meat(f, i, &view);
    let other_at_meat = crate::hunt::mouth_at_meat(f, j, &view);
    let rf = rival_factor(f, id, o);
    let m = 0.5f64.powf(a.wound.max(0.0) / 0.5) * rf;
    let on = |b: bool| if b { meat } else { 0.0 };
    Some(Tick {
        t_s: 0.0,
        phase: MeetPhase::None,
        wound: a.wound,
        eating: a.eating,
        striking: a.strike.is_some(),
        mouth_on,
        at_meal,
        at_meat,
        other_at_meat,
        rival_factor: rf,
        own_by_meal: (1.0 + on(at_meal)) * m,
        own_by_meat: (1.0 + on(at_meat)) * m,
        line: 0.5 * (1.0 + on(other_at_meat)),
        gap_m: gap(w, pos(f, id), pos(f, o)),
    })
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

/// Two full-size hungry hounds of different packs (no ties: strangers), 1.2 m apart facing each
/// other with a fresh carcass halfway between them (the scene of the probe that found the
/// back-to-back eating), kept hungry (latch on, half reserve) every tick; `secs` of whole ticks;
/// `resolve_meat` = `meat`. `old_a`: `Some(r)` makes A old (aged a tick past `old_age` 2 × the
/// 1000 s independence age, B aged 0; neither has a lifespan, so no one dies of age) with
/// `resolve_old` r; `None` leaves both alike (the even scene).
fn carcass_scene(seed: u64, keep_s: f64, meat: f64, old_a: Option<f64>, secs: f64) -> (Scene, u64, u64, f64) {
    let w = clock_off(seed);
    let mut c = config(keep_s, 2.0, meat);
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
        f.body_mut(a).lifespan_ticks = 0;
        f.body_mut(b).lifespan_ticks = 0;
    }
    let (c, c_at) = lay_carcass(&mut f);
    hungry(&mut f, a);
    hungry(&mut f, b);
    let len = crate::body_of(f.config(), &animal(&f, a)).map_or(f64::NAN, |g| g.length_m);
    let mut flora = Flora::new(FloraConfig::default());
    let mut s = Scene { loser_least_carcass_gap_after: f64::INFINITY, ..Scene::default() };
    let h0 = f.ledger.hits_by_founder[VH.index()];
    let (meet0, yield0) = (f.ledger.meetings, f.ledger.meeting_yields);
    let mut after0 = (0, 0, 0);
    let mut both_named = false;
    let (mut trace_on, mut trace_done, mut trace_from) = (false, false, 0.0);
    let mut at_yield: Option<(f64, f64, f64)> = None; // loser stomach, winner stomach, carcass
    for k in 0..ticks(secs) {
        for id in [a, b] {
            if alive(&f, id) {
                keep_hungry(&mut f, id);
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
        // BONDS-RIVAL-MEAT2: what the holder's tactic reads this tick, while its trace runs.
        let read = match (s.holder, trace_on) {
            (Some((hd, _)), true) => reading(&f, &w, hd, if hd == a { b } else { a }, meat),
            _ => None,
        };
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
            let mh = meet(&f, hd);
            let was = if hd == a { before[0].1 } else { before[1].1 };
            if was.phase != MeetPhase::Yield && mh.phase == MeetPhase::Yield {
                s.holder_yield_from.push(was.phase);
            }
            // The trace: from the holder's first meeting start after its first bite to its end
            // (or 1 s past its yield, or 10 s).
            if !trace_done {
                if !trace_on && was.phase == MeetPhase::None && mh.phase != MeetPhase::None {
                    trace_on = true;
                    trace_from = t_s;
                    if let Some(r) = reading(&f, &w, hd, if hd == a { b } else { a }, meat) {
                        s.trace.push(Tick { t_s, phase: mh.phase, ..r });
                    }
                } else if trace_on {
                    if let Some(r) = read {
                        s.trace.push(Tick { t_s, phase: mh.phase, ..r });
                    }
                    let yielded_at = s.trace.iter().find(|x| x.phase == MeetPhase::Yield).map(|x| x.t_s);
                    if mh.phase == MeetPhase::None || yielded_at.is_some_and(|y| t_s >= y + 1.0) || t_s >= trace_from + 10.0 {
                        trace_on = false;
                        trace_done = true;
                    }
                }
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
            // BONDS-RIVAL-MEAT: the first back on the meat (its first bite after the first
            // yield), and from then on what each does.
            let took = before.map(|(id, _, st0)| (id, rise(stomach(&f, id), st0)));
            if s.holder.is_none() {
                let biters: Vec<u64> = took.iter().filter(|&&(_, r)| r > 1e-12).map(|&(id, _)| id).collect();
                if let Some(&first) = biters.iter().min() {
                    s.holder = Some((first, t_s));
                    s.tie = biters.len() > 1;
                    after0 = (f.ledger.meetings, f.ledger.meeting_yields, f.ledger.meeting_fights);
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
                        s.other_fight_ticks_after += u64::from(meet(&f, id).phase == MeetPhase::Fight);
                    }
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
    }
    if let Some((hd, _)) = s.holder {
        s.holder_alive = alive(&f, hd);
        s.meetings_after = f.ledger.meetings - after0.0;
        s.yields_after = f.ledger.meeting_yields - after0.1;
        s.fights_after = f.ledger.meeting_fights - after0.2;
    }
    s.meetings = f.ledger.meetings - meet0;
    s.yields = f.ledger.meeting_yields - yield0;
    s.wounds = [wound(&f, a), wound(&f, b)];
    s.dead = [!alive(&f, a), !alive(&f, b)];
    let trace = std::mem::take(&mut s.trace);
    eprintln!("BONDS-RIVAL carcass scene (seed {seed}, rival_keep_s {keep_s}, resolve_meat {meat}, old A {old_a:?}, {secs} s; A {a}, B {b}; length {len} m): {s:?}");
    for t in &trace {
        eprintln!("  BONDS-RIVAL-MEAT2 holder trace (resolve_meat {meat}): {t:?}");
    }
    s.trace = trace;
    (s, a, b, len)
}

/// A lone hungry hound (A's place in [`carcass_scene`], no rival) at the same fresh carcass
/// for `secs`, kept hungry the same way: what it takes in (the sum of its stomach's rises).
fn lone_intake(seed: u64, secs: f64) -> f64 {
    let w = clock_off(seed);
    let mut f = fauna(config(3.0, 2.0, 0.0));
    let a = hound(&mut f, &w, 5.525, EAST);
    let _ = lay_carcass(&mut f);
    hungry(&mut f, a);
    let mut flora = Flora::new(FloraConfig::default());
    let mut took = 0.0;
    for _ in 0..ticks(secs) {
        keep_hungry(&mut f, a);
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

/// **(a) The carcass scene ends with one hound yielded and gone from the carcass and the other
/// eating** (the decision: "the meeting goes on until one side yields, the loser leaves and the
/// winner eats"). A old with `resolve_old` [`OLD`], B young; `resolve_meat` 0 (this case is
/// the wound's, not the meat's). Worked by hand on the knobs: resolve × 0.5^(wound / 0.5);
/// yield under 0.5 × the other side; unhurt neither yields, and one strike's wound (about 0.7
/// on these bodies) puts either one under its line, so the first wound decides. With the
/// rival kept 3 s through a loss of the senses:
/// - no hound dies (the loser leaves and lives; old A has no lifespan in the fixture; a
///   death is printed with its cause and the tick before it);
/// - from the moment both name the other until the first yield, neither meeting drops, and no
///   hound feeds across a tick its meeting is on unyielded (the meeting outranks eating; a
///   hound at its display or fight takes no mouthful);
/// - the one that yields is the one the first hit landed on; the other never yields;
/// - after the yield the loser takes nothing more from the carcass and ends farther than a
///   body length from it; the winner eats from it (its stomach rises and the carcass loses
///   matter).
#[test]
fn bonds_rival_at_a_carcass_one_yields_and_leaves_and_the_other_eats() {
    let (s, _, _, len) = carcass_scene(5701, 3.0, 0.0, Some(OLD), 90.0);
    assert!(s.death.is_none(), "no hound dies in the scene: {:?} ({s:?})", s.death);
    let Some((loser, at, lw, ww)) = s.yield_at else { panic!("one hound yields within 90 s: {s:?}") };
    assert!(s.dropped.is_none(), "the meeting does not drop before a yield: {:?} ({s:?})", s.dropped);
    assert!(s.fed_in_meeting.is_none(), "no hound feeds while its meeting is on unyielded: {:?}", s.fed_in_meeting);
    assert_eq!(Some(loser), s.first_struck, "the first wound decides: the hound it landed on yields (at {at} s wounded {lw}; the other's wound {ww}): {s:?}");
    assert!(!s.both_yielded, "the winner never yields: {s:?}");
    assert!(s.loser_ate_after <= 1e-12, "the loser takes nothing from the carcass after its yield (ate {})", s.loser_ate_after);
    assert!(s.loser_end_carcass_gap > len, "the loser ends away from the carcass ({} m, a body length {len} m)", s.loser_end_carcass_gap);
    assert!(s.winner_ate_after > 0.0 && s.carcass_taken_after > 0.0, "the winner eats after the yield (stomach +{}, carcass -{})", s.winner_ate_after, s.carcass_taken_after);
}

/// The `resolve_meat` of the even scene. After a draw each hound is wounded about 0.7 and
/// holds the other as a rival it lost to, so its own resolve is (1 + its meat) × 0.5 ×
/// 0.5^(0.7 / 0.5) ≈ 0.19 × (1 + its meat). Back on the meat it reads 0.19 × 4 ≈ 0.76, not
/// under 0.5 × 1 (it holds); the one arriving reads 0.19, under 0.5 × (1 + 3) = 2 (it yields
/// at the first step of its display). Any value over 0.5 / 0.19 − 1 ≈ 1.64 would do; 3 leaves
/// room either side of the wound's slow heal.
const MEAT: f64 = 3.0;

/// **(a′) The even scene: two alike hounds at the carcass, the mouth on the meat adding
/// resolve** (BONDS-RIVAL-MEAT, Wrysk 2026-12-06: "1, mouth on the meat adds resolve", so
/// whoever is back on the carcass first holds it and the other yields at the display). Equal
/// resolve, so the first exchange decides, and a mutual bite can wound both past the yield line
/// at once (a draw). What the decisions and the rules imply whatever the first exchange does:
/// - one of them yields within 90 s; until the first yield neither meeting drops, and no hound
///   feeds across a tick its meeting is on unyielded (the meeting outranks eating);
/// - after the first yield a hound eats (the holder: the first to bite), and lives to the end;
/// - from its first bite on, the holder never yields, and the other never stands to fight (it
///   yields at the display; a catch inside the holder's chase is the holder's fight, not its);
/// - the loop is gone: the other yields at most once per 10 s on average from the holder's
///   first bite (one more for the meeting under way then). The old loop yielded about every
///   1.4 s per hound and a yield-and-return cycle (out to `meet_m` 3 m and back at a walk) takes
///   a few seconds, so 10 s (5 displays) is far from both;
/// - the holder eats a real share: from its first bite to the end it takes in at least half of
///   what a lone hound at the same carcass takes in over as long (half: the holder loses time
///   standing at the other's displays and chasing it off), and more than the other.
///
/// Who holds, and the scene without the meat term (the loop the decision ended), are printed.
#[test]
fn bonds_rival_even_scene_at_a_carcass_the_first_back_on_the_meat_holds_it() {
    let secs = 90.0;
    let (s, a, b, _) = carcass_scene(5701, 3.0, MEAT, None, secs);
    assert!(s.yield_at.is_some(), "one hound yields within 90 s: {s:?}");
    assert!(s.dropped.is_none(), "the meeting does not drop before a yield: {:?} ({s:?})", s.dropped);
    assert!(s.fed_in_meeting.is_none(), "no hound feeds while its meeting is on unyielded: {:?}", s.fed_in_meeting);
    let Some((holder, t_hold)) = s.holder else { panic!("a hound eats after the first yield: {s:?}") };
    assert!(holder == a || holder == b, "fixture: the holder is one of the two");
    assert!(s.holder_alive, "the holder lives to the end: {s:?}");
    assert_eq!(s.holder_yields_after, 0, "the holder never yields once on the meat: {s:?}");
    assert_eq!(s.other_fight_ticks_after, 0, "the other never stands to fight once the holder is on the meat: {s:?}");
    let span = secs - t_hold;
    let cap = 1 + (span / 10.0).floor() as u64;
    assert!(s.other_yields_after <= cap, "the other keeps off: {} yields in the {span} s after the holder's first bite (at most {cap}): {s:?}", s.other_yields_after);
    let lone = lone_intake(5701, span);
    assert!(s.holder_intake_after >= 0.5 * lone, "the holder eats a real share: {} against a lone hound's {lone} over {span} s", s.holder_intake_after);
    assert!(s.other_intake_after < s.holder_intake_after, "the other takes less than the holder ({} against {})", s.other_intake_after, s.holder_intake_after);
    // Measured, not asserted: the same scene at the shipped `resolve_meat`, and a lone hound
    // over the whole watch.
    let shipped = FaunaConfig::default().founders[VH.index()].pack.expect("pack").tactics.resolve_meat;
    let (d, ..) = carcass_scene(5701, 3.0, shipped, None, secs);
    let lone90 = lone_intake(5701, secs);
    for (label, x) in [("resolve_meat 3", &s), ("resolve_meat shipped", &d)] {
        eprintln!(
            "BONDS-RIVAL-MEAT2 even scene, {label}: meetings {} yields {} (A {}, B {}); holder {:?} (tie {}); intake in {secs} s A {} B {} against a lone hound's {lone90}; end wounds A {} B {}; dead A {} B {}; the holder's yields came from {:?}",
            x.meetings, x.yields, x.yields_by[0], x.yields_by[1], x.holder.map(|(h, t)| (if h == a { "A" } else { "B" }, t)), x.tie, x.intake[0], x.intake[1], x.wounds[0], x.wounds[1], x.dead[0], x.dead[1], x.holder_yield_from
        );
    }
}

// ------------------------------------------------------------------ (b), (c) the hold

/// A at 5.125 m facing east, B 2 m east facing it, both full size and unhurt (1 against 1: neither
/// yields under 0.5 × 1); a 30 s display (A stands facing B throughout the watch); B driven
/// standing (forward 0, feed off: it runs no tactic of its own). Steps until A names B in a
/// meeting.
fn standoff(seed: u64, keep_s: f64) -> (World, Fauna, Flora, u64, u64) {
    let w = clock_off(seed);
    let mut f = fauna(config(keep_s, 30.0, 0.0));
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
