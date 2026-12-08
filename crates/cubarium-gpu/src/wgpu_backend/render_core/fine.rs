//! FINE-VOXEL trial (2026-10-23): fine voxel models drawn from their level chains
//! ([`crate::fine`]) at a constant on-screen voxel size, from the free camera
//! (`shaders/rcore_fine.wgsl`). Off unless [`super::RenderCore::set_fine`] hands it a scene.
//!
//! **Into the figures' layers.** The pass draws into the figure pass's two multisampled layers
//! inside [`super::life::Life::record`], after today's figures, and the figures' composite
//! takes both: an instance changing level draws the level it leaves into layer A and the one it
//! reaches into layer B, and the composite mixes them by the arriving level's weight, as it
//! mixes a figure's two tiles. So the fine models test against the terrain and the plants as
//! figures do, sit under the water, cost no targets of their own, and a covered pixel names
//! the figure an animal follows in the surface output (picking).
//!
//! **Instances.** An animal follows today's figure ([`FinePlace::Figure`]): its anchor, axes,
//! bones and fade; the figure itself is then not drawn. A plant stands at its root and sways
//! with its plant-pass plant's tip ([`FinePlace::Plant`]). A colonist stands where it is put
//! ([`FinePlace::Free`]). Each picks its level by [`crate::fine::LodState`] on the pass's clock
//! ([`FinePass::set_clock`]), culled per lap of the ring.
//!
//! **Skinned models** (FINE-RIG Arm SKIN, [`crate::fine_skin`]): a level with skin records draws
//! each voxel moved by its bones' blend, its cube turned by the blend's rotation and its faces
//! widened where the bones pull apart, for an instance that brings its own skinning rows
//! ([`FinePlace::Posed`], rows from [`FinePass::set_poses`]); without rows it draws at rest.
//!
//! **LIVE** (FINE-RIG Arm LIVE, [`super::fine_live`], [`crate::fine_live`]): with a rig set
//! ([`FineScene::live`]) and the pass's style LIVE ([`FinePass::set_style`]), the rig's
//! instances (the model the rig stands for, followed or posed) draw the posed mesh voxelised
//! afresh each frame instead of SKIN's bending voxels, at the same levels, poses, figure
//! records and laps. A switch of style cross-fades each instance through the two layers over
//! the levels' fade ([`crate::fine::StyleFade`]), as a change of level does.
//!
//! **Indexed quads** (FINE-SKIN-APP): each face is drawn from four vertices through a shared
//! index buffer (two triangles, the same corners as six unindexed vertices), so the GPU's vertex
//! reuse skins a face's voxel about four times instead of six; [`FinePass::set_indexed`] off
//! draws the six (a capture's A/B).
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

use anyhow::{Result, ensure};

use super::super::Gpu;
use super::super::shader::{self, Specialization};
use super::super::voxel::VoxelRenderer;
use super::CoreView;
use super::camera::transform;
use super::life;
use crate::fine::{FineStyle, LodBook, LodLook, LodState, Model, ModelSwap, StyleFade, appear, ideal_level};
use crate::frig::Rig;

const FINE: &str = include_str!("../../../shaders/rcore_fine.wgsl");

/// The pass's WGSL: `voxel.wgsl`, `rcore.wgsl` (regrouped as the life passes'), the shared
/// block, then `rcore_fine.wgsl`.
pub fn fine_source() -> Result<String> {
    let source = format!("{}\n{}\n{}\n{}", shader::compose("voxel.wgsl")?, life::regrouped(false), life::LIFE, FINE);
    // FIGURE-WHY: a probe's edits (none unless `CUBARIUM_FIGURE_WHY` names one).
    super::figure_why::FigureWhy::get().edit_fine(source)
}

/// Where an instance stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FinePlace {
    /// Today's figure with this id (`FigureInstance::id`): its anchor, axes, bones and fade.
    /// The figure is not drawn while a fine instance follows it. `pose`: its own skinning
    /// rows (`count` from row `first` of [`FinePass::set_poses`], as [`FinePlace::Posed`]'s) in
    /// place of the figure's bones (FINE-SKIN-APP: a rigged model posed from the sim).
    /// BELLWING-LOOK: `tint` is where its colours start in its model's palette (a row of
    /// `cubarium_gpu::fine_tint`; 0 the model's own colours, and so for an offset past the
    /// palette).
    Figure { id: u64, pose: Option<(u32, u32)>, tint: u32 },
    /// A plant whose root cell's low corner is `root` (world voxels), turned by `quarter`
    /// quarter turns as today's stamp turns its model (`cubarium::voxel::model::turn`, about the
    /// root cell's middle): it sways along +x with plant `plant` of the plant pass's list (its
    /// tip; `None` stands still), each voxel by its height's share, `(h / top)^exponent`,
    /// `h` the voxel's middle over the root less a half and `top` the plant's highest cell
    /// over its root (today's `PlantConfig::weight`, which takes a cell at its index).
    Plant { root: [f32; 3], quarter: u8, plant: Option<u32>, exponent: f32, top: f32 },
    /// Anchor (world voxels) and heading (radians from +z toward +x), upright.
    Free { pos: [f32; 3], heading: f32 },
    /// A brick of stationary grass roots. The unrigged bone byte is height above the root in that level's cells.
    /// COVER-MERGE: `still` (moss) takes the layered levels' distance blend but no wind or
    /// sheen, and is lit by its own faces like any model.
    Meadow { pos: [f32; 3], layered: bool, still: bool },
    /// MODELS-WORLD: a building or beacon, placed as `Free`, that eases in over the pass's
    /// appear time ([`FinePass::set_appear`]) when its key is first seen.
    Building { pos: [f32; 3], heading: f32 },
    /// As `Free`, posed by its own skinning rows: `count` bones from row `first` of the pass's
    /// pose list ([`FinePass::set_poses`]), model frame (world voxels). A skinned model's
    /// voxels follow them; a model without skin moves each voxel by its face's bone, rigidly.
    Posed { pos: [f32; 3], heading: f32, first: u32, count: u32 },
    /// FINE-PLANTS: a plant placed and swaying as [`FinePlace::Plant`], whose model's voxels
    /// grow in and shrink out one by one when it changes ([`PlantMorph`]).
    Grown { root: [f32; 3], quarter: u8, plant: Option<u32>, exponent: f32, top: f32, morph: PlantMorph },
}

/// **FINE-PLANTS-4: the most states a grown plant's change chain holds** ([`PlantMorph`]): its
/// faces carry a state bit each (`rcore_fine.wgsl`'s face word, bits 28-31).
pub const MORPH_STATES: usize = 4;

/// **FINE-PLANTS-4: one state of a grown plant's change chain** ([`PlantMorph`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MorphState {
    /// Palette rows from the model's first to the block of the look it shows.
    pub look: u32,
    /// Its share of the colour now, 0..1 (the states' shares sum to 1).
    pub weight: f32,
    /// Which of the model's states it is (the face words' state bit it reads).
    pub model_state: u8,
    /// Each foliage layer's fill in it, 24 bits (`fill_q24`).
    pub fill: [u32; 4],
    /// Seconds since the change into it began (the first state's is not read).
    pub since: f32,
}

/// **FINE-PLANTS: a grown plant's change under way** ([`FinePlace::Grown`]). Its model is one
/// whose faces name colour **tuples** (`fine_plants` in the `cubarium` crate): each tuple one
/// palette row a model state per look, and each face's state bits say which of the model's
/// states hold its voxel. FINE-PLANTS-4: a change is a **chain** of up to [`MORPH_STATES`]
/// states, oldest first, each change layered over the ones before it: a voxel's size is the
/// first state's (0 or 1), then each later state's change eases it toward that state's (its own
/// moment in the order, over the pass's [`PlantTiming::grow_s`]) from wherever the changes
/// before have it, so a change that comes while another plays takes each voxel from where it
/// is. A voxel arriving grows from its own middle, one leaving shrinks in the reverse order, one
/// staying stands still; so does a foliage voxel its layer's fill keeps or drops
/// (`cubarium::voxel::model::keeps` of its world voxel). The colour mixes the states' looks by
/// their weights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantMorph {
    /// Its states, oldest first (`count` of them, at least one).
    pub states: [MorphState; MORPH_STATES],
    pub count: u8,
    /// The model's states (palette rows a colour tuple per look).
    pub stride: u8,
    /// Whether its foliage thins by its fills (a species without foliage states).
    pub thins: bool,
    /// Its stand's id (the thinning's and the draws' hash).
    pub id: u64,
    /// Its highest point and widest reach from its axis, model units (the grow order's ranks).
    pub top: f32,
    pub radius: f32,
    /// FINE-PLANTS-2: what its glow is multiplied by this frame, 0..1 (a glowcap's candle,
    /// `cubarium::voxel::candle`; 1 steady).
    pub glow: f32,
    /// FINE-PLANTS-2: how far its hand-over from its coarse cells has gone, 0..1 (1: fine
    /// alone). Below 1 it is drawn at that opacity over its coarse cells, which stay drawn, and
    /// only the terrain hides it (not its own coarse cells).
    pub handover: f32,
}

impl PlantMorph {
    /// One state standing as it is (no change under way): look row `look`, fills `fill`.
    pub fn standing(look: u32, fill: [u32; 4]) -> PlantMorph {
        let mut states = [MorphState::default(); MORPH_STATES];
        states[0] = MorphState { look, weight: 1.0, model_state: 0, fill, since: 1.0e6 };
        PlantMorph { states, count: 1, stride: 1, thins: false, id: 0, top: 1.0, radius: 1.0, glow: 1.0, handover: 1.0 }
    }

    /// Its newest state.
    pub fn newest(&self) -> MorphState {
        self.states[usize::from(self.count.clamp(1, MORPH_STATES as u8)) - 1]
    }
}

/// **FINE-PLANTS: how a grown plant's voxels change** (`[plants] grow_s`, `jitter`, `order` and
/// `foliage_fade_s`, as the plant pass's cells change).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantTiming {
    /// Seconds over which the voxels' moments are spread (`foliage_fade_s` less `grow_s`).
    pub window: f32,
    /// Seconds one voxel takes to grow in or shrink out.
    pub grow_s: f32,
    /// How much of a voxel's moment is its draw rather than its place, 0..1.
    pub jitter: f32,
    /// Ranks out from the axis (true) or up from the root (false).
    pub centre_out: bool,
    /// FINE-PLANTS-6: seconds a change's glow takes to come on (`[light] emit_fade_s`, the
    /// coarse cells' GLOW-EASE): the plant shade eases each state's glow share over it.
    pub emit_fade_s: f32,
}

impl Default for PlantTiming {
    fn default() -> PlantTiming {
        PlantTiming { window: 1.65, grow_s: 0.35, jitter: 0.3, centre_out: false, emit_fade_s: 2.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FineInstance {
    /// Its identity from frame to frame (its level and fade are kept by it).
    pub key: u64,
    /// Its model, an index into [`FineScene::models`].
    pub model: usize,
    pub place: FinePlace,
}

/// What the pass draws.
#[derive(Clone, Debug, Default)]
pub struct FineScene {
    pub models: Vec<Model>,
    pub instances: Vec<FineInstance>,
    pub look: LodLook,
    /// Every instance at this level (no pick, no fade): a study arm, e.g. the world's voxel.
    pub level: Option<u8>,
    /// FINE-RIG Arm LIVE's rig, when one can draw LIVE ([`FinePass::set_style`]).
    pub live: Option<FineLive>,
}

/// **FINE-RIG Arm LIVE's source**: the rig model `model` (SKIN's chain of it, whose levels and
/// level pick LIVE shares) is made from, its rest metres over `unit_m` (the world voxel). Its
/// followed or posed instances draw LIVE while the pass's style says so.
#[derive(Clone, Debug)]
pub struct FineLive {
    pub model: usize,
    pub rig: Arc<Rig>,
    pub unit_m: f32,
}

/// **LIVE-WARM-2: the fine pass's CPU wall of its last frame**, ms (`Instant` timers on the
/// calling thread).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FineCpu {
    /// The whole prepare: picks, culls, uploads, LIVE's jobs and its finish.
    pub prepare_ms: f64,
    /// LIVE's arm made on this frame (0 on the others).
    pub live_build_ms: f64,
    /// LIVE's finish: its rows and jobs uploaded, its passes encoded and submitted.
    pub live_finish_ms: f64,
}

/// What the last frame drew.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FineStats {
    /// Instances drawn (in view on some lap), entries (instance-laps-layers) and draws.
    pub instances: u32,
    pub entries: u32,
    pub draws: u32,
    /// PIC-FINE: the draw calls the camera's layers and the sun map record for them (a
    /// multi-draw one, a direct draw one a chunk of [`QUAD_CHUNK`] faces).
    pub calls: u32,
    /// PIC-FINE: instances passed over with their ground tile (out of view), not tested one
    /// by one.
    pub passed: u32,
    /// Instances in view by the level they show, and how many were mid-fade.
    pub per_level: [u32; 8],
    pub fading: u32,
    /// Faces submitted (entries times their level's faces).
    pub faces: u64,
    /// Instances left out: figures not in this frame, or past the figure buffer's room.
    pub dropped: u32,
    /// The device bytes of every model's faces, skin and palette.
    pub model_bytes: u64,
    /// FINE-PLANTS-2: the face and palette buffers' bytes, taken or free (what the device holds
    /// for the models).
    pub arena_bytes: u64,
    /// Bone rows this frame uploaded (48 B each), one pose an instance whichever style draws it.
    pub bones: u32,
    /// Instances drawn LIVE (in some layer), and those mid-fade between styles (in `fading`).
    pub live: u32,
    pub style_fading: u32,
    /// MODELS-SHADOW: instances casting into the sun map, and the faces it drew.
    pub casters: u32,
    pub cast_faces: u64,
    /// FIGURE-WHY: the bytes the frame's preparation uploaded (entries, bones, the sun map's
    /// uniform, the plant cells without fine replacements; LIVE's own uploads not included).
    pub upload_bytes: u64,
}

/// **RESOLVE-LEVELS: one instance's pick on the last frame** (diagnostics and tests): the
/// model and level it drew, the fractional level it asked for, the pixels a world voxel spans at
/// its anchor in the picture the level is chosen for, and the anchor's place in that picture
/// (normalised device coordinates, y up).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FinePick {
    pub key: u64,
    pub model: usize,
    pub level: u8,
    pub ideal: f32,
    pub px: f32,
    pub ndc: [f32; 2],
}

pub(super) const ENTRY_BYTES: u64 = (9 + GROWN_WORDS as u64) * 16;
/// Faces one indexed draw covers (the shared index buffer's quads); a longer level draws in
/// chunks, each from its first vertex.
const QUAD_CHUNK: u32 = 1 << 16;
pub(super) const MAX_ENTRIES: usize = 16384;
/// FINE-PLANTS-6: **one arena holds the frame's entries, the models' faces and their palette
/// rows**, in slots of 8 bytes (a face's): the first [`ENTRY_SLOTS`] the entries ([`MAX_ENTRIES`]
/// of them, written each frame), then the models' faces and palette rows wherever [`Slots`]
/// puts them, a palette row four slots from a multiple of four ([`PAL_ALIGN`]). The pass binds
/// it three times (its faces, its entries' range, its palette rows: `rcore_fine.wgsl` as
/// before); the plant pass binds it once (`rcore_plant_fine.wgsl`'s `pfArena`), so its jobs and
/// shade stay within the shared device's 13 storage buffers a stage.
pub(super) const ENTRY_SLOTS: u32 = (MAX_ENTRIES as u64 * ENTRY_BYTES / 8) as u32;
/// A palette row's slots (32 bytes), and the multiple its first slot is.
pub(super) const PAL_ALIGN: u32 = 4;
/// COVER-FAULTS: the fine instances one frame can draw, in figure slots of their own past the
/// animals' (the life pass's figure buffer holds both, `life.rs`). They used to share
/// [`crate::figures::MAX_FIGS`] with every animal of the frame, in view or not: World 5's ~1,230
/// animals left 820, and a wide or low view's cover bricks past them were left out in list
/// order, so whole rectangles of moss and grass drew as flat paint, near ones too. Every drawn
/// instance takes at least one entry, so more slots than [`MAX_ENTRIES`] would never fill.
pub(super) const FINE_FIGS: usize = MAX_ENTRIES;
const MAX_FINE_BONES: usize = 32768;
/// Voxels past an instance's sphere a lap's culling allows for (the pose's bones, the sway).
const CULL_MARGIN: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct EntryGpu {
    pos: [f32; 4],
    ax: [f32; 4],
    ay: [f32; 4],
    az: [f32; 4],
    origin: [f32; 4],
    sway: [f32; 4],
    k: [i32; 4],
    /// MODELS-SHADOW, an entry the sun map draws: whole laps along x and z into the map's
    /// window, and the share of the dither it covers (`[from, to)`).
    cast: [f32; 4],
    /// FINE-PLANTS, a grown plant's change ([`grown_words`]); zero for every other entry.
    grown: [[u32; 4]; GROWN_WORDS],
    /// FINE-PLANTS-3: x, its level's first face in the face buffer (a grown plant's sample in
    /// the plant pass names its face from there).
    face: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<EntryGpu>() as u64 == ENTRY_BYTES);

