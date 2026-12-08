//! **Bonds** (BONDS stage 1, the bond plan of 2026-12-04 §2): one body's memory of the others
//! it knows. A bond is held by one body about one peer; the peer's own table holds the other
//! side, and the two need not agree. Nothing here stores a pack: a pack is read out of the
//! pack odours on demand ([`crate::social::groups`]); who is a packmate is the odour's to say
//! ([`crate::odour`]), not a slot's.
//!
//! - **A slot** ([`Bond`]): the peer's id, a kind ([`BondKind`]), a strength 0-1 as it stood
//!   when they last met, that tick, and for a care tie the tick its young stops being
//!   dependent. At most `social.bond_slots` slots; only occupied ones exist (and are saved).
//! - **Fading is lazy**: a slot read at tick `now` has strength `s × 0.5^(apart /
//!   half_fade)`, and a care tie never reads under `group_level` while its young is dependent.
//!   A slot reading under `bond_drop` is free.
//! - **Growth** ([`Bonds::grow`]): time near and calm adds `dt / familiar_after × w × (1 −
//!   s)`, saturating at 1.
//! - **Replacement**: a new peer takes a free slot; with none, the weakest slot that is neither
//!   a mate's nor a dependent young's, and only when that reads under `familiar_level`. The
//!   care and pairing events ([`Bonds::note`] with a mate or care kind) replace the weakest
//!   unprotected slot whatever it reads, so a birth or a pairing is never lost to a full table
//!   of friends.
//! - **Events** ([`on_birth`], [`on_feed`], [`on_pair`], [`on_contest`]): each writes two or
//!   more bodies' tables, so each is run by its caller in a serial stage or through a claim, as
//!   its doc says. A body's growth at its own sensing writes only its own table.

use serde::{Deserialize, Serialize};

use crate::side::LiveKind;
use crate::temperament::{Dials, Sign, Trait};
use crate::{Animal, DT, FaunaConfig, Founder, Social};

/// What a bond is to its holder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BondKind {
    /// Its mate: at most one slot of a table.
    Mate,
    /// One that raised or feeds it (held by a young).
    Parent,
    /// A young it raised or feeds (held by a carer).
    Young,
    /// Any other body it knows by time together.
    Companion,
    /// One it met in a contest, and whether it won.
    Rival { won: bool },
}

impl BondKind {
    /// A care tie: parent or young.
    pub fn is_care(self) -> bool {
        matches!(self, BondKind::Parent | BondKind::Young)
    }
}

/// **One slot** (module note).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bond {
    pub peer: u64,
    pub kind: BondKind,
    /// The strength when they last met, 0-1 (read it through [`Bond::read`]).
    pub strength: f32,
    /// The tick they last met (or an event wrote the slot).
    pub met: u64,
    /// For a care tie: the tick its young stops being dependent (0: not a dependent's).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub care_until: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// **The bond rules of one lineage** in one world: its [`Social`] table and the world day the
/// table's day knobs are counted in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    pub social: Social,
    /// The world day, seconds ([`crate::LifeConfig::ecological_day_s`]).
    pub day_s: f64,
}

impl Rules {
    /// Lineage `f`'s rules; `None` for a lineage with no social table.
    pub fn of(config: &FaunaConfig, f: Founder) -> Option<Rules> {
        config.founder(f).social.map(|social| Rules { social, day_s: config.life.ecological_day_s })
    }

    /// Body `a`'s lineage's rules.
    pub fn of_body(config: &FaunaConfig, a: &Animal) -> Option<Rules> {
        Rules::of(config, a.founder?)
    }

    /// The half-life of a tie apart, seconds.
    pub fn half_fade_s(&self) -> f64 {
        self.social.half_fade_days * self.day_s
    }

    /// The time together that takes a tie towards `group_level`, seconds, before temperament.
    pub fn familiar_after_s(&self) -> f64 {
        self.social.familiar_after_days * self.day_s
    }

