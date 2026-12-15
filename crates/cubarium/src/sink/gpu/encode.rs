//! RENDER-FEED (RF-ENCODE): **the encoder**. The pack thread's end-state job
//! (`design/render-feed-plan-2026-11-01.md` §1.2, §2, §5): from one world version it sends
//! only what changed, as lists a GPU-resident world applies.
//!
//! - **Lanes** (§5.1): material records from the terrain edit log ([`MaterialFeed`]), and the
//!   session's water and pore records ([`FieldDelta`]) passed through.
//! - **Marks** (§2.6): ground marks, the vine and carcasses as mark words, diffed against the
//!   encoder's shadow (cell → word). Ground marks and the vine come from a [`Stands`] that
//!   stamps marks only ([`Stands::set_marks_only`]); carcasses from [`Animals`]. The 256-slot
//!   [`Palette`] serves marks alone.
//! - **Instances** (§2.2, §5.2): one [`Instance`] per drawn stand, in a slot stable for its
//!   life ([`Slots`]), sent when what it draws moved. A change keeps the previous state and
//!   its start time `t0` so the GPU fades between them; once the fade window has passed a
//!   settled record follows. A gone stand is sent leaving, and removed (its slot freed) only
//!   after its fade.
//! - **Shapes** (§5.2): [`ShapeLib`], every model step, variant and foliage state, plus
//!   shapes made on first use: a dressed fruit, and a plant beneath drawn in front of the
//!   trunk over it (RENDER-UNDER).
//! - **Colour rows** (§2.5): one per `ModelKey` index an instance can draw, filled on first
//!   use with the colours `Stands::model_style` paints ([`crate::voxel::stand::model_colours`]).
//!
//! **The contract with RF-LIFE.** [`Instance`], [`ShapeCell`], [`KeyLayout`] and the packing
//! helpers mirror `crates/cubarium-gpu/src/wgpu_backend/life_feed.rs` at commit `520a5203`
//! (branch `rf-life`): `GpuInstance` (:67-89), `split_id` (:102), `pack_anchor` (:107),
//! `fill_q24` (:114), `accent_q24` (:126), `pack_look` (:137), `pack_disc` (:146), `ShapeCell`
//! (:159), `KeyLayout` (:171) and `ShapeLib::push(cells, top, fruit)` (:226). [`ShapeLib`]
//! holds each shape as exactly `push`'s three arguments, in id order, so RF-SWITCH pushes them
//! in order and the ids agree; an [`Instance`] casts to a `GpuInstance` byte for byte.
//!
//! [`FeedImage`] applies [`Encoded`] packets on the CPU, as a receiver would: the tests'
//! stand-in for the GPU world.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use bytemuck::{Pod, Zeroable};
use rayon::prelude::*;
use rustc_hash::{FxHashMap, FxHashSet};

use cubarium_gpu::voxel::{PART_ANIMAL_INTERIM, PART_NONE, VoxelStaging};
use cubarium_voxel::VoxelView;
use cubarium_voxel_fauna::FaunaView;
use cubarium_voxel_flora::{FaceLayer, FloraView, MAX_FOLIAGE_LAYERS, Site, Species, Stand};

use crate::present::srgb_linear;
use crate::voxel::animal::Animals;
use crate::voxel::candle::Candle;
use crate::voxel::colour_fade::VineFades;
use crate::voxel::glow_ease::{self, Ease, GlowEase, Kind as EaseKind, Target as EaseTarget};
use crate::voxel::model::{self, ModelCell, ModelLibrary, Tag};
use crate::voxel::plant_motion::{GrowOrder, PlantConfig};
use crate::voxel::stand::{self, ModelKey, Part, Stands};
use crate::voxel::textures::SpeciesFaces;
use crate::voxel::{Lighting, VoxelConfig, appearance, colours, vine};

use cubarium_gpu::wgpu_backend::mesh_core::MeshPrep;
use cubarium_gpu::wgpu_backend::mesh_core::mesher::{ChunkMesh, class_of};

use super::feed::{FieldDelta, Lane, MaterialFeed, merge_by_cell, src_of};
use super::snapshot::PackSnapshot;
use super::snapshot::flora_changes::{FloraReader, FloraSince, FloraStamp, StandChanges};
use super::super::palette::{Palette, StyleKey, key_bits};
use super::{emit_key, role_of};

/// STEP3-ENCODE: the sparse walk from a snapshot's flora description.
#[path = "encode_changes.rs"]
mod changes;
pub use changes::Visits;

// --- the RF-LIFE contract (life_feed.rs at 520a5203) -------------------------------------

/// Foliage layers an instance carries fills for (life_feed.rs:29).
pub const LAYERS: usize = 4;
const _: () = assert!(LAYERS == MAX_FOLIAGE_LAYERS);
/// A fill that keeps every cell (life_feed.rs:31).
pub const FULL: u32 = 1 << 24;
/// [`Instance::bits`]: the quarter turn, bits 0–1 (life_feed.rs:36).
pub const BIT_QUARTER: u32 = 3;
/// [`Instance::bits`]: the stand is drawn (life_feed.rs:38).
pub const BIT_ALIVE: u32 = 1 << 2;
/// [`Instance::bits`]: the whole stand is leaving (life_feed.rs:40).
pub const BIT_LEAVING: u32 = 1 << 3;
/// [`Instance::bits`]: draw as it stands, nothing arriving or leaving (life_feed.rs:42).
pub const BIT_SETTLED: u32 = 1 << 4;
/// [`Instance::bits`]: the species index, bits 8–15 (life_feed.rs:44).
pub const SPECIES_SHIFT: u32 = 8;
/// life_feed.rs `ORDER_SHIFT`: the stand's place in the CPU stamp's order (its site's `y`,
/// then its face layer), beside `site`'s `x` and `z`.
pub const ORDER_SHIFT: u32 = 16;

/// life_feed.rs `pack_order`: a stand's order bits, `Stands::place`'s stand order (by site,
/// then `Stand::place`), so the GPU's claim gives a tie between two stands' cells of one rank
/// to the later stand, as the stamp does.
pub fn pack_order(stand: &Stand) -> u32 {
    ((stand.site.y & 4095) | (stand.place.index() as u32 & 3) << 12) << ORDER_SHIFT
}
/// [`Instance::prev_shape`] of a stand that had no previous shape: every cell arrives.
pub const NO_SHAPE: u32 = u32::MAX;

/// **One stand, as the GPU draws it**: `GpuInstance` (life_feed.rs:46-89), field for field
/// and with its packing. See that type's doc for each field.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Instance {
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

const _: () = assert!(std::mem::size_of::<Instance>() == 128);

impl Instance {
    pub fn stand_id(&self) -> u64 {
        u64::from(self.id[0]) | u64::from(self.id[1]) << 32
    }

    pub fn alive(&self) -> bool {
        self.bits & BIT_ALIVE != 0
    }

    pub fn leaving(&self) -> bool {
        self.bits & BIT_LEAVING != 0
    }
}

/// life_feed.rs:102.
pub fn split_id(id: u64) -> [u32; 2] {
    [id as u32, (id >> 32) as u32]
}

/// life_feed.rs:107.
pub fn pack_anchor(x: u32, y: u32, z: u32) -> u32 {
    (x & 4095) | (y & 1023) << 12 | (z & 1023) << 22
}

/// life_feed.rs:114: `keeps(.., f)` is exactly `threshold < fill_q24(f)` over 24 bits.
pub fn fill_q24(f: f64) -> u32 {
    if !(f > 0.0) {
        0
    } else if f >= 1.0 {
        FULL
    } else {
        ((f * f64::from(FULL)).ceil() as u32).min(FULL)
    }
}

/// life_feed.rs:126.
pub fn accent_q24(ripe: f64, fruit: bool, ripe_at: f64) -> u32 {
    if fruit {
        fill_q24(ripe)
    } else if ripe >= ripe_at {
        FULL
    } else {
        0
    }
}

/// life_feed.rs:137: one colour state's byte of [`Instance::look`].
pub fn pack_look(wilt: u8, lip: u8, cured: bool, crop_ripe: bool) -> u32 {
    u32::from(wilt & 15) | u32::from(lip & 3) << 4 | u32::from(cured) << 6 | u32::from(crop_ripe) << 7
}

/// life_feed.rs:146.
pub fn pack_disc(cell: u16, t_1024: u16, reach: u32, r2: u32) -> [u32; 2] {
    [u32::from(cell) | u32::from(t_1024.min(2047)) << 16, (reach & 0xFFF) | (r2 & 0xF_FFFF) << 12]
}

/// One cell of a shape: life_feed.rs:159's `ShapeCell`. `tag` is [`Tag::to_byte`]; `rank`
/// its place in the plant's grow order ([`GrowOrder`]) as a fraction of `u16::MAX`, 0 first
/// to arrive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShapeCell {
    pub offset: [i32; 3],
    pub tag: u8,
    pub material: u8,
    pub rank: u16,
}

/// life_feed.rs:171's `KeyLayout`: what `ModelKey::index` is built of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyLayout {
    pub materials: u32,
    pub bands: u32,
    pub wilt_levels: u32,
    pub warm: u8,
    pub lip_material: u8,
}

impl KeyLayout {
    /// This build's.
    pub fn current() -> KeyLayout {
        KeyLayout {
            materials: model::PALETTE.len() as u32,
            bands: u32::from(colours::BANDS),
            wilt_levels: u32::from(model::WILT_LEVELS),
            warm: model::WARM,
            lip_material: model::named_index("p2"),
        }
    }
}

// --- shapes --------------------------------------------------------------------------------

/// One shape, as `ShapeLib::push` (life_feed.rs:226) takes it: its cells, its top (the
/// highest `dy` of the full state, which every state of it bands by) and a dressed fruit's
/// `(base, top)` ramp.
#[derive(Clone, Debug, PartialEq)]
pub struct ShapeDef {
    pub cells: Vec<ShapeCell>,
    pub top: i32,
    pub fruit: Option<(i32, i32)>,
}

/// What a shape is of.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum ShapeKey {
    /// A baked model's step, variant and foliage state.
    Model { species: u8, step: u32, variant: u32, state: u32 },
    /// A shape with a fruit dressed on ([`crate::voxel::fruit::dress`]); the draw's `ripe`
    /// is a colour, not a shape, and is always `false` here.
    Dressed { base: u32, draw: crate::voxel::fruit::FruitDraw },
    /// A plant beneath (`FaceLayer::Under`) at quarter `quarter`, its cells inside the trunk
    /// of the plant over it (`over` at `over_quarter`) moved in front of it.
    Under { base: u32, quarter: u8, over: u32, over_quarter: u8 },
    /// RF-SWITCH: a dev glyph (a stand whose species has no model): its cells as
    /// `stand::parts_of_in` places them, `(offset from the anchor, tag byte)`.
    Glyph(Box<[([i32; 3], u8)]>),
}

/// **The shape library** (§5.2), as RF-LIFE's `ShapeLib` is pushed: [`ShapeLib::shapes`] in id
/// order. Built whole from the models ([`ShapeLib::from_models`]); shapes made on first use
/// are appended.
#[derive(Clone, Debug)]
pub struct ShapeLib {
    pub keys: KeyLayout,
    pub shapes: Vec<ShapeDef>,
    index: FxHashMap<ShapeKey, u32>,
    /// FINE-PLANTS: each shape's key, by id (what a fine plant reads its model from).
    by_id: Vec<ShapeKey>,
    order: GrowOrder,
    /// The dev glyphs' shapes: their rows take the species' glyph colours.
    glyphs: FxHashSet<u32>,
}

impl ShapeLib {
    /// Every plant model's steps, variants and foliage states, in species, step, variant and
    /// state order; ranks by `order`. Fails if a cell lies past the GPU's packing (±511 in
    /// `x` and `z`, ±2047 in `y`).
    pub fn from_models(lib: &ModelLibrary, order: GrowOrder) -> Result<ShapeLib> {
        let mut out = ShapeLib { keys: KeyLayout::current(), shapes: Vec::new(), index: FxHashMap::default(), by_id: Vec::new(), order, glyphs: FxHashSet::default() };
        for &species in Species::ALL.iter() {
            let Some(m) = lib.plant(species) else { continue };
            for (step, st) in m.steps.iter().enumerate() {
                for variant in 0..st.variants.len() {
                    let full = &st.variants[variant];
                    let top = top_of(full);
                    for state in 0..1 + st.states.len() {
                        let Some(cells) = st.cells(variant, state) else { continue };
                        let key = ShapeKey::Model {
                            species: species.index() as u8,
                            step: step as u32,
                            variant: variant as u32,
                            state: state as u32,
                        };
                        let def = shape_def(cells, top, None, order);
                        out.insert(key, def)?;
                    }
                }
            }
        }
        Ok(out)
    }

    /// Shapes held.
    pub fn len(&self) -> usize {
        self.shapes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    fn insert(&mut self, key: ShapeKey, def: ShapeDef) -> Result<u32> {
        for c in &def.cells {
            let [dx, dy, dz] = c.offset;
            if !(-511..=511).contains(&dx) || !(-2047..=2047).contains(&dy) || !(-511..=511).contains(&dz) {
                bail!("shape cell offset {:?} is past the GPU's packing (±511, ±2047, ±511)", c.offset);
            }
        }
        let id = self.shapes.len() as u32;
        self.shapes.push(def);
        self.by_id.push(key.clone());
        self.index.insert(key, id);
        Ok(id)
    }

    /// FINE-PLANTS: the baked model (species index, step, variant, foliage state) shape `id`
    /// is drawn from and the fruit dressed on it; FINE-PLANTS-2: for a plant beneath moved in
    /// front of a trunk (RENDER-UNDER), the plant over it (its baked model, by the same walk) and
    /// both quarters. `None` for a dev glyph or an id past the library.
    pub fn fine_shape(&self, mut id: u32) -> Option<FineShape> {
        let mut fruit = None;
        let mut under = None;
        for _ in 0..8 {
            match self.by_id.get(id as usize)? {
                ShapeKey::Model { species, step, variant, state } => {
                    return Some(FineShape { model: (*species, *step, *variant, *state), fruit, under });
                }
                ShapeKey::Dressed { base, draw } => {
                    fruit = fruit.or(Some(*draw));
                    id = *base;
                }
                ShapeKey::Under { base, quarter, over, over_quarter } => {
                    if under.is_none() {
                        under = Some((self.fine_shape(*over)?.model, *over_quarter, *quarter));
                    }
                    id = *base;
                }
                ShapeKey::Glyph(_) => return None,
            }
        }
        None
    }

    fn get(&self, key: &ShapeKey) -> Option<u32> {
        self.index.get(key).copied()
    }
}

/// FINE-PLANTS: what [`ShapeLib::fine_shape`] reads off a shape: its baked model (species index,
/// step, variant, foliage state), the fruit dressed on it, and for a plant beneath, the baked
/// model of the plant over it, that plant's quarter and its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FineShape {
    pub model: (u8, u32, u32, u32),
    pub fruit: Option<crate::voxel::fruit::FruitDraw>,
    pub under: Option<((u8, u32, u32, u32), u8, u8)>,
}

impl ShapeLib {

    /// The shape's cells back as model cells (unturned offset, tag, material).
    fn model_cells(&self, id: u32) -> Vec<ModelCell> {
        self.shapes[id as usize]
            .cells
            .iter()
            .map(|c| ModelCell { offset: c.offset, material: c.material, tag: Tag::from_byte(c.tag).unwrap_or(Tag::Fruit) })
            .collect()
    }
}

/// The highest `dy` of a model's cells.
fn top_of(cells: &[ModelCell]) -> i32 {
    cells.iter().map(|m| m.offset[1]).max().unwrap_or(0)
}

/// A shape from model cells, ranked by `order`: root up by `dy` over the top, or out from
/// the axis by the horizontal distance over the widest cell's.
fn shape_def(cells: &[ModelCell], top: i32, fruit: Option<(i32, i32)>, order: GrowOrder) -> ShapeDef {
    let radius = cells
        .iter()
        .map(|m| f64::from(m.offset[0] * m.offset[0] + m.offset[2] * m.offset[2]).sqrt())
        .fold(0.0, f64::max);
    let cells = cells
        .iter()
        .map(|m| {
            let r = match order {
                GrowOrder::RootUp => {
                    if top > 0 { f64::from(m.offset[1].clamp(0, top)) / f64::from(top) } else { 0.0 }
                }
                GrowOrder::CentreOut => {
                    let d = f64::from(m.offset[0] * m.offset[0] + m.offset[2] * m.offset[2]).sqrt();
                    if radius > 0.0 { d / radius } else { 0.0 }
                }
            };
            ShapeCell {
                offset: m.offset,
                // A dressed plate's tag byte (0x50) is not a file tag; `Tag::to_byte` gives it.
                tag: m.tag.to_byte(),
                material: m.material,
                rank: (r.clamp(0.0, 1.0) * f64::from(u16::MAX)).round() as u16,
            }
        })
        .collect();
    ShapeDef { cells, top, fruit }
}

// --- marks ---------------------------------------------------------------------------------

/// Mark word bits (§5.1): bits 0–5 the texel's `r` bits 2–7 (part class, then glyph), 8–15
/// `b`, 16–23 `a`, and the flags.
pub const MARK_PRESENT: u32 = 1 << 24;
/// An animal's stamp: it beats a plant in its cell (a carcass).
pub const MARK_OVER_PLANTS: u32 = 1 << 25;
/// A part whose `b` (the plant byte) the canopy sets: the lit tier's ground marks and vine
/// cells.
pub const MARK_B_CANOPY: u32 = 1 << 26;

/// A mark word from a texel's `r`, `b` and `a` bytes and flags.
#[inline]
pub fn mark_word(r: u8, b: u8, a: u8, flags: u32) -> u32 {
    u32::from(r >> 2) | u32::from(b) << 8 | u32::from(a) << 16 | MARK_PRESENT | flags
}