/// FINE-PLANTS-4: a grown plant's entry words (`rcore_fine.wgsl`'s `FineEntry.grown`): [0] its
/// flags (1 grown, 2 thins, 4 handing over; bits 4-7 its states, 8-11 its model's), its id (low,
/// high), the order's bit with the glow's dimming above bit 16; [1] the pass's window, grow
/// seconds and jitter, and its top; [2] its reach and the glow's ease (FINE-PLANTS-6); [3 + k] state k's seconds since its change
/// began, colour weight, look's first palette row (absolute: `pal` and the state's look row,
/// past the model's palette `pal` alone) and model state; [7 + k] state k's fills.
fn grown_words(m: &PlantMorph, pal: i32, palette: usize, t: &PlantTiming) -> [[u32; 4]; GROWN_WORDS] {
    let f = f32::to_bits;
    let n = usize::from(m.count.clamp(1, MORPH_STATES as u8));
    let mut out = [[0u32; 4]; GROWN_WORDS];
    out[0] = [
        1 | u32::from(m.thins) << 1 | u32::from(m.handover < 1.0) << 2 | (n as u32) << 4 | u32::from(m.stride.clamp(1, MORPH_STATES as u8)) << 8,
        m.id as u32,
        (m.id >> 32) as u32,
        // The glow's dimming (1 less the glow, 16 bits) above the order's bit: zero, steady.
        u32::from(t.centre_out) | glow_bits(m.glow) << 16,
    ];
    out[1] = [f(t.window.max(0.0)), f(t.grow_s.max(0.0)), f(t.jitter.clamp(0.0, 1.0)), f(m.top)];
    out[2] = [f(m.radius), f(t.emit_fade_s.max(0.0)), 0, 0];
    for (k, s) in m.states.iter().take(n).enumerate() {
        let row = pal + if (s.look as usize) < palette { s.look as i32 } else { 0 };
        let weight = if n == 1 { 1.0 } else { s.weight.clamp(0.0, 1.0) };
        out[3 + k] = [f(s.since), f(weight), row as u32, u32::from(s.model_state)];
        out[3 + MORPH_STATES + k] = s.fill;
    }
    out
}

/// FINE-PLANTS-4: vec4 words of a grown plant's entry ([`grown_words`]).
const GROWN_WORDS: usize = 3 + 2 * MORPH_STATES;

/// FINE-PLANTS-2: a glow's dimming as `rcore_fine.wgsl`'s `fineGlow` reads it: `1 - glow` in
/// 16 bits (0: steady, so every entry without a candle reads 1).
fn glow_bits(glow: f32) -> u32 {
    ((1.0 - glow.clamp(0.0, 1.0)) * 65535.0).round() as u32
}

#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
struct FinePush {
    k: [i32; 4],
    /// LAYER-B-RECT: the screen pixel the layer's texel (0, 0) stands for (x, y).
    origin: [i32; 4],
}

struct ModelGpu {
    /// Per level: its first face in the pass's face buffer, its face count, and its first skin
    /// record in the skin buffer (-1: not skinned).
    levels: Vec<(u32, u32, i32)>,
    /// PIC-FINE: made the first time a frame's tile mask asks (`None` until then): a put
    /// brick's bounds cost nothing until the brick is in view.
    bounds: Option<Vec<super::vine_bounds::ModelBounds>>,
    palette: u32,
    /// COVER-WIRE: the face and palette slots it holds from `face_at` and `palette`
    /// ([`FinePass::put_model`] writes a model that fits them in place; PIC-FINE: one that
    /// does not gives them back to the arena and takes slots elsewhere).
    face_at: u32,
    face_room: u32,
    palette_room: u32,
}

/// **PIC-FINE: the slots of a buffer the fine pass holds models in** (faces, or palette rows),
/// taken and given back by range. A model put in place of one it outgrows gives the old range
/// back ([`Slots::give`], joined to its free neighbours) and takes the best-fitting free range
/// ([`Slots::take`]); only when none fits does the buffer grow ([`FinePass::put_model`]), its
/// contents copied on the device. COVER-WIRE took fresh slots past the last written instead and
/// never gave any back, so a running world's growing bricks used the room up within a minute
/// and the presenter then sent every cover model again in one picture (0.6-1.2 s on World 5).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Slots {
    /// The slots the buffer holds.
    cap: u32,
    /// Free ranges, start to length, never touching one another.
    free: BTreeMap<u32, u32>,
    /// The same ranges by (length, start): the best fit is the first at least as long.
    by_len: BTreeSet<(u32, u32)>,
}

impl Slots {
    /// `used` slots taken from the start of a buffer of `cap`, the rest free.
    pub(super) fn new(used: u32, cap: u32) -> Slots {
        let mut s = Slots { cap: used.max(cap), ..Slots::default() };
        s.give(used, s.cap - used);
        s
    }

    pub(super) fn cap(&self) -> u32 {
        self.cap
    }

    /// Slots free, in all.
    pub(super) fn free(&self) -> u64 {
        self.free.values().map(|&n| u64::from(n)).sum()
    }

    /// `n` slots in a row (the shortest free range that holds them, its start), or `None`.
    /// Nothing is taken for `n` = 0.
    pub(super) fn take(&mut self, n: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        let &(len, at) = self.by_len.range((n, 0)..).next()?;
        self.by_len.remove(&(len, at));
        self.free.remove(&at);
        if len > n {
            self.insert(at + n, len - n);
        }
        Some(at)
    }

    /// FINE-PLANTS-6: `n` slots in a row from a multiple of `align` (its start), or `None`;
    /// the slots before that start and past the `n` stay free. Nothing is taken for `n` = 0.
    pub(super) fn take_aligned(&mut self, n: u32, align: u32) -> Option<u32> {
        if n == 0 {
            return Some(0);
        }
        let at = self.take(n + align - 1)?;
        let start = at.next_multiple_of(align);
        self.give(at, start - at);
        self.give(start + n, at + align - 1 - start);
        Some(start)
    }

    /// Slots `at..at + n` free again, joined to the free ranges either side.
    pub(super) fn give(&mut self, at: u32, n: u32) {
        if n == 0 {
            return;
        }
        let (mut at, mut n) = (at, n);
        if let Some((&before, &len)) = self.free.range(..at).next_back()
            && before + len == at
        {
            self.free.remove(&before);
            self.by_len.remove(&(len, before));
            at = before;
            n += len;
        }
        if let Some(len) = self.free.remove(&(at + n)) {
            self.by_len.remove(&(len, at + n));
            n += len;
        }
        self.insert(at, n);
    }

    /// Whether [`Self::take`] would find `n` slots once `given` (a taken range) is given back,
    /// without changing anything.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(super) fn fits(&self, n: u32, given: Option<(u32, u32)>) -> bool {
        if n == 0 || self.by_len.range((n, 0)..).next().is_some() {
            return true;
        }
        let Some((at, len)) = given.filter(|g| g.1 > 0) else { return false };
        let before = self.free.range(..at).next_back().filter(|(b, l)| **b + **l == at).map_or(0, |(_, l)| *l);
        let after = self.free.get(&(at + len)).copied().unwrap_or(0);
        u64::from(before) + u64::from(len) + u64::from(after) >= u64::from(n)
    }

    /// The buffer now holds `cap` slots (more than before): the new ones are free.
    pub(super) fn grow(&mut self, cap: u32) {
        let old = self.cap;
        if cap > old {
            self.cap = cap;
            self.give(old, cap - old);
        }
    }

    fn insert(&mut self, at: u32, n: u32) {
        self.free.insert(at, n);
        self.by_len.insert((n, at));
    }
}

/// One draw: a level's faces for its entries in one layer.
#[derive(Clone, Copy, Debug)]
struct Draw {
    b: bool,
    /// FINE-PLANTS-3: a grown plant's, drawn into the plant pass's layer (never A or B).
    plant: bool,
    first_face: u32,
    faces: u32,
    skin: i32,
    first: u32,
    count: u32,
}

/// **PIC-FINE: one step of a layer's draws, in their order**: a run of unskinned draws as one
/// multi-draw over `count` indirect records from record `first` of the frame's argument buffer,
/// or draw `0` of the list recorded directly (a skinned level names its skin records in the
/// draw's immediates, which a multi-draw cannot vary).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Multi { first: u32, count: u32 },
    Direct(u32),
}

/// One indexed draw's indirect record (`wgpu::util::DrawIndexedIndirectArgs`).
type Args = [u32; 5];

/// PIC-FINE: the steps of `draws` that `keep` takes, in their order, their indirect records
/// pushed onto `args`. An unskinned draw's faces start at its base vertex (four a face, the
/// shader's face from the vertex index) instead of its immediates' first face, and its entries
/// at its first instance, so consecutive ones share one multi-draw; each is cut into chunks of
/// [`QUAD_CHUNK`] faces as a direct draw is.
fn plan_steps(draws: &[Draw], keep: impl Fn(&Draw) -> bool, args: &mut Vec<Args>, steps: &mut Vec<Step>) {
    for (i, d) in draws.iter().enumerate().filter(|(_, d)| keep(d)) {
        if d.skin >= 0 || u64::from(d.first_face) + u64::from(d.faces) > (i32::MAX / 4) as u64 {
            steps.push(Step::Direct(i as u32));
            continue;
        }
        let start = args.len() as u32;
        let mut at = 0;
        while at < d.faces {
            let n = (d.faces - at).min(QUAD_CHUNK);
            args.push([n * 6, d.count, 0, 4 * (d.first_face + at), d.first]);
            at += n;
        }
        let added = args.len() as u32 - start;
        match steps.last_mut() {
            _ if added == 0 => {}
            Some(Step::Multi { first, count }) if *first + *count == start => *count += added,
            _ => steps.push(Step::Multi { first: start, count: added }),
        }
    }
}

/// **PIC-FINE: the layered meadow instances (the cover bricks) by tile of the ground**, each
/// tile's box holding its instances' cull boxes (their model's sphere, [`CULL_MARGIN`] past it):
/// a frame tests each tile once a lap, and an instance whose tile is out of view on every lap,
/// and whose model stands as its own (no switch fading), is out of view as its own test would
/// find it (a box inside one outside a plane is outside it too), so it is passed over at once.
/// Made again when the instances or a model change.
#[derive(Clone, Debug, Default)]
struct MeadowGrid {
    /// Each instance's tile ([`MeadowGrid::NONE`]: not a layered meadow instance in the
    /// ring's first lap, tested on its own).
    of: Vec<u32>,
    boxes: Vec<([f32; 3], [f32; 3])>,
}

impl MeadowGrid {
    const NONE: u32 = u32::MAX;
    /// Columns a tile spans each way.
    const TILE: f32 = 64.0;

    /// `tile`: the columns a tile spans each way.
    fn new(instances: &[FineInstance], models: &[Model], (w, d): (f32, f32), tile: f32) -> MeadowGrid {
        let mut tiles: FxHashMap<(i32, i32), u32> = FxHashMap::default();
        let mut grid = MeadowGrid::default();
        for inst in instances {
            let at = match (inst.place, models.get(inst.model)) {
                (FinePlace::Meadow { pos, layered: true, .. }, Some(m))
                    if (0.0..w).contains(&pos[0]) && (0.0..d).contains(&pos[2]) =>
                {
                    let c = [0, 1, 2].map(|k| pos[k] + m.centre[k]);
                    // A hair wider than the instance's own box, so rounding never passes over
                    // one its own test would keep.
                    let r = m.radius + CULL_MARGIN + 0.01;
                    let key = ((pos[0] / tile).floor() as i32, (pos[2] / tile).floor() as i32);
                    let at = *tiles.entry(key).or_insert_with(|| {
                        grid.boxes.push(([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]));
                        grid.boxes.len() as u32 - 1
                    });
                    let b = &mut grid.boxes[at as usize];
                    for k in 0..3 {
                        b.0[k] = b.0[k].min(c[k] - r);
                        b.1[k] = b.1[k].max(c[k] + r);
                    }
                    at
                }
                _ => Self::NONE,
            };
            grid.of.push(at);
        }
        grid
    }

    /// Whether each tile is in view on some lap (`shifts`: the laps' x and z), drawn under
    /// the view's HORIZON bend (as the instances' own test, `in_view_of`).
    fn seen(&self, view: &CoreView, shifts: &[(f32, f32)]) -> Vec<bool> {
        self.boxes.iter().map(|&(lo, hi)| shifts.iter().any(|&(x, z)| {
            super::super::mesh_core::in_view_of(view, [lo[0] + x, lo[1], lo[2] + z], [hi[0] + x, hi[1], hi[2] + z])
        })).collect()
    }
}

/// One frame of the pass, made by [`FinePass::prepare`] and drawn by `life.rs`.
pub(super) struct FineFrame {
    pipeline: wgpu::RenderPipeline,
    /// FINE-PLANTS-3: the grown plants' pipeline into the plant pass's layer, the arena the
    /// plant shade reads their samples from (FINE-PLANTS-6: entries, faces and palette rows,
    /// [`ENTRY_SLOTS`]), and the plants handing
    /// over between coarse and fine this frame (`rcore_plant.wgsl`'s `plantHand`: each plant's
    /// slot over 8 bits of its fine share, sorted).
    plant_pipeline: wgpu::RenderPipeline,
    pub(super) arena: wgpu::Buffer,
    pub(super) handing: Vec<u32>,
    group: wgpu::BindGroup,
    draws: Vec<Draw>,
    /// The quads' index buffer, when drawn indexed.
    quads: Option<wgpu::Buffer>,
    /// PIC-FINE: the frame's indirect records and each layer's steps (A, B; FINE-PLANTS-3 and the
    /// grown plants'), when drawn indexed on a device that takes an indirect first instance
    /// (`None`: every draw direct).
    indirect: Option<(wgpu::Buffer, [Vec<Step>; 3])>,
    /// The composite's figure records for the fine instances (`figures::FigGpu`'s layout:
    /// anchor (-, -, layer B's weight, fade), tiles (-1, -1, the followed figure's frame index
    /// or -1, -), k (highlight, -, -, -)), after the frame's own.
    figs: Vec<[u32; 12]>,
    /// The frame's figures a fine instance stands in for (by frame index).
    hidden: Vec<bool>,
    has_b: bool,
    /// LAYER-B-RECT: the spheres (world centre on its lap, radius, voxels) of the instances
    /// drawn into layer B: the lap cull's own ([`CULL_MARGIN`] past the model's sphere).
    b_spheres: Vec<([f32; 3], f32)>,
    /// Posed bounds of layer A's SKIN faces and LIVE lattices.
    a_spheres: Vec<([f32; 3], f32)>,
    /// End of each per-instance, per-lap group. A skinned centre can interpolate
    /// between distant bones, so its mask spans the hull of the whole group.
    a_sphere_ends: Vec<usize>,
    pub(super) plant_cells: Option<(wgpu::Buffer, u32)>,
    /// RF-SWITCH 4a: the plant indices a fine instance stands in for, ascending (under
    /// FEED_LIFE their slots: the plant pass's cull draws none of their cells).
    pub(super) hidden_plants: Vec<u32>,
    pub(super) casting_plants: Vec<u32>,
    /// The LIVE instances' faces this frame, their figure records among `figs`.
    live: Option<super::fine_live::LiveFrame>,
    /// MODELS-SHADOW: the sun map's window and draws this frame (`None`: nothing casts).
    sun: Option<SunFrame>,
}

/// MODELS-SHADOW: one frame of the fine sun map ([`super::fine_sun`]).
struct SunFrame {
    pipeline: wgpu::RenderPipeline,
    window: super::fine_sun::SunWindow,
    draws: Vec<Draw>,
    /// PIC-FINE: the draws as steps over the frame's indirect records (`None`: direct).
    steps: Option<Vec<Step>>,
    /// Instances casting, and the faces drawn.
    casters: u32,
    faces: u64,
}

