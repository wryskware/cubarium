//! The voxel world core: a ring or torus of fixed-size voxels with
//! materials, free water, soil pore water (in buckets per soil run, [`soil`]) and an
//! aquifer, stepped at a fixed rate.
//!
//! This crate never draws. The local day clock reads wall time unless supplied explicitly;
//! the cycle day clock follows ticks. A frontend calls [`World::step`],
//! sends [`Command`]s, and reads [`World::view`]. Save/load is plain bytes.
//!
//! Coordinates: `x` along the strip (wraps), `y` up (0 is the solid foundation),
//! `z` into the habitat (on a ring, 0 is the viewing plane and `depth-1` the back wall;
//! on a torus, `z` wraps too).
//! Index order is x fastest, then z, then y: see [`Config::index`].

#![forbid(unsafe_code)]

/// Time a phase, with the `profile` feature on, and expand to the body alone without it.
/// `$phase` names a [`profile::Phase`] variant.
///
/// **Measurement only** (`design/7_Research/voxel-tick-profile-2026-09-18.md`): with the
/// feature off the timer statement is removed before name resolution, so neither the
/// module nor the variant has to exist.
#[macro_export]
macro_rules! voxel_phase {
    ($phase:ident, $body:block) => {{
        #[cfg(feature = "profile")]
        let _timer = $crate::profile::start($crate::profile::Phase::$phase);
        $body
    }};
}

/// Time a block as the named spot `$name` ([`profile::spot`]), with the `profile` feature
/// on; the body alone without it. Measurement only.
#[macro_export]
macro_rules! voxel_spot {
    ($name:expr, $body:block) => {{
        #[cfg(feature = "profile")]
        let _spot = $crate::profile::spot::start($name);
        $body
    }};
}

/// Start a sequence of named spots `$v` at `$name` ([`profile::spot::Seq`]), with the
/// `profile` feature on; nothing without it. Measurement only.
#[macro_export]
macro_rules! voxel_seq {
    ($v:ident, $name:expr) => {
        #[cfg(feature = "profile")]
        let mut $v = $crate::profile::spot::seq($name);
    };
}

/// Book sequence `$v`'s spot so far and time `$name` from here ([`voxel_seq!`]).
#[macro_export]
macro_rules! voxel_seq_next {
    ($v:ident, $name:expr) => {
        #[cfg(feature = "profile")]
        $v.next($name);
    };
}

/// Time the rest of the enclosing block as a terrain refresh of reader `$reader`
/// (`profile::Reader`), with the `profile` feature; nothing without it. `voxel_reader!(R,
/// whole)` books it as a global rebuild.
#[macro_export]
macro_rules! voxel_reader {
    ($reader:ident) => {
        #[cfg(feature = "profile")]
        let _reader_timer = $crate::profile::reader_timer($crate::profile::Reader::$reader);
    };
    ($reader:ident, whole) => {
        #[cfg(feature = "profile")]
        let _reader_timer = {
            let mut t = $crate::profile::reader_timer($crate::profile::Reader::$reader);
            t.whole();
            t
        };
    };
}

