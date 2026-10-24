//! Checkpoint 3 sculpt seams. Planning bodies remain empty until MAP-SCULPT.
use crate::{CellEdit, Material, World, Wrap};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug)]
pub enum Falloff {
    Smooth,
    Flat,
}
#[derive(Default)]
pub struct Footprint {
    pub columns: Vec<(u32, u32, f32)>,
}
#[derive(Clone, Copy, Debug)]
pub enum SculptKind {
    Raise,
    Lower,
    Flatten { target_y: u32 },
    Smooth,
}
#[derive(Clone, Debug)]
pub struct ColumnShift {
    pub x: u32,
    pub z: u32,
    pub old_top: Option<u32>,
    pub new_top: Option<u32>,
}
#[derive(Default)]
pub struct Skipped {
    pub built: usize,
    pub bedrock: usize,
    pub ceiling: usize,
    pub floor: usize,
}
#[derive(Default)]
pub struct SculptPlan {
    pub edits: Vec<CellEdit>,
    pub shifts: Vec<ColumnShift>,
    pub skipped: Skipped,
}
#[derive(Clone, Copy, Debug)]
pub struct CellChange {
    pub cell: u32,
    pub was: Material,
    pub now: Material,
}

pub fn footprint(
    _wrap: Wrap,
    _samples: &[(u32, u32)],
    _radius: u32,
    _falloff: Falloff,
) -> Footprint {
    Footprint::default()
}
pub fn sculpt_edits(
    _world: &World,
    _fp: &Footprint,
    _kind: SculptKind,
    _amount: &mut FxHashMap<(u32, u32), f32>,
    _cfg: &SculptConfig,
) -> SculptPlan {
    SculptPlan::default()
}
pub fn paint_edits(
    _world: &World,
    _fp: &Footprint,
    _material: Material,
    _depth: u32,
    _painted: &mut FxHashSet<(u32, u32)>,
) -> SculptPlan {
    SculptPlan::default()
}

/// Session settings only; never part of a map's resolved world config.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct SculptConfig {
    /// Maximum brush radius, in columns.
    pub radius_max: u32,
    /// Brush rate, in cells per second.
    pub strength_cells_s: f32,
    /// Maximum elapsed time applied per step, in seconds.
    pub max_dt_s: f32,
    /// Maximum distinct columns in one step.
    pub max_columns_per_step: usize,
    /// Maximum cursor samples in one step.
    pub max_samples_per_step: usize,
    /// Maximum painted depth, in cells.
    pub paint_depth_max: u32,
    /// Clearance below the world ceiling, in cells.
    pub top_margin_cells: u32,
    /// Smoothing neighbourhood radius, in columns.
    pub smooth_radius_cells: u32,
    /// Idle time before a stroke closes, in milliseconds.
    pub stroke_idle_ms: u64,
    /// Whether water remains live during a brush step.
    pub brush_water_live: bool,
    /// Extra ring around faded columns, in cells.
    pub fade_margin_cells: u32,
    /// Whether column shifts attempt to carry life.
    pub carry_life: bool,
    /// Undo memory budget, in megabytes.
    pub undo_budget_mb: usize,
    /// Cell count at which a transaction becomes a compressed snapshot.
    pub undo_snapshot_cells: usize,
    /// Maximum cells applied per undo chunk.
    pub undo_chunk_cells: usize,
}
impl Default for SculptConfig {
    fn default() -> Self {
        Self {
            radius_max: 16,
            strength_cells_s: 4.0,
            max_dt_s: 0.25,
            max_columns_per_step: 4096,
            max_samples_per_step: 64,
            paint_depth_max: 8,
            top_margin_cells: 2,
            smooth_radius_cells: 1,
            stroke_idle_ms: 2000,
            brush_water_live: true,
            fade_margin_cells: 1,
            carry_life: false,
            undo_budget_mb: 256,
            undo_snapshot_cells: 1_000_000,
            undo_chunk_cells: 2048,
        }
    }
}