impl FineFrame {
    pub(super) fn tile_spheres(&self) -> impl Iterator<Item = ([f32; 3], f32)> + '_ {
        let mut start = 0;
        self.a_sphere_ends.iter().map(move |&end| {
            let group = &self.a_spheres[start..end];
            start = end;
            let (centre, mut radius) = group[0];
            for &(c, r) in &group[1..] {
                let delta = sub(c, centre);
                radius = radius.max(r + delta.iter().map(|d| d * d).sum::<f32>().sqrt());
            }
            (centre, radius)
        })
    }

    /// Whether anything draws.
    pub(super) fn draws_any(&self) -> bool {
        !self.draws.is_empty() || self.live.as_ref().is_some_and(|l| l.any)
    }
    /// Whether any instance draws into layer B (a change of level fading).
    pub(super) fn has_b(&self) -> bool {
        self.has_b
    }
    /// Conservative bounds for the instances drawn into the requested animal layer.
    pub(super) fn spheres(&self, b: bool) -> &[([f32; 3], f32)] {
        if b { &self.b_spheres } else { &self.a_spheres }
    }
    /// MODELS-SHADOW: the sun map's window this frame (`None`: no fine model casts).
    pub(super) fn sun_window(&self) -> Option<super::fine_sun::SunWindow> {
        self.sun.as_ref().map(|s| s.window)
    }

    pub(super) fn sun_faces(&self) -> u64 { self.sun.as_ref().map_or(0, |s| s.faces) }

    /// MODELS-SHADOW: the casting entries into an open pass over the sun map.
    pub(super) fn draw_sun(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(sun) = &self.sun else { return };
        pass.set_pipeline(&sun.pipeline);
        pass.set_bind_group(1, &self.group, &[]);
        if let Some(q) = &self.quads {
            pass.set_index_buffer(q.slice(..), wgpu::IndexFormat::Uint32);
        }
        let direct = |pass: &mut wgpu::RenderPass<'_>, d: &Draw| {
            let push = FinePush { k: [d.first_face as i32, 0, d.skin, i32::from(self.quads.is_some())], origin: [0; 4] };
            pass.set_immediates(0, bytemuck::bytes_of(&push));
            if self.quads.is_some() {
                let mut at = 0;
                while at < d.faces {
                    let n = (d.faces - at).min(QUAD_CHUNK);
                    pass.draw_indexed(0..n * 6, (4 * at) as i32, d.first..d.first + d.count);
                    at += n;
                }
            } else {
                pass.draw(0..d.faces * 6, d.first..d.first + d.count);
            }
        };
        match (&self.indirect, &sun.steps) {
            (Some((args, _)), Some(steps)) => {
                for step in steps {
                    match *step {
                        Step::Multi { first, count } => {
                            let push = FinePush { k: [0, 0, -1, 1], origin: [0; 4] };
                            pass.set_immediates(0, bytemuck::bytes_of(&push));
                            pass.multi_draw_indexed_indirect(args, u64::from(first) * 20, count);
                        }
                        Step::Direct(i) => direct(pass, &sun.draws[i as usize]),
                    }
                }
            }
            _ => sun.draws.iter().for_each(|d| direct(pass, d)),
        }
    }

    /// **FINE-PLANTS-3: the grown plants into an open plant visibility pass** (its layer and
    /// depth, over the core's camera group `cam`).
    pub(super) fn draw_plants(&self, pass: &mut wgpu::RenderPass<'_>, world: &wgpu::BindGroup, cam: &wgpu::BindGroup) {
        if !self.draws.iter().any(|d| d.plant) {
            return;
        }
        pass.set_pipeline(&self.plant_pipeline);
        pass.set_bind_group(0, world, &[0]);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_bind_group(2, cam, &[]);
        if let Some(q) = &self.quads {
            pass.set_index_buffer(q.slice(..), wgpu::IndexFormat::Uint32);
        }
        let direct = |pass: &mut wgpu::RenderPass<'_>, d: &Draw| {
            let push = FinePush { k: [d.first_face as i32, 0, -1, i32::from(self.quads.is_some())], origin: [0; 4] };
            pass.set_immediates(0, bytemuck::bytes_of(&push));
            if self.quads.is_some() {
                let mut at = 0;
                while at < d.faces {
                    let n = (d.faces - at).min(QUAD_CHUNK);
                    pass.draw_indexed(0..n * 6, (4 * at) as i32, d.first..d.first + d.count);
                    at += n;
                }
            } else {
                pass.draw(0..d.faces * 6, d.first..d.first + d.count);
            }
        };
        match &self.indirect {
            Some((args, steps)) => {
                for step in &steps[2] {
                    match *step {
                        Step::Multi { first, count } => {
                            let push = FinePush { k: [0, 0, -1, 1], origin: [0; 4] };
                            pass.set_immediates(0, bytemuck::bytes_of(&push));
                            pass.multi_draw_indexed_indirect(args, u64::from(first) * 20, count);
                        }
                        Step::Direct(i) => direct(pass, &self.draws[i as usize]),
                    }
                }
            }
            None => self.draws.iter().filter(|d| d.plant).for_each(|d| direct(pass, d)),
        }
    }

    pub(super) fn use_receiver_pipelines(&mut self, fine: &wgpu::RenderPipeline, live: &wgpu::RenderPipeline) {
        self.pipeline = fine.clone();
        if let Some(f) = &mut self.live { f.pipeline = live.clone(); }
    }

    /// Whether frame figure `index` is drawn by a fine instance instead.
    pub(super) fn hides(&self, index: usize) -> bool {
        self.hidden.get(index).copied().unwrap_or(false)
    }
    /// The figure records' bytes, written after the frame's `before` records.
    pub(super) fn fig_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.figs)
    }
    /// The draws of layer B (`b`) or A into an open layer pass, the fine figures numbered
    /// after the frame's `before` figure records; the layer's texel (0, 0) is screen pixel
    /// `origin` (LAYER-B-RECT).
    pub(super) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        b: bool,
        world: &wgpu::BindGroup,
        cam: &wgpu::BindGroup,
        images: &wgpu::BindGroup,
        before: u32,
        origin: (u32, u32),
    ) {
        if let Some(live) = &self.live {
            live.draw(pass, b, world, cam, images, before, origin);
        }
        if !self.draws.iter().any(|d| d.b == b && !d.plant) {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, world, &[0]);
        pass.set_bind_group(1, &self.group, &[]);
        pass.set_bind_group(2, cam, &[]);
        pass.set_bind_group(3, images, &[]);
        if let Some(q) = &self.quads {
            pass.set_index_buffer(q.slice(..), wgpu::IndexFormat::Uint32);
        }
        // FIGURE-WHY: the faces a probe draws of each draw (all, as one draw, unless one says).
        let why = super::figure_why::FigureWhy::get();
        // PIC-FINE: runs of unskinned draws as one multi-draw each, in the list's order.
        if let Some((args, steps)) = &self.indirect
            && why.fine_faces(2) == [Some(0..2), None]
        {
            for step in &steps[usize::from(b)] {
                let d = match *step {
                    Step::Multi { first, count } => {
                        let push = FinePush { k: [0, before as i32, -1, 1], origin: [origin.0 as i32, origin.1 as i32, 0, 0] };
                        pass.set_immediates(0, bytemuck::bytes_of(&push));
                        pass.multi_draw_indexed_indirect(args, u64::from(first) * 20, count);
                        continue;
                    }
                    Step::Direct(i) => &self.draws[i as usize],
                };
                let push = FinePush {
                    k: [d.first_face as i32, before as i32, d.skin, 1],
                    origin: [origin.0 as i32, origin.1 as i32, 0, 0],
                };
                pass.set_immediates(0, bytemuck::bytes_of(&push));
                let mut at = 0;
                while at < d.faces {
                    let n = (d.faces - at).min(QUAD_CHUNK);
                    pass.draw_indexed(0..n * 6, (4 * at) as i32, d.first..d.first + d.count);
                    at += n;
                }
            }
            return;
        }
        for d in self.draws.iter().filter(|d| d.b == b && !d.plant) {
            let push = FinePush {
                k: [d.first_face as i32, before as i32, d.skin, i32::from(self.quads.is_some())],
                origin: [origin.0 as i32, origin.1 as i32, 0, 0],
            };
            pass.set_immediates(0, bytemuck::bytes_of(&push));
            for faces in why.fine_faces(d.faces).into_iter().flatten() {
                if self.quads.is_some() {
                    let mut at = faces.start;
                    while at < faces.end {
                        let n = (faces.end - at).min(QUAD_CHUNK);
                        pass.draw_indexed(0..n * 6, (4 * at) as i32, d.first..d.first + d.count);
                        at += n;
                    }
                } else {
                    pass.draw(faces.start * 6..faces.end * 6, d.first..d.first + d.count);
                }
            }
        }
    }
}

pub(super) struct FinePass {
    pipeline: wgpu::RenderPipeline,
    /// FINE-PLANTS-3: the grown plants into the plant pass's layer.
    plant_pipeline: wgpu::RenderPipeline,
    /// MODELS-SHADOW: the sun map's pipeline and its frame's uniform ([`super::fine_sun`]).
    sun_pipeline: wgpu::RenderPipeline,
    sun_uniform: wgpu::Buffer,
    /// Whether fine plants cast into the sun map too (off: their cells in the volume cast,
    /// as before).
    shadow_plants: bool,
    /// Whether the fine models cast at all (a capture's A/B).
    shadows: bool,
    data_layout: wgpu::BindGroupLayout,
    /// FINE-PLANTS-6: the entries, faces and palette rows ([`ENTRY_SLOTS`]).
    arena: wgpu::Buffer,
    bones: wgpu::Buffer,
    still_tips: wgpu::Buffer,
    skin: wgpu::Buffer,
    /// PRESENTER-QUIET: "core fine data" with the seven buffers it binds, kept while they are
    /// the same ones. The arena (bound three times) and `skin` are replaced by
    /// [`Self::set_models`] and as the arena grows or shrinks; the tips are the caller's
    /// (RF-LIFE's slots, the plant pass's, or `still_tips`); `bones`, `still_tips` and
    /// `sun_uniform` are made once, keyed all the same.
    data_group: Option<([wgpu::Buffer; 7], wgpu::BindGroup)>,
    quads: wgpu::Buffer,
    indexed: bool,
    /// PIC-FINE: the indirect records of a frame's draws (grown as a frame asks), and whether
    /// the device takes a first instance from them (else every draw is direct).
    args: wgpu::Buffer,
    pub(super) indirect: bool,
    models: Vec<ModelGpu>,
    /// COVER-WIRE: the arena's slots, taken and free (PIC-FINE: a model put in place of one it
    /// outgrows gives the old ones back, [`Slots`]; FINE-PLANTS-6: the entries' always taken).
    slots: Slots,
    /// PIC-FINE: how often the arenas grew (diagnostics and tests).
    pub(super) arena_grows: u32,
    /// FINE-PLANTS-3: how often they shrank.
    pub(super) arena_shrinks: u32,
    scene: FineScene,
    /// The posed instances' skinning rows this frame ([`FinePlace::Posed`]).
    poses: Vec<[[f32; 4]; 3]>,
    /// RESOLVE-DEFAULT: the rows changed since [`Self::take_moved`] last asked.
    poses_moved: bool,
    book: LodBook,
    now: f64,
    debug_levels: bool,
    pub(super) stats: FineStats,
    pub(super) cpu: FineCpu,
    /// RESOLVE-LEVELS: each in-view instance's pick on the last frame.
    pub(super) picks: Vec<FinePick>,
    /// FINE-RIG Arm LIVE, built the first frame a LIVE instance draws and kept while the pass
    /// lives; the style asked for, and each instance's style over time.
    live: Option<super::fine_live::LivePass>,
    style: FineStyle,
    styles: FxHashMap<u64, StyleFade>,
    /// LIVE-WARM-2: whether the pass waits for its LIVE arm to be handed
    /// ([`Self::set_live_arm`]; `false`, the default until something hands or promises one:
    /// the first frame asking for LIVE builds it itself, as before).
    live_handed: bool,
    /// MODELS-WORLD: each key's model over time (a switch of model cross-fades), when each key
    /// was first seen (a building eases in from then), and how long that ease takes.
    swaps: FxHashMap<u64, ModelSwap>,
    appeared: FxHashMap<u64, f64>,
    /// PIC-FINE: the scene's keys changed since the books last dropped the keys gone (a
    /// frame whose list holds the same keys has nothing to drop).
    keys_changed: bool,
    /// PIC-FINE: each instance's laps in view and layers, kept between instances and frames.
    lap_buf: Vec<(usize, f32, f32)>,
    layer_buf: Vec<(usize, u8, bool, FineStyle)>,
    /// PIC-FINE: the cover bricks by tile (`None`: made again on the next frame), and
    /// whether a frame passes over the tiles out of view (on; off tests each one, a test's A/B).
    meadow_grid: Option<MeadowGrid>,
    pub(super) tiles: bool,
    /// Columns a tile spans ([`MeadowGrid::TILE`]; a test's smaller world, smaller).
    pub(super) tile: f32,
    appear_s: f32,
    /// The levels were forgotten: keys first seen on the next frame appear whole.
    forgot: bool,
    /// FINE-PLANTS: how a grown plant's voxels change ([`Self::set_plant_timing`]).
    plant_timing: PlantTiming,
}

/// The device buffers of a list of models: faces, palette, skin, each model's table and the
/// bytes they take.
struct Uploaded {
    arena: wgpu::Buffer,
    skin: wgpu::Buffer,
    models: Vec<ModelGpu>,
    bytes: u64,
    /// The arena's slots: the entries' and those written taken, from its start; the rest free.
    slots: Slots,
}

/// The faces of a model and its level table from `first` (no skin: the caller checks).
fn level_table(m: &Model, first: u32) -> Vec<(u32, u32, i32)> {
    let mut at = first;
    m.levels.iter().map(|l| {
        let level = (at, l.faces.len() as u32, -1);
        at += l.faces.len() as u32;
        level
    }).collect()
}

fn model_bounds(m: &Model) -> Vec<super::vine_bounds::ModelBounds> {
    if super::super::mesh_core::geometry_vine_bounds() {
        m.levels.iter().map(super::vine_bounds::ModelBounds::fine).collect()
    } else { Vec::new() }
}

fn palette_rows(m: &Model) -> Vec<[f32; 8]> {
    m.palette.iter().map(|c| {
        let e = c.emit.unwrap_or([0.0; 3]);
        [c.base[0], c.base[1], c.base[2], if c.emit.is_some() { 1.0 } else { 0.0 }, e[0], e[1], e[2], 0.0]
    }).collect()
}

fn upload(gpu: &Gpu, scene_models: &[Model]) -> Result<Uploaded> {
    upload_with_room(gpu, scene_models, 0)
}

/// [`upload`] with `room` bytes more in the face buffer (and a sixteenth of it in the
/// palette's) for models put in place later ([`FinePass::put_model`]).
fn upload_with_room(gpu: &Gpu, scene_models: &[Model], room: u64) -> Result<Uploaded> {
    let mut faces = Vec::new();
    let mut skin: Vec<[u32; 4]> = Vec::new();
    let mut palette: Vec<[f32; 8]> = Vec::new();
    let mut models = Vec::new();
    for m in scene_models {
        let mut levels = Vec::new();
        for l in &m.levels {
            ensure!(l.skin.is_empty() || l.skin.len() == l.faces.len(), "{}: {} skin records for {} faces", m.name, l.skin.len(), l.faces.len());
            let first_skin = if l.skin.is_empty() { -1 } else { skin.len() as i32 };
            levels.push((ENTRY_SLOTS + faces.len() as u32, l.faces.len() as u32, first_skin));
            faces.extend_from_slice(&l.faces);
            skin.extend_from_slice(&l.skin);
        }
        let bounds = None;
        let face_room = levels.iter().map(|l| l.1).sum();
        let face_at = (ENTRY_SLOTS + faces.len() as u32).saturating_sub(face_room);
        models.push(ModelGpu { levels, bounds, palette: palette.len() as u32, face_at, face_room, palette_room: m.palette.len() as u32 });
        palette.extend(palette_rows(m));
    }
    ensure!(palette.len() < (1 << 20), "too many fine palette entries");
    let face_bytes = (faces.len() * 8) as u64;
    let pal_bytes = (palette.len() * 32) as u64;
    let room = room / 8 * 8;
    // FINE-PLANTS-6: the entries' slots, the faces, then the palette rows (the room after them:
    // the faces' and a sixteenth of it for palette rows, as when each had its own buffer).
    let pal_at = (ENTRY_SLOTS + faces.len() as u32).next_multiple_of(PAL_ALIGN);
    for m in &mut models {
        m.palette += pal_at / PAL_ALIGN;
    }
    let used = pal_at + palette.len() as u32 * PAL_ALIGN;
    let arena = storage(gpu, "core fine arena", u64::from(used) * 8 + room + room / 16 / 32 * 32);
    let skin_bytes = (skin.len() * 16) as u64;
    let skin_buf = storage(gpu, "core fine skin", skin_bytes);
    if !skin.is_empty() {
        gpu.queue.write_buffer(&skin_buf, 0, bytemuck::cast_slice(&skin));
    }
    if !faces.is_empty() {
        gpu.queue.write_buffer(&arena, u64::from(ENTRY_SLOTS) * 8, bytemuck::cast_slice(&faces));
    }
    if !palette.is_empty() {
        gpu.queue.write_buffer(&arena, u64::from(pal_at) * 8, bytemuck::cast_slice(&palette));
    }
    let slots = Slots::new(used, (arena.size() / 8) as u32);
    Ok(Uploaded { arena, skin: skin_buf, models, bytes: face_bytes + pal_bytes + skin_bytes, slots })
}