/// A mark's part class (the texel's `r` bits 2–4).
#[inline]
pub fn mark_part(word: u32) -> u8 {
    (word & 7) as u8
}

/// A mark's style slot or vine tile byte (`a`).
#[inline]
pub fn mark_a(word: u32) -> u8 {
    (word >> 16) as u8
}

/// **One list of mark records** (§5.1): `cells` in texture order, unique and ascending, each
/// with its word; a word of 0 deletes. `whole`: the receiver clears every mark first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MarkList {
    pub cells: Vec<u32>,
    pub words: Vec<u32>,
    pub whole: bool,
}

impl MarkList {
    pub fn is_empty(&self) -> bool {
        !self.whole && self.cells.is_empty()
    }

    /// **Take in `newer`**, the next version's marks (§5.4): what applying `self` then
    /// `newer` gives. A whole `newer` replaces; else the records merge by cell, the newer
    /// winning, and a whole list drops its deletions (it clears every mark first).
    pub fn merge(&mut self, newer: MarkList) {
        if newer.whole || self.cells.is_empty() && !self.whole {
            *self = newer;
            return;
        }
        if !newer.cells.is_empty() {
            let (cells, words) = merge_by_cell(&self.cells, &self.words, &newer.cells, &newer.words);
            self.cells = cells;
            self.words = words;
        }
        if self.whole {
            let mut k = 0;
            for i in 0..self.cells.len() {
                if self.words[i] != 0 {
                    self.cells[k] = self.cells[i];
                    self.words[k] = self.words[i];
                    k += 1;
                }
            }
            self.cells.truncate(k);
            self.words.truncate(k);
        }
    }
}

/// **Records one list may carry** (§4.5): a lane, the marks or the instance changes past
/// this go whole from the encoder's image ([`Encoded::cap`]).
pub const LIST_CAP: usize = 1 << 22;

/// **The encoder's image of each kind**, at its newest version: what a list past the cap
/// is replaced with ([`Encoded::cap`]). `None`: no image (the list stays a list).
pub trait WholeImages {
    fn material(&self) -> Option<Lane>;
    fn water(&self) -> Option<Lane>;
    fn pore(&self) -> Option<Lane>;
    /// Every mark, whole.
    fn marks(&self) -> Option<MarkList>;
    /// Every instance (slot ascending) and the whole slot → stand map.
    fn instances(&self) -> Option<(Vec<Instance>, Vec<(u32, u64)>)>;
}

// --- the packet ----------------------------------------------------------------------------

/// **The glow the instances do not carry** (§1.2's vine fades and mark emitters, RF-SWITCH
/// 3), as of one version: the presenter evaluates it on the frame clock each frame
/// ([`MarkGlow::at`]) into `LifeFeed::mark_emitters` (the glow's sources) and
/// `LifeFeed::vine_fades` (the emitter table's entries). The packer's own sources, ported:
/// `glow_delta`'s and `ease_step`'s emitters less the stands' (the instances'), and its
/// `VineFades`.
#[derive(Clone, Debug, Default)]
pub struct MarkGlow {
    /// The world's width and height (texture index to voxel).
    pub dims: (u32, u32),
    /// Steady sources, each a voxel and its emissive colour in linear light: the carcasses', and without GLOW-EASE the marks' and the vines' own.
    pub steady: Vec<([u32; 3], [f32; 3])>,
    /// GLOW-EASE: the mark emitters on their ramps (vine flowers, tiled and plain), by
    /// texture index.
    pub ease: Option<GlowEase>,
    /// Each vine cell part way through a tile swap (GLOW-EASE round 2).
    pub vines: VineFades,
}

impl MarkGlow {
    /// At frame-clock `now`: the glow's sources (every steady one, then each eased one at
    /// its ramp) and the emitter table's entries (each eased emitter's colour and on share,
    /// each swapping vine cell's old tile and the share of it still shown), in cell order,
    /// as `Packer::emit_cells` gives them.
    pub fn at(&self, now: f64) -> (Vec<([u32; 3], [f32; 3])>, Vec<cubarium_gpu::voxel::EmitCell>) {
        use cubarium_gpu::voxel::EmitCell;
        let (w, h) = (self.dims.0.max(1), self.dims.1.max(1));
        let xyz = |cell: u32| [cell % w, (cell / w) % h, cell / (w * h)];
        let mut sources = self.steady.clone();
        let mut cells = Vec::new();
        if let Some(e) = &self.ease {
            e.each(now, |cell, rgb, on| {
                sources.push((xyz(cell), rgb));
                cells.push(EmitCell::emitter(cell, rgb, on));
            });
            cells.sort_unstable_by_key(|c| c.cell);
        }
        if !self.vines.is_empty() {
            let emitters = cells.len();
            self.vines.each(now, |cell, tile, share| match cells[..emitters].binary_search_by_key(&cell, |c| c.cell) {
                Ok(at) => cells[at].vine = Some((tile, share)),
                Err(_) => cells.push(EmitCell { vine: Some((tile, share)), ..EmitCell::none(cell) }),
            });
            cells.sort_unstable_by_key(|c| c.cell);
        }
        (sources, cells)
    }
}

/// **What one world version sends** (§1.2, §5).
#[derive(Clone, Debug, Default)]
pub struct Encoded {
    /// The world tick it is of.
    pub tick: u64,
    /// Everything below is whole: the receiver starts again from it (a load, an install).
    pub whole: bool,
    /// Lanes (§5.1): material from the edit log; water and pore passed through.
    pub material: Lane,
    pub fields: FieldDelta,
    /// Mark records (§2.6), carcasses among them with [`MARK_OVER_PLANTS`].
    pub marks: MarkList,
    /// The mark style table, all 256 slots, when it moved (a slot's [`StyleKey`]).
    pub styles: Option<Vec<Option<StyleKey>>>,
    /// The frame-clock second the records' `t0` count from: the GPU's f32 clock is the
    /// frame clock less this ([`Encoder::rebase`]).
    pub epoch: f64,
    /// Where the terrain moved (the sky-cut's boxes, one per 8³ brick column of material
    /// records; whole past 4096 or with a whole lane), from the material records.
    pub(crate) boxes: super::CoreTerrain,
    /// Instance upserts, by slot ascending; removals (§5.2), whose slots are free after.
    /// `instances_whole`: the receiver clears every instance and the slot map first (a
    /// whole packet, or a list past [`LIST_CAP`]).
    pub upserts: Vec<Instance>,
    pub removes: Vec<u32>,
    pub instances_whole: bool,
    /// The slot → stand id additions (picks map a slot back to its stand).
    pub slots: Vec<(u32, u64)>,
    /// New shapes: [`ShapeLib::shapes`] from id `shapes_from` on, in order.
    pub shapes_from: u32,
    pub shapes: Vec<ShapeDef>,
    /// New colour rows: `(ModelKey index, row)`.
    pub rows: Vec<(u32, StyleKey)>,
    /// The glow the instances do not carry, as of this version (`None`: unlit).
    pub glow: Option<Arc<MarkGlow>>,
    /// Stands with no baked model: not drawn as instances (dev-mode glyph stands).
    pub unmodelled: usize,
    /// Marks drawn with style slot 0 because the mark palette was full.
    pub style_overflow: u64,
    /// Milliseconds of this version's encode: marks, instances, then shapes and glow.
    pub laps: [f64; 3],
    /// RF-SWITCH 4b: the mark walk's own laps, milliseconds: the stand and carcass rebuild,
    /// gathering the candidate cells, judging them (on the pool), applying the moved ones,
    /// and updating the fine vine source.
    pub mark_laps: [f64; MARK_LAPS],
    /// STEP3-ENCODE: **what moved in each upserted slot** (one entry a slot, by slot
    /// ascending; [`change`]'s bits and the record's boxes before and after), for a receiver
    /// that rebuilds only what moved. The removals are the tombstones ([`Encoded::freed`]
    /// boxes them). Always empty with `instances_whole`: the receiver drops everything it
    /// held and rebuilds from the upserts whole, so a per-slot list would tell it nothing.
    pub changes: Vec<SlotChange>,
    /// STEP3-ENCODE: **what each removed slot held**: one `(slot, box)` a removal, by slot
    /// ascending, the box holding every cell the receiver held in that slot before this
    /// packet (`None`: no cells). Empty with `instances_whole`.
    pub freed: Vec<(u32, Option<CellBounds>)>,
    /// STEP3-ENCODE: the flora fills these instances are encoded from (`None`: encoded from
    /// a live view, or merged with such a packet).
    pub flora: Option<FloraTag>,
    /// STEP3-ENCODE: whether the instances came from the sparse walk, and its counts (the
    /// full walk counts every stand as listed).
    pub sparse: bool,
    pub visits: Visits,
    /// STEP3-ENCODE: the air voxels the vine tiles were judged again at when they moved
    /// locally (`None`: redrawn whole, unmoved, or no tile layer).
    pub vine_voxels: Option<usize>,
}

/// STEP3-ENCODE: the bits of a [`SlotChange`].
pub mod change {
    /// The cells it draws may differ: a new record (a new slot, a stand drawn again), its
    /// shape, anchor or turn, or a fill or accent that keeps a different set of its cells
    /// (a crossing that moves no kept cell is [`APPEARANCE`] alone).
    pub const GEOMETRY: u8 = 1;
    /// Its colour state or accent fill moved (the cells did not).
    pub const APPEARANCE: u8 = 2;
    /// Its canopy discs (column transmission) or emission curve moved.
    pub const LIGHT: u8 = 4;
    /// Its site or wind moved (sway only).
    pub const MOTION: u8 = 8;
    /// Its fade ended: previous := current (the previous-only cells are gone).
    pub const SETTLED: u8 = 16;
    /// It began leaving (its stand gone or drawn as nothing); removed after the fade.
    pub const LEAVING: u8 = 32;
    /// A slot taken this version.
    pub const NEW: u8 = 64;
    /// The clock's epoch moved under a fading record: its `t0` only.
    pub const EPOCH: u8 = 128;
}

/// A box of world cells, inclusive (`x` counted from the anchor, not wrapped round the ring).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellBounds {
    pub lo: [i32; 3],
    pub hi: [i32; 3],
}

impl CellBounds {
    pub fn union(&self, o: &CellBounds) -> CellBounds {
        CellBounds { lo: std::array::from_fn(|k| self.lo[k].min(o.lo[k])), hi: std::array::from_fn(|k| self.hi[k].max(o.hi[k])) }
    }
}

/// STEP3-ENCODE: **what moved in one slot** ([`Encoded::changes`]): [`change`]'s bits, and the
/// boxes its record could draw in before and after (its shape and previous shape, turned).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotChange {
    pub slot: u32,
    pub bits: u8,
    pub was: Option<CellBounds>,
    pub now: Option<CellBounds>,
}

/// STEP3-ENCODE: the flora fills a packet's instances follow, as in the snapshot's description:
/// the install, the fill they are relative to (`None`: drawn whole) and the fill they are of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloraTag {
    pub generation: u64,
    pub base: Option<FloraStamp>,
    pub end: FloraStamp,
}

fn union_box(a: Option<CellBounds>, b: Option<CellBounds>) -> Option<CellBounds> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.union(&b)),
        (a, b) => a.or(b),
    }
}

/// **`a`'s changes then `b`'s** (`b` encoded after `a`, neither applied), with each one's
/// removed slots' boxes ([`Encoded::freed`]). Per slot afterwards, `was` holds every cell the
/// receiver held before `a`, `now` every cell it holds after `b`, and the bits are both
/// packets' together:
/// - a slot both changed: the box before from `a` (from `b` when `a` carried none and the
///   receiver held the slot: `a`'s change moved no cell), after from `b` (from `a` when `b`'s
///   moved no cell);
/// - a slot `a` removed and `b` took again: the receiver never saw the removal and still holds
///   what `a` freed, so the change boxes that as its `was`, is GEOMETRY, and is not NEW (the
///   receiver holds the slot; its record is replaced, as any upsert);
/// - a slot `b` removes drops out of the changes; its freed box also holds `a`'s box before.
fn merge_changes(
    a: Vec<SlotChange>,
    a_freed: Vec<(u32, Option<CellBounds>)>,
    b: Vec<SlotChange>,
    b_freed: Vec<(u32, Option<CellBounds>)>,
) -> (Vec<SlotChange>, Vec<(u32, Option<CellBounds>)>) {
    use std::collections::BTreeMap;
    let mut m: BTreeMap<u32, SlotChange> = a.into_iter().map(|c| (c.slot, c)).collect();
    let mut freed: BTreeMap<u32, Option<CellBounds>> = a_freed.into_iter().collect();
    for mut c in b {
        if let Some(held) = freed.remove(&c.slot) {
            debug_assert!(!m.contains_key(&c.slot), "a removed slot carries no change");
            c.bits = (c.bits & !change::NEW) | change::GEOMETRY;
            c.was = union_box(held, c.was);
            m.insert(c.slot, c);
            continue;
        }
        m.entry(c.slot)
            .and_modify(|o| {
                o.bits |= c.bits;
                if c.now.is_some() {
                    o.now = c.now;
                }
                if o.was.is_none() && o.bits & change::NEW == 0 {
                    o.was = c.was;
                }
            })
            .or_insert(c);
    }
    for (s, held) in b_freed {
        let before = m.remove(&s).and_then(|o| o.was);
        freed.insert(s, union_box(held, before));
    }
    (m.into_values().collect(), freed.into_iter().collect())
}

impl Encoded {
    /// Whether it changes nothing a receiver holds.
    pub fn is_empty(&self) -> bool {
        !self.whole
            && self.material.is_empty()
            && self.fields.is_empty()
            && self.marks.is_empty()
            && self.styles.is_none()
            && self.upserts.is_empty()
            && self.removes.is_empty()
            && !self.instances_whole
            && self.shapes.is_empty()
            && self.rows.is_empty()
    }

    /// RF-SWITCH 4b (the bench's `list_records`): records this packet carries: lane and mark
    /// records (a whole lane's every cell), instance upserts and removals, colour rows, and
    /// new shapes' cells.
    pub fn records(&self) -> u64 {
        let lane = |l: &Lane| if l.whole { l.vals.len() } else { l.cells.len() } as u64;
        lane(&self.material)
            + lane(&self.fields.water)
            + lane(&self.fields.pore)
            + self.marks.cells.len() as u64
            + self.upserts.len() as u64
            + self.removes.len() as u64
            + self.rows.len() as u64
            + self.shapes.iter().map(|s| s.cells.len() as u64).sum::<u64>()
    }

    /// RF-SWITCH 4b (the bench's `list_bytes`): the bytes those records take as the GPU
    /// receives them: a lane record 5 (a whole lane 1 a cell), a mark 8, an instance 128, a
    /// removal 4, a colour row its index and key, a shape cell 16.
    pub fn bytes(&self) -> u64 {
        let lane = |l: &Lane| if l.whole { l.vals.len() as u64 } else { l.cells.len() as u64 * 5 };
        lane(&self.material)
            + lane(&self.fields.water)
            + lane(&self.fields.pore)
            + self.marks.cells.len() as u64 * 8
            + self.upserts.len() as u64 * std::mem::size_of::<Instance>() as u64
            + self.removes.len() as u64 * 4
            + self.rows.len() as u64 * (4 + std::mem::size_of::<StyleKey>()) as u64
            + self.shapes.iter().map(|s| s.cells.len() as u64).sum::<u64>() * 16
    }

    /// **Take in `older`**, a packet encoded before this one and never applied (the plan's
    /// §5.4, [`super::prepared::Prepared::absorb`]): afterwards this packet applied alone
    /// gives what `older` then this one gave. Lanes and marks merge by cell, instances by
    /// slot (a newer removal beats an older upsert, a newer upsert an older removal), slot
    /// additions by slot, colour rows by key; shapes append. A whole packet (or list) takes
    /// nothing from an older one; an older whole one keeps its wholeness under the newer
    /// records.
    pub fn absorb(&mut self, older: Encoded) {
        if self.whole {
            return;
        }
        let newer = std::mem::take(self);
        let mut m = older;
        m.tick = newer.tick;
        m.epoch = newer.epoch;
        m.boxes.merge(newer.boxes);
        m.material.merge(newer.material);
        m.fields.merge(newer.fields);
        m.marks.merge(newer.marks);
        if newer.styles.is_some() {
            m.styles = newer.styles;
        }
        m.flora = match (m.flora, newer.flora) {
            (Some(a), Some(b)) if a.generation == b.generation => Some(FloraTag { base: a.base, ..b }),
            _ => None,
        };
        m.sparse = m.sparse && newer.sparse;
        m.visits = Visits {
            listed: m.visits.listed + newer.visits.listed,
            dependants: m.visits.dependants + newer.visits.dependants,
            due: m.visits.due + newer.visits.due,
        };
        if newer.instances_whole {
            m.upserts = newer.upserts;
            m.removes = newer.removes;
            m.slots = newer.slots;
            m.changes = newer.changes;
            m.freed = newer.freed;
            m.instances_whole = true;
        } else {
            if m.instances_whole {
                // An older whole list under newer records stays whole: no changes, nothing freed.
                m.changes.clear();
                m.freed.clear();
            } else {
                (m.changes, m.freed) = merge_changes(std::mem::take(&mut m.changes), std::mem::take(&mut m.freed), newer.changes, newer.freed);
            }
            let mut ops: std::collections::BTreeMap<u32, Option<Instance>> = std::collections::BTreeMap::new();
            ops.extend(m.upserts.drain(..).map(|r| (r.slot, Some(r))));
            ops.extend(m.removes.drain(..).map(|s| (s, None)));
            ops.extend(newer.upserts.into_iter().map(|r| (r.slot, Some(r))));
            ops.extend(newer.removes.iter().map(|&s| (s, None)));
            let mut slots: std::collections::BTreeMap<u32, u64> = m.slots.drain(..).collect();
            slots.extend(newer.slots);
            for s in &newer.removes {
                slots.remove(s);
            }
            for (slot, op) in ops {
                match op {
                    Some(r) => m.upserts.push(r),
                    // A whole list has nothing to remove.
                    None if !m.instances_whole => m.removes.push(slot),
                    None => {}
                }
            }
            m.slots = slots.into_iter().collect();
        }
        debug_assert_eq!(m.shapes_from as usize + m.shapes.len(), newer.shapes_from as usize, "shapes arrive in id order");
        m.shapes.extend(newer.shapes);
        let mut rows: std::collections::BTreeMap<u32, StyleKey> = m.rows.drain(..).collect();
        rows.extend(newer.rows);
        m.rows = rows.into_iter().collect();
        if newer.glow.is_some() {
            m.glow = newer.glow;
        }
        m.unmodelled = newer.unmodelled;
        m.style_overflow = newer.style_overflow;
        *self = m;
    }

