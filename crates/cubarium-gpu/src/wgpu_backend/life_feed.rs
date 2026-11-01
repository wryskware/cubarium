//! **RF-LIFE: plants as GPU instances** (`design/render-feed-plan-2026-11-01.md` §2, §5.2,
//! §5.3). Each stand is one [`GpuInstance`] in a slot that is stable for its life; the shapes
//! it draws are a [`ShapeLib`] uploaded once. `life_expand.wgsl` voxelises every live
//! instance with the CPU's stamping rule, ported (`cubarium::voxel::model::each_plant_cell`,
//! `keeps`, and `Stands::stamp_model`'s colour key), into:
//! - the plant pass's cell list, in [`crate::plants::pack_cell`] words, with each cell's
//!   `ModelKey` index in a parallel list ([`LifeOut::cells`], [`LifeOut::keys`]);
//! - the life cells binned by brick for RF-WORLD's compose ([`LifeOut::bins`], §5.3).
//!
//! What it does **not** do, unlike `each_plant_cell`: drop cells inside solid terrain. The
//! compose ignores life in solid cells and the plant pass discards them, so a dig beside a
//! tree needs no re-expansion.
//!
//! **Recording owns uploads** (as the backend's note asks): the changed records, the dirty
//! brick list and the parameters go through one staging buffer copied in the encoder, so a
//! dropped encoder drops them too and [`LifeFeed::record_expand`] may be recorded any number
//! of times per submit.

use std::collections::HashMap;

use anyhow::{Result, bail};
use bytemuck::{Pod, Zeroable};

use super::Gpu;
use crate::voxel::{BRICK, brick_dims};

/// Foliage layers an instance carries fills for (`stand::MAX_FOLIAGE_LAYERS`); a cell of a
/// later layer counts as full, as `each_plant_cell`'s `unwrap_or(1.0)` does.
pub const LAYERS: usize = 4;
/// A fill that keeps every cell ([`fill_q24`] of 1).
pub const FULL: u32 = 1 << 24;
/// A shape cell's neighbour slot with no cell there.
pub const NO_TAG: u8 = 0xFF;

/// [`GpuInstance::bits`]: the quarter turn (`model::plant_quarter`), bits 0–1.
pub const BIT_QUARTER: u32 = 3;
/// [`GpuInstance::bits`]: the stand is drawn.
pub const BIT_ALIVE: u32 = 1 << 2;
/// [`GpuInstance::bits`]: the whole stand is leaving (RF-LIFE checkpoint 2).
pub const BIT_LEAVING: u32 = 1 << 3;
/// [`GpuInstance::bits`]: draw as it stands, nothing arriving or leaving (a clock jump).
pub const BIT_SETTLED: u32 = 1 << 4;
/// [`GpuInstance::bits`]: the species index (`Species::index`), bits 8–15.
pub const SPECIES_SHIFT: u32 = 8;

/// **One stand, as the GPU draws it** (§2.2, §5.2): 128 bytes, `#[repr(C)]`, 16-byte aligned.
/// RF-ENCODE fills it; the packing is this type's, through the helpers below.
///
/// - `slot`: its index in the instance table (the scatter writes it there).
/// - `id`: the stand id, low then high word: the thinning hash's key.
/// - `anchor`: the anchor cell, `x | y << 12 | z << 22` ([`pack_anchor`]; `x` in `0..width`).
/// - `shape`, `prev_shape`: shape ids in the [`ShapeLib`] (the previous for grow-in and ghosts).
/// - `bits`: [`BIT_QUARTER`], [`BIT_ALIVE`], [`BIT_LEAVING`], [`BIT_SETTLED`], species at
///   [`SPECIES_SHIFT`].
/// - `look`: the colour state, current in bits 0–7 and previous in 8–15, each [`pack_look`]:
///   wilt level (4 bits), glowcap lip (`colours::Lip as u8`, 2 bits), cured, crop ripe.
/// - `fill`, `prev_fill`: each foliage layer's fill as [`fill_q24`] (layers past the stand's
///   own: [`FULL`]). For a species drawn by foliage state, every layer [`FULL`].
/// - `accent`, `prev_accent`: what shows a warm accent ([`accent_q24`]).
/// - `t0`: frame-clock seconds from the list's epoch at which the change from the previous
///   state began (checkpoint 2).
/// - `site`: the canopy column, `x | z << 16` (the stand's own site, `Disc`'s `x`, `z`).
/// - `wind`: `PlantRec`'s `x`, `amp`, `lag`.
/// - `emit`: candle curve (bits 0–7), emits whole (bit 8); previous in bits 16–24
///   (checkpoint 3).
/// - `discs`: one per foliage layer, [`pack_disc`]; `[0, 0]` for none.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuInstance {
    pub slot: u32,
    pub id: [u32; 2],
    pub anchor: u32,
    pub shape: u32,
    pub prev_shape: u32,
    pub bits: u32,
    pub look: u32,
    pub fill: [u32; LAYERS],
    pub prev_fill: [u32; LAYERS],
    pub accent: u32,
    pub prev_accent: u32,
    pub t0: f32,
    pub site: u32,
    pub wind: [f32; 3],
    pub emit: u32,
    pub discs: [[u32; 2]; LAYERS],
}

