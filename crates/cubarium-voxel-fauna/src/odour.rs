//! **Pack odour** (BONDS-ODOUR; Wrysk 2026-12-06, design/veilhound.md, "The pack and its odour":
//! a Veilhound's pack is
//! the smell it carries, "extend or adapt the bonding model rather than making exceptions or
//! workarounds"): "is this my pack?" is read from a smell each hound carries, not from its
//! memory of each other hound. Three layers answer three questions:
//!
//! 1. **Odour** ([`Odour`], the side kind `odour`): at most [`KEYS`] weighted keys, weights
//!    summing to 1. Two hounds share a pack when the overlap of their odours (over keys, the
//!    smaller weight) is at least `social.odour_match`.
//!    - Every Veilhound carries one from its arrival ([`arrival_odour`]): a body introduced
//!      alone carries the one key of its own label; a founded group's members carry the
//!      group's label; a newborn copies its mother's. No other key is ever made.
//!    - It changes **only by sleeping beside others** ([`slept`]): a hound asleep with sleeping
//!      kin within `bond_near_m` moves its odour toward their mean by `dt / odour_take_days`
//!      at each sensing, then keeps its heaviest keys. Alone, or awake beside them, nothing
//!      changes and nothing fades: a disperser smells of home until it sleeps with others.
//!      Read from the frozen view, written to the sleeper's own body only.
//! 2. **Kin** ([`crate::kin`]): known for life from the pedigree as stored.
//! 3. **Memory** ([`crate::bonds`]): mate, care, rival and companion slots, fading as they do.
//!
//! **A relation** ([`relation`]): itself; a packmate (odours overlap at `odour_match`); a
//! known neighbour (a live slot of its own for the other, or kin at `kin_known_r` or closer by
//! the pedigree, for life); else a stranger. Kin in another pack is a known neighbour, never a
//! packmate: it meets its family on the full meeting ladder.

use serde::{Deserialize, Serialize};

use crate::Animal;
use crate::bonds::{Bonds, Rules};
use crate::kin::Kin;

/// The most keys an odour carries.
pub const KEYS: usize = 3;

/// **A hound's odour** (module note): its keys heaviest first (the lower key on a tie), each
/// with a weight above 0, summing to 1; the unused entries hold weight 0. No odour at all
/// (every weight 0) matches no one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Odour {
    keys: [u64; KEYS],
    weights: [f32; KEYS],
}

impl Odour {
    /// An odour of the one key `key` (a founding group's label).
    pub fn of_key(key: u64) -> Odour {
        let mut o = Odour::default();
        o.keys[0] = key;
        o.weights[0] = 1.0;
        o
    }

    /// An odour from `(key, weight)` pairs (a key may repeat; non-positive weights drop): the
    /// [`KEYS`] heaviest, renormalized to sum to 1. No pair left: no odour.
    pub fn from_weights(pairs: impl IntoIterator<Item = (u64, f64)>) -> Odour {
        let mut merged: Vec<(u64, f64)> = Vec::with_capacity(2 * KEYS);
        for (k, w) in pairs {
            if !(w > 0.0) || !w.is_finite() {
                continue;
            }
            match merged.iter_mut().find(|(m, _)| *m == k) {
                Some(e) => e.1 += w,
                None => merged.push((k, w)),
            }
        }
        merged.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
        merged.truncate(KEYS);
        let sum: f64 = merged.iter().map(|e| e.1).sum();
        let mut o = Odour::default();
        if sum > 0.0 {
            for (n, (k, w)) in merged.into_iter().enumerate() {
                o.keys[n] = k;
                o.weights[n] = (w / sum) as f32;
            }
        }
        o
    }

    /// An odour from its saved entries, as they were (heaviest first; the first [`KEYS`],
    /// non-positive weights dropped): a saved mark's ([`crate::marks`]).
    pub(crate) fn of_entries(pairs: &[(u64, f32)]) -> Odour {
        let mut o = Odour::default();
        for (n, &(k, w)) in pairs.iter().filter(|e| e.1 > 0.0 && e.1.is_finite()).take(KEYS).enumerate() {
            o.keys[n] = k;
            o.weights[n] = w;
        }
        o
    }

    /// Its entries as a save keeps them ([`Odour::of_entries`]): the keys it carries with
    /// their weights, heaviest first.
    pub(crate) fn saved(&self) -> Vec<(u64, f32)> {
        (0..KEYS).filter(|&n| self.weights[n] > 0.0).map(|n| (self.keys[n], self.weights[n])).collect()
    }

