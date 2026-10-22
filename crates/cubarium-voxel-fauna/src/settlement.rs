//! **The settler colony's numbers** (`fauna.settlement.*`; colony P1 CONTRACT,
//! `design/colony-p1-plan-2026-10-21.md` §3.1, the plan's `colony.*` knobs).
//!
//! The colony layer (`cubarium-voxel-colony`) keeps its state in this layer's world and its save,
//! so its knobs ride in this layer's config: saved with it, set with `--set fauna.settlement.…`,
//! listed in `design/parameters.md`. Named `settlement` because `fauna.colony` is the tree-guard
//! colony's table ([`crate::colony::ColonyTable`]). Nothing in this crate reads them: with no
//! colonist in the world they reach nothing.
//!
//! Every value here is an **interim engineering default** (the plan's §8 questions are Wrysk's):
//! the flush caps aim at the roadmap's ≤ ~100 ms edit hitch at most once a second (§2.1.4), the
//! display units are a readable size for the UI, nothing more.

use serde::{Deserialize, Serialize};

#[path = "settlement_dig.rs"]
mod dig;
pub use dig::{BuildCost, BuildStock, DigBuildConfig, ShelterShape};
#[path = "settlement_wood_meat.rs"]
mod wood_meat;
pub use wood_meat::{saved_strike_hunter, strike_hunter, ColonistStrike, WoodMeatConfig};

/// The settler colony's knobs ([`crate::FaunaConfig::settlement`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SettlementConfig {
    /// Seconds between terrain flushes: colony cell edits wait in a capped queue and are written
    /// as one batch at most this often (plan §2.1.4), counted in sim ticks.
    pub edit_period_s: f64,
    /// Cells one flush writes at most; the rest wait (a visible backlog).
    pub flush_max_cells: u32,
    /// Dirty edit chunks (`cubarium_voxel::edit_log::chunk_of`) one flush touches at most.
    pub flush_max_chunks: u32,
    /// Seconds a cell op that would seal an animal waits (`Occupied`) before it is refused.
    pub occupied_retry_s: f64,
    /// Route fields (one per active destination) the colony keeps at most; the least recently
    /// used is evicted first, ties by goal.
    pub route_fields_max: u32,
    /// Route steps the assignment pass searches outward from an idle colonist for work.
    pub work_search_steps: u32,
    /// Seconds an open designation nobody takes waits before it shows its most common reason.
    pub blocked_after_s: f64,
    /// Seconds a fleeing colonist keeps its job's reservations before releasing them.
    pub yield_hold_s: f64,
    /// Metres from a target a colonist works it from (horizontal, wrapped), and the most a
    /// carry is set down or picked up from.
    pub reach_m: f64,
    /// Route steps ahead a travelling colonist steers at (`RouteGraph::pursue`).
    pub pursue_steps: u32,
    /// TRAVEL-ARRIVE watchdog: seconds a travel may go without its route distance to its goal
    /// falling by [`SettlementConfig::travel_progress_steps`] before its job is dropped
    /// (`NoProgress`).
    pub travel_progress_s: f64,
    /// TRAVEL-ARRIVE watchdog: route steps a travel's distance to its goal must fall by within
    /// [`SettlementConfig::travel_progress_s`].
    pub travel_progress_steps: u32,
    /// TRAVEL-ARRIVE: seconds a colonist whose travel was dropped for no progress leaves that
    /// work to others before it may take it again.
    pub travel_shun_s: f64,
    /// A dev-placed store's capacity, item units ([`SettlementConfig::units`]).
    pub store_items: f64,
    /// **Display units**: how much stock one item is, per item kind, in the stock's own unit
    /// (organic units for fruit, wood, meat and meals; cells for stone and spoil; m³ for water).
    /// The UI shows item units; the sim never does arithmetic in them except store capacity.
    pub units: ItemUnits,
    /// J-GATHER: the gather job's numbers ([`GatherKnobs`]).
    pub gather: GatherKnobs,
    /// J-GATHER: when a colonist heads to a shelter to sleep ([`SleepKnobs`]).
    pub sleep: SleepKnobs,
    /// Dig, dump and build (J-DIG-BUILD): work times, loads, costs and blueprint shapes.
    pub dig: DigBuildConfig,
    /// Fell, hunt and butcher (J-WOOD-MEAT): work times, loads, the chase and the colonist's strike.
    pub wood_meat: WoodMeatConfig,
}

