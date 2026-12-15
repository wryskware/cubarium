//! **RF-LIFE: plants as GPU instances** (`design/render-feed-plan-2026-11-01.md` §2, §5.2,
//! §5.3). Each stand is one [`GpuInstance`] in a slot that is stable for its life; the shapes
//! it draws are a [`ShapeLib`] uploaded once. `life_expand.wgsl` voxelises each changed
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

use std::collections::{BTreeMap, BTreeSet, HashMap};

#[path = "render_core/plant_ranges.rs"]
mod ranges;
#[path = "render_core/plant_shader.rs"]
pub(crate) mod plant_shader;
#[path = "render_core/plant_meter.rs"]
mod plant_meter;
#[path = "render_core/plant_occupancy.rs"]
mod plant_occupancy;
#[path = "render_core/plant_resolve.rs"]
mod plant_resolve;
pub use plant_occupancy::PlantOccupancy;
#[path = "render_core/plant_dispatch.rs"]
mod dispatch;
#[path = "render_core/plant_revision.rs"]
mod revision;
pub use revision::RevisionWork;
#[path = "render_core/plant_emit_index.rs"]
mod emit_index;
#[path = "render_core/plant_cow.rs"]
mod cow;
pub use dispatch::PlantUpdate;
pub use ranges::PlantPickMap;

use anyhow::{Result, bail};
use bytemuck::{Pod, Zeroable};

use super::Gpu;
use crate::voxel::{BRICK, VoxelStyle, brick_dims};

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
/// [`GpuInstance::bits`]: the whole stand is leaving: every cell of its **previous** state
/// leaves from `t0` ([`LifeFeed::leave`] sets it).
pub const BIT_LEAVING: u32 = 1 << 3;
/// [`GpuInstance::bits`]: draw the current state as it stands, nothing arriving, leaving or
/// fading (a clock jump). A record whose two states are equal draws so without it.
pub const BIT_SETTLED: u32 = 1 << 4;
/// [`GpuInstance::bits`]: a stand come back while its slot was still leaving
/// ([`LifeFeed::upsert`] sets it): never drawn as settled by its two states being equal, so
/// its cells grow back from the sizes they shrank to (captured, "Nothing pops") until its
/// change has landed ([`LifeFeed::expire`] settles it). Hosts never set it.
pub const BIT_RETURN: u32 = 1 << 5;
/// [`GpuInstance::bits`]: the species index (`Species::index`), bits 8–15.
pub const SPECIES_SHIFT: u32 = 8;
/// [`GpuInstance::bits`]: the stand's place in the CPU stamp's order, bits 16–29
/// ([`pack_order`]): its site's `y` (12 bits), then its face layer (`FaceLayer::index`, 2
/// bits). With `site`'s `x` and `z` it is the order `Stands::place` stamps stands in, by
/// site `(x, y, z)` and then face layer: of two claims of one rank on a voxel the later
/// stand's wins (RF-CLAIM-ORDER).
pub const ORDER_SHIFT: u32 = 16;
/// **A plant cell's `a` in the composed volume** (RF-SWITCH 3): `PLANT_ROLE_BASE` plus its
/// colour row's texture role (`voxel::ROLE_*`, the wood alpha), one of the mark style
/// table's last [`PLANT_ROLES`] slots, which the host fills with that role (and a plain
/// colour). The plant pass and the walk never read it (colours come from the rows); readers
/// that see only the volume (`cordCell` in the sun march, AO and the sky; the mirror) get the
/// role right. The mark palette never hands these slots out.
pub const PLANT_ROLES: u32 = 5;
pub const PLANT_ROLE_BASE: u32 = crate::voxel::MAX_STYLES as u32 - PLANT_ROLES;
const _: () = assert!(PLANT_ROLE_BASE == 251 && crate::voxel::ROLE_ACCENT as u32 == PLANT_ROLES - 1);

/// **One stand, as the GPU draws it** (§2.2, §5.2): 128 bytes, `#[repr(C)]`, 16-byte aligned.
/// RF-ENCODE fills it; the packing is this type's, through the helpers below.
///
/// - `slot`: its index in the instance table (the scatter writes it there).
/// - `id`: the stand id, low then high word: the thinning hash's key.
/// - `anchor`: the anchor cell, `x | y << 12 | z << 22` ([`pack_anchor`]; `x` in `0..width`).
/// - `shape`, `prev_shape`: shape ids in the [`ShapeLib`] (the previous for grow-in and ghosts).
/// - `bits`: [`BIT_QUARTER`], [`BIT_ALIVE`], [`BIT_LEAVING`], [`BIT_SETTLED`], species at
///   [`SPECIES_SHIFT`], the stamp order's site `y` and face layer at [`ORDER_SHIFT`].
/// - `look`: the colour state, current in bits 0–7 and previous in 8–15, each [`pack_look`]:
///   wilt level (4 bits), glowcap lip (`colours::Lip as u8`, 2 bits), cured, crop ripe.
/// - `fill`, `prev_fill`: each foliage layer's fill as [`fill_q24`] (layers past the stand's
///   own: [`FULL`]). For a species drawn by foliage state, every layer [`FULL`].
/// - `accent`, `prev_accent`: what shows a warm accent ([`accent_q24`]).
/// - `t0`: frame-clock seconds from the feed's epoch at which the change from the previous
///   state began. A cell the current state keeps and the previous does not arrives, one the
///   previous keeps and the current does not leaves, each at its grow rank's moment in the
///   window after `t0`; a cell both keep fades from the previous state's colour key to the
///   current's ([`LifeTiming`]). Equal states draw as they stand.
/// - `site`: the canopy column, `x | z << 16` (the stand's own site, `Disc`'s `x`, `z`).
/// - `wind`: `PlantRec`'s `x`, `amp`, `lag`.
/// - `emit`: candle curve (bits 0–7), emits whole (bit 8); previous in bits 16–24
///   (the glow reads the current curve, [`LifeFeed::record_glow`]).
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

/// `life_expand.wgsl` with the shared rows (`life_rows.wgsl`) before it.
pub(crate) const EXPAND_WGSL: &str = concat!(
    include_str!("../../shaders/life_rows.wgsl"),
    include_str!("../../shaders/life_expand.wgsl")
);
/// `life_colour.wgsl` with the shared rows before it.
pub(crate) const COLOUR_WGSL: &str = concat!(
    include_str!("../../shaders/life_rows.wgsl"),
    include_str!("../../shaders/life_colour.wgsl")
);
/// **Picks** (plan §2.4): the instance slot a pixel of the render core's surface output
/// shows, when the plant pass drew it under `FEED_LIFE` (`rcore_plant.wgsl` writes the slot
/// plus one at bit 13 of the info word, over the face, texel and kind 2), else `None`. The
/// presenter maps the slot to its stand from the packets' slot table (RF-SWITCH).
pub fn plant_pick_slot(surface: [u32; 4]) -> Option<u32> {
    let info = surface[1];
    let kind = (info >> 11) & 3;
    let slot = info >> PLANT_PICK_SHIFT;
    (kind == 2 && slot != 0).then(|| slot - 1)
}

/// Where [`plant_pick_slot`] reads the slot plus one in the surface's info word.
pub const PLANT_PICK_SHIFT: u32 = 13;

/// [`LifeOut::prev_keys`]: a previous key with this bit is the index of the cell's captured
/// fade start in its slot's region of [`LifeOut::rows`] (`life_rows.wgsl`'s `FROM_BIT`).
pub const FROM_BIT: u32 = 1 << 31;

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

/// A stand's [`ORDER_SHIFT`] bits of [`GpuInstance::bits`]: its site's `y` and its face
/// layer (`FaceLayer::index`, 0..3).
pub fn pack_order(site_y: u32, layer: u32) -> u32 {
    ((site_y & 4095) | (layer & 3) << 12) << ORDER_SHIFT
}