pub mod config;
/// The phases of the periodic work (TICK-TAILS): which tick of its period each piece takes.
pub mod cadence;
/// The machine's CPU and cache topology from sysfs: the trainer's worker pinning and the
/// live loop's chiplet. Execution only.
pub mod cpus;
/// Hydraulic erosion on a heightfield. Generation only; geological time is iterations.
pub mod edit_log;
pub mod editor_water;
pub mod sculpt;
/// The ground's real slope at a face, and whether soil holds there (VINE-SLOPE).
pub mod slope;
pub use sculpt::CellChange;
pub mod erosion;
pub mod exposed_rock;
/// Small bedrock worlds on a torus or a ring, and rolled copies, for topology tests (WRAP-CORE).
pub mod fixture;
pub mod generate;
pub mod terrain_plan;
pub mod terrain_stack;
pub mod genome;
/// Roofed void a body can stand inside: undercuts, galleries and shelves.
pub mod hollows;
/// The water a fresh world starts with: one inventory, poured into the geometry.
pub mod hydrate;
pub mod poured;
pub mod raised;
pub mod ledger;
pub mod material;
pub mod map;
pub mod topo;
/// Periodic noise in physical units. Generation only.
pub mod noise;
/// Per-phase timings and work counts, with the `profile` feature only. Never a rule.
#[cfg(feature = "profile")]
pub mod profile;
/// Without the `profile` feature only the founding wall trace, opted into at run time.
#[cfg(not(feature = "profile"))]
pub mod profile {
    pub use crate::founding_profile as founding;
}
/// The founding wall trace (`profile::founding`). Measurement only.
pub mod founding_profile;
/// What a landscape is made of, in metres, and which generator builds it.
pub mod recipe;
pub mod registry;
mod landform_rows;
mod world_rows;
pub mod savedoc;
pub mod savefile;
pub mod snapshot;
/// The entity-state codec: named MessagePack, per-key arrays by name (SAVE-FORMAT).
pub mod statecodec;
/// The designed terrarium: a ring of tree and tower, built up from parts.
pub mod terrarium;
/// The two-voxel rule: no one-voxel fins, slots, sheets or slits.
pub mod tidy;
mod sparse;
/// Soil water as buckets per (column, soil run, layer): the pore store.
pub mod soil;
/// Is this world's water cycle one a habitat could live in? Reports, never rejects.
pub mod viability;
pub mod walk;
pub mod water;
pub mod water_journal;
pub mod weather;
pub mod year;
pub mod world;
pub mod world_table;
pub use world_table::{expand_landform_preset, world_config_from_file, world_config_from_table};
/// The keyed splitmix stream, seconds to ticks and the pro-rata share, shared by the
/// world, plant and animal layers.
pub mod keyed;
pub use keyed::{KeyedRng, mix, pro_rata, ticks_at_least_one, unit_from_bits};
/// One organism budget kernel for plant stands, the latticevine and animals: income,
/// upkeep from income then reserve, building at `1 + c_g`, the mineral fraction rule.
pub mod organism;
/// The overlapped tick's water lend: a read copy's water swapped in, and back.
mod lend;
pub use lend::WaterLend;

pub use config::{Config, Core, MapEditor, Pipes, TORUS_MIN_DEPTH, Topology, WaterBackend, WaterSleep};
pub use weather::{EcologyClocks, EcologyScale};
/// The topology helpers every layer steps, measures and spans with (WRAP-CORE), from
/// `cubarium-rules`: [`Config::wrap`] and [`Config::wrap_m`] build them.
pub use cubarium_rules::wrap::{self, Region, Span, Wrap, WrapM};
pub use generate::{Budget, Heightfield, LakeDatum, Volume};
pub use hollows::Hollow;
pub use hydrate::{Basin, Hydrated, hydrate};
pub use poured::{Founding, WaterPreroll};
pub use raised::RaisedLake;
pub use editor_water::{Books, DeclarationProblem, SpringReport, SpringSpec, SpringSupply};
pub use ledger::Ledger;
pub use material::{Material, MaterialProps, Materials, Passage};
pub use terrarium::Terrarium;
pub use recipe::{
    Benches, Erosion, Hollows, Landform, PRESETS, Preset, Recipe, RidgeShape, Strata, Streams, Tiers,
    Water,
};
pub use snapshot::SchemaMismatch;
pub use viability::{BandResult, PoreBand, Viability, ViabilitySpec};
pub use world::{
    CellEdit, Command, Committed, PassageStamp, SETTLE_REST, SETTLE_WINDOW, Settle, VoxelView, World, default_threads,
    set_thread_override, thread_override,
};

/// Simulation ticks per second. Matches `cubarium-core::TICK_HZ` so a frontend can
/// drive both worlds with the same clock.
pub const TICK_HZ: u32 = 20;
/// Seconds per tick.
pub const DT: f64 = 1.0 / TICK_HZ as f64;

/// Read-only retained heap diagnostics.
pub mod memory;
pub mod shared;

#[cfg(test)]
mod save_law_scratch_tests;
#[cfg(test)]
mod save_law_world_indep_tests;
