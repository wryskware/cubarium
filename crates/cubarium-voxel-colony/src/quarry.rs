//! **What a colonist may hunt, and its odds** (HUNT-ODDS; Wrysk, 2026-10-25: "they should have
//! a sense of how likely they are to be able to do a job vs its safety ... a strong weapon tips
//! those odds, so it doesnt ahve to make them more bold, it just changes the calculus they use to
//! make the decision. also ... danger falls when multiple go. for the same mechanism ... not
//! something hard coded like if hunting groups then ++decide";
//! `design/hunt-odds-2026-10-25.md`).
//!
//! **Can a colonist hunt it** ([`can_hunt`]): not a colonist, not a flyer, and its body at least
//! `landing.ready.prey_min_body_share` of a colonist's adult body. The hunter's rack ranks its
//! quarry by it; the summon readiness's `huntable` is it less the lineages that hunt colonists
//! and less the bodies a newcomer would refuse alone ([`newcomer_takes`]).
//!
//! **The estimate** ([`estimate`]) is the fight the strike machine would resolve, worked as
//! expectations from the same quantities (`cubarium_voxel_fauna`'s `step/act.rs`, `kick.rs`):
//! - **the hunters' side** — the colonist and the other colonists already on hunts of the same
//!   fight (its quarry or the kin counted with it). Each lands a hit with the chance the quarry
//!   neither dodges (`agility × awareness`, the colonist assuming it is seen) nor glances it off
//!   its shield, for `power × (S_hunter / S_quarry) × (1 − its armour)` of wound, `power` and the
//!   strike's phases its **weapon's** ([`Weapon`], bare hands today: the settlement's colonist
//!   strike). The kill needs `hits = ⌈room / mean damage⌉` landed hits (`room` the quarry's
//!   wound to death), so `hits / land` strikes, which the party throws together: the fight lasts
//!   `T = strikes × cycle / n`.
//! - **the odds** of the kill: the chance the party lands its `hits` among the strikes it has
//!   time for before the hunt is given up (`wood_meat.hunt_give_up_s`), a binomial tail.
//! - **the risk** to the colonist over the fight's `T`: the strikes of every striker in the
//!   fight that hunts colonists (the quarry and its counted kin), each striker's `T / cycle`
//!   shared among the party's `n` and each landing past its own dodge; the quarry's counter to
//!   each of its own strikes that reaches (no dodge); its kick-back to each of its landed hits,
//!   as fast as the kick recovers, past its dodge. Each blow wounds as the sim's does, capped at
//!   the colonist's own room; the risk is the expected wound over that room, at most 1.
//! - **the danger** the offer rule weighs is the risk per kill: `risk / odds`, at most 1 (0 with
//!   no risk). A poor chance of the kill makes each kill cost more tries of the same risk.
//!
//! So a weapon (more power, a faster strike) shortens the fight and lifts the odds; more hunters
//! share the strikes aimed at them and add their own, so the fight is shorter and each takes
//! fewer — the same arithmetic, no group term. Temperament does not enter: the colonist's bold
//! score still sets how much danger it accepts (`crate::offer::weigh`).
//!
//! **The colonist's own view**: the quarry and its kin as its senses hold them
//! ([`cubarium_voxel_fauna::ExtView::sensed`]: a sensed body's lineage, its length read as its
//! body, a limp read as a wound of `perception.lame_wound`); a quarry it does not sense now is
//! taken as a grown, unhurt adult of its lineage (the order names what it hunts). Its own body,
//! wound and reserve, and its fellow hunters' bodies, are the colony's own. Nothing here reads a
//! wild body's hidden state, writes anything, or scores an action.

use cubarium_voxel_fauna::perception::Track;
use cubarium_voxel_fauna::settlement::ColonistStrike;
use cubarium_voxel_fauna::{Animal, FaunaConfig, Founder};

use crate::boundary::{Ctx, Seat};
use crate::designate::{DesignationKind, Status};
use crate::ColonyState;