    /// **A list past `cap` goes whole** (§4.5, §4.6): each lane, the marks and the
    /// instance changes holding more than `cap` records are replaced by `images`' whole
    /// image, which must be of this packet's (the newest) version. Returns how many kinds
    /// went whole.
    pub fn cap(&mut self, cap: usize, images: &dyn WholeImages) -> u32 {
        let mut n = 0;
        let mut lane = |l: &mut Lane, img: Option<Lane>| {
            if !l.whole && l.cells.len() > cap && let Some(w) = img {
                debug_assert!(w.whole);
                *l = w;
                n += 1;
            }
        };
        if !self.material.whole && self.material.cells.len() > cap {
            lane(&mut self.material, images.material());
        }
        if !self.fields.water.whole && self.fields.water.cells.len() > cap {
            lane(&mut self.fields.water, images.water());
        }
        if !self.fields.pore.whole && self.fields.pore.cells.len() > cap {
            lane(&mut self.fields.pore, images.pore());
        }
        if !self.marks.whole && self.marks.cells.len() > cap && let Some(w) = images.marks() {
            self.marks = w;
            n += 1;
        }
        if !self.instances_whole && self.upserts.len() + self.removes.len() > cap && let Some((all, slots)) = images.instances() {
            self.upserts = all;
            self.removes.clear();
            self.slots = slots;
            self.changes.clear();
            self.freed.clear();
            self.instances_whole = true;
            n += 1;
        }
        n
    }
}

// --- the slot table ------------------------------------------------------------------------

/// **Instance slots** (§2.2): each stand's slot for its life; a freed slot goes to the next
/// new stand, lowest first.
#[derive(Default)]
pub struct Slots {
    of: FxHashMap<u64, u32>,
    /// Slot → stand id, `None` while free.
    stand: Vec<Option<u64>>,
    /// Free slots, highest first (so `pop` gives the lowest).
    free: Vec<u32>,
}

impl Slots {
    pub fn get(&self, stand: u64) -> Option<u32> {
        self.of.get(&stand).copied()
    }

    /// The stand in `slot`.
    pub fn stand(&self, slot: u32) -> Option<u64> {
        self.stand.get(slot as usize).copied().flatten()
    }

    /// Slots in use.
    pub fn live(&self) -> usize {
        self.of.len()
    }

    fn take(&mut self, stand: u64) -> u32 {
        let slot = match self.free.pop() {
            Some(s) => s,
            None => {
                self.stand.push(None);
                self.stand.len() as u32 - 1
            }
        };
        self.stand[slot as usize] = Some(stand);
        self.of.insert(stand, slot);
        slot
    }

    fn free(&mut self, slot: u32) {
        if let Some(id) = self.stand[slot as usize].take() {
            self.of.remove(&id);
            let at = self.free.partition_point(|&s| s > slot);
            self.free.insert(at, slot);
        }
    }

    fn clear(&mut self) {
        *self = Slots::default();
    }
}

/// The band of a fraction within which a stand keeps the same cells: `lo < f ≤ hi`
/// (`model::keeps` keeps a cell iff its threshold `< f`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Band {
    lo: f64,
    hi: f64,
}

impl Band {
    const ANY: Band = Band { lo: f64::NEG_INFINITY, hi: f64::INFINITY };

    fn around(f: f64, thresholds: impl Iterator<Item = f64>) -> Band {
        let mut b = Band::ANY;
        for t in thresholds {
            if t < f {
                b.lo = b.lo.max(t);
            } else {
                b.hi = b.hi.min(t);
            }
        }
        b
    }

    fn holds(self, f: f64) -> bool {
        self.lo < f && f <= self.hi
    }
}

/// A fraction as `model::keeps` reads it.
fn effective(f: f64) -> f64 {
    if !(f > 0.0) {
        0.0
    } else if f >= 1.0 {
        1.0
    } else {
        f
    }
}

/// What a stand draws now, before it is a record.
#[derive(Clone, Copy, Debug)]
struct Want {
    anchor: u32,
    /// Counted by the sparse walk's pack timer.
    reused_perch: bool,
    quarter: u8,
    species: u8,
    shape: u32,
    look: u32,
    fills: [f64; LAYERS],
    /// Whether the fills thin (a species drawn by foliage state draws whole).
    thinned: bool,
    ripe: f64,
    fruit: bool,
    curve: u8,
    site: u32,
    /// [`pack_order`].
    order: u32,
    wind: [f32; 3],
    discs: [[u32; 2]; LAYERS],
}

impl Want {
    fn fill_q(&self) -> [u32; LAYERS] {
        if self.thinned { self.fills.map(fill_q24) } else { [FULL; LAYERS] }
    }

    fn accent(&self) -> u32 {
        accent_q24(self.ripe, self.fruit, model::RIPE_AT)
    }
}

/// One slot's state between versions.
struct Live {
    rec: Instance,
    /// The bands its fills and fruit sit in: a fill within its band draws the same cells.
    bands: [Band; LAYERS],
    fruit_band: Band,
    /// What the visible part was compared on (`anchor`, `quarter`, `shape`, `look`, the
    /// accent's shown-or-not for a non-fruit, the candle curve).
    key: (u32, u8, u32, u32, u32, u8),
    /// A stand's value it was drawn from, and the discs read from it.
    stand: Stand,
    discs: [[u32; 2]; LAYERS],
    /// When its fade ends (frame-clock seconds).
    fade_end: Option<f64>,
}

impl Live {
    fn same_root(&self, s: &Stand) -> bool {
        self.stand.site == s.site && self.stand.place == s.place
            && self.stand.species == s.species && self.stand.id == s.id
    }

    /// A model glowcap stands one cell above its root, two on a log.
    /// Only decode an anchor when every possible neighbour and both heights fit
    /// [`pack_anchor`]. The sparse walk has ruled out changes on those faces.
    fn perch(&self, c: &cubarium_voxel::Config, s: &Stand) -> Option<(Site, u32)> {
        if !self.same_root(s) || self.rec.leaving() || self.rec.stand_id() != s.id
            || c.width > 4096 || c.depth > 1024 || s.site.y > 1021
            || s.site.x >= c.width || s.site.z >= c.depth || s.site.y >= c.height
        {
            return None;
        }
        let a = self.rec.anchor;
        let (x, y, z) = (a & 4095, (a >> 12) & 1023, a >> 22);
        (x < c.width && z < c.depth && (s.site.y + 1..=s.site.y + 2).contains(&y))
            .then_some((Site { x, y: s.site.y, z }, y))
    }
}

/// A tick further from the last than this is a jump (a load, a seek): every change is drawn
/// as it stands (the plant tracker's `SETTLE_GAP`).
const SETTLE_GAP: u64 = 100;

// --- the encoder ---------------------------------------------------------------------------

/// **The encoder** (§1.2): one per hosted live world, on the pack thread.
pub struct Encoder {
    pub(super) vine_detail: crate::voxel::vine_fine::live::Publisher,
    vine_detail_cover: std::sync::Weak<cubarium_voxel_flora::Cover>,
    lib: Arc<ModelLibrary>,
    shapes: ShapeLib,
    /// Shapes the receiver holds: `shapes.shapes[..sent_shapes]`.
    sent_shapes: usize,
    lit: bool,
    emission: bool,
    /// REMAINS-DRAW: the carcasses' fade with decay (`[render.remains]`).
    remains_look: crate::voxel::remains_look::RemainsLook,
    /// REMAINS-MODEL: dead bodies are stamped into the marks only where animals are stamped
    /// (`[figures] animals = "stamped"`); else they are figures (`figure::remains_specs`).
    stamp_remains: bool,
    tiles: bool,
    plants: PlantConfig,
    /// COVER-WIRE-2: `[render.meadow] cover_looks`: the cover bricks draw springturf,
    /// velvetpad and stonecushion, so their stands draw no plant instance here.
    cover_looks: bool,
    /// FINE-PLANTS: each species' cured colour (`SpeciesConfig::cured_srgb`) as of the last
    /// version, and the species the fine pass draws (`render.fine.plants`; none with it off).
    straws: [u32; Species::ALL.len()],
    fine_species: Vec<Species>,
    fade_s: f64,
    candle: Option<Candle>,
    faces: SpeciesFaces,
    material: MaterialFeed,
    /// The mark pass and the carcasses.
    stands: Stands,
    animals: Animals,
    /// The world shape `animals` is built for, and the config it is set up from (an
    /// `Animals` of another shape starts again and loses its settings).
    animal_dims: Option<(u32, u32, u32)>,
    palette: Palette,
    palette_sent: Option<u64>,
    style_overflow: u64,
    /// The mark shadow: texture cell → word, and the palette slot it holds (keyed marks).
    marks: FxHashMap<u32, (u32, Option<u8>)>,
    /// Last version's carcass cells and tile vine cells (texture order).
    carcass_cells: Vec<u32>,
    /// Whether the receiver holds the shadow's marks (false: the next list is whole).
    marks_valid: bool,
    vine_cells: FxHashMap<u32, vine::VineCell>,
    vine_key: Option<u64>,
    /// Instances.
    slots: Slots,
    live: FxHashMap<u32, Live>,
    /// The slots this version saw; the parallel compare's answers (kept for their room).
    seen: SlotBits,
    pre: Vec<Pre>,
    /// The pool the compare fans out on (`None`: serial).
    pool: Option<Arc<rayon::ThreadPool>>,
    /// The records' clock epoch, frame-clock seconds ([`Encoder::rebase`]; `-inf`: none yet).
    epoch_s: f64,
    /// Each stand's foliage state ([`model::next_state`]'s hysteresis needs the last one).
    states: FxHashMap<u64, u8>,
    /// Colour rows sent, a bit per `ModelKey` index, and the `(shape, look)` pairs whose rows
    /// are all sent.
    rows_sent: Vec<u64>,
    rows_done: FxHashSet<(u32, u32)>,
    /// RF-SWITCH 3: the mark emitters' ramps (GLOW-EASE, lit with emission), the vine
    /// cells' tile swaps, and each open flower's nectar fill this version.
    ease: Option<GlowEase>,
    vine_fades: VineFades,
    ease_fill: FxHashMap<u32, f32>,
    /// Emissive stamps before animal composition, keyed by texture cell. Only the
    /// full colour lives here. Nectar and ramps belong to the current glow packet.
    stamp_emitters: FxHashMap<u32, [f32; 3]>,
    glow_packet: Option<Arc<MarkGlow>>,
    glow_cover: std::sync::Weak<cubarium_voxel_flora::Cover>,
    cover_empty: bool,
    /// RF-SWITCH 4b: the last mark walk's laps ([`Encoded::mark_laps`]).
    mark_laps: [f64; MARK_LAPS],
    /// Versions encoded; the last tick; the clock's epoch for the film's `Instant`s.
    version: u64,
    last_tick: Option<u64>,
    epoch: Instant,
    /// Set by [`Encoder::whole`] until the next version: every change is drawn as it stands.
    settle_all: bool,
    /// EDITOR-VANISH: the next version's changes were made with the world not running
    /// ([`super::snapshot::PackSnapshot::still`]): a stand it adds or changes is recorded
    /// settled and one it drops is removed at once, with no fade; a mark emitter or vine
    /// flower it lights or lets go of, and a vine tile it changes, show so at once
    /// (EDITOR-VANISH-FIX2). Fades already under way keep theirs. Held through the version
    /// being encoded, cleared at its end.
    still: bool,
    /// The water and pore lanes as the receiver holds them (whole lanes; not whole until a
    /// whole field delta passed): the image a field list past the cap goes whole from.
    field_img: FieldDelta,
    /// STEP3-ENCODE: its place among the snapshots' flora descriptions; what the sparse walk
    /// keeps ([`changes::Track`]) and the vine tiles' mirror of the cover; whether the sparse
    /// walk may run (a tool's and a test's switch: off, every version walks whole); this
    /// version's counts, slot changes and the shapes' boxes.
    reader: FloraReader,
    track: changes::Track,
    vine_mirror: changes::VineMirror,
    sparse: bool,
    /// MARKS: the mark pass visits every moving film mark every version ([`Encoder::set_film_every`]).
    film_every: bool,
    visits: Visits,
    changes: Vec<SlotChange>,
    shape_boxes: Vec<Option<([i32; 3], [i32; 3])>>,
    vine_voxels: Option<usize>,
    /// MYC-DRAW: this version's troop caps (`FloraView::troop_caps`), by draw id
    /// (`stand::cap_draw_id`) for the compare, and the draw ids holding a slot (drawn, or
    /// leaving) as of the last version: the caps' own range, walked whole every version after
    /// the stands ([`Encoder::walk_caps`]).
    cap_draws: Vec<cubarium_voxel_flora::CapDraw>,
    cap_by_id: FxHashMap<u64, cubarium_voxel_flora::CapDraw>,
    cap_ids: Vec<u64>,
}

impl Encoder {
    /// An encoder for `cfg`'s look, drawing `lib`'s models. Vine cells are plain mark cells
    /// until [`Encoder::set_vine_tiles`]; species faces are none until
    /// [`Encoder::set_species_faces`].
    pub fn new(cfg: &VoxelConfig, lib: Arc<ModelLibrary>) -> Result<Encoder> {
        let shapes = ShapeLib::from_models(&lib, cfg.plants.order)?;
        let lit = cfg.lighting == Lighting::Lit;
        let emission = lit && cfg.light.emission;
        let candle = Candle::of(&cfg.light);
        let mut enc = Encoder {
            lib,
            shapes,
            sent_shapes: 0,
            lit,
            emission,
            remains_look: cfg.render.remains,
            stamp_remains: cfg.figures.animals == crate::voxel::figure::AnimalDraw::Stamped,
            tiles: false,
            plants: cfg.plants.clone(),
            cover_looks: cfg.render.meadow.cover_looks,
            straws: [0; Species::ALL.len()],
            fine_species: crate::voxel::fine_plants::species_of(&cfg.render.fine),
            // RF-LIFE's `LifeTiming::window` of the same config: a change has landed on the GPU
            // once both fades are over, and only then is its slot removed or settled here.
            fade_s: f64::from(life_timing(cfg).window()),
            candle: (emission && candle.on()).then_some(candle),
            faces: SpeciesFaces::default(),
            material: MaterialFeed::new(),
            stands: Stands::empty(0, 0, 0),
            animals: Animals::empty(0, 0, 0),
            animal_dims: None,
            palette: Palette::marks(),
            palette_sent: None,
            style_overflow: 0,
            marks: FxHashMap::default(),
            carcass_cells: Vec::new(),
            marks_valid: false,
            vine_cells: FxHashMap::default(),
            vine_key: None,
            slots: Slots::default(),
            live: FxHashMap::default(),
            seen: SlotBits::default(),
            pre: Vec::new(),
            pool: None,
            epoch_s: f64::NEG_INFINITY,
            states: FxHashMap::default(),
            rows_sent: vec![0; ModelKey::COUNT.div_ceil(64)],
            rows_done: FxHashSet::default(),
            ease: emission.then(|| GlowEase::new(Ease::of(&cfg.light))),
            vine_fades: VineFades::new(if lit { cfg.light.colour_fade_s } else { 0.0 }),
            ease_fill: FxHashMap::default(),
            stamp_emitters: FxHashMap::default(),
            glow_packet: None,
            glow_cover: Default::default(),
            cover_empty: false,
            mark_laps: [0.0; MARK_LAPS],
            version: 0,
            last_tick: None,
            epoch: Instant::now(),
            settle_all: true,
            still: false,
            field_img: FieldDelta::default(),
            reader: FloraReader::default(),
            track: changes::Track::default(),
            vine_mirror: changes::VineMirror::default(),
            sparse: true,
            film_every: false,
            visits: Visits::default(),
            changes: Vec::new(),
            shape_boxes: Vec::new(),
            vine_detail: crate::voxel::vine_fine::live::Publisher::with_look(
                crate::voxel::vine_fine::Look { drift: cfg.render.vine, ..Default::default() }),
            vine_detail_cover: Default::default(),
            vine_voxels: None,
            cap_draws: Vec::new(),
            cap_by_id: FxHashMap::default(),
            cap_ids: Vec::new(),
        };
        enc.fresh_stands();
        Ok(enc)
    }

    /// The latticevine as the tile layer (textures on) rather than plain mark cells. Takes
    /// effect at the next [`Encoder::whole`].
    pub fn set_vine_tiles(&mut self, on: bool) {
        self.glow_packet = None;
        self.tiles = on;
        self.vine_mirror.clear();
        self.fresh_stands();
    }

    /// STEP3-ENCODE: whether a version may take the sparse walk when its snapshot's flora
    /// description allows (on by default; off, every version walks every stand and redraws the
    /// vine tiles whole when they moved, as before: the check the sparse walk is held to).
    pub fn set_sparse(&mut self, on: bool) {
        self.sparse = on;
    }

