//! **FAUNA-MAPS: shared maps behind the animals' searches** (`design/fauna-shared-maps-plan-2026-10-31.md`;
//! Wrysk, 2026-10-31: "yeah definitely do the shared map fix").
//!
//! A map holds where things are in the world and what state they are in, never who is going
//! where: no group blackboard. Each is built at a frozen point (the controller stage's
//! [`warm`], before the parallel pass) and only read by the decisions after it, so a result does
//! not depend on the thread count. The water facts retain the history of their scheduled reads.
//!
//! Stage 1 (SEEDPORTER-FORAGE) is [`forage`], the where-is index of the seedporter's fruit,
//! tree-check, roost and refuge searches (M1).
//!
//! Stage 2 (PLANT-CLOCK, M2) puts the existing occupancy grid (`senses::LiveGrid`) and beacons
//! (`light::Beacons`) on the plant clock: between plant steps they re-read only what the plant
//! layer's change list names. The flower fan's blooms are bucketed by block
//! (`flight::Blooms`). Its knobs are [`MapsConfig::plant_clock`] and
//! [`MapsConfig::bloom_block_m`].

pub(crate) mod distance;
pub mod drinking;
pub(crate) mod forage;
pub(crate) mod water;

use serde::{Deserialize, Serialize};

use cubarium_voxel::VoxelView;
use cubarium_voxel_flora::FloraView;

use crate::{FaunaCore, Founder};

/// **The shared maps' knobs** (`fauna.maps.*`). Scheduling and cache shapes; M5 also selects
/// the authorized walk-distance rule for ripple-snails.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
// A knob a saved or authored config lacks takes its default (SAVE-EXTENSIBLE).
#[serde(default)]
pub struct MapsConfig {
    /// **M1, the forage index** on (FAUNA-MAPS stage 1): the glider searches read fruiting
    /// stands, wall faces, climbable stands and roost ledges per block instead of scanning an x
    /// strip of the world. Off, every search scans as before. The answers are the same either
    /// way (the oracle rows `forage_*` check it). A switch: no registry row.
    pub forage: bool,
    /// The forage index's block side, metres, rounded to whole columns (at least one). 1 m:
    /// eight columns at 0.125 m; a 16 m sight reads about 1,000 blocks.
    pub forage_block_m: f64,
    /// The forage index is rebuilt at least this often, seconds, whatever its keys say: the
    /// safety net against a change no key saw. Its keys (the plants' crown generation, the
    /// stand and face counts, the terrain version, the roost ledges' read) rebuild it on every
    /// plant step, command and terrain edit. 10 s.
    pub forage_safety_refresh_s: f64,
    /// **M2, the plant clock** on (FAUNA-MAPS stage 2, PLANT-CLOCK): between plant steps the
    /// occupancy grid and the beacons re-read only the stands, ground entries and vine faces
    /// the plant layer's change list names (`cubarium_voxel_flora::Touched`) instead of
    /// comparing the whole layer every stage, and a frozen nectar smell takes the stage's
    /// lures. Off, everything is compared whole as before. The answers are the same either way
    /// (the oracle rows `grid_patch`, `beacons_patch`, `nectar_lures`). A switch: no registry
    /// row.
    pub plant_clock: bool,
    /// The flower fan's bloom blocks' side, metres, rounded to whole columns (at least one): a
    /// ray's hit tests only the blooms whose head reaches its block (oracle row `bloom_hit`).
    /// 1 m: eight columns at 0.125 m.
    pub bloom_block_m: f64,
    /// M5: ripple-snails choose standing water and wet-bank fallback by walking distance.
    /// Off uses the former straight-line candidate scan. A switch: no registry row.
    pub water_fields: bool,
    /// Seconds between edible-film fact refreshes, independent of the plant clock.
    /// Water and moisture use the route-water period, capped at one second.
    pub water_film_every_s: f64,
    /// Minimum exposed free-water depth an animal can drink, metres.
    pub min_drink_depth_m: f64,
    /// Face work items per simulation tick across all drinking fields. At least one.
    pub drink_work_per_tick: usize,
}

impl Default for MapsConfig {
    fn default() -> MapsConfig {
        MapsConfig {
            forage: true,
            forage_block_m: 1.0,
            forage_safety_refresh_s: 10.0,
            plant_clock: true,
            bloom_block_m: 1.0,
            water_fields: true,
            water_film_every_s: 2.0,
            min_drink_depth_m: 0.005,
            drink_work_per_tick: 32_768,
        }
    }
}

