//! **RF-LIFE's derived planes** (`design/render-feed-plan-2026-11-01.md` §2.4, §4.4): what
//! the CPU's `Canopy`, `Glow` and emitter table built from the stamped stands, built on the
//! GPU from the instance table and the last expansion.
//!
//! - [`LifeFeed::record_canopy`] (`canopy_build.wgsl`): the canopy shade plane, the CPU
//!   plane's bytes in the columns touched by changed discs or sites; a column
//!   whose bytes moved marks its bricks dirty.
//! - [`LifeFeed::record_plant_bytes`]: every binned life cell's plant byte `b` (its canopy
//!   without its own stand's layers, a crown cell's pass chance) and its emissive glyph bit
//!   in `r`, after every expansion, canopy rebuild or colour change.
//! - [`LifeFeed::record_glow`] (`glow_build.wgsl`): the glow volume's RGBA8 bytes from the
//!   plant cells' eased emission and the host's [`LifeFeed::mark_emitters`].
//! - [`LifeFeed::record_emit_table`] (`life_expand.wgsl`'s `emit_*`): the emitter table
//!   `world.wgsl`'s `cellEntry` reads: every arriving and leaving cell's size and its crown
//!   neighbours' edge shares, with the host's [`LifeFeed::vine_fades`] entries.
//!
//! Each records into the caller's encoder after [`LifeFeed::record_expand`] (they read the
//! instance table and the cells it left). RF-SWITCH copies the plane and glow buffers into
//! their textures, and fills the glow's air counts from the terrain lane.

use anyhow::Result;
use bytemuck::{Pod, Zeroable};

use super::{
    BIT_ALIVE, BIT_LEAVING, ColourParams, Gpu, GpuInstance, LAYERS, LifeFeed,
    Staging, WG, bind, dispatch::job_slice, filled, grid, read_words, storage, uniform,
};
use crate::voxel::{CANOPY_STEPS, EMIT_PLANTS, EMIT_VINES, EmitCell, GLOW_CELL, emit_table};

/// The widest glow reach `glow_build.wgsl`'s window holds.
pub const MAX_GLOW_REACH: u32 = 11;
/// The largest emitter table: its size must stay under `world.wgsl`'s `EMIT_VINES` bit.
pub const MAX_EMIT_TABLE: u32 = 1 << 19;

/// Offset lists shared by every source and reach. Entry `d` ends the prefix of
/// cells at most `d` face steps from the source. Keep the inner shells too, since
/// a wall can force a detour back to a cell closer to the source.
fn glow_offsets() -> Vec<u32> {
    let r = MAX_GLOW_REACH as i32;
    let mut words = vec![0; r as usize + 1];
    for d in 0..=r {
        for z in -d..=d {
            let half = d - z.abs();
            for y in -half..=half {
                let x = half - y.abs();
                for dx in [-x, x] {
                    words.push(u32::from_le_bytes([(dx + r) as u8, (y + r) as u8, (z + r) as u8, d as u8]));
                    if x == 0 { break; }
                }
            }
        }
        words[d as usize] = words.len() as u32;
    }
    words
}

#[test]
fn glow_offsets_cover_each_face_walk_once_including_detours() {
    use std::collections::BTreeSet;
    let words = glow_offsets();
    let r = MAX_GLOW_REACH as i32;
    let mut walks = BTreeSet::from([[0i32; 3]]);
    for step in 0..=r {
        let mut seen = BTreeSet::new();
        for &word in &words[r as usize + 1..words[step as usize] as usize] {
            let [x, y, z, distance] = word.to_le_bytes();
            if i32::from(distance) % 2 == step % 2 {
                assert!(seen.insert([x, y, z].map(|a| i32::from(a) - r)));
            }
        }
        assert_eq!(seen, walks, "face steps {step}");
        let mut next = BTreeSet::new();
        for p in walks {
            for axis in 0..3 {
                for delta in [-1, 1] {
                    let mut q = p;
                    q[axis] += delta;
                    next.insert(q);
                }
            }
        }
        walks = next;
    }
}

/// `canopy_build.wgsl`'s `CanopyParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct CanopyParams {
    width: u32,
    depth: u32,
    wrap_z: u32,
    slots: u32,
    cols: u32,
    bw: u32,
    bh: u32,
    dirty_on: u32,
    cells: u32,
    clock: f32,
    fade: f32,
    column_jobs: u32,
}

/// `glow_build.wgsl`'s `GlowParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct GlowUniform {
    gw: u32,
    gh: u32,
    gd: u32,
    wrap_z: u32,
    reach: u32,
    marks: u32,
    n: u32,
    _pad0: u32,
    gain: f32,
    _pad: [u32; 3],
}

/// `life_expand.wgsl`'s `EmitParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct EmitParams {
    clock: f32,
    grow: f32,
    cap: u32,
    jobs: u32,
    extras: u32,
    edges: u32,
    _pad: [u32; 2],
}

/// **The glow's light** (`Glow::build`'s `gain` and `reach`, `[light] glow` and
/// `glow_reach`): one emitting voxel's light at its own glow cell, in units of full ambient
/// light, and the steps it spreads (at most [`MAX_GLOW_REACH`], and at most what the grid
/// holds without the window meeting itself round a wrapping axis).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlowParams {
    pub gain: f32,
    pub reach: u32,
}

/// [`LifeFeed::record_canopy`]'s plane: `buffer`'s first `words` u32 words are the CPU's
/// canopy plane bytes (`VoxelStaging::canopy`'s layout, for the `RGBA16Uint` texture);
/// what follows is the plant bytes' scratch.
#[derive(Clone, Debug)]
pub struct CanopyOut {
    pub buffer: wgpu::Buffer,
    pub words: u32,
    /// This call rebuilt it (else it is the last build's, as it was).
    pub rebuilt: bool,
    /// FEED-PACE: the changed columns this call recorded (0: no dispatch).
    pub jobs: u32,
    /// FEED-STEP (the meter): why it recorded columns: `stale` (rebuilt whole), `fading` (a
    /// leaving stand's shade eases on a moved clock), `owed` (a revision's deferred fades),
    /// `columns` (records moved); empty with no dispatch.
    pub why: &'static str,
}

/// [`LifeFeed::record_emit_table`]'s table: `cap` entries of `voxel::emit_table`'s four
/// words in `table`, and `view`, the shader's `view.w` (`cap`, with `EMIT_VINES` and
/// `EMIT_PLANTS` when entries carry them; 0: no table).
#[derive(Clone, Debug)]
pub struct EmitOut {
    pub table: wgpu::Buffer,
    pub cap: u32,
    pub view: u32,
}

/// Each glow cell's voxels inside the world and air voxels, `total | air << 16`, over the
/// glow grid of a `dims` world (`Glow::set_terrain`'s count), `solid` saying which voxels
/// are solid.
pub fn glow_terrain_counts(dims: (u32, u32, u32), solid: impl Fn(u32, u32, u32) -> bool) -> Vec<u32> {
    let g = glow_grid(dims);
    let mut out = vec![0u32; (g.0 * g.1 * g.2) as usize];
    for z in 0..dims.2 {
        for y in 0..dims.1 {
            for x in 0..dims.0 {
                let c = (((z / GLOW_CELL) * g.1 + y / GLOW_CELL) * g.0 + x / GLOW_CELL) as usize;
                out[c] += 1;
                if !solid(x, y, z) {
                    out[c] += 1 << 16;
                }
            }
        }
    }
    out
}

fn glow_grid(dims: (u32, u32, u32)) -> (u32, u32, u32) {
    (
        dims.0.div_ceil(GLOW_CELL),
        dims.1.div_ceil(GLOW_CELL),
        dims.2.div_ceil(GLOW_CELL),
    )
}

/// Whether a record's discs shade the canopy (alive; a leaving one eases out over its
/// leave, `canopy_build.wgsl`'s `leaveWeight`).

/// Whether a record's discs cast any shade.
fn has_discs(r: &GpuInstance) -> bool {
    r.discs.iter().any(|d| d[0] & 0xFFFF != 0 && d[0] >> 16 < 1024)
}