    /// MARKS (the reference, for `render_feed_encode --check-film`): the mark pass visits
    /// every moving film mark every version, as before the film's schedule; the packets are
    /// the same either way. Takes effect at the next [`Encoder::whole`].
    #[doc(hidden)]
    pub fn set_film_every(&mut self, on: bool) {
        self.film_every = on;
        self.fresh_stands();
    }

    /// STEP3-ENCODE: **the fine pass's bloomcrowns** as of the last version, in stand-list
    /// order (kept by the walk; `voxel::fine_bloomcrowns`'s rule).
    pub fn fine_bloomcrowns(&self) -> &[u64] {
        &self.track.fine_ids
    }

    /// MYC-DRAW: **every id the fine pass draws** as of the last version: the stands'
    /// ([`Encoder::fine_bloomcrowns`]), then the troop caps' (when the fine pass draws the
    /// glowcap).
    pub fn fine_ids(&self) -> Vec<u64> {
        self.track.fine_ids.iter().chain(&self.track.cap_fine).copied().collect()
    }

    /// MYC-DRAW: **the troops' caps, walked whole after the stands** (their own range: no
    /// flora description lists them, and they are few): each drawn as the draw-only glowcap
    /// [`stand::cap_stand`] makes of it, through the stands' compare, at its own size
    /// ([`Judge::want_of`]). Returns the slots of the caps drawn last version that no cap
    /// claimed now (for the caller's unseen list: they leave, then free their slots), and
    /// keeps the fine pass's cap list.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn walk_caps(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, now: f64, t0: f32, settle: bool, out: &mut Encoded) -> Vec<u32> {
        let mut draws = std::mem::take(&mut self.cap_draws);
        draws.clear();
        flora.troop_caps(&mut draws);
        self.cap_by_id.clear();
        self.cap_by_id.extend(draws.iter().map(|c| (stand::cap_draw_id(c.id), *c)));
        let stands: Vec<Stand> = draws.iter().map(|c| stand::cap_stand(flora, c)).collect();
        let pre: Vec<Pre> = {
            let judge = self.judge(now, settle);
            stands.iter().map(|s| judge.pre(view, flora, s, false)).collect()
        };
        for (s, p) in stands.iter().zip(pre) {
            self.walk_one(view, flora, s, p, now, t0, settle, out);
        }
        let mut gone: Vec<u32> = self.cap_ids.iter().filter_map(|&id| self.slots.get(id)).filter(|s| !self.seen.contains(s)).collect();
        gone.sort_unstable();
        // Every cap with a slot: last version's still held (leaving), and this version's.
        let mut ids = std::mem::take(&mut self.cap_ids);
        ids.extend(draws.iter().map(|c| stand::cap_draw_id(c.id)));
        ids.sort_unstable();
        ids.dedup();
        ids.retain(|&id| self.slots.get(id).is_some());
        self.cap_ids = ids;
        let fine: Vec<u64> = if self.fine_species.contains(&Species::Glowcap) {
            draws.iter().map(|c| stand::cap_draw_id(c.id)).filter(|&id| self.slots.get(id).is_some()).collect()
        } else {
            Vec::new()
        };
        if fine != self.track.cap_fine {
            self.track.cap_fine = fine;
            self.track.fine_rows.dirty = true;
        }
        crate::sink::gpu::pack_timer::count!("#troop caps", draws.len());
        self.cap_draws = draws;
        gone
    }

    /// The species face slots each colour row carries ([`SpeciesFaces`]). Takes effect for
    /// rows not yet sent; [`Encoder::whole`] sends every row again.
    pub fn set_species_faces(&mut self, faces: SpeciesFaces) {
        self.faces = faces;
    }

    /// Run the instance compare in parallel chunks on `pool` (`None`: serially). The output
    /// is the same either way.
    pub fn set_pool(&mut self, pool: Option<Arc<rayon::ThreadPool>>) {
        self.pool = pool;
    }

    /// The shape library as it stands.
    pub fn shapes(&self) -> &ShapeLib {
        &self.shapes
    }

    /// The slot table.
    pub fn slots(&self) -> &Slots {
        &self.slots
    }

    /// RF-SWITCH 4b: the glowcaps' candle, when it runs (the presenter's emit gains).
    pub fn candle(&self) -> Option<Candle> {
        self.candle
    }

    /// RF-SWITCH 4b: the carcasses' cells and ids as of the last version (the pick map's
    /// animals: living ones are figures).
    pub fn animal_cells(&self) -> Vec<((u32, u32, u32), u64)> {
        self.animals.owned_cells()
    }

    /// RF-SWITCH 4b: the mark pass's stands and the carcasses' grid, as of the last version
    /// (what the light shafts' snapshot reads; the plants are not in them).
    pub(crate) fn grids(&self) -> (&Stands, &Animals) {
        (&self.stands, &self.animals)
    }

    /// RF-SWITCH 4b: **the fine pass's plants** among `stands` (ids), as instances: each live
    /// one's slot as its plant index, its root (the anchor) and its shape's top over it. A
    /// stand with no live instance is left out.
    pub fn fine_plants(&self, stands: &[u64]) -> Vec<super::PlantSlot> {
        stands.iter().filter_map(|&id| self.fine_plant(id, self.slots.get(id)?)).collect()
    }

    fn fine_plant(&self, id: u64, slot: u32) -> Option<super::PlantSlot> {
        let live = self.live.get(&slot)?;
        let r = &live.rec;
        let a = r.anchor;
        let (x, y, z) = (a & 4095, (a >> 12) & 1023, (a >> 22) & 1023);
        let top = self.shapes.shapes.get(r.shape as usize).map_or(0, |s| s.top);
        Some(super::PlantSlot {
            stand: id,
            species: live.stand.species,
            plant: slot,
            root: [i64::from(x), i64::from(y), i64::from(z)],
            top: i64::from(top),
            fine: self.fine_draw(r, live.stand.species),
        })
    }

    /// One immutable picture, shared by the encoder, packet and presenter.
    pub(super) fn published_plants(&mut self) -> Arc<Vec<super::PlantSlot>> {
        let mut rows = std::mem::take(&mut self.track.fine_rows);
        let out = rows.publish(self);
        self.track.fine_rows = rows;
        out
    }

    /// FINE-PLANTS: what a stand's fine model draws, read off its record `r` (the shape's
    /// baked model and fruit, its look, its accent shown and its fills).
    fn fine_draw(&self, r: &Instance, species: Species) -> Option<crate::voxel::fine_plants::FineDraw> {
        let fs = self.shapes.fine_shape(r.shape)?;
        let model = |(sp, step, variant, state): (u8, u32, u32, u32)| -> Option<crate::voxel::fine_plants::Baked> {
            Some(crate::voxel::fine_plants::Baked {
                species: Species::ALL.iter().copied().find(|s| s.index() == usize::from(sp))?,
                step: u16::try_from(step).ok()?,
                variant: u8::try_from(variant).ok()?,
                state: u8::try_from(state).ok()?,
            })
        };
        let baked = model(fs.model)?;
        (baked.species == species).then_some(())?;
        let under = match fs.under {
            Some((over, over_quarter, quarter)) => Some(crate::voxel::fine_plants::Under { over: model(over)?, over_quarter, quarter }),
            None => None,
        };
        let thins = lib_has(&self.lib, species).is_some_and(|m| m.state_count() < 2);
        Some(crate::voxel::fine_plants::FineDraw {
            shape: crate::voxel::fine_plants::Shape {
                species,
                step: baked.step,
                variant: baked.variant,
                state: baked.state,
                fruit: fs.fruit,
                under,
            },
            look: (r.look & 0xFF) as u8,
            accent: r.accent >= FULL,
            fill: r.fill,
            straw: self.straws[species.index()],
            thins,
        })
    }

    fn fresh_stands(&mut self) {
        let mut s = Stands::empty(0, 0, 0);
        s.set_marks_only(true);
        s.set_incremental(true);
        s.set_vine_cells(!self.tiles);
        s.set_emission(self.emission);
        s.set_plant_turn(self.plants.turn);
        s.set_film_every(self.film_every);
        self.stands = s;
        self.stamp_emitters.clear();
    }

    /// **Everything whole** (a load, an install, a generation reset, §4.6): material, marks,
    /// every instance (drawn as it stands), every shape and every row the instances need.
    /// `fields` are the session's whole lanes ([`super::feed::FieldFeed::reset_from`]); `now`
    /// the frame clock in seconds.
    pub fn whole(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, fields: FieldDelta, now: f64) -> Encoded {
        self.forget();
        let mut out = self.encode(view, flora, fauna, fields, now);
        out.whole = true;
        out.marks.whole = true;
        out.instances_whole = true;
        // The receiver rebuilds whole ([`Encoded::changes`]).
        out.changes.clear();
        out.freed.clear();
        out
    }

    /// Forget everything the receiver holds: the next version is drawn whole.
    fn forget(&mut self) {
        self.vine_detail.forget();
        self.vine_detail_cover = Default::default();
        self.glow_packet = None;
        self.material.reset();
        self.fresh_stands();
        self.palette.reset();
        self.palette_sent = None;
        self.marks.clear();
        self.carcass_cells.clear();
        self.marks_valid = false;
        self.vine_cells.clear();
        self.vine_key = None;
        self.slots.clear();
        self.live.clear();
        self.epoch_s = f64::NEG_INFINITY;
        self.states.clear();
        self.rows_sent.fill(0);
        self.rows_done.clear();
        self.sent_shapes = 0;
        self.settle_all = true;
        self.field_img = FieldDelta::default();
        self.reader.forget();
        self.track.clear();
        self.vine_mirror.clear();
        self.cap_ids.clear();
    }

    /// **One version's changes** (§1.2). `view` needs the terrain only (material and config;
    /// its water is not read); `fields` are the session's water and pore records for this
    /// version ([`super::feed::FieldFeed::fill`]); `now` the frame clock in seconds, on which
    /// fades and the film ease.
    pub fn encode(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, fields: FieldDelta, now: f64) -> Encoded {
        let mut material = Lane::default();
        self.material.fill(view, &mut material);
        // A live view has no description: the next snapshot's is read whole too.
        self.reader.forget();
        self.encode_lists(view, flora, fauna, material, fields, now, None, None, None)
    }

    /// **One version from a snapshot** (§1.2): the material and field records the session
    /// posted with it ([`PackSnapshot::take_feed`], filled by
    /// [`super::snapshot::SnapshotCopier::fill_scene`]) and its scene parts. Taken, so a
    /// refill before the next encode starts the snapshot's lists afresh.
    /// STEP3-ENCODE: its flora is followed from the snapshot's description when this encoder
    /// read the fill it is relative to ([`Encoder::encode_parts`]).
    pub fn encode_snapshot(&mut self, snap: &mut PackSnapshot, now: f64) -> Encoded {
        let (material, fields) = snap.take_feed();
        self.encode_parts(snap, material, fields, now)
    }

    /// **[`Encoder::encode_snapshot`] with the records taken** (`material` and `fields`, the
    /// snapshot's [`PackSnapshot::take_feed`]): a tool encoding one snapshot twice gives each
    /// encoder its own copy. STEP3-ENCODE: the snapshot's flora description read
    /// ([`FloraReader::read`]): followed when it is relative to the fill this encoder read
    /// last and [`Encoder::set_sparse`] allows, else every stand walked.
    pub fn encode_parts(&mut self, snap: &PackSnapshot, material: Lane, fields: FieldDelta, now: f64) -> Encoded {
        let d = snap.flora_changes();
        let since = match &d {
            Some(d) => self.reader.read(d),
            None => {
                self.reader.forget();
                FloraSince::Whole
            }
        };
        let tag = d.map(|d| FloraTag { generation: d.generation, base: d.base, end: d.end });
        let (view, flora, fauna) = snap.scene_views();
        let same;
        let changes = match since {
            FloraSince::Whole => None,
            FloraSince::Same => {
                let n = flora.stands.len() as u32;
                same = StandChanges { old_len: n, new_len: n, ..StandChanges::default() };
                Some(&same)
            }
            FloraSince::Changes(c) => Some(c),
        };
        let tag = tag.map(|t| if changes.is_some() { t } else { FloraTag { base: None, ..t } });
        self.still = snap.still;
        self.encode_lists(&view, flora, fauna, material, fields, now, changes, tag, snap.shared_cover())
    }

    /// STEP3-ENCODE tests: one version from a live view as [`Encoder::encode`] makes it, but
    /// with `since` as the flora's changes since the last version (a hand-written
    /// description).
    #[cfg(test)]
    pub(crate) fn encode_since(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, now: f64, since: Option<&StandChanges>) -> Encoded {
        let mut material = Lane::default();
        self.material.fill(view, &mut material);
        self.encode_lists(view, flora, fauna, material, FieldDelta::default(), now, since, None, None)
    }

    /// [`Encoder::whole`] from a snapshot: material whole from its terrain; its field
    /// records, which must be whole (the session's [`super::feed::FieldFeed::reset_from`]).
    pub fn whole_snapshot(&mut self, snap: &mut PackSnapshot, now: f64) -> Encoded {
        let (_, fields) = snap.take_feed();
        debug_assert!(fields.water.whole && fields.pore.whole, "a whole packet's fields are whole");
        let (view, flora, fauna) = snap.scene_views();
        let mut out = self.whole(&view, flora, fauna, fields, now);
        // STEP3-ENCODE: the next snapshot's description follows from this one's fill.
        if let Some(d) = snap.flora_changes() {
            self.reader.read(&d);
            out.flora = Some(FloraTag { generation: d.generation, base: None, end: d.end });
        }
        out
    }

    /// **The images a list past the cap goes whole from** ([`Encoded::cap`]), at the last
    /// version encoded, whose terrain `view` is.
    pub fn images<'a>(&'a self, view: &'a VoxelView<'a>) -> EncoderImages<'a> {
        EncoderImages { enc: self, view }
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_lists(
        &mut self,
        view: &VoxelView<'_>,
        flora: FloraView<'_>,
        fauna: FaunaView<'_>,
        material: Lane,
        fields: FieldDelta,
        now: f64,
        since: Option<&StandChanges>,
        tag: Option<FloraTag>,
        cover: Option<&Arc<cubarium_voxel_flora::Cover>>,
    ) -> Encoded {
        self.version += 1;
        let old_straws = self.straws;
        for (k, sp) in Species::ALL.iter().enumerate() {
            self.straws[k] = flora.config.species(*sp).cured_srgb;
        }
        let tick = view.tick;
        let jump = self.last_tick.is_some_and(|t| tick.abs_diff(t) > SETTLE_GAP);
        self.last_tick = Some(tick);
        let settle = std::mem::take(&mut self.settle_all) || jump;
        // Read by the marks' vine swaps and glow ramps too; cleared once the version is made.
        let still = self.still;
        for (img, lane) in [(&mut self.field_img.water, &fields.water), (&mut self.field_img.pore, &fields.pore)] {
            if lane.whole || img.whole {
                img.merge(lane.clone());
            }
        }
        let mut out = Encoded { tick, boxes: boxes_of(&material, view.config), material, fields, ..Encoded::default() };
        let mut lap = Instant::now();
        let mut laps = [0.0; 3];
        let mut next = |i: usize| {
            let t = Instant::now();
            laps[i] = (t - lap).as_secs_f64() * 1e3;
            lap = t;
        };
        out.flora = tag;
        let mut vine_ms = 0.0;
        let mut vine_slots = None;
        if !self.tiles {
            let same = cover.is_some_and(|v| self.vine_detail_cover.ptr_eq(&Arc::downgrade(v)));
            // PACK-MARKS: only the slots the picture lists as moved since the one read last
            // (a few hundred of World 5's 224,000); else the cover's records compared on the
            // feed pool (the walk was 40 ms of a 65 ms version). The same source either way.
            // The plain vine marks and fine vines read the same cover on every version.
            vine_slots = if same { Some(Vec::new()) } else { cover.and_then(|c| c.drawn_since(&self.vine_detail_cover)) };
            crate::sink::gpu::pack_timer::count!("#vine slots checked", vine_slots.as_ref().map_or(flora.cover.face_count(), Vec::len));
            crate::sink::gpu::pack_timer::count!("#vine full scans", usize::from(vine_slots.is_none()));
            let pool = if cubarium_voxel_flora::cover_whole_switch() { None } else { self.pool.as_deref() };
            let start = Instant::now();
            self.vine_detail.update_on(view, flora, same, out.material.whole, &out.material.cells, pool, vine_slots.as_deref());
            vine_ms = start.elapsed().as_secs_f64() * 1e3;
            self.vine_detail_cover = cover.map(Arc::downgrade).unwrap_or_default();
        }
        let sites = since.filter(|c| self.sparse && !c.ground_all).map(|c| c.ground.as_slice());
        self.encode_marks(view, flora, fauna, &out.material, now, sites, vine_slots.as_deref(), &mut out.marks);
        next(0);
        out.mark_laps = self.mark_laps;
        out.mark_laps[4] = vine_ms;
        if self.palette_sent != Some(self.palette.version()) {
            self.palette_sent = Some(self.palette.version());
            out.styles = Some((0..cubarium_gpu::voxel::MAX_STYLES).map(|s| self.palette.key(s as u8).copied()).collect());
        }
        out.style_overflow = self.style_overflow;
        self.encode_instances(view, flora, now, settle, still, since, &mut out);
        // A fine row reads the live record, its species and the cured colour.
        // Invalidate on the encode, even if this version never gets published.
        if self.straws != old_straws || !out.sparse {
            self.track.fine_rows.clear();
        } else {
            for r in &out.upserts {
                self.track.fine_rows.invalidate(r.slot);
            }
        }
        out.epoch = self.epoch_s;
        next(1);
        out.shapes_from = self.sent_shapes as u32;
        out.shapes.extend_from_slice(&self.shapes.shapes[self.sent_shapes..]);
        self.sent_shapes = self.shapes.shapes.len();
        if self.lit {
            let empty = flora.cover.face_count() == 0;
            let same_cover = (empty && self.cover_empty) || cover.is_some_and(|cover| {
                self.glow_cover.ptr_eq(&Arc::downgrade(cover))
            });
            // Stock-only nectar edits need not change a tile byte. An immutable cover
            // identity includes those edits as well as flower arrivals and departures.
            let quiet = self.sparse && same_cover && since.is_some() && !out.marks.whole
                && self.glow_packet.as_ref().is_some_and(|g| {
                    g.vines.same_ramps(&self.vine_fades)
                        && (out.marks.is_empty() || (g.steady.is_empty() && self.carcass_cells.is_empty()))
                })
                && self.ease.as_ref().is_none_or(|ease| self.stands.dirty().iter().all(|&g| {
                    let (x, y, z) = self.stands.xyz(g);
                    let cell = VoxelStaging::index(view.config.width, view.config.height, x, y, z) as u32;
                    !ease.targeted(cell) && self.stands.emission(self.stands.at_index(g)).is_none()
                }))
                && self.ease.as_mut().is_none_or(|ease| ease.advance_unchanged(now));
            if !quiet {
                self.glow_packet = Some(Arc::new(self.mark_glow(view, flora, now)));
            }
            self.glow_cover = cover.map(Arc::downgrade).unwrap_or_default();
            self.cover_empty = empty;
            out.glow = self.glow_packet.clone();
        }
        next(2);
        out.laps = laps;
        self.still = false;
        out
    }

    // --- marks ---------------------------------------------------------------------------

    fn encode_marks(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, fauna: FaunaView<'_>, material: &Lane, now: f64, sites: Option<&[Site]>, vine_slots: Option<&[u32]>, out: &mut MarkList) {
        let c = view.config;
        let (w, h, d) = (c.width, c.height, c.depth);
        // The terrain the mark pass stamps against moved where the material records say.
        if material.whole {
            self.stands.reset_incremental();
        } else if !material.cells.is_empty() {
            self.stands.terrain_flipped(material.cells.iter().map(|&t| (t % w, (t / w) % h, t / (w * h))));
        }
        // RF-SWITCH 4b: the walk's laps (stands and carcasses, candidates, judging, applying).
        let mut lap_at = Instant::now();
        let mut laps = [0.0; MARK_LAPS];
        let mut lap = |i: usize| {
            let t = Instant::now();
            laps[i] = (t - lap_at).as_secs_f64() * 1e3;
            lap_at = t;
        };
        if self.animal_dims != Some((w, h, d)) {
            self.stamp_emitters.clear();
            self.animals = Animals::empty(w, h, d);
            self.animals.set_emission(self.emission);
            self.animals.set_remains_look(self.remains_look);
            self.animal_dims = Some((w, h, d));
        }
        self.stands.set_film_now(Some(self.epoch + Duration::from_secs_f64(now.max(0.0))));
        // The vine swaps on the frame clock: a jump clears them, ended ramps go.
        self.vine_fades.begin(now);
        self.vine_fades.retire(now, |_| {});
        self.stands.rebuild_marks(view, flora, sites, vine_slots);
        self.animals.rebuild(view, None);
        // REMAINS: the dead bodies, off the animal layer's list (in site order where two
        // overlap), where animals are stamped (REMAINS-MODEL: else they are figures).
        if self.stamp_remains {
            self.animals.stamp_remains(view, &fauna, Some(&self.lib));
        }
        lap(0);
        let index = |x: u32, y: u32, z: u32| VoxelStaging::index(w, h, x, y, z) as u32;
        // The cells to compose again: everything on a fresh shadow, else what moved.
        let mut cand: Vec<u32> = Vec::new();
        let all = !self.marks_valid || material.whole;
        self.marks_valid = true;
        // Follow the resolved grid before animal composition. A carcass can hide
        // a stamp, and an internal grid reset dirties both old and new cells.
        let scan_emitters = all || !self.sparse;
        if self.emission && scan_emitters {
            self.stamp_emitters.clear();
            self.stamp_emitters.extend(self.stands.stamped().filter_map(|g| {
                let rgb = self.stands.emission(self.stands.at_index(g))?;
                let (x, y, z) = self.stands.xyz(g);
                Some((index(x, y, z), rgb))
            }));
        }
        if all {
            cand.extend(self.marks.keys().copied());
            cand.extend(self.stands.cells().map(|(x, y, z)| index(x, y, z)));
        } else {
            // A crown cell's glyph reads its x neighbours: each dirty cell and its two.
            for &g in self.stands.dirty() {
                let (x, y, z) = self.stands.xyz(g);
                if self.emission && !scan_emitters {
                    let cell = index(x, y, z);
                    if let Some(rgb) = self.stands.emission(self.stands.at_index(g)) {
                        self.stamp_emitters.insert(cell, rgb);
                    } else {
                        self.stamp_emitters.remove(&cell);
                    }
                }
                for dx in [w - 1, 0, 1] {
                    cand.push(index((x + dx) % w.max(1), y, z));
                }
            }
        }
        if self.emission && crate::sink::gpu::pack_timer::enabled() {
            use crate::sink::gpu::pack_timer::tally;
            let stamps = self.stands.stamped().size_hint().0;
            let checked = if scan_emitters { stamps } else { self.stands.dirty().len() };
            tally("#glow stamps", stamps as f64);
            tally("#glow stamps checked", checked as f64);
            tally("#glow stamp emitters", self.stamp_emitters.len() as f64);
        }
        let carcass: Vec<u32> = self.animals.cells().map(|(x, y, z)| index(x, y, z)).collect();
        cand.extend_from_slice(&self.carcass_cells);
        cand.extend_from_slice(&carcass);
        self.carcass_cells = carcass;
        // STEP3-ENCODE: the faces that moved, redrawn locally (whatever the description: the
        // cover is compared with the mirror).
        self.vine_voxels = None;
        let local = self.tiles && !all && self.sparse && self.vines_local(view, flora, now, &mut cand);
        if local {
            // The key no longer names what the tiles were drawn from.
            self.vine_key = None;
        } else if self.tiles {
            let root = |id| flora.cover.vine(id).map(|v| v.root);
            let key = stand::vine_key(flora.cover.face_draws(), root);
            self.vine_mirror.rebuild(flora);
            if all || self.vine_key != Some(key) {
                let old = std::mem::take(&mut self.vine_cells);
                cand.extend(old.keys().copied());
                for v in vine::cells(&flora.cover.draw(), c, root) {
                    if v.kind.tiled() {
                        let t = index(v.x, v.y, v.z);
                        self.vine_cells.insert(t, v);
                        cand.push(t);
                    }
                }
                self.vine_key = Some(key);
                // GLOW-EASE round 2 (`Packer::vine_switches`): a cell keeping its vine with
                // another tile cross-fades from the old one; one gaining or losing it does not.
                if self.vine_fades.on() {
                    for (&t, v) in &self.vine_cells {
                        match old.get(&t) {
                            // EDITOR-VANISH: a still version's tile change shows at once.
                            Some(o) if o.kind == v.kind && !(self.still && o.texel_bytes() != v.texel_bytes()) => {
                                let ((_, ob, oa), (_, nb, na)) = (o.texel_bytes(), v.texel_bytes());
                                self.vine_fades.switch(t, (ob, oa), (nb, na), now);
                            }
                            _ => self.vine_fades.forget(t),
                        }
                    }
                    for t in old.keys().filter(|t| !self.vine_cells.contains_key(t)) {
                        self.vine_fades.forget(*t);
                    }
                }
            }
        }
        lap(1);
        // RF-SWITCH 4b: the candidates sorted, then judged on the pool in chunks (a plant step
        // dirties every stand: hundreds of thousands of cells). Judging reads only; the
        // palette and the shadow move afterwards, in cell order, as the serial walk did.
        match self.pool.as_ref() {
            Some(pool) if cand.len() >= PAR_MARKS => pool.install(|| cand.par_sort_unstable()),
            _ => cand.sort_unstable(),
        }
        cand.dedup();
        let judge = |t: u32| -> Option<(u32, u32, Option<StyleKey>)> {
            let (x, y, z) = (t % w, (t / w) % h, t / (w * h));
            let (word, key) = self.mark_at(x, y, z, t, d).unwrap_or((0, None));
            // Compare by content: the slot a key would take is the one it holds.
            let same = match (self.marks.get(&t).copied(), &key) {
                (None, _) => word == 0,
                (Some((hw, Some(hs))), Some(k)) => {
                    hw & !(0xFF << 16) == word & !(0xFF << 16) && self.palette.key(hs).is_some_and(|hk| key_bits(hk) == key_bits(k))
                }
                (Some((hw, None)), None) => hw == word,
                _ => false,
            };
            (!same).then_some((t, word, key))
        };
        let moved: Vec<(u32, u32, Option<StyleKey>)> = match self.pool.as_ref() {
            Some(pool) if cand.len() >= PAR_MARKS => pool.install(|| {
                let parts: Vec<Vec<_>> = cand.par_chunks(PAR_MARKS / 4).map(|c| c.iter().filter_map(|&t| judge(t)).collect()).collect();
                parts.concat()
            }),
            _ => cand.iter().filter_map(|&t| judge(t)).collect(),
        };
        lap(2);
        for (t, word, key) in moved {
            let held = self.marks.get(&t).copied();
            let slot = key.as_ref().map(|k| match self.palette.acquire(k) {
                Some(s) => Some(s),
                None => {
                    self.style_overflow += 1;
                    None
                }
            });
            let slot = slot.flatten();
            if let Some((_, Some(s))) = held {
                self.palette.release(s);
            }
            let word = match (word, key.is_some()) {
                (0, _) => 0,
                (w, true) => (w & !(0xFF << 16)) | u32::from(slot.unwrap_or(0)) << 16,
                (w, false) => w,
            };
            if word == 0 {
                self.marks.remove(&t);
            } else {
                self.marks.insert(t, (word, slot));
            }
            out.cells.push(t);
            out.words.push(word);
        }
        lap(3);
        self.mark_laps = laps;
        if all {
            // A whole list: every mark the shadow holds, ascending.
            let mut every: Vec<(u32, u32)> = self.marks.iter().map(|(&t, &(w, _))| (t, w)).collect();
            every.sort_unstable();
            out.cells.clear();
            out.words.clear();
            out.cells.extend(every.iter().map(|e| e.0));
            out.words.extend(every.iter().map(|e| e.1));
            out.whole = true;
        }
    }

    /// RF-SWITCH 3: **this version's [`MarkGlow`]** at frame-clock `now`: the packer's
    /// `glow_delta` and `ease_step` sources less the stands' (the instances carry those).
    /// Steady: the carcasses' emitters, and without GLOW-EASE every emitting
    /// mark cell's and tiled vine cell's. With it, those mark and vine emitters are flowers
    /// on their ramps (each at its nectar fill), moved to this version's targets at `now`.
    fn mark_glow(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, now: f64) -> MarkGlow {
        let c = view.config;
        let (w, h) = (c.width, c.height);
        let index = |x: u32, y: u32, z: u32| VoxelStaging::index(w, h, x, y, z) as u32;
        let mut steady: Vec<([u32; 3], [f32; 3])> = Vec::new();
        if self.emission {
            for (x, y, z) in self.animals.cells() {
                if let Some(rgb) = self.animals.emission(self.animals.at(i64::from(x), i64::from(y), z)) {
                    steady.push(([x, y, z], rgb));
                }
            }
        }
        match self.ease.as_mut() {
            Some(ease) => {
                // Each open flower's nectar fill by the air cell its tile is drawn in
                // (`Packer::ease_step`'s rule).
                self.ease_fill.clear();
                if ease.ease.nectar {
                    let full = flora.config.latticevine.nectar_per_flower();
                    for f in flora.cover.flowers() {
                        let (ox, oy, oz) = f.face.dir.offset();
                        let y = i64::from(f.face.y) + oy;
                        let Some(z) = c.wrap().z(i64::from(f.face.z) + oz) else { continue };
                        if y < 0 || y >= i64::from(h) {
                            continue;
                        }
                        let x = (i64::from(f.face.x) + ox).rem_euclid(i64::from(w)) as u32;
                        let fill = if full > 0.0 { (f.nectar / full).clamp(0.0, 1.0) } else { 1.0 };
                        let e = self.ease_fill.entry(index(x, y as u32, z)).or_insert(0.0);
                        *e = e.max(fill as f32);
                    }
                }
                let fill = |cell: u32| f64::from(self.ease_fill.get(&cell).copied().unwrap_or(0.0));
                let mut targets = Vec::with_capacity(self.stamp_emitters.len());
                for (&cell, &rgb) in &self.stamp_emitters {
                    let seed = glow_ease::cell_seed(cell);
                    targets.push(EaseTarget { cell, rgb, level: ease.ease.flower_level(fill(cell)), kind: EaseKind::Flower, seed });
                }
                let mouth = srgb_linear(colours::BELL_MOUTH);
                for (&cell, v) in &self.vine_cells {
                    if v.accent.emissive() {
                        let seed = glow_ease::cell_seed(cell);
                        targets.push(EaseTarget { cell, rgb: mouth, level: ease.ease.flower_level(fill(cell)), kind: EaseKind::Flower, seed });
                    }
                }
                targets.sort_unstable_by_key(|t| t.cell);
                // EDITOR-VANISH: a still version's emitters lit or let go at once.
                ease.update_as(now, targets, self.still);
            }
            None if self.emission => {
                for (&cell, &rgb) in &self.stamp_emitters {
                    steady.push(([cell % w, (cell / w) % h, cell / (w * h)], rgb));
                }
                for v in self.vine_cells.values() {
                    if let Some(rgb) = colours::vine_emission(v.accent) {
                        steady.push(([v.x, v.y, v.z], srgb_linear(rgb)));
                    }
                }
            }
            None => {}
        }
        steady.sort_unstable_by_key(|&([x, y, z], _)| (z, y, x));
        MarkGlow { dims: (w, h), steady, ease: self.ease.clone(), vines: self.vine_fades.clone() }
    }

    /// The mark word cell `(x, y, z)` (texture index `t`) draws, and its style key: a
    /// carcass, else a ground mark or vine cell of the mark pass, else a tile vine cell.
    /// The word's `a` is the slot to be taken for a keyed mark (filled by the caller).
    fn mark_at(&self, x: u32, y: u32, z: u32, t: u32, depth: u32) -> Option<(u32, Option<StyleKey>)> {
        if z >= depth {
            return None;
        }
        let (xi, yi) = (i64::from(x), i64::from(y));
        let beast = self.animals.at(xi, yi, z);
        if let Some(style) = self.animals.style(beast) {
            let emit = self.animals.emission(beast);
            let key: StyleKey = (style, 0, [None; 2], emit.map(|e| emit_key(e, false)));
            let glyph = match emit {
                Some(_) => appearance::animal_emissive_glyph(beast.glyph()),
                None => beast.glyph(),
            };
            let r = PART_ANIMAL_INTERIM << 2 | (glyph.0 & 7) << 5;
            let b = self.animals.pose_at(xi, yi, z);
            return Some((mark_word(r, b, 0, MARK_OVER_PLANTS), Some(key)));
        }
        let p = self.stands.at(xi, yi, z);
        let class = appearance::plant_class(p);
        if class != PART_NONE {
            let stands = &self.stands;
            let mut glyph = appearance::plant_glyph(p, !stands.crown_continues(p, xi - 1, y, z), !stands.crown_continues(p, xi + 1, y, z));
            let emits = stands.emission(p);
            if matches!(p, Part::Crown { .. }) && emits.is_some() {
                glyph = appearance::emissive_glyph(glyph);
            }
            let key = stands.style(p).map(|style| {
                let cell = stands.model_cell(p);
                let faces = cell.map_or([None; 2], |(sp, tag)| self.faces.faces(sp, tag));
                // This is the marks-only grid. Its crowns are plain vines, which have no
                // stand instance for the GPU plant pass to draw.
                let role = if matches!(p, Part::Crown { .. }) {
                    cubarium_gpu::voxel::ROLE_VINE_MARK
                } else {
                    role_of(cell.map(|(_, tag)| tag))
                };
                (style, role, faces, emits.map(|e| emit_key(e, stands.emits_whole(p))))
            });
            let r = class << 2 | (glyph.0 & 7) << 5;
            let flags = if self.lit { MARK_B_CANOPY } else { 0 };
            return Some((mark_word(r, 0, 0, flags), key));
        }
        let v = self.vine_cells.get(&t)?;
        let (glyph, b, a) = v.texel_bytes();
        Some((mark_word((glyph & 7) << 5, b, a, 0), None))
    }

    // --- instances -----------------------------------------------------------------------

    /// STEP3-ENCODE: from `since` (the flora's changes since the last version) when the
    /// sparse walk can follow it ([`changes`]), else every stand walked.
    #[allow(clippy::too_many_arguments)]
    fn encode_instances(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, now: f64, settle: bool, still: bool, since: Option<&StandChanges>, out: &mut Encoded) {
        crate::sink::gpu::pack_timer::lap!("encode: before instances");
        let rebased = self.rebase(now);
        let t0 = (now - self.epoch_s) as f32;
        self.changes.clear();
        let material = std::mem::take(&mut out.material);
        let sparse = match since {
            Some(c) if self.sparse && !settle => self.instances_sparse(view, flora, c, &material, now, t0, still, out),
            _ => false,
        };
        out.material = material;
        if !sparse {
            self.instances_full(view, flora, now, t0, settle, still, out);
        }
        crate::sink::gpu::pack_timer::lap!("instances: walk");
        out.sparse = sparse;
        out.visits = self.visits;
        out.vine_voxels = self.vine_voxels;
        out.unmodelled = self.track.unmodelled.len();
        // A new epoch: every record still fading goes again with its `t0` from it.
        for slot in rebased {
            if let Some(l) = self.live.get(&slot) {
                out.upserts.push(l.rec);
                self.changes.push(SlotChange { slot, bits: change::EPOCH, was: None, now: None });
            }
        }
        out.upserts.sort_by_key(|r| r.slot);
        out.upserts.dedup_by_key(|r| r.slot);
        // One change a slot, its bits together (a box before from the first, after from the
        // last; an epoch's re-send carries none of its own).
        let mut ch = std::mem::take(&mut self.changes);
        ch.sort_unstable_by_key(|c| c.slot);
        let mut merged: Vec<SlotChange> = Vec::with_capacity(ch.len());
        for c in ch.drain(..) {
            match merged.last_mut() {
                Some(m) if m.slot == c.slot => {
                    m.bits |= c.bits;
                    if c.now.is_some() {
                        m.now = c.now;
                    }
                    if m.was.is_none() {
                        m.was = c.was;
                    }
                }
                _ => merged.push(c),
            }
        }
        merged.retain(|c| out.removes.binary_search(&c.slot).is_err());
        self.changes = ch;
        out.changes = merged;
        crate::sink::gpu::pack_timer::lap!("instances: changes");
    }

    /// **Every stand walked** (the full compare): each stand's answer from the parallel
    /// compare taken in, in stand order; then every live slot no stand claimed.
    #[allow(clippy::too_many_arguments)]
    fn instances_full(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, now: f64, t0: f32, settle: bool, still: bool, out: &mut Encoded) {
        // RF-SWITCH: the compare runs read-only in parallel chunks on the pool (serial, it
        // was 43-45 ms of World 5's encode over 149k stands); its answers are applied here in
        // stand order, so slots, rows and records come out as the serial compare made them.
        let mut pre = std::mem::take(&mut self.pre);
        {
            let judge = self.judge(now, settle);
            let one = |s: &Stand| judge.pre(view, flora, s, false);
            match &self.pool {
                Some(pool) => pool.install(|| {
                    (0..flora.stands.len()).into_par_iter().with_min_len(PAR_STANDS)
                        .map(|i| one(&flora.stands[i])).collect_into_vec(&mut pre)
                }),
                None => {
                    pre.clear();
                    pre.extend(flora.stands.iter().map(one));
                }
            }
        }
        self.seen.clear();
        self.track.unmodelled.clear();
        crate::sink::gpu::pack_timer::lap!("instances: compare");
        // EDITOR-VANISH: a still version's changes are recorded settled (drawn as they stand).
        for (stand, p) in flora.stands.iter().zip(pre.drain(..)) {
            self.walk_one(view, flora, stand, p, now, t0, settle || still, out);
        }
        self.pre = pre;
        crate::sink::gpu::pack_timer::lap!("instances: apply");
        // MYC-DRAW: the troops' caps after the stands; a cap gone is among the unseen below.
        self.walk_caps(view, flora, now, t0, settle || still, out);
        // Stands gone: leaving, then removed once their fade has passed.
        let mut unseen: Vec<u32> = self.live.keys().copied().filter(|s| !self.seen.contains(s)).collect();
        unseen.sort_unstable();
        self.leave_unseen(&unseen, now, t0, settle, still, out);
        crate::sink::gpu::pack_timer::lap!("instances: unseen");
        self.track_full(view, flora, now);
        crate::sink::gpu::pack_timer::lap!("instances: track");
    }

    /// **The f32 clock's epoch** (RF-LIFE's `t0` and frame clock are f32 seconds from it).
    /// Moved to `now` (whole seconds) on the first version and once `now` is [`REBASE_S`]
    /// past it (or before it: a clock that went back): every record still fading has its
    /// `t0` re-counted from the new epoch, from its fade's end in f64, so no fade moves; the
    /// slots are returned to be sent again. The packet carries the epoch
    /// ([`Encoded::epoch`]), so the GPU's clock and these records change epoch at one flip.
    fn rebase(&mut self, now: f64) -> Vec<u32> {
        if now >= self.epoch_s && now - self.epoch_s < REBASE_S {
            return Vec::new();
        }
        let epoch = now.floor();
        let mut slots = Vec::new();
        for (&slot, l) in self.live.iter_mut() {
            if let Some(end) = l.fade_end {
                l.rec.t0 = (end - self.fade_s - epoch) as f32;
                slots.push(slot);
            }
        }
        self.epoch_s = epoch;
        slots
    }

    /// The read-only half of the compare, borrowing what it reads.
    fn judge(&self, now: f64, settle: bool) -> Judge<'_> {
        Judge {
            lib: &self.lib,
            shapes: &self.shapes,
            states: &self.states,
            slots: &self.slots,
            live: &self.live,
            plants: &self.plants,
            cover_looks: self.cover_looks,
            candle: self.candle.as_ref(),
            emission: self.emission,
            caps: &self.cap_by_id,
            now,
            settle,
        }
    }

    /// One stand's answer taken in: a held record touched only when its site, wind or discs
    /// moved or its fade ended; a changed one recorded (in a new slot for a new stand).
    #[allow(clippy::too_many_arguments)]
    fn apply(&mut self, flora: FloraView<'_>, stand: &Stand, want: &Want, judged: Judged, now: f64, t0: f32, settle: bool, out: &mut Encoded) {
        match judged {
            Judged::Holds { slot, quiet, ended, moved } => {
                self.seen.insert(slot);
                if !(quiet || ended || moved) {
                    return;
                }
                let l = self.live.get_mut(&slot).expect("held");
                // The root can change while the drawn anchor holds. Remember the
                // new source for the next sparse walk even when nothing is sent.
                l.stand = *stand;
                if !(quiet || ended) {
                    return;
                }
                let was = l.rec;
                let mut bits = 0;
                if ended {
                    // The fade window has passed: previous := current.
                    settle_record(&mut l.rec);
                    l.fade_end = None;
                    bits |= change::SETTLED;
                }
                if quiet {
                    if l.rec.site != want.site || l.rec.wind != want.wind {
                        bits |= change::MOTION;
                    }
                    if l.rec.discs != want.discs {
                        bits |= change::LIGHT;
                    }
                    l.rec.site = want.site;
                    l.rec.wind = want.wind;
                    l.rec.discs = want.discs;
                    l.discs = want.discs;
                }
                let rec = l.rec;
                out.upserts.push(rec);
                self.note(slot, bits, Some(&was), Some(&rec));
            }
            Judged::Changed { slot, bands, fruit_band } => {
                let slot = match slot {
                    Some(s) => s,
                    None => {
                        let s = self.slots.take(stand.id);
                        out.slots.push((s, stand.id));
                        s
                    }
                };
                self.seen.insert(slot);
                let held = self.live.get(&slot);
                let prev = held.map(|l| l.rec);
                let rec = self.record(slot, stand.id, want, prev, t0, settle);
                // STEP3-ENCODE: what moved, for a receiver that rebuilds only that.
                let bits = match held {
                    None => change::GEOMETRY | change::NEW,
                    Some(l) if l.rec.leaving() => change::GEOMETRY,
                    Some(l) => {
                        let (k, nk) = (l.key, key_of(want));
                        let mut b = 0;
                        // The kept cells, anchor or turn moved; a fill or accent crossing no
                        // cell's threshold moves none (APPEARANCE below, for the accent).
                        if (k.0, k.1, k.2) != (nk.0, nk.1, nk.2) || kept_moved(&self.shapes, &l.rec, &rec, want.fruit) {
                            b |= change::GEOMETRY;
                        }
                        if k.3 != nk.3 || l.rec.accent != rec.accent {
                            b |= change::APPEARANCE;
                        }
                        if k.5 != nk.5 || l.rec.discs != rec.discs {
                            b |= change::LIGHT;
                        }
                        if l.rec.site != rec.site || l.rec.wind != rec.wind {
                            b |= change::MOTION;
                        }
                        b
                    }
                };
                let fade_end = (!settle).then_some(now + self.fade_s);
                self.live.insert(slot, Live { rec, bands, fruit_band, key: key_of(want), stand: *stand, discs: want.discs, fade_end });
                if let Some(end) = fade_end {
                    self.track.due(end, slot);
                }
                self.rows_for(flora, want.shape, want.look, stand.species, &mut out.rows);
                out.upserts.push(rec);
                self.note(slot, bits, prev.as_ref(), Some(&rec));
            }
        }
    }

    /// The record of a stand drawing `want` in `slot`, after `prev` (its last record, if
    /// it had one), its change starting at `t0` (seconds from the epoch).
    fn record(&self, slot: u32, id: u64, want: &Want, prev: Option<Instance>, t0: f32, settle: bool) -> Instance {
        let mut r = Instance {
            slot,
            id: split_id(id),
            anchor: want.anchor,
            shape: want.shape,
            prev_shape: NO_SHAPE,
            bits: u32::from(want.quarter & 3) | BIT_ALIVE | u32::from(want.species) << SPECIES_SHIFT | want.order,
            look: want.look,
            fill: want.fill_q(),
            prev_fill: [0; LAYERS],
            accent: want.accent(),
            prev_accent: 0,
            t0,
            site: want.site,
            wind: want.wind,
            emit: u32::from(want.curve),
            discs: want.discs,
        };
        if let Some(p) = prev {
            // From what it drew: a stand coming back while leaving grows from its ghost.
            r.prev_shape = p.shape;
            r.prev_fill = p.fill;
            r.prev_accent = p.accent;
            r.look |= (p.look & 0xFF) << 8;
            r.emit |= (p.emit & 0xFFFF) << 16;
        } else {
            r.look |= (want.look & 0xFF) << 8;
            r.emit |= u32::from(want.curve) << 16;
        }
        if settle {
            r.prev_shape = r.shape;
            r.prev_fill = r.fill;
            r.prev_accent = r.accent;
            r.look = (want.look & 0xFF) * 0x101;
            r.emit = u32::from(want.curve) * 0x1_0001;
            r.bits |= BIT_SETTLED;
        }
        r
    }

    /// What `stand` draws now, or `None` when it draws nothing (hidden, or no model):
    /// [`Judge::want_of`], making the shapes it needs first.
    fn want(&mut self, view: &VoxelView<'_>, flora: FloraView<'_>, stand: &Stand) -> Option<Want> {
        loop {
            let need = match self.judge(0.0, false).want_of(view, flora, stand, false) {
                Ok(None) => return None,
                Ok(Some((w, state))) => {
                    if let Some((id, s)) = state {
                        self.states.insert(id, s);
                    }
                    return Some(w);
                }
                Err(need) => need,
            };
            match need {
                Need::Dressed(base, draw) => self.dressed(base, draw).ok()?,
                Need::Under { base, quarter, over, over_quarter } => self.under(base, quarter, over, over_quarter).ok()?,
                Need::Glyph(cells) => self.glyph(cells).ok()?,
            };
        }
    }
    /// Shape `base` with the fruit `draw` dressed on, made on first use.
    fn dressed(&mut self, base: u32, draw: crate::voxel::fruit::FruitDraw) -> Result<u32> {
        let mut d = draw;
        d.ripe = false;
        let key = ShapeKey::Dressed { base, draw: d };
        if let Some(id) = self.shapes.get(&key) {
            return Ok(id);
        }
        let cells = self.shapes.model_cells(base);
        let dressed = crate::voxel::fruit::dress(&cells, d, self.lib.voxel_m().unwrap_or(0.0));
        let top = self.shapes.shapes[base as usize].top;
        let def = shape_def(&dressed.cells, top, Some((dressed.base, dressed.top)), self.shapes.order);
        self.shapes.insert(key, def)
    }

    /// RF-SWITCH: the dev glyph of `cells` ([`glyph_cells`]), made on first use: ranked root
    /// up by height, its rows in the species' glyph colours.
    fn glyph(&mut self, cells: Vec<ModelCell>) -> Result<u32> {
        let key = glyph_key(&cells);
        if let Some(id) = self.shapes.get(&key) {
            return Ok(id);
        }
        let def = shape_def(&cells, top_of(&cells), None, GrowOrder::RootUp);
        let id = self.shapes.insert(key, def)?;
        self.shapes.glyphs.insert(id);
        Ok(id)
    }

    /// RENDER-UNDER (`stand::in_front_of_trunk`): shape `base` at `quarter`, beneath a plant
    /// drawn with shape `over` at `over_quarter` on the same anchor, its cells inside that
    /// plant's trunk moved toward the camera (`z − 1`, …) to the first cell the trunk does not
    /// hold, a moved cell landing on one of its own dropped. Made on first use. Unlike the
    /// stamp, it works on the unthinned shape and ignores the world's front edge; a moved
    /// cell then thins by its new offset.
    fn under(&mut self, base: u32, quarter: u8, over: u32, over_quarter: u8) -> Result<u32> {
        let key = ShapeKey::Under { base, quarter, over, over_quarter };
        if let Some(id) = self.shapes.get(&key) {
            return Ok(id);
        }
        let turned = |q: u8, o: [i32; 3]| {
            let (dx, dz) = model::turn(q, o[0], o[2]);
            (dx, o[1], dz)
        };
        let mut trunk: Vec<(i32, i32, i32)> = self.shapes.shapes[over as usize]
            .cells
            .iter()
            .filter(|c| Tag::from_byte(c.tag) == Some(Tag::Trunk))
            .map(|c| turned(over_quarter, c.offset))
            .collect();
        trunk.sort_unstable();
        let src = self.shapes.shapes[base as usize].clone();
        let mut own: Vec<(i32, i32, i32)> =
            src.cells.iter().map(|c| turned(quarter, c.offset)).filter(|p| trunk.binary_search(p).is_err()).collect();
        own.sort_unstable();
        let back = (4 - (quarter & 3)) & 3;
        let mut cells = Vec::with_capacity(src.cells.len());
        for c in &src.cells {
            let p = turned(quarter, c.offset);
            if trunk.binary_search(&p).is_err() {
                cells.push(*c);
                continue;
            }
            let mut f = p;
            while trunk.binary_search(&f).is_ok() {
                f.2 -= 1;
            }
            match own.binary_search(&f) {
                Ok(_) => continue,
                Err(at) => own.insert(at, f),
            }
            let (dx, dz) = model::turn(back, f.0, f.2);
            cells.push(ShapeCell { offset: [dx, f.1, dz], ..*c });
        }
        self.shapes.insert(key, ShapeDef { cells, ..src })
    }

    /// The colour rows a stand of `species` drawing `shape` in colour state `look` needs, not
    /// yet sent, into `out` (the keys `Stands::stamp_model` gives its cells).
    fn rows_for(&mut self, flora: FloraView<'_>, shape: u32, look: u32, species: Species, out: &mut Vec<(u32, StyleKey)>) {
        let look = look & 0xFF;
        if !self.rows_done.insert((shape, look)) {
            return;
        }
        let wilt = (look & 15) as u8;
        let lip = match (look >> 4) & 3 {
            1 => colours::Lip::Fruiting,
            2 => colours::Lip::Ripe,
            _ => colours::Lip::None,
        };
        let cured = look >> 6 & 1 != 0;
        let crop_ripe = look >> 7 & 1 != 0;
        let straw = flora.config.species(species).cured_srgb;
        let glyph = self.shapes.glyphs.contains(&shape);
        let def = &self.shapes.shapes[shape as usize];
        let (top, fruit_ramp) = (def.top, def.fruit);
        let mut keys: Vec<ModelKey> = Vec::new();
        for c in &def.cells {
            let Some(tag) = Tag::from_byte(c.tag).or((c.tag == Tag::Fruit.to_byte()).then_some(Tag::Fruit)) else { continue };
            let dy = c.offset[1];
            let (tag, band) = match tag {
                Tag::Fallen(i) => (Tag::Foliage(i), colours::BANDS - 1),
                Tag::Fruit => {
                    let (base, ftop) = fruit_ramp.unwrap_or((0, 0));
                    (Tag::Fruit, colours::band(dy - base, ftop - base))
                }
                t => (t, colours::band(dy, top)),
            };
            let crown = matches!(tag, Tag::Foliage(_) | Tag::Drape(_) | Tag::Fruit);
            let (tint, ripes): (u8, &[bool]) = match tag {
                Tag::Trunk => (0, &[true]),
                Tag::Fruit => (0, if crop_ripe { &[true] } else { &[false] }),
                Tag::Foliage(_) | Tag::Drape(_) | Tag::Fallen(_) if cured => (0, &[true]),
                Tag::Foliage(_) | Tag::Drape(_) | Tag::Fallen(_) => (wilt, &[true]),
                // Shown or not by ripeness: both rows (the GPU picks by the accent fill).
                Tag::Accent => {
                    if c.material != model::WARM { (0, &[true]) } else { (0, &[false, true]) }
                }
            };
            for &ripe in ripes {
                keys.push(ModelKey {
                    species,
                    tag,
                    material: c.material,
                    band,
                    wilt: tint,
                    heart: tag == Tag::Accent,
                    ripe,
                    lip: if matches!(tag, Tag::Foliage(_)) && c.material == model::named_index("p2") { lip } else { colours::Lip::None },
                    cured: cured && straw != 0 && crown && tag != Tag::Fruit,
                });
            }
        }
        for key in keys {
            let i = key.index();
            if self.rows_sent[i / 64] >> (i % 64) & 1 != 0 {
                continue;
            }
            self.rows_sent[i / 64] |= 1 << (i % 64);
            let row: StyleKey = if glyph {
                // A dev glyph draws as the stamp drew its parts: one style, no role, no
                // faces, no emission (`style_of` at a full crown, wilted by the key's tint).
                let wilt = f32::from(key.wilt) / f32::from(model::WILT_LEVELS - 1);
                (stand::glyph_style(species, wilt, (key.cured && straw != 0).then_some(straw)), role_of(None), [None; 2], None)
            } else {
                let (style, glow) = stand::model_colours(key, (straw != 0).then_some(straw), self.emission);
                (style, role_of(Some(key.tag)), self.faces.faces(species, key.tag), glow.map(|g| emit_key(srgb_linear(g.rgb), g.whole)))
            };
            out.push((i as u32, row));
        }
    }
}