    /// The most slots a table holds.
    pub fn slots(&self) -> usize {
        self.social.bond_slots as usize
    }
}

/// **Body `a`'s time to familiarity**, seconds: its lineage's `familiar_after` scaled by its
/// social dial (a social body bonds sooner, by at most the dial's amplitude, ±40 % as
/// shipped). `None` for a lineage with no social table.
pub fn familiar_after_s(config: &FaunaConfig, a: &Animal) -> Option<f64> {
    let r = Rules::of_body(config, a)?;
    Some(Dials::of(config, a).mul(Trait::Social, Sign::Down, r.familiar_after_s()))
}

impl Bond {
    /// **The strength at tick `now`** (lazy fade): `strength × 0.5^(apart / half_fade)`, held at
    /// `group_level` or above while it is a dependent young's care tie (`now < care_until`).
    pub fn read(&self, now: u64, r: &Rules) -> f64 {
        let s = f64::from(self.strength);
        let half = r.half_fade_s();
        let apart = now.saturating_sub(self.met) as f64 * DT;
        let faded = if half > 0.0 && apart > 0.0 { s * 0.5f64.powf(apart / half) } else { s };
        if self.dependent_care(now) { faded.max(r.social.group_level) } else { faded }
    }

    /// A care tie whose young is still dependent at `now`.
    pub fn dependent_care(&self, now: u64) -> bool {
        self.kind.is_care() && now < self.care_until
    }

    /// Never replaced: a live mate's slot, or a dependent young's care tie.
    pub fn protected(&self, now: u64, r: &Rules) -> bool {
        self.dependent_care(now) || (self.kind == BondKind::Mate && self.read(now, r) >= r.social.bond_drop)
    }

    fn fresh(peer: u64, now: u64) -> Bond {
        Bond { peer, kind: BondKind::Companion, strength: 0.0, met: now, care_until: 0 }
    }
}

/// **A drawn contest** (BONDS-RIVAL-MEAT3; the parent's rule on Wrysk's standing go, 2026-12-06:
/// when both sides of one meeting yield, neither holds the other as a rival it lost to or beat
/// from it), between `a` and `b` at tick `now`: each one ends holding the other as a neutral
/// acquaintance (BONDS-RIVAL-MEAT4: never nothing). A live rival's slot turns a companion's at
/// the strength it has; with no live slot for the other, a fresh companion's at the contest's
/// strength (`familiar_level`, as [`on_contest`] writes); any other live slot (a companion's, a
/// care or mate tie) is already neutral and stays. So it reads neutral in a meeting and as a
/// known neighbour under `group_level`. A full table with no weak slot to give takes nothing,
/// as [`Bonds::note`]. It writes two bodies, so its caller runs it **in a serial stage** (the
/// meeting, on the serial lane).
pub(crate) fn on_draw(bonds: &mut LiveKind<'_, Bonds>, r: &Rules, now: u64, a: u64, b: u64) {
    for (holder, peer) in [(a, b), (b, a)] {
        let before = bonds.get(&holder).cloned();
        let mut t = before.clone().unwrap_or_default();
        let mut had = false;
        for s in t.slots.iter_mut().filter(|s| s.peer == peer && s.read(now, r) >= r.social.bond_drop) {
            had = true;
            if matches!(s.kind, BondKind::Rival { .. }) {
                s.kind = BondKind::Companion;
            }
        }
        if !had {
            t.note(peer, BondKind::Companion, r.social.familiar_level, now, r, 0);
        }
        if before.as_ref() != Some(&t) {
            bonds.insert(holder, t);
        }
    }
}

/// **A body's bond table** (module note), the side kind `bonds`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Bonds {
    slots: Vec<Bond>,
}

crate::memory::owner!(Bonds { vectors [slots] maps [] fields [] });

/// How a write may take a slot when the table is full.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Take {
    /// Only a slot under `familiar_level` (growth, companions, rivals).
    Weak,
    /// The weakest unprotected slot whatever it reads (care ties and pairing).
    Any,
}