/// Whether a `dims` world's stamp order keys fit the expansion's 32-bit order word
/// (`life_expand.wgsl`'s `orderKey`: `((x · height + y) · depth + z) · 4 + layer`).
pub fn check_order_dims(dims: (u32, u32, u32)) -> Result<()> {
    let n = u64::from(dims.0) * u64::from(dims.1) * u64::from(dims.2) * 4;
    if n > 1 << 32 || dims.1 > 4096 {
        bail!(
            "the GPU world's plant claim orders stands by site in one 32-bit word: a {}x{}x{} world needs {n} keys",
            dims.0,
            dims.1,
            dims.2
        );
    }
    Ok(())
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

/// A shape cell's offset as its first word: `dx` 10 bits, `dy` 12, `dz` 10, each two's
/// complement (`life_expand.wgsl`'s `offsetOf` and `packOff`).
fn pack_offset([dx, dy, dz]: [i32; 3]) -> u32 {
    (dx as u32 & 0x3FF) | (dy as u32 & 0xFFF) << 10 | (dz as u32 & 0x3FF) << 22
}

/// One cell of a shape (§5.2): its unturned offset from the anchor (`dx` and `dz` within
/// ±511, `dy` within ±2047), its tag byte (`model::Tag::to_byte`: kind in the high nibble,
/// foliage layer in the low), its palette material and its grow rank: its place in the
/// plant's `GrowOrder` as `0..=65535` (0 arrives first, leaves last), the encoder's
/// `rank · 65535` rounded.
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

/// **The shape library** (§5.2): per shape its cells, its top (the full state's highest
/// `dy`, which every state of it bands by) and, for a dressed fruit, the fruit's own ramp.
/// Each cell carries the tag and material of its four unturned neighbours (±x, ±z), so the
/// GPU finds crown edges without searching.
///
/// PIC-SHAPES: the library only grows, and its copies (the GPU world's, the feed's, a queued
/// revision input's) are of one library at different lengths, so its cells live in shared
/// runs ([`CellRuns`]): a copy costs the shape heads and the runs' handles, never the cells.
#[derive(Clone, Debug)]
pub struct ShapeLib {
    pub keys: KeyLayout,
    heads: Vec<[u32; 4]>,
    cells: CellRuns,
}

/// Cells per run of [`CellRuns`] (a larger shape takes a run of its own).
const CELL_RUN: usize = 1 << 14;

/// PIC-SHAPES: **a shape library's cells in runs shared between its copies.** A shape's
/// cells are contiguous inside one run (a shape never straddles two), so a shape reads as one
/// slice. Adding cells writes only the last run, and copies it first only while another copy
/// still shares it.
#[derive(Clone, Debug, Default)]
struct CellRuns {
    runs: Vec<std::sync::Arc<Vec<[u32; 4]>>>,
    /// Each run's first cell, in the library's numbering.
    starts: Vec<usize>,
    len: usize,
}

impl CellRuns {
    fn len(&self) -> usize {
        self.len
    }

    /// One shape's cells, in order: they become cells `len..len + cells.len()`.
    fn push_shape(&mut self, cells: &[[u32; 4]]) {
        let fits = self.runs.last().is_some_and(|r| r.len() + cells.len() <= CELL_RUN);
        if !fits {
            self.starts.push(self.len);
            self.runs.push(std::sync::Arc::new(Vec::with_capacity(CELL_RUN.max(cells.len()))));
        }
        let run = self.runs.last_mut().expect("a run");
        std::sync::Arc::make_mut(run).extend_from_slice(cells);
        self.len += cells.len();
    }

    /// Cells `first..first + n` of one shape (one run holds them all).
    fn shape(&self, first: usize, n: usize) -> &[[u32; 4]] {
        if n == 0 {
            return &[];
        }
        let i = self.starts.partition_point(|&s| s <= first).saturating_sub(1);
        let at = first - self.starts.get(i).copied().unwrap_or(0);
        self.runs.get(i).and_then(|r| r.get(at..at + n)).unwrap_or(&[])
    }

    /// Cells `from..` appended to `out`.
    fn extend_from(&self, from: usize, out: &mut Vec<[u32; 4]>) {
        let i = self.starts.partition_point(|&s| s <= from).saturating_sub(1);
        for (run, &start) in self.runs.iter().zip(&self.starts).skip(i) {
            out.extend_from_slice(&run[from.saturating_sub(start).min(run.len())..]);
        }
    }
}

impl ShapeLib {
    pub fn new(keys: KeyLayout) -> ShapeLib {
        ShapeLib {
            keys,
            heads: Vec::new(),
            cells: CellRuns::default(),
        }
    }

    /// Shapes held.
    pub fn len(&self) -> usize {
        self.heads.len()
    }

    pub fn is_empty(&self) -> bool {
        self.heads.is_empty()
    }

    /// The words the GPU holds of it: one a shape, one a cell.
    pub fn words_len(&self) -> usize {
        self.heads.len() + self.cells.len()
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
        }
        let first = self.cells.len() as u32;
        const SIDES: [[i32; 3]; 4] = [[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];
        // Sorted by the packed offset, so the GPU finds a cell of another state by bisection.
        let mut order: Vec<&ShapeCell> = cells.iter().collect();
        order.sort_by_key(|c| pack_offset(c.offset));
        let mut words = Vec::with_capacity(cells.len());
        for c in order {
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
            words.push([
                pack_offset(c.offset),
                u32::from(c.tag) | u32::from(c.material) << 8 | u32::from(c.rank) << 16,
                tags,
                materials,
            ]);
        }
        self.cells.push_shape(&words);
        let ramp = fruit.map_or(0, |(base, top)| {
            (base as u16 as u32) | (top as u16 as u32) << 16
        });
        self.heads
            .push([first, cells.len() as u32, top as u32, ramp]);
        Ok(self.heads.len() as u32 - 1)
    }

    /// The heads, then every cell (tests: the library as one list).
    #[cfg(test)]
    fn words(&self) -> Vec<[u32; 4]> {
        let mut out = self.heads.clone();
        self.cells.extend_from(0, &mut out);
        out
    }

    /// Shape `id`'s cells (none past the library).
    pub(super) fn model(&self, id: u32) -> &[[u32; 4]] {
        self.heads.get(id as usize).map_or(&[], |h| self.cells.shape(h[0] as usize, h[1] as usize))
    }
}

/// PIC-SHAPES: **the shape library on the GPU, with room to grow in place.** One storage
/// buffer: `heads` shape heads from word 0, the cells from word `heads` on (the shaders'
/// `cells_base`), room left in both. A grown library appends its new heads and cells into the
/// room (`Queue::write_buffer`: the words no frame reads yet, before the next submission's
/// commands); only a library past the room is laid out afresh, in a new buffer with half as
/// much again of each.
#[derive(Clone, Debug)]
struct GpuLib {
    buffer: wgpu::Buffer,
    /// Room for shape heads (the cells' first word), and for cells.
    heads: u32,
    cells: u32,
}

impl GpuLib {
    /// `lib` whole, into a new buffer with room for half as much again.
    fn whole(gpu: &Gpu, lib: &ShapeLib) -> Result<GpuLib> {
        let room = |n: usize, least: usize| (n + n / 2).max(least);
        let (heads, cells) = (room(lib.heads.len(), 256), room(lib.cells.len(), CELL_RUN));
        let mut words = Vec::with_capacity(heads + cells);
        words.extend_from_slice(&lib.heads);
        words.resize(heads, [0; 4]);
        lib.cells.extend_from(0, &mut words);
        words.resize(heads + cells, [0; 4]);
        let buffer = filled(gpu, "life shapes", bytemuck::cast_slice(&words), wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST)?;
        Ok(GpuLib { buffer, heads: heads as u32, cells: cells as u32 })
    }

    /// `lib`, grown from the `had` shapes this buffer holds: appended into the room (true), or
    /// false when it does not fit (nothing written).
    fn append(&self, gpu: &Gpu, lib: &ShapeLib, had: usize) -> bool {
        let first_cell = lib.heads.get(had).map_or(lib.cells.len(), |h| h[0] as usize);
        if lib.heads.len() > self.heads as usize || lib.cells.len() > self.cells as usize {
            return false;
        }
        if let Some(new) = lib.heads.get(had..).filter(|h| !h.is_empty()) {
            gpu.queue.write_buffer(&self.buffer, had as u64 * 16, bytemuck::cast_slice(new));
        }
        let mut cells = Vec::new();
        lib.cells.extend_from(first_cell, &mut cells);
        if !cells.is_empty() {
            gpu.queue.write_buffer(&self.buffer, (u64::from(self.heads) + first_cell as u64) * 16, bytemuck::cast_slice(&cells));
        }
        true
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
    window: f32,
    jitter: f32,
    colour_fade: f32,
    slot_cap: u32,
    row_base: u32,
    rows_len: u32,
    keys_len: u32,
    captures: u32,
    grow: f32,
    /// PIC-SHAPES: the library's first cell word (the room for heads before it, [`GpuLib`]).
    cells_base: u32,
}

/// `life_colour.wgsl`'s `ColourParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(super) struct ColourParams {
    pub(super) now: f32,
    pub(super) fade: f32,
    pub(super) cells: u32,
    pub(super) rows: u32,
    pub(super) keys: u32,
    pub(super) base: u32,
    pub(super) slot_cap: u32,
    pub(super) slots: u32,
    pub(super) gw: u32,
    pub(super) gh: u32,
    pub(super) gd: u32,
    pub(super) gain: f32,
    pub(super) grow: f32,
    pub(super) _pad: [u32; 3],
    pub(super) gains: [f32; 20],
}

/// **How changes run on the frame clock** (seconds). RF-SWITCH sets them from the config:
/// `fade_s` from `foliage_fade_s` (`stand::FOLIAGE_FADE_S`), `grow_s` and `jitter` from
/// `PlantConfig`, `colour_fade_s` from `[light] colour_fade_s`.
/// - A changing cell starts at a moment in `fade_s − grow_s` after the record's `t0` (its
///   grow rank mixed with a per-cell draw by `jitter`) and the plant pass scales it over
///   `grow_s`, so every cell has arrived or left by `t0 + fade_s`.
/// - A colour fade runs from `t0` over `colour_fade_s`.
/// - [`LifeFeed::expire`] settles or frees a record once both have ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LifeTiming {
    pub fade_s: f32,
    pub grow_s: f32,
    pub jitter: f32,
    pub colour_fade_s: f32,
}

impl Default for LifeTiming {
    fn default() -> LifeTiming {
        LifeTiming {
            fade_s: 2.0,
            grow_s: 0.35,
            jitter: 0.3,
            colour_fade_s: 2.0,
        }
    }
}

impl LifeTiming {
    /// Seconds after `t0` at which a change has fully landed.
    pub fn window(&self) -> f32 {
        self.fade_s.max(self.colour_fade_s).max(0.0)
    }
}

/// `life_scan.wgsl`'s `ScanParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct ScanParams {
    n: u32,
    blocks: u32,
    _pad: [u32; 2],
}

/// RF-W5-COLOUR: the most cells an expansion may hold for the plant pass to name each one
/// (`rcore_plant_id.wgsl`: a 24-bit index plus one, zero the empty sample). World 5 holds
/// 2.63M.
pub const MAX_DRAWN_CELLS: u64 = (1 << 24) - 2;

const WG: u32 = 64;
const ROW: u32 = 65535;

/// Whether a record draws its current state as it stands: nothing arriving, leaving or
/// fading (`life_expand.wgsl`'s `settled`).
fn settled(r: &GpuInstance) -> bool {
    r.bits & BIT_LEAVING == 0
        && (r.bits & BIT_SETTLED != 0
            || (r.bits & BIT_RETURN == 0
                && r.shape == r.prev_shape
                && r.fill == r.prev_fill
                && r.accent == r.prev_accent
                && r.look & 0xFF == (r.look >> 8) & 0xFF))
}

/// `r` with its previous state set to its current one: it draws as it stands.
fn settle(r: &GpuInstance) -> GpuInstance {
    GpuInstance {
        prev_shape: r.shape,
        prev_fill: r.fill,
        prev_accent: r.accent,
        look: (r.look & !0xFF00) | (r.look & 0xFF) << 8,
        bits: r.bits & !(BIT_SETTLED | BIT_RETURN),
        ..*r
    }
}

/// Whether `new`, written over `old`, is a stand **coming back while its slot is still
/// leaving** (`old`'s leave not yet over at `new`'s `t0`, within `window`): it must grow back
/// from what is on screen, as a fill reversal does, not stand at once.
fn returns(old: &GpuInstance, new: &GpuInstance, window: f32) -> bool {
    old.alive()
        && new.id == old.id
        && old.bits & BIT_LEAVING != 0
        && new.alive()
        && new.bits & (BIT_LEAVING | BIT_SETTLED) == 0
        && new.t0 < old.t0 + window
}

/// `new` as a return over the leaving `old` ([`returns`]): its previous state what `old`
/// draws leaving (its previous state), marked [`BIT_RETURN`].
fn return_from(old: &GpuInstance, new: &GpuInstance) -> GpuInstance {
    GpuInstance {
        prev_shape: old.prev_shape,
        prev_fill: old.prev_fill,
        prev_accent: old.prev_accent,
        look: (new.look & !0xFF00) | (old.look & 0xFF00),
        emit: (new.emit & 0xFFFF) | (old.emit & 0xFFFF_0000),
        bits: new.bits | BIT_RETURN,
        ..*new
    }
}

