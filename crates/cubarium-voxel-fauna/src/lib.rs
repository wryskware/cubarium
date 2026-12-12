//! Consumers on the voxel strip: the founder lineages, including the littershredder,
//! frondgrazer (the browser) and lanternjaw, living as [`Animal`]s beside a
//! [`cubarium_voxel_flora::Flora`] on a [`cubarium_voxel::World`].
//!
//! This crate never draws and never touches the world's stores: it reads the simulated
//! clock and the world through [`cubarium_voxel::VoxelView`] (support faces, heights, water
//! depth, the `x` wrap) and changes the plant layer only through its bounded transfers
//! ([`cubarium_voxel_flora::Flora::take_foliage_in_layers`], `take_litter`,
//! `take_carrion` and [`cubarium_voxel_flora::Flora::deposit`]).
//!
//! Every quantity is paid out of a stock this layer holds, and every unit that leaves it
//! is a named boundary flow of [`FaunaLedger`], so the plant layer's `consumed_*` and
//! `deposited_*` and this layer's `eaten_*` and `deposited_*` are the same transfers seen
//! from two sides and the two ledgers close together.
//!
//! A body carries a [`Founder`] marker that selects its physiology
//! ([`FounderPhysiology`], looked up through [`effective_config`]) and its controller: a
//! [`Controller`] is sampled at the tick's controller stage ([`step`]'s order), its local
//! and body actions are held, and the body resolves paid heading motion, contact and taste
//! receptors and local feeding through real transfers — [`body`]'s and [`controller`]'s
//! docs carry the rules. A founder with no controller installed rests.

#![forbid(unsafe_code)]
// ECS-S8a: the public helpers that read the bodies take `live::AsSee` (a lane's bodies where
// they live, or the frozen roster): an outside caller passes the owner or the core.
#![allow(private_bounds)]

#[cfg(test)]
mod mass_rescale_tests;
#[cfg(test)]
mod size_not_mass_tests;
#[cfg(test)]
mod prey_size_tests;
#[cfg(test)]
mod prey_min_indep_tests;
#[cfg(test)]
mod taste_units_tests;

mod body;
/// ECO-C4a: derivation of animal per-second metabolic, life-history, larval, nursing, pack,
/// and tree-guard colony rates from `EcologyClocks`.
pub mod derive;
mod controller;
mod memory;
mod encounter;
#[cfg(test)] mod colonist_step_indep_tests;
mod knobs;
pub mod arrival;
mod hunt;
mod manifest;
pub(crate) mod observe_v3;
mod pose;
mod predation;
mod pack;
#[cfg(feature = "profile")]
pub mod act_profile;
pub mod perception;
pub mod scent;
/// REMAINS: a dead body stays a body ([`remains::Remains`]).
pub mod remains;
pub use remains::{Remains, RemainsConfig};
mod grid_rows;
pub mod light;
/// PLANT-SPREAD E: the beacons' fixed-shape index on a spread plant step.
pub(crate) mod beacon_grid;
pub use light::{Beacon, BeaconKind};
pub mod vigil;
pub use perception::{Percept, Track};
pub use vigil::{Hunker, Vigil, VigilLedger, VigilMode, Vigilance};
pub mod herding;
pub use herding::{HerdTally, Herding};
pub mod bowel;
pub mod thirst;
/// THIRST-B: a wild animal's thirst ([`wild_thirst`]).
pub mod wild_thirst;
#[cfg(test)]
mod wild_thirst_independent_tests;
#[cfg(test)]
mod wild_thirst_tests;
pub use bowel::Bowel;
mod groom;
pub use groom::Grooming;
pub mod nurse;
/// CONTRACTS (behaviour-AI §11): intents, subjects and their records.
pub mod intent;
/// TWO-LAYER: a lineage's brain table (`fauna.founders.<lineage>.brain`).
pub mod brain_knobs;
pub use brain_knobs::BrainArbitration;
/// CONTRACTS (behaviour-AI §11.1): slots and subject candidates.
pub mod subjects;
/// CONTRACTS (behaviour-AI §3.3, §11.4): the kick, one state machine with one budget.
pub mod kick;
/// CONTRACTS (behaviour-AI §11.2): calls and hearing.
pub mod calls;
/// CALLS-REST (behaviour-AI §3.4): rest physiology, light rest and deep bouts.
pub mod sleep;
/// BRAIN-NEXT: the dry-run teacher beside a brain-driven body.
mod dry;
pub use dry::{DryScope, TeacherLabel};
#[cfg(test)]
mod dry_tests;
/// LS-DEFEND (behaviour-AI §3): the loftstrider's family defence.
pub mod defend;
pub use defend::Defence;
/// YOUNG-ROAM (behaviour-AI §3.5): young pace, the loosening leash and excursions.
pub mod roam;
/// NUTS: checking trees for food a glider cannot see (the host test, the memory).
pub mod treecheck;
/// SP-CRAVE: a body's cravings for nitrogen and energy, and what a food is worth to them.
pub mod crave;
#[cfg(test)]
#[path = "sp_crave_tests.rs"]
mod sp_crave_tests;
#[cfg(test)]
mod sp_meal_tests;
#[cfg(test)]
mod sp_osc_tests;
#[cfg(test)]
mod sp_churn_tests;
#[cfg(test)]
mod nuts_tests;
#[cfg(test)]
mod intent_tests;
#[cfg(test)]
mod force_tests;
pub use nurse::Nursing;
#[cfg(test)]
mod nurse_tests;
#[cfg(test)]
mod follow_tests;
#[cfg(test)]
mod herding_tests;
mod gait;
pub use gait::Sprint;
pub mod rhythm;
pub mod pigment;
pub use rhythm::{Cadence, Horizon, Pace, Rhythm};
pub mod temperament;
pub use temperament::{Temperament, TemperamentTable};
#[cfg(test)]
mod temperament_tests;
pub use step::jump::{DropRule, WadeRule};
pub use step::forage::ForageTally;
pub use scent::ScentChannel;
mod par;
/// FAUNA-PAR: one body's write side on a frozen view of the layer.
pub(crate) mod own;
pub mod side;
pub mod maps;
mod route_l0;
pub use route_l0::{Rebuild as RouteRebuild, RouteL0, RouteUpdate};
pub use pack::centre as pack_centre;
pub use pack::den_reach_census;
pub use pack::den_reach_components;
pub use pack::den_reach_map;
pub use pack::den_reach_member_components;
pub use pack::tactics::{Assess, Hound, HoundTeach, MeetPhase, Meeting, Tactics, TestPhase};
mod registry;
pub use registry::registry;
mod senses;
mod snapshot;
/// Per-key arrays saved as maps by name (SAVE-FORMAT).
mod keys;
pub mod ecs;
/// COLONY P1 CONTRACT: the settler colony's knobs (`fauna.settlement.*`).
pub mod settlement;
pub use settlement::{BeaconKnobs, CisternKnobs, GoalKnobs, ItemUnits, LandingKnobs, OrderKnobs, PileKnobs, PlanKnobs, ReadyKnobs, SettlementConfig, StationKnobs, ThirstKnobs};
// ECS-S8a: the serial applies' bodies (lanes).
pub(crate) mod live;
// ECS-S9: another crate's state saved with the bodies (the colony's).
pub mod ext;
pub use ext::SaveExt;
pub use ecs::{ExtLane, ExtView, FaunaParam};
mod nest_index;
mod near;
mod body_bins;
/// NEST-INDEX measurement (`profile` feature only): `[queries, indexed, query_ns, scan_ns, checked, mismatches]`.
#[cfg(feature = "profile")]
pub use nest_index::profile as nest_profile;

/// FAUNA-TRIM: the animal step's trims, each with a switch back to the path it replaced for
/// the A/B equality tests (`trim_ab_tests`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trim {
    /// The water and forage maps' refresh (`maps`, the roost ledges' warm).
    Maps,
    /// The serial lanes' body order (`ecs`'s lanes walk the id index).
    Order,
}

#[cfg(test)]
pub(crate) static OLD_PATHS: [std::sync::atomic::AtomicBool; 2] =
    [std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false)];

/// Whether `trim`'s replaced path runs ([`OLD_PATHS`]; `false` outside tests).
#[inline]
pub(crate) fn old_path(trim: Trim) -> bool {
    #[cfg(test)]
    {
        OLD_PATHS[trim as usize].load(std::sync::atomic::Ordering::Relaxed)
    }
    #[cfg(not(test))]
    {
        let _ = trim;
        false
    }
}
mod step;
mod still;
pub use still::{still_reason, still_reason_of};
pub(crate) use step::places;
#[cfg(test)]
mod testpass3_support;
#[cfg(test)]
mod bonds_founders_tests;
#[cfg(test)]
mod bonds_founders_indep_tests;
#[cfg(test)]
mod vh_ages_tests;
#[cfg(test)]
mod vh_ages_indep_tests;
#[cfg(test)]
mod testpass3_state_tests;
pub use step::shore_egg_site;

#[cfg(test)]
mod cone_speed_tests;
#[cfg(test)]
mod groundcover_consumer_tests;
#[cfg(test)]
mod groundcover_parity_tests;
#[cfg(test)]
mod groundcover_perch_tests;
#[cfg(test)]
mod descent_tests;
#[cfg(test)]
mod hot_path_tests;
#[cfg(test)]
mod herd_tests;
#[cfg(test)]
mod observe_v3_tests;
#[cfg(test)]
mod tap_tests;
#[cfg(test)]
mod testpass4_herd_tests;
#[cfg(test)]
mod roster_tests;
#[cfg(test)]
mod roster_mechanics_tests;
#[cfg(test)]
mod snail_tests;
#[cfg(test)]
mod snail_land_tests;
#[cfg(test)]
mod flight_tests;
#[cfg(test)]
mod seedporter_tests;
#[cfg(test)]
mod vine_bunch_indep_tests;
#[cfg(test)]
mod maps_catch_independent_tests;
#[cfg(test)]
mod sp_shredder_tests;
#[cfg(test)]
mod roost_rain_tests;
#[cfg(test)]
mod rain_clock_indep_tests;
mod flight;
pub mod larva;
pub mod nesting;
/// RS-SEAMS: the rimling's flying adults as pods, and the soil egg bank.
pub mod pods;
pub mod rimling_eggs;
/// RS-SEAMS: the skewgaze's hooks.
pub mod skewgaze;
#[cfg(test)]
mod rs_seams_tests;
#[cfg(test)]
mod rs_seams_indep_tests;
#[cfg(test)]
mod rimling_indep_tests;
#[cfg(test)]
mod skewgaze_indep_tests;
#[cfg(test)]
mod skewgaze_glean_tests;
#[cfg(test)]
mod skewgaze_glean_indep_tests;
#[cfg(test)]
mod skewgaze_fill_tests;
#[cfg(test)]
mod skewgaze_fill_indep_tests;
#[cfg(test)]
mod nesting_indep_tests;
#[cfg(test)]
mod bellwing_decline_indep_tests;
#[cfg(test)]
mod larva_tests;
#[cfg(test)]
mod bw_crowns_indep_tests;
#[cfg(test)]
mod bw_cover_tests;
#[cfg(test)] mod bw_hosts_indep_tests;
#[cfg(test)]
mod bw_cover_indep_tests;
#[cfg(test)]
mod near_tests;
/// COLONY: the tree-guard colony, one anchored body per colony (`design/colony-plan-2026-10-18.md`).
pub mod colony;
#[cfg(test)]
mod bw_inherit_tests;
/// FLUSH (HUNT-ESCAPE): a flyer's escape from a hunter it senses coming.
pub(crate) mod flush;
#[cfg(test)]
mod slide_tests;
#[cfg(test)]
mod fauna_par_tests;
#[cfg(test)]
mod reach_indep_tests;
#[cfg(test)]
mod ecs_rules_tests;
#[cfg(test)]
// ECS-C-TESTS-1: independent tests for ECS-S7a (side maps as components).
mod side_s7a_tests;
#[cfg(test)]
// ECS-C-TESTS-2: independent tests for ECS-S7b (the remaining side kinds, schema 96).
mod side_s7b_tests;
#[cfg(test)]
// ECS-C-TESTS-3: independent tests for ECS-S8a (the serial applies in lanes) and ASTRA-FIX-1 R1.
mod lane_s8a_tests;
#[cfg(test)]
// ECS-C-TESTS-4: independent tests for ECS-S8b (read-only roster, core split).
mod roster_s8b_tests;
#[cfg(test)]
// ASTRA-FIX-2: a lift keeps the side state (D2); raw insertion keeps the id allocator (D3).
mod lifecycle_fix_tests;
#[cfg(test)]
// ECS-C-TESTS-5: independent tests for ASTRA-FIX-2 D3 (raw insertion and the id allocator).
mod insert_c5_tests;

use cubarium_voxel::{VoxelView, World};
use rustc_hash::FxHashMap;
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraView, Site, Taken};
use serde::{Deserialize, Serialize};

pub use body::{
    Amphibious, BELLWING_MASS_RATIO, Body, CHORISTER_VOLUME_RATIO, Counter, EggSite, Face, Flight, FounderPhysiology, Founding, FoundingSite, Glider, Gut, GutSeeds, Hunter, Pack, SenseTable, StepLimits, birth_readiness,
    disc_clear_on_face, effective_config, has_headroom, motor_probe, motor_walk_probe, step_voxels, wall_ascent, wall_descent,
};
mod den;
pub use den::{DenQuality, den_quality};
pub mod bonds;
pub mod kin;
pub mod marks;
pub mod odour;
pub(crate) mod bonded;
#[cfg(test)]
pub(crate) mod test_social;
pub mod social;
#[cfg(test)]
mod bonds_core_tests;
// BONDS-T1: independent tests of stage 1's social core.
#[cfg(test)]
mod bonds_indep_tests;
#[cfg(test)]
mod bonds_layer_indep_tests;
#[cfg(test)]
mod bonds_int_tests;
mod edit;
pub use edit::{ArrivalAge, BodySpec, BodyStage, Group, Lifted, Placed, Spot};

pub use controller::{
    Actions, BlindForager, BrowserForager, Controller, ControllerFactory, FounderControllers,
    FounderFactories, FruitForager, HoverSip, LanternjawAmbush, LanternjawPatrol, PackHunter, Response, Scripted, Seek, heuristic, resolve_actions,
    ColonyKeeper,
    BodyActions, Layer, Resolved, resolve, BrainMemory, Decision, DecisionInput,
};
pub use predation::{
    BodyKind, Dormancy, Hit, Rest, Strike, StrikePhase, apply_hit, dodge_chance, dodge_chance_with, dodges,
    egg_hatches, fits_window, group_takes_grown, hatch_blocked, hatch_draw, is_prey_of, kind_of, moved_recently,
    tremor_of, window_size,
};
pub use cubarium_voxel::{DT, TICK_HZ};
pub use encounter::{
    DROP_HOPS, DROP_LANDINGS, DropWay, WaterDrop, HEADING_SAMPLES, ComponentId, FoundingL0, RouteGraph, RouteMap, RouteTerrain, RouteWater, RouteRule, SightMap,
    route_wet::{Components as RouteComponents, Rewet as RouteRewet}, band_crown_layers, band_layers, crown_columns, crown_layer,
    crown_slab_m, eye_above_surface_m, eye_origin_m, foliage_stands_in_layers, layer_columns,
    mouth_columns_at, mouth_columns_from_face, mouth_crown_layers_at, ray_direction_deg,
    reachable_layers_of, route_components, standable_faces, surface_m, walkable_components,
    founding_faces,
};
pub use manifest::{
    ACTION_DEADBAND, Action, BIRTH_READINESS_RULE, BROWSER_RAY_PITCH_OFFSETS_DEG,
    BROWSER_RAY_YAW_OFFSETS_DEG, BROWSER_SECTOR_CENTRES_DEG, BROWSER_VISIBLE_CLASSES,
    Founder, cruise_body_lengths_per_s, HIDDEN, Manifest, Module, OCCLUSION_RULE, SCHEMA_VERSION,
    Transfer, Tunings, gru32_parameter_count, gru_parameter_count, MAX_OUTPUTS, V3_ENCODING_RULE,
    BLIND_INPUTS, BLIND_OUTPUTS, BROWSER_INPUTS, BROWSER_OUTPUTS, SCENT_REFERENCE, TREMOR_REFERENCE,
    HEIGHT_REFERENCE_M,
};
pub use knobs::{ArrivalConfig, ArrivalMode, CueConfig, FoundingConfig, HuntConfig, LifeConfig, LightConfig, PerceptionConfig, PredationConfig, ScentConfig, Social, TeacherConfig};
pub use hunt::{FruitlessPatch, HuntMemory, HuntMode, accepts, attack_chance, attack_preference, encounter_share, profitability, FRUITLESS_SLOTS};
pub use pose::Pose;
pub use flight::{flyer_fits_on_face, flyer_sheltered};
pub use senses::{SavedSenses, Senses, UPDATE_TICKS, source_scan_ticks};
pub use snapshot::{READS, SCHEMA, exts_apart, read_trailer, reads, trailer};

/// **A founding mother id** (CONTRACTS, behaviour-AI §11.6): the high bit set over a family's
/// or a pack's own number. Founders of one family are recorded as sisters, and of one pack as
/// littermates, by sharing one: kin reward and recognition hold from the first generation. It
/// names no living animal (body ids never reach the bit), so everything that reads
/// [`Animal::mother`] for a body (nursing, the mother pull, the census) treats it as no mother.
pub const FOUNDING_MOTHER_BIT: u64 = 1 << 63;

/// A bonded group's founding group ([`Fauna::found_group`]): this bit over its label, the
/// founding pair's lower id.
pub const FOUNDING_GROUP_TAG: u64 = 1 << 41;

/// The founding mother id of founding group `group` ([`FOUNDING_MOTHER_BIT`]).
pub const fn founding_mother(group: u64) -> u64 {
    FOUNDING_MOTHER_BIT | group
}

/// Whether a recorded mother id is a founding one, naming no body ([`FOUNDING_MOTHER_BIT`]).
pub const fn is_founding_mother(id: u64) -> bool {
    id & FOUNDING_MOTHER_BIT != 0
}

/// Body `a`'s mother as a body: its recorded mother unless that is a founding id.
pub fn mother_body(a: &Animal) -> Option<u64> {
    a.mother.filter(|&m| !is_founding_mother(m))
}

/// **Siblings** (§11.6): two different bodies sharing a recorded mother id, a real one or a
/// founding one; two bodies with none are not siblings.
pub fn siblings(a: &Animal, b: &Animal) -> bool {
    a.id != b.id && a.mother.is_some() && a.mother == b.mother
}
pub use intent::{EarlyEnd, Executed, IntentKnobs, IntentRecord, Menu, Override, PlaceKind, RestAsk, Subject, menu_of};

/// The browser's three cone sectors as `(foliage_fraction, foliage_proximity)` pairs.
/// This is a read-only diagnostic projection of the same ray result the founder
/// controller receives; it exists for autopsies and does not participate in stepping.
pub fn browser_cone_readings(
    view: &VoxelView<'_>,
    flora: &FloraView<'_>,
    fauna: &FaunaView<'_>,
    animal: &Animal,
) -> Option<[(f64, f64); 3]> {
    if animal.founder != Some(Founder::Browser) {
        return None;
    }
    let occupancy = senses::cone_occupancy(view, flora, fauna);
    let body = fauna.config.founder(Founder::Browser).body_at(animal.body);
    let occupancy = senses::FeedingCone::new(
        view, flora, &occupancy, fauna.config.founder(Founder::Browser),
        fauna.config.teachers.feed_gate, fauna.config.cue.emit_reference,
    );
    let reading = senses::cone_readings(
        view,
        &occupancy,
        animal.id,
        &animal.pose,
        animal.site.y,
        &Founder::Browser.manifest(),
        &body,
    );
    reading.valid.then_some(
        reading
            .sectors
            .map(|sector| (sector.foliage_fraction, sector.foliage_proximity)),
    )
}

/// The browser's whole `Cone(3, foliage/body)` module — the 19 values its observation
/// carries, in manifest order — from a **full** occupancy build. A read-only diagnostic:
/// the live controller stage builds a window around its due observers instead
/// (`senses::cone_occupancy_window`), and this is what that window must agree with.
pub fn browser_cone_observation(
    view: &VoxelView<'_>,
    flora: &FloraView<'_>,
    fauna: &FaunaView<'_>,
    animal: &Animal,
) -> Option<[f64; 19]> {
    if animal.founder != Some(Founder::Browser) {
        return None;
    }
    let occupancy = senses::cone_occupancy(view, flora, fauna);
    let body = fauna.config.founder(Founder::Browser).body_at(animal.body);
    let occupancy = senses::FeedingCone::new(
        view, flora, &occupancy, fauna.config.founder(Founder::Browser),
        fauna.config.teachers.feed_gate, fauna.config.cue.emit_reference,
    );
    let reading = senses::cone_readings(
        view,
        &occupancy,
        animal.id,
        &animal.pose,
        animal.site.y,
        &Founder::Browser.manifest(),
        &body,
    );
    let mut out = [0.0; 19];
    for (k, sec) in reading.sectors.iter().enumerate() {
        out[k * 6..k * 6 + 6].copy_from_slice(&[
            sec.clear,
            sec.all_proximity,
            sec.foliage_fraction,
            sec.foliage_proximity,
            sec.body_fraction,
            sec.body_proximity,
        ]);
    }
    out[18] = f64::from(reading.valid);
    Some(out)
}

/// What one cone ray struck first, at the resolution the policy is **not** given.
///
/// [`browser_cone_readings`] reports a sector's `foliage_fraction`; everything that is
/// not foliage and not a body collapses into one occluding class, so a cone that reads
/// no foliage is indistinguishable from a cone facing a slope, a puddle, a shower film,
/// a crown someone already stripped, or a litter pool. This is that same first hit named
/// (`design/handoffs/voxel-cone-autopsy-2026-09-21.md`, deliverable 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConeHit {
    /// Nothing within the cone's range, or the ray left the world.
    Clear,
    /// A solid voxel.
    Terrain,
    /// A cell holding free water.
    Water,
    /// A crown cell of a stand whose foliage is zero.
    StrippedCrown,
    /// A stand's trunk cell: structure, never food.
    Trunk,
    /// A crown cell with foliage standing in it — the only hit the policy reads as food.
    FoliageCrown,
    /// The cell over a ground site holding litter, carrion or dead wood.
    GroundPool,
    /// Another animal's body.
    Body,
    /// **A bloom** (F1, predation-and-flight §3.6): nectar that can be taken — a
    /// latticevine face in flower, a bloomcrown core with nectar. A flyer's fan class.
    Bloom,
}

impl ConeHit {
    /// Its name, for a CSV column.
    pub const fn name(self) -> &'static str {
        match self {
            ConeHit::Clear => "clear",
            ConeHit::Terrain => "terrain",
            ConeHit::Water => "water",
            ConeHit::StrippedCrown => "stripped",
            ConeHit::Trunk => "trunk",
            ConeHit::FoliageCrown => "foliage",
            ConeHit::GroundPool => "pool",
            ConeHit::Body => "body",
            ConeHit::Bloom => "bloom",
        }
    }

    /// Every variant, in the order a census row prints them.
    pub const ALL: [ConeHit; 9] = [
        ConeHit::Clear,
        ConeHit::Terrain,
        ConeHit::Water,
        ConeHit::StrippedCrown,
        ConeHit::Trunk,
        ConeHit::FoliageCrown,
        ConeHit::GroundPool,
        ConeHit::Body,
        ConeHit::Bloom,
    ];

    /// Its index in [`ConeHit::ALL`].
    pub const fn index(self) -> usize {
        match self {
            ConeHit::Clear => 0,
            ConeHit::Terrain => 1,
            ConeHit::Water => 2,
            ConeHit::StrippedCrown => 3,
            ConeHit::Trunk => 4,
            ConeHit::FoliageCrown => 5,
            ConeHit::GroundPool => 6,
            ConeHit::Body => 7,
            ConeHit::Bloom => 8,
        }
    }
}

/// The one mapping from the ray march's fine class to the named hit. Shared by
/// [`browser_cone_census`] and the encounter query's [`SightMap`].
pub(crate) fn cone_hit_of(fine: senses::Fine) -> ConeHit {
    match fine {
        senses::Fine::Terrain => ConeHit::Terrain,
        senses::Fine::Water => ConeHit::Water,
        senses::Fine::StrippedCrown => ConeHit::StrippedCrown,
        senses::Fine::Trunk => ConeHit::Trunk,
        senses::Fine::FoliageCrown => ConeHit::FoliageCrown,
        senses::Fine::GroundPool => ConeHit::GroundPool,
        senses::Fine::Body => ConeHit::Body,
    }
}

/// One ray of the census: where it was aimed and what it found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConeRay {
    /// Sector index in manifest order, or [`ConeRay::PROBE`] for a caller's bearing.
    pub sector: usize,
    /// Yaw from the body's heading, degrees — sector centre plus the ray's own offset
    /// for a fan ray, the bearing itself for a probe.
    pub yaw_deg: f64,
    /// Pitch from horizontal, degrees.
    pub pitch_deg: f64,
    pub hit: ConeHit,
    /// Distance in metres, or [`f64::INFINITY`] for [`ConeHit::Clear`].
    pub distance_m: f64,
}

impl ConeRay {
    /// The `sector` of a ray the caller aimed rather than one of the fan's.
    pub const PROBE: usize = usize::MAX;
}

/// The browser's cone, ray by ray, at the fine resolution.
#[derive(Clone, Debug, PartialEq)]
pub struct ConeCensus {
    /// The eye, in metres: the body's column, one and a half **voxels** over its
    /// standing face.
    pub origin_m: (f64, f64, f64),
    pub heading_rad: f64,
    pub range_m: f64,
    /// The manifest's own fan, in `cone_readings`' accumulation order: sector, then yaw
    /// offset, then pitch offset.
    pub rays: Vec<ConeRay>,
    /// One ray per bearing the caller asked for, in the order asked.
    pub probes: Vec<ConeRay>,
}

impl ConeCensus {
    /// How many fan rays of one sector struck each class, indexed by
    /// [`ConeHit::index`].
    pub fn counts(&self, sector: usize) -> [u32; ConeHit::ALL.len()] {
        let mut out = [0u32; ConeHit::ALL.len()];
        for ray in self.rays.iter().filter(|r| r.sector == sector) {
            out[ray.hit.index()] += 1;
        }
        out
    }

    /// The mean distance of this sector's [`ConeHit::FoliageCrown`] hits, or `None` when
    /// it has none.
    pub fn nearest_foliage_mean_m(&self, sector: usize) -> Option<f64> {
        let hits: Vec<f64> = self
            .rays
            .iter()
            .filter(|r| r.sector == sector && r.hit == ConeHit::FoliageCrown)
            .map(|r| r.distance_m)
            .collect();
        (!hits.is_empty()).then(|| hits.iter().sum::<f64>() / hits.len() as f64)
    }
}

/// Run the browser's **exact** cone from its exact eye and name every first hit.
///
/// It is the same occupancy map, the same origin, the same ray directions and the same
/// cell-exact traversal the controller's own observation uses — the geometry
/// lives in one place (`senses::cone_origin`, `senses::ray_direction`,
/// `senses::ray_first_hit`) and both callers read it — so a census row explains the
/// reading the policy was given rather than a second opinion about it. What it adds is
/// only resolution: `senses::Fine::coarse` is the one mapping back, and a test asserts
/// the census reproduces [`browser_cone_readings`] exactly.
///
/// `probes` are extra bearings in radians, `(yaw_from_heading, pitch)`, for asking
/// "is the crown over there blocked, and by what" — they are marched with the same ray
/// and returned separately, and they change nothing.
///
/// `None` if the animal is not a browser founder or its eye is invalid where it stands.
pub fn browser_cone_census(
    view: &VoxelView<'_>,
    flora: &FloraView<'_>,
    fauna: &FaunaView<'_>,
    animal: &Animal,
    probes: &[(f64, f64)],
) -> Option<ConeCensus> {
    if animal.founder != Some(Founder::Browser) {
        return None;
    }
    let manifest = Founder::Browser.manifest();
    if !senses::cone_valid(view, &animal.pose, animal.site.y, &manifest) {
        return None;
    }
    let occupancy = senses::cone_occupancy(view, flora, fauna);
    let geometry = fauna.config.founder(Founder::Browser).body_at(animal.body);
    let occupancy = senses::FeedingCone::new(
        view, flora, &occupancy, fauna.config.founder(Founder::Browser),
        fauna.config.teachers.feed_gate, fauna.config.cue.emit_reference,
    );
    let origin = senses::cone_origin(view, &animal.pose, animal.site.y, &geometry);
    let heading = animal.pose.heading_rad;
    let range = manifest.cone_range_m;
    let march = |sector: usize, yaw_deg: f64, pitch_deg: f64, dir: (f64, f64, f64)| {
        let (hit, distance_m) =
            match senses::ray_first_hit(view, &occupancy, animal.id, origin, dir, range) {
                None => (ConeHit::Clear, f64::INFINITY),
                Some((d, fine)) => (cone_hit_of(fine), d),
            };
        ConeRay {
            sector,
            yaw_deg,
            pitch_deg,
            hit,
            distance_m,
        }
    };
    let mut rays = Vec::with_capacity(
        manifest.sector_centres_deg.len()
            * manifest.ray_yaw_offsets_deg.len()
            * manifest.ray_pitch_offsets_deg.len(),
    );
    for (si, &centre_deg) in manifest.sector_centres_deg.iter().enumerate() {
        for &oyaw in manifest.ray_yaw_offsets_deg {
            for &opitch in manifest.ray_pitch_offsets_deg {
                let dir = senses::ray_direction(heading, centre_deg, oyaw, opitch);
                rays.push(march(si, centre_deg + oyaw, opitch, dir));
            }
        }
    }
    let probes = probes
        .iter()
        .map(|&(yaw, pitch)| {
            let dir = senses::ray_direction(heading, yaw.to_degrees(), 0.0, pitch.to_degrees());
            march(ConeRay::PROBE, yaw.to_degrees(), pitch.to_degrees(), dir)
        })
        .collect();
    Some(ConeCensus {
        origin_m: origin,
        heading_rad: heading,
        range_m: range,
        rays,
        probes,
    })
}

/// **A flyer's fan, ray by ray** (F1, predation-and-flight §3.6): the downward fan from
/// the body's eye at `y_m`, every first hit named, [`ConeHit::Bloom`] among them, by the
/// same march the flyer's observation reads. `probes` as [`browser_cone_census`]'s. `None`
/// for a body that is not a flyer.
pub fn flyer_fan_census(
    view: &VoxelView<'_>,
    flora: &FloraView<'_>,
    fauna: &FaunaView<'_>,
    animal: &Animal,
    probes: &[(f64, f64)],
) -> Option<ConeCensus> {
    let founder = animal.founder?;
    let phys = fauna.config.founder(founder);
    phys.flight?;
    let manifest = fauna.config.manifest(founder);
    let occupancy = senses::cone_occupancy(view, flora, fauna);
    let blooms = flight::Blooms::of(flora);
    let geometry = phys.body_at(animal.body);
    let origin = flight::eye(animal, &geometry);
    let heading = animal.pose.heading_rad;
    let range = manifest.cone_range_m;
    let march = |sector: usize, yaw_deg: f64, pitch_deg: f64, dir: (f64, f64, f64)| {
        let (hit, distance_m) =
            match flight::fan_first_hit(view, flora, &blooms, &occupancy, animal.id, origin, dir, range) {
                None => (ConeHit::Clear, f64::INFINITY),
                Some((d, hit)) => (hit, d),
            };
        ConeRay {
            sector,
            yaw_deg,
            pitch_deg,
            hit,
            distance_m,
        }
    };
    let mut rays = Vec::new();
    for (si, &centre_deg) in manifest.sector_centres_deg.iter().enumerate() {
        for &oyaw in manifest.ray_yaw_offsets_deg {
            for &opitch in manifest.ray_pitch_offsets_deg {
                let dir = senses::ray_direction(heading, centre_deg, oyaw, opitch);
                rays.push(march(si, centre_deg + oyaw, opitch, dir));
            }
        }
    }
    let probes = probes
        .iter()
        .map(|&(yaw, pitch)| {
            let dir = senses::ray_direction(heading, yaw.to_degrees(), 0.0, pitch.to_degrees());
            march(ConeRay::PROBE, yaw.to_degrees(), pitch.to_degrees(), dir)
        })
        .collect();
    Some(ConeCensus {
        origin_m: origin,
        heading_rad: heading,
        range_m: range,
        rays,
        probes,
    })
}

/// The stand selected by the browser's actual mouth geometry, if any. Read-only
/// diagnostic access for explaining a bite or a starvation event.
pub fn browser_mouth_foliage(
    view: &VoxelView<'_>,
    flora: &FloraView<'_>,
    config: &FaunaConfig,
    animal: &Animal,
) -> Option<(Site, f64)> {
    let geometry = body_of(config, animal)?;
    if animal.founder != Some(Founder::Browser) {
        return None;
    }
    let cols = body::mouth_columns(view, &animal.pose, &geometry);
    body::mouth_foliage_stand(flora, view, &cols, animal.site.y, &geometry, Diet::only(Food::Foliage))
}

/// **LS-BROWSE's readout**: the stand a foliage bite at `animal`'s mouth would take from, and
/// how stripped it is. Read-only diagnostic access for probes; nothing reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrowseMouth {
    /// The stand's id and species.
    pub stand: u64,
    pub species: cubarium_voxel_flora::Species,
    /// Edible foliage of the layers the mouth reaches, and what they hold above their floors
    /// when the stand is full (`body::reachable_layer_fill`).
    pub reach_edible: f64,
    pub reach_full: f64,
    /// The same over every foliage layer of the stand.
    pub stand_edible: f64,
    pub stand_full: f64,
    /// The bite's factors at this stand: `share^strip_exponent` and the picking rate.
    pub strip: f64,
    pub handling: f64,
}

/// [`BrowseMouth`] for `animal`, if its mouth reaches a stand whose foliage its diet takes.
pub fn browse_mouth(view: &VoxelView<'_>, flora: &FloraView<'_>, config: &FaunaConfig, animal: &Animal) -> Option<BrowseMouth> {
    let phys = config.founder(animal.founder?);
    if !phys.diet.foods().any(|f| f == Food::Foliage) {
        return None;
    }
    let geometry = body_of(config, animal)?;
    let cols = body::mouth_columns(view, &animal.pose, &geometry);
    let (root, place, _, _) = body::mouth_foliage_offer(flora, view, &cols, animal.site.y, &geometry, Diet::only(Food::Foliage))?;
    let stand = flora.stand_in(root, place)?;
    let layers = body::mouth_crown_layers(animal.site.y, &geometry, view.config.voxel_m);
    let (reach_edible, reach_full) = body::reachable_layer_fill(flora, view, stand, &cols, &layers);
    let (mut stand_edible, mut stand_full) = (0.0, 0.0);
    for l in flora.layers(stand) {
        stand_edible += l.edible();
        stand_full += (l.capacity - l.floor).max(0.0);
    }
    let meal = body::Meal::Stand { root, place, food: Food::Foliage };
    // The mouth's own factors: a colony's deterrence is the bite's (`step::founder_feed`), not
    // this readout's.
    let (strip, handling) = step::browse_factors(flora, view, phys, meal, &cols, animal.site.y, &geometry, 1.0);
    Some(BrowseMouth { stand: stand.id, species: stand.species, reach_edible, reach_full, stand_edible, stand_full, strip, handling })
}

/// The physical geometry of one animal right now, from its lineage's physiology and its
/// structure ([`FounderPhysiology::body_at`]). `None` for a body with no founder marker,
/// which carries no dimensions.
pub fn body_of(config: &FaunaConfig, animal: &Animal) -> Option<Body> {
    Some(config.founder(animal.founder?).body_at(animal.body))
}

/// Every stand whose crown touches the browser's actual mouth probe columns.
/// Read-only diagnostic access for distinguishing a nearby crown from edible contact.
pub fn browser_mouth_candidates(
    view: &VoxelView<'_>,
    flora: &FloraView<'_>,
    config: &FaunaConfig,
    animal: &Animal,
) -> Option<Vec<(Site, f64)>> {
    if animal.founder != Some(Founder::Browser) {
        return None;
    }
    let geometry = body_of(config, animal)?;
    let cols = body::mouth_columns(view, &animal.pose, &geometry);
    Some(body::mouth_foliage_stands(
        flora,
        view,
        &cols,
        animal.site.y,
        &geometry,
        Diet::only(Food::Foliage),
    ))
}

/// The consumers of the voxel ecology. One, so far: see
/// [`SpeciesConfig::frondgrazer`] for the sentence of ecology its numbers encode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Species {
    /// The paid ground browser of the grazed meadow: crops reachable foliage, walks to
    /// better food, drowns in standing water it cannot wade.
    Frondgrazer,
}

impl Species {
    pub const ALL: [Species; 1] = [Species::Frondgrazer];
    pub const COUNT: usize = Species::ALL.len();

    /// Index into a per-species array. Stable, like the flora's.
    pub fn index(self) -> usize {
        match self {
            Species::Frondgrazer => 0,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Species::Frondgrazer => "frondgrazer",
        }
    }

    /// The name a command line or a stdin line gives, or `None`.
    pub fn parse(s: &str) -> Option<Species> {
        Species::ALL
            .into_iter()
            .find(|sp| sp.name().eq_ignore_ascii_case(s))
    }
}

/// What an animal did on the tick just stepped. A record of the act, not a mode it is put
/// into: the next tick reads its stocks and its surroundings again from scratch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    /// It had at least one bite within reach and took it.
    Cropping,
    /// It had nothing in reach, something in sense, and a face strictly closer to it that
    /// it could climb and wade. Also the state of an animal that wanted to walk and was
    /// not due a step this tick.
    Walking,
    /// Nothing in reach and nothing in sense, or nowhere closer it could stand.
    Resting,
    /// On a terrain face, going up or down it ([`Mobility::climb`]).
    Climbing,
    /// The rest state: its phase is not now and it is not hungry, so it stands where
    /// it is, its controller is not consulted, it does not move or feed, and it pays
    /// [`FounderPhysiology::sleep_upkeep`] × its basal upkeep. Kept general, a rest with an
    /// upkeep factor and not a thing tied to night: a predator's long rest is the same state.
    Asleep,
}

/// When a lineage is awake, read against the world's `life_daylight`. With the day
/// clock off everyone is awake, so the clock's own switch reaches here as `clock_on`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Activity {
    /// Awake whatever the hour.
    Always,
    /// Awake by day: daylight above [`LifeConfig::day_line`].
    Diurnal,
    /// Awake by night: daylight below [`LifeConfig::day_line`].
    Nocturnal,
    /// Awake in the twilight of either end of the day: daylight strictly inside
    /// [`LifeConfig::twilight_lo`]..[`LifeConfig::twilight_hi`].
    Crepuscular,
    /// **Dark-active** (the detritus web, 2026-10-05, §3.1B): awake while its **own face**
    /// is dark — the face's terrain sky visibility × daylight below
    /// [`LifeConfig::day_line`] — so at night, and by day under an overhang, in a cave or a
    /// hall. Photonegative rather than clock-bound, like a woodlouse. In open sky it is
    /// the nocturnal rhythm; read without a face ([`Activity::awake`]) it is too.
    DarkActive,
    /// **A leaning** (RHYTHMS-CADENCE, Wrysk 2026-10-09): awake by its lineage's
    /// [`crate::Rhythm`], a chance by the time of day with rests in random bouts, read per body
    /// in the circadian stage ([`crate::rhythm`]). Read alone, without a body, it is awake.
    Leaning,
}

impl Activity {
    /// Whether this rhythm is awake at `daylight` (0 night, 1 full day), the day's lines
    /// being `life`'s. With the clock off (`clock_on` false) every rhythm is awake.
    pub fn awake(self, clock_on: bool, daylight: f64, life: &LifeConfig) -> bool {
        self.awake_under(clock_on, daylight, 1.0, life)
    }

    /// [`Activity::awake`] on a face whose terrain sky visibility is `sky` (0 closed, 1
    /// open): only [`Activity::DarkActive`] reads it, as the light at the face,
    /// `sky × daylight`.
    pub fn awake_under(self, clock_on: bool, daylight: f64, sky: f64, life: &LifeConfig) -> bool {
        if !clock_on {
            return true;
        }
        match self {
            Activity::Always => true,
            Activity::Diurnal => daylight > life.day_line,
            Activity::Nocturnal => daylight < life.day_line,
            Activity::Crepuscular => daylight > life.twilight_lo && daylight < life.twilight_hi,
            Activity::DarkActive => sky.clamp(0.0, 1.0) * daylight < life.day_line,
            Activity::Leaning => true,
        }
    }

    /// Whether this rhythm reads the light at its face ([`Activity::awake_under`]'s `sky`).
    pub fn reads_face_light(self) -> bool {
        self == Activity::DarkActive
    }

    /// **The rhythm with its lineage's window** (LURE, Wrysk 2026-10-06): awake when
    /// [`Activity::awake_under`] says so, or, with the clock on, inside `window` of the night's
    /// ends ([`ActiveWindow::holds`]). A zero window is the rhythm alone.
    pub fn awake_in(
        self,
        clock_on: bool,
        daylight: f64,
        sky: f64,
        night: NightClock,
        window: ActiveWindow,
        life: &LifeConfig,
    ) -> bool {
        self.awake_under(clock_on, daylight, sky, life) || (clock_on && window.holds(night))
    }
}

/// **Where in the night it is** (LURE): hours since sunset and hours to sunrise on the day's
/// 24-hour clock while the sun is down, both infinite while it is up. Read from the world's
/// sun each tick ([`NightClock::of`]); derived, never saved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NightClock {
    pub since_set_h: f64,
    pub to_rise_h: f64,
}

impl Default for NightClock {
    fn default() -> NightClock {
        NightClock::DAY
    }
}

impl NightClock {
    /// The sun is up (or the clock is off): no night end is near.
    pub const DAY: NightClock = NightClock { since_set_h: f64::INFINITY, to_rise_h: f64::INFINITY };

    /// The night clock of `sun`: from its phase, sunrise and sunset.
    pub fn of(sun: &cubarium_voxel::weather::Sun) -> NightClock {
        let day = (sun.set - sun.rise).rem_euclid(1.0);
        let since_rise = (sun.phase - sun.rise).rem_euclid(1.0);
        if since_rise <= day {
            return NightClock::DAY;
        }
        NightClock {
            since_set_h: 24.0 * (sun.phase - sun.set).rem_euclid(1.0),
            to_rise_h: 24.0 * (sun.rise - sun.phase).rem_euclid(1.0),
        }
    }
}

/// **A lineage's activity window** (LURE, Wrysk 2026-10-06: "dusk/dawn is fine for them to
/// fly as well as day"): how long, in hours on the day's 24-hour clock, it stays awake after
/// sunset and wakes before sunrise on top of its [`Activity`] — a twilight flyer's dusk and
/// dawn flights. Zero (the default) adds nothing. The bellwing's is 1 h each side: crepuscular
/// moths and twilight bees fly in the hour or so around sunset and sunrise (module notes at
/// the bellwing preset).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ActiveWindow {
    /// Hours before sunrise it is awake.
    pub before_rise_h: f64,
    /// Hours after sunset it is awake.
    pub after_set_h: f64,
}

impl ActiveWindow {
    /// Whether `night` is inside this window: strictly under `after_set_h` since sunset or
    /// `before_rise_h` to sunrise.
    pub fn holds(self, night: NightClock) -> bool {
        night.since_set_h < self.after_set_h || night.to_rise_h < self.before_rise_h
    }
}

/// A body's movement state that outlives a tick
/// (`design/handoffs/voxel-mobility-2026-09-23.md`): the face it is on, if any, and how
/// long it has been under water deeper than its height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mobility {
    /// The wall it is climbing, or `None` on the ground.
    pub climb: Option<WallClimb>,
    /// **How it is moving** (F1, predation-and-flight §3.1): on the ground, on a wall, in
    /// the air or at rest off the ground. A lineage enables the modes it has (the bellwing
    /// `Fly` + `Perched`). A walker stays `Ground` (its wall climb is [`Mobility::climb`]).
    #[serde(default)]
    pub mode: MobilityMode,
    /// The perch a `Perched` body holds (§3.4): losing it means a takeoff, or a drop when
    /// it cannot pay (a glider's: a forced glide). A glider's `Climb` holds its stem or
    /// vine face here too (F3). `None` in every other mode.
    #[serde(default)]
    pub perch: Option<Perch>,
    /// A flyer **dropping**: it lost a perch it could not pay to leave (or is asleep), so
    /// it falls straight down at the lift speed, paying nothing aloft, onto the first
    /// perch below. Always `false` for a walker. A **glider** (F3) uses it for a climb
    /// **down** (`Climb`), and for an introduced glide whose perch is not yet resolved
    /// (`Glide`, its first tick).
    #[serde(default)]
    pub falling: bool,
    /// Consecutive ticks under water deeper than its drown depth. It drowns when this
    /// reaches [`FounderPhysiology::drown_ticks`]; any tick not under resets it.
    pub submerged_ticks: u64,
    /// **The drying clock** of an amphibious body ([`crate::Amphibious`]), 0 hydrated, 1
    /// full; it dies of [`Departure::Desiccation`] at the lineage's `lethal_fraction`.
    /// Always 0 for every other body.
    #[serde(default)]
    pub dryness: f64,
    /// Out of water on the last tick (an amphibious body beyond its water margin): it
    /// does not fall asleep there.
    #[serde(default)]
    pub ashore: bool,
    /// Ticks left of a retraction ([`crate::Amphibious::retract_hold_s`]): stopped and
    /// closed.
    #[serde(default)]
    pub retract_ticks: u32,
    /// Its drying clock is past the return fraction of the hour (night or rain, or dry
    /// day): it is held to the water-bound rule and its heuristic heads for water.
    #[serde(default)]
    pub thirsty: bool,
    /// Held destination of a thirsty land wander; cleared when water is found or thirst
    /// ends. The destination keeps the leg's bearing across controller samples and saves.
    #[serde(default)]
    pub water_wander_goal: Option<Site>,
    /// **Grounded by rain** (a flyer; backlog §12): set when the rain reaches its
    /// [`crate::Flight::rain_ground_m_per_s`], cleared once it falls under that less the
    /// hysteresis. While set it comes down, does not take off and does not sip. Always
    /// `false` for a body without a flight table.
    #[serde(default)]
    pub rain_grounded: bool,
}

/// A body's locomotion mode ([`Mobility::mode`], predation-and-flight §3.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MobilityMode {
    /// On a support face, walking (today's every body).
    #[default]
    Ground,
    /// On a terrain face, the shredder's climb ([`Mobility::climb`]).
    Wall,
    /// On a plant stem or a latticevine face (the seedporter, F3).
    Climb,
    /// Powered flight: `y_m` moves freely within the band (the bellwing).
    Fly,
    /// Unpowered descent at a glide ratio (the seedporter, F3).
    Glide,
    /// At rest off the ground, or on it, holding a [`Perch`].
    Perched,
}

/// A perch a flyer holds ([`Mobility::perch`], §3.4): what it is, and what holds it up,
/// so a lost perch (a crown eaten, a face uncovered, a ledge dug out) is seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Perch {
    pub kind: PerchKind,
    pub anchor: PerchAnchor,
}

/// **A roost ledge** (backlog §12, Wrysk 2026-10-08: "up top mesas they can reach by
/// climbing latticevine"): one side of one wall column whose latticevine cover runs from
/// the foot to within reach of the lip, with a support face on top. Derived from the
/// terrain and the cover ([`Fauna::ledges`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Ledge {
    /// The lowest covered face on the wall: its column and side.
    pub face: cubarium_voxel_flora::Face,
    /// The support face in front of the wall the climb starts from.
    pub foot: Site,
    /// The support face on top of the wall column: the lip.
    pub top: Site,
    /// The lowest and highest covered rows, and the most uncovered rows between two covered
    /// ones.
    pub low: u32,
    pub high: u32,
    pub gap: u32,
}

/// What holds a perch ([`Perch::anchor`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PerchAnchor {
    /// The top of this support face (ground, a ledge): [`PerchKind::Face`].
    Face(Site),
    /// The foliage-bearing layer `layer` (its index among the stand's foliage layers) of
    /// the stand rooted on `site`: its top ([`PerchKind::CrownTop`]) or its underside.
    Stand { site: Site, layer: u8 },
    /// The foliage-bearing layer `layer` of `species`' cover on the ground-cover field cell
    /// keyed by `site` (GC-PERCH): its top or its underside, as a stand of that species and
    /// per-face size on that face would hold ([`cubarium_voxel_flora::stock_layers`]).
    Field { site: Site, species: cubarium_voxel_flora::Species, layer: u8 },
    /// A latticevine-covered face: [`PerchKind::VineFace`].
    Vine(cubarium_voxel_flora::Face),
    /// The solid cell `(x, y, z)` overhead (an overhang's underside).
    Rock { x: u32, y: u32, z: u32 },
}

/// What a perch is (§3.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerchKind {
    /// The top of a support face: ground, a ledge.
    Face,
    /// The top of a stand's crown slab (a bloomcrown core), from the crown cache.
    CrownTop,
    /// A latticevine-covered face: clinging to the wall.
    VineFace,
    /// The underside of a crown slab or an overhang: hanging (the frond-underside roost).
    Underside,
}

impl PerchKind {
    /// Every kind, in the order [`FaunaLedger::landings_by_perch`] counts them.
    pub const ALL: [PerchKind; 4] = [
        PerchKind::Face,
        PerchKind::CrownTop,
        PerchKind::VineFace,
        PerchKind::Underside,
    ];

    /// Its index in [`PerchKind::ALL`].
    pub const fn index(self) -> usize {
        match self {
            PerchKind::Face => 0,
            PerchKind::CrownTop => 1,
            PerchKind::VineFace => 2,
            PerchKind::Underside => 3,
        }
    }

    /// Its name, for a census column.
    pub const fn name(self) -> &'static str {
        match self {
            PerchKind::Face => "face",
            PerchKind::CrownTop => "crown_top",
            PerchKind::VineFace => "vine_face",
            PerchKind::Underside => "underside",
        }
    }
}

/// **The kinds of bloom a sip is booked to** (POLLINATION, the per-bloom sip ledger,
/// [`FaunaLedger::sips_by_kind`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SipKind {
    Bloomcrown,
    Lanternberry,
    /// A latticevine bloom (one face, or a cluster of them: `VineConfig::faces_per_bloom`), named by `Cover::bloom_of`.
    Vine,
    /// A stand of any other species holding nectar.
    OtherStand,
}

impl SipKind {
    pub const COUNT: usize = 4;
    pub const ALL: [SipKind; SipKind::COUNT] = [SipKind::Bloomcrown, SipKind::Lanternberry, SipKind::Vine, SipKind::OtherStand];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            SipKind::Bloomcrown => "bloomcrown",
            SipKind::Lanternberry => "lanternberry",
            SipKind::Vine => "vine",
            SipKind::OtherStand => "other",
        }
    }
}

/// The ledger index of a sip at `bloom` ([`SipKind`]): a stand by its species, the stand in
/// `place` on its face.
pub(crate) fn sip_kind(fv: &cubarium_voxel_flora::FloraView<'_>, bloom: Bloom, place: cubarium_voxel_flora::FaceLayer) -> usize {
    let kind = match bloom {
        Bloom::Vine(_) => SipKind::Vine,
        Bloom::Stand(site) => match fv.stand_in(site, place).map(|s| s.species) {
            Some(cubarium_voxel_flora::Species::Bloomcrown) => SipKind::Bloomcrown,
            Some(cubarium_voxel_flora::Species::Lanternberry) => SipKind::Lanternberry,
            _ => SipKind::OtherStand,
        },
    };
    kind.index()
}

/// The last bloom a body sipped from (F1 §3.7's seam, pollen carriage later).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bloom {
    /// A stand's nectar stock (a bloomcrown), by its site.
    Stand(Site),
    /// A latticevine face in flower.
    Vine(cubarium_voxel_flora::Face),
}

/// A body **on a terrain face**: a shredder going up a
/// wall from the face it stood on to the top of the neighbouring column, or down a cliff
/// from the edge it stood on to the foot of the neighbouring column.
///
/// While it climbs, the animal's `site` stays the face it started from — a real support
/// face, so nothing that asks where a body stands is handed a hole — and `progress_m` is
/// how far along the face its feet have gone. Its pose stays beside the face, heading into
/// it; it does not feed. At `rise_m` it stands on `to`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WallClimb {
    /// Up a wall (`true`) or down a cliff.
    pub ascending: bool,
    /// The face it started from, and the one it will stand on at the end.
    pub from: Site,
    pub to: Site,
    /// The unit step, in `(x, z)`, from `from`'s column toward the column of `to`.
    pub dir: (i8, i8),
    /// Metres along the face so far, and the whole height of the face.
    pub progress_m: f64,
    pub rise_m: f64,
}

impl WallClimb {
    /// The feet's height over `from`'s standing surface, signed: up the wall on the way
    /// up, down the cliff on the way down.
    pub fn offset_m(&self) -> f64 {
        if self.ascending {
            self.progress_m
        } else {
            -self.progress_m
        }
    }
}

/// One animal: an identity, the support face it stands on, and the three currencies it
/// holds.
///
/// `body` is structure, `reserve` is mineral-funded tissue, and `fuel` is nitrogen-free
/// sugar/fat spent first. `mineral` and `energy` belong to body plus reserve;
/// `fuel_energy` belongs to fuel. Energy is a **stock and not
/// `energy_density · organic`** (the flora's dead pools are kept the same way and for the
/// same reason): a bite carries the energy the plant layer handed over at *its* density,
/// so holding that number is what makes the energy residual close for any food, instead of
/// requiring this species' own density to be no greater than its food's.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Animal {
    /// This animal's identity, from [`FaunaLedger::births`]: every animal this layer has
    /// ever created has its own, introduced ones included, and it never changes or
    /// repeats.
    pub id: u64,
    pub species: Species,
    /// The support face it stands on. Its body is drawn in the void above this.
    pub site: Site,
    /// The continuous place and heading on that support layer. The pose is
    /// authoritative and `site` follows the pose's column at the standing layer.
    pub pose: Pose,
    /// The lineage: which physiology the body runs and whose manifest its controller is
    /// authored against. A body with `None` rests.
    pub founder: Option<Founder>,
    /// The founder's held actions and prior-interval feedback.
    pub founder_state: FounderState,
    /// Where this body is in its own reproductive cycle: the surplus it has held, the
    /// refractory left after its last offspring, and the escrow it is filling. On the
    /// animal and not in [`FounderState`], which is the controller's interval state.
    pub reproduction: ReproductionState,
    /// Organic structure. Below `body_min` it is dead.
    pub body: f64,
    /// Mineral-funded organic matter paid after fuel and before the body.
    pub reserve: f64,
    /// Nitrogen-free organic fuel (fat and sugar), spent before reserve or structure.
    pub fuel: f64,
    /// Energy carried by the fuel at its food's density; fuel holds no mineral.
    pub fuel_energy: f64,
    /// The mineral in its tissue: an inventory, moved by the same fraction rule the plant
    /// layer uses for every outflow, never created and never respired.
    pub mineral: f64,
    /// The energy in its tissue, as its food handed it over.
    pub energy: f64,
    /// Waste held until the next void: the undigested share of every bite, the mineral a
    /// bite brought beyond what its tissue needs, and the mineral shed with the organic
    /// matter respiration burns. Emptied onto the ground as litter every
    /// `GUT_VOID_S` (30 s), and into the corpse at death. Counted in the stored totals.
    pub gut: Taken,
    /// **The absorbed-nitrogen pool** (N-POOL, Wrysk 2026-10-14: "yeah sounds better"),
    /// mineral units: a bite's digested protein N ([`FounderPhysiology::protein_digestibility`]
    /// × its mineral) waits here, free amino acids and labile protein, and builds reserve
    /// tissue with carbon from any later bite or from the fuel. It is not [`Animal::mineral`]
    /// (the tissue's own inventory) and holds no organic matter. It decays at
    /// [`SpeciesConfig::n_pool_half_life_s`] and holds at most [`SpeciesConfig::n_pool_cap`]
    /// × `n_tissue` × body; what decays or overflows goes to the gut and leaves as dung (the
    /// deaminated N as urea). Counted in the stored totals and the corpse.
    #[serde(default)]
    pub n_pool: f64,
    /// **LATRINE: the bowel** ([`crate::bowel`]): waste a lineage that holds it
    /// ([`Bowel::holds`], the colonist) moved out of its gut at each void instead of onto the
    /// ground, until the colony sends it to go (a latrine's pit, away from camp, where it
    /// stands) or the bowel passes its capacity. Counted in the stored totals and the corpse.
    /// Empty for every other lineage, and in a save from before it.
    #[serde(default)]
    pub bowel: Taken,
    /// LATRINE: its age (`age_ticks`) when its bowel last began to hold anything (the colony's
    /// "at least once a game day" counts from here). Meaningless while the bowel is empty.
    #[serde(default)]
    pub bowel_since: u64,
    /// **CISTERN-2: its thirst**, m³: the water its body has run short of since it last drank
    /// its fill ([`crate::ThirstKnobs`]; a colonist only, [`crate::thirst`]). It rises every tick
    /// at `fauna.settlement.thirst.drink_m3_per_day` a world day and falls by what it drinks
    /// (the colony's drink, [`crate::ecs::ColonyLane::drink`]). Not matter it holds: a clock in
    /// m³, as the snail's drying clock is a clock. 0 for every other body, and in a save from
    /// before it.
    #[serde(default)]
    pub thirst_m3: f64,
    /// **THIRST-B: going to drink**, a latch ([`crate::wild_thirst`]): set when its wild
    /// thirst reaches `fauna.wild_thirst.seek_days` of its need, cleared at `stop_days`. Read by
    /// the drinking behaviour (plan package D). False for a body without wild thirst, and in a
    /// save from before it.
    #[serde(default)]
    pub drinking: bool,
    /// The drink action held until the next decision. Reacquired after a load.
    #[serde(skip)]
    pub drink_goal: Option<maps::drinking::DrinkRoute>,
    /// Ticks since it was born or introduced. Also its step phase: an animal steps on the
    /// ticks where `age_ticks` is a multiple of its species' step period, so two animals
    /// born on different ticks do not step in lockstep.
    pub age_ticks: u64,
    /// The age, in ticks, at which this body departs [`Departure::Aged`]: drawn once, at
    /// birth or introduction ([`draw_lifespan_ticks`]). Zero is no lifespan. Like `age_ticks`
    /// it counts from its arrival: an arrival's whole life is `arrival_age_ticks` more.
    #[serde(default)]
    pub lifespan_ticks: u64,
    /// **VH-AGES: its age on arrival**, ticks since its birth off this world (Wrysk
    /// 2026-12-08: "a hound is drawn by its age since birth, a founder's included"): drawn
    /// with its lifespan when it is introduced ([`ArrivalLife`]); 0 for a body born here. Its
    /// age since birth is this plus `age_ticks` ([`Animal::age_since_birth_ticks`]). 0 in a
    /// save from before it (such a founder counts its age from its arrival, as it did).
    #[serde(default, skip_serializing_if = "is_zero_ticks")]
    pub arrival_age_ticks: u64,
    pub state: State,
    /// On a wall, and how long under water.
    pub mobility: Mobility,
    /// **The wound stock** in `[0, 1)` (`design/predation-and-flight-2026-09-28.md`
    /// §2.4): each hit adds to it, at 1 the body dies [`Departure::Killed`]. It slows the
    /// body (speed cap × `1 − wound_slow · wound`) and heals at [`PredationConfig::wound_heal_per_s`], paying
    /// [`PredationConfig::heal_cost`] out of the reserve; a starving body does not heal.
    pub wound: f64,
    /// A strike in progress: a carnivore only (§2.3).
    pub strike: Option<Strike>,
    /// Why it rests: `Some` exactly while `state` is [`State::Asleep`] (§2.8).
    pub rest: Option<Rest>,
    /// Ticks since it last moved faster than 0.1 of its own lengths a second (§2.2): a
    /// threat is still, and reads as other beyond 0.5 m, once this is past 2 s.
    pub still_ticks: u64,
    /// Its ground speed on the last tick, metres a second: what tremor reads (§2.2).
    pub speed_m_s: f64,
    /// Ticks it is kept awake after a hit woke it ([`PredationConfig::alert_s`]).
    pub alert_ticks: u32,
    /// **Riding a host** (parasite hatchlings,
    /// `design/handoffs/voxel-predation-parasite-2026-10-01.md`): `Some` while this
    /// lanternjaw hatchling is clamped onto a living non-lanternjaw host. A rider has no
    /// motion, controller, sensing or strikes of its own; its position is its host's.
    /// Saved as the host's id.
    pub attached: Option<Attachment>,
    /// **The last bloom it took pollen from** (F1 §3.7, the pollen seam): the one it last
    /// sipped from, or (SEEDPORTER-POLLEN, a body with
    /// [`FounderPhysiology::pollen_by_contact`]) the vine flower it last brushed against.
    /// `None` until then.
    #[serde(default)]
    pub last_bloom: Option<Bloom>,
    /// **Seeds in the gut** (F3, a lineage with [`FounderPhysiology::gut_seeds`]): each
    /// fruit meal's seeds, by source, carried out of the fruit's organic matter and voided
    /// at the body's face no sooner than `gut_transit_s` after the meal. Counted in the
    /// stored totals and laid with the corpse at death. Empty for every other lineage.
    #[serde(default)]
    pub gut_seeds: GutSeedLots,
    /// **Walking home to rest** (roster R3, a pack adult driven by its pack heuristic):
    /// ticks it has wanted a rest (satiated, or out of its activity phase) while away from
    /// its den. Rest begins at [`Pack::rest_radius_m`], or in the field if the route is
    /// unreachable or costs more than [`Pack::home_reserve_share`] allows. Zero otherwise.
    #[serde(default)]
    pub homing_ticks: u32,
    /// **What is left of its rest bout**, ticks (RHYTHMS-CADENCE, [`crate::rhythm`]): a body of
    /// a [`Activity::Leaning`] lineage sleeps while this is above 0 (unless kept up), and an
    /// awake one starts a bout at random. Always 0 for every other body and with the clock off.
    #[serde(default)]
    pub rest_ticks: u32,
    /// **Light rest or deep sleep** (CALLS-REST, [`sleep`]): its rest physiology's state.
    #[serde(default)]
    pub doze: sleep::Doze,
    /// **Yielding a carcass** (roster R3, the lanternjaw's heuristic): set when a body that
    /// hunts it came within `carcass_yield_radius_m` while it fed, cleared once none is
    /// within `threat_clear_m` ([`crate::PredationConfig`]); while set it walks directly
    /// away. `false` for every other body.
    #[serde(default)]
    pub yielding: bool,
    /// **Hunkered** (HUNKER, [`crate::Hunker`]): clamped down under its shield, neither moving
    /// nor eating. Its state is [`State::Resting`]; the presenter reads this flag to draw the
    /// hunker pose (`cubarium::voxel::hunker`). False for every other body.
    #[serde(default)]
    pub hunkered: bool,
    /// **The stomach** (the minimal gut, `design/metabolism-meals-2026-10-02.md` repair 2
    /// item 10): raw food eaten and not yet digested, per food class, in all three
    /// currencies. Separate from [`Animal::gut`], which is egesta. Counted in the stored
    /// totals and laid with the corpse at death.
    #[serde(default)]
    pub stomach: Stomach,
    /// **The eating latch** (repair 2 item 3): on when the stomach falls to
    /// `s_start · K` in a state that may eat, off only at a full event (`S ≥
    /// full_tolerance · K`). While on, the body seeks food and bites, and a hunter lures,
    /// targets and strikes. Losing access to food does not clear it.
    #[serde(default)]
    pub eating: bool,
    /// **The emergency latch** (repair 2 item 7b): on at reserve hunger `wake_hunger`, off
    /// below [`FounderPhysiology::emergency_clear_hunger`]. While on, the body is awake
    /// in any phase.
    #[serde(default)]
    pub emergency: bool,
    /// The feeding bout in progress: from the eating latch going on to its full event.
    #[serde(default)]
    pub bout: Option<Bout>,
    /// **The patrol's memory** (the detritus web D2, the lanternjaw's heuristic only): the
    /// patch it is walking to or waiting on, the fruitless patches it avoids, and its
    /// search image, the encounter memory per prey lineage. Default for every other body.
    #[serde(default)]
    pub hunt: HuntMemory,
    /// **Its mother** (SP-NURSE, [`crate::nurse`]): the id of the live-bearer whose
    /// gestation it was born from, set at birth; `None` for a body introduced, founded or
    /// hatched. Kept for life (an id never repeats); the nursing and the follow read it only
    /// while the young is dependent and the mother is alive.
    #[serde(default)]
    pub mother: Option<u64>,
    /// **Its temperament** (TEMPERAMENT, [`crate::temperament`]): its three dials, drawn once at
    /// birth or introduction and fixed for life. The rules read it as the body's own state.
    #[serde(default)]
    pub temperament: Temperament,
    /// **Its intent record** (CONTRACTS, [`crate::intent`]): the proposal, the held intent,
    /// its subject and hold, the executed actions and any physical override. Records only:
    /// no rule reads it.
    #[serde(default)]
    pub intent: IntentRecord,
    /// **Its kick** (CONTRACTS, [`crate::kick`]): ready, winding up at a target, or recovering.
    /// Always ready for a lineage without one.
    #[serde(default)]
    pub kick: kick::KickState,
    /// **Its stance** (LS-DEFEND, behaviour-AI §2.1: [`perception::stance`]): what a watcher's
    /// sight shows of its posture beyond moving and resting — [`perception::stance::GUARD`]
    /// while it holds the guard intent (braced, facing a threat). Set at its controller
    /// samples; asleep it shows none.
    #[serde(default)]
    pub stance: u8,
    /// **The last bite's cell** (FEED-ROLLOUT round 2, the aiming framework,
    /// `design/handoffs/feed-rollout-2026-10-10.md`): where the food this body last took
    /// was — the crown cell of a stand's bite (`body::bitten_cell`), or the cell over a
    /// ground pool or a mycelium face — for the presenter, which turns a feeding clip
    /// toward it. Presentation memory, not state: never saved, read by no rule, and equal on
    /// every body ([`LastBite`]), so no decision and no comparison sees it.
    #[serde(skip)]
    pub bite: LastBite,
    /// **Anchored to a larva host** (COLONY C1, colony plan §2): `Some` for a colony body,
    /// which never moves and which no shared phase, sense or rule of another body sees
    /// ([`anchored`]). `None` for every other body.
    #[serde(default)]
    pub anchor: Option<Anchor>,
    /// **A colony's brood and swarm pool** (COLONY C2/C3, [`colony::ColonyStores`]): what
    /// its kills and top-up made that is not yet workers, and the workers set aside for its
    /// next bud. Counted in the stored totals and laid with the corpse. Empty for every
    /// other body.
    #[serde(default)]
    pub colony: colony::ColonyStores,
    /// **Its nectar pigment** (BELLWING-PIGMENT, [`crate::pigment`]): the amount of each
    /// [`pigment::Pigment`] it carries, each in `[0, 1]`, by the pigment's index. 0 at birth
    /// (colour from diet only); raised by the sips of a lineage that takes pigment up, faded
    /// each tick. All 0 for every other body. Saved as a map by the pigment's name.
    #[serde(default, with = "cubarium_voxel_flora::keys::by_pigment")]
    pub pigment: pigment::Pigments,
    /// **Its nesting life** (BELLWING-LIFE, [`nesting`]): its patch (a holding female's), its
    /// seat (a patch's male), its nest with the eggs or nestlings it holds (counted in the
    /// stored totals, failed to the litter at the nest when she dies), its shun and its
    /// fledging. Default for every body of a lineage with no nesting table.
    #[serde(default)]
    pub nesting: nesting::NestState,
    /// **Its pesticide dose** (RS-SEAMS, the dose seam): what it holds of the poison sprayed
    /// rimlings carry, gained with the prey it eats ([`skewgaze::deliver_catch`]). Zero in
    /// every world today (the colony cannot spray yet); no fade, weakness or death reads it.
    #[serde(default)]
    pub dose: f64,
}

/// **A colony's anchor** (COLONY C1, colony plan §2): the larva host its nest is in. The body
/// stands at the host (a vaulttree's column centre at mid-crown height, a vine's root) and
/// never moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    pub host: larva::LarvaHost,
}

/// **Whether a body is anchored** (COLONY C1): a colony nest. An anchored body has no motion,
/// controller stage, senses, upkeep, gut, growth or reproduction of the shared phases, and no
/// other body senses, touches, hunts, grooms, nurses or rides it. Its own phase is
/// [`colony::step`]; it ages, and departs by the shared `deaths` path.
pub fn anchored(a: &Animal) -> bool {
    a.anchor.is_some()
}

/// [`Animal::bite`]: the cell of the body's last bite, if it has bitten since it was made
/// or loaded. **Transient presentation memory**: it compares equal whatever it holds, so
/// two bodies that differ only in it are the same body to every rule and every test.
#[derive(Clone, Copy, Debug, Default)]
pub struct LastBite(pub Option<Site>);

impl PartialEq for LastBite {
    fn eq(&self, _: &LastBite) -> bool {
        true
    }
}

/// **The stomach** (repair 2 item 10): one raw-food pool per [`Food`] class, each in all
/// three currencies. A class digests at its own `τ` and yield; a transfer between
/// stomachs moves every pool by the same fraction, so the food keeps its composition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stomach {
    #[serde(with = "crate::keys::by_food")]
    pub pools: [Taken; Food::COUNT],
}

impl Stomach {
    /// Everything the stomach holds, summed over the classes.
    pub fn total(&self) -> Taken {
        let mut t = Taken::default();
        for p in &self.pools {
            t.organic += p.organic;
            t.mineral += p.mineral;
            t.energy += p.energy;
        }
        t
    }

    /// Raw organic matter held, `S`.
    pub fn organic(&self) -> f64 {
        self.pools.iter().map(|p| p.organic).sum()
    }

    /// Whether nothing is held in any currency.
    pub fn is_empty(&self) -> bool {
        self.pools.iter().all(|p| p.organic <= 0.0 && p.mineral <= 0.0 && p.energy <= 0.0)
    }
}

/// What kind of feeding bout a meal was (repair 2 item 8), decided at its close by the
/// strongest reason that held during it: an emergency, then provisioning (it fed young
/// or carried an escrow), then growth (it was a juvenile), else normal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BoutKind {
    Normal,
    Growth,
    Provisioning,
    Emergency,
}

impl BoutKind {
    pub const ALL: [BoutKind; 4] = [
        BoutKind::Normal,
        BoutKind::Emergency,
        BoutKind::Growth,
        BoutKind::Provisioning,
    ];
    pub const COUNT: usize = 4;

    /// Its index in [`BoutKind::ALL`] (the ledger's order).
    pub const fn index(self) -> usize {
        match self {
            BoutKind::Normal => 0,
            BoutKind::Emergency => 1,
            BoutKind::Growth => 2,
            BoutKind::Provisioning => 3,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            BoutKind::Normal => "normal",
            BoutKind::Emergency => "emergency",
            BoutKind::Growth => "growth",
            BoutKind::Provisioning => "provisioning",
        }
    }
}

/// A feeding bout in progress ([`Animal::bout`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bout {
    /// The tick the eating latch went on.
    pub start_tick: u64,
    /// The strongest kind it has been so far ([`BoutKind`]'s order).
    pub kind: BoutKind,
}

/// The shelter of a pack's den, chosen at founding or after it becomes unusable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DenChoice {
    /// A covered face (solid within [`Pack::den_cover_m`] over it) within
    /// [`Pack::den_search_m`] of its range; darker sites beat brighter ones.
    Covered,
    /// A roof higher than `den_cover_m`; darkness and sky visibility choose the site.
    MostOverhead,
    /// Open ground: no reachable dry roofed site in the search range.
    FoundingPoint,
}

/// Where a gut seed came from (F3): a stand's fruit (its species, e.g. lanternberry) or a
/// latticevine face's beads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeedPlant {
    Stand(cubarium_voxel_flora::Species),
    Latticevine,
}

impl SeedPlant {
    /// `[stand fruit, latticevine fruit]` order, for the ledger's per-source lines.
    pub const fn source_index(self) -> usize {
        match self {
            SeedPlant::Stand(_) => 0,
            SeedPlant::Latticevine => 1,
        }
    }
}

/// One lot of gut seeds (F3): the seeds of one source plant from meals no further apart
/// than half the transit time, voided together at `due_tick`, which the latest meal in the
/// lot sets (so no meal's seeds leave sooner than the transit time after it).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GutSeedLot {
    /// `None` for an empty slot.
    pub plant: Option<SeedPlant>,
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
    /// Where the first meal in the lot was eaten: the stand's site, or the vine face's
    /// support below (for the dispersal census).
    pub source: Site,
    pub opened_tick: u64,
    pub due_tick: u64,
}

impl Default for GutSeedLot {
    fn default() -> GutSeedLot {
        GutSeedLot {
            plant: None,
            organic: 0.0,
            mineral: 0.0,
            energy: 0.0,
            source: Site { x: 0, y: 0, z: 0 },
            opened_tick: 0,
            due_tick: 0,
        }
    }
}

/// A body's gut seed lots: [`GutSeedLots::SLOTS`] fixed slots, at most half of them for
/// one plant, so an animal stays a small `Copy` value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct GutSeedLots {
    pub lots: [GutSeedLot; GutSeedLots::SLOTS],
}

impl GutSeedLots {
    pub const SLOTS: usize = 6;

    /// Everything the lots hold.
    pub fn total(&self) -> Taken {
        let mut t = Taken::default();
        for l in self.lots.iter().filter(|l| l.plant.is_some()) {
            t.organic += l.organic;
            t.mineral += l.mineral;
            t.energy += l.energy;
        }
        t
    }

    pub fn is_empty(&self) -> bool {
        self.lots.iter().all(|l| l.plant.is_none())
    }
}

/// One void of gut seeds (F3), for a census: what, from where, to where. Not world state;
/// [`Fauna::take_seed_voids`] drains them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeedVoid {
    pub tick: u64,
    pub animal: u64,
    pub plant: SeedPlant,
    pub organic: f64,
    pub source: Site,
    pub landed: Site,
    /// Whether the plant layer banked the seeds in the stand or vine seed bank;
    /// a rejected deposit goes to litter instead.
    pub banked: bool,
}

/// A rider's hold on its host (parasite hatchlings): the host's [`Animal::id`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub host: u64,
}

/// A rider lets go of `host` (parasite hatchlings §4, §5): it stands where the host
/// stands, a free juvenile from this tick, and its controller — made at hatching, never
/// consulted while it rode — starts from an empty interval and a rest.
pub(crate) fn release(rider: &mut Animal, host: &Animal) {
    rider.attached = None;
    rider.site = host.site;
    rider.pose = host.pose;
    rider.founder_state.held = controller::Actions::REST;
    rider.founder_state.feedback = IntervalFeedback::default();
}

/// **A rider's take**, organic units per second (LANTERNJAW-LIFE): its own body times
/// [`FaunaConfig::parasite_take_body_per_day`] per world day, so it takes more the bigger it
/// grows.
pub fn rider_take_per_s(config: &FaunaConfig, rider_body: f64) -> f64 {
    let day = config.life.ecological_day_s;
    if day > 0.0 {
        config.parasite_take_body_per_day * rider_body / day
    } else {
        0.0
    }
}

/// **Whether a host bears a rider** of `rider_body` (LANTERNJAW-LIFE): the rider's take
/// ([`FaunaConfig::parasite_take_body_per_day`] × its body) is no more than the host gives,
/// [`FaunaConfig::parasite_host_bear_per_day`] × the host's body, both per world day. A
/// rider its host no longer bears has outgrown it and drops off (and looks for a host that
/// does, [`FaunaConfig::parasite_switch`]); a hatchling no host in reach bears stays in
/// the egg.
/// This is an energy eligibility test: daily organic demand must fit daily organic supply.
pub fn host_bears(config: &FaunaConfig, rider_body: f64, host_body: f64) -> bool {
    config.parasite_take_body_per_day * rider_body <= config.parasite_host_bear_per_day * host_body
}

fn is_zero_ticks(n: &u64) -> bool {
    *n == 0
}

impl Animal {
    /// **VH-AGES: its age since birth**, ticks: its age on arrival and its time in this world
    /// (`arrival_age_ticks + age_ticks`). For a body born here, its `age_ticks`.
    pub fn age_since_birth_ticks(&self) -> u64 {
        self.arrival_age_ticks.saturating_add(self.age_ticks)
    }

    /// **VH-AGES: its whole drawn lifespan**, ticks since its birth: its age on arrival and the
    /// life it had left then (`arrival_age_ticks + lifespan_ticks`). 0: no lifespan.
    pub fn whole_lifespan_ticks(&self) -> u64 {
        if self.lifespan_ticks == 0 { 0 } else { self.arrival_age_ticks.saturating_add(self.lifespan_ticks) }
    }

    /// The feet's height over the standing surface of `site`, metres: zero on the ground,
    /// the climb's signed progress on a wall.
    pub fn wall_offset_m(&self) -> f64 {
        self.mobility.climb.map_or(0.0, |c| c.offset_m())
    }

    /// The layer this body's receptors read from and its body is drawn over: `site.y` on
    /// the ground, and on a wall the layer its feet have reached, to the nearest voxel. A
    /// flyer's (F1) is the layer under the cell its base is in, so its body is indexed and
    /// drawn at `y_m`.
    pub fn sense_layer(&self, voxel_m: f64) -> u32 {
        if matches!(
            self.mobility.mode,
            MobilityMode::Fly | MobilityMode::Perched | MobilityMode::Climb | MobilityMode::Glide
        ) && voxel_m > 0.0
            && self.pose.y_m.is_finite()
        {
            return ((self.pose.y_m / voxel_m + 1e-9).floor() - 1.0).max(0.0) as u32;
        }
        let offset = self.wall_offset_m();
        if offset == 0.0 || !(voxel_m > 0.0) {
            return self.site.y;
        }
        (f64::from(self.site.y) + offset / voxel_m).round().max(0.0) as u32
    }

    /// Organic matter in the animal: structure, reserve and fuel. What a corpse deposits —
    /// a gestation is always resolved before a body dies, so its escrow is back in the
    /// reserve by the time this is read for a corpse.
    pub fn organic(&self) -> f64 {
        self.body + self.reserve + self.fuel
    }

    /// Organic matter this body **holds**, the escrowed offspring included: what the
    /// layer's stored total counts, and what leaves with a body an
    /// [`Command::Remove`] or a collapsing floor takes out of the world.
    ///
    /// The escrow is not the parent's to spend — no rule reads it as reserve, and
    /// maintenance cannot touch it — but it is still in the parent until it is born,
    /// so a conservation check that ignored it would see matter vanish at the first
    /// instalment.
    pub fn stored_organic(&self) -> f64 {
        self.organic()
            + self.gut.organic
            + self.bowel.organic
            + self.reproduction.escrow.map_or(0.0, |e| e.organic)
            + self.gut_seeds.total().organic
            + self.stomach.organic()
            + self.colony.total().organic
            + self.nesting.nest_total().organic
    }

    /// Mineral in this body, its gut and the escrowed offspring's included.
    pub fn stored_mineral(&self) -> f64 {
        self.mineral
            + self.n_pool
            + self.gut.mineral
            + self.bowel.mineral
            + self.reproduction.escrow.map_or(0.0, |e| e.mineral)
            + self.gut_seeds.total().mineral
            + self.stomach.total().mineral
            + self.colony.total().mineral
            + self.nesting.nest_total().mineral
    }

    /// Energy in this body, its gut and the escrowed offspring's included.
    pub fn stored_energy(&self) -> f64 {
        self.energy
            + self.fuel_energy
            + self.gut.energy
            + self.bowel.energy
            + self.reproduction.escrow.map_or(0.0, |e| e.energy)
            + self.gut_seeds.total().energy
            + self.stomach.total().energy
            + self.colony.total().energy
            + self.nesting.nest_total().energy
    }
}

/// Where a body is in its own reproductive cycle ([`step`]'s step 7).
///
/// Three pieces of state, one per clause of the rule: how long the surplus has stood,
/// how long the body must wait after its last offspring, and the package it is
/// currently paying for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReproductionState {
    /// Ticks within the last hold the body has been **eligible** — structure at
    /// `birth_body` and a reserve at or above the offspring package plus `surplus_floor`
    /// ([`SurplusWindow::count_for`]). A body may begin once this reaches
    /// `surplus_share` of the hold and it is eligible now: a sustained surplus, which a
    /// short foraging trip does not reset.
    pub surplus_ticks: u64,
    /// The history `surplus_ticks` is read from.
    #[serde(default)]
    pub window: SurplusWindow,
    /// Whether the body was eligible on its last tick.
    #[serde(default)]
    pub eligible_now: bool,
    /// Ticks of refractory still owed after the last birth or laying. Nothing about
    /// eligibility advances while this is above zero.
    pub refractory_ticks: u64,
    /// The offspring package being filled, for a gestating body. `None` is a body that
    /// is not gestating; an egg-laying body never has one.
    pub escrow: Option<Escrow>,
    /// Organic matter this body has passed to its offspring, cumulative: each birth's
    /// whole package and each clutch it laid. What the brain reward counts as given, not
    /// lost (`design/handoffs/cotrain-stage0-2026-10-01.md` §1).
    #[serde(default)]
    pub given: f64,
    /// **Born in the world** (from a clutch, a gestation or the egg bank), not introduced
    /// or founded: the bodies whose first clutch counts as replacement.
    #[serde(default)]
    pub native: bool,
    /// Ticks before a body refused a nest site, or held by the body ceiling, tries to
    /// lay again ([`Reproduction::nest_retry_s`]).
    #[serde(default)]
    pub retry_ticks: u64,
    /// Ticks a body whose hold is met has waited for a **full clutch** since its last
    /// laying ([`Reproduction::clutch_hold_max_s`]): it lays at once when its reserve pays
    /// for its full clutch ([`Reproduction::full_clutch`] of its reserve cap), and lays what
    /// it can when this reaches the hold's maximum.
    #[serde(default)]
    pub clutch_wait_ticks: u64,
    /// **The brood**, organic units: the part of the reserve a mature body has earmarked
    /// for its next clutch ([`Reproduction::brood_share`]). A label inside the reserve, not
    /// a pool of its own: growth draws only on the reserve above it, hunger does not count
    /// it, a laying pays from it first, and wherever it is read it is at most the reserve
    /// ([`ReproductionState::brood_held`]).
    #[serde(default)]
    pub brood: f64,
    /// **This body's breeding season** (LIFE-HISTORY, [`Reproduction::litters_per_year`]):
    /// the year of its last conception and how many it has had in it. BONDS stage 1: a
    /// pair's conception counts on both partners' seasons, so a new mate brings no second
    /// litter that year.
    #[serde(default)]
    pub season: Season,
    /// **Its last litter's birth tick** (BONDS stage 1, a lineage with a pack table; it was the
    /// pack's): a carrier and its mate conceive no sooner than [`Pack::litter_interval_s`]
    /// after either's last litter. By name; a save without it reads none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_litter_tick: Option<u64>,
}

/// **A breeding season's count** (LIFE-HISTORY): the Cubarium year of the last conception and
/// the conceptions in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Season {
    pub year: i64,
    pub litters: u32,
}

impl Season {
    /// The conceptions already had in `year`.
    pub fn used_in(&self, year: i64) -> u32 {
        if self.year == year { self.litters } else { 0 }
    }

    /// Count one conception in `year`.
    pub fn count(&mut self, year: i64) {
        let used = self.used_in(year);
        *self = Season { year, litters: used + 1 };
    }
}

impl ReproductionState {
    /// The brood the reserve actually holds: [`ReproductionState::brood`], at most
    /// `reserve` and never negative.
    pub fn brood_held(&self, reserve: f64) -> f64 {
        self.brood.min(reserve).max(0.0)
    }
}

/// An offspring package the parent has already paid for and cannot spend.
///
/// The three currencies leave the parent's reserve in equal instalments over
/// `gestation_s` and sit here until the birth builds a body out of them. The escrow
/// pays no upkeep of its own and the parent's maintenance is unchanged: it is not a
/// second animal yet, and it is not the parent's reserve any more.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Escrow {
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
    /// Instalments paid so far. The birth is at `gestation_ticks`.
    pub ticks: u64,
    /// The young it carries (roster R3, a pack breeder's litter); 0 reads as one.
    #[serde(default)]
    pub young: u32,
    /// **The sire** (BONDS stage 1): the carrier's mate at conception and its pedigree then,
    /// so the young's pedigree holds even if the sire dies before the birth. `None` for a
    /// lineage with no social table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sire: Option<(u64, kin::Kin)>,
}

/// A clutch of eggs: a **stationary paid package in the world**, on the support face
/// the parent laid it on.
///
/// It is not an animal — it has no body, no controller, no pose and no upkeep — and it
/// is not a plant-layer pool either: the material is still the animal layer's, and the
/// layer's stored totals count it, until the eggs hatch into bodies or the site takes
/// them. Nothing eats a clutch yet; the record carries its site and its three
/// currencies so that a consumer can be added later without changing what an egg *is*.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clutch {
    /// The support face the eggs lie on.
    pub site: Site,
    /// Eggs still in the clutch. They hatch together.
    pub count: u32,
    /// The clutch's organic matter, all eggs together. One egg is `organic / count`.
    pub organic: f64,
    pub mineral: f64,
    pub energy: f64,
    /// The tick the clutch was laid; incubation is counted from it.
    pub laid_tick: u64,
    /// The lineage that laid it, which is the lineage its hatchlings carry and the
    /// factory their controllers come from.
    pub lineage: Founder,
    /// `Some` for a **dormant** egg (§2.13): a lanternjaw's clutch is laid or buried as
    /// one `Clutch` per egg, each with its own footfall threshold and viability; it
    /// hatches by [`egg_hatches`], not by incubation, pays [`PredationConfig::egg_upkeep_per_s`], and dies
    /// to the litter when its viability runs out.
    pub dormancy: Option<Dormancy>,
    /// **A shore egg's clocks** (SNAIL-LAND, [`EggSite::Shore`]): ticks in a row under
    /// standing water, and on ground drier than its lineage's `egg_dry_moisture`. 0 for
    /// every other clutch.
    #[serde(default)]
    pub wet_ticks: u32,
    #[serde(default)]
    pub dry_ticks: u32,
    /// **A clutch in the vines** (VINE-C, [`EggSite::Vine`]): the latticevine-covered wall
    /// face the eggs lie on; `site` is then the support face below them, where they would
    /// fall. `None` for a clutch on its support face.
    #[serde(default)]
    pub face: Option<cubarium_voxel_flora::Face>,
    /// **The layer's temperament** (TEMPERAMENT, [`crate::temperament`]): the scores of the
    /// body that laid it, which its hatchlings inherit; `None` for eggs placed or buried by
    /// hand (their hatchlings draw fresh).
    #[serde(default)]
    pub temperament: Option<Temperament>,
}

impl Clutch {
    /// What one egg holds: the clutch split `count` ways.
    pub fn egg(&self) -> Taken {
        let n = f64::from(self.count.max(1));
        Taken {
            organic: self.organic / n,
            mineral: self.mineral / n,
            energy: self.energy / n,
        }
    }
}

/// How a lineage puts its offspring into the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BirthMode {
    /// Live birth out of a gestation escrow: one offspring at a time, at the parent's
    /// pose, at term.
    Gestation,
    /// A clutch of eggs laid on the litter the parent lives in, hatching where they lie.
    Eggs,
}

/// A lineage's reproduction: **every number here is an untuned placeholder**
/// (`design/backlog.md` §1, `design/handoffs/voxel-reproduction-2026-09-21.md`), chosen
/// to encode "births after a sustained surplus, one at a time, with an interval" at the
/// scale the frozen physiology already sets. Nothing measured any of them and there was
/// no tuning loop.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reproduction {
    pub mode: BirthMode,
    /// Reserve a body must hold **above** the offspring package's price before it counts
    /// as being in surplus.
    pub surplus_floor: f64,
    /// The window a surplus is judged over, seconds: a body may begin once it has been in
    /// surplus for [`Reproduction::surplus_share`] of the last `surplus_hold_s` (and is in
    /// surplus now).
    pub surplus_hold_s: f64,
    /// Seconds a gestation takes, over which the escrow is filled in equal instalments.
    /// [`BirthMode::Eggs`] does not read it.
    pub gestation_s: f64,
    /// Young per live birth for a non-pack lineage (count; at most 1 means one).
    /// Pack lineages ignore this knob and use their pack litter rule; eggs ignore it.
    #[serde(default = "default_young_per_birth")]
    pub young_per_birth: u32,
    /// The share of an interrupted gestation's escrowed **organic matter** that is
    /// respired; the rest returns to the parent, and the mineral all returns, because
    /// respiration in this layer never takes mineral.
    pub gestation_loss_fraction: f64,
    /// Seconds of refractory after a birth or a laying, before a surplus can start
    /// accumulating again.
    pub birth_interval_s: f64,
    /// Eggs in one clutch. [`BirthMode::Gestation`] does not read it.
    pub clutch_size: u32,
    /// Organic matter in **one** egg, which must be at least the lineage's `body_min`:
    /// a hatchling is a `body_min` juvenile with what is left over as its reserve.
    pub egg_organic: f64,
    /// Seconds a clutch incubates before it hatches.
    pub incubation_s: f64,
    /// **Dormant eggs** (§2.13): each egg is buried as its own clutch on the face the
    /// parent stands on — soil or litter, no litter required — and waits for its
    /// hatching trigger instead of an incubation.
    pub dormant: bool,
    /// The share of the last `surplus_hold_s` a body must have spent in surplus: 0.8
    /// shipped, so a foraging trip of up to a fifth of the hold is not a reset. 1.0 is an
    /// unbroken hold.
    #[serde(default = "default_surplus_share")]
    pub surplus_share: f64,
    /// An egg-layer that lays in litter (not [`Reproduction::dormant`]) needs the litter on
    /// its face to exceed this, organic units: 0, "any litter at all".
    #[serde(default)]
    pub litter_min: f64,
    /// **The clutch from surplus** (the detritus web, §3.1C with Astra's correction): the
    /// most eggs one clutch can hold, count. **0 keeps the fixed clutch** of
    /// [`Reproduction::clutch_size`]. Above 0, an egg-layer is eligible on **one affordable
    /// egg** (`egg_organic + surplus_floor`), and at laying its clutch is what the reserve
    /// above the floor pays for, `floor((reserve − surplus_floor) / egg_organic)`, at most
    /// this ([`Reproduction::clutch_for`]); a clutch of none is not laid. Fecundity then
    /// follows condition and, through the reserve cap, body size.
    #[serde(default)]
    pub clutch_max: u32,
    /// **Nest sites** (§3.1D, a crowding brake on recruitment): the radius, metres, around
    /// the laying face within which an egg-layer counts its own lineage — living bodies of
    /// any age and the eggs still waiting to hatch. 0 turns the brake off.
    #[serde(default)]
    pub nest_radius_m: f64,
    /// The most of its own lineage (bodies and unhatched eggs, itself not counted) a body
    /// may lay among within [`Reproduction::nest_radius_m`], count: more refuses the
    /// clutch, which costs nothing, and the body tries again after
    /// [`Reproduction::nest_retry_s`]. Hatchlings stay counted while they grow up near the
    /// site, so the brake holds through recruitment, not just through incubation.
    #[serde(default)]
    pub nest_crowd_max: u32,
    /// Seconds a body refused a nest site (or held by the body ceiling compute guard)
    /// waits before it tries to lay again; its surplus keeps standing.
    #[serde(default = "default_nest_retry_s")]
    pub nest_retry_s: f64,
    /// **Walking off a crowded nest** (SHREDDER-NEST, Wrysk 2026-10-10: "a shredder that finds
    /// its spot crowded goes somewhere quieter to lay, the way insects spread out their egg
    /// sites"), a switch: a body the nest-site brake refuses, ready on every other gate,
    /// takes the nearest face within [`Reproduction::nest_seek_m`] that is not crowded and
    /// holds its lineage's egg-site rule as a goal, walks there and lays if it is still
    /// uncrowded, instead of waiting out [`Reproduction::nest_retry_s`] in the crowd. With no
    /// such face, or after [`Reproduction::nest_seek_give_up_s`], it drops the goal and waits
    /// out its retry. **false** (the default): refused, it stays put. Never for a vine nester
    /// (its own nest reflex looks) or a shore layer (its trip ashore already passes over a
    /// crowded nest).
    #[serde(default)]
    pub nest_seek: bool,
    /// How far, metres, a body walking off a crowded nest looks for a free egg face (level
    /// distance, faces within one step of its own height).
    #[serde(default = "default_nest_seek_m")]
    pub nest_seek_m: f64,
    /// Seconds a body walking off a crowded nest — or a vine nester flying to a nest face
    /// (STILL-REST-3) — keeps its goal before giving up (its way blocked, or the face never
    /// reached); it then waits out its retry.
    #[serde(default = "default_nest_seek_give_up_s")]
    pub nest_seek_give_up_s: f64,
    /// Seconds a nest goal a vine nester's flight gave up (STILL-REST-4: the vine face, or
    /// the crown it laid larvae on, it flew at for [`Reproduction::nest_seek_give_up_s`]
    /// without laying) stays given up: its nest search passes it over for the next fitting
    /// one, or none, as a walk given up for pressing is passed over
    /// (`teachers.press_shun_s`). Longer than its retry, or the same face is taken again.
    #[serde(default = "default_nest_shun_s")]
    pub nest_shun_s: f64,
    /// **A full clutch first** (the capgnawer package, 2026-10-05), seconds: with a clutch
    /// from surplus ([`Reproduction::clutch_max`] above 0), a body whose hold is met waits
    /// up to this long for its reserve to pay for its **full clutch** and lays it the tick
    /// it does; at the end of the wait it lays what the reserve pays for. So a fed body lays
    /// a full clutch and a hungry one a small one, and the clutch follows food rather than
    /// the moment one egg became affordable. 0 lays at once (the clutch is whatever one
    /// affordable egg's hold left). The full clutch is `clutch_max` eggs or what the body's
    /// own reserve cap can pay for, the fewer ([`Reproduction::full_clutch`], D1b): a small
    /// layer whose cap holds one egg does not wait out the hold for three it can never
    /// carry.
    #[serde(default)]
    pub clutch_hold_max_s: f64,
    /// **Fungal egg sites** ([`crate::EggSite::Fungus`]): an egg goes on a face within this
    /// many metres (around the ring and across, one row up or down) of a fungus holding
    /// cap tissue, so recruitment sits where the food is. 0: the fungus's own face only.
    #[serde(default)]
    pub egg_fungus_radius_m: f64,
    /// **The brood** (package D1b, the κ-rule of dynamic energy budgets): the share of a
    /// **mature** egg-layer's net income — assimilation less the respiration its reserve pays
    /// — earmarked for its next clutch, `1 − κ`. A body at or past `birth_body` puts this
    /// share into its brood ([`ReproductionState::brood`]) until the brood holds
    /// [`Reproduction::brood_target`], and builds structure only out of the reserve above
    /// the brood; the rest of its income grows it. So a growing adult saves for eggs
    /// instead of building every surplus into structure (which otherwise drains the reserve
    /// to a few per cent of its cap and puts off the first clutch until `body_max`). The
    /// brood also does not sate: hunger counts only the reserve above it. 0 turns it off.
    #[serde(default)]
    pub brood_share: f64,
    /// **Breeding seasons** (LIFE-HISTORY, Wrysk 2026-10-06 & 2026-12-02): at most this many
    /// conceptions — a gestation opened, or a clutch laid — per biological year
    /// ([`cubarium_voxel::weather::Climate::year`]), each inside either the post-dry-season
    /// window ([`Reproduction::breeding_after_dry_days`], when `> 0` and dry seasons are on)
    /// or the biological-year window [`Reproduction::breeding_phase`] +
    /// [`Reproduction::breeding_window`]. A pack lineage counts them per pack (the pack breeds,
    /// whoever its breeder is). **0: no season** — the lineage breeds without season gating;
    /// so does a seasonal lineage in a world with no biological year.
    #[serde(default)]
    pub litters_per_year: u32,
    /// The biological-year phase, `[0, 1)`, at which the calendar breeding window opens
    /// (also the fallback window when `breeding_after_dry_days > 0` in a world with dry
    /// seasons disabled).
    #[serde(default)]
    pub breeding_phase: f64,
    /// The calendar breeding window's width, a share of the biological year (wrapping past its
    /// end; 1 or more is the whole year).
    #[serde(default)]
    pub breeding_window: f64,
    /// **Post-dry-season breeding window** (ECO-C4a, Wrysk 2026-12-02: "one litter a pack a
    /// year at most, conceived after a dry season ends"), in world days (`DayClock::day_s`).
    /// When `> 0` and the world's Core dry season is active, conception opens for this many
    /// world days immediately after each dry season ends (staying closed before the first dry
    /// season and during drought), still capped at [`Reproduction::litters_per_year`] per
    /// biological year. **0: off** (use the biological-year calendar window). When dry seasons
    /// are disabled on the world, falls back to `breeding_phase` + `breeding_window`.
    #[serde(default)]
    pub breeding_after_dry_days: f64,
    /// **Pregnancy upkeep**: a gestating body's basal upkeep is multiplied by this while its
    /// escrow is open. 1 is no raise.
    #[serde(default = "default_gestation_upkeep_factor")]
    pub gestation_upkeep_factor: f64,
    /// **Switch: it breeds by the animal rule** (COLONIST-BODY). On for every lineage but the
    /// colonist, whose colony's people are the colony layer's (later): off, no body of the
    /// lineage is ever eligible to conceive or lay (its surplus counter stays at zero).
    /// A switch, so no registry row.
    #[serde(default = "yes_breeds")]
    pub breeds: bool,
}

fn default_gestation_upkeep_factor() -> f64 {
    1.0
}

fn yes_breeds() -> bool {
    true
}

fn default_young_per_birth() -> u32 {
    1
}

fn default_surplus_share() -> f64 {
    SURPLUS_SHARE
}

fn default_nest_retry_s() -> f64 {
    NEST_RETRY_S
}

/// The default [`Reproduction::nest_seek_m`]: three of the shipped 1 m nest radii, room to
/// clear a crowd and its rim. Plausible, untuned.
fn default_nest_seek_m() -> f64 {
    3.0
}

/// The default [`Reproduction::nest_seek_give_up_s`]: the retry's minute, so a walk that
/// fails costs no more time than one refusal. Plausible, untuned.
fn default_nest_seek_give_up_s() -> f64 {
    NEST_RETRY_S
}

/// The default [`Reproduction::nest_shun_s`]: ten retries, so a face the body could not
/// reach is passed over for the rest of its laying season's tries nearby, yet tried again
/// within a world hour or so. Plausible, untuned.
fn default_nest_shun_s() -> f64 {
    10.0 * NEST_RETRY_S
}

/// The shipped [`Reproduction::nest_retry_s`]: a minute, long beside a step and short
/// beside the hold.
pub const NEST_RETRY_S: f64 = 60.0;

/// The shipped [`Reproduction::surplus_share`].
pub const SURPLUS_SHARE: f64 = 0.8;

/// How many buckets a [`SurplusWindow`] keeps (serde's fixed arrays stop at 32).
pub const SURPLUS_BUCKETS: usize = 30;

/// **Where a body's surplus has been over the last hold**: a ring of
/// [`SURPLUS_BUCKETS`] buckets of `ceil(hold / 30)` ticks, each the number of ticks in it
/// the body was in surplus, and the bucket being filled. Exact per tick for a hold of up
/// to 30 ticks; otherwise the window reads the last `ceil(hold / bucket)` buckets
/// including the current one, within one bucket (1/30 of the hold) of the true last hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SurplusWindow {
    buckets: [u32; SURPLUS_BUCKETS],
    /// Completed buckets so far, up to [`SURPLUS_BUCKETS`].
    filled: u32,
    /// The next bucket to complete, and what the current one holds.
    pos: u32,
    cur_eligible: u32,
    cur_ticks: u32,
}

impl SurplusWindow {
    fn bucket_ticks(hold: u64) -> u64 {
        hold.div_ceil(SURPLUS_BUCKETS as u64).max(1)
    }

    fn span_buckets(hold: u64) -> usize {
        (hold.div_ceil(SurplusWindow::bucket_ticks(hold)) as usize).clamp(1, SURPLUS_BUCKETS)
    }

    /// One tick of the body's life: in surplus or not.
    pub fn tick(&mut self, eligible: bool, hold: u64) {
        self.cur_ticks += 1;
        if eligible {
            self.cur_eligible += 1;
        }
        if u64::from(self.cur_ticks) >= SurplusWindow::bucket_ticks(hold) {
            self.buckets[self.pos as usize] = self.cur_eligible;
            self.pos = (self.pos + 1) % SURPLUS_BUCKETS as u32;
            self.filled = (self.filled + 1).min(SURPLUS_BUCKETS as u32);
            self.cur_ticks = 0;
            self.cur_eligible = 0;
        }
    }

    /// Ticks in surplus within the last hold (the current bucket and the completed ones
    /// before it).
    pub fn count_for(&self, hold: u64) -> u64 {
        let span = SurplusWindow::span_buckets(hold);
        // A partly filled current bucket counts as one of the span.
        let completed = if self.cur_ticks > 0 { span - 1 } else { span };
        let n = completed.min(self.filled as usize);
        let mut sum = u64::from(self.cur_eligible);
        for k in 1..=n {
            let i = (self.pos as usize + SURPLUS_BUCKETS - k) % SURPLUS_BUCKETS;
            sum += u64::from(self.buckets[i]);
        }
        sum
    }

    /// [`SurplusWindow::count_for`] over a full 30-bucket window.
    pub fn count(&self) -> u64 {
        self.count_for(u64::MAX / 2)
    }

    /// Whether a body in surplus now (`eligible`) has been in surplus for `share` of the
    /// last `hold` ticks.
    pub fn met(&self, eligible: bool, hold: u64, share: f64) -> bool {
        eligible && self.count_for(hold) as f64 >= (share * hold as f64).ceil()
    }

    /// Forget the history (a birth, a laying, a refractory tick).
    pub fn reset(&mut self) {
        *self = SurplusWindow::default();
    }
}

impl Reproduction {
    /// The frondgrazer's gestation placeholders, and the table a body with **no**
    /// lineage runs.
    ///
    /// Against the frondgrazer's frozen physiology (`birth_cost` 0.01, a reserve
    /// ceiling of 0.025 at `body_max`): eligibility at 0.015 is 60 % of a full reserve,
    /// so it is a real surplus and not a full tank; the escrow fills at
    /// `0.01 / 180 s` = 5.6e-5 /s against a basal upkeep of 5e-5 /s at `body_max`, so
    /// gestating roughly doubles what the parent is paying out.
    ///
    /// **On plant time**: `surplus_hold_s` 900 and
    /// `birth_interval_s` 1,800 put hold + gestation + interval = 2,880 s (48 min)
    /// between one parent's offspring — the brief's "at least ~30 min apart" — and, with
    /// `growth_max_per_s`, a newborn's first birth an hour after its own. A founder that
    /// arrives full gives birth at ~18 min and not again before ~66 min, so a meadow of
    /// founders is at most doubled by the hour.
    pub const LIVE_BIRTH_PLACEHOLDER: Reproduction = Reproduction {
        mode: BirthMode::Gestation,
        surplus_floor: 0.10 * 0.25 * 0.05,
        surplus_hold_s: 900.0,
        gestation_s: 180.0,
        young_per_birth: 1,
        gestation_loss_fraction: 0.25,
        birth_interval_s: 1800.0,
        clutch_size: 0,
        egg_organic: 0.0,
        incubation_s: 0.0,
        dormant: false,
        surplus_share: SURPLUS_SHARE,
        litter_min: 0.0,
        clutch_max: 0,
        nest_radius_m: 0.0,
        nest_crowd_max: 0,
        nest_retry_s: NEST_RETRY_S,
        nest_seek: false,
        nest_seek_m: 3.0,
        nest_seek_give_up_s: NEST_RETRY_S,
        nest_shun_s: 10.0 * NEST_RETRY_S,
        clutch_hold_max_s: 0.0,
        egg_fungus_radius_m: 0.0,
        brood_share: 0.0,
        litters_per_year: 0,
        breeding_phase: 0.0,
        breeding_window: 0.0,
        breeding_after_dry_days: 0.0,
        gestation_upkeep_factor: 1.0,
        breeds: true,
    };

    /// The littershredder's egg placeholders.
    ///
    /// `clutch_size` is **1** and that is a consequence, not a preference: the blind
    /// founder's frozen physiology puts `body_min` at 0.003125 and caps its reserve at
    /// `reserve_cap · body_max` = 0.00625, so a viable egg costs at least a body_min
    /// plus something to hatch with and two of them cannot be paid for out of one
    /// reserve at all. Raising it needs the blind body's reserve ceiling or its
    /// `body_min` revisited, which is a physiology decision and not this round's
    /// (`design/backlog.md` §1). The rule itself is written for any count.
    ///
    /// **On plant time**:
    /// `surplus_hold_s` 900 and `birth_interval_s` 1,800 put 2,700 s (45 min) between one
    /// parent's clutches, and with the shredder's `growth_max_per_s` a hatchling lays its
    /// first clutch no sooner than an hour after it hatched. A founder that arrives full
    /// lays at ~15 min (hatching at ~20) and not again before ~60 min.
    pub const EGGS_PLACEHOLDER: Reproduction = Reproduction {
        mode: BirthMode::Eggs,
        surplus_floor: 0.000_625,
        surplus_hold_s: 900.0,
        gestation_s: 0.0,
        young_per_birth: 1,
        gestation_loss_fraction: 0.25,
        birth_interval_s: 1800.0,
        clutch_size: 1,
        egg_organic: 0.004,
        incubation_s: 300.0,
        dormant: false,
        surplus_share: SURPLUS_SHARE,
        litter_min: 0.0,
        clutch_max: 0,
        nest_radius_m: 0.0,
        nest_crowd_max: 0,
        nest_retry_s: NEST_RETRY_S,
        nest_seek: false,
        nest_seek_m: 3.0,
        nest_seek_give_up_s: NEST_RETRY_S,
        nest_shun_s: 10.0 * NEST_RETRY_S,
        clutch_hold_max_s: 0.0,
        egg_fungus_radius_m: 0.0,
        brood_share: 0.0,
        litters_per_year: 0,
        breeding_phase: 0.0,
        breeding_window: 0.0,
        breeding_after_dry_days: 0.0,
        gestation_upkeep_factor: 1.0,
        breeds: true,
    };

    /// Dormant eggs (Wrysk 2026-10-10: "as bugs, they should probably have a
    /// many-offspring-low-survival strategy"). At the shipped mass each egg costs 0.125, enough
    /// for 0.105 structure and up to 0.020 yolk. Laying draws only from surplus.
    /// Six world days between cases, at the low end of mantis inter-case intervals.
    /// Recovery starts on laying; first reproduction still depends on growth and food.
    pub const DORMANT_EGGS_PLACEHOLDER: Reproduction = Reproduction {
        mode: BirthMode::Eggs,
        surplus_floor: 0.002,
        surplus_hold_s: 900.0,
        gestation_s: 0.0,
        young_per_birth: 1,
        gestation_loss_fraction: 0.25,
        birth_interval_s: 43200.0,
        clutch_size: 3,
        egg_organic: 0.125 / 60.0,
        incubation_s: 0.0,
        dormant: true,
        surplus_share: SURPLUS_SHARE,
        litter_min: 0.0,
        clutch_max: 7,
        nest_radius_m: 0.0,
        nest_crowd_max: 0,
        nest_retry_s: NEST_RETRY_S,
        nest_seek: false,
        nest_seek_m: 3.0,
        nest_seek_give_up_s: NEST_RETRY_S,
        nest_shun_s: 10.0 * NEST_RETRY_S,
        clutch_hold_max_s: 1800.0,
        egg_fungus_radius_m: 0.0,
        brood_share: 0.5,
        litters_per_year: 0,
        breeding_phase: 0.0,
        breeding_window: 0.0,
        breeding_after_dry_days: 0.0,
        gestation_upkeep_factor: 1.0,
        breeds: true,
    };

    /// What the **smallest** offspring package costs the parent's reserve, the price
    /// eligibility asks for: a gestation's `birth_cost`, a fixed clutch, or — with a clutch
    /// from surplus ([`Reproduction::clutch_max`] above 0) — one egg.
    pub fn package_cost(&self, sc: &SpeciesConfig) -> f64 {
        match self.mode {
            BirthMode::Gestation => sc.birth_cost,
            BirthMode::Eggs if self.clutch_max > 0 => self.egg_organic,
            BirthMode::Eggs => f64::from(self.clutch_size) * self.egg_organic,
        }
    }

    /// **The eggs a clutch holds** for a parent with `reserve`: the fixed
    /// [`Reproduction::clutch_size`], or with a clutch from surplus the eggs the reserve
    /// above the floor pays for, `floor((reserve − surplus_floor) / egg_organic)`, between
    /// 0 (not one affordable) and [`Reproduction::clutch_max`].
    pub fn clutch_for(&self, reserve: f64) -> u32 {
        if self.clutch_max == 0 {
            return self.clutch_size;
        }
        if !(self.egg_organic > 0.0) || !(reserve.is_finite()) {
            return 0;
        }
        let paid = ((reserve - self.surplus_floor) / self.egg_organic).floor();
        if !(paid >= 1.0) {
            return 0;
        }
        (paid.min(f64::from(self.clutch_max))) as u32
    }

    /// **The full clutch a reserve of `cap` can pay for**: the fixed clutch if `cap` holds it
    /// and its floor (else 0), or with a clutch from surplus [`Reproduction::clutch_for`]
    /// of `cap` (at most `clutch_max`). With `cap` the body's reserve cap, the most this
    /// body could ever lay at once: what a full-clutch wait waits for and what its brood
    /// saves for.
    pub fn full_clutch(&self, cap: f64) -> u32 {
        if self.clutch_max == 0 {
            let fits = f64::from(self.clutch_size) * self.egg_organic + self.surplus_floor <= cap;
            return if fits { self.clutch_size } else { 0 };
        }
        self.clutch_for(cap)
    }

    /// **What the brood saves for** at structure `body`: the full clutch its reserve cap
    /// can pay for ([`Reproduction::full_clutch`]) plus the floor, organic units; 0 with no
    /// brood share, for a live-bearer, or when the cap pays for no egg.
    pub fn brood_target(&self, sc: &SpeciesConfig, body: f64) -> f64 {
        if !(self.brood_share > 0.0) || self.mode != BirthMode::Eggs {
            return 0.0;
        }
        let n = self.full_clutch(sc.reserve_of(body));
        if n == 0 {
            return 0.0;
        }
        f64::from(n) * self.egg_organic + self.surplus_floor
    }

    /// Ticks a body waits for a full clutch ([`Reproduction::clutch_hold_max_s`]); 0 lays
    /// at once.
    pub fn clutch_hold_max_ticks(&self) -> u64 {
        if self.clutch_hold_max_s > 0.0 {
            cubarium_voxel::ticks_at_least_one(self.clutch_hold_max_s)
        } else {
            0
        }
    }

    /// Ticks a refused laying waits ([`Reproduction::nest_retry_s`]).
    pub fn retry_ticks(&self) -> u64 {
        cubarium_voxel::ticks_at_least_one(self.nest_retry_s)
    }

    /// [`Reproduction::nest_seek_give_up_s`] in ticks, at least one.
    pub fn nest_seek_give_up_ticks(&self) -> u64 {
        cubarium_voxel::ticks_at_least_one(self.nest_seek_give_up_s)
    }

    /// [`Reproduction::nest_shun_s`] in ticks: 0 for none (not finite or not positive).
    pub fn nest_shun_ticks(&self) -> u64 {
        if self.nest_shun_s.is_finite() && self.nest_shun_s > 0.0 { cubarium_voxel::ticks_at_least_one(self.nest_shun_s) } else { 0 }
    }

    /// The reserve a body has to hold to be in surplus: the package plus the floor.
    pub fn surplus_reserve(&self, sc: &SpeciesConfig) -> f64 {
        self.package_cost(sc) + self.surplus_floor
    }


    pub fn hold_ticks(&self) -> u64 {
        cubarium_voxel::ticks_at_least_one(self.surplus_hold_s)
    }

    /// The ticks in surplus within the last hold that let a body begin:
    /// `ceil(surplus_share × hold)`.
    pub fn hold_required(&self) -> u64 {
        (self.surplus_share.clamp(0.0, 1.0) * self.hold_ticks() as f64).ceil() as u64
    }

    /// Whether a body's surplus has stood long enough to begin: eligible now, and in
    /// surplus for [`Reproduction::surplus_share`] of the last hold.
    pub fn hold_met(&self, state: &ReproductionState) -> bool {
        state.eligible_now && state.surplus_ticks >= self.hold_required()
    }

    pub fn gestation_ticks(&self) -> u64 {
        cubarium_voxel::ticks_at_least_one(self.gestation_s)
    }

    pub fn interval_ticks(&self) -> u64 {
        cubarium_voxel::ticks_at_least_one(self.birth_interval_s)
    }

    pub fn incubation_ticks(&self) -> u64 {
        cubarium_voxel::ticks_at_least_one(self.incubation_s)
    }

    /// **The breeding season's gate** (LIFE-HISTORY): whether a conception may happen at
    /// `year` with `season` counted so far — always, for a lineage with no season
    /// (`litters_per_year` 0) or in a world with no year; else only inside the window and
    /// while the year's conceptions are under `litters_per_year`.
    /// Whether this lineage's breeding season allows a conception at `(year, dry)` given its
    /// `season` counter.
    pub fn season_allows_in(
        &self,
        year: Option<cubarium_voxel::weather::Year>,
        dry: cubarium_voxel::weather::DrySeasonClock,
        season: Season,
    ) -> bool {
        if self.litters_per_year == 0 {
            return true;
        }
        let Some(y) = year else {
            return true;
        };
        if season.used_in(y.number) >= self.litters_per_year {
            return false;
        }
        if self.breeding_after_dry_days > 0.0 {
            match dry {
                cubarium_voxel::weather::DrySeasonClock::Off => {
                    y.in_window(self.breeding_phase, self.breeding_window)
                }
                cubarium_voxel::weather::DrySeasonClock::BeforeFirst => false,
                cubarium_voxel::weather::DrySeasonClock::Cycle(c) => {
                    !c.in_dry && (c.offset_days - c.dry_days) < self.breeding_after_dry_days
                }
            }
        } else {
            y.in_window(self.breeding_phase, self.breeding_window)
        }
    }

    pub fn season_allows(&self, year: Option<cubarium_voxel::weather::Year>, season: Season) -> bool {
        self.season_allows_in(year, cubarium_voxel::weather::DrySeasonClock::Off, season)
    }
}

/// A phase-one founder's held actions and prior-interval feedback. The heuristic bodies
/// carry it all-default and never read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FounderState {
    /// Combat reads the equipped colony tool. The item itself belongs to the colony carry.
    #[serde(default)]
    pub spear_equipped: bool,
    /// The actions held from the last due controller sampling, already through the
    /// shared adapter — bounded and deadbanded. Rest until the first sampling: an
    /// unsampled founder holds no action.
    pub held: Actions,
    /// What the last completed interval actually did, consumed and zeroed once at the
    /// next sampling. The `Self` channels are built from this; it never carries a
    /// prediction of success.
    pub feedback: IntervalFeedback,
    /// The held **lure** effort, a carnivore's fourth action (predation §2.2): lit while
    /// above zero, costing its `lure_power`. Zero for every other lineage.
    pub lure: f64,
    /// The held **lift** effort, a flyer's fourth action (F1, §3.3), in `[-1, 1]`. Zero for
    /// every walker.
    #[serde(default)]
    pub lift: f64,
    /// **Stamina spent** (GAIT, [`crate::Sprint`]): 0 rested, 1 spent. A sprint spends it at
    /// `1 / endurance_s` a second at top speed, and time off the sprint rests it at
    /// `1 / recovery_s`.
    #[serde(default)]
    pub sprint_spent: f64,
    /// Sprinted out: no sprint until rested to the sprint's `resume_fraction`.
    #[serde(default)]
    pub winded: bool,
    /// **Its cover's saving** (WALL-MATERIALS comfort): the share of its sleep upkeep the
    /// shelter it lies in saves while it sleeps, set by the colony's boundary (a complete
    /// shelter's wall material's `sleep_saving`), 0 in the open. Only a colonist's is ever set.
    #[serde(default)]
    pub sleep_cover: f64,
}

/// What one controller interval actually did, from the body's own ledger events and
/// resolved motion — the prior-interval feedback the observation's `Self` channels are
/// built from, and zeroed once when it is consumed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IntervalFeedback {
    /// Organic matter assimilated into reserve and fuel over the interval.
    pub intake: f64,
    /// Internal tissue lost over the interval: the share of upkeep and motor
    /// respiration that came out of the body itself once the reserve was empty.
    pub structural_loss: f64,
    /// Requested equivalent displacement over the interval, `|v| + r·|yaw rate|`
    /// summed over the ticks it was held. A wall-constrained attempt is attempted in
    /// full.
    pub attempted_equivalent: f64,
    /// Delivered equivalent displacement over the interval: what the sweep actually
    /// covered plus the turn the body actually made.
    pub delivered_equivalent: f64,
    /// Metres actually covered along the heading over the interval.
    pub delivered_forward: f64,
    /// Radians actually turned over the interval, signed.
    pub delivered_turn: f64,
    /// Organic matter the interval's paid motion respired, fuel, reserve and body together —
    /// the per-interval motor-respiration counter, alongside the ledger's cumulative
    /// `respired_motor_out`. Zero for a resting interval.
    pub motor_respiration: f64,
}

/// One species' numbers. **Every one of them is an untuned placeholder**; see
/// [`SpeciesConfig::frondgrazer`] and `design/backlog.md` §1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpeciesConfig {
    /// Organic matter respired per unit of body per second, standing still. Paid from the
    /// fuel, then reserve, then body.
    pub maintenance_per_s: f64,
    /// **`K`, the stock at which a bite is half of what the mouth asked for** (package G,
    /// decision 2): a bite from food holding `E` at the mouth — a plant's edible foliage
    /// in the mouth band, or a detritus pool's stock — is `want · E / (E + K)`. A stripped
    /// plant gives crumbs, so moving on pays.
    pub bite_half_stock: f64,
    /// Mineral per unit of tissue built — the density of what it builds, and therefore the
    /// **budget** its growth fits inside: a bite can build at most `mineral / n_tissue` of
    /// tissue, whatever its food's yield would otherwise have assimilated, and the
    /// unfunded absorbed organic matter fills fuel, whose overflow is respired. Mineral a bite
    /// carries in excess of what was built is excreted as a litter deposit.
    ///
    /// There is **no mineral reserve**: [`Animal::mineral`] is an inventory of the tissue's
    /// own content and growth never draws on it, so a mineral-free bite builds nothing
    /// however much mineral the animal is carrying. At the placeholders the budget binds
    /// on every bite — a plant's foliage holds 0.02 against this 0.05 — so a frondgrazer
    /// turns 40 % of what it eats into tissue and not the 50 % its yield names.
    pub n_tissue: f64,
    /// Structure it grows to and no further.
    pub body_max: f64,
    /// **The fastest structure can grow**, organic matter per second (package G,
    /// decision 4). Intake goes to the reserve; each tick the reserve pays for
    /// `growth_max_per_s · DT` of new structure at a full reserve, until `body_max`.
    /// Below full, its rate scales with the fraction above `growth_reserve_floor`.
    pub growth_max_per_s: f64,
    /// Fraction of reserve capacity a **young** body holds back from structural growth
    /// (dimensionless, 0..=1; YOUNG-GROWTH, 2026-10-27: juveniles keep a buffer). Below
    /// `birth_body` (and `body_max`, [`SpeciesConfig::holds_growth_floor`]) growth scales
    /// from zero at this floor to full speed at a full reserve, and 1 stops it; a body at
    /// or over `birth_body` that is under `body_max` (an adult that shrank) grows from
    /// any reserve, at the rate its fullness gives. Brood and this buffer overlap rather
    /// than adding.
    #[serde(default = "default_growth_reserve_floor")]
    pub growth_reserve_floor: f64,
    /// Structure below which it is dead. Also a newborn's body.
    pub body_min: f64,
    /// Structure at which it can pay for a birth.
    pub birth_body: f64,
    /// Organic matter a birth costs its parent, all of it out of the reserve. At least
    /// `body_min`, because that is the newborn's body; the remainder is the newborn's
    /// reserve.
    pub birth_cost: f64,
    /// The ceiling on **new intake** into the reserve, per unit of body: assimilated
    /// matter stops going to the reserve at `reserve_cap · body` and is respired instead
    /// ([`step`]'s assimilation). It is deliberately **not** a universal storage bound.
    ///
    /// **The one exception, named.** A paid birth endowment may sit above it. A newborn is
    /// `body_min` of body and `birth_cost − body_min` of reserve, which at the
    /// placeholders is `0.005` against a cap of `reserve_cap · body_min` = `0.0025`: the
    /// parcel is what the parent actually paid for out of its own reserve, so clamping it
    /// would either destroy organic matter or need a conserving birth allocation, which is
    /// a life-history decision and not a repair. While a reserve is above the ceiling no
    /// intake raises it — `room` is zero and the surplus is respired — and maintenance
    /// spends it exactly as it spends any other reserve, so the excess is transient and
    /// never grows.
    pub reserve_cap: f64,
    /// Nitrogen-free fuel capacity as a fraction of body (org-units/org-unit).
    /// Birds carry fat loads of roughly 10–40% of lean mass; this relative cap needs
    /// no mass scaling. Absorbed food beyond it is respired as digestion heat.
    #[serde(default = "default_fuel_cap")]
    pub fuel_cap: f64,
    /// **The absorbed-N pool's half-life** (N-POOL), seconds: [`Animal::n_pool`] not built
    /// into tissue decays at this half-life and leaves through the gut as dung (deaminated,
    /// its N out as urea). Absorbed amino acids not built into protein are oxidised within
    /// a few hours of a meal (post-meal ureagenesis is back to baseline in roughly 3-6 h;
    /// labile protein turns over on the scale of hours, Swick & Benevenga 1977, J Dairy Sci
    /// 60:505; Waterlow 2006, *Protein Turnover*): about 3 h, on the animals' physiological
    /// clock, whose day is `life.ecological_day_s` (7200 s) and not 86 400 s, so 3 h / 12 =
    /// 900 s.
    #[serde(default = "default_n_pool_half_life_s")]
    pub n_pool_half_life_s: f64,
    /// **The absorbed-N pool's ceiling** (N-POOL), as the tissue it would fund per unit of
    /// body: the pool holds at most `n_pool_cap · n_tissue · body` of mineral, and absorbed N
    /// over it goes to the gut. The free amino-acid pool is about 1 % of body protein and
    /// labile protein reserves a few per cent more (Waterlow 2006; Swick & Benevenga 1977):
    /// 0.05.
    #[serde(default = "default_n_pool_cap")]
    pub n_pool_cap: f64,
    /// The depth of standing water on its own face that kills it.
    pub drown_depth_m: f64,
    /// Energy per unit of organic matter an **introduced** animal arrives with. Used for
    /// nothing else: every other unit of energy in this layer came in with a bite at the
    /// food's own density, and a newborn takes its parent's pro rata.
    pub energy_density: f64,
    /// How a body of this kind puts offspring into the world: the gestation escrow or a
    /// clutch of eggs, with the thresholds and intervals both rules run on
    /// ([`Reproduction`], `design/handoffs/voxel-reproduction-2026-09-21.md`).
    ///
    /// It rides here, inside the founder's own physiology and inside the placeholder
    /// species', because [`effective_config`] is already the one lookup every rule uses
    /// to ask what numbers a body runs on, and reproduction is not a different kind of
    /// question. A body with no lineage therefore reproduces by its species' table, and
    /// the browser founder — which *is* the frondgrazer — shares that table with it.
    pub reproduction: Reproduction,
    /// **Median lifespan**, seconds of simulated time: every body of this kind draws its
    /// own lifespan around it at birth ([`draw_lifespan_ticks`]) and departs
    /// [`Departure::Aged`] when its age reaches it. Zero is no lifespan.
    ///
    /// Four simulated hours for both current lineages
    /// (`design/handoffs/voxel-lifespan-defence-2026-09-25.md`): long against a shredder
    /// hatchling's hour to its first clutch and a browser's first birth, short against the
    /// 6 h a census runs, so a world turns over within one run.
    #[serde(default)]
    pub lifespan_median_s: f64,
}

pub(crate) fn default_growth_reserve_floor() -> f64 {
    0.5
}

pub(crate) fn default_fuel_cap() -> f64 {
    0.2
}

pub(crate) fn default_n_pool_half_life_s() -> f64 {
    900.0
}

pub(crate) fn default_n_pool_cap() -> f64 {
    0.05
}

impl SpeciesConfig {
    /// The paid ground browser of the biosphere's grazed meadow
    /// (`design/theoretical-biosphere-2026-09-16.md` §5, branch 1): a small body that
    /// eats low foliage it can stand under, walks to the next patch when its own is bare,
    /// cannot climb a step taller than itself, wades a film and drowns in a pool.
    ///
    /// **Every number is a placeholder and nothing measured any of them.** They are
    /// chosen to encode that sentence at the scale of the small plant presets: a
    /// springturf founder carries `α · W` = 0.06 of foliage, so a body of 0.05 and a
    /// mouth of 0.002 /s put one animal and one turf in the same order of magnitude.
    pub fn frondgrazer() -> SpeciesConfig {
        SpeciesConfig {
            maintenance_per_s: 0.001,
            // A turf grazed nearly to its floor: 0.005 is 6 % of a full-grown springturf's
            // edible foliage (0.7 · 2 · 0.06 = 0.084), so any plant worth the name gives
            // ~90 % of a bite and only one stripped to within crumbs of its refuge gives
            // half. Measured on the default preset, seed 2: 4 of 8 founders alive at
            // 60 min at K = 0.02, 6 at 0.005, with offtake under 10 % either way.
            bite_half_stock: 0.0004,
            n_tissue: 0.035,
            body_max: 0.05,
            growth_max_per_s: (0.05 - 0.005) / (0.25 * 3.0 * 28_800.0),
            growth_reserve_floor: default_growth_reserve_floor(),
            body_min: 0.005,
            birth_body: 0.03,
            birth_cost: 1.8 * 0.005,
            reserve_cap: 0.25,
            fuel_cap: 0.10,
            n_pool_half_life_s: default_n_pool_half_life_s(),
            n_pool_cap: default_n_pool_cap(),
            drown_depth_m: 0.2,
            energy_density: 2.0,
            reproduction: Reproduction {
                surplus_floor: 0.10 * 0.25 * 0.05,
                ..Reproduction::LIVE_BIRTH_PLACEHOLDER
            },
            lifespan_median_s: LIFESPAN_MEDIAN_S,
        }
    }

    /// Multiply the **seven absolute quantities** — `body_max`, `body_min`, `birth_body`,
    /// `birth_cost`, the reproduction `surplus_floor` and `egg_organic`, and
    /// `growth_max_per_s` — by `k` (audit §1.4): the animal is `k` times heavier against
    /// the plants, and every per-unit rate, clock and metre stays. The bite's
    /// half-saturation `bite_half_stock` stays too: it is measured in the food's stock at
    /// the mouth, and the food is not scaled (units correction, 2026-10-01; at x30 it had
    /// cut a browser's bite to ~0.17 of its want).
    pub fn scale_mass(&mut self, k: f64) {
        self.body_max *= k;
        self.body_min *= k;
        self.birth_body *= k;
        self.birth_cost *= k;
        self.reproduction.surplus_floor *= k;
        self.reproduction.egg_organic *= k;
        self.growth_max_per_s *= k;
    }

    /// The reserve intake into a body of this size stops at: `reserve_cap · body`. A
    /// ceiling on new intake and not a storage bound — a newborn's paid endowment starts
    /// above it (see [`SpeciesConfig::reserve_cap`]) — so a caller must not read this as
    /// "what it is holding" or clamp to it.
    pub fn reserve_of(&self, body: f64) -> f64 {
        self.reserve_cap * body
    }

    /// Whether a body of this size holds `growth_reserve_floor` of its reserve back: a
    /// young body, under `birth_body` and under `body_max`. The one test both growth
    /// (`grow`) and hunger (`hunger`) apply, here and in the webmodel's mirror, so the
    /// buffer growth never spends is the buffer hunger never counts as sating.
    pub fn holds_growth_floor(&self, body: f64) -> bool {
        body < self.birth_body && body < self.body_max
    }
}

/// **Every lineage's [`FounderPhysiology`]**, in [`Founder::ALL`] order, held on the heap
/// (RS-SEAMS-STACK): one physiology is about 5 kB, so the table inline made [`FaunaConfig`]
/// about 70 kB, and a load's frames (the config's default inside the core's reader, the
/// envelope, the defaults' merge) each held copies of it until the two lineages of RS-SEAMS
/// pushed a load past a thread's 2 MiB stack. Reads as the array it was (`founders[i]`,
/// `.iter()`, `for p in &mut founders`); saves as the same sequence.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct FounderTable(Box<[FounderPhysiology; Founder::COUNT]>);

impl FounderTable {
    /// The table of `f` of each lineage, built on the heap.
    pub fn from_fn(f: impl FnMut(Founder) -> FounderPhysiology) -> FounderTable {
        let rows: Vec<FounderPhysiology> = Founder::ALL.into_iter().map(f).collect();
        match rows.into_boxed_slice().try_into() {
            Ok(table) => FounderTable(table),
            Err(_) => unreachable!("Founder::ALL has Founder::COUNT lineages"),
        }
    }
}

impl std::ops::Deref for FounderTable {
    type Target = [FounderPhysiology; Founder::COUNT];
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for FounderTable {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<'a> IntoIterator for &'a FounderTable {
    type Item = &'a FounderPhysiology;
    type IntoIter = std::slice::Iter<'a, FounderPhysiology>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a mut FounderTable {
    type Item = &'a mut FounderPhysiology;
    type IntoIter = std::slice::IterMut<'a, FounderPhysiology>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter_mut()
    }
}

impl<'de> Deserialize<'de> for FounderTable {
    /// Read as a sequence straight into the heap (a fixed array would be built on the stack
    /// first); a table of any other length is refused, as the array was.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<FounderTable, D::Error> {
        let rows = Vec::<FounderPhysiology>::deserialize(d)?;
        let n = rows.len();
        match rows.into_boxed_slice().try_into() {
            Ok(table) => Ok(FounderTable(table)),
            Err(_) => Err(serde::de::Error::invalid_length(n, &"one physiology per lineage")),
        }
    }
}

/// The whole layer's numbers: one [`SpeciesConfig`] per species, and nothing else. There is
/// no global constant in this layer — no decomposition, no cap, no lottery — because every
/// rule it has belongs to an animal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
// A knob a saved or authored config lacks takes its default (SAVE-EXTENSIBLE).
#[serde(default)]
pub struct FaunaConfig {
    pub frondgrazer: SpeciesConfig,
    /// The two phase-one founders' own physiology and cost settings
    /// ([`FounderPhysiology`], frozen for the first pilots). A body carrying a
    /// [`Founder`] marker runs its founder's numbers instead of its placeholder
    /// species'; [`effective_config`] is the one lookup every rule uses.
    pub founders: FounderTable,
    /// The chance a dormant egg past its footfall gate hatches at one dusk
    /// ([`hatch_draw`]; default two thirds, LJ-GROW (Wrysk 2026-10-10, was a third): the
    /// bank still bet-hedges across nights, and an egg left unhatched mostly dies of its
    /// viability (median ~14.6 h shipped since LJ-QUEST, was ~7.3 h) before a later dusk.
    pub hatch_chance_per_dusk: f64,
    /// **Parasite hatchlings** (`design/handoffs/voxel-predation-parasite-2026-10-01.md`):
    /// metres from a hatching egg's column centre within which the nearest living
    /// non-lanternjaw animal with room is taken as its host.
    pub parasite_attach_radius_m: f64,
    /// Riders one host can carry at once, count. Default 1.
    pub parasite_max_per_host: u32,
    /// Wrysk 2026-10-10: "they take more the bigger they get". Host tissue is
    /// withdrawn per rider body per ecological day, reserve first. The default
    /// is one body per day under the slower recruitment of choice C (2026-12-01).
    pub parasite_take_body_per_day: f64,
    /// Share of a host meal retained as tissue. The remainder leaves as egesta.
    pub parasite_tissue_yield: f64,
    /// Maximum share of host structure a rider can draw per ecological day.
    pub parasite_host_bear_per_day: f64,
    /// Rider structure at release as a fraction of full-grown structure.
    pub parasite_detach_body_fraction: f64,
    /// First-instar carcass detection radius relative to the adult range.
    pub hatchling_carcass_range_fraction: f64,
    /// First-instar carrion throughput relative to the ordinary size-adjusted gut.
    pub hatchling_carrion_throughput_fraction: f64,
    /// **Where the first instar ends** (ECO-LJ-GROW, 2026-12-02): the lanternjaw structure, as a
    /// fraction of its `body_max`, at which the two hatchling fractions above have risen to the
    /// adult's (linearly from `body_min`), clamped to breeding size. Default 0.09, the size
    /// riders are shed at ([`FaunaConfig::parasite_detach_body_fraction`]): a shed young finds
    /// and digests carrion as an adult does per unit of its body, while a hostless hatchling
    /// starts exactly as poor. With the ramp running to breeding size (1.0, choice C as
    /// shipped 2026-12-01) a shed young fed for part of each day stays far below its growth
    /// ceiling until near breeding size (`runs/eco-lj-hunter-2026-12-01/prediction-grow.md`);
    /// a 25-day World 5 run on the 12-minute day saw its first adult on day 24
    /// (`/build/scratch/ECO-READ/report.md`, finding 4). One end serves both fractions.
    pub hatchling_ramp_end_fraction: f64,
    /// **Host switch** (LJ-HOSTSWITCH; Wrysk 2026-10-10: an outgrown larva looks for a
    /// bigger host, "yes thats what i meant"): whether a rider that outgrew its host below
    /// its drop-off size ([`FaunaConfig::parasite_detach_body_fraction`]) looks for another
    /// that bears it ([`host_bears`] on that host's current body) before it goes free. It
    /// walks to the nearest such host within [`FaunaConfig::parasite_switch_radius_m`]
    /// (over its own heuristic only) and takes it on contact by the hatchlings' rule
    /// (`parasite_attach_radius_m`); with none in reach it goes on as a free juvenile,
    /// still taking one that comes within contact or sense, until
    /// [`FaunaConfig::parasite_switch_give_up_s`]. A rider at or past its drop-off size
    /// goes free as before. Default on; false is the earlier rule (outgrown means free).
    pub parasite_switch: bool,
    /// Tremor search range for a bearing host, metres.
    pub parasite_switch_radius_m: f64,
    /// Seconds of host seeking before the young forages independently.
    pub parasite_switch_give_up_s: f64,
    /// **The questing hatchling** (LJ-QUEST; Wrysk 2026-10-27, "yes do A"): whether a dormant
    /// egg that passes its gates and its hatch draw at dusk with no host in contact
    /// (`parasite_attach_radius_m`) hatches anyway. The hatchling then looks for a host that
    /// bears it by LJ-HOSTSWITCH's rule: it walks to the nearest within
    /// [`FaunaConfig::parasite_switch_radius_m`] (the tremor range it heard footfall over, over
    /// its own heuristic only) and takes it on contact; with none by
    /// [`FaunaConfig::parasite_switch_give_up_s`] it goes on as a free juvenile, scavenging
    /// carrion as a rider that dropped off does. Default on; false is the earlier rule (no
    /// host in contact, the egg stays in the bank and tries a later dusk).
    pub hatch_quest: bool,
    /// Predation, threat perception, wounds and the egg bank ([`PredationConfig`]).
    pub predation: PredationConfig,
    /// **The tree-guard colony's numbers** (`fauna.colony.*`, [`colony::ColonyTable`]). Read
    /// only by colony bodies: with none in the world they reach nothing.
    pub colony: colony::ColonyTable,
    /// **The settler colony's numbers** (`fauna.settlement.*`, colony P1 CONTRACT,
    /// [`SettlementConfig`]): read only by the colony layer, never by this one.
    pub settlement: SettlementConfig,
    /// The day's lines, the lifespan draw, the gut and the wall climb ([`LifeConfig`]).
    pub life: LifeConfig,
    /// The detritus cue field and the references the senses read through ([`CueConfig`]).
    pub cue: CueConfig,
    /// The heuristic controllers' reflexes ([`TeacherConfig`]).
    pub teachers: TeacherConfig,
    /// How a fresh world is founded ([`FoundingConfig`]).
    pub founding: FoundingConfig,
    /// **The body ceiling, a compute guard and not ecology** (the detritus web, §3.5;
    /// Wrysk 2026-10-05): living bodies one lineage may hold, count. At it, a body that
    /// would lay or conceive does not, the refusal is booked
    /// ([`FaunaLedger::ceiling_refusals_by_founder`]) and logged on stderr, and it tries
    /// again after its lineage's [`Reproduction::nest_retry_s`]. Set far above any
    /// population the ecology should hold: every activation means the ecological brakes
    /// (crowding, predation, food) failed. 0 turns the guard off.
    #[serde(default = "default_lineage_body_ceiling")]
    pub lineage_body_ceiling: u32,
    /// **The lanternjaw's patrol** (the detritus web D2, [`HuntConfig`]): its heuristic's
    /// patch-to-patch search, tremor sense and prey switching.
    #[serde(default)]
    pub hunt: HuntConfig,
    /// **The perception core** (SENSES-CORE, [`PerceptionConfig`]): the pairwise senses'
    /// cadence, candidates, occlusion, hearing's emission and the pursuit's memory.
    #[serde(default)]
    pub perception: PerceptionConfig,
    /// **The scent field** (SENSES-CORE, [`ScentConfig`]).
    #[serde(default)]
    pub scent: ScentConfig,
    /// **The remains** (REMAINS, [`RemainsConfig`]): when a dead body ends and when it draws
    /// as remains.
    #[serde(default)]
    pub remains: RemainsConfig,
    /// **Light** (S3, [`LightConfig`]): the beacons' brightness, the photoreceptor, the lure's
    /// point, inspections and the failed-visit mark.
    #[serde(default)]
    pub light: LightConfig,
    /// **The shared maps** (FAUNA-MAPS, [`maps::MapsConfig`]): the forage index's switch,
    /// block and safety rebuild.
    #[serde(default)]
    pub maps: maps::MapsConfig,
    /// **ROUTE-WALK, the walking graph's clearance**, metres: the slack added to a lineage's
    /// adult footprint radius when its live route graph (pack routes, the patrol, hunting;
    /// [`encounter::RouteGraph::for_walking`]) judges where the body stands and steps. 0: the
    /// bare disc the motor walks with. The founding and the habitat verdict keep
    /// [`FoundingConfig::clearance_margin_m`].
    #[serde(default = "default_route_clearance_m")]
    pub route_clearance_m: f64,
    /// **ROUTE-WALK, the straight lines' clearance**, metres: the slack added to the adult
    /// footprint radius at every node and edge a straight line crosses
    /// ([`encounter::RouteGraph::walk_line`]: the shortcuts a body steers along off its
    /// route's centres). Below [`FaunaConfig::route_clearance_m`] it changes nothing.
    #[serde(default = "default_route_line_clearance_m")]
    pub route_line_clearance_m: f64,
    /// **The rimling's clocks and bounds** (RS-SEAMS, [`pods::RimlingConfig`]): its pods'
    /// motion and ecology, its soil egg bank.
    #[serde(default)]
    pub rimling: pods::RimlingConfig,
    /// **The skewgaze's life** (RS-SKEWGAZE, [`skewgaze::SkewgazeConfig`]): its pairs, grounds,
    /// hunting and nests.
    #[serde(default)]
    pub skewgaze: skewgaze::SkewgazeConfig,
    /// **THIRST-B: a wild animal's thirst** ([`wild_thirst::WildThirstConfig`]): the switch, the
    /// thresholds and the water in food.
    #[serde(default)]
    pub wild_thirst: wild_thirst::WildThirstConfig,
}

fn default_route_clearance_m() -> f64 {
    FaunaConfig::default().route_clearance_m
}

fn default_route_line_clearance_m() -> f64 {
    FaunaConfig::default().route_line_clearance_m
}

fn default_lineage_body_ceiling() -> u32 {
    LINEAGE_BODY_CEILING
}

/// The shipped [`FaunaConfig::lineage_body_ceiling`]: ten times the largest lineage the
/// desk terrarium has carried (the bellwing's ~250, 2026-10-05).
pub const LINEAGE_BODY_CEILING: u32 = 2500;

/// **The common org-unit mass scale** (ECO-C1: `1 org = 1 kg dry`, replacing the old
/// arbitrary 30× pre-GUT-MASS factor): `shipped_mass_scale(founder)` maps each lineage's
/// x1 placeholder `body_max` directly into physical adult dry body mass in kilograms, while
/// `FounderPhysiology::size` (`body / mass_scale`) keeps cross-animal size windows and neural
/// self-state normalization invariant.
pub const COMMON_MASS_SCALE: f64 = 1.0;

/// **Physical dry-mass scale per founder** (ECO-C1, `1 org = 1 kg dry`): maps each lineage's
/// x1 placeholder `body_max` to its adult dry body mass in kg (~30% of wet hull mass):
/// - Browser (frondgrazer): 5.5 kg dry (0.05 × 110)
/// - Colonist: 3.575 kg dry (`COLONIST_MASS_RATIO` = 13/20 of frondgrazer, same 110×)
/// - Loftstrider: 36.0 kg dry
/// - Veilhound (`Chorister`): 7.5 kg dry
/// - Seedporter: 0.45 kg dry
/// - Lanternjaw: 0.42 kg dry (~1.4 kg wet spindly insectoid; preserves parasite host eligibility)
/// - Capgnawer: 0.204 kg dry (exact volume ratio of littershredder at 9.6×)
/// - Littershredder (`Blind`): 0.12 kg dry (0.0125 × 9.6)
/// - Ripple-snail: 0.0466 kg dry (exact volume ratio of littershredder at 9.6×)
/// - Bellwing: 0.003 kg dry (3 g dry)
/// - Skewgaze: 0.024 kg dry (24 g dry, 80 g live)
/// - Rimling: 0.0003 kg dry (0.3 g dry, about 1 g live; a counted lineage, no bodies)
/// - Colony: 1.0 (placeholder already built in kg dry from `colony.worker_organic`)
pub fn gut_mass_factor(founder: Founder) -> f64 {
    match founder {
        Founder::Browser | Founder::Colonist => 5.5 / 0.05,
        Founder::Loftstrider => 36.0 / (0.05 * crate::body::LOFTSTRIDER_VOLUME_RATIO),
        Founder::Chorister => 7.5 / (0.035 * crate::body::CHORISTER_VOLUME_RATIO),
        Founder::Seedporter => 0.45 / (0.05 * crate::body::SEEDPORTER_VOLUME_RATIO),
        Founder::Lanternjaw => 0.42 / 0.035,
        Founder::Blind | Founder::Capgnawer | Founder::RippleSnail => 0.12 / 0.0125,
        Founder::Bellwing => 0.003 / 0.001,
        // RS-SEAMS: built from the bellwing's x1 table ([`crate::body::RIMLING_MASS_RATIO`],
        // [`crate::body::SKEWGAZE_MASS_RATIO`]), shipped at its factor: 0.3 g and 24 g dry.
        Founder::Rimling | Founder::Skewgaze => 0.003 / 0.001,
        Founder::Colony => 1.0,
    }
}

/// **The shipped org-unit mass scale of `founder`**: [`COMMON_MASS_SCALE`] x its
/// [`gut_mass_factor`]. [`FounderPhysiology::frozen`] builds the lineage at it, and its
/// manifest carries it as the brain's training contract.
pub fn shipped_mass_scale(founder: Founder) -> f64 {
    COMMON_MASS_SCALE * gut_mass_factor(founder)
}

impl Default for FaunaConfig {
    fn default() -> FaunaConfig {
        FaunaConfig::derived(cubarium_voxel::weather::EcologyClocks::DEFAULT)
    }
}

impl FaunaConfig {
    /// Derive the full animal-layer configuration from `clocks` (ECO-C4a): metabolic upkeep,
    /// sleep upkeep, motor respiration, gut digestion/bite rates, lifespans, growth caps,
    /// reproduction/larva/nursing/pack/colony/predation clocks, and colonist day clocks.
    pub fn derived(clocks: cubarium_voxel::weather::EcologyClocks) -> FaunaConfig {
        // The placeholder species is the frondgrazer's body: it follows the frondgrazer's mass.
        let mut frondgrazer = SpeciesConfig::frondgrazer();
        frondgrazer.scale_mass(COMMON_MASS_SCALE);
        frondgrazer.scale_mass(gut_mass_factor(Founder::Browser));
        let mut settlement = SettlementConfig::default();
        settlement.latrine.urgent_after_s = clocks.day_s / 12.0;
        settlement.latrine.hold_s = clocks.day_s / 24.0;
        let mut life = LifeConfig::default();
        life.ecological_day_s = clocks.day_s;
        FaunaConfig {
            frondgrazer,
            founders: FounderTable::from_fn(|f| FounderPhysiology::frozen_for(f, clocks)),
            hatch_chance_per_dusk: 2.0 / 3.0,
            parasite_attach_radius_m: 0.30,
            parasite_max_per_host: 1,
            parasite_take_body_per_day: 0.15,
            parasite_tissue_yield: 0.6,
            parasite_host_bear_per_day: 0.06,
            parasite_detach_body_fraction: 0.09,
            hatchling_carcass_range_fraction: 0.15,
            hatchling_carrion_throughput_fraction: 0.25,
            hatchling_ramp_end_fraction: 0.09,
            // Wrysk 2026-10-10: an outgrown larva looks for a bigger host.
            parasite_switch: true,
            parasite_switch_radius_m: 1.0,
            parasite_switch_give_up_s: 120.0,
            // LJ-QUEST (Wrysk 2026-10-27): a hostless hatchling looks for a host, then lives free.
            hatch_quest: true,
            predation: derive::predation_derived(clocks),
            colony: derive::colony_derived(clocks),
            settlement,
            life,
            cue: CueConfig::default(),
            teachers: TeacherConfig::default(),
            founding: FoundingConfig::default(),
            lineage_body_ceiling: LINEAGE_BODY_CEILING,
            hunt: HuntConfig::default(),
            perception: PerceptionConfig::default(),
            scent: ScentConfig::default(),
            remains: RemainsConfig::default(),
            light: LightConfig::default(),
            maps: maps::MapsConfig::default(),
            // ROUTE-WALK: the bare disc, as the motor walks; lines keep the founding's 3 cm.
            route_clearance_m: 0.0,
            route_line_clearance_m: 0.03,
            rimling: pods::RimlingConfig::default(),
            skewgaze: skewgaze::SkewgazeConfig::derived(clocks),
            wild_thirst: wild_thirst::WildThirstConfig::default(),
        }
    }

    /// Interpolate first-instar performance by structure from `body_min` up to the ramp's end
    /// ([`FaunaConfig::hatchling_ramp_end_fraction`] of `body_max`, never past breeding size).
    fn lanternjaw_juvenile_factor(&self, founder: Founder, body: f64, at_hatch: f64) -> f64 {
        if founder != Founder::Lanternjaw {
            return 1.0;
        }
        let sc = &self.founder(Founder::Lanternjaw).core;
        let end = (self.hatchling_ramp_end_fraction.max(0.0) * sc.body_max).min(sc.birth_body);
        if !(body < end) || !(end > sc.body_min) {
            return 1.0;
        }
        let grown = ((body - sc.body_min) / (end - sc.body_min)).max(0.0);
        at_hatch + grown * (1.0 - at_hatch)
    }

    /// Food-specific multiplier on the gut's size-adjusted digestion throughput.
    pub fn digestion_food_factor(&self, founder: Founder, body: f64, food: Food) -> f64 {
        if food == Food::Carrion {
            self.lanternjaw_juvenile_factor(founder, body, self.hatchling_carrion_throughput_fraction)
        } else {
            1.0
        }
    }

    /// The placeholder tables before [`shipped_mass_scale`]: every lineage at mass 1. For
    /// fixtures whose numbers were derived from the placeholders; the shipped world is
    /// [`FaunaConfig::default`].
    pub fn placeholder() -> FaunaConfig {
        FaunaConfig {
            frondgrazer: SpeciesConfig::frondgrazer(),
            founders: FounderTable::from_fn(FounderPhysiology::placeholder),
            ..FaunaConfig::default()
        }
    }

    pub fn species(&self, s: Species) -> &SpeciesConfig {
        match s {
            Species::Frondgrazer => &self.frondgrazer,
        }
    }

    pub fn species_mut(&mut self, s: Species) -> &mut SpeciesConfig {
        match s {
            Species::Frondgrazer => &mut self.frondgrazer,
        }
    }

    /// **ROUTE-WALK**: the live walking route graph of a lineage with physiology `phys`
    /// ([`encounter::RouteGraph::for_walking`] on [`FaunaConfig::route_clearance_m`] and
    /// [`FaunaConfig::route_line_clearance_m`]): what the pack, the patrol and the hunters
    /// route on, for tools that read the same graph.
    pub fn walking_graph(&self, view: &VoxelView<'_>, phys: &FounderPhysiology) -> encounter::RouteGraph {
        encounter::RouteGraph::for_walking(view, phys, self.route_clearance_m, self.route_line_clearance_m)
    }

    /// ROUTE-GRAPH: [`FaunaConfig::walking_graph`]'s graph on the terrain alone
    /// ([`encounter::RouteTerrain`]), which the live cache derives it from.
    pub fn walking_terrain(&self, view: &VoxelView<'_>, phys: &FounderPhysiology) -> encounter::RouteTerrain {
        encounter::RouteTerrain::for_walking(view, phys, self.route_clearance_m, self.route_line_clearance_m)
    }

    /// One founder's physiology, by lineage.
    pub fn founder(&self, founder: Founder) -> &FounderPhysiology {
        &self.founders[founder.index()]
    }

    /// **How many each lineage founds** in a fresh world, in [`Founder::ALL`] order: each
    /// physiology's [`FounderPhysiology::founding_count`] — bodies, or for
    /// [`Founding::Clutches`] the egg bank's clutches.
    pub fn founder_counts(&self) -> [usize; Founder::COUNT] {
        Founder::ALL.map(|f| self.founder(f).founding_count)
    }

    /// [`FaunaConfig::founder_counts`] with **no egg bank**: every [`Founding::Clutches`]
    /// lineage at 0. The predation measurement's control arm, and the training worlds
    /// until the lanternjaw has a brain (P2).
    pub fn founder_counts_without_egg_bank(&self) -> [usize; Founder::COUNT] {
        Founder::ALL.map(|f| {
            let p = self.founder(f);
            if p.founding == Founding::Clutches { 0 } else { p.founding_count }
        })
    }

    /// **The manifest a body of `body` runs** (YOUNG-ROAM): [`FaunaConfig::manifest`] with its
    /// cruise, and so its sprint, at its own length ([`roam::pace_scale`]), and the forward
    /// reference that follows cruise, so its resolved-forward feedback stays a share of its
    /// own cruise. An adult's is the lineage's.
    pub fn body_manifest(&self, founder: Founder, body: f64) -> Manifest {
        let mut m = self.manifest(founder);
        let scale = roam::pace_scale(self.founder(founder), body);
        m.cruise_m_per_s *= scale;
        m.forward_reference_m *= scale;
        m
    }

    /// **The manifest the live body runs**: the founder's fixed [`Manifest`] with the
    /// motor numbers of its physiology in the config — cruise (`cruise_body_lengths_per_s`
    /// × the adult length), the yaw cap, and the forward reference that follows cruise.
    /// The food reference follows the lineage's config; layout and tunings stay the
    /// contract's. A default config returns exactly [`Founder::manifest`], while moved
    /// pace or taste references change the digest.
    pub fn manifest(&self, founder: Founder) -> Manifest {
        let mut m = founder.manifest();
        let p = self.founder(founder);
        m.cruise_m_per_s = p.cruise_body_lengths_per_s * p.adult_length_m;
        m.yaw_cap_rad_per_s = p.yaw_cap_rad_per_s;
        m.forward_reference_m = m.cruise_m_per_s * m.controller_period_s;
        if !m.menu.plain() {
            m.kin_slots = p.intent.kin_slots as usize;
            m.threat_slots = p.intent.threat_slots as usize;
            m.prey_slots = p.intent.prey_slots as usize;
            m.place_slots = p.intent.place_slots as usize;
        }
        let film_reference = p.taste_reference.is_none() && p.diet == Diet::only(Food::Film);
        m.taste_reference_rule = if film_reference {
            manifest::TASTE_REFERENCE_FILM_RULE
        } else {
            manifest::TASTE_REFERENCE_RULE
        };
        m.taste_reference = if film_reference {
            None
        } else {
            Some(p.taste_reference_stock(self.cue.emit_reference))
        };
        m
    }

    /// Every number inside its row's range in the parameter registry ([`registry`]),
    /// and the cross-field rules: `body_min <= birth_body <= body_max`, a birth that can
    /// build a newborn, an egg-layer's clutch of at least one egg that can build a
    /// hatchling. **Not** a plausibility check: the placeholders are known to be
    /// arbitrary, and refusing them here would be tuning in a validator's clothes.
    pub fn validate(&self) -> Result<(), String> {
        registry().check(self)?;
        registry::cross_rules(self)
    }
}

/// Why a body left the world, as [`FaunaLedger`] books it.
///
/// Two of the three are **deaths** under [`step`]'s step 8 and leave a corpse; the third
/// is not a death at all and leaves none. Keeping all three in one enum is what lets a
/// census say "sixty-five bodies left, and here is the split" without a second bookkeeping
/// path: the two death causes sum to [`FaunaLedger::deaths`], and `Removed` is stated
/// beside them rather than hidden in the difference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Departure {
    /// `body` fell below the effective `body_min`: the reserve ran out and dieback took
    /// the structure past the floor. A corpse.
    Starved,
    /// Standing water deeper than the effective `drown_depth_m` on its own face. A
    /// corpse.
    Drowned,
    /// Old age: the body reached its own drawn lifespan ([`Animal::lifespan_ticks`],
    /// `design/handoffs/voxel-lifespan-defence-2026-09-25.md`). A corpse.
    Aged,
    /// No corpse: a [`Command::Remove`], or a body whose support face stopped being one
    /// ([`step`]'s step 1). Booked `removed_*_out` and **not** counted in
    /// [`FaunaLedger::deaths`].
    Removed,
    /// Its wound reached 1 (`design/predation-and-flight-2026-09-28.md` §2.5): a corpse,
    /// with a carcass record, killed by a body of lineage `by`.
    Killed { by: Founder },
    /// An amphibious body's drying clock reached its lineage's `lethal_fraction`
    /// ([`crate::Amphibious`], AMPHIBIOUS-SNAIL), or (CISTERN-2) a colonist's thirst reached
    /// `fauna.settlement.thirst.lethal_days` ([`crate::thirst`]): it died for want of water. A
    /// corpse.
    Desiccation,
    /// DROP: its wound reached 1 on a jump down ([`crate::DropRule`]). A corpse.
    Fell,
    /// An attached lanternjaw larva picked off and eaten by a troop-mate of its host.
    Groomed,
    /// A young body left an overfull group in the closed world; its matter became litter.
    /// Counted in `dispersed_by_founder`, never deaths or boundary removals.
    Dispersed,
}

impl Departure {
    pub const ALL: [Departure; 8 + Founder::COUNT] = {
        let mut all = [Departure::Starved; 8 + Founder::COUNT];
        all[7 + Founder::COUNT] = Departure::Dispersed;
        all[6 + Founder::COUNT] = Departure::Groomed;
        all[4 + Founder::COUNT] = Departure::Desiccation;
        all[5 + Founder::COUNT] = Departure::Fell;
        all[1] = Departure::Drowned;
        all[2] = Departure::Aged;
        all[3] = Departure::Removed;
        let mut k = 0;
        while k < Founder::COUNT {
            all[4 + k] = Departure::Killed { by: Founder::ALL[k] };
            k += 1;
        }
        all
    };
    pub const COUNT: usize = Departure::ALL.len();

    /// Index into a per-cause array, in [`Departure::ALL`] order.
    pub fn index(self) -> usize {
        match self {
            Departure::Starved => 0,
            Departure::Drowned => 1,
            Departure::Aged => 2,
            Departure::Removed => 3,
            Departure::Killed { by } => 4 + by.index(),
            Departure::Desiccation => 4 + Founder::COUNT,
            Departure::Fell => 5 + Founder::COUNT,
            Departure::Groomed => 6 + Founder::COUNT,
            Departure::Dispersed => 7 + Founder::COUNT,
        }
    }

    /// Whether this departure left a corpse and is counted in [`FaunaLedger::deaths`].
    pub fn is_death(self) -> bool {
        !matches!(self, Departure::Removed | Departure::Dispersed)
    }

    pub fn name(self) -> &'static str {
        match self {
            Departure::Starved => "starved",
            Departure::Drowned => "drowned",
            Departure::Aged => "aged",
            Departure::Removed => "removed",
            Departure::Desiccation => "desiccated",
            Departure::Fell => "fell",
            Departure::Groomed => "groomed",
            Departure::Dispersed => "dispersed",
            Departure::Killed { by } => {
                static NAMES: std::sync::OnceLock<[&'static str; Founder::COUNT]> =
                    std::sync::OnceLock::new();
                NAMES.get_or_init(|| {
                    Founder::ALL.map(|f| -> &'static str {
                        Box::leak(format!("killed_by_{}", f.name()).into_boxed_str())
                    })
                })[by.index()]
            }
        }
    }
}

/// The shipped median lifespan of every body kind: four simulated hours.
pub const LIFESPAN_MEDIAN_S: f64 = 4.0 * 3600.0;

/// A body's lifespan in ticks, from its kind's median (seconds) (LIFESPAN-SPREAD, Wrysk
/// 2026-10-22: "lifespan shouldnt be identical for every individual.. there should be some
/// natural variance").
///
/// - **A newborn** draws [`lifespan_multiple`] × median: a senescence-shaped Weibull
///   (`life.lifespan_shape`) whose median is the kind's median, truncated to
///   `[life.lifespan_draw_min, life.lifespan_draw_max]` medians, so most bodies die near the
///   median, a few early, fewer late, none in infancy and none immortal.
/// - **An arriving** body (an introduced founder) arrives with the age of a body of a
///   steady population: its whole lifespan `L` from the length-biased draw (weight
///   `L − m`, `m = life.arriving_age_min` medians, by rejection on the newborn draw) and its
///   age uniform on `[m, L]`, so it is at least `m` old (an adult: maturity is reached by
///   mass, so `m` stands for the kind's age at maturity) and its remaining span
///   `(L − m) · U` runs from 0 to all of it. A founding cohort's old-age deaths are spread
///   from its first minute instead of arriving as a wave. The return is that remaining span
///   (the body's `age_ticks` starts at 0).
///
/// A **young adult** arrival (a summon's **Young adults**, SUMMON-AGES) is drawn by
/// [`draw_young_lifespan_ticks`] instead, and a grown founder of a lineage with a founder
/// age band (the Veilhound's [`Pack::founder_age_band_s_of`]) by [`draw_founder_life`].
///
/// Deterministic in `(id, salt)`. Zero median: zero, no lifespan.
pub fn draw_lifespan_ticks(
    life: &LifeConfig,
    median_s: f64,
    id: u64,
    salt: u64,
    arriving: bool,
) -> u64 {
    if !(median_s.is_finite() && median_s > 0.0) {
        return 0;
    }
    if arriving {
        return draw_arriving_life(life, median_s, id, salt).lifespan_ticks;
    }
    cubarium_voxel::ticks_at_least_one(median_s * lifespan_multiple(life, lifespan_unit(id, salt, 1)))
}

/// **VH-AGES: an arrival's life**: the age it arrives at, ticks since its birth off this world
/// ([`Animal::arrival_age_ticks`]), and the life it has left, ticks ([`Animal::lifespan_ticks`],
/// the body's `age_ticks` starting at 0). Its whole life is the sum.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ArrivalLife {
    pub age_ticks: u64,
    pub lifespan_ticks: u64,
}

/// Seconds to whole ticks, rounded, at least 0 (an age, which may be 0).
fn ticks_rounded(seconds: f64) -> u64 {
    let t = (seconds * f64::from(TICK_HZ)).round();
    if t.is_finite() && t > 0.0 { t as u64 } else { 0 }
}

/// **A steady population's arrival** ([`draw_lifespan_ticks`] arriving, VH-AGES its age kept):
/// its whole lifespan `L` length-biased, its age `L` less its remaining span. Deterministic in
/// `(id, salt)`, the same remaining span [`draw_lifespan_ticks`] gives. Zero median: no life.
pub fn draw_arriving_life(life: &LifeConfig, median_s: f64, id: u64, salt: u64) -> ArrivalLife {
    if !(median_s.is_finite() && median_s > 0.0) {
        return ArrivalLife::default();
    }
    let unit = |k: u64| lifespan_unit(id, salt, k);
    let mut whole = lifespan_multiple(life, unit(1));
    let m = life.arriving_age_min.max(0.0);
    let (_, hi) = lifespan_bounds(life);
    let top = hi - m;
    if top > 0.0 {
        // Length-biased: accept a draw `L` with probability `(L − m) / (hi − m)`.
        for k in 0..64 {
            let l = lifespan_multiple(life, unit(3 + 2 * k));
            if unit(4 + 2 * k) * top < l - m {
                whole = l;
                break;
            }
        }
    }
    let left = (whole - m).max(0.0) * unit(2);
    ArrivalLife {
        age_ticks: ticks_rounded(median_s * (whole - left).max(0.0)),
        lifespan_ticks: cubarium_voxel::ticks_at_least_one(median_s * left),
    }
}

/// **A young adult's remaining lifespan** in ticks (SUMMON-AGES, Wrysk 2026-10-25: "on an
/// easy start theyre all young adults"): an arriving adult at the start of its adult life.
/// Its whole lifespan `L` is the newborn draw ([`lifespan_multiple`] at the same quantile
/// [`draw_lifespan_ticks`] gives a newborn of this `(id, salt)`, not the length-biased
/// draw) and its age is exactly `m = life.arriving_age_min` medians (its age at maturity),
/// so the return is the remaining span `(L − m) · median`, at least one tick (the body's
/// `age_ticks` starts at 0).
///
/// Deterministic in `(id, salt)`. Zero median: zero, no lifespan.
pub fn draw_young_lifespan_ticks(life: &LifeConfig, median_s: f64, id: u64, salt: u64) -> u64 {
    if !(median_s.is_finite() && median_s > 0.0) {
        return 0;
    }
    let m = life.arriving_age_min.max(0.0);
    let l = lifespan_multiple(life, lifespan_unit(id, salt, 1));
    cubarium_voxel::ticks_at_least_one(median_s * (l - m).max(0.0))
}

/// **VH-AGES: a young adult's age on arrival**, ticks ([`draw_young_lifespan_ticks`]'s body):
/// exactly `life.arriving_age_min` medians. Zero median: 0.
pub fn young_adult_age_ticks(life: &LifeConfig, median_s: f64) -> u64 {
    if !(median_s.is_finite() && median_s > 0.0) {
        return 0;
    }
    ticks_rounded(median_s * life.arriving_age_min.max(0.0))
}

/// **A founder's remaining lifespan, its age drawn in a band** (BONDS-FOUNDERS, Wrysk
/// 2026-12-05: Veilhound founders arrive as "young adults like a dispersing pair"): the
/// remaining span of [`draw_banded_life`].
pub fn draw_banded_lifespan_ticks(life: &LifeConfig, median_s: f64, age_lo_s: f64, age_hi_s: f64, id: u64, salt: u64) -> u64 {
    draw_banded_life(life, median_s, age_lo_s, age_hi_s, id, salt).lifespan_ticks
}

/// **A founder's life, its age drawn in a band** (BONDS-FOUNDERS; VH-AGES its age kept). Its
/// age `a` is uniform on `[age_lo_s, age_hi_s]` seconds (bounds taken in either order,
/// negatives as 0). Its whole lifespan `L` is the newborn law given that it has lived to `a`
/// (VH-AGES: a body alive at `a` has `L > a`): the newborn draw's quantile for this
/// `(id, salt)` taken onto the law's part above `a` ([`lifespan_quantile`]), so wherever `a`
/// is under the law's least draw (a young adult) `L` is exactly the newborn draw
/// [`draw_lifespan_ticks`] gives. Its remaining span is `L · median − a`, at least one tick.
///
/// Deterministic in `(id, salt)`. Zero median: no life.
pub fn draw_banded_life(life: &LifeConfig, median_s: f64, age_lo_s: f64, age_hi_s: f64, id: u64, salt: u64) -> ArrivalLife {
    if !(median_s.is_finite() && median_s > 0.0) {
        return ArrivalLife::default();
    }
    let lo = if age_lo_s.is_finite() { age_lo_s.max(0.0) } else { 0.0 };
    let hi = if age_hi_s.is_finite() { age_hi_s.max(0.0) } else { lo };
    let (lo, hi) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let age_s = lo + (hi - lo) * lifespan_unit(id, salt, 2);
    let lived = lifespan_quantile(life, age_s / median_s);
    let q = lifespan_unit(id, salt, 1);
    let q = if lived > 0.0 { lived + (1.0 - lived) * q } else { q };
    let whole_s = median_s * lifespan_multiple(life, q);
    ArrivalLife { age_ticks: ticks_rounded(age_s), lifespan_ticks: cubarium_voxel::ticks_at_least_one((whole_s - age_s).max(0.0)) }
}

/// The lifespan draws' unit that picks whether a founder arrives old ([`draw_founder_life`]).
const FOUNDER_OLD_UNIT: u64 = 0x0A6E_5;

/// **VH-AGES: a grown founder of a pack lineage's life** (Wrysk 2026-12-08: "about a third of
/// founders arrive old"): old with chance `pack.founder_old_share` (its own unit of the
/// `(id, salt)` draw), its age then in the old band, else in the young one
/// ([`Pack::founder_age_band_s_of`]); its life as [`draw_banded_life`] draws it in that band.
pub fn draw_founder_life(life: &LifeConfig, median_s: f64, pack: &Pack, id: u64, salt: u64) -> ArrivalLife {
    let share = if pack.founder_old_share.is_finite() { pack.founder_old_share.clamp(0.0, 1.0) } else { 0.0 };
    let old = lifespan_unit(id, salt, FOUNDER_OLD_UNIT) < share;
    let (lo, hi) = pack.founder_age_band_s_of(old);
    draw_banded_life(life, median_s, lo, hi, id, salt)
}

/// The lifespan draws' `k`th uniform for body `id` under `salt`, in `[0, 1)`.
fn lifespan_unit(id: u64, salt: u64, k: u64) -> f64 {
    let z = id.wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ salt.rotate_left(29)
        ^ k.wrapping_mul(0xD1B5_4A32_D192_ED03)
        ^ 0x11FE_5BA2_A6ED_0001;
    cubarium_voxel::unit_from_bits(cubarium_voxel::mix(z))
}

/// The newborn draw's bounds, in medians: `lifespan_draw_min` (at most 1) and
/// `lifespan_draw_max` (at least 1), so the median always lies inside them.
pub fn lifespan_bounds(life: &LifeConfig) -> (f64, f64) {
    let lo = if life.lifespan_draw_min.is_finite() { life.lifespan_draw_min.clamp(0.0, 1.0) } else { 0.0 };
    let hi = if life.lifespan_draw_max.is_finite() { life.lifespan_draw_max.max(1.0) } else { 1.0 };
    (lo, hi)
}

/// **The newborn lifespan law** at quantile `q` in `[0, 1)`, in medians: a Weibull of shape
/// `life.lifespan_shape` and median 1, truncated to [`lifespan_bounds`] with each half kept
/// whole (the lower half of `q` maps onto `[lo, 1]`, the upper onto `[1, hi]`), so the
/// median stays exactly the kind's median. A shape that is not finite and positive draws
/// the median.
pub fn lifespan_multiple(life: &LifeConfig, q: f64) -> f64 {
    let k = life.lifespan_shape;
    if !(k.is_finite() && k > 0.0) {
        return 1.0;
    }
    let ln2 = std::f64::consts::LN_2;
    let cdf = |x: f64| -(-ln2 * x.powf(k)).exp_m1();
    let (lo, hi) = lifespan_bounds(life);
    let (flo, fhi) = (cdf(lo), cdf(hi));
    let q = q.clamp(0.0, 1.0);
    let p = if q < 0.5 { flo + (0.5 - flo) * (q / 0.5) } else { 0.5 + (fhi - 0.5) * ((q - 0.5) / 0.5) };
    let x = (-(-p).ln_1p() / ln2).powf(1.0 / k);
    if x.is_nan() { 1.0 } else { x.clamp(lo, hi) }
}

/// **The newborn law's quantile** of a lifespan of `x` medians, in `[0, 1]`: the inverse of
/// [`lifespan_multiple`] (0 at or under the law's least draw, 1 at or over its most), so a
/// draw's quantile taken above it draws a lifespan of at least `x`.
pub fn lifespan_quantile(life: &LifeConfig, x: f64) -> f64 {
    let (lo, hi) = lifespan_bounds(life);
    if x.is_nan() || x <= lo {
        return 0.0;
    }
    if x >= hi {
        return 1.0;
    }
    let k = life.lifespan_shape;
    if !(k.is_finite() && k > 0.0) {
        // Every draw is the median.
        return if x < 1.0 { 0.0 } else { 1.0 };
    }
    let ln2 = std::f64::consts::LN_2;
    let cdf = |x: f64| -(-ln2 * x.powf(k)).exp_m1();
    let (flo, fhi) = (cdf(lo), cdf(hi));
    let p = cdf(x);
    let q = if x < 1.0 {
        if 0.5 - flo > 0.0 { 0.5 * (p - flo) / (0.5 - flo) } else { 0.0 }
    } else if fhi - 0.5 > 0.0 {
        0.5 + 0.5 * (p - 0.5) / (fhi - 0.5)
    } else {
        1.0
    };
    q.clamp(0.0, 1.0)
}

/// The per-body salt a lifespan draw mixes with the id: where and when the body appeared.
pub(crate) fn lifespan_salt(site: Site, tick: u64) -> u64 {
    (u64::from(site.x) << 40) ^ (u64::from(site.z) << 20) ^ u64::from(site.y) ^ tick.rotate_left(13)
}

/// Which **food class** a bite came out of (decisions §3,
/// `design/handoffs/voxel-organism-decisions-2026-09-21.md`).
///
/// A food class is not a species and not a pool: it is the kind of tissue a mouth took,
/// which is what the diet rules and the per-class assimilation yields are written
/// against. The browser has one, `Foliage`; the shredder has three, and its three are
/// the detritus the cue field now sums.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Food {
    /// The ground litter pool at the standing face — the shredder's original and only
    /// food ([`cubarium_voxel_flora::Flora::take_litter`]).
    Litter,
    /// A glowcap cap: the foliage of a [`cubarium_voxel_flora::Trophic::Saprotroph`]
    /// stand whose layer intersects the mouth band, taken as an ordinary foliage
    /// withdrawal. Fungal tissue, which is why it is not the browser's.
    CapTissue,
    /// The ground carrion pool at the standing face
    /// ([`cubarium_voxel_flora::Flora::take_carrion`]). Carrion had decomposition and no
    /// consumer before this.
    Carrion,
    /// The foliage of a vascular ([`cubarium_voxel_flora::Trophic::Photo`]) stand: the
    /// browser's whole diet, and nothing the shredder eats.
    Foliage,
    /// **Glassfilm** (roster R2b): the ground film pool at the standing face
    /// ([`cubarium_voxel_flora::Flora::take_film`]), the ripple-snail's food. Fresh tissue,
    /// not detritus.
    Film,
    /// **Nectar** (F1, predation-and-flight §3.7, decision 6): a flower product, not the
    /// seed parcel — a latticevine face in flower
    /// ([`cubarium_voxel_flora::Flora::take_nectar`]) or a bloomcrown's own nectar stock
    /// ([`cubarium_voxel_flora::Flora::take_stand_nectar`]). Energy-rich and mineral-poor.
    /// The bellwing's food: a sip is `feed` with a bloom inside the mouth reach while
    /// hovering at it or perched on it.
    Nectar,
    /// **Fruit** (F3, the seedporter's; predation-and-flight §3.7): a product, not the
    /// seed parcel — a latticevine face in fruit
    /// ([`cubarium_voxel_flora::Flora::take_fruit`]) or a lanternberry's hanging fruit
    /// stock ([`cubarium_voxel_flora::Flora::take_stand_fruit`]). Energy-rich, a little
    /// mineral. A fruit meal records the source species' seeds in the gut.
    Fruit,
    /// **Larvae** (LARVA, `design/larva-nuts-plan-2026-10-12.md` §4): the bellwing's larvae
    /// on a host's leaves ([`crate::larva::LarvaField`]), insect flesh at the larva's tissue
    /// mineral. Taken from the field by a seedporter's [`crate::larva`] bite, never from a
    /// plant-layer pool or a stand's tissue, so the generic mouth never offers it.
    Larva,
}

impl Food {
    pub const ALL: [Food; 8] = [
        Food::Litter,
        Food::CapTissue,
        Food::Carrion,
        Food::Foliage,
        Food::Film,
        Food::Nectar,
        Food::Fruit,
        Food::Larva,
    ];
    pub const COUNT: usize = Food::ALL.len();

    /// Index into a per-food array, in [`Food::ALL`] order.
    pub const fn index(self) -> usize {
        match self {
            Food::Litter => 0,
            Food::CapTissue => 1,
            Food::Carrion => 2,
            Food::Foliage => 3,
            Food::Film => 4,
            Food::Nectar => 5,
            Food::Fruit => 6,
            Food::Larva => 7,
        }
    }

    /// Whether a mouth takes this food from a **ground pool** at its standing face
    /// (litter, carrion, film) rather than from a stand's tissue (cap tissue, foliage).
    pub const fn is_pool(self) -> bool {
        matches!(self, Food::Litter | Food::Carrion | Food::Film)
    }

    /// The food class of a stand's tissue, by its species' income rule: a saprotroph's is
    /// cap tissue, a plant's foliage. The stand decides, not whose mouth took it.
    pub const fn of_stand(trophic: cubarium_voxel_flora::Trophic) -> Food {
        match trophic {
            cubarium_voxel_flora::Trophic::Photo => Food::Foliage,
            cubarium_voxel_flora::Trophic::Saprotroph => Food::CapTissue,
        }
    }

    /// The place on a face whose stand this food comes off ([`cubarium_voxel_flora::FaceLayer`]):
    /// cap tissue is the face's fungus, every other stand food its plant. A face may hold
    /// both, so a stand bite names its place by its food.
    pub const fn face_layer(self) -> cubarium_voxel_flora::FaceLayer {
        match self {
            Food::CapTissue => cubarium_voxel_flora::FaceLayer::Fungus,
            _ => cubarium_voxel_flora::FaceLayer::Plant,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Food::Litter => "litter",
            Food::CapTissue => "cap_tissue",
            Food::Carrion => "carrion",
            Food::Foliage => "foliage",
            Food::Film => "film",
            Food::Nectar => "nectar",
            Food::Fruit => "fruit",
            Food::Larva => "larva",
        }
    }
}

/// **What a lineage eats**: a set of [`Food`] classes, the lineage's
/// [`FounderPhysiology::diet`] (a knob; in TOML a list of food names,
/// `diet = ["litter", "cap_tissue", "carrion"]`).
///
/// The mouth offers each food in the set from its own source ([`body`]'s generalised
/// mouth): litter and carrion from the ground pool at the standing face, cap tissue from a
/// [`cubarium_voxel_flora::Trophic::Saprotroph`] stand, foliage from a
/// [`cubarium_voxel_flora::Trophic::Photo`] stand. The order of the list does not matter:
/// when several foods are at the mouth the richest offer wins, ties in [`Food::ALL`]
/// order.
///
/// Reach and permission are separate tests (audit §2): a glowcap cap standing in a
/// browser's band is reachable and is not food. [`Diet::accepts`] is the permission,
/// applied inside the one scan every mouth runs, so a stand a mouth may not eat is never
/// offered to it as taste either. [`Diet::ANY`] is the diagnostic and observer scan of
/// what physically stands in a band, a geometry question and not a diet one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(from = "Vec<Food>", into = "Vec<Food>")]
pub struct Diet {
    foods: [bool; Food::COUNT],
}

impl Diet {
    /// Every food class: accepts every stand.
    pub const ANY: Diet = Diet { foods: [true; Food::COUNT] };
    /// Nothing at all.
    pub const NONE: Diet = Diet { foods: [false; Food::COUNT] };

    /// The diet of one food.
    pub const fn only(food: Food) -> Diet {
        let mut foods = [false; Food::COUNT];
        foods[food.index()] = true;
        Diet { foods }
    }

    /// The diet of these foods.
    pub fn of(foods: &[Food]) -> Diet {
        let mut d = Diet::NONE;
        for f in foods {
            d.foods[f.index()] = true;
        }
        d
    }

    /// Whether `food` is in it.
    pub const fn eats(self, food: Food) -> bool {
        self.foods[food.index()]
    }

    /// Its foods, in [`Food::ALL`] order.
    pub fn foods(self) -> impl Iterator<Item = Food> {
        Food::ALL.into_iter().filter(move |f| self.eats(*f))
    }

    /// Whether this diet accepts a stand of a species with that income rule: a
    /// photosynthetic stand's tissue is [`Food::Foliage`], a saprotroph's
    /// [`Food::CapTissue`] ([`Food::of_stand`]).
    pub fn accepts(self, trophic: cubarium_voxel_flora::Trophic) -> bool {
        self.eats(Food::of_stand(trophic))
    }

    /// Whether any of its foods is a stand's tissue rather than a ground pool.
    pub fn eats_stands(self) -> bool {
        self.foods().any(|f| !f.is_pool())
    }
}

impl From<Vec<Food>> for Diet {
    fn from(foods: Vec<Food>) -> Diet {
        Diet::of(&foods)
    }
}

impl From<Diet> for Vec<Food> {
    fn from(d: Diet) -> Vec<Food> {
        d.foods().collect()
    }
}

/// The existing transition at which a young animal may leave an oversized group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispersalAt {
    /// Growth through the lineage's breeding body size. A pack young judged here stays while a
    /// grown member's place is free (VH-STAY), so pups wait at the den for a death to open one.
    #[default]
    Adult,
    /// A pack pup reaching its configured independence age.
    Independent,
}

/// Closed-world dispersal: only the young crossing its transition can leave.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dispersal {
    /// Switch: enable leaving an oversized group. Off for old configs and training.
    pub enabled: bool,
    /// Bodies: a transitioning young leaves when its group's established members plus
    /// itself exceed this. Dependent young (pack pups, not-yet-adult young) never count; at
    /// `adult` a pack counts only its grown members (body at or past `birth_body`).
    /// Zero has no special meaning; while enabled it allows no arriving young to stay.
    pub group_max: u32,
    /// Transition: `adult` (breeding size) or `independent` (pack pup age).
    pub at: DispersalAt,
}

/// **Herds**: the connected groups of `bodies` where two bodies belong together when a
/// chain of bodies each within `comfort_m` of the next joins them. Distance is horizontal,
/// x wrapping on a ring of `ring_m` metres, z not. Returns each body's herd label, the
/// index of the herd's first body in `bodies` (so labels follow input order).
///
/// Shared by dispersal (a loftstrider-style lineage's group is its herd) and the editor's
/// `thin` (herds are kept whole).
pub fn herd_labels(bodies: &[&Animal], comfort_m: f64, ring_m: impl Into<cubarium_voxel::WrapM>) -> Vec<usize> {
    let wrap = ring_m.into();
    let ring_m = wrap.x_m;
    let n = bodies.len();
    let mut label: Vec<usize> = (0..n).collect();
    fn root(label: &mut [usize], mut i: usize) -> usize {
        while label[i] != i {
            label[i] = label[label[i]];
            i = label[i];
        }
        i
    }
    for i in 0..n {
        for j in i + 1..n {
            let dx = (bodies[i].pose.x - bodies[j].pose.x).rem_euclid(ring_m);
            let dz = if wrap.z_m > 0.0 { wrap.delta((bodies[j].pose.x, bodies[j].pose.z), (bodies[i].pose.x, bodies[i].pose.z)).1 } else { bodies[i].pose.z - bodies[j].pose.z };
            if dx.min(ring_m - dx).hypot(dz) <= comfort_m {
                let (a, b) = (root(&mut label, i), root(&mut label, j));
                // The smaller index is the root, so a herd's label is its first body.
                label[a.max(b)] = a.min(b);
            }
        }
    }
    (0..n).map(|i| root(&mut label, i)).collect()
}

/// **CENSUS-PLUS: the census's intake and birth books** ([`Fauna::census_books`]), by lineage,
/// since construction or load: never saved, never compared with a saved ledger, and read by
/// no rule. Each counter only counts where the matter already moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CensusBooks {
    /// CENSUS-PLUS: raw food that entered a lineage's stomachs, dry kg, by [`Food`] class,
    /// over every path that swallows ([`crate::step::swallow`]: bites after spill, sips,
    /// fruit, larvae, a kill's first bite, a colonist's ration). A diagnostic only: no rule
    /// reads it (zero after a load).
    pub swallowed_by_founder_food: [[f64; Food::COUNT]; Founder::COUNT],
    /// CENSUS-PLUS: the leaf share of that by where the mouth took it, `[stand, field]` (a
    /// plant stand's foliage, or a ground-cover field cell's), dry kg after spill. A diagnostic.
    pub leaf_swallowed_by_founder_host: [[f64; 2]; Founder::COUNT],
    /// CENSUS-PLUS: the carrion share of `swallowed_by_founder_food` taken off a body that
    /// was killed by a strike ([`Departure::Killed`]): a killer's first bite and later bites
    /// of that body's remains, by the eater's lineage, dry kg. Live prey, as against
    /// scavenged carrion. A diagnostic.
    pub kill_swallowed_by_founder: [f64; Founder::COUNT],
    /// CENSUS-PLUS: live births (young out of a gestation, a litter or a pack's den birth) by
    /// lineage; hatchlings are [`Self::eggs_hatched_by_founder`]. A diagnostic.
    pub live_born_by_founder: [u64; Founder::COUNT],
}

/// Every unit of organic matter, mineral and energy that has crossed this layer's
/// boundary, and the counters of what happened.
///
/// The three currencies are the plant layer's ([`cubarium_voxel_flora::FloraLedger`]) and
/// mean the same thing. Internal moves — a bite becoming tissue, a reserve paying
/// maintenance, a parent paying for a newborn — never appear here.
///
/// **Two pairs of terms the brief did not name are here because the residuals do not close
/// without them.** An [`Command::IntroduceFounder`] creates an animal out of nothing, exactly as
/// the plant layer's `Seed` creates a founder stand, so it is booked `introduced_*_in`
/// the way that is booked `seeded_*_in`; and [`Command::Remove`] takes one out of the
/// world without a corpse, so it is booked `removed_*_out`. Both are named boundary flows
/// and neither is hidden.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FaunaLedger {
    /// Closed-world leavers per lineage, cumulative across saves like births.
    /// Their matter is counted in `deposited_*_out`, never `removed_*_out` or deaths.
    #[serde(default, with = "crate::keys::by_founder")]
    pub dispersed_by_founder: [u64; Founder::COUNT],
    /// BELLWING-LIFE: the nesting life's books ([`nesting::NestBooks`]).
    #[serde(default)]
    pub nesting: nesting::NestBooks,
    /// RS-SEAMS: the rimling's books ([`pods::RimlingBooks`]).
    #[serde(default)]
    pub rimling: pods::RimlingBooks,
    /// RS-SKEWGAZE: the skewgaze's books ([`skewgaze::SkewgazeBooks`]).
    #[serde(default)]
    pub skewgaze: skewgaze::SkewgazeBooks,
    /// THIRST-B: the wild thirst's books ([`wild_thirst::ThirstBooks`]): water from food, water
    /// drunk, deaths of thirst, by lineage.
    #[serde(default)]
    pub thirst: wild_thirst::ThirstBooks,
    /// Organic matter, mineral and energy taken out of the plant layer by
    /// [`cubarium_voxel_flora::Flora::take_foliage`], cumulative over every bite. The
    /// sum of the [`cubarium_voxel_flora::Taken`]s the withdrawals returned, to the bit,
    /// so these three **equal** the plant layer's `consumed_*_out` for a run in which
    /// this layer is the only consumer.
    pub eaten_organic_in: f64,
    pub eaten_mineral_in: f64,
    pub eaten_energy_in: f64,
    /// Organic matter respired: upkeep, motor work, digestion overflow, failed gestation,
    /// hunts, healing and provisioning loss. Undigested food goes to the gut instead.
    /// Mineral never crosses this boundary.
    ///
    /// Upkeep, motor, digestion, failed gestation, hunts and healing have split counters.
    /// Provisioning loss is included only in this total and the provisioning readouts,
    /// so the respiration splits alone do not sum to the total.
    pub respired_out: f64,
    /// The `respired_out` share that was basal upkeep.
    pub respired_maintenance_out: f64,
    /// The `respired_out` share that was the founder's paid motion.
    pub respired_motor_out: f64,
    /// The `respired_out` share that was digestion: absorbed matter that overflows the
    /// reserve, or that mineral cannot fund as tissue and the fuel store cannot hold.
    pub respired_digestion_out: f64,
    /// The `respired_out` share that was an **interrupted gestation**:
    /// `gestation_loss_fraction` of the escrow of a parent that could not pay its next
    /// instalment or died carrying one.
    pub respired_gestation_out: f64,
    /// The energy that left with it, at the density of the stock it left.
    pub heat_out: f64,
    /// REMAINS: organic matter the dead bodies' decomposition respired out of the system
    /// ([`remains::step`], the ground carrion's rule on a body), and the energy that left
    /// with it as heat. Their mineral is shed to the ground and booked `deposited_mineral_out`
    /// like any deposit; [`FaunaLedger::decomposed_mineral_shed`] is that share of it.
    #[serde(default)]
    pub decomposed_organic_out: f64,
    #[serde(default)]
    pub decomposed_energy_out: f64,
    /// The part of `deposited_mineral_out` the remains' decomposition shed (a readout).
    #[serde(default)]
    pub decomposed_mineral_shed: f64,
    /// Organic matter, mineral and energy handed back to the plant layer by
    /// [`cubarium_voxel_flora::Flora::deposit`]: a corpse as carrion, and excreted mineral
    /// as litter. Equal to the plant layer's `deposited_*_in` to the bit, for the same
    /// reason the `eaten_*` are.
    pub deposited_organic_out: f64,
    pub deposited_mineral_out: f64,
    pub deposited_energy_out: f64,
    /// What an introduction ([`Command::IntroduceFounder`], [`Command::BuryClutch`])
    /// created out of nothing.
    pub introduced_organic_in: f64,
    pub introduced_mineral_in: f64,
    pub introduced_energy_in: f64,
    /// What a [`Command::Remove`] — or an animal whose support face the terrain took away
    /// — removed without a corpse.
    pub removed_organic_out: f64,
    pub removed_mineral_out: f64,
    pub removed_energy_out: f64,
    /// Every animal this layer has created, introduced ones included: a counter, not a
    /// flux, and the source of [`Animal::id`]. `births − introduced` is how many were
    /// born here.
    pub births: u64,
    /// Animals born of a parent's reserve: a live birth out of a gestation escrow, and
    /// a hatchling out of an egg the parent paid for. `births − introduced == born`.
    pub born: u64,
    /// The `born` share that came out of an egg.
    pub hatched: u64,
    /// Gestations begun, and the ones that ended without a birth because the parent
    /// could not pay an instalment or died carrying the escrow. `opened − failed` is
    /// the number that reached term, once no gestation is still running.
    pub gestations_opened: u64,
    pub gestations_failed: u64,
    /// Clutches laid, and the eggs in them.
    pub clutches_laid: u64,
    pub eggs_laid: u64,
    /// Eggs lost with their site: the face was taken away or drowned, and the clutch
    /// went to carrion where it lay.
    pub eggs_lost: u64,
    /// Animals an [`Command::IntroduceFounder`] put into the world.
    pub introduced: u64,
    /// LATRINE: voids of a bowel past its capacity ([`Bowel::capacity`]), where the body stood:
    /// accidents. A count, not a flux (the matter is in `deposited_*_out` with every void).
    #[serde(default)]
    pub bowel_accidents: u64,
    /// Animals that died: starved below `body_min`, or drowned.
    pub deaths: u64,
    /// The **cause** each of those deaths was booked under, by [`Departure::index`]:
    /// `Starved`, `Drowned`, then `Removed`.
    ///
    /// Instrumentation, not a rule: nothing here changes when a body dies, only what the
    /// ledger can be asked afterwards. `deaths_by_cause[Starved] +
    /// deaths_by_cause[Drowned]` is exactly [`FaunaLedger::deaths`]
    /// ([`FaunaLedger::deaths_accounted`] asserts it), because every death books both at
    /// the same point. `deaths_by_cause[Removed]` is **not** in `deaths` and never was: a
    /// body an [`Command::Remove`] took, or one whose support face the terrain took away,
    /// left the world without dying and without a corpse ([`step`]'s step 1), and the
    /// census could not tell that apart from a death before this counter existed.
    ///
    /// A body that is at once below `body_min` and under drowning water is booked
    /// `Starved`: the starvation clause is the one the death rule reads first, and a
    /// cause counter must name the clause that fired, not adjudicate between two.
    /// `Dispersed` stays zero here: [`Self::departed`] reads its separate
    /// [`Self::dispersed_by_founder`] tally, where the dispersal path books it.
    #[serde(with = "crate::keys::by_departure")]
    pub deaths_by_cause: [u64; Departure::COUNT],
    /// The same three counters restricted to bodies that carry a lineage, indexed
    /// `[founder][cause]` in [`Founder::index`] and [`Departure::index`] order. A
    /// body with no lineage appears only in the totals above.
    /// For dispersal use [`Self::departed_founder`], which reads its separate tally.
    #[serde(with = "crate::keys::by_founder_departure")]
    pub deaths_by_founder_cause: [[u64; Departure::COUNT]; Founder::COUNT],
    /// Withdrawals that returned something.
    pub bites: u64,
    /// Bites and organic matter **by the plant species they came off**, indexed by
    /// [`cubarium_voxel_flora::Species::index`].
    ///
    /// The plant layer's `consumed_*` have no species in them; what a body ate depends on
    /// where its mouth was, so this is a measurement taken where the bite happens.
    #[serde(with = "cubarium_voxel_flora::keys::by_species")]
    pub bites_by_plant: [u64; cubarium_voxel_flora::Species::COUNT],
    #[serde(with = "cubarium_voxel_flora::keys::by_species")]
    pub eaten_by_plant: [f64; cubarium_voxel_flora::Species::COUNT],
    /// **Foliage bites by lineage and plant** (COLONY C4, colony plan §7): where a lineage's
    /// leaf bites land (the loftstrider's vaulttree, umbrellafrond and lanternberry columns).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_plant")]
    pub foliage_bites_by_founder_plant: [[u64; cubarium_voxel_flora::Species::COUNT]; Founder::COUNT],
    /// **THIRST-A: cured leaf swallowed by lineage**, dry kg cumulative (post-spill leaf off a
    /// cured stand or field cell, booked in `swallow_cured` whether wild thirst is on or off).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub cured_leaf_eaten_by_founder: [f64; Founder::COUNT],
    /// Local founder bites and the organic matter they actually **placed** into body
    /// and reserve or fuel, by lineage, indexed by [`Founder::index`].
    ///
    /// The same kind of measurement as `bites_by_plant`, taken at the other end of the
    /// transfer: what a lineage got, not what a species lost. `assimilated_by_founder`
    /// is the placed figure and not the bite's gross organic matter, because that is
    /// what became tissue or usable fuel — it is the same number the body's own `Self`
    /// `assimilated_intake` channel reports.
    #[serde(with = "crate::keys::by_founder")]
    pub bites_by_founder: [u64; Founder::COUNT],
    #[serde(with = "crate::keys::by_founder")]
    pub assimilated_by_founder: [f64; Founder::COUNT],
    /// N-POOL, by lineage, mineral units: digested protein N into the absorbed-N pool, and N
    /// the pool built into reserve tissue (with a bite's carbon or the fuel's). A diagnostic:
    /// no rule reads either.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub n_absorbed_by_founder: [f64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub n_built_by_founder: [f64; Founder::COUNT],
    /// Bites and the **gross** organic matter they took, by the [`Food`] class the
    /// mouth took them from.
    ///
    /// The third view of the same transfer, and the one the diets package needed: a
    /// shredder's bites split three ways say whether carrion and cap tissue are food it
    /// actually finds or only food it is permitted. `eaten_by_food` is gross, like
    /// `eaten_by_plant` and unlike `assimilated_by_founder`, so it sums to
    /// `eaten_organic_in` plus [`FaunaLedger::eaten_remains_organic`] over every bite this
    /// layer took.
    #[serde(with = "crate::keys::by_food")]
    pub bites_by_food: [u64; Food::COUNT],
    #[serde(with = "crate::keys::by_food")]
    pub eaten_by_food: [f64; Food::COUNT],
    /// REMAINS: organic matter bitten off dead bodies (a transfer inside this layer, in
    /// `eaten_by_food`'s carrion and not in `eaten_organic_in`).
    #[serde(default)]
    pub eaten_remains_organic: f64,
    /// Living fungal mycelium withdrawn by lineage, included in CapTissue intake.
    #[serde(with = "crate::keys::by_founder")]
    pub eaten_mycelium_by_founder: [f64; Founder::COUNT],
    /// Raw organic matter withdrawn by founder and food, before any bite spillage.
    #[serde(with = "crate::keys::by_founder_food")]
    pub eaten_by_founder_food: [[f64; Food::COUNT]; Founder::COUNT],
    /// A founder body's bites by lineage **and** food class (roster R1's measure: which
    /// of its foods a lineage actually takes, when two lineages share one). Founder
    /// bites only, so each row sums to [`FaunaLedger::bites_by_founder`].
    #[serde(with = "crate::keys::by_founder_food")]
    pub bites_by_founder_food: [[u64; Food::COUNT]; Founder::COUNT],
    /// Steps taken, one voxel each.
    pub steps: u64,
    /// Movement counters, per lineage: walls climbed to the top and
    /// cliffs climbed to the foot (each counted once, on arrival); ticks spent on a face
    /// and ticks alive, so the share of time on walls is the one over the other; and
    /// sweeps that moved the standing layer up or down a ledge.
    #[serde(with = "crate::keys::by_founder")]
    pub wall_ascents_by_founder: [u64; Founder::COUNT],
    #[serde(with = "crate::keys::by_founder")]
    pub wall_descents_by_founder: [u64; Founder::COUNT],
    #[serde(with = "crate::keys::by_founder")]
    pub wall_ticks_by_founder: [u64; Founder::COUNT],
    #[serde(with = "crate::keys::by_founder")]
    pub founder_ticks_by_founder: [u64; Founder::COUNT],
    #[serde(with = "crate::keys::by_founder")]
    pub ledges_up_by_founder: [u64; Founder::COUNT],
    #[serde(with = "crate::keys::by_founder")]
    pub ledges_down_by_founder: [u64; Founder::COUNT],
    /// GAIT: ticks spent sprinting (a forward above cruise delivered), and the times a body
    /// sprinted itself out (winded), by lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub sprint_ticks_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub winded_by_founder: [u64; Founder::COUNT],
    /// DROP: jumps down past the step by a trapped body, their metres summed, and the wound
    /// they added summed, by lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub drops_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub drop_m_by_founder: [f64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub drop_wound_by_founder: [f64; Founder::COUNT],
    /// VH-ISLE: scrambles by a trapped body onto a node of its route graph beside it
    /// ([`RouteGraph::scramble_way`]), by lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub scrambles_by_founder: [u64; Founder::COUNT],
    /// Predation (`design/predation-and-flight-2026-09-28.md` §2.3), by the **striker's**
    /// lineage: strikes begun, and contacts resolved as a hit or a dodge.
    #[serde(with = "crate::keys::by_founder")]
    pub strikes_by_founder: [u64; Founder::COUNT],
    #[serde(with = "crate::keys::by_founder")]
    pub hits_by_founder: [u64; Founder::COUNT],
    #[serde(with = "crate::keys::by_founder")]
    pub dodges_by_founder: [u64; Founder::COUNT],
    /// **The patrol's readouts** (the detritus web D2; counters only, no rule reads them).
    /// Strikes begun, by the **prey's** lineage (any striker).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub strikes_on_by_founder: [u64; Founder::COUNT],
    /// Seconds of contact a patrolling hunter had with size-eligible prey of each lineage
    /// (seen or felt): the locally available prey its kills are read against.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub hunt_encounter_s_by_prey: [f64; Founder::COUNT],
    /// Controller samples a patroller spent waiting still on a patch, walking to one, and
    /// engaged with a prey it saw or felt.
    #[serde(default)]
    pub hunt_wait_samples: u64,
    #[serde(default)]
    pub hunt_travel_samples: u64,
    #[serde(default)]
    pub hunt_engaged_samples: u64,
    /// Patches left fruitless (a wait with nothing, or a walk given up), and patches
    /// chosen at random (exploration) or by the search image.
    #[serde(default)]
    pub hunt_fruitless: u64,
    #[serde(default)]
    pub hunt_explored: u64,
    #[serde(default)]
    pub hunt_chosen: u64,
    /// (HUNTER-MEAL) Controller samples a hungry hunter spent going to a usable carcass out
    /// of its mouth's reach, and at one (the meal step's answers).
    pub hunt_meal_walk_samples: u64,
    pub hunt_meal_eat_samples: u64,
    /// Strikes withheld because the striker's mouth was over a usable carcass.
    pub hunt_strikes_withheld: u64,
    /// Patch squares with food a patroller passed over as off its walking route.
    pub hunt_unreachable_squares: u64,
    /// Patch choices made with the patroller off its route graph (main's rule then).
    pub hunt_off_route: u64,
    /// Kills a patroller remembered as a productive place.
    pub hunt_productive_kills: u64,
    /// (D2b) Seconds of contact a patroller had with prey of each lineage that its attack
    /// choice declined (met, seen or felt, and passed over), and strikes begun by a
    /// patroller on a prey its choice did not accept (only with
    /// [`HuntConfig::strike_chosen_only`] off: the opportunistic strike).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub hunt_declined_s_by_prey: [f64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub strikes_unchosen_by_prey: [u64; Founder::COUNT],
    /// Wound units healed, by the healed body's lineage (§2.4).
    #[serde(with = "crate::keys::by_founder")]
    pub healed_by_founder: [f64; Founder::COUNT],
    /// Carrion taken by each lineage's mouths, gross organic matter: who ate the carcasses.
    #[serde(with = "crate::keys::by_founder")]
    pub eaten_carrion_by_founder: [f64; Founder::COUNT],
    /// (CHECK-DIET) Carrion withdrawn by `[eater][carcass]` lineage, raw organic matter
    /// before any bite spillage (as [`FaunaLedger::eaten_by_founder_food`]): whose bodies
    /// each lineage ate. A bite of a carrion pool with no carcass record is not here, so a
    /// row sums to at most the eater's carrion in `eaten_by_founder_food`. A diagnostic
    /// only: skipped in the positional save so old worlds load unchanged, zero after a load.
    #[serde(skip)]
    pub eaten_carrion_by_founder_prey: [[f64; Founder::COUNT]; Founder::COUNT],
    /// The `respired_out` share that was a **hunt**: strikes and a lit lure.
    pub respired_hunt_out: f64,
    /// The `respired_out` share that was **healing** a wound.
    pub respired_heal_out: f64,
    /// Eggs laid and hatched, by lineage.
    #[serde(with = "crate::keys::by_founder")]
    pub eggs_laid_by_founder: [u64; Founder::COUNT],
    #[serde(with = "crate::keys::by_founder")]
    pub eggs_hatched_by_founder: [u64; Founder::COUNT],
    /// Dormant eggs whose viability ran out (or whose upkeep took them below a hatchling),
    /// gone to the litter of their face (§2.13).
    pub eggs_died: u64,
    /// Eggs a [`Command::BuryClutch`] put into the world (a founding bank or the viewer's
    /// key), booked `introduced_*_in`.
    pub eggs_buried: u64,
    /// Parasite hatchlings: eggs that hatched onto a host (riders attached, cumulative),
    /// riders that dropped off at their detach size, and riders freed by their host's
    /// departure (any cause).
    pub riders_attached: u64,
    pub rider_dropoffs: u64,
    pub riders_freed: u64,
    /// Larvae removed by grooming, cumulative by groomer and rider lineage respectively.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub groomed_by_groomer: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub groomed_by_rider: [u64; Founder::COUNT],
    /// **Flight** (F1): nectar sips by source, `[bloomcrown stand, latticevine face]`.
    #[serde(default)]
    pub sips_by_bloom: [u64; 2],
    /// **The per-bloom sip ledger** (POLLINATION, 2026-10-22): nectar sips by the kind of bloom,
    /// in [`SipKind::ALL`] order — `[bloomcrown, lanternberry, latticevine bloom, any other
    /// stand]`.
    #[serde(default)]
    pub sips_by_kind: [u64; SipKind::COUNT],
    /// Landings by perch kind, in [`PerchKind::ALL`] order.
    #[serde(default)]
    pub landings_by_perch: [u64; 4],
    /// Paid takeoffs, and drops: a lost perch a flyer could not pay to leave.
    #[serde(default)]
    pub takeoffs: u64,
    #[serde(default)]
    pub drops: u64,
    /// The `respired_motor_out` share that was **flight**: seconds aloft beyond basal,
    /// lift work and takeoffs.
    #[serde(default)]
    pub respired_flight_out: f64,
    /// **Gliders** (F3): fruit eaten by source, organic, `[stand fruit, latticevine
    /// fruit]` (a share of `eaten_by_food[fruit]`), and the bites.
    #[serde(default)]
    pub fruit_eaten_by_source: [f64; 2],
    #[serde(default)]
    pub fruit_bites_by_source: [u64; 2],
    /// NUTS: stand fruit eaten by the species it came off, organic, indexed by
    /// [`cubarium_voxel_flora::Species::index`] (a share of `fruit_eaten_by_source[0]`).
    #[serde(default)]
    #[serde(with = "cubarium_voxel_flora::keys::by_species")]
    pub fruit_eaten_by_plant: [f64; cubarium_voxel_flora::Species::COUNT],
    /// Glides started by choice (off a ledge, a crown or a vine), and forced ones (a lost
    /// perch or hold).
    #[serde(default)]
    pub glides: u64,
    #[serde(default)]
    pub glides_forced: u64,
    /// Stem and vine climbs started.
    #[serde(default)]
    pub climbs: u64,
    /// Gut seeds voided, organic, by source (`[stand, latticevine]`), and the voids.
    /// Both sources use their seed banks, falling back to litter if a deposit is rejected.
    #[serde(default)]
    pub seeds_voided_by_source: [f64; 2],
    #[serde(default)]
    pub seed_voids: u64,
    /// **Provisioning** (roster R3): organic matter adults at a den passed out of their
    /// reserves to pups, and what the pups received of it (`provision_efficiency` of it;
    /// the rest is respired, inside `respired_out`).
    #[serde(default)]
    pub provision_given_organic: f64,
    #[serde(default)]
    pub provision_received_organic: f64,
    /// **The pack tactic** (roster R3): pack chases begun (a member set a pack target),
    /// and those that ended with the target dead and its carrion on its face.
    #[serde(default)]
    pub pack_chases: u64,
    #[serde(default)]
    pub pack_chase_kills: u64,
    /// **The pack's senses** (VEILHOUND-SEARCH, SENSES-CORE): chases begun on a prey sensed
    /// by each of `[sight, hearing, tremor, smell]` ([`crate::perception::MODALITIES`]) — a
    /// prey seen and heard counts under both, so the entries need not sum to the chases;
    /// draws begun (the leader set out toward a new prey beyond its reach, or up its prey's
    /// scent, counted under smell) by the same; chases begun while drawn; controller samples
    /// of a hungry adult (wanting food or in an emergency) under the pack tactic, and of
    /// those the samples spent leading a draw and following its leader.
    #[serde(default)]
    pub pack_chases_by_sense: [u64; 4],
    #[serde(default)]
    pub pack_draws_by_sense: [u64; 4],
    /// **The hunt funnel** (SENSES-CORE), per `[hunter][prey]` lineage and stage
    /// ([`crate::perception::FUNNEL_STAGES`]: sensed, approached, struck, killed, eaten):
    /// a hunter's detections of a prey, its setting out after one (a pack target or a draw,
    /// a patrol's engage), each strike begun, each kill, and its first bite of a carcass.
    /// Sensed, approached and eaten count **episodes**: once per hunter and prey (carcass),
    /// again only after the pursuit's memory without it ([`crate::perception::Percept::first`]).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_founder")]
    pub funnel: [[[u64; 5]; Founder::COUNT]; Founder::COUNT],
    /// The perception core's cost (SENSES-CORE): remote sensings run, pairs weighed (one
    /// terrain ray each) and the cells those rays crossed.
    #[serde(default)]
    pub percept_sensings: u64,
    #[serde(default)]
    pub percept_pairs: u64,
    #[serde(default)]
    pub percept_ray_cells: u64,
    /// Pack targets given up because no member had sensed them within the pursuit's memory
    /// ([`PerceptionConfig::give_up_s`]).
    #[serde(default)]
    pub pack_targets_lost: u64,
    /// **The prey choice's readouts** (PACK-TUNE): pack targets broken off in a chase (their
    /// prospect under `Pack::break_off_below`), and sensed takeable prey a pack declined at a
    /// choice for a prospect under `Pack::select_min_prospect` (one count per body per choice).
    #[serde(default)]
    pub pack_break_offs: u64,
    #[serde(default)]
    pub pack_declined: u64,
    /// **CHURN**: pack targets given up for a better one (past `Pack::switch_margin`).
    #[serde(default)]
    pub pack_switches: u64,
    /// **VH-TACTICS** readouts: tests begun, tests that ended in a commitment, hunts given up
    /// (a test broken off or a chase given up), strikes on a substituted young body, and
    /// lunges that met a body before their prey (taken by it or blocked).
    #[serde(default)]
    pub hound_tests: u64,
    #[serde(default)]
    pub hound_test_commits: u64,
    #[serde(default)]
    pub hound_give_ups: u64,
    /// **HOUND-KICKS: the pack's hunts and standoffs, by the prey's lineage** (topic 8's
    /// standoff readout, [`Founder::index`]). A pack's hunt on a lineage begins when one of its
    /// hounds takes a body of it (a test or a chase) while no packmate holds one, and ends when
    /// the last of them drops it; it ends in a **standoff** when that last drop is a give-up (a
    /// test broken off or a chase given up). One count per hunt, not per hound (`hound_give_ups`
    /// counts each hound's). Read by no rule. A diagnostic only: skipped in the positional save
    /// so saved worlds load unchanged, the counters reset to zero at a load.
    #[serde(skip)]
    pub pack_hunts_by_prey: [u64; Founder::COUNT],
    #[serde(skip)]
    pub pack_standoffs_by_prey: [u64; Founder::COUNT],
    /// **SCENT-CARRION readouts**: controller samples a hunter walked a carrion trail
    /// ([`crate::HuntConfig::carrion_scent`]), trails that brought a carcass into its scan, and
    /// trails given up. Read by no rule. Diagnostics: skipped in the positional save, reset at
    /// a load.
    #[serde(skip)]
    pub carrion_trail_samples: u64,
    #[serde(skip)]
    pub carrion_trail_finds: u64,
    #[serde(skip)]
    pub carrion_trail_give_ups: u64,
    #[serde(default)]
    pub hound_substitutions: u64,
    #[serde(default)]
    pub lunges_blocked: u64,
    /// **LS-DEFEND** readouts: controller samples that held a defence intent (by the
    /// loftstrider menu's index, [`intent::LOFTSTRIDER`]), kicks landed on a body by the
    /// kicker's lineage, and kick-backs a landed bite drew.
    #[serde(default)]
    pub defence_samples: [u64; intent::MAX_MENU],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub kicks_landed_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    pub kick_backs: u64,
    /// **LS-CALM** readout (no rule reads it): of the kicks landed, those whose target was
    /// hunting by its own bookkeeping when the kick landed (its tactical memory holds a target,
    /// a test, stalk or chase, or a strike is under way), by the kicker's lineage. The rest
    /// landed on a body resting, walking off or home. Session counters like
    /// `pack_hunts_by_prey`: not saved, so saved worlds load unchanged and they reset to zero at
    /// a load.
    #[serde(skip)]
    pub kicks_at_hunters_by_founder: [u64; Founder::COUNT],
    /// **STRIKE**: member samples steered by the close-in ([`Pack::close_in_m`]); of them,
    /// steps off from a prey inside the outline and pivots to face one; and chases broken off
    /// as out of reach (no face beside the target puts it in the jaw band).
    #[serde(default)]
    pub pack_close_in_samples: u64,
    #[serde(default)]
    pub pack_step_offs: u64,
    #[serde(default)]
    pub pack_pivots: u64,
    #[serde(default)]
    pub pack_out_of_reach: u64,
    /// **The ground responses' readouts** (S2, [`vigil::VigilLedger`]).
    #[serde(default)]
    pub vigil: VigilLedger,
    #[serde(default)]
    pub pack_draw_chases: u64,
    #[serde(default)]
    pub pack_hungry_samples: u64,
    #[serde(default)]
    pub pack_draw_lead_samples: u64,
    #[serde(default)]
    pub pack_draw_follow_samples: u64,
    /// **Light and flight** (S3, [`crate::light`]), per lineage: inspections begun by
    /// beacon kind (`[flower, glowcap, lure]`, [`BeaconKind`]) and those that failed (marked
    /// "no reward here"); controller samples spent evading a looming shadow, turned from a
    /// moving light, steered by a beacon, and led up the nectar smell.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_beacon")]
    pub beacon_visits: [[u64; BeaconKind::COUNT]; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_beacon")]
    pub failed_visits: [[u64; BeaconKind::COUNT]; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub loom_samples: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub repel_samples: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub beacon_samples: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub scent_led_samples: [u64; Founder::COUNT],
    /// Kills of a prey drawn to a lure when struck (inspecting one, or a lure its brightest
    /// still beacon), by prey lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub lure_kills: [u64; Founder::COUNT],
    /// **S3b readouts** ([`crate::light`]): a flyer's controller samples by what its light
    /// steer did ([`crate::light::LightMode`]), the time budget; approaches given up because
    /// the body stalled short of the beacon; inspections that ended in a sip, by beacon kind;
    /// and kills, `[killer][prey]`, of a prey still naive about cyan (its cyan expectation at
    /// least half its innate value) when it died.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_light")]
    pub light_budget: [[u64; light::LightMode::COUNT]; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub stalled_visits: [u64; Founder::COUNT],
    /// FINDINGS-FIX: open inspections closed as failed because the body flew away from them
    /// (beyond `visit_m` + `visit_leave_m`), by beacon kind; also counted in `failed_visits`.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_beacon")]
    pub left_visits: [[u64; BeaconKind::COUNT]; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_beacon")]
    pub sipped_visits: [[u64; BeaconKind::COUNT]; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_founder")]
    pub naive_kills: [[u64; Founder::COUNT]; Founder::COUNT],
    /// Lanternjaws that left a carcass to a body that hunts them (roster R3, the yield).
    #[serde(default)]
    pub carcass_yields: u64,
    /// A pack breeder's litters born, and the pups in them (roster R3).
    #[serde(default)]
    pub litters: u64,
    #[serde(default)]
    pub pups_born: u64,
    /// Pups that came of age (reached [`Pack::independence_age_s`] alive) and joined their
    /// pack (LIFE-HISTORY).
    #[serde(default)]
    pub pups_independent: u64,
    /// BONDS stage 1: identified scent marks laid ([`marks::MarkField::lay`]).
    #[serde(default)]
    pub marks_laid: u64,
    /// BONDS stage 1: pairings made (two mate slots written by the pairing claim).
    #[serde(default)]
    pub pairings: u64,
    /// BONDS stage 1: dens a body adopted, chose or settled (its own den set or moved).
    #[serde(default)]
    pub dens_taken: u64,
    /// BONDS stage 1: dens forgotten (not slept at for `social.den_forget_days`).
    #[serde(default)]
    pub dens_forgotten: u64,
    /// BONDS P4: meetings begun ([`pack::tactics::Meeting`]: a hound facing a grown non-packmate
    /// within `meet_m`), yields, chases begun and fights begun (in touch after the display),
    /// each counted by the hound that took the step.
    #[serde(default)]
    pub meetings: u64,
    #[serde(default)]
    pub meeting_yields: u64,
    #[serde(default)]
    pub meeting_chases: u64,
    #[serde(default)]
    pub meeting_fights: u64,
    /// BONDS-RIVAL-MEAT3: meetings that ended in a draw (both sides yielded; booked once, by
    /// the second to yield, [`pack::tactics::Meeting::keep_off`]).
    #[serde(default)]
    pub meeting_draws: u64,
    /// BONDS-CARRIER ([`pack::provision`], `pack.tactics.feed_carrier`): transfers into a grown
    /// packmate carrying a litter at the den, one per giver, carrier and tick it was fed, by
    /// either path (regurgitation or the reserve fallback); and the organic matter the carriers
    /// received by them (after the fallback's efficiency). A carrier lying up with its wound
    /// counts here too, and (BONDS-STAY) a nursing mother fed by the same rule
    /// ([`pack::nursing`]).
    #[serde(default)]
    pub carrier_feeds: u64,
    #[serde(default)]
    pub carrier_fed_organic: f64,
    /// Conceptions a breeding season refused (outside the window, or the year's litters
    /// used), counted once per refused tick a ready body waited (LIFE-HISTORY).
    #[serde(default)]
    pub season_waits: u64,
    /// **A pup's income by source** (PUP), organic units: raw food pups swallowed by their own
    /// bites (a feast at the den), and raw food regurgitated into pups by a giver at or above
    /// its lineage's `provision_reserve_fraction` (`_surplus`) or below it (`_lean`). The
    /// reserve fallback is `provision_received_organic`; the birth stores are the litters'
    /// parcels (`pups_born` × the package).
    #[serde(default)]
    pub pup_swallowed_organic: f64,
    #[serde(default)]
    pub pup_regurgitated_surplus: f64,
    #[serde(default)]
    pub pup_regurgitated_lean: f64,
    /// Basal upkeep the pups paid (PUP), organic units.
    #[serde(default)]
    pub pup_upkeep_organic: f64,
    /// Pups that died as pups (PUP): starved, and by any other cause.
    #[serde(default)]
    pub pups_starved: u64,
    #[serde(default)]
    pub pups_lost_other: u64,
    /// Ticks an adult at the den held raw food and a pup there begged, but its condition kept
    /// the meal (PUP, [`Pack::regurgitate_reserve_fraction`]).
    #[serde(default)]
    pub provision_withheld_ticks: u64,
    /// **The minimal gut's books** (repair 2 item 10). Raw food into stomachs (every bite,
    /// after any spill), out of them by digestion (into assimilation, egesta and the
    /// unfunded share's respiration), moved stomach to stomach by regurgitation (inside
    /// the layer, so it nets to zero), and leaving with a body that died or was removed.
    /// `swallowed − digested − stomach_out` is the change in what stomachs hold over the
    /// layer's life **less the founding stock**: a founder's `s0` stomach and any stomach
    /// food a test or tool introduces are booked `introduced_*_in`, not swallowed, so a
    /// diagnostic of the stomach stock adds them (or, like the books test, starts from a
    /// measured baseline).
    #[serde(default)]
    pub swallowed: Taken,
    /// **Colony P1 (CONTRACT): the part of `swallowed` that came from colony stock** — a
    /// colonist fed from a store at the colony's Commit (`ColonyLane::feed`). A labelled subset
    /// of `swallowed` (booked there too, by the same `swallow`) and, unlike the rest of it, a
    /// **boundary inflow**: the colony layer's stock is not this layer's, so it enters
    /// [`FaunaLedger::expected_organic`] and its siblings, and equals the colony's `eaten_out`
    /// to the bit (the staged audit's cross-layer equality).
    #[serde(default)]
    pub swallowed_colony: Taken,
    /// **REMAINS: dead bodies butchered** for the colony's stock (`ColonyLane::take_remains`):
    /// matter out of this layer, the colony's `from_fauna`.
    #[serde(default)]
    pub butchered_out: Taken,
    #[serde(default)]
    pub digested: Taken,
    #[serde(default)]
    pub regurgitated: Taken,
    #[serde(default)]
    pub stomach_out: Taken,
    /// What riders took out of their hosts ([`FaunaConfig::parasite_take_body_per_day`]),
    /// organic: a transfer inside the layer.
    #[serde(default)]
    pub parasite_taken_organic: f64,
    /// **Meals**: feeding bouts completed (the eating latch's full event), by lineage and
    /// [`BoutKind`] in [`BoutKind::ALL`] order, and their summed durations in ticks.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_bout")]
    pub meals_by_founder_kind: [[u64; BoutKind::COUNT]; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder_bout")]
    pub meal_ticks_by_founder_kind: [[u64; BoutKind::COUNT]; Founder::COUNT],
    /// Sleepers the emergency latch woke (it went on while the body was asleep), by lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub emergency_wakes_by_founder: [u64; Founder::COUNT],
    /// Sleep flips — a change of [`State::Asleep`] either way — by lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub sleep_flips_by_founder: [u64; Founder::COUNT],
    /// Bodies that grew through their lineage's `birth_body`, and their summed ages then,
    /// ticks: the measured maturation time.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub matured_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub maturation_ticks_by_founder: [u64; Founder::COUNT],
    /// Raw food swallowed and digested (organic), by lineage (repair 3's measure).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub swallowed_by_founder: [f64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub digested_by_founder: [f64; Founder::COUNT],
    /// Sip attempts with the eating latch on and `feed` held but no bloom in the mouth's
    /// reach, by lineage (repair 3's measure: a flyer's reach failures).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub sip_misses_by_founder: [u64; Founder::COUNT],
    /// **Spend by lineage** (the search rebase's balance measures; counters only, no
    /// rule reads them), organic. Upkeep paid, the sleep factor applied.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub upkeep_by_founder: [f64; Founder::COUNT],
    /// Motor paid: walking, flying, climbing, and a hunter's lure and strike costs.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub motor_by_founder: [f64; Founder::COUNT],
    /// Structure built out of the reserve (growth).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub growth_by_founder: [f64; Founder::COUNT],
    /// Reproduction invested: gestation instalments into an escrow, and clutches laid.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub reproduction_by_founder: [f64; Founder::COUNT],
    /// Provisioning given by the giver's lineage: reserve transferred to young, and raw
    /// food regurgitated into their stomachs (raw organic).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub provision_by_founder: [f64; Founder::COUNT],
    /// **Nursing** (SP-NURSE, [`crate::nurse`]) by the mother's lineage: organic matter mothers
    /// passed out of their reserves to their dependent young (also inside
    /// `provision_by_founder`), and what the young received of it (`nurse_efficiency` of it;
    /// the rest is respired, inside `respired_out`).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub nursed_given_by_founder: [f64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub nursed_received_by_founder: [f64; Founder::COUNT],
    /// What riders took out of hosts of this lineage (the host's loss).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub rider_take_lost_by_founder: [f64; Founder::COUNT],
    /// Ticks a free founder body was awake with its eating latch on ("wanting"), and the
    /// ticks it spent eating: each bite swallowed credits its controller interval's
    /// ticks (a bite covers one interval).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub wanting_ticks_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub eating_ticks_by_founder: [u64; Founder::COUNT],
    /// Ticks a free founder body was awake, latch on or off (the sated share's
    /// denominator).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub awake_ticks_by_founder: [u64; Founder::COUNT],
    /// **The detritus web's readouts** (2026-10-05; counters only, no rule reads them).
    /// Ticks a free founder body was alive, asleep or awake: the awake share's denominator.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub alive_ticks_by_founder: [u64; Founder::COUNT],
    /// Awake ticks a dark-active body owed to the dark at its face: the daylight was at or
    /// above the day line, so a nocturnal body would have slept.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub dark_awake_ticks_by_founder: [u64; Founder::COUNT],
    /// **RHYTHMS-CADENCE readouts** (counters only, no rule reads them): ticks a free founder
    /// body was alive with the sun up, and awake with the sun up (the night's are the totals
    /// above less these); rest bouts begun (a leaning); sleepers woken by an alarm.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub alive_day_ticks_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub awake_day_ticks_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub rest_bouts_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub alarm_wakes_by_founder: [u64; Founder::COUNT],
    /// CALLS-REST ([`sleep`]): ticks asleep in light rest and in deep sleep, and deep bouts
    /// begun, by lineage (a lineage without light rest counts every sleeping tick deep).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub light_rest_ticks_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub deep_sleep_ticks_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub deep_bouts_by_founder: [u64; Founder::COUNT],
    /// CALLS-REST (`rhythm::wakes`): sleepers woken by a heeded call, and light resters woken
    /// by a pressing threat they sensed (a footfall's wake counts in `alarm_wakes_by_founder`).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub call_wakes_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub sight_wakes_by_founder: [u64; Founder::COUNT],
    /// Ticks a heuristic walker was paced (searching or foraging on its own steering, moving
    /// faster than a stay on food, not fleeing) and, of them, paused ([`crate::Cadence`]).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub paced_ticks_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub paused_ticks_by_founder: [u64; Founder::COUNT],
    /// Controller samples in which a body driven by its heuristic held still to feed (feed
    /// on, forward at most the teachers' `forage_stay_forward`): the stay-on-food reflex.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub feed_still_ticks_by_founder: [u64; Founder::COUNT],
    /// Clutches laid, by lineage (eggs over clutches is the mean clutch).
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub clutches_by_founder: [u64; Founder::COUNT],
    /// **Replacement**: bodies born in the world that laid their first clutch (or bore
    /// their first young), and the ages they did it at, summed, ticks — the hatch to
    /// first clutch time.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub first_clutches_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub first_clutch_age_ticks_by_founder: [u64; Founder::COUNT],
    /// Layings the nest-site brake refused ([`Reproduction::nest_crowd_max`]), events.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub nest_refusals_by_founder: [u64; Founder::COUNT],
    /// VINE-C: clutches laid on a latticevine face ([`EggSite::Vine`]), by lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub vine_clutches_by_founder: [u64; Founder::COUNT],
    /// SEEDPORTER-POLLEN: vine flower visits by contact — open flowers a body that carries
    /// pollen ([`FounderPhysiology::pollen_by_contact`]) touched as it moved, bringing pollen
    /// from another flower — by lineage. Each is also one of the plant layer's
    /// `flower_visits`; the rest of those are sip visits.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub contact_visits_by_founder: [u64; Founder::COUNT],
    /// VINE-C: controller samples a vine nester, ready to lay, held at a nest site, and flew
    /// toward one it found ([`crate::Flight::nest_search_m`]), by lineage. Diagnostics.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub nest_holds_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub nest_searches_by_founder: [u64; Founder::COUNT],
    /// Layings or conceptions the body ceiling compute guard refused
    /// ([`FaunaConfig::lineage_body_ceiling`]), events. Any is a failure of the brakes.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub ceiling_refusals_by_founder: [u64; Founder::COUNT],
    /// Eggs lost before hatching (face gone, flooded), by lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub eggs_lost_by_founder: [u64; Founder::COUNT],
    /// **Shore eggs drowned** (SNAIL-LAND): under standing water past `egg_drown_s`, to
    /// the litter of their face, by lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub eggs_drowned_by_founder: [u64; Founder::COUNT],
    /// ... and dried: on ground drier than `egg_dry_moisture` past `egg_dry_s`.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub eggs_dried_by_founder: [u64; Founder::COUNT],
    /// **AMPHIBIOUS-SNAIL readouts** (counters only): ticks an amphibious body was alive,
    /// `[day, night][in water, ashore]` (day: daylight at or above the day line, or the
    /// clock off), and retractions begun.
    #[serde(default)]
    pub amphibious_ticks: [[u64; 2]; 2],
    #[serde(default)]
    pub retracts: u64,
    /// Organic matter an amphibious body assimilated while ashore (its share of
    /// `assimilated_by_founder`).
    #[serde(default)]
    pub ashore_assimilated: f64,
    /// **FLUSH** (HUNT-ESCAPE, [`crate::flush`]): escape bursts begun, by the flyer's lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub flushes_by_founder: [u64; Founder::COUNT],
    /// ...and strikes whose jaw closed on air because their prey had flushed from it, by
    /// the prey's lineage.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub flush_escapes_by_founder: [u64; Founder::COUNT],
    /// **The counter-strike** (HUNT-ESCAPE, [`crate::Counter`]): answers that reached the
    /// attacker, by the answering lineage, and the wound they dealt.
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub counters_by_founder: [u64; Founder::COUNT],
    #[serde(default)]
    #[serde(with = "crate::keys::by_founder")]
    pub counter_wound_by_founder: [f64; Founder::COUNT],
    /// **The larva field's books** (LARVA, [`larva::LarvaLedger`]).
    #[serde(default)]
    pub larva: larva::LarvaLedger,
    /// **The colonies' books** (COLONY, [`colony::ColonyLedger`]).
    #[serde(default)]
    pub colony: colony::ColonyLedger,
}

impl FaunaLedger {
    /// How many bodies left this way, whatever lineage they carried.
    pub fn departed(&self, cause: Departure) -> u64 {
        match cause {
            Departure::Dispersed => self.dispersed_by_founder.iter().sum(),
            _ => self.deaths_by_cause[cause.index()],
        }
    }

    /// How many bodies of one lineage left this way.
    pub fn departed_founder(&self, founder: Founder, cause: Departure) -> u64 {
        match cause {
            Departure::Dispersed => self.dispersed_by_founder[founder.index()],
            _ => self.deaths_by_founder_cause[founder.index()][cause.index()],
        }
    }

    /// The death causes, summed: equal to [`FaunaLedger::deaths`] for any ledger this
    /// layer produced, which is the instrumentation's own invariant.
    pub fn deaths_accounted(&self) -> u64 {
        Departure::ALL
            .iter()
            .filter(|d| d.is_death())
            .map(|d| self.departed(*d))
            .sum()
    }

    pub fn expected_organic(&self) -> f64 {
        self.introduced_organic_in + self.eaten_organic_in + self.swallowed_colony.organic
            - self.respired_out
            - self.decomposed_organic_out
            - self.deposited_organic_out
            - self.removed_organic_out
            - self.butchered_out.organic
    }

    pub fn expected_mineral(&self) -> f64 {
        self.introduced_mineral_in + self.eaten_mineral_in + self.swallowed_colony.mineral
            - self.deposited_mineral_out
            - self.removed_mineral_out
            - self.butchered_out.mineral
    }

    pub fn expected_energy(&self) -> f64 {
        self.introduced_energy_in + self.eaten_energy_in + self.swallowed_colony.energy
            - self.heat_out
            - self.decomposed_energy_out
            - self.deposited_energy_out
            - self.removed_energy_out
            - self.butchered_out.energy
    }
}

/// Read-only access for drawing, inspection and a harness.
#[derive(Clone, Copy, Debug)]
pub struct FaunaView<'a> {
    pub config: &'a FaunaConfig,
    pub tick: u64,
    /// Sorted by [`Animal::id`], which never changes: an animal keeps its place in this
    /// slice for its whole life, whatever it walks over.
    pub animals: &'a [Animal],
    /// The clutches standing in the world, in the order they were laid. Not animals:
    /// stationary paid packages this layer still owns until they hatch.
    pub clutches: &'a [Clutch],
    /// The larva field (LARVA): young this layer owns on their hosts' leaves.
    pub larvae: &'a larva::LarvaField,
    /// RS-SEAMS: the rimling's pods and soil eggs.
    pub pods: &'a pods::PodField,
    pub eggs: &'a rimling_eggs::EggBank,
    /// REMAINS: the dead bodies still lying in the world, in id order ([`Remains`]).
    pub remains: &'a [Remains],
    pub ledger: &'a FaunaLedger,
    /// The most recent colony moments (COLONY-SHOW), oldest first, at most
    /// [`colony::COLONY_EVENT_CAP`]; presentation only, never saved (empty after a load).
    pub colony_events: &'a [colony::ColonyEvent],
    /// VEILHOUND-DISPLAY: which Veilhounds stand at a meeting's display now
    /// ([`FaunaView::displaying`]); presentation only, read from the tactical memory, never
    /// saved.
    pub displays: Displays<'a>,
}

/// **VEILHOUND-DISPLAY: who stands at a meeting's display** ([`Meeting::displaying`]), as a view
/// carries it: read straight from the hounds' tactical memory, or the ids a presenter copied
/// out of that. Read only; nothing of it is saved; no rule reads it (the layer's own views
/// inside a tick carry [`Displays::None`]).
#[derive(Clone, Copy, Debug)]
pub enum Displays<'a> {
    /// Not carried by this view (the layer's own views inside a tick, a hand-built view).
    None,
    /// The hounds' tactical memory as the last frozen point left it ([`Fauna::view`]).
    Memory(&'a side::SideMap<Hound>),
    /// The ids already read out of it, ascending ([`FaunaView::displaying_ids`]).
    Ids(&'a [u64]),
}

impl Displays<'_> {
    /// Whether body `id` stands at a meeting's display.
    pub fn of(&self, id: u64) -> bool {
        match self {
            Displays::None => false,
            Displays::Memory(m) => m.get(&id).is_some_and(|h| h.meet.displaying()),
            Displays::Ids(ids) => ids.binary_search(&id).is_ok(),
        }
    }
}

impl<'a> FaunaView<'a> {
    /// **VEILHOUND-DISPLAY:** whether body `id` stands at a meeting's display now (its tactical
    /// memory names a rival at [`MeetPhase::Display`]): what the presenter shows as its
    /// display. False where the view does not carry it ([`Displays::None`]).
    pub fn displaying(&self, id: u64) -> bool {
        self.displays.of(id)
    }

    /// **VEILHOUND-DISPLAY:** every body [`FaunaView::displaying`] names, ascending, into `out`
    /// (cleared first): what a presenter's copy of the view carries ([`Displays::Ids`]). One
    /// pass over the hounds' memory.
    pub fn displaying_ids(&self, out: &mut Vec<u64>) {
        out.clear();
        match self.displays {
            Displays::None => {}
            Displays::Memory(m) => {
                out.extend(m.iter().filter(|(_, h)| h.meet.displaying()).map(|(&id, _)| id));
                out.sort_unstable();
            }
            Displays::Ids(ids) => out.extend_from_slice(ids),
        }
    }

    /// The animal with this identity, if it is still alive.
    pub fn animal(&self, id: u64) -> Option<&'a Animal> {
        self.animals
            .binary_search_by_key(&id, |a| a.id)
            .ok()
            .map(|i| &self.animals[i])
    }

    /// Every animal standing on this face, in id order. More than one is allowed: a
    /// newborn appears on its parent's face.
    pub fn animals_at(&self, site: Site) -> impl Iterator<Item = &'a Animal> {
        self.animals.iter().filter(move |a| a.site == site)
    }

    /// Organic matter this layer holds: every animal's full stored inventory (including
    /// escrow), the standing clutches, the larva field including its ready pools, the
    /// rimling's pods and soil eggs, and the dead bodies.
    /// This is the stock the ledger's `expected_organic` is checked against, so every
    /// package the layer owns has to be in it or a paid offspring would read as matter
    /// created or destroyed.
    pub fn organic(&self) -> f64 {
        self.animals.iter().map(Animal::stored_organic).sum::<f64>()
            + self.clutches.iter().map(|c| c.organic).sum::<f64>()
            + self.larvae.organic()
            + self.pods.organic()
            + self.eggs.organic()
            + self.remains.iter().map(|r| r.held.organic).sum::<f64>()
    }

    /// Mineral in every animal's full stored inventory, every clutch and the larva field.
    pub fn mineral(&self) -> f64 {
        self.animals.iter().map(Animal::stored_mineral).sum::<f64>()
            + self.clutches.iter().map(|c| c.mineral).sum::<f64>()
            + self.larvae.mineral()
            + self.pods.mineral()
            + self.eggs.mineral()
            + self.remains.iter().map(|r| r.held.mineral).sum::<f64>()
    }

    /// Energy in every animal's full stored inventory, every clutch and the larva field.
    pub fn energy(&self) -> f64 {
        self.animals.iter().map(Animal::stored_energy).sum::<f64>()
            + self.clutches.iter().map(|c| c.energy).sum::<f64>()
            + self.larvae.energy()
            + self.pods.energy()
            + self.eggs.energy()
            + self.remains.iter().map(|r| r.held.energy).sum::<f64>()
    }

    /// Eggs of one lineage standing in the world, over every clutch.
    pub fn eggs_by_founder(&self, founder: Founder) -> u64 {
        self.clutches
            .iter()
            .filter(|c| c.lineage == founder)
            .map(|c| u64::from(c.count))
            .sum()
    }

    /// Bodies of one lineage currently carrying a gestation escrow.
    pub fn gestating_by_founder(&self, founder: Founder) -> u64 {
        self.animals
            .iter()
            .filter(|a| a.founder == Some(founder) && a.reproduction.escrow.is_some())
            .count() as u64
    }

    /// Every clutch on this face, in the order they were laid.
    pub fn clutches_at(&self, site: Site) -> impl Iterator<Item = &'a Clutch> {
        self.clutches.iter().filter(move |c| c.site == site)
    }

    /// **Tremor** at `observer` (§2.2): the sum over the other bodies within the tremor radius of
    /// `mass × speed / distance²`, split into its left and right halves by the observer's
    /// heading — `[left, right]`. A still body makes none. Zero for an observer that is
    /// not alive.
    pub fn tremor(&self, view: &VoxelView<'_>, observer: u64) -> [f64; 2] {
        tremor_among(self.config, live::Seen::Rows(self.animals), view, observer)
    }
}

/// [`FaunaView::tremor`] over `animals` (ECS-S8a: a reader's bodies, [`live::Seen`]).
pub(crate) fn tremor_among(config: &FaunaConfig, animals: live::Seen<'_>, view: &VoxelView<'_>, observer: u64) -> [f64; 2] {
    let cfg = &config.predation;
    let Some(o) = animals.index_of(observer).map(|k| animals.at(k)) else {
        return [0.0, 0.0];
    };
    let ring = view.config.wrap_m();
    let (fx, fz) = o.pose.forward();
    let (rx, rz) = (fz, -fx);
    let mut out = [0.0, 0.0];
    for a in animals {
        // COLONY C1: a colony makes no footfall.
        if a.id == observer || !(a.speed_m_s > 0.0) || anchored(a) {
            continue;
        }
        let (dx, dz) = ring.delta((o.pose.x, o.pose.z), (a.pose.x, a.pose.z));
        let d = (dx * dx + dz * dz).sqrt();
        if d > cfg.tremor_radius_m {
            continue;
        }
        let t = tremor_of(a, d, cfg.tremor_near_m);
        let side = dx * rx + dz * rz;
        if side > 0.0 {
            out[1] += t;
        } else if side < 0.0 {
            out[0] += t;
        } else {
            out[0] += 0.5 * t;
            out[1] += 0.5 * t;
        }
    }
    out
}

/// A frontend, a harness or a test changes this layer only through these.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// Put a **founder** body on the highest support face of column `(x, z)`, at that
    /// face's centre and the given `heading_rad`, with its lineage's `n_tissue` of mineral
    /// and `energy_density` of energy — a body grown outside the system, booked
    /// `introduced_*_in`. A body that is not finite, a heading that is not finite, a
    /// column with no support, or a body below the founder's own `body_min` is refused.
    /// More than one animal may stand on a face, so this is never refused for being
    /// occupied.
    ///
    /// The founder marker selects which manifest's controller the body belongs to and
    /// which physiology it runs. The species tag is the shared placeholder
    /// (`Species::Frondgrazer`); every rule that reads a founder's numbers goes through
    /// [`effective_config`], which substitutes the founder table for it.
    IntroduceFounder {
        x: i64,
        z: u32,
        founder: Founder,
        /// How full the body arrives ([`StartingStores`]): a founder may be placed
        /// hungry, which is what makes eating worth anything to it.
        stores: StartingStores,
        heading_rad: f64,
    },
    /// [`Command::IntroduceFounder`] on **exactly this support face** — a hollow's floor,
    /// the ground under a shelf — rather than the skyline of its column. The seeder uses
    /// it so that the face it checked is the face the body stands on
    /// (`design/handoffs/voxel-startup-acceptance-2026-09-22.md` item 2). Refused as
    /// `IntroduceFounder` is, and also when `site` is not a support face.
    IntroduceFounderOnFace {
        site: Site,
        founder: Founder,
        stores: StartingStores,
        heading_rad: f64,
    },
    /// Take every animal off the highest support face of column `(x, z)`, booking their
    /// material as `removed_*_out`. No corpse: this is a frontend's undo, not a death.
    /// Refused if there is none.
    Remove { x: i64, z: u32 },
    /// **Bury `eggs` dormant eggs** of `lineage` on the support face `site`
    /// (`design/predation-and-flight-2026-09-28.md` §2.9, §2.13): a world's founding bank
    /// and the viewer's key. Each egg is its own clutch, its lineage's `egg_organic` with
    /// its tissue mineral and energy, booked `introduced_*_in`. Refused off a support face,
    /// for zero eggs, and for a lineage whose eggs are not dormant.
    BuryClutch {
        site: Site,
        lineage: Founder,
        eggs: u32,
    },
    /// Put a **flyer** founder at exactly `pose`, its `y_m` the body's base height in
    /// metres (F1): airborne ([`MobilityMode::Fly`]) over the support face below its
    /// column, or perched where its base meets a perch. Booked as
    /// [`Command::IntroduceFounder`] is. Refused as that is, and also for a lineage that
    /// cannot fly, a pose whose body would occupy a solid or water cell, and a `y_m` above
    /// the lineage's ceiling over the support face below.
    ///
    /// **A glider** (F3, the seedporter) is taken too: gliding ([`MobilityMode::Glide`])
    /// when its base is in the air at least its `glide_min_height_m` over the landing
    /// surface below, perched where its base meets the crown top of a stand it could climb,
    /// walking where it meets the ground; refused in between.
    IntroduceAloft {
        pose: Pose,
        founder: Founder,
        stores: StartingStores,
    },
    /// **Found a pack** (roster R3; BONDS stage 1: a bonded group, [`Fauna::found_group`]) of
    /// a lineage with a [`FounderPhysiology::pack`] and a social table: its `pack_size` adults
    /// introduced on the support face `den` (as [`Command::IntroduceFounderOnFace`] with
    /// `stores` and `heading_rad`), the first two a mated pair and the rest their grown young,
    /// each with `den` as its own den. No pack record is made. Refused off a support face, for
    /// a lineage with no pack or social table, and when the stores are refused. The caller
    /// (the habitat seeder, `--introduce chorister:N`) picks the covered den.
    FoundPack {
        den: Site,
        founder: Founder,
        stores: StartingStores,
        heading_rad: f64,
    },
}

/// How full a founder body arrives, as fractions of what its physiology lets it hold.
///
/// A body introduced at [`StartingStores::FULL`] has no headroom: settled intake can only
/// replace the upkeep it already burned, so an episode's score is capped near standing
/// still. A body placed at [`StartingStores::HUNGRY`] has somewhere to put what it eats.
///
/// The manifest's `body_reference` is **not** this: it is the schema's fixed normaliser
/// and does not move with the start state.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StartingStores {
    /// Structure at introduction, as a fraction of the founder's `body_max`.
    pub body: f64,
    /// Reserve at introduction, as a fraction of the full reserve that much structure
    /// carries (`reserve_cap · body`).
    pub reserve: f64,
}

impl StartingStores {
    /// Everything the body can hold.
    pub const FULL: StartingStores = StartingStores {
        body: 1.0,
        reserve: 1.0,
    };

    /// The arenas' hungry founder: half its structure and no reserve, so a whole
    /// reference body of headroom is there to be eaten into.
    pub const HUNGRY: StartingStores = StartingStores {
        body: 0.5,
        reserve: 0.0,
    };

    /// The absolute `(body, reserve)` these fractions mean for `sc`, or `None` when they
    /// are not finite, not within `[0, 1]`, or the structure they ask for is below the
    /// physiology's `body_min` — a body that cannot live is refused, not clamped.
    pub fn resolve(&self, sc: &SpeciesConfig) -> Option<(f64, f64)> {
        if !(self.body.is_finite() && (0.0..=1.0).contains(&self.body)) {
            return None;
        }
        if !(self.reserve.is_finite() && (0.0..=1.0).contains(&self.reserve)) {
            return None;
        }
        let body = self.body * sc.body_max;
        if !(body >= sc.body_min) {
            return None;
        }
        Some((body, self.reserve * sc.reserve_of(body)))
    }
}

/// An animal tick between its parts ([`Fauna::begin_tick`] → [`Fauna::read_tick`] →
/// [`Fauna::finish_tick`]): the tick it produces and the clock and weather it began
/// with. Not state: it lives for one tick.
#[derive(Debug)]
pub struct FaunaTick(step::TickStart);

/// One exact strike or kill, captured only when a census requests it.
#[derive(Clone, Debug)]
pub struct CensusPredation {
    /// Identity of the struck or killed body, for exact life-record matching.
    pub prey_id: u64,
    pub predator: Founder,
    pub prey: Founder,
    /// Structural organic matter at the event, in the same units as Animal::body.
    pub prey_body: f64,
    /// True for a kill; false for a strike begun (the census's definition of a hunt).
    pub kill: bool,
}

/// **The gates of an egg-layer's laying** (ROLES5), in the order `lay` meets them, each
/// counted in body-ticks for a body of breeding size (`birth_body` or more) held there
/// ([`Fauna::lay_refusals_by_founder`]):
/// - `surplus`: its surplus hold not met, refractory over;
/// - `interval`: the refractory after its last clutch still running;
/// - `clutch_wait`: waiting for the reserve of a full clutch;
/// - `wall`: climbing, not on the litter;
/// - `site`: no egg site where it stands (litter, film, fungus, shore, vine; a flyer's
///   headroom);
/// - `crowded`: the nest-site brake, its refusal and the retry wait after it;
/// - `seeking`: on its way off a crowded nest to a free egg face (SHREDDER-NEST,
///   [`Reproduction::nest_seek`]), the crowd still refusing it where it stands.
pub const LAY_GATES: [&str; 7] = ["surplus", "interval", "clutch_wait", "wall", "site", "crowded", "seeking"];

/// **A walk off a crowded nest** (SHREDDER-NEST, [`Reproduction::nest_seek`]): the free egg
/// face a refused layer is walking to and the tick it set out. Saved with the body
/// (LOAD-EQUAL): a loaded body walks on as the body never saved does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct NestTrip {
    pub(crate) target: Site,
    pub(crate) since: u64,
}

/// SHREDDER-NEST's readout per lineage, since construction or load (never saved, never
/// scored): walks off a crowded nest begun, clutches laid on one, and walks given up (the
/// give-up time ran out, or the face was crowded or unfit on arrival).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NestSeekTally {
    pub walk_offs: u64,
    pub walk_lays: u64,
    pub give_ups: u64,
}

/// Run-scoped instrumentation. Skipped by saves; no rule reads it.
#[derive(Clone, Debug, Default)]
pub struct CensusReadout {
    pub introduced: [u64; Founder::COUNT],
    pub independent: [u64; Founder::COUNT],
    pub organic_given: [f64; Founder::COUNT],
    pub predation: Vec<CensusPredation>,
}

/// **The animal layer.** Owns its animals; borrows the world and the plant layer per call.
///
/// ECS-S1b (design/fauna-ecs-plan-2026-10-19.md §1): the owner of a bevy world that holds
/// the animals — [`FaunaCore`] as a resource and one entity per body ([`ecs`]). A bare
/// `Fauna` is still a complete animal layer for tests and tools, and a Sim (`cubarium_voxel_sim::Sim`)
/// adopts its world as the Sim's own. Reads go through `Deref` to the core (the roster
/// is current between ticks); a write through `DerefMut` marks the roster ahead of the
/// components, so the next component-mode stage picks it up. `Clone`, `Debug` and serde go
/// through the core.
pub struct Fauna {
    ecs: bevy_ecs::world::World,
}

impl Fauna {
    /// Begin a fresh run-scoped readout, or disable it. Loading a save disables it.
    pub fn set_census_readout(&mut self, enabled: bool) {
        *self.census_readout_mut() = enabled.then(CensusReadout::default);
    }

    /// Take and reset the laying interval, enabling collection on the first call.
    pub fn sample_larva_laying(&mut self) -> larva::LayingSample {
        let mut core = self.edit_core();
        let census = core.larva_laying.get_or_insert_with(Default::default);
        census.held_by.clear();
        census.fed_first_by.clear();
        std::mem::take(&mut census.sample)
    }

    /// Insert a synthetic cohort without a flora layer, for fixtures. Use
    /// [`Self::introduce_larvae_on`] when the cohort has a live host.
    pub fn introduce_larvae(
        &mut self,
        lineage: Founder,
        host: larva::LarvaHost,
        site: Site,
        anchor: Option<cubarium_voxel_flora::Face>,
        cohort: larva::Cohort,
    ) {
        larva::introduce(&mut self.edit_core(), lineage, host, site, anchor, cohort, None);
    }

    /// Introduce a cohort on a live host, initializing its cover from the flora.
    pub fn introduce_larvae_on(
        &mut self,
        flora: &Flora,
        lineage: Founder,
        host: larva::LarvaHost,
        site: Site,
        anchor: Option<cubarium_voxel_flora::Face>,
        cohort: larva::Cohort,
    ) {
        larva::introduce(&mut self.edit_core(), lineage, host, site, anchor, cohort, Some(flora));
    }

    /// An animal layer on a **valid** config. Panics with the offending field named if
    /// [`FaunaConfig::validate`] refuses it, exactly as
    /// [`cubarium_voxel_flora::Flora::new`] does and for the same reason: a preset that
    /// cannot build a living animal is a programming error in the preset.
    pub fn new(config: FaunaConfig) -> Fauna {
        match Fauna::try_new(config) {
            Ok(fauna) => fauna,
            Err(e) => panic!("invalid FaunaConfig — {e}"),
        }
    }

    /// [`Fauna::new`] without the panic.
    pub fn try_new(config: FaunaConfig) -> Result<Fauna, String> {
        FaunaCore::try_new(config).map(|core| Fauna::from_parts(core, live::Roster::default()))
    }

    /// An owner around `core` and the bodies `roster` holds: its world, one entity per row.
    pub(crate) fn from_parts(core: FaunaCore, roster: live::Roster) -> Fauna {
        Fauna { ecs: ecs::world_of(core, roster) }
    }

    /// The core, read-only (what `Deref` gives): the config, the clock, the ledger, the caches,
    /// the packs — not the bodies (ECS-S8b: [`Fauna::roster`], [`Fauna::view`]).
    pub fn core(&self) -> &FaunaCore {
        self.ecs.resource::<FaunaCore>()
    }

    /// The core, mutably (what `DerefMut` gives). It holds no body (ECS-S8b): a body is
    /// written in a lane ([`Fauna::body_mut`], the edit API), so this writes no roster and
    /// needs no sync.
    pub fn core_mut(&mut self) -> &mut FaunaCore {
        self.ecs.resource_mut::<FaunaCore>().into_inner()
    }

    /// **The frozen view** (ECS-S8b, [`live::Roster`]): the bodies in id order and their side
    /// state's projection, as the last frozen point left them (between ticks: the bodies).
    pub fn roster(&self) -> &live::Roster {
        let world = &self.ecs;
        debug_assert_ne!(
            *world.resource::<ecs::RosterSync>(),
            ecs::RosterSync::ComponentsAhead,
            "the roster read while the components are ahead of it (inside a tick)"
        );
        world.resource::<live::Roster>()
    }

    /// Freeze the variable-sized fauna inputs for one render packet.
    pub fn render_inputs(&self) -> RenderInputs {
        let core = self.core();
        RenderInputs {
            animals: self.roster().shared_animals(),
            config: core.config.clone(),
            larvae: core.larvae.snapshot(),
            clutches: core.clutches.snapshot(),
            events: core.colony_events.snapshot(),
        }
    }

    /// The bodies, in id order ([`Fauna::roster`]'s rows; [`FaunaView::animals`]).
    pub fn animals(&self) -> &[Animal] {
        self.roster()
    }

    /// The side state's frozen projection ([`Fauna::roster`]'s): the bodies' side entries by
    /// kind, read.
    pub(crate) fn side(&self) -> &side::SideTable {
        self.roster().side()
    }

    /// The layer as a reader sees it between ticks: the frozen view beside the core.
    pub(crate) fn see(&self) -> live::See<'_> {
        live::See::frozen(self.core(), self.roster())
    }

    /// **Body `id`, to write between ticks** (ECS-S8b): a copy of the body, written back to its
    /// component and its roster row when the guard drops. Panics when there is no body `id`
    /// (an edit of a body that is not there is the caller's mistake).
    #[track_caller]
    pub fn body_mut(&mut self, id: u64) -> BodyMut<'_> {
        let a = match self.roster().binary_search_by_key(&id, |a| a.id) {
            Ok(k) => self.roster()[k],
            Err(_) => panic!("no body {id} to write"),
        };
        BodyMut { fauna: self, a }
    }

    /// **A body placed between ticks** (ECS-S8b): `a` into the layer as it is (an entity of its
    /// own, its roster row in id order), or over the body with its id if there is one. A test's
    /// or a tool's raw placement; [`Fauna::place_body`] places one by spec.
    ///
    /// **The id allocator holds** (ASTRA-FIX-2 D3): an added body is booked as an introduction
    /// (its stores `introduced_*_in`, its lineage's census `introduced`). One at or above the
    /// next id ([`FaunaLedger::births`]) is a new animal: the allocator moves past it, and the
    /// ids it skips count as introduced too (never placed), so `births − introduced == born`
    /// still holds and the next birth takes a fresh id. One below it takes an id this layer
    /// gave out before (a body put back), which the allocator is already past. Panics at the
    /// last id (`u64::MAX`), which the allocator cannot move past. Over a standing body: a
    /// write ([`Fauna::body_mut`]), booked nothing.
    pub fn insert_body(&mut self, a: Animal) {
        if self.roster().binary_search_by_key(&a.id, |r| r.id).is_ok() {
            *self.body_mut(a.id) = a;
            return;
        }
        let next = self.ledger.births;
        if a.id >= next {
            let after = a.id.checked_add(1).unwrap_or_else(|| panic!("animal id {} leaves the id allocator no next id", a.id));
            self.ledger_mut().births = after;
            self.ledger_mut().introduced += after - next;
        }
        if let (Some(r), Some(f)) = (self.census_readout_mut(), a.founder) {
            r.introduced[f.index()] += 1;
        }
        self.ledger_mut().introduced_organic_in += a.stored_organic();
        self.ledger_mut().introduced_mineral_in += a.stored_mineral();
        self.ledger_mut().introduced_energy_in += a.stored_energy();
        // At its own id, as a set-down's ([`ecs::Bodies::reenter`]); the allocator is past it.
        self.with_parts(|core, bodies| bodies.reenter(core, vec![a]));
    }

    /// [`live::Cx::walk_shunned`] between ticks (tests), in a lane.
    #[cfg(test)]
    pub(crate) fn walk_shunned(&mut self, id: u64, founder: Founder) -> Vec<u64> {
        self.lane(|cx| cx.walk_shunned(id, founder))
    }

    /// [`live::Cx::hunt_path`] between ticks (tests), in a lane.
    #[cfg(test)]
    pub(crate) fn hunt_path(
        &mut self,
        graph: &std::sync::Arc<encounter::RouteGraph>,
        id: u64,
        goal: usize,
        max_steps: u32,
    ) -> std::sync::Arc<FxHashMap<usize, u32>> {
        self.lane(|cx| cx.hunt_path(graph, id, goal, max_steps))
    }

    /// [`FaunaCore::route_field`] between ticks (tests): a hunter's field in a lane
    /// ([`live::Cx::hunt_path`]), a pack's or a den's on the core.
    #[cfg(test)]
    pub(crate) fn route_field(
        &mut self,
        which: FieldCache,
        graph: &std::sync::Arc<encounter::RouteGraph>,
        id: u64,
        goal: usize,
        max_steps: u32,
    ) -> std::sync::Arc<FxHashMap<usize, u32>> {
        match which {
            FieldCache::Hunt => self.hunt_path(graph, id, goal, max_steps),
            _ => self.core_mut().route_field(which, graph, id, goal, max_steps),
        }
    }

    /// The body with this id in the frozen roster (tests).
    #[cfg(test)]
    pub(crate) fn animal_by_id(&self, id: u64) -> Option<&Animal> {
        self.view().animal(id)
    }

    /// [`live::See::scent_wanted`] over the frozen view (tests).
    #[cfg(test)]
    pub(crate) fn scent_wanted(&self) -> bool {
        self.see().scent_wanted()
    }

    /// [`Fauna::body_mut`], `None` when there is no body `id` (tests).
    #[cfg(test)]
    pub(crate) fn try_body_mut(&mut self, id: u64) -> Option<BodyMut<'_>> {
        self.view().animal(id)?;
        Some(self.body_mut(id))
    }

    /// The bodies' side state, to write between ticks (tests): `f` on a lane's side writes,
    /// which go onto the bodies' components and the projection when it closes.
    #[cfg(test)]
    pub(crate) fn side_mut<R>(&mut self, f: impl FnOnce(&mut side::LiveSide<'_>) -> R) -> R {
        self.lane(|cx| f(&mut cx.side))
    }

    /// Every body, to write between ticks, in id order (a lane over them all, `f` once each).
    #[cfg(test)]
    pub(crate) fn each_body_mut(&mut self, mut f: impl FnMut(&mut Animal)) {
        self.lane(|cx| {
            for a in cx.animals.iter_mut() {
                f(a);
            }
        });
    }

    /// Run `f` on this layer's own [`ecs::FaunaParam`]: the structural sync before
    /// ([`ecs::reconcile`]), the barrier after ([`ecs::settle`]) when `barrier`.
    fn driven<R>(&mut self, barrier: bool, f: impl FnOnce(&mut ecs::FaunaParam<'_, '_>) -> R) -> R {
        ecs::reconcile(&mut self.ecs);
        let out = ecs::with_param(&mut self.ecs, f);
        if barrier {
            ecs::settle(&mut self.ecs);
        }
        out
    }

    /// Advance one tick against the world and the plant layer as they stand. Call **after**
    /// `World::step` and after `Flora::step`: the plant layer reads the water the core has
    /// just moved and grows, and then the animals eat what is there. The order within the
    /// tick is [`step`]'s module doc, and it is written down in exactly one place.
    pub fn step(&mut self, world: &World, flora: &mut Flora) {
        self.driven(true, |p| p.step_with(world, flora, 1));
    }

    /// [`Fauna::step`], taking the host's thread count: the controller stage's read side
    /// (occupancy windows, observations, controllers) and the component-mode stages split
    /// across the compute pool.
    pub fn step_with(&mut self, world: &World, flora: &mut Flora, threads: usize) {
        self.driven(true, |p| p.step_with(world, flora, threads));
    }

    /// Prepare present walkers' terrain graphs and vine nesters' air before the schedule.
    /// These session caches are absent after founding/loading; their first full-world
    /// clearance tests belong to startup. Each tick still reads its own water, and
    /// terrain edits still invalidate the graphs normally. No animal or clock advances.
    pub fn prepare_routes(&mut self, view: &VoxelView<'_>, threads: usize) {
        let mut seen = [false; Founder::COUNT];
        for a in self.animals().iter().filter(|a| !anchored(a)) {
            if let Some(f) = a.founder {
                seen[f.index()] = true;
            }
        }
        let walking: Vec<Founder> = Founder::ALL.into_iter()
            .filter(|f| seen[f.index()] && self.config.founder(*f).flight.is_none())
            .collect();
        self.set_pool_threads(threads);
        // LOAD-EQUAL: a loaded scent field's levels on the loaded terrain, before the first
        // tick's world step can move it.
        let core = self.core_mut();
        core.scent.adopt_loaded(view);
        core.maps.water.bind_loaded(view);
        if let Some(routes) = core.saved_routes.take() {
            routes.restore(core, view);
            return;
        }
        // SAVE-LAW: past its startup (a layer that has stepped, or a copy of one, or one loaded
        // from a save written after that) the caches are history its next tick reads; warming
        // them here would move it off the run it continues.
        if !core.at_startup() {
            return;
        }
        let startup = core.startup;
        self.warm_routes(view, &walking);
        for f in Founder::ALL {
            if seen[f.index()] {
                let phys = self.config.founder(f);
                if let Some(flight) = phys.flight.filter(|_| phys.egg_site == EggSite::Vine) {
                    let _ = self.open_air(view, &flight);
                }
            }
        }
        // What preparation built is what it builds again from this state: still at startup.
        self.core_mut().startup = startup;
    }

    /// The **static arena's** stepping: [`Fauna::step_with`] with the arena's per-arena
    /// [`Senses`] handle threaded into the tick, so the controller stage reads the settled
    /// litter field its caller prepared (`design/voxel-senses-phase1-plan.md`, "Initial cue
    /// field settings"). The field updates itself inside the tick at its own cadence
    /// ([`UPDATE_TICKS`]); a caller never calls this for the live world. [`Fauna::step`] and
    /// [`Fauna::step_with`] keep the live signature and stay senses-free.
    pub fn step_with_senses(
        &mut self,
        world: &World,
        flora: &mut Flora,
        threads: usize,
        senses: &mut Senses,
    ) {
        self.driven(true, |p| p.step_with_senses(world, flora, threads, senses));
    }

    /// **One tick in three parts**, for a schedule that runs the read side beside the
    /// plant layer's own reads: [`Fauna::begin_tick`], [`Fauna::read_tick`],
    /// [`Fauna::finish_tick`], in that order and nothing of this layer's in between, are
    /// [`Fauna::step_with_senses`] (or [`Fauna::step_with`] with no senses).
    ///
    /// The first part: the clock, the terrain and maintenance. Its voiding (dung, gut
    /// seeds) writes the plant layer's ground. Its component-mode stages run on one thread
    /// here; a schedule passes its own count through [`ecs::FaunaParam::begin_tick`].
    pub fn begin_tick(&mut self, world: &World, flora: &mut Flora) -> FaunaTick {
        self.driven(false, |p| p.begin_tick(world, flora, 1))
    }

    /// The read side: the litter field's due update and the controller stage. Reads the
    /// plant layer and writes nothing of it.
    pub fn read_tick(
        &mut self,
        tick: &FaunaTick,
        world: &World,
        flora: &Flora,
        senses: Option<&mut Senses>,
        threads: usize,
    ) {
        ecs::with_param(&mut self.ecs, |p| p.read_tick(tick, world, flora, senses, threads));
    }

    /// The writes: the act (feeding through the plant layer's `take_*`), births, deaths
    /// and the burr pass; then the barrier.
    pub fn finish_tick(&mut self, tick: FaunaTick, world: &World, flora: &mut Flora) {
        ecs::with_param(&mut self.ecs, |p| p.finish_tick(tick, world, flora));
        ecs::settle(&mut self.ecs);
    }

    /// Read a layer back. Refuses another schema tag, corrupt bytes, and a config no
    /// animal could live under.
    pub fn load(bytes: &[u8]) -> anyhow::Result<Fauna> {
        snapshot::decode(bytes)
    }

    /// Read a layer on its saved terrain so its scent can be sampled immediately.
    /// A field made stale by a terrain edit carries its levels to the next scheduled update.
    pub fn load_in_world(bytes: &[u8], world: &World) -> anyhow::Result<Fauna> {
        let mut fauna = Self::load(bytes)?;
        fauna.core_mut().scent.adopt_loaded(&world.view());
        fauna.core_mut().maps.water.bind_loaded(&world.view());
        Ok(fauna)
    }

    /// Save as a named envelope under this layer's own schema ([`FaunaCore::save`]), with
    /// the installed save extensions' state after it (ECS-S9, [`ext`]). A layer whose
    /// extensions hold nothing saves exactly the core's bytes.
    pub fn save(&self) -> Vec<u8> {
        snapshot::encode(self)
    }
}

impl std::ops::Deref for Fauna {
    type Target = FaunaCore;
    fn deref(&self) -> &FaunaCore {
        self.core()
    }
}

impl std::ops::DerefMut for Fauna {
    fn deref_mut(&mut self) -> &mut FaunaCore {
        self.core_mut()
    }
}

/// Immutable fauna buffers for an asynchronous renderer.
pub struct RenderInputs {
    pub animals: std::sync::Arc<Vec<Animal>>,
    pub config: std::sync::Arc<FaunaConfig>,
    pub larvae: std::sync::Arc<larva::LarvaField>,
    pub clutches: std::sync::Arc<Vec<Clutch>>,
    pub events: std::sync::Arc<Vec<colony::ColonyEvent>>,
}

/// **A body being written between ticks** ([`Fauna::body_mut`]): a copy of it, read and
/// written through `Deref`/`DerefMut`, put back (its component and its roster row, in a lane)
/// when the guard drops.
pub struct BodyMut<'a> {
    fauna: &'a mut Fauna,
    a: Animal,
}

impl std::ops::Deref for BodyMut<'_> {
    type Target = Animal;
    fn deref(&self) -> &Animal {
        &self.a
    }
}

impl std::ops::DerefMut for BodyMut<'_> {
    fn deref_mut(&mut self) -> &mut Animal {
        &mut self.a
    }
}

impl Drop for BodyMut<'_> {
    fn drop(&mut self) {
        let a = self.a;
        self.fauna.lane(|cx| {
            if let Some(k) = cx.animals.index_of(a.id) {
                cx.animals[k] = a;
            }
        });
    }
}

impl Fauna {
    /// Copy animal and receptor state for a snapshot written after the live
    /// world resumes. Every clone owns the water facts valid at capture.
    pub fn clone_for_save(&self) -> Self {
        self.clone()
    }
}

impl Clone for Fauna {
    /// A new world from a copy of the core: the animal layer alone, whatever else the
    /// world held (a Sim's resources stay with the Sim).
    fn clone(&self) -> Fauna {
        let mut copy = Fauna::from_parts(self.core().clone(), self.roster().clone());
        copy.core_mut().maps.water.freeze_for_save();
        // ECS-S9: the save extensions' state (a colonist's components) comes along.
        self.clone_exts_into(&mut copy);
        // LOAD-EQUAL: a mind is saved state, so a copy carries each body's memory as a load
        // does (waiting for the copy's driver to install a controller that reads it): the copy
        // saves as its original, and a copy driven again goes on as the original would. Its
        // controllers are still not copied (`FounderControllers`' `Clone`).
        let pending = &self.roster().side().brain_memory;
        let mut minds: Vec<(u64, BrainMemory)> =
            self.controllers.memories().into_iter().filter(|(id, _)| !pending.contains_key(id)).collect();
        minds.extend(pending.iter().map(|(id, m)| (*id, m.clone())));
        if !minds.is_empty() {
            copy.lane(|cx| {
                for (id, m) in minds {
                    cx.side.brain_memory.insert(id, m);
                }
            });
        }
        copy
    }
}

impl std::fmt::Debug for Fauna {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.core().fmt(f)
    }
}

/// The layer's state as a self-describing document (ECS-S7a): the core's saved fields, its
/// `animals` and each body's saved side state by id. **A test-editing format, not a save**
/// (ASTRA-FIX-1 R1): it carries the core only, never the save extensions' state (a colonist's
/// components, the colony's resources), and a layer read from it has none. For comparing and
/// hand-editing states in tests and tools (JSON); saves go through [`Fauna::save`] /
/// [`Fauna::load`] (or [`snapshot::encode`] / [`snapshot::decode`]). Not for postcard (the core
/// is flattened in).
#[derive(Serialize, Deserialize)]
struct FaunaDoc {
    #[serde(flatten)]
    core: FaunaCore,
    animals: Vec<Animal>,
    sides: Vec<(u64, side::SavedSides)>,
}

/// The test-editing document (`FaunaDoc`): the core only, **not a save** (no extension state).
impl Serialize for Fauna {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct DocRef<'a> {
            #[serde(flatten)]
            core: &'a FaunaCore,
            animals: &'a [Animal],
            sides: Vec<(u64, side::SavedSides)>,
        }
        let (core, roster) = (self.core(), self.roster());
        DocRef { core, animals: roster, sides: roster.iter().map(|a| (a.id, roster.side().saved_of(a.id))).collect() }.serialize(s)
    }
}

/// The test-editing document (`FaunaDoc`) read back: a layer with no extension state.
impl<'de> Deserialize<'de> for Fauna {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Fauna, D::Error> {
        let FaunaDoc { mut core, animals, sides } = FaunaDoc::deserialize(d)?;
        // SAVE-LAW: the document holds no session caches (no walking graphs, no open air), as an
        // old save holds none: the layer read back stands at its startup, as such a save's load
        // does (`snapshot::decode_over`), for preparation to warm as a founded one.
        core.startup = Some(core.tick);
        let mut table = side::SideTable::default();
        for (id, s) in sides {
            table.put_saved(id, s);
        }
        Ok(Fauna::from_parts(core, live::Roster::of(animals, table)))
    }
}

/// **The animal layer's core** (ECS-S1b; design/fauna-ecs-plan-2026-10-19.md §1): what was
/// the whole `Fauna` until the move into the ECS — the config, clock, ledger, tallies, caches
/// and packs — now a resource in the owner's bevy world ([`Fauna`]). The bodies are not in it
/// (ECS-S8b): they are the [`Body`] components, and their frozen copy is the [`live::Roster`]
/// resource. ECS-S8b CORE-SPLIT, by what may write each part:
/// - the **config** is shared and read only (`Arc`, no `DerefMut`): no stage writes it;
///   between ticks [`Fauna::config_mut`] copies it on write;
/// - the **books** (the ledger and the tallies, [`live::Books`]) are read anywhere and written
///   only in a lane or an apply ([`live::Cx`], [`live::Apply`]): a per-body pass claims;
/// - the rest is the **caches and state** (clock, packs, clutches, larvae, route caches, scent,
///   beacons, …), written by a stage's serial code.
/// Internal stages take `&mut FaunaCore`; a `&mut Fauna` coerces to it.
#[derive(Clone, Debug, Serialize, Deserialize, bevy_ecs::prelude::Resource)]
pub struct FaunaCore {
    // ECS-S1a: the fields in blocks by the ECS plan slice that moves them
    // (design/fauna-ecs-plan-2026-10-19.md §5). The saved fields (no `serde(skip)`) keep
    // their order, which is the snapshot's positional layout, so a slice can own several blocks.
    // S8 (ROSTER-RO/CORE-SPLIT): the core — config, clock, roster, ledger, tallies, caches, packs.
    /// Saved beside the state as a named-field document (`cubarium_voxel::savedoc`), not in
    /// its positional bytes: a new knob is not a new state layout.
    /// Boxed (STACK-FIX): the config is tens of kilobytes, and a `Fauna` held by value in a
    /// debug build's frames (founding, a loaded start) copied it with it.
    /// ECS-S8b CORE-SPLIT: shared and read only — no `DerefMut` — so no stage writes it;
    /// between ticks [`Fauna::config_mut`] copies it on write.
    #[serde(skip)]
    config: std::sync::Arc<FaunaConfig>,
    /// Last world's (ring circumference, voxel size), rebuilt on introduction/step for
    /// exact death readouts that need cover geometry. Runtime cache, never saved.
    #[serde(skip)]
    world_geometry: Option<(f64, f64)>,
    /// Topology for geometry queries without a world view. Runtime only.
    #[serde(skip)]
    world_wrap: Option<cubarium_voxel::WrapM>,
    tick: u64,
    /// **The anchored bodies set aside for the tick's shared phases** (COLONY C1,
    /// [`step::set_anchored_aside`]): from the start of [`step::begin`] until the colony
    /// phase in `reproduce`, colony bodies are out of [`Fauna::animals`], so no shared
    /// per-body phase — upkeep, the controller stage, the senses and scent, the act,
    /// strikes, kicks, grooming, nursing, herding — sees one, as theirs never sees it.
    /// Empty between ticks and in every world without colonies. Not saved.
    #[serde(skip)]
    anchored_aside: Vec<Animal>,
    /// **The colony moments for the presenter** (COLONY-SHOW, [`colony::ColonyEvent`]): the
    /// most recent [`colony::COLONY_EVENT_CAP`], oldest first, written in the colony step and
    /// the bite (serial code). Read by no rule. Not saved: empty after a load.
    #[serde(skip)]
    colony_events: cubarium_voxel::shared::Shared<Vec<colony::ColonyEvent>>,
    /// **Colony P1 (CONTRACT): this tick's strike intents** ([`ecs::ExtLane::strike_intent`]):
    /// `(hunter, prey)` a colony job asked for at its boundary, in the order asked (the
    /// boundary's id order). The act drains them through the strike machine (J-WOOD-MEAT);
    /// whatever is left is cleared at the end of the tick, so it is never saved.
    #[serde(skip)]
    pub(crate) strike_intents: Vec<(u64, u64)>,
    /// Wild sips for this tick, collected in roster order before the act.
    #[serde(skip)]
    drink_claims: Vec<wild_thirst::Sip>,

    // S8 (ROSTER-RO/CORE-SPLIT): the core — config, clock, roster, ledger, tallies, caches, packs.
    /// The clutches standing in the world, in the order they were laid — which is
    /// parent id order within a tick and tick order between ticks, so every pass over
    /// them is the same order however the world runs.
    clutches: cubarium_voxel::shared::Shared<Vec<Clutch>>,
    /// **The larva field** (LARVA): the larva lineages' young on their hosts' leaves, which
    /// this layer owns until they emerge, die or are eaten.
    #[serde(default)]
    larvae: cubarium_voxel::shared::Shared<larva::LarvaField>,
    /// **The rimling's soil eggs** (RS-SEAMS, [`rimling_eggs::EggBank`]): counts per soil face,
    /// in the layer's totals.
    #[serde(default)]
    pub(crate) eggs: rimling_eggs::EggBank,
    /// **The rimling's adults as pods** (RS-SEAMS, [`pods::PodField`]), in id order, in the
    /// layer's totals.
    #[serde(default)]
    pub(crate) pods: pods::PodField,
    /// **The pods, flying or settled, binned for the senses** (RS-SEAMS, [`pods::PodBins`]): rebuilt once a
    /// tick before the controller stage, read from the frozen view. Not saved.
    #[serde(skip)]
    pub(crate) pod_bins: pods::PodBins,
    /// **This tick's catch claims on pods** (RS-SEAMS, [`pods::PodCatch`]), resolved at each
    /// hunter's turn in the act's serial pass; cleared at its end, so never saved.
    #[serde(skip)]
    pub(crate) pod_catches: Vec<pods::PodCatch>,
    /// **The dead bodies** (REMAINS, [`Remains`]): every corpse still lying in the world, in
    /// id order, holding its own stock until it is eaten, butchered or rotted away.
    #[serde(default)]
    pub(crate) remains: Vec<Remains>,
    /// The world's solid cells (its [`cubarium_voxel::VoxelView::solid_cache_key`]) the dead
    /// bodies were last read on ([`remains::settle`]): they are read again when it changes.
    /// A cache, not state: a record's site and faces are a function of the ground and its
    /// pose, so a load (`None`) reads them again and gets what the running world holds.
    #[serde(skip)]
    pub(crate) remains_ground: Option<(u64, u64)>,
    /// ECS-S8b CORE-SPLIT: the books ([`live::Books`]) — read anywhere, written in a lane.
    /// On the heap (RS-SEAMS-STACK): the ledger is over 30 kB, most of the core's size, and a
    /// load's readers held the core several times over in their frames.
    ledger: live::Books<Box<FaunaLedger>>,
    /// Exact paid body creations since construction/load; runtime instrumentation only.
    #[serde(skip)]
    born_by_founder: live::Books<[u64; Founder::COUNT]>,
    /// ROLES5: body-ticks an adult egg-layer's laying was held at each gate of `lay`
    /// ([`LAY_GATES`]), by lineage, since construction or load. Runtime instrumentation
    /// only, never saved; no rule reads it.
    #[serde(skip)]
    lay_refusals_by_founder: live::Books<[[u64; LAY_GATES.len()]; Founder::COUNT]>,
    /// CENSUS-PLUS: the census's intake and birth books ([`CensusBooks`]); never saved.
    #[serde(skip)]
    census_books: live::Books<CensusBooks>,
    #[serde(skip)]
    census_readout: live::Books<Option<CensusReadout>>,
    #[serde(skip)]
    larva_laying: Option<larva::LayingCensus>,
    /// Whether paid births run in [`step`]. Defaults to **true**, which is the live world's
    /// rule and changes nothing. An isolated arena sets it false
    /// (`design/voxel-senses-phase1-plan.md`, "Frozen arena contract"); a fresh episode
    /// sets it back.
    births_enabled: bool,
    /// The controllers the founder bodies are driven by, keyed by animal id. Driver-owned
    /// session state, not world state: skipped by the snapshot and not cloned
    /// ([`FounderControllers`]).
    #[serde(skip)]
    controllers: FounderControllers,
    /// The controller stage's occupancy grids, kept warm between stages. Session state:
    /// not saved and not cloned.
    #[serde(skip)]
    grid_scratch: senses::LiveGrid,
    /// How to build a fresh controller for a founder **born** here, one recipe per
    /// lineage. Skipped by the snapshot for the same reason the controllers are, but
    /// cloned with the layer: see [`FounderFactories`].
    #[serde(skip)]
    factories: FounderFactories,
    /// Which lineages were driven by a **saved policy** rather than their own
    /// heuristic, by [`Founder::index`]. This one **is** world state and the snapshot
    /// carries it.
    ///
    /// The controllers themselves are not saved — a `dyn Controller` does not serialize
    /// and a hidden state is session state — so on its own a loaded layer cannot tell a
    /// trained lineage from a heuristic one, and a loader would put the heuristic back
    /// without saying anything. That is a different world wearing the same bytes. This
    /// flag is the one thing a loader cannot re-derive, so it is recorded: a driver
    /// reading it either supplies the policy again or refuses the load.
    #[serde(with = "crate::keys::by_founder")]
    policy_driven: [bool; Founder::COUNT],
    /// The `weights_fnv1a` digest of the centre driving this lineage, by
    /// [`Founder::index`], or `0` for a heuristic or an untouched lineage. Recorded
    /// beside [`Fauna::policy_driven`] for the same reason and by the same installer:
    /// the bool alone can tell a trained lineage from a heuristic one, but not one
    /// trained centre from another, so a loaded world whose lineage was driven by one
    /// centre and is handed a *different* one could not be refused — only demoted or
    /// silently swapped, both of which `always-fresh-never-migrate` forbids. This is
    /// the identity a loader compares against.
    #[serde(with = "crate::keys::by_founder")]
    policy_digest: [u64; Founder::COUNT],
    /// The drawn sun's daylight (WAKE-SUN, `World::drawn_daylight`) on the last tick stepped,
    /// so a tick can tell **dusk**
    /// — daylight falling below [`LifeConfig::day_line`] — for the egg bank's trigger
    /// (§2.13). `None` before the first tick.
    last_daylight: Option<f64>,
    /// **Where in the night this tick is** (LURE, [`NightClock`]): set from the world's sun
    /// at the start of every tick, read by the activity windows. Derived, so not saved.
    #[serde(skip)]
    pub(crate) night: NightClock,
    /// **Where in the day this tick is** (RHYTHMS-CADENCE, [`Horizon`]): set from the world's
    /// sun at the start of every tick, read by the leanings. Derived, so not saved.
    #[serde(skip)]
    pub(crate) horizon: Horizon,
    /// **The day's phase this tick** (0 midnight, 0.5 noon; 0.5 with the clock off): set from
    /// the world's sun at the start of every tick, read by the v3 observation. Derived, so
    /// not saved.
    #[serde(skip)]
    pub(crate) day_phase: f64,
    /// **The executed-action tap** (contract v3, P0): while `Some`, every controller sample
    /// records its v3 observation and both labels ([`TapSample`]). Session state: not saved.
    #[serde(skip)]
    pub(crate) tap: Option<ActionTap>,
    /// The last tick rain fell (SNAIL-FIX: an amphibious body's roam hours run on for
    /// [`Amphibious::roam_after_rain_s`] after it). `None` before any rain.
    #[serde(default)]
    last_rain_tick: Option<u64>,
    /// Gut-seed voids since the last [`Fauna::take_seed_voids`] (F3): a census's events,
    /// not world state, so not saved; bounded at [`SEED_VOID_LOG_MAX`] (the oldest go).
    #[serde(skip)]
    seed_voids: Vec<SeedVoid>,
    /// Pack hunt and feast events since the last [`Fauna::take_pack_events`] (repair 3's
    /// measure): a census's events, not world state, so not saved; bounded like the seed
    /// voids.
    #[serde(skip)]
    pack_events: Vec<PackEvent>,
    /// The open air a flyer's egg site must reach ([`flight::OpenAir`]) and the tick it was
    /// built, retained until [`Flight::egg_air_refresh_s`] elapses. Saved in the snapshot's
    /// envelope, except at the layer's startup ([`FaunaCore::startup`]).
    #[serde(skip)]
    pub(crate) open_air: Option<(u64, std::sync::Arc<flight::OpenAir>)>,
    /// Per lineage ([`Founder::index`]): its walking route graph, kept current
    /// ([`RouteCache`], ROUTE-GRAPH). Derived from the world, so not saved.
    #[serde(skip)]
    pack_routes: FxHashMap<usize, RouteCache>,
    /// PATH-S2: the shared L0 the lineages' terrain graphs are read off ([`RouteL0Cache`]).
    /// Derived from the world, so not saved.
    #[serde(skip)]
    route_l0: Option<RouteL0Cache>,
    /// ROUTE-GRAPH: the water on the support faces the walking graphs read on their water clock
    /// ([`encounter::RouteWater`]), with the terrain key it was built on and the (world,
    /// layer) tick of its last read. Derived from the world, so not saved.
    #[serde(skip)]
    route_water: Option<RouteWaterCache>,
    #[serde(skip)]
    saved_routes: Option<Box<encounter::route_history::RouteHistory>>,
    /// SAVE-LAW: the layer's tick while it stands as founded, or as loaded from a save written
    /// at its startup (or from an old save, which holds no session caches), and nothing but
    /// [`Fauna::prepare_routes`] has filled its walking graphs or open air since. Those caches
    /// are then what preparation builds again from the saved state, so a save leaves them out
    /// and a load prepares them again ("preparation advances no saved state"); once a tick or
    /// another query has run they are history, saved and restored. `None` from then on.
    /// Not saved: the snapshot's route fields say which of the two a save was written in.
    #[serde(skip)]
    pub(crate) startup: Option<u64>,
    /// SAVE-103: the lineages the save this layer was loaded from predates, so its arrival
    /// roster holds no record for them ([`Fauna::added_since_save`]); empty otherwise. Not
    /// saved: the sim admits them right after the load and clears it.
    #[serde(skip)]
    pub(crate) added_since_save: Vec<Founder>,
    /// FAUNA-MAPS M3: the (world, layer) tick a lineage last took its turn to re-resolve its
    /// deep nodes against a newer water read (one lineage a tick). Saved in the route history.
    #[serde(skip)]
    route_resolved: Option<(u64, u64)>,
    /// ROUTE-GRAPH's readout: what keeping the walking graphs current cost
    /// ([`Fauna::route_stats`]). Session state: not saved.
    #[serde(skip)]
    route_stats: RouteStats,
    /// PATH-S5: the per-world counter the walking graphs' versions come from
    /// ([`encounter::route_ver`]). Session state: not saved.
    #[serde(skip)]
    route_versions: encounter::route_ver::Versions,
    /// PATH-S5's check: every cached route field served is recomputed and compared, and a
    /// difference panics ([`Fauna::set_route_field_check`]). Session state: not saved.
    #[serde(skip)]
    route_field_check: bool,
    /// PATH-EXPORT: how a terrain change reaches the lineages' route graphs
    /// ([`Fauna::set_route_export`]). Session state: not saved.
    #[serde(skip)]
    route_export: RouteExport,
    /// Independent derived caches for observational place queries.
    #[serde(skip)]
    pub(crate) place_queries: places::QueryCaches,
    /// **The scent field** (SENSES-CORE, [`scent::ScentField`]). LOAD-EQUAL: its levels are
    /// saved (the graph is rebuilt from the loaded terrain); a save from before has none.
    #[serde(default)]
    pub(crate) scent: scent::ScentField,
    /// **The identified scent marks** (BONDS stage 1, [`marks::MarkField`]): who marked each
    /// column cell and when. Saved by name with its cell size; a save from before has none.
    #[serde(default, skip_serializing_if = "marks::MarkField::is_empty")]
    pub(crate) marks: marks::MarkField,
    /// **The static beacons** (S3, [`light::Beacons`]): flowers and glowcaps, rebuilt on the
    /// plant clock. Not saved.
    #[serde(skip)]
    pub(crate) beacons: light::Beacons,
    #[serde(skip)]
    pub(crate) light_bodies: light::BodyLights,
    /// FAUNA-FLOOR: the flower heads the flyers' fans read, kept from the last controller
    /// stage and brought up by the plant layer's change list ([`flight::BloomCache`]). Not
    /// saved: the first stage after a load or a copy reads the layer whole.
    #[serde(skip)]
    pub(crate) blooms: flight::BloomCache,
    /// BELLWING-LIFE: the patches held now, one map per nesting lineage
    /// ([`nesting::ClaimMaps`], RS-SEAMS: one lineage's claim never blocks another's): rebuilt
    /// from the holders' own patches at each nesting step and after a load; not saved.
    #[serde(skip)]
    pub(crate) claims: nesting::ClaimMaps,
    /// The terrain sky visibility of the faces dark-active bodies stand on
    /// ([`Activity::DarkActive`]), keyed by face, and the `terrain_version` it was read
    /// against: pure terrain geometry, so derived and not saved.
    #[serde(skip)]
    face_sky: (Option<u64>, FxHashMap<(i64, u32, u32), f64>),
    /// BRAIN-NEXT: the dry-run teachers beside brain-driven bodies ([`Fauna::dry_teach`]).
    /// Session state, off in every ordinary world; not saved and not copied.
    #[serde(skip)]
    pub(crate) dry: dry::DryTeachers,
    /// Pending calls in emission order, the order the next hearing pass consumes them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) calls: Vec<calls::CallEvent>,
    /// CONTRACTS: each caller's last call of each kind, for its cooldown. LOAD-EQUAL: saved
    /// (a cooldown under way is history: a loaded caller that forgot it called again at
    /// once), in key order; the entries past every cooldown are dropped at each tick's start
    /// ([`calls::forget_cooled`]), so it holds only the calls still cooling.
    #[serde(default, with = "crate::calls::last_call_serde")]
    pub(crate) last_call: FxHashMap<(u64, u8), u64>,
    /// NUTS: the tree checks' readout ([`treecheck::CheckTally`]). Session state.
    #[serde(skip)]
    pub(crate) check_tally: treecheck::CheckTally,
    /// NUTS: the tick the dead's tree-check memories were last pruned. Session state.
    #[serde(skip)]
    pub(crate) check_pruned: Option<u64>,
    /// YOUNG-ROAM's readout per lineage ([`roam::RoamTally`]). Session state: not saved.
    #[serde(skip)]
    pub(crate) roam_tally: [roam::RoamTally; Founder::COUNT],
    /// CALF-PLACE's harm readout ([`roam::HarmTally`]). Session state: not saved.
    #[serde(skip)]
    pub(crate) harm_tally: roam::HarmTally,
    /// FAUNA-PAR: the compute pool's thread count the tick's read side was given, for the
    /// births' site queries in its writes ([`step::finish`]). Session state: not saved.
    #[serde(skip)]
    pub(crate) pool_threads: usize,
    /// FORAGE-LEAVE's readout per lineage ([`ForageTally`]). Session state: not saved.
    #[serde(skip)]
    pub(crate) forage_tally: [ForageTally; Founder::COUNT],
    /// LEADS-PAY's readout: leads given up per lineage (`step::rove`). Session state: not
    /// saved.
    #[serde(skip)]
    pub(crate) lead_give_ups: [u64; Founder::COUNT],
    /// HERD-PULL's readout per lineage ([`HerdTally`]). Session state: not saved.
    #[serde(skip)]
    pub(crate) herd_tally: [HerdTally; Founder::COUNT],
    /// ROOSTS (backlog §12): the latticevine ledges a glider may roost on ([`Ledge`]) and
    /// the tick they were read, retained until the teachers' `route_refresh_s` elapses.
    #[serde(default, skip_serializing_if = "no_sampled_ledges")]
    pub(crate) ledges: (Option<u64>, Vec<Ledge>),
    /// FAUNA-MAPS: the shared maps behind the searches ([`maps`]), built at the controller
    /// stage's warm-up. Water facts and their read clocks survive a load.
    #[serde(default, skip_serializing_if = "maps::Maps::unsampled")]
    pub(crate) maps: maps::Maps,
    /// WADE-OUT's readout per lineage: the ways out walked to their end. Session state.
    #[serde(skip)]
    pub(crate) wade_outs: [u64; Founder::COUNT],
    /// NEST-INDEX: the nest-site brake's crowd grid and the window it may be read in
    /// ([`nest_index::NestWindow`]). Not saved.
    #[serde(skip)]
    pub(crate) nest: nest_index::NestWindow,
    /// SHREDDER-NEST's readout per lineage ([`NestSeekTally`]). Session state: not saved.
    #[serde(skip)]
    pub(crate) nest_seek_tally: [NestSeekTally; Founder::COUNT],
    /// LJ-HOSTSWITCH's readout ([`HostSwitchTally`]). Session state: not saved.
    #[serde(skip)]
    pub(crate) host_switch: HostSwitchTally,
    /// LJ-QUEST's readout ([`HatchQuestTally`]). Session state: not saved.
    #[serde(skip)]
    pub(crate) hatch_quest_tally: HatchQuestTally,

    // ECS-S7b: the route fields keyed by pack id (not per body, so not side state; the
    // hunters' per-body ones are `side.hunt_paths`).
    /// Per pack id: the route field to its target's face (the graph it was walked on,
    /// that face, the distances from it), recomputed when the target changes face or what
    /// its search read changed (PATH-S5, [`Fauna::route_field`]). Not saved.
    #[serde(skip)]
    pack_paths: FxHashMap<u64, PackPath>,
    /// Per pack id (PIT): the route field to its den's node, as `pack_paths` (a member walks
    /// home on it, not straight at the den). Not saved.
    #[serde(skip)]
    den_paths: FxHashMap<u64, PackPath>,
    /// Per pack id (PUP-HOME): its pups' way home, the den route field over only the faces
    /// they wade ([`Fauna::pup_den_path`]). Not saved.
    #[serde(skip)]
    pup_den_paths: FxHashMap<u64, PupPath>,

    // S8 (ROSTER-RO/CORE-SPLIT): the core — config, clock, roster, ledger, tallies, caches.
    /// **The pending roster** (arrival by capacity, [`arrival::Arrivals`]): which lineages
    /// wait for the level below to carry them, which have arrived and when.
    #[serde(default)]
    arrivals: arrival::Arrivals,
}

/// **LJ-HOSTSWITCH's readout** ([`Fauna::host_switches`]), since construction or load: what
/// came of the riders that outgrew a host below their drop-off size. A diagnostic; no rule
/// reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostSwitchTally {
    /// Outgrown riders that set out to find a host that bears them.
    pub tried: u64,
    /// Of those, the ones that took a new host.
    pub made: u64,
    /// The ones that found none within the give-up time and went free.
    pub gave_up: u64,
    /// The ones that grew to their drop-off size while looking, so needed no host.
    pub grew: u64,
    /// New hosts taken, by the host's lineage ([`Founder::index`]).
    pub by_host: [u64; Founder::COUNT],
}

/// **LJ-QUEST's readout** ([`Fauna::hatch_quests`]), since construction or load: what came
/// of the hatchlings that hatched with no host in contact. A diagnostic; no rule reads it.
/// The quests are saved and the readout is not: a load counts the quests then in flight as
/// set out, so `set_out` = `hosted` + `gave_up` + `grew` + the hatchlings still seeking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HatchQuestTally {
    /// Hatchlings that hatched hostless and set out to find a host.
    pub set_out: u64,
    /// Of those, the ones that took a host.
    pub hosted: u64,
    /// The ones that found none within the give-up time and went on free.
    pub gave_up: u64,
    /// The ones that grew to their drop-off size while looking, so needed no host.
    pub grew: u64,
    /// Hosts taken, by the host's lineage ([`Founder::index`]).
    pub by_host: [u64; Founder::COUNT],
}

/// **Which layer set a founder's held actions** on its last controller sample (EDGE's
/// readout, [`Fauna::steer_of`]): its own heuristic, or the reflex that overrode it last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Steer {
    /// Not driven (no controller, or a non-finite observation): rest.
    Rest,
    /// Its controller's own actions.
    Heuristic,
    /// A glider's fruit search (`glider::fruit_reflex`).
    Fruit,
    /// The flee rule or the ground response (herd, arboreal refuge or away, freeze).
    Flee,
    /// A glider's roost.
    Roost,
    /// Fed perching.
    FedRest,
    /// The shallows reflex.
    Shallows,
    /// An amphibious body's roam or water reflex.
    Roam,
    /// The lanternjaw's patrol.
    Patrol,
    /// A carcass yield.
    Yield,
    /// The pack tactic.
    Pack,
    /// The light, loom or glow steering.
    Light,
    /// DROP: a trapped body's jump down.
    Drop,
    /// FORAGE-LEAVE: the walk off a patch given up.
    Leave,
    /// HUNGRY-SEARCH: a hungry forager's search leg.
    Search,
    /// VINE-C: a vine nester's hold at, or flight to, a nest site.
    Nest,
    /// WADE-OUT: a held walker's way out through water past its wade depth.
    Wade,
    /// LJ-HOSTSWITCH: an outgrown rider's walk to a new host.
    Host,
    /// SP-GROOM: approaching an infested troop-mate or holding grooming contact.
    Groom,
    /// SP-FOLLOW: a dependent young going to its mother, or holding still in contact with her
    /// to nurse ([`nurse::mother_goal_own`]).
    Nurse,
    /// CALLS-REST: the walk down the hunter scent to a bed ([`sleep::bed_reflex`]).
    Bed,
    /// LS-DEFEND: a defence intent's skill ([`defend::steer`]).
    Defend,
    /// YOUNG-ROAM: a young's excursion ([`roam::excursion`]).
    Explore,
    /// YOUNG-ROAM: a mother's walk to her own young's distress call ([`roam::answer`]).
    Answer,
    /// NUTS: a hungry glider's walk to a tree that may hold food it cannot see, to climb it
    /// and look ([`treecheck`]).
    Check,
    /// Walking to a bank or standing to drink.
    Drink,
}

impl Steer {
    /// Every source, in a fixed order for tables.
    pub const ALL: [Steer; 26] = [
        Steer::Rest,
        Steer::Heuristic,
        Steer::Fruit,
        Steer::Flee,
        Steer::Roost,
        Steer::FedRest,
        Steer::Shallows,
        Steer::Roam,
        Steer::Patrol,
        Steer::Yield,
        Steer::Pack,
        Steer::Light,
        Steer::Drop,
        Steer::Leave,
        Steer::Search,
        Steer::Nest,
        Steer::Wade,
        Steer::Host,
        Steer::Groom,
        Steer::Nurse,
        Steer::Bed,
        Steer::Defend,
        Steer::Explore,
        Steer::Answer,
        Steer::Check,
        Steer::Drink,
    ];

    /// A short name for tables.
    pub fn name(self) -> &'static str {
        match self {
            Steer::Rest => "rest",
            Steer::Heuristic => "heuristic",
            Steer::Fruit => "fruit",
            Steer::Flee => "flee",
            Steer::Roost => "roost",
            Steer::FedRest => "fed_rest",
            Steer::Shallows => "shallows",
            Steer::Roam => "roam",
            Steer::Patrol => "patrol",
            Steer::Yield => "yield",
            Steer::Pack => "pack",
            Steer::Light => "light",
            Steer::Drop => "drop",
            Steer::Leave => "leave",
            Steer::Search => "search",
            Steer::Nest => "nest",
            Steer::Wade => "wade",
            Steer::Host => "host",
            Steer::Groom => "groom",
            Steer::Nurse => "nurse",
            Steer::Bed => "bed",
            Steer::Defend => "defend",
            Steer::Explore => "explore",
            Steer::Answer => "answer",
            Steer::Check => "check",
            Steer::Drink => "drink",
        }
    }
}

/// **What a body held**, as the executed-action tap records it (contract v3, P0): the three
/// local actions and the body's own ([`BodyActions`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub actions: Actions,
    pub body: BodyActions,
}

/// **One sample of the executed-action tap** (contract v3, P0;
/// `design/brain-contract-v3-proposal-2026-10-08.md` §2.3 "Seeding" and §4 P0): at one of
/// a body's controller samples, the v3 observation it was sampled on, the two labels, and
/// which layer set the held actions.
///
/// - `own` is the **pre-override** label: its controller's own answer through the shared
///   adapter, before any reflex (the hybrid's option 0 clones this).
/// - `executed` is what the write side **held** after every layer (B's clone fits this):
///   the actions, the lure and the lift as held, and the hunker and retraction the body is
///   in. The gait finalizes the sprint and bounded forward label on the same tick.
/// - `steer` is the layer that set it ([`Steer`]); [`Steer::Heuristic`] means no override,
///   and then `own == executed` but for the stop-and-go pace and the body's states.
#[derive(Clone, Debug, PartialEq)]
pub struct TapSample {
    pub tick: u64,
    pub observation: Vec<f64>,
    pub own: Held,
    pub executed: Held,
    pub steer: Steer,
}

/// **One decision sample in the tap** (CONTRACTS, the cloning record of §10.2 and §11.3): the
/// inputs a menu brain would get ([`subjects::DecisionPrep`]: mask, candidates, row masks, the
/// held row and the early end), the intent held before the sample, the label **before** the
/// hold (`proposal`, its subject's row), and what was held after it, with the executed
/// actions and any physical override.
#[derive(Clone, Debug, PartialEq)]
pub struct TapDecision {
    pub tick: u64,
    pub prep: subjects::DecisionPrep,
    pub held_before: u8,
    pub proposal: u8,
    pub proposal_row: Option<usize>,
    pub held: u8,
    pub held_row: Option<usize>,
    pub executed: Executed,
    pub overridden: Override,
}

/// The tap's recording: one stream per body, by id ([`Fauna::tap`]).
#[derive(Clone, Debug, Default)]
pub struct ActionTap {
    streams: std::collections::BTreeMap<u64, (Founder, Vec<TapSample>)>,
    /// CONTRACTS: the menu bodies' decision samples, by id.
    decisions: std::collections::BTreeMap<u64, (Founder, Vec<TapDecision>)>,
    /// BRAIN-NEXT: the dry-run teachers' labels, by id ([`Fauna::dry_teach`]).
    teachers: std::collections::BTreeMap<u64, (Founder, Vec<TeacherLabel>)>,
}

impl ActionTap {
    /// Body `id`'s decision samples so far (menu lineages only).
    pub fn decisions(&self, id: u64) -> Option<&[TapDecision]> {
        self.decisions.get(&id).map(|(_, s)| s.as_slice())
    }

    pub(crate) fn push_decision(&mut self, id: u64, founder: Founder, sample: TapDecision) {
        self.decisions.entry(id).or_insert_with(|| (founder, Vec::new())).1.push(sample);
    }

    /// Body `id`'s dry-run teacher labels so far, one per decision sample it ran beside
    /// ([`Fauna::dry_teach`]).
    pub fn teacher_labels(&self, id: u64) -> Option<&[TeacherLabel]> {
        self.teachers.get(&id).map(|(_, s)| s.as_slice())
    }

    pub(crate) fn push_teacher(&mut self, id: u64, founder: Founder, label: TeacherLabel) {
        self.teachers.entry(id).or_insert_with(|| (founder, Vec::new())).1.push(label);
    }

    /// Body `id`'s stream so far.
    pub fn stream(&self, id: u64) -> Option<&[TapSample]> {
        self.streams.get(&id).map(|(_, s)| s.as_slice())
    }

    /// Every body's stream, in id order: `(id, founder, samples)`.
    pub fn streams(&self) -> impl Iterator<Item = (u64, Founder, &[TapSample])> + '_ {
        self.streams.iter().map(|(&id, (f, s))| (id, *f, s.as_slice()))
    }

    /// A recording from per-body streams (tools and tests that read a saved one).
    pub fn from_streams(streams: impl IntoIterator<Item = (u64, Founder, Vec<TapSample>)>) -> ActionTap {
        ActionTap { streams: streams.into_iter().map(|(id, f, s)| (id, (f, s))).collect(), decisions: Default::default(), teachers: Default::default() }
    }

    /// Finalize only this tick's sample, after the motor's stamina gate runs.
    pub(crate) fn gait(&mut self, id: u64, tick: u64, forward: f64, top: f64) {
        if let Some((_, samples)) = self.streams.get_mut(&id)
            && let Some(sample) = samples.last_mut().filter(|s| s.tick == tick)
        {
            sample.executed.body.sprint = if top > 1.0 { ((forward - 1.0) / (top - 1.0)).clamp(0.0, 1.0) } else { 0.0 };
            sample.executed.actions.forward = forward.min(1.0);
        }
    }

    pub(crate) fn push(&mut self, id: u64, founder: Founder, sample: TapSample) {
        self.streams.entry(id).or_insert_with(|| (founder, Vec::new())).1.push(sample);
    }
}

/// PATH-S4: the nodes that changed between two sorted deep lists, each with whether it is
/// deep now, in node order.
fn flips_between(was: &[u32], now: &[u32]) -> Vec<(u32, bool)> {
    let (mut a, mut b) = (0, 0);
    let mut out = Vec::new();
    while a < was.len() || b < now.len() {
        match (was.get(a), now.get(b)) {
            (Some(&x), Some(&y)) if x == y => (a, b) = (a + 1, b + 1),
            (Some(&x), Some(&y)) if x < y => {
                out.push((x, false));
                a += 1;
            }
            (Some(&x), None) => {
                out.push((x, false));
                a += 1;
            }
            (_, Some(&y)) => {
                out.push((y, true));
                b += 1;
            }
            (None, None) => unreachable!(),
        }
    }
    out
}

/// The most targets a body keeps given up at once ([`Fauna::walk_shun`]): a memory bound,
/// not a knob; the soonest to lapse goes first.
pub(crate) const WALK_SHUN_SLOTS: usize = 8;

/// The most gut-seed void events [`Fauna`] keeps undrained.
pub const SEED_VOID_LOG_MAX: usize = 65_536;

/// ROUTE-GRAPH: one lineage's walking graph and what keeps it current ([`Fauna::routes`]).
#[derive(Clone, Debug)]
pub(crate) struct RouteCache {
    /// The world and solid version the terrain graph was built on
    /// ([`VoxelView::solid_cache_key`]).
    terrain_key: (u64, u64),
    terrain: std::sync::Arc<encounter::RouteTerrain>,
    /// The terrain nodes the adult did not wade at the last check, in order: the ones
    /// `graph` masks (PATH-S4).
    deep: Vec<u32>,
    /// The (world tick, layer tick) of the last check.
    checked: (u64, u64),
    /// FAUNA-MAPS M3: the shared water read ([`RouteWaterCache::epoch`]) `deep` was resolved
    /// against; `None` when it must be resolved at once (a terrain change rebound it).
    water_seen: Option<u64>,
    /// The graph: the terrain graph with `deep` masked (PATH-S4).
    graph: std::sync::Arc<encounter::RouteGraph>,
    /// PATH-S4: `graph` again on `terrain`'s nodes, when `graph` is an equal graph kept from
    /// the terrain before (a terrain change only under its masked nodes: the same graph, so
    /// the same `Arc`, but its node numbers are the old terrain's). The next flip re-wets
    /// this one.
    shaped: Option<std::sync::Arc<encounter::RouteGraph>>,
    /// The deep nodes and graph (with its `shaped` twin) before the last change, brought back
    /// when the water does.
    prev: Option<(Vec<u32>, std::sync::Arc<encounter::RouteGraph>, Option<std::sync::Arc<encounter::RouteGraph>>)>,
}

fn no_sampled_ledges(ledges: &(Option<u64>, Vec<Ledge>)) -> bool {
    ledges.0.is_none()
}

impl RouteCache {
    /// The graph, as last checked.
    pub(crate) fn graph(&self) -> &std::sync::Arc<encounter::RouteGraph> {
        &self.graph
    }
}

/// **PATH-EXPORT: a lineage's graph carried across a terrain change, before its versions**
/// ([`prepare_splice`], [`Fauna::finish_splice`]).
pub(crate) struct Prepared {
    terrain: encounter::RouteTerrain,
    deep: Vec<u32>,
    graph: encounter::RouteGraph,
    /// PATH-S5's change set ([`encounter::RouteTerrain::changes_from`]'s, read off the splice).
    dirty: Vec<usize>,
    moved: Option<Vec<u32>>,
    /// Whether it is the graph before ([`encounter::RouteGraph::differs_from`] finding
    /// nothing), and then whether on the same terrain graph ([`encounter::RouteGraph::same_shape`]).
    same: bool,
    shape_same: bool,
    /// Wall seconds: the terrain splice, the water, the components, the change set, the compare.
    times: [f64; 5],
}

/// **PATH-EXPORT: lineage slot `slot`'s graph carried from `old` (its cache, on an earlier
/// terrain of this world) to `l0`'s terrain**, the flips `cells` between: its terrain graph
/// spliced ([`encounter::RouteTerrain::spliced`]), its water read off this tick's shared read
/// `water` (as the next check would), its live graph's components repaired where the change
/// is ([`encounter::RouteGraph::spliced`]; labelled whole past the local bound), and its
/// change set and compare with the graph before read off the splice. Pure: it reads its
/// inputs alone, so lineages carry side by side ([`Fauna::warm_routes`]).
fn prepare_splice(view: &VoxelView<'_>, l0: &route_l0::RouteL0, slot: usize, old: &RouteCache, water: &encounter::RouteWater, cells: &[usize]) -> Option<Prepared> {
    let mut times = [0.0; 5];
    let t = std::time::Instant::now();
    let (mut terrain, sp) = l0.spliced(view, slot, &old.terrain, cells)?;
    times[0] = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    terrain.bind(water);
    let mut deep = Vec::new();
    if terrain.wade_m() >= 0.0 {
        terrain.resolve(water);
        terrain.deep_nodes(water, &mut deep);
    } else {
        let mut keep = Vec::new();
        terrain.wadeable(view, &mut keep);
        deep.extend((0..keep.len() as u32).filter(|&k| !keep[k as usize]));
    }
    times[1] = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    let from = old.shaped.as_ref().unwrap_or(&old.graph);
    let (graph, clean_flips) = match from.spliced(terrain.shape_graph(), &sp, &deep) {
        Some((g, _, flips)) => (g, Some(flips)),
        None => {
            let mut keep = vec![true; terrain.len()];
            for &k in &deep {
                keep[k as usize] = false;
            }
            (terrain.graph(&keep), None)
        }
    };
    times[2] = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    let mut dirty = Vec::new();
    let moved = terrain.changes_spliced(&old.terrain, &sp, &old.deep, &deep, &mut dirty);
    times[3] = t.elapsed().as_secs_f64();
    let t = std::time::Instant::now();
    let same = match clean_flips {
        Some(flips) => from.same_across(&graph, &sp, flips),
        None => old.graph.differs_from(&graph).is_none(),
    };
    let shape_same = same && if old.shaped.is_none() { from.same_shape_across(&graph, &sp) } else { old.graph.same_shape(&graph) };
    times[4] = t.elapsed().as_secs_f64();
    Some(Prepared { terrain, deep, graph, dirty, moved, same, shape_same, times })
}

/// **The shared water read for `now`** ([`encounter::RouteWater::read`]), past the shallowest
/// wade depth of all. FAUNA-MAPS M3: read again once `route_water_every_s` has passed since
/// the last read (on the layer's clock; at one tick or less, every tick, as before), or when
/// the last read does not cover `wade`. A new terrain's list is read on its first use.
/// TICK-TAILS: "passed" is a period of the schedule turning over on its own phase
/// ([`cubarium_voxel::cadence::ROUTE_WATER`]), so the read falls on the same ticks whenever the
/// world was loaded, and off the other periodic pieces' ticks.
fn route_water_due(w: &RouteWaterCache, config: &FaunaConfig, now: (u64, u64), wade: f64) -> bool {
    let every = cubarium_voxel::ticks_at_least_one(config.teachers.route_water_every_s);
    let period = |t: u64| cubarium_voxel::cadence::period_of(t, every, cubarium_voxel::cadence::ROUTE_WATER);
    let stale = match w.read {
        None => true,
        Some(at) if every <= 1 => at != now,
        Some((_, at)) => now.1 < at || period(now.1) != period(at),
    };
    stale || w.water.over() > wade || (w.water.cap() < wade && wade.is_finite())
}

fn read_route_water(w: &mut RouteWaterCache, config: &FaunaConfig, stats: &mut RouteStats, view: &VoxelView<'_>, now: (u64, u64), wade: f64) {
    if route_water_due(w, config, now, wade) {
        let wades = || config.founders.iter().map(|p| p.wade_depth_m(&p.adult_body())).filter(|d| *d >= 0.0);
        let over = wades().fold(wade, f64::min);
        // PATH-S4: depths summed only past the deepest finite wade.
        let cap = wades().filter(|d| d.is_finite()).fold(if wade.is_finite() { wade } else { 0.0 }, f64::max);
        #[cfg(feature = "profile")]
        let at = cubarium_voxel::profile::now();
        std::sync::Arc::make_mut(&mut w.water).read(view, over, cap);
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::WarmWater, at, false);
        w.read = Some(now);
        w.epoch += 1;
        stats.water_reads += 1;
        stats.water_wet += w.water.wet_len() as u64;
    }
}

/// **PATH-S2: the shared L0 of the current terrain** ([`route_l0::SharedL0`]) every
/// lineage's terrain graph is read off ([`Fauna::routes`]). PATH-S3: kept current across
/// terrain edits ([`route_l0::RouteL0`]: patched chunk by chunk, rebuilt whole as the plan's
/// fallback says).
#[derive(Clone, Debug)]
pub(crate) struct RouteL0Cache {
    /// The L0, with the world and solid version it reflects ([`VoxelView::solid_cache_key`]).
    l0: route_l0::RouteL0,
    /// Each lineage's slot in it ([`Founder::index`]), once annotated.
    slots: [Option<usize>; Founder::COUNT],
    /// The lineages that read their graph on this terrain (bit [`Founder::index`]): the ones
    /// the next whole build annotates in its first pass.
    asked: u32,
}

/// FAUNA-GROW: books its rule's time when dropped (a profile slot over a block with early exits).
#[cfg(feature = "profile")]
struct RuleTimer(cubarium_voxel::profile::rules::Rule, Option<std::time::Instant>);

#[cfg(feature = "profile")]
impl Drop for RuleTimer {
    fn drop(&mut self) {
        cubarium_voxel::profile::rules::book(self.0, self.1, false);
    }
}

/// ROUTE-GRAPH: the shared water read ([`encounter::RouteWater`]) and its keys.
#[derive(Clone, Debug)]
pub(crate) struct RouteWaterCache {
    key: (u64, u64),
    water: std::sync::Arc<encounter::RouteWater>,
    /// The (world, layer) tick of the last read.
    read: Option<(u64, u64)>,
    /// FAUNA-MAPS M3: which read this is, counted across caches (a new terrain's list
    /// carries the count on), so a lineage knows whether it resolved against it.
    epoch: u64,
}

impl Founder {
    /// **DOOR-ROUTE: the route rule's `passes_doors`** — whether this lineage walks through a
    /// door: the colonist alone. Its route graph (L0 bits, standable faces) and its motor
    /// read solidity off [`passage_view`]; every other lineage meets a door as a wall.
    #[inline]
    pub fn passes_doors(self) -> bool {
        matches!(self, Founder::Colonist)
    }
}

/// **DOOR-ROUTE: the view a lineage reads solidity off** — `view` with doors void
/// ([`VoxelView::doors_open`], by [`cubarium_voxel::Material::blocks`]) when it
/// `passes_doors`, `view` itself otherwise. The one predicate the door-passing lineage's
/// routes ([`route_l0`], [`encounter::RouteMap`]), its motor
/// (`body::resolve_motion_in`), its placement and its step-1 support test share.
#[inline]
pub fn passage_view<'a>(view: &VoxelView<'a>, passes_doors: bool) -> VoxelView<'a> {
    if passes_doors { view.doors_open() } else { *view }
}

/// **PATH-EXPORT: how a terrain change reaches the lineages' route graphs**
/// ([`Fauna::set_route_export`]). Every mode hands out the same graphs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RouteExport {
    /// Local: the shared L0 retested only near the flips, each lineage's graph carried across
    /// the change (`encounter::route_splice`).
    #[default]
    Local,
    /// The path before PATH-EXPORT: the L0's dirty chunks retested whole, each changed
    /// lineage's graph read off it whole and labelled whole (the readout's before arm).
    Global,
    /// Local, and every carried graph, its versions and its compare checked against the
    /// whole path's; a difference panics.
    Check,
}

/// ROUTE-GRAPH's readout ([`Fauna::route_stats`]): counts and wall seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RouteStats {
    /// PATH-S3: terrain changes the shared L0 followed by a patch, the chunks those patches
    /// rebuilt, and their wall seconds.
    pub l0_patches: u64,
    pub l0_patch_chunks: u64,
    pub l0_patch_s: f64,
    /// PATH-S3: whole L0 builds (the first, another world, an overflowed log, a batch past
    /// the limit), and their wall seconds.
    pub l0_builds: u64,
    pub l0_build_s: f64,
    /// PATH-S3: lineages that kept their terrain graph across a terrain change their graph
    /// did not see (rebound to the new water, no export).
    pub terrain_kept: u64,
    /// Terrain graphs built (a lineage's first read, or the terrain changed).
    pub terrain_builds: u64,
    pub terrain_s: f64,
    /// The longest single terrain build.
    pub terrain_max_s: f64,
    /// Per-tick water checks.
    pub checks: u64,
    pub check_s: f64,
    /// Graphs re-derived because a node's wadeability changed. PATH-S4: re-wetted
    /// ([`encounter::RouteGraph::rewet`]): the nodes flipped, the nodes the local repairs
    /// walked, the re-wettings that relabelled the whole graph (too many flips at once), and
    /// the components relabelled whole after a split search ran past its budget.
    pub derives: u64,
    pub derive_s: f64,
    pub flips: u64,
    pub rewet_visited: u64,
    pub rewet_whole: u64,
    pub rewet_over: u64,
    /// Changes that brought back the graph before the last one instead of a re-derivation.
    pub reuses: u64,
    /// Shared water reads (once a tick), and the faces they listed in all.
    pub water_reads: u64,
    pub water_wet: u64,
    /// PATH-S5: the cached route fields, per cache: hunters' (bounded), packs' (bounded, or
    /// whole-graph from a leader), dens' (whole-graph) and pups' (whole-graph, by water).
    pub hunt_fields: FieldStats,
    pub pack_fields: FieldStats,
    pub den_fields: FieldStats,
    pub pup_fields: FieldStats,
    /// PATH-S5: the wall seconds spent finding what a terrain change changed in each graph
    /// ([`encounter::RouteTerrain::changes_from`], the versions' cost).
    pub stamp_s: f64,
    /// PATH-EXPORT: the terrain-change rebuild split (wall seconds): the shared water face
    /// list made afresh ([`encounter::RouteWater::new`]); each changed lineage's terrain graph
    /// read off the L0 ([`route_l0::RouteL0::terrain`]); binding terrain graphs to the water
    /// (kept lineages too); the wadeability and component labelling of the live graph; and
    /// the compare with the graph before ([`encounter::RouteGraph::differs_from`]).
    pub water_new_s: f64,
    pub export_s: f64,
    /// PATH-EXPORT: of `bind_s`, the shared water read a carried graph takes for its tick
    /// (the read the next check would take).
    pub water_read_s: f64,
    /// PATH-EXPORT: of the terrain graphs built, the ones carried across a change.
    pub terrain_spliced: u64,
    pub bind_s: f64,
    pub label_s: f64,
    pub compare_s: f64,
}

/// PATH-S5's readout for one route-field cache ([`RouteStats`]): what it served and searched.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FieldStats {
    /// Searches run (a miss), and their wall seconds.
    pub builds: u64,
    pub build_s: f64,
    /// Served on the same graph `Arc`.
    pub same: u64,
    /// Served on another graph whose versions showed it unchanged ([`encounter::route_ver`]).
    pub kept: u64,
    /// Of those, renumbered onto a moved node numbering.
    pub renumbered: u64,
    /// The searches the keys before PATH-S5 would have run over the same requests (the graph
    /// `Arc`; for pups also the wade asked and `Pack::route_refresh_s`).
    pub old_builds: u64,
    /// Served fields recomputed and compared under [`Fauna::set_route_field_check`].
    pub checked: u64,
}

impl FieldStats {
    /// Add `o`'s counts and seconds (a decision's, applied as a claim: FAUNA-MAPS stage 1).
    pub(crate) fn absorb(&mut self, o: &FieldStats) {
        self.builds += o.builds;
        self.build_s += o.build_s;
        self.same += o.same;
        self.kept += o.kept;
        self.renumbered += o.renumbered;
        self.old_builds += o.old_builds;
        self.checked += o.checked;
    }
}

/// PATH-S5: which route-field cache ([`Fauna::route_field`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldCache {
    /// Hunters' ([`Fauna::hunt_path`]).
    Hunt,
    /// Packs' ([`Fauna::pack_path`]).
    Pack,
    /// Dens' ([`Fauna::den_path`]).
    Den,
}

/// PATH-S5's probe ([`Fauna::probe_route_field`]): which field, and how far.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RouteFieldProbe {
    /// A hunter's field, out to the steps given.
    Hunt(u32),
    /// A pack's field, out to the steps given (`u32::MAX`: the whole graph).
    Pack(u32),
    /// A den's field.
    Den,
    /// A pups' den field, keeping to the wade depth given, metres.
    Pup(f64),
}

/// A cached route field ([`Fauna::pack_path`], [`Fauna::den_path`], [`Fauna::hunt_path`]):
/// the graph it was last served on, its goal node there, the steps it reaches out to, the
/// steps from the goal, and what it holds on (PATH-S5, [`encounter::route_ver::FieldKey`]).
#[derive(Clone, Debug)]
pub(crate) struct PackPath {
    graph: std::sync::Arc<encounter::RouteGraph>,
    goal: usize,
    /// The steps the field reaches out to.
    steps: u32,
    field: std::sync::Arc<FxHashMap<usize, u32>>,
    key: encounter::route_ver::FieldKey,
}

impl PackPath {
    /// Whether it serves goal node `goal` on `graph` as it stands, without renumbering.
    pub(crate) fn holds(&self, graph: &std::sync::Arc<encounter::RouteGraph>, goal: usize) -> bool {
        use encounter::route_ver::Answer;
        self.goal == goal && matches!(encounter::route_ver::check(&self.key, &self.graph, graph), Answer::Same | Answer::Kept)
    }
}

/// PUP-HOME: a pack's pups' den route field ([`Fauna::pup_den_path`]): the graph it was last
/// served on and the den node there, the steps from the den, what it holds on (the lineage
/// graph's version, PATH-S5) and the nodes its search judged by their water ([`PupWater`]).
#[derive(Clone, Debug)]
pub(crate) struct PupPath {
    graph: std::sync::Arc<encounter::RouteGraph>,
    goal: usize,
    field: std::sync::Arc<FxHashMap<usize, u32>>,
    key: encounter::route_ver::FieldKey,
    water: PupWater,
    /// The rule before PATH-S5, shadowed for [`FieldStats::old_builds`]: the wade and tick it
    /// would have searched at last.
    old: (f64, u64),
}

/// **PATH-S5: the nodes a pup field's search judged by their water** ([`pack::wading_field`]),
/// by route chunk: the field holds while each one's water still judges the same against the
/// wade asked. A chunk none of whose nodes was refused, and whose deepest water the shared
/// read found ([`encounter::RouteWater::chunk_max`]) the wade asked covers, holds without a
/// look; any other has each of its judged nodes looked at again.
#[derive(Clone, Debug, Default)]
pub(crate) struct PupWater {
    /// Per route chunk with judged nodes: the chunk, whether any was refused, and the end of
    /// its run in `nodes`.
    chunks: Vec<(u32, bool, u32)>,
    /// The judged nodes (the goal aside, which the field always holds), chunk by chunk, each
    /// with whether its water admitted it.
    nodes: Vec<(u32, bool)>,
}

impl PupWater {
    /// `judged` (node, admitted) grouped by route chunk on `graph`.
    fn of(graph: &encounter::RouteGraph, judged: &[(u32, bool)]) -> PupWater {
        let across = encounter::route_ver::chunks_across(graph.width());
        let chunk = |k: u32| {
            let f = graph.faces[k as usize];
            encounter::route_ver::chunk_at(across, f.x, f.z)
        };
        let n = encounter::route_ver::chunk_count(graph.width(), graph.depth());
        let mut start = vec![0u32; n + 1];
        for &(k, _) in judged {
            start[chunk(k) + 1] += 1;
        }
        for c in 0..n {
            start[c + 1] += start[c];
        }
        let mut at = start.clone();
        let mut nodes = vec![(0u32, false); judged.len()];
        let mut refused = vec![false; n];
        for &(k, ok) in judged {
            let c = chunk(k);
            nodes[at[c] as usize] = (k, ok);
            at[c] += 1;
            refused[c] |= !ok;
        }
        let chunks = (0..n).filter(|&c| start[c + 1] > start[c]).map(|c| (c as u32, refused[c], start[c + 1])).collect();
        PupWater { chunks, nodes }
    }

    /// Whether every judged node's water still judges the same against `wade_m` on `view`,
    /// with `water` the shared read of this tick if there is one.
    fn holds(&self, view: &VoxelView<'_>, graph: &encounter::RouteGraph, wade_m: f64, water: Option<&encounter::RouteWater>) -> bool {
        let mut from = 0usize;
        for &(c, refused, end) in &self.chunks {
            let run = &self.nodes[from..end as usize];
            from = end as usize;
            if !refused && water.is_some_and(|w| wade_m <= w.cap() && w.chunk_max(c as usize) <= wade_m) {
                continue;
            }
            if run.iter().any(|&(k, ok)| pack::face_wades(view, graph, k as usize, wade_m) != ok) {
                return false;
            }
        }
        true
    }
}

/// One pack hunt or feast event (the minimal gut's repair 3 measure); not world state.
/// BONDS stage 1: each names the hound (`hound`) whose bookkeeping logged it, not a pack.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PackEvent {
    /// A pack took a target, with this many participants (the taker and its
    /// participating mates within `pack_radius_m`).
    /// `taker` is the member that chose `target` and `score` its choice score; `prev` is the
    /// pack's last target dropped alive with the score the taker gave it now (`None` when it
    /// does not sense it), the re-target's comparison (CHURN's readout).
    ChaseStart { tick: u64, hound: u64, participants: u32, taker: u64, target: u64, score: f64, prev: Option<u64>, prev_score: Option<f64> },
    /// A pack's target was dropped, and why; `by` is the member whose sampling dropped it.
    ChaseEnd { tick: u64, hound: u64, why: ChaseEnd, target: u64, by: u64 },
    /// A pack's feast, dead body `remains`, ended, with the carrion its members ate there, and
    /// why.
    FeastEnd { tick: u64, hound: u64, remains: u64, eaten: f64, why: FeastEnd },
}

/// Why a chase ended ([`PackEvent::ChaseEnd`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChaseEnd {
    /// The target is gone and its dead body lies in the world (REMAINS: its record, by its id).
    Killed,
    /// The target is gone with no body to eat (it left the world otherwise).
    Gone,
    /// `chase_give_up_s` passed.
    Late,
    /// A member that wants no food was under the chase floor.
    Spent,
    /// The target stood in another pack's territory.
    Trespass,
    /// No member had sensed it within the pursuit's memory (SENSES-CORE,
    /// [`PerceptionConfig::give_up_s`]).
    Lost,
    /// Its prospect fell under `Pack::break_off_below` (PACK-TUNE: the test went badly).
    BrokeOff,
    /// Another target scored past `Pack::switch_margin` of it and took the hunt (CHURN).
    Switched,
}

/// Why a feast ended ([`PackEvent::FeastEnd`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeastEnd {
    /// Its carcass was gone: eaten, or its record ended at `fauna.remains.spent_fraction`.
    Emptied,
    /// A new kill elsewhere became the pack's feast.
    Replaced,
}

impl FaunaCore {
    /// Cached world topology, with the legacy geometry cache as the ring fallback.
    pub(crate) fn geometry_wrap(&self) -> cubarium_voxel::WrapM {
        self.world_wrap.unwrap_or_else(|| cubarium_voxel::WrapM::ring(self.world_geometry.map_or(f64::INFINITY, |(r, _)| r), f64::INFINITY))
    }

    /// The layer's read surface ([`Fauna::view`]) over `animals` (ECS-S8b: a stage's frozen
    /// roster, [`ecs::Bodies::roster`]).
    pub(crate) fn view_of<'a>(&'a self, animals: &'a [Animal]) -> FaunaView<'a> {
        FaunaView {
            config: &self.config,
            tick: self.tick,
            animals,
            clutches: &self.clutches,
            larvae: &self.larvae,
            pods: &self.pods,
            eggs: &self.eggs,
            remains: &self.remains,
            ledger: &self.ledger,
            colony_events: &self.colony_events,
            // VEILHOUND-DISPLAY: the layer's own views carry none ([`Fauna::view`] does).
            displays: Displays::None,
        }
    }

    /// Record a colony moment for the presenter (COLONY-SHOW), dropping the oldest past
    /// [`colony::COLONY_EVENT_CAP`]. Serial code only (the colony step, the bite).
    pub(crate) fn note_colony_event(&mut self, e: colony::ColonyEvent) {
        self.colony_events.push(e);
        let over = self.colony_events.len().saturating_sub(colony::COLONY_EVENT_CAP);
        if over > 0 {
            self.colony_events.drain(..over);
        }
    }

    /// Lineage `founder`'s walking route graph ([`Fauna::routes`]).
    pub(crate) fn pack_routes(
        &mut self,
        view: &VoxelView<'_>,
        founder: Founder,
    ) -> std::sync::Arc<encounter::RouteGraph> {
        self.routes(view, founder)
    }

    /// **Lineage `founder`'s walking route graph, current** (ROUTE-GRAPH): what
    /// [`FaunaConfig::walking_graph`] builds from `view`, kept rather than rebuilt. One cache
    /// per lineage, whichever asks ([`RouteCache`]):
    ///
    /// - the terrain graph ([`encounter::RouteTerrain`]) is rebuilt only when solidity
    ///   changes (`VoxelView::solid_cache_key`: the world and its `solid_version`; a soil ↔
    ///   rock change reads the same to every node and edge test, PATH-S1);
    /// - every `route_water_every_s` (FAUNA-MAPS M3; at one tick or less, once a tick), the
    ///   nodes' water is read against the adult's wade depth (PATH-S4: off the world's wet set,
    ///   [`encounter::RouteWater::read`]), each lineage re-resolves against that read on its
    ///   turn (one lineage a tick, so a wade mask can be the period plus a tick a lineage old),
    ///   and only the nodes whose wadeability changed are flipped on the graph's wet mask, its
    ///   components repaired where they are ([`encounter::RouteGraph::rewet`]). A terrain
    ///   change reads and resolves at once.
    ///
    /// PATH-S2: every lineage's terrain graph is read off one shared L0 per terrain
    /// ([`RouteL0Cache`]). The first lineage to ask after a terrain change builds it, in one
    /// pass for every lineage that read its graph on the terrain before (and itself); a
    /// lineage asking later is annotated onto it then. Each lineage still takes its terrain
    /// graph, and reads its water, when it first asks, as before.
    ///
    /// So the graph handed out is a new `Arc` exactly when the graph changed (a terrain change
    /// that leaves it as it was keeps the old one). PATH-S5: each graph handed out carries its
    /// versions ([`encounter::route_ver::Stamp`]: its numbering, its own version and one per
    /// route chunk, bumped where its nodes, rows or wet mask changed), and the route fields
    /// cached on it ([`Fauna::route_field`], [`Fauna::pup_den_path`]) hold while what their
    /// search read keeps its versions. Water added between two reads in the same tick is read
    /// at the next read. A view with no terrain key (terrain alone) is built afresh every call.
    /// FAUNA-PAR: lineage `founder`'s graph as [`Fauna::routes`] would hand it out now, when it
    /// needs no work (checked this tick on this terrain); `None` when it would. A view with
    /// no terrain key builds it afresh, as `routes` does.
    pub(crate) fn routes_current(&self, view: &VoxelView<'_>, founder: Founder) -> Option<std::sync::Arc<encounter::RouteGraph>> {
        let now = (view.tick, self.tick);
        let Some(key) = view.solid_cache_key() else {
            let phys = *self.config.founder(founder);
            return Some(std::sync::Arc::new(self.config.walking_graph(&passage_view(view, founder.passes_doors()), &phys)));
        };
        let c = self.pack_routes.get(&founder.index())?;
        (c.terrain_key == key && c.checked == now).then(|| c.graph.clone())
    }

    /// FAUNA-PAR: some graph for a decision that bailed (its answer is thrown away).
    pub(crate) fn routes_any(&self, view: &VoxelView<'_>, founder: Founder) -> std::sync::Arc<encounter::RouteGraph> {
        match self.pack_routes.get(&founder.index()) {
            Some(c) => c.graph.clone(),
            None => {
                let phys = *self.config.founder(founder);
                std::sync::Arc::new(self.config.walking_graph(&passage_view(view, founder.passes_doors()), &phys))
            }
        }
    }

    pub(crate) fn routes(&mut self, view: &VoxelView<'_>, founder: Founder) -> std::sync::Arc<encounter::RouteGraph> {
        if let Some(saved) = self.saved_routes.take() { saved.restore(self, view); }
        self.startup = None;
        let now = (view.tick, self.tick);
        let Some(key) = view.solid_cache_key() else {
            let phys = *self.config.founder(founder);
            return std::sync::Arc::new(self.config.walking_graph(&passage_view(view, founder.passes_doors()), &phys));
        };
        #[cfg(feature = "profile")]
        let _reader_timer = self
            .pack_routes
            .get(&founder.index())
            .is_some_and(|c| c.terrain_key != key)
            .then(|| cubarium_voxel::profile::reader_timer(cubarium_voxel::profile::Reader::RouteGraph));
        if let Some(l) = self.route_l0.as_mut().filter(|l| l.l0.key() == Some(key)) {
            l.asked |= 1 << founder.index();
        }
        // PATH-S3: after a terrain change, a lineage whose graph the change did not touch (the
        // shared L0's patch left its bits in every rebuilt chunk as they were) keeps its
        // terrain graph and its live graph, rebound to the new terrain's water read.
        if let Some(was) = self.pack_routes.get(&founder.index()).map(|c| c.terrain_key).filter(|&k| k != key) {
            #[cfg(feature = "profile")]
            let _kept_timer = RuleTimer(cubarium_voxel::profile::rules::Rule::WarmKept, cubarium_voxel::profile::now());
            self.sync_route_l0(view, founder, key);
            let l = self.route_l0.as_ref().expect("synced above");
            if l.slots[founder.index()].is_some_and(|s| l.l0.unchanged_since(s, was)) {
                self.ensure_route_water(view, key);
                let w = self.route_water.as_ref().expect("made above");
                let c = self.pack_routes.get_mut(&founder.index()).expect("found above");
                let t = std::time::Instant::now();
                std::sync::Arc::make_mut(&mut c.terrain).bind(&w.water);
                self.route_stats.bind_s += t.elapsed().as_secs_f64();
                c.terrain_key = key;
                // Read its water afresh below, as after any terrain change.
                c.checked = (u64::MAX, u64::MAX);
                c.water_seen = None;
                self.route_stats.terrain_kept += 1;
            }
        }
        let stats = &mut self.route_stats;
        if let Some(c) = self.pack_routes.get_mut(&founder.index())
            && c.terrain_key == key
        {
            if c.checked == now {
                return c.graph.clone();
            }
            c.checked = now;
            let t0 = std::time::Instant::now();
            let wade = c.terrain.wade_m();
            let mut flips: Vec<(u32, bool)> = Vec::new();
            if wade >= 0.0 && let Some(w) = self.route_water.as_mut().filter(|w| w.key == key) {
                read_route_water(w, &self.config, stats, view, now, wade);
                // FAUNA-MAPS M3: a lineage behind the last read re-resolves on its turn, one
                // lineage a tick (none waits on a clock of one tick or less), or at once when a
                // terrain change rebound it, or when it is two reads behind: turns go in query
                // order, so on a period shorter than the lineage count the first lineages would
                // otherwise take every turn and the later ones never see the water.
                let stagger = cubarium_voxel::ticks_at_least_one(self.config.teachers.route_water_every_s) > 1;
                let forced = c.water_seen.is_none_or(|seen| w.epoch.saturating_sub(seen) >= 2);
                let turn = !stagger || forced || self.route_resolved != Some(now);
                let resolve = c.water_seen != Some(w.epoch) && turn;
                if resolve && stagger && !forced {
                    self.route_resolved = Some(now);
                }
                #[cfg(feature = "profile")]
                if !resolve && cubarium_voxel::profile::oracle::on() {
                    // `wade_mask_age`: would a fresh read and resolve mask the same nodes as
                    // the mask this lineage keeps a while longer?
                    let mut fresh = (*w.water).clone();
                    fresh.read(view, w.water.over(), w.water.cap());
                    let mut terrain = (*c.terrain).clone();
                    terrain.resolve(&fresh);
                    let mut deep = Vec::new();
                    terrain.deep_nodes(&fresh, &mut deep);
                    cubarium_voxel::profile::oracle::book(cubarium_voxel::profile::oracle::Check::WadeMaskAge, deep == c.deep);
                }
                let mut deep = Vec::new();
                if resolve {
                    c.water_seen = Some(w.epoch);
                    #[cfg(feature = "profile")]
                    let at = cubarium_voxel::profile::now();
                    std::sync::Arc::make_mut(&mut c.terrain).resolve(&w.water);
                    c.terrain.deep_nodes(&w.water, &mut deep);
                    #[cfg(feature = "profile")]
                    cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::WarmDeep, at, deep != c.deep);
                } else {
                    deep.clone_from(&c.deep);
                }
                if deep != c.deep {
                    // A node toggling about its wade depth brings back the graph before the
                    // last change: the same nodes, so the same graph.
                    if let Some((prev_deep, prev_graph, prev_shaped)) = c.prev.take_if(|(d, _, _)| *d == deep) {
                        let old = (
                            std::mem::replace(&mut c.deep, prev_deep),
                            std::mem::replace(&mut c.graph, prev_graph),
                            std::mem::replace(&mut c.shaped, prev_shaped),
                        );
                        c.prev = Some(old);
                        stats.reuses += 1;
                    } else {
                        flips = flips_between(&c.deep, &deep);
                        c.prev = Some((std::mem::replace(&mut c.deep, deep), c.graph.clone(), c.shaped.clone()));
                    }
                }
            } else {
                let mut keep = Vec::new();
                c.terrain.wadeable(view, &mut keep);
                let deep: Vec<u32> = (0..keep.len() as u32).filter(|&k| !keep[k as usize]).collect();
                if deep != c.deep {
                    flips = flips_between(&c.deep, &deep);
                    c.deep = deep;
                    c.prev = None;
                }
            }
            stats.checks += 1;
            stats.check_s += t0.elapsed().as_secs_f64();
            if !flips.is_empty() {
                // PATH-S4: the changed nodes masked or unmasked on the graph as it was, its
                // components repaired where they are; no whole-graph remap.
                let t1 = std::time::Instant::now();
                let from = c.shaped.take().unwrap_or_else(|| c.graph.clone());
                let (mut graph, how) = from.rewet(&flips);
                // PATH-S5: the flipped nodes' chunks changed, the numbering did not.
                if let Some(st) = from.stamp.as_deref() {
                    let dirty = flips.iter().map(|&(k, _)| {
                        let f = from.faces[k as usize];
                        encounter::route_ver::chunk_at(st.across, f.x, f.z)
                    });
                    graph.stamp = Some(std::sync::Arc::new(st.derived(&mut self.route_versions, dirty, None)));
                }
                c.graph = std::sync::Arc::new(graph);
                #[cfg(feature = "profile")]
                cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::WarmRewet, cubarium_voxel::profile::fine().then_some(t1), !how.local);
                stats.derives += 1;
                stats.derive_s += t1.elapsed().as_secs_f64();
                stats.flips += how.flips as u64;
                stats.rewet_visited += how.visited as u64;
                stats.rewet_whole += u64::from(!how.local);
                stats.rewet_over += how.over_budget as u64;
            }
            return c.graph.clone();
        }
        let t0 = std::time::Instant::now();
        self.ensure_route_water(view, key);
        // PATH-EXPORT: a lineage with a graph on an earlier terrain of this world carries it
        // across the change where it can (re-read off the L0 only near the flips).
        if self.route_export != RouteExport::Global {
            self.sync_route_l0(view, founder, key);
            if let Some(graph) = self.splice_routes(view, founder, key, now, t0) {
                return graph;
            }
        }
        #[cfg(feature = "profile")]
        let shared_at = std::time::Instant::now();
        let mut terrain = self.walking_terrain_on_l0(view, founder, key);
        #[cfg(feature = "profile")]
        let shared_ms = shared_at.elapsed().as_secs_f64() * 1000.0;
        let t = std::time::Instant::now();
        if let Some(w) = &self.route_water {
            terrain.bind(&w.water);
        }
        self.route_stats.bind_s += t.elapsed().as_secs_f64();
        let t = std::time::Instant::now();
        let mut keep = Vec::new();
        terrain.wadeable(view, &mut keep);
        let deep: Vec<u32> = (0..keep.len() as u32).filter(|&k| !keep[k as usize]).collect();
        let mut graph = terrain.graph(&keep);
        self.route_stats.label_s += t.elapsed().as_secs_f64();
        // PATH-S5: its versions, from the graph before on the terrain before (the chunks
        // whose nodes, rows or masks changed bumped; a new numbering when the nodes moved), or
        // fresh.
        let (w, d) = (view.config.width, view.config.depth);
        let t_stamp = std::time::Instant::now();
        let before = self.pack_routes.get(&founder.index()).filter(|old| old.terrain_key.0 == key.0).and_then(|old| {
            let st = old.shaped.as_ref().unwrap_or(&old.graph).stamp.clone()?;
            let mut dirty = Vec::new();
            let moved = terrain.changes_from(&old.terrain, &old.deep, &deep, &mut dirty).ok()?;
            Some((st, dirty, moved))
        });
        let stamp = match before {
            Some((st, dirty, moved)) => st.derived(&mut self.route_versions, dirty, moved.map(Into::into)),
            None => encounter::route_ver::Stamp::fresh(&mut self.route_versions, w, d),
        };
        graph.stamp = Some(std::sync::Arc::new(stamp));
        self.route_stats.stamp_s += t_stamp.elapsed().as_secs_f64();
        let mut graph = std::sync::Arc::new(graph);
        let mut shaped = None;
        let t = std::time::Instant::now();
        // A terrain change that leaves this lineage's graph as it was keeps its Arc, so the
        // fields keyed on it stay. PATH-S4: on another terrain graph (the change was under
        // its masked nodes) the new graph is kept beside it, in the numbering the next water
        // changes are read in.
        if let Some(old) = self.pack_routes.get(&founder.index())
            && old.graph.differs_from(&graph).is_none()
        {
            if !old.graph.same_shape(&graph) {
                shaped = Some(graph.clone());
            }
            graph = old.graph.clone();
        }
        let stats = &mut self.route_stats;
        stats.compare_s += t.elapsed().as_secs_f64();
        stats.terrain_builds += 1;
        stats.terrain_s += t0.elapsed().as_secs_f64();
        stats.terrain_max_s = stats.terrain_max_s.max(t0.elapsed().as_secs_f64());
        #[cfg(feature = "profile")]
        if std::env::var_os("CUBARIUM_ROUTE_BUILD_TRACE").is_some() {
            eprintln!("route-build tick={} world_tick={} lineage_index={} nodes={} deep={} total_ms={:.3} terrain_ms={shared_ms:.3}",
                self.tick, view.tick, founder.index(), terrain.len(), deep.len(), t0.elapsed().as_secs_f64() * 1000.0);
        }
        let terrain = std::sync::Arc::new(terrain);
        self.pack_routes.insert(founder.index(), RouteCache { terrain_key: key, terrain, deep, checked: now, water_seen: self.route_water.as_ref().map(|w| w.epoch), graph: graph.clone(), shaped, prev: None });
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::WarmBuild, cubarium_voxel::profile::fine().then_some(t0), false);
        graph
    }

    /// PATH-S2: lineage `founder`'s terrain graph ([`FaunaConfig::walking_terrain`]'s, node
    /// for node) read off the shared L0 of the terrain keyed `key` ([`Fauna::sync_route_l0`]).
    fn walking_terrain_on_l0(&mut self, view: &VoxelView<'_>, founder: Founder, key: (u64, u64)) -> encounter::RouteTerrain {
        self.sync_route_l0(view, founder, key);
        let l = self.route_l0.as_ref().expect("synced above");
        let slot = l.slots[founder.index()].expect("annotated above");
        let t = std::time::Instant::now();
        let terrain = l.l0.terrain(view, slot, self.config.founder(founder));
        self.route_stats.export_s += t.elapsed().as_secs_f64();
        terrain
    }

    /// The shared water face list for the terrain keyed `key`, made if it is not yet: carried
    /// from the list before when the edit log lists the flips since (PATH-EXPORT: only the
    /// flipped columns re-read), else read whole.
    fn ensure_route_water(&mut self, view: &VoxelView<'_>, key: (u64, u64)) {
        if self.route_water.as_ref().is_some_and(|w| w.key == key) {
            return;
        }
        let t = std::time::Instant::now();
        let carried = (self.route_export != RouteExport::Global)
            .then(|| self.route_water.as_ref().filter(|w| w.key.0 == key.0))
            .flatten()
            .and_then(|w| {
                let cells: Vec<usize> = view.solid_changes_since(w.key.1)?.collect();
                w.water.spliced(view, &cells)
            });
        let water = match carried {
            Some(water) => {
                if self.route_export == RouteExport::Check {
                    assert!(water.same_faces(&encounter::RouteWater::new(view)), "PATH-EXPORT: the carried water face list differs from a fresh one");
                }
                water
            }
            None => encounter::RouteWater::new(view),
        };
        let epoch = self.route_water.as_ref().map_or(0, |w| w.epoch);
        self.route_water = Some(RouteWaterCache { key, water: std::sync::Arc::new(water), read: None, epoch });
        self.route_stats.water_new_s += t.elapsed().as_secs_f64();
    }

    /// **PATH-EXPORT: lineage `founder`'s graph carried across the terrain change to `key`**
    /// (`encounter::route_splice`): [`prepare_splice`]'s carried graph finished here
    /// ([`Fauna::finish_splice`]). `None` when it cannot be carried (no graph before on this
    /// world, an overflowed log, a change too large): the whole path. The L0 must be synced
    /// to `key`.
    fn splice_routes(&mut self, view: &VoxelView<'_>, founder: Founder, key: (u64, u64), now: (u64, u64), t0: std::time::Instant) -> Option<std::sync::Arc<encounter::RouteGraph>> {
        let input = self.splice_input(view, founder, key)?;
        let wade = self.pack_routes.get(&founder.index()).expect("an input has a graph before").terrain.wade_m();
        if wade >= 0.0 {
            let t = std::time::Instant::now();
            let w = self.route_water.as_mut().filter(|w| w.key == key).expect("made above");
            read_route_water(w, &self.config, &mut self.route_stats, view, now, wade);
            self.route_stats.water_read_s += t.elapsed().as_secs_f64();
        }
        let p = {
            let l = self.route_l0.as_ref().expect("synced");
            let w = self.route_water.as_ref().expect("made above");
            prepare_splice(view, &l.l0, input.0, self.pack_routes.get(&founder.index()).expect("found"), &w.water, &input.1)?
        };
        Some(self.finish_splice(view, founder, key, now, p, t0))
    }

    /// PATH-EXPORT: lineage `founder`'s slot and the flips since its graph before, when that
    /// graph can be carried to `key` (one before on this world, the log not overflowed, the
    /// L0 synced and the lineage in it).
    fn splice_input(&self, view: &VoxelView<'_>, founder: Founder, key: (u64, u64)) -> Option<(usize, Vec<usize>)> {
        let old = self.pack_routes.get(&founder.index()).filter(|o| o.terrain_key.0 == key.0 && o.terrain_key != key)?;
        let l = self.route_l0.as_ref().filter(|l| l.l0.key() == Some(key))?;
        let slot = l.slots[founder.index()]?;
        let cells: Vec<usize> = view.solid_changes_since(old.terrain_key.1)?.collect();
        Some((slot, cells))
    }

    /// **PATH-EXPORT: a carried graph finished**: checked against the whole path under
    /// `RouteExport::Check`, stamped with its versions (PATH-S5, in the order the lineages ask,
    /// as the whole path stamps them), kept as the graph before when it is the same graph, and
    /// cached.
    fn finish_splice(&mut self, view: &VoxelView<'_>, founder: Founder, key: (u64, u64), now: (u64, u64), p: Prepared, t0: std::time::Instant) -> std::sync::Arc<encounter::RouteGraph> {
        let Prepared { terrain, deep, mut graph, dirty, moved, same, shape_same, times } = p;
        let old = self.pack_routes.get(&founder.index()).expect("a carried graph has one before");
        if self.route_export == RouteExport::Check {
            let l = self.route_l0.as_ref().expect("synced");
            let slot = l.slots[founder.index()].expect("in the L0");
            let whole = l.l0.terrain(view, slot, self.config.founder(founder));
            if let Some(why) = terrain.differs_in_arrays(&whole) {
                panic!("PATH-EXPORT: {founder:?}'s spliced terrain graph differs from the whole export: {why}");
            }
            let mut keep = Vec::new();
            terrain.wadeable(view, &mut keep);
            let fresh = terrain.graph(&keep);
            let mask: Vec<u32> = (0..keep.len() as u32).filter(|&k| !keep[k as usize]).collect();
            assert_eq!(mask, deep, "PATH-EXPORT: {founder:?}'s deep nodes from the water read differ from wadeable's");
            if let Some(why) = graph.differs_from(&fresh).or_else(|| graph.labels_differ()) {
                panic!("PATH-EXPORT: {founder:?}'s spliced live graph differs from a fresh labelling: {why}");
            }
            let mut want = Vec::new();
            let moved_want = terrain.changes_from(&old.terrain, &old.deep, &deep, &mut want).expect("comparable graphs");
            let (mut a, mut b) = (dirty.clone(), want);
            a.sort_unstable();
            a.dedup();
            b.sort_unstable();
            b.dedup();
            assert!(a == b && moved == moved_want, "PATH-EXPORT: {founder:?}'s spliced change set differs from changes_from's");
            assert_eq!(same, old.graph.differs_from(&graph).is_none(), "PATH-EXPORT: {founder:?}'s spliced compare differs from differs_from's");
            if same {
                assert_eq!(shape_same, old.graph.same_shape(&graph), "PATH-EXPORT: {founder:?}'s spliced shape compare differs from same_shape's");
            }
        }
        // PATH-S5: its versions, read off the splice.
        let t_stamp = std::time::Instant::now();
        let from = old.shaped.as_ref().unwrap_or(&old.graph);
        let stamp = match from.stamp.clone() {
            Some(st) => st.derived(&mut self.route_versions, dirty, moved.map(Into::into)),
            None => encounter::route_ver::Stamp::fresh(&mut self.route_versions, view.config.width, view.config.depth),
        };
        graph.stamp = Some(std::sync::Arc::new(stamp));
        // The same graph as before keeps its Arc (`Fauna::routes`).
        let mut graph = std::sync::Arc::new(graph);
        let mut shaped = None;
        if same {
            if !shape_same {
                shaped = Some(graph.clone());
            }
            graph = old.graph.clone();
        }
        let stats = &mut self.route_stats;
        stats.export_s += times[0];
        stats.bind_s += times[1];
        stats.label_s += times[2];
        stats.stamp_s += times[3] + t_stamp.elapsed().as_secs_f64();
        stats.compare_s += times[4];
        stats.terrain_builds += 1;
        stats.terrain_spliced += 1;
        stats.terrain_s += t0.elapsed().as_secs_f64();
        stats.terrain_max_s = stats.terrain_max_s.max(t0.elapsed().as_secs_f64());
        let terrain = std::sync::Arc::new(terrain);
        self.pack_routes.insert(founder.index(), RouteCache { terrain_key: key, terrain, deep, checked: now, water_seen: self.route_water.as_ref().map(|w| w.epoch), graph: graph.clone(), shaped, prev: None });
        #[cfg(feature = "profile")]
        cubarium_voxel::profile::rules::book(cubarium_voxel::profile::rules::Rule::WarmBuild, cubarium_voxel::profile::fine().then_some(t0), false);
        graph
    }

    /// **PATH-EXPORT: every lineage in `founders` brought to `view`'s terrain**, as
    /// [`Fauna::routes`] for each in turn would, the lineages whose graphs a terrain change
    /// carries ([`prepare_splice`]) carried side by side on the compute pool. Each carried
    /// graph is a pure function of its graph before, the shared L0 and this tick's water
    /// read, so the pool changes nothing they hold; they are finished (stamped, cached) in
    /// `founders`' order, as the calls in turn finish them.
    pub(crate) fn warm_routes(&mut self, view: &VoxelView<'_>, founders: &[Founder]) {
        self.startup = None;
        let threads = self.pool_threads.max(1);
        let Some(key) = view.solid_cache_key().filter(|_| threads > 1 && self.route_export != RouteExport::Global) else {
            for &f in founders {
                let _ = self.routes(view, f);
            }
            return;
        };
        let now = (view.tick, self.tick);
        let t0 = std::time::Instant::now();
        // The shared state the calls in turn would bring up first: the L0 (each stale
        // lineage synced in turn), the water face list and this tick's read.
        let stale: Vec<Founder> = founders.iter().copied().filter(|f| self.pack_routes.get(&f.index()).is_some_and(|c| c.terrain_key != key)).collect();
        if stale.len() < 2 {
            for &f in founders {
                let _ = self.routes(view, f);
            }
            return;
        }
        for &f in &stale {
            self.sync_route_l0(view, f, key);
        }
        let carried: Vec<(Founder, usize, Vec<usize>)> = stale
            .iter()
            .filter(|f| {
                let l = self.route_l0.as_ref().expect("synced");
                let was = self.pack_routes[&f.index()].terrain_key;
                !l.slots[f.index()].is_some_and(|s| l.l0.unchanged_since(s, was))
            })
            .filter_map(|&f| self.splice_input(view, f, key).map(|(slot, cells)| (f, slot, cells)))
            .collect();
        if carried.len() < 2 {
            for &f in founders {
                let _ = self.routes(view, f);
            }
            return;
        }
        self.ensure_route_water(view, key);
        if let Some(wade) = carried.iter().map(|(f, _, _)| self.pack_routes[&f.index()].terrain.wade_m()).find(|&w| w >= 0.0) {
            let t = std::time::Instant::now();
            let w = self.route_water.as_mut().expect("made above");
            read_route_water(w, &self.config, &mut self.route_stats, view, now, wade);
            self.route_stats.water_read_s += t.elapsed().as_secs_f64();
        }
        let prepared: Vec<Option<Prepared>> = {
            let l0 = &self.route_l0.as_ref().expect("synced").l0;
            let water = &*self.route_water.as_ref().expect("made above").water;
            let caches = &self.pack_routes;
            let jobs: Vec<crate::par::Job<'_, Option<Prepared>>> = carried
                .iter()
                .map(|(f, slot, cells)| -> crate::par::Job<'_, Option<Prepared>> {
                    let old = &caches[&f.index()];
                    let slot = *slot;
                    Box::new(move || prepare_splice(view, l0, slot, old, water, cells))
                })
                .collect();
            crate::par::run(threads, jobs)
        };
        let mut ready: Vec<(Founder, Prepared)> = carried.iter().map(|c| c.0).zip(prepared).filter_map(|(f, p)| p.map(|p| (f, p))).collect();
        for &f in founders {
            match ready.iter().position(|(g, _)| *g == f) {
                Some(at) => {
                    let (_, p) = ready.swap_remove(at);
                    let _ = self.finish_splice(view, f, key, now, p, t0);
                }
                None => {
                    let _ = self.routes(view, f);
                }
            }
        }
    }

    /// **The shared L0 brought to the terrain keyed `key`, annotated for `founder`.**
    /// PATH-S3: a terrain change the edit log lists in full and that dirties at most a
    /// quarter of the chunks is patched chunk by chunk ([`route_l0::RouteL0`]); otherwise
    /// (the first read, another world, an overflowed log, a wider batch) the L0 is built
    /// whole, in one pass for the lineages that read their graph on the terrain before and
    /// `founder` (PATH-S2). A lineage not yet in it is annotated onto it.
    fn sync_route_l0(&mut self, view: &VoxelView<'_>, founder: Founder, key: (u64, u64)) {
        let v = view.config.voxel_m;
        let (clear, line) = (self.config.route_clearance_m, self.config.route_line_clearance_m);
        let config = &self.config;
        let lineage = |f: Founder| route_l0::Lineage::of(config.founder(f), v, clear, line, f64::INFINITY).passing_doors(f.passes_doors());
        let bit = 1u32 << founder.index();
        let stats = &mut self.route_stats;
        // PATH-EXPORT: the patch on the pool, retesting only near the flips (the whole-chunk
        // retest is the before arm's).
        let global = self.route_export == RouteExport::Global;
        let (threads, near) = (if global { 1 } else { self.pool_threads.max(1) }, !global);
        let stale = self.route_l0.as_ref().is_none_or(|l| l.l0.key() != Some(key));
        if stale {
            let t0 = std::time::Instant::now();
            let patched = self.route_l0.as_mut().is_some_and(|l| {
                let limit = l.l0.chunk_count() / route_l0::GLOBAL_FRACTION_DENOM;
                match l.l0.patch(view, threads, limit, near) {
                    Ok(u) => {
                        if let RouteUpdate::Local { chunks, .. } = u {
                            stats.l0_patches += 1;
                            stats.l0_patch_chunks += chunks as u64;
                        }
                        l.asked = bit;
                        true
                    }
                    Err(_) => false,
                }
            });
            if patched {
                stats.l0_patch_s += t0.elapsed().as_secs_f64();
            } else {
                let want = self.route_l0.as_ref().map_or(0, |l| l.asked) | bit;
                let founders: Vec<Founder> = Founder::ALL.into_iter().filter(|f| want & 1 << f.index() != 0).collect();
                let l0 = route_l0::RouteL0::build(view, &founders.iter().map(|&f| lineage(f)).collect::<Vec<_>>(), threads);
                let mut slots = [None; Founder::COUNT];
                for (k, f) in founders.iter().enumerate() {
                    slots[f.index()] = Some(k);
                }
                self.route_l0 = Some(RouteL0Cache { l0, slots, asked: bit });
                stats.l0_builds += 1;
                stats.l0_build_s += t0.elapsed().as_secs_f64();
            }
        }
        let l = self.route_l0.as_mut().expect("built above");
        l.asked |= bit;
        if l.slots[founder.index()].is_none() {
            l.slots[founder.index()] = Some(l.l0.annotate_one(view, lineage(founder), threads));
        }
    }

    /// ROUTE-GRAPH's readout: the terrain builds, water checks and re-derivations the walking
    /// graphs have cost this session.
    pub fn route_stats(&self) -> RouteStats {
        self.route_stats
    }

    /// **PATH-EXPORT's probe** (the `route_dig_cost` example): lineage `founder`'s walking
    /// route graph as the animals read it ([`Fauna::routes`]).
    #[doc(hidden)]
    pub fn probe_routes(&mut self, view: &VoxelView<'_>, founder: Founder) -> std::sync::Arc<encounter::RouteGraph> {
        self.routes(view, founder)
    }

    /// **PATH-EXPORT's probe**: every lineage in `founders` brought to `view`'s terrain in one
    /// batch, as a step's warm brings them ([`Fauna::warm_routes`]).
    #[doc(hidden)]
    pub fn probe_warm_routes(&mut self, view: &VoxelView<'_>, founders: &[Founder]) {
        self.warm_routes(view, founders);
    }

    /// **PATH-S5: a cached route field** — `id`'s in cache `which`, the steps from node `goal`
    /// of `graph` out to `max_steps` (`u32::MAX`: the whole graph), what
    /// [`encounter::RouteGraph::distances`] finds. Served from the cache when the field there
    /// was found from the same goal at least that far out and still holds
    /// ([`encounter::route_ver::check`]: the same graph, or a bounded field whose chunks kept
    /// their versions, renumbered if only the numbering moved, or an unbounded one on the same
    /// lineage graph version); else searched and cached.
    pub(crate) fn route_field(
        &mut self,
        which: FieldCache,
        graph: &std::sync::Arc<encounter::RouteGraph>,
        id: u64,
        goal: usize,
        max_steps: u32,
    ) -> std::sync::Arc<FxHashMap<usize, u32>> {
        let check = self.route_field_check;
        let (cache, stats): (&mut dyn FieldStore, _) = match which {
            FieldCache::Hunt => unreachable!("a hunter's route field is its own side state (ECS-S8b: Cx::hunt_path)"),
            FieldCache::Pack => (&mut self.pack_paths, &mut self.route_stats.pack_fields),
            FieldCache::Den => (&mut self.den_paths, &mut self.route_stats.den_fields),
        };
        FaunaCore::field_cached(cache, stats, check, which, graph, id, goal, max_steps)
    }

    /// [`FaunaCore::route_field`] on the cache `cache` (a pack-keyed map, or a lane's hunters'
    /// side kind) with its readout `stats`; `check` is [`FaunaCore::set_route_field_check`]'s.
    #[allow(clippy::too_many_arguments)]
    fn field_cached(
        cache: &mut dyn FieldStore,
        stats: &mut FieldStats,
        check: bool,
        which: FieldCache,
        graph: &std::sync::Arc<encounter::RouteGraph>,
        id: u64,
        goal: usize,
        max_steps: u32,
    ) -> std::sync::Arc<FxHashMap<usize, u32>> {
        use encounter::route_ver::{Answer, FieldKey};
        if let Some(p) = cache.get_mut(&id).filter(|p| p.steps >= max_steps) {
            let answer = encounter::route_ver::check(&p.key, &p.graph, graph);
            if !(answer == Answer::Same && p.goal == goal) {
                stats.old_builds += 1;
            }
            let served = match answer {
                Answer::Same => p.goal == goal,
                Answer::Kept if p.goal == goal => {
                    p.graph = graph.clone();
                    true
                }
                Answer::Renumber => match encounter::route_ver::renumber(graph, p.goal, goal, &p.field) {
                    Some(field) => {
                        p.goal = goal;
                        p.field = std::sync::Arc::new(field);
                        p.graph = graph.clone();
                        if let (FieldKey::Bounded { numbering, .. }, Some(st)) = (&mut p.key, graph.stamp.as_deref()) {
                            *numbering = st.numbering;
                        }
                        stats.renumbered += 1;
                        true
                    }
                    None => false,
                },
                _ => false,
            };
            if served {
                if answer == Answer::Same {
                    stats.same += 1;
                } else {
                    stats.kept += 1;
                }
                if check {
                    let fresh = graph.distances(goal, p.steps);
                    assert!(*p.field == fresh, "PATH-S5: the {which:?} field cached for {id} ({answer:?}) differs from a fresh search: {} nodes against {}", p.field.len(), fresh.len());
                    stats.checked += 1;
                }
                return p.field.clone();
            }
        } else {
            stats.old_builds += 1;
        }
        let t0 = std::time::Instant::now();
        let field = graph.distances(goal, max_steps);
        let key = FieldKey::of(graph, &field, max_steps);
        let field = std::sync::Arc::new(field);
        cache.insert(id, PackPath { graph: graph.clone(), goal, steps: max_steps, field: field.clone(), key });
        stats.builds += 1;
        stats.build_s += t0.elapsed().as_secs_f64();
        field
    }



    /// The scent level of channel `ch` on the support face `site` (a readout; 0 off the
    /// field).
    pub fn scent_level(&self, view: &VoxelView<'_>, ch: ScentChannel, site: Site) -> f64 {
        self.scent.level(view, ch, i64::from(site.x), site.y, site.z)
    }

    /// REMAINS: the faces of the usable carcasses (each dead body holding organic matter, at
    /// its own face, one entry a body, id order): the v3 observation's carcass list.
    pub(crate) fn carcass_list(&self) -> Vec<cubarium_voxel_flora::Site> {
        self.remains.iter().filter(|r| r.edible()).map(|r| r.site).collect()
    }

    /// Pack `pack`'s route field to face `goal` on lineage `founder`'s graph, out to
    /// `max_steps`: cached until what its search read changes or the goal changes (PATH-S5,
    /// [`Fauna::route_field`]).
    pub(crate) fn pack_path(
        &mut self,
        view: &VoxelView<'_>,
        founder: Founder,
        pack: u64,
        goal: usize,
        max_steps: u32,
    ) -> (std::sync::Arc<encounter::RouteGraph>, std::sync::Arc<FxHashMap<usize, u32>>) {
        let graph = self.pack_routes(view, founder);
        let field = self.route_field(FieldCache::Pack, &graph, pack, goal, max_steps);
        (graph, field)
    }

    /// Pack `pack`'s route field to its den's node `goal` on lineage `founder`'s graph (PIT),
    /// over the whole graph: cached until the lineage graph's version moves or the node
    /// changes (PATH-S5, [`Fauna::route_field`]).
    pub(crate) fn den_path(
        &mut self,
        view: &VoxelView<'_>,
        founder: Founder,
        pack: u64,
        goal: usize,
    ) -> (std::sync::Arc<encounter::RouteGraph>, std::sync::Arc<FxHashMap<usize, u32>>) {
        let graph = self.pack_routes(view, founder);
        let field = self.route_field(FieldCache::Den, &graph, pack, goal, u32::MAX);
        (graph, field)
    }

    /// **PUP-HOME**: pack `pack`'s pups' route field to its den's node `goal` on lineage
    /// `founder`'s graph, over only the faces whose water is no deeper than `wade_m`
    /// ([`pack::wading_field`]): the graph is built for the grown body, which wades about
    /// twice as deep as a pup. PATH-S5: cached while the lineage graph's version and the node
    /// hold and every node its search judged by its water still judges the same against
    /// `wade_m` ([`PupWater`]), so it is what a fresh search finds; no age limit.
    pub(crate) fn pup_den_path(
        &mut self,
        view: &VoxelView<'_>,
        founder: Founder,
        pack: u64,
        goal: usize,
        wade_m: f64,
    ) -> (std::sync::Arc<encounter::RouteGraph>, std::sync::Arc<FxHashMap<usize, u32>>) {
        use encounter::route_ver::Answer;
        let graph = self.pack_routes(view, founder);
        let every = self.config.founder(founder).pack.map_or(1, |t| cubarium_voxel::ticks_at_least_one(t.route_refresh_s));
        let tick = self.tick;
        // The shared read of this tick, when the graph's water came from one.
        let water = self
            .route_water
            .as_ref()
            .filter(|w| Some(w.key) == view.solid_cache_key() && w.read == Some((view.tick, self.tick)))
            .map(|w| w.water.clone());
        let stats = &mut self.route_stats.pup_fields;
        let mut old = (wade_m, tick);
        if let Some(p) = self.pup_den_paths.get_mut(&pack) {
            let answer = encounter::route_ver::check(&p.key, &p.graph, &graph);
            // The rule before PATH-S5 (the graph `Arc`, a wade no deeper than asked, younger
            // than `route_refresh_s`), shadowed for the readout.
            if answer == Answer::Same && p.goal == goal && p.old.0 <= wade_m && tick.saturating_sub(p.old.1) < every {
                old = p.old;
            } else {
                stats.old_builds += 1;
            }
            p.old = old;
            if p.goal == goal && matches!(answer, Answer::Same | Answer::Kept) && p.water.holds(view, &graph, wade_m, water.as_deref()) {
                p.graph = graph.clone();
                if answer == Answer::Same {
                    stats.same += 1;
                } else {
                    stats.kept += 1;
                }
                if self.route_field_check {
                    let fresh = pack::wading_field(view, &graph, goal, wade_m);
                    assert!(*p.field == fresh, "PATH-S5: the pup field cached for pack {pack} ({answer:?}) differs from a fresh search: {} nodes against {}", p.field.len(), fresh.len());
                    stats.checked += 1;
                }
                return (graph, p.field.clone());
            }
        } else {
            stats.old_builds += 1;
        }
        let t0 = std::time::Instant::now();
        let mut judged = Vec::new();
        let field = pack::wading_field_judged(view, &graph, goal, wade_m, Some(&mut judged));
        let water = PupWater::of(&graph, &judged);
        let key = encounter::route_ver::FieldKey::of(&graph, &field, u32::MAX);
        let field = std::sync::Arc::new(field);
        self.pup_den_paths.insert(pack, PupPath { graph: graph.clone(), goal, field: field.clone(), key, water, old });
        stats.builds += 1;
        stats.build_s += t0.elapsed().as_secs_f64();
        (graph, field)
    }


    /// **Stand a fresh layer at `tick`** (a re-founded save, `cubarium_voxel_sim::refound`): its
    /// clock set to the saved layer's before anything is placed on it, so the colony state put
    /// back on it reads its own ticks; it still stands at its startup (SAVE-LAW). Refused once
    /// the layer has left its startup (stepped, or a query filled its caches).
    pub fn stand_at(&mut self, tick: u64) -> Result<(), String> {
        if !self.at_startup() {
            return Err("only a layer at its startup can be stood at another tick".to_string());
        }
        self.tick = tick;
        self.startup = Some(tick);
        Ok(())
    }

    /// PATH-S5's probe: set the layer's tick (the probe steps the world alone, and the pups'
    /// readout shadows a rule that reads this clock). Not for a live run.
    #[doc(hidden)]
    pub fn probe_set_tick(&mut self, tick: u64) {
        self.tick = tick;
    }

    /// **PATH-S5's check**: while on, every cached route field served (hunters', packs',
    /// dens', pups') is recomputed from scratch and compared, and a difference panics.
    pub fn set_route_field_check(&mut self, on: bool) {
        self.route_field_check = on;
    }

    /// **PATH-EXPORT's switch**: how a terrain change reaches the lineages' route graphs
    /// ([`RouteExport`]).
    pub fn set_route_export(&mut self, mode: RouteExport) {
        self.route_export = mode;
    }

    /// The compute pool's threads for work outside a step (a probe's): a step sets its own.
    #[doc(hidden)]
    pub fn set_pool_threads(&mut self, threads: usize) {
        self.pool_threads = threads.max(1);
    }

    /// The open air under `flight`'s band, rebuilt from `view` when older than its
    /// `egg_air_refresh_s` (or never built).
    /// FAUNA-PAR: the open air [`Fauna::open_air`] would hand out now without a rebuild.
    pub(crate) fn open_air_current(&self, flight: &Flight) -> Option<std::sync::Arc<flight::OpenAir>> {
        let (built, air) = self.open_air.as_ref()?;
        (self.tick.saturating_sub(*built) < cubarium_voxel::ticks_at_least_one(flight.egg_air_refresh_s)).then(|| air.clone())
    }

    /// SAVE-LAW: whether the layer still stands at its startup ([`FaunaCore::startup`]).
    pub(crate) fn at_startup(&self) -> bool {
        self.startup == Some(self.tick)
    }

    pub(crate) fn open_air(&mut self, view: &VoxelView<'_>, flight: &Flight) -> std::sync::Arc<flight::OpenAir> {
        self.startup = None;
        let tick = self.tick;
        if let Some((built, air)) = &self.open_air {
            if tick.saturating_sub(*built) < cubarium_voxel::ticks_at_least_one(flight.egg_air_refresh_s) {
                return air.clone();
            }
        }
        let air = std::sync::Arc::new(flight::OpenAir::build(view, flight.band_max_m));
        self.open_air = Some((tick, air.clone()));
        air
    }

    /// ECS-S1b: the core of a new animal layer on a **valid** config ([`Fauna::try_new`]
    /// wraps it in its owner).
    pub(crate) fn try_new(config: FaunaConfig) -> Result<FaunaCore, String> {
        config.validate()?;
        Ok(FaunaCore {
            config: std::sync::Arc::new(config),
            world_geometry: None,
            world_wrap: None,
            tick: 0,
            anchored_aside: Vec::new(),
            colony_events: Default::default(),
            strike_intents: Vec::new(),
            drink_claims: Vec::new(),
            clutches: Default::default(),
            remains: Vec::new(),
            remains_ground: None,
            larvae: Default::default(),
            eggs: rimling_eggs::EggBank::default(),
            pods: pods::PodField::default(),
            pod_bins: pods::PodBins::default(),
            pod_catches: Vec::new(),
            ledger: live::Books::new(Box::default()),
            born_by_founder: live::Books::new([0; Founder::COUNT]),
            lay_refusals_by_founder: live::Books::new([[0; LAY_GATES.len()]; Founder::COUNT]),
            census_books: live::Books::new(CensusBooks::default()),
            census_readout: live::Books::new(None),
            larva_laying: None,
            births_enabled: true,
            controllers: FounderControllers::default(),
            grid_scratch: senses::LiveGrid::default(),
            factories: FounderFactories::default(),
            policy_driven: [false; Founder::COUNT],
            policy_digest: [0; Founder::COUNT],
            last_daylight: None,
            night: NightClock::DAY,
            horizon: Horizon::NOON,
            day_phase: 0.5,
            tap: None,
            last_rain_tick: None,
            seed_voids: Vec::new(),
            pack_events: Vec::new(),
            pack_routes: FxHashMap::default(),
            route_l0: None,
            route_stats: RouteStats::default(),
            route_versions: Default::default(),
            route_field_check: false,
            route_export: RouteExport::default(),
            route_water: None,
            saved_routes: None,
            startup: Some(0),
            added_since_save: Vec::new(),
            route_resolved: None,
            open_air: None,
            pack_paths: FxHashMap::default(),
            den_paths: FxHashMap::default(),
            pup_den_paths: FxHashMap::default(),
            place_queries: places::QueryCaches::default(),
            scent: scent::ScentField::default(),
            marks: marks::MarkField::default(),
            beacons: light::Beacons::default(),
            light_bodies: light::BodyLights::default(),
            blooms: flight::BloomCache::default(),
            claims: nesting::ClaimMaps::default(),
            arrivals: arrival::Arrivals::default(),
            face_sky: (None, FxHashMap::default()),
            dry: Default::default(),
            calls: Vec::new(),
            last_call: FxHashMap::default(),
            check_tally: Default::default(),
            check_pruned: None,
            roam_tally: [roam::RoamTally::default(); Founder::COUNT],
            harm_tally: roam::HarmTally::default(),
            pool_threads: 1,
            wade_outs: [0; Founder::COUNT],
            nest: nest_index::NestWindow::default(),
            nest_seek_tally: [NestSeekTally::default(); Founder::COUNT],
            host_switch: HostSwitchTally::default(),
            hatch_quest_tally: HatchQuestTally::default(),
            forage_tally: [ForageTally::default(); Founder::COUNT],
            lead_give_ups: [0; Founder::COUNT],
            herd_tally: [HerdTally::default(); Founder::COUNT],
            ledges: (None, Vec::new()),
            maps: maps::Maps::default(),
        })
    }

    /// **Start the executed-action tap** (contract v3, P0), empty: from the next tick every
    /// founder's controller sample records its v3 observation, its controller's own answer
    /// and what was held ([`TapSample`]). Recording reads only: a tapped world steps exactly
    /// as an untapped one.
    pub fn start_tap(&mut self) {
        self.tap = Some(ActionTap::default());
    }

    /// Stop the tap and hand back what it recorded (`None` if it was not running).
    pub fn take_tap(&mut self) -> Option<ActionTap> {
        self.tap.take()
    }

    /// The tap's recording so far, if it is running.
    pub fn tap(&self) -> Option<&ActionTap> {
        self.tap.as_ref()
    }




    /// NUTS: the tree checks' readout ([`treecheck::CheckTally`]).
    pub fn check_tally(&self) -> treecheck::CheckTally {
        self.check_tally
    }


    /// YOUNG-ROAM's readout for lineage `founder` ([`roam::RoamTally`]).
    pub fn roam_tally(&self, founder: Founder) -> roam::RoamTally {
        self.roam_tally[founder.index()]
    }

    /// CALF-PLACE's harm readout this session ([`roam::HarmTally`]).
    pub fn harm_tally(&self) -> roam::HarmTally {
        self.harm_tally
    }




    /// EDGE: the key a reflex walk's target goes by: a stand by its id, a face by its
    /// coordinates under the top bit.
    pub(crate) fn walk_key_face(site: Site) -> u64 {
        (1 << 63) | u64::from(site.x) | (u64::from(site.y) << 21) | (u64::from(site.z) << 42)
    }



    /// The terrain sky visibility of face `(x, y, z)` ([`VoxelView::sky_visibility`]),
    /// cached per face until the terrain moves.
    pub(crate) fn face_sky(&mut self, view: &VoxelView<'_>, x: i64, y: u32, z: u32) -> f64 {
        let version = view.terrain_version;
        if self.face_sky.0 != Some(version) {
            cubarium_voxel::voxel_reader!(FaceSky, whole);
            self.face_sky.0 = Some(version);
            self.face_sky.1.clear();
        }
        *self.face_sky.1.entry((x, y, z)).or_insert_with(|| view.sky_visibility(x, y, z))
    }

    /// The gut-seed voids since the last call (F3), oldest first.
    pub fn take_seed_voids(&mut self) -> Vec<SeedVoid> {
        std::mem::take(&mut self.seed_voids)
    }

    /// Drain the pack hunt and feast events ([`PackEvent`]).
    pub fn take_pack_events(&mut self) -> Vec<PackEvent> {
        std::mem::take(&mut self.pack_events)
    }

    pub(crate) fn log_pack_event(&mut self, e: PackEvent) {
        if self.pack_events.len() >= SEED_VOID_LOG_MAX {
            self.pack_events.drain(..SEED_VOID_LOG_MAX / 2);
        }
        self.pack_events.push(e);
    }

    pub(crate) fn log_seed_void(&mut self, v: SeedVoid) {
        if self.seed_voids.len() >= SEED_VOID_LOG_MAX {
            self.seed_voids.drain(..SEED_VOID_LOG_MAX / 2);
        }
        self.seed_voids.push(v);
    }

    /// Give the founder body `id` a controller: the diagnostic heuristic and the GRU
    /// policy are interchangeable behind [`Controller`], and this table is what the
    /// tick's controller stage drives. Accepted only for a body that exists; `true`
    /// when installed. A fresh episode clears a controller's own memory through
    /// [`Controller::reset`] — reinstalling is not what resets hidden state.
    /// **TWO-LAYER's mode-forcing hook** for staged cloning scenes (behaviour-AI §11.3,
    /// "alternative-mode examples"): while `on`, body `animal_id` holds its controller's
    /// own answer (its heuristic's base mode: the seedporter's forage, the lanternjaw's
    /// ambush, the loftstrider's graze) over every heuristic-layer override (flight, roost,
    /// nursing walks, patrol, the carcass yield, herding, grooming, the walks to food).
    /// DROP, WADE-OUT and the shallows still win: a brain's body keeps them too. Off for
    /// every body unless a scene asks; not saved.
    /// **BRAIN-NEXT's dry-run teacher** (behaviour-AI §11.3, the closed-loop pass): while
    /// `scope` is set, the heuristic of `founder` runs dry beside its brain-driven bodies
    /// ([`DryScope::Brains`]; [`DryScope::Every`] beside every driven body), on a copy of the
    /// layer, and its proposal, hold and actions go to the tap
    /// ([`ActionTap::teacher_labels`]). The world runs exactly as without it. `None` turns
    /// it off and drops the lineage's teachers. Not saved.
    pub fn dry_teach(&mut self, founder: Founder, scope: Option<DryScope>) {
        self.dry.set(founder, scope);
    }

    /// **A staged scene's tree** (BRAIN-NEXT mode scenes): the least crown height a glider
    /// lineage both climbs and is safe in from the ground hunter — what its roost and its
    /// flight to the trees read. `None` for a lineage that does not glide.
    pub fn refuge_crown_m(&self, founder: Founder) -> Option<f64> {
        let g = self.config.founder(founder).glider?;
        Some(g.climb_min_stand_m.max(step::refuge_height_m(&self.config)))
    }



    /// Whether body `animal_id` has a controller: a founder body without one rests where
    /// it stands (a loader that forgot to put them back; the staged runs' liveness check).
    pub fn has_controller(&self, animal_id: u64) -> bool {
        self.controllers.has(animal_id)
    }

    /// Take a body's controller back, if it has one: a driver that wants to replace or
    /// drop one between episodes.
    pub fn take_controller(&mut self, animal_id: u64) -> Option<Box<dyn Controller>> {
        self.controllers.take(animal_id)
    }

    /// Register how to build a controller for a founder **born** in this layer.
    ///
    /// A newborn founder inherits its parent's lineage and pays for its own body, but it
    /// inherits no mind: [`step`]'s birth rule asks this factory for a fresh controller
    /// of the parent's kind, so a lineage that breeds keeps being driven instead of
    /// filling the world with resting bodies that still pay upkeep. One factory per
    /// lineage, never a shared controller instance — two bodies sharing one controller
    /// would share its memory.
    ///
    /// Introduced bodies are **not** touched by this: a driver installs their controllers
    /// itself with [`Fauna::set_controller`], which is also how it chooses something
    /// other than the lineage default for a particular body.
    pub fn set_founder_factory(
        &mut self,
        founder: Founder,
        factory: std::sync::Arc<dyn ControllerFactory>,
    ) {
        self.factories.set(founder, factory);
    }

    /// Whether this lineage's bodies are driven by a saved policy rather than their own
    /// heuristic. Snapshot state: see the field's own note for why it is recorded.
    pub fn policy_driven(&self, founder: Founder) -> bool {
        self.policy_driven[founder.index()]
    }

    /// Record that this lineage is (or is no longer) driven by a saved policy. A driver
    /// sets it when it installs one; a loader reads it to decide whether it may run this
    /// world at all.
    pub fn set_policy_driven(&mut self, founder: Founder, driven: bool) {
        self.policy_driven[founder.index()] = driven;
    }

    /// The `weights_fnv1a` digest of the centre this lineage is recorded as running, or
    /// `0` for a heuristic or an untouched lineage. Snapshot state: see the field's own
    /// note for why it is recorded beside [`Fauna::policy_driven`].
    pub fn policy_digest(&self, founder: Founder) -> u64 {
        self.policy_digest[founder.index()]
    }

    /// Record the `weights_fnv1a` digest of the centre now driving this lineage. A
    /// driver sets it whenever it sets [`Fauna::set_policy_driven`]; a loader reads it
    /// to decide whether the centre it was handed is the one this world remembers.
    pub fn set_policy_digest(&mut self, founder: Founder, digest: u64) {
        self.policy_digest[founder.index()] = digest;
    }

    /// Forget a lineage's factory. Founders of that kind born afterwards rest.
    pub fn clear_founder_factory(&mut self, founder: Founder) {
        self.factories.clear(founder);
    }

    /// Whether a lineage has a birth factory registered.
    pub fn has_founder_factory(&self, founder: Founder) -> bool {
        self.factories.has(founder)
    }


    pub fn config(&self) -> &FaunaConfig {
        &self.config
    }

    /// The config as the layer shares it: a handle, not a copy, for a caller that reads it
    /// while it writes the layer.
    pub fn shared_config(&self) -> std::sync::Arc<FaunaConfig> {
        std::sync::Arc::clone(&self.config)
    }

    pub fn census_readout(&self) -> Option<&CensusReadout> {
        self.census_readout.as_ref()
    }

    /// Paid live births and hatchlings by lineage since construction/load. Introductions
    /// are excluded; callers take interval differences. This counter is never saved.
    /// [`LAY_GATES`]' body-ticks by lineage since construction or load (ROLES5).
    pub fn lay_refusals_by_founder(&self) -> &[[u64; LAY_GATES.len()]; Founder::COUNT] {
        &self.lay_refusals_by_founder
    }

    pub fn born_by_founder(&self) -> [u64; Founder::COUNT] {
        *self.born_by_founder
    }

    /// CENSUS-PLUS: intake by food and host, live prey and live births by lineage since
    /// construction or load ([`CensusBooks`]); never saved.
    pub fn census_books(&self) -> &CensusBooks {
        &self.census_books
    }

    /// Whether paid births run. Live-world default: `true`.
    pub fn births_enabled(&self) -> bool {
        self.births_enabled
    }

    /// Turn births on or off. An isolated arena turns them off; the live world never does.
    pub fn set_births_enabled(&mut self, enabled: bool) {
        self.births_enabled = enabled;
    }




    /// WADE-OUT's ways out walked to their end, per lineage ([`Founder::index`]), this session.
    pub fn wade_outs(&self) -> [u64; Founder::COUNT] {
        self.wade_outs
    }

    /// SHREDDER-NEST's walks off a crowded nest by lineage since construction or load.
    pub fn nest_seek_tally(&self) -> [NestSeekTally; Founder::COUNT] {
        self.nest_seek_tally
    }

    /// LJ-HOSTSWITCH's readout, this session ([`HostSwitchTally`]).
    pub fn host_switches(&self) -> HostSwitchTally {
        self.host_switch
    }

    /// LJ-QUEST's readout, this session ([`HatchQuestTally`]).
    pub fn hatch_quests(&self) -> HatchQuestTally {
        self.hatch_quest_tally
    }




    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// **The pending roster** (arrival by capacity): read by the census and the arrival rule.
    pub fn arrivals(&self) -> &arrival::Arrivals {
        &self.arrivals
    }

    /// The pending roster, to write: the founding opens it and the arrival rule
    /// (`cubarium_voxel_sim::arrival`) advances it, between ticks.
    pub fn arrivals_mut(&mut self) -> &mut arrival::Arrivals {
        &mut self.arrivals
    }

    /// **SAVE-103**: the lineages the loaded save predates (a schema-103 world has no roster
    /// record for the rimling and the skewgaze); empty for a layer founded or saved by this
    /// build. `cubarium_voxel_sim::arrival::admit_added` puts them on the roster.
    pub fn added_since_save(&self) -> &[Founder] {
        &self.added_since_save
    }

    /// Take [`Fauna::added_since_save`], leaving it empty: the admission is done once.
    pub fn take_added_since_save(&mut self) -> Vec<Founder> {
        std::mem::take(&mut self.added_since_save)
    }

    /// **The rimling's pods** (RS-SEAMS, [`pods::PodField`]).
    pub fn pods(&self) -> &pods::PodField {
        &self.pods
    }

    /// The rimling's pods, to write between ticks (founding, arrival, fixtures).
    pub fn pods_mut(&mut self) -> &mut pods::PodField {
        &mut self.pods
    }

    /// **The rimling's soil eggs** (RS-SEAMS, [`rimling_eggs::EggBank`]).
    pub fn eggs(&self) -> &rimling_eggs::EggBank {
        &self.eggs
    }

    /// The rimling's soil eggs, to write between ticks (founding, arrival, fixtures).
    pub fn eggs_mut(&mut self) -> &mut rimling_eggs::EggBank {
        &mut self.eggs
    }



















}

/// ECS-S8a: the body writes a lane makes (`crate::live`), by the names the core's were.
impl live::Cx<'_> {

    /// [`FaunaCore::set_controller`] on a lane's body (ECS-S8a).
    pub(crate) fn set_controller(&mut self, animal_id: u64, controller: Box<dyn Controller>) -> bool {
        if self.animals.index_of(animal_id).is_none() {
            return false;
        }
        self.controllers.set(animal_id, controller);
        true
    }

    /// [`FaunaCore::install_founder_controller`] on a lane's body (ECS-S8a).
    pub(crate) fn install_founder_controller(&mut self, animal_id: u64, founder: Founder) -> bool {
        let Some(controller) = self.factories.make(founder) else {
            return false;
        };
        self.set_controller(animal_id, controller)
    }

    /// [`FaunaCore::set_arrival_stomach`] on a lane's body (ECS-S8a).
    pub(crate) fn set_arrival_stomach(&mut self, id: u64, share: f64) -> bool {
        let Some(i) = self.animals.iter().position(|a| a.id == id) else {
            return false;
        };
        let Some(f) = self.animals[i].founder else {
            return false;
        };
        let p = *self.config.founder(f);
        let a = &mut self.animals[i];
        let before = a.stomach.total();
        a.stomach = Stomach::default();
        if let Some(food) = p.diet.foods().next() {
            let organic = share.clamp(0.0, 1.0) * p.gut.capacity(a.body);
            if organic > 0.0 {
                a.stomach.pools[food.index()] = Taken {
                    organic,
                    mineral: p.core.n_tissue * organic,
                    energy: p.core.energy_density * organic,
                };
            }
        }
        let after = a.stomach.total();
        self.ledger_mut().introduced_organic_in += after.organic - before.organic;
        self.ledger_mut().introduced_mineral_in += after.mineral - before.mineral;
        self.ledger_mut().introduced_energy_in += after.energy - before.energy;
        true
    }

    /// [`FaunaCore::introduce_body`] on a lane (ECS-S8a): the arrival into `cx.animals`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn introduce_body(
        &mut self,
        world: &World,
        site: Site,
        species: Species,
        founder: Option<Founder>,
        body: f64,
        reserve: Option<f64>,
        heading_rad: f64,
    ) -> bool {
        let Some(animal) = self.apply().arrival(world, site, species, founder, body, reserve, heading_rad) else {
            return false;
        };
        // BONDS-ODOUR2: every Veilhound always carries an odour; one introduced alone, a pack
        // of its own (founding and a group's seat then give it the group's).
        if crate::bonds::Rules::of_body(&self.config, &animal).is_some() {
            self.side.odour.insert(animal.id, crate::odour::arrival_odour(animal.id));
        }
        self.insert(animal);
        true
    }

    /// A departed host's riders, all of them, whatever their size, let go where it last
    /// stood (parasite hatchlings §5), booked `riders_freed`. Every path a body leaves the
    /// world by calls this once the body is out of `animals`.
    ///
    /// With `view`, each steps off beside the host ([`Fauna::step_off_beside`]); without
    /// one (an edit's removal), it stays on the host's place.
    pub(crate) fn free_riders(&mut self, host: &Animal, view: Option<&VoxelView<'_>>) {
        for r in 0..self.animals.len() {
            if self.animals[r].attached != Some(Attachment { host: host.id }) {
                continue;
            }
            release(&mut self.animals[r], host);
            if let Some(view) = view {
                self.step_off_beside(view, r, host);
            }
            self.ledger_mut().riders_freed += 1;
        }
    }

    /// A new body into the lane, keeping the id order (a newborn's id rises above every
    /// other, so in a tick it is a pending spawn).
    pub(crate) fn insert(&mut self, animal: Animal) {
        // RS-SEAMS: no path makes a body of a counted lineage (the rimling).
        debug_assert!(
            animal.founder.is_none_or(|f| !self.config.founder(f).counted()),
            "a counted lineage ({:?}) never has an animal body",
            animal.founder
        );
        self.animals.insert(animal);
    }
}

#[cfg(test)]
mod starting_stores_tests {
    use super::*;

    /// The fractions mean what they say against a founder's own physiology, and a body
    /// that could not live is refused rather than clamped up to `body_min`.
    #[test]
    fn starting_stores_resolve_against_the_founders_own_physiology() {
        for founder in Founder::ALL {
            let sc = FounderPhysiology::frozen(founder).core;

            let (body, reserve) = StartingStores::FULL.resolve(&sc).expect("full is valid");
            assert_eq!(body, sc.body_max);
            assert_eq!(reserve, sc.reserve_of(sc.body_max), "a full reserve");

            let (body, reserve) = StartingStores::HUNGRY
                .resolve(&sc)
                .expect("hungry is valid");
            assert_eq!(body, 0.5 * sc.body_max);
            assert_eq!(reserve, 0.0, "hungry means no reserve at all");
            // The headroom that buys: 0.5 * body_max + reserve_cap * body_max.
            let full = sc.body_max + sc.reserve_of(sc.body_max);
            let want_headroom = (0.5 + sc.reserve_cap) * sc.body_max;
            assert!(
                ((full - body) - want_headroom).abs() <= 1e-12 * want_headroom.max(1e-12),
                "{founder:?}: headroom {} is not {want_headroom}",
                full - body
            );

            // Below body_min, out of range, and non-finite are all refusals.
            let too_small = StartingStores {
                body: 0.5 * sc.body_min / sc.body_max,
                reserve: 0.0,
            };
            assert!(too_small.resolve(&sc).is_none(), "a body under body_min");
            for bad in [
                StartingStores {
                    body: 1.5,
                    reserve: 0.0,
                },
                StartingStores {
                    body: -0.1,
                    reserve: 0.0,
                },
                StartingStores {
                    body: 1.0,
                    reserve: 1.5,
                },
                StartingStores {
                    body: 1.0,
                    reserve: -0.5,
                },
                StartingStores {
                    body: f64::NAN,
                    reserve: 0.0,
                },
                StartingStores {
                    body: 1.0,
                    reserve: f64::INFINITY,
                },
            ] {
                assert!(bad.resolve(&sc).is_none(), "{bad:?} must be refused");
            }
        }
    }
}

#[cfg(test)]
mod cone_census_tests {
    use super::*;
    use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material};
    use cubarium_voxel_flora::{Command as FloraCommand, FloraConfig, Species as Plant};

    /// A 16 × 8 × 8 world at 0.25 m with soil to y = 2, a rock step, a pool of free
    /// water and four stands — so the census has a terrain hit, a water hit, a stripped
    /// crown and a standing crown to tell apart in the same run.
    fn wall_and_water_world() -> (World, Flora, Fauna) {
        let mut world = World::empty(VoxelConfig {
            width: 16,
            height: 8,
            depth: 8,
            voxel_m: 0.25,
            ..VoxelConfig::default()
        });
        for z in 0..8 {
            for x in 0..16 {
                for y in 1..=2 {
                    world.apply(WorldCommand::SetMaterial {
                        x,
                        y,
                        z,
                        material: Material::Soil,
                    });
                }
            }
        }
        // A rock step two columns east of the middle: a terrain first hit.
        for z in 4..=6 {
            world.apply(WorldCommand::SetMaterial {
                x: 11,
                y: 3,
                z,
                material: Material::Rock,
            });
        }
        // A puddle two columns west: a water first hit at the eye's own layer is what a
        // shower film looks like to the ray.
        for z in 2..=4u32 {
            world.apply(WorldCommand::AddWater {
                x: 5,
                y: 3,
                z,
                volume_m3: 0.01,
            });
        }
        let mut flora = Flora::new(FloraConfig::default());
        for (x, z, species) in [
            (9u32, 2u32, Plant::Springturf),
            (8, 6, Plant::Springturf),
            (12, 3, Plant::Stonecushion),
            (6, 5, Plant::Stonecushion),
        ] {
            let wood = 0.5 * flora.config().species(species).wood_max;
            flora.apply(
                &world,
                FloraCommand::Seed {
                    x: i64::from(x),
                    z,
                    species,
                    wood,
                },
            );
        }
        let mut fauna = Fauna::new(FaunaConfig::default());
        for (x, z, heading) in [
            (8u32, 4u32, 0.0),
            (9, 4, std::f64::consts::FRAC_PI_2),
            (7, 3, std::f64::consts::PI),
        ] {
            assert!(fauna.apply(
                &world,
                Command::IntroduceFounder {
                    x: i64::from(x),
                    z,
                    founder: Founder::Browser,
                    stores: StartingStores::FULL,
                    heading_rad: heading,
                },
            ));
        }
        (world, flora, fauna)
    }

    /// **The census is the reading.** Deliverable 2's contract: aggregating the fine
    /// per-ray classes back through `Fine::coarse` reproduces the policy's own
    /// `foliage_fraction` and `foliage_proximity` bit for bit, on a world that is
    /// changing under the bodies — stands cropped, water moving, three browsers walking
    /// into and out of each other's cones.
    #[test]
    fn the_fine_census_maps_onto_the_coarse_reading_exactly() {
        let (mut world, mut flora, mut fauna) = wall_and_water_world();
        let mut checked = 0usize;
        let mut saw = [0usize; ConeHit::ALL.len()];
        for tick in 0..=200u64 {
            if tick > 0 {
                world.step();
                fauna.step(&world, &mut flora);
            }
            if tick % 20 != 0 {
                continue;
            }
            let view = world.view();
            let fv = flora.view();
            let av = fauna.view();
            for animal in av.animals {
                let Some(census) = browser_cone_census(&view, &fv, &av, animal, &[]) else {
                    continue;
                };
                let reading = browser_cone_readings(&view, &fv, &av, animal).expect("a valid cone");
                let rays_per_sector = (Founder::Browser.manifest().ray_yaw_offsets_deg.len()
                    * Founder::Browser.manifest().ray_pitch_offsets_deg.len())
                    as f64;
                for (sector, (fraction, proximity)) in reading.into_iter().enumerate() {
                    let counts = census.counts(sector);
                    for (i, n) in counts.iter().enumerate() {
                        saw[i] += *n as usize;
                    }
                    let foliage: Vec<f64> = census
                        .rays
                        .iter()
                        .filter(|r| r.sector == sector && r.hit == ConeHit::FoliageCrown)
                        .map(|r| (1.0 - r.distance_m / census.range_m).clamp(0.0, 1.0))
                        .collect();
                    assert_eq!(
                        f64::from(counts[ConeHit::FoliageCrown.index()]) / rays_per_sector,
                        fraction,
                        "tick {tick} body {} sector {sector}: the census's foliage count \
                         is not the reading's fraction",
                        animal.id,
                    );
                    let want = if foliage.is_empty() {
                        0.0
                    } else {
                        foliage.iter().sum::<f64>() / foliage.len() as f64
                    };
                    assert_eq!(
                        want, proximity,
                        "tick {tick} body {} sector {sector}: the census's foliage \
                         distances are not the reading's proximity",
                        animal.id,
                    );
                    assert_eq!(
                        counts.iter().sum::<u32>() as f64,
                        rays_per_sector,
                        "every ray of the sector is classed exactly once"
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 0, "the test never sampled a cone");
        // The fixture has to actually exercise the classes the coarse reading hides, or
        // the assertion above is vacuous for them.
        for hit in [
            ConeHit::Clear,
            ConeHit::Terrain,
            ConeHit::Water,
            ConeHit::FoliageCrown,
        ] {
            assert!(
                saw[hit.index()] > 0,
                "the fixture never produced a {} first hit",
                hit.name()
            );
        }
    }

    /// A probe bearing is marched by the same ray as the fan: aimed down the heading
    /// with no pitch, it agrees with the fan's own centre-sector, centre-offset ray.
    #[test]
    fn a_probe_bearing_is_the_same_ray_as_the_fan() {
        let (world, flora, fauna) = wall_and_water_world();
        let view = world.view();
        let fv = flora.view();
        let av = fauna.view();
        let animal = av.animals.first().expect("a founder was introduced");
        let census =
            browser_cone_census(&view, &fv, &av, animal, &[(0.0, 0.0)]).expect("a valid cone");
        let straight = census
            .rays
            .iter()
            .find(|r| r.sector == 1 && r.yaw_deg == 0.0 && r.pitch_deg == 0.0)
            .expect("the fan has a ray dead ahead");
        let probe = census.probes.first().expect("one probe was asked for");
        assert_eq!(
            (probe.hit, probe.distance_m),
            (straight.hit, straight.distance_m)
        );
    }
}

/// A route-field cache of [`Fauna::route_field`]: a pack-keyed map, or the hunters' side kind
/// (ECS-S7b, `side.hunt_paths`).
trait FieldStore {
    fn get_mut(&mut self, id: &u64) -> Option<&mut PackPath>;
    fn insert(&mut self, id: u64, p: PackPath);
}

impl FieldStore for FxHashMap<u64, PackPath> {
    fn get_mut(&mut self, id: &u64) -> Option<&mut PackPath> {
        std::collections::HashMap::get_mut(self, id)
    }
    fn insert(&mut self, id: u64, p: PackPath) {
        std::collections::HashMap::insert(self, id, p);
    }
}

impl FieldStore for side::LiveKind<'_, PackPath> {
    fn get_mut(&mut self, id: &u64) -> Option<&mut PackPath> {
        side::LiveKind::get_mut(self, id)
    }
    fn insert(&mut self, id: u64, p: PackPath) {
        side::LiveKind::insert(self, id, p);
    }
}

impl live::Cx<'_> {
    /// Hunter `id`'s route field to node `goal` of `graph`, out to `max_steps`: cached in its
    /// own side state (`side.hunt_paths`) until the chunks its search read change or the goal
    /// changes (HUNTER-MEAL; PATH-S5, [`FaunaCore::route_field`]).
    pub(crate) fn hunt_path(
        &mut self,
        graph: &std::sync::Arc<encounter::RouteGraph>,
        id: u64,
        goal: usize,
        max_steps: u32,
    ) -> std::sync::Arc<FxHashMap<usize, u32>> {
        let (core, _, side) = self.parts();
        let check = core.route_field_check;
        FaunaCore::field_cached(&mut side.hunt_paths, &mut core.route_stats.hunt_fields, check, FieldCache::Hunt, graph, id, goal, max_steps)
    }
}

/// ECS-S8b: the layer's API that reads or writes the bodies (they live in the owner's world,
/// not in the core): reads of the frozen view, and edits in a lane between ticks.
impl Fauna {
    /// **World founding of colonies** (COLONY C3, `Founding::PerHost`, colony plan §4): one
    /// colony of `world_found_workers` on every crowned vaulttree and every uncovered big
    /// vine; the colonies founded.
    ///
    /// Hosts already guarded are skipped; a big vine counts as covered when a nest stands
    /// within `forage_m` of its root, the nests just founded included. Each colony is
    /// introduced ([`Fauna::introduce_colony`]: native-false, motherless) and given its
    /// lineage's registered controller.
    pub fn found_colonies(&mut self, world: &World, flora: &Flora) -> usize {
        colony::found(self, world, flora)
    }

    /// **Founding larvae** (LARVA §3): the lineage's founding cohorts on the hosts nearest its
    /// living bodies ([`larva::found`]), introduced matter. How many larvae; 0 for a lineage
    /// with no larva table or no host.
    pub fn found_larvae(&mut self, world: &World, flora: &Flora, lineage: Founder) -> f64 {
        let view = world.view();
        self.with_parts(|core, bodies| larva::found(&mut bodies.apply(core), bodies.roster(), &view, flora, lineage))
    }





    /// A fresh controller of a lineage's registered kind, installed on an existing body.
    /// `false` when the body does not exist or the lineage has no factory. This is how a
    /// driver re-installs controllers over a whole layer — after a load, or after
    /// changing what a lineage is driven by.
    ///
    /// LOAD-EQUAL: a mind is saved state, so a reinstall keeps it: the body's memory (a loaded
    /// one no controller has taken yet, else its old controller's) goes into the new controller
    /// when that one reads it ([`Controller::restore`]); one of another kind starts fresh.
    pub fn install_founder_controller(&mut self, animal_id: u64, founder: Founder) -> bool {
        let Some(controller) = self.factories.make(founder) else {
            return false;
        };
        let pending = self.roster().side().brain_memory.contains_key(&animal_id);
        let carried = if pending { None } else { self.controllers.memory_of(animal_id) };
        if !self.set_controller(animal_id, controller) {
            return false;
        }
        if let Some(m) = carried {
            self.controllers.restore(animal_id, &m);
        }
        true
    }

    pub fn set_controller(&mut self, animal_id: u64, controller: Box<dyn Controller>) -> bool {
        if self.view().animal(animal_id).is_none() {
            return false;
        }
        self.controllers.set(animal_id, controller);
        // LOAD-EQUAL: a loaded body's controller memory goes back at once, not at its first
        // sample: the step reads a controller between its samples too (what its last answer
        // was for, whether it is at a carcass). A controller that cannot read it (another
        // kind: a heuristic put on a body whose saved mind is a brain's, before the driver puts
        // the brain back) leaves it waiting for the next controller, as before its first sample.
        if let Some(m) = self.roster().side().brain_memory.get(&animal_id).cloned()
            && self.controllers.restore(animal_id, &m)
        {
            self.lane(|cx| {
                cx.side.brain_memory.remove(&animal_id);
            });
        }
        true
    }

    /// **Put one colony on `host`** (COLONY C1, colony plan §2): a native-false, motherless
    /// colony body anchored to `host` — at a vaulttree's column centre, mid-crown; at a vine's
    /// root — its body `start.workers × worker_organic`, its tissue at the colony's
    /// `n_tissue` and `energy_density`, booked `introduced_*_in`, its lifespan drawn as any
    /// introduced body's. Installs no controller. Refused (`None`) when `host` is not a live
    /// larva host (a crowned vaulttree with leaf, or a standing vine), or the body is under
    /// the colony's floor or not finite, or its pool is negative or not finite. A swarm pool
    /// (`start.pool_workers × worker_organic`) is introduced at the same tissue.
    pub fn introduce_colony(
        &mut self,
        world: &World,
        flora: &Flora,
        host: larva::LarvaHost,
        start: colony::ColonyStart,
    ) -> Option<u64> {
        let view = world.view();
        let v = view.config.voxel_m;
        self.world_geometry = Some((f64::from(view.config.width) * v, v));
        self.world_wrap = Some(view.config.wrap_m());
        let fv = flora.view();
        if let larva::LarvaHost::Stand(id) = host {
            fv.stands.iter().find(|s| s.id == id).filter(|s| larva::stand_hosts(&fv, s))?;
        }
        let (site, pose) = colony::anchor_pose(&fv, host, v)?;
        let founder = Founder::Colony;
        let sc = self.config.founder(founder).core;
        let body = start.workers * self.config.colony.worker_organic;
        let pool = start.pool_workers * self.config.colony.worker_organic;
        if !(body.is_finite() && body >= colony::body_min(&self.config)) || !(pool.is_finite() && pool >= 0.0) {
            return None;
        }
        let pool = larva::Books { organic: pool, mineral: sc.n_tissue * pool, energy: sc.energy_density * pool };
        let id = self.ledger.births;
        let animal = Animal {
            id,
            species: Species::Frondgrazer,
            site,
            pose,
            founder: Some(founder),
            founder_state: FounderState::default(),
            reproduction: ReproductionState::default(),
            body,
            reserve: 0.0,
            fuel: 0.0,
            fuel_energy: 0.0,
            mineral: sc.n_tissue * body,
            energy: sc.energy_density * body,
            gut: Taken::default(),
            n_pool: 0.0,
            bowel: Taken::default(),
            bowel_since: 0,
            thirst_m3: 0.0,
            drinking: false,
            drink_goal: None,
            age_ticks: 0,
            lifespan_ticks: draw_lifespan_ticks(&self.config.life, sc.lifespan_median_s, id, lifespan_salt(site, self.tick), true),
            // VH-AGES: a colony worker's age on arrival is not kept.
            arrival_age_ticks: 0,
            state: State::Resting,
            mobility: crate::Mobility::default(),
            wound: 0.0,
            strike: None,
            rest: None,
            still_ticks: self.config.predation.still_after_ticks(),
            speed_m_s: 0.0,
            alert_ticks: 0,
            attached: None,
            last_bloom: None,
            gut_seeds: GutSeedLots::default(),
            homing_ticks: 0,
            rest_ticks: 0,
            doze: sleep::Doze::default(),
            yielding: false,
            hunkered: false,
            stomach: Stomach::default(),
            eating: false,
            emergency: false,
            bout: None,
            hunt: crate::HuntMemory::default(),
            mother: None,
            intent: IntentRecord::default(),
            kick: kick::KickState::default(),
            stance: 0,
            bite: LastBite::default(),
            anchor: Some(Anchor { host }),
            colony: colony::ColonyStores { pool, ..colony::ColonyStores::default() },
            pigment: Default::default(),
            nesting: Default::default(),
            dose: 0.0,
            // TEMPERAMENT: a colony body is neutral (its founder's table is inert).
            temperament: crate::Temperament::NEUTRAL,
        };
        self.ledger_mut().births += 1;
        self.ledger_mut().introduced += 1;
        if let Some(r) = self.census_readout_mut() {
            r.introduced[founder.index()] += 1;
        }
        self.ledger_mut().introduced_organic_in += animal.stored_organic();
        self.ledger_mut().introduced_mineral_in += animal.stored_mineral();
        self.ledger_mut().introduced_energy_in += animal.stored_energy();
        self.insert(animal);
        Some(id)
    }

    /// **A body's percept record** (SENSES-CORE, [`Percept`]): what its heuristics read.
    pub fn percept(&self, id: u64) -> Option<&Percept> {
        self.side().percepts.get(&id)
    }

    /// VH-TACTICS' readout (the engagement harness, census): Veilhound `id`'s tactical memory
    /// ([`Hound`]), `None` before it has one. Bookkeeping: no rule reads another hound's.
    pub fn hound(&self, id: u64) -> Option<&Hound> {
        self.side().hounds.get(&id)
    }

    /// **STILL-REST-2, a readout**: whether Veilhound `id` is lying up wounded by HOUND-WOUND's
    /// rule as VH-MEND left it: in the lie-up (`side.lying_up`, [`Tactics::lie_up_wound`] until
    /// healed under `hunt_again_wound`), not got up by hunger ([`Hound::desperate`],
    /// [`Tactics::desperate_s`]) and with no hunt in hand ([`Hound::target`]). The rule's own
    /// state, last set at its controller's decision; nothing on the sim path reads it.
    pub fn lying_up(&self, id: u64) -> bool {
        crate::live::AsSee::see(self).lying_up(id)
    }

    /// VH-FIX's readout (the engagement trace): what Veilhound `id` makes of each prey it
    /// senses now, `(prey id, assessment)` (§4.3). Bookkeeping: no rule reads it.
    pub fn hound_values(&self, id: u64) -> Vec<(u64, Assess)> {
        crate::pack::tactics::values(self, id)
    }

    /// BONDS-FEED's readout (the per-hound trace): the label Veilhound `id`'s tactic gave its
    /// last decision (its held intent's name), `None` when that decision set none (a meeting,
    /// a chase step). Bookkeeping: no rule reads it.
    pub fn hound_held(&self, id: u64) -> Option<&'static str> {
        self.side().hound_teach.get(&id).map(|t| t.held)
    }

    /// BONDS-FEED's readout: the prey Veilhound `id` would choose now if it chose
    /// ([`crate::pack::tactics::choose`], before the route check), with its assessment; and
    /// its grown packmates (by odour). Bookkeeping: no rule reads it.
    pub fn hound_choice(&self, id: u64) -> (Option<(u64, Assess)>, usize) {
        crate::pack::tactics::choice(self, id)
    }

    /// BONDS-FEED's readout: why Veilhound `id` passes over each prey it senses, `(prey id,
    /// lineage index, estimated size, its window, the first gate that refuses it or "ok")`.
    /// Bookkeeping: no rule reads it.
    pub fn hound_refusals(&self, id: u64) -> Vec<(u64, u8, f64, f64, &'static str)> {
        crate::pack::tactics::refusals(self, id)
    }

    /// EDGE's readout: which layer set the founder `id`'s held actions on its last
    /// controller sample, `None` before its first.
    pub fn steer_of(&self, id: u64) -> Option<Steer> {
        self.side().steer.get(&id).copied()
    }

    /// **SEED1-STUCK, a readout**: per lineage, the bodies stuck now — on the ground, its motor
    /// has refused the forward it held for at least `min_s` (EDGE's pressed run: each
    /// controller interval it asked forward and got under `teachers.motor_refused` of what it
    /// attempted) and it has been still ([`Animal::still_ticks`]) as long. Read from state the
    /// step keeps anyway; nothing on the sim path.
    pub fn stuck_by_founder(&self, min_s: f64) -> [u32; Founder::COUNT] {
        let mut out = [0; Founder::COUNT];
        let min = cubarium_voxel::ticks_at_least_one(min_s.max(0.0));
        let side = self.side();
        for a in self.animals() {
            let Some(f) = a.founder else { continue };
            if a.still_ticks >= min && side.pressed.get(&a.id).is_some_and(|&t| t >= min) {
                out[f.index()] += 1;
            }
        }
        out
    }

    /// NUTS: body `id`'s tree-check memory, if it has one ([`treecheck::TreeChecks`]).
    pub fn tree_checks_of(&self, id: u64) -> Option<&treecheck::TreeChecks> {
        self.side().tree_checks.get(&id)
    }

    /// Body `id`'s excursion under way, if any ([`roam::excursion`]).
    pub fn excursion_of(&self, id: u64) -> Option<roam::Excursion> {
        self.side().excursions.get(&id).copied()
    }

    /// EDGE's readout: the ticks founder `id` has pressed without a break, the target its
    /// reflex walk last took (key, set out, last walked) and the targets it has given up.
    pub fn press_of(&self, id: u64) -> (u64, Option<(u64, u64, u64)>, Vec<(u64, u64)>) {
        (
            self.side().pressed.get(&id).copied().unwrap_or(0),
            self.side().walk_targets.get(&id).copied(),
            self.side().walk_shun.get(&id).cloned().unwrap_or_default(),
        )
    }

    /// DROP's readout: founder `id`'s trapped clock, `(since, cornered)`: the tick it was
    /// first found cornered off its route graph and whether its last reading was. `None`
    /// when it was never read (a flyer, or a body whose jump reach is within its step).
    pub fn trapped_of(&self, id: u64) -> Option<(u64, bool)> {
        self.side().trapped.get(&id).map(|t| (t.since, t.cornered))
    }

    pub fn force_own(&mut self, animal_id: u64, on: bool) {
        self.lane(|cx| {
            if on {
                cx.side.forced_own.insert(animal_id, crate::side::On);
            } else {
                cx.side.forced_own.remove(&animal_id);
            }
        });
    }

    /// **A loaded layer's configuration replacement** (the episode initializer,
    /// `design/handoffs/assembly-step1-2026-10-03.md`): `config` replaces the saved one
    /// whole, after [`FaunaConfig::validate`], and the route and air caches built from the
    /// old one are dropped. A changed lineage mass scale rescales its held matter, including
    /// eggs, and books the signed difference as introduced matter. Per-unit rates, clocks,
    /// positions and historical flows stay as saved. The controllers'
    /// recipes read the config when they are installed, so a caller reinstalls them after.
    #[doc(hidden)]
    pub fn replace_config(&mut self, config: FaunaConfig) -> Result<(), String> {
        config.validate()?;
        // ECS-S8a: between ticks, an out-of-tick lane.
        self.lane(|cx| {
            let (mut core, animals) = cx.split();
            for a in animals.iter_mut() {
                let Some(f) = a.founder else { continue };
                let k = config.founder(f).mass_scale / core.config.founder(f).mass_scale;
                if k == 1.0 {
                    continue;
                }
                let before = [a.stored_organic(), a.stored_mineral(), a.stored_energy()];
                a.body *= k;
                a.reserve *= k;
                a.fuel *= k;
                a.fuel_energy *= k;
                a.mineral *= k;
                a.n_pool *= k;
                a.energy *= k;
                // Brood is a label inside the reserve, not additional matter.
                a.reproduction.brood *= k;
                for t in [&mut a.gut, &mut a.bowel].into_iter().chain(a.stomach.pools.iter_mut()) {
                    t.organic *= k;
                    t.mineral *= k;
                    t.energy *= k;
                }
                if let Some(e) = &mut a.reproduction.escrow {
                    e.organic *= k;
                    e.mineral *= k;
                    e.energy *= k;
                }
                for lot in a.gut_seeds.lots.iter_mut().filter(|l| l.plant.is_some()) {
                    lot.organic *= k;
                    lot.mineral *= k;
                    lot.energy *= k;
                }
                core.ledger_mut().introduced_organic_in += a.stored_organic() - before[0];
                core.ledger_mut().introduced_mineral_in += a.stored_mineral() - before[1];
                core.ledger_mut().introduced_energy_in += a.stored_energy() - before[2];
            }
        });
        // egg_organic follows SpeciesConfig::scale_mass; a clutch is a paid package
        // of that lineage's future bodies. Keep egg counts and incubation clocks.
        let mut core = self.edit_core();
        let mut clutches = std::mem::take(&mut core.clutches);
        for c in clutches.iter_mut() {
            let k = config.founder(c.lineage).mass_scale / core.config.founder(c.lineage).mass_scale;
            if k == 1.0 {
                continue;
            }
            let before = [c.organic, c.mineral, c.energy];
            c.organic *= k;
            c.mineral *= k;
            c.energy *= k;
            core.ledger_mut().introduced_organic_in += c.organic - before[0];
            core.ledger_mut().introduced_mineral_in += c.mineral - before[1];
            core.ledger_mut().introduced_energy_in += c.energy - before[2];
        }
        core.clutches = clutches;
        core.config = std::sync::Arc::new(config);
        self.lane(|cx| {
            for i in 0..cx.animals.len() {
                step::cap_fuel(cx, i);
            }
        });
        let core = self.core_mut();
        core.pack_routes.clear();
        core.maps.water = Default::default();
        // A new walking clearance can change a route to the bank even
        // when terrain, water and the animal's drinking reach are unchanged.
        core.maps.drinking = Default::default();
        core.route_l0 = None;
        core.pack_paths.clear();
        core.den_paths.clear();
        core.pup_den_paths.clear();
        core.open_air = None;
        Ok(())
    }

    /// DROP's readout for body `id`: the tick its trapped clock started (if it is cornered now),
    /// and the jump it is taking (`from`, `land`).
    pub fn drop_state(&self, id: u64) -> (Option<u64>, Option<(Site, Site)>) {
        (
            self.side().trapped.get(&id).filter(|t| t.cornered).map(|t| t.since),
            self.side().drop_plans.get(&id).map(|p| (p.from, p.land)),
        )
    }

    /// WADE-OUT's readout for body `id` (`step::jump::Wade`): the tick it was first found held
    /// (out of its depth, or on a pocket of its graph), and the way it is wading — the faces
    /// left to its goal and its motor's wade limit on them.
    pub fn wade_state(&self, id: u64) -> Option<(u64, Option<(usize, f64)>)> {
        self.side().wading.get(&id).and_then(|w| w.since.map(|since| (since, w.way.as_ref().map(|way| (way.faces.len(), way.wade_m)))))
    }

    /// LJ-HOSTSWITCH: the outgrown riders looking for a bigger host now, and (LJ-QUEST) the
    /// hostless hatchlings looking for their first.
    pub fn host_seekers(&self) -> usize {
        self.side().host_quests.len()
    }

    /// LJ-QUEST: the hostless hatchlings looking for their first host now (a share of
    /// [`Fauna::host_seekers`]).
    pub fn hatch_seekers(&self) -> usize {
        self.side().hatch_quests.len()
    }

    /// **A probe's placement** (DROP's `hunter_study drop`): the grounded body `id` stands on
    /// `site`, centred on its column, its trapped clock and jump cleared. No check of the face:
    /// the probe picks it. `false` when there is no such body.
    pub fn probe_place(&mut self, id: u64, site: Site, voxel_m: f64) -> bool {
        // ECS-S8a: between ticks, an out-of-tick lane (crate::live).
        self.lane(|cx| {
            let Ok(i) = cx.animals.binary_search_by_key(&id, |a| a.id) else { return false };
            let a = &mut cx.animals[i];
            a.site = site;
            a.pose.x = (f64::from(site.x) + 0.5) * voxel_m;
            a.pose.z = (f64::from(site.z) + 0.5) * voxel_m;
            a.pose.y_m = surface_m(site.y, voxel_m);
            a.mobility = Mobility::default();
            cx.side.trapped.remove(&id);
            cx.side.drop_plans.remove(&id);
            cx.side.wading.remove(&id);
            cx.side.flushes.remove(&id);
            cx.side.nest_trips.remove(&id);
            true
        })
    }

    /// Set age and ancestry on a newly staged body, before its first tick. This does
    /// not change stores or decisions. The drawn remaining lifespan is preserved.
    pub fn stage_identity(&mut self, id: u64, age_ticks: u64, mother: Option<u64>) -> bool {
        // ECS-S8a: between ticks, an out-of-tick lane (crate::live).
        self.lane(|cx| {
            if cx.tick != 0 || mother == Some(id) {
                return false;
            }
            let Ok(i) = cx.animals.binary_search_by_key(&id, |a| a.id) else { return false };
            let a = &mut cx.animals[i];
            if a.lifespan_ticks != 0 {
                a.lifespan_ticks = a.lifespan_ticks.saturating_sub(a.age_ticks).saturating_add(age_ticks);
            }
            a.age_ticks = age_ticks;
            a.mother = mother;
            true
        })
    }

    /// **A litter born now** (PUP, a scenario control): body `carrier` pays the lineage's
    /// package for `young` pups out of its reserve, exactly as a gestation would have paid it,
    /// and they are born at its den, each with an even share, sired by its living mate if any
    /// (BONDS stage 1: keyed by the carrier); the litter counts against both partners'
    /// interval and season as a born litter would. Refused (`Err`) for a carrier with no den,
    /// or whose reserve cannot pay. Returns the pups' ids.
    pub fn whelp(&mut self, view: &VoxelView<'_>, carrier: u64, young: u32) -> Result<Vec<u64>, String> {
        // ECS-S8a: between ticks, an out-of-tick lane (crate::live).
        self.lane(|cx| {
            step::whelp(cx, view, carrier, young)
        })
    }

    /// **A body's reserve set to `fraction` of its cap** (PUP, a scenario control: a lean year's
    /// thin adults). Organic matter, mineral and energy move pro rata with the reserve's own
    /// composition (the body's, for a body with none); a cut is booked `removed_*_out` and a
    /// rise `introduced_*_in`, so the books close. `false` for no such body.
    pub fn set_reserve_fraction(&mut self, id: u64, fraction: f64) -> bool {
        // ECS-S8a: between ticks, an out-of-tick lane (crate::live).
        self.lane(|cx| {
            let Some(i) = cx.animals.iter().position(|a| a.id == id) else {
                return false;
            };
            let sc = body::effective_config(&cx.config, &cx.animals[i]);
            let a = &mut cx.animals[i];
            let want = fraction.max(0.0) * sc.reserve_of(a.body);
            let held = a.body + a.reserve;
            let d = want - a.reserve;
            let (dm, de) = if held > 0.0 { (a.mineral * d / held, a.energy * d / held) } else { (0.0, 0.0) };
            a.reserve = want;
            a.mineral += dm;
            a.energy += de;
            let l = cx.ledger_mut();
            if d >= 0.0 {
                l.introduced_organic_in += d;
                l.introduced_mineral_in += dm;
                l.introduced_energy_in += de;
            } else {
                l.removed_organic_out -= d;
                l.removed_mineral_out -= dm;
                l.removed_energy_out -= de;
            }
            true
        })
    }

    /// **Record founders as one family** (CONTRACTS, behaviour-AI §11.6): `ids` share the
    /// founding mother id of `group` ([`founding_mother`]), so they are sisters (a family) or
    /// littermates (a pack) from the first generation; nothing reads it as a living mother.
    /// A body that already has a recorded mother keeps it.
    pub fn record_founding_family(&mut self, ids: &[u64], group: u64) {
        // ECS-S8a: between ticks, an out-of-tick lane (crate::live).
        self.lane(|cx| {
            let m = founding_mother(group & !FOUNDING_MOTHER_BIT);
            for &id in ids {
                if let Ok(i) = cx.animals.binary_search_by_key(&id, |a| a.id) {
                    if cx.animals[i].mother.is_none() {
                        cx.animals[i].mother = Some(m);
                    }
                }
            }
        })
    }

    /// **Body `id`'s den** (BONDS stage 1): the face its place memory calls home, if any. Its
    /// own, not a pack's.
    pub fn den_of(&self, id: u64) -> Option<Site> {
        self.side().place_memory.get(&id).and_then(|m| m.den)
    }

    /// **Body `id`'s pedigree** (BONDS stage 1, [`kin::Kin`]): its two parents and four
    /// grandparents by id, written at its birth or founding and never changed. `None` for a
    /// body of a lineage with no social table, or no such body. A read for the inspector and
    /// the search crate's kinship; no rule reads it through here.
    pub fn kin_of(&self, id: u64) -> Option<kin::Kin> {
        self.side().kin.get(&id).copied()
    }

    /// **The relatedness of bodies `a` and `b`** from their pedigrees ([`kin::relatedness`]):
    /// 0.5 parent and young or full siblings, down to 0 for no shared ancestor. `None` when
    /// either has no pedigree ([`Fauna::kin_of`]).
    pub fn relatedness(&self, a: u64, b: u64) -> Option<f64> {
        Some(kin::relatedness(a, &self.kin_of(a)?, b, &self.kin_of(b)?))
    }

    /// **The pack keys whose fresh marks lie on face `s`** now (BONDS stage 1, [`marks`]): the
    /// heaviest key of each mark's odour in `s`'s mark cell whose fade is above `founder`'s `mark_fresh`,
    /// at its `mark_cell_m` and `mark_half_life_days`. Empty for a lineage with no social
    /// table. Founding and arrival read it to place a new den off freshly marked ground; a
    /// newly founded group knows no one, so every fresh mark is a stranger's to it.
    pub fn fresh_markers_at(&self, founder: Founder, s: Site, view: &VoxelView<'_>) -> Vec<u64> {
        let Some(r) = bonds::Rules::of(self.config(), founder) else { return Vec::new() };
        pack::fresh_markers(&self.core().marks, &r, self.tick, s, view).filter_map(|o| o.key()).collect()
    }

    /// **A bonded group founded at `den`** (BONDS stage 1, the bond plan §2 "Founding"):
    /// `size` grown adults of `founder` introduced on the den's face as
    /// [`Command::IntroduceFounderOnFace`] introduces them (booked as every introduced adult
    /// is). The first two are an unrelated mated pair, each with fresh synthetic parents and
    /// grandparents ([`kin::Kin::founder`]); the rest are helpers, the pair's grown young
    /// (their pedigree's parents are the pair). Every tie among them starts at full strength
    /// (mates; parent and young; siblings as companions), every member's den is `den`, and
    /// every member's odour is the one key `FOUNDING_GROUP_TAG | label` ([`odour`]).
    /// [`Animal::mother`] keeps a synthetic founding mother shared by the group, so no founder
    /// reads as dependent. Returns the members in id order: empty for a lineage with no social
    /// table, or when none could be placed. No pack record is made.
    pub fn found_group(
        &mut self,
        world: &World,
        den: Site,
        founder: Founder,
        stores: StartingStores,
        heading_rad: f64,
        size: usize,
    ) -> Vec<u64> {
        let Some(rules) = bonds::Rules::of(self.config(), founder) else { return Vec::new() };
        let mut members = Vec::new();
        for _ in 0..size {
            if !self.apply(world, Command::IntroduceFounderOnFace { site: den, founder, stores, heading_rad }) {
                break;
            }
            members.push(self.ledger.births - 1);
        }
        let Some(&label) = members.first() else { return members };
        self.record_founding_family(&members, FOUNDING_GROUP_TAG | label);
        let now = self.tick;
        let pair: Vec<u64> = members.iter().copied().take(2).collect();
        let kin_of = |id: u64| -> kin::Kin {
            if pair.contains(&id) {
                kin::Kin::founder(id)
            } else {
                let (a, b) = (pair[0], pair[1]);
                let (ka, kb) = (kin::Kin::founder(a), kin::Kin::founder(b));
                kin::Kin { parents: [a, b], grandparents: [ka.parents[0], ka.parents[1], kb.parents[0], kb.parents[1]] }
            }
        };
        let kind = |holder: u64, peer: u64| -> bonds::BondKind {
            match (pair.contains(&holder), pair.contains(&peer)) {
                (true, true) => bonds::BondKind::Mate,
                (true, false) => bonds::BondKind::Young,
                (false, true) => bonds::BondKind::Parent,
                (false, false) => bonds::BondKind::Companion,
            }
        };
        let smell = odour::Odour::of_key(FOUNDING_GROUP_TAG | label);
        // ECS-S8a: between ticks, an out-of-tick lane.
        self.lane(|cx| {
            for &m in &members {
                cx.side.kin.insert(m, kin_of(m));
                cx.side.odour.insert(m, smell);
                let mut t = bonds::Bonds::default();
                for &p in members.iter().filter(|&&p| p != m) {
                    t.note(p, kind(m, p), 1.0, now, &rules, 0);
                }
                cx.side.bonds.insert(m, t);
                cx.side.place_memory.entry(m).or_default().set_den(Some(den), now);
            }
        });
        members
    }

    pub fn view(&self) -> FaunaView<'_> {
        // VEILHOUND-DISPLAY: with the hounds' tactical memory, for the presenter.
        FaunaView { displays: Displays::Memory(&self.side().hounds), ..self.core().view_of(self.roster()) }
    }

    /// Apply a command now, between ticks, the way the plant layer's are applied. Returns
    /// whether it was accepted.
    pub fn apply(&mut self, world: &World, command: Command) -> bool {
        match command {
            Command::IntroduceFounder {
                x,
                z,
                founder,
                stores,
                heading_rad,
            } => {
                let core = self.config.founder(founder).core;
                let Some((body, reserve)) = stores.resolve(&core) else {
                    return false;
                };
                let view = world.view();
                let Some(site) = cubarium_voxel_flora::highest_support(&view, x, z) else {
                    return false;
                };
                // A flyer is refused where its disc does not fit on the face (F1).
                let phys = self.config.founder(founder);
                if phys.flight.is_some()
                    && !flight::flyer_fits_on_face(&world.view(), phys, body, site, 0.0)
                {
                    return false;
                }
                self.introduce_body(
                    world,
                    site,
                    Species::Frondgrazer,
                    Some(founder),
                    body,
                    Some(reserve),
                    heading_rad,
                )
            }
            Command::IntroduceFounderOnFace {
                site,
                founder,
                stores,
                heading_rad,
            } => {
                let view = passage_view(&world.view(), founder.passes_doors());
                let c = view.config;
                if site.x >= c.width
                    || site.z >= c.depth
                    || site.y + 1 >= c.height
                    || !view.is_support(i64::from(site.x), site.y, site.z)
                {
                    return false;
                }
                let core = self.config.founder(founder).core;
                let Some((body, reserve)) = stores.resolve(&core) else {
                    return false;
                };
                // A flyer is refused where its disc does not fit on the face (F1).
                let phys = self.config.founder(founder);
                if phys.flight.is_some()
                    && !flight::flyer_fits_on_face(&world.view(), phys, body, site, 0.0)
                {
                    return false;
                }
                self.introduce_body(
                    world,
                    site,
                    Species::Frondgrazer,
                    Some(founder),
                    body,
                    Some(reserve),
                    heading_rad,
                )
            }
            Command::BuryClutch {
                site,
                lineage,
                eggs,
            } => self.edit_core().bury_clutch(world, site, lineage, eggs),
            Command::FoundPack {
                den,
                founder,
                stores,
                heading_rad,
            } => {
                let size = self.config.founder(founder).pack.map_or(0, |t| t.pack_size);
                !self.found_group(world, den, founder, stores, heading_rad, size).is_empty()
            }
            Command::IntroduceAloft {
                pose,
                founder,
                stores,
            } => {
                let phys = *self.config.founder(founder);
                if phys.glider.is_some() {
                    return self.introduce_glider_aloft(world, pose, founder, stores);
                }
                let Some(flight) = phys.flight else {
                    return false;
                };
                let Some((body, reserve)) = stores.resolve(&phys.core) else {
                    return false;
                };
                let view = world.view();
                let Some((site, perch)) =
                    flight::placement(&view, &phys, &flight, body, &pose)
                else {
                    return false;
                };
                if !self.introduce_body(
                    world,
                    site,
                    Species::Frondgrazer,
                    Some(founder),
                    body,
                    Some(reserve),
                    pose.heading_rad,
                ) {
                    return false;
                }
                let id = self.ledger.births - 1;
                // ECS-S8a: between ticks, an out-of-tick lane.
                self.lane(|cx| {
                    let i = cx.animals.binary_search_by_key(&id, |a| a.id).expect("just placed");
                    let a = &mut cx.animals[i];
                    a.pose = pose;
                    match perch {
                        Some(p) => {
                            a.mobility.mode = MobilityMode::Perched;
                            a.mobility.perch = Some(p);
                        }
                        None => {
                            a.mobility.mode = MobilityMode::Fly;
                            a.mobility.perch = None;
                        }
                    }
                });
                true
            }
            Command::Remove { x, z } => {
                let view = world.view();
                let Some(site) = cubarium_voxel_flora::highest_support(&view, x, z) else {
                    return false;
                };
                // ECS-S8a: between ticks, an out-of-tick lane.
                self.lane(|cx| {
                    let before = cx.animals.len();
                    let mut removed = Vec::new();
                    // A rider is not removed with its host: it is freed (parasite §5).
                    cx.animals.retain(|a| {
                        if a.site == site && a.attached.is_none() {
                            removed.push(*a);
                            false
                        } else {
                            true
                        }
                    });
                    for a in removed {
                        // The body is gone, so its controller is too: ids are never reused,
                        // and a table that only grows is a leak in a world that breeds.
                        cx.controllers.take(a.id);
                        cx.ledger_mut().book_removed(&a);
                        cx.free_riders(&a, Some(&world.view()));
                    }
                    cx.animals.len() != before
                })
            }
        }
    }

    /// **A founder's stomach at arrival** (the founding fix, 2026-10-08): body `id`'s
    /// stomach becomes `share · K` of its lineage's first food (`share` clamped to
    /// `[0, 1]`), at its own tissue's mineral and energy densities, the change booked
    /// introduced. A body introduced through [`Command::IntroduceFounder`] arrives at
    /// `s0 · K` (repair 2 item 3), on its appetite floor; the seeder calls this with
    /// [`FoundingConfig::arrival_stomach`] so a founded world's founders arrive fed. The
    /// eating latch is left as it is. False if `id` is no living founder.
    pub fn set_arrival_stomach(&mut self, id: u64, share: f64) -> bool {
        // ECS-S8a: between ticks, an out-of-tick lane (crate::live).
        self.lane(|cx| cx.set_arrival_stomach(id, share))
    }

    /// The placement itself. `reserve` `None` is the full reserve `body` can carry;
    /// `Some(r)` is an explicit starting reserve.
    #[allow(clippy::too_many_arguments)]
    fn introduce_body(
        &mut self,
        world: &World,
        site: Site,
        species: Species,
        founder: Option<Founder>,
        body: f64,
        reserve: Option<f64>,
        heading_rad: f64,
    ) -> bool {
        // ECS-S8a: between ticks, the arrival on an out-of-tick lane.
        self.lane(|cx| cx.introduce_body(world, site, species, founder, body, reserve, heading_rad))
    }

    /// The core's envelope alone, a named envelope under this layer's own schema
    /// ([`snapshot::encode_core_only`]): **not a save** of a layer whose extensions hold state
    /// (ASTRA-FIX-1 R1: named apart from [`Fauna::save`], which a save calls, so a `&Fauna`
    /// cannot reach it through `Deref`). A different tag is refused by [`Fauna::load`]; there
    /// is no migration, ever (`always-fresh-never-migrate`).
    pub fn save_core_only(&self) -> Vec<u8> {
        snapshot::encode_core_only(self)
    }

    /// Insert keeping the id order. An id is never reused, so this is always an insert.
    /// ECS-S8a: between ticks, on an out-of-tick lane (a lane's own is [`live::Cx::insert`]).
    fn insert(&mut self, animal: Animal) {
        self.lane(|cx| cx.animals.insert(animal));
    }

    /// **PATH-S5's probe** (the `route_field_check` example): the route field `what` names
    /// for `id`, to face `goal` on lineage `founder`'s graph, through the caches the
    /// heuristics read; its node count, `None` when `goal` is no node of the graph.
    #[doc(hidden)]
    pub fn probe_route_field(&mut self, view: &VoxelView<'_>, founder: Founder, id: u64, goal: Site, what: RouteFieldProbe) -> Option<usize> {
        let graph = self.routes(view, founder);
        let goal = graph.face(goal)?;
        Some(match what {
            RouteFieldProbe::Hunt(steps) => self.lane(|cx| cx.hunt_path(&graph, id, goal, steps)).len(),
            RouteFieldProbe::Pack(steps) => self.pack_path(view, founder, id, goal, steps).1.len(),
            RouteFieldProbe::Den => self.den_path(view, founder, id, goal).1.len(),
            RouteFieldProbe::Pup(wade_m) => self.pup_den_path(view, founder, id, goal, wade_m).1.len(),
        })
    }
}

/// ECS-S8b: the readers that read the bodies, on a reader's view.
impl live::See<'_> {
    /// Whether the scent field runs: a body of a live lineage ([`SenseTable::live`]) that
    /// smells is alive.
    pub(crate) fn scent_wanted(&self) -> bool {
        // S2: a patrolling hunter's patch choice reads its prey's scent too.
        let patrol_smells = self.config.hunt.patrol && self.config.hunt.patch_scent_weight > 0.0;
        self.animals.iter().any(|a| a.founder.is_some_and(|f| {
            let t = self.config.founder(f).senses;
            (t.live && t.smell_min > 0.0) || (patrol_smells && self.config.founder(f).active_hunter().is_some() && self.config.founder(f).pack.is_none())
        }))
    }

    /// WADE-OUT's motor limit for body `id`: the deepest water on the way it is wading, while
    /// it holds one; `None` otherwise (its own wade depth applies).
    pub(crate) fn wade_limit(&self, id: u64) -> Option<f64> {
        self.side.wading().get(&id).and_then(|w| w.way.as_ref()).map(|way| way.wade_m)
    }
}

/// ECS-S8b: the walk state's writes, in a lane.
impl live::Cx<'_> {
    /// **EDGE, a pressed walk re-plans** — call first in a reflex walk's sample for body
    /// `id` of `founder`: when the target it has walked to for `teachers.press_replan_s`
    /// (taken again at least every two controller periods) has had it pressing that long
    /// without a break ([`Fauna::pressed`]), that target is given up for
    /// `teachers.press_shun_s`. Returns the targets given up now.
    pub(crate) fn walk_shunned(&mut self, id: u64, founder: Founder) -> Vec<u64> {
        let now = self.tick;
        let tc = self.config.teachers;
        let ticks = |s: f64| if s.is_finite() && s > 0.0 { cubarium_voxel::ticks_at_least_one(s) } else { u64::MAX };
        let press = ticks(tc.press_replan_s);
        let gap = 2 * founder.manifest().cadence_ticks().max(1);
        if let Some(&(t, since, last)) = self.side.walk_targets.get(&id) {
            let pressed = self.side.pressed.get(&id).copied().unwrap_or(0);
            if now.saturating_sub(last) <= gap && now.saturating_sub(since) >= press && pressed >= press {
                let until = now.saturating_add(ticks(tc.press_shun_s).min(u64::MAX / 2));
                let list = self.side.walk_shun.entry(id).or_default();
                list.retain(|&(k, u)| k != t && now < u);
                if list.len() >= WALK_SHUN_SLOTS {
                    list.sort_by_key(|&(_, u)| std::cmp::Reverse(u));
                    list.truncate(WALK_SHUN_SLOTS - 1);
                }
                list.push((t, until));
                self.side.walk_targets.remove(&id);
            }
        }
        self.side.walk_shun.get(&id).map_or(Vec::new(), |l| l.iter().filter(|&&(_, u)| now < u).map(|&(k, _)| k).collect())
    }

    /// EDGE: a reflex walk for layer `kind` takes body `id` to target `key` this sample.
    pub(crate) fn walking_to(&mut self, id: u64, key: u64, kind: Steer) {
        self.side.walk_pending.insert(id, (key, kind));
    }
}


/// ECS-S8b CORE-SPLIT: the ledger's bookings, on the ledger itself — a lane or an apply
/// writes them through its `ledger_mut()` (`crate::live::Books`).
impl FaunaLedger {
    /// One withdrawal on the boundary: the three `eaten_*` flows, and the same
    /// [`Taken`] back, so what this ledger books and what the animal received are one
    /// value and cannot drift from the plant layer's `consumed_*`.
    pub(crate) fn book_eaten(&mut self, taken: Taken, food: Food) -> Taken {
        self.eaten_organic_in += taken.organic;
        self.eaten_mineral_in += taken.mineral;
        self.eaten_energy_in += taken.energy;
        self.bites += 1;
        // The same addend, at the same point, into the per-class split: so
        // `sum(eaten_by_food) == eaten_organic_in + eaten_remains_organic` and
        // `sum(bites_by_food) == bites` hold for every run, the way the respiration splits do.
        self.bites_by_food[food.index()] += 1;
        self.eaten_by_food[food.index()] += taken.organic;
        taken
    }

    /// REMAINS: one bite off a dead body ([`crate::Remains`]): matter moved inside this
    /// layer, so no `eaten_*_in`; the bite and its carrion in the per-class split and in
    /// `eaten_remains_organic`.
    pub(crate) fn book_eaten_remains(&mut self, taken: Taken) -> Taken {
        self.bites += 1;
        self.bites_by_food[Food::Carrion.index()] += 1;
        self.eaten_by_food[Food::Carrion.index()] += taken.organic;
        self.eaten_remains_organic += taken.organic;
        taken
    }

    /// Material out of this layer and into the plant layer's pools, booked whichever way
    /// it went.
    ///
    /// A triplet whose three numbers are all zero is not a deposit and the plant layer
    /// refuses it; there is nothing to lose and nothing is booked. A triplet it refuses
    /// for any *other* reason would otherwise strand material on a dead animal, so it is
    /// booked out as `removed_*` instead — this layer never keeps an inert remainder.
    pub(crate) fn book_deposit(&mut self, flora: &mut Flora, site: Site, kind: DepositKind, d: Taken) -> bool {
        if d.organic <= 0.0 && d.mineral <= 0.0 && d.energy <= 0.0 {
            return false;
        }
        let deposit = Deposit {
            kind,
            organic: d.organic.max(0.0),
            mineral: d.mineral.max(0.0),
            energy: d.energy.max(0.0),
        };
        if flora.deposit(site, deposit) {
            self.deposited_organic_out += deposit.organic;
            self.deposited_mineral_out += deposit.mineral;
            self.deposited_energy_out += deposit.energy;
            true
        } else {
            self.removed_organic_out += deposit.organic;
            self.removed_mineral_out += deposit.mineral;
            self.removed_energy_out += deposit.energy;
            false
        }
    }

    /// An animal leaving the world without a corpse takes **everything it holds**, the
    /// escrowed offspring included: an unborn package is not left behind on an empty
    /// face, and it is not a death, so it is not carrion either. **Removal is export**
    /// (the minimal gut's repair 3 item 7): its stomach leaves with it, booked
    /// `removed_*` (and `stomach_out`); only a death deposits a stomach.
    pub(crate) fn book_removed(&mut self, a: &Animal) {
        let fed = a.stomach.total();
        self.stomach_out.organic += fed.organic;
        self.stomach_out.mineral += fed.mineral;
        self.stomach_out.energy += fed.energy;
        self.removed_organic_out += a.stored_organic();
        self.removed_mineral_out += a.stored_mineral();
        self.removed_energy_out += a.stored_energy();
        self.book_departure(a, Departure::Removed);
    }

    /// The one place a departure's cause is counted, so the totals and the per-lineage
    /// split cannot drift: the same body books the same addend into both at the same
    /// point.
    pub(crate) fn book_departure(&mut self, a: &Animal, cause: Departure) {
        self.deaths_by_cause[cause.index()] += 1;
        if let Some(founder) = a.founder {
            self.deaths_by_founder_cause[founder.index()][cause.index()] += 1;
        }
    }
}

/// ECS-S8b CORE-SPLIT: placements that book introduced matter, on an apply or an edit's
/// hold on the core ([`live::Apply`]).
impl live::Apply<'_> {
    /// [`Command::BuryClutch`]'s placement: `eggs` dormant eggs, one clutch each.
    fn bury_clutch(&mut self, world: &World, site: Site, lineage: Founder, eggs: u32) -> bool {
        let view = world.view();
        let c = view.config;
        if eggs == 0
            || site.x >= c.width
            || site.z >= c.depth
            || site.y + 1 >= c.height
            || !view.is_support(i64::from(site.x), site.y, site.z)
        {
            return false;
        }
        // RS-SEAMS: a counted lineage (the rimling) has no body to hatch; its eggs live in the
        // egg bank, never as a buried clutch, whatever its animal rule says.
        if self.config.founder(lineage).counted() {
            return false;
        }
        let sc = self.config.founder(lineage).core;
        let rule = sc.reproduction;
        if !(rule.mode == BirthMode::Eggs && rule.dormant && rule.egg_organic > 0.0) {
            return false;
        }
        for _ in 0..eggs {
            let organic = rule.egg_organic;
            let mineral = sc.n_tissue * organic;
            let energy = sc.energy_density * organic;
            let serial = self.ledger.eggs_laid + self.ledger.eggs_buried;
            let clutch = Clutch {
                site,
                count: 1,
                organic,
                mineral,
                energy,
                laid_tick: self.tick,
                lineage,
                dormancy: Some(Dormancy::draw(&self.config.predation, c.seed, serial, self.tick)),
                wet_ticks: 0,
                dry_ticks: 0,
                face: None,
                temperament: None,
            };
            self.clutches.push(clutch);
            self.ledger_mut().eggs_buried += 1;
            self.ledger_mut().introduced_organic_in += organic;
            self.ledger_mut().introduced_mineral_in += mineral;
            self.ledger_mut().introduced_energy_in += energy;
        }
        true
    }

    /// The arrival [`Self::introduce_body`] places: the new body, its founding booked
    /// introduced; `None` (nothing booked) where the placement is refused.
    #[allow(clippy::too_many_arguments)]
    fn arrival(
        &mut self,
        world: &World,
        site: Site,
        species: Species,
        founder: Option<Founder>,
        body: f64,
        reserve: Option<f64>,
        heading_rad: f64,
    ) -> Option<Animal> {
        // COLONY C1: a colony body exists only anchored to its host
        // ([`Fauna::introduce_colony`]); no walker's placement makes one.
        if founder == Some(Founder::Colony) {
            return None;
        }
        // RS-SEAMS: a counted lineage (the rimling, [`Founding::Pods`]) never has a body; its
        // eggs, young and pods are counts ([`rimling_eggs`], [`pods`]).
        if founder.is_some_and(|f| self.config.founder(f).counted()) {
            return None;
        }
        let view = world.view();
        self.world_geometry = Some((f64::from(view.config.width) * view.config.voxel_m, view.config.voxel_m));
        self.world_wrap = Some(view.config.wrap_m());
        // A founder body is introduced under its **own** physiology: thresholds,
        // densities and tissue mineral content come from the founder table, not from
        // the placeholder species it shares a [`Species`] tag with.
        let sc = match founder {
            Some(f) => self.config.founder(f).core,
            None => *self.config.species(species),
        };
        if !(body.is_finite() && body >= sc.body_min) {
            return None;
        }
        if !heading_rad.is_finite() {
            return None;
        }
        let reserve = reserve.unwrap_or_else(|| sc.reserve_of(body));
        if !(reserve.is_finite() && (0.0..=sc.reserve_of(body)).contains(&reserve)) {
            return None;
        }
        let organic = body + reserve;
        let pose = Pose {
            heading_rad,
            ..Pose::at_site(site, view.config.voxel_m)
        };
        // An introduced adult arrives at a steady population's age, so a founding cohort does
        // not age out together; an introduced youngster (under its birth body: a placed calf or
        // pup) draws a newborn's whole life. BONDS-FOUNDERS: a grown founder of a lineage with a
        // founder age band (the Veilhound's pack table) arrives a young adult in that band.
        let id = self.ledger.births;
        let salt = lifespan_salt(site, self.tick);
        let grown = body >= sc.birth_body;
        // VH-AGES: it keeps the age it arrived at, a third of them old.
        let pack = founder.and_then(|f| self.config.founder(f).pack);
        let ArrivalLife { age_ticks: arrival_age_ticks, lifespan_ticks } = match pack {
            Some(pk) if grown => draw_founder_life(&self.config.life, sc.lifespan_median_s, &pk, id, salt),
            _ if grown => draw_arriving_life(&self.config.life, sc.lifespan_median_s, id, salt),
            _ => ArrivalLife { age_ticks: 0, lifespan_ticks: draw_lifespan_ticks(&self.config.life, sc.lifespan_median_s, id, salt, false) },
        };
        let animal = Animal {
            id,
            species,
            site,
            pose,
            founder,
            founder_state: FounderState::default(),
            reproduction: ReproductionState::default(),
            body,
            reserve,
            fuel: 0.0,
            fuel_energy: 0.0,
            mineral: sc.n_tissue * organic,
            energy: sc.energy_density * organic,
            age_ticks: 0,
            lifespan_ticks,
            arrival_age_ticks,
            gut: Taken::default(),
            n_pool: 0.0,
            bowel: Taken::default(),
            bowel_since: 0,
            thirst_m3: 0.0,
            drinking: false,
            drink_goal: None,
            state: State::Resting,
            mobility: crate::Mobility::default(),
            wound: 0.0,
            strike: None,
            rest: None,
            // It arrives still: it has not moved.
            still_ticks: self.config.predation.still_after_ticks(),
            speed_m_s: 0.0,
            alert_ticks: 0,
            attached: None,
            last_bloom: None,
            gut_seeds: GutSeedLots::default(),
            homing_ticks: 0,
            rest_ticks: 0,
            doze: sleep::Doze::default(),
            yielding: false,
            hunkered: false,
            stomach: Stomach::default(),
            eating: false,
            emergency: false,
            bout: None,
            hunt: crate::HuntMemory::default(),
            mother: None,
            // TEMPERAMENT: a founder or an arrival draws its dials fresh over the whole range.
            temperament: crate::temperament::fresh(self.ledger.births, lifespan_salt(site, self.tick)),
            intent: IntentRecord::default(),
            kick: kick::KickState::default(),
            stance: 0,
            bite: LastBite::default(),
            anchor: None,
            colony: colony::ColonyStores::default(),
            pigment: Default::default(),
            nesting: Default::default(),
            dose: 0.0,
        };
        let mut animal = animal;
        // A founder arrives with its eating latch off and a stomach at `s0 · K` of its own
        // first food (repair 2 item 3), at its own tissue's mineral and energy densities
        // (so no yield up to 1 is mineral-limited), booked introduced with the rest of it.
        if let Some(f) = founder {
            let p = self.config.founder(f);
            if let Some(food) = p.diet.foods().next() {
                let organic = p.gut.s0 * p.gut.capacity(body);
                if organic > 0.0 {
                    animal.stomach.pools[food.index()] = Taken {
                        organic,
                        mineral: sc.n_tissue * organic,
                        energy: sc.energy_density * organic,
                    };
                }
            }
        }
        // A flyer on a face is perched on it (F1).
        if founder.is_some_and(|f| self.config.founder(f).flight.is_some()) {
            flight::perch_on_face(&mut animal, site);
        }
        self.ledger_mut().births += 1;
        self.ledger_mut().introduced += 1;
        if let (Some(r), Some(f)) = (self.census_readout_mut(), founder) {
            r.introduced[f.index()] += 1;
        }
        let fed = animal.stomach.total();
        self.ledger_mut().introduced_organic_in += organic + fed.organic;
        self.ledger_mut().introduced_mineral_in += animal.mineral + fed.mineral;
        self.ledger_mut().introduced_energy_in += animal.energy + fed.energy;
        Some(animal)
    }

}

// All body/config fields are inline (the physiology table is Copy).
cubarium_voxel::heap_struct!(Animal {});
cubarium_voxel::heap_struct!(Clutch {});
cubarium_voxel::heap_struct!(Remains { faces });
cubarium_voxel::heap_struct!(colony::ColonyEvent {});
cubarium_voxel::heap_struct!(FaunaConfig {});
cubarium_voxel::heap_struct!(Founder {});
crate::memory::owner!(FaunaCore {
    vectors [anchored_aside, seed_voids, pack_events, calls, remains, pod_catches, added_since_save]
    maps [last_call]
    fields [config, larvae, eggs, pods, colony_events, clutches, census_readout, larva_laying, controllers, grid_scratch, factories,
        tap, open_air, pack_routes, route_l0, route_water, place_queries, scent, marks,
        beacons, face_sky, dry, ledges, nest, pack_paths, den_paths, pup_den_paths]
});
crate::memory::owner!(CensusReadout { vectors [predation] maps [] fields [] });
crate::memory::owner!(RouteCache { vectors [deep] maps [] fields [terrain, graph, shaped, prev] });
cubarium_voxel::heap_struct!(RouteL0Cache { l0 });
cubarium_voxel::heap_struct!(RouteWaterCache { water });
cubarium_voxel::heap_struct!(PackPath { graph, field, key });
cubarium_voxel::heap_struct!(PupPath {
    graph,
    field,
    key,
    water
});
crate::memory::owner!(PupWater { vectors [chunks, nodes] maps [] fields [] });
crate::memory::owner!(ActionTap { vectors [] maps [] fields [streams, decisions, teachers] });
cubarium_voxel::heap_struct!(TapSample { observation });
cubarium_voxel::heap_struct!(TapDecision { prep });
cubarium_voxel::heap_struct!(Ledge {});

#[cfg(test)]
mod wrap_port_tests;

#[cfg(test)]
mod reflex_test_support;

#[cfg(test)]
mod route_water_clock_tests;

#[cfg(test)]
mod route_water_clock_independent_tests;