impl Bonds {
    /// Every slot as stored (some may read as free: [`Bonds::live`]).
    pub fn slots(&self) -> &[Bond] {
        &self.slots
    }

    /// The slots that read at or above `bond_drop` at `now`.
    pub fn live<'a>(&'a self, now: u64, r: &'a Rules) -> impl Iterator<Item = &'a Bond> + 'a {
        self.slots.iter().filter(move |b| b.read(now, r) >= r.social.bond_drop)
    }

    /// `peer`'s slot, if it is live at `now`.
    pub fn get(&self, peer: u64, now: u64, r: &Rules) -> Option<&Bond> {
        self.slots.iter().find(|b| b.peer == peer && b.read(now, r) >= r.social.bond_drop)
    }

    /// `peer`'s tie at `now`; 0 for none (or a freed slot).
    pub fn strength(&self, peer: u64, now: u64, r: &Rules) -> f64 {
        self.get(peer, now, r).map_or(0.0, |b| b.read(now, r))
    }

    /// Its mate at `now`, if it holds a live mate slot.
    pub fn mate(&self, now: u64, r: &Rules) -> Option<u64> {
        self.live(now, r).find(|b| b.kind == BondKind::Mate).map(|b| b.peer)
    }

    /// `peer`'s slot gone (its death, or a caller's forgetting).
    pub fn forget(&mut self, peer: u64) {
        self.slots.retain(|b| b.peer != peer);
    }

    /// `peer`'s slot index at `now`, taking one by the replacement rule (module note) when it
    /// has none; `None` when the table is full of ties it may not replace. A slot under
    /// `bond_drop` is free: any newcomer takes it first (the weakest of a full table). A
    /// stranger's companion slot keeps what it has grown while it is under `bond_drop`, so a
    /// tie can rise from nothing; a freed slot of any other kind starts again as a stranger's.
    fn slot_for(&mut self, peer: u64, now: u64, r: &Rules, take: Take) -> Option<usize> {
        if let Some(i) = self.slots.iter().position(|b| b.peer == peer) {
            let b = &self.slots[i];
            if b.kind != BondKind::Companion && !b.protected(now, r) && b.read(now, r) < r.social.bond_drop {
                self.slots[i] = Bond::fresh(peer, now);
            }
            return Some(i);
        }
        if self.slots.len() < r.slots() {
            self.slots.push(Bond::fresh(peer, now));
            return Some(self.slots.len() - 1);
        }
        let weakest = (0..self.slots.len())
            .filter(|&i| !self.slots[i].protected(now, r))
            .min_by(|&i, &j| self.slots[i].read(now, r).total_cmp(&self.slots[j].read(now, r)).then(i.cmp(&j)))?;
        let s = self.slots[weakest].read(now, r);
        if take == Take::Weak && s >= r.social.bond_drop && s >= r.social.familiar_level {
            return None;
        }
        self.slots[weakest] = Bond::fresh(peer, now);
        Some(weakest)
    }

    /// **Time together** (the update rule): `peer` near and both calm for `dt_s` seconds, at
    /// weight `w` (1, or `together_rest_weight` resting or eating together), with the holder's
    /// own `familiar_after_s` ([`familiar_after_s`]): `s ← s_eff + dt / familiar_after × w × (1 −
    /// s_eff)`, met now. A new peer takes a slot by the replacement rule; `false` when the table
    /// had none for it. The body's own table only: its own sensing writes it.
    pub fn grow(&mut self, peer: u64, now: u64, r: &Rules, dt_s: f64, w: f64, familiar_after_s: f64) -> bool {
        let Some(i) = self.slot_for(peer, now, r, Take::Weak) else { return false };
        let b = &mut self.slots[i];
        let s = b.read(now, r);
        let step = if familiar_after_s > 0.0 { (dt_s / familiar_after_s * w).max(0.0) } else { 1.0 };
        b.strength = (s + step * (1.0 - s)).clamp(0.0, 1.0) as f32;
        b.met = now;
        true
    }

    /// **An event's write** of `peer`'s slot: its tie raised to at least `at_least`, met now,
    /// and its kind set to `kind` where the kind order allows (a mate's kind overrides any
    /// other, and a care kind any but a mate's; a rival's never overrides a mate's or a care
    /// tie; a companion's never changes a kind). A mate write leaves no other mate slot (the
    /// old one becomes a companion). `care_until` (0 none) only moves later. A mate or care
    /// write takes the weakest unprotected slot of a full table; others only a weak one.
    /// `false` when the table had no slot for it. The holder's own table only.
    pub fn note(&mut self, peer: u64, kind: BondKind, at_least: f64, now: u64, r: &Rules, care_until: u64) -> bool {
        let take = if kind == BondKind::Mate || kind.is_care() { Take::Any } else { Take::Weak };
        let Some(i) = self.slot_for(peer, now, r, take) else { return false };
        if kind == BondKind::Mate {
            for (j, b) in self.slots.iter_mut().enumerate() {
                if j != i && b.kind == BondKind::Mate {
                    b.kind = BondKind::Companion;
                }
            }
        }
        let b = &mut self.slots[i];
        let s = b.read(now, r).max(at_least).clamp(0.0, 1.0);
        b.kind = match (b.kind, kind) {
            (_, BondKind::Mate) | (BondKind::Mate, _) => BondKind::Mate,
            (_, k) if k.is_care() => k,
            (old, BondKind::Rival { .. }) if old.is_care() => old,
            (_, k @ BondKind::Rival { .. }) => k,
            (old, _) => old,
        };
        b.strength = s as f32;
        b.met = now;
        b.care_until = b.care_until.max(care_until);
        true
    }
}