/// **Whether body `a` is one a colonist can hunt** (module note): not a colonist, not a flyer,
/// its body at least `prey_min_body_share` of the colonist's adult body.
pub fn can_hunt(config: &FaunaConfig, a: &Animal) -> bool {
    let Some(f) = a.founder else { return false };
    let least = config.settlement.landing.ready.prey_min_body_share.max(0.0) * config.founder(Founder::Colonist).core.body_max;
    f != Founder::Colonist && config.founder(f).flight.is_none() && a.body >= least
}

/// **A colonist's weapon** (the hook for crafted weapons): the strike table it strikes with —
/// its power (`power × (S_colonist / S_prey) × (1 − armour)` per landed hit), its reach and its
/// phases. Bare hands today: every colonist strikes with the settlement's colonist strike.
pub type Weapon = ColonistStrike;

/// The weapon colonist `_body` carries ([`Weapon`]): bare hands, the settlement's strike, until
/// weapons exist.
pub fn weapon_of<'a>(config: &'a FaunaConfig, _body: &Animal) -> &'a Weapon {
    &config.settlement.wood_meat.strike
}

/// **A body's standing in a fight**: its size (`S`, body over its lineage's mass scale), its
/// room (the wound still to take before death, `1 − wound`), its armour, and the chance it
/// dodges a blow aimed at it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stand {
    pub size: f64,
    pub room: f64,
    pub armour: f64,
    pub dodge: f64,
}

/// **A repeated blow**: its damage at equal size and the seconds from one to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Blow {
    pub damage: f64,
    pub cycle_s: f64,
}

/// **One hunter** of the party: its standing and its weapon's blow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hunter {
    pub stand: Stand,
    pub blow: Blow,
}

/// **The quarry**: its standing, the chance a landed strike glances off its shield, and its
/// answers — a counter to each strike that reaches it (damage at equal size), a kick-back to each
/// landed hit, and its own strikes at colonists when its lineage hunts them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quarry {
    pub stand: Stand,
    pub glance: f64,
    pub counter: Option<f64>,
    pub kick: Option<Blow>,
    pub strike: Option<Blow>,
}

/// **A fight to weigh**: the party (the deciding colonist first), the quarry, its kin that strike
/// at the hunters (each its size and blow), and the seconds before the hunt is given up.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fight {
    pub party: Vec<Hunter>,
    pub quarry: Quarry,
    pub kin: Vec<(f64, Blow)>,
    pub give_up_s: f64,
}

/// **The estimate** (module note).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Odds {
    /// Landed hits the kill needs (`u32::MAX`: the party cannot wound it).
    pub hits: u32,
    /// The fight's expected length, seconds (at most the give-up).
    pub time_s: f64,
    /// The chance of the kill before the hunt is given up, 0..1.
    pub odds: f64,
    /// The deciding colonist's expected wound over the fight, over its room, 0..1.
    pub risk: f64,
    /// The risk per kill, `risk / odds`, 0..1: the danger the offer rule weighs.
    pub danger: f64,
}