const _: () = assert!(std::mem::size_of::<GpuInstance>() == 128);

impl GpuInstance {
    /// The stand id the record carries.
    pub fn stand_id(&self) -> u64 {
        u64::from(self.id[0]) | u64::from(self.id[1]) << 32
    }

    pub fn alive(&self) -> bool {
        self.bits & BIT_ALIVE != 0
    }
}

/// The two id words of a stand id.
pub fn split_id(id: u64) -> [u32; 2] {
    [id as u32, (id >> 32) as u32]
}

/// An anchor cell as [`GpuInstance::anchor`] holds it (`x` already on the ring).
pub fn pack_anchor(x: u32, y: u32, z: u32) -> u32 {
    (x & 4095) | (y & 1023) << 12 | (z & 1023) << 22
}

/// A layer's fill (`stock / capacity`) as [`GpuInstance::fill`] holds it: `keeps(.., f)` is
/// exactly `threshold < fill_q24(f)` over the hash's 24 bits, so the GPU thins as the CPU
/// does. 0 for `f <= 0` or NaN (keeps nothing), [`FULL`] for `f >= 1` (keeps everything).
pub fn fill_q24(f: f64) -> u32 {
    if !(f > 0.0) {
        0
    } else if f >= 1.0 {
        FULL
    } else {
        ((f * f64::from(FULL)).ceil() as u32).min(FULL)
    }
}

/// [`GpuInstance::accent`]: a warm accent shows iff `keeps(id, offset, FRUIT_LAYER, ripe)`
/// for fruit, or `ripe >= ripe_at` otherwise (`Stands::stamp_model`).
pub fn accent_q24(ripe: f64, fruit: bool, ripe_at: f64) -> u32 {
    if fruit {
        fill_q24(ripe)
    } else if ripe >= ripe_at {
        FULL
    } else {
        0
    }
}

/// One colour state's byte of [`GpuInstance::look`].
pub fn pack_look(wilt: u8, lip: u8, cured: bool, crop_ripe: bool) -> u32 {
    u32::from(wilt & 15)
        | u32::from(lip & 3) << 4
        | u32::from(cured) << 6
        | u32::from(crop_ripe) << 7
}

/// One canopy disc (`Disc`): its drawn cell, its transmission in 1/1024 steps
/// (`TRANSMISSION_STEP`; below 1024), its reach and its radius squared (whole).
pub fn pack_disc(cell: u16, t_1024: u16, reach: u32, r2: u32) -> [u32; 2] {
    [
        u32::from(cell) | u32::from(t_1024.min(2047)) << 16,
        (reach & 0xFFF) | (r2 & 0xF_FFFF) << 12,
    ]
}

// --- shapes ------------------------------------------------------------------------------

/// One cell of a shape (§5.2): its unturned offset from the anchor (`dx` and `dz` within
/// ±511, `dy` within ±2047), its tag byte (`model::Tag::to_byte`: kind in the high nibble,
/// foliage layer in the low), its palette material and its grow rank.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeCell {
    pub offset: [i32; 3],
    pub tag: u8,
    pub material: u8,
    pub rank: u16,
}

/// What `ModelKey::index` is built of, as the encoder's colour code knows it: the palette's
/// size (`model::PALETTE.len()`), the height bands (`colours::BANDS`), the wilt levels
/// (`model::WILT_LEVELS`), the warm accent material (`model::WARM`) and the glowcap lip
/// material (`model::named_index("p2")`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyLayout {
    pub materials: u32,
    pub bands: u32,
    pub wilt_levels: u32,
    pub warm: u8,
    pub lip_material: u8,
}

/// A shape's box about its anchor, unturned: the widest `|dx|` or `|dz|`, and the lowest and
/// highest `dy`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Extent {
    reach: i32,
    y0: i32,
    y1: i32,
}

/// **The shape library** (§5.2): per shape its cells, its top (the full state's highest
/// `dy`, which every state of it bands by) and, for a dressed fruit, the fruit's own ramp.
/// Each cell carries the tag and material of its four unturned neighbours (±x, ±z), so the
/// GPU finds crown edges without searching.
#[derive(Clone, Debug)]
pub struct ShapeLib {
    pub keys: KeyLayout,
    heads: Vec<[u32; 4]>,
    cells: Vec<[u32; 4]>,
    extents: Vec<Extent>,
}

impl ShapeLib {
    pub fn new(keys: KeyLayout) -> ShapeLib {
        ShapeLib {
            keys,
            heads: Vec::new(),
            cells: Vec::new(),
            extents: Vec::new(),
        }
    }

    /// Shapes held.
    pub fn len(&self) -> usize {
        self.heads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heads.is_empty()
    }

    /// Cells of shape `id`.
    pub fn cell_count(&self, id: u32) -> u32 {
        self.heads.get(id as usize).map_or(0, |h| h[1])
    }