/// **A birth's bonds** (§2 "Births ... write their own events"), at tick `now`, for `litter`
/// born to `carrier` with `mate` (its mate, if any), whose young stay dependent for
/// `care_ticks`:
/// - carrier ↔ each newborn: young and parent at `birth_bond`, care ties;
/// - mate ↔ each newborn: young and parent at `birth_bond_others`, care ties;
/// - littermates: companions at `littermate_bond`.
///
/// The rest of the pack knows a newborn by its odour, its carrier's ([`crate::odour`]), not
/// by a slot written at the birth.
///
/// It writes every body named, so its caller runs it **in a serial stage** (the births lane),
/// never in a per-body pass. A body with no table gets one.
// Its callers are the rule packages that follow stage 1's core (births, provisioning,
// pairing, contests).
#[allow(dead_code)]
pub(crate) fn on_birth(
    bonds: &mut LiveKind<'_, Bonds>,
    r: &Rules,
    now: u64,
    care_ticks: u64,
    carrier: u64,
    mate: Option<u64>,
    litter: &[u64],
) {
    let s = &r.social;
    let until = now.saturating_add(care_ticks);
    let mut put = |holder: u64, peer: u64, kind: BondKind, at: f64, care: u64| {
        bonds.entry(holder).or_default().note(peer, kind, at, now, r, care);
    };
    for &y in litter {
        put(carrier, y, BondKind::Young, s.birth_bond, until);
        put(y, carrier, BondKind::Parent, s.birth_bond, until);
        if let Some(m) = mate.filter(|&m| m != carrier) {
            put(m, y, BondKind::Young, s.birth_bond_others, until);
            put(y, m, BondKind::Parent, s.birth_bond_others, until);
        }
        for &z in litter.iter().filter(|&&z| z != y) {
            put(y, z, BondKind::Companion, s.littermate_bond, 0);
        }
    }
}

