//! **LATRINE: the bowel** (Wrysk, 2026-10-26: "colonists have to poop obviously, so we need to
//! set up bathrooms so they arent just randomly pooping everywhere like the other animals do
//! constantly"; option A, composting later: "can be more than once a day or vary randomly or with
//! age. also probably changes later if they get sick, etc." and "1/day is minimum tho").
//!
//! Every animal empties its gut onto its own face every `life.gut_void_s` (dung,
//! `step::maintenance::void_guts`). A lineage whose table [`Bowel::holds`] its waste — today the
//! colonist alone — instead moves that void into its **bowel** ([`crate::Animal::bowel`]): the
//! mass stays in the body (counted in the stored totals and the corpse), and leaves only when the
//! colony layer sends it to a latrine, away from camp or where it stands
//! (`cubarium_voxel_colony::jobs::relieve`, through [`crate::ecs::ColonyLane::void_bowel`]), or
//! when the bowel passes its capacity ([`Bowel::capacity`]): then it voids where it stands, as
//! every other animal does (an accident, counted [`crate::FaunaLedger::bowel_accidents`]).
//!
//! **The urge's numbers are the body's** (this table); when it is due, how urgent, and where it
//! goes are the colony's (`fauna.settlement.latrine`). A body's threshold is its own:
//! `threshold_body × body × (1 + spread × draw(id)) × (1 − age_drop × age share) × sickness`,
//! with `draw` a fixed value in −1..1 from its id (so a save keeps it), the age share its age over
//! its drawn lifespan, and [`sickness`] the seam where illness will act (1 today: no sickness is
//! built). Meals drive how soon it fills: a body that eats more voids more each `gut_void_s`.

use serde::{Deserialize, Serialize};

use crate::{Animal, Founder};

/// **A lineage's bowel** (module note). Off ([`Bowel::holds`] false) for every lineage but the
/// colonist: those void every `gut_void_s` where they stand, exactly as before.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bowel {
    /// It holds its waste (a switch): the gut's void goes into the bowel, not onto the ground.
    pub holds: bool,
    /// The mean threshold at which it needs to go, organic units of held waste per organic unit
    /// of its current body. Placeholder: 0.04, a colonist's (body 292.5) ~11.7, about 0.6 of the
    /// ~20 organic units a day's upkeep at its yield of 0.5 leaves (so ~1.7 visits a day at rest,
    /// more on bigger meals).
    pub threshold_body: f64,
    /// The spread of individual thresholds: each body's is the mean × (1 + spread × its draw),
    /// the draw uniform in −1..1 and fixed by its id. Placeholder: 0.3.
    pub spread: f64,
    /// Older bodies go more often: the threshold falls by this share at the end of its drawn
    /// lifespan, linearly with its age's share of it (0: no age effect; a body with no lifespan
    /// has none). Placeholder: 0.3.
    pub age_drop: f64,
    /// The bowel's capacity, × its own threshold: held past it, it voids where it stands (an
    /// accident), whatever the colony says. Placeholder: 3.
    pub capacity_x: f64,
}

impl Default for Bowel {
    /// Off: voids every `gut_void_s` where it stands.
    fn default() -> Bowel {
        Bowel { holds: false, threshold_body: 0.04, spread: 0.3, age_drop: 0.3, capacity_x: 3.0 }
    }
}

/// **Each lineage's bowel**: the colonist holds its waste; every other lineage is off.
pub fn bowel_of(founder: Founder) -> Bowel {
    match founder {
        Founder::Colonist => Bowel { holds: true, ..Bowel::default() },
        _ => Bowel::default(),
    }
}

/// **A body's fixed draw** in −1..1 from its id (splitmix64; a pure function, so a save and a
/// reload give the same threshold and nothing is stored).
pub fn draw(id: u64) -> f64 {
    let mut z = id.wrapping_add(0x9E37_79B9_7F4A_7C15) ^ 0xB0E1_5EED_0000_0000;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    // 53 bits to [0, 1), then −1..1.
    ((z >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
}

/// **The sickness seam** (Wrysk: "probably changes later if they get sick"): the factor its
/// threshold is multiplied by. 1: no sickness is built. A sick body would go sooner (below 1).
pub fn sickness(_a: &Animal) -> f64 {
    1.0
}

impl Bowel {
    /// **Body `a`'s threshold**, organic units (module note): never below zero.
    pub fn threshold(&self, a: &Animal) -> f64 {
        let age = if a.lifespan_ticks > 0 { (a.age_ticks as f64 / a.lifespan_ticks as f64).clamp(0.0, 1.0) } else { 0.0 };
        let own = 1.0 + self.spread * draw(a.id);
        let aged = 1.0 - self.age_drop * age;
        (self.threshold_body * a.body.max(0.0) * own * aged * sickness(a)).max(0.0)
    }

    /// **Body `a`'s capacity**, organic units: [`Bowel::capacity_x`] × its threshold.
    pub fn capacity(&self, a: &Animal) -> f64 {
        self.capacity_x.max(0.0) * self.threshold(a)
    }
}

/// Whether body `a`'s bowel holds anything (organic matter, mineral or energy).
pub fn held(a: &Animal) -> bool {
    a.bowel.organic > 0.0 || a.bowel.mineral > 0.0 || a.bowel.energy > 0.0
}