/// `P(X ≥ k)` for `X ~ Binomial(n, p)`, summed in logs so long tails do not underflow.
fn at_least(n: u64, p: f64, k: u64) -> f64 {
    if k == 0 {
        return 1.0;
    }
    if k > n || !(p > 0.0) {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    let (lp, lq) = (p.ln(), (1.0 - p).ln());
    // ln pmf(0), then the recurrence pmf(i + 1) = pmf(i) · (n − i)/(i + 1) · p/(1 − p).
    let mut ln = n as f64 * lq;
    let mut terms = Vec::with_capacity((n - k + 1) as usize);
    for i in 0..n {
        if i >= k {
            terms.push(ln);
        }
        ln += ((n - i) as f64 / (i + 1) as f64).ln() + lp - lq;
    }
    terms.push(ln);
    let top = terms.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    (top.exp() * terms.iter().map(|t| (t - top).exp()).sum::<f64>()).clamp(0.0, 1.0)
}

/// **The fight worked out** (module note).
pub fn estimate(fight: &Fight) -> Odds {
    let Some(me) = fight.party.first() else { return Odds { hits: u32::MAX, ..Odds::default() } };
    let n = fight.party.len() as f64;
    let q = &fight.quarry;
    let give_up = fight.give_up_s.max(0.0);
    let land = ((1.0 - q.stand.dodge) * (1.0 - q.glance)).clamp(0.0, 1.0);
    let wound = |blow: &Blow, from: f64, onto: &Stand| {
        if onto.size > 0.0 { blow.damage.max(0.0) * from / onto.size * (1.0 - onto.armour).clamp(0.0, 1.0) } else { 0.0 }
    };
    let mean = |v: &dyn Fn(&Hunter) -> f64| fight.party.iter().map(v).sum::<f64>() / n;
    let damage = mean(&|h| wound(&h.blow, h.stand.size, &q.stand));
    let cycle = mean(&|h| h.blow.cycle_s.max(0.0));
    let room_q = q.stand.room.max(0.0);
    // The kill: the hits it needs, the strikes that lands them, and the fight's length.
    let (hits, time, odds) = if room_q <= 0.0 {
        (0, 0.0, 1.0)
    } else if damage > 0.0 && land > 0.0 && cycle > 0.0 {
        let hits = (room_q / damage).ceil().max(1.0);
        let time = (hits / land * cycle / n).min(give_up);
        let strikes = (n * give_up / cycle).floor() as u64;
        (hits.min(f64::from(u32::MAX - 1)) as u32, time, at_least(strikes, land, hits as u64))
    } else {
        (u32::MAX, give_up, 0.0)
    };
    // The risk: every blow aimed at it over the fight, each capped at its room.
    let room = me.stand.room.max(0.0);
    if room <= 0.0 {
        return Odds { hits, time_s: time, odds, risk: 1.0, danger: 1.0 };
    }
    let cap = |w: f64| w.min(room);
    let open = (1.0 - me.stand.dodge).clamp(0.0, 1.0);
    let mut harm = 0.0;
    let strikers = q.strike.map(|b| (q.stand.size, b)).into_iter().chain(fight.kin.iter().copied());
    for (size, blow) in strikers {
        if blow.cycle_s > 0.0 {
            harm += time / blow.cycle_s / n * open * cap(wound(&blow, size, &me.stand));
        }
    }
    let mine = if me.blow.cycle_s > 0.0 { time / me.blow.cycle_s } else { 0.0 };
    if let Some(c) = q.counter {
        // A counter answers each strike that reaches it, before any dodge; its armour applies.
        harm += mine * cap(wound(&Blow { damage: c, cycle_s: 0.0 }, q.stand.size, &me.stand));
    }
    if let Some(k) = q.kick {
        // A kick-back answers each landed hit, no faster than the kick recovers; no armour.
        let kicks = if k.cycle_s > 0.0 { (mine * land).min(time / k.cycle_s) } else { mine * land };
        let bare = Stand { armour: 0.0, ..me.stand };
        harm += kicks * open * cap(wound(&k, q.stand.size, &bare));
    }
    let risk = (harm / room).clamp(0.0, 1.0);
    let danger = if risk <= 0.0 { 0.0 } else if odds > 0.0 { (risk / odds).min(1.0) } else { 1.0 };
    Odds { hits, time_s: time, odds, risk, danger }
}

/// **A hunt weighed** for the offer rule: the estimate, and the bodies in its fight (the quarry
/// and its counted kin), which the sensed-threat danger leaves to it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hunt {
    pub odds: Odds,
    pub bodies: Vec<u64>,
}