/// Previous := current: what a record says once its fade has passed (and what a leaving
/// record fades out from).
fn settle_record(r: &mut Instance) {
    r.prev_shape = r.shape;
    r.prev_fill = r.fill;
    r.prev_accent = r.accent;
    r.look = (r.look & 0xFF) * 0x101;
    r.emit = (r.emit & 0xFFFF) | (r.emit & 0xFFFF) << 16;
    r.bits |= BIT_SETTLED;
}

/// `species`' plant model in `lib`, if it serves this voxel size.
fn lib_has(lib: &ModelLibrary, species: Species) -> Option<&model::PlantModel> {
    lib.plant(species)
}

/// A stand's canopy discs, one per foliage layer (`Canopy::stand_discs`, light.rs, packed by
/// [`pack_disc`]): transmission rounded to 1/1024, layers letting everything through left out.
fn discs_of(flora: FloraView<'_>, stand: &Stand) -> [[u32; 2]; LAYERS] {
    let mut out = [[0u32; 2]; LAYERS];
    let mut k = 0;
    for layer in flora.layers(stand) {
        if k == LAYERS {
            break;
        }
        let t = (-layer.optical_depth).exp();
        let t = (t * 1024.0).round() / 1024.0;
        if t.is_nan() || t >= 1.0 || layer.cell <= 0 {
            continue;
        }
        let r = layer.radius_v.max(0.0);
        let cell = layer.cell.min(i64::from(u16::MAX)) as u16;
        out[k] = pack_disc(cell, (t * 1024.0).round() as u16, r.floor() as u32, (r * r).floor() as u32);
        k += 1;
    }
    out
}

