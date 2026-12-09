//! **Fell, hunt and butcher numbers** (`fauna.settlement.wood_meat.*`; colony P1 J-WOOD-MEAT,
//! `design/colony-p1-plan-2026-10-21.md` §2.3.5, §7.6, §3 J-WOOD-MEAT).
//!
//! Read by the colony layer's fell, hunt and butcher jobs (`cubarium-voxel-colony`'s
//! `jobs::fell`, `jobs::hunt`, `jobs::butcher`), and — the strike only — by this layer's act,
//! which runs a colonist's strike through the predators' own machine (`step/act.rs`: windup,
//! cost, lunge, contact, guard and armour, dodge, recovery). Every value is an **interim
//! engineering default**, nothing measured or tuned:
//! - the work times are a readable pace at the display's 1× (a tree felled in half a minute, a
//!   load of meat cut in ten seconds);
//! - the strike is a 1 m body's thrust with a hand-held reach about twice its 0.25 m box length,
//!   a little slower to wind up than the lanternjaw's lunge and cheaper. Bare hands can finish
//!   small prey within a hunt. With a spear, a grown frondgrazer takes a handful of landed hits.

use serde::{Deserialize, Serialize};

/// **A colonist's strike** (the predators' [`crate::Hunter`] fields a colony strike reads):
/// the colonist lineage hunts nothing by its own rules (`hunter: None`), so its strike's table
/// lives here and is used only for a strike a colony job asked for.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ColonistStrike {
    /// A landed hit adds `power × (S_colonist / S_prey) × (1 − the prey's armour)` to its wound.
    pub power: f64,
    /// The strike's reach ahead of the hand, × the colonist's current length.
    pub reach_length_fraction: f64,
    /// The hand's band `[0, band_height_fraction × height]` over its standing surface.
    pub band_height_fraction: f64,
    /// The hand's point: this × its current length ahead of its centre.
    pub hand_forward_length_fraction: f64,
    /// The three phases, seconds: the windup, the thrust and the recovery (no strike, half speed).
    pub windup_s: f64,
    pub lunge_s: f64,
    pub recovery_s: f64,
    /// The strike's cost, seconds of its awake upkeep, paid at the thrust, hit or miss.
    pub cost_s: f64,
}

impl Default for ColonistStrike {
    fn default() -> ColonistStrike {
        ColonistStrike {
            power: 0.018,
            reach_length_fraction: 2.0,
            band_height_fraction: 0.9,
            hand_forward_length_fraction: 0.5,
            windup_s: 0.4,
            lunge_s: 0.25,
            recovery_s: 2.0,
            cost_s: 60.0,
        }
    }
}

impl ColonistStrike {
    /// The strike as the predators' machine reads it: on no prey list and with no size window
    /// (the player designates what is hunted; the job names its prey), no lure, no rearing
    /// reach, and a thrust that meets only its prey.
    pub fn hunter(&self) -> crate::Hunter {
        crate::Hunter {
            prey: [false; crate::Founder::COUNT],
            strike_power: self.power,
            prey_max_ratio: f64::INFINITY,
            prey_min_body_ratio: 0.0,
            strike_reach_length_fraction: self.reach_length_fraction,
            jaw_band_height_fraction: self.band_height_fraction,
            vertical_reach_m: 0.0,
            jaw_forward_length_fraction: self.hand_forward_length_fraction,
            strike_warning_scale: 1.0,
            windup_s: self.windup_s,
            lunge_s: self.lunge_s,
            recovery_s: self.recovery_s,
            strike_cost_s: self.cost_s,
            lure_power: 0.0,
            prey_weight: [1.0; crate::Founder::COUNT],
            prey_juveniles_only: [false; crate::Founder::COUNT],
            prey_ashore_only: [false; crate::Founder::COUNT],
            lunge_blocks: false,
            leaves_own_dead: false,
        }
    }
}

