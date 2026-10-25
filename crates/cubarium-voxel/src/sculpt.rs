//! **Map editor checkpoint 3: terrain brushes** (`design/handoffs/map-editor-3-contract-2026-10-24.md`
//! §1, §2.1). A brush step's footprint on the wrapped world, and the cell edits each brush kind
//! makes on it, read-only on the world. The session applies the edits with
//! [`World::apply_batch_logged`], so live water is carried by `set_material` as for any edit.
//!
//! - [`footprint`]: the union of discs round the step's samples, each column once, with a
//!   falloff weight. Built from [`Wrap::x_span`]/[`Wrap::z_span`] and [`Wrap::dx`]/[`Wrap::dz`],
//!   so it crosses either seam and stops at a ring's walls.
//! - [`sculpt_edits`]: raise, lower, flatten and smooth, each a move of a column's top. The
//!   cells a step may move per column are the caller's `amount` (the session adds
//!   `w × strength × dt` to it); the whole part is spent and the fraction kept for the next
//!   step of the stroke.
//! - [`paint_edits`]: the top cells of each column's top solid run made Soil or Rock, once per
//!   column per stroke.
//!
//! The settings ([`SculptConfig`], `map_sculpt.*` rows) are session settings: never part of a
//! map's `Config`, so no saved map's `W#` moves with them.
use crate::registry::{Range, Registry, Row};
use crate::{CellEdit, Material, World, Wrap};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

/// A brush's falloff from a sample's column (contract §1.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Falloff {
    /// `w = (1 − (d/r)²)²` for `d ≤ r`: zero at the rim, so the rim's columns are not in it.
    Smooth,
    /// `w = 1` inside the disc.
    Flat,
}

impl Falloff {
    pub fn parse(s: &str) -> Option<Falloff> {
        match s {
            "smooth" => Some(Falloff::Smooth),
            "flat" => Some(Falloff::Flat),
            _ => None,
        }
    }

    fn weight(self, d2: i64, r: u32) -> f32 {
        if r == 0 {
            return 1.0;
        }
        match self {
            Falloff::Flat => 1.0,
            Falloff::Smooth => {
                let q = d2 as f32 / (r as f32 * r as f32);
                let a = 1.0 - q;
                a * a
            }
        }
    }
}

/// **A step's footprint**: `(x, z, w)` per column, each column once, sorted in the world's
/// column order (`z`, then `x`), with `w ∈ (0, 1]`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Footprint {
    pub columns: Vec<(u32, u32, f32)>,
}

impl Footprint {
    pub fn len(&self) -> usize {
        self.columns.len()
    }

    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }
}

/// What a brush does to each column's top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SculptKind {
    Raise,
    Lower,
    Flatten { target_y: u32 },
    Smooth,
}

impl SculptKind {
    /// The reply's and the undo label's name.
    pub fn name(self) -> &'static str {
        match self {
            SculptKind::Raise => "raise",
            SculptKind::Lower => "lower",
            SculptKind::Flatten { .. } => "flatten",
            SculptKind::Smooth => "smooth",
        }
    }
}

/// One column's top before and after a step ([`World::view`]'s `surface_y`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnShift {
    pub x: u32,
    pub z: u32,
    pub old_top: Option<u32>,
    pub new_top: Option<u32>,
}

/// **The columns a step left alone or stopped short, and why.** Each column is counted at most
/// once per reason.
/// - `built`: the column's top is a built cell (skipped whole), or a lower or paint met one.
/// - `bedrock`: paint left a Bedrock cell of the top run as it was.
/// - `ceiling`: a raise stopped `top_margin_cells` below the world's top.
/// - `floor`: a lower stopped on Bedrock (it never removes it) or at the world's bottom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Skipped {
    pub built: usize,
    pub bedrock: usize,
    pub ceiling: usize,
    pub floor: usize,
}

/// One step's edits: the cells, each column's shift (sculpt kinds only), and the skips.
#[derive(Clone, Debug, Default)]
pub struct SculptPlan {
    pub edits: Vec<CellEdit>,
    pub shifts: Vec<ColumnShift>,
    pub skipped: Skipped,
}

/// One cell an [`World::apply_batch_logged`] committed: its material before the batch's first
/// write and after its last. 8 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellChange {
    pub cell: u32,
    pub was: Material,
    pub now: Material,
}

