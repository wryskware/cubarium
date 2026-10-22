//! **Is a trip worth the walk** (FOOD-STAPLE; `design/7_Research/colonist-food-2026-10-21/budget.md`
//! §5): the colony's one "worth it" rule, in the colonist's own physiology, never in display units.
//!
//! A trip that brings back `take` organic units of a food (or wood) pays while
//!
//! `yield × take ≥ trip_margin × (maintenance + motor) × body × (walk / cruise + work)`
//!
//! - `yield`: the eater's share of the food it absorbs (`yield_by_food`, the lineage's), or
//!   `gather.wood_yield` for wood (no gut takes it);
//! - `maintenance`, `motor`: the lineage's awake upkeep and its motor respiration at full cruise,
//!   per second per organic unit of body (`core.maintenance_per_s`, `motor_respiration_per_s`);
//!   counted over the whole trip, work included (an upper bound: it stands still to work);
//! - `body`: the carrier's body, organic units; `cruise`: its cruise speed at that body, m/s;
//! - `walk`: the trip's walk, metres; `work`: its work seconds.
//!
//! Read by the gather job (its sites' fruit and dead wood, `take` summed over the sites one load
//! reaches) and the scavenge pass (one cut of a carcass pool near a store, `jobs::butcher`).

use cubarium_voxel_fauna::{FaunaConfig, Founder, SettlementConfig};

use crate::stock::BioFood;

/// **The carrier's side of the rule**: what one organic unit of each food is worth to it, and what
/// its trip costs per metre walked and per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Carrier {
    /// The body, organic units.
    pub body: f64,
    /// Cruise speed at that body, m/s (positive).
    pub cruise_m_per_s: f64,
    /// Upkeep and motor, organic units per second, at that body.
    pub cost_per_s: f64,
    /// Fruit's and meat's yields, and wood's worth (`gather.wood_yield`).
    pub fruit: f64,
    pub meat: f64,
    pub wood: f64,
}

impl Carrier {
    /// A body of `body` organic units of lineage `founder`.
    pub fn of(config: &FaunaConfig, knobs: &SettlementConfig, founder: Founder, body: f64) -> Carrier {
        let phys = config.founder(founder);
        let length = phys.body_at(body).length_m;
        let cruise = (phys.cruise_body_lengths_per_s * length).max(f64::EPSILON);
        let y = |food: cubarium_voxel_fauna::Food| phys.yield_by_food[food.index()];
        Carrier {
            body,
            cruise_m_per_s: cruise,
            cost_per_s: (phys.core.maintenance_per_s + phys.motor_respiration_per_s).max(0.0) * body.max(0.0),
            fruit: y(cubarium_voxel_fauna::Food::Fruit),
            meat: y(cubarium_voxel_fauna::Food::Carrion),
            wood: knobs.gather.wood_yield,
        }
    }

    /// Lineage `founder`'s grown body (`core.body_max`): the scavenge pass's carrier, which
    /// judges a carcass for the store's people before any of them is named.
    pub fn adult(config: &FaunaConfig, knobs: &SettlementConfig, founder: Founder) -> Carrier {
        Carrier::of(config, knobs, founder, config.founder(founder).core.body_max)
    }

    /// What one organic unit of `food` is worth to it.
    pub fn worth(&self, food: BioFood) -> f64 {
        match food {
            BioFood::Fruit => self.fruit,
            BioFood::Meat => self.meat,
            BioFood::Wood => self.wood,
        }
    }

    /// **Whether the trip pays** (module note): `take` organic units of `food` for `walk_m`
    /// metres and `work_s` seconds, at margin `margin`. Nothing taken never pays.
    pub fn pays(&self, food: BioFood, take: f64, walk_m: f64, work_s: f64, margin: f64) -> bool {
        take > 0.0 && self.worth(food) * take >= margin * self.cost_per_s * (walk_m.max(0.0) / self.cruise_m_per_s + work_s.max(0.0))
    }
}