/// **A food transfer's bonds**: `giver` fed `young` for `dt_s` seconds at tick `now`; both
/// care ties grow as time together at `care_weight` (each with its holder's own familiar
/// time), and become young and parent ties, held while the young is dependent (`care_until`,
/// [`crate::social::care_until`]). It writes two bodies, so its caller runs it **in a serial
/// stage** (the provisioning upkeep).
// Its callers are the rule packages that follow stage 1's core (births, provisioning,
// pairing, contests).
#[allow(dead_code)]
pub(crate) fn on_feed(
    bonds: &mut LiveKind<'_, Bonds>,
    r: &Rules,
    now: u64,
    dt_s: f64,
    (giver, giver_familiar_s): (u64, f64),
    (young, young_familiar_s): (u64, f64),
    care_until: u64,
) {
    let w = r.social.care_weight;
    for (holder, peer, kind, fa) in
        [(giver, young, BondKind::Young, giver_familiar_s), (young, giver, BondKind::Parent, young_familiar_s)]
    {
        let t = bonds.entry(holder).or_default();
        if t.note(peer, kind, 0.0, now, r, care_until) {
            t.grow(peer, now, r, dt_s, w, fa);
        }
    }
}

/// **A pairing** of `a` and `b` at tick `now`: checked again that neither holds a live mate
/// other than the other, then both mate slots written at `pair_level` or their tie if
/// stronger. `false` (nothing written) when either is taken, or a table had no slot. It writes
/// two bodies, so it is **a claim**: its caller commits it after the parallel pass, in body
/// order, so that the first of two conflicting pairings wins.
// Its callers are the rule packages that follow stage 1's core (births, provisioning,
// pairing, contests).
#[allow(dead_code)]
pub(crate) fn on_pair(bonds: &mut LiveKind<'_, Bonds>, r: &Rules, now: u64, a: u64, b: u64) -> bool {
    if a == b {
        return false;
    }
    let free = |other: u64, t: Option<&Bonds>| t.and_then(|t| t.mate(now, r)).is_none_or(|m| m == other);
    if !free(b, bonds.get(&a)) || !free(a, bonds.get(&b)) {
        return false;
    }
    let at = r.social.pair_level;
    let mut ta = bonds.get(&a).cloned().unwrap_or_default();
    let mut tb = bonds.get(&b).cloned().unwrap_or_default();
    if !ta.note(b, BondKind::Mate, at, now, r, 0) || !tb.note(a, BondKind::Mate, at, now, r, 0) {
        return false;
    }
    bonds.insert(a, ta);
    bonds.insert(b, tb);
    true
}

/// **A contest's ending** at tick `now`: `winner` remembers `loser` as a rival it beat and the
/// loser the winner as one it lost to, each at `familiar_level` or its tie if stronger (a
/// known neighbour, not a packmate). It writes two bodies, so its caller runs it **in a
/// serial stage**; a side that writes only its own slot calls [`Bonds::note`] itself.
// Its callers are the rule packages that follow stage 1's core (births, provisioning,
// pairing, contests).
#[allow(dead_code)]
pub(crate) fn on_contest(bonds: &mut LiveKind<'_, Bonds>, r: &Rules, now: u64, winner: u64, loser: u64) {
    let at = r.social.familiar_level;
    bonds.entry(winner).or_default().note(loser, BondKind::Rival { won: true }, at, now, r, 0);
    bonds.entry(loser).or_default().note(winner, BondKind::Rival { won: false }, at, now, r, 0);
}

/// **One bond as the inspector reads it** ([`crate::Fauna::bonds_of`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BondRead {
    pub peer: u64,
    pub kind: BondKind,
    /// The tie at the layer's tick, faded.
    pub strength: f64,
    /// The tick they last met.
    pub met: u64,
    /// A dependent young's care tie, held at `group_level`.
    pub dependent_care: bool,
}

