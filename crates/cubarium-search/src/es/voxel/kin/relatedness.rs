//! **Relatedness from the recorded pedigree** (KIN-RAMP; Wrysk's "Score topic 5": mother and
//! calf and full siblings 0.5, half-siblings 0.25, packmates by actual kinship).
//!
//! **What the sim records** (no new field; the fauna schema is unchanged):
//!
//! - [`cubarium_voxel_fauna::Animal::mother`]: the live-bearer it was born from, set at a
//!   gestation's birth and at a pack litter's (the breeder); `None` for a body introduced or
//!   hatched from a clutch (a [`cubarium_voxel_fauna::Clutch`] records no layer);
//! - founders placed together as one family share a **founding mother id**
//!   ([`cubarium_voxel_fauna::founding_mother`]), naming no body;
//! - a lineage with a pedigree (BONDS stage 1, the Veilhound:
//!   [`cubarium_voxel_fauna::Fauna::kin_of`]) records both parents, carrier and mate, so its
//!   records carry a father ([`super::KinRecord::of`]); a founder's parents are synthetic
//!   ancestors (founding-mother ids no other body shares), so a founding pair is unrelated
//!   and its helpers are the pair's young;
//! - other lineages record only the mother, and `unknown_father` stands in for the father.
//!
//! **The relatedness** is twice the kinship coefficient `φ` (the chance that a gene drawn
//! from each body is identical by descent), computed by the standard recursion on the later
//! of the two bodies (`φ(x, y) = ½ (φ(mother x, y) + φ(father x, y))`), with `φ(x, x) = ½`
//! (inbreeding not counted), and two rules for what the record cannot say:
//!
//! - two bodies sharing a **founding** mother id are founders of one group:
//!   `r = `[`KinTargets::founders`];
//! - two bodies sharing a recorded mother with either father unrecorded:
//!   `r = `[`KinTargets::unknown_father`]. With both fathers recorded the recursion gives
//!   0.5 for one father and 0.25 for two.
//!
//! A founding mother id and a parent not on the roster are ancestors with no known parents
//! and no kin, so the pedigree reaches as deep as the roster's records do: the bodies alive
//! at the window's start and those born in it, and the recorded mother ids they carry. A
//! mother dead before the window ends her line (her own mother is not known), so in practice
//! the depth is the two or three generations alive together (mother, calf and grandcalf,
//! aunt and niece, cousins); a deeper pedigree would need the run to keep dead bodies'
//! records across windows. Each step down a line halves the share, so kin past three steps
//! would add at most 1/16 each. [`MAX_STEPS`] only guards against a malformed record (a
//! cycle) and never binds on a real pedigree of that depth.

use cubarium_voxel_fauna::is_founding_mother;
use rustc_hash::FxHashMap;

use super::config::{KinMode, LineageKin, KinTargets};
use super::roster::{KinRecord, Roster};

/// A guard on the recursion (steps down a line), not a knob: a real roster's pedigree is a
/// few generations deep; only a cycle in a malformed record would reach this.
pub const MAX_STEPS: u32 = 64;

/// The pedigree the roster records, with the knobs for what it cannot say.
#[derive(Clone, Debug)]
pub struct Pedigree {
    /// Per body on the roster, its recorded `(mother, father)`.
    parents: FxHashMap<u64, (Option<u64>, Option<u64>)>,
    founders: f64,
    unknown_father: f64,
    generation: FxHashMap<u64, u32>,
    phi: FxHashMap<(u64, u64), f64>,
}

impl Pedigree {
    pub fn new(records: &[KinRecord], targets: &KinTargets) -> Pedigree {
        Pedigree {
            parents: records.iter().map(|r| (r.id, (r.mother, r.father))).collect(),
            founders: targets.founders,
            unknown_father: targets.unknown_father,
            generation: FxHashMap::default(),
            phi: FxHashMap::default(),
        }
    }

    /// The pedigree of `roster`'s members.
    pub fn of(roster: &Roster, targets: &KinTargets) -> Pedigree {
        Pedigree::new(roster.members(), targets)
    }