/// The resident directory has two words per brick (inclusive begin, exclusive end)
/// and a final format tag. Empty pages have equal begin and end;
/// `cells` are `vec4<u32>`:
/// - `w0` = cell within the brick (`x & 7 | (y & 7) << 3 | (z & 7) << 6`) | priority << 9 |
///   slot (20 bits) << 12;
/// - `w1` = the life bits (the texel's `r >> 2`: part in bits 0–2, glyph in 3–5) | `b` << 8
///   ([`LifeFeed::record_plant_bytes`] writes it, and the emissive glyph bit, bit 5) |
///   leaving << 24;
/// - priority 1 for a plant cell, 2 for a leaving one (the compose takes it only in dry air
///   with no vine, §5.3);
/// - `w2` = the cell's index in [`LifeOut::cells`] and its keys;
/// - `w3` = stamp order at the site and layer.
///
/// Bit 6 of w1 names the winning cell. Claim ties follow stamp order.
#[derive(Clone, Debug)]
pub struct LifeBins {
    pub offsets: wgpu::Buffer,
    pub cells: wgpu::Buffer,
    pub bricks: u32,
}

/// **What an expansion leaves on the GPU.** `cells` are [`crate::plants::pack_cell`]'s four
/// words per cell: the voxel, the instance slot (19 bits), the leaving bit and the cell's
/// sway weight, the moment it starts arriving or leaving (seconds on the feed's clock;
/// [`crate::plants::SETTLED`] for neither) and the face word ([`crate::plants::pack_faces`],
/// for leaving cells too: their colour is their key's row, not a texel). `keys` is each
/// cell's `ModelKey` index (a leaving cell's from the previous state), `prev_keys` the key
/// its colour fades from (its own when it does not fade), both parallel to `cells`; a
/// previous key with [`FROM_BIT`] is instead the index of the cell's captured fade start in
/// its slot's region of `rows` (a retarget mid-fade, `life_rows.wgsl`).
/// `offsets[s]` is slot `s`'s physical base and `offsets[slots]` the live total; from
/// `offsets[slot_cap + 1]` on, each slot's captured region's first row plus one (0: none).
/// Slot counts start at `2*slot_cap+1`, followed by the Fenwick sums.
/// `row_of` maps a key to its row of the colour table ([`LifeFeed::colour_rows`]; 0: none
/// yet), which starts at row `row_base` of `rows` (the captured starts come first).
#[derive(Clone, Debug)]
pub struct LifeOut {
    pub revision: u64,
    pub picks: PlantPickMap,
    pub cells: wgpu::Buffer,
    pub keys: wgpu::Buffer,
    pub prev_keys: wgpu::Buffer,
    pub offsets: wgpu::Buffer,
    pub slots: u32,
    pub slot_cap: u32,
    pub bins: LifeBins,
    pub row_of: wgpu::Buffer,
    pub rows: wgpu::Buffer,
    pub row_base: u32,
}

impl LifeOut {
    /// Compact diagnostic readback in slot order and brick order, with bin handles
    /// translated to that same compact cell list. The renderer binds the native pages.
    pub fn read(&self, gpu: &Gpu) -> Result<LifeRead> {
        let directory = read_words(gpu, &self.offsets, self.offsets.size())?;
        let cap = self.slot_cap as usize;
        let physical = (self.cells.size() / 16) as usize;
        let words = read_words(gpu,&self.cells,physical as u64 * 16)?;
        let keys = read_words(gpu,&self.keys,physical as u64 * 4)?;
        let prev = read_words(gpu,&self.prev_keys,physical as u64 * 4)?;
        let mut remap = vec![0;physical];
        let mut out = LifeRead::default();
        for slot in 0..self.slots as usize {
            let first = directory[slot] as usize;
            let n = directory[2*cap+1+slot] as usize;
            out.offsets.push(out.cells.len() as u32);
            for i in first..first+n {
                remap[i] = out.cells.len() as u32;
                out.cells.push(words[4*i..4*i+4].try_into().unwrap());
                out.keys.push(keys[i]);
                out.prev_keys.push(prev[i]);
            }
        }
        out.offsets.push(out.cells.len() as u32);
        let pages = read_words(gpu,&self.bins.offsets,u64::from(self.bins.bricks) * 8)?;
        let bins = read_words(gpu,&self.bins.cells,u64::from(pages.iter().copied().max().unwrap_or(0)) * 16)?;
        for page in pages.chunks_exact(2) {
            out.bin_offsets.push(out.bin_cells.len() as u32);
            for i in page[0] as usize..page[1] as usize {
                let mut e: [u32;4] = bins[4*i..4*i+4].try_into().unwrap();
                e[2] = remap[e[2] as usize];
                out.bin_cells.push(e);
            }
        }
        out.bin_offsets.push(out.bin_cells.len() as u32);
        Ok(out)
    }
}

/// [`LifeOut`] read back (tests and diagnostics).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LifeRead {
    pub cells: Vec<[u32; 4]>,
    pub keys: Vec<u32>,
    pub prev_keys: Vec<u32>,
    /// Per slot its first cell, then the total.
    pub offsets: Vec<u32>,
    /// Per brick its first bin cell, then the total.
    pub bin_offsets: Vec<u32>,
    pub bin_cells: Vec<[u32; 4]>,
}

#[derive(Clone)]
struct Pipelines {
    scatter: wgpu::ComputePipeline,
    dirty_or: wgpu::ComputePipeline,
    finish_count: wgpu::ComputePipeline,
    gather: wgpu::ComputePipeline,
    reset_pages: wgpu::ComputePipeline,
    rekey: wgpu::ComputePipeline,
    write: wgpu::ComputePipeline,
    claim: wgpu::ComputePipeline,
    crown_edges: wgpu::ComputePipeline,
    crown_glyphs: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
    capture: wgpu::ComputePipeline,
}

#[derive(Clone)]
struct Groups {
    scatter: wgpu::BindGroup,

}

/// **Plants on the GPU**: the instance table, the shape library and the expansion.
#[derive(Clone)]
pub struct LifeFeed {
    dims: (u32, u32, u32),
    wrap_z: bool,
    brick_grid: (u32, u32, u32),
    keys: KeyLayout,
    bend: f32,
    timing: LifeTiming,
    shape_cells: Vec<u32>,
    lib: GpuLib,
    shapes: u32,
    /// Each slot's last record (not alive: empty). APP-STALL-2: in shared chunks, so a
    /// revision's back copy shares them (`plant_cow.rs`).
    records: cow::CowVec<GpuInstance>,
    /// Slots whose record is changing (not settled), by `t0`: [`LifeFeed::expire`]'s list.
    changing: HashMap<u32, f32>,
    /// One past the highest slot ever written.
    slots: u32,
    /// Absolute wind amplitude of any slot ever written, including removals and
    /// pending edits. Shared across staged revisions.
    max_wind: draw::MaxWind,
    /// PLANT-MV: [`LifeFeed::set_previous_tips`].
    previous_tips: bool,
    /// Sum of the live slots' shape cells: no expansion writes more.
    bound: u64,
    dirty_bricks: Vec<u32>,
    instances: wgpu::Buffer,
    slot_cap: u32,
    upload: wgpu::Buffer,
    upload_cap: u32,
    params: wgpu::Buffer,
    offsets: wgpu::Buffer,
    cells: wgpu::Buffer,
    cell_keys: wgpu::Buffer,
    prev_keys: wgpu::Buffer,
    bin_cells: wgpu::Buffer,
    /// RF-OUTLINE: per cell, its crown edges over the claimed world and the neighbours whose
    /// edge toward it it fades (`life_expand.wgsl`'s `crown_edges`, `emit_edges`).
    cell_edges: wgpu::Buffer,
    cell_cap: u64,
    bins: wgpu::Buffer,
    brick_list: wgpu::Buffer,
    brick_cap: u32,
    ranges: ranges::PlantRanges,
    models: std::sync::Arc<ShapeLib>,
    original: wgpu::Buffer,
    update: PlantUpdate,
    shadow_changes: ShadowJournal,
    /// FAR-COVER-2: the same published claim pages for the far plant blocks
    /// (`render_core/plant_far.rs`), a journal of their own (each consumer takes its pages).
    far_changes: ShadowJournal,
    revision: u64,
    published_slots: u32,
    last_frame: Option<std::time::Instant>,
    revision_budget: usize,
    /// FRAME-TAILS: the presenter's milliseconds a frame for a revision's steps (`None`:
    /// counts alone), and what the steps measured (`plant_revision.rs`).
    frame_budget: Option<f64>,
    costs: revision::Costs,
    stage: Option<Box<revision::Stage>>,
    /// PRESENT-PACE: revisions step off the presenter ([`LifeFeed::set_revision_split`]),
    /// whether one is away now, and the canopy clock this frame's steps plan with.
    split: bool,
    revision_away: bool,
    tick_clock: f32,
    /// FEED-PACE: the last [`LifeFeed::advance_expansion`] recorded or planned work (a batch,
    /// a fork, a revision's steps or its publish); else it only retired the last update.
    advanced: bool,
    /// FEED-STEP: what the last advance did ([`LifeFeed::advance_why`]).
    advance_why: &'static str,
    queued: Vec<revision::Input>,
    picks: PlantPickMap,
    byte_pages: BTreeSet<u32>,
    pipelines: Pipelines,
    pass_groups: dispatch::PlantGroups,
    job_buffers: JobBuffers,
    groups: Option<Groups>,
    dirty_group: Option<(wgpu::Buffer, wgpu::Buffer, wgpu::BindGroup)>,
    colours: Colours,
    /// Each slot's record as the GPU last had it, for slots written since the last
    /// expansion: what a fade capture compares the new record with.
    before: HashMap<u32, GpuInstance>,
    /// Slots whose fade starts were captured: their region of the rows buffer (first row,
    /// rows).
    captures: HashMap<u32, (u32, u32)>,
    /// Each captured slot's orphan bound (`plan_captures`), counted in `bound`.
    orphans: HashMap<u32, u32>,
    moving_captures: BTreeSet<u32>,
    force_geometry: BTreeSet<u32>,
    unknown_shapes: HashMap<u32, BTreeSet<u32>>,
    /// The captured regions' allocator, in rows from the start of the rows buffer.
    spans: Spans,
    /// Each slot's captured region's first row plus one (0: none), to write into `offsets`.
    from_dirty: Vec<(u32, u32)>,
    /// The canopy, glow and emitter table (`life_planes.rs`).
    planes: planes::Planes,
    /// Something changed since the last expansion.
    stale: bool,
    /// What the plant pass draws (`life_draw.rs`), made on first use.
    draw: Option<draw::DrawState>,
    /// APP-STALL-2: the emitter table's lists, kept as stands change (`plant_emit_index.rs`).
    emit: emit_index::EmitIndex,
}

/// First-fit allocator of row spans (the captured fade starts).
#[derive(Clone, Default)]
struct Spans {
    free: BTreeMap<u32, u32>,
    top: u32,
}

impl Spans {
    fn alloc(&mut self, n: u32) -> u32 {
        if let Some((&at, &len)) = self.free.iter().find(|&(_, &len)| len >= n) {
            self.free.remove(&at);
            if len > n {
                self.free.insert(at + n, len - n);
            }
            return at;
        }
        self.top += n;
        self.top - n
    }