/// Each covered column and layer, including repeated hits across short wrapped axes.
fn disc_columns(r: &GpuInstance, dims: (u32,u32,u32), wrap: bool, mut visit: impl FnMut(u32,u32)) {
    if !r.alive() { return; }
    let (w,_,d) = dims;
    for (k,&[a,b]) in r.discs.iter().enumerate() {
        if a & 65535 == 0 || a >> 16 >= 1024 { continue; }
        let reach = (b & 4095) as i32;
        let r2 = (b >> 12) as i32;
        for dz in -reach..=reach {
            let z = (r.site >> 16) as i32 + dz;
            if !wrap && !(0..d as i32).contains(&z) { continue; }
            for dx in -reach..=reach {
                if dx*dx + dz*dz > r2 { continue; }
                let x = ((r.site & 65535) as i32 + dx).rem_euclid(w as i32) as u32;
                visit(x + w*z.rem_euclid(d as i32) as u32, r.slot*4 + k as u32);
            }
        }
    }
}

/// APP-STALL-2: **each column's disc layers**, dense by column in chunks behind `Arc`s (as
/// `PlantRanges`' entries): a revision's back copy shares every chunk and copies one (its
/// column lists' counts, not the lists) only when it writes there. A hash map of 260k
/// columns cost 5 ms to copy at each dense revision's freeze and a lookup per column per
/// canopy job.
#[derive(Clone, Default)]
struct ColumnLayers {
    chunks: Vec<std::sync::Arc<Vec<Option<std::sync::Arc<Vec<u32>>>>>>,
}

const LAYER_CHUNK: usize = 1024;

impl ColumnLayers {
    fn get(&self, col: u32) -> Option<&[u32]> {
        let c = col as usize;
        self.chunks.get(c / LAYER_CHUNK)?[c % LAYER_CHUNK].as_deref().map(Vec::as_slice)
    }

    /// Edit column `col`'s list (made empty when it has none); a list left empty is removed.
    fn edit(&mut self, col: u32, f: impl FnOnce(&mut Vec<u32>)) {
        let c = col as usize;
        if self.chunks.len() <= c / LAYER_CHUNK {
            self.chunks.resize_with(c / LAYER_CHUNK + 1, || std::sync::Arc::new(vec![None; LAYER_CHUNK]));
        }
        let entry = &mut std::sync::Arc::make_mut(&mut self.chunks[c / LAYER_CHUNK])[c % LAYER_CHUNK];
        let list = std::sync::Arc::make_mut(entry.get_or_insert_with(Default::default));
        f(list);
        if list.is_empty() {
            *entry = None;
        }
    }

    /// Every column with a list, ascending.
    fn columns(&self) -> impl Iterator<Item = u32> + '_ {
        self.chunks.iter().enumerate().flat_map(|(k, chunk)| {
            chunk.iter().enumerate().filter(|(_, e)| e.is_some()).map(move |(i, _)| (k * LAYER_CHUNK + i) as u32)
        })
    }
}

/// APP-STALL-2: **a set of columns** as a bit per column and the list of those set: an
/// insert is a bit test (a B-tree set insert per disc column of every fading stand cost the
/// presenter 15 ms a frame in a flood), and [`Self::take`] hands them over ascending, as the
/// B-tree set did.
#[derive(Clone, Default)]
struct ColumnSet {
    bits: Vec<u64>,
    list: Vec<u32>,
}

impl ColumnSet {
    fn insert(&mut self, col: u32) {
        let (w, b) = (col as usize / 64, 1u64 << (col % 64));
        if self.bits.len() <= w {
            self.bits.resize(w + 1, 0);
        }
        if self.bits[w] & b == 0 {
            self.bits[w] |= b;
            self.list.push(col);
        }
    }

    fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The columns, ascending; the set is left empty.
    fn take(&mut self) -> Vec<u32> {
        let mut list = std::mem::take(&mut self.list);
        for &c in &list {
            self.bits[c as usize / 64] = 0;
        }
        list.sort_unstable();
        list
    }

    /// A fading frame needs the sorted union. The changed columns already have a
    /// bitset, as do the held and owed columns; enumerate their union just once.
    fn take_union(&mut self, held: &[u64], owed: &[u64]) -> Vec<u32> {
        let mut columns = Vec::new();
        let words = self.bits.len().max(held.len()).max(owed.len());
        for word in 0..words {
            let mut bits = self.bits.get(word).copied().unwrap_or(0)
                | held.get(word).copied().unwrap_or(0) | owed.get(word).copied().unwrap_or(0);
            while bits != 0 {
                columns.push(word as u32 * 64 + bits.trailing_zeros());
                bits &= bits - 1;
            }
        }
        self.list.clear();
        self.bits.fill(0);
        columns
    }
}

/// APP-STALL-2: **the columns under fading shade**, kept as stands change. While a
/// leaving stand's shade eases out (`LifeTiming::fade_s` from its `t0`), the canopy resolves
/// its disc columns every frame on the frame clock. Gathering them from every changing stand
/// each frame cost 4.4 ms a frame in a flood (15k changing). Here a leaving stand with discs
/// is counted into its columns once (`counted`), taken out just before its record changes
/// ([`LifeFeed::fade_touch`] from `set_slot`) or once its fade is over at a build
/// (`by_end`), and the canopy resolves the columns held (`held`) with the changed ones,
/// ascending, as the whole gather gave them.
#[derive(Clone, Default)]
pub(super) struct FadeIndex {
    /// Each counted slot and the frame clock its fade ends at (`t0 + fade`).
    counted: std::collections::HashMap<u32, f32>,
    /// The counted slots by when their fade ends.
    by_end: std::collections::BTreeSet<(u32, u32)>,
    columns: super::emit_index::Counts,
    /// A bit per column held by a counted slot.
    held: Vec<u64>,
    held_columns: usize,
    /// Slots not counted since they changed.
    dirty: std::collections::BTreeSet<u32>,
    /// Everything is counted again (made, or a new fade length).
    whole: bool,
    /// A dense revision's back copy: its batches leave the fading columns to the front,
    /// which resolves them every frame anyway, and owe them at its publish (`owed`).
    deferred: bool,
    /// The columns the first build after a publish resolves besides the held ones: those
    /// held when the revision froze, and those of stands whose shorter fade began and ended
    /// while it staged. Their shade in the back's plane is the fork's until then.
    owed: Option<Vec<u64>>,
}

/// Emit maximal contiguous runs in the flat crown-count plane. Columns are sorted
/// brick IDs. A partial brick at the right or bottom stops at the plane boundary.
fn crown_clear_ranges(width: u32, depth: u32, columns: &[u32], mut clear: impl FnMut(u64, u64)) {
    let bw = width.div_ceil(8);
    if columns.len() as u64 == u64::from(bw) * u64::from(depth.div_ceil(8)) {
        clear(0, u64::from(width) * u64::from(depth));
        return;
    }
    let mut pending = 0..0;
    for band in columns.chunk_by(|a, b| a / bw == b / bw) {
        let z = band[0] / bw * 8;
        for row in z..(z + 8).min(depth) {
            let base = u64::from(row) * u64::from(width);
            for run in band.chunk_by(|a, b| *b == *a + 1) {
                let start = base + u64::from(run[0] % bw * 8);
                let end = base + u64::from(((run[run.len() - 1] % bw + 1) * 8).min(width));
                if pending.end != start {
                    if !pending.is_empty() { clear(pending.start, pending.end - pending.start); }
                    pending.start = start;
                }
                pending.end = end;
            }
        }
    }
    if !pending.is_empty() { clear(pending.start, pending.end - pending.start); }
}

#[cfg(test)]
mod crown_clear_tests {
    use super::{ColumnSet, crown_clear_ranges};

    #[test]
    fn held_owed_and_changed_columns_are_resolved_once_in_order() {
        let mut changes = ColumnSet::default();
        changes.insert(2);
        changes.insert(129);
        assert_eq!(changes.take_union(&[5, 0, 2], &[4, 8]), [0, 2, 67, 129]);
        changes.insert(2);
        assert_eq!(changes.take_union(&[], &[]), [2]);
    }

    #[test]
    fn clear_runs_preserve_clean_counts_and_join_across_rows() {
        // Two full brick rows, then just the partial right edge of the bottom row.
        let mut runs = Vec::new();
        crown_clear_ranges(19, 18, &[0,1,2,3,4,5,8], |at,n| runs.push((at,n)));
        assert_eq!(runs, [(0, 19 * 16), (19 * 16 + 16, 3), (19 * 17 + 16, 3)]);
        runs.clear();
        crown_clear_ranges(19, 18, &[0,1,2,3,4,5,6,7,8], |at,n| runs.push((at,n)));
        assert_eq!(runs, [(0, 19 * 18)]);
    }
}