    /// Add a shape; its id. `top` is the highest `dy` of the shape's full state; `fruit` the
    /// fruit's `(base, top)` ramp (`fruit::dress`), `None` when it carries no fruit.
    pub fn push(
        &mut self,
        cells: &[ShapeCell],
        top: i32,
        fruit: Option<(i32, i32)>,
    ) -> Result<u32> {
        let mut at: HashMap<[i32; 3], usize> = HashMap::with_capacity(cells.len());
        let mut extent = Extent {
            reach: 0,
            y0: i32::MAX,
            y1: i32::MIN,
        };
        for (i, c) in cells.iter().enumerate() {
            let [dx, dy, dz] = c.offset;
            if !(-511..=511).contains(&dx)
                || !(-2047..=2047).contains(&dy)
                || !(-511..=511).contains(&dz)
            {
                bail!(
                    "shape cell offset {:?} is past the GPU's packing (±511, ±2047, ±511)",
                    c.offset
                );
            }
            at.insert(c.offset, i);
            extent.reach = extent.reach.max(dx.abs()).max(dz.abs());
            extent.y0 = extent.y0.min(dy);
            extent.y1 = extent.y1.max(dy);
        }
        if cells.is_empty() {
            extent = Extent::default();
        }
        let first = self.cells.len() as u32;
        const SIDES: [[i32; 3]; 4] = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];
        for c in cells {
            let [dx, dy, dz] = c.offset;
            let (mut tags, mut materials) = (0u32, 0u32);
            for (k, s) in SIDES.iter().enumerate() {
                let n = [dx + s[0], dy + s[1], dz + s[2]];
                let (t, m) = at
                    .get(&n)
                    .map_or((NO_TAG, 0), |&j| (cells[j].tag, cells[j].material));
                tags |= u32::from(t) << (8 * k);
                materials |= u32::from(m) << (8 * k);
            }
            self.cells.push([
                (dx as u32 & 0x3FF) | (dy as u32 & 0xFFF) << 10 | (dz as u32 & 0x3FF) << 22,
                u32::from(c.tag) | u32::from(c.material) << 8 | u32::from(c.rank) << 16,
                tags,
                materials,
            ]);
        }
        let ramp = fruit.map_or(0, |(base, top)| {
            (base as u16 as u32) | (top as u16 as u32) << 16
        });
        self.heads
            .push([first, cells.len() as u32, top as u32, ramp]);
        self.extents.push(extent);
        Ok(self.heads.len() as u32 - 1)
    }

    fn words(&self) -> Vec<[u32; 4]> {
        let mut out = Vec::with_capacity(self.heads.len() + self.cells.len());
        out.extend_from_slice(&self.heads);
        out.extend_from_slice(&self.cells);
        out
    }
}

// --- the feed ------------------------------------------------------------------------------

/// `life_expand.wgsl`'s `Params`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Params {
    width: u32,
    height: u32,
    depth: u32,
    wrap_z: u32,
    bw: u32,
    bh: u32,
    bricks: u32,
    slots: u32,
    materials: u32,
    bands: u32,
    wilt_levels: u32,
    warm: u32,
    lip_material: u32,
    bend: f32,
    upserts: u32,
    listed: u32,
    shapes: u32,
    _pad: [u32; 3],
}

/// `life_scan.wgsl`'s `ScanParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct ScanParams {
    n: u32,
    blocks: u32,
    _pad: [u32; 2],
}

const WG: u32 = 64;
const ROW: u32 = 65535;
const SCAN_BLOCK: u32 = 1024;

/// What the CPU remembers of a slot: enough for the cell bound and the dirty boxes.
#[derive(Clone, Copy, Debug)]
struct SlotInfo {
    shape: u32,
    anchor: u32,
}

/// **The life bins** (§5.3): `offsets` holds `bricks + 1` words (brick `b`'s cells are
/// `cells[offsets[b] .. offsets[b + 1]]`; then `bricks` words of the write pass's scratch);
/// `cells` are `vec4<u32>`:
/// - `w0` = cell within the brick (`x & 7 | (y & 7) << 3 | (z & 7) << 6`) | priority << 9 |
///   slot (20 bits) << 12;
/// - `w1` = the life bits (the texel's `r >> 2`: part in bits 0–2, glyph in 3–5) | `b` << 8
///   (0 until the canopy kernel, checkpoint 3) | leaving << 24;
/// - `w2` = the cell's index in [`LifeOut::cells`] (RF-LIFE's own; RF-WORLD ignores it);
/// - `w3` = 0.
///
/// Within a brick the order is not fixed: the compose picks the lowest `(priority, slot)`.
#[derive(Clone, Debug)]
pub struct LifeBins {
    pub offsets: wgpu::Buffer,
    pub cells: wgpu::Buffer,
    pub bricks: u32,
}