    fn release(&mut self, at: u32, n: u32) {
        let (mut at, mut n) = (at, n);
        if let Some((&a, &len)) = self.free.range(..at).next_back()
            && a + len == at
        {
            self.free.remove(&a);
            at = a;
            n += len;
        }
        if let Some(len) = self.free.remove(&(at + n)) {
            n += len;
        }
        if at + n == self.top {
            self.top = at;
        } else {
            self.free.insert(at, n);
        }
    }
}

/// **The colour table** (§2.5): one row per `ModelKey` index the encoder has sent, kept on
/// the CPU too so a change uploads only the span it touched. Row 0 is "none yet". The rows
/// buffer holds `from_cap` rows of captured fade starts first, then `rows_cap` table rows.
#[derive(Clone)]
struct Colours {
    row_of: Vec<u32>,
    rows: Vec<VoxelStyle>,
    row_of_buf: wgpu::Buffer,
    rows_buf: wgpu::Buffer,
    from_cap: u32,
    rows_cap: u32,
    /// Spans of `row_of` and `rows` changed since the last upload (`start..end`).
    row_of_dirty: Option<(usize, usize)>,
    rows_dirty: Option<(usize, usize)>,
}

fn widen(span: &mut Option<(usize, usize)>, at: usize) {
    *span = Some(span.map_or((at, at + 1), |(a, b)| (a.min(at), b.max(at + 1))));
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

/// Storage for encoder-ordered job uploads. Shaders reading the entire binding must
/// receive an explicit job count or an exactly sized binding.
#[derive(Clone, Default)]
struct JobBuffer(Option<wgpu::Buffer>);

impl JobBuffer {
    fn reserve(&mut self, gpu: &Gpu, label: &str, bytes: u64) -> &wgpu::Buffer {
        if self.0.as_ref().is_none_or(|buf| buf.size() < bytes) {
            let limit = u64::from(gpu.device.limits().max_storage_buffer_binding_size);
            let capacity = bytes.next_power_of_two().min(limit).max(bytes);
            self.0 = Some(storage(gpu, label, capacity, wgpu::BufferUsages::empty()));
        }
        self.0.as_ref().unwrap()
    }
}

#[derive(Clone, Default)]
struct JobBuffers(HashMap<&'static str, JobBuffer>);

impl JobBuffers {
    fn stage(&mut self, gpu: &Gpu, staging: &mut Staging, label: &'static str, bytes: &[u8]) -> wgpu::Buffer {
        // Some kernels still bind an empty list as one vec4 and read zero items.
        let buf = self.0.entry(label).or_default().reserve(gpu, label, (bytes.len() as u64).max(16));
        staging.put(bytes, buf);
        buf.clone()
    }
}

/// How many small upload sources the device's pool keeps (`Gpu::plant_staging`).
const STAGING_POOL: usize = 32;
/// Largest reusable source. All 32 together retain at most 4 MiB per device.
const STAGING_BYTES: usize = 128 * 1024;

/// One recording's uploads: bytes laid end to end, each copied to its place in the encoder.
#[derive(Default)]
struct Staging {
    bytes: Vec<u8>,
    copies: Vec<(u64, wgpu::Buffer, u64, u64)>,
}

impl Staging {
    fn put(&mut self, data: &[u8], to: &wgpu::Buffer) {
        self.put_at(data, to, 0);
    }

    /// `data` to `to` at byte `dst` (both multiples of 4).
    fn put_at(&mut self, data: &[u8], to: &wgpu::Buffer, dst: u64) {
        self.put_copies(data, &[(to, dst)]);
    }

    /// Stage the payload once even when several buffers read it.
    fn put_copies(&mut self, data: &[u8], destinations: &[(&wgpu::Buffer, u64)]) {
        if data.is_empty() {
            return;
        }
        let at = self.bytes.len() as u64;
        self.bytes.extend_from_slice(data);
        for &(to, dst) in destinations {
            self.copies.push((at, to.clone(), dst, data.len() as u64));
        }
    }

    fn record(self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) -> Result<()> {
        if self.bytes.is_empty() {
            return Ok(());
        }
        // Small plant uploads recur throughout a frame. Reuse a mapped source only after
        // its own encoder was submitted and its copy finished. A dropped encoder simply
        // drops its source. Large one-off uploads never enter the pool.
        let len = self.bytes.len() as u64;
        let reusable = self.bytes.len() <= STAGING_BYTES;
        let src = if reusable {
            let mut free = gpu.plant_staging.lock().unwrap();
            let found = free.iter().enumerate().filter(|(_, b)| b.size() >= len)
                .min_by_key(|(_, b)| b.size()).map(|(i, _)| i);
            let ready = found.map(|i| free.swap_remove(i));
            drop(free);
            let src = ready.unwrap_or_else(|| gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("life staging"), size: len.next_power_of_two().max(512),
                usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::MAP_WRITE,
                mapped_at_creation: true,
            }));
            src.slice(..len).get_mapped_range_mut()?.copy_from_slice(&self.bytes);
            src.unmap();
            src
        } else {
            filled(gpu, "life staging", &self.bytes, wgpu::BufferUsages::COPY_SRC)?
        };
        for (at, to, dst, size) in self.copies {
            encoder.copy_buffer_to_buffer(&src, at, &to, dst, size);
        }
        if reusable {
            let pool = std::sync::Arc::downgrade(&gpu.plant_staging);
            let ready = src.clone();
            encoder.map_buffer_on_submit(&src, wgpu::MapMode::Write, .., move |result| {
                if result.is_ok() && let Some(pool) = pool.upgrade() {
                    let mut free = pool.lock().unwrap();
                    if free.len() < STAGING_POOL {
                        free.push(ready);
                    } else if let Some(i) = free.iter().enumerate().filter(|(_, b)| b.size() < ready.size())
                        .min_by_key(|(_, b)| b.size()).map(|(i, _)| i)
                    {
                        // Full: a larger source takes the smallest one's place, so an upload
                        // past every pooled size makes a source once, not every frame
                        // (REVIEW-RENDER-FIX, the wave review's finding 7).
                        free[i] = ready;
                    }
                }
            });
        }
        Ok(())
    }
}

/// Workgroups for `n` invocations of `per`, as a grid of rows of at most [`ROW`].
fn grid(n: u32, per: u32) -> (u32, u32) {
    let groups = n.div_ceil(per).max(1);
    (groups.min(ROW), groups.div_ceil(ROW))
}

/// RF-SWITCH 4b: storage buffers the expansion's count and write passes bind in their
/// compute stage (`life_expand.wgsl`).
pub const EXPAND_STORAGE_BUFFERS: u32 = 9;

/// RF-SWITCH 4b: refuse loudly a device that binds fewer than
/// [`EXPAND_STORAGE_BUFFERS`] storage buffers a stage (`limit`, its
/// `max_storage_buffers_per_shader_stage`).
pub fn check_storage_limit(limit: u32) -> Result<()> {
    if limit < EXPAND_STORAGE_BUFFERS {
        bail!(
            "the GPU world's plant expansion (the life count and life write passes) binds {EXPAND_STORAGE_BUFFERS} storage buffers in one stage; \
             this device allows {limit} (max_storage_buffers_per_shader_stage), and there is no CPU fallback"
        );
    }
    Ok(())
}

impl LifeFeed {
    /// A feed for a `dims = (width, height, depth)` world (a torus when `wrap_z`) drawing the
    /// shapes of `lib`. No instance yet.
    pub fn new(gpu: &Gpu, dims: (u32, u32, u32), wrap_z: bool, lib: &ShapeLib) -> Result<LifeFeed> {
        // RF-SWITCH 4b: the expansion's count and write passes bind this many storage buffers
        // in one stage; a device that allows fewer cannot run them (there is no CPU fallback).
        check_storage_limit(gpu.device.limits().max_storage_buffers_per_shader_stage)?;
        check_order_dims(dims)?;
        let brick_grid = brick_dims(dims.0, dims.1, dims.2);
        let bricks = brick_grid.0 * brick_grid.1 * brick_grid.2;
        let lib_buffer = GpuLib::whole(gpu, lib)?;
        let pipelines = Self::pipelines(gpu);
        Ok(LifeFeed {
            dims,
            wrap_z,
            brick_grid,
            keys: lib.keys,
            bend: 1.0,
            timing: LifeTiming::default(),
            shape_cells: lib.heads.iter().map(|h| h[1]).collect(),
            lib: lib_buffer,
            shapes: lib.heads.len() as u32,
            records: Default::default(),
            changing: HashMap::new(),
            slots: 0,
            max_wind: Default::default(),
            bound: 0,
            dirty_bricks: Vec::new(),
            instances: storage(gpu, "life instances", 128, wgpu::BufferUsages::empty()),
            slot_cap: 1,
            upload: storage(gpu, "life upserts", 128, wgpu::BufferUsages::empty()),
            upload_cap: 1,
            params: uniform(gpu, "life params", std::mem::size_of::<Params>() as u64),
            offsets: storage(gpu, "life slot offsets", 20, wgpu::BufferUsages::empty()),
            cells: storage(gpu, "life cells", 16, wgpu::BufferUsages::VERTEX),
            cell_keys: storage(gpu, "life cell keys", 4, wgpu::BufferUsages::VERTEX),
            prev_keys: storage(gpu, "life cell prev keys", 4, wgpu::BufferUsages::VERTEX),
            bin_cells: storage(gpu, "life bin cells", 16, wgpu::BufferUsages::empty()),
            cell_edges: storage(gpu, "life cell edges", 4, wgpu::BufferUsages::empty()),
            cell_cap: 1,
            bins: storage(
                gpu,
                "life bins",
                u64::from(2 * bricks + 1) * 4,
                wgpu::BufferUsages::empty(),
            ),
            brick_list: storage(gpu, "life dirty bricks", 4, wgpu::BufferUsages::empty()),
            brick_cap: 1,
            ranges: Default::default(),
            models: std::sync::Arc::new(lib.clone()),
            original: storage(gpu, "plant original motion and model indices", 16, wgpu::BufferUsages::empty()),
            update: Default::default(),
            shadow_changes: Default::default(),
            far_changes: Default::default(),
            revision: 0,
            published_slots: 0,
            last_frame: None,
            revision_budget: 2048,
            frame_budget: None,
            costs: Default::default(),
            stage: None,
            split: false,
            revision_away: false,
            tick_clock: 0.0,
            advanced: false,
            advance_why: "",
            queued: Vec::new(),
            picks: Default::default(),
            byte_pages: Default::default(),
            pipelines,
            pass_groups: Default::default(),
            job_buffers: Default::default(),
            groups: None,
            dirty_group: None,
            colours: Colours {
                row_of: Vec::new(),
                rows: vec![VoxelStyle::default()],
                row_of_buf: storage(gpu, "life row of key", 4, wgpu::BufferUsages::COPY_DST),
                rows_buf: storage(gpu, "life colour rows", 64, wgpu::BufferUsages::COPY_DST),
                from_cap: 0,
                rows_cap: 1,
                row_of_dirty: None,
                rows_dirty: Some((0, 1)),
            },
            before: HashMap::new(),
            captures: HashMap::new(),
            orphans: HashMap::new(),
            moving_captures: BTreeSet::new(),
            force_geometry: BTreeSet::new(),
            unknown_shapes: HashMap::new(),
            spans: Spans::default(),
            from_dirty: Vec::new(),
            planes: planes::Planes::new(gpu, dims),
            stale: true,
            draw: None,
            previous_tips: false,
            emit: emit_index::EmitIndex::new(),
        })
    }

