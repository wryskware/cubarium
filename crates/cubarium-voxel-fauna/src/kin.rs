//! **Kin** (BONDS stage 1, the bond plan of 2026-12-04 §2 "Relatedness"): a body's
//! two-generation pedigree, its two parents and four grandparents by id, written once at its
//! birth (or founding) and never changed; the side kind `kin`. Relatedness is read from the ids
//! two pedigrees share ([`relatedness`]); nothing is inferred from familiarity.
//!
//! An ancestor no body stands for (a founder's, or a parent with no record) has a **synthetic
//! id** ([`synthetic`]): the founding-mother bit (so every reader of an id treats it as no
//! body, as [`crate::is_founding_mother`] does) over the body's own id and a slot number. Two
//! bodies never share a synthetic ancestor unless one inherited it from the other's line, so
//! founders of two groups are unrelated.

use serde::{Deserialize, Serialize};

/// The bit that, beside the founding-mother bit, marks a synthetic ancestor.
const SYNTHETIC_BIT: u64 = 1 << 61;

/// **Synthetic ancestor `k` of body `id`** (module note); `k < 16`. Names no body.
pub const fn synthetic(id: u64, k: u64) -> u64 {
    crate::FOUNDING_MOTHER_BIT | SYNTHETIC_BIT | (id << 4) | (k & 0xF)
}

/// **A body's pedigree** (module note). `grandparents[0..2]` are `parents[0]`'s parents and
/// `grandparents[2..4]` are `parents[1]`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kin {
    pub parents: [u64; 2],
    pub grandparents: [u64; 4],
}

impl Kin {
    /// **A founder's pedigree**: fresh synthetic parents and grandparents, so it is related to
    /// no other body.
    pub const fn founder(id: u64) -> Kin {
        Kin {
            parents: [synthetic(id, 0), synthetic(id, 1)],
            grandparents: [synthetic(id, 2), synthetic(id, 3), synthetic(id, 4), synthetic(id, 5)],
        }
    }

    /// **A newborn's pedigree**, written at birth from its carrier and the carrier's mate
    /// (`None`: a sire no body stands for, synthetic from the newborn). A parent with no record
    /// of its own reads as a founder ([`Kin::founder`]), so its young share its synthetic
    /// parents as grandparents.
    pub fn of_birth(newborn: u64, (carrier, carrier_kin): (u64, Option<&Kin>), mate: Option<(u64, Option<&Kin>)>) -> Kin {
        let line = |id: u64, kin: Option<&Kin>| kin.copied().unwrap_or(Kin::founder(id)).parents;
        let c = line(carrier, carrier_kin);
        let (sire, s) = match mate {
            Some((m, k)) => (m, line(m, k)),
            None => (synthetic(newborn, 6), [synthetic(newborn, 7), synthetic(newborn, 8)]),
        };
        Kin { parents: [carrier, sire], grandparents: [c[0], c[1], s[0], s[1]] }
    }

    fn side(&self, i: usize) -> [u64; 2] {
        [self.grandparents[2 * i], self.grandparents[2 * i + 1]]
    }
}

/// How many of `x`'s ids `y` holds, each counted once.
fn shared(x: [u64; 2], y: [u64; 2]) -> usize {
    if x[0] == x[1] {
        usize::from(y.contains(&x[0]))
    } else {
        x.iter().filter(|v| y.contains(v)).count()
    }
}

