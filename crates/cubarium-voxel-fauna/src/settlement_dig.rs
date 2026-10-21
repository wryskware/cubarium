//! **Dig, dump and build numbers** (`fauna.settlement.dig.*`; colony P1 J-DIG-BUILD,
//! `design/colony-p1-plan-2026-10-21.md` §2.6, §2.11, §3 J-DIG-BUILD).
//!
//! Read only by the colony layer's dig and build jobs (`cubarium-voxel-colony`'s `jobs::dig`,
//! `jobs::build`, `blueprints`). Every value is an **interim engineering default**:
//! - what a wall, a roof and a door cost is Wrysk's §8 Q3 (timber A, stone B, earth C); the
//!   interim default is stone (B), one dug rock cell per built cell, only because the dig makes
//!   it and nothing else in P1 needs felled wood to be built first. A knob change, no schema;
//! - the work times are a readable pace at the display's 1× (a cell a few seconds), nothing
//!   measured;
//! - the shelter's room is the plan's minimum for one 1 m colonist (8 cells of headroom at
//!   0.125 m) and a doorway as wide as its route disc and a cell.

use serde::{Deserialize, Serialize};

/// What a built cell's stock is (§8 Q3's choice): cells of dug rock, cells of dug soil, or
/// organic units of wood.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildStock {
    /// Dug rock (`Material::Rock` cells): dressed stone.
    Stone,
    /// Dug soil (`Material::Soil` cells): packed earth.
    Spoil,
    /// Felled or gathered wood (organic units): timber.
    Wood,
}

/// One built cell's cost: its stock and how much of it (cells for stone and spoil, organic
/// units for wood).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BuildCost {
    pub stock: BuildStock,
    pub qty: f64,
}

impl Default for BuildCost {
    fn default() -> BuildCost {
        BuildCost { stock: BuildStock::Stone, qty: 1.0 }
    }
}

/// **The shelter's template** (§2.6.3): a room of walls, a doorway and a roof.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ShelterShape {
    /// The room's inside, cells along x and along z.
    pub inner_x: u32,
    pub inner_z: u32,
    /// Cells of headroom inside, floor to roof (≥ 8 for a 1 m colonist at 0.125 m).
    pub headroom: u32,
    /// Door cells across the doorway; 0: the colonist's route disc across, plus one cell.
    pub door_width: u32,
}

impl Default for ShelterShape {
    fn default() -> ShelterShape {
        ShelterShape { inner_x: 8, inner_z: 8, headroom: 8, door_width: 0 }
    }
}

/// **The dig and build knobs** ([`crate::SettlementConfig::dig`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DigBuildConfig {
    /// Work seconds to dig one rock cell (stone).
    pub dig_rock_s: f64,
    /// Work seconds to dig one soil cell (spoil).
    pub dig_soil_s: f64,
    /// Work seconds to take one built cell (a wall, a door) back down.
    pub dig_built_s: f64,
    /// Work seconds to set one dumped cell.
    pub dump_s: f64,
    /// Work seconds to build one blueprint cell from its supplied stock.
    pub build_s: f64,
    /// Cells of stone or spoil a colonist carries at most (a dig goes to deliver at this).
    pub load_cells: u32,
    /// Organic units of wood a colonist carries at most when it fetches supply.
    pub load_wood: f64,
    /// Designations one blueprint is split into: how many colonists build it at once.
    pub crews: u32,
    /// Consecutive refusals of one cell's op before the job gives the cell up.
    pub refusals_max: u32,
    /// A wall cell's cost, and the roof's.
    pub wall: BuildCost,
    /// A door cell's cost.
    pub door: BuildCost,
    /// The shelter's shape.
    pub shelter: ShelterShape,
    /// A store's footprint, cells along x and along z (it builds nothing: a placed footprint).
    pub store_x: u32,
    pub store_z: u32,
    /// A workbench's footprint, cells along x and along z (likewise).
    pub bench_x: u32,
    pub bench_z: u32,
}

impl Default for DigBuildConfig {
    fn default() -> DigBuildConfig {
        DigBuildConfig {
            dig_rock_s: 6.0,
            dig_soil_s: 3.0,
            dig_built_s: 4.0,
            dump_s: 1.0,
            build_s: 4.0,
            load_cells: 2,
            load_wood: 2.0,
            crews: 3,
            refusals_max: 3,
            wall: BuildCost::default(),
            door: BuildCost::default(),
            shelter: ShelterShape::default(),
            store_x: 2,
            store_z: 2,
            bench_x: 2,
            bench_z: 1,
        }
    }
}