    /// A body's recorded parents; a founding mother id is no parent here (it names no body).
    fn known_parents(&self, id: u64) -> [Option<u64>; 2] {
        let (m, f) = self.parents.get(&id).copied().unwrap_or((None, None));
        [m.filter(|&m| !is_founding_mother(m)), f.filter(|&f| !is_founding_mother(f))]
    }

    /// Generations of known ancestors above `id` (0: none known). A descendant always sits
    /// below each of its ancestors, so the recursion on the later body ends.
    fn generation(&mut self, id: u64, steps: u32) -> u32 {
        if let Some(&g) = self.generation.get(&id) {
            return g;
        }
        if steps >= MAX_STEPS {
            return 0;
        }
        let g = self
            .known_parents(id)
            .into_iter()
            .flatten()
            .map(|p| 1 + self.generation(p, steps + 1))
            .max()
            .unwrap_or(0);
        self.generation.insert(id, g);
        g
    }

    fn kinship(&mut self, a: u64, b: u64, steps: u32) -> f64 {
        if a == b {
            return 0.5;
        }
        if is_founding_mother(a) || is_founding_mother(b) || steps >= MAX_STEPS {
            return 0.0;
        }
        let key = (a.min(b), a.max(b));
        if let Some(&p) = self.phi.get(&key) {
            return p;
        }
        let (ma, fa) = self.parents.get(&a).copied().unwrap_or((None, None));
        let (mb, fb) = self.parents.get(&b).copied().unwrap_or((None, None));
        let shared_mother = ma.filter(|_| ma == mb);
        let p = match shared_mother {
            Some(m) if is_founding_mother(m) => self.founders / 2.0,
            Some(_) if fa.is_none() || fb.is_none() => self.unknown_father / 2.0,
            _ => {
                // Recurse on the later body (the larger generation; ties by id, so the pair
                // is read the same either way round).
                let (ga, gb) = (self.generation(a, 0), self.generation(b, 0));
                let (x, y) = if (ga, a) >= (gb, b) { (a, b) } else { (b, a) };
                let [m, f] = self.known_parents(x);
                0.5 * (m.map_or(0.0, |m| self.kinship(m, y, steps + 1))
                    + f.map_or(0.0, |f| self.kinship(f, y, steps + 1)))
            }
        };
        self.phi.insert(key, p);
        p
    }

    /// **The relatedness of `a` and `b`**, `2φ` (fraction): 1 for a body and itself, 0 for
    /// strangers.
    pub fn relatedness(&mut self, a: u64, b: u64) -> f64 {
        2.0 * self.kinship(a, b, 0)
    }
}

/// **The kin terms' target shares** for the bodies `ids` of one lineage's window: per body,
/// `(index into ids, target share)` for each relative among `ids` whose target is not 0.
///
/// - [`KinMode::Shares`] (the default): today's fixed share by the roster's relation
///   ([`super::KinShares::of`]), in the roster's order, exactly as before KIN-RAMP;
/// - [`KinMode::Relatedness`]: the pair's relatedness ([`Pedigree::relatedness`]) times the
///   weight of the roster's relation ([`super::KinWeights::of`]; kin with none take `other`).
///
/// The ramp ([`crate::es::voxel::pg::PgKnobs::kin_ramp_at`]) multiplies these afterwards.
pub fn targets(ids: &[u64], roster: &Roster, lineage: &LineageKin) -> Vec<Vec<(usize, f64)>> {
    let index: FxHashMap<u64, usize> = ids.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    match lineage.relatedness.mode {
        KinMode::Shares => ids
            .iter()
            .map(|&id| {
                roster
                    .relatives(id)
                    .iter()
                    .filter_map(|(other, rel)| {
                        let r = lineage.shares.of(*rel);
                        index.get(other).filter(|_| r != 0.0).map(|&i| (i, r))
                    })
                    .collect()
            })
            .collect(),
        KinMode::Relatedness => {
            let t = &lineage.relatedness;
            let mut ped = Pedigree::of(roster, t);
            ids.iter()
                .map(|&id| {
                    ids.iter()
                        .enumerate()
                        .filter(|&(_, &other)| other != id)
                        .filter_map(|(j, &other)| {
                            let share = ped.relatedness(id, other) * t.weights.of(roster.relation(id, other));
                            (share != 0.0).then_some((j, share))
                        })
                        .collect()
                })
                .collect()
        }
    }
}