#[cfg(test)]
#[path = "render_core/presenter_cpu_clears_independent.rs"]
mod presenter_cpu_clears;

/// A frame clock as a key that sorts as the clock does (`f32::total_cmp`).
fn clock_key(t: f32) -> u32 {
    let b = t.to_bits();
    if b >> 31 != 0 { !b } else { b | 1 << 31 }
}

impl FadeIndex {
    fn new() -> FadeIndex {
        FadeIndex { whole: true, ..FadeIndex::default() }
    }

    fn hold(&mut self, col: u32) {
        if self.columns.add(col) {
            self.held_columns += 1;
            let w = col as usize / 64;
            if self.held.len() <= w { self.held.resize(w + 1, 0); }
            self.held[w] |= 1 << (col % 64);
        }
    }

    fn release(&mut self, col: u32) {
        if self.columns.remove(col) {
            self.held_columns -= 1;
            self.held[col as usize / 64] &= !(1 << (col % 64));
        }
    }
}

#[derive(Clone)]
struct Pipes {
    canopy_resolve: wgpu::ComputePipeline,
    canopy_crowns: wgpu::ComputePipeline,
    canopy_bytes: wgpu::ComputePipeline,
    emissive: wgpu::ComputePipeline,
    glow_sources: wgpu::ComputePipeline,
    glow_marks: wgpu::ComputePipeline,
    glow_args: wgpu::ComputePipeline,
    glow_spread: wgpu::ComputePipeline,
    glow_write: wgpu::ComputePipeline,
    emit_plants: wgpu::ComputePipeline,
    emit_edges: wgpu::ComputePipeline,
    emit_extras: wgpu::ComputePipeline,
    emit_finish: wgpu::ComputePipeline,
    glow_terrain: wgpu::ComputePipeline,
}

/// `glow_terrain.wgsl`'s `Params`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct GlowTerrainParams {
    w: u32,
    h: u32,
    d: u32,
    gw: u32,
    gh: u32,
    gd: u32,
    cell: u32,
    _pad: u32,
    solid: [u32; 8],
}

/// `canopy_build.wgsl`'s `CrownMask`: the terrain lane's height and width and its solid
/// codes, `on` when a lane is bound.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct CrownMask {
    on: u32,
    w: u32,
    h: u32,
    _pad: u32,
    solid: [u32; 8],
}

/// The planes' state, inside [`LifeFeed`].
#[derive(Clone)]
pub(super) struct Planes {
    dims: (u32, u32, u32),
    /// The plant bytes need recomputing (an expansion, a canopy rebuild, a colour change).
    pub(super) bytes_stale: bool,
    canopy_stale: bool,
    copy_canopy: bool,
    /// The frame clock of the last canopy build (`f32::NEG_INFINITY`: none yet).
    canopy_clock: f32,
    /// APP-STALL: each column's list behind its own `Arc` (as `PlantRanges`' entries): a
    /// revision's back copy shares them and copies only the columns it changes.
    layers: ColumnLayers,
    changed_columns: ColumnSet,
    fade: FadeIndex,
    canopy_params: wgpu::Buffer,
    canopy: wgpu::Buffer,
    no_dirty: wgpu::Buffer,
    glow: GlowParams,
    glow_grid: (u32, u32, u32),
    glow_uniform: wgpu::Buffer,
    glow_colour: wgpu::Buffer,
    glow_work: wgpu::Buffer,
    glow_offsets: Option<wgpu::Buffer>,
    glow_terrain: wgpu::Buffer,
    terrain_pending: Option<Vec<u32>>,
    /// RF-SWITCH: the terrain lane and its solid codes, from the last
    /// [`LifeFeed::record_glow_terrain`]: crown counts skip cells inside solid terrain.
    lane: Option<(wgpu::Buffer, [u32; 8])>,
    crown_mask: wgpu::Buffer,
    glow_out: wgpu::Buffer,
    glow_occupancy: wgpu::TextureView,
    glow_args: wgpu::Buffer,
    marks: Vec<[u32; 4]>,
    extras: Vec<[u32; 4]>,
    extras_vines: bool,
    emit_params: wgpu::Buffer,
    table: wgpu::Buffer,
    side: wgpu::Buffer,
    pipes: Pipes,
}

impl Planes {
    pub(super) fn fork_canopy(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
        super::revision::private_buffer(gpu, encoder, &mut self.canopy, "plant staging canopy");
    }

    pub(super) fn clock(&self) -> f32 {
        if self.canopy_clock.is_finite() { self.canopy_clock } else { 0.0 }
    }

    pub(super) fn publish(&mut self, front: &mut Self) {
        self.copy_canopy = true;
        self.glow_occupancy = front.glow_occupancy.clone();
        self.glow = front.glow;
        self.marks = std::mem::take(&mut front.marks);
        self.extras = std::mem::take(&mut front.extras);
        self.extras_vines = front.extras_vines;
        self.terrain_pending = front.terrain_pending.take();
        self.lane.clone_from(&front.lane);
        // APP-STALL-2: the new front resolves the fading columns again, with those owed.
        self.fade.deferred = false;
    }

    pub(super) fn new(gpu: &Gpu, dims: (u32, u32, u32)) -> Planes {
        let cols = dims.0 * dims.2;
        let g = glow_grid(dims);
        let n = g.0 * g.1 * g.2;
        let module = |label: &str, source: &str| {
            gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(source.to_owned().into()),
            })
        };
        let canopy = module("canopy build", &super::plant_shader::canopy());
        let glow = module("glow build", include_str!("../../shaders/glow_build.wgsl"));
        let colour = module("life colour", &super::plant_shader::colour());
        let expand = module("life expand", super::EXPAND_WGSL);
        let terrain = module("glow terrain", include_str!("../../shaders/glow_terrain.wgsl"));
        let make = |module: &wgpu::ShaderModule, entry: &str| {
            crate::pipeline_cache::compute_pipeline(
                &gpu.device,
                &wgpu::ComputePipelineDescriptor {
                    label: Some(entry),
                    layout: None,
                    module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    cache: gpu.disk_pipeline_cache(),
                },
            )
        };
        let none = wgpu::BufferUsages::empty();
        Planes {
            dims,
            bytes_stale: true,
            canopy_stale: true,
            copy_canopy: false,
            canopy_clock: f32::NEG_INFINITY,
            layers: Default::default(),
            changed_columns: Default::default(),
            fade: FadeIndex::new(),
            canopy_params: uniform(gpu, "canopy params", std::mem::size_of::<CanopyParams>() as u64),
            canopy: storage(gpu, "canopy plane", u64::from(9 * cols).max(1) * 4, none),
            no_dirty: storage(gpu, "canopy no dirty bits", 4, none),
            glow: GlowParams { gain: 0.0, reach: 0 },
            glow_grid: g,
            glow_uniform: uniform(gpu, "glow params", std::mem::size_of::<GlowUniform>() as u64),
            glow_colour: uniform(gpu, "glow colour params", std::mem::size_of::<ColourParams>() as u64),
            glow_offsets: None,
            glow_work: storage(gpu, "glow work", u64::from(8 * n + 1) * 4, none),
            glow_terrain: storage(gpu, "glow terrain", u64::from(n.max(1)) * 4, wgpu::BufferUsages::COPY_DST),
            terrain_pending: None,
            lane: None,
            crown_mask: uniform(gpu, "crown mask", std::mem::size_of::<CrownMask>() as u64),
            glow_occupancy: gpu.texture("empty glow occupancy", wgpu::Extent3d::default(),
                wgpu::TextureDimension::D2, wgpu::TextureFormat::Rg32Uint,
                wgpu::TextureUsages::TEXTURE_BINDING).create_view(&Default::default()),
            glow_out: storage(gpu, "glow volume", u64::from(n.max(1)) * 4, none),
            glow_args: storage(gpu, "glow dispatch", 16, wgpu::BufferUsages::INDIRECT),
            marks: Vec::new(),
            extras: Vec::new(),
            extras_vines: false,
            emit_params: uniform(gpu, "emit params", std::mem::size_of::<EmitParams>() as u64),
            table: storage(gpu, "emit table", 16, none),
            side: storage(gpu, "emit table scratch", 16, none),
            pipes: Pipes {
                canopy_resolve: make(&canopy, "local_canopy"),
                canopy_crowns: make(&canopy, "canopy_crowns"),
                canopy_bytes: make(&canopy, "canopy_bytes"),
                emissive: make(&colour, "emissive"),
                glow_sources: make(&colour, "glow_sources"),
                glow_marks: make(&glow, "glow_marks"),
                glow_args: make(&glow, "glow_args"),
                glow_spread: make(&glow, "glow_spread"),
                glow_write: make(&glow, "glow_write"),
                emit_plants: make(&expand, "emit_plants"),
                emit_edges: make(&expand, "emit_edges"),
                emit_extras: make(&expand, "emit_extras"),
                emit_finish: make(&expand, "emit_finish"),
                glow_terrain: make(&terrain, "glow_terrain"),
            },
        }
    }

    /// A slot's record went from `old` to `new`: the canopy is stale when its discs moved.
    pub(super) fn record_moved(&mut self, old: &GpuInstance, new: &GpuInstance, wrap: bool) {
        if (old.alive(),old.site,old.discs) != (new.alive(),new.site,new.discs) {
            disc_columns(old,self.dims,wrap,|col,layer| {
                if self.layers.get(col).is_some() {
                    self.layers.edit(col, |v| v.retain(|&s| s != layer));
                }
                self.changed_columns.insert(col);
            });
            disc_columns(new,self.dims,wrap,|col,layer| {
                self.layers.edit(col, |v| v.push(layer));
                self.changed_columns.insert(col);
            });
        } else if (old.bits ^ new.bits) & BIT_LEAVING != 0 || (new.bits & BIT_LEAVING != 0 && old.t0 != new.t0) {
            disc_columns(new,self.dims,wrap,|col,_| { self.changed_columns.insert(col); });
        }
    }

    fn canopy_out(&self) -> CanopyOut {
        CanopyOut {
            buffer: self.canopy.clone(),
            words: 4 * self.dims.0 * self.dims.2,
            rebuilt: false,
            jobs: 0,
            why: "",
        }
    }
}