/// **The footprint of one step** (contract §1.1): the union of discs of `radius` columns round
/// each sample's column, wrapped, each column once, weighted by the largest falloff from any
/// sample. `samples` are columns already on the world (`x < width`, `z < depth`). On a ring a
/// disc is clipped at the walls. A radius of 0 is each sample's column at `w = 1`.
pub fn footprint(wrap: Wrap, samples: &[(u32, u32)], radius: u32, falloff: Falloff) -> Footprint {
    let mut best: FxHashMap<(u32, u32), f32> = FxHashMap::default();
    let r2 = i64::from(radius) * i64::from(radius);
    for &(sx, sz) in samples {
        if wrap.col(i64::from(sx), i64::from(sz)) != Some((sx, sz)) {
            continue; // not a column of this world
        }
        let zs = wrap.z_span(sz, radius);
        for z in zs.iter() {
            let dz = wrap.dz(i64::from(sz), i64::from(z));
            for x in wrap.x_span(sx, radius).iter() {
                let dx = wrap.dx(i64::from(sx), i64::from(x));
                let d2 = dx * dx + dz * dz;
                if d2 > r2 {
                    continue;
                }
                let w = falloff.weight(d2, radius);
                if !(w > 0.0) {
                    continue;
                }
                let e = best.entry((x, z)).or_insert(0.0);
                if w > *e {
                    *e = w;
                }
            }
        }
    }
    let mut columns: Vec<(u32, u32, f32)> = best.into_iter().map(|((x, z), w)| (x, z, w)).collect();
    columns.sort_unstable_by_key(|&(x, z, _)| (z, x));
    Footprint { columns }
}

/// The highest solid row of column `(x, z)`, as [`crate::VoxelView::surface_y`] reads it.
fn top_of(world: &World, x: u32, z: u32) -> Option<u32> {
    world.view().surface_y(i64::from(x), z)
}

/// The next solid row strictly below `y` in column `(x, z)`.
fn solid_below(world: &World, x: u32, z: u32, y: u32, written: &FxHashMap<u32, Material>) -> Option<u32> {
    let v = world.view();
    (0..y).rev().find(|&row| mat(world, &v, x, row, z, written).is_solid())
}

fn mat(world: &World, v: &crate::VoxelView<'_>, x: u32, y: u32, z: u32, written: &FxHashMap<u32, Material>) -> Material {
    let i = world.config().index(i64::from(x), y, z) as u32;
    written.get(&i).copied().unwrap_or(v.material[i as usize])
}

/// Up to `n` cells raised above column `(x, z)`'s top: copies of the top's material when it
/// is Soil or Rock, Soil otherwise, stopping `top_margin` below the world's top. The new top
/// and whether the ceiling stopped it.
fn raise(world: &World, x: u32, z: u32, top: Option<u32>, n: u32, top_margin: u32, edits: &mut Vec<CellEdit>) -> (Option<u32>, bool) {
    let c = world.config();
    let Some(max_y) = c.height.checked_sub(1 + top_margin) else { return (top, n > 0) };
    let material = match top.map(|t| world.view().material[c.index(i64::from(x), t, z)]) {
        Some(m @ (Material::Soil | Material::Rock)) => m,
        _ => Material::Soil,
    };
    let mut t = top;
    for _ in 0..n {
        let next = t.map_or(0, |t| t + 1);
        if next > max_y {
            return (t, true);
        }
        edits.push(CellEdit { x: i64::from(x), y: next, z, material });
        t = Some(next);
    }
    (t, false)
}

/// Why a lower stopped.
enum Stop {
    No,
    Floor,
    Built,
}

/// Up to `n` cells taken off column `(x, z)`'s top while they are Soil or Rock. The new top
/// and what stopped it.
fn lower(world: &World, x: u32, z: u32, top: Option<u32>, n: u32, edits: &mut Vec<CellEdit>) -> (Option<u32>, Stop) {
    let c = world.config();
    let v = world.view();
    let mut written: FxHashMap<u32, Material> = FxHashMap::default();
    let mut t = top;
    for _ in 0..n {
        let Some(y) = t else { return (t, Stop::Floor) };
        match mat(world, &v, x, y, z, &written) {
            Material::Soil | Material::Rock => {}
            Material::Bedrock => return (t, Stop::Floor),
            m if m.is_built() => return (t, Stop::Built),
            _ => return (t, Stop::Floor),
        }
        edits.push(CellEdit { x: i64::from(x), y, z, material: Material::Air });
        written.insert(c.index(i64::from(x), y, z) as u32, Material::Air);
        t = solid_below(world, x, z, y, &written);
    }
    (t, Stop::No)
}