    fn pipelines(gpu: &Gpu) -> Pipelines {
        let expand = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("life expand"),
            source: wgpu::ShaderSource::Wgsl(EXPAND_WGSL.into()),
        });
        let colour = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("life colour"),
            source: wgpu::ShaderSource::Wgsl(plant_shader::colour().into()),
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
            gather: make(&expand, "gather_page"),
            reset_pages: make(&expand, "reset_pages"),
            finish_count: make(&expand, "finish_count"),
            rekey: make(&expand, "rekey"),
            write: make(&expand, "write"),
            claim: make(&expand, "claim_voxels"),
            crown_edges: make(&expand, "crown_edges"),
            crown_glyphs: make(&expand, "crown_glyphs"),
            resolve: make(&colour, "resolve"),
            capture: make(&expand, "capture"),
        }
    }

    /// **The shape library grown** (RF-SWITCH: the encoder makes dressed and under shapes on
    /// first use, and sends them on): `lib` holds every shape this feed had, in the same ids,
    /// and the new ones after them. Existing model indices keep their geometry.
    pub fn set_shapes(&mut self, gpu: &Gpu, lib: &ShapeLib) -> Result<()> {
        if self.must_queue(self.arriving(lib)) {
            self.queued.push(revision::Input::Shapes(lib.clone()));
            return Ok(());
        }
        self.shapes_now(gpu, lib)
    }

    /// FRAME-TAILS: the slots waiting for a shape `lib` adds (each written again when it arrives).
    pub(super) fn arriving(&self, lib: &ShapeLib) -> usize {
        (self.shapes..lib.len() as u32).filter_map(|id| self.unknown_shapes.get(&id)).map(|s| s.len()).sum()
    }

    pub(super) fn shapes_now(&mut self, gpu: &Gpu, lib: &ShapeLib) -> Result<()> {
        if lib.heads.len() as u32 == self.shapes {
            return Ok(());
        }
        if lib.heads.len() < self.shape_cells.len() || lib.keys != self.keys {
            bail!("a shape library must grow from the one the feed has");
        }
        // PIC-SHAPES: the new shapes into the buffer's room; past it, the library afresh in a
        // new buffer (and the groups that bound the old one made again).
        let grew = !self.lib.append(gpu, lib, self.shapes as usize);
        if grew {
            self.lib = GpuLib::whole(gpu, lib)?;
        }
        let mut arriving = BTreeSet::new();
        for id in self.shapes..lib.len() as u32 {
            if let Some(slots) = self.unknown_shapes.remove(&id) { arriving.extend(slots); }
        }
        for &slot in &arriving {
            self.bound -= self.cells_of(&self.record(slot));
            // APP-STALL-2: only these slots' cells and motion change with the new shapes.
            self.emit_touch(slot);
        }
        self.models = std::sync::Arc::new(lib.clone());
        self.shape_cells.extend(lib.heads[self.shape_cells.len()..].iter().map(|h| h[1]));
        self.shapes = lib.heads.len() as u32;
        for slot in arriving {
            let r = self.record(slot);
            self.bound += self.cells_of(&r);
            self.before.entry(slot).or_insert(r);
            self.force_geometry.insert(slot);
        }
        if grew {
            self.groups = None;
            self.dirty_group = None;
        }
        Ok(())
    }

    /// `PlantConfig::bend_exponent`: how a cell's share of its plant's sway grows with its
    /// height. 1 until set.
    pub fn set_bend_exponent(&mut self, bend: f32) {
        if self.must_queue(0) {
            self.queued.push(revision::Input::Bend(bend));
            return;
        }
        self.bend_now(bend);
    }

    pub(super) fn bend_now(&mut self, bend: f32) {
        if bend != self.bend {
            self.bend = bend;
            self.stale = true;
        }
    }

    fn bricks(&self) -> u32 {
        self.brick_grid.0 * self.brick_grid.1 * self.brick_grid.2
    }

    /// Cells the expansion can write at most: each live slot's current shape's cells, plus
    /// its previous shape's while it changes shape (or leaves).
    pub fn cell_bound(&self) -> u64 {
        self.bound
    }

    /// How changes run on the frame clock.
    pub fn set_timing(&mut self, timing: LifeTiming) {
        if self.must_queue(0) {
            self.queued.push(revision::Input::Timing(timing));
            return;
        }
        self.timing_now(timing);
    }

    pub(super) fn timing_now(&mut self, timing: LifeTiming) {
        if timing != self.timing {
            self.timing = timing;
            self.stale = true;
            self.fade_recount();
        }
    }

    pub fn timing(&self) -> LifeTiming {
        self.timing
    }

    /// Slot `slot`'s last record (empty when none).
    pub fn record(&self, slot: u32) -> GpuInstance {
        self.records.get(slot as usize).copied().unwrap_or_default()
    }

    /// Write or replace these records in their slots. A record without [`BIT_ALIVE`] draws
    /// nothing. Lands at the next [`LifeFeed::record_expand`].
    /// A record over a slot still leaving is a return ([`BIT_RETURN`]): its cells grow back
    /// from the sizes they shrank to.
    /// FRAME-TAILS: more than the front plans at once waits for a revision
    /// ([`Self::set_revision_budget`]; `plant_revision.rs`).
    pub fn upsert(&mut self, records: &[GpuInstance]) {
        if self.must_queue(records.len()) {
            self.queued.push(revision::Input::Put(records.to_vec()));
            return;
        }
        self.put_now(records);
    }

    pub(super) fn put_now(&mut self, records: &[GpuInstance]) {
        let window = self.timing.window();
        for r in records {
            let old = self.record(r.slot);
            let r = if returns(&old, r, window) { return_from(&old, r) } else { *r };
            if r != old {
                self.set_slot(r);
            }
        }
    }

    /// Clear these slots at once: they draw nothing until written again.
    pub fn remove(&mut self, slots: &[u32]) {
        if self.must_queue(slots.len()) {
            self.queued.push(revision::Input::Remove(slots.to_vec()));
            return;
        }
        self.remove_now(slots);
    }

    pub(super) fn remove_now(&mut self, slots: &[u32]) {
        for &slot in slots {
            if !self.record(slot).alive() { continue; }
            let r = GpuInstance {
                slot,
                ..GpuInstance::default()
            };
            self.set_slot(r);
        }
    }

    /// **A stand gone** (§2.5): each of these slots' cells leaves from `t0`, drawn as the
    /// record's current state showed it; [`LifeFeed::expire`] frees the slot once they have.
    /// A slot with nothing alive is left alone.
    pub fn leave(&mut self, slots: &[u32], t0: f32) {
        if self.must_queue(slots.len()) {
            self.queued.push(revision::Input::Leave(slots.to_vec(), t0));
            return;
        }
        self.leave_now(slots, t0);
    }

    pub(super) fn leave_now(&mut self, slots: &[u32], t0: f32) {
        for &slot in slots {
            let r = self.record(slot);
            if !r.alive() {
                continue;
            }
            let gone = GpuInstance {
                bits: (r.bits | BIT_LEAVING) & !BIT_SETTLED,
                t0,
                ..settle(&r)
            };
            self.put_now(&[gone]);
        }
    }

    /// **Expiry** at frame-clock `now`: every changing record whose change has landed
    /// ([`LifeTiming::window`] after its `t0`) is settled (previous state := current, so its
    /// leaving cells go and its arriving ones stand), and every leaving one is cleared, so it
    /// draws nothing. **The host's encoder is the single owner of slots** (RF-SWITCH): a slot
    /// cleared here is not free for reuse; the encoder removes it (a no-op here) and only
    /// then gives it to another stand, once its own clock, which never runs ahead of the
    /// frame clock, has passed the same window ([`LifeTiming::window`] of the same config).
    pub fn expire(&mut self, now: f32) {
        if self.changing.is_empty() && !self.revisions_owed() { return; }
        let _p = plant_meter::part("expire");
        let due = if self.must_queue(0) { None } else { Some(self.expire_due(now)) };
        match due {
            Some(due) if !self.must_queue(due.len()) => self.expire_slots(&due),
            // FRAME-TAILS: one queued expiry stands for a run of them: a later clock settles
            // and clears everything an earlier one would, the same way (a settle does not
            // depend on the clock), so an expiry right after another replaces it.
            _ => match self.queued.last_mut() {
                Some(revision::Input::Expire(t)) if now >= *t => *t = now,
                _ => self.queued.push(revision::Input::Expire(now)),
            },
        }
    }

    /// The changing slots whose change has landed at `now`, ascending.
    pub(super) fn expire_due(&self, now: f32) -> Vec<u32> {
        let window = self.timing.window();
        let mut due: Vec<u32> = self
            .changing
            .iter()
            .filter(|&(_, &t0)| now >= t0 + window)
            .map(|(&slot, _)| slot)
            .collect();
        due.sort_unstable();
        due
    }

    /// These due slots settled (a leaving one cleared), in order.
    pub(super) fn expire_slots(&mut self, due: &[u32]) {
        for &slot in due {
            let r = self.record(slot);
            if r.bits & BIT_LEAVING != 0 {
                self.remove_now(&[slot]);
            } else {
                self.put_now(&[settle(&r)]);
            }
        }
    }

    /// Slots changing (not settled), leaving ones included.
    pub fn changing(&self) -> usize {
        self.changing.len()
    }

    /// APP-STALL-2: the presenter's CPU ms per named part of the plant work since the last
    /// take (empty unless CUBARIUM_FRAME_LOG is set), for the `feed_cpu` meter event.
    pub fn take_cpu_parts() -> Vec<(&'static str, f64)> {
        plant_meter::take_parts()
    }

    /// **Colour rows** (§2.5, §5.2): each `(ModelKey index, row)`, filled the first time an
    /// instance needs the key and replaced when sent again. A key with no row draws row 0
    /// (black) until it has one.
    pub fn colour_rows(&mut self, rows: &[(u32, VoxelStyle)]) {
        if self.must_queue(0) {
            self.queued.push(revision::Input::Rows(rows.to_vec()));
            return;
        }
        self.rows_now(rows);
    }

    pub(super) fn rows_now(&mut self, rows: &[(u32, VoxelStyle)]) {
        let c = &mut self.colours;
        let mut pages = BTreeSet::new();
        for &(key, row) in rows {
            let k = key as usize;
            if c.row_of.len() <= k {
                c.row_of.resize(k + 1, 0);
                widen(&mut c.row_of_dirty, k);
            }
            let old = c.rows[c.row_of[k] as usize];
            let bin_appearance = |r: VoxelStyle| (r.wood[3].round().clamp(0.0,4.0) as u32,
                r.emit[..3].iter().any(|&channel| channel > 0.0));
            let r = match c.row_of[k] {
                0 => {
                    c.rows.push(row);
                    c.row_of[k] = (c.rows.len() - 1) as u32;
                    widen(&mut c.row_of_dirty, k);
                    c.rows.len() - 1
                }
                r if c.rows[r as usize] == row => continue,
                r => {
                    c.rows[r as usize] = row;
                    r as usize
                }
            };
            widen(&mut c.rows_dirty, r);
            if bin_appearance(old) != bin_appearance(row) {
                self.ranges.touch_row(key, &mut pages);
            }
        }
        self.dirty_bricks.extend(pages);
    }

    /// The row key `key` draws (row 0 when it has none).
    pub fn row_of(&self, key: u32) -> VoxelStyle {
        let c = &self.colours;
        let r = c.row_of.get(key as usize).copied().unwrap_or(0);
        c.rows[r as usize]
    }

    /// Cells a record draws at most.
    fn cells_of(&self, r: &GpuInstance) -> u64 {
        if !r.alive() {
            return 0;
        }
        let n = |shape: u32| u64::from(self.shape_cells.get(shape as usize).copied().unwrap_or(0));
        if r.bits & BIT_LEAVING != 0 {
            n(r.prev_shape)
        } else if settled(r) || r.shape == r.prev_shape {
            n(r.shape)
        } else {
            n(r.shape) + n(r.prev_shape)
        }
    }

    fn set_slot(&mut self, r: GpuInstance) {
        let i = r.slot as usize;
        let old = self.records.get(i).copied().unwrap_or_default();
        if old == r {
            return;
        }
        self.emit_touch(r.slot);
        self.fade_touch(r.slot);
        for id in [old.shape, old.prev_shape] {
            if id >= self.shapes && let Some(users) = self.unknown_shapes.get_mut(&id) {
                users.remove(&r.slot);
                if users.is_empty() { self.unknown_shapes.remove(&id); }
            }
        }
        if r.alive() {
            for id in [r.shape, r.prev_shape] {
                if id >= self.shapes { self.unknown_shapes.entry(id).or_default().insert(r.slot); }
            }
        }
        self.before.entry(r.slot).or_insert(old);
        self.bound -= self.cells_of(&old);

        self.bound += self.cells_of(&r);
        if r.alive() && !settled(&r) {
            self.changing.insert(r.slot, r.t0);
        } else {
            self.changing.remove(&r.slot);
        }
        self.max_wind.include(r.wind);
        self.records.set(i, r);
        self.slots = self.slots.max(r.slot + 1);
    }

    /// Grow the buffers to what the pending changes need; rebuilds the bind groups when any
    /// moved. A buffer replaced here also empties the kernels' cached groups
    /// (`pass_groups`): a kernel that does not run again would otherwise keep the old buffer
    /// alive (REVIEW-RENDER-FIX, the wave review's finding 6); each kernel binds afresh
    /// when it next runs.
    fn ensure(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, ups: u32) {
        let mut moved = self.groups.is_none();
        let mut replaced = false;
        if self.slots > self.slot_cap {
            let cap = self.slots.next_power_of_two().max(1024);
            let instances = storage(
                gpu,
                "life instances",
                u64::from(cap) * 128,
                wgpu::BufferUsages::empty(),
            );
            encoder.copy_buffer_to_buffer(&self.instances, 0, &instances, 0, self.instances.size());
            self.instances = instances;
            // Directory planes: base, captured row, live count, Fenwick subtree.
            // When the power-of-two tree grows, every new ancestor inherits its old root.
            let old = self.slot_cap;
            let offsets = storage(gpu, "life slot offsets", u64::from(4 * cap + 1) * 4, wgpu::BufferUsages::empty());
            for (src, dst) in [(0,0), (old+1,cap+1), (2*old+1,2*cap+1), (3*old+1,3*cap+1)] {
                encoder.copy_buffer_to_buffer(&self.offsets, u64::from(src)*4, &offsets, u64::from(dst)*4, u64::from(old)*4);
            }
            let mut k = old * 2;
            while k <= cap {
                encoder.copy_buffer_to_buffer(&self.offsets, u64::from(4*old)*4, &offsets, u64::from(3*cap+k)*4, 4);
                k *= 2;
            }
            self.offsets = offsets;
            self.slot_cap = cap;
            moved = true;
            replaced = true;
        }
        debug_assert!(
            self.bound <= MAX_DRAWN_CELLS,
            "{} expanded cells: the plant pass names {MAX_DRAWN_CELLS} at most (rcore_plant_id.wgsl)",
            self.bound
        );
        let need = u64::from(self.ranges.cells.top);
        let grow = |buf: &mut wgpu::Buffer, label, bytes, usage, encoder: &mut wgpu::CommandEncoder| {
            let next = storage(gpu, label, bytes, usage);
            encoder.copy_buffer_to_buffer(buf, 0, &next, 0, buf.size());
            *buf = next;
        };
        if need > self.cell_cap {
            let cap = (need + need / 4).max(4096);
            let vertex = wgpu::BufferUsages::VERTEX;
            let storage = wgpu::BufferUsages::empty();
            grow(&mut self.cells, "life cells", cap * 16, vertex, encoder);
            grow(&mut self.original, "plant original motion and model indices", cap * 16, storage, encoder);
            grow(&mut self.cell_keys, "life cell keys", cap * 4, vertex, encoder);
            grow(&mut self.prev_keys, "life cell prev keys", cap * 4, vertex, encoder);
            grow(&mut self.cell_edges, "life cell edges", cap * 4, storage, encoder);
            self.cell_cap = cap;
            moved = true;
            replaced = true;
        }
        let need = u64::from(self.ranges.bins.top);
        if need * 16 > self.bin_cells.size() {
            grow(&mut self.bin_cells, "life bin cells", (need + need / 4).max(4096) * 16, wgpu::BufferUsages::empty(), encoder);
            replaced = true;
        }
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
            replaced = true;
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
            replaced = true;
        }
        let need_from = self.spans.top;
        let c = &mut self.colours;
        if c.row_of.len() as u64 * 4 > c.row_of_buf.size() {
            let cap = (c.row_of.len() as u64 * 3 / 2).max(1024);
            c.row_of_buf = storage(gpu, "life row of key", cap * 4, wgpu::BufferUsages::COPY_DST);
            c.row_of_dirty = Some((0, c.row_of.len()));
            replaced = true;
        }
        let need_rows = c.rows.len() as u32;
        let rows_moved = need_from > c.from_cap || need_rows > c.rows_cap;
        if rows_moved {
            // The captured starts keep their rows; the table moves up and is written again.
            let from_cap = if need_from > c.from_cap {
                (need_from * 3 / 2).max(1024)
            } else {
                c.from_cap
            };
            let rows_cap = if need_rows > c.rows_cap {
                (need_rows * 3 / 2).max(256)
            } else {
                c.rows_cap
            };
            let rows = storage(
                gpu,
                "life colour rows",
                u64::from(from_cap + rows_cap) * 64,
                wgpu::BufferUsages::COPY_DST,
            );
            if c.from_cap > 0 {
                encoder.copy_buffer_to_buffer(&c.rows_buf, 0, &rows, 0, u64::from(c.from_cap) * 64);
            }
            c.rows_buf = rows;
            c.from_cap = from_cap;
            c.rows_cap = rows_cap;
            c.rows_dirty = Some((0, c.rows.len()));
        }
        // The write pass reads the captured sizes from the rows (`walk`).
        if moved || rows_moved {
            self.groups = Some(self.make_groups(gpu));
        }
        if replaced || rows_moved {
            self.pass_groups = Default::default();
        }
    }

    /// The colour table's changed spans into its buffers.
    fn flush_colours(&mut self, staging: &mut Staging) {
        let c = &mut self.colours;
        if let Some((a, b)) = c.row_of_dirty.take() {
            staging.put_at(
                bytemuck::cast_slice(&c.row_of[a..b]),
                &c.row_of_buf,
                a as u64 * 4,
            );
        }
        if let Some((a, b)) = c.rows_dirty.take() {
            staging.put_at(
                bytemuck::cast_slice(&c.rows[a..b]),
                &c.rows_buf,
                (u64::from(c.from_cap) + a as u64) * 64,
            );
        }
        for (slot, v) in self.from_dirty.drain(..) {
            staging.put_at(
                bytemuck::bytes_of(&v),
                &self.offsets,
                u64::from(self.slot_cap + 1 + slot) * 4,
            );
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
        Groups {
            scatter: group(
                &p.scatter,
                "life scatter",
                &[(0, &self.params), (1, &self.instances), (2, &self.upload)],
            ),

        }
    }

    fn needs_batch(&self, dirty: Option<&wgpu::Buffer>) -> bool {
        self.stale || self.colours.row_of_dirty.is_some() || self.colours.rows_dirty.is_some()
            || !self.before.is_empty() || (dirty.is_some() && !self.dirty_bricks.is_empty())
    }

    /// **The expansion**, into `encoder`: this frame's changed records into their slots, the
    /// bricks of every changed instance's old and new footprint and halo into `dirty` (RF-WORLD's dirty
    /// bits, one per brick in u32 words; `None`: not marked), and, when anything changed,
    /// update the affected ranges and resolve their local claims into [`LifeOut`].
    fn expand_batch(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        dirty: Option<&wgpu::Buffer>,
        before: &[(u32, GpuInstance)],
    ) -> Result<()> {
        self.update = PlantUpdate::default();
        let meter = plant_meter::Sample::begin(gpu,encoder,"expand");
        let _p = plant_meter::part("batch_captures");
        let captures = self.plan_captures(before);
        drop(_p);
        let _p = plant_meter::part("batch_plan");
        let work = self.plan_update(before, &captures, dirty.is_some());
        drop(_p);
        let _p = plant_meter::part("batch_record");
        anyhow::ensure!(u64::from(self.ranges.cells.top) <= MAX_DRAWN_CELLS, "plant ranges exceed the visibility index");

        let ups = before.len() as u32;
        self.ensure(gpu, encoder, ups);
        let mut staging = Staging::default();
        if self.revision == 0 {
            staging.put_at(bytemuck::bytes_of(&0x50414745u32), &self.bins, u64::from(self.bricks())*8);
        }
        self.flush_colours(&mut staging);
        // The planner already owns one entry per changed slot. Scatter the final
        // record of each, regardless of how many times it was written before this batch.
        let records: Vec<_> = before.iter().map(|&(slot, _)| self.record(slot)).collect();
        staging.put(bytemuck::cast_slice(&records), &self.upload);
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
            window: (self.timing.fade_s - self.timing.grow_s.max(0.0)).max(0.0),
            jitter: self.timing.jitter,
            colour_fade: self.timing.colour_fade_s,
            slot_cap: self.slot_cap,
            row_base: self.colours.from_cap,
            rows_len: self.colours.rows.len() as u32,
            keys_len: self.colours.row_of.len() as u32,
            captures: captures.len() as u32,
            grow: self.timing.grow_s.max(0.0),
            cells_base: self.lib.heads,
        };
        staging.put(bytemuck::bytes_of(&params), &self.params);
        // A capture runs before scatter. Both read the same batch in the same
        // order, including when only some of the writes retarget a fade.
        let capture_jobs = (!captures.is_empty()).then(|| {
            self.job_buffers.stage(gpu, &mut staging, "life fade captures", bytemuck::cast_slice(&captures))
        });
        let uploaded = staging.bytes.len() + work.upload_bytes();
        plant_meter::storage(uploaded, &[&self.instances, &self.offsets, &self.cells,
            &self.original, &self.cell_keys, &self.prev_keys, &self.cell_edges, &self.bins, &self.bin_cells]);
        staging.record(gpu, encoder)?;
        plant_meter::count("#expand_passes", usize::from(!captures.is_empty()) + usize::from(ups > 0) + usize::from(listed > 0));
        if let Some(jobs) = capture_jobs {
            let group = self.pass_groups.bind(
                gpu,
                &self.pipelines.capture,
                "life capture",
                &[
                    (0, &self.params),
                    (1, &self.instances),
                    (2, &self.upload),
                    (3, &self.lib.buffer),
                    (14, &jobs),
                    (18, &self.colours.row_of_buf),
                    (19, &self.colours.rows_buf),
                ],
            );
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("life capture"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipelines.capture);
            pass.set_bind_group(0, &group, &[]);
            let (x, y) = grid(captures.len() as u32, 1);
            pass.dispatch_workgroups(x, y, 1);
        }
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
        self.dispatch_update(gpu, encoder, work)?;
        if let Some(m) = meter { m.finish(gpu,encoder,self.update.geometry_slots as usize); }
        self.stale = false;
        self.publish_shadow_changes();
        self.revision += 1;
        self.published_slots = self.slots;
        Ok(())
    }

    /// **Fade captures** ("Nothing pops", §2.5): each slot written since the last expansion
    /// whose new record starts a change while the change its old record ran is still under
    /// way (its colour fade or its cells' arrivals and departures: a retarget, of any kind)
    /// gets a region of captured starts: one row per cell of the old record's current shape,
    /// which the new record's previous shape must be (its colour, and its size in `emit.w`),
    /// then the new current shape's cells' sizes, 16 to a row. `capture` fills it with what
    /// each cell shows at the new `t0`, and the new change runs from there. A record that
    /// settles, goes or starts afresh drops its region; one resent within the same change
    /// keeps it. Returns the capture jobs: (slot, the old region's first row plus one or 0,
    /// the new region's first row, index of the new record in the scatter batch).
    fn plan_captures(&mut self, before: &[(u32, GpuInstance)]) -> Vec<[u32; 4]> {
        let fade = self.timing.window();
        let mut jobs = Vec::new();
        let mut frees = Vec::new();
        for (index, &(slot, old)) in before.iter().enumerate() {
            let new = self.record(slot);
            let had = self.captures.get(&slot).copied();
            let live = new.alive() && !settled(&new);
            let same_change = old.alive() && old.id == new.id && new.t0 == old.t0 && same_previous(&new, &old);
            if live && same_change && had.is_some() {
                continue;
            }
            // A return ([`BIT_RETURN`]) runs from its leave, as a retarget.
            let running = old.alive() && old.id == new.id
                && (old.bits & BIT_LEAVING == 0 || new.bits & BIT_RETURN != 0)
                && !settled(&old)
                && fade > 0.0
                && new.t0 < old.t0 + fade;
            let shape_cells = |id: u32| self.shape_cells.get(id as usize).copied().unwrap_or(0);
            // Orphans (`life_expand.wgsl`): at most the old change's leaving cells and the
            // orphans it carried itself; a header row, then two rows each.
            let orphans = if old.alive() && old.bits & BIT_LEAVING == 0 && !settled(&old) {
                let changes_cells = old.shape != old.prev_shape ||
                    !self.models.same_fill(old.shape, old.stand_id(), &old.fill, &old.prev_fill);
                let leaving = if changes_cells { shape_cells(old.prev_shape) } else { 0 };
                leaving + self.orphans.get(&slot).copied().unwrap_or(0)
            } else {
                0
            };
            let cells = shape_cells(old.shape) + shape_cells(new.shape).div_ceil(16) + 1 + 2 * orphans;
            let want = live && running && !same_change && new.prev_shape == old.shape && shape_cells(old.shape) > 0;
            self.emit_touch(slot);
            let prior_motion = self.moving_captures.remove(&slot);
            if prior_motion || (want && ranges::moving(&self.models, &old)) {
                self.force_geometry.insert(slot);
                if want { self.moving_captures.insert(slot); }
            }
            if let Some(h) = had {
                frees.push(h);
                self.captures.remove(&slot);
                self.bound -= u64::from(self.orphans.remove(&slot).unwrap_or(0));
            }
            if want {
                let at = self.spans.alloc(cells);
                self.captures.insert(slot, (at, cells));
                self.orphans.insert(slot, orphans);
                self.bound += u64::from(orphans);
                self.from_dirty.push((slot, at + 1));
                jobs.push([slot, had.map_or(0, |h| h.0 + 1), at, index as u32]);
            } else if had.is_some() {
                self.from_dirty.push((slot, 0));
            }
        }
        // Freed only now, so no region read this time is written this time.
        for (at, n) in frees {
            self.spans.release(at, n);
        }
        jobs
    }

    /// Slots with captured fade starts.
    pub fn captured(&self) -> usize {
        self.captures.len()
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

    /// The last published expansion's revision, without cloning its draw handles.
    pub fn published_revision(&self) -> u64 {
        self.revision
    }

    /// The buffers of the last expansion.
    pub fn out(&self) -> LifeOut {
        LifeOut {
            revision: self.revision,
            picks: self.picks.clone(),
            cells: self.cells.clone(),
            keys: self.cell_keys.clone(),
            prev_keys: self.prev_keys.clone(),
            offsets: self.offsets.clone(),
            slots: self.slots,
            slot_cap: self.slot_cap,
            bins: LifeBins {
                offsets: self.bins.clone(),
                cells: self.bin_cells.clone(),
                bricks: self.bricks(),
            },
            row_of: self.colours.row_of_buf.clone(),
            rows: self.colours.rows_buf.clone(),
            row_base: self.colours.from_cap,
        }
    }

    /// RF-SWITCH 4b (the bench's `plant_cell_count`): copy the last expansion's cell total
    /// (a `u32`) to `dst` at `offset`, in `encoder`'s order, after [`Self::record_expand`].
    pub fn copy_cell_total(&self, encoder: &mut wgpu::CommandEncoder, dst: &wgpu::Buffer, offset: u64) {
        encoder.copy_buffer_to_buffer(&self.offsets, u64::from(self.slots) * 4, dst, offset, 4);
    }

    /// The last expansion read back (tests and diagnostics; waits for the device).
    pub fn read(&self, gpu: &Gpu) -> Result<LifeRead> {
        self.out().read(gpu)
    }
}

