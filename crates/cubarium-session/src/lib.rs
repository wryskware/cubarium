//! **A running Cubarium world, presentation-agnostic.**
//!
//! Two hosts stand on this crate:
//! - `cubarium voxel`, the ambient display, which keeps its own frame-paced loop (the GPU
//!   renderer reads the world between ticks on the loop's thread) and takes from here the
//!   one copy of everything that is not drawing: the parameter set ([`params`]), making a
//!   world ([`create`], [`founders`]), saves ([`store`]), the console and the pacing
//!   ([`console`]);
//! - [`Session`], which owns a world and its loop on a thread of its own, for Godot (the
//!   `cubarium-godot` extension) and any other reader: run control, candidates, saves and
//!   loads, queries over published snapshots, and the view feed ([`feed`]). Nothing a
//!   reader does can block a tick or lock the world mid-step: the loop hands everything
//!   off over a channel, and readers only ever lock what a second thread fills.
//!
//! No presentation lives here: no meshes, colours, poses or cameras, and no Linux-only
//! dependency, so it builds for macOS.

pub mod console;
pub mod counts;
pub mod create;
pub mod feed;
pub mod founders;
pub mod founding;
pub mod guide;
pub mod hook;
pub mod load_meter;
pub mod params;
mod placement;
pub use placement::{HostedCpus, place_off_presenter};
pub mod replies;
mod session;
pub mod store;
pub mod view_state;
pub mod vitals;
pub mod watch;

#[cfg(test)]
mod feed_tests;
#[cfg(test)]
mod feed_edit_tests;
#[cfg(test)]
mod guide_tests;
#[cfg(test)]
mod load_meter_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod watch_tests;
#[cfg(test)]
mod world_save_indep_tests;
#[cfg(test)]
mod save_law_indep_tests;
#[cfg(test)]
mod session_save103_indep_tests;

pub use console::{COMMANDS, Console, MAX_SPEED, MIN_SPEED, Pacer, console_line};
pub use feed::{ChunkData, Frame, View};
pub use params::{SimParams, VitalsConfig, WorldSpec};
pub use hook::{HookClock, LoopHook};
pub use founding::FoundingInfo;
pub use session::{
    CandidateInfo, CandidateSource, LoopStage, LoopStages, Notice, Prepared, Session, SessionOptions, SessionStop, Status, colony_edit_value,
    load_note, prepare_loaded, prepare_loaded_metered, prepare_new,
};
pub use load_meter::{LoadMeter, LoadProgress, REBUILD_STEPS, RebuildStep};
pub use replies::{Lost, Reply};
pub use store::{LoadError, SaveMeta, SlotInfo};

use cubarium_voxel_fauna::{Founder, MobilityMode, State};
use serde_json::{Value, json};

/// [`feed::Animals::state`]'s codes, in this order.
pub const STATES: [State; 5] = [State::Cropping, State::Walking, State::Resting, State::Climbing, State::Asleep];
/// [`feed::Animals::mobility`]'s codes, in this order.
pub const MOBILITY: [MobilityMode; 6] = [
    MobilityMode::Ground,
    MobilityMode::Wall,
    MobilityMode::Climb,
    MobilityMode::Fly,
    MobilityMode::Glide,
    MobilityMode::Perched,
];

/// **What the feed's ids mean**: every lineage and plant species by id, and the names of
/// the state, mobility, stage and material codes and the flag bits. A presentation maps
/// these to its own assets; a new species adds a row here and nothing to the binding.
pub fn species_table() -> Value {
    let animals: Vec<Value> = Founder::ALL
        .into_iter()
        .map(|f| {
            json!({
                "id": f.index(),
                "name": f.name(),
                "label": cubarium_observatory::query::lineage_label(f),
            })
        })
        .collect();
    let plants: Vec<Value> = cubarium_voxel_flora::Species::ALL
        .into_iter()
        .map(|s| json!({ "id": s.index(), "name": s.name() }))
        .collect();
    let states: Vec<&str> = STATES
        .into_iter()
        .map(cubarium_observatory::query::state_name)
        .collect();
    let mobility: Vec<String> = MOBILITY
        .into_iter()
        .map(|m| format!("{m:?}").to_ascii_lowercase())
        .collect();
    let stages: Vec<&str> = feed::STAGES.into_iter().map(|s| s.name()).collect();
    json!({
        "animals": animals,
        "plants": plants,
        "states": states,
        "mobility": mobility,
        "stages": stages,
        "flags": {
            "striking": feed::FLAG_STRIKING,
            "riding": feed::FLAG_RIDING,
            "hunkered": feed::FLAG_HUNKERED,
            "yielding": feed::FLAG_YIELDING,
            "alert": feed::FLAG_ALERT,
            "wounded": feed::FLAG_WOUNDED,
            "starving": feed::FLAG_STARVING,
        },
        "materials": cubarium_voxel::Material::ALL.map(cubarium_voxel::Material::name),
        "plant_ripe_at": view_state::RIPE_AT,
        "mark_kinds": feed::MARK_KINDS,
        "decay_states": feed::DECAY_STATES,
        "wilt_levels": (0..view_state::WILT_LEVELS).map(|level| format!("wilt_{level}")).collect::<Vec<_>>(),
        "vine_directions": cubarium_voxel_flora::FaceDir::ALL.map(|dir| match dir {
            cubarium_voxel_flora::FaceDir::PosX => "pos_x", cubarium_voxel_flora::FaceDir::NegX => "neg_x",
            cubarium_voxel_flora::FaceDir::PosZ => "pos_z", cubarium_voxel_flora::FaceDir::NegZ => "neg_z",
            cubarium_voxel_flora::FaceDir::Down => "down",
        }),
        "vine_densities": view_state::vine::Density::ALL.map(|d| d.name()),
        "vine_accents": ([view_state::vine::Accent::None, view_state::vine::Accent::Bud,
            view_state::vine::Accent::Flower, view_state::vine::Accent::Fruit].map(|a| a.name())),
        "vine_flags": { "rooted": feed::VINE_ROOTED, "hanging": feed::VINE_HANGING, "emissive": feed::VINE_EMISSIVE },
        "vine_tiles": { "columns": 256, "sets": ["plain", "climbing", "hanging"],
            "densities_per_set": view_state::vine::Density::ALL.len(), "accent_row": view_state::vine::ACCENT_ROW },
        "chunk": feed::CHUNK,
    })
}