fn pass<'e>(encoder: &'e mut wgpu::CommandEncoder, label: &str) -> wgpu::ComputePass<'e> {
    encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some(label),
        timestamp_writes: None,
    })
}

/// One invocation per item of `n`, as `index()` in the shaders reads it.
fn per_item(pass: &mut wgpu::ComputePass<'_>, n: u32) {
    let (x, y) = grid(n, WG);
    pass.dispatch_workgroups(x, y, 1);
}

impl LifeFeed {
    /// `Glow::build`'s gain and reach (0 reach: only a source's own cell lights).
    pub fn set_glow(&mut self, glow: GlowParams) {
        self.planes.glow = glow;
    }

    /// Each glow cell's air (`glow_terrain_counts`'s words), until RF-SWITCH counts them from
    /// the terrain lane.
    pub fn set_glow_terrain(&mut self, counts: &[u32]) {
        self.planes.terrain_pending = Some(counts.to_vec());
    }

    /// The canopy and the plant bytes are made again at their next record (a new renderer
    /// took the planes: its canopy plane holds nothing yet).
    pub fn rebuild_planes(&mut self) {
        if let Some(stage) = &mut self.stage { stage.back.rebuild_planes(); }
        self.planes.canopy_stale = true;
        self.planes.bytes_stale = true;
    }

    pub fn set_glow_occupancy(&mut self, view: &wgpu::TextureView) {
        self.planes.glow_occupancy = view.clone();
    }

    /// **The glow's air from RF-WORLD's terrain lane** (RF-SWITCH 3; `set_glow_terrain`'s
    /// counts, counted on the GPU). The buffer starts with the material codes in
    /// texture order, four per u32, low byte first. `solid` has one bit per solid code. Record
    /// after the lane changed and before [`LifeFeed::record_glow`].
    pub fn record_glow_terrain(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, terrain: &wgpu::Buffer, solid: [u32; 8]) -> Result<()> {
        let (w, h, d) = self.dims;
        let g = self.planes.glow_grid;
        let params = GlowTerrainParams { w, h, d, gw: g.0, gh: g.1, gd: g.2, cell: GLOW_CELL, _pad: 0, solid };
        let buf = filled(gpu, "glow terrain params", bytemuck::bytes_of(&params), wgpu::BufferUsages::UNIFORM)?;
        self.planes.terrain_pending = None;
        // The crown counts follow the lane too.
        if let Some(stage) = &mut self.stage {
            stage.back.planes.lane = Some((terrain.clone(), solid));
            stage.back.planes.bytes_stale = true;
        }
        self.planes.lane = Some((terrain.clone(), solid));
        self.planes.bytes_stale = true;
        let pl = &self.planes;
        let group = bind(gpu, &pl.pipes.glow_terrain, "glow terrain", &[(0, &buf), (1, terrain), (2, &pl.glow_terrain)]);
        let mut cp = pass(encoder, "glow terrain");
        cp.set_pipeline(&pl.pipes.glow_terrain);
        cp.set_bind_group(0, &group, &[]);
        per_item(&mut cp, g.0 * g.1 * g.2);
        Ok(())
    }

    /// **The host's glow sources** (the plan's `mark_emitters`): every emitter the instances
    /// do not carry (animals, figures, vines, marks), each a voxel and its emissive colour
    /// in linear light, already at its own brightness. Kept until replaced.
    pub fn mark_emitters(&mut self, emitters: &[([u32; 3], [f32; 3])]) {
        self.planes.marks.clear();
        self.planes.marks.extend(emitters.iter().map(|&([x, y, z], rgb)| {
            [
                (x & 4095) | (y & 1023) << 12 | (z & 1023) << 22,
                rgb[0].to_bits(),
                rgb[1].to_bits(),
                rgb[2].to_bits(),
            ]
        }));
    }

    /// **The host's emitter table entries** (the plan's `vine_fades`): vine cells part way
    /// through a tile swap and eased mark emitters, one per cell, as `voxel::EmitCell`s.
    /// Kept until replaced.
    pub fn vine_fades(&mut self, cells: &[EmitCell]) {
        let pl = &mut self.planes;
        emit_table(cells, &mut pl.extras);
        pl.extras.retain(|e| e[0] != 0);
        pl.extras_vines = pl.extras.iter().any(|e| e[3] & 0xFF_0000 != 0);
    }

    /// **The canopy plane** (`canopy_build.wgsl`) at frame-clock `clock`, updated where
    /// a live instance's discs or site moved since the last build, or while a leaving
    /// instance's shade eases out (its discs weighted by what is left of its leave, so the
    /// shade under a dying tree fades over `LifeTiming::fade_s` and is gone at its end);
    /// else the last one is returned as it is. A column whose bytes moved ORs its bricks into
    /// `dirty` (RF-WORLD's bits, `None`: not marked).
    /// APP-STALL-2: **before slot `slot`'s record changes**: its fading shade, when counted,
    /// is taken out of the held columns, and it is counted again at the next canopy.
    pub(super) fn fade_touch(&mut self, slot: u32) {
        let fx = &mut self.planes.fade;
        if fx.whole || !fx.dirty.insert(slot) {
            return;
        }
        if let Some(end) = fx.counted.remove(&slot) {
            fx.by_end.remove(&(clock_key(end), slot));
            let r = self.records.get(slot as usize).copied().unwrap_or_default();
            disc_columns(&r, self.dims, self.wrap_z, |c, _| fx.release(c));
        }
    }

    /// Debug builds: the held columns equal the whole gather from every changing stand (what
    /// the canopy did each frame before APP-STALL-2).
    #[cfg(debug_assertions)]
    fn fade_check_whole(&self, built: f32, fade: f32) {
        let mut whole = ColumnSet::default();
        for (&slot, &t0) in &self.changing {
            let r = self.records.get(slot as usize).copied().unwrap_or_default();
            if r.bits & BIT_LEAVING != 0 && has_discs(&r) && t0 + fade >= built {
                disc_columns(&r, self.dims, self.wrap_z, |c, _| whole.insert(c));
            }
        }
        let whole = whole.take();
        let mut held = Vec::new();
        for (w, &bits) in self.planes.fade.held.iter().enumerate() {
            for i in 0..64 {
                if bits >> i & 1 != 0 { held.push(w as u32 * 64 + i); }
            }
        }
        assert!(held == whole, "the held fading columns differ from the whole gather");
    }