/// SKIN voxel centres are affine blends of the uploaded bone transforms. The screen
/// union of their transformed model spheres therefore holds every blended centre. A
/// widened, rotated face extends at most 1.5 voxel edges from its centre (normal half an
/// edge, each tangent at most one: `SKIN_GROW_MAX = 1` in rcore_fine.wgsl).
fn skin_spheres(
    centre: [f32; 3], radius: f32, axes: [[f32; 3]; 3], base: [f32; 3],
    rows: &[[[f32; 4]; 3]], edge: f32, mut each: impl FnMut([f32; 3], f32),
) {
    let along = super::layer_b::stretch(axes);
    let corner = 1.5 * edge * along;
    let world = |c: [f32; 3]| [0, 1, 2].map(|k| base[k] + axes[0][k] * c[0] + axes[1][k] * c[1] + axes[2][k] * c[2]);
    each(world(centre), radius * along + corner);
    for row in rows {
        let moved = [0, 1, 2].map(|k| row[k][0] * centre[0] + row[k][1] * centre[1] + row[k][2] * centre[2] + row[k][3]);
        let m = [0, 1, 2].map(|k| [row[k][0], row[k][1], row[k][2]]);
        each(world(moved), radius * super::layer_b::stretch(m) * along + corner);
    }
}

/// COVER-FAULTS: the squared distance from `eye` to `p` the shortest way round the ring
/// (`period`: x's, and z's when it wraps).
fn ring_dist2(eye: [f32; 3], p: [f32; 3], period: [Option<f32>; 2]) -> f32 {
    let round = |d: f32, n: Option<f32>| match n {
        Some(n) if n > 0.0 => {
            let d = d.rem_euclid(n);
            d.min(n - d)
        }
        _ => d,
    };
    let (dx, dy, dz) = (round(p[0] - eye[0], period[0]), p[1] - eye[1], round(p[2] - eye[2], period[1]));
    dx * dx + dy * dy + dz * dz
}

/// COVER-FAULTS: **the order a frame takes its `n` instances in**: the scene's own while they
/// all fit `room`; past it, nearest `eye` first (`anchors`, one an instance, round the ring), so
/// what the room leaves out is the farthest, never what the list holds last.
pub(super) fn draw_order(n: usize, anchors: &[[f32; 3]], eye: [f32; 3], period: [Option<f32>; 2], room: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..n).collect();
    if n > room && anchors.len() == n {
        let far: Vec<f32> = anchors.iter().map(|&a| ring_dist2(eye, a, period)).collect();
        order.sort_by(|&a, &b| far[a].total_cmp(&far[b]));
    }
    order
}

/// COVER-FAULTS: keep the `max` items nearest the eye (`far`: an item's distance), when there
/// are more; the order of those kept is not kept.
pub(super) fn keep_nearest<T>(items: &mut Vec<T>, max: usize, far: impl Fn(&T) -> f32) {
    if items.len() > max {
        if max > 0 {
            items.select_nth_unstable_by(max - 1, |a, b| far(a).total_cmp(&far(b)));
        }
        items.truncate(max);
    }
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn unit(a: [f32; 3]) -> Option<[f32; 3]> {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    (l > 1e-6).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

/// FINE-SEAM: the shift (x, z) that brings `pos` into the ring's base lap: x into
/// `0..period.0`, z into `0..period.1` where the map wraps on z.
fn base_shift(pos: [f32; 3], period: (f32, f32), wrap_z: bool) -> [f32; 2] {
    let x = -(pos[0] / period.0).floor() * period.0;
    let z = if wrap_z { -(pos[2] / period.1).floor() * period.1 } else { 0.0 };
    [x, z]
}

/// FINE-SEAM: (lap index, shift x, shift z) of each copy of an instance at `pos` drawn round
/// the ring's `laps`.
fn copy_shifts(pos: [f32; 3], period: (f32, f32), wrap_z: bool, laps: &[(i32, i32)]) -> impl Iterator<Item = (usize, f32, f32)> + '_ {
    let [x0, z0] = base_shift(pos, period, wrap_z);
    laps.iter().enumerate().map(move |(i, &(x, z))| (i, x0 + x as f32 * period.0, z0 + z as f32 * period.1))
}

/// FINE-SEAM: where the viewer sees an instance at `pos` drawn at `shifts` (x, z): the copy
/// with the most pixels a voxel, and those pixels; with no copy, `pos` itself.
fn seen_copy(view: &CoreView, size: (u32, u32), pos: [f32; 3], shifts: impl Iterator<Item = (f32, f32)>) -> ([f32; 3], f32) {
    shifts
        .map(|(dx, dz)| {
            let q = [pos[0] + dx, pos[1], pos[2] + dz];
            (q, px_per_voxel(view, size, q))
        })
        .reduce(|best, c| if c.1 > best.1 { c } else { best })
        .unwrap_or_else(|| (pos, px_per_voxel(view, size, pos)))
}

/// Pixels one world voxel spans at world point `p` across the view (perpendicular to its
/// forward direction): 0 behind the camera.
pub fn px_per_voxel(view: &CoreView, size: (u32, u32), p: [f32; 3]) -> f32 {
    let side = unit(cross(view.forward, [0.0, 1.0, 0.0])).unwrap_or([1.0, 0.0, 0.0]);
    let a = transform(&view.view_proj, p, 1.0);
    let q = [p[0] + side[0], p[1] + side[1], p[2] + side[2]];
    let b = transform(&view.view_proj, q, 1.0);
    if a[3] <= 1e-6 || b[3] <= 1e-6 {
        return 0.0;
    }
    let dx = (b[0] / b[3] - a[0] / a[3]) * 0.5 * size.0 as f32;
    let dy = (b[1] / b[3] - a[1] / a[3]) * 0.5 * size.1 as f32;
    (dx * dx + dy * dy).sqrt()
}

/// MODELS-SHADOW: the sun map's pipeline: every casting face toward the sun, its height its
/// depth, the highest kept ([`super::fine_sun::MAP_FORMAT`], greater wins), no colour.
fn sun_pipeline(gpu: &Gpu, data_layout: &wgpu::BindGroupLayout, module: &wgpu::ShaderModule, constants: &[(&str, f64)]) -> wgpu::RenderPipeline {
    let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("core fine sun"),
        bind_group_layouts: &[None, Some(data_layout)],
        immediate_size: 32,
    });
    let options = || wgpu::PipelineCompilationOptions { constants, ..Default::default() };
    crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
        label: Some("core fine sun"),
        layout: Some(&layout),
        vertex: wgpu::VertexState { module, entry_point: Some("rcFineSunVert"), compilation_options: options(), buffers: &[] },
        fragment: Some(wgpu::FragmentState { module, entry_point: Some("rcFineSunFrag"), compilation_options: options(), targets: &[] }),
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: super::fine_sun::MAP_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview_mask: None,
        cache: gpu.disk_pipeline_cache(),
    })
}

/// FINE-PLANTS-3: a model buffer shrinks when its models take less than this share of it...
const SHRINK_BELOW: f64 = 0.5;
/// ...and it holds more than this many bytes (a small buffer is left as it is)...
const SHRINK_FROM: u64 = 16 << 20;
/// ...to this many times its models' bytes.
const SHRINK_TO: f64 = 1.25;

fn storage(gpu: &Gpu, label: &str, bytes: u64) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.max(16),
        // PIC-FINE: COPY_SRC so a model arena grows by a copy on the device.
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

/// FINE-PLANTS-6: where a model of `faces` faces and `colours` palette rows goes in the arena's
/// `slots`: its first face slot and their count, its first palette row and their count, or
/// `None` with no room. `old`, the ranges the model it replaces holds (faces, then rows), are
/// kept from their start when the new model fits them (the rest given back: a slot keeps only
/// what it holds, so one that once held a big change model never keeps its bytes from the next
/// model that fits in fewer), else given back first.
fn place(slots: &mut Slots, old: Option<(u32, u32, u32, u32)>, faces: u32, colours: u32) -> Option<(u32, u32, u32, u32)> {
    let first = match old {
        Some((at, room, _, _)) if faces <= room => {
            slots.give(at + faces, room - faces);
            at
        }
        _ => {
            if let Some((at, room, _, _)) = old {
                slots.give(at, room);
            }
            slots.take(faces)?
        }
    };
    let palette = match old {
        Some((_, _, at, room)) if colours <= room => {
            slots.give(PAL_ALIGN * (at + colours), PAL_ALIGN * (room - colours));
            at
        }
        _ => {
            if let Some((_, _, at, room)) = old {
                slots.give(PAL_ALIGN * at, PAL_ALIGN * room);
            }
            slots.take_aligned(PAL_ALIGN * colours, PAL_ALIGN)? / PAL_ALIGN
        }
    };
    Some((first, faces, palette, colours))
}

/// PIC-FINE: `buffer` (of `slots`, `unit` bytes each) made to hold at least `need` free slots in
/// a row: a new buffer half as large again (or larger, as `need` asks), the old one's bytes
/// copied into it on the device and the new slots free. `false`: the device's limits leave no
/// room for it (nothing changed).
///
/// Ordering: the copy is submitted at once, on the queue every write goes through. Writes made
/// into the old buffer before it (`Queue::write_buffer`, staged until a submission) go to the
/// device ahead of the first submission after them, whichever thread makes it, so ahead of the
/// copy; writes after it name the new buffer and reach the device after the copy's submission.
/// The old buffer lives until the device has finished the work naming it. Draws name the new
/// buffer from the next prepare on (the data group is keyed by the buffers it binds).
fn grow_arena(gpu: &Gpu, buffer: &mut wgpu::Buffer, slots: &mut Slots, need: u32, unit: u64, label: &str) -> bool {
    let limits = gpu.device.limits();
    let most = (limits.max_storage_buffer_binding_size.min(limits.max_buffer_size) / unit).min(u64::from(u32::MAX >> 2));
    let cap = u64::from(slots.cap());
    let want = (cap + cap / 2).max(cap + u64::from(need)).max(16);
    let cap_new = want.min(most);
    if cap_new < cap + u64::from(need) {
        return false;
    }
    let grown = storage(gpu, label, cap_new * unit);
    let mut encoder = gpu.encoder("core fine arena grows");
    encoder.copy_buffer_to_buffer(buffer, 0, &grown, 0, buffer.size().min(grown.size()));
    gpu.queue.submit([encoder.finish()]);
    *buffer = grown;
    slots.grow(cap_new as u32);
    true
}

/// PIC-FINE: a buffer of `n` indirect records.
fn indirect_args(gpu: &Gpu, n: u64) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("core fine draws"),
        size: n * std::mem::size_of::<Args>() as u64,
        usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Shared across every fine scene of a warmed core. Models and poses are bound at draw time.
#[derive(Clone)]
pub(super) struct FinePipelines {
    world_layout: wgpu::BindGroupLayout,
    spec_bits: [bool; shader::SPEC_IDS],
    wrap_z: bool,
    data_layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    plant_pipeline: wgpu::RenderPipeline,
    sun_pipeline: wgpu::RenderPipeline,
}

impl FinePipelines {
    pub(super) fn build(
        gpu: &Gpu,
        world_layout: &wgpu::BindGroupLayout,
        spec_bits: [bool; shader::SPEC_IDS],
        wrap_z: bool,
    ) -> Result<Self> {
        use wgpu::TextureFormat as F;
        use wgpu::TextureSampleType as T;
        gpu.validated("core fine pipelines", || {
            let mut data_entries: Vec<_> = (0..6).map(life::storage_entry).collect();
            data_entries.push(wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                count: None,
            });
            let data_layout = life::layout(gpu, "core fine data", &data_entries);
            let cam_layout = life::cam_layout(gpu);
            // FINE-PLANTS-2: 29, the core's own depth (a plant handing over from its coarse cells is
            // hidden by the terrain alone, not by its own coarse cells drawn under it).
            let images_layout = life::layout(gpu, "core animal images", &[life::texture_entry(16, T::Float { filterable: false }, false), life::texture_entry(29, T::Float { filterable: false }, false)]);
            let source = fine_source()?;
            let constants = life::module_constants(&source, Specialization(spec_bits), wrap_z)?;
            let constants: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("core fine"),
                source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
            });
            let pipeline = life::render_pipeline(
                gpu,
                "core fine layer",
                &[Some(world_layout), Some(&data_layout), Some(&cam_layout), Some(&images_layout)],
                32,
                (&module, "rcFineVert", &constants),
                (&module, "rcFineFrag", &constants),
                &[life::plain(F::Rgba16Float), life::plain(F::R32Uint), life::plain(F::Rgba16Float)],
                true,
                life::FIG_SAMPLES,
            );
            let sun_pipeline = sun_pipeline(gpu, &data_layout, &module, &constants);
            // FINE-PLANTS-3: the grown plants' samples into the plant pass's layer and depth.
            let plant_pipeline = life::render_pipeline(
                gpu,
                "core fine plant visibility",
                &[Some(world_layout), Some(&data_layout), Some(&cam_layout)],
                32,
                (&module, "rcFineVert", &constants),
                (&module, "rcFinePlantVis", &constants),
                &[Some(wgpu::ColorTargetState { format: F::Rg32Uint, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                true,
                1,
            );
            Ok(Self { world_layout: world_layout.clone(), spec_bits, wrap_z, data_layout, pipeline, plant_pipeline, sun_pipeline })
        })
    }

    pub(super) fn fits(&self, renderer: &VoxelRenderer) -> bool {
        let p = renderer.params();
        self.world_layout == *renderer.world_layout()
            && self.spec_bits == super::CorePipelines::spec_of(&p)
            && self.wrap_z == p.wrap_z
    }
}