/// **The sky-cut's boxes of a material lane** (the hosted pack's rule, `Packer`'s
/// `core_terrain`): one box per 8³ brick column holding records, its rows those the records
/// span; whole for a whole lane or past 4096 boxes.
fn boxes_of(material: &Lane, c: &cubarium_voxel::Config) -> super::CoreTerrain {
    use super::CoreTerrain;
    use cubarium_gpu::voxel::BRICK;
    use cubarium_gpu::wgpu_backend::render_core::skycut::CellBox;
    if material.whole {
        return CoreTerrain::Whole;
    }
    if material.cells.is_empty() {
        return CoreTerrain::Nothing;
    }
    let (w, h, d) = (c.width, c.height, c.depth);
    let mut cols: FxHashMap<(u32, u32), (u32, u32)> = FxHashMap::default();
    for &t in &material.cells {
        let (x, y, z) = (t % w, (t / w) % h, t / (w * h));
        let e = cols.entry((x / BRICK, z / BRICK)).or_insert((y, y));
        *e = (e.0.min(y), e.1.max(y));
    }
    if cols.len() > 4096 {
        return CoreTerrain::Whole;
    }
    let mut boxes: Vec<CellBox> = cols
        .into_iter()
        .map(|((bx, bz), (y0, y1))| CellBox { x: bx * BRICK..((bx + 1) * BRICK).min(w), y: y0..y1 + 1, z: bz * BRICK..((bz + 1) * BRICK).min(d) })
        .collect();
    boxes.sort_by_key(|b| (b.z.start, b.x.start));
    CoreTerrain::Boxes(boxes)
}