    /// The columns the fading index holds, ascending (tests).
    #[cfg(test)]
    pub(super) fn fade_held_columns(&self) -> Vec<u32> {
        let mut held = Vec::new();
        for (w, &bits) in self.planes.fade.held.iter().enumerate() {
            for i in 0..64 {
                if bits >> i & 1 != 0 { held.push(w as u32 * 64 + i); }
            }
        }
        held
    }

    /// Everything counted again at the next canopy (the fade's length changed).
    pub(super) fn fade_recount(&mut self) {
        self.planes.fade.whole = true;
    }

    /// APP-STALL-2: **a dense revision's back copy** leaves its fading columns to the front
    /// until it publishes: the front resolves them every frame on the frame clock, and the
    /// back's batches doing the same was a second whole fading canopy each frame while the
    /// revision staged (11-17 ms a frame in a flood). The columns held now are owed to the
    /// first build after the publish, which resolves them with the frame's clock.
    pub(super) fn fade_defer(&mut self) {
        let fx = &mut self.planes.fade;
        fx.deferred = true;
        let mut owed = fx.owed.take().unwrap_or_default();
        if owed.len() < fx.held.len() { owed.resize(fx.held.len(), 0); }
        for (o, h) in owed.iter_mut().zip(&fx.held) { *o |= h; }
        fx.owed = Some(owed);
    }

    /// The fading index brought up to a build after `built` (the last build's clock): the
    /// changed slots counted, and every counted slot whose fade ended before `built` taken
    /// out (the whole gather took a leaving stand while `t0 + fade >= built`).
    fn fade_settle(&mut self, built: f32) {
        let fade = self.timing.fade_s.max(0.0);
        let slots: Vec<u32> = if std::mem::take(&mut self.planes.fade.whole) {
            self.planes.fade = FadeIndex { whole: false, ..FadeIndex::default() };
            let mut all: Vec<u32> = self.changing.keys().copied().collect();
            all.sort_unstable();
            all
        } else {
            std::mem::take(&mut self.planes.fade.dirty).into_iter().collect()
        };
        for slot in slots {
            let Some(&t0) = self.changing.get(&slot) else { continue };
            let r = self.records.get(slot as usize).copied().unwrap_or_default();
            if r.bits & BIT_LEAVING == 0 || !has_discs(&r) {
                continue;
            }
            let fx = &mut self.planes.fade;
            if t0 + fade < built {
                // A fade that began and ended while a revision staged: owed once.
                if let Some(owed) = fx.owed.as_mut() {
                    disc_columns(&r, self.dims, self.wrap_z, |c, _| {
                        let w = c as usize / 64;
                        if owed.len() <= w { owed.resize(w + 1, 0); }
                        owed[w] |= 1 << (c % 64);
                    });
                }
                continue;
            }
            fx.counted.insert(slot, t0 + fade);
            fx.by_end.insert((clock_key(t0 + fade), slot));
            disc_columns(&r, self.dims, self.wrap_z, |c, _| fx.hold(c));
        }
        let fx = &mut self.planes.fade;
        while let Some(&(key, slot)) = fx.by_end.first() {
            if key >= clock_key(built) {
                break;
            }
            fx.by_end.pop_first();
            fx.counted.remove(&slot);
            let r = self.records.get(slot as usize).copied().unwrap_or_default();
            disc_columns(&r, self.dims, self.wrap_z, |c, _| fx.release(c));
        }
    }

    pub fn record_canopy(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        clock: f32,
        dirty: Option<&wgpu::Buffer>,
    ) -> Result<CanopyOut> {
        let _p = super::plant_meter::part("canopy_cpu");
        let fade = self.timing.fade_s.max(0.0);
        let built = self.planes.canopy_clock;
        // APP-STALL-2: the fading columns are kept as stands change (`FadeIndex`); a staging
        // back copy leaves them to the front (`fade_defer`), and owes them at its publish.
        let deferred = self.planes.fade.deferred;
        let fx = &self.planes.fade;
        if !deferred && (clock != built || fx.owed.is_some()) &&
            (fx.whole || !fx.dirty.is_empty() || fx.by_end.first().is_some_and(|&(end, _)| end < clock_key(built))) {
            let _f = super::plant_meter::part("canopy_fading");
            self.fade_settle(built);
        }
        let fading = clock != built && !deferred && {
            #[cfg(debug_assertions)]
            self.fade_check_whole(built, fade);
            self.planes.fade.held_columns != 0
        };
        let owed = if deferred { None } else { self.planes.fade.owed.take() };
        let pl = &mut self.planes;
        if !pl.canopy_stale && pl.changed_columns.is_empty() && !fading && owed.is_none() {
            return Ok(CanopyOut { rebuilt: std::mem::take(&mut pl.copy_canopy), ..pl.canopy_out() });
        }
        let why = if pl.canopy_stale { "stale" } else if fading { "fading" } else if owed.is_some() { "owed" } else { "columns" };
        pl.copy_canopy = false;
        if pl.canopy_stale {
            for col in pl.layers.columns() { pl.changed_columns.insert(col); }
        }
        pl.canopy_stale = false;
        pl.canopy_clock = clock;
        let cols = self.dims.0 * self.dims.2;
        let (bw,bh,_) = self.brick_grid;
        let slots = self.slots;
        let _j = super::plant_meter::part("canopy_jobs");
        let mut jobs = Vec::new();
        let mut layers = Vec::new();
        // Each job's brick column (x and z in bricks), gathered once each.
        let mut brick_columns = Vec::new();
        let changed = if fading || owed.is_some() {
            let held = if fading { pl.fade.held.as_slice() } else { &[] };
            pl.changed_columns.take_union(held, owed.as_deref().unwrap_or_default())
        } else {
            pl.changed_columns.take()
        };
        for col in changed {
            let begin = layers.len() as u32;
            if let Some(refs) = pl.layers.get(col) { layers.extend_from_slice(refs); }
            jobs.push([col,begin,layers.len() as u32,0]);
            let at = ((col % self.dims.0) / 8, (col / self.dims.0) / 8);
            if brick_columns.last() != Some(&at) { brick_columns.push(at); }
        }
        brick_columns.sort_unstable();
        brick_columns.dedup();
        for &(bx, bz) in &brick_columns {
            self.byte_pages.insert(bx + bw*bh*bz);
        }
        self.update.dirty_columns.extend(brick_columns.iter().map(|&(bx, bz)| bx + bw * bz));
        self.update.dirty_columns.sort_unstable();
        self.update.dirty_columns.dedup();
        drop(_j);
        let _j = super::plant_meter::part("canopy_upload");
        if jobs.is_empty() { return Ok(CanopyOut { rebuilt: true, ..pl.canopy_out() }); }
        if layers.is_empty() { layers.push(0); }
        let mut staging = Staging::default();
        let params = CanopyParams {
            width: self.dims.0,
            depth: self.dims.2,
            wrap_z: u32::from(self.wrap_z),
            slots,
            cols,
            bw,
            bh,
            dirty_on: u32::from(dirty.is_some()),
            cells: self.cell_cap.min(u64::from(u32::MAX)) as u32,
            clock,
            fade,
            column_jobs: jobs.len() as u32,
        };
        staging.put(bytemuck::bytes_of(&params), &pl.canopy_params);
        let layer_buf = self.job_buffers.stage(gpu, &mut staging, "canopy disc layers", bytemuck::cast_slice(&layers));
        let bytes = bytemuck::cast_slice(&jobs);
        let columns = self.job_buffers.stage(gpu, &mut staging, "canopy changed columns", bytes);
        staging.record(gpu, encoder)?;
        let pipe = &pl.pipes.canopy_resolve;
        let group = self.pass_groups.bind(gpu, pipe, "local canopy", &[(0,&pl.canopy_params),(1,&self.instances),
            (4,&pl.canopy),(5,dirty.unwrap_or(&pl.no_dirty)),(27,&columns),(28,&layer_buf)]);
        let mut cp = pass(encoder,"canopy changed columns");
        cp.set_pipeline(pipe);
        cp.set_bind_group(0,&group,&[]);
        per_item(&mut cp,jobs.len() as u32);
        drop(cp);
        Ok(CanopyOut { rebuilt: true, jobs: jobs.len() as u32, why, ..pl.canopy_out() })
    }