impl FinePass {
    /// Upload the scene using the core's warmed pipelines.
    pub(super) fn new(gpu: &Gpu, pipes: &FinePipelines, scene: FineScene) -> Result<FinePass> {
        let sun_uniform = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core fine sun frame"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let Uploaded { arena, skin: skin_buf, models, bytes: model_bytes, slots } = upload(gpu, &scene.models)?;
        let arena_bytes = arena.size() - u64::from(ENTRY_SLOTS) * 8;
        let bones = storage(gpu, "core fine bones", MAX_FINE_BONES as u64 * 48);
        let still_tips = storage(gpu, "core fine still tips", 16);
        let quad_indices: Vec<u32> = (0..QUAD_CHUNK).flat_map(|f| [0, 1, 2, 0, 2, 3].map(|k| 4 * f + k)).collect();
        let quads = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core fine quads"),
            size: (quad_indices.len() * 4) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&quads, 0, bytemuck::cast_slice(&quad_indices));
        let args = indirect_args(gpu, 1024);
        let indirect = gpu.device.features().contains(wgpu::Features::INDIRECT_FIRST_INSTANCE);
        gpu.check_alive()?;
        Ok(FinePass {
            pipeline: pipes.pipeline.clone(),
            plant_pipeline: pipes.plant_pipeline.clone(),
            sun_pipeline: pipes.sun_pipeline.clone(),
            sun_uniform,
            shadow_plants: false,
            shadows: true,
            data_layout: pipes.data_layout.clone(),
            arena,
            bones,
            still_tips,
            skin: skin_buf,
            data_group: None,
            quads,
            indexed: true,
            args,
            indirect,
            models,
            slots,
            arena_grows: 0,
            arena_shrinks: 0,
            scene,
            poses: Vec::new(),
            poses_moved: false,
            book: LodBook::default(),
            now: 0.0,
            debug_levels: false,
            stats: FineStats { model_bytes, arena_bytes, ..FineStats::default() },
            cpu: FineCpu::default(),
            picks: Vec::new(),
            live: None,
            style: FineStyle::Skin,
            styles: FxHashMap::default(),
            live_handed: false,
            swaps: FxHashMap::default(),
            appeared: FxHashMap::default(),
            keys_changed: true,
            lap_buf: Vec::new(),
            layer_buf: Vec::new(),
            meadow_grid: None,
            tiles: true,
            tile: MeadowGrid::TILE,
            appear_s: 0.0,
            forgot: false,
            plant_timing: PlantTiming::default(),
        })
    }

    /// **MODELS-WORLD: a new list of models** in place of the scene's, uploaded afresh, keeping
    /// the pipeline, the instances and every key's level, style and model over time (instances
    /// name models by index, so a list that keeps the old ones first keeps their pictures).
    pub(super) fn set_models(&mut self, gpu: &Gpu, models: Vec<Model>) -> Result<()> {
        self.set_models_with_room(gpu, models, 0)
    }

    /// [`Self::set_models`] with `room` bytes of faces to spare for [`Self::put_model`].
    pub(super) fn set_models_with_room(&mut self, gpu: &Gpu, models: Vec<Model>, room: u64) -> Result<()> {
        let up = upload_with_room(gpu, &models, room)?;
        self.arena = up.arena;
        self.skin = up.skin;
        self.models = up.models;
        self.slots = up.slots;
        self.stats.model_bytes = up.bytes;
        self.stats.arena_bytes = self.arena.size() - u64::from(ENTRY_SLOTS) * 8;
        self.scene.models = models;
        self.meadow_grid = None;
        Ok(())
    }

    /// **COVER-WIRE: model `index` replaced by `model`** (or `model` added when `index` is
    /// the count), written into the pass's buffers in place: into the slots the old model held
    /// when it fits them, else (PIC-FINE) into the best-fitting free slots, the old model's
    /// given back first; when none fit, the buffers grow on the device ([`grow_arena`]). Only
    /// its own bytes go up; the instances and every key's level and fade are kept (a grown
    /// buffer is bound afresh). `false` (nothing changed): the model is skinned, or the
    /// device's limits leave no room (the caller sets the whole list again).
    pub(super) fn put_model(&mut self, gpu: &Gpu, index: usize, model: Model) -> Result<bool> {
        ensure!(index <= self.models.len(), "model {index} past the {} models", self.models.len());
        if model.levels.iter().any(|l| !l.skin.is_empty()) {
            return Ok(false);
        }
        let faces: u32 = model.levels.iter().map(|l| l.faces.len() as u32).sum();
        let colours = model.palette.len() as u32;
        // Room first, on a copy of the slots, so a refusal changes nothing (the old model's slots
        // counted as free when it gives them up); the arena grows when the copy finds none.
        let old = self.models.get(index).map(|o| (o.face_at, o.face_room, o.palette, o.palette_room));
        let mut slots = self.slots.clone();
        let placed = match place(&mut slots, old, faces, colours) {
            Some(p) => p,
            None => {
                if !grow_arena(gpu, &mut self.arena, &mut self.slots, faces + PAL_ALIGN * (colours + 1), 8, "core fine arena") {
                    return Ok(false);
                }
                self.arena_grows += 1;
                slots = self.slots.clone();
                let Some(p) = place(&mut slots, old, faces, colours) else { return Ok(false) };
                p
            }
        };
        self.slots = slots;
        let (first, face_room, palette, palette_room) = placed;
        // Each level straight from the model into the queue's staging (no packed copy first).
        let mut at = u64::from(first);
        for l in &model.levels {
            if !l.faces.is_empty() {
                gpu.queue.write_buffer(&self.arena, at * 8, bytemuck::cast_slice(&l.faces));
            }
            at += l.faces.len() as u64;
        }
        let rows = palette_rows(&model);
        if !rows.is_empty() {
            gpu.queue.write_buffer(&self.arena, u64::from(palette) * 32, bytemuck::cast_slice(&rows));
        }
        let entry = ModelGpu { levels: level_table(&model, first), bounds: None, palette, face_at: first, face_room, palette_room };
        self.meadow_grid = None;
        if index == self.models.len() {
            self.models.push(entry);
            self.scene.models.push(model);
        } else {
            self.models[index] = entry;
            self.scene.models[index] = model;
        }
        self.shrink(gpu);
        self.stats.model_bytes = (u64::from(self.slots.cap()) - self.slots.free()) * 8 - u64::from(ENTRY_SLOTS) * 8;
        self.stats.arena_bytes = self.arena.size() - u64::from(ENTRY_SLOTS) * 8;
        Ok(true)
    }

    /// **FINE-PLANTS-3: the arena gives room back.** An arena whose models take less than
    /// [`SHRINK_BELOW`] of it (and that is past [`SHRINK_FROM`] bytes) is made again with
    /// [`SHRINK_TO`] times its models' room past the entries', each model's ranges copied on the
    /// device to their places packed from the entries' end (faces, then palette rows), in the
    /// models' order; the models' tables move with them. Growing is half as large again, so an
    /// arena just shrunk is far from both edges. Ordering as [`grow_arena`]'s: the writes staged
    /// before are on the device ahead of the copy, and draws name the new buffer from the next
    /// prepare on.
    fn shrink(&mut self, gpu: &Gpu) {
        let cap = u64::from(self.slots.cap());
        let used = cap - self.slots.free();
        if cap * 8 <= SHRINK_FROM || (used as f64) >= SHRINK_BELOW * cap as f64 {
            return;
        }
        let models: u64 = self.models.iter().map(|m| u64::from(m.face_room) + u64::from(PAL_ALIGN * m.palette_room)).sum();
        let cap = u64::from(ENTRY_SLOTS + PAL_ALIGN) + ((models as f64 * SHRINK_TO) as u64).max(16);
        let fresh = storage(gpu, "core fine arena", cap * 8);
        let mut encoder = gpu.encoder("core fine arena shrink");
        encoder.copy_buffer_to_buffer(&self.arena, 0, &fresh, 0, u64::from(ENTRY_SLOTS) * 8);
        let mut at = ENTRY_SLOTS;
        for m in &mut self.models {
            if m.face_room > 0 {
                encoder.copy_buffer_to_buffer(&self.arena, u64::from(m.face_at) * 8, &fresh, u64::from(at) * 8, u64::from(m.face_room) * 8);
            }
            let shift = i64::from(at) - i64::from(m.face_at);
            for l in &mut m.levels {
                l.0 = (i64::from(l.0) + shift).max(0) as u32;
            }
            m.face_at = at;
            at += m.face_room;
        }
        at = at.next_multiple_of(PAL_ALIGN);
        for m in &mut self.models {
            if m.palette_room > 0 {
                encoder.copy_buffer_to_buffer(&self.arena, u64::from(m.palette) * 32, &fresh, u64::from(at) * 8, u64::from(m.palette_room) * 32);
            }
            m.palette = at / PAL_ALIGN;
            at += PAL_ALIGN * m.palette_room;
        }
        gpu.queue.submit([encoder.finish()]);
        self.arena = fresh;
        self.slots = Slots::new(at, cap as u32);
        self.meadow_grid = None;
        self.arena_shrinks += 1;
    }

    /// The models drawn.
    pub(super) fn models(&self) -> &[Model] {
        &self.scene.models
    }

    /// The instances and look drawn.
    pub(super) fn instances(&self) -> (&[FineInstance], LodLook) {
        (&self.scene.instances, self.scene.look)
    }

    /// FINE-PLANTS: how a grown plant's voxels change ([`FinePlace::Grown`]).
    pub(super) fn set_plant_timing(&mut self, timing: PlantTiming) {
        self.plant_timing = timing;
    }

    /// MODELS-WORLD: seconds a [`FinePlace::Building`] eases in over when first seen (0: at once).
    pub(super) fn set_appear(&mut self, seconds: f32) {
        self.appear_s = seconds;
    }

    /// MODELS-SHADOW: whether fine plants cast into the sun map too (off by default: their
    /// cells in the volume cast, as before).
    pub(super) fn set_shadow_plants(&mut self, on: bool) {
        self.shadow_plants = on;
    }

    /// MODELS-SHADOW: whether the fine models cast at all (on by default).
    pub(super) fn set_shadows(&mut self, on: bool) {
        self.shadows = on;
    }

    /// Draw faces as indexed quads (the default) or six unindexed vertices each.
    pub(super) fn set_indexed(&mut self, on: bool) {
        self.indexed = on;
    }

    pub(super) fn set_debug_levels(&mut self, on: bool) {
        self.debug_levels = on;
    }

    /// The frame clock (seconds) the next frame's picks and fades run on.
    pub(super) fn set_clock(&mut self, seconds: f64) {
        self.now = seconds;
    }

    /// A new list of instances (and look), keeping each key's level and fade.
    pub(super) fn set_instances(&mut self, instances: Vec<FineInstance>, look: LodLook, level: Option<u8>) {
        self.keys_changed |= !instances.iter().map(|i| i.key).eq(self.scene.instances.iter().map(|i| i.key));
        // PIC-FINE: the tiles hold the layered meadow instances alone (by index); the
        // animals moving every frame leave them be.
        let meadow = |i: &FineInstance| match i.place {
            FinePlace::Meadow { pos, layered: true, .. } => Some((i.model, pos)),
            _ => None,
        };
        if !instances.iter().map(meadow).eq(self.scene.instances.iter().map(meadow)) {
            self.meadow_grid = None;
        }
        self.scene.instances = instances;
        self.scene.look = look;
        self.scene.level = level;
    }

    /// The skinning rows the posed instances name this frame ([`FinePlace::Posed`]).
    pub(super) fn set_poses(&mut self, rows: Vec<[[f32; 4]; 3]>) {
        self.poses_moved |= self.poses != rows;
        self.poses = rows;
    }

    /// RESOLVE-DEFAULT: whether anything this pass draws moves with its clock: a pose changed
    /// since the last ask, or the last frame had an instance mid-fade (a level, a model swap,
    /// a building appearing, a style). A pass with nothing of the kind draws the same
    /// picture at any clock, so its clock running is no life moving.
    pub(super) fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.poses_moved) || self.stats.fading > 0 || self.stats.style_fading > 0
    }

    /// How the rig's instances draw ([`FineScene::live`]; without a rig, nothing changes):
    /// each instance in view cross-fades to it over the levels' fade.
    pub(super) fn set_style(&mut self, style: FineStyle) {
        self.style = style;
    }

    /// **LIVE-WARM-2**: LIVE's arm made off the frame path ([`super::fine_live::LiveArm`]: its
    /// pipelines, its buffers and the rig's upload), or `None` while it is still being made (or
    /// not yet asked for). From the first call on the pass waits for it: until it is handed a
    /// switch to LIVE keeps drawing SKIN (no fade starts, [`crate::fine::style_to_show`]), and
    /// no frame builds any of it.
    pub(super) fn set_live_arm(&mut self, arm: Option<super::fine_live::LiveArm>) {
        self.live_handed = true;
        if self.live.is_none()
            && let Some(arm) = arm
        {
            self.live = Some(arm.into_pass());
        }
    }

    /// LIVE-WARM-2: whether the pass has a rig to draw LIVE and no arm yet (the caller then
    /// hands one, or `None` while it is made: [`Self::set_live_arm`]).
    pub(super) fn wants_live_arm(&self) -> bool {
        self.scene.live.is_some() && self.live.is_none()
    }

    /// The style asked of the rig's instances ([`Self::set_style`]).
    pub(super) fn style(&self) -> FineStyle {
        self.style
    }

    /// FINE-RIG Arm LIVE's last frame (its jobs, room and GPU times), once it is built.
    pub(super) fn live_stats(&self) -> Option<super::fine_live::LiveStats> {
        self.live.as_ref().map(|l| l.stats())
    }

    /// FINE-RIG Arm LIVE: the device's counts of its last frame (waits).
    pub(super) fn live_counts(&self, gpu: &Gpu) -> Result<Option<super::fine_live::LiveCounts>> {
        self.live.as_ref().map(|l| l.counts(gpu)).transpose()
    }

    /// The device bytes of the pass's own buffers: the models' (faces, skin, palette), the
    /// entries and the bone rows.
    pub(super) fn buffer_bytes(&self) -> u64 {
        self.stats.model_bytes + MAX_ENTRIES as u64 * ENTRY_BYTES + MAX_FINE_BONES as u64 * 48 + u64::from(QUAD_CHUNK) * 24
            + self.live.as_ref().map_or(0, |l| l.bytes())
    }

    /// Forget every instance's level and style (the next frame picks afresh, with no fades).
    pub(super) fn forget_levels(&mut self) {
        self.book.clear();
        self.styles.clear();
        self.swaps.clear();
        self.appeared.clear();
        self.forgot = true;
    }

    /// Pick, cull and upload this frame's entries for `view`.
    /// `life_tips`: RF-LIFE's per-slot tips (`LifeDraw::slots`, its first plane) when the plant
    /// pass draws the GPU expansion; a [`FinePlace::Plant`]'s plant is then its stand's slot,
    /// and its plant-pass cells are not left out (the expansion has no per-plant filter).
    /// `size` is the target the frame is drawn into (its screen tiles); `lod_size` the picture
    /// the levels are picked for (RESOLVE-LEVELS: the output picture, so a smaller render
    /// target under the temporal resolve changes sharpness, never which level is drawn).
    pub(super) fn prepare(&mut self, gpu: &Gpu, renderer: &VoxelRenderer, view: &CoreView, size: (u32, u32), lod_size: (u32, u32), life_tips: Option<&wgpu::Buffer>, raster: Option<&super::life::raster_sun::Frame>,
        mut tiles: Option<&mut super::layer_b::FigureTiles>) -> Result<FineFrame> {
        let prepare_at = std::time::Instant::now();
        let mut cpu = FineCpu::default();
        let (frame, _, plant_pass) = renderer.life_inputs();
        let p = renderer.params();
        let (w, h, d) = (p.width, p.height, p.depth);
        let wf = w as f32;
        let look = self.scene.look;
        let now = self.now;
        let by_id: FxHashMap<u64, usize> = frame.figures.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        let mut hidden = vec![false; frame.figures.len()];
        let room = FINE_FIGS;
        let laps = life::life_laps(view, (w, h, d), p.wrap_z, 48.0);
        // Each entry with its squared distance from the eye: past the entries' room the
        // nearest are kept ([`keep_nearest`]).
        // Each entry by (model, level, layer: 0 A, 1 B, 2 FINE-PLANTS-3 a grown plant's).
        let mut keyed: Vec<((usize, u8, u8), EntryGpu, f32)> = Vec::new();
        let mut handing: Vec<u32> = Vec::new();
        let eye = [view.eye[0], view.eye[1], view.eye[2]];
        let eye_dist2 = |q: [f32; 3]| (0..3).map(|k| (q[k] - eye[k]).powi(2)).sum::<f32>();
        let mut bones: Vec<[[f32; 4]; 3]> = Vec::new();
        let mut figs: Vec<[u32; 12]> = Vec::new();
        let mut stats = FineStats { model_bytes: self.stats.model_bytes, arena_bytes: self.stats.arena_bytes, ..FineStats::default() };
        self.picks.clear();
        // FINE-RIG Arm LIVE: kept while the pass lives once it is made. LIVE-WARM-2: with the arm
        // promised (`set_live_arm`: its pipelines compiled, its buffers made and the rig
        // uploaded on a warm-up thread), LIVE is asked only once it is here; until then the
        // rig's instances keep to SKIN. Without a promise (core tests) it is built the first
        // frame it is asked for (the style, or a switch still fading from it), as before.
        let live_model = self.scene.live.as_ref().map(|l| l.model);
        let live_ready = self.live.is_some() || !self.live_handed;
        let asked = crate::fine::style_to_show(self.style, live_ready);
        if self.live.is_none()
            && !self.live_handed
            && let Some(src) = &self.scene.live
            && (asked == FineStyle::Live || self.styles.values().any(|s| s.shown() == FineStyle::Live || s.fading(now, &look)))
        {
            let began = std::time::Instant::now();
            self.live = Some(super::fine_live::LivePass::new(gpu, renderer, src.rig.clone(), src.unit_m)?);
            cpu.live_build_ms = began.elapsed().as_secs_f64() * 1e3;
        }
        let mut live_batch = self.live.as_ref().map(|l| l.batch());
        let lap_shifts: Vec<(f32, f32)> = laps.iter().map(|&(x, z)| (x as f32 * wf, z as f32 * d as f32)).collect();
        let mut live_rows_only = 0u32;
        // Instances gone from the scene (an animal that died) leave the level and style books
        // (PIC-FINE: only when the keys changed; entries are made only for the scene's keys).
        if std::mem::take(&mut self.keys_changed) {
            let keys: FxHashSet<u64> = self.scene.instances.iter().map(|i| i.key).collect();
            self.styles.retain(|k, _| keys.contains(k));
            self.book.retain(|k| keys.contains(&k));
            self.swaps.retain(|k, _| keys.contains(k));
            self.appeared.retain(|k, _| keys.contains(k));
        }
        let mut lap_buf = std::mem::take(&mut self.lap_buf);
        let mut layer_buf = std::mem::take(&mut self.layer_buf);
        let forgot = std::mem::take(&mut self.forgot);
        let mut b_spheres: Vec<([f32; 3], f32)> = Vec::new();
        let project_vine_bounds = super::super::mesh_core::masked_vines() && !super::super::mesh_core::geometry_vine_bounds();
        let mut a_sphere_ends = Vec::new();
        let mut a_spheres: Vec<([f32; 3], f32)> = Vec::new();
        // MODELS-SHADOW: the sun, and each casting layer's entry (one lap: the map's window
        // takes whole laps off), with its model's centre and radius for the window.
        let toward = if raster.is_some() { renderer.world_sun() } else { renderer.look().sun };
        let sun_up = self.shadows && toward[1] >= super::fine_sun::LOW_SUN;
        let (sa, sb) = if sun_up { (toward[0] / toward[1], toward[2] / toward[1]) } else { (0.0, 0.0) };
        let mut casts: Vec<((usize, u8), EntryGpu, [f32; 3], f32)> = Vec::new();
        let mut casters = 0u32;
        let pal_of: Vec<i32> = self.models.iter().map(|m| m.palette as i32).collect();
        let timing = self.plant_timing;
        // FINE-PLANTS-3: each model's levels' first faces, flat (a model's from `face_start`).
        let mut face_start: Vec<usize> = Vec::with_capacity(self.models.len() + 1);
        let mut face_firsts: Vec<u32> = Vec::new();
        for g in &self.models {
            face_start.push(face_firsts.len());
            face_firsts.extend(g.levels.iter().map(|l| l.0));
        }
        face_start.push(face_firsts.len());
        let face_of = |m: usize, level: u8| match (face_start.get(m), face_start.get(m + 1)) {
            (Some(&a), Some(&b)) if a + usize::from(level) < b => face_firsts[a + usize::from(level)],
            _ => 0,
        };
        let entry_of = |lm: &Model, level: u8, at: [f32; 3], axes: [[f32; 3]; 3], sway: [f32; 4], bone_base: i32, local: i32, pal: i32, debug: i32, cast: [f32; 4], grown: [[u32; 4]; GROWN_WORDS], face: u32| {
            let lv = &lm.levels[level as usize];
            let v = |a: [f32; 3], w: f32| [a[0], a[1], a[2], w];
            EntryGpu {
                pos: v(at, lv.size),
                ax: v(axes[0], 0.0),
                ay: v(axes[1], 0.0),
                az: v(axes[2], 0.0),
                origin: v(lv.origin, lm.top),
                sway,
                k: [bone_base, local, pal, debug],
                cast,
                grown,
                face: [face, 0, 0, 0],
            }
        };
        let mut meadow_projection = None;
        // COVER-FAULTS: past the room, nearest the eye first: what is left out is the
        // farthest, never whatever the list holds last (the cover bricks).
        let anchors: Vec<[f32; 3]> = if self.scene.instances.len() > room {
            self.scene.instances.iter().map(|inst| match inst.place {
                FinePlace::Figure { id, .. } => by_id.get(&id).map_or(eye, |&fi| frame.figures[fi].a.pos),
                FinePlace::Plant { root, .. } | FinePlace::Grown { root, .. } => root,
                FinePlace::Meadow { pos, .. } => {
                    let c = self.scene.models.get(inst.model).map_or([0.0; 3], |m| m.centre);
                    [pos[0] + c[0], pos[1] + c[1], pos[2] + c[2]]
                }
                FinePlace::Free { pos, .. } | FinePlace::Building { pos, .. } | FinePlace::Posed { pos, .. } => pos,
            }).collect()
        } else {
            Vec::new()
        };
        let period = [Some(wf), p.wrap_z.then_some(d as f32)];
        let order = draw_order(self.scene.instances.len(), &anchors, eye, period, room);
        let grid = self.meadow_grid.take().unwrap_or_else(|| MeadowGrid::new(&self.scene.instances, &self.scene.models, (wf, d as f32), self.tile));
        let tile_seen = grid.seen(view, &lap_shifts);
        for &index in &order {
            let inst = &self.scene.instances[index];
            if self.scene.models.get(inst.model).is_none() {
                continue;
            }
            // PIC-FINE: a cover brick on a tile out of view, its model its own: out of view
            // (its swap already snapped to its model, so nothing of it changes).
            if let Some(&tile) = grid.of.get(index).filter(|_| self.tiles)
                && tile != MeadowGrid::NONE
                && !tile_seen[tile as usize]
                && self.swaps.get(&inst.key) == Some(&ModelSwap::new(inst.model))
            {
                if figs.len() >= room {
                    stats.dropped += 1;
                }
                stats.passed += 1;
                continue;
            }
            // MODELS-WORLD: the model it shows over time (a switch of model cross-fades).
            let mut swap = self.swaps.get(&inst.key).copied().unwrap_or_else(|| ModelSwap::new(inst.model));
            // FINE-PLANTS: a grown plant's model changes voxel by voxel ([`PlantMorph`]), never
            // by a cross-fade of the whole.
            let morph = match inst.place {
                FinePlace::Grown { morph, .. } => Some(morph),
                _ => None,
            };
            if self.scene.models.get(swap.shown()).is_none() || morph.is_some() {
                swap = ModelSwap::new(inst.model);
            }
            let shown = swap.shown();
            let model = &self.scene.models[shown];
            let levels = model.levels.len().min(255) as u8;
            let mut posed: Option<(u32, u32)> = None;
            let mut building = false;
            let mut tint = 0u32;
            let (pos, axes, bone_span, alpha, highlight, frame_index, sway) = match inst.place {
                FinePlace::Figure { id, pose, tint: t } => {
                    posed = pose;
                    tint = t;
                    let Some(&fi) = by_id.get(&id) else {
                        // Not drawn this frame: like an instance out of sight, it takes the style
                        // asked for at once, so it never fades in on its return.
                        if let Some(s) = self.styles.get_mut(&inst.key) {
                            s.snap(asked);
                        }
                        stats.dropped += 1;
                        continue;
                    };
                    let f = &frame.figures[fi];
                    let t = match f.b {
                        Some(b) if f.weight_b >= 0.5 => b,
                        _ => f.a,
                    };
                    (t.pos, t.axes, t.bones, f.alpha, f.highlight, fi as i32, [0.0; 4])
                }
                FinePlace::Plant { root, quarter, plant, exponent, top } | FinePlace::Grown { root, quarter, plant, exponent, top, .. } => {
                    let sway = match plant {
                        Some(k) => [k as f32, exponent, 1.0, top],
                        None => [0.0; 4],
                    };
                    // `turn`'s (dx, dz) -> (dz, -dx) a quarter: the model's x and z in the world.
                    let (ax, az) = match quarter & 3 {
                        0 => ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
                        1 => ([0.0, 0.0, -1.0], [1.0, 0.0, 0.0]),
                        2 => ([-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
                        _ => ([0.0, 0.0, 1.0], [-1.0, 0.0, 0.0]),
                    };
                    let pos = [root[0] + 0.5, root[1], root[2] + 0.5];
                    // FINE-PLANTS-2: a plant handing over from its coarse cells, at its share.
                    let alpha = morph.map_or(1.0, |m| m.handover.clamp(0.0, 1.0));
                    (pos, [ax, [0.0, 1.0, 0.0], az], None, alpha, 0.0, -1, sway)
                }
                FinePlace::Meadow { pos, .. } => {
                    (pos, [[1.,0.,0.], [0.,1.,0.], [0.,0.,1.]], None, 1.0, 0.0, -1, [1.0, 0.0, -1.0, 0.0])
                }
                FinePlace::Free { pos, heading } | FinePlace::Building { pos, heading } => {
                    building = matches!(inst.place, FinePlace::Building { .. });
                    let fwd = [heading.sin(), 0.0, heading.cos()];
                    let up = [0.0, 1.0, 0.0];
                    (pos, [fwd, up, cross(fwd, up)], None, 1.0, 0.0, -1, [0.0; 4])
                }
                FinePlace::Posed { pos, heading, first, count } => {
                    let fwd = [heading.sin(), 0.0, heading.cos()];
                    let up = [0.0, 1.0, 0.0];
                    posed = Some((first, count));
                    (pos, [fwd, up, cross(fwd, up)], None, 1.0, 0.0, -1, [0.0; 4])
                }
            };
            // BELLWING-LOOK: its colour row, in each model that holds it (FINE-PLANTS-4: a grown
            // plant's, its model's first: each state names its own look's).
            let pal = |m: usize| -> i32 {
                let look = morph.map_or(tint, |_| 0);
                let within = (look as usize) < self.scene.models.get(m).map_or(0, |lm| lm.palette.len());
                pal_of[m] + if within { look as i32 } else { 0 }
            };
            // FINE-PLANTS: a grown plant's change words in model `m`.
            let grown_of = |m: usize| -> [[u32; 4]; GROWN_WORDS] {
                match morph {
                    Some(g) => grown_words(&g, pal_of[m], self.scene.models.get(m).map_or(0, |lm| lm.palette.len()), &timing),
                    None => [[0; 4]; GROWN_WORDS],
                }
            };
            // MODELS-WORLD: a building eases in from the frame its key is first seen.
            let appear_w = if building {
                let since = *self.appeared.entry(inst.key).or_insert(if forgot { f64::NEG_INFINITY } else { now });
                appear(since, now, self.appear_s)
            } else {
                1.0
            };
            let alpha = alpha * appear_w;
            if figs.len() >= room {
                stats.dropped += 1;
                continue;
            }
            // The rig's instances have a style (SKIN or LIVE) and switch it by a fade.
            let rig_instance = live_model == Some(inst.model) && matches!(inst.place, FinePlace::Figure { .. } | FinePlace::Posed { .. });
            let mut style = rig_instance.then(|| self.styles.get(&inst.key).copied().unwrap_or_else(|| StyleFade::new(asked)));
            let style_fading = style.is_some_and(|s| s.fading(now, &look));
            let swap_fading = swap.fading(now, &look);
            // PIC-FINE: a layered instance takes no level (it draws every level its distance
            // shows).
            let layered = matches!(inst.place, FinePlace::Meadow { layered: true, .. });
            // Its sphere, round the ring's laps in view: round both models while one switches.
            let world_of = |m: &Model| [0, 1, 2].map(|k| pos[k] + axes[0][k] * m.centre[0] + axes[1][k] * m.centre[1] + axes[2][k] * m.centre[2]);
            let centre = world_of(model);
            let arriving = &self.scene.models[inst.model];
            let to = world_of(arriving);
            let apart = ((to[0] - centre[0]).powi(2) + (to[1] - centre[1]).powi(2) + (to[2] - centre[2]).powi(2)).sqrt();
            let r = model.radius.max(apart + arriving.radius) + CULL_MARGIN;
            let [shift0, shift_z] = base_shift(pos, (wf, d as f32), p.wrap_z);
            // (lap index, shift x, shift z) of the laps in view.
            let in_laps = &mut lap_buf;
            in_laps.clear();
            in_laps.extend(copy_shifts(pos, (wf, d as f32), p.wrap_z, &laps)
                .filter(|&(_, dx, dz)| {
                    let (x, z) = (centre[0] + dx, centre[2] + dz);
                    crate::wgpu_backend::mesh_core::in_view_of(view, [x - r, centre[1] - r, z - r], [x + r, centre[1] + r, z + r])
                }));
            let meadow_scale = |dx: f32, dz: f32| {
                let px = px_per_voxel(view, lod_size, [centre[0] + dx, centre[1], centre[2] + dz]);
                super::meadow::relief(px)
            };
            if matches!(inst.place, FinePlace::Meadow { layered: false, .. }) {
                in_laps.retain(|&(_, dx, dz)| meadow_scale(dx, dz) > 0.0);
            }
            // The level, from the voxel the instance's anchor sees; held while a switch fades.
            // FINE-SEAM: seen on the copy the viewer sees nearest (the lap in view with the most
            // pixels a voxel), not at its stored position, which across the ring's seam from the
            // camera is the far copy. Out of view, its nearest copy round the ring.
            let (seen_at, anchor_px) = if in_laps.is_empty() {
                seen_copy(view, lod_size, pos, copy_shifts(pos, (wf, d as f32), p.wrap_z, &laps).map(|(_, dx, dz)| (dx, dz)))
            } else {
                seen_copy(view, lod_size, pos, in_laps.iter().map(|&(_, dx, dz)| (dx, dz)))
            };
            let ideal = ideal_level(anchor_px, model.finest, look.target_px);
            let (a, b) = match self.scene.level {
                _ if layered => (0, None),
                Some(l) => (l.min(levels.saturating_sub(1)), None),
                None if style_fading || swap_fading => (self.book.get(inst.key).unwrap_or_else(|| LodState::new(ideal, levels)).level(), None),
                None => {
                    let s: LodState = self.book.step(inst.key, ideal, levels, now, &look);
                    s.draw(now, &look)
                }
            };

            // MODELS-SHADOW: whether its shadow can fall in view on some lap (its sphere's box
            // swept down its sun rays to the ground).
            let casts_kind = sun_up && !matches!(inst.place, FinePlace::Meadow { .. }) && (self.shadow_plants || !matches!(inst.place, FinePlace::Plant { .. } | FinePlace::Grown { .. }));
            let shadow_seen = casts_kind && (raster.is_some() || laps.iter().any(|&(lx, lz)| {
                let c = [centre[0] + shift0 + lx as f32 * wf, centre[1], centre[2] + shift_z + lz as f32 * d as f32];
                let drop = c[1] + r;
                let e = [c[0] - sa * drop, c[1] - drop, c[2] - sb * drop];
                let lo = [0, 1, 2].map(|k| c[k].min(e[k]) - r);
                let hi = [0, 1, 2].map(|k| c[k].max(e[k]) + r);
                crate::wgpu_backend::mesh_core::in_view_of(view, lo, hi)
            }));
            if in_laps.is_empty() {
                // MODELS-SHADOW: out of sight, a still model whose shadow reaches the view casts
                // at the level it would show (a rigged or swaying one casts once in sight).
                // The rasterised sun map culls casters by where their shadow can fall alone:
                // there an animal out of sight casts in its pose too, and its body cubes
                // (`hidden`) do not cast beside it.
                let still = bone_span.is_none() && posed.is_none() && sway[2] < 0.5;
                if shadow_seen && (still || raster.is_some()) && alpha > 0.0 {
                    let lm = &self.scene.models[inst.model];
                    let level = LodState::new(ideal, lm.levels.len().min(255) as u8).level();
                    if lm.levels.get(level as usize).is_some_and(|l| !l.faces.is_empty()) {
                        let rows = match (bone_span, posed) {
                            _ if still => None,
                            (Some((first, n)), None) if lm.rigged => frame.bones.get(first as usize..(first + n) as usize),
                            (_, Some((first, n))) => self.poses.get(first as usize..(first + n) as usize),
                            _ => None,
                        };
                        let bone_base = match rows {
                            Some(rows) if bones.len() + rows.len() <= MAX_FINE_BONES => {
                                let at = bones.len() as i32;
                                bones.extend_from_slice(rows);
                                at
                            }
                            _ => -1,
                        };
                        let c = world_of(lm);
                        let r = lm.radius + if still { 1.0 } else { CULL_MARGIN };
                        casts.push(((inst.model, level), entry_of(lm, level, pos, axes, sway, bone_base, 0, pal(inst.model), 0, [0.0, 0.0, 0.0, alpha.clamp(0.0, 1.0)], grown_of(inst.model), face_of(inst.model, level)), c, r));
                        casters += 1;
                        if raster.is_some() && frame_index >= 0 {
                            hidden[frame_index as usize] = true;
                        }
                    }
                }
                // Out of sight it takes the style and the model asked for at once (PIC-FINE: the
                // swap written only when it changes).
                if let Some(mut s) = style {
                    s.snap(asked);
                    self.styles.insert(inst.key, s);
                }
                let snapped = ModelSwap::new(inst.model);
                if self.swaps.get(&inst.key) != Some(&snapped) {
                    self.swaps.insert(inst.key, snapped);
                }
                continue;
            }
            if let Some(s) = &mut style {
                s.update(asked, b.is_some(), now, &look);
                self.styles.insert(inst.key, *s);
            }
            if !style.is_some_and(|s| s.fading(now, &look)) {
                swap.update(inst.model, b.is_some(), now, &look);
            }
            self.swaps.insert(inst.key, swap);
            // Each layer's model, level and style: a switch of style draws the style it leaves
            // into layer A and the one it reaches into B, at the held level; a switch of model,
            // the model it leaves and the one it reaches; else a change of level, in the style
            // shown. A LIVE layer needs the arm (built above whenever one can be asked for).
            let (style_a, style_b) = style.map_or((FineStyle::Skin, None), |s| s.draw(now, &look));
            let (model_a, model_b) = swap.draw(now, &look);
            let clamp = |m: usize, l: u8| l.min((self.scene.models[m].levels.len().min(255) as u8).saturating_sub(1));
            let layers = &mut layer_buf;
            layers.clear();
            layers.push((model_a, clamp(model_a, a), false, style_a));
            let weight_b = match (style_b, model_b, b) {
                (Some((sb, w)), _, _) => {
                    layers.push((model_a, clamp(model_a, a), true, sb));
                    w
                }
                (None, Some((mb, w)), _) => {
                    layers.push((mb, clamp(mb, a), true, style_a));
                    w
                }
                (None, None, Some((lb, w))) => {
                    layers.push((model_a, clamp(model_a, lb), true, style_a));
                    w
                }
                (None, None, None) => 0.0,
            };
            if live_batch.is_none() {
                for l in layers.iter_mut() {
                    l.3 = FineStyle::Skin;
                }
            }
            let drawn_skin = layers.iter().any(|l| l.3 == FineStyle::Skin);
            let drawn_live = layers.iter().any(|l| l.3 == FineStyle::Live);
            if frame_index >= 0 { hidden[frame_index as usize] = true; }
            stats.instances += 1;
            if !layered {
                stats.per_level[(layers.last().map_or(a, |l| l.1) as usize).min(7)] += 1;
            }
            let ndc = transform(&view.view_proj, seen_at, 1.0);
            self.picks.push(FinePick {
                key: inst.key, model: model_a, level: layers.last().map_or(a, |l| l.1), ideal, px: anchor_px,
                ndc: if ndc[3] > 1e-6 { [ndc[0] / ndc[3], ndc[1] / ndc[3]] } else { [f32::NAN; 2] },
            });
            stats.fading += u32::from(layers.len() > 1 || appear_w < 1.0);
            stats.style_fading += u32::from(style_b.is_some());
            stats.live += u32::from(drawn_live);
            let local = figs.len() as i32;
            figs.push([
                0f32.to_bits(),
                0f32.to_bits(),
                weight_b.to_bits(),
                alpha.clamp(0.0, 1.0).to_bits(),
                (-1i32) as u32,
                (-1i32) as u32,
                frame_index as u32,
                u32::from(layered), // tiles.w: AG-8 shares the figure layers
                highlight.to_bits(),
                0,
                0,
                0,
            ]);
            let rigged = self.scene.models[model_a].rigged;
            let bone_base = match bone_span {
                _ if !drawn_skin => -1,
                Some((first, n)) if posed.is_none() && rigged && bones.len() + n as usize <= MAX_FINE_BONES => {
                    let (first, n) = (first as usize, n as usize);
                    match frame.bones.get(first..first + n) {
                        Some(rows) => {
                            let at = bones.len() as i32;
                            bones.extend_from_slice(rows);
                            at
                        }
                        None => -1,
                    }
                }
                _ => match posed {
                    Some((first, n)) if bones.len() + n as usize <= MAX_FINE_BONES => {
                        match self.poses.get(first as usize..(first + n) as usize) {
                            Some(rows) => {
                                let at = bones.len() as i32;
                                bones.extend_from_slice(rows);
                                at
                            }
                            None => -1,
                        }
                    }
                    _ => -1,
                },
            };
            // LIVE: the pose's rows (its rest without), one job a LIVE layer over the laps in view.
            if drawn_live
                && let (Some(batch), Some(lp)) = (live_batch.as_mut(), self.live.as_ref())
            {
                let pose = posed.and_then(|(first, n)| self.poses.get(first as usize..(first + n) as usize));
                if let Some(first) = batch.rows(pose.unwrap_or(&[]), lp.rig.bones.len()) {
                    if pose.is_some() && bone_base < 0 {
                        live_rows_only += lp.rig.bones.len() as u32;
                    }
                    let mask = in_laps.iter().filter(|l| l.0 < 31).fold(0u32, |m, l| m | 1 << l.0);
                    let place = crate::fine_live::Place { pos: [pos[0] + shift0, pos[1], pos[2] + shift_z], axes };
                    for &(m, level, layer_b, st) in layers.iter() {
                        if st == FineStyle::Live {
                            if lp.job(batch, first, &place, self.scene.models[m].levels[level as usize].size, layer_b, mask, local as u32) {
                                // The lattice bounds every face LIVE can emit, after posing
                                // and rounding. Its origin already includes the base lap.
                                let job = batch.jobs.last().unwrap();
                                let half = [0, 1, 2].map(|k| job.dims[k] as f32 * job.origin[3] * 0.5);
                                let c = [0, 1, 2].map(|k| job.origin[k] + half[k]);
                                let r = half.iter().map(|v| v * v).sum::<f32>().sqrt();
                                for &(i, _, _) in in_laps.iter().filter(|l| l.0 < 31) {
                                    let (dx, dz) = lap_shifts[i];
                                    let centre = [c[0] + dx, c[1], c[2] + dz];
                                    if let Some(mask) = tiles.as_deref_mut() {
                                        let mut cover = super::layer_b::Cover::new(size);
                                        cover.box_bounds(view, [0,1,2].map(|k| centre[k] - half[k]),
                                            [0,1,2].map(|k| centre[k] + half[k]));
                                        mask.add(cover.need());
                                    }
                                    if !layer_b {
                                        a_spheres.push((centre, r));
                                        if project_vine_bounds { a_sphere_ends.push(a_spheres.len()); }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            let v = |a: [f32; 3], w: f32| [a[0], a[1], a[2], w];
            // A's SKIN bounds follow the actual uploaded pose, including skinned faces'
            // maximum widening; swaying plants use the full-screen fallback.
            let ma = &self.scene.models[model_a];
            // FINE-PLANTS-3: a grown plant is in neither animal layer.
            let grown = morph.is_some();
            if grown
                && alpha > 0.0
                && alpha < 1.0
                && let FinePlace::Grown { plant: Some(slot), .. } = inst.place
                && slot < (1 << 24)
            {
                handing.push(slot << 8 | (alpha * 255.0).round().clamp(1.0, 254.0) as u32);
            }
            if grown {
            } else if let Some(edge) = layers.iter().filter(|l| !l.2 && l.3 == FineStyle::Skin)
                .map(|l| ma.levels[l.1 as usize].size).reduce(f32::max)
            {
                let rows = bones.get(bone_base as usize..).unwrap_or(&[]);
                for &(_, dx, dz) in in_laps.iter() {
                    let base = [pos[0] + dx, pos[1], pos[2] + dz];
                    if sway[2] > 0.5 {
                        a_spheres.push((base, f32::INFINITY));
                    } else {
                        skin_spheres(ma.centre, ma.radius, axes, base, rows, edge,
                            |c, r| a_spheres.push((c, r)));
                    }
                    if project_vine_bounds { a_sphere_ends.push(a_spheres.len()); }
                }
            }
            if let Some(&(mb, _, _, _)) = layers.iter().find(|l| l.2).filter(|_| !grown) {
                let m = &self.scene.models[mb];
                let c = world_of(m);
                let rb = m.radius + CULL_MARGIN;
                b_spheres.extend(in_laps.iter().map(|&(_, dx, dz)| ([c[0] + dx, c[1], c[2] + dz], rb)));
            }
            // MODELS-SHADOW: each SKIN layer casts once, its share of the dither its share of the
            // picture (a fade's layers complementary: B the first `weight_b`, A the rest).
            if casts_kind {
                let a_share = alpha.clamp(0.0, 1.0);
                let mut cast_any = false;
                for &(m, level, layer_b, _) in layers.iter().filter(|l| l.3 == FineStyle::Skin) {
                    let lm = &self.scene.models[m];
                    if lm.levels[level as usize].faces.is_empty() {
                        continue;
                    }
                    let span = match (layer_b, layers.len() > 1) {
                        (true, _) => [0.0, weight_b * a_share],
                        (false, true) => [weight_b, weight_b + (1.0 - weight_b) * a_share],
                        (false, false) => [0.0, a_share],
                    };
                    if span[1] <= span[0] {
                        continue;
                    }
                    // Its own model's sphere: a switch's arriving model joins the window only
                    // once it draws a share.
                    let r = lm.radius + if bone_span.is_some() || posed.is_some() || sway[2] > 0.5 { CULL_MARGIN } else { 1.0 };
                    casts.push(((m, level), entry_of(lm, level, pos, axes, sway, bone_base, local, pal(m), 0, [0.0, 0.0, span[0], span[1]], grown_of(m), face_of(m, level)), world_of(lm), r));
                    cast_any = true;
                }
                casters += u32::from(cast_any);
            }
            if let Some(mask) = tiles.as_deref_mut().filter(|_| !grown) {
                if sway[2] > 0.5 {
                    mask.add(super::layer_b::Need::Full);
                } else {
                    for &(m, level, _, _) in layers.iter().filter(|l| l.3 == FineStyle::Skin) {
                        let bounds = self.models[m].bounds.get_or_insert_with(|| model_bounds(&self.scene.models[m]));
                        let shape = bounds[level as usize].project(view, axes, bones.get(bone_base as usize..), 0.0);
                        for &(_, dx, dz) in in_laps.iter() {
                            mask.add(shape.screen(view, size, [pos[0] + dx, pos[1], pos[2] + dz]));
                        }
                    }
                }
            }
            for &(_, dx, dz) in in_laps.iter() {
                if layered {
                    let p = [centre[0]+dx, centre[1], centre[2]+dz];
                    let depth = transform(&view.view_proj, p, 1.0)[3];
                    // For either an orthographic or perspective view px * clip.w is constant.
                    let (focal, depth_scale) = *meadow_projection.get_or_insert_with(|| {
                        let probe = [0, 1, 2].map(|i| view.eye[i] + 8.0 * view.forward[i]);
                        let focal = px_per_voxel(view, lod_size, probe) * transform(&view.view_proj, probe, 1.0)[3];
                        let scale = (0..3).map(|i| view.view_proj[i][3].powi(2)).sum::<f32>().sqrt();
                        (focal, scale)
                    });
                    let span = r * depth_scale;
                    let min_px = focal / (depth + span).max(1e-5);
                    let max_px = focal / (depth - span).max(1e-5);
                    let at = [pos[0] + dx, pos[1], pos[2] + dz];
                    let model = &self.scene.models[inst.model];
                    for (index, lv) in model.levels.iter().enumerate() {
                        if !super::meadow::visible(lv.size, min_px, max_px) { continue; }
                        let level = index as u8;
                        let band = if lv.size < 0.25 { 0 } else if lv.size < 0.5 { 1 } else { 2 };
                        stats.per_level[band] += 1;
                        let debug = if self.debug_levels { band as i32 + 1 } else { 0 };
                        let still = matches!(inst.place, FinePlace::Meadow { still: true, .. });
                        let entry = entry_of(model, level, at, axes, [focal, f32::from(u8::from(still)), -2.0, 0.0],
                            -1, local, pal_of[inst.model], debug, super::meadow::BANDS, [[0; 4]; GROWN_WORDS], face_of(inst.model, level));
                        keyed.push(((inst.model, level, 0), entry, eye_dist2(p)));
                    }
                    continue;
                }
                let mut sway = sway;
                if matches!(inst.place, FinePlace::Meadow { layered: false, .. }) { sway[0] = meadow_scale(dx, dz); }
                for &(m, level, layer_b, _) in layers.iter().filter(|l| l.3 == FineStyle::Skin) {
                    let lm = &self.scene.models[m];
                    let lv = &lm.levels[level as usize];
                    let at = [pos[0] + dx, pos[1], pos[2] + dz];
                    // FINE-PLANTS-3: a grown plant's levels share the plant pass's one layer by
                    // a dither: the level it reaches the first `weight_b` of its fine share, the
                    // one it leaves the rest of it, its coarse cells what is left.
                    let span = match (layer_b, layers.len() > 1) {
                        (true, _) => [0.0, weight_b * alpha],
                        (false, true) => [weight_b * alpha, alpha],
                        (false, false) => [0.0, alpha],
                    };
                    if grown && span[1] <= span[0] {
                        continue;
                    }
                    keyed.push((
                        (m, level, if grown { 2 } else { u8::from(layer_b) }),
                        EntryGpu {
                            pos: v(at, lv.size),
                            ax: v(axes[0], 0.0),
                            ay: v(axes[1], 0.0),
                            az: v(axes[2], 0.0),
                            origin: v(lv.origin, lm.top),
                            sway,
                            k: [bone_base, local, pal(m), if self.debug_levels { i32::from(level) + 1 } else { 0 }],
                            cast: if grown { [0.0, 0.0, span[0], span[1]] } else { [0.0; 4] },
                            grown: grown_of(m),
                            face: [face_of(m, level), 0, 0, 0],
                        },
                        eye_dist2(at),
                    ));
                }
            }
        }
        self.lap_buf = lap_buf;
        self.layer_buf = layer_buf;
        self.meadow_grid = Some(grid);
        keep_nearest(&mut keyed, MAX_ENTRIES, |k| k.2);
        keyed.sort_by_key(|(k, _, _)| *k);
        let mut draws: Vec<Draw> = Vec::new();
        for (i, ((m, level, layer), _, _)) in keyed.iter().enumerate() {
            let (first_face, faces, skin) = self.models[*m].levels[*level as usize];
            let (b, plant) = (*layer == 1, *layer == 2);
            match draws.last_mut() {
                Some(dr) if dr.b == b && dr.plant == plant && dr.first_face == first_face && dr.first + dr.count == i as u32 => dr.count += 1,
                _ => draws.push(Draw { b, plant, first_face, faces, skin, first: i as u32, count: 1 }),
            }
        }
        draws.retain(|d| d.faces > 0);
        let mut entries: Vec<EntryGpu> = keyed.iter().map(|(_, e, _)| *e).collect();
        // MODELS-SHADOW: the sun map's window over the casters, each moved into it by whole
        // laps, after the camera's entries.
        let window = if let Some(r) = raster { r.window } else { super::fine_sun::SunWindow::over(&casts.iter().map(|c| (c.2, c.3)).collect::<Vec<_>>(), toward, w, d, p.wrap_z) };
        let mut casting_plants = Vec::new();
        let sun = window.map(|win| {
            casts.truncate(MAX_ENTRIES.saturating_sub(entries.len()));
            casts.sort_by_key(|c| c.0);
            let mut sun_draws: Vec<Draw> = Vec::new();
            let mut laps: Vec<(f32, f32)> = Vec::new();
            // A footprint past the window's end (a whole-ring window) is drawn again a lap
            // back, so the read, which wraps into the first lap, finds all of it.
            'casts: for ((m, level), e, c, r) in casts.iter() {
                laps.clear();
                win.laps(*c, *r, w, d, p.wrap_z, &mut laps);
                let (first_face, faces, skin) = self.models[*m].levels[*level as usize];
                for &(sx, sz) in &laps {
                    if raster.is_some_and(|map| !map.sphere_reaches(*c,*r,sx,sz)) { continue; }
                    if entries.len() >= MAX_ENTRIES {
                        break 'casts;
                    }
                    let mut e = *e;
                    if faces > 0 && life_tips.is_some() && e.sway[2] > 0.5 {
                        casting_plants.push(e.sway[0] as u32);
                    }
                    e.cast[0] = sx;
                    e.cast[1] = sz;
                    let at = entries.len() as u32;
                    entries.push(e);
                    match sun_draws.last_mut() {
                        Some(dr) if dr.first_face == first_face && dr.first + dr.count == at => dr.count += 1,
                        _ => sun_draws.push(Draw { b: false, plant: false, first_face, faces, skin, first: at, count: 1 }),
                    }
                }
            }
            let map = raster.map_or(super::fine_sun::MAP, |r| r.side) as f32;
            let u: [f32; 8] = [win.a, win.b, 1.0 / h as f32, 0.0, win.x0, win.z0, win.kx * 2.0 / map, win.kz * 2.0 / map];
            gpu.queue.write_buffer(&self.sun_uniform, 0, bytemuck::cast_slice(&u));
            stats.upload_bytes += std::mem::size_of_val(&u) as u64;
            let faces = sun_draws.iter().map(|d| u64::from(d.faces) * u64::from(d.count)).sum();
            SunFrame { pipeline: self.sun_pipeline.clone(), window: win, draws: sun_draws, steps: None, casters, faces }
        });
        // FIGURE-WHY: a probe may keep the first frame's entries and bones.
        if (!entries.is_empty() || !bones.is_empty()) && super::figure_why::FigureWhy::get().uploads_fine() {
            if !entries.is_empty() {
                gpu.queue.write_buffer(&self.arena, 0, bytemuck::cast_slice(&entries));
                stats.upload_bytes += std::mem::size_of_val(entries.as_slice()) as u64;
            }
            if !bones.is_empty() {
                gpu.queue.write_buffer(&self.bones, 0, bytemuck::cast_slice(&bones));
                stats.upload_bytes += std::mem::size_of_val(bones.as_slice()) as u64;
            }
        }
        let tips = life_tips
            .or_else(|| plant_pass.and_then(|p| p.core_buffers()).map(|(_, tips)| tips))
            .unwrap_or(&self.still_tips);
        // FINE-PLANTS-6: the arena as the faces (0), the entries' range (1) and the palette (2).
        let bound = [&self.arena, &self.arena, &self.arena, &self.bones, tips, &self.skin, &self.sun_uniform];
        let group = match &self.data_group {
            Some((k, group)) if k.each_ref() == bound => group.clone(),
            _ => {
                let entries_range = wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.arena,
                    offset: 0,
                    size: std::num::NonZeroU64::new(u64::from(ENTRY_SLOTS) * 8),
                });
                let resources: Vec<_> = bound.iter().enumerate().map(|(i, b)| (i as u32, if i == 1 { entries_range.clone() } else { b.as_entire_binding() })).collect();
                let group = life::group(gpu, "core fine data", &self.data_layout, &resources);
                self.data_group = Some((bound.map(Clone::clone), group.clone()));
                group
            }
        };
        stats.entries = entries.len() as u32;
        stats.bones = bones.len() as u32 + live_rows_only;
        stats.draws = draws.len() as u32;
        stats.faces = draws.iter().map(|d| u64::from(d.faces) * u64::from(d.count)).sum();
        let finish_at = std::time::Instant::now();
        let live = match (self.live.as_mut(), live_batch) {
            (Some(lp), Some(batch)) => Some(lp.finish(gpu, batch, lap_shifts)?),
            _ => None,
        };
        cpu.live_finish_ms = finish_at.elapsed().as_secs_f64() * 1e3;
        let has_b = draws.iter().any(|d| d.b) || live.as_ref().is_some_and(|l| l.has_b);
        self.stats = stats;
        let _ = sub;
        // Filter only the core's plant inputs; the fixed view and volume shadows keep
        // their normal cells. The original tips retain their stable plant indices.
        // FINE-PLANTS-2: a plant handing over keeps its coarse cells drawn under it.
        let hidden_plants: std::collections::HashSet<u32> = self.scene.instances.iter().filter_map(|i| {
            match i.place {
                FinePlace::Plant { plant, .. } => plant,
                FinePlace::Grown { plant, morph, .. } if morph.handover >= 1.0 => plant,
                _ => None,
            }
        }).collect();
        let mut plant_cell_bytes = 0;
        let plant_cells = renderer.plant_drawn().filter(|_| !hidden_plants.is_empty() && life_tips.is_none()).map(|(list, _)| {
            let cells: Vec<[u32; 4]> = list.cells.iter().copied()
                // Keep the same cell budget as the normal plant draw. This path has
                // its own buffer; it must also respect the visibility key's bound.
                .filter(|c| !hidden_plants.contains(&crate::plants::unpack_cell(*c).1))
                .take(crate::plants::MAX_PLANT_CELLS).collect();
            let buffer = storage(gpu, "core plants without fine replacements", (cells.len() * 16) as u64);
            if !cells.is_empty() { gpu.queue.write_buffer(&buffer, 0, bytemuck::cast_slice(&cells)); }
            plant_cell_bytes = std::mem::size_of_val(cells.as_slice()) as u64;
            (buffer, cells.len() as u32)
        });
        let quads = self.indexed.then(|| self.quads.clone());
        // PIC-FINE: the draws as steps over one buffer of indirect records, written with the
        // entries (queue writes, on the device before this frame's submission reads them).
        let mut sun = sun;
        let indirect = (self.indexed && self.indirect).then(|| {
            let mut args: Vec<Args> = Vec::new();
            let mut steps = [Vec::new(), Vec::new(), Vec::new()];
            for (layer, b) in steps.iter_mut().zip([false, true]) {
                plan_steps(&draws, |d| d.b == b && !d.plant, &mut args, layer);
            }
            plan_steps(&draws, |d| d.plant, &mut args, &mut steps[2]);
            if let Some(s) = &mut sun {
                let mut list = Vec::new();
                plan_steps(&s.draws, |_| true, &mut args, &mut list);
                s.steps = Some(list);
            }
            let bytes = std::mem::size_of_val(args.as_slice()) as u64;
            if bytes > self.args.size() {
                self.args = indirect_args(gpu, (args.len() as u64).next_power_of_two());
            }
            if !args.is_empty() {
                gpu.queue.write_buffer(&self.args, 0, bytemuck::cast_slice(&args));
                self.stats.upload_bytes += bytes;
            }
            (self.args.clone(), steps)
        });
        let chunks = |d: &Draw| d.faces.div_ceil(QUAD_CHUNK);
        let calls = |list: &[Step], draws: &[Draw]| list.iter().map(|s| match *s {
            Step::Multi { .. } => 1,
            Step::Direct(i) => chunks(&draws[i as usize]),
        }).sum::<u32>();
        self.stats.calls = match &indirect {
            Some((_, steps)) => calls(&steps[0], &draws) + calls(&steps[1], &draws) + calls(&steps[2], &draws)
                + sun.as_ref().map_or(0, |s| calls(s.steps.as_deref().unwrap_or(&[]), &s.draws)),
            None => draws.iter().chain(sun.iter().flat_map(|s| &s.draws)).map(|d| if self.indexed { chunks(d) } else { 1 }).sum(),
        };
        cpu.prepare_ms = prepare_at.elapsed().as_secs_f64() * 1e3;
        self.cpu = cpu;
        let mut hidden_plants: Vec<u32> = hidden_plants.into_iter().collect();
        hidden_plants.sort_unstable();
        self.stats.casters = sun.as_ref().map_or(0, |s| s.casters);
        self.stats.upload_bytes += plant_cell_bytes;
        self.stats.cast_faces = sun.as_ref().map_or(0, |s| s.faces);
        casting_plants.sort_unstable();
        casting_plants.dedup();
        handing.sort_unstable();
        handing.dedup_by_key(|w| *w >> 8);
        let arena = self.arena.clone();
        Ok(FineFrame { casting_plants, pipeline: self.pipeline.clone(), plant_pipeline: self.plant_pipeline.clone(), arena, handing, group, draws, quads, indirect, figs, hidden, has_b, b_spheres, a_spheres, a_sphere_ends, plant_cells, hidden_plants, live, sun })
    }
}

#[cfg(test)]
mod tests {
    use super::super::camera::CoreCamera;
    use super::*;

    /// FINE-PLANTS-6: an aligned take starts on the multiple and gives back what it skipped.
    #[test]
    fn an_aligned_take_starts_on_its_multiple_and_leaves_the_rest_free() {
        let mut s = Slots::new(5, 40);
        let at = s.take_aligned(8, 4).expect("room");
        assert!(at >= 5 && at % 4 == 0, "{at}");
        assert_eq!(s.free(), 40 - 5 - 8);
    }

    /// FINE-PLANTS-6: a model's faces and palette rows share the arena past the entries without
    /// overlapping, the rows on a row's boundary; a smaller model put in its place keeps both.
    #[test]
    fn a_model_in_the_arena_keeps_faces_and_rows_apart_past_the_entries() {
        let mut s = Slots::new(ENTRY_SLOTS + 3, ENTRY_SLOTS + 200);
        let (f, nf, p, np) = place(&mut s, None, 7, 5).expect("room");
        let (faces, rows) = (f..f + 7, PAL_ALIGN * p..PAL_ALIGN * (p + 5));
        assert!(faces.start >= ENTRY_SLOTS && rows.start >= ENTRY_SLOTS);
        assert!(faces.end <= rows.start || rows.end <= faces.start, "{faces:?} {rows:?}");
        let again = place(&mut s, Some((f, nf, p, np)), 3, 2).expect("room");
        assert_eq!((again.0, again.2), (f, p));
        assert_eq!(s.free(), u64::from(200 - 3 - 3 - PAL_ALIGN * 2), "only what it holds is taken");
    }

    #[test]
    fn skin_bounds_hold_translated_scaled_bones_and_the_widest_face() {
        let axes = [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]];
        let centre = [1.0, 2.0, 3.0];
        let base = [7.0, 8.0, 9.0];
        let row = [[2.0, 0.0, 0.0, 4.0], [0.0, 0.5, 0.0, -3.0], [0.0, 0.0, 1.0, 2.0]];
        let (radius, edge) = (0.75, 0.125);
        let mut bounds = Vec::new();
        skin_spheres(centre, radius, axes, base, &[row], edge, |c, r| bounds.push((c, r)));
        assert_eq!(bounds.len(), 2);
        for x in [-radius, 0.0, radius] {
            for corner in [[0.5, 1.0, 1.0], [-0.5, -1.0, -1.0]] {
                let p = [centre[0] + x, centre[1], centre[2]];
                let p = [0, 1, 2].map(|k| row[k][0] * p[0] + row[k][1] * p[1] + row[k][2] * p[2] + row[k][3] + corner[k] * edge);
                let p = [0, 1, 2].map(|k| base[k] + axes[0][k] * p[0] + axes[1][k] * p[1] + axes[2][k] * p[2]);
                let (c, r) = bounds[1];
                assert!(p.iter().zip(c).map(|(v, c)| (v - c).powi(2)).sum::<f32>().sqrt() <= r + 1e-5);
            }
        }
    }

    /// COVER-FAULTS: while every instance fits the room the scene's order stands; past it the
    /// nearest come first, measured round the ring, so a cap leaves out the farthest. Eye at
    /// x 2 on a ring 100 wide: x 98 is 4 away round the seam, nearer than x 10 (8 away).
    #[test]
    fn past_the_room_instances_are_taken_nearest_first_round_the_ring() {
        let eye = [2.0, 0.0, 50.0];
        let anchors = [[60.0, 0.0, 50.0], [10.0, 0.0, 50.0], [98.0, 0.0, 50.0], [2.0, 30.0, 50.0]];
        let ring = [Some(100.0), None];
        assert_eq!(draw_order(4, &anchors, eye, ring, 4), [0, 1, 2, 3], "all fit: the scene's order");
        assert_eq!(draw_order(4, &anchors, eye, ring, 2), [2, 1, 3, 0], "past the room: nearest first");
        assert_eq!(draw_order(4, &anchors, eye, [None, None], 2), [1, 3, 0, 2], "no wrap: x 98 is far");
        // z wraps on a torus as x does.
        let torus = [Some(100.0), Some(64.0)];
        assert_eq!(draw_order(2, &[[2.0, 0.0, 20.0], [2.0, 0.0, 62.0]], [2.0, 0.0, 1.0], torus, 1), [1, 0]);
    }

    /// COVER-FAULTS: past the entries' room the nearest entries are kept, whatever order they
    /// came in; at or under it nothing is cut.
    #[test]
    fn past_the_entries_room_the_nearest_are_kept() {
        let mut v: Vec<(char, f32)> = vec![('a', 9.0), ('b', 1.0), ('c', 5.0), ('d', 3.0), ('e', 7.0)];
        keep_nearest(&mut v, 5, |e| e.1);
        assert_eq!(v.len(), 5, "at the room: all kept");
        keep_nearest(&mut v, 3, |e| e.1);
        let mut kept: Vec<char> = v.iter().map(|e| e.0).collect();
        kept.sort_unstable();
        assert_eq!(kept, ['b', 'c', 'd']);
        keep_nearest(&mut v, 0, |e| e.1);
        assert!(v.is_empty());
    }

    #[test]
    fn the_fine_shader_validates() {
        let source = fine_source().unwrap();
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
    }

    /// FINE-SEAM: an instance just across the ring's seam from the camera takes its level from
    /// the copy the viewer sees, the same as at the same offset from the camera with no seam
    /// between; on x, and on z where the map wraps on z.
    #[test]
    fn across_the_seam_the_level_is_the_seen_copys() {
        let size = (1920, 1080);
        let (w, h, d) = (256u32, 64u32, 256u32);
        let period = (w as f32, d as f32);
        let finest = 0.125;
        let target = 2.0;
        // The ideal level of an instance at `pos` with the camera's focus at `focus`, as the
        // frame picks it (the copies in view, the most pixels a voxel), and the pixels at its
        // stored position.
        let pick = |focus: [f32; 3], pos: [f32; 3]| {
            let view = CoreCamera::perspective(focus, 30.0, 35.0, 35.0, 40.0).view(size);
            let laps = life::life_laps(&view, (w, h, d), true, 48.0);
            let seen: Vec<(f32, f32)> = copy_shifts(pos, period, true, &laps)
                .map(|(_, dx, dz)| (dx, dz))
                .filter(|&(dx, dz)| crate::wgpu_backend::mesh_core::in_view_of(&view,
                    [pos[0] + dx - 1.0, pos[1] - 1.0, pos[2] + dz - 1.0], [pos[0] + dx + 1.0, pos[1] + 1.0, pos[2] + dz + 1.0]))
                .collect();
            assert!(!seen.is_empty(), "the instance is in view");
            let (_, px) = seen_copy(&view, size, pos, seen.into_iter());
            (ideal_level(px, finest, target), px_per_voxel(&view, size, pos))
        };
        let off = [-10.0, 0.0, -6.0];
        let at = |focus: [f32; 3]| [focus[0] + off[0], focus[1] + off[1], focus[2] + off[2]];
        let wrapped = |q: [f32; 3]| [q[0].rem_euclid(period.0), q[1], q[2].rem_euclid(period.1)];
        let mid = [128.0, 20.0, 128.0];
        let (plain, _) = pick(mid, at(mid));
        for focus in [[4.0, 20.0, 128.0], [128.0, 20.0, 3.0], [4.0, 20.0, 3.0]] {
            let pos = wrapped(at(focus));
            assert!(pos != at(focus), "{pos:?}: stored across the seam from the camera");
            let (level, stored_px) = pick(focus, pos);
            assert!((level - plain).abs() < 0.01, "focus {focus:?}: level {level} across the seam, {plain} with none");
            // The stored position is the far copy: picked there, it would be coarser.
            assert!(ideal_level(stored_px, finest, target) > plain + 1.0, "focus {focus:?}: the far copy is far");
        }
    }

    #[test]
    fn a_voxel_twice_as_far_spans_half_the_pixels() {
        // The focus 60 voxels out; along the view from it, 60 more (twice as far) and 120 back
        // (behind the eye).
        let size = (1920, 1080);
        let focus = [320.0, 40.0, 48.0];
        let view = CoreCamera::perspective(focus, 0.0, 30.0, 35.0, 60.0).view(size);
        let at = |t: f32| [0, 1, 2].map(|k| focus[k] + view.forward[k] * t);
        let (a, b) = (px_per_voxel(&view, size, at(0.0)), px_per_voxel(&view, size, at(60.0)));
        assert!(a > 0.0 && b > 0.0);
        assert!((a / b - 2.0).abs() < 0.02, "{a} {b}");
        assert_eq!(px_per_voxel(&view, size, at(-120.0)), 0.0);
    }

    /// FINE-PLANTS-2: a glow's dimming rides above the order's bit and reads back as the glow
    /// (`rcore_fine.wgsl`'s `fineGlow`); every entry without one reads steady.
    #[test]
    fn a_grown_plants_glow_reads_back_and_zero_words_read_steady() {
        let read = |w: u32| 1.0 - (w >> 16) as f32 / 65535.0;
        let morph = |glow| PlantMorph { glow, id: 1, ..PlantMorph::standing(0, [0; 4]) };
        for glow in [1.0, 0.6, 0.25, 0.0] {
            let w = grown_words(&morph(glow), 0, 0, &PlantTiming { centre_out: true, ..PlantTiming::default() })[0][3];
            assert!((read(w) - glow).abs() < 1e-4, "{glow}");
            assert_eq!(w & 1, 1, "the order's bit kept");
        }
        assert_eq!(read(0), 1.0);
    }

    /// PIC-FINE: a range given back joins its free neighbours, and a model that outgrows its
    /// slots takes the freed ones again: replacing models over and over in a buffer that holds
    /// what is live never runs out (COVER-WIRE's slots ran out after a buffer's worth of puts).
    #[test]
    fn slots_given_back_are_taken_again() {
        let mut s = Slots::new(10, 10);
        assert_eq!(s.take(1), None, "a full buffer has no slot");
        s.give(0, 4);
        s.give(6, 4);
        assert_eq!(s.take(5), None, "two ranges of four apart hold no five in a row");
        assert!(s.fits(5, Some((4, 2))), "giving back the two between joins all ten");
        s.give(4, 2);
        assert_eq!(s.free(), 10);
        assert_eq!(s.take(10), Some(0), "joined, the whole buffer is one range");
        // Best fit: the shortest free range holding the ask.
        let mut s = Slots::new(0, 20);
        let a = s.take(5).unwrap();
        let b = s.take(3).unwrap();
        let c = s.take(6).unwrap();
        s.give(a, 5);
        s.give(c, 6);
        assert_eq!(s.take(4), Some(a), "the five-slot hole, not the larger one past it");
        let _ = b;
        // One model put again and again, each time a slot larger, beside a model that stays:
        // the buffer holding both at their largest is enough, whatever the order.
        let mut s = Slots::new(0, 2 * 64 + 1);
        let stay = s.take(64).unwrap();
        let (mut at, mut n) = (s.take(1).unwrap(), 1);
        for next in 2..=64 {
            assert!(s.fits(next, Some((at, n))), "put {next} fits once {n} at {at} is given back");
            s.give(at, n);
            at = s.take(next).unwrap();
            n = next;
            assert!(at + n <= s.cap() && (at + n <= stay || at >= stay + 64), "never over the model that stays");
        }
        s.grow(200);
        assert_eq!(s.cap(), 200);
        assert_eq!(s.take(200 - 129 + 1), Some(128), "grown: the new slots join the free one before them");
    }
}