/// **One sculpt step's edits** (contract §2.1), read-only on `world`.
///
/// `amount` holds, per footprint column, the cells this stroke still owes it: the caller adds
/// `w × strength × min(dt, max_dt)` before the call. Each column spends the whole part (at
/// most: flatten and smooth stop at their target) and keeps the fraction. A column with a
/// built top is skipped whole by every kind.
pub fn sculpt_edits(
    world: &World,
    fp: &Footprint,
    kind: SculptKind,
    amount: &mut FxHashMap<(u32, u32), f32>,
    cfg: &SculptConfig,
) -> SculptPlan {
    let c = world.config();
    let wrap = c.wrap();
    let mut plan = SculptPlan::default();
    // Smooth reads every neighbour's top before the step writes anything.
    let mut tops: FxHashMap<(u32, u32), Option<u32>> = FxHashMap::default();
    let mut top_at = |x: u32, z: u32| *tops.entry((x, z)).or_insert_with(|| top_of(world, x, z));
    let smooth_targets: Vec<Option<u32>> = if kind == SculptKind::Smooth {
        let r = cfg.smooth_radius_cells;
        fp.columns
            .iter()
            .map(|&(x, z, _)| {
                let (mut sum, mut n) = (0.0f64, 0u32);
                for nz in wrap.z_span(z, r).iter() {
                    for nx in wrap.x_span(x, r).iter() {
                        sum += top_at(nx, nz).map_or(-1.0, f64::from);
                        n += 1;
                    }
                }
                let mean = (sum / f64::from(n.max(1))).round();
                (mean >= 0.0).then_some(mean as u32)
            })
            .collect()
    } else {
        Vec::new()
    };
    for (k, &(x, z, _)) in fp.columns.iter().enumerate() {
        let owed = amount.entry((x, z)).or_insert(0.0);
        let a = owed.max(0.0);
        let n = a.floor() as u32;
        *owed = a - a.floor();
        let top = top_at(x, z);
        if let Some(t) = top
            && world.view().material[c.index(i64::from(x), t, z)].is_built()
        {
            plan.skipped.built += 1;
            continue;
        }
        if n == 0 {
            continue;
        }
        // Up (+) or down (−) by at most n.
        let target = match kind {
            SculptKind::Raise => None,
            SculptKind::Lower => None,
            SculptKind::Flatten { target_y } => Some(Some(target_y)),
            SculptKind::Smooth => Some(smooth_targets[k]),
        };
        let up = match (kind, target) {
            (SculptKind::Raise, _) => n as i64,
            (SculptKind::Lower, _) => -(n as i64),
            (_, Some(t)) => {
                let now = top.map_or(-1, i64::from);
                let want = t.map_or(-1, i64::from);
                (want - now).clamp(-(n as i64), n as i64)
            }
            _ => 0,
        };
        let before = plan.edits.len();
        let new_top = if up > 0 {
            let (t, ceiling) = raise(world, x, z, top, up as u32, cfg.top_margin_cells, &mut plan.edits);
            if ceiling {
                plan.skipped.ceiling += 1;
            }
            t
        } else if up < 0 {
            let (t, stop) = lower(world, x, z, top, (-up) as u32, &mut plan.edits);
            match stop {
                Stop::No => {}
                Stop::Floor => plan.skipped.floor += 1,
                Stop::Built => plan.skipped.built += 1,
            }
            t
        } else {
            top
        };
        if plan.edits.len() > before {
            plan.shifts.push(ColumnShift { x, z, old_top: top, new_top });
        }
    }
    plan
}

/// **One paint step's edits** (contract §2.1): the top `depth` cells of each column's top
/// solid run become `material` (Soil or Rock), once per column per stroke (`painted` holds the
/// stroke's columns). Bedrock and built cells are left as they are; a column with a built top
/// is skipped whole.
pub fn paint_edits(
    world: &World,
    fp: &Footprint,
    material: Material,
    depth: u32,
    painted: &mut FxHashSet<(u32, u32)>,
) -> SculptPlan {
    let c = world.config();
    let v = world.view();
    let mut plan = SculptPlan::default();
    for &(x, z, _) in &fp.columns {
        if !painted.insert((x, z)) {
            continue;
        }
        let Some(top) = top_of(world, x, z) else { continue };
        if v.material[c.index(i64::from(x), top, z)].is_built() {
            plan.skipped.built += 1;
            continue;
        }
        let (mut bedrock, mut built) = (false, false);
        let mut y = top;
        for _ in 0..depth {
            let m = v.material[c.index(i64::from(x), y, z)];
            if !m.is_solid() {
                break;
            }
            match m {
                Material::Soil | Material::Rock => {
                    if m != material {
                        plan.edits.push(CellEdit { x: i64::from(x), y, z, material });
                    }
                }
                Material::Bedrock => bedrock = true,
                _ => built = true,
            }
            let Some(next) = y.checked_sub(1) else { break };
            y = next;
        }
        plan.skipped.bedrock += usize::from(bedrock);
        plan.skipped.built += usize::from(built);
    }
    plan
}

/// The whole material grid as zstd bytes: an undo snapshot's half.
pub fn pack_material(material: &[Material]) -> Vec<u8> {
    let bytes: &[u8] = bytemuck::cast_slice(material);
    zstd::bulk::compress(bytes, 3).expect("zstd compresses a byte slice")
}