    /// Its keys and weights, heaviest first.
    pub fn entries(&self) -> impl Iterator<Item = (u64, f64)> + '_ {
        (0..KEYS).filter(|&n| self.weights[n] > 0.0).map(|n| (self.keys[n], f64::from(self.weights[n])))
    }

    /// Whether it carries no key.
    pub fn is_none(&self) -> bool {
        self.entries().next().is_none()
    }

    /// **Its pack key**: the heaviest key (the lower key on a tie), the label a read-out
    /// names its pack by. `None` for no odour.
    pub fn key(&self) -> Option<u64> {
        self.entries().next().map(|e| e.0)
    }

    /// The weight it carries of `key` (0 for none).
    pub fn weight(&self, key: u64) -> f64 {
        self.entries().find(|e| e.0 == key).map_or(0.0, |e| e.1)
    }

    /// **The overlap** of two odours, 0-1: over keys, the smaller weight.
    pub fn overlap(&self, o: &Odour) -> f64 {
        self.entries().map(|(k, w)| w.min(o.weight(k))).sum()
    }

    /// **Slept beside `others`** for a step of `step` (0-1, `dt / odour_take`): moved toward
    /// their mean by `step`, then its heaviest keys kept ([`Odour::from_weights`]). No others,
    /// or a step of 0: unchanged.
    pub fn slept_beside(&self, others: &[Odour], step: f64) -> Odour {
        let step = step.clamp(0.0, 1.0);
        if others.is_empty() || !(step > 0.0) {
            return *self;
        }
        let n = others.len() as f64;
        let own = self.entries().map(|(k, w)| (k, w * (1.0 - step)));
        let theirs = others.iter().flat_map(|o| o.entries().map(move |(k, w)| (k, w * step / n)));
        Odour::from_weights(own.chain(theirs))
    }
}

/// Whether odours `a` and `b` are one pack's under `r` (overlap at `odour_match` or above).
/// No odour on either side: never.
pub fn same_pack(r: &Rules, a: Option<&Odour>, b: Option<&Odour>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) if !a.is_none() && !b.is_none() => a.overlap(b) >= r.social.odour_match,
        _ => false,
    }
}

/// **What another body is to a hound** (module note).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// Itself.
    Itself,
    /// One of its pack: their odours overlap at `odour_match`.
    Packmate,
    /// Not its pack, but known: a live slot of its own for it, or kin at `kin_known_r`.
    Neighbour,
    /// Not known at all.
    Stranger,
}

/// **One side of a relation**: a body's id with its odour, its own bond table and its pedigree.
#[derive(Clone, Copy, Debug, Default)]
pub struct Who<'a> {
    pub id: u64,
    pub odour: Option<&'a Odour>,
    pub bonds: Option<&'a Bonds>,
    pub kin: Option<&'a Kin>,
}

/// **`other` as `me` knows it** at tick `now` under `me`'s rules (module note).
pub fn relation(r: &Rules, now: u64, me: Who<'_>, other: Who<'_>) -> Relation {
    if me.id == other.id {
        return Relation::Itself;
    }
    if same_pack(r, me.odour, other.odour) {
        return Relation::Packmate;
    }
    let met = me.bonds.is_some_and(|t| t.get(other.id, now, r).is_some());
    let kin = match (me.kin, other.kin) {
        (Some(a), Some(b)) => crate::kin::relatedness(me.id, a, other.id, b) >= r.social.kin_known_r,
        _ => false,
    };
    if met || kin { Relation::Neighbour } else { Relation::Stranger }
}

/// Body `id` as a relation's side reads it in `fauna`.
pub(crate) fn who<'a>(fauna: &crate::live::See<'a>, id: u64) -> Who<'a> {
    Who { id, odour: fauna.side.odour().get(&id), bonds: fauna.side.bonds().get(&id), kin: fauna.side.kin().get(&id) }
}

/// **`other` as body `me` knows it** now in `fauna` ([`relation`]); `None` when `me` is not in
/// the world or is of a lineage with no social table.
pub(crate) fn relation_in(fauna: &(impl crate::live::AsSee + ?Sized), me: u64, other: u64) -> Option<Relation> {
    let fauna = &fauna.see();
    let a = fauna.animal_by_id(me)?;
    let r = Rules::of_body(&fauna.config, a)?;
    Some(relation(&r, fauna.tick, who(fauna, me), who(fauna, other)))
}