impl LifeFeed {
    /// **Every cell's colour row at frame-clock `now`** (`life_colour.wgsl`'s `resolve`):
    /// what the plant pass draws, a fade blended. Tests and diagnostics; records and submits
    /// its own work after the last expansion and waits for the device.
    pub fn resolve_colours(&self, gpu: &Gpu, now: f32) -> Result<Vec<VoxelStyle>> {
        let offsets = read_words(gpu, &self.offsets, u64::from(self.slots + 1) * 4)?;
        let n = (*offsets.last().unwrap_or(&0)).min(self.cell_cap as u32);
        if n == 0 {
            return Ok(Vec::new());
        }
        let c = &self.colours;
        let params = ColourParams {
            now,
            fade: self.timing.colour_fade_s,
            cells: n,
            rows: c.rows.len() as u32,
            keys: c.row_of.len() as u32,
            base: c.from_cap,
            slot_cap: self.slot_cap,
            slots: self.slots,
            ..ColourParams::default()
        };
        let params = filled(
            gpu,
            "life colour params",
            bytemuck::bytes_of(&params),
            wgpu::BufferUsages::UNIFORM,
        )?;
        let out = storage(gpu, "life resolved rows", u64::from(n) * 64, wgpu::BufferUsages::empty());
        let entries = [
            (0, &params),
            (1, &self.cells),
            (2, &self.cell_keys),
            (3, &self.prev_keys),
            (4, &self.instances),
            (5, &c.row_of_buf),
            (6, &c.rows_buf),
            (7, &out),
            (8, &self.offsets),
        ];
        let entries: Vec<_> = entries
            .iter()
            .map(|&(binding, b)| wgpu::BindGroupEntry {
                binding,
                resource: b.as_entire_binding(),
            })
            .collect();
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: Some("life resolve"),
            layout: &self.pipelines.resolve.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut encoder = gpu.encoder("life resolve");
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("life resolve"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipelines.resolve);
            pass.set_bind_group(0, &group, &[]);
            let (x, y) = grid(n, WG);
            pass.dispatch_workgroups(x, y, 1);
        }
        gpu.queue.submit([encoder.finish()]);
        let words = read_words(gpu, &out, u64::from(n) * 64)?;
        Ok(bytemuck::cast_slice::<u32, VoxelStyle>(&words).to_vec())
    }
}