    /// FEED-STEP: **[`Self::record_canopy`] at `clock` would record nothing and change
    /// nothing** (no dispatch, no copy, no fade index work): nothing stale, no changed column,
    /// no deferred fade owed, no copy owed, and the clock is the last build's or no fading
    /// column is held. A caller that skips the call when this holds leaves the canopy as the
    /// call would have.
    pub fn canopy_idle(&self, clock: f32) -> bool {
        let pl = &self.planes;
        let fx = &pl.fade;
        let built = pl.canopy_clock;
        let deferred = fx.deferred;
        let settles = !deferred && (clock != built || fx.owed.is_some())
            && (fx.whole || !fx.dirty.is_empty() || fx.by_end.first().is_some_and(|&(end, _)| end < clock_key(built)));
        let fading = clock != built && !deferred && fx.held_columns != 0;
        let owed = !deferred && fx.owed.is_some();
        !settles && !fading && !owed && !pl.canopy_stale && pl.changed_columns.is_empty() && !pl.copy_canopy
    }

    /// FEED-STEP: [`Self::record_plant_bytes`] would record nothing (nothing stale, no dirty
    /// byte page, or no slot).
    pub fn bytes_idle(&self) -> bool {
        (!self.planes.bytes_stale && self.byte_pages.is_empty()) || self.slots == 0
    }

    /// **The plant bytes** (`Canopy::plant_byte`, §2.4) and the **emissive bits**: every
    /// binned life cell's `b` and its emissive glyph bit, after an expansion, a canopy
    /// rebuild or a colour change (else nothing). Record after both. First, RF-OUTLINE: every
    /// crown cell's edges over the claimed world (`life_expand.wgsl`'s `crown_edges`), the
    /// terrain lane's solid voxels holding no neighbour. Whether it recorded any work.
    pub fn record_plant_bytes(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) -> Result<bool> {
        if (!self.planes.bytes_stale && self.byte_pages.is_empty()) || self.slots == 0 {
            return Ok(false);
        }
        let _p = super::plant_meter::part("bytes_cpu");
        let (bw,bh,_) = self.brick_grid;
        let dirty = std::mem::take(&mut self.byte_pages);
        let whole = std::mem::take(&mut self.planes.bytes_stale);
        let cols = u64::from(self.dims.0 * self.dims.2);
        let column = |b: u32| b % bw + bw * (b / (bw*bh));
        // APP-STALL-2: the columns as a sorted list, and every resident page of them in
        // column then height order without a lookup per height (a whole pass, after the
        // terrain lane moves, made a set of every page and looked up 32 heights of every
        // column: 7 ms in a flood).
        let mut columns: Vec<u32> = dirty.iter().map(|&b| column(b)).collect();
        if whole {
            columns.extend(self.ranges.pages.keys().map(|&b| column(b)));
        }
        columns.sort_unstable();
        columns.dedup();
        // The sparse path already visits pages in column then height order.
        // Read the compact workgroup counts without searching the page tree.
        let mut jobs = Vec::new();
        let mut pages = Vec::new();
        let mut add = |b| {
            let groups = self.ranges.page_groups(b);
            if groups != 0 {
                pages.push(b);
                for k in 0..groups { jobs.push([b, k * 64]); }
            }
        };
        if whole {
            let mut resident: Vec<_> = self.ranges.pages.keys().map(|&b| (column(b), b)).collect();
            resident.sort_unstable();
            for (_, b) in resident { add(b); }
        } else {
            for &col in &columns {
                for y in 0..bh {
                    add(col % bw + bw * (y + bh * (col / bw)));
                }
            }
        }
        if columns.is_empty() { return Ok(false); }
        self.update.dirty_pages.extend(&pages);
        self.update.dirty_pages.sort_unstable();
        self.update.dirty_pages.dedup();
        drop(_p);
        let _p = super::plant_meter::part("bytes_upload");
        let colour = self.colour_params(0.0, 0.0, &[]);
        let pl = &self.planes;
        let mut staging = Staging::default();
        let params = CanopyParams {
            width: self.dims.0,
            depth: self.dims.2,
            wrap_z: u32::from(self.wrap_z),
            slots: self.slots,
            cols: cols as u32,
            bw: self.brick_grid.0,
            bh: self.brick_grid.1,
            dirty_on: 0,
            cells: self.cell_cap.min(u64::from(u32::MAX)) as u32,
            // The plane's own: the bytes divide by the shade the plane counted.
            clock: pl.canopy_clock,
            fade: self.timing.fade_s.max(0.0),
            column_jobs: 0,
        };
        staging.put(bytemuck::bytes_of(&params), &pl.canopy_params);
        staging.put(bytemuck::bytes_of(&colour), &pl.glow_colour);
        let mask = match &pl.lane {
            Some((_, solid)) => CrownMask { on: 1, w: self.dims.0, h: self.dims.1, _pad: 0, solid: *solid },
            None => CrownMask::default(),
        };
        staging.put(bytemuck::bytes_of(&mask), &pl.crown_mask);
        let byte_jobs = bytemuck::cast_slice(&jobs);
        let job_buf = (!jobs.is_empty()).then(|| self.job_buffers.stage(gpu, &mut staging, "plant byte jobs", byte_jobs));
        let page_list = (!pages.is_empty()).then(|| self.job_buffers.stage(gpu, &mut staging, "crown page list", bytemuck::cast_slice(&pages)));
        staging.record(gpu, encoder)?;
        let meter = super::plant_meter::Sample::begin(gpu,encoder,"bytes");
        // Each affected column may receive crowns from every vertical page.
        // Clear only its eight-cell row segments, including partial edge bricks.
        let mut clears = 0;
        crown_clear_ranges(self.dims.0, self.dims.2, &columns, |start, count| {
            clears += 1;
            encoder.clear_buffer(&pl.canopy, (8 * cols + start) * 4, Some(count * 4));
        });
        super::plant_meter::count("#crown_clears", clears);
        let Some(job_buf) = job_buf else {
            if let Some(m) = meter { m.finish(gpu, encoder, 0); }
            return Ok(true);
        };
        let lane = pl.lane.as_ref().map_or(&pl.no_dirty, |l| &l.0);
        let p = &pl.pipes;
        let slice = job_slice(25, jobs.len() as u32, 8, 1);
        let crowns = self.pass_groups.group(
            gpu,
            &p.canopy_crowns,
            "canopy crowns",
            &[
                (0, &pl.canopy_params),
                (4, &pl.canopy),
                (6, &self.bin_cells),
                (7, &self.cells),
                (25, &job_buf),
                (26, &self.bins),
                (9, &pl.crown_mask),
                (10, lane),
            ], slice, None,
        );
        let bytes = self.pass_groups.group(
            gpu,
            &p.canopy_bytes,
            "plant bytes",
            &[
                (0, &pl.canopy_params),
                (1, &self.instances),
                (4, &pl.canopy),
                (6, &self.bin_cells),
                (7, &self.cells),
                (25, &job_buf),
                (26, &self.bins),
            ], slice, None,
        );
        let emissive = self.pass_groups.group(
            gpu,
            &p.emissive,
            "life emissive",
            &[
                (0, &pl.glow_colour),
                (1, &self.cells),
                (2, &self.cell_keys),
                (3, &self.prev_keys),
                (5, &self.colours.row_of_buf),
                (6, &self.colours.rows_buf),
                (8, &self.offsets),
                (9, &self.bin_cells),
                (25, &job_buf),
                (26, &self.bins),
            ], slice, None,
        );
        // RF-OUTLINE: the crown edges over the claimed world, before the bytes and the
        // emissive bit write the same bin words.
        let _c = super::plant_meter::part("bytes_crowns");
        // Hand the cache to the same read-only kernels used by the standalone bench.
        let mut groups = std::mem::take(&mut self.pass_groups);
        self.crown_pages(gpu, encoder, page_list.as_ref().expect("byte jobs have pages"), pages.len(), &mut groups);
        self.pass_groups = groups;
        drop(_c);
        let mut cp = pass(encoder, "plant bytes");
        for (pipe, group) in [(&p.canopy_crowns, &crowns), (&p.canopy_bytes, &bytes), (&p.emissive, &emissive)] {
            cp.set_pipeline(pipe);
            cp.set_bind_group(0, group, &[]);
            let (x,y) = grid(jobs.len() as u32,1);
            cp.dispatch_workgroups(x,y,1);
        }
        drop(cp);
        if let Some(m) = meter { m.finish(gpu,encoder,pages.len()); }
        Ok(true)
    }