/// **Relatedness** of bodies `a` and `b` from their pedigrees (§2's table): parent and young,
/// or full siblings, 0.5; half siblings, grandparent and grandchild, aunt or uncle and nephew
/// or niece, 0.25; first cousins, and half aunt or uncle and nephew or niece, 0.125; half
/// cousins 0.0625; anything else 0 (a body and itself
/// 1). Where two of these hold (a pedigree with inbreeding), the closest counts.
pub fn relatedness(a: u64, ka: &Kin, b: u64, kb: &Kin) -> f64 {
    if a == b {
        return 1.0;
    }
    let mut r: f64 = 0.0;
    // Parent and young.
    if ka.parents.contains(&b) || kb.parents.contains(&a) {
        r = r.max(0.5);
    }
    // Siblings: both parents shared, or one.
    match shared(ka.parents, kb.parents) {
        2 => r = r.max(0.5),
        1 => r = r.max(0.25),
        _ => {}
    }
    // Grandparent and grandchild.
    if ka.grandparents.contains(&b) || kb.grandparents.contains(&a) {
        r = r.max(0.25);
    }
    // Aunt or uncle: a full sibling of the other's parent (its parents are that parent's), or
    // a half sibling (one parent shared with that parent's).
    for (x, y) in [(ka, kb), (kb, ka)] {
        for i in 0..2 {
            match shared(x.parents, y.side(i)) {
                2 => r = r.max(0.25),
                1 => r = r.max(0.125),
                _ => {}
            }
        }
    }
    // Cousins: a parent of each are full siblings (first) or half siblings (half).
    for i in 0..2 {
        for j in 0..2 {
            match shared(ka.side(i), kb.side(j)) {
                2 => r = r.max(0.125),
                1 => r = r.max(0.0625),
                _ => {}
            }
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small family by hand: founders 1 and 2 (unrelated) breed 10 and 11 (full siblings);
    /// founder 3 with 1 breeds 12 (half sibling of 10). 10 with founder 4 breeds 20; 11 with
    /// founder 5 breeds 21 (first cousin of 20); 12 with founder 6 breeds 22 (half cousin of 20).
    #[test]
    fn the_table_values_hold_on_a_hand_built_family() {
        let k = |id| Kin::founder(id);
        let (k1, k2, k3, k4, k5, k6) = (k(1), k(2), k(3), k(4), k(5), k(6));
        let k10 = Kin::of_birth(10, (1, Some(&k1)), Some((2, Some(&k2))));
        let k11 = Kin::of_birth(11, (1, Some(&k1)), Some((2, Some(&k2))));
        let k12 = Kin::of_birth(12, (3, Some(&k3)), Some((1, Some(&k1))));
        let k20 = Kin::of_birth(20, (10, Some(&k10)), Some((4, Some(&k4))));
        let k21 = Kin::of_birth(21, (5, Some(&k5)), Some((11, Some(&k11))));
        let k22 = Kin::of_birth(22, (12, Some(&k12)), Some((6, Some(&k6))));
        assert_eq!(relatedness(1, &k1, 2, &k2), 0.0, "founders");
        assert_eq!(relatedness(1, &k1, 10, &k10), 0.5, "parent");
        assert_eq!(relatedness(10, &k10, 11, &k11), 0.5, "full siblings");
        assert_eq!(relatedness(10, &k10, 12, &k12), 0.25, "half siblings");
        assert_eq!(relatedness(20, &k20, 1, &k1), 0.25, "grandparent");
        assert_eq!(relatedness(11, &k11, 20, &k20), 0.25, "aunt or uncle");
        assert_eq!(relatedness(12, &k12, 20, &k20), 0.125, "half aunt or uncle (12 is 10's half sibling)");
        assert_eq!(relatedness(20, &k20, 12, &k12), 0.125, "half nephew or niece, either way round");
        assert_eq!(relatedness(20, &k20, 21, &k21), 0.125, "first cousins");
        assert_eq!(relatedness(20, &k20, 22, &k22), 0.0625, "half cousins");
        assert_eq!(relatedness(4, &k4, 21, &k21), 0.0, "unrelated");
    }

    #[test]
    fn synthetic_ancestors_name_no_body_and_are_never_shared_by_founders() {
        let (a, b) = (Kin::founder(7), Kin::founder(8));
        assert!(a.parents.iter().chain(&a.grandparents).all(|&id| crate::is_founding_mother(id)));
        assert_eq!(relatedness(7, &a, 8, &b), 0.0);
    }
}
