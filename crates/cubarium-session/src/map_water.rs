//! **Map editor checkpoint 2: live water in the editor** (`design/handoffs/map-editor-2-contract-2026-10-24.md`
//! §1). The editor's water stage, its run state and its authoring verbs.
use super::*;
use cubarium_voxel_sim::found::WaterPrepared;

/// The editor's water stage (`map_state().water.stage`).
#[allow(dead_code)] // map editor 2 seam: the stages are reached by the rest of MAP-WATER
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
    /// No water.
    #[default]
    Dry,
    /// Add water or Rebuild is working.
    Preparing,
    /// The water was prepared from the current water inputs.
    Live,
    /// Inputs that need a Rebuild changed since: the water is still shown and still runs.
    Stale,
}

#[allow(dead_code)] // map editor 2 seam
impl Stage {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Stage::Dry => "dry",
            Stage::Preparing => "preparing",
            Stage::Live => "live",
            Stage::Stale => "stale",
        }
    }

    /// Whether the editor's water may step at this stage.
    pub(crate) fn steps(self) -> bool {
        matches!(self, Stage::Live | Stage::Stale)
    }
}

/// The editor's water state, in [`super::map_session::Editor`].
#[derive(Clone, Default)]
pub(crate) struct EditorWater {
    /// W's result for the live water, set by Add water and Rebuild.
    pub(crate) prepared: Option<Arc<WaterPrepared>>,
    pub(crate) stage: Stage,
    /// `water_run` set it running (stepped only at a stage that [`Stage::steps`]).
    pub(crate) running: bool,
    /// The operation that paused the water ([`super::map_session::Editor::pause_water_for`]).
    pub(crate) busy: Option<String>,
}