    /// **The crown edges** (RF-OUTLINE, `life_expand.wgsl`'s `crown_edges` then
    /// `crown_glyphs`): every crown cell's outline over the claimed world, from any stand,
    /// into its cell word, its bin entry and the emitter table's edge links. Recorded by
    /// [`LifeFeed::record_plant_bytes`] (after an expansion or a terrain lane change); public
    /// for the timing bench.
    pub fn record_crown_edges(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
        let pages: Vec<_> = self.ranges.pages.keys().copied().collect();
        if pages.is_empty() { return; }
        let list = filled(gpu, "crown page list", bytemuck::cast_slice(&pages), wgpu::BufferUsages::STORAGE).expect("crown page list");
        self.crown_pages(gpu, encoder, &list, pages.len(), &mut Default::default());
    }

    fn crown_pages(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, list: &wgpu::Buffer,
        count: usize, groups: &mut super::dispatch::PlantGroups) {
        let size = job_slice(9, count as u32, 4, 1);
        let pl = &self.planes;
        let lane = pl.lane.as_ref().map_or(&pl.no_dirty, |l| &l.0);
        let lp = &self.pipelines;
        let crown_edges = groups.group(
            gpu,
            &lp.crown_edges,
            "life crown edges",
            &[
                (0, &self.params),
                (5, &self.cells),
                (6, &self.cell_keys),
                (7, &self.bins),
                (8, &self.bin_cells),
                (9, list),
                (20, &self.cell_edges),
                (21, &pl.crown_mask),
                (22, lane),
            ], size, None,
        );
        let crown_glyphs = groups.group(
            gpu,
            &lp.crown_glyphs,
            "life crown glyphs",
            &[
                (5, &self.cells),
                (7, &self.bins),
                (8, &self.bin_cells),
                (9, list),
                (20, &self.cell_edges),
            ], size, None,
        );
        let mut cp = pass(encoder, "crown edges");
        let (bx, by) = grid(count as u32, 1);
        cp.set_pipeline(&lp.crown_edges);
        cp.set_bind_group(0, &crown_edges, &[]);
        cp.dispatch_workgroups(bx, by, 1);
        cp.set_pipeline(&lp.crown_glyphs);
        cp.set_bind_group(0, &crown_glyphs, &[]);
        cp.dispatch_workgroups(bx,by,1);
    }

    /// `life_colour.wgsl`'s parameters at clock `now`.
    pub(super) fn colour_params(&self, now: f32, gain: f32, gains: &[f32]) -> ColourParams {
        let c = &self.colours;
        let g = self.planes.glow_grid;
        let mut all = [1.0f32; 20];
        for (a, &b) in all.iter_mut().zip(gains) {
            *a = b;
        }
        ColourParams {
            now,
            fade: self.timing.colour_fade_s,
            cells: self.cell_cap.min(u64::from(u32::MAX)) as u32,
            rows: c.rows.len() as u32,
            keys: c.row_of.len() as u32,
            base: c.from_cap,
            slot_cap: self.slot_cap,
            slots: self.slots,
            gw: g.0,
            gh: g.1,
            gd: g.2,
            gain,
            grow: self.timing.grow_s.max(0.0),
            _pad: [0; 3],
            gains: all,
        }
    }

    /// **The glow volume** at frame-clock `clock` (`glow_build.wgsl`): every plant cell's
    /// emission as it shows then (its fade eased, times its candle curve's gain from
    /// `gains`, index 0 steady, times its size as the plant pass draws it, so a voxel's claim
    /// loser adds nothing; none inside solid terrain) and the [`LifeFeed::mark_emitters`],
    /// spread by [`LifeFeed::set_glow`]'s rule through [`LifeFeed::set_glow_terrain`]'s air.
    /// Returns the volume, one RGBA8 word per glow cell in the plane's order.
    pub fn record_glow(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        clock: f32,
        gains: &[f32],
    ) -> Result<wgpu::Buffer> {
        let g = self.planes.glow_grid;
        let n = g.0 * g.1 * g.2;
        let colour = self.colour_params(clock, self.planes.glow.gain, gains);
        let cells = self.bound.min(self.cell_cap).min(u64::from(u32::MAX)) as u32;
        let pl = &mut self.planes;
        let offsets = match &pl.glow_offsets {
            Some(buf) => buf,
            None => pl.glow_offsets.insert(filled(gpu, "glow offsets", bytemuck::cast_slice(&glow_offsets()), wgpu::BufferUsages::STORAGE)?),
        };
        let mut reach = pl.glow.reach.min(MAX_GLOW_REACH).min(g.0.saturating_sub(1) / 2);
        if self.wrap_z {
            reach = reach.min(g.2.saturating_sub(1) / 2);
        }
        let glow = GlowUniform {
            gw: g.0,
            gh: g.1,
            gd: g.2,
            wrap_z: u32::from(self.wrap_z),
            reach,
            marks: pl.marks.len() as u32,
            n,
            gain: pl.glow.gain,
            ..GlowUniform::default()
        };
        // RF-GLOW: no source inside solid terrain (the crown counts' mask and lane).
        // Dimensions also locate claim bins when there is no terrain lane.
        let mask = match &pl.lane {
            Some((_, solid)) => CrownMask { on: 1, w: self.dims.0, h: self.dims.1, _pad: 0, solid: *solid },
            None => CrownMask { w: self.dims.0, h: self.dims.1, ..CrownMask::default() },
        };
        let mut staging = Staging::default();
        staging.put(bytemuck::bytes_of(&colour), &pl.glow_colour);
        staging.put(bytemuck::bytes_of(&glow), &pl.glow_uniform);
        staging.put(bytemuck::bytes_of(&mask), &pl.crown_mask);
        if let Some(t) = pl.terrain_pending.take() {
            let words = t.len().min(n as usize);
            staging.put(bytemuck::cast_slice(&t[..words]), &pl.glow_terrain);
        }
        let marks = self.job_buffers.stage(gpu, &mut staging, "glow marks", bytemuck::cast_slice(&pl.marks));
        staging.record(gpu, encoder)?;
        encoder.clear_buffer(&pl.glow_work, 0, None);
        let p = &pl.pipes;
        let buffers = [
                (0, &pl.glow_colour),
                (1, &self.cells),
                (2, &self.cell_keys),
                (3, &self.prev_keys),
                (4, &self.instances),
                (5, &self.colours.row_of_buf),
                (6, &self.colours.rows_buf),
                (8, &self.offsets),
                (9, &self.bin_cells),
                (10, &pl.glow_work),
                (13, &pl.crown_mask),
                (14, pl.lane.as_ref().map_or(&pl.no_dirty, |l| &l.0)),
                (15, &self.bins),
        ];
        let sources = self.pass_groups.group(gpu, &p.glow_sources, "glow sources", &buffers,
            None, Some((29, &pl.glow_occupancy)));
        let glow_marks = self.pass_groups.bind(
            gpu,
            &p.glow_marks,
            "glow marks",
            &[(0, &pl.glow_uniform), (1, &pl.glow_work), (3, &marks)],
        );
        let args = self.pass_groups.bind(
            gpu,
            &p.glow_args,
            "glow args",
            &[(0, &pl.glow_uniform), (1, &pl.glow_work), (5, &pl.glow_args)],
        );
        let spread = self.pass_groups.bind(
            gpu,
            &p.glow_spread,
            "glow spread",
            &[(0, &pl.glow_uniform), (1, &pl.glow_work), (2, &pl.glow_terrain), (6, offsets)],
        );
        let write = self.pass_groups.bind(
            gpu,
            &p.glow_write,
            "glow write",
            &[(0, &pl.glow_uniform), (1, &pl.glow_work), (4, &pl.glow_out)],
        );
        {
            let mut cp = pass(encoder, "glow sources");
            if self.slots > 0 && cells > 0 {
                cp.set_pipeline(&p.glow_sources);
                cp.set_bind_group(0, &sources, &[]);
                per_item(&mut cp, cells);
            }
            if !pl.marks.is_empty() {
                cp.set_pipeline(&p.glow_marks);
                cp.set_bind_group(0, &glow_marks, &[]);
                per_item(&mut cp, pl.marks.len() as u32);
            }
            cp.set_pipeline(&p.glow_args);
            cp.set_bind_group(0, &args, &[]);
            cp.dispatch_workgroups(1, 1, 1);
        }
        {
            let mut cp = pass(encoder, "glow spread");
            cp.set_pipeline(&p.glow_spread);
            cp.set_bind_group(0, &spread, &[]);
            cp.dispatch_workgroups_indirect(&pl.glow_args, 0);
        }
        {
            let mut cp = pass(encoder, "glow write");
            cp.set_pipeline(&p.glow_write);
            cp.set_bind_group(0, &write, &[]);
            per_item(&mut cp, n);
        }
        Ok(pl.glow_out.clone())
    }

