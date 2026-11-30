//! The frozen schema 7 `WorldState`.
//!
//! This is the field list of [`crate::world::WorldState`] exactly as it stood at commit
//! `e3ad20f`, the last pre-care build, with the same serde attributes. **Never change it.**
//! `postcard` is not self-describing: the bytes of a schema 7 payload are this struct's
//! fields in this order, so editing it silently misreads every live snapshot.
//!
//! [`project`] retains the pre-care outer field list for projection checks, dropping
//! all later extensions. It reuses the live nested types, including `WorldConfig`.
//! [`decode_snapshot`](super::decode_snapshot) refuses schema 7; it no longer migrates
//! this mirror, and [`ecology_hash`](super::ecology_hash) hashes the current state with
//! care masked rather than this projection.

use serde::{Deserialize, Serialize};

use crate::config::WorldConfig;
use crate::fields::Fields;
use crate::habitat::Weather;
use crate::ids::Slots;
use crate::organism::Organism;
use crate::world::WorldState;

/// The schema this mirror speaks.
pub const SCHEMA_V7: u32 = 7;

/// `WorldState` as of commit `e3ad20f`. Frozen; see the module docs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldStateV7 {
    pub config: WorldConfig,
    pub tick: u64,
    pub fields: Fields,
    pub weather: Weather,
    pub organisms: Slots<Organism>,
    /// Cumulative counters since world creation.
    pub births_total: u64,
    pub deaths_total: [u64; 3],
    pub cap_rejections_total: u64,
    /// Material admitted from outside (founders and any future stimuli), for the invariant.
    pub external_material_in: f64,
    /// Running energy audit.
    pub light_in_total: f64,
    pub heat_out_total: f64,
    /// Running water budget (`design/water.md`): `Σw == rain_in_total − evap_out_total`
    /// to rounding at every tick of a world created dry.
    #[serde(default)]
    pub rain_in_total: f64,
    #[serde(default)]
    pub evap_out_total: f64,
}

/// The schema 7 outer fields of a current state, omitting every later extension
/// and retaining the live nested types.
pub fn project(state: &WorldState) -> WorldStateV7 {
    WorldStateV7 {
        config: state.config.clone(),
        tick: state.tick,
        fields: state.fields.clone(),
        weather: state.weather.clone(),
        organisms: state.organisms.clone(),
        births_total: state.births_total,
        deaths_total: state.deaths_total,
        cap_rejections_total: state.cap_rejections_total,
        external_material_in: state.external_material_in,
        light_in_total: state.light_in_total,
        heat_out_total: state.heat_out_total,
        rain_in_total: state.rain_in_total,
        evap_out_total: state.evap_out_total,
    }
}

// The `From<WorldStateVn> for WorldState` conversion this module used to carry is **gone**
// (`design/ecology-v1-contract.md` §15.1). Converting an old payload into the current shape
// is exactly the migration Wrysk's 2026-09-15 rule forbids: worlds always restart fresh.
// What survives is the frozen wire shape above and its schema constant, which the refusal
// tests name.