/// **What an expansion leaves on the GPU.** `cells` are [`crate::plants::pack_cell`]'s four
/// words per cell: the voxel, the instance slot (19 bits) and the cell's sway weight, the
/// time ([`crate::plants::SETTLED`] until checkpoint 2) and the face word
/// ([`crate::plants::pack_faces`]). `keys` is each cell's `ModelKey` index, parallel to
/// `cells`. `offsets[s]` is slot `s`'s first cell and `offsets[slots]` the total.
#[derive(Clone, Debug)]
pub struct LifeOut {
    pub cells: wgpu::Buffer,
    pub keys: wgpu::Buffer,
    pub offsets: wgpu::Buffer,
    pub slots: u32,
    pub bins: LifeBins,
}

/// [`LifeOut`] read back (tests and diagnostics).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LifeRead {
    pub cells: Vec<[u32; 4]>,
    pub keys: Vec<u32>,
    /// Per slot its first cell, then the total.
    pub offsets: Vec<u32>,
    /// Per brick its first bin cell, then the total.
    pub bin_offsets: Vec<u32>,
    pub bin_cells: Vec<[u32; 4]>,
}

struct Pipelines {
    scatter: wgpu::ComputePipeline,
    dirty_or: wgpu::ComputePipeline,
    count: wgpu::ComputePipeline,
    write: wgpu::ComputePipeline,
    scan_blocks: wgpu::ComputePipeline,
    scan_sums: wgpu::ComputePipeline,
    scan_add: wgpu::ComputePipeline,
}

struct Groups {
    scatter: wgpu::BindGroup,
    count: wgpu::BindGroup,
    write: wgpu::BindGroup,
    scan_slots: [wgpu::BindGroup; 3],
    scan_bins: [wgpu::BindGroup; 3],
}

/// One scan's parameters and block sums.
struct Scan {
    params: wgpu::Buffer,
    sums: wgpu::Buffer,
}

/// **Plants on the GPU**: the instance table, the shape library and the expansion.
pub struct LifeFeed {
    dims: (u32, u32, u32),
    wrap_z: bool,
    brick_grid: (u32, u32, u32),
    keys: KeyLayout,
    bend: f32,
    shape_cells: Vec<u32>,
    extents: Vec<Extent>,
    lib: wgpu::Buffer,
    shapes: u32,
    slot_info: Vec<Option<SlotInfo>>,
    /// One past the highest slot ever written.
    slots: u32,
    /// Sum of the live slots' shape cells: no expansion writes more.
    bound: u64,
    pending: Vec<GpuInstance>,
    dirty_bricks: Vec<u32>,
    instances: wgpu::Buffer,
    slot_cap: u32,
    upload: wgpu::Buffer,
    upload_cap: u32,
    params: wgpu::Buffer,
    offsets: wgpu::Buffer,
    cells: wgpu::Buffer,
    cell_keys: wgpu::Buffer,
    bin_cells: wgpu::Buffer,
    cell_cap: u64,
    bins: wgpu::Buffer,
    brick_list: wgpu::Buffer,
    brick_cap: u32,
    scan_slots: Scan,
    scan_bins: Scan,
    pipelines: Pipelines,
    groups: Option<Groups>,
    dirty_group: Option<(wgpu::Buffer, wgpu::Buffer, wgpu::BindGroup)>,
    /// Something changed since the last expansion.
    stale: bool,
}

fn storage(gpu: &Gpu, label: &str, size: u64, extra: wgpu::BufferUsages) -> wgpu::Buffer {
    super::upload::buffer(
        gpu,
        label,
        size,
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | extra,
    )
}

fn uniform(gpu: &Gpu, label: &str, size: u64) -> wgpu::Buffer {
    super::upload::buffer(gpu, label, size, wgpu::BufferUsages::UNIFORM)
}

/// A buffer created holding `bytes` (a multiple of 4).
fn filled(gpu: &Gpu, label: &str, bytes: &[u8], usage: wgpu::BufferUsages) -> Result<wgpu::Buffer> {
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.len() as u64,
        usage,
        mapped_at_creation: true,
    });
    buffer
        .slice(..)
        .get_mapped_range_mut()?
        .copy_from_slice(bytes);
    buffer.unmap();
    Ok(buffer)
}

/// One recording's uploads: bytes laid end to end, each copied to its place in the encoder.
#[derive(Default)]
struct Staging {
    bytes: Vec<u8>,
    copies: Vec<(u64, wgpu::Buffer, u64)>,
}

impl Staging {
    fn put(&mut self, data: &[u8], to: &wgpu::Buffer) {
        if data.is_empty() {
            return;
        }
        let at = self.bytes.len() as u64;
        self.bytes.extend_from_slice(data);
        self.copies.push((at, to.clone(), data.len() as u64));
    }

    fn record(self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) -> Result<()> {
        if self.bytes.is_empty() {
            return Ok(());
        }
        let src = filled(
            gpu,
            "life staging",
            &self.bytes,
            wgpu::BufferUsages::COPY_SRC,
        )?;
        for (at, to, size) in self.copies {
            encoder.copy_buffer_to_buffer(&src, at, &to, 0, size);
        }
        Ok(())
    }
}