impl crate::Fauna {
    /// **Body `id`'s bonds** at the layer's tick: every live slot, strongest first (the lower
    /// peer id on a tie). Empty for a body with none, or of a lineage with no social table.
    pub fn bonds_of(&self, id: u64) -> Vec<BondRead> {
        let now = self.tick;
        let Some(a) = self.animals().iter().find(|a| a.id == id) else { return Vec::new() };
        // RS-SKEWGAZE: a skewgaze's table is read with its own pair rules.
        let pair = (a.founder == Some(Founder::Skewgaze)).then(|| crate::skewgaze::rules(self.config()));
        let Some(r) = Rules::of_body(self.config(), a).or(pair) else { return Vec::new() };
        let Some(t) = self.side().bonds.get(&id) else { return Vec::new() };
        let mut out: Vec<BondRead> = t
            .live(now, &r)
            .map(|b| BondRead {
                peer: b.peer,
                kind: b.kind,
                strength: b.read(now, &r),
                met: b.met,
                dependent_care: b.dependent_care(now),
            })
            .collect();
        out.sort_by(|x, y| y.strength.total_cmp(&x.strength).then(x.peer.cmp(&y.peer)));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::side::{LiveSide, Overlay, SideTable};

    fn rules() -> Rules {
        Rules { social: Social::VEILHOUND, day_s: 720.0 }
    }

    fn ticks(s: f64) -> u64 {
        (s / DT).round() as u64
    }

    #[test]
    fn a_tie_grows_with_time_near_and_saturates() {
        let r = rules();
        let fa = r.familiar_after_s();
        let mut t = Bonds::default();
        let dt = 0.25;
        let mut now = 0;
        let mut last = 0.0;
        // Hand-worked: growth adds (1 - s) / F a second and the lazy fade, read at each sensing,
        // takes s ln2 / H, so ds/dt = a (1 - s) - b s with a = 1/F, b = ln2/H:
        // s(T) = a / (a + b) × (1 - e^(-(a + b) T)), saturating at a / (a + b).
        let (a, b) = (1.0 / fa, std::f64::consts::LN_2 / r.half_fade_s());
        let at = |time: f64| a / (a + b) * (1.0 - (-(a + b) * time).exp());
        for _ in 0..(fa / dt) as usize {
            now += ticks(dt);
            assert!(t.grow(7, now, &r, dt, 1.0, fa));
            // The raw slot: under bond_drop a tie reads as none, but it is growing.
            let s = t.slots()[0].read(now, &r);
            assert!(s > last, "it grows");
            last = s;
        }
        assert!((last - at(fa)).abs() < 0.01, "after F: {last} vs {}", at(fa));
        for _ in 0..(20.0 * fa / dt) as usize {
            now += ticks(dt);
            t.grow(7, now, &r, dt, 1.0, fa);
        }
        let s = t.strength(7, now, &r);
        assert!((s - a / (a + b)).abs() < 0.01, "saturates at a / (a + b): {s}");
        // Resting together (weight 2) saturates higher.
        for _ in 0..(20.0 * fa / dt) as usize {
            now += ticks(dt);
            t.grow(7, now, &r, dt, r.social.together_rest_weight, fa);
        }
        assert!(t.strength(7, now, &r) > s + 0.01);
    }

    #[test]
    fn a_tie_halves_per_half_fade_apart() {
        let r = rules();
        let mut t = Bonds::default();
        t.note(3, BondKind::Companion, 0.8, 0, &r, 0);
        let h = ticks(r.half_fade_s());
        assert!((t.strength(3, h, &r) - 0.4).abs() < 1e-6);
        assert!((t.strength(3, 2 * h, &r) - 0.2).abs() < 1e-6);
        // Under bond_drop the slot is free.
        assert_eq!(t.strength(3, 10 * h, &r), 0.0);
        assert!(t.get(3, 10 * h, &r).is_none());
    }

    #[test]
    fn a_dependent_young_care_tie_holds_at_group_level_then_fades() {
        let r = rules();
        let mut t = Bonds::default();
        let until = ticks(10.0 * r.half_fade_s());
        t.note(9, BondKind::Young, 1.0, 0, &r, until);
        let late = until - 1;
        assert!((t.strength(9, late, &r) - r.social.group_level).abs() < 1e-9, "held at group level");
        assert!(t.strength(9, until + ticks(r.half_fade_s()), &r) < r.social.group_level);
    }

    #[test]
    fn mate_and_dependent_slots_survive_a_crowd_of_newcomers() {
        let r = rules();
        let mut t = Bonds::default();
        let until = 1_000_000;
        t.note(1, BondKind::Mate, 0.06, 0, &r, 0);
        t.note(2, BondKind::Young, 0.06, 0, &r, until);
        // The rest of the table: faint companions.
        for p in 3..=8 {
            t.note(p, BondKind::Companion, 0.06, 0, &r, 0);
        }
        assert_eq!(t.slots().len(), 8);
        // A crowd of newcomers, each grown to the full.
        for p in 100..140 {
            t.note(p, BondKind::Companion, 0.0, 1, &r, 0);
            t.grow(p, 1, &r, 1.0, 1.0, 1.0);
        }
        assert_eq!(t.slots().len(), 8);
        assert_eq!(t.mate(1, &r), Some(1), "the mate's slot stays");
        assert!(t.get(2, 1, &r).is_some(), "the dependent young's slot stays");
        // The weak companions were replaced; strong newcomers then refuse to be.
        assert!((3..=8).all(|p| t.get(p, 1, &r).is_none()));
        assert!(!t.grow(999, 1, &r, 1.0, 1.0, 1.0), "a full table of strong ties takes no newcomer by growth");
    }

    #[test]
    fn a_care_event_takes_a_slot_from_a_full_table_of_friends() {
        let r = rules();
        let mut t = Bonds::default();
        for p in 1..=8 {
            t.note(p, BondKind::Companion, 0.9, 0, &r, 0);
        }
        assert!(!t.note(50, BondKind::Companion, 0.9, 0, &r, 0));
        assert!(t.note(50, BondKind::Young, 1.0, 0, &r, 10));
        assert_eq!(t.get(50, 0, &r).unwrap().kind, BondKind::Young);
    }

    #[test]
    fn one_mate_at_most() {
        let r = rules();
        let mut t = Bonds::default();
        t.note(1, BondKind::Mate, 1.0, 0, &r, 0);
        t.note(2, BondKind::Mate, 1.0, 0, &r, 0);
        assert_eq!(t.mate(0, &r), Some(2));
        assert_eq!(t.get(1, 0, &r).unwrap().kind, BondKind::Companion);
    }

    #[test]
    fn the_events_write_both_sides() {
        let r = rules();
        let table = SideTable::default();
        let mut over = Overlay::default();
        let mut side = LiveSide::over(&table, &mut over);
        on_birth(&mut side.bonds, &r, 5, 100, 1, Some(2), &[10, 11]);
        let b = |h: u64, p: u64| side.bonds.get(&h).and_then(|t| t.get(p, 5, &r).copied());
        assert_eq!(b(1, 10).unwrap().kind, BondKind::Young);
        assert_eq!(b(10, 1).unwrap().kind, BondKind::Parent);
        assert_eq!(b(10, 1).unwrap().care_until, 105);
        assert_eq!(b(2, 11).unwrap().kind, BondKind::Young);
        assert!(b(3, 10).is_none(), "no slot for a hound beside the birth");
        assert!((f64::from(b(10, 11).unwrap().strength) - r.social.littermate_bond).abs() < 1e-6);
        assert!(on_pair(&mut side.bonds, &r, 6, 3, 4));
        assert!(!on_pair(&mut side.bonds, &r, 6, 3, 5), "3 is taken");
        on_contest(&mut side.bonds, &r, 7, 4, 20);
        assert_eq!(side.bonds.get(&20).unwrap().get(4, 7, &r).unwrap().kind, BondKind::Rival { won: false });
        on_feed(&mut side.bonds, &r, 8, 1.0, (3, 1.0), (11, 1.0), 50);
        assert_eq!(side.bonds.get(&3).unwrap().get(11, 8, &r).unwrap().kind, BondKind::Young);
        assert_eq!(side.bonds.get(&11).unwrap().get(3, 8, &r).unwrap().kind, BondKind::Parent);
    }
}