/// A body's size from its lineage and its sensed length: the adult's body scaled by the length's
/// cube over the adult's length (body geometry grows as `body^(1/3)`), at most the adult's.
fn body_from_length(config: &FaunaConfig, f: Founder, length_m: f64) -> f64 {
    let phys = config.founder(f);
    let adult = phys.adult_body().length_m;
    if adult > 0.0 && length_m > 0.0 { phys.core.body_max * (length_m / adult).powi(3).min(1.0) } else { phys.core.body_max }
}

/// Colonist `body`'s standing ([`Stand`]): its size, room, armour and dodge (its agility, aware
/// of the blow, at its condition).
pub fn colonist_stand(config: &FaunaConfig, body: &Animal) -> Stand {
    let f = body.founder.unwrap_or(Founder::Colonist);
    let cap = config.founder(f).core.reserve_of(body.body);
    let condition = if cap > 0.0 { body.reserve / cap } else { 0.0 };
    stand_of(config, f, body.body, 1.0 - body.wound, condition)
}

/// A body of lineage `f`'s standing at body `body`, room `room` and condition `condition`.
fn stand_of(config: &FaunaConfig, f: Founder, body: f64, room: f64, condition: f64) -> Stand {
    let phys = config.founder(f);
    let dodge = cubarium_voxel_fauna::dodge_chance_with(&config.predation, phys.agility, config.predation.awareness_sensed, false, condition);
    Stand { size: phys.size(body), room, armour: phys.armour, dodge }
}

/// A weapon's repeated blow: its power, and the seconds of its whole strike.
fn blow_of(w: &Weapon) -> Blow {
    Blow { damage: w.power, cycle_s: w.windup_s + w.lunge_s + w.recovery_s }
}

/// A colonist's [`Hunter`]: its standing and its weapon's blow.
pub fn hunter_of(config: &FaunaConfig, body: &Animal) -> Hunter {
    Hunter { stand: colonist_stand(config, body), blow: blow_of(weapon_of(config, body)) }
}

/// **A newcomer's lone hunt** of a body of lineage `lineage` at body `body`: the estimate for one
/// colonist just landed (a grown, unhurt adult at full condition, bare hands) against it unhurt,
/// with no kin counted. The summon readiness asks it of the world's bodies before any colonist
/// is there to sense them.
pub fn newcomer_odds(config: &FaunaConfig, lineage: Founder, body: f64) -> Odds {
    let me = config.founder(Founder::Colonist);
    let hunter = Hunter { stand: stand_of(config, Founder::Colonist, me.core.body_max, 1.0, 1.0), blow: blow_of(&config.settlement.wood_meat.strike) };
    let quarry = quarry_of(config, lineage, body, 1.0, Founder::Colonist);
    estimate(&Fight { party: vec![hunter], quarry, kin: Vec::new(), give_up_s: config.settlement.wood_meat.hunt_give_up_s })
}

/// **Whether a newcomer would take a lone hunt of body `a`** ([`newcomer_odds`]): its danger
/// within the offer rule's allowance at normal dots for a colonist of middling temperament (bold
/// 0: `orders.danger_allow`, `crate::offer::weigh`). False for a body without a lineage.
pub fn newcomer_takes(config: &FaunaConfig, a: &Animal) -> bool {
    let orders = &config.settlement.orders;
    a.founder.is_some_and(|f| newcomer_odds(config, f, a.body).danger <= orders.allowance(orders.danger_allow, orders.normal_dots()))
}

/// The strike lineage `f` throws at colonists, if it hunts them.
pub fn strike_at_colonists(config: &FaunaConfig, f: Founder) -> Option<Blow> {
    let h = config.founder(f).active_hunter().filter(|h| h.hunts(Founder::Colonist))?;
    Some(Blow { damage: h.strike_power, cycle_s: h.windup_s + h.lunge_s + h.recovery_s })
}