/// Workgroups for `n` invocations of `per`, as a grid of rows of at most [`ROW`].
fn grid(n: u32, per: u32) -> (u32, u32) {
    let groups = n.div_ceil(per).max(1);
    (groups.min(ROW), groups.div_ceil(ROW))
}

impl LifeFeed {
    /// A feed for a `dims = (width, height, depth)` world (a torus when `wrap_z`) drawing the
    /// shapes of `lib`. No instance yet.
    pub fn new(gpu: &Gpu, dims: (u32, u32, u32), wrap_z: bool, lib: &ShapeLib) -> Result<LifeFeed> {
        let brick_grid = brick_dims(dims.0, dims.1, dims.2);
        let bricks = brick_grid.0 * brick_grid.1 * brick_grid.2;
        let mut words = lib.words();
        if words.is_empty() {
            words.push([0; 4]);
        }
        let lib_buffer = filled(
            gpu,
            "life shapes",
            bytemuck::cast_slice(&words),
            wgpu::BufferUsages::STORAGE,
        )?;
        let pipelines = Self::pipelines(gpu);
        let scan = |label: &str, n: u32| Scan {
            params: uniform(gpu, label, std::mem::size_of::<ScanParams>() as u64),
            sums: storage(
                gpu,
                label,
                (n.div_ceil(SCAN_BLOCK).max(1) * 4) as u64,
                wgpu::BufferUsages::empty(),
            ),
        };
        Ok(LifeFeed {
            dims,
            wrap_z,
            brick_grid,
            keys: lib.keys,
            bend: 1.0,
            shape_cells: lib.heads.iter().map(|h| h[1]).collect(),
            extents: lib.extents.clone(),
            lib: lib_buffer,
            shapes: lib.heads.len() as u32,
            slot_info: Vec::new(),
            slots: 0,
            bound: 0,
            pending: Vec::new(),
            dirty_bricks: Vec::new(),
            instances: storage(gpu, "life instances", 128, wgpu::BufferUsages::empty()),
            slot_cap: 1,
            upload: storage(gpu, "life upserts", 128, wgpu::BufferUsages::empty()),
            upload_cap: 1,
            params: uniform(gpu, "life params", std::mem::size_of::<Params>() as u64),
            offsets: storage(gpu, "life slot offsets", 8, wgpu::BufferUsages::empty()),
            cells: storage(gpu, "life cells", 16, wgpu::BufferUsages::VERTEX),
            cell_keys: storage(gpu, "life cell keys", 4, wgpu::BufferUsages::VERTEX),
            bin_cells: storage(gpu, "life bin cells", 16, wgpu::BufferUsages::empty()),
            cell_cap: 1,
            bins: storage(
                gpu,
                "life bins",
                u64::from(2 * bricks + 1) * 4,
                wgpu::BufferUsages::empty(),
            ),
            brick_list: storage(gpu, "life dirty bricks", 4, wgpu::BufferUsages::empty()),
            brick_cap: 1,
            scan_slots: scan("life slot scan", 1),
            scan_bins: scan("life brick scan", bricks),
            pipelines,
            groups: None,
            dirty_group: None,
            stale: true,
        })
    }

