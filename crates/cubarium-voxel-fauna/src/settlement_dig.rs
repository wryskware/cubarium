//! **Dig, dump and build numbers** (`fauna.settlement.dig.*`; colony P1 J-DIG-BUILD,
//! `design/colony-p1-plan-2026-10-21.md` §2.6, §2.11, §3 J-DIG-BUILD).
//!
//! Read only by the colony layer's dig and build jobs (`cubarium-voxel-colony`'s `jobs::dig`,
//! `jobs::build`, `blueprints`, `wear`, and the boundary's sleep cover). Every value is an
//! **interim engineering default**:
//! - **the walls** (WALL-MATERIALS; Wrysk's Q3, 2026-10-22: "i think all options are valid
//!   building materials. choosing what to build out of has different advantages and costs.
//!   stone is the most durable but takes much longer. wood is maybe the most comfortable, but
//!   also costs a lot of the world's ecology"): a shelter is placed in timber, dressed stone or
//!   packed earth ([`WallMaterial`]), each its own world material paid in its own stock (wood,
//!   dug rock, dug spoil), sized from the cell's volume ([`WallKnobs::per_m3`]), worked at its
//!   own pace, worn by water at its own rate and keeping its sleepers' upkeep down by its own
//!   share ([`WallTable`]). The quicks' default stays stone ([`DigBuildConfig::shelter_wall`]);
//!   a door cell's cost is still `dig.door`;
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

/// **What a shelter's walls and roof are built of** (WALL-MATERIALS; Wrysk's Q3): the player's
/// pick when placing a shelter. Each is its own world material
/// ([`cubarium_voxel::Material::TimberWall`], `StoneWall`, `EarthWall`) and is paid in its own
/// stock ([`WallMaterial::stock`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallMaterial {
    /// Timber: felled wood (organic units). The ecology's cost is the trees felled for it.
    Timber,
    /// Dressed stone: dug rock (cells). The quicks' default (MAT-BUILT's interim wall).
    #[default]
    Stone,
    /// Packed earth: dug spoil (soil cells), rammed.
    Earth,
}

impl WallMaterial {
    /// The three, in the MAT-BUILT sheet's order (timber planks, dressed stone, packed earth).
    pub const ALL: [WallMaterial; 3] = [WallMaterial::Timber, WallMaterial::Stone, WallMaterial::Earth];

    /// The world material a wall of it is.
    pub fn material(self) -> cubarium_voxel::Material {
        match self {
            WallMaterial::Timber => cubarium_voxel::Material::TimberWall,
            WallMaterial::Stone => cubarium_voxel::Material::StoneWall,
            WallMaterial::Earth => cubarium_voxel::Material::EarthWall,
        }
    }

    /// The wall material a world material is, if it is a built wall.
    pub fn of(m: cubarium_voxel::Material) -> Option<WallMaterial> {
        WallMaterial::ALL.into_iter().find(|w| w.material() == m)
    }

    /// The stock it is paid in.
    pub fn stock(self) -> BuildStock {
        match self {
            WallMaterial::Timber => BuildStock::Wood,
            WallMaterial::Stone => BuildStock::Stone,
            WallMaterial::Earth => BuildStock::Spoil,
        }
    }

    /// Its lower-case name (the placement API's and the quick's).
    pub fn name(self) -> &'static str {
        match self {
            WallMaterial::Timber => "timber",
            WallMaterial::Stone => "stone",
            WallMaterial::Earth => "earth",
        }
    }

    /// The wall material `name` spells, if any.
    pub fn from_name(name: &str) -> Option<WallMaterial> {
        WallMaterial::ALL.into_iter().find(|w| w.name() == name)
    }
}

/// **One wall material's costs and advantages** (WALL-MATERIALS), each a mechanism in the
/// world. Interim defaults ([`WallTable::default`] gives each one's arithmetic); proposals
/// for Wrysk, every one a knob.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WallKnobs {
    /// **Its cost**: stock per m³ of wall, in the stock's own unit — m³ of dug ground for a
    /// cells stock (so a wall cell costs this many dug cells, the blueprint's whole cells
    /// summing to the rounded total), organic units of wood for timber (a wall cell costs this
    /// × the cell's volume).
    pub per_m3: f64,
    /// **Its build time**: work seconds per unit of its stock (a dug cell, an organic unit of
    /// wood) at the cell, so a cell takes this × its cost (paced like `meat_s_per_org`).
    pub work_s_per_unit: f64,
    /// **Its wear by soaking**: seconds a cell soaked full (its pore water above field capacity,
    /// as a share of what lies between) lasts before it wears out. 0: soaking never wears it.
    pub soak_life_s: f64,
    /// **Its wear by flowing water**: seconds a cell with free water against one of its faces
    /// lasts before it wears out. 0: water against it never wears it.
    pub flow_life_s: f64,
    /// **Its comfort**: the share of a sleeper's upkeep (`sleep_upkeep` × its basal) a
    /// complete shelter of it saves while the sleeper lies inside (it keeps body heat in).
    /// Fraction; 0 none.
    pub sleep_saving: f64,
}

impl Default for WallKnobs {
    fn default() -> WallKnobs {
        WallTable::default().stone
    }
}