/// **Lineage `lineage`'s quarry** at body `body` and room `room`, as colonists of lineage `me`
/// would meet it: aware of them (it dodges at its agility, at full condition), its shield up only
/// if `me` hunts its lineage (HUNKER: a shield goes up at a threat), its counter when grown and
/// without a kick, its kick-back, and its strikes when its lineage hunts colonists.
pub fn quarry_of(config: &FaunaConfig, lineage: Founder, body: f64, room: f64, me: Founder) -> Quarry {
    let phys = config.founder(lineage);
    let stand = stand_of(config, lineage, body, room, 1.0);
    let shields = phys.hunker.enabled && config.founder(me).active_hunter().is_some_and(|h| h.hunts(lineage));
    let glance = if shields { phys.hunker.shield_of(body, phys.core.birth_body, 1.0 - room) } else { 0.0 };
    let grown = body >= phys.core.birth_body;
    let counter = if phys.kick.is_none() && grown { phys.counter.map(|c| c.damage) } else { None };
    let kick = phys.kick.filter(|k| k.kick_back).map(|k| Blow { damage: k.damage, cycle_s: k.windup_s + k.recovery_s });
    Quarry { stand, glance, counter, kick, strike: strike_at_colonists(config, lineage) }
}

/// **Hunt order `kind` weighed for colonist `seat`** (module note): `None` unless it is a hunt of
/// a body in the frozen view. `sensed` is what the colonist senses ([`ExtView::sensed`]); `at`
/// the work's place, metres (the quarry's place when it is not sensed).
///
/// [`ExtView::sensed`]: cubarium_voxel_fauna::ExtView::sensed
pub(crate) fn hunt(f: &Ctx<'_>, state: &ColonyState, seat: &Seat, kind: &DesignationKind, sensed: &[Track], at: [f64; 3]) -> Option<Hunt> {
    hunt_with(f, state, seat, kind, sensed, at, &[])
}