    fn pipelines(gpu: &Gpu) -> Pipelines {
        let expand = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("life expand"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/life_expand.wgsl").into()),
        });
        let scan = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("life scan"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/life_scan.wgsl").into()),
        });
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
        Pipelines {
            scatter: make(&expand, "scatter"),
            dirty_or: make(&expand, "dirty_or"),
            count: make(&expand, "count"),
            write: make(&expand, "write"),
            scan_blocks: make(&scan, "scan_blocks"),
            scan_sums: make(&scan, "scan_sums"),
            scan_add: make(&scan, "scan_add"),
        }
    }

    /// `PlantConfig::bend_exponent`: how a cell's share of its plant's sway grows with its
    /// height. 1 until set.
    pub fn set_bend_exponent(&mut self, bend: f32) {
        if bend != self.bend {
            self.bend = bend;
            self.stale = true;
        }
    }

    fn bricks(&self) -> u32 {
        self.brick_grid.0 * self.brick_grid.1 * self.brick_grid.2
    }

    /// Cells the expansion can write at most (the live slots' shape cells).
    pub fn cell_bound(&self) -> u64 {
        self.bound
    }

    /// Write or replace these records in their slots. A record without [`BIT_ALIVE`] draws
    /// nothing. Lands at the next [`LifeFeed::record_expand`].
    pub fn upsert(&mut self, records: &[GpuInstance]) {
        for r in records {
            let live = r.alive() && r.shape < self.shapes;
            let info = live.then_some(SlotInfo {
                shape: r.shape,
                anchor: r.anchor,
            });
            self.set_slot(r.slot, info);
            self.pending.push(*r);
        }
    }

    /// Clear these slots: they draw nothing until written again.
    pub fn remove(&mut self, slots: &[u32]) {
        for &slot in slots {
            self.set_slot(slot, None);
            self.pending.push(GpuInstance {
                slot,
                ..GpuInstance::default()
            });
        }
    }

    fn set_slot(&mut self, slot: u32, info: Option<SlotInfo>) {
        let i = slot as usize;
        if self.slot_info.len() <= i {
            self.slot_info.resize(i + 1, None);
        }
        if let Some(old) = self.slot_info[i] {
            self.bound -= u64::from(self.shape_cells[old.shape as usize]);
            self.box_bricks(old);
        }
        if let Some(new) = info {
            self.bound += u64::from(self.shape_cells[new.shape as usize]);
            self.box_bricks(new);
        }
        self.slot_info[i] = info;
        self.slots = self.slots.max(slot + 1);
        self.stale = true;
    }

    /// The bricks of a slot's box, into the dirty list.
    fn box_bricks(&mut self, s: SlotInfo) {
        let (w, h, d) = self.dims;
        let e = self.extents[s.shape as usize];
        let (ax, ay, az) = (
            i64::from(s.anchor & 4095),
            i64::from((s.anchor >> 12) & 1023),
            i64::from(s.anchor >> 22),
        );
        let r = i64::from(e.reach);
        let ys = (ay + i64::from(e.y0)).max(0)..=(ay + i64::from(e.y1)).min(i64::from(h) - 1);
        if ys.is_empty() {
            return;
        }
        let mut bxs: Vec<u32> = (ax - r..=ax + r)
            .map(|x| x.rem_euclid(i64::from(w)) as u32 / BRICK)
            .collect();
        bxs.sort_unstable();
        bxs.dedup();
        let mut bzs: Vec<u32> = (az - r..=az + r)
            .filter_map(|z| {
                if (0..i64::from(d)).contains(&z) {
                    Some(z as u32)
                } else if self.wrap_z {
                    Some(z.rem_euclid(i64::from(d)) as u32)
                } else {
                    None
                }
            })
            .map(|z| z / BRICK)
            .collect();
        bzs.sort_unstable();
        bzs.dedup();
        let (by0, by1) = (*ys.start() as u32 / BRICK, *ys.end() as u32 / BRICK);
        let (bw, bh, _) = self.brick_grid;
        for &bz in &bzs {
            for by in by0..=by1 {
                for &bx in &bxs {
                    self.dirty_bricks.push(bx + bw * (by + bh * bz));
                }
            }
        }
    }

    /// Grow the buffers to what the pending changes need; rebuilds the bind groups when any
    /// moved.
    fn ensure(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
        let mut moved = self.groups.is_none();
        if self.slots > self.slot_cap {
            let cap = self.slots.max(self.slot_cap * 3 / 2).max(1024);
            let instances = storage(
                gpu,
                "life instances",
                u64::from(cap) * 128,
                wgpu::BufferUsages::empty(),
            );
            encoder.copy_buffer_to_buffer(&self.instances, 0, &instances, 0, self.instances.size());
            self.instances = instances;
            self.offsets = storage(
                gpu,
                "life slot offsets",
                u64::from(cap + 1) * 4,
                wgpu::BufferUsages::empty(),
            );
            self.scan_slots.sums = storage(
                gpu,
                "life slot scan",
                u64::from(cap.div_ceil(SCAN_BLOCK).max(1)) * 4,
                wgpu::BufferUsages::empty(),
            );
            self.slot_cap = cap;
            moved = true;
        }
        if self.bound > self.cell_cap {
            let cap = (self.bound + self.bound / 4).max(4096);
            self.cells = storage(gpu, "life cells", cap * 16, wgpu::BufferUsages::VERTEX);
            self.cell_keys = storage(gpu, "life cell keys", cap * 4, wgpu::BufferUsages::VERTEX);
            self.bin_cells = storage(gpu, "life bin cells", cap * 16, wgpu::BufferUsages::empty());
            self.cell_cap = cap;
            moved = true;
        }
        let ups = self.pending.len() as u32;
        if ups > self.upload_cap {
            let cap = ups.max(self.upload_cap * 3 / 2).max(1024);
            self.upload = storage(
                gpu,
                "life upserts",
                u64::from(cap) * 128,
                wgpu::BufferUsages::empty(),
            );
            self.upload_cap = cap;
            moved = true;
        }
        let listed = self.dirty_bricks.len() as u32;
        if listed > self.brick_cap {
            let cap = listed.max(self.brick_cap * 3 / 2).max(1024);
            self.brick_list = storage(
                gpu,
                "life dirty bricks",
                u64::from(cap) * 4,
                wgpu::BufferUsages::empty(),
            );
            self.brick_cap = cap;
            self.dirty_group = None;
        }
        if moved {
            self.groups = Some(self.make_groups(gpu));
        }
    }

    fn make_groups(&self, gpu: &Gpu) -> Groups {
        let group =
            |pipeline: &wgpu::ComputePipeline, label: &str, entries: &[(u32, &wgpu::Buffer)]| {
                let entries: Vec<_> = entries
                    .iter()
                    .map(|&(binding, b)| wgpu::BindGroupEntry {
                        binding,
                        resource: b.as_entire_binding(),
                    })
                    .collect();
                gpu.bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &pipeline.get_bind_group_layout(0),
                    entries: &entries,
                })
            };
        let p = &self.pipelines;
        let scan = |s: &Scan, data: &wgpu::Buffer, label: &str| {
            [
                group(
                    &p.scan_blocks,
                    label,
                    &[(0, &s.params), (1, data), (2, &s.sums)],
                ),
                group(
                    &p.scan_sums,
                    label,
                    &[(0, &s.params), (1, data), (2, &s.sums)],
                ),
                group(
                    &p.scan_add,
                    label,
                    &[(0, &s.params), (1, data), (2, &s.sums)],
                ),
            ]
        };
        Groups {
            scatter: group(
                &p.scatter,
                "life scatter",
                &[(0, &self.params), (1, &self.instances), (2, &self.upload)],
            ),
            count: group(
                &p.count,
                "life count",
                &[
                    (0, &self.params),
                    (1, &self.instances),
                    (3, &self.lib),
                    (4, &self.offsets),
                    (7, &self.bins),
                ],
            ),
            write: group(
                &p.write,
                "life write",
                &[
                    (0, &self.params),
                    (1, &self.instances),
                    (3, &self.lib),
                    (4, &self.offsets),
                    (5, &self.cells),
                    (6, &self.cell_keys),
                    (7, &self.bins),
                    (8, &self.bin_cells),
                ],
            ),
            scan_slots: scan(&self.scan_slots, &self.offsets, "life slot scan"),
            scan_bins: scan(&self.scan_bins, &self.bins, "life brick scan"),
        }
    }

    /// **The expansion**, into `encoder`: this frame's changed records into their slots, the
    /// bricks of every changed instance's old and new box into `dirty` (RF-WORLD's dirty
    /// bits, one per brick in u32 words; `None`: not marked), and, when anything changed,
    /// every live instance re-expanded into [`LifeOut`]. Once per submit (the module note).
    pub fn record_expand(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        dirty: Option<&wgpu::Buffer>,
    ) -> Result<LifeOut> {
        if !self.stale
            && self.pending.is_empty()
            && (self.dirty_bricks.is_empty() || dirty.is_none())
        {
            self.dirty_bricks.clear();
            return Ok(self.out());
        }
        self.ensure(gpu, encoder);
        let mut staging = Staging::default();
        let ups = self.flush_pending(&mut staging);
        let listed = self.flush_bricks(gpu, dirty, &mut staging);
        let params = Params {
            width: self.dims.0,
            height: self.dims.1,
            depth: self.dims.2,
            wrap_z: u32::from(self.wrap_z),
            bw: self.brick_grid.0,
            bh: self.brick_grid.1,
            bricks: self.bricks(),
            slots: self.slots,
            materials: self.keys.materials.max(1),
            bands: self.keys.bands.max(1),
            wilt_levels: self.keys.wilt_levels.max(1),
            warm: u32::from(self.keys.warm),
            lip_material: u32::from(self.keys.lip_material),
            bend: self.bend,
            upserts: ups,
            listed,
            shapes: self.shapes,
            _pad: [0; 3],
        };
        staging.put(bytemuck::bytes_of(&params), &self.params);
        let bricks = self.bricks();
        let scan_params = |n: u32| ScanParams {
            n,
            blocks: n.div_ceil(SCAN_BLOCK),
            _pad: [0; 2],
        };
        staging.put(
            bytemuck::bytes_of(&scan_params(self.slots)),
            &self.scan_slots.params,
        );
        staging.put(
            bytemuck::bytes_of(&scan_params(bricks)),
            &self.scan_bins.params,
        );
        staging.record(gpu, encoder)?;
        let groups = self.groups.as_ref().expect("ensure made the groups");
        let p = &self.pipelines;
        if ups > 0 {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("life scatter"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&p.scatter);
            pass.set_bind_group(0, &groups.scatter, &[]);
            let (x, y) = grid(ups, WG);
            pass.dispatch_workgroups(x, y, 1);
        }
        if listed > 0
            && let Some((_, _, group)) = &self.dirty_group
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("life dirty"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&p.dirty_or);
            pass.set_bind_group(0, group, &[]);
            let (x, y) = grid(listed, WG);
            pass.dispatch_workgroups(x, y, 1);
        }
        if self.stale {
            self.stale = false;
            encoder.clear_buffer(&self.bins, 0, None);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("life expand"),
                timestamp_writes: None,
            });
            let (x, y) = grid(self.slots, WG);
            if self.slots > 0 {
                pass.set_pipeline(&p.count);
                pass.set_bind_group(0, &groups.count, &[]);
                pass.dispatch_workgroups(x, y, 1);
            }
            for (n, g) in [
                (self.slots, &groups.scan_slots),
                (bricks, &groups.scan_bins),
            ] {
                let blocks = n.div_ceil(SCAN_BLOCK);
                if blocks > 0 {
                    pass.set_pipeline(&p.scan_blocks);
                    pass.set_bind_group(0, &g[0], &[]);
                    pass.dispatch_workgroups(blocks, 1, 1);
                }
                pass.set_pipeline(&p.scan_sums);
                pass.set_bind_group(0, &g[1], &[]);
                pass.dispatch_workgroups(1, 1, 1);
                if blocks > 0 {
                    pass.set_pipeline(&p.scan_add);
                    pass.set_bind_group(0, &g[2], &[]);
                    pass.dispatch_workgroups(blocks, 1, 1);
                }
            }
            if self.slots > 0 {
                pass.set_pipeline(&p.write);
                pass.set_bind_group(0, &groups.write, &[]);
                pass.dispatch_workgroups(x, y, 1);
            }
        }
        Ok(self.out())
    }

    /// The pending records, last write per slot winning, into the upload buffer; how many.
    fn flush_pending(&mut self, staging: &mut Staging) -> u32 {
        if self.pending.is_empty() {
            return 0;
        }
        let mut last: HashMap<u32, usize> = HashMap::with_capacity(self.pending.len());
        for (i, r) in self.pending.iter().enumerate() {
            last.insert(r.slot, i);
        }
        let mut keep: Vec<usize> = last.into_values().collect();
        keep.sort_unstable();
        let records: Vec<GpuInstance> = keep.into_iter().map(|i| self.pending[i]).collect();
        self.pending.clear();
        staging.put(bytemuck::cast_slice(&records), &self.upload);
        records.len() as u32
    }

    /// The dirty brick list, deduplicated, into its buffer; how many (0 with no `dirty`).
    fn flush_bricks(
        &mut self,
        gpu: &Gpu,
        dirty: Option<&wgpu::Buffer>,
        staging: &mut Staging,
    ) -> u32 {
        let mut list = std::mem::take(&mut self.dirty_bricks);
        let Some(dirty) = dirty else {
            return 0;
        };
        if list.is_empty() {
            return 0;
        }
        list.sort_unstable();
        list.dedup();
        let fresh =
            !matches!(&self.dirty_group, Some((d, l, _)) if d == dirty && l == &self.brick_list);
        if fresh {
            let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
                label: Some("life dirty"),
                layout: &self.pipelines.dirty_or.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 9,
                        resource: self.brick_list.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 10,
                        resource: dirty.as_entire_binding(),
                    },
                ],
            });
            self.dirty_group = Some((dirty.clone(), self.brick_list.clone(), group));
        }
        staging.put(bytemuck::cast_slice(&list), &self.brick_list);
        list.len() as u32
    }

    /// The buffers of the last expansion.
    pub fn out(&self) -> LifeOut {
        LifeOut {
            cells: self.cells.clone(),
            keys: self.cell_keys.clone(),
            offsets: self.offsets.clone(),
            slots: self.slots,
            bins: LifeBins {
                offsets: self.bins.clone(),
                cells: self.bin_cells.clone(),
                bricks: self.bricks(),
            },
        }
    }

    /// The last expansion read back (tests and diagnostics; waits for the device).
    pub fn read(&self, gpu: &Gpu) -> Result<LifeRead> {
        let offsets = read_words(gpu, &self.offsets, u64::from(self.slots + 1) * 4)?;
        let total = u64::from(*offsets.last().unwrap_or(&0));
        let bricks = self.bricks();
        let bin_offsets = read_words(gpu, &self.bins, u64::from(bricks + 1) * 4)?;
        let bin_total = u64::from(*bin_offsets.last().unwrap_or(&0));
        let quads = |w: Vec<u32>| {
            w.chunks_exact(4)
                .map(|c| [c[0], c[1], c[2], c[3]])
                .collect::<Vec<_>>()
        };
        Ok(LifeRead {
            cells: quads(read_words(gpu, &self.cells, total.min(self.cell_cap) * 16)?),
            keys: read_words(gpu, &self.cell_keys, total.min(self.cell_cap) * 4)?,
            offsets,
            bin_offsets,
            bin_cells: quads(read_words(
                gpu,
                &self.bin_cells,
                bin_total.min(self.cell_cap) * 16,
            )?),
        })
    }
}

/// `size` bytes of `buffer` read back (waits for the device).
pub fn read_words(gpu: &Gpu, buffer: &wgpu::Buffer, size: u64) -> Result<Vec<u32>> {
    if size == 0 {
        return Ok(Vec::new());
    }
    let read = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("life readback"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("life readback");
    encoder.copy_buffer_to_buffer(buffer, 0, &read, 0, size);
    let submission = gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    read.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let _ = tx.send(r);
    });
    gpu.wait(Some(submission), std::time::Duration::from_secs(10))?;
    rx.recv_timeout(std::time::Duration::from_secs(10))??;
    let words = bytemuck::cast_slice::<u8, u32>(&read.slice(..).get_mapped_range()?).to_vec();
    read.unmap();
    Ok(words)
}

#[cfg(test)]
#[path = "life_feed_tests.rs"]
mod tests;