/// [`pack_material`]'s inverse, `n` cells. A byte that is no material is an error.
pub fn unpack_material(packed: &[u8], n: usize) -> Result<Vec<Material>, String> {
    let bytes = zstd::bulk::decompress(packed, n).map_err(|e| format!("undo snapshot: {e}"))?;
    if bytes.len() != n {
        return Err(format!("undo snapshot: {} cells, the world has {n}", bytes.len()));
    }
    bytes
        .into_iter()
        .map(|b| Material::ALL.get(b as usize).copied().ok_or_else(|| format!("undo snapshot: material code {b}")))
        .collect()
}

/// **The brushes' and the undo history's settings** (contract §2.1, `map_sculpt.*`). Session
/// settings only; never part of a map's resolved world config. The defaults are starting
/// values, not decided numbers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SculptConfig {
    /// Maximum brush radius, in columns.
    pub radius_max: u32,
    /// Brush rate, in cells per second (the UI offers multiples).
    pub strength_cells_s: f32,
    /// Maximum elapsed time applied per step, in seconds: a stall never lands as a cliff.
    pub max_dt_s: f32,
    /// Maximum distinct columns in one step's footprint.
    pub max_columns_per_step: usize,
    /// Maximum cursor samples in one step (the latest are kept).
    pub max_samples_per_step: usize,
    /// Maximum painted depth, in cells.
    pub paint_depth_max: u32,
    /// Clearance a raise keeps below the world's top, in cells.
    pub top_margin_cells: u32,
    /// Smoothing neighbourhood radius, in columns.
    pub smooth_radius_cells: u32,
    /// Idle time with no step before a stroke's transaction closes, in milliseconds.
    pub stroke_idle_ms: u64,
    /// Whether a brush step carries live water (`true`) or fades it first (`false`).
    pub brush_water_live: bool,
    /// The ring round a faded footprint whose water is faded too, in columns.
    pub fade_margin_cells: u32,
    /// Whether column shifts try to carry life with the ground before removing it.
    pub carry_life: bool,
    /// Undo memory budget, in megabytes.
    pub undo_budget_mb: usize,
    /// Changed cells at which an open transaction turns into a compressed snapshot.
    pub undo_snapshot_cells: usize,
    /// Cells an undo or redo applies per loop pass; more makes it a chunked operation.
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

/// The `map_sculpt.*` rows.
pub fn registry() -> &'static Registry {
    static TABLE: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let rows = vec![
            Row::new("map_sculpt.radius_max", "cells", Range::nonneg(), "map editor: the largest brush radius, in columns"),
            Row::new("map_sculpt.strength_cells_s", "cells/s", Range::positive(),
                "map editor: a brush's rate at strength 1; the UI offers multiples"),
            Row::new("map_sculpt.max_dt_s", "s", Range::positive(),
                "map editor: the most elapsed time one brush step applies, so a stall never lands as a cliff"),
            Row::new("map_sculpt.max_columns_per_step", "count", Range::at_least(1.0),
                "map editor: the most columns one brush step's footprint may cover (more is refused)"),
            Row::new("map_sculpt.max_samples_per_step", "count", Range::at_least(1.0),
                "map editor: the most cursor samples one brush step carries"),
            Row::new("map_sculpt.paint_depth_max", "cells", Range::at_least(1.0), "map editor: the deepest paint, in cells"),
            Row::new("map_sculpt.top_margin_cells", "cells", Range::nonneg(),
                "map editor: the room a raise leaves below the world's top"),
            Row::new("map_sculpt.smooth_radius_cells", "cells", Range::nonneg(),
                "map editor: the neighbourhood the smooth brush averages tops over"),
            Row::new("map_sculpt.stroke_idle_ms", "ms", Range::nonneg(),
                "map editor: quiet time with no step before a stroke's undo transaction closes"),
            Row::new("map_sculpt.brush_water_live", "bool", Range::fraction(),
                "map editor: brushes carry live water (true) or fade the brushed water first (false)"),
            Row::new("map_sculpt.fade_margin_cells", "cells", Range::nonneg(),
                "map editor: the ring round a faded footprint whose water is faded too"),
            Row::new("map_sculpt.carry_life", "bool", Range::fraction(),
                "map editor: column-shift brushes try to carry life with the ground before removing it"),
            Row::new("map_sculpt.undo_budget_mb", "MB", Range::at_least(1.0),
                "map editor: the undo history's memory budget; the oldest edits go past it"),
            Row::new("map_sculpt.undo_snapshot_cells", "count", Range::at_least(1.0),
                "map editor: changed cells at which an undo transaction becomes a compressed snapshot"),
            Row::new("map_sculpt.undo_chunk_cells", "count", Range::at_least(1.0),
                "map editor: cells an undo applies per loop pass; a longer undo is chunked"),
        ];
        Registry::new("map_sculpt", rows, vec![], vec![])
    })
}

#[cfg(test)]
#[path = "sculpt_tests.rs"]
mod tests;