/// **The oracle rows of M2** (FAUNA-MAPS-2, PLANT-CLOCK; `CUB_ORACLE=1` in a profile build):
/// each listed patch also runs the whole comparison it replaced and books whether the two
/// agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClockOracle {
    /// The occupancy grid's stand and pool bytes after a patch, against a full rebuild.
    GridPatch,
    /// The beacons after a patch from the change list, against the whole live read.
    BeaconsPatch,
    /// A flower fan's bloom test by block, against the scan of every bloom.
    BloomHit,
    /// FAUNA-FLOOR: the stage's kept bloom list against a whole read.
    BloomsPatch,
    /// A frozen nectar smell's lures from the stage's [`crate::light::BodyLights`], against the
    /// roster's.
    NectarLures,
    /// PLANT-SPREAD C: the beacons after a spread plant step's splices, against a full build.
    BeaconsSplice,
    /// PLANT-SPREAD C: the forage index's plant kinds after splices, against a full build.
    ForageSplice,
    /// PLANT-SPREAD F: the occupancy grid when its ground was read from the change list's
    /// sites (a spread step's listed ground), against a rebuild.
    GroundListed,
}

/// Whether the oracles run (never without the profile feature).
#[inline]
pub(crate) fn clock_oracle_on() -> bool {
    forage::oracle_on()
}

/// Book one check of `row`.
pub(crate) fn clock_book(row: ClockOracle, same: bool) {
    #[cfg(feature = "profile")]
    {
        use cubarium_voxel::profile::oracle::Check;
        let check = match row {
            ClockOracle::GridPatch => Check::GridPatch,
            ClockOracle::BeaconsPatch => Check::BeaconsPatch,
            ClockOracle::BloomHit => Check::BloomHit,
            ClockOracle::BloomsPatch => Check::BloomsPatch,
            ClockOracle::NectarLures => Check::NectarLures,
            ClockOracle::BeaconsSplice => Check::BeaconsSplice,
            ClockOracle::ForageSplice => Check::ForageSplice,
            ClockOracle::GroundListed => Check::GroundListed,
        };
        cubarium_voxel::profile::oracle::book(check, same);
    }
    #[cfg(not(feature = "profile"))]
    let _ = (row, same);
}

/// Only the snail's water map preserves its scheduled reads across a save.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(crate) struct Maps {
    #[serde(skip)]
    pub(crate) forage: forage::ForageIndex,
    pub(crate) water: water::WaterFields,
    #[serde(skip)]
    pub(crate) drinking: drinking::DrinkingFields,
}

impl std::fmt::Debug for Maps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Maps").field("forage", &self.forage).field("water", &self.water).finish()
    }
}

/// **Bring the maps up for this stage**: the ripple-snail's water map when one is due, then
/// the forage index when a glider is due (`seen`, by founder index) and the index is on.
/// Everything it reads is the frozen layer's and the stage's views. ANIMAL-WARM: the stage
/// itself warms the water map in `step::controllers::warm_beside` and the forage index in
/// `step::controllers::warm` ([`warm_forage`]); this whole call is the tests'.
#[cfg(test)]
pub(crate) fn warm(fauna: &mut FaunaCore, view: &VoxelView<'_>, fv: &FloraView<'_>, seen: &[bool]) {
    if seen[Founder::RippleSnail.index()] {
        cubarium_voxel::voxel_spot!("maps.water", { water::warm(fauna, view, fv) });
    }
    warm_forage(fauna, view, fv, seen);
}

/// [`warm`]'s second half, the forage index (ANIMAL-WARM: the controller stage brings the
/// ripple-snail's water map up earlier, beside its other refreshes, and this after the roost
/// ledges, where it was).
pub(crate) fn warm_forage(fauna: &mut FaunaCore, view: &VoxelView<'_>, fv: &FloraView<'_>, seen: &[bool]) {
    let cfg = fauna.config.maps;
    if !cfg.forage {
        return;
    }
    let glider_due = Founder::ALL.iter().any(|&f| seen[f.index()] && fauna.config.founder(f).glider.is_some());
    if !glider_due {
        return;
    }
    let climb_min = forage::climb_min(&fauna.config);
    let tick = fauna.tick;
    let current = crate::step::ledges_current(fauna).is_some();
    let ledges = match &fauna.ledges {
        (Some(t), list) if current => Some((*t, list.as_slice())),
        _ => None,
    };
    cubarium_voxel::voxel_spot!("maps.forage", { fauna.maps.forage.refresh(view, fv, &cfg, climb_min, tick, ledges) });
}