/// **Fell, hunt and butcher** ([`crate::SettlementConfig::wood_meat`]).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WoodMeatConfig {
    /// Seconds of work at the stump before a stand is felled.
    pub fell_s: f64,
    /// Organic units of wood in one loose load a felled stand's wood is laid down in at the
    /// stump (the haul job carries each to a store).
    pub wood_load: f64,
    /// Seconds of work at a carcass per organic unit of the cut it is about to take
    /// (FOOD-STAPLE-3; paced like gathering's `fruit_s_per_org`). A cut is one carried load
    /// (FOOD-STAPLE-2: [`crate::SettlementConfig::carry_load`], a share of the cutter's body),
    /// or what the pool still holds. 2.5: the old 10 s per 4-unit cut.
    pub meat_s_per_org: f64,
    /// Metres from its prey within which a hunter faces it, closes straight and asks the act for
    /// a strike each tick (beyond it, it follows its route to the prey).
    pub strike_ask_m: f64,
    /// A hunter's forward effort while it chases (1: cruise; above 1 a sprint, while its gait
    /// allows).
    pub chase_forward: f64,
    /// Seconds a hunt runs before the hunter gives it up (the designation opens again).
    pub hunt_give_up_s: f64,
    /// **HUNT-ODDS** (the colony's offer rule, `cubarium_voxel_colony::quarry`): a colonist
    /// weighing a hunt counts the quarry's kin it senses within this many metres of the quarry
    /// as part of the fight (those of a lineage that hunts colonists strike at the hunters, as
    /// a pack does), metres (0: the quarry alone). 10: the readiness's `pack_clear_m`, the
    /// span a Veilhound pack holds round its members.
    pub hunt_kin_radius_m: f64,
    /// Cells round the prey's last-seen support face searched for its carcass after the kill
    /// (horizontally; twice this in height).
    pub carcass_search_cells: u32,
    /// **Scavenging** (FOOD-STAPLE): a carcass pool (any death) within this many metres of a
    /// store on its walking component gets a butcher designation without the player, while one
    /// cut pays the trip ([`crate::SettlementConfig::trip_margin`]) and none is open there. 0
    /// never, the default: Wrysk 2026-10-24, colonists "shouldnt be eating rotting food", and a
    /// carcass keeps no time of death to tell fresh from rotten, so their meat comes from their
    /// own hunts. 16 was the colonist's day sight (`SenseTable::sight_m`).
    pub scavenge_radius_m: f64,
    /// Seconds between the colony's looks for carcass pools near its stores. 5: a carcass lasts
    /// about an hour (`flora.carrion_decomposition`), and each look reads every ground site.
    pub scavenge_period_s: f64,
    /// The colonist's strike.
    pub strike: ColonistStrike,
    /// Wood burned to cook one portion.
    pub meal_wood: f64,
    /// Cooking water for one portion, drawn in the ship jug.
    pub meal_water_m3: f64,
    /// Work at the grill per meal.
    pub cook_s: f64,
    /// Raw meat accepted at or below this stomach fullness.
    pub raw_fullness: f64,
    /// Digestible share of a raw meat portion relative to cooked.
    pub raw_share: f64,
    /// Wood in one spear shaft.
    pub spear_wood: f64,
    /// Rock cells in one spear head.
    pub spear_stone: u32,
    /// Workbench time per spear.
    pub spear_s: f64,
    /// Power of a hit with a held spear.
    pub spear_power: f64,
    /// **CRAFT-SIM: pieces of scrap metal in a grill's grate**, the ship's goods its blueprint
    /// needs before its stones go up (Wrysk, 2026-12-08: "grill would use some like scrap
    /// metal"). 2. 0: the grill takes none.
    pub grate_scrap: u32,
}

impl Default for WoodMeatConfig {
    fn default() -> WoodMeatConfig {
        WoodMeatConfig {
            fell_s: 30.0,
            wood_load: 1.68,
            meat_s_per_org: 15.0,
            strike_ask_m: 1.5,
            chase_forward: 1.0,
            hunt_give_up_s: 300.0,
            hunt_kin_radius_m: 10.0,
            carcass_search_cells: 4,
            scavenge_radius_m: 0.0,
            scavenge_period_s: 5.0,
            strike: ColonistStrike::default(),
            meal_wood: 0.025,
            meal_water_m3: 0.0008,
            cook_s: 12.0,
            raw_fullness: 0.15,
            raw_share: 0.5,
            spear_wood: 0.84,
            spear_stone: 1,
            spear_s: 20.0,
            spear_power: 0.5,
            grate_scrap: 2,
        }
    }
}

impl WoodMeatConfig {
    pub fn weapon(&self, spear: bool) -> ColonistStrike {
        ColonistStrike { power: if spear { self.spear_power } else { self.strike.power }, ..self.strike }
    }
}

/// **The strike table a body strikes with**: its lineage's own (an active hunter's), else, for
/// the colonist lineage, the settlement's colony strike (a strike only a colony job asks for).
/// What the act and the save read, so a colonist's strike runs the one machine.
pub fn strike_hunter(config: &crate::FaunaConfig, founder: crate::Founder) -> Option<crate::Hunter> {
    config
        .founder(founder)
        .active_hunter()
        .or_else(|| (founder == crate::Founder::Colonist).then(|| config.settlement.wood_meat.strike.hunter()))
}

/// [`strike_hunter`] for a saved strike's bounds: its lineage's table whether or not it is
/// active now, else the colony strike's.
pub fn saved_strike_hunter(config: &crate::FaunaConfig, founder: crate::Founder) -> Option<crate::Hunter> {
    config
        .founder(founder)
        .hunter
        .or_else(|| (founder == crate::Founder::Colonist).then(|| config.settlement.wood_meat.strike.hunter()))
}