/// **RF-LIFE's timing from the presentation config** (`LifeTiming`'s own doc): the foliage
/// fade, the grow-in and its jitter from `[plants]`, the colour fade from `[light]`. The
/// encoder's fade window is its `window()`, so a slot is settled or removed here only once
/// the GPU's fades of it are over.
pub fn life_timing(cfg: &VoxelConfig) -> cubarium_gpu::wgpu_backend::life_feed::LifeTiming {
    cubarium_gpu::wgpu_backend::life_feed::LifeTiming {
        fade_s: cfg.foliage_fade_s.max(0.0) as f32,
        grow_s: cfg.plants.grow_s.max(0.0) as f32,
        jitter: cfg.plants.jitter.clamp(0.0, 1.0) as f32,
        colour_fade_s: cfg.light.colour_fade_s.max(0.0),
    }
}

// --- the compare, read-only ----------------------------------------------------------------

/// Stands a parallel task takes at least (the compare is about 0.3 µs a stand; tests split
/// their few stands across tasks).
const PAR_STANDS: usize = if cfg!(test) { 2 } else { 2048 };

/// RF-SWITCH 4b: the mark walk judges its candidate cells on the pool from this many on (in
/// chunks of a quarter of it); fewer go serially.
const PAR_MARKS: usize = if cfg!(test) { 8 } else { 16_384 };

/// The mark walk's laps ([`Encoded::mark_laps`]).
pub const MARK_LAPS: usize = 5;

/// Seconds from the epoch past which it moves ([`Encoder::rebase`]): an f32 there resolves
/// 2^14 · 2^-23 s ≈ 2 ms, an eighth of a 60 fps frame, where ten days (the uptime the f32
/// clock would otherwise reach) resolve 1/16 s and fades step visibly.
pub const REBASE_S: f64 = 16_384.0;

/// A shape [`Judge::want_of`] needs that the library lacks: made on first use, serially.
enum Need {
    Dressed(u32, crate::voxel::fruit::FruitDraw),
    Glyph(Vec<ModelCell>),
    Under { base: u32, quarter: u8, over: u32, over_quarter: u8 },
}

/// One stand's answer from the parallel compare.
enum Pre {
    /// Draws nothing; `true` when its species has no model (counted in [`Encoded::unmodelled`]).
    Hidden(bool),
    /// Needs a shape made first: the serial half asks again.
    Serial,
    /// Draws `Want`, with its foliage state to remember (when it moved) and the verdict.
    Drawn(Want, Option<(u64, u8)>, Judged),
}

/// The verdict on a stand's record.
#[derive(Clone, Copy)]
enum Judged {
    /// Its record in `slot` holds: `quiet` when its site, wind or discs moved (sent, no new
    /// `t0`); `ended` when its fade window has passed (a settled record follows).
    /// A `moved` root alone updates the source without sending a record.
    Holds { slot: u32, quiet: bool, ended: bool, moved: bool },
    /// A new record, in `slot` (`None`: a new stand, a slot to take), keeping its cells
    /// within these bands.
    Changed { slot: Option<u32>, bands: [Band; LAYERS], fruit_band: Band },
}

/// Whether `a` and `b`, of one shape, keep different cells of it (the GPU's keep rule,
/// life_feed.rs: a foliage or drape cell while its layer's fill is full or past the cell's
/// threshold; a warm accent while the accent is full, a fruit's past its fruit threshold).
fn kept_moved(shapes: &ShapeLib, a: &Instance, b: &Instance, fruit: bool) -> bool {
    if a.fill == b.fill && a.accent == b.accent {
        return false;
    }
    let keep = |t: f64, f: u32| f >= FULL || ((t * f64::from(FULL)) as u32) < f;
    let id = b.stand_id();
    shapes.shapes[b.shape as usize].cells.iter().any(|c| match Tag::from_byte(c.tag) {
        Some(Tag::Foliage(l) | Tag::Drape(l)) => {
            let i = usize::from(l);
            i < LAYERS && a.fill[i] != b.fill[i] && {
                let t = model::keep_threshold(id, c.offset, l);
                keep(t, a.fill[i]) != keep(t, b.fill[i])
            }
        }
        Some(Tag::Accent) if c.material == model::WARM && a.accent != b.accent => {
            if fruit {
                let t = model::keep_threshold(id, c.offset, model::FRUIT_LAYER);
                keep(t, a.accent) != keep(t, b.accent)
            } else {
                (a.accent == FULL) != (b.accent == FULL)
            }
        }
        _ => false,
    })
}

/// What a visible part was compared on ([`Live::key`]).
fn key_of(w: &Want) -> (u32, u8, u32, u32, u32, u8) {
    (w.anchor, w.quarter, w.shape, w.look, if w.fruit { 0 } else { w.accent() }, w.curve)
}

/// What the compare reads of the encoder, shared by the pool's tasks.
struct Judge<'a> {
    lib: &'a ModelLibrary,
    shapes: &'a ShapeLib,
    states: &'a FxHashMap<u64, u8>,
    slots: &'a Slots,
    live: &'a FxHashMap<u32, Live>,
    plants: &'a PlantConfig,
    cover_looks: bool,
    candle: Option<&'a Candle>,
    emission: bool,
    /// MYC-DRAW: this version's troop caps by draw id ([`Encoder::walk_caps`]).
    caps: &'a FxHashMap<u64, cubarium_voxel_flora::CapDraw>,
    now: f64,
    settle: bool,
}

impl Judge<'_> {
    fn pre(&self, view: &VoxelView<'_>, flora: FloraView<'_>, stand: &Stand, keep_perch: bool) -> Pre {
        match self.want_of(view, flora, stand, keep_perch) {
            Err(_) => Pre::Serial,
            Ok(None) => Pre::Hidden(lib_has(self.lib, stand.species).is_none()),
            Ok(Some((w, state))) => {
                let j = self.judged(stand, &w);
                Pre::Drawn(w, state, j)
            }
        }
    }

    /// Whether `stand`'s record holds for `want`, or the bands of a new one.
    fn judged(&self, stand: &Stand, want: &Want) -> Judged {
        let slot = self.slots.get(stand.id);
        if let Some(s) = slot
            && let Some(l) = self.live.get(&s)
            && !l.rec.leaving()
            && l.key == key_of(want)
            && (!want.thinned || l.bands.iter().zip(&want.fills).all(|(b, &f)| b.holds(effective(f))))
            && (!want.fruit || l.fruit_band.holds(effective(want.ripe)))
        {
            let quiet = l.rec.site != want.site || l.rec.wind != want.wind || l.rec.discs != want.discs;
            let ended = l.fade_end.is_some_and(|e| self.settle || self.now >= e);
            return Judged::Holds { slot: s, quiet, ended, moved: !l.same_root(stand) };
        }
        let (bands, fruit_band) = bands(self.shapes, stand.id, want);
        Judged::Changed { slot, bands, fruit_band }
    }

    /// What `stand` draws now, or `None` when it draws nothing (hidden, or no model), with
    /// its foliage state to remember when that moved; `Err` when a shape it needs is not
    /// made yet.
    #[allow(clippy::type_complexity)]
    fn want_of(&self, view: &VoxelView<'_>, flora: FloraView<'_>, stand: &Stand, keep_perch: bool) -> std::result::Result<Option<(Want, Option<(u64, u8)>)>, Need> {
        // COVER-WIRE-2: with the cover looks on, a stand of a species they draw (in a world
        // without the cover field, every springturf, velvetpad and stonecushion) is drawn once,
        // as its cover brick: no plant instance besides.
        if self.cover_looks && crate::voxel::cover_feed::drawn(stand.species) {
            return Ok(None);
        }
        // MYC-DRAW: a troop's cap is drawn at its own size, its lip lit as the troop says.
        let cap = if stand::is_cap(stand.id) { self.caps.get(&stand.id) } else { None };
        let wood = match cap {
            Some(_) => stand.wood,
            None => match stand::visible_wood(flora, stand) {
                Some(w) => w,
                None => return Ok(None),
            },
        };
        let model = lib_has(self.lib, stand.species);
        let live = model.and_then(|_| self.slots.get(stand.id)).and_then(|s| self.live.get(&s));
        let perch = if keep_perch && stand.species == Species::Glowcap && stand.place == FaceLayer::Fungus && model.is_some() {
            live.and_then(|l| l.perch(view.config, stand))
        } else {
            None
        };
        let site = perch.map_or_else(|| stand::drawn_site(view, flora, stand), |(site, _)| site);
        let drawn = Stand { site, wood, ..*stand };
        let Some(m) = model else { return self.glyph_want(view, flora, stand, &drawn) };
        let sc = flora.config.species(drawn.species);
        let picked = match cap {
            Some(c) => m.pick_cap(c.size, drawn.id),
            None => m.pick_sized(sc.crown_height_m_at(drawn.wood), sc.crown_radius_m_at(drawn.wood), drawn.id),
        };
        let Some((step, variant)) = picked else { return Ok(None) };
        // The foliage state, switched at once (the plant pass grows the change in).
        let n = m.state_count().min(sc.foliage_state_below.len() + 1);
        let mut remember = None;
        let state = if n >= 2 {
            let below = &sc.foliage_state_below[..n - 1];
            let f = stand::total_foliage_fraction(&drawn, sc);
            let held = self.states.get(&drawn.id).copied();
            let at = match held {
                Some(s) if usize::from(s) < n => model::next_state(usize::from(s), f, below, sc.foliage_state_hysteresis),
                _ => model::state_at(f, below),
            };
            if held != Some(at as u8) {
                remember = Some((drawn.id, at as u8));
            }
            Some(stand::StateDraw { step, variant, track: model::FoliageTrack::settled(at as u8) })
        } else {
            None
        };
        let mut inp = stand::model_inputs_at(flora, &drawn, self.emission, state, perch.map(|(_, y)| y));
        if let Some(c) = cap {
            inp.lip = stand::cap_lip(c, self.emission);
        }
        let Some(base) = self.shapes.get(&ShapeKey::Model {
            species: drawn.species.index() as u8,
            step: step as u32,
            variant: variant as u32,
            state: state.map_or(0, |s| u32::from(s.track.to)),
        }) else {
            return Ok(None);
        };
        let quarter = if self.plants.turn { model::plant_quarter(drawn.id) } else { 0 };
        let mut shape = base;
        if let Some(d) = inp.crop {
            let mut key = d;
            key.ripe = false;
            shape = self.shapes.get(&ShapeKey::Dressed { base: shape, draw: key }).ok_or(Need::Dressed(shape, d))?;
        }
        if drawn.place == FaceLayer::Under
            && let Some(top) = flora.stand_at(drawn.site)
            && let Some(over) = self.over_shape(flora, top)
        {
            let over_quarter = if self.plants.turn { model::plant_quarter(top.id) } else { 0 };
            shape = self.shapes.get(&ShapeKey::Under { base: shape, quarter, over, over_quarter }).ok_or(Need::Under { base: shape, quarter, over, over_quarter })?;
        }
        let c = view.config;
        let x = inp.anchor.x.rem_euclid(i64::from(c.width.max(1))) as u32;
        let top = self.shapes.shapes[shape as usize].top;
        let height = f64::from(top.max(0));
        let curve = match self.candle {
            Some(cd) if drawn.species == Species::Glowcap => cd.class_of(drawn.id),
            _ => 0,
        };
        let discs = match live {
            Some(l) if l.stand == *stand => l.discs,
            _ => discs_of(flora, stand),
        };
        Ok(Some((
            Want {
                anchor: pack_anchor(x, inp.anchor.y, inp.anchor.z),
                reused_perch: perch.is_some(),
                quarter,
                species: drawn.species.index() as u8,
                shape,
                look: pack_look(inp.wilt, inp.lip as u8, inp.cured.is_some(), inp.crop.is_some_and(|d| d.ripe)),
                fills: inp.foliage,
                thinned: state.is_none(),
                ripe: inp.ripe,
                fruit: inp.fruit,
                curve,
                site: stand.site.x | stand.site.z << 16,
                order: pack_order(stand),
                wind: [
                    x as f32,
                    self.plants.tip_amplitude(height, drawn.species) as f32,
                    (self.plants.lag_s_per_voxel * height) as f32,
                ],
                discs,
            },
            remember,
        )))
    }

    /// RF-SWITCH: a dev glyph's want (a species with no model): its `stand::parts_of_in`
    /// cells as one shape, unturned, at full fills, in the look's wilt level.
    #[allow(clippy::type_complexity)]
    fn glyph_want(&self, view: &VoxelView<'_>, flora: FloraView<'_>, stand: &Stand, drawn: &Stand) -> std::result::Result<Option<(Want, Option<(u64, u8)>)>, Need> {
        let (anchor, cells) = glyph_cells(view, flora, drawn);
        if cells.is_empty() {
            return Ok(None);
        }
        let shape = self.shapes.get(&glyph_key(&cells)).ok_or(Need::Glyph(cells))?;
        let sc = flora.config.species(drawn.species);
        let height = f64::from(self.shapes.shapes[shape as usize].top.max(0));
        let discs = match self.slots.get(stand.id).and_then(|s| self.live.get(&s)) {
            Some(l) if l.stand == *stand => l.discs,
            _ => discs_of(flora, stand),
        };
        let x = anchor[0];
        Ok(Some((
            Want {
                anchor: pack_anchor(anchor[0], anchor[1], anchor[2]),
                reused_perch: false,
                quarter: 0,
                species: drawn.species.index() as u8,
                shape,
                look: pack_look(model::wilt_level(drawn.moisture), colours::Lip::None as u8, drawn.cured && sc.cured_srgb != 0, false),
                fills: [1.0; LAYERS],
                thinned: false,
                ripe: 0.0,
                fruit: false,
                curve: 0,
                site: stand.site.x | stand.site.z << 16,
                order: pack_order(stand),
                wind: [x as f32, self.plants.tip_amplitude(height, drawn.species) as f32, (self.plants.lag_s_per_voxel * height) as f32],
                discs,
            },
            None,
        )))
    }

    /// The full-state shape of the plant `top` (the plant over a plant beneath).
    fn over_shape(&self, flora: FloraView<'_>, top: &Stand) -> Option<u32> {
        let m = lib_has(self.lib, top.species)?;
        let sc = flora.config.species(top.species);
        let (step, variant) = m.pick_sized(sc.crown_height_m_at(top.wood), sc.crown_radius_m_at(top.wood), top.id)?;
        self.shapes.get(&ShapeKey::Model { species: top.species.index() as u8, step: step as u32, variant: variant as u32, state: 0 })
    }
}