/// One item's worth of stock, per item kind ([`SettlementConfig::units`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ItemUnits {
    /// Organic units in one fruit portion.
    pub fruit: f64,
    /// Organic units in one log.
    pub wood: f64,
    /// Cells in one stone.
    pub stone: f64,
    /// Organic units in one meat portion.
    pub meat: f64,
    /// Organic units in one meal.
    pub meal: f64,
    /// Cells in one load of spoil.
    pub spoil: f64,
    /// Cubic metres in one water load.
    pub water: f64,
}

impl Default for ItemUnits {
    fn default() -> ItemUnits {
        ItemUnits { fruit: 0.5, wood: 2.0, stone: 8.0, meat: 1.0, meal: 1.0, spoil: 8.0, water: 0.01 }
    }
}

impl Default for SettlementConfig {
    fn default() -> SettlementConfig {
        SettlementConfig {
            edit_period_s: 1.0,
            // An 8x8x2 dig (128 cells) is the readout's measured shape; 4 chunks bounds how
            // spread one batch can be (plan §1, §2.1.4).
            flush_max_cells: 128,
            flush_max_chunks: 4,
            occupied_retry_s: 10.0,
            route_fields_max: 64,
            work_search_steps: 320,
            blocked_after_s: 30.0,
            yield_hold_s: 60.0,
            reach_m: 0.5,
            pursue_steps: 8,
            // A walker covers several steps a second; twenty seconds without four is a loop.
            travel_progress_s: 20.0,
            travel_progress_steps: 4,
            travel_shun_s: 120.0,
            store_items: 40.0,
            units: ItemUnits::default(),
            gather: GatherKnobs::default(),
            sleep: SleepKnobs::default(),
            dig: DigBuildConfig::default(),
            wood_meat: WoodMeatConfig::default(),
        }
    }
}

impl SettlementConfig {
    /// [`SettlementConfig::edit_period_s`] in ticks at `tick_hz`, at least one.
    pub fn edit_period_ticks(&self, tick_hz: u32) -> u64 {
        ((self.edit_period_s * f64::from(tick_hz)).round().max(1.0)) as u64
    }

    /// A seconds knob in ticks at `tick_hz` (rounded, not below zero).
    pub fn ticks(s: f64, tick_hz: u32) -> u64 {
        (s * f64::from(tick_hz)).round().max(0.0) as u64
    }
}

/// **The gather job's numbers** (J-GATHER, colony P1 §3 wave 2: fruit from designated stands and
/// vine faces, and dead wood). Interim engineering values, untuned: a picker's pace of a fruit
/// portion in ten seconds and a log of dead wood in twenty, a load of four items.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatherKnobs {
    /// Work seconds per fruit item ([`ItemUnits::fruit`]) picked, off a stand or a vine face.
    pub fruit_work_s: f64,
    /// Work seconds per wood item ([`ItemUnits::wood`]) of dead wood gathered off the ground.
    pub wood_work_s: f64,
    /// Item units a gatherer carries before it takes its load to a store.
    pub carry_items: f64,
    /// A designated face is worth the walk only while it holds at least this many item units.
    pub min_items: f64,
}

impl Default for GatherKnobs {
    fn default() -> GatherKnobs {
        GatherKnobs { fruit_work_s: 10.0, wood_work_s: 20.0, carry_items: 4.0, min_items: 0.25 }
    }
}

/// **When a colonist goes to a shelter to sleep** (J-GATHER, colony P1 §2.5.4: the colony adds
/// "in the shelter"; the body's own rhythm still decides when it sleeps). Interim.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SleepKnobs {
    /// An idle colonist with a shelter heads there while its lineage's waking chance
    /// (`fauna.founders.colonist.rhythm`, at the hour) is below this, and stays until it is not.
    /// Fraction; 0 never.
    pub go_below: f64,
}

impl Default for SleepKnobs {
    fn default() -> SleepKnobs {
        SleepKnobs { go_below: 0.6 }
    }
}