/// Whether two records have the same previous state (what a change starts from).
fn same_previous(a: &GpuInstance, b: &GpuInstance) -> bool {
    a.prev_shape == b.prev_shape
        && a.prev_fill == b.prev_fill
        && a.prev_accent == b.prev_accent
        && (a.look >> 8) & 0xFF == (b.look >> 8) & 0xFF
}

/// A bind group of `pipeline`'s group 0 over these `(binding, buffer)` pairs.
pub(super) fn bind(
    gpu: &Gpu,
    pipeline: &wgpu::ComputePipeline,
    label: &str,
    entries: &[(u32, &wgpu::Buffer)],
) -> wgpu::BindGroup {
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

#[path = "life_planes.rs"]
mod planes;
#[path = "life_draw.rs"]
mod draw;
#[path = "life_cull.rs"]
mod cull;
pub(crate) use cull::CullPipelines;
pub use cull::{ALL_CELLS, CULL_LAPS, CULL_MARGIN, Culled, HiddenPlant, LifeCull, hidden_words, list_room};
pub(crate) use cull::FarInput;
// CULL-SIZE: the counted frame's census composes its cull tests after the cull's source.
pub(crate) use cull::{census_params, cull_source};
// HIDDEN-CULL: the cull of every entry by itself, its inputs and its switch.
pub(crate) use cull::{EntryCulled, EntryInputs, entry_cull_on};
pub use draw::{LifeDraw, LifeWind, ShownCell, probe_shown_cells};
pub use planes::{CanopyOut, EmitOut, GlowParams, glow_terrain_counts};

#[cfg(test)]
#[path = "life_feed_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "render_core/plant_stall_tests.rs"]
mod stall_tests;

#[cfg(test)]
#[path = "render_core/plant_split_tests.rs"]
mod split_tests;

#[cfg(test)]
#[path = "render_core/plant_pool_tests.rs"]
mod pool_tests;

#[cfg(test)]
#[path = "render_core/plant_pool_independent.rs"]
mod pool_independent;

#[cfg(test)]
#[path = "life_claim_tests.rs"]
mod claim_tests;

#[cfg(test)]
#[path = "life_outline_tests.rs"]
mod outline_tests;

#[cfg(test)]
#[path = "life_cycle_tests.rs"]
mod cycle_tests;

// Published old/new footprints since the shadow consumer last acknowledged a revision.
// The Arc identifies the world even when its shape library or its GPU buffers grow.
#[derive(Default, Debug)]
pub(crate) struct ShadowChanges {
    acknowledged: Option<u64>,
    pages: BTreeSet<u32>,
}

pub(crate) type ShadowJournal = std::sync::Arc<std::sync::OnceLock<std::sync::Mutex<ShadowChanges>>>;

/// One row per fading brick, held across frames. Only gathering a new publication
/// uses the index. All these pages queue at the same stamp, in any order.
#[derive(Default)]
pub(crate) struct ShadowFades {
    by_brick: Vec<u32>,
    pages: Vec<(u32, f32)>,
}

impl ShadowFades {
    pub(crate) fn clear(&mut self) {
        self.pages.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    fn begin(&mut self, bricks: u32) {
        self.clear();
        if self.by_brick.len() != bricks as usize {
            self.by_brick = vec![u32::MAX; bricks as usize];
        }
    }

    fn add(&mut self, id: u32, end: f32) {
        // An old index can point into a different publication or a compacted list.
        // Check the row's ID too, so clearing the list never has to clear the grid.
        let index = &mut self.by_brick[id as usize];
        if let Some((brick, until)) = self.pages.get_mut(*index as usize)
            && *brick == id
        {
            *until = until.max(end);
        } else {
            *index = self.pages.len() as u32;
            self.pages.push((id, end));
        }
    }

    /// Queue once more on the step that lands the last change in a brick.
    pub(crate) fn step(&mut self, clock: f32, mut queue: impl FnMut(u32)) {
        self.pages.retain(|&(id, end)| {
            queue(id);
            end > clock
        });
    }
}

#[cfg(test)]
mod shadow_fades_tests {
    use super::ShadowFades;

    fn queued(fades: &mut ShadowFades, clock: f32) -> Vec<u32> {
        let mut pages = Vec::new();
        fades.step(clock, |id| pages.push(id));
        pages.sort_unstable();
        pages
    }

    #[test]
    fn overlapping_halos_queue_once_through_the_last_end_including_zero() {
        let mut fades = ShadowFades::default();
        fades.begin(8);
        for (halo, end) in [([0, 3], -1.), ([3, 7], 0.), ([7, 3], -2.)] {
            for id in halo { fades.add(id, end); }
        }
        assert_eq!(queued(&mut fades, -1.), [0, 3, 7]);
        assert_eq!(queued(&mut fades, -0.5), [3, 7]);
        assert_eq!(queued(&mut fades, 0.), [3, 7]);
        assert!(fades.is_empty());
    }

    #[test]
    fn new_publications_replace_expired_reordered_and_restarted_fades() {
        let mut fades = ShadowFades::default();
        fades.begin(8);
        fades.add(3, 1.);
        fades.add(6, 10.);
        assert_eq!(queued(&mut fades, 2.), [3, 6]);

        // Brick 3's old index now points at 6. Brick 6's new fade ends earlier.
        fades.begin(8);
        fades.add(6, 3.);
        fades.add(3, 4.);
        assert_eq!(queued(&mut fades, 3.), [3, 6]);
        assert_eq!(queued(&mut fades, 3.5), [3]);
        fades.clear();
        assert!(queued(&mut fades, 3.5).is_empty());

        fades.begin(1);
        fades.add(0, 1.);
        fades.begin(23);
        fades.add(22, 0.);
        assert_eq!(queued(&mut fades, 0.), [22]);
    }
}

impl LifeFeed {
    pub(crate) fn shadow_inputs(&self) -> (&ShadowJournal, u64, &wgpu::Buffer) {
        (&self.shadow_changes, self.revision, &self.instances)
    }

    fn publish_shadow_changes(&self) {
        for journal in [&self.shadow_changes, &self.far_changes] {
            if let Some(track) = journal.get() {
                track.lock().expect("published shadow changes").pages.extend(&self.update.claim_pages);
            }
        }
    }

    /// FAR-COVER-2: the far blocks' journal and the published revision.
    pub(crate) fn far_inputs(&self) -> (&ShadowJournal, u64) {
        (&self.far_changes, self.revision)
    }

    /// FAR-COVER-2: the bricks whose claims were resolved since `previous` (the revision the
    /// far blocks last took), or `None` when the far blocks must start over (first use, or
    /// a revision they never saw).
    pub(crate) fn far_changes(&self, previous: Option<u64>) -> Option<BTreeSet<u32>> {
        let mut track = self.far_changes.get_or_init(Default::default).lock().expect("published far changes");
        let complete = previous.is_some() && previous == track.acknowledged;
        let pages = std::mem::take(&mut track.pages);
        track.acknowledged = Some(self.revision);
        complete.then_some(pages)
    }

    /// FAR-COVER-2: the brick grid (bricks of 8³ voxels a side).
    pub(crate) fn brick_grid(&self) -> (u32, u32, u32) {
        self.brick_grid
    }

    pub(crate) fn shadow_changes(&self, previous: Option<u64>) -> Option<BTreeSet<u32>> {
        let mut track = self.shadow_changes.get_or_init(Default::default).lock().expect("published shadow changes");
        let complete = previous.is_some() && previous == track.acknowledged;
        let pages = std::mem::take(&mut track.pages);
        track.acknowledged = Some(self.revision);
        complete.then_some(pages)
    }

    /// Only active transition footprints can change cached coverage between publications.
    pub(crate) fn shadow_fades(&self, excluded: u32, out: &mut ShadowFades) {
        if self.changing.is_empty() {
            out.clear();
            return;
        }
        out.begin(self.bricks());
        for (&slot, &t0) in &self.changing {
            if excluded != 0 {
                let species = (self.record(slot).bits >> SPECIES_SHIFT) & 255;
                if species < 32 && excluded & (1 << species) != 0 { continue; }
            }
            let end = t0 + self.timing.fade_s;
            self.ranges.each_halo(slot, |id| out.add(id, end));
        }
    }

    /// Count expanded cells and winning cell claims per species in the published feed.
    /// Only a headless diagnostic reads the page directory back from the GPU.
    pub fn shadow_species_counts(&self, gpu: &Gpu, volume: &[crate::voxel::VoxelTexel], sun: [f32; 3]) -> Result<Vec<[u64; 3]>> {
        let offsets = read_words(gpu, &self.offsets, self.offsets.size())?;
        let pages = read_words(gpu, &self.bins, u64::from(self.bricks()) * 8)?;
        let entries = read_words(gpu, &self.bin_cells, u64::from(pages.iter().copied().max().unwrap_or(0)) * 16)?;
        let cells = read_words(gpu, &self.cells, self.cells.size())?;
        let (w,h,d) = self.dims;
        let texel = |x: i32, y: i32, z: i32| {
            if !(0..h as i32).contains(&y) || (!self.wrap_z && !(0..d as i32).contains(&z)) { return [0;4]; }
            volume[((z.rem_euclid(d as i32) as u32*h+y as u32)*w+x.rem_euclid(w as i32) as u32) as usize].0
        };
        let dx = (sun[0]>0.) as i32 - (sun[0]<0.) as i32;
        let dz = (sun[2]>0.) as i32 - (sun[2]<0.) as i32;
        let mut counts = vec![[0;3]; 256];
        let species = |slot| ((self.record(slot).bits >> SPECIES_SHIFT) & 255) as usize;
        for slot in 0..self.published_slots {
            counts[species(slot)][0] += u64::from(offsets[(2*self.slot_cap+1+slot) as usize]);
        }
        for page in pages.chunks_exact(2) {
            for entry in entries[page[0] as usize*4..page[1] as usize*4].chunks_exact(4) {
                if entry[1] & 64 == 0 { continue; }
                let count = &mut counts[species(entry[0] >> 12)];
                count[1] += 1;
                let idx = entry[2] as usize*4;
                let pos = cells[idx];
                let (x,y,z) = ((pos & 4095) as i32, ((pos >> 12) & 1023) as i32,(pos >> 22) as i32);
                let v = texel(x,y,z);
                let part = entry[1] & 7;
                let crown = matches!(part,2|3) && cells[idx+3] & (1<<30) == 0;
                let lets = (crate::cord::cell_hash(x,y,z,32) & 65535) as f32 / 65536. < (v[2] >> 4) as f32 / 15.;
                let buried = texel(x,y+1,z)[0]&3 != 0 && (dx == 0 || texel(x+dx,y,z)[0]&3 != 0)
                    && (dz == 0 || texel(x,y,z+dz)[0]&3 != 0);
                if v[0]&3 == 0 && !buried && (part == 1 || (crown && !lets)) { count[2] += 1; }
            }
        }
        Ok(counts)
    }

    pub(crate) fn shadow_pages(&self) -> impl Iterator<Item = u32> + '_ {
        self.ranges.pages.keys().copied()
    }

    pub(crate) fn shadow_page_capacity(&self, brick: u32, excluded: u32) -> u32 {
        self.ranges.pages.get(&brick).map_or(0, |p| {
            let eligible = excluded == 0 || p.stands.iter().any(|&slot| {
                let species = (self.record(slot).bits >> SPECIES_SHIFT) & 255;
                species >= 32 || excluded & (1 << species) == 0
            });
            if eligible { p.range.capacity } else { 0 }
        })
    }
}