/// **Body `a`'s odour after a sensing asleep** (module note), read from the frozen view `fauna`
/// over `tracks` (this sensing's), for a sensing interval of `dt_s` seconds: `None` when it
/// does not change (it is awake, of a lineage with no social table, carries no odour, or no
/// sleeping kin with an odour lies within `bond_near_m`). Every Veilhound carries an odour
/// from its arrival ([`arrival_odour`]), so an odour moves only from one it has: never an
/// empty one taken over whole. Its caller writes it to `a`'s own body only.
pub(crate) fn slept(fauna: &crate::live::See<'_>, a: &Animal, tracks: &[crate::Track], dt_s: f64) -> Option<Odour> {
    if a.state != crate::State::Asleep {
        return None;
    }
    let r = Rules::of_body(&fauna.config, a)?;
    let take_s = r.social.odour_take_days * r.day_s;
    let step = if take_s > 0.0 { dt_s / take_s } else { 1.0 };
    let others: Vec<Odour> = tracks
        .iter()
        .filter(|t| t.class == crate::perception::class::KIN && t.id != a.id && t.d_m <= r.social.bond_near_m)
        .filter(|t| fauna.animal_by_id(t.id).is_some_and(|o| o.state == crate::State::Asleep))
        .filter_map(|t| fauna.side.odour().get(&t.id).copied())
        .filter(|o| !o.is_none())
        .collect();
    if others.is_empty() {
        return None;
    }
    let mine = fauna.side.odour().get(&a.id).copied().filter(|o| !o.is_none())?;
    Some(mine.slept_beside(&others, step))
}

/// **A body's odour on arrival** (BONDS-ODOUR2: every Veilhound always carries an odour): the
/// one key of its own founding label, `FOUNDING_GROUP_TAG | id`, a pack of its own. Founding,
/// a group's seat and birth then give it its group's or its mother's.
pub(crate) fn arrival_odour(id: u64) -> Odour {
    Odour::of_key(crate::FOUNDING_GROUP_TAG | id)
}

impl Odour {
    /// The founding label a key names (the key without [`crate::FOUNDING_GROUP_TAG`]), as the
    /// read-outs show it.
    pub fn label(key: u64) -> u64 {
        key & !crate::FOUNDING_GROUP_TAG
    }
}

impl crate::Fauna {
    /// **Body `id`'s pack odour** now ([`Odour`]): `None` for a body that carries none.
    pub fn odour_of(&self, id: u64) -> Option<Odour> {
        self.side().odour.get(&id).copied().filter(|o| !o.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_is_the_smaller_weight_per_key() {
        let a = Odour::from_weights([(1, 0.7), (2, 0.3)]);
        let b = Odour::from_weights([(1, 0.4), (3, 0.6)]);
        assert!((a.overlap(&b) - 0.4).abs() < 1e-6);
        assert!((a.overlap(&a) - 1.0).abs() < 1e-6);
        assert_eq!(a.key(), Some(1));
        assert_eq!(Odour::default().overlap(&a), 0.0);
    }

    #[test]
    fn at_most_three_keys_heaviest_kept_and_renormalized() {
        let o = Odour::from_weights([(1, 0.1), (2, 0.4), (3, 0.3), (4, 0.2)]);
        let e: Vec<(u64, f64)> = o.entries().collect();
        assert_eq!(e.iter().map(|x| x.0).collect::<Vec<_>>(), vec![2, 3, 4]);
        assert!((e.iter().map(|x| x.1).sum::<f64>() - 1.0).abs() < 1e-6);
        assert!((e[0].1 - 0.4 / 0.9).abs() < 1e-6);
    }

    #[test]
    fn sleeping_beside_moves_toward_the_mean_by_the_step() {
        // Hand-worked: (A 1) beside two of (B 1), step 0.25: A 0.75, B 0.25.
        let a = Odour::of_key(1);
        let b = Odour::of_key(2);
        let o = a.slept_beside(&[b, b], 0.25);
        assert!((o.weight(1) - 0.75).abs() < 1e-6 && (o.weight(2) - 0.25).abs() < 1e-6);
        assert_eq!(a.slept_beside(&[], 0.25), a, "alone: unchanged");
        assert_eq!(a.slept_beside(&[b], 0.0), a, "no time: unchanged");
    }
}
