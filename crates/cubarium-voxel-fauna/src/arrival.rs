//! **The pending roster** (arrival by capacity, Wrysk 2026-12-03, `design/ecology-balance.md`,
//! "Populations and carrying capacity",
//! "Arrival by capacity is how the roster is set"): the state the animal layer saves for it.
//! The rule that reads the live world and brings a group in is
//! `cubarium_voxel_sim::arrival`; this module only holds what a save must carry: which
//! lineages are pending and which have arrived (and when), the last check's supply and
//! need, and the production counters the next check meters from.
//!
//! Times are world seconds (`World::tick / TICK_HZ`). Saved by field name with the rest of
//! the layer ([`crate::snapshot`]).

use serde::{Deserialize, Serialize};

use crate::Founder;

/// Where one lineage stands on the roster.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrivalState {
    /// Not on the roster: founded at founding as before (the at-founding mode, a lineage
    /// the map leaves out, or one arrival does not cover, such as the tree-guard colony).
    #[default]
    Off,
    /// Waiting for the level below to carry its group.
    Pending,
    /// Its group arrived (or, authored at founding, was there from the start).
    Arrived,
}

/// One lineage's place on the roster.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArrivalRecord {
    pub state: ArrivalState,
    /// The smallest viable group, in `founding_count`'s units (bodies, clutches or packs):
    /// what readiness costs, and the fewest that arrive.
    pub group: usize,
    /// The most that arrive (ARRIVAL-3): the founding count the world would have placed,
    /// scaled by land unless founded per world, in the same units. Below `group` (0 in a
    /// roster opened without it) the group is the most as well.
    pub ceiling: usize,
    /// The group in bodies (packs times pack size, clutches times eggs a clutch): what the
    /// need is costed for.
    pub group_bodies: f64,
    /// When readiness began to hold, world seconds; `None` while not ready.
    pub ready_since_s: Option<f64>,
    /// When the group arrived, world seconds.
    pub arrived_s: Option<f64>,
    /// Bodies placed when it arrived (eggs, for a lineage founded as clutches).
    pub arrived_bodies: usize,
    /// The group that arrived, in `founding_count`'s units: what the arriving check's
    /// supply carried, between `group` and `ceiling` (ARRIVAL-3).
    pub arrived_units: usize,
    /// The last check: when, and what it compared — the share of yearly production (a
    /// plant-eater's foods, a hunter's prey yield) the group may take, and what the group
    /// must take, both kg a year. `need` is infinite for a lineage with no food at all.
    pub checked_s: Option<f64>,
    pub supply_kg_yr: f64,
    pub need_kg_yr: f64,
    /// Checks this lineage was read at, and of them the ones it was ready at.
    pub checks: u32,
    pub ready_checks: u32,
}

/// The plant layer's cumulative production counters at the last check: what the next
/// check subtracts from the counters then to meter production over the interval. Organic
/// kg, cumulative since the layer began.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProductionMeter {
    /// World seconds the counters were read at.
    pub at_s: f64,
    /// Foliage built (and cap tissue, for a fungus) per plant species.
    #[serde(with = "crate::keys::by_plant")]
    pub foliage_built: [f64; cubarium_voxel_flora::Species::COUNT],
    /// Dry kg of vine leaf built, separate from stand and field foliage.
    pub vine_foliage_built: f64,
    /// Cumulative heads and dry kg of rimlings that emerged into pods.
    pub rimling_emerged_heads: f64,
    pub rimling_emerged_organic: f64,
    /// Litter shed: foliage senescence and the vines' litter.
    pub litter: f64,
    /// Fruit made, stands and vines.
    pub fruit: f64,
    /// Nectar made, stands and vines.
    pub nectar: f64,
    /// Glassfilm grown.
    pub film: f64,
}

/// **The pending roster**: every lineage's [`ArrivalRecord`], when the world was founded,
/// when the next check is due, and the production meter.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrivals {
    /// World seconds at founding: arrival minutes are counted from here.
    pub founded_s: f64,
    /// The next readiness check, world seconds; `None` when nothing is on the roster.
    pub next_check_s: Option<f64>,
    pub meter: ProductionMeter,
    #[serde(with = "crate::keys::by_founder")]
    pub lineages: [ArrivalRecord; Founder::COUNT],
}

impl Arrivals {
    /// This lineage's record.
    pub fn of(&self, founder: Founder) -> &ArrivalRecord {
        &self.lineages[founder.index()]
    }

    /// Whether any lineage is on the roster (pending or arrived).
    pub fn on(&self) -> bool {
        self.lineages.iter().any(|l| l.state != ArrivalState::Off)
    }

    /// Whether a check is due at world second `now_s`: one comparison, read every tick.
    pub fn due(&self, now_s: f64) -> bool {
        self.next_check_s.is_some_and(|t| now_s >= t)
    }

    /// World minutes after founding at which `founder` arrived, if it has.
    pub fn arrival_minute(&self, founder: Founder) -> Option<f64> {
        self.of(founder).arrived_s.map(|t| (t - self.founded_s) / 60.0)
    }
}