    /// **The emitter table** at frame-clock `clock`: every arriving and leaving cell of a
    /// changing instance with its size (`plants::cell_scale`) when under whole, every live
    /// crown winner across world x whose edge faces a changing crown cell of its key (from any
    /// stand: `life_expand.wgsl`'s `crown_edges`) with the share of that edge drawn (one less
    /// the cell's size, the least where two meet), and the [`LifeFeed::vine_fades`]
    /// entries, laid out as `voxel::emit_table` lays them for `cellEntry`. Sized to twice
    /// the entries it may hold (at most [`MAX_EMIT_TABLE`]); a cell that finds no entry
    /// within the probe is drawn whole.
    pub fn record_emit_table(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        clock: f32,
    ) -> Result<EmitOut> {
        // APP-STALL-2: the jobs, their cells and the edge pages are kept as stands change
        // (`plant_emit_index.rs`), not gathered from every changing stand each frame.
        let _p = super::plant_meter::part("emit_lists");
        let lists = self.emit_lists();
        drop(_p);
        let _p = super::plant_meter::part("emit_record");
        let changing = lists.cells;
        let pl = &mut self.planes;
        let bound = 3 * changing + pl.extras.len() as u64;
        if bound == 0 {
            return Ok(EmitOut {
                table: pl.table.clone(),
                cap: 0,
                view: 0,
            });
        }
        let cap = (2 * bound).next_power_of_two().clamp(64, u64::from(MAX_EMIT_TABLE)) as u32;
        let bytes = u64::from(cap) * 16;
        if bytes > pl.table.size() {
            pl.table = storage(gpu, "emit table", bytes, wgpu::BufferUsages::empty());
            pl.side = storage(gpu, "emit table scratch", bytes, wgpu::BufferUsages::empty());
        }
        let params = EmitParams {
            clock,
            grow: self.timing.grow_s.max(0.0),
            cap,
            jobs: lists.jobs as u32,
            extras: pl.extras.len() as u32,
            edges: lists.edges as u32,
            _pad: [0; 2],
        };
        let mut staging = Staging::default();
        staging.put(bytemuck::bytes_of(&params), &pl.emit_params);
        let extras = self.job_buffers.stage(gpu, &mut staging, "emit extras", bytemuck::cast_slice(&pl.extras));
        let (jobs, edge_pages) = self.emit.upload(gpu, &mut staging)?;
        staging.record(gpu, encoder)?;
        let job_buf = jobs.as_ref().unwrap_or(&extras);
        let edge_jobs = edge_pages.as_ref().unwrap_or(&extras);
        encoder.clear_buffer(&pl.table, 0, Some(bytes));
        encoder.clear_buffer(&pl.side, 0, Some(bytes));
        let p = &pl.pipes;
        let plants = self.pass_groups.bind(
            gpu,
            &p.emit_plants,
            "emit plants",
            &[
                (0, &self.params),
                (5, &self.cells),
                (4, &self.offsets),
                (12, &pl.emit_params),
                (13, job_buf),
                (15, &pl.table),
                (16, &pl.side),
                (23, &self.original),
            ],
        );
        let edges = self.pass_groups.bind(
            gpu,
            &p.emit_edges,
            "emit edges",
            &[
                (0, &self.params),
                (25, edge_jobs),
                (5, &self.cells),
                (7, &self.bins),
                (8, &self.bin_cells),
                (12, &pl.emit_params),
                (15, &pl.table),
                (16, &pl.side),
                (20, &self.cell_edges),
            ],
        );
        let host = self.pass_groups.bind(
            gpu,
            &p.emit_extras,
            "emit extras",
            &[
                (0, &self.params),
                (12, &pl.emit_params),
                (15, &pl.table),
                (16, &pl.side),
                (17, &extras),
            ],
        );
        let finish = self.pass_groups.bind(
            gpu,
            &p.emit_finish,
            "emit finish",
            &[(12, &pl.emit_params), (15, &pl.table), (16, &pl.side)],
        );
        {
            let mut cp = pass(encoder, "emit table");
            if !pl.extras.is_empty() {
                cp.set_pipeline(&p.emit_extras);
                cp.set_bind_group(0, &host, &[]);
                per_item(&mut cp, pl.extras.len() as u32);
            }
            if lists.jobs > 0 {
                cp.set_pipeline(&p.emit_plants);
                cp.set_bind_group(0, &plants, &[]);
                let (x, y) = grid(lists.jobs as u32, 1);
                cp.dispatch_workgroups(x, y, 1);
                // RF-OUTLINE: the edges facing changing crown cells, from any stand.
                cp.set_pipeline(&p.emit_edges);
                cp.set_bind_group(0, &edges, &[]);
                if lists.edges > 0 {
                    let (x,y) = grid(lists.edges as u32,1);
                    cp.dispatch_workgroups(x,y,1);
                }
            }
            cp.set_pipeline(&p.emit_finish);
            cp.set_bind_group(0, &finish, &[]);
            per_item(&mut cp, cap);
        }
        let mut view = cap;
        if pl.extras_vines {
            view |= EMIT_VINES;
        }
        if lists.jobs > 0 {
            view |= EMIT_PLANTS;
        }
        Ok(EmitOut {
            table: pl.table.clone(),
            cap,
            view,
        })
    }

    /// The canopy plane's bytes as the last [`LifeFeed::record_canopy`] left them (tests and
    /// diagnostics; waits for the device).
    pub fn read_canopy(&self, gpu: &Gpu) -> Result<Vec<u8>> {
        let words = u64::from(4 * self.dims.0 * self.dims.2);
        Ok(bytemuck::cast_slice(&read_words(gpu, &self.planes.canopy, words * 4)?).to_vec())
    }

    /// The glow volume's bytes as the last [`LifeFeed::record_glow`] left them.
    pub fn read_glow(&self, gpu: &Gpu) -> Result<Vec<u8>> {
        let g = self.planes.glow_grid;
        let n = u64::from(g.0 * g.1 * g.2);
        Ok(bytemuck::cast_slice(&read_words(gpu, &self.planes.glow_out, n * 4)?).to_vec())
    }

    /// The glow's sources as the last [`LifeFeed::record_glow`] added them (diagnostics; waits
    /// for the device): per glow cell, the light its emitters put there before the spread
    /// (plants and [`LifeFeed::mark_emitters`] alike, times the glow gain), in linear light.
    pub fn read_glow_sources(&self, gpu: &Gpu) -> Result<Vec<[f32; 3]>> {
        let g = self.planes.glow_grid;
        let n = u64::from(g.0 * g.1 * g.2);
        let w = read_words(gpu, &self.planes.glow_work, n * 16)?;
        Ok(w.chunks_exact(4).map(|c| [0, 1, 2].map(|k| c[k] as f32 / 65536.0)).collect())
    }

    /// The glow's gain, its grid, and the [`LifeFeed::mark_emitters`] it holds, each a voxel
    /// and its colour (diagnostics).
    pub fn glow_marks(&self) -> (f32, (u32, u32, u32), Vec<([u32; 3], [f32; 3])>) {
        let marks = self
            .planes
            .marks
            .iter()
            .map(|m| {
                let v = m[0];
                ([v & 4095, (v >> 12) & 1023, v >> 22], [1, 2, 3].map(|k| f32::from_bits(m[k])))
            })
            .collect();
        (self.planes.glow.gain, self.planes.glow_grid, marks)
    }

    /// The first `cap` entries of the emitter table.
    pub fn read_emit_table(&self, gpu: &Gpu, cap: u32) -> Result<Vec<[u32; 4]>> {
        let w = read_words(gpu, &self.planes.table, u64::from(cap) * 16)?;
        Ok(w.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect())
    }
}

const _: () = assert!(CANOPY_STEPS == 4 && LAYERS == 4);
const _: () = assert!(BIT_ALIVE != 0);