/// RF-SWITCH: **a dev glyph's cells**: `stand::parts_of_in`'s for `stand` (in `view`'s
/// world, wrapping in z on a torus), as offsets from its anchor (the site's x wrapped, one
/// above its face, its z), tagged trunk, crown (`Foliage(0)`) or heart (`Accent`), in
/// material 0. Returns the anchor and the cells.
pub(super) fn glyph_cells(view: &VoxelView<'_>, flora: FloraView<'_>, stand: &Stand) -> ([u32; 3], Vec<ModelCell>) {
    let c = view.config;
    let depth = stand::torus_depth(view);
    let site = stand.site;
    let anchor = [site.x % c.width.max(1), site.y + 1, site.z];
    let mut cells: Vec<ModelCell> = Vec::new();
    for (cell, part) in stand::parts_of_in(flora, stand, 0, depth) {
        let tag = match part {
            Part::Trunk(_) => Tag::Trunk,
            Part::Crown { heart: true, .. } => Tag::Accent,
            Part::Crown { heart: false, .. } => Tag::Foliage(0),
            _ => continue,
        };
        let mut dz = i64::from(cell.z) - i64::from(site.z);
        if let Some(d) = depth.map(i64::from) {
            // A row wrapped round the torus: its offset the short way.
            dz = (dz + d / 2).rem_euclid(d) - d / 2;
        }
        let offset = [(cell.x - i64::from(site.x)) as i32, cell.y as i32 - anchor[1] as i32, dz as i32];
        // One part a cell, as `Stands::place` keeps it: a trunk over a crown, else the later.
        match cells.iter_mut().find(|m| m.offset == offset) {
            Some(m) if m.tag == Tag::Trunk && tag != Tag::Trunk => {}
            Some(m) => m.tag = tag,
            None => cells.push(ModelCell { offset, material: 0, tag }),
        }
    }
    (anchor, cells)
}

/// A dev glyph's shape key: its cells by content.
fn glyph_key(cells: &[ModelCell]) -> ShapeKey {
    ShapeKey::Glyph(cells.iter().map(|m| (m.offset, m.tag.to_byte())).collect())
}

/// The bands a stand drawing `want` keeps its cells within.
fn bands(shapes: &ShapeLib, id: u64, want: &Want) -> ([Band; LAYERS], Band) {
    let cells = &shapes.shapes[want.shape as usize].cells;
    let mut bands = [Band::ANY; LAYERS];
    if want.thinned {
        for (i, b) in bands.iter_mut().enumerate() {
            *b = Band::around(
                effective(want.fills[i]),
                cells.iter().filter_map(|c| match Tag::from_byte(c.tag) {
                    Some(Tag::Foliage(l) | Tag::Drape(l)) if usize::from(l) == i => Some(model::keep_threshold(id, c.offset, l)),
                    _ => None,
                }),
            );
        }
    }
    let fruit = if want.fruit {
        Band::around(
            effective(want.ripe),
            cells
                .iter()
                .filter(|c| Tag::from_byte(c.tag) == Some(Tag::Accent) && c.material == model::WARM)
                .map(|c| model::keep_threshold(id, c.offset, model::FRUIT_LAYER)),
        )
    } else {
        Band::ANY
    };
    (bands, fruit)
}

/// A bit per slot (the slots a version saw).
#[derive(Default)]
struct SlotBits(Vec<u64>);

impl SlotBits {
    fn clear(&mut self) {
        self.0.fill(0);
    }

    fn insert(&mut self, slot: u32) {
        let i = slot as usize / 64;
        if i >= self.0.len() {
            self.0.resize(i + 1, 0);
        }
        self.0[i] |= 1 << (slot % 64);
    }

    fn contains(&self, slot: &u32) -> bool {
        self.0.get(*slot as usize / 64).is_some_and(|w| w >> (slot % 64) & 1 != 0)
    }
}

// --- whole images --------------------------------------------------------------------------

/// The encoder's [`WholeImages`] ([`Encoder::images`]).
pub struct EncoderImages<'a> {
    enc: &'a Encoder,
    view: &'a VoxelView<'a>,
}

impl WholeImages for EncoderImages<'_> {
    fn material(&self) -> Option<Lane> {
        Some(material_whole(self.view))
    }

    fn water(&self) -> Option<Lane> {
        self.enc.field_img.water.whole.then(|| self.enc.field_img.water.clone())
    }

    fn pore(&self) -> Option<Lane> {
        self.enc.field_img.pore.whole.then(|| self.enc.field_img.pore.clone())
    }

    fn marks(&self) -> Option<MarkList> {
        let mut all: Vec<(u32, u32)> = self.enc.marks.iter().map(|(&c, &(w, _))| (c, w)).collect();
        all.sort_unstable_by_key(|e| e.0);
        let (cells, words) = all.into_iter().unzip();
        Some(MarkList { cells, words, whole: true })
    }

    fn instances(&self) -> Option<(Vec<Instance>, Vec<(u32, u64)>)> {
        let mut all: Vec<Instance> = self.enc.live.values().map(|l| l.rec).collect();
        all.sort_unstable_by_key(|r| r.slot);
        let slots = all.iter().map(|r| (r.slot, r.stand_id())).collect();
        Some((all, slots))
    }
}

/// Every cell's material code, texture order: a whole material lane.
fn material_whole(view: &VoxelView<'_>) -> Lane {
    let c = view.config;
    let (w, h, d) = (c.width as usize, c.height as usize, c.depth as usize);
    let vals = (0..w * h * d).map(|t| view.material[src_of(t, w, h, d)] as u8).collect();
    Lane { cells: Vec::new(), vals, whole: true }
}

// --- mesh classes ----------------------------------------------------------------------------

/// **A cell's mesh class from its material code and mark word** (§2.4, the `class_of`
/// rules at mesher.rs:58-68): terrain by the material's texel bits; else a mark's part
/// (logs, sprouts, carcass boxes: `GLYPH`/`STOP`). Plants are never classed: a growing
/// plant never remeshes terrain.
pub fn feed_class(material: u8, mark: u32) -> u8 {
    let terrain = cubarium_gpu::voxel::VoxelTexel::pack_built(material, PART_NONE, 0, 0.0, true, 0.0, 0).0[0] & 3;
    let part = if mark & MARK_PRESENT != 0 { ((mark & 0x3F) as u8) << 2 } else { 0 };
    class_of([terrain | part, 0, 0, 0])
}

impl Encoder {
    /// The class of texture cell `t` at the last version encoded, whose terrain `view` is.
    fn class_at(&self, view: &VoxelView<'_>, t: u32) -> u8 {
        let c = view.config;
        let (w, h, d) = (c.width as usize, c.height as usize, c.depth as usize);
        let m = view.material[src_of(t as usize, w, h, d)] as u8;
        feed_class(m, self.marks.get(&t).map_or(0, |e| e.0))
    }

    /// **The terrain-only mesh classes, whole** (§1.2, §2.4): every cell's class from
    /// material and the mark shadow, at the last version encoded (whose terrain `view` is).
    pub fn mesh_prep(&self, view: &VoxelView<'_>, wrap_z: bool) -> MeshPrep {
        let c = view.config;
        let n = c.width * c.height * c.depth;
        let classes = (0..n).map(|t| self.class_at(view, t)).collect();
        MeshPrep::from_classes([c.width, c.height, c.depth], wrap_z, classes)
    }

    /// **`prep` brought to packet `p`** (the last version encoded, whose terrain `view`
    /// is): the cells of its material and mark records reclassed, and the meshes of the
    /// chunks that can change. A whole material lane or mark list reclasses every cell.
    pub fn update_mesh(&self, prep: &mut MeshPrep, view: &VoxelView<'_>, p: &Encoded) -> Vec<([u32; 3], ChunkMesh)> {
        let c = view.config;
        if p.material.whole || p.marks.whole || prep.dims() != [c.width, c.height, c.depth] {
            let n = c.width * c.height * c.depth;
            let classes: Vec<u8> = (0..n).map(|t| self.class_at(view, t)).collect();
            return prep.set_all_classes(classes);
        }
        let mut cells = p.material.cells.clone();
        cells.extend_from_slice(&p.marks.cells);
        cells.sort_unstable();
        cells.dedup();
        prep.update_cells(&cells, |t| self.class_at(view, t))
    }
}

// --- the applier ---------------------------------------------------------------------------

/// **A CPU receiver of [`Encoded`]**: the lanes, marks, mark styles, instances, slot map,
/// shapes and colour rows a GPU world holds after every packet it was sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FeedImage {
    pub material: Vec<u8>,
    pub water: Vec<u8>,
    pub pore: Vec<u8>,
    pub marks: FxHashMap<u32, u32>,
    pub styles: Vec<Option<StyleKey>>,
    pub instances: FxHashMap<u32, Instance>,
    pub slots: FxHashMap<u32, u64>,
    pub shapes: Vec<ShapeDef>,
    pub rows: FxHashMap<u32, StyleKey>,
}

impl FeedImage {
    /// Take one packet in.
    pub fn apply(&mut self, p: &Encoded) {
        if p.whole {
            *self = FeedImage::default();
        }
        p.material.apply(&mut self.material);
        p.fields.water.apply(&mut self.water);
        p.fields.pore.apply(&mut self.pore);
        if p.marks.whole {
            self.marks.clear();
        }
        for (&c, &w) in p.marks.cells.iter().zip(&p.marks.words) {
            if w == 0 {
                self.marks.remove(&c);
            } else {
                self.marks.insert(c, w);
            }
        }
        if let Some(s) = &p.styles {
            self.styles.clone_from(s);
        }
        assert_eq!(p.shapes_from as usize, self.shapes.len(), "shapes arrive in id order");
        self.shapes.extend_from_slice(&p.shapes);
        for &(k, row) in &p.rows {
            self.rows.insert(k, row);
        }
        if p.instances_whole {
            self.instances.clear();
            self.slots.clear();
        }
        for &(slot, id) in &p.slots {
            self.slots.insert(slot, id);
        }
        for r in &p.upserts {
            self.instances.insert(r.slot, *r);
        }
        for &slot in &p.removes {
            self.instances.remove(&slot);
            self.slots.remove(&slot);
        }
    }
}

#[cfg(test)]
#[path = "tests/encode.rs"]
pub(super) mod tests;

/// STEP3-ENCODE: the sparse walk held to the full one.
#[cfg(test)]
#[path = "tests/encode_changes.rs"]
mod changes_tests;

/// MYC-DRAW: a glowcap troop drawn as its caps.
#[cfg(test)]
#[path = "tests/troop_caps.rs"]
mod troop_caps_tests;

/// MYC-PAIR-TESTS: the independent pass over drawing troops (package 3).
#[cfg(test)]
#[path = "tests/troop_caps_indep.rs"]
mod troop_caps_indep_tests;

/// COVER-WIRE-2: with the cover looks on, the cover species' stands draw only as cover.
#[cfg(test)]
#[path = "tests/cover_wire_stands.rs"]
mod cover_wire_stands;

#[test]
fn a_sparse_glowcap_keeps_its_perch_but_still_loses_caps_and_follows_a_log() {
    use cubarium_voxel::{Command as Edit, Config, Material, World};
    use cubarium_voxel_fauna::{Fauna, FaunaConfig};
    use cubarium_voxel_flora::{Command, Flora, FloraConfig, Ground};
    let mut c = Config { width: 24, height: 10, depth: 8, voxel_m: 0.25, ..Default::default() };
    let mut world = World::empty(c.clone());
    world.apply(Edit::SetMaterial { x: 8, y: 2, z: 3, material: Material::Soil });
    let mut flora = Flora::new(FloraConfig { voxel_m: c.voxel_m, ..Default::default() });
    let fauna = Fauna::new(FaunaConfig::default());
    let species = Species::Glowcap;
    let wood = flora.config().species(species).wood_max * 0.8;
    assert!(flora.apply(&world, Command::Seed { x: 8, z: 3, species, wood }));
    let lib = ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let mut cfg = VoxelConfig::default();
    cfg.sim.world = c.clone();
    let mut enc = Encoder::new(&cfg, Arc::new(lib)).unwrap();
    let cap = flora.view().stands[0];
    let mut logs = [Ground::new(cap.site, 0.)];
    logs[0].dead_wood = 1.;
    let on_log = FloraView { ground: &logs, ..flora.view() };
    enc.encode_since(&world.view(), on_log, fauna.view(), 0., None);
    let live = &enc.live[&enc.slots.get(cap.id).unwrap()];
    assert_eq!(live.perch(&c, &cap), Some((cap.site, 4)));
    c.width = 4097;
    assert_eq!(live.perch(&c, &cap), None, "an anchor could have lost x bits");
    let judge = enc.judge(0.01, false);
    let cropped = Stand { foliage: cap.foliage * 0.75, ..cap };
    let Pre::Drawn(w, ..) = judge.pre(&world.view(), on_log, &cropped, true) else { panic!("still visible") };
    assert!(w.reused_perch);
    assert_eq!(w.anchor, pack_anchor(8, 4, 3));
    let hidden = Stand { foliage: 0., ..cap };
    assert!(matches!(judge.pre(&world.view(), on_log, &hidden, true), Pre::Hidden(_)));

    // Both a stock change and the disappearing log list this cap.
    let rows = [cropped];
    let next = FloraView { stands: rows.as_slice().into(), ground: &[], ..flora.view() };
    let edits = StandChanges { old_len: 1, new_len: 1, stands: vec![0], ground: vec![cap.site], ..Default::default() };
    let packet = enc.encode_since(&world.view(), next, fauna.view(), 0.01, Some(&edits));
    assert!(packet.sparse);
    assert_eq!(packet.upserts.len(), 1);
    assert_eq!(packet.upserts[0].anchor, pack_anchor(8, 3, 3));
}

#[test]
fn sparse_publication_reuses_fine_rows_between_splices_and_slot_reuse() {
    use cubarium_voxel::{Command as Edit, Config, Material, World};
    use cubarium_voxel_fauna::{Fauna, FaunaConfig};
    use cubarium_voxel_flora::{Command, Flora, FloraConfig, Splices};
    let c = Config { width: 24, height: 10, depth: 8, voxel_m: 0.25, ..Default::default() };
    let mut world = World::empty(c.clone());
    let mut flora = Flora::new(FloraConfig { voxel_m: c.voxel_m, ..Default::default() });
    let fauna = Fauna::new(FaunaConfig::default());
    let species = Species::Umbrellafrond;
    let wood = flora.config().species(species).wood_max * 0.8;
    let seed = |x| Command::Seed { x, z: 3, species, wood };
    for x in [3, 8, 13, 18] {
        world.apply(Edit::SetMaterial { x, y: 2, z: 3, material: Material::Soil });
        assert!(flora.apply(&world, seed(x)));
    }
    let mut cfg = VoxelConfig::default();
    cfg.sim.world = c.clone();
    cfg.render.fine.plants = vec![species.name().into()];
    let lib = ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let mut enc = Encoder::new(&cfg, Arc::new(lib)).unwrap();
    enc.encode_since(&world.view(), flora.view(), fauna.view(), 0., None);
    let old = enc.published_plants();
    assert_eq!(old.len(), 4);
    let quiet = StandChanges { old_len: 4, new_len: 4, ..Default::default() };
    let packet = enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.01, Some(&quiet));
    assert!(packet.sparse && packet.upserts.is_empty());
    assert!(Arc::ptr_eq(&old, &enc.published_plants()), "a quiet packet carries the same picture");
    assert!(flora.apply(&world, Command::Clear { x: 8, z: 3 }));
    let removed = StandChanges {
        old_len: 4, new_len: 3, removed: vec![old[1].stand],
        splices: Some(Splices::removing(4, &[1])), ..Default::default()
    };
    let start = Instant::now();
    let packet = enc.encode_since(&world.view(), flora.view(), fauna.view(), 0.05, Some(&removed));
    let rows = enc.published_plants();
    eprintln!("one of four removed, encode and publish {:?}", start.elapsed());
    assert!(packet.sparse);
    assert_eq!(rows.as_slice(), [old[0], old[2], old[3]]);
    assert_eq!(enc.track.fine_rows.len(), 3);
    // Skip publishing the fade's end and let the new plant reuse that slot.
    let quiet = StandChanges { old_len: 3, new_len: 3, ..Default::default() };
    let end = f64::from(life_timing(&cfg).window()) + 1.;
    let packet = enc.encode_since(&world.view(), flora.view(), fauna.view(), end, Some(&quiet));
    assert_eq!(packet.removes, [old[1].plant]);
    assert!(flora.apply(&world, seed(8)));
    let id = flora.view().stands[1].id;
    let birth = StandChanges {
        old_len: 3, new_len: 4, stands: vec![1], inserted: vec![id],
        splices: Some(Splices::inserting(4, &[1])), ..Default::default()
    };
    let packet = enc.encode_since(&world.view(), flora.view(), fauna.view(), end + 0.05, Some(&birth));
    assert!(packet.sparse);
    assert_eq!(enc.track.fine_rows.len(), 3, "only the new row remains to be built");
    let rows = enc.published_plants();
    assert_eq!((rows[1].stand, rows[1].plant), (id, old[1].plant));
    let ids: Vec<_> = flora.view().stands.iter().map(|s| s.id).collect();
    assert_eq!(*rows, enc.fine_plants(&ids));

    // The presenter can still be drawing either packet when a new world
    // installs. Reset slots start at zero again, with different owners.
    let before_reset = rows.as_ref().clone();
    assert!(flora.apply(&world, Command::Clear { x: 3, z: 3 }));
    enc.whole(&world.view(), flora.view(), fauna.view(), FieldDelta::default(), 0.);
    let reset = enc.published_plants();
    assert_eq!(reset.iter().map(|p| p.stand).collect::<Vec<_>>(), &ids[1..]);
    assert_eq!(reset[0].plant, old[0].plant);
    assert_eq!(*rows, before_reset);
    assert_ne!(old[1].stand, rows[1].stand);
}