/// **A grown vaulttree's wood per m³ of its woody parts**, organic units: what the world's own
/// trees hold, so a timber cell costs what that much of a tree is. The flora's `vaulttree()`
/// at `wood_max` 5.0: crown 6.5 m tall and 1.85 m in radius; a solid trunk of 0.15 × 1.85 m
/// radius over 0.45 of the height (π · 0.2775² · 2.925 = 0.708 m³) and limbs of 0.6 × 1.85 m
/// radius over the next 0.10, porosity 0.85 (π · 1.11² · 0.65 · 0.15 = 0.377 m³): 1.085 m³ of
/// wood holding 5.0 units, **4.61 units/m³**. A 0.125 m cell (1.95e-3 m³) is 0.0090 units.
pub const VAULTTREE_WOOD_PER_M3: f64 = 5.0
    / (std::f64::consts::PI * (0.15 * 1.85) * (0.15 * 1.85) * 0.45 * 6.5
        + std::f64::consts::PI * (0.6 * 1.85) * (0.6 * 1.85) * 0.10 * 6.5 * 0.15);

/// **The three walls' knobs** (`fauna.settlement.dig.walls.*`).
///
/// **Cost** ([`WallKnobs::per_m3`]), from the cell's volume and each material's density in its
/// stock's unit:
/// - **timber** [`VAULTTREE_WOOD_PER_M3`] (4.61 units/m³): solid timber, as dense as the wood of
///   the world's trees;
/// - **stone** 1.0 m³ of dug rock per m³: dressed ashlar has no voids, so a cell is a cell;
/// - **earth** 1.36: rammed earth (~1.9 t/m³) over the dug ground it is rammed from (~1.4 t/m³):
///   a cell takes 1.36 cells of spoil (whole cells, 1 or 2, rounded along the blueprint).
///
/// **Build time** ([`WallKnobs::work_s_per_unit`]): the ratio of hand labour per m³ — rammed
/// earth ~10 person-hours, a solid log or plank wall ~15, dressed and laid stone ~40 (dressing
/// is most of it): 1 : 1.5 : 4 — on the old 4 s a cell for earth: **earth 4 s a wall cell**
/// (2.94 s per cell of spoil, 1.36 a wall cell), **timber 6 s** (6 / 0.0090 = 667 s per unit
/// of wood), **stone 16 s** (per cell of rock).
///
/// **Durability** ([`WallKnobs::soak_life_s`], [`WallKnobs::flow_life_s`]): water wears
/// earth (unfired earth slakes: an unplastered block in running water slumps within the hour,
/// one soaked by rain over about a sim day of full soak) and rots timber slowly (wood rots only
/// wet: a sim year, 10 h, of full soak); stone does not wear at game time scales.
///
/// **Comfort** ([`WallKnobs::sleep_saving`]): a shelter keeps its sleeper's heat in, so its
/// sleep upkeep falls; through a 0.125 m wall timber (k ≈ 0.13 W/m·K) loses about a tenth of
/// what stone (≈ 2) does and packed earth (≈ 0.9) about half: timber 0.3, earth 0.15, stone 0.1
/// of the sleep upkeep saved.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WallTable {
    pub timber: WallKnobs,
    pub stone: WallKnobs,
    pub earth: WallKnobs,
}

impl Default for WallTable {
    fn default() -> WallTable {
        WallTable {
            timber: WallKnobs {
                per_m3: VAULTTREE_WOOD_PER_M3,
                work_s_per_unit: 6.0 / (VAULTTREE_WOOD_PER_M3 * 0.125 * 0.125 * 0.125),
                soak_life_s: 36_000.0,
                flow_life_s: 36_000.0,
                sleep_saving: 0.3,
            },
            stone: WallKnobs { per_m3: 1.0, work_s_per_unit: 16.0, soak_life_s: 0.0, flow_life_s: 0.0, sleep_saving: 0.1 },
            earth: WallKnobs { per_m3: 1.36, work_s_per_unit: 4.0 / 1.36, soak_life_s: 7_200.0, flow_life_s: 1_800.0, sleep_saving: 0.15 },
        }
    }
}

impl WallTable {
    /// The knobs of wall material `w`.
    pub fn of(&self, w: WallMaterial) -> &WallKnobs {
        match w {
            WallMaterial::Timber => &self.timber,
            WallMaterial::Stone => &self.stone,
            WallMaterial::Earth => &self.earth,
        }
    }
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
    /// Work seconds to build one blueprint cell that is not a wall (a door) from its supplied
    /// stock; a wall cell's is its material's `work_s_per_unit` × its cost.
    pub build_s: f64,
    /// Cells of stone or spoil a colonist carries at most (a dig goes to deliver at this).
    pub load_cells: u32,
    /// Organic units of wood a colonist carries at most when it fetches supply.
    pub load_wood: f64,
    /// Designations one blueprint is split into: how many colonists build it at once.
    pub crews: u32,
    /// Consecutive refusals of one cell's op before the job gives the cell up.
    pub refusals_max: u32,
    /// **The walls** (WALL-MATERIALS): each material's cost, build time, wear and comfort. A
    /// wall or roof cell costs its material's `per_m3` × the cell's volume.
    pub walls: WallTable,
    /// The wall material a shelter is placed in when the placement names none (the quicks').
    pub shelter_wall: WallMaterial,
    /// Seconds between the colony's wear passes over its built walls (each pass wears a cell by
    /// the water it found × the period).
    pub wear_period_s: f64,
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
            walls: WallTable::default(),
            shelter_wall: WallMaterial::Stone,
            wear_period_s: 10.0,
            door: BuildCost::default(),
            shelter: ShelterShape::default(),
            store_x: 2,
            store_z: 2,
            bench_x: 2,
            bench_z: 1,
        }
    }
}