/// [`hunt`] with `mates` in the party besides the colonists already on hunts of the same fight
/// (HUNT-PARTY: a mustering party's other seats, `crate::stations`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn hunt_with(f: &Ctx<'_>, state: &ColonyState, seat: &Seat, kind: &DesignationKind, sensed: &[Track], at: [f64; 3], mates: &[Hunter]) -> Option<Hunt> {
    let DesignationKind::Hunt { animal } = *kind else { return None };
    let config = f.config;
    let lineage = f.view.body(animal)?.founder?;
    let phys = config.founder(lineage);
    let seen = sensed.iter().find(|t| t.id == animal);
    let body = seen.map_or(phys.core.body_max, |t| body_from_length(config, lineage, t.size_m));
    let room = if seen.is_some_and(|t| t.lame) { 1.0 - config.perception.lame_wound } else { 1.0 };
    let (qx, qz) = seen.map_or((at[0], at[2]), |t| (t.x, t.z));
    let me = seat.body.founder.unwrap_or(Founder::Colonist);
    let quarry = quarry_of(config, lineage, body, room, me);
    // Its kin the colonist senses near it; those of a lineage that hunts colonists strike.
    let radius = f.knobs.wood_meat.hunt_kin_radius_m.max(0.0);
    let mut bodies = vec![animal];
    let mut kin = Vec::new();
    for t in sensed {
        if t.id == animal || usize::from(t.lineage) != lineage.index() {
            continue;
        }
        let (dx, dz) = crate::route::wrapped(qx, qz, t.x, t.z, f.wrap);
        if dx.hypot(dz) > radius {
            continue;
        }
        bodies.push(t.id);
        if let Some(blow) = quarry.strike {
            kin.push((phys.size(body_from_length(config, lineage, t.size_m)), blow));
        }
    }
    bodies.sort_unstable();
    // The party: it, then the colonists already on hunts in the same fight.
    let mut party = vec![hunter_of(config, &seat.body)];
    for d in &state.designations.list {
        let (&DesignationKind::Hunt { animal: a }, Status::Claimed(by)) = (&d.kind, d.status) else { continue };
        if by == seat.id || bodies.binary_search(&a).is_err() {
            continue;
        }
        if let Some(b) = f.view.body(by) {
            party.push(hunter_of(config, b));
        }
    }
    party.extend_from_slice(mates);
    let odds = estimate(&Fight { party, quarry, kin, give_up_s: f.knobs.wood_meat.hunt_give_up_s });
    Some(Hunt { odds, bodies })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A hunter of size `size`, unhurt, unarmoured, never dodging, striking `damage` every `cycle_s`.
    fn hunter(size: f64, damage: f64, cycle_s: f64) -> Hunter {
        Hunter { stand: Stand { size, room: 1.0, armour: 0.0, dodge: 0.0 }, blow: Blow { damage, cycle_s } }
    }

    fn quarry(size: f64) -> Quarry {
        Quarry { stand: Stand { size, room: 1.0, armour: 0.0, dodge: 0.0 }, ..Quarry::default() }
    }

    /// Hand-worked: equal sizes, half a wound a hit, so two hits; a strike every 2 s, so the
    /// fight is 4 s alone. The quarry strikes 0.25 every 1 s: 4 strikes, a whole wound (risk 1).
    /// Two hunters: the 2 hits in 2 s, its 2 strikes shared, one each: 0.25.
    #[test]
    fn the_fight_is_the_strike_arithmetic_and_a_second_hunter_shares_it() {
        let q = Quarry { strike: Some(Blow { damage: 0.25, cycle_s: 1.0 }), ..quarry(1.0) };
        let alone = estimate(&Fight { party: vec![hunter(1.0, 0.5, 2.0)], quarry: q, kin: vec![], give_up_s: 100.0 });
        assert_eq!(alone.hits, 2);
        assert!((alone.time_s - 4.0).abs() < 1e-9, "{alone:?}");
        assert!((alone.odds - 1.0).abs() < 1e-9);
        assert!((alone.risk - 1.0).abs() < 1e-9, "4 strikes of 0.25: {alone:?}");
        let pair = estimate(&Fight { party: vec![hunter(1.0, 0.5, 2.0); 2], quarry: q, kin: vec![], give_up_s: 100.0 });
        assert!((pair.time_s - 2.0).abs() < 1e-9, "{pair:?}");
        assert!((pair.risk - 0.25).abs() < 1e-9, "2 strikes shared by 2, 0.25 each: {pair:?}");
        assert!((pair.danger - 0.25).abs() < 1e-9);
    }

    /// A stronger weapon kills in fewer hits, so the fight is shorter and the risk lower, with
    /// nothing about the colonist's temperament in it.
    #[test]
    fn a_stronger_weapon_lowers_the_risk() {
        let q = Quarry { strike: Some(Blow { damage: 0.1, cycle_s: 1.0 }), ..quarry(1.0) };
        let bare = estimate(&Fight { party: vec![hunter(1.0, 0.2, 2.0)], quarry: q, kin: vec![], give_up_s: 100.0 });
        let armed = estimate(&Fight { party: vec![hunter(1.0, 0.5, 2.0)], quarry: q, kin: vec![], give_up_s: 100.0 });
        assert!(armed.hits < bare.hits && armed.risk < bare.risk, "bare {bare:?} armed {armed:?}");
    }

    /// A quarry with no answer and no kin is no danger, however long the fight; one the party
    /// cannot wound has no odds, and with an answer it is all danger.
    #[test]
    fn no_answer_no_danger_and_no_odds_all_danger() {
        let calm = estimate(&Fight { party: vec![hunter(1.0, 0.01, 2.0)], quarry: quarry(1.0), kin: vec![], give_up_s: 10.0 });
        assert_eq!(calm.risk, 0.0);
        assert_eq!(calm.danger, 0.0);
        let q = Quarry { stand: Stand { armour: 1.0, ..quarry(1.0).stand }, counter: Some(0.1), ..quarry(1.0) };
        let hopeless = estimate(&Fight { party: vec![hunter(1.0, 0.5, 2.0)], quarry: q, kin: vec![], give_up_s: 10.0 });
        assert_eq!(hopeless.odds, 0.0);
        assert!(hopeless.risk > 0.0);
        assert_eq!(hopeless.danger, 1.0);
    }

    /// Kin that strike add their blows to the quarry's.
    #[test]
    fn striking_kin_add_risk() {
        let blow = Blow { damage: 0.02, cycle_s: 1.0 };
        let q = Quarry { strike: Some(blow), ..quarry(1.0) };
        let lone = estimate(&Fight { party: vec![hunter(1.0, 0.25, 2.0)], quarry: q, kin: vec![], give_up_s: 100.0 });
        let pack = estimate(&Fight { party: vec![hunter(1.0, 0.25, 2.0)], quarry: q, kin: vec![(1.0, blow); 2], give_up_s: 100.0 });
        assert!((pack.risk - 3.0 * lone.risk).abs() < 1e-9, "lone {lone:?} pack {pack:?}");
    }

    /// **The predictions table** (`design/hunt-odds-2026-10-25.md`): unarmed adult colonists,
    /// alone and in twos and threes, against adult quarry of each lineage at the config's
    /// values, with 0 and 3 striking kin. Prints; asserts nothing.
    #[test]
    #[ignore = "study: run by name"]
    fn hunt_odds_table() {
        let config = FaunaConfig::default();
        let col = config.founder(Founder::Colonist);
        let w = &config.settlement.wood_meat.strike;
        let dodge = cubarium_voxel_fauna::dodge_chance_with(&config.predation, col.agility, config.predation.awareness_sensed, false, 1.0);
        let h = Hunter { stand: Stand { size: col.size(col.core.body_max), room: 1.0, armour: col.armour, dodge }, blow: Blow { damage: w.power, cycle_s: w.windup_s + w.lunge_s + w.recovery_s } };
        println!("colonist {h:?}");
        for lineage in [Founder::Browser, Founder::Lanternjaw, Founder::Chorister, Founder::Loftstrider] {
            let phys = config.founder(lineage);
            let q = quarry_of(&config, lineage, phys.core.body_max, 1.0, Founder::Colonist);
            println!("{lineage:?} {q:?}");
            for kin in [0usize, 3] {
                if kin > 0 && q.strike.is_none() {
                    continue;
                }
                for n in 1..=3 {
                    let blows = q.strike.map(|b| vec![(q.stand.size, b); kin]).unwrap_or_default();
                    let o = estimate(&Fight { party: vec![h; n], quarry: q, kin: blows, give_up_s: config.settlement.wood_meat.hunt_give_up_s });
                    println!("  kin {kin} party {n}: hits {} time {:.1} s odds {:.3} risk {:.3} danger {:.3}", o.hits, o.time_s, o.odds, o.risk, o.danger);
                }
            }
        }
        // What the summon readiness counts: a newcomer's lone hunt of each lineage, adult and at birth.
        for lineage in Founder::ALL {
            let core = &config.founder(lineage).core;
            for (stage, body) in [("adult", core.body_max), ("birth", core.birth_body)] {
                let o = newcomer_odds(&config, lineage, body);
                println!("newcomer vs {lineage:?} {stage} body {body:.3}: odds {:.3} risk {:.3} danger {:.3}", o.odds, o.risk, o.danger);
            }
        }
    }

    /// The binomial tail against hand sums.
    #[test]
    fn the_odds_are_a_binomial_tail() {
        assert!((at_least(1, 0.5, 1) - 0.5).abs() < 1e-12);
        assert!((at_least(3, 0.5, 2) - 0.5).abs() < 1e-12);
        assert!((at_least(2, 0.25, 1) - (1.0 - 0.75 * 0.75)).abs() < 1e-12);
        assert_eq!(at_least(2, 0.9, 3), 0.0);
        assert!(at_least(2000, 0.5, 10) > 0.999_999);
    }
}
